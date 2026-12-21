// A transport error after either submit boundary is never proof of non-delivery.
#[derive(Clone, Copy)]
pub(crate) enum ResponseFailure {
    BeforeSubmission(&'static str),
    NeedsReview(&'static str),
}

impl ResponseFailure {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::BeforeSubmission(reason) | Self::NeedsReview(reason) => reason,
        }
    }
}

pub(crate) fn recover_answer<T>(
    outcome: &Result<String, ResponseFailure>,
    answer: Option<T>,
    still_current: impl FnOnce(&T) -> bool,
) -> Option<T> {
    if !matches!(outcome, Err(ResponseFailure::BeforeSubmission(_))) {
        return None;
    }
    answer.filter(still_current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_unsent_answer_for_the_same_request_returns() {
        let failure = ResponseFailure::BeforeSubmission("unavailable");
        assert_eq!(failure.message(), "unavailable");
        let outcome = Err(failure);
        assert_eq!(recover_answer(&outcome, Some(3), |id| *id == 3), Some(3));
        assert_eq!(recover_answer(&outcome, Some(3), |id| *id == 4), None);
        assert_eq!(recover_answer(&outcome, None::<u8>, |_| true), None);
    }

    #[test]
    fn uncertain_or_submitted_answers_are_never_returned() {
        for outcome in [
            Ok("accepted".into()),
            Ok("unknown".into()),
            Err(ResponseFailure::NeedsReview("receipt unavailable")),
        ] {
            assert_eq!(recover_answer(&outcome, Some(3), |_| true), None);
        }
    }
}
