use super::*;
use musebench_core::work::{
    business::Choice, legacy_artifact::Artifact, legacy_artifact_methods::demo,
};
use serde_json::Value;
impl OrdinaryWorkLibrary {
    pub fn create_business_work(
        &mut self,
        _package: &WorkPackage,
        choice: &Choice,
    ) -> Result<(String, String, String)> {
        self.create_business_choice(choice)
    }
    pub(in super::super::super) fn create_business_choice(
        &mut self,
        choice: &Choice,
    ) -> Result<(String, String, String)> {
        let entry = choice.resolve().ok_or(WorkSaveError::Rejected)?;
        if musebench_core::work::error::utf16_prefix(&entry.brief, 100).is_none() {
            return Err(WorkSaveError::Compatibility);
        }
        let prefs = crate::ordinary_profile::SavedAppearance::read(self.roots.profile.clone())
            .map_err(|_| WorkSaveError::Compatibility)?;
        let artifact = if entry.sample {
            let sample = demo(
                &Value::from(entry.kind.as_str()),
                Some(&Value::from(entry.team.as_str())),
            )
            .map_err(|_| WorkSaveError::Rejected)?;
            Some(Artifact::from_value(&sample).map_err(|_| WorkSaveError::Rejected)?)
        } else {
            None
        };
        let receipt = self.create_draft(
            Draft::Business {
                entry: &entry,
                artifact: artifact.as_ref(),
                options: &prefs.value.chat_defaults,
                deadline: Instant::now() + Duration::from_secs(30),
            },
            &entry.title,
        )?;
        Ok((receipt.item_id, entry.title, entry.kind))
    }
    /// Read the original saved task associated with an issued v1 Work item.
    pub fn legacy_item_title(&self, id: &str) -> std::result::Result<&str, ProfileError> {
        self.catalog
            .as_ref()
            .and_then(|c| c.issued.get(id))
            .filter(|r| r.document_revision.is_none())
            .map(|r| r.title.as_str())
            .ok_or(ProfileError::InvalidRequest)
    }
    pub fn legacy_request(&self, id: &str) -> std::result::Result<String, ProfileError> {
        self.reviewed_business_request(id, false)
    }
    pub fn pending_work_request(&self, id: &str) -> std::result::Result<String, ProfileError> {
        self.reviewed_business_request(id, true)
    }
    fn reviewed_business_request(
        &self,
        id: &str,
        pending: bool,
    ) -> std::result::Result<String, ProfileError> {
        let catalog = self.catalog.as_ref().ok_or(ProfileError::InvalidRequest)?;
        let row = catalog
            .issued
            .get(id)
            .filter(|r| r.document_revision.is_none())
            .ok_or(ProfileError::InvalidRequest)?;
        let file = self.manifest_file()?.ok_or(ProfileError::IdentityChanged)?;
        if <[u8; 32]>::from(Sha256::digest(&file.bytes)) != catalog.hash {
            return Err(ProfileError::IdentityChanged);
        }
        let manifest = saved_library::manifest(&file.bytes).ok_or(ProfileError::InvalidRequest)?;
        let raw: Value =
            serde_json::from_slice(&file.bytes).map_err(|_| ProfileError::InvalidRequest)?;
        let record = raw["items"]
            .as_array()
            .and_then(|a| a.iter().find(|v| v["item"]["id"] == id))
            .ok_or(ProfileError::InvalidRequest)?;
        let task = record["item"]["taskId"]
            .as_str()
            .ok_or(ProfileError::InvalidRequest)?;
        let held = self.check_controller_task(&manifest, Some((task, &row.project_id)))?;
        if held.projects.get(&row.project_id) != Some(&format!("work-{id}")) {
            return Err(ProfileError::IdentityChanged);
        }
        if pending {
            if row.demo || record.get("artifactUpdatedAt") != Some(&Value::Null) {
                return Err(ProfileError::IdentityChanged);
            }
            let cache = self.file(&format!("work/artifacts/{id}.json"), 0);
            let source = self.root_file(
                MigrationRoot::NewProjects,
                &format!("musebench-native-workspaces/work-{id}/work-artifact.json"),
                0,
            );
            if !matches!(cache, Err(ProfileError::MissingEntry))
                || !matches!(source, Err(ProfileError::MissingEntry))
            {
                return Err(ProfileError::IdentityChanged);
            }
        }
        self.roots.revalidate()?;
        held.request.ok_or(ProfileError::MissingEntry)
    }
}
