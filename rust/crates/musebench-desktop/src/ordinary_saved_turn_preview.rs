use super::*;

pub(super) type ResponsePreview = reply_stream::ReplyText;

#[derive(Clone, Copy)]
pub(super) enum Stage {
    Checking,
    Probe(&'static str),
    Started,
    Accepted,
}
impl Stage {
    pub(super) fn notice(self) -> &'static str {
        match self {
            Self::Checking => "Checking Muse CLI and the project settings…",
            Self::Probe(message) => message,
            Self::Started => "Muse CLI started. Waiting for the provider to accept the input…",
            Self::Accepted => "Muse accepted the prompt. Waiting for its response…",
        }
    }
}

// One writer and one GPUI consumer per owned run. The parser bounds the
// complete response, so a delayed or hidden window cannot grow this beyond
// the original 200,000 UTF-16-unit limit or accumulate per-event objects.
#[derive(Default)]
pub(super) struct Update {
    pub stage: Option<Stage>,
    pub text: String,
    pub prompt_id: Option<String>,
    pub closed: bool,
}
impl Update {
    pub(super) fn accept(&mut self, event: SavedTurnProgress<'_>) {
        match event {
            SavedTurnProgress::Checking => self.stage = Some(Stage::Checking),
            SavedTurnProgress::Probe(stage) | SavedTurnProgress::ReadinessFailed { message: stage, .. } => self.stage = Some(Stage::Probe(stage)),
            SavedTurnProgress::Admitted(id) => self.prompt_id = Some(id.to_owned()),
            SavedTurnProgress::Started => self.stage = Some(Stage::Started),
            SavedTurnProgress::Accepted => self.stage = Some(Stage::Accepted),
            SavedTurnProgress::Output(suffix) => self.text.push_str(suffix),
        }
    }
}


impl LocalCli {
    fn visible_saved_reply(&self, selected: &Option<Selection>) -> bool {
        if self.owner.is_none() || self.owner != *selected || self.turn.reviewer_active || self.live.connected() {
            return false;
        }
        if let Some(d) = &self.turn.delivery {
            match d.phase {
                DeliveryPhase::Failed { .. } | DeliveryPhase::NeedsSandbox => return false,
                DeliveryPhase::Committing | DeliveryPhase::Preparing | DeliveryPhase::HistoryUnavailable => return true,
                DeliveryPhase::Running => {}
            }
        }
        self.turn.active()
            && self.turn.cancel.as_ref().is_some_and(|c| !c.load(Ordering::Acquire))
            // A pending chat is visible before its navigation grant goes live.
            // Only a live grant can authorize switching away.
            && (self.turn.inline() || self.navigation.as_ref().is_none_or(|grant| grant.is_active()))
            && self.access.as_ref().is_none_or(|access| access.connection.is_connected())
    }

    pub(in crate::ordinary_startup_view) fn live_reply_text(
        &mut self, selected: &Option<Selection>,
    ) -> Option<&mut ResponsePreview> {
        if self.visible_saved_reply(selected) {
            Some(&mut self.turn.preview)
        } else if self.owner.is_some() && self.owner == *selected {
            self.live.reply_text_mut()
        } else {
            None
        }
    }

    pub(in crate::ordinary_startup_view) fn live_reply(
        &self, selected: &Option<Selection>, messages: &[Message],
    ) -> Option<reply_stream::LiveReply<'_>> {
        if self.visible_saved_reply(selected) {
            Some(reply_stream::LiveReply {
                inline: self.turn.inline(),
                prompt: self.turn.delivery.as_ref().filter(|d| {
                    d.prompt_id.as_ref().is_none_or(|id| !messages.iter().rev().any(|m| &m.id == id))
                }).map(|d| d.text.as_str()),
                reply: &self.turn.preview,
            })
        } else if self.owner.is_some() && self.owner == *selected {
            Some(reply_stream::LiveReply { inline: false, prompt: None, reply: self.live.reply_text()? })
        } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn coalesced_unicode_keeps_every_byte_and_receipt_state() {
        let mut pending = Update::default();
        let expected = format!("{}🧭{}Ω", "x".repeat(4095), "界".repeat(4096));
        pending.accept(SavedTurnProgress::Admitted("prompt"));
        pending.accept(SavedTurnProgress::Accepted);
        for chunk in [&expected[..4095], &expected[4095..]] {
            pending.accept(SavedTurnProgress::Output(chunk));
        }
        let mut view = ResponsePreview::default();
        view.append(&pending.text);
        view.finish();
        assert_eq!(view.visible(), expected);
        assert_eq!(pending.prompt_id.as_deref(), Some("prompt"));
        assert!(matches!(pending.stage, Some(Stage::Accepted)));
    }
}
