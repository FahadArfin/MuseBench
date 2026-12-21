//! Keep the draft intact until the user confirms a specific project file.
use super::*;

const THRESHOLD: usize = 32 * 1024;
const MAX_BYTES: usize = 1024 * 1024;

pub(super) struct Review {
    stamp: u128,
    pages: Vec<String>,
    index: usize,
    bytes: usize,
    failed: bool,
}

fn needs_review(text: &str, retained_units: usize) -> bool {
    text.len() >= THRESHOLD || retained_units.saturating_add(text.encode_utf16().count()) > 16_000
}

// Budget serialized UTF-16 units as in draft_file_snapshot. Leave space for
// the object keys, generated filename, hash and JSON string delimiters.
fn split(text: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut start = 0;
    let mut used = 0;
    for (offset, ch) in text.char_indices() {
        let cost = match ch {
            '"' | '\\' | '\n' | '\r' | '\t' | '\x08' | '\x0c' => 2,
            '\0'..='\x1f' => 6,
            _ => ch.len_utf16(),
        };
        if used + cost > 23_498 {
            pages.push(text[start..offset].to_owned());
            start = offset;
            used = 0;
        }
        used += cost;
    }
    pages.push(text[start..].to_owned());
    pages
}

impl Files {
    pub(in crate::ordinary_startup_view::composer) fn failed_paste(&self) -> bool {
        self.paste.as_ref().is_some_and(|review| review.failed)
    }

    pub(in crate::ordinary_startup_view::composer) fn mark_paste_failed(&mut self, stamp: u128) {
        if let Some(review) = self.paste.as_mut().filter(|review| review.stamp == stamp) {
            review.failed = true;
        }
    }

    pub(in crate::ordinary_startup_view::composer) fn reset_paste(&mut self) {
        self.paste = None;
        self.undo = None;
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view::composer) fn clipboard_trigger(
        &self, disabled: bool, cx: &mut Context<Self>,
    ) -> Button {
        let owner = self.selected.clone();
        Button::new("ordinary.paste.review").ghost().icon(ShellIcon::ClipboardPaste)
            .tooltip("Review clipboard text").accessibility_label("Review clipboard text")
            .on_activate(disabled || self.busy() || self.composer.busy() || !self.composer_available()
                || self.temporary_chat.open() || self.composer_review_open() || self.composer.files.reviewing_paste(),
                cx.listener(move |view, _, w, cx| {
                    if view.selected == owner { view.review_clipboard_text(true, w, cx); }
                }))
    }

    pub(in crate::ordinary_startup_view::composer) fn preserve_pending_paste(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.composer.files.reviewing_paste() {
            return false;
        }
        self.composer.status = "Finish or cancel the current paste review before pasting again.".into();
        cx.notify();
        true
    }

    pub(in crate::ordinary_startup_view::composer) fn review_clipboard_text(
        &mut self,
        explicit: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.preserve_pending_paste(cx) { return true; }
        if !self.composer_available()
            || self.busy()
            || self.composer.busy()
            || !w.is_visible() || !w.is_window_active()
            || self.composer.composing(w, cx)
            || self.temporary_chat.open()
            || self.composer_review_open()
        {
            return false;
        }
        #[cfg(feature = "standalone")]
        let clipboard_text = {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            use musebench_platform::windows_services::read_clipboard_text_snapshot;
            let hwnd = match w.window_handle().map(|handle| handle.as_raw()) {
                Ok(RawWindowHandle::Win32(handle)) => Some(handle.hwnd.get()),
                _ => None,
            };
            hwnd.and_then(|hwnd| {
                let sequence = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
                read_clipboard_text_snapshot(hwnd, sequence)
            })
        };
        #[cfg(not(feature = "standalone"))]
        let clipboard_text = cx.read_from_clipboard().and_then(|c| c.text());
        let Some(text) = clipboard_text.filter(|t| !t.is_empty())
        else {
            if explicit {
                self.composer.status = "No readable clipboard text to review. For images, use the image control or paste into the draft.".into();
                cx.notify();
            }
            return false;
        };
        self.review_text_snapshot(explicit, text, cx)
    }

