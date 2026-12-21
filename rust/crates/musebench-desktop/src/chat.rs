use crate::{
    chat_service::{Command, Event, ServiceHandle},
    composer::{ComposerErrorClass, ComposerEvent, ComposerObservation, ComposerPanel},
};
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputEvent, InputState},
        text::{TextView, TextViewState},
        ActiveTheme, Disableable, Theme, ThemeMode,
    },
    prelude::FluentBuilder,
    *,
};
use musebench_bridge::HostError;
use musebench_core::{
    model::{ChatCache, MessageKey, MessageModel, PageKind},
    protocol::Snapshot,
};
use sha2::Digest;
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
fn invalidation_refreshes_history(
    active: Option<&str>,
    event: &musebench_core::protocol::Invalidation,
) -> bool {
    event.resync
        || active.is_some_and(|id| event.changed_task_ids.iter().any(|changed| changed == id))
}

fn benchmark_history_target(phase: Option<&str>, prepend_requested: bool) -> usize {
    match phase {
        Some("loaded-history") => {
            if prepend_requested {
                600
            } else {
                500
            }
        }
        Some("streaming") => 100,
        _ => 0,
    }
}

pub(crate) fn markdown_budget_fits(
    entries: usize,
    bytes: usize,
    replaced: usize,
    incoming: usize,
    inserting: bool,
) -> bool {
    entries.saturating_add(usize::from(inserting)) <= 128
        && bytes.saturating_sub(replaced).saturating_add(incoming) <= 8 * 1024 * 1024
}

fn benchmark_input_due(phase_started_at_ms: f64, elapsed_ms: f64, next_index: usize) -> bool {
    elapsed_ms >= phase_started_at_ms + (next_index + 1) as f64 * 2000.
}

fn apply_high_contrast(cx: &mut App) {
    Theme::update(cx, |theme| {
        theme.colors.background = rgb(0x000000).into();
        theme.colors.foreground = rgb(0xffffff).into();
        theme.colors.border = rgb(0xffffff).into();
        theme.colors.link = rgb(0xffff00).into();
        theme.colors.link_hover = rgb(0xffffff).into();
        theme.colors.link_active = rgb(0x00ffff).into();
        theme.colors.muted = rgb(0x000000).into();
        theme.colors.muted_foreground = rgb(0xffffff).into();
        theme.colors.accent = rgb(0x000000).into();
        theme.colors.accent_foreground = rgb(0xffffff).into();
        theme.colors.table_head = rgb(0x000000).into();
        theme.colors.table_head_foreground = rgb(0xffffff).into();
    });
}

#[derive(Default)]
pub(crate) struct SelectionCopy {
    painted: String,
    pressed: Option<String>,
}

