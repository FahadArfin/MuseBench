use super::*;
use crate::{
    code_platform::CodeAssetKind,
    ordinary_code_actor::{ImportAction, ImportMessage, ImportTicket},
    platform_runtime::{
        FileGrantCapability, NativeModalUi, Pending, PlatformRuntime, RuntimeReply,
    },
};
use musebench_platform::services::{FilePurpose, PlatformError, PlatformOutcome, PlatformRequest};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    fs::File,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(1);
const EPOCH: u64 = 1;
enum Job {
    Modal(NativeModalUi),
    Consume(FileGrantCapability, Pending<Result<File, PlatformError>>),
    Request(ImportTicket),
}
enum SearchPage {
    First(String),
    Next(String),
    Previous,
}
#[derive(Default)]
pub(super) struct ImportUi {
    runtime: Option<PlatformRuntime>,
    job: Option<Job>,
    selection: Option<String>,
    id: Option<String>,
    search_input: Option<Entity<InputState>>,
    query: String,
    cursors: Vec<Option<String>>,
    next_cursor: Option<String>,
    rows: Vec<serde_json::Value>,
    selected: std::collections::BTreeMap<String, serde_json::Value>,
    reviewing: bool,
    message: Option<ImportMessage>,
    status: String,
}
fn valid_import_message(message: &ImportMessage, owner: Option<&String>) -> bool {
    message.phase == "message"
        && Some(&message.id) == owner
        && message.index < message.total
        && message.offset < 1_048_576
        && message.offset <= message.length
        && u64::try_from(message.text.encode_utf16().count()).ok()
            .and_then(|n| message.offset.checked_add(n))
            .is_some_and(|end| end <= message.length)
}

