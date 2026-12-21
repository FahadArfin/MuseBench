use super::*;
use crate::ordinary_profile::{ExecConfig, FinanceQuestionReview};
use crate::windows_services::VerifiedMuseExecutable;
use std::sync::atomic::{AtomicBool, Ordering};

impl OrdinaryWorker {
    /// An ephemeral Finance prediction, never a saved chat turn. The executable and
    /// per-question Finance review are separately acquired through the native UI.
    pub fn run_finance_question(
        review: &FinanceQuestionReview,
        image: &Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancel: &AtomicBool,
    ) -> Result<String, SavedTurnError> {
        Self::finance_prediction(review, image, selection, cancel, || ())
    }

    pub(crate) fn finance_prediction(
        review: &FinanceQuestionReview,
        image: &Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancel: &AtomicBool,
        accepted: impl FnMut(),
    ) -> Result<String, SavedTurnError> {
        Self::finance_prediction_with_reason(review,image,selection,cancel,accepted)
            .map_err(|(kind,_)| kind)
    }

    /// Finance-specific fixed diagnostics. The error class preserves existing
    /// cleanup handling. No executable output or review content enters the text.
    pub fn run_finance_question_with_reason(
        review: &FinanceQuestionReview,
        image: &Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancel: &AtomicBool,
    ) -> Result<String,(SavedTurnError,&'static str)> {
        Self::finance_prediction_with_reason(review,image,selection,cancel,|| ())
    }

    fn finance_prediction_with_reason(
        review: &FinanceQuestionReview,
        image: &Arc<VerifiedMuseExecutable>,
        selection: &str,
        cancel: &AtomicBool,
        mut accepted: impl FnMut(),
    ) -> Result<String,(SavedTurnError,&'static str)> {
        let deadline = Instant::now() + Duration::from_secs(25);
        if cancel.load(Ordering::Acquire) {
            return Err((SavedTurnError::Stale,"The Finance question was stopped. Review it again before sending."));
        }
        if !image.is_current_for(selection) {
            return Err((SavedTurnError::Stale,"Muse CLI selection expired or changed. Choose the CLI again."));
        }
        let mut unconfirmed = review
            .profile()
            .finance_prediction_unconfirmed
            .try_lock()
            .map_err(|error| match error {
                std::sync::TryLockError::WouldBlock =>
                    (SavedTurnError::Stale,"Another Finance question is still running. Wait for it to finish before trying again."),
                std::sync::TryLockError::Poisoned(_) =>
                    (SavedTurnError::Unconfirmed,"Muse question cleanup could not be confirmed. Reopen MuseBench."),
            })?;
        if *unconfirmed {
            return Err((SavedTurnError::Unconfirmed,"Muse question cleanup could not be confirmed. Reopen MuseBench."));
        }
        let lease = Arc::new(review.authorization().map_err(|_|
            (SavedTurnError::Stale,"The saved Finance review changed, expired or was already used. Review the current summary again."))?);
        let roots = Self::bootstrap_roots(review.profile().clone()).map_err(|_|
            (SavedTurnError::Invalid,"The Finance profile directories could not be verified. Reopen MuseBench."))?;
        let workspace = roots.finance_question_workspace().map_err(|_|
            (SavedTurnError::Invalid,"The isolated Finance question workspace could not be prepared."))?;
        let config = Arc::new(ExecConfig::acquire(&roots, workspace).map_err(|_|
            (SavedTurnError::Invalid,"The isolated Muse execution environment could not be verified."))?);
        let mut accepted_input = false;
        let mut readiness_stage = None;
        let answer = Self::run_ephemeral_prediction(config, image, selection, cancel, deadline,
            review.prompt(), None, move || lease.current(), &mut unconfirmed, || {
                accepted_input = true;
                accepted();
            }, |stage| readiness_stage = stage).map_err(|kind| {
                let message = match kind {
                    SavedTurnError::Unconfirmed => "Muse question cleanup could not be confirmed. Reopen MuseBench.",
                    SavedTurnError::Stale => "The reviewed Finance summary, CLI selection or isolated workspace could not be verified. Review again.",
                    SavedTurnError::Invalid if accepted_input =>
                        "Muse accepted the reviewed question, but a completed answer could not be verified. Review again before trying.",
                    SavedTurnError::Invalid if readiness_stage.is_some() =>
                        broker_bootstrap::muse_version_job::readiness_failure(readiness_stage.unwrap_or_default()),
                    SavedTurnError::Invalid =>
                        "Muse startup or the exact reviewed question input could not be confirmed. Review the question and CLI selection again.",
                };
                (kind,message)
            })?;
        // The original view limits its answer in UTF-16 units. Stop on a scalar
        // boundary if the limit falls inside a supplementary character.
        let mut remaining = 20_000;
        Ok(answer
            .chars()
            .take_while(|c| {
                if c.len_utf16() > remaining {
                    return false;
                }
                remaining -= c.len_utf16();
                true
            })
            .collect())
    }
}
