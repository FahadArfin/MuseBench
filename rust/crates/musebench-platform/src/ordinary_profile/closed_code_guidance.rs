use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SavedGuidanceField {
    Project,
    Workspace,
}
impl SavedGuidanceField {
    pub fn limit(self) -> usize {
        match self {
            Self::Project => 4000,
            Self::Workspace => 1500,
        }
    }
}

#[derive(PartialEq)]
struct Review {
    app: [u8; 32],
    selected: Option<GuidanceProject>,
    text: String,
}
#[derive(PartialEq)]
struct GuidanceProject {
    digest: [u8; 32],
    root: String,
    member: usize,
}

// Reject duplicate keys before selecting or updating saved guidance. A
// last-key-wins decode could hide a different value from SQLite's json_set.
fn guidance_document(raw: &str) -> Result<Value> {
    musebench_core::work::source_transfer::parse_unique_json(raw.as_bytes()).ok_or(Unsupported)
}

fn read_guidance(db: &Connection, project: Option<&str>, task: Option<&str>, field: SavedGuidanceField) -> Result<Review> {
    if let Some(project) = project { return review(db, project, task, field); }
    if task.is_some() || field != SavedGuidanceField::Workspace {return Err(Unsupported);}
    current_schema(db)?;
    let raw: String = db.query_row("SELECT json FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=?1", [MEMBERS_LIMIT], |r|r.get(0)).optional()?.ok_or(Stale)?;
    let app = guidance_document(&raw)?;
    if app.get("activeProject") != Some(&Value::Null) || app.get("task") != Some(&Value::Null)
        || app["projects"].as_array().is_none_or(|rows|!rows.is_empty())
        || app["tasks"].as_array().is_none_or(|rows|!rows.is_empty()) { return Err(Stale); }
    if app["busy"] != false || app["runtime"]["permissionVerified"] == true
        || !app["runtime"]["sessionId"].is_null() || matches!(app["runtime"]["cleanup"].as_str(), Some("pending" | "unconfirmed"))
        || app["preview"]["status"] != "stopped" {return Err(Unsupported);}
    let text = match app.get("memories") {None => "", Some(value) => value.as_str().ok_or(Unsupported)?};
    if text.encode_utf16().count() > field.limit() {return Err(Unsupported);}
    Ok(Review {app:Sha256::digest(raw.as_bytes()).into(), selected: None, text:text.to_owned()})
}

fn review(
    db: &Connection,
    project: &str,
    task: Option<&str>,
    field: SavedGuidanceField,
) -> Result<Review> {
    current_schema(db)?;
    let (app_raw,project_raw,task_raw):(String,String,Option<String>)=db.query_row(
        "SELECT a.json,p.json,t.json FROM app a JOIN projects p ON p.id=?1 LEFT JOIN tasks t ON t.id=?2
         WHERE a.id=1 AND (?2 IS NULL OR t.id IS NOT NULL) AND length(CAST(a.json AS BLOB))<=?3
         AND length(CAST(p.json AS BLOB))<=?3 AND (t.id IS NULL OR length(CAST(t.json AS BLOB))<=?3)",
        params![project,task,MEMBERS_LIMIT],|row|Ok((row.get(0)?,row.get(1)?,row.get(2)?)))
        .optional()?.ok_or(Stale)?;
    let read = |s: &str| guidance_document(s);
    let app = read(&app_raw)?;
    let p = read(&project_raw)?;
    let t = task_raw
        .as_deref()
        .map(read)
        .transpose()?
        .unwrap_or(Value::Null);
    if app["activeProject"]["id"] != project
        || p["id"] != project
        || app["activeProject"] != p && !OrdinarySourceRoots::selected_project_matches(&app["activeProject"],&p)
        || app["task"]["id"].as_str() != task
        || t["id"].as_str() != task
        || task.is_some() && t["projectId"] != project
        || app["task"] != t
    {
        return Err(Stale);
    }
    let mut members = app["projects"]
        .as_array()
        .ok_or(Unsupported)?
        .iter()
        .enumerate()
        .filter(|(_, item)| item["id"] == project);
    let (member, chosen) = members.next().ok_or(Stale)?;
    if chosen != &p || members.next().is_some() {
        return Err(Stale);
    }
    let summaries = app["tasks"].as_array().ok_or(Unsupported)?;
    if let Some(task) = task {
        let mut selected = summaries.iter().filter(|s| s["id"] == task);
        let summary = selected.next().ok_or(Stale)?;
        if summary["projectId"] != project
            || summary["updatedAt"] != t["updatedAt"]
            || selected.next().is_some()
        {
            return Err(Stale);
        }
    }
    if app["busy"] != false
        || app["runtime"]["permissionVerified"] == true
        || !app["runtime"]["sessionId"].is_null()
        || matches!(
            app["runtime"]["cleanup"].as_str(),
            Some("pending" | "unconfirmed")
        )
        || app["preview"]["status"] != "stopped"
        || summaries.iter().any(|s| s["runtimeBusy"] == true)
        || t["archived"] == true
        || t["check"]["status"] == "running"
        || t["validationRun"]["status"] == "running"
        || t["goal"]["driver"]["armed"] == true
    {
        return Err(Unsupported);
    }
    let text = match field {
        SavedGuidanceField::Project if p["instructions"].is_null() => "",
        SavedGuidanceField::Project => p["instructions"].as_str().ok_or(Unsupported)?,
        SavedGuidanceField::Workspace if app.get("memories").is_none() => "",
        SavedGuidanceField::Workspace => app["memories"].as_str().ok_or(Unsupported)?,
    };
    if text.encode_utf16().count() > field.limit() {
        return Err(Unsupported);
    }
    Ok(Review {
        app: Sha256::digest(app_raw.as_bytes()).into(),
        selected: Some(GuidanceProject {
            digest: Sha256::digest(project_raw.as_bytes()).into(),
            root: p["root"].as_str().ok_or(Unsupported)?.to_owned(),
            member,
        }),
        text: text.to_owned(),
    })
}