impl ImportUi {
    fn finish(&mut self) {
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.revoke();
        }
        self.id = None;
        self.rows.clear();
        self.search_input = None;
        self.query.clear();
        self.cursors.clear();
        self.next_cursor = None;
        self.message = None;
        self.selected.clear();
        self.reviewing = false;
    }
    pub(super) fn busy(&self) -> bool {
        self.runtime.is_some()
    }
}
impl OrdinaryCodeView {
    fn choose_conversation_import(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing
            || self.actor_stopped
            || self.stale
            || self.pending.is_some()
            || self.conversation_import.busy()
        {
            return;
        }
        let Some(selection) = self.snapshot.as_ref().map(|s| s.selection.clone()) else {
            return;
        };
        let hwnd = match window.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
            _ => {
                self.conversation_import.status = "File picker unavailable.".into();
                return;
            }
        };
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        let Ok(mut runtime) = PlatformRuntime::new(
            hwnd,
            generation,
            format!("ordinary-conversation-{generation}"),
        ) else {
            self.conversation_import.status = "File picker unavailable.".into();
            return;
        };
        let request = PlatformRequest::PickOpen {
            purpose: FilePurpose::CodeConversation,
            filters: CodeAssetKind::Conversation.filters(),
        };
        match NativeModalUi::begin(&mut runtime, request, EPOCH, window, cx, None) {
            Ok(modal) => {
                self.conversation_import.selection = Some(selection);
                self.conversation_import.job = Some(Job::Modal(modal));
                self.conversation_import.runtime = Some(runtime);
                self.conversation_import.status = "Choose a conversation export.".into();
            }
            Err(_) => {
                runtime.revoke();
                self.conversation_import.runtime = Some(runtime);
                self.conversation_import.status = "File picker unavailable.".into();
            }
        }
    }
    pub(super) fn poll_conversation_import(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(job) = self.conversation_import.job.take() else {
            if let Some(runtime) = self.conversation_import.runtime.as_mut() {
                if self.conversation_import.id.is_none() && runtime.poll_closed().unwrap_or(true) {
                    self.conversation_import.runtime = None;
                    return true;
                }
            }
            return false;
        };
        let current = !self.closing
            && !self.actor_stopped
            && self
                .snapshot
                .as_ref()
                .is_some_and(|s| Some(&s.selection) == self.conversation_import.selection.as_ref());
        let runtime = self
            .conversation_import
            .runtime
            .as_mut()
            .expect("import owns native picker");
        if !current {
            let _ = runtime.set_document_epoch(EPOCH + 1);
        }
        match job {
            Job::Modal(modal) => match modal.request.reply.poll() {
                Ok(None) => {
                    self.conversation_import.job = Some(Job::Modal(modal));
                    return false;
                }
                response => {
                    let restored = modal
                        .finish(runtime, if current { EPOCH } else { EPOCH + 1 }, window, cx)
                        .is_ok_and(|v| v.current);
                    let status = if !current || !restored {
                        "The file selection is no longer current. Choose the export again."
                    } else {
                        match response {
                            Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant)))) => {
                                if grant.purpose() == FilePurpose::CodeConversation && grant.is_current() {
                                    if let Ok(pending) = runtime.consume_code_conversation(grant.clone()) {
                                        self.conversation_import.job = Some(Job::Consume(grant, pending));
                                        return true;
                                    }
                                }
                                "The selected file is unavailable. Choose the export again."
                            }
                            Ok(Some(PlatformOutcome::Cancelled)) => "No conversation export selected.",
                            Ok(Some(PlatformOutcome::Denied)) => "Access to the selected file was denied.",
                            _ => "The file picker could not complete. Try again.",
                        }
                    };
                    self.conversation_import.status = status.into();
                    self.conversation_import.finish();
                }
            },
            Job::Consume(grant, pending) => match pending.poll() {
                Ok(None) => {
                    self.conversation_import.job = Some(Job::Consume(grant, pending));
                    return false;
                }
                Ok(Some(Ok(file))) if current => {
                    let selection = self
                        .conversation_import
                        .selection
                        .clone()
                        .unwrap_or_default();
                    match self.actor.import_conversation(ImportAction::Prepare {
                        selection,
                        target: self.snapshot.as_ref().and_then(|snapshot| snapshot.active.clone()),
                        file,
                        grant,
                    }) {
                        Ok(ticket) => {
                            self.conversation_import.job = Some(Job::Request(ticket));
                            self.conversation_import.status =
                                "Preparing the import preview…".into();
                        }
                        Err(_) => {
                            self.conversation_import.status = "Import unavailable.".into();
                            self.conversation_import.finish();
                        }
                    }
                }
                _ => {
                    self.conversation_import.status = "The selected file is unavailable.".into();
                    self.conversation_import.finish();
                }
            },
            Job::Request(ticket) => match ticket.poll() {
                None => {
                    self.conversation_import.job = Some(Job::Request(ticket));
                    return false;
                }
                Some(Ok(value)) if value["phase"] == "confirmed" => {
                    self.conversation_import.status = format!(
                        "Imported {}; skipped {} duplicates.",
                        value["imported"], value["skipped"]
                    );
                    if value["cleanupConfirmed"] == false {
                        self.conversation_import.status.push_str(" Preview cleanup could not be confirmed. Reopen Code before starting another import.");
                    }
                    self.conversation_import.finish();
                    if current { self.refresh(); }
                }
                Some(Ok(value)) if current => match value["phase"].as_str() {
                    Some("preview") => {
                        if let (Some(id), Some(total)) =
                            (value["id"].as_str(), value["total"].as_u64())
                        {
                            self.conversation_import.id = Some(id.to_owned());
                            self.conversation_import.search_input = Some(cx.new(|cx|
                                InputState::new(window, cx).placeholder("Search titles and messages")
                                    .validate(|text, _| text.encode_utf16().count() <= 200 && !text.contains('\0'))
                            ));
                            let skipped = value["skipped"].as_u64().unwrap_or(0);
                            self.conversation_import.status = format!("{total} conversations available. {skipped} conversations skipped for lack of readable text.");
                            self.search_import_page(SearchPage::First(String::new()));
                        } else {
                            self.conversation_import.finish();
                        }
                    }
                    Some("search") => {
                        self.conversation_import.rows =
                            value["rows"].as_array().cloned().unwrap_or_default();
                        self.conversation_import.next_cursor = value["nextCursor"].as_str().map(str::to_owned);
                    }
                    Some("message") => {
                        self.conversation_import.message = serde_json::from_value::<ImportMessage>(value).ok()
                            .filter(|m| valid_import_message(m, self.conversation_import.id.as_ref()));
                        if self.conversation_import.message.is_none() {
                            self.conversation_import.status = "The message preview was invalid. Try again.".into();
                        }
                    }
                    Some("discarded") => {
                        self.conversation_import.status = "Import discarded.".into();
                        self.conversation_import.finish();
                    }
                    _ => {
                        self.conversation_import.status = "Import response unavailable.".into();
                        self.conversation_import.finish();
                    }
                },
                _ => {
                    self.conversation_import.status =
                        "Import unavailable or unconfirmed. Search saved chats before retrying."
                            .into();
                    self.conversation_import.finish();
                }
            },
        }
        true
    }
    fn search_import_page(&mut self, page: SearchPage) {
        let ui = &mut self.conversation_import;
        let Some(id) = ui.id.clone() else { return };
        if ui.job.is_some() { return; }
        let (query, cursor) = match &page {
            SearchPage::First(query) => (query.clone(), None),
            SearchPage::Next(cursor) if ui.next_cursor.as_ref() == Some(cursor)
                && !ui.cursors.iter().any(|item| item.as_ref() == Some(cursor)) =>
                (ui.query.clone(), Some(cursor.clone())),
            SearchPage::Previous if ui.cursors.len() >= 2 =>
                (ui.query.clone(), ui.cursors[ui.cursors.len() - 2].clone()),
            _ => return,
        };
        match self.actor.import_conversation(ImportAction::Search { id, query: query.clone(), cursor: cursor.clone() }) {
            Ok(ticket) => {
                match page {
                    SearchPage::First(_) => { ui.cursors.clear(); ui.cursors.push(None); }
                    SearchPage::Next(_) => ui.cursors.push(cursor),
                    SearchPage::Previous => { ui.cursors.pop(); }
                }
                ui.query = query;
                ui.rows.clear();
                ui.next_cursor = None;
                ui.job = Some(Job::Request(ticket));
            }
            Err(_) => ui.status = "Could not request conversations. Try searching again.".into(),
        }
    }
    fn read_import_message(&mut self, id: String, item: String, index: u64, offset: u64) {
        if let Ok(ticket) = self.actor.import_conversation(ImportAction::Message { id, item, index, offset }) {
            self.conversation_import.job = Some(Job::Request(ticket));
        } else {
            self.conversation_import.status = "The message reader is unavailable.".into();
        }
    }
    pub(super) fn conversation_import_controls(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let ui = &self.conversation_import;
        let busy = ui.job.is_some() || self.closing || self.actor_stopped;
        if !ui.busy() {
            panel = panel.child(
                Button::new("ordinary.import.choose")
                    .label("Import conversations…")
                    .on_activate(
                        busy || self.stale || self.pending.is_some(),
                        cx.listener(|this, _, window, cx| {
                            this.choose_conversation_import(window, cx);
                            cx.notify();
                        }),
                    ),
            );
        }
        if !ui.status.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.import.status")
                    .role(Role::Status)
                    .aria_label(ui.status.clone())
                    .child(ui.status.clone()),
            );
        }
        if let Some(id) = ui.id.clone() {
            if let Some(message) = &ui.message {
                let end = message.offset + message.text.encode_utf16().count() as u64;
                let heading = format!("Message {} of {} · {}", message.index + 1, message.total, message.role);
                panel = panel.child(div().id("ordinary.import.message.heading").role(Role::Heading)
                    .aria_label(heading.clone()).child(heading));
                if message.offset > 0 || end < message.length {
                    let range = format!("Text positions {}–{} of {} (UTF-16)", message.offset + 1, end, message.length);
                    panel = panel.child(div().id("ordinary.import.message.range").role(Role::Status)
                        .aria_label(range.clone()).child(range));
                }
                panel = panel.child(div().id("ordinary.import.message.body").role(Role::Group)
                    .aria_label(message.text.clone()).child(message.text.clone()));
                let actions = [
                    ("ordinary.import.message.previous", "Previous message", message.index.saturating_sub(1), 0, message.index > 0),
                    ("ordinary.import.message.start", "Start of message", message.index, 0, message.offset > 0),
                    ("ordinary.import.message.more", "Continue reading message", message.index, end, end < message.length),
                    ("ordinary.import.message.next", "Next message", message.index + 1, 0, message.index + 1 < message.total),
                ];
                for (button, label, index, offset, available) in actions {
                    if available {
                        let owner = id.clone();
                        let item = message.item.clone();
                        panel = panel.child(Button::new(button).label(label).on_activate(busy, cx.listener(move |this, _, _, cx| {
                            this.read_import_message(owner.clone(), item.clone(), index, offset);
                            cx.notify();
                        })));
                    }
                }
                panel = panel.child(Button::new("ordinary.import.message.back").label("Back to conversations").on_activate(busy, cx.listener(|this, _, _, cx| {
                    this.conversation_import.message = None;
                    cx.notify();
                })));
            } else if !ui.reviewing {
                if let Some(input) = &ui.search_input {
                    panel = panel
                        .child(Input::new(input).aria_label("Search conversation titles and messages").disabled(busy))
                        .child(Button::new("ordinary.import.search").label("Search conversations").on_activate(
                            busy, cx.listener(|this, _, _, cx| {
                                if let Some(input) = &this.conversation_import.search_input {
                                    let query = input.read(cx).value().trim().to_owned();
                                    this.search_import_page(SearchPage::First(query));
                                    cx.notify();
                                }
                            }),
                        ))
                        .child(Button::new("ordinary.import.search.reset").label("Clear search").on_activate(
                            busy, cx.listener(|this, _, window, cx| {
                                if let Some(input) = &this.conversation_import.search_input {
                                    input.update(cx, |input, cx| input.set_value("", window, cx));
                                }
                                this.search_import_page(SearchPage::First(String::new()));
                                cx.notify();
                            }),
                        ));
                }
                if !busy && ui.rows.is_empty() {
                    let message = if ui.query.is_empty() { "No conversations available.".to_owned() }
                        else { format!("No conversations match \"{}\".", ui.query) };
                    panel = panel.child(div().id("ordinary.import.empty").role(Role::Status).aria_label(message.clone()).child(message));
                }
                for (index, row) in ui.rows.iter().enumerate() {
                    let Some(item) = row["id"].as_str().map(str::to_owned) else {
                        continue;
                    };
                    let Ok(position) = item.parse::<usize>() else { continue };
                    let title = review_label(row["title"].as_str().unwrap_or("Untitled"));
                    let selected = ui.selected.contains_key(&item);
                    let label = format!(
                        "Conversation {} · {} · {} messages · {}{}",
                        position + 1,
                        title,
                        row["messageCount"],
                        row["format"].as_str().unwrap_or("unknown"),
                        if row["duplicate"] == true {
                            " · already imported"
                        } else {
                            ""
                        }
                    );
                    let owner = id.clone();
                    let preview_item = item.clone();
                    panel = panel.child(Button::new(SharedString::from(format!("ordinary.import.messages.{index}")))
                        .label(format!("Read messages in {title}"))
                        .on_activate(busy, cx.listener(move |this, _, _, cx| {
                            this.read_import_message(owner.clone(), preview_item.clone(), 0, 0);
                            cx.notify();
                        })));
                    let selected_row = row.clone();
                    panel = panel.child(
                        Button::new(SharedString::from(format!("ordinary.import.row.{index}")))
                            .label(if selected {
                                format!("Selected: {label}")
                            } else {
                                label
                            })
                            .on_activate(
                                busy || !selected && ui.selected.len() >= 100,
                                cx.listener(move |this, _, _, cx| {
                                    if this.conversation_import.selected.remove(&item).is_none()
                                        && this.conversation_import.selected.len() < 100
                                    {
                                        this.conversation_import
                                            .selected
                                            .insert(item.clone(), selected_row.clone());
                                    }
                                    cx.notify();
                                }),
                            ),
                    );
                    if selected || !ui.query.is_empty() {
                        panel = panel.child(div().child(format!(
                            "Preview: {} · omitted messages: {} · omitted content blocks: {}",
                            review_label(row["snippet"].as_str().unwrap_or("")),
                            row["omittedMessages"],
                            row["omittedBlocks"]
                        )));
                    }
                }
                if let Some(cursor) = ui.next_cursor.clone() {
                    panel = panel.child(Button::new("ordinary.import.next").label("More conversations")
                        .on_activate(busy, cx.listener(move |this, _, _, cx| {
                            this.search_import_page(SearchPage::Next(cursor.clone()));
                            cx.notify();
                        })));
                }
                if ui.cursors.len() > 1 {
                    panel = panel.child(Button::new("ordinary.import.previous").label("Previous conversations")
                        .on_activate(busy, cx.listener(|this, _, _, cx| {
                            this.search_import_page(SearchPage::Previous);
                            cx.notify();
                        })));
                }
                panel = panel
                    .child(
                        div()
                            .id("ordinary.import.count")
                            .role(Role::Status)
                            .aria_label(format!(
                                "{} of 100 conversations selected",
                                ui.selected.len()
                            ))
                            .child(format!(
                                "{} of 100 conversations selected",
                                ui.selected.len()
                            )),
                    )
                    .child(
                        Button::new("ordinary.import.clear")
                            .label("Clear selection")
                            .on_activate(
                                busy || ui.selected.is_empty(),
                                cx.listener(|this, _, _, cx| {
                                    this.conversation_import.selected.clear();
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.import.review")
                            .label("Review selected conversations")
                            .on_activate(
                                busy || ui.selected.is_empty(),
                                cx.listener(|this, _, _, cx| {
                                    this.conversation_import.reviewing = true;
                                    cx.notify();
                                }),
                            ),
                    );
            } else {
                let duplicates = ui
                    .selected
                    .values()
                    .filter(|v| v["duplicate"] == true)
                    .count();
                let omitted_messages: u64 = ui
                    .selected
                    .values()
                    .filter_map(|v| v["omittedMessages"].as_u64())
                    .fold(0, u64::saturating_add);
                let omitted_blocks: u64 = ui
                    .selected
                    .values()
                    .filter_map(|v| v["omittedBlocks"].as_u64())
                    .fold(0, u64::saturating_add);
                let text_bytes: u64 = ui
                    .selected
                    .values()
                    .filter_map(|v| v["textBytes"].as_u64())
                    .fold(0, u64::saturating_add);
                let messages: u64 = ui
                    .selected
                    .values()
                    .filter_map(|v| v["messageCount"].as_u64())
                    .fold(0, u64::saturating_add);
                let terms: u64 = ui
                    .selected
                    .values()
                    .filter_map(|v| v["indexTerms"].as_u64())
                    .fold(0, u64::saturating_add);
                let supported = text_bytes <= 2 * 1024 * 1024 && messages <= 2000 && terms <= 20000;
                panel=panel.child(div().id("ordinary.import.review.heading").role(Role::Heading).aria_label("Review selected conversations").child("Review selected conversations"))
     .child("Imports user and assistant text. File contents, images, annotations and runtime sessions stay outside the imported chats.")
     .child(format!("{} selected · {duplicates} already imported · {omitted_messages} omitted messages · {omitted_blocks} omitted content blocks · {text_bytes} bytes · {messages} messages · {terms} index terms",ui.selected.len()));
                if !supported {
                    panel=panel.child("Select fewer conversations: one import supports up to 2 MiB of text, 2,000 messages and 20,000 index terms.");
                }
                for row in ui.selected.values() {
                    let label = format!(
                        "Conversation {} · {} · {} messages · {}{}",
                        row["id"].as_str().unwrap_or("?"),
                        review_label(row["title"].as_str().unwrap_or("Untitled")),
                        row["messageCount"],
                        row["format"].as_str().unwrap_or("unknown"),
                        if row["duplicate"] == true {
                            " · already imported"
                        } else {
                            ""
                        }
                    );
                    panel = panel.child(div().child(label));
                }
                let import_id = id.clone();
                let items: Vec<String> = ui.selected.keys().cloned().collect();
                panel = panel
                    .child(
                        Button::new("ordinary.import.confirm")
                            .label("Confirm import of selected conversations")
                            .on_activate(
                                busy || items.is_empty() || !supported,
                                cx.listener(move |this, _, _, cx| {
                                    if let Ok(ticket) =
                                        this.actor.import_conversation(ImportAction::Confirm {
                                            id: import_id.clone(),
                                            items: items.clone(),
                                        })
                                    {
                                        this.conversation_import.job = Some(Job::Request(ticket));
                                        this.conversation_import.status =
                                            "Importing selected conversations…".into();
                                    } else {
                                        this.conversation_import.status =
                                            "Could not start the import. Your selection is still available.".into();
                                    }
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.import.edit")
                            .label("Change selection")
                            .on_activate(
                                busy,
                                cx.listener(|this, _, _, cx| {
                                    this.conversation_import.reviewing = false;
                                    cx.notify();
                                }),
                            ),
                    );
            }
            panel = panel.child(
                Button::new("ordinary.import.discard")
                    .label("Discard import preview")
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            if let Ok(ticket) = this
                                .actor
                                .import_conversation(ImportAction::Discard { id: id.clone() })
                            {
                                this.conversation_import.job = Some(Job::Request(ticket));
                            } else {
                                this.conversation_import.status =
                                    "Could not discard the preview. Try again.".into();
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
        panel
    }
}

#[cfg(test)]
mod import_message_validation_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn rejects_invalid_message_ranges_and_owner() {
        let mut message = ImportMessage {
            phase: "message".into(), id: "owner".into(), item: "0".into(),
            index: 0, offset: 1, total: 1, length: 3,
            text: "🧭".into(), role: "user".into(),
        };
        let owner = "owner".to_owned();
        assert!(valid_import_message(&message, Some(&owner)));
        message.length = 2;
        assert!(!valid_import_message(&message, Some(&owner)));
        message.length = u64::MAX;
        message.offset = u64::MAX;
        assert!(!valid_import_message(&message, Some(&owner)));
        message.offset = 0;
        message.index = 1;
        assert!(!valid_import_message(&message, Some(&owner)));
        message.index = 0;
        assert!(!valid_import_message(&message, None));
    }
}
