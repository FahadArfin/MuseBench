// The shared CLI inventory and the project instruction grant have different
// lifetimes. This module changes only projects[exact canonical root].
use super::*;
use crate::ordinary_profile::native::ordinary_exec_config::instructions::InstructionFiles;

pub struct ProjectInstructionReview {
    root: String,
    files: InstructionFiles,
    reviewed: bool,
    selection: Selection,
    owner: Arc<()>,
    source: SourceStamp,
}

impl ProjectInstructionReview {
    pub fn files(&self) -> &[(String, String)] { self.files.files() }
    pub fn root(&self) -> &str { &self.root }
    pub fn fingerprint(&self) -> &str { self.files.fingerprint() }
    pub fn reviewed(&self) -> bool { self.reviewed }

    fn current(&self, owner: &SavedCustomize, until: Instant) -> Result<()> {
        let guidance = owner.guidance.as_ref().ok_or(Stale)?;
        if !Arc::ptr_eq(&self.owner, &owner.skill_owner) || project_key(guidance)? != self.root
            || owner.uncertain || Instant::now() >= until { return Err(Stale); }
        let workspace = guidance.workspace.as_ref().ok_or(Stale)?;
        self.files.current(&owner.roots, workspace, until).map_err(|_| Stale)
    }
}

fn records<'a>(bytes: &'a [u8], root: &str, group: &'static str) -> Result<Members<'a>> {
    let top = map(checked(bytes)?)?;
    if !top.get("version").is_some_and(version) || !top.contains_key("mcp") { return Err(Unsupported); }
    map(top["mcp"].get())?;
    // Never join workspace instruction access and a project MCP grant.
    if let Some(grants) = top.get("projectMcp").filter(|_| group == "projects") {
        if map(grants.get())?.keys().any(|other| same_path(other, root)) { return Err(Unsupported); }
    }
    let saved = top.get(group).map(|v| map(v.get())).transpose()?.unwrap_or_default();
    if saved.keys().any(|other| other != root && same_path(other, root)) { return Err(Unsupported); }
    Ok(saved)
}

pub(super) fn approved(bytes: &[u8], root: &str, fingerprint: &str, group: &'static str) -> Result<bool> {
    let saved = records(bytes, root, group)?;
    let Some(raw) = saved.get(root) else { return Ok(false); };
    let previous: String = serde_json::from_str(raw.get()).map_err(|_| Unsupported)?;
    if previous.len() != 64 || !previous.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(Unsupported);
    }
    Ok(previous == fingerprint)
}

fn unchanged_except(before: &Members<'_>, after: &Members<'_>, key: &str) -> Result<()> {
    if before.iter().any(|(k,v)| k != key && after.get(k).map(|s| s.get()) != Some(v.get()))
        || after.keys().any(|k| k != key && !before.contains_key(k))
    { return Err(Unsupported); }
    Ok(())
}

pub(super) fn publish_bytes(bytes: &[u8], root: &str, fingerprint: &str, group: &'static str) -> Result<Zeroizing<Vec<u8>>> {
    if !matches!(group, "projects" | "projectMcp") { return Err(Unsupported); }
    let top = map(checked(bytes)?)?;
    let original = records(bytes, root, group)?;
    let output = if let Some(projects) = top.get(group) {
        let digest = serde_json::to_vec(fingerprint).map_err(|_| Unsupported)?;
        patch(bytes, projects.get(), root, Some(&digest))?
    } else {
        let new = serde_json::to_vec(&BTreeMap::from([(root, fingerprint)])).map_err(|_| Unsupported)?;
        patch(bytes, checked(bytes)?, group, Some(&new))?
    };
    unchanged_except(&top, &map(checked(&output)?)?, group)?;
    unchanged_except(&original, &records(&output, root, group)?, root)?;
    if !approved(&output, root, fingerprint, group)? { return Err(Unsupported); }
    Ok(output)
}

impl SavedCustomize {
    pub fn review_project_instructions(&self, until: Instant) -> Result<ProjectInstructionReview> {
        if !cfg!(feature = "standalone-image") || self.uncertain || self.mcp_record { return Err(Unsupported); }
        let guidance = self.guidance.as_ref().ok_or(Stale)?;
        let workspace = guidance.workspace.as_ref().ok_or(Stale)?;
        let root = project_key(guidance)?.to_owned();
        let files = InstructionFiles::read(&self.roots, workspace, until)?;
        self.server_scope(until, |selection| {
            let data = Snapshot::read_for(self, until, Scope::ProjectInstructions)?;
            if data.reviews.as_ref().map(|s| s.stamp.0) != self.slot_identity
                || data.reviews.as_ref().map(|s| s.stamp.1) != self.slot { return Err(Stale); }
            let reviewed = approved(data.reviews(), &root, files.fingerprint(), "projects")?;
            let review = ProjectInstructionReview {
                root, files, reviewed, selection: selection.clone(), source: data.stamp(),
                owner: self.skill_owner.clone(),
            };
            review.current(self, until)?;
            data.unchanged(self, selection, until)?;
            Ok(review)
        })
    }

    pub fn approve_project_instructions(&mut self, review: ProjectInstructionReview, until: Instant) -> Result<()> {
        if !cfg!(feature = "standalone-image") || self.uncertain || self.mcp_record || review.reviewed
            || review.files().is_empty() || !Arc::ptr_eq(&review.owner, &self.skill_owner)
        { return Err(Unsupported); }
        let _exclusive = exec_turn::offline_slot(&self.roots)?;
        let mut publishing = false;
        let result = self.server_scope(until, |selection| {
            if *selection != review.selection { return Err(Stale); }
            let mut data = Snapshot::read_for(self, until, Scope::ProjectInstructions)?;
            if data.stamp() != review.source { return Err(Stale); }
            review.current(self, until)?;
            let bytes = publish_bytes(data.reviews(), review.root(), review.fingerprint(), "projects")?;
            let update = Update { settings: None, reviews: Some(bytes) };
            data.apply(self, selection, update, until, &mut publishing, || review.current(self, until))?;
            if !approved(data.reviews(), review.root(), review.fingerprint(), "projects")? { return Err(Unknown); }
            Ok(data.reviews.as_ref().map(|s| s.stamp))
        });
        self.finish_profile_change(result, publishing)?;
        self.project_record = true;
        Ok(())
    }
}