    #[cfg(feature = "standalone")]
    pub(in crate::ordinary_startup_view::composer) fn review_keyboard_clipboard_text(
        &mut self,
        hwnd: isize,
        sequence: u32,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use musebench_platform::windows_services::read_clipboard_text_snapshot;
        if self.preserve_pending_paste(cx) { return true; }
        if !self.composer_available() || self.busy() || self.composer.composing(w,cx)
            || self.temporary_chat.open() || self.composer_review_open() {
            return true;
        }
        let Some(text) = read_clipboard_text_snapshot(hwnd, sequence) else {
            self.composer.status = "Clipboard text changed, is unavailable, or exceeds the 1 MiB review limit. Copy it again.".into();
            cx.notify();
            return true;
        };
        if text.is_empty() { return true; }
        // Never pass this gesture back to the clipboard reader. The native
        // edit and the review fallback both consume the same captured value.
        let review = if text.len() >= THRESHOLD {
            Some(text)
        } else {
            self.composer.input.update(cx, |input, cx| {
                input.paste_snapshot_bounded(text, 16_000, w, cx).err()
            })
        };
        if let Some(text) = review { self.review_text_snapshot(true, text, cx); }
        true
    }

    fn review_text_snapshot(&mut self, explicit: bool, text: String, cx: &mut Context<Self>) -> bool {
        if self.preserve_pending_paste(cx) { return true; }
        let input = self.composer.input.read(cx);
        let range = input.selected_range();
        let value = input.value();
        let retained = value
            .get(..range.start)
            .unwrap_or_default()
            .encode_utf16()
            .count()
            + value
                .get(range.end..)
                .unwrap_or_default()
                .encode_utf16()
                .count();
        if !explicit && !needs_review(&text, retained) {
            return false;
        }
        if text.len() > MAX_BYTES || text.contains('\0') {
            self.composer.status = "Paste review supports up to 1 MiB of text without null characters. Copy a smaller section.".into();
        } else {
            self.composer.files.paste = Some(Review {
                stamp: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos(),
                pages: split(&text),
                index: 0,
                bytes: text.len(),
                failed: false,
            });
            self.composer.status.clear();
        }
        cx.notify();
        true
    }

