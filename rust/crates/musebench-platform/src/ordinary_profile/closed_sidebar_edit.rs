use super::*;
use std::collections::{BTreeMap, HashMap};

mod transfer {
    use super::*;
    include!("closed_sidebar_transfer.rs");
}

#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub enum SidebarSection {
    Projects,
    Chats(String),
    Pinned,
    Recents,
}
impl SidebarSection {
    fn key(&self) -> String {
        match self {
            Self::Projects => "projects".into(),
            Self::Chats(id) => format!("project:{id}"),
            Self::Pinned => "pinned".into(),
            Self::Recents => "recents".into(),
        }
    }
    fn excludes(&self, key: &str) -> bool {
        match self {
            Self::Projects => false,
            Self::Chats(_) => key.starts_with("project:"),
            Self::Pinned => key == "recents",
            Self::Recents => key == "pinned",
        }
    }
}

struct Entry {
    id: String,
    name: String,
    project: String,
    updated: String,
}

pub struct SavedSidebar {
    roots: OrdinarySourceRoots,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    digest: [u8; 32],
    project: String,
    root: String,
    workspace: OrdinaryModelWorkspace,
    task: Option<String>,
    pinned: bool,
    sections: BTreeMap<String, Vec<Arc<Entry>>>,
}

fn idle(roots: &OrdinarySourceRoots) -> Result<()> {
    if roots
        .profile
        .schedule_runtime_in_use
        .load(Ordering::Acquire)
    {
        return Err(Unsupported);
    }
    no_pending_session_open(roots)
}

fn unique(db: &Connection, raw: &str) -> Result<()> {
    let valid: bool = db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM json_tree(?1) WHERE typeof(key)='text'
           GROUP BY parent,key HAVING COUNT(*)>1)",
        [raw],
        |r| r.get(0),
    )?;
    if !valid {
        return Err(Unsupported);
    }
    Ok(())
}

fn entry_id(item: &Value) -> Result<&str> {
    item["id"]
        .as_str()
        .filter(|id| valid_id(id))
        .ok_or(Unsupported)
}

fn checked_project<'a>(db: &Connection, state: &'a Value, id: &str) -> Result<&'a Value> {
    let project = state["projects"]
        .as_array()
        .ok_or(Unsupported)?
        .iter()
        .find(|p| p["id"] == id)
        .ok_or(Stale)?;
    let raw: String = db
        .query_row(
            "SELECT json FROM projects WHERE id=? AND length(CAST(json AS BLOB))<=524288",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Stale)?;
    unique(db, &raw)?;
    if project != &json_value(&raw)?
        || project["root"].as_str().is_none_or(str::is_empty)
        || project["archived"] == true
    {
        return Err(Stale);
    }
    Ok(project)
}

