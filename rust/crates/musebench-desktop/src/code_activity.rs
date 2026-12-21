//! Controller-owned activity inbox. This leaf owns a facade, never a host or store.
use crate::{
    code_service::{CodeCommand, CodeServiceHandle},
    continuation_shell::{LifecycleBindings, NativeSurface, SurfaceClose, SurfaceHooks},
    host_service::HostHandle,
};
use gpui_kit::{
    component::{button::Button, Disableable},
    *,
};
use musebench_core::{code_protocol::*, code_state::*, protocol::Revision};
use musebench_platform::background::OwnerReceipt;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    time::Duration,
};

const OWNER: &str = "code-activity";
const NOTIFICATIONS_UNAVAILABLE: &str = "Desktop notifications are unavailable in this preview. Activity remains available in the inbox.";

struct ActivityState {
    transport: CodeViewState,
    page: Option<CodePage<CodeActivity>>,
    current: bool,
    selected: BTreeSet<String>,
    read_revisions: BTreeMap<String, Revision>,
    marks: BTreeMap<String, (Vec<String>, bool)>,
    close_request: Option<String>,
    refresh_needed: bool,
}
impl ActivityState {
    fn new(generation: String) -> Self {
        Self {
            transport: CodeViewState::new(generation),
            page: None,
            current: false,
            selected: BTreeSet::new(),
            read_revisions: BTreeMap::new(),
            marks: BTreeMap::new(),
            close_request: None,
            refresh_needed: false,
        }
    }
    fn begin(&mut self, ticket: CodeTicket) -> Result<(), CodeStateError> {
        self.transport.begin(ticket.clone())?;
        if ticket.method == CodeMethod::CodeActivityRead {
            self.read_revisions
                .insert(ticket.id, self.transport.revision);
        }
        Ok(())
    }
    fn rows(&self) -> Vec<&CodeActivity> {
        self.page
            .as_ref()
            .map(|page| {
                page.items
                    .iter()
                    .filter_map(|row| match row {
                        CodeData::Inline(row) => Some(row),
                        CodeData::Reference(_) => None,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
    fn next_cursor(&self) -> Option<String> {
        self.current
            .then(|| self.page.as_ref()?.next_cursor.clone())
            .flatten()
    }
    fn dirty(&self) -> bool {
        !self.selected.is_empty()
    }
    fn toggle(&mut self, id: &str) -> bool {
        if self.transport.is_closing()
            || self.transport.pending_count() != 0
            || self.transport.has_unknown()
            || !self.current
            || !self.rows().iter().any(|row| row.id == id)
        {
            return false;
        }
        if !self.selected.remove(id) {
            if self.selected.len() >= 100 {
                return false;
            }
            self.selected.insert(id.into());
        }
        true
    }
    fn discard(&mut self) {
        if !self.transport.is_closing() {
            self.selected.clear();
        }
    }
    fn mark_ids(&self) -> Vec<String> {
        if !self.current {
            return vec![];
        }
        // IDs were captured only from controller pages, never from new arrivals.
        // Moving to another page must retain the complete explicit selection.
        self.selected.iter().cloned().collect()
    }
    fn mark_operation(&self, read: bool) -> Option<CodeOperation> {
        if self.transport.is_closing()
            || self.transport.pending_count() != 0
            || self.transport.has_unknown()
        {
            return None;
        }
        let ids = self.mark_ids();
        if ids.is_empty() {
            return None;
        }
        Some(CodeOperation::CodeActivityMark(CodeActivityMarkParams {
            target: self.transport.active.clone()?,
            expected: CodeProjectCreateParamsExpected {
                selection: self.transport.selection.clone(),
            },
            ids,
            read,
        }))
    }
    fn apply(&mut self, event: CodeEvent) -> Result<(), CodeStateError> {
        if let CodeEvent::Invalidated { .. } = &event {
            self.transport.apply(event)?;
            self.current = false;
            self.refresh_needed = true;
            return Ok(());
        }
        let CodeEvent::Completed { ticket, result } = &event else {
            unreachable!()
        };
        let id = ticket.id.clone();
        let method = ticket.method;
        let read_revision = self.read_revisions.get(&id).copied();
        let page = match result {
            Ok(response) if response.error.is_none() => match &response.result {
                Some(CodeResult::CodeActivityRead(CodeData::Inline(page))) => Some(page.clone()),
                _ => None,
            },
            _ => None,
        };
        let applied = match result {
            Ok(response) => response
                .result
                .as_ref()
                .and_then(CodeResult::mutation_identity)
                .is_some_and(|r| matches!(r.outcome, CodeOutcome::Applied)),
            _ => false,
        };
        let mark_evidence = match result {
            Ok(response) => match &response.result {
                Some(CodeResult::CodeActivityMark(r)) => match &r.value {
                    Some(CodeData::Inline(value)) => match &value.ids {
                        CodeData::Inline(ids) => Some((ids.clone(), value.read)),
                        _ => None,
                    },
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        };
        // Preserve CodeViewState's exact generation/request/method/target receipt
        // validation. A malformed response must never discharge the real ticket.
        let accepted = self.transport.apply(event);
        if !self.transport.contains_pending(&id) {
            self.read_revisions.remove(&id);
        }
        accepted?;
        if method == CodeMethod::CodeActivityRead {
            if read_revision != Some(self.transport.revision) {
                self.current = false;
                return Err(CodeStateError::StaleSelection);
            }
            if let Some(page) = page {
                self.page = Some(page);
                self.current = true;
            } else {
                self.current = false;
            }
        }
        if method == CodeMethod::CodeSnapshot {
            self.current = false;
        }
        if method.is_mutation() {
            if let Some(expected) = self.marks.remove(&id) {
                if applied {
                    if mark_evidence.as_ref() == Some(&expected) {
                        for id in expected.0 {
                            self.selected.remove(&id);
                        }
                    } else {
                        // Identity was valid but success evidence was not our
                        // captured ID/read selection. Retain a sticky fence.
                        if let Some(receipt) =
                            self.transport.receipts.iter_mut().find(|r| r.id == id)
                        {
                            receipt.outcome = ReceiptOutcome::Unknown;
                        }
                    }
                }
            }
            self.current = false;
            self.refresh_needed = true;
        }
        Ok(())
    }
    fn begin_close(&mut self, request_id: &str) -> bool {
        if self
            .close_request
            .as_deref()
            .is_some_and(|id| id != request_id)
        {
            return false;
        }
        self.close_request = Some(request_id.into());
        self.transport.begin_close();
        true
    }
    fn close_receipt(&self, request_id: &str, facade_pending: usize) -> Option<OwnerReceipt> {
        if self.close_request.as_deref() != Some(request_id)
            || facade_pending != 0
            || self.transport.pending_count() != 0
        {
            return None;
        }
        let unknown = self.transport.has_unknown();
        let dirty = self.dirty();
        Some(OwnerReceipt {
            owner_id: OWNER.into(),
            persisted: !dirty && !unknown,
            dirty,
            busy: false,
            confirmed: !unknown,
            unknown,
        })
    }
    fn can_resume(&self, request_id: &str, facade_pending: usize) -> bool {
        self.close_request.as_deref() == Some(request_id)
            && self.transport.is_closing()
            && facade_pending == 0
            && self.transport.pending_count() == 0
            && !self.transport.has_unknown()
    }
}

pub struct CodeActivityView {
    service: CodeServiceHandle,
    state: ActivityState,
    status: String,
    started: bool,
}
impl CodeActivityView {
    fn new(
        host: HostHandle,
        generation: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let this = Self {
            service: CodeServiceHandle::new(host, generation.clone()),
            state: ActivityState::new(generation),
            status: String::new(),
            started: false,
        };
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(25))
                .await;
            if this.update_in(cx, |this, _, cx| this.poll(cx)).is_err() {
                break;
            }
        })
        .detach();
        this
    }
    fn unavailable(&self, method: CodeMethod) -> bool {
        self.state.transport.is_closing()
            || !self.service.is_ready()
            || self
                .state
                .transport
                .snapshot
                .as_ref()
                .is_none_or(|snapshot| {
                    snapshot
                        .capabilities
                        .availability
                        .get(&method)
                        .is_none_or(|value| !value.available)
                })
    }
    fn send(&mut self, operation: CodeOperation, cx: &mut Context<Self>) -> bool {
        let method = operation.method();
        if self.state.transport.is_closing()
            || self.service.pending_count() != 0
            || self.state.transport.pending_count() != 0
            || (method != CodeMethod::CodeSnapshot && self.unavailable(method))
            || (method.is_mutation() && self.state.transport.has_unknown())
        {
            return false;
        }
        let mark = match &operation {
            CodeOperation::CodeActivityMark(p) => Some((p.ids.clone(), p.read)),
            _ => None,
        };
        match self.service.send(CodeCommand {
            selection_epoch: self.state.transport.selection_epoch,
            target: self.state.transport.active.clone(),
            operation,
        }) {
            Ok(()) => {
                for ticket in self.service.pending_tickets().cloned().collect::<Vec<_>>() {
                    if !self.state.transport.contains_pending(&ticket.id) {
                        let id = ticket.id.clone();
                        if self.state.begin(ticket).is_err() {
                            self.status = "Request tracking failed. Close remains fenced.".into();
                            return false;
                        }
                        if let Some(mark) = &mark {
                            self.state.marks.insert(id, mark.clone());
                        }
                    }
                }
                cx.notify();
                true
            }
            Err(error) => {
                self.status =
                    format!("Activity request unavailable: {error:?}. Nothing was replayed.");
                cx.notify();
                false
            }
        }
    }
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.send(CodeOperation::CodeSnapshot(CodeSnapshotParams {}), cx) {
            self.state.current = false;
        }
    }
    fn read_page(&mut self, next: bool, cx: &mut Context<Self>) {
        let cursor = if next {
            let Some(cursor) = self.state.next_cursor() else {
                return;
            };
            Some(cursor)
        } else {
            None
        };
        if self.send(
            CodeOperation::CodeActivityRead(CodeProjectsPageParams {
                cursor,
                page_size: Some(50),
            }),
            cx,
        ) {
            self.state.current = false;
        }
    }
    fn mark(&mut self, read: bool, cx: &mut Context<Self>) {
        if let Some(operation) = self.state.mark_operation(read) {
            self.send(operation, cx);
        }
    }
    fn open_task(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.state.current || !self.state.rows().iter().any(|row| row.task_id == id) {
            return;
        }
        self.send(
            CodeOperation::CodeTaskSelect(CodeProjectSelectParams {
                target: self.state.transport.active.clone(),
                expected: CodeProjectCreateParamsExpected {
                    selection: self.state.transport.selection.clone(),
                },
                id,
            }),
            cx,
        );
    }
    fn poll(&mut self, cx: &mut Context<Self>) {
        if !self.started && self.service.is_ready() && !self.state.transport.is_closing() {
            self.refresh(cx);
            self.started = self.service.pending_count() > 0;
        }
        let mut page_after_snapshot = false;
        for event in self.service.poll() {
            let (method, error, snapshot_inline) = match &event {
                CodeEvent::Completed { ticket, result } => (
                    Some(ticket.method),
                    result.as_ref().ok().and_then(|r| {
                        r.error
                            .as_ref()
                            .map(|e| e.message.clone())
                            .or_else(|| match &r.result {
                                Some(CodeResult::CodeActivityMark(receipt)) => {
                                    receipt.error.as_ref().map(|e| e.message.clone())
                                }
                                Some(CodeResult::CodeTaskSelect(receipt)) => {
                                    receipt.error.as_ref().map(|e| e.message.clone())
                                }
                                _ => None,
                            })
                    }),
                    result.as_ref().ok().is_some_and(|r| {
                        matches!(
                            &r.result,
                            Some(CodeResult::CodeSnapshot(CodeData::Inline(_)))
                        )
                    }),
                ),
                _ => (None, None, false),
            };
            match self.state.apply(event) {
                Ok(()) => {
                    if snapshot_inline {
                        page_after_snapshot = true;
                    }
                    if let Some(error) = error {
                        self.status = error;
                    } else if method == Some(CodeMethod::CodeActivityRead) {
                        self.status = if self.state.current {
                            "Controller activity loaded."
                        } else {
                            "Activity content is unavailable. Refresh the inbox."
                        }
                        .into();
                    } else if method == Some(CodeMethod::CodeSnapshot) && !snapshot_inline {
                        self.status =
                            "Controller selection is unavailable. Refresh the inbox.".into();
                    }
                }
                Err(error) => {
                    self.status =
                        format!("Activity response rejected: {error:?}. Refresh the inbox.");
                }
            }
            cx.notify();
        }
        if !self.state.transport.is_closing()
            && self.service.pending_count() == 0
            && self.state.transport.pending_count() == 0
        {
            if self.state.refresh_needed {
                self.state.refresh_needed = false;
                self.refresh(cx);
            } else if page_after_snapshot {
                self.read_page(false, cx);
            }
        }
    }
    fn close(
        &mut self,
        request: SurfaceClose,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<OwnerReceipt> {
        let id = match request {
            SurfaceClose::Begin { request_id } => {
                if !self.state.begin_close(&request_id) {
                    return None;
                }
                self.service.begin_close();
                request_id
            }
            SurfaceClose::Poll { request_id } => request_id,
        };
        if self.state.close_request.as_deref() != Some(id.as_str()) {
            return None;
        }
        self.poll(cx);
        cx.notify();
        self.state.close_receipt(&id, self.service.pending_count())
    }
    fn resume_close(
        &mut self,
        request_id: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .state
            .can_resume(request_id, self.service.pending_count())
            || !self.service.resume_close()
        {
            return false;
        }
        if !self.state.transport.resume_close() {
            self.service.begin_close();
            return false;
        }
        self.state.close_request = None;
        self.status = "Inbox editing resumed. Pending selections and receipts are retained.".into();
        cx.notify();
        true
    }
    pub fn observation(&self) -> serde_json::Value {
        // No titles, notification text, cursors, project paths or whole inbox payload.
        serde_json::json!({"ownerId":OWNER,"target":self.state.transport.active,"selectionEpoch":self.state.transport.selection_epoch,"revision":self.state.transport.revision.0.to_string(),"ready":self.service.is_ready(),"closing":self.state.transport.is_closing(),"dirty":self.state.dirty(),"unknown":self.state.transport.has_unknown(),"pending":self.state.transport.pending_count(),"facadePending":self.service.pending_count(),"current":self.state.current,"pageCount":self.state.rows().len(),"selectedCount":self.state.selected.len(),"hasNextPage":self.state.next_cursor().is_some(),"notifications":{"available":false,"reason":NOTIFICATIONS_UNAVAILABLE},"receipts":self.state.transport.receipts.iter().rev().take(16).map(|r|serde_json::json!({"id":r.id,"method":r.method.as_str(),"outcome":format!("{:?}",r.outcome)})).collect::<Vec<_>>()})
    }
}
pub fn native_surface_with_hooks(
    host: &HostHandle,
    generation: &str,
    lifecycle: &LifecycleBindings,
    window: &mut Window,
    cx: &mut App,
) -> Result<NativeSurface, &'static str> {
    let view = cx.new(|cx| CodeActivityView::new(host.clone(), generation.into(), window, cx));
    let closer = view.clone();
    let resume = view.clone();
    let snapshot = view.clone();
    lifecycle.borrow_mut().insert(
        OWNER.into(),
        SurfaceHooks {
            visibility: Some(Rc::new(|_, _, _| Ok(()))),
            resume_close: Some(Rc::new(move |request, window, cx| {
                resume.update(cx, |view, cx| view.resume_close(request, window, cx))
            })),
            snapshot: Some(Rc::new(move |cx| snapshot.read(cx).observation())),
        },
    );
    Ok(NativeSurface {
        view: view.into(),
        owner_id: OWNER.into(),
        close: Rc::new(move |request, window, cx| {
            closer.update(cx, |view, cx| view.close(request, window, cx))
        }),
    })
}
impl Render for CodeActivityView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let blocked = self.state.transport.is_closing()
            || self.service.pending_count() != 0
            || self.state.transport.pending_count() != 0;
        let mutation_blocked = blocked || self.state.transport.has_unknown();
        let mut content = div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .child(div().text_xl().child("Activity inbox"))
            .child(NOTIFICATIONS_UNAVAILABLE)
            .child(self.status.clone())
            .child(
                Button::new("code.activity.refresh")
                    .label("Refresh inbox")
                    .disabled(blocked || !self.service.is_ready())
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(format!(
                "{} selected activity edits",
                self.state.selected.len()
            ))
            .child(
                Button::new("code.activity.mark.read")
                    .label("Mark selected read")
                    .disabled(
                        mutation_blocked
                            || self.state.mark_ids().is_empty()
                            || self.unavailable(CodeMethod::CodeActivityMark),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.mark(true, cx))),
            )
            .child(
                Button::new("code.activity.mark.unread")
                    .label("Mark selected unread")
                    .disabled(
                        mutation_blocked
                            || self.state.mark_ids().is_empty()
                            || self.unavailable(CodeMethod::CodeActivityMark),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.mark(false, cx))),
            )
            .child(
                Button::new("code.activity.discard")
                    .label("Discard selected edits")
                    .disabled(blocked || !self.state.dirty())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.discard();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("code.activity.first")
                    .label("First activity page")
                    .disabled(blocked || self.unavailable(CodeMethod::CodeActivityRead))
                    .on_click(cx.listener(|this, _, _, cx| this.read_page(false, cx))),
            )
            .child(
                Button::new("code.activity.next")
                    .label("Next activity page")
                    .disabled(
                        blocked
                            || self.state.next_cursor().is_none()
                            || self.unavailable(CodeMethod::CodeActivityRead),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.read_page(true, cx))),
            );
        if self.state.current && self.state.rows().is_empty() {
            content = content.child("No recent activity.");
        }
        if self.state.transport.has_unknown() {
            content=content.child("An operation has an unknown result. Its receipt is retained; changes will not be replayed.");
        }
        for (index, row) in self.state.rows().iter().enumerate() {
            let id = row.id.clone();
            let task_id = row.task_id.clone();
            let selected = self.state.selected.contains(&id);
            content = content
                .child(format!(
                    "{} · {} · {} · {} · {}",
                    row.title,
                    row.project_name,
                    row.kind,
                    row.at,
                    if row.read_at.is_some() {
                        "Read"
                    } else {
                        "Unread"
                    }
                ))
                .child(
                    Button::new(SharedString::from(format!("code.activity.edit.{index}")))
                        .label(if selected {
                            "Remove from mark selection"
                        } else {
                            "Select for mark edit"
                        })
                        .disabled(mutation_blocked || !self.state.current)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.toggle(&id);
                            cx.notify();
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("code.activity.open.{index}")))
                        .label("Open original chat")
                        .disabled(
                            mutation_blocked
                                || !self.state.current
                                || self.unavailable(CodeMethod::CodeTaskSelect),
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.open_task(task_id.clone(), cx)),
                        ),
                );
        }
        div()
            .id("code-activity-scroll")
            .size_full()
            .overflow_y_scroll()
            .child(content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::core::prelude::v1::test;
    fn target() -> Target {
        Target {
            project_id: "project".into(),
            task_id: Some("chat".into()),
        }
    }
    fn state() -> ActivityState {
        let mut state = ActivityState::new("activity-test".into());
        state.transport.select(Some(target()));
        state.transport.selection = "selection-1".into();
        state.transport.revision = Revision(3);
        state
    }
    fn ticket(state: &ActivityState, id: &str, method: CodeMethod) -> CodeTicket {
        CodeTicket {
            id: id.into(),
            generation: state.transport.generation.clone(),
            selection_epoch: state.transport.selection_epoch,
            target: state.transport.active.clone(),
            method,
            tasks_query: None,
        }
    }
    fn page_event(ticket: CodeTicket) -> CodeEvent {
        let page = CodePage {
            items: vec![CodeData::Inline(CodeActivity {
                id: "a".repeat(64),
                task_id: "chat".into(),
                source: Some("run".into()),
                source_id: Some("run".into()),
                kind: "run_completed".into(),
                at: "2026-11-06T00:00:00Z".into(),
                read_at: None,
                title: "Controller title".into(),
                project_name: "Project".into(),
            })],
            next_cursor: Some("owned-cursor".into()),
        };
        CodeEvent::Completed {
            result: Ok(Box::new(CodeResponse {
                protocol: 2,
                generation: ticket.generation.clone(),
                kind: "response".into(),
                request_id: ticket.id.clone(),
                method: ticket.method,
                result: Some(CodeResult::CodeActivityRead(CodeData::Inline(page))),
                error: None,
            })),
            ticket,
        }
    }
    #[test]
    fn current_page_uses_exact_ids_and_cursor() {
        let mut state = state();
        let read = ticket(&state, "read", CodeMethod::CodeActivityRead);
        state.begin(read.clone()).unwrap();
        state.apply(page_event(read)).unwrap();
        assert_eq!(state.next_cursor().as_deref(), Some("owned-cursor"));
        assert!(!state.toggle("foreign"));
        assert!(state.toggle(&"a".repeat(64)));
        assert_eq!(state.mark_ids(), vec!["a".repeat(64)]);
        assert!(state.dirty());
    }
    #[test]
    fn selected_ids_survive_page_changes_without_selecting_new_arrivals() {
        let mut state = state();
        let read = ticket(&state, "first", CodeMethod::CodeActivityRead);
        state.begin(read.clone()).unwrap();
        state.apply(page_event(read)).unwrap();
        state.toggle(&"a".repeat(64));
        let read = ticket(&state, "next", CodeMethod::CodeActivityRead);
        state.begin(read.clone()).unwrap();
        let mut event = page_event(read);
        if let CodeEvent::Completed {
            result: Ok(response),
            ..
        } = &mut event
        {
            if let Some(CodeResult::CodeActivityRead(CodeData::Inline(page))) = &mut response.result
            {
                if let CodeData::Inline(row) = &mut page.items[0] {
                    row.id = "b".repeat(64);
                }
            }
        }
        state.apply(event).unwrap();
        assert_eq!(state.mark_ids(), vec!["a".repeat(64)]);
        state.toggle(&"b".repeat(64));
        assert_eq!(state.mark_ids(), vec!["a".repeat(64), "b".repeat(64)]);
    }
    #[test]
    fn stale_selection_and_revision_never_replace_page() {
        let mut state = state();
        let read = ticket(&state, "read", CodeMethod::CodeActivityRead);
        state.begin(read.clone()).unwrap();
        state
            .apply(CodeEvent::Invalidated {
                generation: "activity-test".into(),
                revision: Revision(4),
            })
            .unwrap();
        assert!(state.apply(page_event(read)).is_err());
        assert!(!state.current);
        let read = ticket(&state, "read-other", CodeMethod::CodeActivityRead);
        state.begin(read.clone()).unwrap();
        state.transport.select(None);
        assert!(state.apply(page_event(read)).is_err());
        assert!(state.page.is_none());
    }
    #[test]
    fn malformed_receipt_cannot_discharge_pending_read() {
        let mut state = state();
        let read = ticket(&state, "read", CodeMethod::CodeActivityRead);
        state.begin(read.clone()).unwrap();
        let mut event = page_event(read);
        if let CodeEvent::Completed {
            result: Ok(response),
            ..
        } = &mut event
        {
            response.request_id = "foreign".into();
        }
        assert!(state.apply(event).is_err());
        assert_eq!(state.transport.pending_count(), 1);
        assert!(state.page.is_none());
    }
    #[test]
    fn exact_close_request_preserves_dirty_edits_and_unknown_never_resumes() {
        let mut state = state();
        let read = ticket(&state, "read", CodeMethod::CodeActivityRead);
        state.begin(read.clone()).unwrap();
        state.apply(page_event(read)).unwrap();
        state.toggle(&"a".repeat(64));
        assert!(state.begin_close("close-a"));
        assert!(!state.begin_close("close-b"));
        assert!(state.close_receipt("close-b", 0).is_none());
        let receipt = state.close_receipt("close-a", 0).unwrap();
        assert!(receipt.confirmed && receipt.dirty && !receipt.persisted && !receipt.unknown);
        assert!(!state.can_resume("close-b", 0));
        assert!(state.can_resume("close-a", 0));
        state.transport.receipts.push(CodeReceipt {
            id: "unknown".into(),
            method: CodeMethod::CodeActivityMark,
            target: Some(target()),
            outcome: ReceiptOutcome::Unknown,
        });
        assert!(!state.can_resume("close-a", 0));
        let receipt = state.close_receipt("close-a", 0).unwrap();
        assert!(receipt.unknown && !receipt.confirmed && !receipt.persisted);
    }
    #[test]
    fn unknown_mark_receipt_keeps_edits_and_fences_every_mutation() {
        let mut state = state();
        let read = ticket(&state, "read", CodeMethod::CodeActivityRead);
        state.begin(read.clone()).unwrap();
        state.apply(page_event(read)).unwrap();
        state.toggle(&"a".repeat(64));
        assert!(state.mark_operation(true).is_some());
        let mark = ticket(&state, "mark-unknown", CodeMethod::CodeActivityMark);
        state.begin(mark.clone()).unwrap();
        state
            .apply(CodeEvent::Completed {
                ticket: mark,
                result: Err(CodeFailure::Unknown),
            })
            .unwrap();
        assert!(state.dirty());
        assert!(state.mark_operation(true).is_none());
        assert!(state.mark_operation(false).is_none());
        state.begin_close("unknown-close");
        assert!(!state.can_resume("unknown-close", 0));
        let receipt = state.close_receipt("unknown-close", 0).unwrap();
        assert!(receipt.unknown && !receipt.confirmed && !receipt.persisted);
    }
    #[test]
    fn foreign_mark_evidence_cannot_confirm_our_selected_ids() {
        let mut state = state();
        let read = ticket(&state, "read", CodeMethod::CodeActivityRead);
        state.begin(read.clone()).unwrap();
        state.apply(page_event(read)).unwrap();
        state.toggle(&"a".repeat(64));
        let mark = ticket(&state, "mark", CodeMethod::CodeActivityMark);
        state.begin(mark.clone()).unwrap();
        state
            .marks
            .insert(mark.id.clone(), (vec!["a".repeat(64)], true));
        let response = CodeResponse {
            protocol: 2,
            generation: mark.generation.clone(),
            kind: "response".into(),
            request_id: mark.id.clone(),
            method: mark.method,
            result: Some(CodeResult::CodeActivityMark(MutationReceipt {
                operation_id: mark.id.clone(),
                method: mark.method,
                target: mark.target.clone(),
                outcome: CodeOutcome::Applied,
                state_revision: Revision(4),
                value: Some(CodeData::Inline(CodeActivityMarkEvidence {
                    ids: CodeData::Inline(vec!["b".repeat(64)]),
                    read: true,
                })),
                error: None,
            })),
            error: None,
        };
        state
            .apply(CodeEvent::Completed {
                ticket: mark,
                result: Ok(Box::new(response)),
            })
            .unwrap();
        assert!(state.dirty());
        assert!(state.transport.has_unknown());
        assert!(state.mark_operation(true).is_none());
    }
    fn fixture_host() -> (
        std::path::PathBuf,
        std::sync::Arc<musebench_platform::profile::PilotProfile>,
        crate::host_service::HostOwner,
    ) {
        use std::{path::Path, sync::Arc, time::Instant};
        let root = std::env::temp_dir().join(format!(
            "muse-code-inbox-{}-{}",
            std::process::id(),
            crate::app_control::now_ms()
        ));
        std::fs::create_dir_all(root.join("profiles/run")).unwrap();
        std::fs::create_dir(root.join("project")).unwrap();
        std::fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let seed = r#"
            import path from 'node:path';
            import {createController} from './src/controller/index.mjs';
            const root=process.argv[1],listeners=new Set();let next=0,state={status:'unavailable',permissionVerified:false,cleanup:'confirmed',messages:[]};
            const runtime={snapshot:()=>structuredClone(state),subscribe(fn){listeners.add(fn);return()=>listeners.delete(fn);},emit(patch){state={...state,...patch};for(const fn of listeners)fn(runtime.snapshot());},async disconnect(){runtime.emit({status:'unavailable',permissionVerified:false,cleanup:'confirmed'});},async connect(){runtime.emit({status:'idle',permissionVerified:true,transport:'exec',cleanup:'confirmed'});},async send(){const id='seed-run-'+(++next);runtime.emit({status:'running',inputAccepted:true,runId:id,turnId:id,rootTurnId:id,cleanup:'pending'});}};
            const c=await createController({dataDir:path.join(root,'profiles/run'),projectsDir:path.join(root,'project'),newProjectsDir:path.join(root,'project'),runtime,discoverModels:async()=>({source:'fixture',models:[]}),schedulePollMs:0});
            try{await c.dispatch({type:'openProject',path:path.join(root,'project')});await c.dispatch({type:'newTask',request:'Native inbox fixture',mode:'muse'});await c.dispatch({type:'connectMuse',transport:'exec',fullAccess:false});for(let i=0;i<55;i++){await c.dispatch({type:'sendMessage',text:'Owned fixture '+i});runtime.emit({status:'completed',cleanup:'confirmed'});await c.dispatch({type:'refresh'});}if(c.getState().activityInbox.length!==55)throw Error('Source fixture inbox did not contain 55 controller events');}finally{await c.close();}
        "#;
        let seeded = std::process::Command::new(
            repo.join("artifacts/rust-migration/runtime-download/node.exe"),
        )
        .current_dir(&repo)
        .args(["--input-type=module", "-e", seed])
        .arg(&root)
        .output()
        .unwrap();
        assert!(
            seeded.status.success(),
            "{}",
            String::from_utf8_lossy(&seeded.stderr)
        );
        let profile = Arc::new(
            musebench_platform::profile::PilotProfile::open(&root, &root.join("profiles/run"))
                .unwrap(),
        );
        let (control, _) = crate::app_control::channel("native-activity".into());
        let owner = crate::host_service::HostOwner::launch(
            profile.clone(),
            crate::host_service::HostConfig {
                directory: repo.clone(),
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: "native-activity".into(),
            },
            control,
        )
        .unwrap();
        let until = Instant::now() + Duration::from_secs(30);
        while !owner.handle.is_ready() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        (root, profile, owner)
    }
    fn settle_panel(cx: &mut gpui_kit::VisualTestContext, panel: &Entity<CodeActivityView>) {
        let until = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            cx.update(|_, cx| panel.update(cx, |p, cx| p.poll(cx)));
            if panel.read_with(cx, |p, _| {
                p.started
                    && p.service.pending_count() == 0
                    && !p.state.refresh_needed
                    && p.state.current
            }) {
                break;
            }
            assert!(
                std::time::Instant::now() < until,
                "native inbox did not settle"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[gpui_kit::test]
    fn actual_controller_inbox_pages_marks_and_retains_exact_lifecycle(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let (root, profile, mut owner) = fixture_host();
        let lifecycle = LifecycleBindings::default();
        let (window, cx) = cx.add_window_view(|window, cx| {
            let surface =
                native_surface_with_hooks(&owner.handle, "native-activity", &lifecycle, window, cx)
                    .unwrap();
            gpui_kit::component::Root::new(surface.view, window, cx)
        });
        let panel = window.read_with(cx, |root, _| {
            root.view().clone().downcast::<CodeActivityView>().unwrap()
        });
        settle_panel(cx, &panel);
        panel.read_with(cx, |p, _| {
            assert_eq!(p.state.rows().len(), 50);
            assert!(p.state.next_cursor().is_some());
        });
        let id = panel.read_with(cx, |p, _| p.state.rows()[0].id.clone());
        cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                assert!(p.state.toggle(&id));
                p.mark(true, cx);
            })
        });
        let mut independent =
            CodeServiceHandle::new(owner.handle.clone(), "native-activity".into());
        independent
            .send(CodeCommand {
                selection_epoch: 0,
                target: None,
                operation: CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
            })
            .unwrap();
        settle_panel(cx, &panel);
        panel.read_with(cx, |p, _| {
            assert!(p
                .state
                .rows()
                .iter()
                .find(|r| r.id == id)
                .unwrap()
                .read_at
                .is_some());
            assert!(!p.state.dirty());
            assert_eq!(
                p.state.transport.receipts.last().unwrap().outcome,
                ReceiptOutcome::Applied
            );
        });
        let until = std::time::Instant::now() + Duration::from_secs(20);
        let mut independently_received = false;
        while independent.pending_count() > 0 {
            for event in independent.poll() {
                if let CodeEvent::Completed { result, .. } = event {
                    assert!(result
                        .is_ok_and(|r| r.method == CodeMethod::CodeSnapshot && r.error.is_none()));
                    independently_received = true;
                }
            }
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(independently_received);
        cx.update(|_, cx| panel.update(cx, |p, cx| p.read_page(true, cx)));
        settle_panel(cx, &panel);
        panel.read_with(cx, |p, _| {
            assert_eq!(p.state.rows().len(), 5);
            assert!(p.state.next_cursor().is_none());
        });
        let id = panel.read_with(cx, |p, _| p.state.rows()[0].id.clone());
        let hooks = lifecycle.borrow().get("code-activity").unwrap().clone();
        cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                assert!(p.state.toggle(&id));
                let receipt = p
                    .close(
                        SurfaceClose::Begin {
                            request_id: "activity-close".into(),
                        },
                        window,
                        cx,
                    )
                    .unwrap();
                assert!(receipt.confirmed && receipt.dirty && !receipt.persisted);
                assert!(p
                    .close(
                        SurfaceClose::Poll {
                            request_id: "foreign".into()
                        },
                        window,
                        cx
                    )
                    .is_none());
            })
        });
        cx.update(|window, cx| {
            assert!(!(hooks.resume_close.as_ref().unwrap())(
                "foreign", window, cx
            ));
            assert!((hooks.resume_close.as_ref().unwrap())(
                "activity-close",
                window,
                cx
            ));
        });
        panel.read_with(cx, |p, _| assert!(p.state.dirty()));
        let observation = cx.update(|_, cx| (hooks.snapshot.as_ref().unwrap())(cx));
        assert_eq!(observation["ownerId"], "code-activity");
        assert!(observation.get("rows").is_none());
        cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.state.discard();
                let receipt = p
                    .close(
                        SurfaceClose::Begin {
                            request_id: "final-close".into(),
                        },
                        window,
                        cx,
                    )
                    .unwrap();
                assert!(receipt.confirmed && receipt.persisted && !receipt.dirty);
            })
        });
        let cleanup = owner.shutdown();
        assert!(
            cleanup.fully_confirmed(),
            "native inbox fixture shutdown: {cleanup:?}"
        );
        drop(panel);
        drop(window);
        drop(owner);
        drop(profile);
        std::fs::remove_dir_all(root).unwrap();
    }
}
