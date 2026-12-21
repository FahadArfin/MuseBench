//! Search-owned imported history, separate from the selected chat and composer.
use super::*;
#[path = "ordinary_imported_excerpt.rs"]
mod excerpt;
use crate::ordinary_code_actor::{ImportedPage, ImportedRead, ImportedTicket};
#[derive(Default)]
pub(super) struct ImportedHistory {
    pub grants: std::collections::BTreeMap<String, String>,
    pub page: Option<ImportedPage>,
    pub ticket: Option<ImportedTicket>,
    request: Option<(ImportedRead, u64, u64, Option<(u64, u64)>)>,
    conversation: Option<ImportedPage>,
    show_origin: bool,
    older_messages: bool,
    status: String,
    remove_confirm: Option<(String,String,String,Target,String)>,
    remove_unknown: bool,
    excerpt: Option<excerpt::ExcerptIntent>,
}
impl ImportedHistory {
    pub fn invalidate(&mut self) {
        self.grants.clear();
        self.dismiss();
    }
    pub fn dismiss(&mut self) {
        if let Some(intent) = self.excerpt.as_mut() {
            intent.cancel();
        }
        self.page = None;
        self.conversation = None;
        self.show_origin = false;
        self.older_messages = false;
        self.request = None;
        self.status.clear();
        self.remove_confirm = None;
    }
    pub(super) fn removal_finished(&mut self, unknown: bool, applied: bool) {
        self.remove_confirm = None;
        self.remove_unknown |= unknown;
        if applied { self.dismiss(); }
    }
    pub fn shown(&self) -> bool {
        self.page.is_some() || self.request.is_some() || !self.status.is_empty()
    }
}
impl OrdinaryCodeView {
    pub(super) fn read_imported(&mut self, id: String, cursor: Option<String>) {
        self.request_imported(id, cursor, None);
    }
    fn request_imported(
        &mut self,
        id: String,
        cursor: Option<String>,
        expected_text: Option<(u64, u64)>,
    ) {
        if self.closing
            || self.stale
            || self.actor_stopped
            || self.pending.is_some()
            || self.imported_history.ticket.is_some()
            || self.imported_history.excerpt.is_some()
        {
            return;
        }
        let Some(search_request_id) = self.imported_history.grants.get(&id).cloned() else {
            return;
        };
        if !self
            .search_rows
            .iter()
            .any(|r| r.id == id && r.imported.is_some())
        {
            return;
        }
        let request = ImportedRead {
            search_request_id,
            id,
            cursor,
        };
        match self.actor.read_imported(request.clone()) {
            Ok(ticket) => {
                self.imported_history.ticket = Some(ticket);
                self.imported_history.request =
                    Some((request, self.find_serial, self.event_epoch, expected_text));
                if expected_text.is_some() {
                    if self
                        .imported_history
                        .page
                        .as_ref()
                        .is_some_and(|p| !p.text_page)
                    {
                        self.imported_history.conversation = self.imported_history.page.clone();
                    }
                } else {
                    self.imported_history.conversation = None;
                }
                self.imported_history.page = None;
                self.imported_history.status = "Reading the saved imported conversation…".into();
            }
            Err(_) => {
                self.imported_history.status =
                    "Saved imported history is unavailable. Search again.".into()
            }
        }
    }
    pub(super) fn poll_imported(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let excerpt_changed = self.poll_imported_excerpt(window, cx);
        let Some(result) = self.imported_history.ticket.as_ref().and_then(|t| t.poll()) else {
            return excerpt_changed;
        };
        self.imported_history.ticket = None;
        let Some((request, serial, epoch, expected_text)) = self.imported_history.request.take()
        else {
            return true;
        };
        if self.closing
            || self.actor_stopped
            || self.stale
            || serial != self.find_serial
            || epoch != self.event_epoch
            || self.imported_history.grants.get(&request.id) != Some(&request.search_request_id)
        {
            self.imported_history.dismiss();
            return true;
        }
        match result {
            Ok(Some(page))
                if match expected_text {
                    None => !page.text_page,
                    Some((offset, length)) => {
                        page.text_page
                            && page
                                .messages
                                .first()
                                .is_some_and(|m| m.offset == offset && m.text_length == length)
                            && self
                                .imported_history
                                .conversation
                                .as_ref()
                                .is_some_and(|list| list.revision == page.revision)
                    }
                } =>
            {
                if !page.text_page {
                    self.imported_history.older_messages = request.cursor.is_some();
                }
                self.imported_history.page = Some(page);
                self.imported_history.status.clear();
            }
            _ => {
                self.imported_history.page = None;
                self.imported_history.status =
                    "Saved imported history changed or could not be read. Search again.".into();
            }
        }
        true
    }
    pub(super) fn imported_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut panel = div()
            .id("ordinary.imported.history")
            .role(Role::Group)
            .aria_label("Saved imported conversation, read only")
            .flex()
            .flex_col()
            .gap_2()
            .child(Button::new("ordinary.imported.close")
                .label("Close imported history")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.imported_history.dismiss();
                    this.find_input.update(cx, |input, cx| input.focus(window, cx));
                    cx.notify();
                })));
        if self.imported_history.conversation.is_some() {
            panel = panel.child(
                Button::new("ordinary.imported.back")
                    .label("Back to conversation messages")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(intent) = this.imported_history.excerpt.as_mut() {
                            intent.cancel();
                        }
                        this.imported_history.request = None;
                        this.imported_history.page = this.imported_history.conversation.take();
                        this.imported_history.status.clear();
                        cx.notify();
                    })),
            );
        }
        if !self.imported_history.status.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.imported.status")
                    .role(Role::Status)
                    .aria_label(self.imported_history.status.clone())
                    .child(self.imported_history.status.clone()),
            );
        }
        if let Some(page) = &self.imported_history.page {
            panel=panel.child(div().id("ordinary.imported.title").role(Role::Heading).aria_label(page.title.clone()).child(page.title.clone())).child(format!("{} saved messages · Read only · Ten messages per page. Continue a shortened message to read its remaining stored text. Add excerpt uses only the viewed text part.",page.total));
            let origin = self.search_rows.iter().find(|row| row.id == page.id)
                .and_then(|row| row.imported.as_ref())
                .filter(|_| self.imported_history.grants.get(&page.id) == Some(&page.search_request_id));
            if origin.is_some() && !page.text_page {
                let id=page.id.clone();let search=page.search_request_id.clone();let title=page.title.clone();
                let reviewed=self.imported_history.remove_confirm.as_ref().is_some_and(|(i,s,_,owner,selection)|i==&id&&s==&search&&self.snapshot.as_ref().is_some_and(|snapshot|snapshot.selection==*selection&&snapshot.active.as_ref().is_some_and(|active|active.project_id==owner.project_id&&active.task_id==owner.task_id)));
                if !reviewed {
                    panel=panel.child(Button::new("ordinary.imported.remove.review").label("Remove imported copy…").disabled(self.pending.is_some()||self.imported_history.ticket.is_some()||self.imported_history.remove_unknown||self.stale||self.closing||self.actor_stopped||!self.available(OrdinaryCodeMethod::CodeImportRemove)).on_click(cx.listener(move|this,_,_,cx|{if let (Some(owner),Some(snapshot))=(this.active(),this.snapshot.as_ref()){this.imported_history.remove_confirm=Some((id.clone(),search.clone(),title.clone(),owner,snapshot.selection.clone()));}cx.notify();})));
                } else if let Some((_,_,name,_,_))=&self.imported_history.remove_confirm {
                    panel=panel.child(div().id("ordinary.import.remove.confirmation").role(Role::Label).child(format!("Remove imported copy ‘{name}’? The original export and current chat will be kept.")))
                        .child(Button::new("ordinary.imported.remove.cancel").label("Cancel removal").on_click(cx.listener(|this,_,_,cx|{this.imported_history.remove_confirm=None;cx.notify();})))
                        .child(Button::new("ordinary.imported.remove.confirm").label(format!("Remove imported copy {name}")).disabled(self.pending.is_some()||self.imported_history.ticket.is_some()||self.imported_history.remove_unknown||self.stale||self.closing||self.actor_stopped).on_click(cx.listener(|this,_,_,cx|{
                            let Some((id,search,_,owner,selection))=this.imported_history.remove_confirm.clone() else{return;};
                            if !this.imported_history.page.as_ref().is_some_and(|page|page.id==id&&page.search_request_id==search)||!this.snapshot.as_ref().is_some_and(|snapshot|snapshot.selection==selection&&snapshot.active.as_ref().is_some_and(|active|active.project_id==owner.project_id&&active.task_id==owner.task_id)){this.imported_history.remove_confirm=None;return;}
                            this.imported_history.remove_confirm=None;
                            this.send(Pending::ImportRemove,OrdinaryCodeOperation::CodeImportRemove(OrdinaryCodeImportRemoveParams{target:OrdinaryCodeImportRemoveParamsTarget{project_id:owner.project_id,task_id:owner.task_id},expected:OrdinaryCodeImportRemoveParamsExpected{selection},id}));cx.notify();
                        })));
                }
            }
            if let Some(origin) = origin {
                panel = panel.child(Button::new("ordinary.imported.origin")
                    .label(if self.imported_history.show_origin { "Hide import details" } else { "Show import details" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.imported_history.show_origin = !this.imported_history.show_origin;
                        cx.notify();
                    })));
                if self.imported_history.show_origin {
                    for (index, line) in origin_lines(origin).into_iter().enumerate() {
                        panel = panel.child(div()
                            .id(SharedString::from(format!("ordinary.imported.origin.{index}")))
                            .role(Role::Label).aria_value(line.clone()).child(line));
                    }
                    let attachment_scope = attachment_scope(origin);
                    panel = panel.child(div()
                        .id("ordinary.imported.attachment-information")
                        .role(Role::Group)
                        .aria_label("Imported attachment information")
                        .child(div().id("ordinary.imported.attachment-information.scope")
                            .role(Role::Label)
                            .aria_label(attachment_scope.clone())
                            .child(attachment_scope)));
                }
            }
            let mut messages = div()
                .id("ordinary.imported.messages")
                .role(Role::Group)
                .aria_label("Imported conversation messages")
                .max_h(px(360.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_2();
            for (index, message) in page.messages.iter().enumerate() {
                let label = format!(
                    "{}{}{}",
                    message.role,
                    message
                        .at
                        .as_ref()
                        .map(|at| format!(" · {at}"))
                        .unwrap_or_default(),
                    if message.capture_truncated {
                        " · Original saved capture is incomplete"
                    } else if message.truncated {
                        " · More text available"
                    } else {
                        ""
                    }
                );
                let mut message_view = div()
                        .id(SharedString::from(format!(
                            "ordinary.imported.message.{index}"
                        )))
                        .role(Role::Group)
                        .flex()
                        .flex_col()
                        .child(label);
                let excerpt_token = message.excerpt_cursor.clone();
                message_view = message_view.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.imported.excerpt.{index}"
                    )))
                    .label("Add excerpt to draft")
                    .accessibility_label(format!(
                        "Add viewed message {} excerpt to the selected draft",
                        index + 1
                    ))
                    .disabled(!self.excerpt_available())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.add_imported_excerpt(excerpt_token.clone(), window, cx);
                        cx.notify();
                    })),
                );
                if let Some(cursor) = &message.text_cursor {
                    let id = page.id.clone();
                    let cursor = cursor.clone();
                    let offset = message.offset + message.text.encode_utf16().count() as u64;
                    let length = message.text_length;
                    message_view = message_view.child(
                        Button::new(SharedString::from(format!(
                            "ordinary.imported.continue.{index}"
                        )))
                        .label("Continue message text")
                        .disabled(
                            self.imported_history.ticket.is_some()
                                || self.imported_history.excerpt.is_some()
                                || self.pending.is_some()
                                || self.stale
                                || self.closing
                                || self.actor_stopped,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.request_imported(
                                id.clone(),
                                Some(cursor.clone()),
                                Some((offset, length)),
                            );
                            cx.notify();
                        })),
                    );
                }
                messages = messages.child(message_view.child(
                    div()
                        .id(SharedString::from(format!(
                            "ordinary.imported.text.{index}"
                        )))
                        .role(Role::Label)
                        .aria_value(message.text.clone())
                        .child(message.text.clone()),
                ));
            }
            panel = panel.child(messages);
            if !page.text_page && self.imported_history.older_messages {
                let id = page.id.clone();
                panel = panel.child(Button::new("ordinary.imported.latest")
                    .label("Latest saved messages")
                    .disabled(self.imported_history.ticket.is_some() || self.imported_history.excerpt.is_some()
                        || self.pending.is_some() || self.stale || self.closing || self.actor_stopped)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.read_imported(id.clone(), None);
                        cx.notify();
                    })));
            }
            if let Some(cursor) = &page.next_cursor {
                let id = page.id.clone();
                let cursor = cursor.clone();
                panel = panel.child(
                    Button::new("ordinary.imported.older")
                        .label("Older saved messages")
                        .disabled(
                            self.imported_history.ticket.is_some()
                                || self.imported_history.excerpt.is_some()
                                || self.pending.is_some()
                                || self.stale
                                || self.closing
                                || self.actor_stopped,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.read_imported(id.clone(), Some(cursor.clone()));
                            cx.notify();
                        })),
                );
            }
        }
        panel.into_any_element()
    }
}

