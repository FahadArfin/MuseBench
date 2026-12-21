use super::*;
use crate::ordinary_profile::{
    ExecConfig, LegacyPromptReview, OrdinaryWorkLibrary, SavedExecResult,
};
use crate::windows_services::VerifiedMuseExecutable;
use std::sync::atomic::{AtomicBool, Ordering};

impl OrdinaryWorker {
    /// A Work request can be authorized only by the library that issued its source review.
    pub fn run_legacy_work(
        library: &mut OrdinaryWorkLibrary,
        original: &LegacyPromptReview,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancel: &AtomicBool,
        mut progress: impl FnMut(SavedTurnProgress),
    ) -> Result<SavedExecResult, SavedTurnError> {
        let deadline = || Instant::now() + Duration::from_secs(8);
        if cancel.load(Ordering::Acquire) || !image.is_current_for(selection) {
            return Err(SavedTurnError::Stale);
        }
        let review = library
            .reviewed_work_exec(original, deadline())
            .map_err(|_| SavedTurnError::Stale)?;
        let roots = review.work_roots(deadline()).map_err(|error| {
            let error = SavedTurnError::from(error);
            if error == SavedTurnError::Invalid {
                progress(SavedTurnProgress::ReadinessFailed {
                    message: "The saved Work profile could not be verified for Muse startup.",
                    cleanup_unknown: false,
                });
            }
            error
        })?;
        let workspace = roots.model_workspace(&review.input().workspace_root).map_err(|_| {
            progress(SavedTurnProgress::ReadinessFailed {
                message: "The saved Work workspace could not be verified.",
                cleanup_unknown: false,
            });
            SavedTurnError::Invalid
        })?;
        let config = Arc::new(ExecConfig::acquire(&roots, workspace).map_err(|_| {
            progress(SavedTurnProgress::ReadinessFailed {
                message: "The managed Muse startup configuration could not be verified.",
                cleanup_unknown: false,
            });
            SavedTurnError::Invalid
        })?);
        let current = || {
            !cancel.load(Ordering::Acquire)
                && image.is_current_for(selection)
                && config.revalidate().is_ok()
                && roots.revalidate().is_ok()
        };
        progress(SavedTurnProgress::Checking);
        let mut readiness_failure = "Muse CLI startup readiness could not be verified.";
        let ready = broker_bootstrap::muse_version_job::exec_readiness_with_progress(
            &image,
            selection,
            config.cli(),
            config.cwd(),
            Instant::now() + Duration::from_secs(25),
            current,
            |stage| {
                // Fixed readiness labels only. Never forward subprocess output.
                readiness_failure = match stage {
                    "Checking the selected Muse CLI version…" =>
                        "The selected Muse CLI version or executable could not be verified.",
                    "Checking Windows sandbox readiness…" =>
                        "Windows sandbox readiness could not be verified.",
                    "Checking managed Muse settings…" =>
                        "Managed Muse settings could not be verified.",
                    "Checking restricted command execution…" =>
                        "The restricted Muse command readiness probe could not be verified.",
                    _ => "Muse CLI startup readiness could not be verified.",
                };
                progress(SavedTurnProgress::Probe(stage));
            },
        );
        if let Err(error) = ready {
            let cleanup_unknown = error == ProcessError::CleanupUnknown;
            progress(SavedTurnProgress::ReadinessFailed { message: readiness_failure, cleanup_unknown });
            return Err(if cleanup_unknown { SavedTurnError::Unconfirmed } else { SavedTurnError::Invalid });
        }
        if !current() {
            return Err(SavedTurnError::Stale);
        }
        library
            .verify_legacy_prompt(original)
            .map_err(|_| SavedTurnError::Stale)?;
        let result =
            Self::run_ready_saved_turn(review, image, config, false, None, cancel, progress);
        library
            .sync_work_display(&roots)
            .map_err(|_| SavedTurnError::Unconfirmed)?;
        result
    }
}