impl SavedSidebar {
    pub fn read(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project) || task.is_some_and(|id| !valid_id(id)) {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        idle(&roots)?;
        let (file, stamp, epoch, (digest, state)) = read_closed_db(&roots, deadline, |db| {
            let (app, state) = navigation_owner(db, Some(project), task, true, &[])?;
            unique(db, &app)?;
            checked_project(db, &state, project)?;
            if !state["sidebarOrder"].is_null() && !state["sidebarOrder"].is_object() {
                return Err(Unsupported);
            }
            let digest: [u8; 32] = Sha256::digest(app.as_bytes()).into();
            Ok((digest, state))
        })?;
        let root = state["activeProject"]["root"].as_str().ok_or(Stale)?;
        let workspace = roots.hold_project_workspace(root)?;
        let directory = source::held_checkout_root(&roots, &workspace)?;
        open_folder::remembered(&roots, &directory, false)?;
        let mut sections = BTreeMap::<String, Vec<Arc<Entry>>>::new();
        let mut projects = BTreeSet::new();
        let mut chats = BTreeSet::new();
        let mut active = None;
        for row in state["projects"].as_array().ok_or(Unsupported)? {
            let id = entry_id(row)?;
            if !projects.insert(id) {
                return Err(Unsupported);
            }
            sections
                .entry("projects".into())
                .or_default()
                .push(Arc::new(Entry {
                    id: id.into(),
                    name: row["name"].as_str().ok_or(Unsupported)?.into(),
                    project: id.into(),
                    updated: String::new(),
                }));
        }
        for row in state["tasks"].as_array().ok_or(Unsupported)? {
            let id = entry_id(row)?;
            if !chats.insert(id) {
                return Err(Unsupported);
            }
            let owner = row["projectId"].as_str().ok_or(Unsupported)?;
            if task == Some(id) {
                if owner != project
                    || ["title", "updatedAt", "projectId"]
                        .iter()
                        .any(|k| row[*k] != state["task"][*k])
                    || ["pinned", "archived"]
                        .iter()
                        .any(|k| (row[*k] == true) != (state["task"][*k] == true))
                {
                    return Err(Stale);
                }
                active = Some(row["archived"] != true);
            }
            if row["archived"] == true || !projects.contains(owner) {
                continue;
            }
            let chat = Arc::new(Entry {
                id: id.into(),
                name: row["title"].as_str().ok_or(Unsupported)?.into(),
                project: owner.into(),
                updated: row["updatedAt"].as_str().ok_or(Unsupported)?.into(),
            });
            sections
                .entry(format!("project:{owner}"))
                .or_default()
                .push(chat.clone());
            sections
                .entry(
                    if row["pinned"] == true {
                        "pinned"
                    } else {
                        "recents"
                    }
                    .into(),
                )
                .or_default()
                .push(chat);
        }
        if task.is_some() && active.is_none() {
            return Err(Stale);
        }
        for (key, rows) in &mut sections {
            if Instant::now() >= deadline {
                return Err(Stale);
            }
            let mut ranks = HashMap::new();
            if let Some(order) = state["sidebarOrder"].get(key) {
                for (i, id) in order.as_array().ok_or(Unsupported)?.iter().enumerate() {
                    ranks.insert(id.as_str().ok_or(Unsupported)?, i);
                }
            }
            // Match the ordinary pagers, including stable ties and the unranked current project.
            let rank = |row: &Entry| {
                if key == "projects" && ranks.is_empty() && row.id == project {
                    0
                } else {
                    *ranks.get(row.id.as_str()).unwrap_or(&usize::MAX)
                }
            };
            rows.sort_by(|a, b| {
                rank(a)
                    .cmp(&rank(b))
                    .then_with(|| b.updated.cmp(&a.updated))
            });
        }
        Ok(Self {
            roots,
            file,
            stamp,
            epoch,
            digest,
            project: project.into(),
            root: root.into(),
            workspace,
            task: task.map(str::to_owned),
            pinned: state["task"]["pinned"] == true,
            sections,
        })
    }

