use std::collections::VecDeque;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NotificationRunId {
    pub project: String,
    pub task: String,
    pub run: String,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RunObservation {
    pub id: NotificationRunId,
    pub status: String,
    pub input_pending: bool,
}
#[derive(Copy, Clone, Default)]
pub struct RunPreferences {
    pub completion: bool,
    pub attention: bool,
    pub sound: bool,
}
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum RunNotice {
    Completed,
    Attention,
    Question,
    Stopped,
}
impl RunNotice {
    pub fn body(self) -> &'static str {
        match self {
            Self::Completed => "Muse Code finished a task.",
            Self::Attention => "Muse Code needs your attention.",
            Self::Question => "Muse has a question for you.",
            Self::Stopped => "A Muse Code task stopped. Open MuseBench for details.",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeDelivery {
    Suppressed,
    Submitted,
    Shown,
    Failed,
    Unsupported,
    Unknown,
}
impl NoticeDelivery {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Suppressed => "suppressed",
            Self::Submitted => "submitted",
            Self::Shown => "shown",
            Self::Failed => "failed",
            Self::Unsupported => "unsupported",
            Self::Unknown => "unknown",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunAlert {
    Suppress,
    Send { notice: RunNotice, silent: bool },
}
#[derive(Default)]
pub struct RunNotifier {
    seen: VecDeque<(NotificationRunId, String, bool)>,
}
impl RunNotifier {
    pub fn mark_live_intent(&mut self, id: NotificationRunId) {
        if self.seen.iter().any(|(seen, _, _)| seen == &id) {
            return;
        }
        if self.seen.len() == 300 {
            self.seen.pop_front();
        }
        self.seen.push_back((id, "queued".into(), false));
    }
    pub fn observe(
        &mut self,
        row: &RunObservation,
        preferences: RunPreferences,
        focused: bool,
    ) -> Option<RunAlert> {
        if let Some((_, last, last_input)) = self.seen.iter_mut().find(|(id, _, _)| id == &row.id) {
            let new_question = row.status == "waiting" && row.input_pending && !*last_input;
            if *last == row.status && !new_question {
                *last_input = row.status == "waiting" && row.input_pending;
                return None;
            }
            last.clone_from(&row.status);
            *last_input = row.status == "waiting" && row.input_pending;
        } else {
            if self.seen.len() == 300 {
                self.seen.pop_front();
            }
            self.seen.push_back((row.id.clone(), row.status.clone(), row.status == "waiting" && row.input_pending));
            return None;
        }
        let notice = match row.status.as_str() {
            "completed" => RunNotice::Completed,
            "waiting" if row.input_pending => RunNotice::Question,
            "waiting" => RunNotice::Attention,
            "failed" | "interrupted" => RunNotice::Stopped,
            _ => return None,
        };
        let allowed = if notice == RunNotice::Completed {
            preferences.completion
        } else {
            preferences.attention
        };
        Some(if focused || !allowed {
            RunAlert::Suppress
        } else {
            RunAlert::Send {
                notice,
                silent: !preferences.sound,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn waiting_run_reports_a_new_question_once() {
        let id = NotificationRunId { project: "p".into(), task: "t".into(), run: "r".into() };
        let mut notifier = RunNotifier::default();
        notifier.mark_live_intent(id.clone());
        let prefs = RunPreferences { completion: true, attention: true, sound: false };
        let mut row = RunObservation { id, status: "waiting".into(), input_pending: false };
        assert_eq!(notifier.observe(&row, prefs, false), Some(RunAlert::Send { notice: RunNotice::Attention, silent: true }));
        row.input_pending = true;
        assert_eq!(notifier.observe(&row, prefs, false), Some(RunAlert::Send { notice: RunNotice::Question, silent: true }));
        assert_eq!(notifier.observe(&row, prefs, false), None);
        row.input_pending = false;
        assert_eq!(notifier.observe(&row, prefs, false), None);
        row.input_pending = true;
        assert_eq!(notifier.observe(&row, prefs, true), Some(RunAlert::Suppress));
    }
}
