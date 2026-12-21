use super::*;
use sha2::{Digest,Sha256};

// This preview never pins the database while a person reads the conversation.
// Copy and Save each recapture from the same owner and compare the revision.
pub(in crate::ordinary_startup_view::history_tools) struct Share {
    id: u64,
    target: Target,
    revision: [u8; 32],
    original: Zeroizing<String>,
    original_digest: [u8;32],
    filtered: Option<(Zeroizing<String>, usize)>,
    filtered_digest: Option<[u8;32]>,
    masked: bool,
    pages: Vec<std::ops::Range<usize>>,
    page: usize,
    truncated: usize,
    legacy: bool,
}

fn pages(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut pages = Vec::new();
    let mut start = 0;
    while start < text.len() {
        let mut end = (start + 8192).min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let part = &text[start..end];
        if let Some((line, _)) = part.match_indices('\n').nth(149) {
            end = start + line + 1;
        } else if end < text.len() {
            if let Some(line) = part.rfind('\n').filter(|&at| at >= part.len() / 2) {
                end = start + line + 1;
            }
        }
        pages.push(start..end);
        start = end;
    }
    pages
}

#[cfg(test)]
#[core::prelude::v1::test]
fn share_pages_preserve_every_byte_at_line_and_multibyte_boundaries() {
    let text = format!(
        "{}🌙{}\r\n{}尾",
        "x".repeat(8191),
        "月".repeat(4000),
        "a\r\n".repeat(500)
    );
    let ranges = pages(&text);
    assert!(ranges.len() > 4);
    let mut offset = 0;
    for range in ranges {
        assert_eq!(range.start, offset);
        assert!((1..=8192).contains(&range.len()));
        let page = text.get(range.clone()).unwrap();
        assert!(page.matches('\n').count() <= 150);
        offset = range.end;
    }
    assert_eq!(offset, text.len());
}

// Keep the complete projection in a caller-owned zeroizing buffer. The
// platform invokes the same deterministic routine before and during Save.
fn filtered_transcript(markdown:&str)->Option<(Zeroizing<String>,usize)> {
    let mut filtered=Zeroizing::new(String::new());
    let hidden=musebench_core::chat_transcript::share::filtered_markdown(markdown,&mut filtered)?;
    Some((filtered,hidden))
}

#[cfg(test)]
#[core::prelude::v1::test]
fn share_filter_covers_blocks_across_pages_and_preserves_unicode_and_endings() {
    let raw = format!("月\r\nAuthorization:\r\n\r\nexample\r\n-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n尾", "a ".repeat(5000));
    let (masked, hidden) = filtered_transcript(&raw).unwrap();
    assert_eq!(hidden, 6);
    assert_eq!(masked.as_str(), "月\r\n[redacted]\r\n\r\n\r\n\n\n\n尾");
    let (plain,count)=filtered_transcript("ordinary text\n").unwrap();
    assert_eq!(count,0);
    assert_eq!(plain.as_str(),"ordinary text\n");
    let (masked, count) = filtered_transcript("first\nuser@example.test\nsecond\nhttps://example.test").unwrap();
    assert_eq!(count, 2);
    assert_eq!(masked.as_str(), "first\n[redacted]\nsecond\n[redacted]");
}

static NEXT_SHARE: AtomicU64 = AtomicU64::new(1);

impl Share {
    pub(super) fn displayed(&self) -> &str {
        if self.masked {
            self.filtered.as_ref().map_or("", |(text, _)| text.as_str())
        } else {
            self.original.as_str()
        }
    }

    pub(super) fn masked(&self) -> bool { self.masked }