    pub fn project(&self) -> &str {
        &self.project
    }
    pub fn owns_workspace(&self, profile: &Arc<OrdinaryProfile>, root: Option<&str>) -> bool {
        Arc::ptr_eq(&self.roots.profile, profile) && root == Some(self.root.as_str())
    }
    pub fn task(&self) -> Option<&str> {
        self.task.as_deref()
    }
    pub fn can_move_chat(&self) -> bool {
        self.position(&SidebarSection::Chats(self.project.clone()))
            .is_some()
    }
    pub fn pinned(&self) -> bool {
        self.pinned
    }
    fn members(&self, section: &SidebarSection) -> &[Arc<Entry>] {
        self.sections
            .get(&section.key())
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }
    fn target(&self, section: &SidebarSection) -> Option<&str> {
        if *section == SidebarSection::Projects {
            Some(&self.project)
        } else {
            self.task()
        }
    }
    pub fn rows(
        &self,
        section: &SidebarSection,
    ) -> impl ExactSizeIterator<Item = (&str, &str, &str)> + '_ {
        self.members(section)
            .iter()
            .map(|r| (r.id.as_str(), r.name.as_str(), r.project.as_str()))
    }
    pub fn position(&self, section: &SidebarSection) -> Option<usize> {
        let id = self.target(section)?;
        self.members(section).iter().position(|r| r.id == id)
    }

    fn snapshot(&self, db: &Connection) -> Result<(String, Value)> {
        let (raw, state) = navigation_owner(db, Some(&self.project), self.task(), true, &[])?;
        let digest: [u8; 32] = Sha256::digest(raw.as_bytes()).into();
        if digest != self.digest {
            return Err(Stale);
        }
        Ok((raw, state))
    }

    /// Keyboard reorder can act on a focused row other than the active chat.
    /// Only the requested section changes. This cannot pin or transfer a chat.
    pub fn shift(
        &self,
        section: &SidebarSection,
        id: &str,
        owner: &str,
        title: &str,
        updated: Option<&str>,
        down: bool,
        deadline: Instant,
    ) -> Result<Option<usize>> {
        let members = self.members(section);
        let Some(index) = members.iter().position(|r| {
            r.id == id
                && r.project == owner
                && r.name == title
                && updated.is_none_or(|stamp| stamp == r.updated)
        }) else {
            return Err(Stale);
        };
        let Some(to) = index
            .checked_add_signed(if down { 1 } else { -1 })
            .filter(|n| *n < members.len())
        else {
            return Ok(None);
        };
        let mut ordered: Vec<_> = members.iter().map(|r| r.id.clone()).collect();
        ordered.swap(index, to);
        self.commit_order(section, index, to, &ordered, deadline)?;
        Ok(Some(to))
    }

    /// Check that the visible portion of a drag list still matches the saved catalog.
    pub fn verify_drag_page(
        &self,
        section: &SidebarSection,
        start: usize,
        total: Option<usize>,
        visible: &[(String, String, String, Option<String>)],
    ) -> Result<()> {
        sidebar_drag_check_page(self.members(section), start, total, visible)
    }

    /// Both endpoints must still be members of this same section. This is
    /// intentionally separate from transferring or changing pinned state.
    pub fn review_reorder(
        self: &Arc<Self>,
        section: SidebarSection,
        source: (&str, &str, &str, Option<&str>),
        anchor: (&str, &str, &str, Option<&str>),
        after: bool,
        start: usize,
        total: Option<usize>,
        visible: &[(String, String, String, Option<String>)],
    ) -> Result<SavedSidebarMove> {
        let members = self.members(&section);
        sidebar_drag_check_page(members, start, total, visible)?;
        let (from, relative, index, order) = sidebar_drag_order(members, source, anchor, after)?;
        Ok(SavedSidebarMove {
            catalog: self.clone(),
            section,
            order,
            index,
            reorder: Some((from, relative, after)),
            info: None,
            expires: Instant::now() + Duration::from_secs(300),
            pending: std::sync::Mutex::new(Some(MoveReview { links: Vec::new(), destination: None })),
        })
    }

    fn commit_order(
        &self, section: &SidebarSection, index: usize, anchor: usize,
        ordered: &[String], deadline: Instant,
    ) -> Result<()> {
        let members = self.members(section);
        let roots = &self.roots;
        let _exclusive = super::super::exec_turn::offline_slot(roots)?;
        let verify = || {
            idle(roots)?;
            roots.check_project_workspace(&self.workspace)?;
            Ok(())
        };
        verify()?;
        let (post, epoch) = commit_closed(
            roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                let (raw, mut state) = self.snapshot(db)?;
                for row in [&members[index], &members[anchor]] {
                    checked_project(db, &state, &row.project)?;
                    if *section != SidebarSection::Projects {
                        let matches:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?1 AND json->>'$.id'=?1
                        AND json->>'$.projectId'=?2 AND json->>'$.title'=?3 AND json->>'$.updatedAt'=?4
                        AND coalesce(json->>'$.archived',0)=0 AND (?5 IS NULL OR coalesce(json->>'$.pinned',0)=?5))",
                        params![row.id,row.project,row.name,row.updated,match section{
                            SidebarSection::Pinned=>Some(true),SidebarSection::Recents=>Some(false),_=>None
                        }],|r|r.get(0))?;
                        if !matches {
                            return Err(Stale);
                        }
                    }
                }
                if state["sidebarOrder"].is_null() {
                    state["sidebarOrder"] = json!({});
                }
                state["sidebarOrder"][section.key()] = json!(ordered);
                let post: String = db.query_row(
                    "SELECT json_set(?1,'$.sidebarOrder',json(?2))",
                    params![raw, state["sidebarOrder"].to_string()],
                    |r| r.get(0),
                )?;
                if post.len() > MEMBERS_LIMIT as usize
                    || json_value(&post)? != state
                    || db.execute(
                        "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
                        params![post, raw],
                    )? != 1
                {
                    return Err(Stale);
                }
                Ok(post)
            },
            verify,
        )?;
        let (file, _, actual, stored) = read_closed_db(roots, deadline, |db| {
            Ok(db.query_row::<String, _, _>("SELECT json FROM app WHERE id=1", [], |r| r.get(0))?)
        })
        .map_err(|_| Unknown)?;
        if file != self.file || actual != epoch || stored != post || verify().is_err() {
            return Err(Unknown);
        }
        Ok(())
    }

    pub fn review(
        self: &Arc<Self>,
        section: SidebarSection,
        before: Option<&str>,
        deadline: Instant,
    ) -> Result<SavedSidebarMove> {
        self.review_position(section, before, deadline, &mut None)
    }

    pub fn review_with_reason(
        self: &Arc<Self>,
        section: SidebarSection,
        before: Option<&str>,
        deadline: Instant,
    ) -> std::result::Result<SavedSidebarMove, (ColdComposerError, Option<&'static str>)> {
        let mut reason = None;
        self.review_position(section, before, deadline, &mut reason)
            .map_err(|error| (error, reason))
    }

    fn review_position(
        self: &Arc<Self>,
        section: SidebarSection,
        before: Option<&str>,
        deadline: Instant,
        reason: &mut Option<&'static str>,
    ) -> Result<SavedSidebarMove> {
        idle(&self.roots)?;
        let target = self.target(&section).ok_or(Unsupported)?;
        if before == Some(target) || section != SidebarSection::Projects && !self.can_move_chat() {
            return Err(Unsupported);
        }
        let mut order: Vec<String> = self
            .members(&section)
            .iter()
            .filter(|r| r.id != target)
            .map(|r| r.id.clone())
            .collect();
        let index = match before {
            Some(id) => order.iter().position(|r| r == id).ok_or(Stale)?,
            None => order.len(),
        };
        if self.position(&section) == Some(index) {
            return Err(Unsupported);
        }
        order.insert(index, target.into());
        let transfer_to = match &section {
            SidebarSection::Chats(id) if *id != self.project => Some(id.as_str()),
            _ => None,
        };
        let (file, stamp, epoch, (owner, destination)) =
            read_closed_db(&self.roots, deadline, |db| {
                let (_, state) = self.snapshot(db)?;
                let owner = checked_project(db, &state, &self.project)?.clone();
                let destination = transfer_to
                    .map(|id| -> Result<_> {
                        let dest = checked_project(db, &state, id)?;
                        let approved = transfer::review(db, &state, &state["task"], dest, reason)?;
                        Ok((dest.clone(), approved))
                    })
                    .transpose()?;
                Ok((owner, destination))
            })?;
        if file != self.file || stamp != self.stamp || epoch != self.epoch {
            return Err(Stale);
        }
        let mut links = Vec::new();
        for project in std::iter::once(&owner).chain(destination.iter().map(|(p, _)| p)) {
            if !project["worktree"].is_null() {
                let managed = managed_checkout::ManagedCheckout::open(
                    &self.roots,
                    project["root"].as_str().ok_or(Stale)?,
                )?;
                if !managed_checkout::registered_project(project, managed.record()) {
                    return Err(Stale);
                }
                links.push(managed);
            }
        }
        self.roots.check_project_workspace(&self.workspace)?;
        let destination = destination
            .map(|(project, approved)| -> Result<Destination> {
                let root = project["root"].as_str().ok_or(Stale)?;
                let capture = source::SourceCapture::observe(&self.roots, root, deadline, true)?;
                if capture.files_json.to_string().len() > 2 * 1024 * 1024 {
                    return Err(Unsupported);
                }
                Ok(Destination {
                    project,
                    approved,
                    capture,
                })
            })
            .transpose()?;
        let info = destination.as_ref().map(|dest| DestinationInfo {
            root: dest.project["root"].as_str().unwrap_or_default().into(),
            revision: dest.capture.revision.clone(),
            files: dest.capture.files_json.as_object().map_or(0, |m| m.len()),
            prompts: dest.approved.prompt_counts(),
        });
        let expires = Instant::now() + Duration::from_secs(300);
        Ok(SavedSidebarMove {
            catalog: self.clone(),
            section,
            order,
            index,
            reorder: None,
            info,
            expires,
            pending: std::sync::Mutex::new(Some(MoveReview { links, destination })),
        })
    }
}

