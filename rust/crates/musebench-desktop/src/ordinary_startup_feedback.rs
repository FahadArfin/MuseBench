//! Ephemeral feedback editor shared by the tray and /feedback.
use super::*;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};

#[path = "ordinary_issue_draft.rs"]
mod issue;

pub(super) struct Feedback {
    inputs: [Entity<TextareaState>; 3],
    _changes: [Subscription; 3],
    copied: Option<[String; 3]>,
    reviewed: Option<issue::Preview>,
    notice: &'static str,
}

impl Feedback {
    fn fields(&self, cx: &App) -> [String; 3] {
        self.inputs
            .each_ref()
            .map(|i| i.read(cx).value().to_string())
    }
    fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        native_composition()
            || self
                .inputs
                .iter()
                .any(|field| field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some()))
    }
    fn dirty(&self, cx: &App) -> bool {
        let fields = self.fields(cx);
        fields.iter().any(|s| !s.is_empty()) && self.copied.as_ref() != Some(&fields)
    }
}

impl OrdinaryStartupView {
    pub(super) fn prepare_local_feedback(
        &mut self,
        text: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.feedback.is_some()
            || self.closing
            || self.opening
            || native_composition()
            || self.document_viewer.is_some()
            || self.project_preview.active()
            || self.session_browser_open()
            || self
                .sites
                .as_ref()
                .is_some_and(|sites| sites.preview.active())
        {
            return Err("Finish the current edit before opening feedback.");
        }
        if text.encode_utf16().take(issue::LIMIT + 1).count() > issue::LIMIT || text.contains('\0')
        {
            return Err(
                "Use up to 4,000 UTF-16 units without null characters. Your draft is unchanged.",
            );
        }
        #[cfg(feature = "standalone")]
        if !self.personal_browser.suspend_for_overlay(cx) {
            cx.notify();
            return Err("Waiting for the Personal browser to finish hiding or closing.");
        }
        let inputs = [
            "What happened?",
            "What did you expect? (optional)",
            "How can someone repeat it? (optional)",
        ]
        .map(|hint| cx.new(|cx| TextareaState::new(w, cx).auto_grow(2, 6).placeholder(hint)));
        inputs[0].update(cx, |input, cx| input.set_value(text.to_owned(), w, cx));
        if inputs[0].read(cx).value().as_ref() != text {
            return Err("Could not open the complete feedback text. Your draft is unchanged.");
        }
        let changes = inputs.each_ref().map(|input| {
            cx.subscribe(input, |view, editor, event, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(pane) = view
                        .feedback
                        .as_mut()
                        .filter(|pane| pane.inputs.contains(&editor))
                    {
                        pane.copied = None;
                        pane.reviewed = None;
                        pane.notice = "";
                        cx.notify();
                    }
                }
            })
        });
        self.revoke_reviewed_requests();
        self.app_control.suspend_document_frame();
        self.feedback = Some(Feedback {
            inputs,
            _changes: changes,
            reviewed: None,
            copied: None,
            notice: "",
        });
        cx.notify();
        Ok(())
    }

    pub(super) fn focus_local_feedback(&self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(pane) = &self.feedback {
            pane.inputs[0].update(cx, |input, cx| input.focus(w, cx));
        }
    }

    pub(super) fn leave_local_feedback(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(pane) = &mut self.feedback else {
            return true;
        };
        if pane.composing(w, cx) || pane.dirty(cx) {
            #[cfg(feature = "standalone")]
            self.tray.cancel_quit();
            pane.notice = "Copy the report or discard your feedback before leaving.";
            cx.notify();
            return false;
        }
        self.close_local_feedback(w, cx);
        true
    }

    fn close_local_feedback(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.feedback = None;
        if self.section == Section::Code {
            if let Some(focus) = self.composer.focus_input(cx) {
                focus.focus(w, cx);
            }
        } else {
            self.keyboard.settings.focus(w, cx);
        }
        cx.notify();
    }

    // No logs, paths, account identifiers, chat content or untrusted host strings.
    fn feedback_details(&self) -> String {
        let runtime = self.local_cli.control_runtime(self.selected.as_ref());
        let status = match runtime["status"].as_str() {
            Some("running") => "running",
            Some("connected") => "connected",
            Some("disconnected") => "disconnected",
            _ => "unknown",
        };
        let verified = issue::cli_version(runtime["hostVersion"].as_str());
        let (transport, version, sandbox) = match runtime["transport"].as_str() {
            // Interactive MSP is launched with Full access. Restricted exec
            // verifies sandbox readiness and CLI version before connecting.
            Some("msp") if runtime["sessionInitialized"] == true => ("msp", verified, "disabled"),
            Some("exec")
                if self
                    .local_cli
                    .queue_connection()
                    .is_some_and(|c| c.is_connected())
                    && verified != "unknown" =>
            {
                ("exec", verified, "enabled")
            }
            Some("exec") => ("exec", "unknown", "unknown"),
            _ => ("unknown", "unknown", "unknown"),
        };
        let mut details = format!(
            "Desktop (native): {}\nMuse CLI: {version}\nRuntime: {status}\nTransport: {transport}\nSandbox: {sandbox}",
            env!("CARGO_PKG_VERSION")
        );
        // The held native package owner has verified these source and
        // package identities. Include only its public fixed-format digests.
        if let crate::ordinary_payload::OrdinaryPayload::Native(package) = &self.saved.inputs {
            details.push_str(&format!(
                "\nSource commit: {}\nPackage manifest SHA-256: {}\nExecutable SHA-256: {}",
                package.source_commit(), package.manifest_sha256(), package.executable_sha256(),
            ));
        }
        details
    }

    pub(super) fn render_local_feedback(&self, cx: &mut Context<Self>) -> AnyElement {
        let pane = self.feedback.as_ref().expect("open feedback editor");
        let editor = pane.inputs[0].entity_id();
        let fields = pane.fields(cx);
        let dirty = pane.dirty(cx);
        let count: usize = fields.iter().map(|s| s.encode_utf16().count()).sum();
        let details = self.feedback_details();
        let draft = issue::preview(&fields, &details);
        let reviewed = draft.is_some() && draft == pane.reviewed;
        let notice = if !issue::valid(&fields) {
            "Use up to 4,000 UTF-16 units across all fields and remove null characters."
        } else if pane.reviewed.is_some() && !reviewed {
            "The report changed. Review it again before copying."
        } else {
            pane.notice
        };
        let mut panel = div().w_full().max_w(px(660.)).flex_none().flex().flex_col().gap_2().p_4()
            .child(div().id("ordinary.feedback.title").role(Role::Heading).aria_label("Feedback")
                .font_weight(FontWeight::BOLD).child("Feedback · Issue draft"))
            .child("Review and copy a local Markdown report. Nothing is sent. Logs and chats are excluded.")
            .child("Leave out private details. The filter hides common credentials, links and paths but can miss sensitive text.");
        for (label, input) in issue::SECTIONS.into_iter().zip(&pane.inputs) {
            panel = panel
                .child(label)
                .child(Textarea::new(input).aria_label(label));
        }
        panel = panel.child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(format!("{count} / 4,000 UTF-16 units")),
        );
        if let Some(preview) = draft.as_ref().filter(|_| reviewed) {
            panel = panel
                .child(format!(
                    "Clipboard preview · {} lines redacted",
                    preview.hidden
                ))
                .child(
                    div()
                        .id("ordinary.feedback.preview")
                        .text_sm()
                        .p_2()
                        .bg(cx.theme().muted)
                        .child(preview.text.clone()),
                );
        } else {
            panel = panel.child(div().text_sm().child(details));
        }
        let panel = panel
            .child(
                div()
                    .id("ordinary.feedback.notice")
                    .role(Role::Status)
                    .aria_label(notice)
                    .child(notice),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new(if reviewed {
                            "ordinary.tray.feedback.copy"
                        } else {
                            "ordinary.feedback.review"
                        })
                        .label(if reviewed {
                            "Copy report"
                        } else {
                            "Review issue draft"
                        })
                        .on_activate(
                            draft.is_none(),
                            cx.listener(move |view, _, w, cx| {
                                let current = view.feedback_details();
                                let Some(pane) = view
                                    .feedback
                                    .as_mut()
                                    .filter(|p| p.inputs[0].entity_id() == editor)
                                else {
                                    return;
                                };
                                if pane.composing(w, cx) {
                                    return;
                                }
                                let now = pane.fields(cx);
                                let Some(preview) = issue::preview(&now, &current) else {
                                    return;
                                };
                                if now != fields || Some(&preview) != draft.as_ref() {
                                    pane.reviewed = None;
                                    pane.notice = "The report changed. Review it before copying.";
                                } else if !reviewed || pane.reviewed.as_ref() != Some(&preview) {
                                    pane.reviewed = Some(preview);
                                    pane.notice =
                                        "Check the preview for private information before copying.";
                                } else if copy_report(preview.text, cx) {
                                    pane.copied = Some(now);
                                    pane.notice = "Report copied.";
                                } else {
                                    pane.notice = "Clipboard unavailable. Try copying again.";
                                }
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        Button::new("ordinary.tray.feedback.close")
                            .label(if dirty {
                                "Discard feedback"
                            } else {
                                "Close feedback"
                            })
                            .on_activate(
                                false,
                                cx.listener(move |view, _, w, cx| {
                                    let Some(pane) = view
                                        .feedback
                                        .as_ref()
                                        .filter(|p| p.inputs[0].entity_id() == editor)
                                    else {
                                        return;
                                    };
                                    if pane.dirty(cx) == dirty && !pane.composing(w, cx) {
                                        view.close_local_feedback(w, cx);
                                    }
                                }),
                            ),
                    ),
            );
        div()
            .id("ordinary.feedback.panel")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .overflow_y_scroll()
            .role(Role::Group)
            .aria_label("Local feedback report")
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, w, cx| {
                if event.keystroke.key == "escape" {
                    view.leave_local_feedback(w, cx);
                    cx.stop_propagation();
                }
            }))
            .child(panel)
            .into_any_element()
    }
}

pub(super) fn copy_report(report: String, cx: &mut App) -> bool {
    // GPUI's clipboard write returns (). Detect a refused write without
    // reading any previously copied text, files or images.
    use windows::Win32::System::DataExchange::{
        GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    };
    const CF_UNICODETEXT: u32 = 13;
    let before = unsafe { GetClipboardSequenceNumber() };
    cx.write_to_clipboard(ClipboardItem::new_string(report));
    unsafe {
        GetClipboardSequenceNumber() != before && IsClipboardFormatAvailable(CF_UNICODETEXT).is_ok()
    }
}
