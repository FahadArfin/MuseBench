use super::*;

use crate::ordinary_profile::{
    ColdComposerError, ExecConfig, SavedExecResult, SavedExecReview, SavedReviewerRequest,
};
use crate::windows_services::VerifiedMuseExecutable;
use musebench_core::exec_events::{RestrictedMode, RestrictedTurnFold};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavedTurnError {
    Invalid,
    Stale,
    Unconfirmed,
}

impl From<ColdComposerError> for SavedTurnError {
    fn from(error: ColdComposerError) -> Self {
        match error {
            ColdComposerError::Stale => Self::Stale,
            ColdComposerError::Unsupported => Self::Invalid,
            ColdComposerError::Unknown => Self::Unconfirmed,
        }
    }
}

enum SavedRequest {
    Draft(SavedExecReview),
    Reviewer(SavedReviewerRequest),
}
/// This path admits only the user's reviewed original draft. Both execution
/// modes use the existing fixed arguments, sandbox checks and Windows Job.
impl OrdinaryWorker {
    pub const CHAT_SIGN_IN_REQUIRED: &'static str =
        "Sign in to Muse Code to send. Your draft is saved.";
    pub const CHAT_PROFILE_OVERLAP: &'static str =
        "Open MuseBench with a profile outside this repository. Your draft is saved here.";
    pub const CHAT_ACCOUNT_UNVERIFIED: &'static str =
        "Couldn’t verify Muse Code sign-in. Your draft is saved.";
    pub const CHAT_ONLY_AVAILABLE: &'static str =
        "Windows sandbox setup is required. Choose Chat only to send without tools.";

    /// A fresh, explicit user action for this draft. No automatic fallback.
    pub fn run_saved_chat_only(
        review: SavedExecReview,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancelled: &AtomicBool,
        progress: impl FnMut(SavedTurnProgress),
    ) -> Result<SavedExecResult, SavedTurnError> {
        if !image.saved_chat_only() || !review.can_chat_only() {
            return Err(SavedTurnError::Invalid);
        }
        Self::run_saved_request(
            SavedRequest::Draft(review), image, selection, cancelled, true, progress,
        )
    }

    pub fn run_scheduled_chat(
        occurrence: &crate::ordinary_profile::SavedScheduleOccurrence,
        authority: &SavedScheduleProcess,
        cancelled: &AtomicBool,
    ) -> Result<SavedExecResult, SavedTurnError> {
        if cancelled.load(Ordering::Acquire) { return Err(SavedTurnError::Stale); }
        let (image, config, current) = authority.parts(occurrence)?;
        if !current() { return Err(SavedTurnError::Stale); }
        let review = SavedExecReview::load_scheduled(occurrence, Instant::now() + Duration::from_secs(8))?;
        // The task is durable at this point. Never retry it on an ambiguous outcome.
        Self::run_ready_saved_turn(review, image, config, true, Some(current), cancelled, |_| {})
            .map_err(|_| SavedTurnError::Unconfirmed)
    }
    pub fn run_saved_turn(
        review: SavedExecReview,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancelled: &AtomicBool,
        progress: impl FnMut(SavedTurnProgress),
    ) -> Result<SavedExecResult, SavedTurnError> {
        Self::run_saved_request(
            SavedRequest::Draft(review),
            image,
            selection,
            cancelled,
            false,
            progress,
        )
    }

    pub fn run_saved_reviewer(
        review: SavedReviewerRequest,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancelled: &AtomicBool,
        progress: impl FnMut(SavedTurnProgress),
    ) -> Result<SavedExecResult, SavedTurnError> {
        Self::run_saved_request(
            SavedRequest::Reviewer(review),
            image,
            selection,
            cancelled,
            false,
            progress,
        )
    }

