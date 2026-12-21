// Combined project MCP review. The source overlay is an input to the
// official CLI. Do not copy it into the profile or reinterpret it as an
// independent per-server grant.
use super::*;
use crate::ordinary_profile::native::ordinary_exec_config::{
    McpImage, project_env, project_scope::ProjectScope,
};

const GROUP: &str = "projectMcp";

pub(in crate::ordinary_profile::native) struct ProjectMcp {
    scope: ProjectScope,
    revision: String,
    environment: [u8;32],
    descriptions: Vec<String>,
    images: Vec<McpImage>,
}

impl ProjectMcp {
    fn capture(
        roots: &OrdinarySourceRoots,
        workspace: &OrdinaryModelWorkspace,
        personal: Option<&[u8]>,
        expected: Option<&str>,
        until: Instant,
    ) -> Result<Self> {
        if !cfg!(feature = "standalone-image") || roots.work_controller.is_some() || Instant::now() >= until {
            return Err(Unsupported);
        }
        let scope = ProjectScope::read(roots, workspace, until)?;
        if scope.sources().is_empty() { return Err(Unsupported); }
        let mut remaining = 2 * LIMIT - personal.map_or(0, |b| b.len().min(2 * LIMIT));
        for (_, source) in scope.sources() {
            remaining = remaining.checked_sub(source.len()).ok_or(Unsupported)?;
        }
        let home = normalized_path(&roots.handles.directories[3].file, 0)?;
        let home = home.strip_prefix(r"\\?\").ok_or(Unsupported)?;
        let path = format!(r"{}\.config\muse\settings.json", home.trim_end_matches('\\'));
        let prepared = project_model::prepare(
            scope.root(), scope.boundary(), &scope.marker(), personal.map(|s| (path.as_str(), s)),
            scope.sources(), scope.instructions(),
        )?;
        let binding = project_env::binding(roots)?;
        let model = prepared.finish(|key| binding.get(key))?;
        if !model.present || expected.is_some_and(|r| r != model.revision) {
            return Err(Stale);
        }
        let mut descriptions = project_display::describe(&model)?;
        if descriptions.is_empty() { return Err(Unsupported); }
        let mut images = Vec::new();
        let mut local = 0;
        let mut enabled = 0;
        for server in &model.servers {
            let definition = server.simple_definition().ok_or(Unsupported)?;
            if !server.enabled { continue; }
            enabled += 1;
            if enabled > 32 { return Err(Unsupported); }
            if let Some(command) = definition.get("command").and_then(Value::as_str) {
                if server.cwd.as_deref().is_some_and(|path| !McpImage::cwd_in_project(path, scope.root())) {
                    return Err(Unsupported);
                }
                local += 1;
                if local > 8 { return Err(Unsupported); }
                // Do not even open the target of an unapproved project path.
                // Resolve after the exact project grant and show the pinned
                // executable digest at the separate connection review.
                if expected.is_some() {
                    if Instant::now() >= until { return Err(Stale); }
                    let image = McpImage::for_server(command, server.cwd.as_deref(), workspace)?;
                    descriptions.push(format!("{} · executable SHA-256 {}", server.name, image.sha256()));
                    images.push(image);
                }
            }
        }
        if local != 0 && expected.is_none() {
            descriptions.push("Local servers run programs as your Windows user. Executables are verified separately before connecting.".into());
        }
        scope.current(roots, workspace, until)?;
        Ok(Self { scope, revision: model.revision, environment: binding.stamp(), images, descriptions })
    }

    pub(in crate::ordinary_profile::native) fn for_session(
        roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace,
        personal: Option<&[u8]>, expected: &str, until: Instant,
    ) -> Result<Self> {
        Self::capture(roots, workspace, personal, Some(expected), until)
    }

    pub(in crate::ordinary_profile::native) fn current(
        &self, roots: &OrdinarySourceRoots, workspace: &OrdinaryModelWorkspace, until: Instant,
    ) -> std::result::Result<(), ProfileError> {
        self.scope.current(roots, workspace, until)?;
        if self.images.iter().any(|image| !image.current()) || Instant::now() >= until {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(())
    }

    pub(in crate::ordinary_profile::native) fn covers(&self, parent: &File) -> bool { self.scope.covers(parent) }
    pub(in crate::ordinary_profile::native) fn environment(&self) -> [u8;32] { self.environment }
    pub(in crate::ordinary_profile::native) fn local(&self) -> bool { !self.images.is_empty() }
    pub(in crate::ordinary_profile::native) fn files(&self) -> &[(String, String)] { self.scope.instructions() }
    pub(in crate::ordinary_profile::native) fn revision(&self) -> &str { &self.revision }
    pub(in crate::ordinary_profile::native) fn descriptions(&self) -> &[String] { &self.descriptions }
}

pub struct ProjectMcpReview {
    capture: ProjectMcp,
    selection: Selection,
    owner: Arc<()>,
    source: SourceStamp,
    reviewed: bool,
}

impl ProjectMcpReview {
    pub fn root(&self) -> &str { self.capture.scope.root() }
    pub fn revision(&self) -> &str { self.capture.revision() }
    pub fn descriptions(&self) -> &[String] { self.capture.descriptions() }
    pub fn files(&self) -> &[(String,String)] { self.capture.files() }
    pub fn reviewed(&self) -> bool { self.reviewed }

    pub(super) fn includes_overlay(&self, file: &File) -> Result<bool> {
        let canonical = normalized_path(file, 0)?;
        let path = canonical.strip_prefix(r"\\?\").ok_or(Unsupported)?;
        Ok(self.capture.scope.sources().iter().any(|(source, _)| same_path(source, path)))
    }

    pub(super) fn current(&self, owner: &SavedCustomize, until: Instant) -> Result<()> {
        let g = owner.guidance.as_ref().ok_or(Stale)?;
        if !Arc::ptr_eq(&self.owner, &owner.skill_owner) || owner.uncertain
            || self.root() != project_key(g)? || Instant::now() >= until
            || project_env::binding(&owner.roots)?.stamp() != self.capture.environment()
        { return Err(Stale); }
        self.capture.current(&owner.roots, g.workspace.as_ref().ok_or(Stale)?, until)?;
        Ok(())
    }
}

impl SavedCustomize {
    pub fn review_project_mcp(&self, until: Instant) -> Result<ProjectMcpReview> {
        if self.uncertain { return Err(Unknown); }
        let g = self.guidance.as_ref().ok_or(Unsupported)?;
        let workspace = g.workspace.as_ref().ok_or(Stale)?;
        let source = Snapshot::read_for(self, until, Scope::ProjectMcp)?;
        if source.reviews.as_ref().map(|s| s.stamp.0) != self.slot_identity
            || source.reviews.as_ref().map(|s| s.stamp.1) != self.slot { return Err(Stale); }
        let capture = ProjectMcp::capture(&self.roots, workspace,
            source.settings.as_ref().map(|s| s.bytes.as_slice()), None, until)?;
        self.server_scope(until, |selection| {
            let reviewed = project_instructions::approved(source.reviews(), project_key(g)?, capture.revision(), GROUP)?;
            let review = ProjectMcpReview {
                capture, reviewed, source: source.stamp(), owner: self.skill_owner.clone(), selection: selection.clone(),
            };
            review.current(self, until)?;
            source.unchanged(self, selection, until)?;
            Ok(review)
        })
    }

    pub fn approve_project_mcp(&mut self, review: ProjectMcpReview, until: Instant) -> Result<()> {
        if self.uncertain || review.reviewed || !Arc::ptr_eq(&review.owner, &self.skill_owner)
            || review.descriptions().is_empty() { return Err(Stale); }
        let _exclusive = exec_turn::offline_slot(&self.roots)?;
        let mut publishing = false;
        let result = self.server_scope(until, |selection| {
            if *selection != review.selection { return Err(Stale); }
            let mut data = Snapshot::read_for(self, until, Scope::ProjectMcp)?;
            if data.stamp() != review.source { return Err(Stale); }
            review.current(self, until)?;
            let reviews = project_instructions::publish_bytes(data.reviews(), review.root(), review.revision(), GROUP)?;
            data.apply(self, selection, Update { reviews: Some(reviews), settings: None }, until,
                &mut publishing, || review.current(self, until))?;
            if !project_instructions::approved(data.reviews(), review.root(), review.revision(), GROUP)? {
                return Err(Unknown);
            }
            Ok(data.reviews.as_ref().map(|s| s.stamp))
        });
        self.finish_profile_change(result, publishing)?;
        self.mcp_record = true;
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn overlay_path_uses_windows_case_comparison() {
    assert!(same_path(r"C:\Données\mcp.json", r"c:\DONNÉES\mcp.json"));
    assert!(!same_path(r"C:\Données\mcp.json", r"C:\Données\other.json"));
}