fn sidebar_drag_check_page(
    members: &[Arc<Entry>],
    start: usize,
    total: Option<usize>,
    visible: &[(String, String, String, Option<String>)],
) -> Result<()> {
    let end = start.checked_add(visible.len()).ok_or(Stale)?;
    let page = members.get(start..end).ok_or(Stale)?;
    if total.is_some_and(|count| count != members.len())
        || !page.iter().zip(visible).all(|(row, (id, owner, title, updated))| {
            row.id == *id && row.project == *owner && row.name == *title
                && updated.as_ref().is_none_or(|stamp| *stamp == row.updated)
        })
    {
        return Err(Stale);
    }
    Ok(())
}

fn sidebar_drag_order(
    members: &[Arc<Entry>],
    source: (&str, &str, &str, Option<&str>),
    anchor: (&str, &str, &str, Option<&str>),
    after: bool,
) -> Result<(usize, usize, usize, Vec<String>)> {
    let locate = |(id, owner, title, updated): (&str, &str, &str, Option<&str>)| {
        members.iter().position(|r| r.id == id && r.project == owner && r.name == title
            && updated.is_none_or(|stamp| stamp == r.updated)).ok_or(Stale)
    };
    let from = locate(source)?;
    let relative = locate(anchor)?;
    let index = relative + usize::from(after) - usize::from(from < relative);
    if from == relative || from == index {
        return Err(Unsupported);
    }
    let mut order: Vec<_> = members.iter().map(|r| r.id.clone()).collect();
    let moved = order.remove(from);
    order.insert(index, moved);
    Ok((from, relative, index, order))
}

