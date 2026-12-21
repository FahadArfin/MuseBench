//! Format complete replies while keeping the original source for search, actions and paging.
use super::*;
use gpui_kit::base::text::{CodeBlock, TextViewStyle};
use std::time::Duration;

fn format_reply(message: &Message) -> bool {
    // Never treat a continuation as a fresh Markdown document. In particular, a
    // partial fence must not offer to copy a silently truncated code block.
    message.role == "assistant"
        && message.offset == 0
        && !message.capture_truncated
        && message.text_length <= BODY_UNITS
        && message.text_length == message.text.encode_utf16().count()
}

fn code_text(source: &str) -> String {
    // Match the text in the original rendered <pre>. The Markdown parser
    // omits the line ending before the closing fence, even for blank lines.
    if source.is_empty() {
        return String::new();
    }
    let mut text = source.replace("\r\n", "\n").replace('\r', "\n");
    text.push('\n');
    text
}

fn code_actions(
    key: &str,
    block: &CodeBlock,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let block_key = SharedString::from(format!("{key}.copy.{}", block.span.map_or(0, |s| s.start)));
    let feedback = window.use_keyed_state(block_key, cx, |_, _| None::<Instant>);
    let copied = feedback.read(cx).is_some();
    let text = block.code();
    // Fence info is authored by the reply. Only short language tags belong
    // in the action bar beside the trusted clipboard control.
    let language = block.lang().filter(|s| {
        !s.is_empty() && s.len() <= 24
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-#".contains(&b))
    });
    div()
        .flex()
        .items_center()
        .gap_2()
        .children(language)
        .child(
            Button::new("copy-code")
                .label(if copied { "Copied" } else { "Copy code" })
                .on_activate(false, move |_, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(code_text(&text)));
                    feedback.update(cx, |current, cx| {
                        let stamp = Instant::now();
                        *current = Some(stamp);
                        cx.notify();
                        cx.spawn(async move |state, cx| {
                            cx.background_executor().timer(Duration::from_secs(2)).await;
                            let _ = state.update(cx, |current, cx| {
                                if *current == Some(stamp) {
                                    *current = None;
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    });
                }),
        )
}

pub(super) fn render(message: &Message, body: &str, complete: Option<&SharedString>, cx: &App) -> AnyElement {
    let expanded = complete.is_some();
    let text = match complete {
        Some(text) => text.clone(),
        None if format_reply(message) && !body.is_empty() => body.to_owned().into(),
        None => return div().child(body.to_owned()).into_any_element(),
    };
    let key = SharedString::from(format!(
        "ordinary.answer.{}.{}.{}.{}",
        message.id, message.revision, message.offset, expanded
    ));
    // Actions float over the top right of each code block. Reserve their row
    // above the first line, including for fences without a language.
    let style = TextViewStyle::from_theme(&gpui_kit::base::Theme::global(cx));
    let code = style.code_block().clone().pt(px(46.));
    let view = crate::ordinary_safe_markdown::view(key.clone(), text)
        .scrollable(expanded)
        .style(style.with_code_block(code))
        .code_block_actions(move |block, w, cx| code_actions(&key, block, w, cx));
    if expanded {
        // The scrolling text view virtualizes its blocks inside a bounded
        // viewport. Only the explicitly opened complete reply uses this path.
        div().w_full().min_w_0().h(px(280.)).overflow_hidden().child(view).into_any_element()
    } else {
        view.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn only_whole_replies_offer_block_copy() {
        let mut message: Message = serde_json::from_value(serde_json::json!({
            "id":"m", "revision":"r", "role":"assistant", "text":"🌲", "offset":0, "textLength":2
        }))
        .unwrap();
        assert!(format_reply(&message));
        message.capture_truncated = true;
        assert!(!format_reply(&message));
        message.capture_truncated = false;
        message.offset = BODY_UNITS;
        assert!(!format_reply(&message));
        message.offset = 0;
        message.text_length = BODY_UNITS + 1;
        assert!(!format_reply(&message));
        message.text_length = 2;
        message.role = "user".into();
        assert!(!format_reply(&message));
        assert_eq!(code_text("  a\r\n🌲\r\n"), "  a\n🌲\n\n");
        assert_eq!(code_text(""), "");
    }
}
