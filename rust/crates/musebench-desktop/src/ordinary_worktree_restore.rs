//! Local confirmation state for a reviewed managed worktree restoration.
//! This creates no project or filesystem authority; the source revalidates it.

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RestoreReview {
    pub project_id: String,
    pub task_id: Option<String>,
    pub selection: String,
    pub worktree_id: String,
    pub archive_commit: String,
}

#[derive(Default)]
pub(crate) struct RestoreState {
    review: Option<RestoreReview>,
    pending: bool,
    unknown: bool,
}

impl RestoreState {
    pub(crate) fn review(&mut self, review: RestoreReview) {
        if !self.pending && !self.unknown {
            self.review = Some(review);
        }
    }

    pub(crate) fn begin(&mut self, current: &RestoreReview) -> bool {
        if self.pending || self.unknown || self.review.as_ref() != Some(current) {
            return false;
        }
        self.pending = true;
        true
    }

    pub(crate) fn is_reviewed(&self, current: &RestoreReview) -> bool {
        !self.pending && !self.unknown && self.review.as_ref() == Some(current)
    }

    /// A transport loss or unknown receipt is never converted into a retry.
    pub(crate) fn finish(&mut self, unknown: bool) {
        if self.pending {
            self.pending = false;
            self.unknown |= unknown;
            self.review = None;
        }
    }

    pub(crate) fn invalidate(&mut self) {
        self.review = None;
    }

    pub(crate) fn unknown(&self) -> bool {
        self.unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_requires_exact_review_and_unknown_is_never_replayed() {
        let original = RestoreReview {
            project_id: "p".into(),
            task_id: Some("t".into()),
            selection: "s".into(),
            worktree_id: "w".into(),
            archive_commit: "c".into(),
        };
        let mut state = RestoreState::default();
        state.review(original.clone());
        let mut changed = original.clone();
        changed.selection = "changed".into();
        assert!(!state.begin(&changed));
        assert!(state.begin(&original));
        assert!(!state.begin(&original));
        state.finish(true);
        assert!(state.unknown());
        state.review(original.clone());
        assert!(!state.begin(&original));
    }
}
