use super::*;
use crate::ordinary_profile::{ExecConfig, TemporaryChatTarget};
use crate::windows_services::VerifiedMuseExecutable;
use musebench_core::exec_events::{RestrictedMode, RestrictedTurnFold};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU8, Ordering},
};

/// An ephemeral launch binding, not a resumable CLI session. Admission is
/// performed once while the picker grant is fresh or the exact selected
/// restricted connection is live. Subsequent requests still need the same
/// image, window epoch, workspace, configuration and project/task identity.
pub struct TemporaryChatSession {
    target: TemporaryChatTarget,
    image: Arc<VerifiedMuseExecutable>,
    config: Arc<ExecConfig>,
    selection: String,
    restricted: Option<Arc<SavedRestrictedConnection>>,
}

impl TemporaryChatSession {
    pub fn connect(
        target: TemporaryChatTarget,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        restricted: Option<Arc<SavedRestrictedConnection>>,
        cancel: &AtomicBool,
    ) -> Result<Self, SavedTurnError> {
        Self::connect_with_guidance(target, image, selection, restricted, cancel)
            .map_err(|(error, _)| error)
    }

    /// The same finite admission as connect, with fixed stage guidance for
    /// the temporary Chat pane. No provider output reaches the diagnostic.
    pub fn connect_with_guidance(
        target: TemporaryChatTarget,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        restricted: Option<Arc<SavedRestrictedConnection>>,
        cancel: &AtomicBool,
    ) -> Result<Self, (SavedTurnError, &'static str)> {
        Self::connect_with_progress(target, image, selection, restricted, cancel, |_| {})
    }