pub(crate) fn message_content(
    state: Entity<TextViewState>,
    source: String,
    id: String,
    label: String,
    selection: Rc<RefCell<SelectionCopy>>,
) -> AnyElement {
    let press_selection = selection.clone();
    let click_selection = selection.clone();
    let paint_state = state.clone();
    let copy_state = state.clone();
    div()
        .child(
            div()
                .flex()
                .justify_between()
                .items_center()
                .mb_2()
                .child(label)
                .child(
                    div()
                        .on_mouse_down(MouseButton::Left, move |_, _, _| {
                            // Root's selection capture has already cleared the
                            // live range. Retain what was painted before this
                            // press, even if a frame occurs before mouse-up.
                            let mut selection = press_selection.borrow_mut();
                            selection.pressed = Some(selection.painted.clone());
                        })
                        .child(
                            Button::new(SharedString::from(format!("{id}.copy")))
                                .label("Copy selection or message")
                                .accessibility_id(format!("{id}.copy"))
                                .on_click(move |event, _, cx| {
                                    let selected = if matches!(event, ClickEvent::Mouse(_)) {
                                        click_selection.borrow_mut().pressed.take()
                                    } else {
                                        None
                                    }
                                    .unwrap_or_else(|| copy_state.read(cx).selected_text());
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        if selected.is_empty() {
                                            source.clone()
                                        } else {
                                            selected
                                        },
                                    ));
                                }),
                        ),
                ),
        )
        .child(
            TextView::new(&state)
                .selectable(true)
                .scrollable(false)
                .stream_fade(false)
                .on_link_click(|_, _, _, _| {})
                .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None))),
        )
        .child(
            canvas(
                move |_, _, _| (),
                move |_, _, _, cx| {
                    // Sample after TextView has painted its actual range. Empty
                    // selections replace prior samples, so later whole-message copy
                    // cannot resurrect an old selection.
                    selection.borrow_mut().painted = paint_state.read(cx).selected_text();
                },
            )
            .h(px(0.))
            .w_full(),
        )
        .into_any_element()
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatObservation {
    pub connection_status: String,
    pub host_ready: bool,
    pub generation_transitions: Vec<serde_json::Value>,
    pub page_in_flight: bool,
    pub scroll_anchor: serde_json::Value,
    pub generation: String,
    pub snapshot_revision: String,
    pub active_task_id: Option<String>,
    pub loaded_count: usize,
    pub total: u64,
    pub loaded_ids: Vec<String>,
    pub prepainted_ids: Vec<String>,
    pub markdown_cache_entries: usize,
    pub markdown_source_bytes: usize,
    pub protocol_counts: crate::chat_service::ProtocolCounts,
    pub markdown_parse_requests: u64,
    pub next_cursor_available: bool,
    pub composer: Option<ComposerObservation>,
    pub close_requested: bool,
    pub close_blockers: Vec<ComposerObservation>,
    pub fixture_label: &'static str,
    pub real_providers: bool,
    pub cleanup: crate::chat_service::Cleanup,
}
struct RowCache {
    entity: Entity<TextViewState>,
    assigned: String,
    used: u64,
    selection_copy: Rc<RefCell<SelectionCopy>>,
}
struct NativeList {
    state: ListState,
    models: Vec<Arc<MessageModel>>,
}
struct PendingInput {
    workload: String,
    index: usize,
    owner: String,
    text_sha256: String,
    frame: u64,
}
pub struct ChatPanel {
    service: ServiceHandle,
    generation: String,
    cache: ChatCache,
    snapshot: Option<Snapshot>,
    status: String,
    host_ready: bool,
    generation_transitions: Vec<serde_json::Value>,
    close_requested: bool,
    started: bool,
    loading: bool,
    refresh_pending: bool,
    target: usize,
    lists: BTreeMap<String, NativeList>,
    rows: BTreeMap<MessageKey, RowCache>,
    used: u64,
    parse_requests: u64,
    composers: BTreeMap<String, Entity<ComposerPanel>>,
    subscriptions: Vec<Subscription>,
    search: Entity<InputState>,
    query: String,
    results: Vec<MessageKey>,
    search_index: usize,
    body_queue: VecDeque<musebench_core::model::BodyTicket>,
    body_loading: bool,
    prepainted: BTreeMap<MessageKey, u64>,
    frame: u64,
    contrast: bool,
    plan: Option<crate::benchmark::BenchmarkPlan>,
    controller: Option<crate::benchmark::ControllerObservation>,
    startup_started: bool,
    startup_ready: bool,
    ready_at: Option<Instant>,
    closing: bool,
    benchmark_sequence: u64,
    last_benchmark_write: Instant,
    input_samples: Vec<serde_json::Value>,
    phase_seen: Option<String>,
    history_prepend: Option<serde_json::Value>,
    input_index: usize,
    pending_input: Option<PendingInput>,
    page_nonce: u64,
    complete_at: Option<Instant>,
    show_tasks: bool,
    browser_snapshot: Option<crate::webview::BrowserSnapshot>,
}
impl ChatPanel {
    pub fn new(
        service: ServiceHandle,
        generation: String,
        start: bool,
        plan: Option<crate::benchmark::BenchmarkPlan>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search loaded history only"));
        let sub = cx.subscribe_in(&search, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = input.read(cx).value().to_string();
                this.results = this.cache.search_loaded(&this.query);
                this.search_index = 0;
                cx.notify();
            }
        });
        let mut this = Self {
            service,
            cache: ChatCache::new(&generation),
            generation,
            snapshot: None,
            status: "Fixture host not started".into(),
            host_ready: false,
            generation_transitions: vec![],
            close_requested: false,
            started: false,
            loading: false,
            refresh_pending: false,
            target: if plan.is_some() { 0 } else { 600 },
            lists: BTreeMap::new(),
            rows: BTreeMap::new(),
            used: 0,
            parse_requests: 0,
            composers: BTreeMap::new(),
            subscriptions: vec![sub],
            search,
            query: String::new(),
            results: vec![],
            search_index: 0,
            body_queue: VecDeque::new(),
            body_loading: false,
            prepainted: BTreeMap::new(),
            frame: 0,
            contrast: false,
            plan,
            controller: None,
            startup_started: false,
            startup_ready: false,
            ready_at: None,
            closing: false,
            benchmark_sequence: 0,
            last_benchmark_write: Instant::now(),
            input_samples: vec![],
            phase_seen: None,
            history_prepend: None,
            input_index: 0,
            pending_input: None,
            page_nonce: 0,
            complete_at: None,
            show_tasks: true,
            browser_snapshot: None,
        };
        if start {
            this.ensure_started(cx);
        }
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(20))
                .await;
            if this
                .update_in(cx, |this, window, cx| this.poll(window, cx))
                .is_err()
            {
                break;
            }
        })
        .detach();
        this
    }
    pub fn request_close(&mut self, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        self.close_requested = true;
        self.status="Closing: waiting for the latest fixture drafts to be saved. Review any draft error, or explicitly discard unsaved text.".into();
        for composer in self.composers.values() {
            composer.update(cx, |c, cx| {
                c.prepare_close(cx);
            });
        }
        self.finish_close_if_ready(cx);
        cx.notify();
    }
    fn cancel_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Stop already admitted means the actor owns irreversible draining.
        // Cancelling a blocked close never withdraws an accepted save.
        if self.closing {
            return;
        }
        self.close_requested = false;
        for composer in self.composers.values() {
            composer.update(cx, |c, cx| c.cancel_close(cx));
        }
        self.status = "Close cancelled. Draft text retained; edit it before closing again.".into();
        if let Some(composer) = self
            .cache
            .active_task_id()
            .and_then(|id| self.composers.get(id))
        {
            composer.update(cx, |composer, cx| composer.focus(window, cx));
        }
        cx.notify();
    }
    fn finish_close_if_ready(&mut self, cx: &mut Context<Self>) {
        if self.close_requested
            && !self.closing
            && self.composers.values().all(|c| c.read(cx).close_ready(cx))
        {
            self.closing = true;
            self.service.stop_admission();
        }
    }
    fn close_blockers(&self, cx: &App) -> Vec<ComposerObservation> {
        self.composers
            .values()
            .filter_map(|composer| {
                let composer = composer.read(cx);
                (!composer.close_ready(cx)).then(|| composer.observation(cx))
            })
            .collect()
    }
    fn review_close_blocker(&mut self, task: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        // Recovery is explicit: cancel the close fence, reveal the owner, then
        // use the existing authoritative refresh and reviewed Save draft path.
        self.cancel_close(window, cx);
        self.show_tasks = true;
        self.activate(task, window, cx);
        self.status = match self.service.send(Command::Snapshot) {
            Ok(()) => format!("Review draft for {task}; refresh recovery retains local text. Choose Save draft after review."),
            Err(error) => format!("Could not refresh draft for {task}: {}. Local text is retained; retry recovery before saving.", error.code()),
        };
        cx.notify();
    }
    fn load_older(&mut self, cx: &mut Context<Self>) {
        self.target = (self.target + 100).min(2000);
        self.request_page(PageKind::Prepend);
        cx.notify();
    }
    fn history_position(&self) -> serde_json::Value {
        let Some(task) = self.cache.active_task_id() else {
            return serde_json::Value::Null;
        };
        let Some(list) = self.lists.get(task) else {
            return serde_json::Value::Null;
        };
        let offset = list.state.logical_scroll_top();
        serde_json::json!({"taskId":task,"messageId":list.models.get(offset.item_ix).map(|m|m.preview.id.as_str()),"itemIndex":offset.item_ix,"offsetPx":f32::from(offset.offset_in_item)})
    }
    fn prepend_view(&self) -> serde_json::Value {
        serde_json::json!({"loadedIds":self.cache.active().map(|c|c.messages.iter().map(|m|m.preview.id.clone()).collect::<Vec<_>>()).unwrap_or_default(),"anchor":self.history_position(),"observedAtFrame":self.frame})
    }
    pub fn ensure_started(&mut self, cx: &mut Context<Self>) {
        if !self.started {
            match self.service.send(Command::Connect) {
                Ok(()) => {
                    self.started = true;
                    self.status = "Launching owned fixture controller…".into();
                }
                Err(error) => {
                    self.status = format!("Could not start fixture controller: {}. Try again.", error.code());
                }
            }
            cx.notify();
        }
    }
    pub fn observe_browser(
        &mut self,
        snapshot: crate::webview::BrowserSnapshot,
        cx: &mut Context<Self>,
    ) {
        self.browser_snapshot = Some(snapshot);
        cx.notify();
    }
    fn mixed_browser_ready(&self) -> bool {
        let Some(snapshot) = &self.browser_snapshot else {
            return false;
        };
        let pages = &snapshot.retained_footprint;
        if pages.len() != 2 || snapshot.route_active {
            return false;
        }
        let valid = |id: &str| {
            pages
                .iter()
                .find(|p| p["partition"].as_str() == Some(id))
                .filter(|p| {
                    p["loadComplete"] == true
                        && p["innerWidth"] == 800
                        && p["innerHeight"] == 500
                        && p["visibilityReadbackSucceeded"] == true
                        && p["nativeVisible"] == false
                        && p["devicePixelRatio"].as_f64().is_some_and(|dpi| dpi > 0.)
                        && p["url"].as_str().is_some_and(|url| {
                            url.starts_with("http://127.0.0.1:") && url.ends_with("/probe")
                        })
                })
        };
        match (valid("cookie-A"), valid("cookie-B")) {
            (Some(a), Some(b)) => a["url"] == b["url"],
            _ => false,
        }
    }
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        if let Some(composer) = self.active_composer() {
            composer.update(cx, |composer, cx| composer.focus(window, cx));
        }
    }
    fn active_composer(&self) -> Option<&Entity<ComposerPanel>> {
        self.cache
            .active_task_id()
            .and_then(|id| self.composers.get(id))
    }
    fn activate(&mut self, task: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.cache.activate(task);
        self.loading = false;
        self.body_loading = false;
        self.body_queue.clear();
        self.prepainted.clear();
        self.lists.entry(task.into()).or_insert_with(|| {
            let state = ListState::new(0, ListAlignment::Top, px(600.));
            state.set_follow_mode(FollowMode::Tail);
            NativeList {
                state,
                models: vec![],
            }
        });
        self.request_page(PageKind::Latest);
        self.focus(window, cx);
        cx.notify();
    }
    fn request_page(&mut self, kind: PageKind) {
        if self.loading || self.target == 0 {
            return;
        }
        if let (Some(task), Ok(ticket)) = (
            self.cache.active_task_id().map(str::to_owned),
            self.cache.begin_page(kind),
        ) {
            self.page_nonce += 1;
            if self
                .service
                .send(Command::Page {
                    task,
                    nonce: self.page_nonce,
                    ticket,
                })
                .is_ok()
            {
                self.loading = true;
            }
        }
    }
    fn apply_snapshot(&mut self, snapshot: Snapshot, window: &mut Window, cx: &mut Context<Self>) {
        for draft in &snapshot.drafts {
            let Some(task) = &draft.task_id else {
                continue;
            };
            if let Some(composer) = self.composers.get(task) {
                composer.update(cx, |c, cx| {
                    c.recover(&self.generation, draft.clone(), window, cx)
                });
            } else {
                let generation = self.generation.clone();
                let draft = draft.clone();
                let composer = cx.new(|cx| ComposerPanel::new(&generation, draft, window, cx));
                let sub = cx.subscribe(&composer, |this, _, event, cx| {
                    if let ComposerEvent::Save(ticket) = event {
                        if let Err(error) = this.service.send(Command::Save(ticket.clone())) {
                            if let Some(task) = &ticket.request().task_id {
                                if let Some(composer) = this.composers.get(task) {
                                    composer.update(cx, |c, cx| c.finished(ticket, Err(error), cx));
                                }
                            }
                        }
                    }
                    cx.notify();
                });
                self.subscriptions.push(sub);
                self.composers.insert(task.clone(), composer);
            }
        }
        let initial = self.cache.active_task_id().is_none();
        let active = snapshot
            .tasks
            .iter()
            .find(|t| t.id == "fixture-history")
            .or_else(|| snapshot.tasks.first())
            .map(|t| t.id.clone());
        let revision = snapshot.revision;
        self.snapshot = Some(snapshot);
        if initial {
            if let Some(task) = active {
                self.activate(&task, window, cx);
            }
        }
        if let Err(error) = self.service.send(Command::Ack(revision)) {
            self.status = format!("Could not acknowledge the fixture snapshot: {}. Refresh to recover.", error.code());
        }
    }
    fn sync_list(&mut self) {
        let Some(task) = self.cache.active_task_id() else {
            return;
        };
        let Some(chat) = self.cache.active() else {
            return;
        };
        let Some(list) = self.lists.get_mut(task) else {
            return;
        };
        let old = &list.models;
        let new = &chat.messages;
        let prefix = old
            .iter()
            .zip(new)
            .take_while(|(a, b)| a.key == b.key)
            .count();
        let suffix = old
            .iter()
            .rev()
            .zip(new.iter().rev())
            .take(old.len().min(new.len()).saturating_sub(prefix))
            .take_while(|(a, b)| a.key == b.key)
            .count();
        if prefix != old.len() || old.len() != new.len() {
            list.state
                .splice(prefix..old.len() - suffix, new.len() - prefix - suffix);
        }
        for (ix, item) in new.iter().enumerate() {
            if old
                .iter()
                .find(|m| m.key == item.key)
                .is_some_and(|old| !Arc::ptr_eq(old, item))
            {
                list.state.remeasure_items(ix..ix + 1);
            }
        }
        list.models = new.clone();
        self.results = self.cache.search_loaded(&self.query);
    }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let events = self.service.poll();
        let mut changed = !events.is_empty();
        for event in events {
            match event {
                Event::Connected(generation, snapshot) => {
                    self.host_ready = true;
                    if generation != self.generation {
                        if self.generation_transitions.len() == 8 {
                            self.generation_transitions.remove(0);
                        }
                        self.generation_transitions.push(serde_json::json!({"from":self.generation,"to":generation,"snapshotRevision":snapshot.revision.0.to_string(),"observedAtFrame":self.frame}));
                        for draft in &snapshot.drafts {
                            if let Some(composer) =
                                draft.task_id.as_ref().and_then(|id| self.composers.get(id))
                            {
                                composer.update(cx, |c, cx| {
                                    c.host_restarted(&generation, draft.clone(), window, cx)
                                });
                            }
                        }
                        self.generation = generation;
                        self.cache.reset_generation(&self.generation);
                        self.lists.clear();
                        self.rows.clear();
                        self.loading = false;
                        self.body_loading = false;
                        self.body_queue.clear();
                        self.page_nonce += 1;
                    }
                    self.status =
                        "Host ready: actual fixture controller • four streams simulated".into();
                    self.apply_snapshot(snapshot, window, cx);
                }
                Event::Snapshot(snapshot) => self.apply_snapshot(snapshot, window, cx),
                Event::Page(task, nonce, ticket, result) => {
                    if nonce == self.page_nonce
                        && self.cache.active_task_id() == Some(task.as_str())
                    {
                        self.loading = false;
                        let page = match result {
                            Ok(page) => page,
                            Err(_) => {
                                self.refresh_pending = true;
                                continue;
                            }
                        };
                        let incomplete: Vec<_> = page
                            .messages
                            .iter()
                            .filter(|m| m.preview_incomplete)
                            .map(|m| MessageKey {
                                task_id: task.clone(),
                                message_id: m.id.clone(),
                            })
                            .collect();
                        if self.cache.apply_page(&task, &ticket, page).is_ok() {
                            for key in incomplete {
                                if self
                                    .cache
                                    .active()
                                    .and_then(|c| c.messages.iter().find(|m| m.key == key))
                                    .is_some_and(|m| {
                                        m.body.as_ref().is_none_or(|b| b.next_cursor.is_some())
                                    })
                                {
                                    self.body_queue.retain(|t| t.key != key);
                                    if self.body_queue.len() < 2000 {
                                        let cursor = self.cache.active()
                                            .and_then(|c| c.messages.iter().find(|m| m.key == key))
                                            .and_then(|m| m.body.as_ref())
                                            .and_then(|body| body.next_cursor.clone());
                                        if let Ok(ticket) = self.cache.begin_body(&key, cursor) {
                                            self.body_queue.push_back(ticket);
                                        }
                                    }
                                }
                            }
                            self.sync_list();
                        }
                    }
                }
                Event::Body(ticket, result) => {
                    self.body_loading = false;
                    match result {
                        Ok(chunk) => {
                            let next = chunk.next_cursor.clone();
                            if self.cache.apply_text(&ticket, chunk).is_ok() {
                                if next.is_some() {
                                    if let Ok(next) = self.cache.begin_body(&ticket.key, next) {
                                        self.body_queue.push_front(next);
                                    }
                                }
                                self.sync_list();
                            }
                        }
                        Err(HostError::Stale) => self.refresh_pending = true,
                        Err(_) => {
                            self.status =
                                "Full body unavailable; preview is labelled incomplete".into()
                        }
                    }
                }
                Event::Saved(ticket, result) => {
                    if let Some(task) = &ticket.request().task_id {
                        if let Some(composer) = self.composers.get(task) {
                            composer.update(cx, |c, cx| c.finished(&ticket, result, cx));
                        }
                    }
                }
                Event::Invalidated(event) => {
                    if self.cache.apply_invalidation(&self.generation, &event) {
                        if let Err(error) = self.service.send(Command::Snapshot) {
                            self.status = format!("Could not refresh invalidated drafts: {}. Refresh to recover.", error.code());
                        }
                        self.refresh_pending |=
                            invalidation_refreshes_history(self.cache.active_task_id(), &event);
                    }
                }
                Event::Error(error) => {
                    if matches!(error, HostError::Disconnected | HostError::UnknownOutcome) {
                        self.host_ready = false;
                    }
                    self.status = format!("Fixture host: {}. No provider requests.", error.code());
                    self.loading = false;
                }
                Event::Benchmark(value) => {
                    if let Some(plan) = &self.plan {
                        match crate::benchmark::ControllerObservation::parse(
                            &serde_json::to_vec(&value).unwrap_or_default(),
                            plan,
                            std::process::id(),
                        ) {
                            Ok(controller) => {
                                if self
                                    .controller
                                    .as_ref()
                                    .is_none_or(|c| controller.sequence > c.sequence)
                                {
                                    if self.controller.as_ref().is_some_and(|c| {
                                        controller.elapsed_ms < c.elapsed_ms
                                            || controller.phase_index < c.phase_index
                                    }) {
                                        self.status =
                                            "Benchmark controller clock or phase moved backwards"
                                                .into();
                                        continue;
                                    }
                                    let phase_changed = self.phase_seen != controller.phase;
                                    if phase_changed {
                                        self.phase_seen = controller.phase.clone();
                                        self.input_index = 0;
                                    }
                                    self.target = benchmark_history_target(
                                        controller.phase.as_deref(),
                                        self.history_prepend.is_some(),
                                    );
                                    if self.snapshot.as_ref().is_some_and(|s| {
                                        s.tasks.iter().any(|t| t.id == controller.selected_task_id)
                                    }) && (self.cache.active_task_id()
                                        != Some(controller.selected_task_id.as_str())
                                        || phase_changed)
                                    {
                                        self.activate(&controller.selected_task_id, window, cx);
                                    }
                                    self.controller = Some(controller);
                                }
                            }
                            Err(error) => {
                                self.status =
                                    format!("Benchmark controller observation rejected: {error}")
                            }
                        }
                    }
                }
                Event::Closed(cleanup) => {
                    self.host_ready = false;
                    self.status = if cleanup.confirmed {
                        "Owned fixture host closed".into()
                    } else {
                        "Owned fixture cleanup unknown; replacement fenced".into()
                    };
                    if self.closing {
                        cx.quit();
                    }
                }
            }
        }
        if !self.loading
            && self
                .cache
                .active()
                .is_some_and(|c| c.messages.len() < self.target && c.next_cursor.is_some())
        {
            self.request_page(PageKind::Prepend);
        } else if self.refresh_pending && !self.loading {
            self.refresh_pending = false;
            self.request_page(PageKind::Latest);
            changed = true;
        }
        if !self.body_loading {
            if let Some(ticket) = self.body_queue.pop_front() {
                match self.service.send(Command::Body(ticket)) {
                    Ok(()) => self.body_loading = true,
                    Err(error) => {
                        // The body ticket was not admitted. Refresh the page so
                        // its incomplete message can acquire a fresh ticket.
                        self.status = format!("Could not load message body: {}. Refresh to recover.", error.code());
                        self.refresh_pending = true;
                        changed = true;
                    }
                }
            }
        }
        self.finish_close_if_ready(cx);
        self.benchmark_tick(window, cx);
        if changed {
            cx.notify();
        }
    }
    fn benchmark_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let Some(plan) = self.plan.clone() else {
            return;
        };
        let Some(composer) = self.active_composer().cloned() else {
            return;
        };
        if self.close_requested {
            self.publish_benchmark_receipt(&plan, &composer, window, cx);
            return;
        }
        if !self.startup_started {
            if plan.mode == "mixed-webview" && !self.mixed_browser_ready() {
                return;
            }
            composer.update(cx, |c, cx| c.focus(window, cx));
            if !window.is_window_active()
                || !composer.read(cx).has_focus(window, cx)
                || composer.read(cx).observation(cx).bounds.is_none()
            {
                return;
            }
            self.startup_started = true;
            composer.update(cx, |c, cx| {
                c.focus(window, cx);
                c.synthetic_edit(crate::benchmark::STARTUP_TEXT, window, cx);
            });
            return;
        }
        let observation = composer.read(cx).observation(cx);
        let composer_focused = composer.read(cx).has_focus(window, cx);
        if !self.startup_ready
            && window.is_window_active()
            && composer_focused
            && observation.text_sha256
                == format!(
                    "{:x}",
                    sha2::Sha256::digest(crate::benchmark::STARTUP_TEXT.as_bytes())
                )
            && observation.change_count > 0
            && observation.durable_count > 0
            && observation.frame_count > 0
            && observation.prepainted_edit_revision == observation.edit_revision
            && observation.save_state == "Saved"
        {
            self.startup_ready = true;
            self.ready_at = Some(Instant::now());
            self.last_benchmark_write = Instant::now() - Duration::from_secs(2);
        }
        if let Some(pending) = &self.pending_input {
            if observation.task_id.as_deref() == Some(pending.owner.as_str())
                && observation.text_sha256 == pending.text_sha256
                && observation.frame_count > pending.frame
                && observation.prepainted_edit_revision == observation.edit_revision
            {
                self.input_samples.push(serde_json::json!({"workload":pending.workload,"index":pending.index,"taskId":pending.owner,"latencyMs":observation.last_frame_latency_ms,"method":"GPUI TextareaChange -> on_next_frame, followed by composer paint callback","scope":"synthetic-application-update"}));
                self.pending_input = None;
            } else if observation.task_id.as_deref() != Some(pending.owner.as_str()) {
                self.input_samples.push(serde_json::json!({"workload":pending.workload,"index":pending.index,"taskId":pending.owner,"status":"incomplete","scope":"synthetic-application-update","reason":"Active task changed before the matching text frame was observed"}));
                self.pending_input = None;
            }
        }
        if self
            .history_prepend
            .as_ref()
            .is_some_and(|action| action["status"] == "requested")
            && !self.loading
            && self.cache.active_task_id() == Some("fixture-history")
            && self.cache.active().is_some_and(|c| c.messages.len() >= 600)
            && self
                .history_prepend
                .as_ref()
                .and_then(|a| a["requestedAtFrame"].as_u64())
                .is_some_and(|frame| self.frame > frame + 1)
        {
            let after = self.prepend_view();
            if let Some(action) = self.history_prepend.as_mut() {
                action["anchorPreserved"] = serde_json::json!(
                    action["before"]["anchor"]["messageId"].is_string()
                        && after["anchor"]["messageId"].is_string()
                        && action["before"]["anchor"]["messageId"] == after["anchor"]["messageId"]
                        && (action["before"]["anchor"]["offsetPx"]
                            .as_f64()
                            .unwrap_or(f64::NAN)
                            - after["anchor"]["offsetPx"].as_f64().unwrap_or(f64::NAN))
                        .abs()
                            <= 1.
                );
                action["after"] = after;
                action["status"] = serde_json::json!("complete");
            }
        }
        let request_prepend = self.controller.as_ref().is_some_and(|controller| {
            controller.status == "running"
                && controller.phase.as_deref() == Some("loaded-history")
                && controller.elapsed_ms
                    - controller.raw["phaseStartedAtMs"]
                        .as_f64()
                        .unwrap_or(controller.elapsed_ms)
                    >= 5000.
        }) && self.history_prepend.is_none()
            && !self.loading
            && self.cache.active_task_id() == Some("fixture-history")
            && self.cache.active().is_some_and(|c| c.messages.len() == 500);
        if request_prepend {
            let controller = self.controller.as_ref().expect("prepend controller");
            self.history_prepend = Some(
                serde_json::json!({"status":"requested","taskId":"fixture-history","scheduledAtMs":5000,"requestedAtMs":controller.elapsed_ms-controller.raw["phaseStartedAtMs"].as_f64().unwrap_or(controller.elapsed_ms),"requestedAtFrame":self.frame,"before":self.prepend_view()}),
            );
            self.load_older(cx);
        }
        let mut completed = false;
        if let Some(controller) = &self.controller {
            completed = controller.status == "complete";
            if completed && self.complete_at.is_none() {
                self.complete_at = Some(Instant::now());
            }
            if plan.kind == "interactive"
                && controller.status == "running"
                && self.pending_input.is_none()
                && benchmark_input_due(
                    controller.raw["phaseStartedAtMs"].as_f64().unwrap_or(0.),
                    controller.elapsed_ms,
                    self.input_index,
                )
            {
                if let Some(workload) = &controller.phase {
                    let index = self.input_index;
                    self.input_index += 1;
                    let text = format!(
                        "Synthetic input {}:{} 你好 🧭",
                        controller.phase_index, index
                    );
                    self.pending_input = Some(PendingInput {
                        workload: workload.clone(),
                        index,
                        owner: observation.task_id.clone().unwrap_or_default(),
                        text_sha256: format!("{:x}", sha2::Sha256::digest(text.as_bytes())),
                        frame: observation.frame_count,
                    });
                    composer.update(cx, |c, cx| c.synthetic_edit(&text, window, cx));
                }
            }
        }
        self.publish_benchmark_receipt(&plan, &composer, window, cx);
        if completed
            && self.ready_at.is_some()
            && plan.kind == "interactive"
            && self
                .controller
                .as_ref()
                .is_some_and(|c| c.status == "complete")
        {
            if self
                .complete_at
                .is_some_and(|at| at.elapsed() >= Duration::from_secs(4))
                && !self.closing
            {
                self.request_close(cx);
            }
        } else if plan.kind == "startup"
            && self.startup_ready
            && self
                .ready_at
                .is_some_and(|at| at.elapsed() >= Duration::from_secs(4))
            && self
                .controller
                .as_ref()
                .is_some_and(|c| c.status != "waiting")
            && !self.closing
        {
            self.request_close(cx);
        }
    }
    fn publish_benchmark_receipt(
        &mut self,
        plan: &crate::benchmark::BenchmarkPlan,
        composer: &Entity<ComposerPanel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let observation = composer.read(cx).observation(cx);
        let composer_focused = composer.read(cx).has_focus(window, cx);
        if crate::benchmark::native_observation_due(
            self.startup_ready,
            self.close_requested,
            self.closing,
        ) && self.last_benchmark_write.elapsed() >= Duration::from_secs(1)
        {
            self.last_benchmark_write = Instant::now();
            self.benchmark_sequence += 1;
            let controller = self.controller.as_ref();
            let status = crate::benchmark::native_receipt_status(
                &plan.kind,
                controller.map(|c| c.status.as_str()),
                self.close_requested,
            );
            let mut view = serde_json::to_value(self.observation(cx)).unwrap_or_default();
            view["browser"] = self
                .browser_snapshot
                .as_ref()
                .map(serde_json::to_value)
                .transpose()
                .unwrap_or_default()
                .unwrap_or(serde_json::Value::Null);
            view["visibleIds"] = view["prepaintedIds"].clone();
            view["taskId"] = view["activeTaskId"].clone();
            let families = cx.text_system().all_font_names();
            let fonts_verified = families.iter().any(|f| f == "Segoe UI")
                && families.iter().any(|f| f == "Consolas");
            let phase_start = controller.and_then(|c| c.raw["phaseStartedAtMs"].as_f64());
            let receipt = serde_json::json!({"schemaVersion":1,"generation":plan.generation,"planSha256":plan.sha256,"sequence":self.benchmark_sequence.to_string(),"pid":std::process::id(),"status":status,"mode":plan.mode,
                "readiness":{"syntheticTextSha256":format!("{:x}",sha2::Sha256::digest(crate::benchmark::STARTUP_TEXT.as_bytes())),"renderedOrPrepainted":true,"osInputVerified":false,"method":"GPUI TextareaChange -> on_next_frame + composer paint + durable draft receipt"},
                "display":{"logicalWidth":f32::from(window.viewport_size().width),"logicalHeight":f32::from(window.viewport_size().height),"scaleFactor":window.scale_factor(),"visible":observation.bounds.is_some(),"focused":window.is_window_active(),"composerFocused":composer_focused,"uiFontFamily":"Segoe UI","uiFontSizePx":13,"transcriptFontSizePx":14,"monoFontFamily":"Consolas","fontAssetsVerified":fonts_verified},
                "runtimeVersions":{"framework":"gpui-kit 0.9.0 / gpui-pre 0.3.11","protocol":1,"node":"22.14.0","renderer":"DirectX11; direct-composition disabled"},
                "phase":controller.and_then(|c|c.phase.as_ref()),"phases":controller.map(|c|c.raw["phases"].clone()).unwrap_or_else(||serde_json::json!([])),"view":view,"controller":controller.map(|c|c.raw.clone()).unwrap_or(serde_json::Value::Null),"inputSamples":self.input_samples,"historyPrepend":self.history_prepend,"missingCapabilities":["OS keyboard/compositor timing is not measured","Physical IME, Narrator and mixed-monitor DPI remain unverified","Native initial chat activation is local; Electron has one extra legacy select dispatch"],"cleanup":"pending","observedPhaseElapsedMs":phase_start.and_then(|start|controller.map(|c|(c.elapsed_ms-start).max(0.)))});
            let rows = self
                .cache
                .active()
                .map(|c| {
                    c.messages
                        .iter()
                        .map(|m| {
                            [
                                m.preview.id.clone(),
                                m.preview.role.clone(),
                                m.preview.at.clone(),
                                m.text().to_string(),
                            ]
                        })
                        .collect()
                })
                .unwrap_or_default();
            let stream_rows = self
                .lists
                .iter()
                .filter(|(id, _)| id.starts_with("fixture-stream-"))
                .filter_map(|(id, list)| {
                    list.models
                        .iter()
                        .rev()
                        .find(|m| m.preview.role == "assistant")
                        .map(|m| [id.clone(), m.preview.id.clone(), m.text().to_string()])
                })
                .collect();
            if let Err(error) = self.service.send(Command::Observation {
                receipt,
                cache_rows: rows,
                stream_rows,
            }) {
                self.status = format!("Could not submit benchmark observation: {}. A later sample may retry.", error.code());
            }
        }
    }
    fn reserve_markdown_source(&mut self, key: &MessageKey, incoming: usize) -> bool {
        if incoming > 8 * 1024 * 1024 {
            return false;
        }
        loop {
            let replaced = self.rows.get(key).map_or(0, |row| row.assigned.len());
            let bytes = self.rows.values().map(|row| row.assigned.len()).sum();
            if markdown_budget_fits(
                self.rows.len(),
                bytes,
                replaced,
                incoming,
                !self.rows.contains_key(key),
            ) {
                return true;
            }
            let oldest = self
                .rows
                .iter()
                .filter(|(candidate, _)| *candidate != key)
                .min_by_key(|(_, row)| row.used)
                .map(|(key, _)| key.clone());
            let Some(oldest) = oldest else {
                return false;
            };
            self.rows.remove(&oldest);
        }
    }
    fn row(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(model) = self
            .cache
            .active()
            .and_then(|c| c.messages.get(ix))
            .cloned()
        else {
            return div().into_any_element();
        };
        self.used += 1;
        let used = self.used;
        if !self.rows.contains_key(&model.key) {
            if !self.reserve_markdown_source(&model.key, model.text().len()) {
                return div()
                    .child("Stored message exceeds the native Markdown source cache budget.")
                    .into_any_element();
            }
            let text = model.text().to_string();
            let state = cx.new(|cx| {
                TextViewState::markdown(&text, cx)
                    .selectable(true)
                    .scrollable(false)
            });
            self.rows.insert(
                model.key.clone(),
                RowCache {
                    entity: state,
                    assigned: text,
                    used,
                    selection_copy: Rc::default(),
                },
            );
            self.parse_requests += 1;
        }
        let reparse = self.rows.get(&model.key).is_some_and(|row| {
            row.assigned != model.text()
                && row.entity.read(cx).rendered_text().source() == row.assigned
        });
        if reparse && !self.reserve_markdown_source(&model.key, model.text().len()) {
            return div()
                .child("Stored message exceeds the native Markdown source cache budget.")
                .into_any_element();
        }
        let row = self.rows.get_mut(&model.key).expect("row cache entry");
        row.used = used;
        // Account for incoming bytes before assigning; at most one parser request per row.
        if reparse {
            row.assigned = model.text().to_string();
            *row.selection_copy.borrow_mut() = SelectionCopy::default();
            row.entity
                .update(cx, |state, cx| state.set_text(model.text(), cx));
            self.parse_requests += 1;
        }
        let state = row.entity.clone();
        let selection_copy = row.selection_copy.clone();
        let source = model.text().to_string();
        let id = model.key.element_id();
        let key = model.key.clone();
        let weak = cx.entity().downgrade();
        let bg: Hsla = if self.contrast {
            rgb(0x000000).into()
        } else {
            cx.theme().background
        };
        div()
            .id(SharedString::from(id.clone()))
            .accessibility_id(id.clone())
            .role(Role::ListItem)
            .aria_label(format!(
                "{} message {}",
                model.preview.role, model.preview.id
            ))
            .w_full()
            .p_4()
            .mb_2()
            .rounded_md()
            .bg(bg)
            .border_1()
            .border_color(cx.theme().border)
            .text_size(px(14.))
            .child(message_content(
                state,
                source,
                id,
                format!("{} · {}", model.preview.role, model.preview.at),
                selection_copy,
            ))
            .when(
                model.preview.preview_incomplete
                    && model.body.as_ref().is_none_or(|b| b.next_cursor.is_some()),
                |row| row.child("Loading full stored text; preview is incomplete."),
            )
            .child(
                canvas(
                    move |_, _, _| (),
                    move |_, _, window, cx| {
                        let _ = weak.update(cx, |this, _| {
                            this.prepainted.insert(key, this.frame);
                        });
                        let _ = window;
                    },
                )
                .h(px(0.))
                .w_full(),
            )
            .into_any_element()
    }
    pub fn observation(&self, cx: &App) -> ChatObservation {
        let chat = self.cache.active();
        ChatObservation {
            connection_status: self.status.clone(),
            host_ready: self.host_ready,
            generation_transitions: self.generation_transitions.clone(),
            page_in_flight: self.loading,
            scroll_anchor: self.history_position(),
            generation: self.generation.clone(),
            snapshot_revision: self
                .snapshot
                .as_ref()
                .map_or("0".into(), |s| s.revision.0.to_string()),
            active_task_id: self.cache.active_task_id().map(str::to_owned),
            loaded_count: chat.map_or(0, |c| c.messages.len()),
            total: chat.map_or(0, |c| c.total),
            loaded_ids: chat
                .map(|c| {
                    c.messages
                        .iter()
                        .map(|m| m.key.message_id.clone())
                        .collect()
                })
                .unwrap_or_default(),
            prepainted_ids: self
                .prepainted
                .iter()
                .filter(|(_, frame)| **frame + 1 >= self.frame)
                .map(|(key, _)| key.message_id.clone())
                .collect(),
            markdown_cache_entries: self.rows.len(),
            markdown_source_bytes: self.rows.values().map(|row| row.assigned.len()).sum(),
            protocol_counts: self.service.protocol_counts(),
            markdown_parse_requests: self.parse_requests,
            next_cursor_available: chat.is_some_and(|c| c.next_cursor.is_some()),
            composer: self.active_composer().map(|c| c.read(cx).observation(cx)),
            close_requested: self.close_requested,
            close_blockers: self.close_blockers(cx),
            fixture_label:
                "Actual controller fixtures; four synthetic runtime contexts; no provider sends",
            real_providers: false,
            cleanup: self
                .service
                .cleanup
                .lock()
                .map(|c| c.clone())
                .unwrap_or_default(),
        }
    }
}

