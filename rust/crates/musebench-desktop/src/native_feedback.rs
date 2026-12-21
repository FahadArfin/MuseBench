//! Native presentation of the source feedback dialog's local-copy-only policy.
use crate::continuation_shell::NativeSurface;
use gpui_kit::{
    component::{
        button::Button,
        input::{Textarea, TextareaState},
        Disableable,
    },
    *,
};
use musebench_platform::background::OwnerReceipt;
use serde::Deserialize;
use std::rc::Rc;
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedbackMetadata {
    pub runtime: String,
    pub transport: String,
    pub version: String,
}
impl FeedbackMetadata {
    pub fn valid(&self) -> bool {
        [&self.runtime, &self.transport, &self.version]
            .into_iter()
            .all(|v| v.len() <= 160 && !v.chars().any(char::is_control))
    }
}
fn report(metadata: &FeedbackMetadata, value: &str) -> String {
    // The metadata has no verified sandbox state. Do not claim one in a report.
    format!("MuseBench feedback\n\n{value}\n\nRuntime: {}\nTransport: {}\nVersion: {}\nSandbox: unknown",
        metadata.runtime, metadata.transport, metadata.version)
}
fn feedback_error(value: &str) -> Option<&'static str> {
    if value.trim().is_empty() { Some("Describe the issue before copying.") }
    else if value.contains('\0') { Some("Remove the zero character before copying the report.") }
    else if value.encode_utf16().count() > 4000 { Some("Shorten feedback to at most 4,000 UTF-16 units.") }
    else { None }
}
struct Feedback {
    input: Entity<TextareaState>,
    metadata: FeedbackMetadata,
    status: String,
}
pub fn surface(metadata: FeedbackMetadata, window: &mut Window, cx: &mut App) -> NativeSurface {
    let view = cx.new(|cx| Feedback {
        input: cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 12)
                .placeholder("What happened? What did you expect?")
        }),
        metadata,
        status: String::new(),
    });
    NativeSurface {
        view: view.into(),
        owner_id: "feedback-local".into(),
        close: Rc::new(|_, _, _| Some(OwnerReceipt::confirmed("feedback-local"))),
    }
}
impl Render for Feedback {
    #[inline(never)]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let value = self.input.read(cx).value().to_string();
        div().size_full().p_6().flex().flex_col().gap_3()
            .child("Feedback")
            .child("Describe the issue, then copy a report to share yourself. MuseBench does not send feedback or logs automatically.")
            .child(Textarea::new(&self.input).accessibility_id("feedback.text").aria_label("Feedback"))
            .children(feedback_error(&value).map(|message| div().id("feedback.validation").role(Role::Status).child(message)))
            .child(Button::new("feedback.copy").label("Copy report").disabled(feedback_error(&value).is_some()).on_click(cx.listener(|this,_,_,cx|{
                let value=this.input.read(cx).value().to_string();if feedback_error(&value).is_some(){return;}
                cx.write_to_clipboard(ClipboardItem::new_string(report(&this.metadata, &value)));
                this.status="Report copied.".into();cx.notify();
            })))
            .child(self.status.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn feedback_copy_requires_complete_clipboard_text() {
        assert!(feedback_error(" ").is_some());
        assert!(feedback_error("before\0after").is_some());
        assert!(feedback_error(&"😀".repeat(2000)).is_none());
        assert!(feedback_error(&"😀".repeat(2001)).is_some());
    }

    #[::core::prelude::v1::test]
    fn feedback_report_preserves_input_without_claiming_sandbox_state() {
        let metadata = FeedbackMetadata { runtime: "native".into(), transport: "local".into(), version: "test".into() };
        let output = report(&metadata, "A multiline issue\nwith details");
        assert!(output.contains("A multiline issue\nwith details"));
        assert!(output.contains("Runtime: native\nTransport: local\nVersion: test\nSandbox: unknown"));
    }
}