    pub(super) fn paste_controls(
        &self,
        mut panel: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.temporary_chat.open()
            || self.composer.bound != self.selected
            || self.composer.close_review
            || (self.composer.state != State::Ready && !self.composer.files.failed_paste())
        {
            return panel;
        }
        let files = &self.composer.files;
        let selection = self.selected.clone();
        if let Some(review) = &files.paste {
            let stamp = review.stamp;
            let failed = review.failed;
            let i = review.index;
            let page = &review.pages[i];
            let n = review.pages.len();
            panel = panel.child(format!("Paste review · {} UTF-8 bytes · Part {} of {n} · {} bytes selected",
                    review.bytes, i+1, page.len()))
                .child(div().id("ordinary.paste.preview").max_h(px(140.)).overflow_y_scroll().child(page.clone()))
                .child(if review.failed {
                    format!("Attachment was not confirmed. Check the project for pasted-text-{stamp}.txt and the saved attachments before attempting a new attachment. Copy any retained part before discarding this review. The earlier operation will not be retried here.")
                } else {
                    format!("Creates pasted-text-{stamp}.txt in the project and attaches only the displayed part. Check for secrets. Project files may sync or enter version control.")
                });
            if disabled && !review.failed {
                panel = panel.child("Finish editing and save the draft before attaching.");
            }
            let mut actions = div().flex().flex_wrap().gap_2();
            for (id, label, next) in [
                ("ordinary.paste.back", "Previous part", i.checked_sub(1)),
                (
                    "ordinary.paste.next",
                    "Next part",
                    (i + 1 < n).then_some(i + 1),
                ),
                ("ordinary.paste.cancel", if review.failed { "Discard retained paste review" } else { "Cancel paste" }, None),
            ] {
                let owner = selection.clone();
                actions = actions.child(Button::new(id).label(label).on_activate(
                    next.is_none() && id != "ordinary.paste.cancel",
                    cx.listener(move |v, _, w, cx| {
                        if v.section != Section::Code || v.selected != owner || v.composer.bound != owner || v.composer.busy()
                            || v.closing || v.opening || v.composer.close_review || v.temporary_chat.open()
                            || !w.is_visible() || !w.is_window_active() { return; }
                        if let Some(p) = v
                            .composer
                            .files
                            .paste
                            .as_mut()
                            .filter(|p| p.stamp == stamp && p.index == i && p.failed == failed)
                        {
                            if let Some(index) = next {
                                p.index = index;
                            } else {
                                v.composer.files.paste = None;
                            }
                            cx.notify();
                        }
                    }),
                ));
            }
            if review.failed {
                return panel.child("Copying uses the Windows clipboard and may expose private text to other applications. Review the displayed part before copying.")
                    .child(actions.child(Button::new("ordinary.paste.copy_recovery").label("Copy displayed retained text")
                        .on_activate(false, cx.listener(move |v, _, w, cx| {
                            if v.section != Section::Code || v.selected != selection || v.composer.bound != selection || v.composer.busy()
                                || v.closing || v.opening || v.composer.close_review || v.temporary_chat.open()
                                || !w.is_visible() || !w.is_window_active()
                                || v.composer.composing(w,cx) { return; }
                            let Some(p) = v.composer.files.paste.as_ref().filter(|p| p.failed && p.stamp == stamp && p.index == i) else { return; };
                            let text = p.pages[i].clone();
                            v.composer.status = if crate::ordinary_startup_view::feedback::copy_report(text,cx) {
                                "Retained paste text copied. The attachment is still unconfirmed."
                            } else { "Clipboard unavailable. The retained review is still available." }.into();
                            cx.notify();
                        }))));
            }
            return panel.child(
                actions.child(
                    Button::new("ordinary.paste.attach")
                        .label("Create file and attach displayed text")
                        .on_activate(
                            disabled || self.busy(),
                            cx.listener(move |v, _, w, cx| {
                                if v.selected != selection
                                    || !v.composer_available()
                                    || v.temporary_chat.open()
                                {
                                    return;
                                }
                                if let Some(p) = v
                                    .composer
                                    .files
                                    .paste
                                    .as_ref()
                                    .filter(|p| !p.failed && p.stamp == stamp && p.index == i)
                                {
                                    v.update_draft_files(
                                        Operation::Paste(stamp, p.pages[i].clone()),
                                        w,
                                        cx,
                                    );
                                }
                            }),
                        ),
                ),
            );
        }
        if let Some(file) = &files.undo {
            if let Some(i) = files
                .attached
                .as_ref()
                .and_then(|rows| rows.iter().position(|r| r == file))
            {
                let row = file.clone();
                panel = panel.child(
                    Button::new("ordinary.paste.undo")
                        .label(format!("Undo attachment · Keep {} on disk", file.path))
                        .on_activate(
                            disabled,
                            cx.listener(move |v, _, w, cx| {
                                if v.composer.files.undo.as_ref() == Some(&row)
                                    && v.composer_available()
                                {
                                    v.update_draft_files(Operation::Remove(i, row.clone()), w, cx);
                                }
                            }),
                        ),
                );
            }
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use ::core::prelude::v1::test;
    use super::*;

    #[cfg(windows)]
    struct SnapshotPasteFixture(Entity<TextareaState>);

    #[cfg(windows)]
    impl Render for SnapshotPasteFixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(Textarea::new(&self.0))
        }
    }

