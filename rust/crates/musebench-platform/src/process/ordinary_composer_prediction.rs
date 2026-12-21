use super::*;
use crate::ordinary_profile::{ExecConfig, SavedComposerPrediction};
use crate::windows_services::VerifiedMuseExecutable;
use musebench_core::exec_events::{RestrictedMode, RestrictedTurnFold};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU8, Ordering},
};

impl OrdinaryWorker {
    pub fn run_composer_prediction(
        review: &SavedComposerPrediction,
        image: &Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancel: &AtomicBool,
    ) -> Result<Option<String>, SavedTurnError> {
        Self::composer_prediction(review, image, selection, cancel, || ())
    }

    pub(crate) fn composer_prediction(
        review: &SavedComposerPrediction,
        image: &Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancel: &AtomicBool,
        accepted: impl FnMut(),
    ) -> Result<Option<String>, SavedTurnError> {
        let deadline = Instant::now() + Duration::from_secs(25);
        if cancel.load(Ordering::Acquire)
            || !image.is_current_for(selection)
            || !review.is_current(deadline)
        {
            return Err(SavedTurnError::Stale);
        }
        let mut unconfirmed = review
            .profile()
            .composer_prediction_unconfirmed
            .try_lock()
            .map_err(|e| match e {
                std::sync::TryLockError::WouldBlock => SavedTurnError::Stale,
                std::sync::TryLockError::Poisoned(_) => SavedTurnError::Unconfirmed,
            })?;
        if *unconfirmed {
            return Err(SavedTurnError::Unconfirmed);
        }
        let roots =
            Self::bootstrap_roots(review.profile().clone()).map_err(|_| SavedTurnError::Invalid)?;
        let workspace = roots
            .model_workspace(review.workspace_root())
            .map_err(|_| SavedTurnError::Stale)?;
        let config =
            Arc::new(ExecConfig::acquire(&roots, workspace).map_err(|_| SavedTurnError::Invalid)?);
        let observed = Arc::new(Mutex::new(Instant::now()));
        let state = review.clone();
        // The pipe pump runs every few milliseconds. Re-read history periodically,
        // then unconditionally before allowing the caller to display the result.
        let valid = move || {
            let Ok(mut previous) = observed.lock() else {
                return false;
            };
            if previous.elapsed() < Duration::from_millis(100) {
                return true;
            }
            if !state.is_current(deadline.min(Instant::now() + Duration::from_millis(300))) {
                return false;
            }
            *previous = Instant::now();
            true
        };
        let text = Self::run_ephemeral_prediction(
            config,
            image,
            selection,
            cancel,
            deadline,
            &review.prompt,
            review.model.as_deref(),
            valid,
            &mut unconfirmed,
            accepted,
            |_| (),
        )?;
        if !review.is_current(deadline) || cancel.load(Ordering::Acquire) {
            return Err(SavedTurnError::Stale);
        }
        Ok(musebench_core::composer_prediction::parse_prediction(&text))
    }

    pub(super) fn run_ephemeral_prediction(
        config: Arc<ExecConfig>,
        image: &Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancel: &AtomicBool,
        deadline: Instant,
        prompt: &str,
        model: Option<&str>,
        valid: impl Fn() -> bool + Clone + Send + Sync + 'static,
        unconfirmed: &mut bool,
        mut accepted: impl FnMut(),
        mut readiness_stage: impl FnMut(Option<&'static str>),
    ) -> Result<String, SavedTurnError> {
        let current = || {
            !cancel.load(Ordering::Acquire)
                && image.is_current_for(selection)
                && valid()
                && config.revalidate().is_ok()
        };
        if !current() {
            return Err(SavedTurnError::Stale);
        }
        broker_bootstrap::muse_version_job::exec_readiness_with_progress(
            image,
            selection,
            config.cli(),
            config.cwd(),
            deadline,
            current,
            |stage| readiness_stage(Some(stage)),
        )
        .map_err(|error| {
            if error == ProcessError::CleanupUnknown {
                *unconfirmed = true;
                SavedTurnError::Unconfirmed
            } else if !current() {
                SavedTurnError::Stale
            } else {
                SavedTurnError::Invalid
            }
        })?;
        readiness_stage(None);
        if !current() {
            return Err(SavedTurnError::Stale);
        }

        let active = valid.clone();
        let active_image = image.clone();
        let epoch = selection.to_owned();
        let owner = RestrictedTurnOwner {
            image: image.clone(),
            config: config.clone(),
            lifetime: TurnLifetime::Saved(Box::new(move || {
                active_image.is_current_for(&epoch) && active()
            })),
            state: Arc::new(AtomicU8::new(1)),
        };
        let mut fold = RestrictedTurnFold::new(RestrictedMode::Prediction, None);
        let mut observed_input = false;
        let request = RestrictedTurnRequest {
            mode: RestrictedTurnMode::Prediction,
            text: prompt,
            reasoning: "minimal",
            budget: None,
            model,
            catalog_loaded: false,
        };
        let result = owner.run(&request, cancel, deadline, |event| {
            if let RestrictedTurnEvent::Record(line) = event {
                fold.accept(line).map_err(|_| ())?;
                if !observed_input && fold.observed().is_some_and(|r| r["inputAccepted"] == true) {
                    let frame: serde_json::Value = serde_json::from_slice(line).map_err(|_| ())?;
                    if frame["payload_type"] != "turn.input.user"
                        || frame["payload"]["prompt"].as_str() != Some(prompt)
                    {
                        return Err(());
                    }
                    observed_input = true;
                    accepted();
                }
            }
            Ok(())
        });
        if !result.cleanup_confirmed {
            *unconfirmed = true;
            return Err(SavedTurnError::Unconfirmed);
        }
        if !current() {
            return Err(SavedTurnError::Stale);
        }
        if !result.dispatched || result.fault.is_some() {
            return Err(SavedTurnError::Invalid);
        }
        let answer = fold
            .finish(result.exit_code.ok_or(SavedTurnError::Invalid)?)
            .map_err(|_| SavedTurnError::Invalid)?;
        if answer["terminal"] != "completed" || answer["inputAccepted"] != true {
            return Err(SavedTurnError::Invalid);
        }
        let answer = answer["text"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or(SavedTurnError::Invalid)?;
        Ok(answer.to_owned())
    }
}