#[cfg(test)]
mod sidebar_drag_tests {
    use super::*;

    fn rows() -> Vec<Arc<Entry>> {
        ["a", "b", "c", "d"].into_iter().map(|id| Arc::new(Entry {
            id: id.into(),
            name: "Shared title".into(),
            project: if id == "d" { "two" } else { "one" }.into(),
            updated: "v1".into(),
        })).collect()
    }

    #[test]
    fn sidebar_drag_preserves_other_rows_and_places_relative_to_the_reviewed_anchor() {
        let rows = rows();
        let a = ("a", "one", "Shared title", Some("v1"));
        let d = ("d", "two", "Shared title", Some("v1"));
        let (from, anchor, index, order) = sidebar_drag_order(&rows, a, d, false).unwrap();
        assert_eq!((from, anchor, index), (0, 3, 2));
        assert_eq!(order, ["b", "c", "a", "d"]);
        assert_eq!(sidebar_drag_order(&rows, a, d, true).unwrap().3, ["b", "c", "d", "a"]);
        assert_eq!(sidebar_drag_order(&rows, d, a, false).unwrap().3, ["d", "a", "b", "c"]);
    }

    #[test]
    fn sidebar_drag_rejects_stale_visible_order_even_with_unchanged_endpoints() {
        let rows = rows();
        let visible: Vec<_> = rows[1..].iter().map(|r| (
            r.id.clone(), r.project.clone(), r.name.clone(), Some(r.updated.clone())
        )).collect();
        assert!(sidebar_drag_check_page(&rows, 1, Some(4), &visible).is_ok());
        assert!(sidebar_drag_check_page(&rows, 0, Some(4), &visible).is_err());
        assert!(sidebar_drag_check_page(&rows, 1, Some(5), &visible).is_err());
        let mut reordered = rows.clone();
        reordered.swap(1, 2);
        assert!(sidebar_drag_check_page(&reordered, 1, None, &visible).is_err());
    }

    #[test]
    fn sidebar_drag_rejects_noops_and_stale_or_foreign_endpoints() {
        let rows = rows();
        let a = ("a", "one", "Shared title", None);
        let b = ("b", "one", "Shared title", None);
        assert!(sidebar_drag_order(&rows, a, a, true).is_err());
        assert!(sidebar_drag_order(&rows, a, b, false).is_err());
        assert!(sidebar_drag_order(&rows, b, a, true).is_err());
        for bad in [
            ("c", "two", "Shared title", None),
            ("c", "one", "Old title", None),
            ("c", "one", "Shared title", Some("v0")),
            ("gone", "one", "Shared title", None),
        ] {
            assert!(sidebar_drag_order(&rows, bad, a, false).is_err());
            assert!(sidebar_drag_order(&rows, a, bad, false).is_err());
        }
    }
}