    pub fn connect_with_progress(
        target: TemporaryChatTarget,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        restricted: Option<Arc<SavedRestrictedConnection>>,
        cancel: &AtomicBool,
        mut progress: impl FnMut(&'static str),
    ) -> Result<Self, (SavedTurnError, &'static str)> {
        use SavedTurnError::{Invalid, Stale, Unconfirmed};
        let readiness_deadline = Instant::now() + Duration::from_secs(25);
        if cancel.load(Ordering::Acquire) || !target.is_current(readiness_deadline) {
            return Err((Stale, "The selected chat or Muse connection changed. Close and reopen temporary chat."));
        }
        let mut unconfirmed = cleanup_guard(&target).map_err(|error|
            (error, "Temporary chat process ownership could not be acquired. Wait for the current request to finish."))?;
        let roots = OrdinaryWorker::bootstrap_roots(target.profile().clone()).map_err(|_|
            (Invalid, "The selected profile could not prepare temporary chat. Reopen the chat and check the profile."))?;
        let workspace = roots.model_workspace(target.root()).map_err(|_|
            (Stale, "The selected project workspace could not be verified. Check the project and reopen temporary chat."))?;
        let config = Arc::new(ExecConfig::acquire(&roots, workspace).map_err(|_|
            (Invalid, "The selected project execution settings could not be prepared. Review the project settings."))?);
        let current = || {
            !cancel.load(Ordering::Acquire)
                && (match &restricted {
                    Some(grant) => grant.grants_temporary_chat(&target, &image, selection),
                    None => image.is_current_for(selection),
                })
                && config.revalidate().is_ok()
        };
        if !current() {
            return Err((Stale, "The selected chat or Muse connection changed. Close and reopen temporary chat."));
        }
        if restricted.is_none() {
            let mut guidance = "Read-only Muse readiness could not be confirmed. Check the selected CLI and project settings.";
            broker_bootstrap::muse_version_job::temporary_chat_readiness_with_guidance(
                &image, selection, config.cli(), config.cwd(), readiness_deadline, current,
                |stage, notice| { progress(stage); guidance = notice; },
            ).map_err(|error| {
                if error == ProcessError::CleanupUnknown {
                    *unconfirmed = true;
                    (Unconfirmed, "Muse could not confirm temporary chat cleanup.")
                } else if cancel.load(Ordering::Acquire) {
                    (Stale, "Stopped.")
                } else {
                    (Invalid, guidance)
                }
            })?;
        }
        if !current() || !target.is_current(Instant::now() + Duration::from_secs(2)) {
            return Err((Stale, "The selected chat or Muse connection changed. Close and reopen temporary chat."));
        }
        drop(unconfirmed);
        Ok(Self { target, image, config, selection: selection.to_owned(), restricted })
    }

    fn current(&self) -> bool {
        self.image.owns_selection(&self.selection)
            && self.restricted.as_ref().is_none_or(|grant| grant.is_connected())
    }

    fn revalidate(&self, deadline: Instant) -> bool {
        self.current() && self.image.check_committed_identity().is_ok()
            && self.config.revalidate().is_ok() && self.target.is_current(deadline)
            && self.restricted.as_ref().is_none_or(|grant|
                grant.grants_temporary_chat(&self.target, &self.image, &self.selection))
    }

    /// Each side request owns a fresh read-only Job with no saved CLI session.
    pub fn send(
        self: &Arc<Self>,
        history: &[(bool, String)],
        question: &str,
        cancel: &AtomicBool,
        mut progress: impl FnMut(&str),
    ) -> Result<String, SavedTurnError> {
        use SavedTurnError::{Invalid, Stale, Unconfirmed};
        let target = &self.target;
        let mut unconfirmed = cleanup_guard(target)?;
        let current = || !cancel.load(Ordering::Acquire)
            && self.revalidate(Instant::now() + Duration::from_secs(2));
        if !current() {
            return Err(Stale);
        }
        let prompt = target.prompt(history, question)?;
        let deadline = Instant::now() + Duration::from_secs(200);
        let active = self.clone();
        let checked = Mutex::new(Instant::now());
        let owner = RestrictedTurnOwner {
            image: self.image.clone(),
            config: self.config.clone(),
            lifetime: TurnLifetime::Saved(Box::new(move || {
                if !active.current() {
                    return false;
                }
                let Ok(mut last) = checked.lock() else { return false };
                if last.elapsed() >= Duration::from_millis(350) {
                    if !active.target.is_current(Instant::now() + Duration::from_millis(350)) {
                        return false;
                    }
                    *last = Instant::now();
                }
                true
            })),
            state: Arc::new(AtomicU8::new(1)),
        };
        let request = RestrictedTurnRequest {
            mode: RestrictedTurnMode::Plan,
            text: &prompt,
            reasoning: target.reasoning(),
            budget: Some("standard"),
            model: target.model(),
            catalog_loaded: false,
        };
        let mut fold = RestrictedTurnFold::new(RestrictedMode::Plan, target.model());
        let mut accepted = false;
        let mut reported = (0, Instant::now());
        let result = owner.run(&request, cancel, deadline, |event| {
            if let RestrictedTurnEvent::Record(line) = event {
                fold.accept(line).map_err(|_| ())?;
                if !accepted && fold.observed().is_some_and(|r| r["inputAccepted"] == true) {
                    let frame: serde_json::Value = serde_json::from_slice(line).map_err(|_| ())?;
                    if frame["payload_type"] != "turn.input.user"
                        || !frame["payload"]["prompt"].as_str()
                            .is_some_and(|text| request.matches_plan_input(text))
                    {
                        return Err(());
                    }
                    accepted = true;
                }
                let text = fold.received_text();
                if accepted && !cancel.load(Ordering::Acquire)
                    && text.len() != reported.0
                    && reported.1.elapsed() >= Duration::from_millis(120)
                {
                    progress(text);
                    reported = (text.len(), Instant::now());
                }
            }
            Ok(())
        });
        if !result.cleanup_confirmed {
            *unconfirmed = true;
            return Err(Unconfirmed);
        }
        if !current() {
            return Err(Stale);
        }
        if !accepted || !result.dispatched || result.fault.is_some() {
            return Err(Invalid);
        }
        let answer = fold.finish(result.exit_code.ok_or(Invalid)?).map_err(|_| Invalid)?;
        if answer["terminal"] != "completed" || answer["inputAccepted"] != true {
            return Err(Invalid);
        }
        let text = answer["text"].as_str().filter(|s| !s.is_empty()).ok_or(Invalid)?;
        Ok(text.to_owned())
    }
}

fn cleanup_guard(target: &TemporaryChatTarget) -> Result<std::sync::MutexGuard<'_, bool>, SavedTurnError> {
    let lock = target.profile().temporary_chat_unconfirmed.try_lock().map_err(|e| match e {
        std::sync::TryLockError::WouldBlock => SavedTurnError::Stale,
        std::sync::TryLockError::Poisoned(_) => SavedTurnError::Unconfirmed,
    })?;
    if *lock {
        return Err(SavedTurnError::Unconfirmed);
    }
    Ok(lock)
}
