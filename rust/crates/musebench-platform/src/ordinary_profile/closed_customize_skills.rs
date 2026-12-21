use super::*;
mod drafts {
    include!("closed_customize_skill_drafts.rs");
}
pub use drafts::{PreparedSkill, SkillDraftSource};

pub struct SavedSkill {
    change: Option<[u8; 32]>,
    pub id: String,
    pub name: String,
    pub title: String,
    pub description: String,
    pub scope: String,
    pub activation: &'static str,
    pub unavailable_reason: Option<&'static str>,
    pub startup_tokens: Option<u64>,
    pub invocation_tokens: Option<u64>,
    pub startup_bytes: Option<u64>,
    pub invocation_bytes: Option<u64>,
    pub diagnostics: usize,
}
pub struct SavedSkills {
    owner: Arc<()>,
    pub rows: Vec<SavedSkill>,
    pub omitted: usize,
    pub diagnostics:usize,
}
fn label(v: &Value, cap: usize) -> String {
    v.as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .map(|c| if c.is_ascii_control() { ' ' } else { c })
        .scan(0, |count, c| {
            *count += c.len_utf16();
            (*count <= cap).then_some(c)
        })
        .collect()
}
pub(super) fn id_ok(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= 200
        && b[0].is_ascii_alphanumeric()
        && b.iter()
            .all(|x| x.is_ascii_alphanumeric() || b"_:./-".contains(x))
        && !s.contains("..")
}
// Diagnostics may contain configuration values or paths. Count the original
// public records without retaining raw diagnostic strings for the desktop.
fn diagnostics(v:&Value)->usize{
    v.as_array().into_iter().flatten().take(20).filter(|item|{
        let source=if item.is_string(){*item}else if item["message"].as_str().is_some_and(|s|!s.is_empty()){&item["message"]}else{&item["code"]};
        !label(source,350).trim().is_empty()
    }).count()
}
fn count(v: &Value) -> Option<u64> {
    v.as_u64().filter(|v| *v <= 9_007_199_254_740_991)
}
// The native reader always lists with workspace trust off. Keep the
// classification, never a personal source path or a raw loader message.
fn unavailable(item: &Value, id: &str, activation: &str) -> Option<&'static str> {
    let foreign = [item["path"].as_str(), item["source"]["type"].as_str(), item["source"].as_str()]
        .into_iter().flatten().any(|s| s.split(['/', '\\']).any(|part|
            part.eq_ignore_ascii_case(".codex") || part.eq_ignore_ascii_case(".claude")));
    let namespace = id.split(':').next().unwrap_or_default();
    let scope = item["scope"].as_str().unwrap_or("");
    if activation == "off" || item["available"] == false || item["enabled"] == false {
        Some("Disabled or unavailable in Muse.")
    } else if scope == "project" {
        Some("This catalog was read with workspace trust off. Project skills cannot be selected.")
    } else if foreign || namespace.eq_ignore_ascii_case("codex") || namespace.eq_ignore_ascii_case("claude") {
        Some("Personal skills from other assistants are excluded from this connection.")
    } else if !matches!(scope, "bundled" | "built-in" | "user" | "plugin") {
        Some("The CLI did not report a supported skill source.")
    } else if !item["diagnostics"].is_null() && !item["diagnostics"].as_array().is_some_and(Vec::is_empty) {
        Some("Resolve the skill loader diagnostics before using this skill.")
    } else {
        None
    }
}
impl SavedCustomize {
    /// Revalidate the same reviewed chat and held workspace before using a
    /// catalog entry as a draft suggestion. This never starts a process.
    pub fn skill_scope_current(&self, until: Instant) -> bool {
        let Some(g) = self.guidance.as_ref() else { return false };
        let Some(workspace) = g.workspace.as_ref() else { return false };
        g.roots.check_project_workspace(workspace).is_ok()
            && read_closed_db(&g.roots, until, |db|
                review(db, g.project.as_deref().ok_or(Stale)?, g.task.as_deref(), g.field))
                .is_ok_and(|(_, _, epoch, basis)| epoch == g.epoch && basis == g.basis)
            && g.roots.check_project_workspace(workspace).is_ok() && Instant::now() < until
    }

    pub fn skills(
        &self,
        image: &crate::windows_services::VerifiedMuseExecutable,
        selection: &str,
        until: Instant,
    ) -> Result<SavedSkills> {
        let fresh=||match &self.guidance{
            Some(_)=>self.skill_scope_current(until),
            None=>self.roots.revalidate().is_ok() && Instant::now() < until
        };
        if !fresh()||until.saturating_duration_since(Instant::now())>Duration::from_secs(30){return Err(Stale);}
        let env=self.roots.cli_environment()?;
        let workspace=self.guidance.as_ref().map(|g|g.workspace.as_ref().map(|w|w.cwd.as_path()).ok_or(Stale)).transpose()?;
        let bytes=crate::process::skill_inventory(image,selection,&env,workspace,until,||match &self.guidance{
            Some(g)=>g.workspace.as_ref().is_some_and(|w|g.roots.check_project_workspace(w).is_ok())&&g.roots.handles.code_write_epoch.load(Ordering::Acquire)==g.epoch,
            None=>self.roots.revalidate().is_ok()
        });
        // A failed inventory can coincide with the reviewed scope changing.
        // Recheck it before reporting an unsupported inventory.
        if !fresh(){return Err(Stale);}
        let bytes=bytes.map_err(|_|Unsupported)?;
        let items = bytes["skills"].as_array().ok_or(Unsupported)?;
        let mut seen = BTreeMap::new();
        let mut duplicate = BTreeSet::new();
        let mut rows = Vec::new();
        for item in items {
            let Some(id) = item["id"].as_str().filter(|id| id_ok(id)) else {
                continue;
            };
            if seen.contains_key(id) {
                duplicate.insert(id);
                continue;
            }
            if rows.len() >= 500 {
                continue;
            }
            seen.insert(id, rows.len());
            let preferred = |keys: &[&str], cap| {
                keys.iter()
                    .find_map(|k| {
                        item[*k]
                            .as_str()
                            .filter(|v| !v.is_empty())
                            .map(|_| label(&item[*k], cap))
                    })
                    .unwrap_or_default()
            };
            let activation = match item["activation"].as_str() {
                Some("on") => "on",
                Some("user-only" | "user-invocable-only") => "user-only",
                _ => "off",
            };
            let mut scope = label(&item["scope"], 30);
            if scope == "bundled" {
                scope = "built-in".into();
            }
            rows.push(SavedSkill {
                change: changes::signature(item, id),
                id: id.into(),
                name: preferred(&["name", "id"], 200),
                title: preferred(&["display_name", "name", "id"], 200),
                description: preferred(&["short_description", "description"], 800),
                scope,
                diagnostics:diagnostics(&item["diagnostics"]),
                activation,
                unavailable_reason: unavailable(item, id, activation),
                startup_tokens: count(&item["context_cost"]["startup_estimated_tokens"]),
                invocation_tokens: count(&item["context_cost"]["invoke_estimated_tokens"]),
                startup_bytes: count(&item["context_cost"]["startup_bytes"]),
                invocation_bytes: count(&item["context_cost"]["invoke_bytes"]),
            });
        }
        for id in duplicate {
            rows[seen[id]].change = None;
            rows[seen[id]].unavailable_reason = Some("The CLI reported more than one skill with this ID.");
        }
        Ok(SavedSkills {
            owner: self.skill_owner.clone(),
            omitted: items.len() - rows.len(),
            diagnostics:diagnostics(&bytes["diagnostics"]),
            rows,
        })
    }
}