    // Exercise the same GPUI field as the saved composer in a test window.
    // The fixture passes captured strings directly and never opens the Windows
    // clipboard or an ordinary profile.
    #[cfg(windows)]
    #[gpui_kit::test]
    fn snapshot_paste_utf16_boundary_and_undo(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::component::input::Undo;
        cx.update(gpui_kit::init);
        let (window, fixture) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let input = cx.new(|cx| TextareaState::new(window, cx));
                cx.new(|_| SnapshotPasteFixture(input))
            }).unwrap()
        });
        let input = cx.update(|cx| fixture.read(cx).0.clone());
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            input.update(cx, |field, cx| {
                field.set_value("A😀B", window, cx);
                field.focus(window, cx);
                field.set_selected_range(1..5, cx);
                assert_eq!(field.paste_snapshot_bounded("界🙂".into(), 4, window, cx),
                    Err("界🙂".into()));
                assert_eq!(field.value(), "A😀B");
                assert_eq!(field.selected_range(), 1..5);
                assert_eq!(field.paste_snapshot_bounded("界🙂".into(), 5, window, cx), Ok(()));
                assert_eq!(field.value(), "A界🙂B");
            });
            window.refresh();
            window.draw(cx).clear(cx);
        }).unwrap();
        cx.dispatch_action(window, Undo);
        cx.update(|cx| {
            assert_eq!(input.read(cx).value(), "A😀B");
            assert_eq!(input.read(cx).selected_range(), 1..5);
        });
    }

    #[cfg(windows)]
    #[gpui_kit::test]
    fn snapshot_paste_projects_each_cursor_and_undoes_one_batch(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::component::input::Undo;
        cx.update(gpui_kit::init);
        let (window, fixture) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let input = cx.new(|cx| TextareaState::new(window, cx));
                cx.new(|_| SnapshotPasteFixture(input))
            }).unwrap()
        });
        let input = cx.update(|cx| fixture.read(cx).0.clone());
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            input.update(cx, |field, cx| {
                field.set_value("abc\nxyz", window, cx);
                field.focus(window, cx);
                field.set_selected_range(1..2, cx);
                field.add_selection(5..6, cx);
                // Two lines distribute to two selections; the separator does
                // not become part of the inserted text.
                assert_eq!(field.paste_snapshot_bounded("😀\n界".into(), 7, window, cx),
                    Err("😀\n界".into()));
                assert_eq!(field.value(), "abc\nxyz");
                assert_eq!(field.paste_snapshot_bounded("😀\n界".into(), 8, window, cx), Ok(()));
                assert_eq!(field.value(), "a😀c\nx界z");
            });
            window.refresh();
            window.draw(cx).clear(cx);
        }).unwrap();
        cx.dispatch_action(window, Undo);
        cx.update(|cx| assert_eq!(input.read(cx).value(), "abc\nxyz"));

        cx.update_window(window, |_, window, cx| {
            input.update(cx, |field, cx| {
                // After one undo, both original selections must still be
                // active: a single line is replicated at each cursor.
                assert_eq!(field.paste_snapshot_bounded("😀".into(), 8, window, cx),
                    Err("😀".into()));
                assert_eq!(field.value(), "abc\nxyz");
                assert_eq!(field.paste_snapshot_bounded("😀".into(), 9, window, cx), Ok(()));
                assert_eq!(field.value(), "a😀c\nx😀z");
            });
            window.refresh();
            window.draw(cx).clear(cx);
        }).unwrap();
        cx.dispatch_action(window, Undo);
        cx.update(|cx| assert_eq!(input.read(cx).value(), "abc\nxyz"));
    }
    #[::core::prelude::v1::test]
    fn paste_review_counts_bytes_and_the_retained_draft() {
        assert!(!needs_review("a", 15_999));
        assert!(needs_review("ab", 15_999));
        assert!(needs_review(&"界".repeat(11_000), 0));
        assert!(!needs_review(&"界".repeat(10_000), 0));
    }
    #[::core::prelude::v1::test]
    fn paste_parts_fit_the_serialized_file_budget_and_rejoin_exactly() {
        let text = "ab😀\r\n\t\"\\\x01".repeat(8000);
        let parts = split(&text);
        assert!(parts.len() > 1);
        assert_eq!(parts.concat(), text);
        assert!(
            parts
                .iter()
                .all(|p| serde_json::to_string(p).unwrap().encode_utf16().count() <= 23_500)
        );
    }
}
