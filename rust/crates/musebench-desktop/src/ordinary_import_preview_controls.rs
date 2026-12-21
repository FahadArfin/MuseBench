use super::*;

#[derive(Clone, Copy)]
enum Edit {
    Page(usize), Mark(usize), MarkPage, MarkMatches, Clear, Read(usize,usize,usize),
    Format(Option<&'static str>), Show(Show), List, Search, ResetSearch, Save, Replace, Discard,
}

fn label(value:&str, max:usize) -> String {
    value.chars().take(max).map(|ch| if ch.is_control() || matches!(ch,
        '\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') { ' ' } else { ch }).collect()
}

// Retained-copy counts include earlier omissions. A null inherited count
// remains unknown even when this import detects additional omitted material.
fn omission_summary(retained: Option<(Option<u64>, Option<u64>)>, messages: usize, blocks: usize) -> Option<String> {
    fn count(total: Option<u64>, detected: usize) -> String {
        match total {
            Some(n) => n.to_string(),
            None if detected > 0 => format!("unknown (at least {detected} in this file)"),
            None => "unknown".into(),
        }
    }
    match retained {
        Some((m, b)) => Some(format!("Omitted messages: {} · omitted content blocks: {} (including the earlier imported copy)",
            count(m, messages), count(b, blocks))),
        None if messages != 0 || blocks != 0 => Some(format!("Omitted {messages} messages and {blocks} blocks")),
        None => None,
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn retained_omission_preview_distinguishes_unknown_from_zero() {
    assert!(omission_summary(None, 0, 0).is_none());
    assert_eq!(omission_summary(None, 1, 2).unwrap(), "Omitted 1 messages and 2 blocks");
    let summary = omission_summary(Some((None, Some(7))), 2, 0).unwrap();
    assert!(summary.contains("unknown (at least 2 in this file)"));
    assert!(summary.contains("blocks: 7"));
    assert!(omission_summary(Some((Some(0), None)), 0, 0).unwrap().contains("blocks: unknown"));
}

fn preview_action_current(rendered:u64, current:u64) -> bool { rendered == current }

#[cfg(test)]
#[::core::prelude::v1::test]
fn import_preview_rejects_old_page_controls() {
    assert!(preview_action_current(8,8));
    assert!(!preview_action_current(8,9));
    assert!(!preview_action_current(u64::MAX,0));
}

impl OrdinaryStartupView {
    fn edit_review(&mut self, generation:u64, revision:u64, edit:Edit, w:&mut Window, cx:&mut Context<Self>) {
        if self.section != Section::Imports || self.closing || self.opening
            || generation != self.import_review.generation || self.import_review.busy() { return; }
        if self.import_review.review.as_ref().is_none_or(|p| !preview_action_current(revision,p.revision)) {return;}
        if matches!(edit, Edit::Discard | Edit::Replace) {
            if matches!(edit, Edit::Replace) && self.busy() { return; }
            self.import_review.leave();
            self.status = "Preview closed.".into();
            if matches!(edit, Edit::Replace) { self.open_conversation_import(w, cx); }
            cx.notify();
            return;
        }
        let Some(p) = self.import_review.review.as_mut() else { return; };
        if p.searching || !p.valid() || p.selection != self.selected { return; }
        if p.pending_search(cx) && matches!(edit, Edit::Mark(_) | Edit::MarkMatches | Edit::MarkPage | Edit::Save) {
            return;
        }
        p.revision = p.revision.wrapping_add(1);
        p.notice.clear();
        match edit {
            Edit::List => {
                p.reading = None;
                p.viewer = attachments::Viewer::default();
            }
            Edit::Read(i,m,part) => {
                let Some(msg) = p.source.export().conversations.get(i)
                    .and_then(|c| c.messages.get(m)) else { return; };
                if part < msg.text.chars().count().div_ceil(TEXT).max(1) {
                    if p.reading.map(|(i,m,_)| (i,m)) != Some((i,m)) {
                        p.viewer = attachments::Viewer::default();
                    }
                    p.reading = Some((i,m,part));
                }
            }
            Edit::Page(offset) if offset < p.rows.len() => p.start = offset,
            Edit::Format(format) => {
                p.format = format;
                p.start = 0;
                p.filter();
            }
            Edit::Show(show) => {
                if show == Show::Selected {
                    if !p.reset_search(w, cx) { return; }
                    p.format = None;
                }
                p.show = show;
                p.start = 0;
                p.filter();
            }
            Edit::Clear => {
                p.chosen.clear();
                if p.show == Show::Selected { p.filter(); }
            }
            Edit::Mark(i) => p.toggle(i),
            Edit::MarkMatches => {
                let before = p.chosen.clone();
                for &(i, _) in &p.rows {
                    if !p.source.duplicate(i) { p.chosen.insert(i); }
                    if p.chosen.len() > SELECTED_CONVERSATIONS { break; }
                }
                if let Err(reason) = p.limits() {
                    p.chosen = before;
                    p.notice = format!("{reason} Existing selections are unchanged. Select one page or narrow your search.");
                }
            }
            Edit::MarkPage => {
                for idx in p.start..(p.start + PAGE).min(p.rows.len()) {
                    let i = p.rows[idx].0;
                    if !p.chosen.contains(&i) { p.toggle(i); }
                    if !p.notice.is_empty() { break; }
                }
            }
            Edit::Search => self.search_conversation_export(w,cx),
            Edit::ResetSearch => {
                if p.reset_search(w, cx) { p.filter(); }
            }
            Edit::Save => self.confirm_conversation_export(cx),
            _ => return,
        }
        cx.notify();
    }

    pub(in crate::ordinary_startup_view) fn render_import_review(&self, cx:&mut Context<Self>) -> impl IntoElement {
        let generation = self.import_review.generation;
        let mut panel = div().id("ordinary.import.preview").min_h_0().flex_1()
            .flex().flex_col().gap_2().overflow_y_scroll()
            .child(div().id("ordinary.import.heading").role(Role::Heading)
                .aria_label("Review chat import").child("Review chat import"));
        if self.import_review.busy() {
            return panel.child(div().id("ordinary.import.status").role(Role::Status).child(self.status.clone()));
        }
        let Some(p) = self.import_review.review.as_ref() else { return panel; };
        let src = p.source.export();
        let duplicates = (0..src.conversations.len()).filter(|&i| p.source.duplicate(i)).count();
        let (messages,bytes,terms) = p.counts();
        let disabled = p.searching || !p.valid() || p.selection != self.selected;
        let pending_search = p.pending_search(cx);
        let hidden = p.chosen.len().saturating_sub(
            p.rows.iter().filter(|(i, _)| p.chosen.contains(i)).count()
        );
        let revision=p.revision;
        let button = |id:&str, text:&str, blocked:bool, edit:Edit| {
            Button::new(SharedString::from(format!("ordinary.import.{id}"))).label(text.to_owned())
                .on_activate(blocked || (disabled && !matches!(edit,Edit::Discard | Edit::Replace)),
                    cx.listener(move |this,_,w,cx| this.edit_review(generation,revision,edit,w,cx)))
        };
        panel = panel
            .child(format!("{} · {} conversations · {} duplicates · {} skipped · {} bytes of text",
                label(p.source.source_name(),256), src.conversations.len(), duplicates,
                src.skipped_conversations, src.text_bytes))
            .child(div().text_sm().child(format!("SHA-256  {}",p.source.source_digest())))
            .child("Selected chats become read-only local copies. Nothing is sent to a model. The preview expires after 10 minutes.")
            .child(div().flex().flex_wrap().gap_2()
                .child(button("discard","Back to library",false,Edit::Discard))
                .child(button("replace","Choose another export…",self.busy(),Edit::Replace))
                .child(button("clear","Clear selection",p.chosen.is_empty(),Edit::Clear))
                .child(button("save",&format!("Import {} selected",p.chosen.len()),
                    p.chosen.is_empty() || self.busy() || pending_search || p.limits().is_err(),Edit::Save)))
            .child(format!("{} / {SELECTED_CONVERSATIONS} chats · {messages} / {SELECTED_MESSAGES} messages · {bytes} / {} text bytes · {terms} / {SELECTED_INDEX_TERMS} search terms across all pages",
                p.chosen.len(), p.selected_text_limit()));
        if src.attachment_count > 0 {
            let (files, size, image_size) = p.file_counts();
            panel = panel.child(format!("Recovered {} archived attachments · {} inline file bytes · {} image bytes. Selection includes {files} attachments · {size} / {SELECTED_ATTACHMENT_BYTES} inline file bytes · {image_size} / {ARCHIVE_IMAGE_TOTAL} image bytes.",
                src.attachment_count, src.attachment_bytes, src.image_bytes));
        }
        if src.attachment_count > 0 || p.source.source_name().to_ascii_lowercase().ends_with(".zip") {
            panel = panel.child("Only verified local files are included. Missing, ambiguous or over-limit files count as omitted blocks. Inline archived files are limited to 8 per message totaling 704 KiB and 2 MiB per part. Verified PNG, JPEG and WebP images from ChatGPT, Claude and native archives have a separate byte limit of 8 MiB each and 32 MiB per part. Each message can include 4 images. ChatGPT and Claude allow 8 total files per message. Each part can include 512 attachments. Import up to 64 MiB of images per selection.");
        }
        if src.conversations.iter().any(|row| row.messages.first().and_then(|m| m.details.as_ref())
            .and_then(|d| d.source.as_ref()).is_some_and(|s| s.parts > 1))
        {
            panel = panel.child("Large chats are split between messages. Select and import each numbered part separately to keep the full chat.");
        }
        if src.conversations.iter().any(|row| row.text_bytes > SELECTED_BYTES
            && row.messages.len() == 1 && row.messages[0].details.is_some())
        {
            panel = panel.child("Long portable archive parts can contain one message up to 4 MiB of text. Import each of these parts individually.");
        }
        if !p.notice.is_empty() { panel = panel.child(div().id("ordinary.import.notice").role(Role::Status).child(p.notice.clone())); }
        if !p.valid() { return panel.child("The preview expired. Discard it and choose the file again."); }
        if hidden > 0 {
            panel = panel.child(format!("{hidden} selected chats are outside the current results. They are included in this batch."))
                .child(button("show.chosen","Review all selected chats",false,Edit::Show(Show::Selected)));
        }
        if let Some((i,m,part)) = p.reading {
            let row = &src.conversations[i];
            let msg = &row.messages[m];
            let last = row.messages.len() - 1;
            let parts = msg.text.chars().count().div_ceil(TEXT).max(1);
            let body = msg.text.chars().skip(part * TEXT).take(TEXT).collect::<String>();
            let duplicate = p.source.duplicate(i);
            let choose = if duplicate { "Duplicate" } else if p.chosen.contains(&i) { "Deselect conversation" } else { "Select conversation" };
            panel = panel.child(div().flex().flex_wrap().gap_2()
                    .child(button("back","Back to results",false,Edit::List))
                    .child(button("choose",choose,duplicate,Edit::Mark(i))))
                .child(format!("{} · {}",label(&row.title,300), label(&row.format,80)))
                .child(omission_summary(row.retained_omissions, row.omitted_messages, row.omitted_blocks)
                    .unwrap_or_else(|| "No omitted messages or blocks detected.".into()))
                .child(div().flex().flex_wrap().gap_2()
                    .child(button("first","First",m==0 && part==0,Edit::Read(i,0,0)))
                    .child(button("prev","Previous message",m==0,Edit::Read(i,m.saturating_sub(1),0)))
                    .child(button("next","Next message",m==last,Edit::Read(i,m+1,0)))
                    .child(button("last","Last",m==last && part==0,Edit::Read(i,last,0))))
                .child(format!("{} · {} · Message {} of {} · Part {} of {}",label(&msg.role,64),
                    msg.at.as_deref().unwrap_or("No date"),m+1,last+1,part+1,parts))
                .child(div().flex().flex_wrap().gap_2()
                    .child(button("prev.part","Previous part",part==0,Edit::Read(i,m,part.saturating_sub(1))))
                    .child(button("next.part","Next part",part+1>=parts,Edit::Read(i,m,part+1))))
                .child(div().id("ordinary.import.body").role(Role::Label).aria_value(body.clone()).child(body));
            if msg.capture_truncated { panel = panel.child("Original capture shortened."); }
            if let Some(details) = &msg.details {
                if let Some(source) = row.messages.first().and_then(|m| m.details.as_ref())
                    .and_then(|d| d.source.as_ref())
                {
                    panel = panel.child(attachments::archive(source, details));
                }
                if msg.text.is_empty() { panel = panel.child("No message text in the export."); }
            }
            if !msg.attachments.is_empty() {
                panel = panel.child(p.viewer.render(&msg.attachments, disabled, cx, move |view, action, cx| {
                    if view.section != Section::Imports || view.closing || view.opening
                        || view.import_review.generation != generation || view.import_review.busy() { return; }
                    let Some(p) = view.import_review.review.as_mut() else { return; };
                    if p.searching || !p.valid() || p.selection != view.selected
                        || p.reading != Some((i, m, part)) { return; }
                    let files = &p.source.export().conversations[i].messages[m].attachments;
                    p.viewer.apply(files, action, cx);
                }));
            }
            return panel;
        }
        let mut formats = div().flex().flex_wrap().gap_2()
            .child(button("formats.all","All formats",p.format.is_none(),Edit::Format(None)));
        for format in ["ChatGPT", "Claude", "MuseBench", "Text"] {
            let count = src.conversations.iter().filter(|row| row.format == format).count();
            if count > 0 {
                formats = formats.child(button(&format!("formats.{format}"),&format!("{format} · {count}"),
                    p.format == Some(format),Edit::Format(Some(format))));
            }
        }
        let mut scopes = div().flex().flex_wrap().gap_2();
        for (id, title, scope) in [
            ("all", "All chats", Show::All),
            ("new", "New chats", Show::New),
            ("duplicates", "Duplicates", Show::Duplicates),
            ("selected", "Selected chats", Show::Selected),
        ] {
            scopes = scopes.child(button(&format!("scope.{id}"),title,p.show == scope,Edit::Show(scope)));
        }
        let selectable = |start: usize, count: usize| p.rows.iter().skip(start).take(count)
            .any(|&(i, _)| !p.source.duplicate(i) && !p.chosen.contains(&i));
        panel = panel.child(formats).child(scopes)
            .child(Input::new(&p.query).aria_label("Search export titles and messages").disabled(disabled))
            .child(div().flex().flex_wrap().gap_2()
                .child(button("search",if p.searching {"Searching…"} else {"Search export"},false,Edit::Search))
                .child(button("search.clear","Clear search",false,Edit::ResetSearch))
                .child(button("mark.page","Select this page",pending_search || !selectable(p.start,PAGE),Edit::MarkPage))
                .child(button("mark.matches","Select all matches",pending_search || !selectable(0,p.rows.len()),Edit::MarkMatches))
                .child(button("page.prev","Previous page",p.start==0,Edit::Page(p.start.saturating_sub(PAGE))))
                .child(button("page.next","Next page",p.start+PAGE>=p.rows.len(),Edit::Page(p.start+PAGE))))
            .child(if p.rows.is_empty() { "No conversations match.".to_owned() } else {
                format!("{}–{} of {} results",p.start+1,(p.start+PAGE).min(p.rows.len()),p.rows.len())
            });
        if pending_search && !p.searching {
            return panel.child("Press Enter to search the export or clear the search to see all results.");
        }
        for &(i,hit) in p.rows.iter().skip(p.start).take(PAGE) {
            let row = &src.conversations[i];
            let (m,part) = hit.unwrap_or_default();
            let duplicate = p.source.duplicate(i);
            let mark = if duplicate { "Duplicate" } else if p.chosen.contains(&i) { "Deselect" } else { "Select" };
            let mut item = div().flex().flex_col().gap_1().flex_shrink_0()
                .child(format!("{}  {} · {} · {} messages · {} bytes",i+1,label(&row.title,240),
                    label(&row.format,80),row.messages.len(),row.text_bytes));
            if let Some(Some(snippet)) = p.snippets.get(i) {
                item = item.child(div().text_sm().child(label(snippet,242)));
            }
            if let Some(source) = row.messages.first().and_then(|m| m.details.as_ref())
                .and_then(|d| d.source.as_ref())
            {
                item = item.child(div().text_sm().child(attachments::summary(source)));
            }
            if row.attachment_count > 0 {
                item = item.child(format!("{} archived attachments · {} inline file bytes · {} image bytes",
                    row.attachment_count, row.attachment_bytes, row.image_bytes));
            }
            if let Some(summary) = omission_summary(row.retained_omissions, row.omitted_messages, row.omitted_blocks) {
                item = item.child(summary);
            }
            panel = panel.child(item.child(div().flex().flex_wrap().gap_2()
                .child(button(&format!("select.{i}"),&format!("{mark} {}",i+1),duplicate,Edit::Mark(i)))
                .child(button(&format!("read.{i}"),&format!("Read {}",i+1),row.messages.is_empty(),Edit::Read(i,m,part)))));
        }
        panel
    }
}
