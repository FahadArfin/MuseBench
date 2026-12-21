use super::*;
use musebench_core::work::{
    json::js_stringify,
    legacy_artifact::{Artifact, MAX_BYTES},
};
struct HeldArtifact {
    artifact: Artifact,
    _manifest: HeldBytes,
    _cache: HeldBytes,
    _workspace: Option<HeldBytes>,
    _projects: Workspaces,
}
include!("closed_work_export_selected.rs");
include!("closed_work_legacy_output.rs");

impl OrdinaryWorkLibrary {
    /// Return the same last verified preview as the original closed service. Hold its
    /// manifest, controller association, cache and optional workspace source together.
    pub fn legacy_artifact(&mut self, id: &str) -> Result<Artifact, ProfileError> {
        let held = self.held_legacy(id)?;
        self.viewed = None;
        let bytes=js_stringify(held.artifact.value()).map_err(|_|ProfileError::InvalidRequest)?;
        self.legacy_selection=Some((id.into(),Sha256::digest(bytes.as_bytes()).into()));
        Ok(held.artifact)
    }
    pub(super) fn pinned_legacy_selection(&self,id:&str,digest:[u8;32])->Result<(Artifact,HeldBytes,Option<HeldBytes>),WorkSaveError>{
        if self.write_unknown{return Err(WorkSaveError::Unknown);}
        if !self.legacy_selection.as_ref().is_some_and(|(item,hash)|item==id&&*hash==digest){return Err(WorkSaveError::Rejected);}
        let h=self.held_legacy(id)?;
        let bytes=js_stringify(h.artifact.value()).map_err(|_|WorkSaveError::Rejected)?;
        if <[u8;32]>::from(Sha256::digest(bytes.as_bytes()))!=digest{return Err(WorkSaveError::Rejected);}
        Ok((h.artifact,h._cache,h._workspace))
    }
    fn held_legacy(&self, id: &str) -> Result<HeldArtifact, ProfileError> {
        let catalog = self.catalog.as_ref().ok_or(ProfileError::InvalidRequest)?;
        let item = catalog
            .issued
            .get(id)
            .filter(|row| row.document_revision.is_none())
            .ok_or(ProfileError::InvalidRequest)?;
        let file = self.manifest_file()?.ok_or(ProfileError::IdentityChanged)?;
        if <[u8; 32]>::from(Sha256::digest(&file.bytes)) != catalog.hash {
            return Err(ProfileError::IdentityChanged);
        }
        let manifest = saved_library::manifest(&file.bytes).ok_or(ProfileError::InvalidRequest)?;
        let workspaces = self.check_controller(&manifest)?;
        if workspaces.projects.get(&item.project_id) != Some(&format!("work-{id}")) {
            return Err(ProfileError::IdentityChanged);
        }
        let cache = self.file(&format!("work/artifacts/{id}.json"), MAX_BYTES)?;
        let artifact =
            Artifact::from_bytes(&cache.bytes).map_err(|_| ProfileError::InvalidRequest)?;
        if artifact.kind() != item.kind {
            return Err(ProfileError::IdentityChanged);
        }
        let source = match self.root_file(
            MigrationRoot::NewProjects,
            &format!("musebench-native-workspaces/work-{id}/work-artifact.json"),
            MAX_BYTES,
        ) {
            Ok(file) => Some(file),
            Err(ProfileError::MissingEntry) => None,
            Err(err) => return Err(err),
        };
        if let Some(source) = &source {
            let saved =
                Artifact::from_bytes(&source.bytes).map_err(|_| ProfileError::InvalidRequest)?;
            let canonical =
                |a: &Artifact| js_stringify(a.value()).map_err(|_| ProfileError::InvalidRequest);
            // A different workspace draft needs the original refresh/write transaction.
            if canonical(&saved)? != canonical(&artifact)? {
                return Err(ProfileError::IdentityChanged);
            }
        }
        self.roots.revalidate()?;
        Ok(HeldArtifact {
            artifact,
            _manifest: file,
            _cache: cache,
            _workspace: source,
            _projects: workspaces,
        })
    }
    pub fn export_legacy(
        &self,
        id: &str,
        reviewed: [u8; 32],
        format: musebench_core::work::legacy_export::Format,
        _package: &WorkPackage,
    ) -> Result<(PathBuf, usize), WorkSaveError> {
        self.export_reviewed_legacy(id, reviewed, format)
    }
    pub(in super::super) fn export_reviewed_legacy(
        &self,
        id: &str,
        reviewed: [u8; 32],
        format: musebench_core::work::legacy_export::Format,
    ) -> Result<(PathBuf, usize), WorkSaveError> {
        let (_held,text)=self.render_legacy(id,reviewed,format)?;
        self.publish_workspace_text(format.extension(),&text)
    }
    fn render_legacy(&self,id:&str,reviewed:[u8;32],format:musebench_core::work::legacy_export::Format)->Result<(HeldArtifact,String),WorkSaveError>{
        if self.write_unknown {
            return Err(WorkSaveError::Unknown);
        }
        let held = self.held_legacy(id)?;
        let bytes = js_stringify(held.artifact.value()).map_err(|_| WorkSaveError::Rejected)?;
        if <[u8; 32]>::from(Sha256::digest(bytes.as_bytes())) != reviewed {
            return Err(WorkSaveError::Rejected);
        }
        let text = format.render(&held.artifact);
        Ok((held,text))
    }
}