struct MoveReview {
    links: Vec<managed_checkout::ManagedCheckout>,
    destination: Option<Destination>,
}

struct Destination {
    project: Value,
    approved: transfer::Transfer,
    capture: source::SourceCapture,
}

struct DestinationInfo {
    root: String,
    revision: String,
    files: usize,
    prompts: (bool, usize),
}

pub struct SavedSidebarMove {
    catalog: Arc<SavedSidebar>,
    section: SidebarSection,
    index: usize,
    reorder: Option<(usize, usize, bool)>,
    order: Vec<String>,
    info: Option<DestinationInfo>,
    expires: Instant,
    pending: std::sync::Mutex<Option<MoveReview>>,
}

// Only change explicitly edited fields. Preserve the original representation
// of unrelated receipts and numeric data when updating SQLite JSON.
fn patch_fields(db: &Connection, raw: &str, before: &Value, after: &Value) -> Result<String> {
    let mut out = raw.to_owned();
    let left = before.as_object().ok_or(Unsupported)?;
    let right = after.as_object().ok_or(Unsupported)?;
    for k in left
        .keys()
        .filter(|k| !right.contains_key(*k))
        .chain(right.keys().filter(|k| left.get(*k) != right.get(*k)))
    {
        if k.is_empty() || !k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            return Err(Unsupported);
        }
        let path = format!("$.{k}");
        out = if k == "messages" {
            // Only a transfer appends a message. Keep retained message JSON
            // intact, including numeric values in annotations and sources.
            let messages = before[k].as_array().ok_or(Stale)?;
            let event = after[k].as_array().and_then(|m| m.last()).ok_or(Stale)?;
            db.query_row(
                "SELECT json_insert(CASE WHEN ?2 THEN json_remove(?1,'$.messages[0]') ELSE ?1 END,
                                    '$.messages[#]',json(?3))",
                params![out, messages.len() == 150, event.to_string()],
                |r| r.get(0),
            )?
        } else if let Some(field) = right.get(k) {
            db.query_row(
                "SELECT json_set(?1,?2,json(?3))",
                params![out, path, field.to_string()],
                |r| r.get(0),
            )?
        } else {
            db.query_row("SELECT json_remove(?1,?2)", params![out, path], |r| {
                r.get(0)
            })?
        };
        if out.len() > MEMBERS_LIMIT as usize {
            return Err(Unsupported);
        }
    }
    if &json_value(&out)? != after {
        return Err(Stale);
    }
    Ok(out)
}

impl SavedSidebarMove {
    pub fn reorder_endpoints(&self) -> Option<(usize, usize, bool)> {
        self.reorder
    }
    pub fn position(&self) -> usize {
        self.index
    }
    pub fn total(&self) -> usize {
        self.order.len()
    }
    pub fn section(&self) -> &SidebarSection {
        &self.section
    }
    pub fn destination(&self) -> Option<(&str, &str, usize)> {
        self.info
            .as_ref()
            .map(|i| (i.root.as_str(), i.revision.as_str(), i.files))
    }
    pub fn prompt_counts(&self) -> Option<(bool, usize)> {
        self.info.as_ref().map(|i| i.prompts)
    }
    pub fn expires(&self) -> Instant {
        self.expires
    }