impl Render for ChatPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.frame += 1;
        let active = self.cache.active_task_id().map(str::to_owned);
        let tasks = self
            .snapshot
            .as_ref()
            .map(|s| s.tasks.clone())
            .unwrap_or_default();
        let state = active
            .as_ref()
            .and_then(|id| self.lists.get(id))
            .map(|l| l.state.clone());
        let weak = cx.entity().downgrade();
        let composer = self.active_composer().cloned();
        let close_blockers = self.close_blockers(cx);
        div()
            .size_full()
            .flex()
            .gap_3()
            .when(self.show_tasks, |view| {
                view.child(
                    div()
                        .w(px(190.))
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child("Controller fixture chats")
                        .children(tasks.into_iter().map(|task| {
                            let id = format!("pilot.chat.task.{}:{}", task.id.len(), task.id);
                            let selected = active.as_ref() == Some(&task.id);
                            Button::new(SharedString::from(id.clone()))
                                .label(format!(
                                    "{}{}",
                                    if selected { "● " } else { "" },
                                    task.title
                                ))
                                .accessibility_id(id)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.activate(&task.id, window, cx)
                                }))
                        }))
                        .child("All streams are simulated. No provider Send is available.")
                        .child(
                            Button::new("pilot.chat.theme")
                                .label("Light / dark")
                                .accessibility_id("pilot.chat.theme")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.contrast = false;
                                    let mode = if cx.theme().is_dark() {
                                        ThemeMode::Light
                                    } else {
                                        ThemeMode::Dark
                                    };
                                    Theme::change(mode, Some(window), cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("pilot.chat.contrast")
                                .label("High contrast preview")
                                .accessibility_id("pilot.chat.contrast")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.contrast = !this.contrast;
                                    if this.contrast {
                                        apply_high_contrast(cx);
                                    } else {
                                        let mode = if cx.theme().is_dark() {
                                            ThemeMode::Dark
                                        } else {
                                            ThemeMode::Light
                                        };
                                        Theme::change(mode, Some(window), cx);
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("pilot.chat.motion")
                                .label("Toggle reduced motion")
                                .accessibility_id("pilot.chat.motion")
                                .on_click(|_, _, cx| {
                                    cx.set_reduce_motion(!cx.reduce_motion());
                                }),
                        )
                        .child(
                            Button::new("pilot.chat.refresh")
                                .label("Refresh / recover drafts")
                                .accessibility_id("pilot.chat.refresh")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    match this.service.send(Command::Snapshot) {
                                        Ok(()) => this.refresh_pending = true,
                                        Err(error) => this.status = format!("Could not refresh drafts: {}. Try again.", error.code()),
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            Button::new("pilot.chat.reconnect")
                                .label("Restart fixture host / recover")
                                .accessibility_id("pilot.chat.reconnect")
                                .disabled(self.plan.is_some())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    match this.service.send(Command::Reconnect) {
                                        Ok(()) => {
                                            this.host_ready = false;
                                            this.status = "Restarting only the owned fixture host…".into();
                                        }
                                        Err(error) => this.status = format!("Could not restart fixture host: {}. Try again.", error.code()),
                                    }
                                    cx.notify();
                                })),
                        ),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .id("pilot.chat.connection")
                            .role(Role::Status)
                            .aria_label(self.status.clone())
                            .child(self.status.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Input::new(&self.search)
                                    .accessibility_id("pilot.chat.search")
                                    .aria_label("Search loaded history only"),
                            )
                            .child(format!(
                                "{} loaded · {} matches",
                                self.cache.active().map_or(0, |c| c.messages.len()),
                                self.results.len()
                            ))
                            .child(
                                Button::new("pilot.chat.search-next")
                                    .label("Next match")
                                    .disabled(self.results.is_empty())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(key) = this
                                            .results
                                            .get(this.search_index % this.results.len().max(1))
                                        {
                                            if let Some(list) = this.lists.get(&key.task_id) {
                                                if let Some(ix) =
                                                    list.models.iter().position(|m| &m.key == key)
                                                {
                                                    list.state.scroll_to_reveal_item(ix);
                                                }
                                            }
                                            this.search_index += 1;
                                            cx.notify();
                                        }
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                Button::new("pilot.chat.load-older")
                                    .label("Load older history")
                                    .accessibility_id("pilot.chat.load-older")
                                    .disabled(
                                        self.loading
                                            || !self
                                                .cache
                                                .active()
                                                .is_some_and(|c| c.next_cursor.is_some()),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.load_older(cx);
                                    })),
                            )
                            .child(
                                Button::new("pilot.chat.toggle-panel")
                                    .label("Toggle chat panel")
                                    .accessibility_id("pilot.chat.toggle-panel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.show_tasks = !this.show_tasks;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("pilot.chat.earlier")
                                    .label("Scroll earlier")
                                    .accessibility_id("pilot.chat.earlier")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(list) = this
                                            .cache
                                            .active_task_id()
                                            .and_then(|id| this.lists.get(id))
                                        {
                                            list.state.scroll_by(px(-450.));
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("pilot.chat.later")
                                    .label("Scroll later")
                                    .accessibility_id("pilot.chat.later")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(list) = this
                                            .cache
                                            .active_task_id()
                                            .and_then(|id| this.lists.get(id))
                                        {
                                            list.state.scroll_by(px(450.));
                                        }
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("pilot.chat.bottom")
                                    .label("Follow bottom")
                                    .accessibility_id("pilot.chat.bottom")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(id) = this.cache.active_task_id() {
                                            if let Some(list) = this.lists.get(id) {
                                                list.state.set_follow_mode(FollowMode::Tail);
                                            }
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .when(self.close_requested, |view| {
                        view.child(
                            Button::new("pilot.chat.cancel-close")
                                .label("Cancel close / resume editing")
                                .accessibility_id("pilot.chat.cancel-close")
                                .disabled(self.closing)
                                .on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.cancel_close(window, cx)
                                    }),
                                ),
                        )
                        .children(close_blockers.into_iter().filter_map(|blocker| {
                            let task = blocker.task_id?;
                            let id = format!("pilot.chat.review-draft.{}:{}", task.len(), task);
                            let reason = match blocker.error_classification {
                                Some(ComposerErrorClass::InputTooLong) => "shorten draft to save",
                                Some(ComposerErrorClass::UnknownOutcome) => {
                                    "save outcome needs review"
                                }
                                Some(ComposerErrorClass::Conflict) => "changed draft needs review",
                                Some(ComposerErrorClass::Rejected) => {
                                    "save rejected; edit to retry"
                                }
                                None if blocker.requires_review => "recovered draft needs review",
                                None => "waiting for durable save",
                            };
                            let label = format!(
                                "Review draft: {} / {} — {}",
                                blocker.project_id, task, reason
                            );
                            Some(
                                Button::new(SharedString::from(id.clone()))
                                    .label(label)
                                    .accessibility_id(id)
                                    .disabled(self.closing)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.review_close_blocker(&task, window, cx);
                                    })),
                            )
                        }))
                        .child(
                            Button::new("pilot.chat.discard-close")
                                .label("Close without saving unsaved drafts")
                                .accessibility_id("pilot.chat.discard-close")
                                .on_click(cx.listener(|this, _, _, _| {
                                    this.closing = true;
                                    this.service.stop_admission();
                                })),
                        )
                    })
                    .child(
                        div()
                            .id("pilot.chat.history")
                            .accessibility_id("pilot.chat.history")
                            .role(Role::List)
                            .aria_label("Variable height loaded chat history")
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .when_some(state, |view, state| {
                                view.child(
                                    list(state, move |ix, window, cx| {
                                        weak.update(cx, |this, cx| this.row(ix, window, cx))
                                            .unwrap_or_else(|_| div().into_any_element())
                                    })
                                    .size_full(),
                                )
                            }),
                    )
                    .when_some(composer, |view, composer| view.child(composer)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        benchmark_history_target, benchmark_input_due, invalidation_refreshes_history,
        markdown_budget_fits,
    };
    #[gpui_kit::test]
    fn high_contrast_rich_text_uses_readable_header_link_and_code_tokens(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::component::{ActiveTheme, Theme, ThemeMode};
        fn ratio(a: gpui_kit::Hsla, b: gpui_kit::Hsla) -> f32 {
            let luminance = |c: gpui_kit::Hsla| {
                let c = c.to_rgb();
                let linear = |v: f32| {
                    if v <= 0.04045 {
                        v / 12.92
                    } else {
                        ((v + 0.055) / 1.055).powf(2.4)
                    }
                };
                0.2126 * linear(c.r) + 0.7152 * linear(c.g) + 0.0722 * linear(c.b)
            };
            let a = luminance(a);
            let b = luminance(b);
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        }
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                Theme::change(mode, None, cx);
                super::apply_high_contrast(cx);
                let t = cx.theme();
                assert!(
                    ratio(t.table_head_foreground, t.table_head) >= 7.,
                    "table heading contrast"
                );
                assert!(ratio(t.link, t.background) >= 7., "link contrast");
                assert!(ratio(t.foreground, t.muted) >= 7., "fenced code contrast");
                assert!(ratio(t.foreground, t.accent) >= 7., "inline code contrast");
            }
        });
    }

    #[gpui_kit::test]
    fn message_copy_preserves_a_real_range_across_pointer_press(cx: &mut gpui_kit::TestAppContext) {
        use gpui_kit::component::text::TextViewState;
        use gpui_kit::{
            div, point, px, AppContext, Context, Entity, IntoElement, Modifiers, MouseButton,
            ParentElement, Render, Styled, Window,
        };
        const SOURCE: &str = "Selection 你好 🧭\n\nA separate paragraph must not be copied.";
        struct Harness {
            state: Entity<TextViewState>,
            selection: std::rc::Rc<std::cell::RefCell<super::SelectionCopy>>,
        }
        impl Render for Harness {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().w(px(600.)).child(super::message_content(
                    self.state.clone(),
                    SOURCE.into(),
                    "range".into(),
                    "fixture".into(),
                    self.selection.clone(),
                ))
            }
        }
        cx.update(gpui_kit::init);
        let (root, cx) = cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| Harness {
                state: cx.new(|cx| {
                    TextViewState::markdown(SOURCE, cx)
                        .selectable(true)
                        .scrollable(false)
                }),
                selection: Default::default(),
            });
            gpui_kit::component::Root::new(view, window, cx)
        });
        let view = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<Harness>().unwrap()
        });
        cx.run_until_parked();
        cx.update(|window, cx| window.draw(cx).clear(cx));
        // First paragraph is immediately below the 32px button header.
        cx.simulate_mouse_down(
            point(px(1.), px(45.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.simulate_mouse_move(
            point(px(260.), px(45.)),
            Some(MouseButton::Left),
            Modifiers::default(),
        );
        cx.simulate_mouse_up(
            point(px(260.), px(45.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let selected = view.read_with(cx, |v, cx| v.state.read(cx).selected_text());
        assert_eq!(selected.trim(), "Selection 你好 🧭");
        cx.simulate_keystrokes("ctrl-c");
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().and_then(|c| c.text()),
                Some("Selection 你好 🧭".into())
            )
        });
        // The actual button click dispatches Root's clearing capture handler
        // before its own bubble handler, with a redraw between down and up.
        cx.simulate_mouse_down(
            point(px(500.), px(15.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_mouse_up(
            point(px(500.), px(15.)),
            MouseButton::Left,
            Modifiers::default(),
        );
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().and_then(|c| c.text()),
                Some(selected)
            )
        });
        // A later click after the range was cleared must use the whole source.
        cx.update(|window, cx| window.draw(cx).clear(cx));
        cx.simulate_click(point(px(500.), px(15.)), Modifiers::default());
        cx.update(|_, cx| {
            assert_eq!(
                cx.read_from_clipboard().and_then(|c| c.text()),
                Some(SOURCE.into())
            )
        });
    }

    #[test]
    fn markdown_budget_accounts_for_insertion_and_existing_row_growth_before_assignment() {
        let limit = 8 * 1024 * 1024;
        assert!(!markdown_budget_fits(8, limit, 0, 1, true));
        assert!(!markdown_budget_fits(8, limit, 1, 2, false));
        assert!(markdown_budget_fits(128, limit, 100, 100, false));
        assert!(markdown_budget_fits(127, limit - 100, 0, 100, true));
        assert!(!markdown_budget_fits(128, 0, 0, 1, true));
        assert!(!markdown_budget_fits(0, 0, 0, limit + 1, true));
    }
    #[test]
    fn loaded_phase_uses_five_pages_then_one_existing_prepend_page() {
        assert_eq!(benchmark_history_target(Some("loaded-history"), false), 500);
        assert_eq!(benchmark_history_target(Some("loaded-history"), true), 600);
        assert_eq!(benchmark_history_target(Some("idle-code"), false), 0);
        assert_eq!(benchmark_history_target(Some("streaming"), true), 100);
    }

    #[test]
    fn other_chat_stream_invalidations_leave_history_pager_available() {
        use musebench_core::protocol::{Invalidation, Revision};
        let mut event = Invalidation {
            revision: Revision(2),
            changed_task_ids: vec!["fixture-stream-0".into(), "fixture-stream-1".into()],
            resync: false,
        };
        assert!(!invalidation_refreshes_history(
            Some("fixture-history"),
            &event
        ));
        assert!(invalidation_refreshes_history(
            Some("fixture-stream-0"),
            &event
        ));
        event.changed_task_ids.clear();
        event.resync = true;
        assert!(invalidation_refreshes_history(
            Some("fixture-history"),
            &event
        ));
    }

    #[test]
    fn synthetic_inputs_wait_two_seconds_from_each_authoritative_phase_start() {
        assert!(!benchmark_input_due(0., 1999., 0));
        assert!(benchmark_input_due(0., 2000., 0));
        assert!(!benchmark_input_due(30100., 32000., 0));
        assert!(benchmark_input_due(30100., 32100., 0));
        assert!(!benchmark_input_due(60200., 62199., 0));
        assert!(benchmark_input_due(60200., 62200., 0));
    }
}