    pub(super) fn new(target: Target, body: &Transcript) -> Option<Self> {
        let revision = body.clipboard_revision().ok()?;
        let original = Zeroizing::new(body.clipboard_markdown().ok()?.to_owned());
        let original_digest=Sha256::digest(original.as_bytes()).into();
        let (masked_text,hidden)=filtered_transcript(&original)?;
        let filtered=(hidden>0).then_some((masked_text,hidden));
        let filtered_digest=filtered.as_ref().map(|(text,_)|Sha256::digest(text.as_bytes()).into());
        let pages = pages(filtered.as_ref().map_or(original.as_str(), |(text, _)| text.as_str()));
        if pages.is_empty() {
            return None;
        }
        Some(Self {
            id: NEXT_SHARE.fetch_add(1, Ordering::Relaxed),
            target,
            revision,
            original,
            original_digest,
            masked: filtered.is_some(),
            filtered,
            filtered_digest,
            pages,
            page: 0,
            truncated: body.truncated,
            legacy: body.coverage.as_deref() == Some("retained-legacy"),
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ordinary_startup_view::history_tools) struct ShareSaveReview {
    id:u64,
    pub(in crate::ordinary_startup_view::history_tools) revision:[u8;32],
    pub(in crate::ordinary_startup_view::history_tools) digest:[u8;32],
    pub(in crate::ordinary_startup_view::history_tools) bytes:usize,
    pub(in crate::ordinary_startup_view::history_tools) hidden:Option<usize>,
}

impl Share {
    fn save_review(&self)->Option<ShareSaveReview>{
        let (digest,hidden)=if self.masked {
            (self.filtered_digest?,Some(self.filtered.as_ref()?.1))
        } else {
            (self.original_digest,None)
        };
        Some(ShareSaveReview{id:self.id,revision:self.revision,digest,
            bytes:self.displayed().len(),hidden})
    }
}

#[derive(Clone, Copy)]
enum Action {
    Page(usize),
    Copy,
    Save,
    ToggleFilter,
    Close,
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view::history_tools) fn share_revision(
        &self,
    ) -> Option<[u8; 32]> {
        let share = self.history_tools.share.as_ref()?;
        share.target.current(self).then_some(share.revision)
    }

    pub(in crate::ordinary_startup_view::history_tools) fn share_save_review(&self)->Option<ShareSaveReview>{
        let share=self.history_tools.share.as_ref()?;
        if !share.target.current(self) || self.history_tools.dataset_private(){return None;}
        share.save_review()
    }

    pub(super) fn copy_operation_current(&self, operation: Operation) -> bool {
        if self.history_tools.dataset_private() { return false; }
        match operation {
            Operation::CopyReviewed(id, revision) => self
                .history_tools
                .share
                .as_ref()
                .is_some_and(|share| share.id == id && share.revision == revision),
            _ => self.history_tools.share.is_none(),
        }
    }

    fn share_action(
        &mut self,
        id: u64,
        page: usize,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.response_actions.pending()
            || !w.is_visible()
            || !w.is_window_active()
            || shortcuts::native_composition()
        {
            return;
        }
        let Some(share) = self.history_tools.share.as_ref() else {
            return;
        };
        if id != share.id || page != share.page || !share.target.current(self) {
            return;
        }
        match action {
            Action::Page(new_page) => {
                if new_page >= share.pages.len() {
                    return;
                }
                if let Some(share) = &mut self.history_tools.share {
                    share.page = new_page;
                }
            }
            Action::Copy => {
                self.prepare_chat_copy(
                    share.target.clone(),
                    Operation::CopyReviewed(id, share.revision),
                    w,
                    cx,
                );
            }
            Action::Save => {
                self.export_saved_chat(Source::ChatClipboard, w, cx);
            }
            Action::ToggleFilter => {
                let Some(share) = self.history_tools.share.as_mut().filter(|s| s.filtered.is_some()) else {return};
                // Invalidate buttons and pending operations from the other projection.
                share.id = NEXT_SHARE.fetch_add(1, Ordering::Relaxed);
                share.masked = !share.masked;
                share.page = 0;
                share.pages = pages(share.displayed());
            }
            Action::Close => {
                self.history_tools.share = None;
                self.history_tools
                    .input
                    .update(cx, |input, cx| input.focus(w, cx));
                self.status = "Share preview closed.".into();
            }
        }
        cx.notify();
    }

    pub(in crate::ordinary_startup_view::history_tools) fn share_controls(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let share = self.history_tools.share.as_ref()?;
        if !share.target.current(self) {
            return None;
        }
        let id = share.id;
        let page = share.page;
        let count = share.pages.len();
        let text = share
            .displayed()
            .get(share.pages.get(page)?.clone())?
            .to_owned();
        let key =
            |part: &str| SharedString::from(format!("ordinary.history.share.{id}.{page}.{part}"));
        let button = |part: &str,
                      label: &'static str,
                      disabled: bool,
                      action: Action,
                      cx: &mut Context<Self>| {
            Button::new(key(part)).label(label).on_activate(
                busy || disabled || self.response_actions.pending(),
                cx.listener(move |v, _, w, cx| v.share_action(id, page, action, w, cx)),
            )
        };
        let mut panel = div().flex().flex_col().gap_1().min_w_0()
            .child(div().id(key("heading")).role(Role::Heading).child("Share chat · Markdown preview"))
            .child(div().id(key("scope")).role(Role::Group).aria_label("Transcript audience and contents")
                .flex().flex_col().gap_1()
                .child(format!("Markdown · {} bytes · Preview parts {count}", share.displayed().len()))
                .child("Copy and Save include all parts of the currently reviewed projection. Anyone with access to the clipboard or saved file can read it. Markdown files are unencrypted.")
                .child("The original includes the title, retained user and Muse text, and available image names and comments. Review for private information before sharing.")
                .child("Excludes system messages, unsent drafts, attached image data, project files and browser notes. No live chat access is granted."));
        panel = panel.child("Local filtering looks for common credentials, paths, email addresses and links. It can miss private text. Original and filtered Markdown are limited to 16 MiB each.");
        if let Some((_, hidden)) = &share.filtered {
            let (notice, toggle) = if share.masked {
                (format!("Filtered preview · {hidden} lines hidden. Copy and Save keep them hidden. Filtered Save requires a new .md file."), "Show original text")
            } else {
                (format!("Original preview · {hidden} flagged lines visible. Copy and Save include them."), "Hide flagged lines")
            };
            panel = panel.child(div().id(key("warning")).role(Role::Status).child(notice))
                .child(button("filter", toggle, false, Action::ToggleFilter, cx));
        }
        if share.legacy {
            panel =
                panel.child("This older chat includes only the messages retained by MuseBench.");
        }
        if share.truncated > 0 {
            panel = panel.child(format!(
                "Shortened message captures marked in the text · {}",
                share.truncated
            ));
        }
        if count > 1 {
            panel = panel.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(button(
                        "previous",
                        "Previous part",
                        page == 0,
                        Action::Page(page.saturating_sub(1)),
                        cx,
                    ))
                    .child(format!("Part {} of {count}", page + 1))
                    .child(button(
                        "next",
                        "Next part",
                        page + 1 >= count,
                        Action::Page(page + 1),
                        cx,
                    )),
            );
        }
        let actions = div().flex().flex_wrap().gap_2()
            .child(button("close", "Close preview", false, Action::Close, cx))
            .child(button("copy", if share.masked { "Copy filtered transcript" } else { "Copy transcript" }, false, Action::Copy, cx))
            .child(button("save", if share.masked { "Save filtered Markdown…" } else { "Save Markdown…" },
                share.save_review().is_none(), Action::Save, cx));
        Some(
            panel
                .child(
                    div()
                        .id(key("preview"))
                        .role(Role::Group)
                        .aria_label("Shared transcript preview")
                        .border_1()
                        .border_color(cx.theme().border)
                        .p_2()
                        .min_w_0()
                        .max_h(px(155.))
                        .overflow_scroll()
                        .child(
                            div()
                                .id(key("text"))
                                .role(Role::Label)
                                .whitespace_nowrap()
                                .aria_value(text.clone())
                                .child(text),
                        ),
                )
                .child(actions),
        )
    }
}