    fn write(&self, db: &Connection, review: &MoveReview) -> Result<String> {
        let catalog = &self.catalog;
        let (raw, mut state) = catalog.snapshot(db)?;
        let target = catalog.target(&self.section).ok_or(Stale)?;
        let key = self.section.key();
        if state["sidebarOrder"].is_null() {
            state["sidebarOrder"] = json!({});
        }
        let orders = state["sidebarOrder"].as_object_mut().ok_or(Unsupported)?;
        for (other, rows) in orders.iter_mut() {
            if *other != key && self.section.excludes(other) {
                rows.as_array_mut()
                    .ok_or(Unsupported)?
                    .retain(|v| v != target);
            }
        }
        orders.insert(key, json!(self.order));
        let mut post: String = db.query_row(
            "SELECT json_set(?1,'$.sidebarOrder',json(?2))",
            params![raw, state["sidebarOrder"].to_string()],
            |r| r.get(0),
        )?;
        let pin = match self.section {
            SidebarSection::Pinned => Some(true),
            SidebarSection::Recents => Some(false),
            _ => None,
        };
        if review.destination.is_some() || pin.is_some_and(|v| v != catalog.pinned) {
            let mut task = state["task"].clone();
            let task_raw: String = db.query_row(
                "SELECT json FROM tasks WHERE id=? AND length(CAST(json AS BLOB))<=?",
                params![target, MEMBERS_LIMIT],
                |r| r.get(0),
            )?;
            if json_value(&task_raw)? != task
                || task["id"] != target
                || task["archived"] == true
                || task["projectId"] != catalog.project
            {
                return Err(Stale);
            }
            let original = task.clone();
            let now:String=db.query_row(
                "SELECT max(strftime('%Y-%m-%dT%H:%M:%fZ','now'),strftime('%Y-%m-%dT%H:%M:%fZ',?1,'+0.001 seconds'))
                 WHERE strftime('%Y-%m-%dT%H:%M:%fZ',?1)=?1",
                [task["updatedAt"].as_str().ok_or(Unsupported)?],|r|r.get(0))?;
            if let Some(Destination {
                project: dest,
                approved,
                capture,
            }) = &review.destination
            {
                if checked_project(db, &state, entry_id(dest)?)? != dest {
                    return Err(Stale);
                }
                transfer::apply(
                    db,
                    approved,
                    &state,
                    &mut task,
                    dest,
                    &capture.files_json,
                    &capture.revision,
                    &now,
                )?;
                if task["projectId"] != dest["id"] {
                    return Err(Stale);
                }
                // Refresh the mirror from authoritative rows, just as project
                // navigation does. Keep the original JSON of each draft.
                let size: i64 = db.query_row(
                    "SELECT coalesce(sum(length(CAST(json AS BLOB))+length(CAST(draft_key AS BLOB))+8),0) FROM code_drafts",
                    [], |r| r.get(0),
                )?;
                if size > MEMBERS_LIMIT {
                    return Err(Unsupported);
                }
                post = db.query_row(
                    "SELECT json_set(?1,'$.drafts',json((SELECT json_group_object(draft_key,json(json)) FROM code_drafts)),
                           '$.activeProject',json((SELECT json FROM projects WHERE id=?2)))",
                    params![post, entry_id(dest)?],
                    |r| r.get(0),
                )?;
            } else {
                task["pinned"] = json!(pin.ok_or(Stale)?);
            }
            task["updatedAt"] = json!(now);
            let encoded = patch_fields(db, &task_raw, &original, &task)?;
            if db.execute(
                "UPDATE tasks SET json=? WHERE id=? AND json=?",
                params![encoded, target, task_raw],
            )? != 1
            {
                return Err(Stale);
            }
            post=db.query_row(
                "SELECT json_set(?1,'$.task',json(?2),'$.error',NULL,'$.tasks',json((
                  SELECT json_group_array(json(item)) FROM (
                    SELECT CASE WHEN json_extract(s.value,'$.id')=?3 THEN
                        json_set(s.value,'$.projectId',json_extract(?2,'$.projectId'),
                            '$.updatedAt',json_extract(?2,'$.updatedAt'),
                            '$.pinned',json(CASE WHEN json_extract(?2,'$.pinned') THEN 'true' ELSE 'false' END),
                            '$.acceptedRevision',json_extract(?2,'$.acceptedRevision'),
                            '$.runtimeComplete',json(CASE WHEN json_extract(?2,'$.runtimeComplete') THEN 'true' ELSE 'false' END))
                        ELSE s.value END AS item
                    FROM json_each(?1,'$.tasks') s
                    ORDER BY CASE WHEN json_extract(s.value,'$.id')=?3 THEN json_extract(?2,'$.updatedAt')
                         ELSE json_extract(s.value,'$.updatedAt') END DESC,CAST(s.key AS INTEGER)
                  ))))",params![post,encoded,target],|r|r.get(0))?;
        }
        if post.len() > MEMBERS_LIMIT as usize {
            return Err(Unsupported);
        }
        if db.execute(
            "UPDATE app SET json=? WHERE id=1 AND json=?",
            params![post, raw],
        )? != 1
        {
            return Err(Stale);
        }
        self.verify_write(db, &post, review)?;
        Ok(post)
    }

    fn verify_write(&self, db: &Connection, expected: &str, review: &MoveReview) -> Result<()> {
        let prior = &self.catalog;
        let id = review
            .destination
            .as_ref()
            .map(|dest| entry_id(&dest.project))
            .transpose()?
            .unwrap_or(prior.project());
        let (stored, state) = navigation_owner(db, Some(id), prior.task(), true, &[])?;
        if stored != expected || state["sidebarOrder"][self.section.key()] != json!(self.order) {
            return Err(Stale);
        }
        if let Some(task) = prior.task() {
            let expected_pin = match self.section {
                SidebarSection::Pinned => true,
                SidebarSection::Recents => false,
                _ => prior.pinned(),
            };
            for (key, rows) in state["sidebarOrder"].as_object().ok_or(Stale)? {
                if *key != self.section.key()
                    && self.section.excludes(key)
                    && rows.as_array().ok_or(Stale)?.iter().any(|r| r == task)
                {
                    return Err(Stale);
                }
            }
            let row = state["tasks"]
                .as_array()
                .ok_or(Stale)?
                .iter()
                .find(|r| r["id"] == task)
                .ok_or(Stale)?;
            if row["projectId"] != id
                || row["updatedAt"] != state["task"]["updatedAt"]
                || (row["pinned"] == true) != expected_pin
                || (state["task"]["pinned"] == true) != expected_pin
            {
                return Err(Stale);
            }
        }
        if let Some(dest) = &review.destination {
            transfer::verify(
                db,
                &dest.approved,
                &state["task"],
                prior.project(),
                &dest.capture.revision,
            )?;
        }
        Ok(())
    }

    pub fn apply(
        &self,
        project: Option<&str>,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<()> {
        let mut review = self
            .pending
            .lock()
            .map_err(|_| Stale)?
            .take()
            .ok_or(Stale)?;
        let prior = &self.catalog;
        let roots = &prior.roots;
        if project != Some(prior.project())
            || task != prior.task()
            || Instant::now() >= self.expires
        {
            return Err(Stale);
        }
        if let Some((from, anchor, _)) = self.reorder {
            return prior.commit_order(&self.section, from, anchor, &self.order, deadline.min(self.expires));
        }
        let _exclusive = super::super::exec_turn::offline_slot(roots)?;
        idle(roots)?;
        let commit_deadline = deadline.min(self.expires);
        if let Some(dest) = &mut review.destination {
            // Avoid publishing snapshot objects for a review that is already
            // stale. The write transaction checks the same fence again.
            let (file, stamp, epoch, ()) =
                read_closed_db(roots, commit_deadline, |db| prior.snapshot(db).map(|_| ()))?;
            if file != prior.file || stamp != prior.stamp || epoch != prior.epoch {
                return Err(Stale);
            }
            roots.check_project_workspace(&prior.workspace)?;
            for link in &review.links {
                link.verify(roots)?;
            }
            dest.capture.verify(roots, commit_deadline)?;
            dest.capture.publish(roots, commit_deadline)?;
        }
        let verify = || -> Result<()> {
            idle(roots)?;
            roots.check_project_workspace(&prior.workspace)?;
            for link in &review.links {
                link.verify(roots)?;
            }
            if let Some(dest) = &review.destination {
                dest.capture.verify(roots, deadline)?;
            }
            Ok(())
        };
        verify()?;
        let (post, epoch) = commit_closed(
            roots,
            prior.file,
            &prior.stamp,
            prior.epoch,
            commit_deadline,
            |db| self.write(db, &review),
            verify,
        )?;
        let (file, _, actual, ()) =
            read_closed_db(roots, deadline, |db| self.verify_write(db, &post, &review))
                .map_err(|_| Unknown)?;
        if file != prior.file || actual != epoch || verify().is_err() {
            return Err(Unknown);
        }
        Ok(())
    }
}