    fn run_saved_request(
        request: SavedRequest,
        image: Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancelled: &AtomicBool,
        chat_only: bool,
        mut progress: impl FnMut(SavedTurnProgress),
    ) -> Result<SavedExecResult, SavedTurnError> {
        let deadline = || Instant::now() + Duration::from_secs(8);
        if cancelled.load(Ordering::Acquire) {
            return Err(SavedTurnError::Stale);
        }
        if image.saved_chat_only()
            && !matches!(&request, SavedRequest::Draft(review) if review.input().mode == RestrictedTurnMode::ChatNoShell)
        {
            progress(SavedTurnProgress::ReadinessFailed {
                message: "This Muse CLI supports only saved chats with shell disabled.",
                cleanup_unknown: false,
            });
            return Err(SavedTurnError::Invalid);
        }
        let profile = match &request {
            SavedRequest::Draft(d) => d.profile(),
            SavedRequest::Reviewer(r) => r.profile(),
        };
        let roots = Self::bootstrap_roots(profile).map_err(|_| {
            progress(SavedTurnProgress::ReadinessFailed { message: "The saved profile could not be verified for Muse startup.", cleanup_unknown: false });
            SavedTurnError::Invalid
        })?;
        let root = match &request {
            SavedRequest::Draft(d) => {
                let input = d.input();
                let root = roots
                    .saved_probe_root(&input.project_id, &input.task_id, deadline())
                    .map_err(|_| SavedTurnError::Stale)?
                    .ok_or(SavedTurnError::Stale)?;
                if root != input.workspace_root {
                    return Err(SavedTurnError::Stale);
                }
                root
            }
            SavedRequest::Reviewer(r) => {
                r.verify_parent(deadline())?;
                r.workspace_root().to_owned()
            }
        };
        let workspace = roots.model_workspace(&root).map_err(|_| {
            progress(SavedTurnProgress::ReadinessFailed { message: "The saved project workspace could not be verified.", cleanup_unknown: false });
            SavedTurnError::Invalid
        })?;
        let config = Arc::new(if image.saved_chat_only() {
            ExecConfig::acquire_saved_chat(&roots, workspace)
        } else {
            ExecConfig::acquire(&roots, workspace)
        }.map_err(|_| {
            progress(SavedTurnProgress::ReadinessFailed { message: "The managed Muse startup configuration could not be verified.", cleanup_unknown: false });
            SavedTurnError::Invalid
        })?);
        image.checked_chat_or_version_path(selection).map_err(|_| {
            progress(SavedTurnProgress::ReadinessFailed { message: "The selected Muse CLI executable could not be verified.", cleanup_unknown: false });
            SavedTurnError::Invalid
        })?;
        let current = || {
            !cancelled.load(Ordering::Acquire)
                && image.is_current_for(selection)
                && config.revalidate().is_ok()
                && roots.revalidate().is_ok()
        };
        progress(SavedTurnProgress::Checking);
        let mut readiness_failure = "Muse CLI startup readiness could not be verified.";
        let ready = broker_bootstrap::muse_version_job::saved_chat_readiness_with_progress(
            &image,
            selection,
            config.cli(),
            config.cwd(),
            Instant::now() + Duration::from_secs(25),
            current,
            chat_only,
            |stage| {
                // The probe labels are fixed by exec_readiness_job. Report
                // only fixed stage summaries, never subprocess output.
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
        if matches!(ready, Ok(broker_bootstrap::muse_version_job::SavedChatReadiness::SetupRequired)) {
            let eligible = !chat_only && current()
                && matches!(&request, SavedRequest::Draft(review) if review.can_chat_only());
            progress(SavedTurnProgress::ReadinessFailed {
                message: if eligible { Self::CHAT_ONLY_AVAILABLE } else { "Windows sandbox setup is required for this request." },
                cleanup_unknown: false,
            });
            return Err(SavedTurnError::Invalid);
        }
        if let Err(err) = ready {
            if err == ProcessError::ProfileInsideRepository {
                readiness_failure = Self::CHAT_PROFILE_OVERLAP;
            }
            progress(SavedTurnProgress::ReadinessFailed {
                message: readiness_failure, cleanup_unknown: err == ProcessError::CleanupUnknown,
            });
            return Err(if err == ProcessError::CleanupUnknown {
                SavedTurnError::Unconfirmed
            } else {
                SavedTurnError::Invalid
            });
        }
        if !current() {
            return Err(SavedTurnError::Stale);
        }
        // The saved-chat CLI uses this profile's own home. A signed-in browser
        // or another CLI installation says nothing about that home's session.
        // Check it before admitting any message or writing a dispatch receipt.
        // Account and API payers retain their separate authorization paths.
        if image.saved_chat_only()
            && config.cli().billing_mode() == crate::ordinary_profile::NativeBillingMode::Cli
            && config.cli().provider_api_key().is_none()
        {
            progress(SavedTurnProgress::Probe("Checking Muse Code sign-in…"));
            let account = broker_bootstrap::muse_version_job::read_account(
                &image, selection, config.cli(), false, deadline(), current,
            );
            let cleanup_unknown = matches!(account, Err(ProcessError::CleanupUnknown));
            if !cleanup_unknown && !current() {
                return Err(SavedTurnError::Stale);
            }
            use NativeAccountState as State;
            let failure = match account.map(|receipt| receipt.state) {
                Ok(State::AccountLogin | State::ApiKey | State::EnvironmentApiKey | State::EnvApiKey) => None,
                Ok(State::Unauthenticated | State::NotLoggedIn | State::None) =>
                    Some(Self::CHAT_SIGN_IN_REQUIRED),
                Ok(State::Unknown) | Err(_) => Some(Self::CHAT_ACCOUNT_UNVERIFIED),
            };
            if let Some(message) = failure {
                progress(SavedTurnProgress::ReadinessFailed { message, cleanup_unknown });
                return Err(if cleanup_unknown {
                    SavedTurnError::Unconfirmed
                } else {
                    SavedTurnError::Invalid
                });
            }
        }
        // The explicit desktop sign-out proof may exercise the installed
        // image's read-only probes, but must stop even if credentials exist.
        #[cfg(all(feature = "private-window-tests", debug_assertions))]
        if matches!(std::env::var("MB_TEST_FEATURES").as_deref(), Ok("enter-signed-out" | "enter-overlap")) {
            return Err(SavedTurnError::Invalid);
        }
        let (mut review, is_reviewer) = match request {
            SavedRequest::Draft(mut draft) => {
                draft.admit_checked_chat_draft(&root)?;
                (draft, false)
            }
            SavedRequest::Reviewer(r) => (r.activate(deadline())?, true),
        };
        if chat_only {
            review.choose_chat_only()?;
        }
        Self::run_ready_saved_turn(
            review,
            image,
            config,
            is_reviewer,
            None,
            cancelled,
            progress,
        )
    }

    pub(super) fn run_ready_saved_turn(
        review: SavedExecReview,
        image: Arc<VerifiedMuseExecutable>,
        config: Arc<ExecConfig>,
        is_reviewer: bool,
        connection: Option<Box<dyn Fn() -> bool + Send + Sync>>,
        cancelled: &AtomicBool,
        mut progress: impl FnMut(SavedTurnProgress),
    ) -> Result<SavedExecResult, SavedTurnError> {
        let chat_only = review.chat_only();
        if chat_only && (!image.saved_chat_only() || !review.can_chat_only()
            || config.trust_workspace() || !config.reviewed_hooks().is_empty())
        {
            return Err(SavedTurnError::Invalid);
        }
        if image.saved_chat_only()
            && (is_reviewer || connection.is_some() || review.input().mode != RestrictedTurnMode::ChatNoShell)
        {
            return Err(SavedTurnError::Invalid);
        }
        let deadline = || Instant::now() + Duration::from_secs(8);
        if cancelled.load(Ordering::Acquire)
            || connection.as_ref().is_some_and(|current| !current())
            || config.revalidate().is_err()
        {
            return Err(SavedTurnError::Stale);
        }
        let path = image
            .committed_application_path()
            .map_err(|_| SavedTurnError::Invalid)?
            .to_str()
            .ok_or(SavedTurnError::Invalid)?
            .to_owned();
        let mode = match review.input().mode {
            RestrictedTurnMode::ChatNoShell => RestrictedMode::ChatNoShell,
            RestrictedTurnMode::Plan | RestrictedTurnMode::IndependentReview => {
                RestrictedMode::Plan
            }
            RestrictedTurnMode::Prediction => return Err(SavedTurnError::Invalid),
        };
        let run_deadline = review.schedule_deadline().unwrap_or_else(|| Instant::now() + Duration::from_secs(45 * 60));
        let mut admission = review
            .prepare(&path, Some(image.cli_version()), deadline())
            .map_err(|e| {
                if is_reviewer {
                    // The original child is now durable; the operation must not be replayed.
                    SavedTurnError::Unconfirmed
                } else {
                    e.into()
                }
            })?;
        // Give the transcript a stable key to replace the optimistic prompt
        // when saved history is reloaded during an active turn.
        progress(SavedTurnProgress::Admitted(admission.prompt_id()));
        let fence = admission.runtime_fence();
        let input = admission.input().clone();
        let owner = RestrictedTurnOwner {
            image,
            config,
            lifetime: TurnLifetime::Saved(Box::new(move || {
                connection.as_ref().is_none_or(|current| current()) && fence()
            })),
            state: Arc::new(AtomicU8::new(1)),
        };
        let mut fold = RestrictedTurnFold::new(mode, input.model.as_deref());
        let mut previous = None;
        let mut published_bytes = 0;
        let request = RestrictedTurnRequest {
            mode: input.mode,
            text: &input.prompt,
            reasoning: &input.reasoning,
            budget: input.budget.as_deref(),
            model: input.model.as_deref(),
            catalog_loaded: false,
        };
        if cancelled.load(Ordering::Acquire) || admission.assert_current(deadline()).is_err() {
            // prepare() has already committed a local intent and, for a
            // queued turn, moved its selected row to sending. No worker has
            // been launched. Settle the known non-dispatch through the same
            // journal path used for an ordinary pre-launch rejection.
            let outcome = RestrictedTurnOutcome {
                dispatched: false,
                exit_code: None,
                fault: Some(if cancelled.load(Ordering::Acquire) {
                    RestrictedTurnFault::Cancelled
                } else {
                    RestrictedTurnFault::Rejected
                }),
                cleanup_confirmed: true,
            };
            // A changed controller may refuse this settlement. A durable
            // intent still exists, so callers must reconcile it before retry.
            return admission.finish(fold, &outcome, deadline())
                .map_err(|_| SavedTurnError::Unconfirmed);
        }
        let outcome = owner.run_saved(
            &request,
            cancelled,
            run_deadline,
            chat_only,
            |event| {
                match event {
                    RestrictedTurnEvent::Dispatched => {
                        admission.mark_dispatched(deadline()).map_err(|_| ())?;
                        progress(SavedTurnProgress::Started);
                    }
                    RestrictedTurnEvent::Record(line) => {
                        fold.accept(line).map_err(|_| ())?;
                        let observed = fold.observed();
                        if observed != previous {
                            admission.observe(&fold, deadline()).map_err(|_| ())?;
                            if observed
                                .as_ref()
                                .is_some_and(|o| o["inputAccepted"] == true)
                            {
                                progress(SavedTurnProgress::Accepted);
                            }
                            previous = observed;
                        }
                        // Only a verified, accepted interactive chat may publish its
                        // own received text. Durable history is written after cleanup.
                        if !is_reviewer && !cancelled.load(Ordering::Acquire)
                            && previous.as_ref().is_some_and(|o| o["inputAccepted"] == true)
                        {
                            let received = fold.received_text();
                            if received.len() > published_bytes {
                                progress(SavedTurnProgress::Output(&received[published_bytes..]));
                                published_bytes = received.len();
                            }
                        }
                    }
                }
                Ok(())
            },
        );
        // The Job may already have received input when its receipt or owner
        // becomes unavailable. Re-review cannot establish that a retry is safe.
        admission.finish(fold, &outcome, deadline()).map_err(|error| {
            #[cfg(feature = "private-window-tests")]
            eprintln!("private saved turn completion: {error:?}, dispatched={}, cleanup={}, fault={:?}",
                outcome.dispatched, outcome.cleanup_confirmed, outcome.fault);
            if outcome.dispatched || !outcome.cleanup_confirmed {
                SavedTurnError::Unconfirmed
            } else {
                error.into()
            }
        })
    }
}

#[derive(Clone, Copy)]
pub enum SavedTurnProgress<'a> {
    Checking,
    Probe(&'static str),
    ReadinessFailed { message: &'static str, cleanup_unknown: bool },
    Admitted(&'a str),
    Started,
    Accepted,
    Output(&'a str),
}
impl std::fmt::Debug for SavedTurnProgress<'_> {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
        match self {
            Self::Checking=>f.write_str("Checking"),
            Self::Probe(_)=>f.write_str("Probe"),
            Self::ReadinessFailed { .. }=>f.write_str("ReadinessFailed"),
            Self::Admitted(_)=>f.write_str("Admitted"),
            Self::Started=>f.write_str("Started"),
            Self::Accepted=>f.write_str("Accepted"),
            Self::Output(text)=>f.debug_struct("Output").field("bytes",&text.len()).finish(),
        }
    }
}