pub struct OrdinarySavedGuidance {
    roots: OrdinarySourceRoots,
    workspace: Option<OrdinaryModelWorkspace>,
    project: Option<String>,
    task: Option<String>,
    field: SavedGuidanceField,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    basis: Review,
    uncertain: bool,
}
impl OrdinarySavedGuidance {
    pub fn open(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        field: SavedGuidanceField,
        deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project) || task.is_some_and(|t| !valid_id(t)) {return Err(Unsupported);}
        Self::open_selection(profile, Some(project), task, field, deadline)
    }
    pub fn open_empty_workspace(profile: Arc<OrdinaryProfile>, deadline: Instant) -> Result<Self> {
        Self::open_selection(profile, None, None, SavedGuidanceField::Workspace, deadline)
    }
    fn open_selection(profile: Arc<OrdinaryProfile>, project: Option<&str>, task: Option<&str>, field: SavedGuidanceField, deadline: Instant) -> Result<Self> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, basis) =
            read_closed_db(&roots, deadline, |db| read_guidance(db, project, task, field))?;
        let workspace = basis.selected.as_ref().map(|p|roots.hold_project_workspace(&p.root)).transpose()?;
        Ok(Self {
            roots,
            workspace,
            project: project.map(str::to_owned),
            task: task.map(str::to_owned),
            field,
            file,
            stamp,
            epoch,
            basis,
            uncertain: false,
        })
    }
    pub fn text(&self) -> &str {
        &self.basis.text
    }
    pub fn save(&mut self, text: &str, deadline: Instant) -> Result<()> {
        if self.uncertain {
            return Err(Unknown);
        }
        if text.encode_utf16().count() > self.field.limit() {
            return Err(Unsupported);
        }
        // Match ECMAScript String.prototype.trim, including BOM and excluding NEXT LINE.
        let text =
            text.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace());
        let verify = || -> Result<()> {
            self.roots.revalidate()?;
            if let Some(workspace) = &self.workspace {self.roots.check_project_workspace(workspace)?;}
            Ok(())
        };
        verify()?;
        let read = |db: &Connection| read_guidance(db, self.project.as_deref(), self.task.as_deref(), self.field);
        let commit = commit_closed(
            &self.roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                if read(db)? != self.basis {
                    return Err(Stale);
                }
                match self.field {
                    SavedGuidanceField::Project => {
                        let member_path = format!("$.projects[{}].instructions", self.basis.selected.as_ref().ok_or(Stale)?.member);
                        db.execute("UPDATE projects SET json=json_set(json,'$.instructions',?1) WHERE id=?2",params![text,self.project])?;
                        db.execute("UPDATE app SET json=json_set(json,'$.activeProject.instructions',?1,?2,?1,'$.error',NULL) WHERE id=1",params![text,member_path])?;
                    }
                    SavedGuidanceField::Workspace => {
                        db.execute("UPDATE app SET json=json_set(json,'$.memories',?1,'$.error',NULL) WHERE id=1",[text])?;
                    }
                }
                let after = read(db)?;
                if after.text != text {
                    return Err(Unsupported);
                }
                Ok(after)
            },
            verify,
        );
        if matches!(commit, Err(Unknown)) {
            self.uncertain = true;
        }
        let (expected, epoch) = commit?;
        self.uncertain = true;
        let (file, stamp, actual_epoch, actual) =
            read_closed_db(&self.roots, deadline, read).map_err(|_| Unknown)?;
        if file != self.file
            || actual_epoch != epoch
            || actual != expected
            || verify().is_err()
        {
            return Err(Unknown);
        }
        self.stamp = stamp;
        self.epoch = epoch;
        self.basis = actual;
        self.uncertain = false;
        Ok(())
    }
}

mod customize {include!("closed_customize.rs");}
pub use customize::{SavedCustomize,SavedSkills};
pub use customize::CliPluginInspection;
pub use customize::ProjectInstructionReview;
pub use customize::ProjectMcpReview;
pub use customize::{DiscoveryCatalog, DiscoveryRow, DiscoverySignIn, DiscoveryLogin, DiscoveryGrant};
pub(in crate::ordinary_profile::native) use customize::ProjectMcp;
pub use customize::{ServerAction, ServerDraft, ServerReview, ServerRow};
pub use customize::{PluginCapabilityAction, PluginCapabilityReview, PluginCapabilityRow};
pub use customize::{PluginChange, PreparedPlugin};
pub(in crate::ordinary_profile::native) use customize::{ApprovedServer, PluginInventory, SessionDecisions};
pub use customize::{PreparedSkill, SkillDraftSource};

#[cfg(test)]
mod guidance_unique_document_tests {
    use super::*;
    #[test]
    fn ambiguous_saved_guidance_is_rejected_instead_of_selecting_a_value() {
        assert!(guidance_document(r#"{"memories":"first","memories":"second"}"#).is_err());
        assert!(guidance_document(r#"{"project":{"instructions":"first","instructions":"second"}}"#).is_err());
        assert_eq!(guidance_document(r#"{"memories":"saved","future":{"kept":true}}"#).unwrap()["memories"], "saved");
    }
}
