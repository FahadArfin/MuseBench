use super::super::work_publication::{DestinationBefore, WorkPublicationPhase};
use super::*;
use musebench_core::work::json::js_stringify;
use serde_json::Value;
use std::time::Instant;
use WorkSaveError::{Compatibility, Rejected, Unknown};
type Result<T> = std::result::Result<T, WorkSaveError>;

// Contention must return promptly to the background caller. In particular,
// never wait for the writer while another operation is waiting for a display
// checkpoint. A poisoned lock is also an uncertain state.
fn try_scope_lock<T>(mutex: &std::sync::Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>> {
    mutex.try_lock().map_err(|_| Unknown)
}

#[cfg(test)]
#[test]
fn work_display_scope_contention_returns_without_waiting() {
    let mutex = std::sync::Mutex::new(7);
    let held = try_scope_lock(&mutex).unwrap();
    assert!(matches!(try_scope_lock(&mutex), Err(Unknown)));
    drop(held);
    assert_eq!(*try_scope_lock(&mutex).unwrap(), 7);
}
fn composer_error(error: super::super::closed_code_composer::ColdComposerError) -> WorkSaveError {
    match error {
        super::super::closed_code_composer::ColdComposerError::Unknown => Unknown,
        _ => Rejected,
    }
}
#[cfg(test)]
#[test]
fn composer_unknown_outcome_is_not_reported_as_rejected() {
    use super::super::closed_code_composer::ColdComposerError;
    assert_eq!(composer_error(ColdComposerError::Unknown), Unknown);
    assert_eq!(composer_error(ColdComposerError::Stale), Rejected);
    assert_eq!(composer_error(ColdComposerError::Unsupported), Rejected);
}

fn manifest_bytes(roots: &OrdinarySourceRoots) -> Result<HeldBytes> {
    OrdinaryWorkLibrary::from_roots(roots.clone())
        .manifest_file()?
        .ok_or(Rejected)
}
fn row<'a>(value: &'a mut Value, item: &str) -> Result<&'a mut Value> {
    let mut rows = value["items"]
        .as_array_mut()
        .ok_or(Compatibility)?
        .iter_mut()
        .filter(|r| r["item"]["id"] == item);
    let row = rows.next().ok_or(Rejected)?;
    if rows.next().is_some()
        || !row["item"]["documentVersion"].is_null() && row["item"]["documentVersion"] != 1
    {
        return Err(Rejected);
    }
    Ok(row)
}
fn replace_manifest(
    roots: &OrdinarySourceRoots,
    scope: &WorkControllerScope,
    file: HeldBytes,
    output: &[u8],
) -> Result<()> {
    saved_library::manifest(output).ok_or(Compatibility)?;
    let before = DestinationBefore::Present {
        identity: file_identity(&file._file)?,
        bytes: file.bytes.len() as u64,
        sha256: Sha256::digest(&file.bytes).into(),
    };
    let mut lease = try_scope_lock(&scope.writer)?;
    let stage = save::Staged::new(&lease, WorkPublicationPhase::Manifest, output)?;
    drop(file);
    if let Err(error) = stage.publish(&mut lease, 0, before) {
        stage.discard(&lease);
        return Err(error);
    }
    // Publication already occurred. A failed readback cannot be reported as
    // a clean rejection: the caller must inspect the saved state before retry.
    let verified = manifest_bytes(roots).is_ok_and(|current| current.bytes == output);
    if !verified {
        lease.fence_unknown();
        return Err(Unknown);
    }
    lease.confirm_verified_publication().map_err(|_| Unknown)
}
pub(in super::super) fn publish_display(
    roots: &OrdinarySourceRoots,
    scope: &WorkControllerScope,
    prompt: &str,
) -> Result<()> {
    save_display(roots, scope, prompt, &scope.display, false)
}
pub(in super::super) fn recover_display(
    roots: &OrdinarySourceRoots,
    scope: &WorkControllerScope,
    prompt: &str,
    display: &str,
) -> Result<()> {
    save_display(roots, scope, prompt, display, true)
}
fn save_display(
    roots: &OrdinarySourceRoots,
    scope: &WorkControllerScope,
    prompt: &str,
    display: &str,
    recovering: bool,
) -> Result<()> {
    let file = manifest_bytes(roots)?;
    if <[u8; 32]>::from(Sha256::digest(&file.bytes)) != scope.manifest {
        return Err(Rejected);
    }
    let mut value: Value = serde_json::from_slice(&file.bytes).map_err(|_| Compatibility)?;
    if value["activeId"] != scope.item {
        return Err(Rejected);
    }
    let r = row(&mut value, &scope.item)?;
    if r["prompts"].is_null() {
        r["prompts"] = serde_json::json!({})
    }
    let map = r["prompts"].as_object_mut().ok_or(Compatibility)?;
    if let Some(existing) = map.get(prompt) {
        return if recovering && existing.as_str() == Some(display) {
            Ok(())
        } else {
            Err(Rejected)
        };
    }
    map.insert(prompt.into(), Value::String(display.to_owned()));
    while map.len() > 150 {
        let first = map.keys().next().ok_or(Rejected)?.clone();
        map.shift_remove(&first);
    }
    r["item"]["updatedAt"] = save::utc().into();
    let output = js_stringify(&value)
        .map_err(|_| Compatibility)?
        .into_bytes();
    let prior = file.bytes.clone();
    // Reserve the checkpoint before publication. A contended checkpoint must
    // never turn a completed publication into an untracked write.
    let mut checkpoint = try_scope_lock(&scope.updated_manifest)?;
    replace_manifest(roots, scope, file, &output)?;
    *checkpoint = Some((prior, Sha256::digest(&output).into()));
    Ok(())
}
pub(in super::super) fn undo_unsubmitted(roots: &OrdinarySourceRoots) -> Result<()> {
    let scope = roots.work_controller.as_ref().ok_or(Rejected)?;
    let mut before = try_scope_lock(&scope.updated_manifest)?;
    let (bytes, hash) = before.as_ref().ok_or(Rejected)?;
    let file = manifest_bytes(roots)?;
    if <[u8; 32]>::from(Sha256::digest(&file.bytes)) != *hash {
        return Err(Unknown);
    }
    replace_manifest(roots, scope, file, bytes)?;
    *before = None;
    Ok(())
}
impl OrdinaryWorkLibrary {
    pub fn select_legacy_request(
        &mut self,
        workspace: &LegacySourceWorkspace,
        deadline: Instant,
    ) -> Result<LegacySourceWorkspace> {
        let read = self.legacy_source_workspace(&workspace.id)?;
        if read.review != *workspace {
            return Err(Rejected);
        }
        let previous = read.manifest["activeId"]
            .as_str()
            .map(|id| {
                let item = read.manifest["items"]
                    .as_array()
                    .and_then(|rows| rows.iter().find(|r| r["item"]["id"] == id))
                    .map(|r| &r["item"])
                    .ok_or(Rejected)?;
                Ok::<_, WorkSaveError>((
                    item["projectId"].as_str().ok_or(Rejected)?.to_owned(),
                    item["taskId"].as_str().ok_or(Rejected)?.to_owned(),
                ))
            })
            .transpose()?;
        let roots = self
            .roots
            .bind_work_controller(&workspace.id, "", workspace.catalog)?;
        let mut document = read.manifest.clone();
        drop(read);
        let file = manifest_bytes(&roots)?;
        if <[u8; 32]>::from(Sha256::digest(&file.bytes)) != workspace.catalog {
            return Err(Rejected);
        }
        super::super::closed_code_composer::OrdinarySavedNavigation::select_work_task(
            &roots,
            previous.as_ref().map(|(p, t)| (p.as_str(), t.as_str())),
            &workspace.project_id,
            &workspace.task_id,
            deadline,
        )
        .map_err(composer_error)?;
        if document["activeId"] != workspace.id {
            document["activeId"] = Value::String(workspace.id.clone());
            let bytes = js_stringify(&document)
                .map_err(|_| Unknown)?
                .into_bytes();
            let scope = roots.work_controller.as_ref().ok_or(Unknown)?;
            replace_manifest(&roots, scope, file, &bytes).map_err(|_| Unknown)?;
            let item = row(&mut document, &workspace.id).map_err(|_| Unknown)?["item"].clone();
            self.update_legacy_catalog(&workspace.id, &bytes, &item).map_err(|_| Unknown)?;
        }
        drop(roots);
        self.legacy_sources(&workspace.id).map_err(|_| Unknown)
    }
    pub(crate) fn sync_work_display(&mut self, roots: &OrdinarySourceRoots) -> Result<()> {
        let scope = roots.work_controller.as_ref().ok_or(Rejected)?;
        let written = try_scope_lock(&scope.updated_manifest)?;
        let Some((_, after)) = written.as_ref() else {
            return Ok(());
        };
        if self.catalog.as_ref().ok_or(Unknown)?.hash != scope.manifest {
            return Err(Unknown);
        }
        // updated_manifest exists only after publication; any failed refresh
        // leaves the local catalog uncertain even if its cause looks like a rejection.
        let file = manifest_bytes(roots).map_err(|_| Unknown)?;
        if <[u8; 32]>::from(Sha256::digest(&file.bytes)) != *after {
            return Err(Unknown);
        }
        let mut value: Value = serde_json::from_slice(&file.bytes).map_err(|_| Unknown)?;
        let item = row(&mut value, &scope.item).map_err(|_| Unknown)?["item"].clone();
        self.update_legacy_catalog(&scope.item, &file.bytes, &item).map_err(|_| Unknown)
    }
    pub fn latest_legacy_run(
        &mut self,
        id: &str,
        deadline: Instant,
    ) -> Result<Option<super::super::closed_code_composer::SavedExecResult>> {
        let selected = self.legacy_sources(id)?;
        let file = self.manifest_file()?.ok_or(Rejected)?;
        let document: Value = serde_json::from_slice(&file.bytes).map_err(|_| Compatibility)?;
        if document["activeId"] != id {
            return Err(Rejected);
        }
        let roots = self
            .roots
            .bind_work_controller(id, "", Sha256::digest(&file.bytes).into())?;
        drop(file);
        let saved = super::super::closed_code_composer::SavedExecReview::work_latest(
            roots.clone(),
            &selected.project_id,
            &selected.task_id,
            deadline,
        )
        .map_err(composer_error)?;
        self.sync_work_display(&roots)?;
        Ok(saved)
    }
    pub(crate) fn reviewed_work_exec(
        &self,
        review: &LegacyPromptReview,
        deadline: Instant,
    ) -> Result<super::super::closed_code_composer::SavedExecReview> {
        self.verify_legacy_prompt(review)?;
        let selected = review.workspace();
        let file = self.manifest_file()?.ok_or(Rejected)?;
        let original: Value = serde_json::from_slice(&file.bytes).map_err(|_| Compatibility)?;
        if original["activeId"] != selected.id {
            return Err(Rejected);
        }
        let hash = Sha256::digest(&file.bytes).into();
        let roots = self
            .roots
            .bind_work_controller(&selected.id, review.text(), hash)?;
        drop(file);
        self.verify_legacy_prompt(review)?;
        super::super::closed_code_composer::SavedExecReview::load_work(
            roots,
            &selected.project_id,
            &selected.task_id,
            review.prompt(),
            deadline,
        )
        .map_err(composer_error)
    }
}
