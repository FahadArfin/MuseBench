use super::*;
use crate::ordinary_profile::{ExecConfig, OrdinarySitesGenerationWorkspace};
use crate::windows_services::VerifiedMuseExecutable;
use std::sync::atomic::{AtomicBool, Ordering};

impl OrdinaryWorker {
    /// Executes a finite generation against the exact disposable, owner-bound
    /// Sites workspace. The executable selection and model must still be live.
    /// Only a confirmed cleanup permits the caller to collect generated files.
    pub fn run_sites_generation(
        workspace: &Arc<OrdinarySitesGenerationWorkspace>,
        image: &Arc<VerifiedMuseExecutable>,
        selection: &str,
        prompt: &str,
        model: &str,
        cancel: &AtomicBool,
        diagnostic: &mut Option<&'static str>,
    ) -> Result<String, SavedTurnError> {
        *diagnostic = None;
        let deadline = Instant::now() + Duration::from_secs(16 * 60);
        if prompt.trim().is_empty()
            || prompt.contains('\0')
            || prompt.encode_utf16().count() > 16_000
            || model.trim().is_empty()
            || model.contains('\0')
        {
            *diagnostic = Some("The reviewed Sites build prompt or selected model is invalid.");
            return Err(SavedTurnError::Invalid);
        }
        if cancel.load(Ordering::Acquire)
            || !image.is_current_for(selection)
            || workspace.revalidate().is_err()
        {
            return Err(SavedTurnError::Stale);
        }
        let mut unconfirmed = workspace
            .profile()
            .sites_generation_unconfirmed
            .try_lock()
            .map_err(|error| match error {
                std::sync::TryLockError::WouldBlock => SavedTurnError::Stale,
                std::sync::TryLockError::Poisoned(_) => SavedTurnError::Unconfirmed,
            })?;
        if *unconfirmed {
            return Err(SavedTurnError::Unconfirmed);
        }

        let roots = Self::bootstrap_roots(workspace.profile().clone()).map_err(|_| {
            *diagnostic = Some("The selected profile could not prepare the Sites build environment.");
            SavedTurnError::Invalid
        })?;
        let directory = workspace.directory().map_err(|_| SavedTurnError::Stale)?;
        let admitted = roots
            .model_workspace(directory.to_str().ok_or(SavedTurnError::Invalid)?)
            .map_err(|_| SavedTurnError::Stale)?;
        let config = Arc::new(ExecConfig::acquire(&roots, admitted).map_err(|_| {
            *diagnostic = Some("The Sites build could not prepare its restricted execution settings.");
            SavedTurnError::Invalid
        })?);
        if !workspace.claim() {
            return Err(SavedTurnError::Stale);
        }
        let retained = workspace.clone();
        let result = Self::execute_sites_generation(
            config.clone(),
            image,
            selection,
            cancel,
            deadline,
            prompt,
            Some(model),
            move || retained.revalidate().is_ok(),
            &mut unconfirmed,
            diagnostic,
        );
        // An ambiguous process cleanup must hold the original directory and
        // config fences through process exit. The workspace must not be removed
        // or reused while the original job may still own it.
        if *unconfirmed || matches!(result, Err(SavedTurnError::Unconfirmed)) {
            *diagnostic = None;
            *unconfirmed = true;
            std::mem::forget(workspace.clone());
            std::mem::forget(image.clone());
            std::mem::forget(config);
            return Err(SavedTurnError::Unconfirmed);
        }
        if cancel.load(Ordering::Acquire)
            || !image.is_current_for(selection)
            || workspace.revalidate().is_err()
            || config.revalidate().is_err()
        {
            *diagnostic = None;
            return Err(SavedTurnError::Stale);
        }
        result
    }
}