fn origin_lines(origin: &OrdinaryCodeImportedSummary) -> Vec<String> {
    let mut lines = Vec::new();
    for (label, value) in [
        ("Format", &origin.format), ("Source", &origin.source_name),
        ("Imported", &origin.imported_at), ("Source SHA-256", &origin.source_digest),
    ] {
        if let Some(value) = value.as_deref().filter(|value| !value.is_empty()) {
            lines.push(format!("{label}: {value}"));
        }
    }
    if let Some(count) = origin.omitted_messages {
        lines.push(format!("Messages omitted during import: {count}"));
    }
    if let Some(count) = origin.omitted_blocks {
        lines.push(format!("Blocks omitted during import: {count}"));
    }
    if origin.simulation == Some(true) {
        lines.push("Preview sample".into());
    }
    if lines.is_empty() {
        lines.push("No import details were recorded.".into());
    }
    lines
}

fn attachment_scope(origin: &OrdinaryCodeImportedSummary) -> String {
    let scope = match (origin.format.as_deref(), origin.omitted_blocks) {
        (Some("Claude"), Some(_)) =>
            "Claude's omitted-block total combines attachment and file entries with other non-text blocks.",
        (Some("ChatGPT"), Some(_)) =>
            "ChatGPT's omitted-block total covers skipped content parts on the selected branch.",
        (Some("MuseBench"), _) =>
            "MuseBench portable version 1 retains message roles, text and timestamps.",
        (Some("Text"), _) => "This saved import comes from a plain text document.",
        _ => "Attachment omission details are unavailable for this saved import.",
    };
    format!("{scope} Attachment count is unknown. Attachment names, file types and contents are unavailable in the saved copy.")
}

#[cfg(test)]
mod tests {
    use super::{attachment_scope, OrdinaryCodeImportedSummary};

    #[test]
    fn imported_attachment_scope_never_interprets_a_block_count_as_an_attachment_count() {
        for (format, omitted, explanation) in [
            ("Claude", Some(3_u64), "combines attachment and file entries"),
            ("ChatGPT", Some(0), "selected branch"),
            ("MuseBench", Some(0), "portable version 1"),
            ("Text", None, "plain text document"),
            ("Claude", None, "omission details are unavailable"),
        ] {
            let origin = serde_json::from_value(serde_json::json!({
                "format": format, "omittedBlocks": omitted,
            })).unwrap();
            let scope = attachment_scope(&origin);
            assert!(scope.contains(explanation));
            assert!(scope.contains("Attachment count is unknown"));
            assert!(scope.contains("contents are unavailable"));
        }
    }
}
