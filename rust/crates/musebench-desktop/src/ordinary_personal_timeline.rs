//! Local conversation navigation. Only the open page is read. Previews live
//! in this pane and are never added to chat history, settings or control status.
use super::collection_document::{
    Document, GroupKind, Scope, meta_location, source_path, source_url,
};
use super::*;
use std::cell::Cell;

#[path = "ordinary_personal_timeline_document.rs"]
mod document;

struct Binding {
    kind: Kind,
    state: Rc<RefCell<TabState>>,
    navigation: u64,
    history: u64,
    url: String,
}

impl Binding {
    fn current(&self, pane: &Pane) -> bool {
        if !pane.timeline_available() || pane.selected != Some(self.kind)
            || !pane.tab(self.kind).is_some_and(|t| Rc::ptr_eq(&t.state, &self.state))
        {
            return false;
        }
        let s = self.state.borrow();
        s.navigation == self.navigation && s.history_epoch == self.history && s.navigation != 0
            && s.visible && !s.loading && s.committed_site && !s.closed
            && !s.auth && !s.expired && !s.failed
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Selection {
    column: u64,
    index: usize,
    count: usize,
    prompt: u64,
    reply: Option<u64>,
    fingerprint: [u8; 32],
}

struct Preview {
    selection: Selection,
    prompt: Option<String>,
    reply: Option<String>,
    follow: bool,
}

#[derive(Clone, Copy)]
enum Action {
    Locate,
    Preview(usize),
    JumpPrompt,
    JumpReply,
    Refresh,
}

pub(super) struct Timeline {
    binding: Rc<Binding>,
    ticket: Rc<Cell<bool>>,
    working: Option<Action>,
    preview: Option<Preview>,
    refresh: Instant,
}

impl Drop for Timeline {
    fn drop(&mut self) {
        self.ticket.set(false);
    }
}

impl Pane {
    fn timeline_available(&self) -> bool {
        self.visible && !self.closing && !self.unknown && !self.preparing && self.creating.is_none()
            && self.settings_request.is_none() && self.service.is_none()
            && self.tab(Kind::Account).is_none() && self.signals.borrow().popup.is_none()
            && self.signals.borrow().invalidate.is_none()
    }

    fn timeline_binding(&self, cx: &App) -> Option<Rc<Binding>> {
        if !self.timeline_available() { return None; }
        let kind = self.selected?;
        let tab = self.tab(kind)?;
        let url = source_url(&tab.view.read(cx).raw().webview()).ok()?;
        let supported = match kind {
            Kind::Destination(PersonalDestination::Bot) | Kind::Thread(_) => {
                source_path(&Routes::Official, &url)
                    .is_some_and(|p| p == "/" || GroupKind::Chats.item_path(p).is_some())
            }
            Kind::Destination(PersonalDestination::Chat)
            | Kind::MetaHistory | Kind::MetaTool(MetaTool::NewChat) => {
                meta_location(&Routes::Official, &url)
                    .is_some_and(|(_, p)| p == "/" || meta_document::conversation(p))
            }
            _ => false,
        };
        if !supported { return None; }
        let s = tab.state.borrow();
        let binding = Binding {
            kind, state: tab.state.clone(), navigation: s.navigation, history: s.history_epoch, url,
        };
        binding.current(self).then(|| Rc::new(binding))
    }

    fn timeline_ready(&self) -> bool {
        self.collections.timeline_ready() && self.meta.timeline_ready()
    }

    pub(super) fn timeline_working(&self) -> bool {
        self.timeline.as_ref().is_some_and(|t| t.working.is_some())
    }

    pub(super) fn discard_stale_timeline(&mut self, cx: &App) -> bool {
        let Some(t) = &self.timeline else { return false };
        if t.binding.current(self)
            && self.tab(t.binding.kind).is_some_and(|tab| {
                source_url(&tab.view.read(cx).raw().webview()).as_ref() == Ok(&t.binding.url)
            })
        {
            return false;
        }
        self.timeline = None;
        true
    }
}

impl OrdinaryStartupView {
    fn timeline_visible(&self, w: &Window) -> bool {
        self.section == Section::Personal && !self.closing && !self.opening
            && self.document_viewer.is_none() && w.is_visible() && w.is_window_active()
    }

    pub(super) fn watch_timeline(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.personal_browser.timeline.is_none() { return; }
        if !self.timeline_visible(w) || self.personal_browser.discard_stale_timeline(cx) {
            self.personal_browser.timeline = None;
            cx.notify();
            return;
        }
        let pane = &self.personal_browser;
        let Some(t) = &pane.timeline else { return };
        if t.working.is_none() && t.preview.is_some() && Instant::now() >= t.refresh && pane.timeline_ready() {
            let ticket = t.ticket.clone();
            self.timeline_action(&ticket, Action::Refresh, w, cx);
        }
    }

    fn timeline_action(
        &mut self, previous: &Rc<Cell<bool>>, action: Action, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.timeline_visible(w) || self.busy() || !self.personal_browser.timeline_ready() {
            return;
        }
        let pane = &mut self.personal_browser;
        let Some(t) = &pane.timeline else { return };
        // A user gesture can supersede a read-only refresh. Keep keyboard
        // focus on the active control while watching a streaming response.
        if !matches!(t.working, None | Some(Action::Refresh))
            || !Rc::ptr_eq(&t.ticket, previous) || !t.binding.current(pane)
        {
            return;
        }
        let binding = t.binding.clone();
        let selection = t.preview.as_ref().map(|p| (p.selection, p.follow));
        let Some(tab) = pane.tab(binding.kind) else { return };
        let web = tab.view.read(cx).raw().webview();
        if source_url(&web).as_ref() != Ok(&binding.url) || self.saved.profile.revalidate().is_err() {
            pane.timeline = None;
            cx.notify();
            return;
        }
        let signals = pane.signals.clone();
        let ticket = Rc::new(Cell::new(true));
        let Some(t) = &mut pane.timeline else { return };
        t.ticket.set(false);
        t.ticket = ticket.clone();
        t.working = Some(action);
        cx.notify();

        let profile = self.saved.profile.clone();
        let deadline = Instant::now() + Duration::from_secs(4);
        cx.spawn_in(w, async move |this, cx| {
            let owner = this.clone();
            let context = RefCell::new(cx.clone());
            let active = ticket.clone();
            let bound = binding.clone();
            let current = Rc::new(move || {
                let Ok(mut context) = context.try_borrow_mut() else { return false };
                context.update(|w, cx| {
                    let Some(entity) = owner.upgrade() else { return false };
                    let v = entity.read(cx);
                    let b = &v.personal_browser;
                    v.timeline_visible(w) && !v.busy() && Arc::ptr_eq(&profile, &v.saved.profile)
                        && b.timeline_ready() && bound.current(b)
                        && b.timeline.as_ref().is_some_and(|t| Rc::ptr_eq(&t.ticket, &active))
                        && b.tab(bound.kind).is_some_and(|tab| {
                            let mut visible = windows::core::BOOL::default();
                            unsafe { tab.view.read(cx).raw().controller().IsVisible(&mut visible) }.is_ok()
                                && visible.as_bool()
                        })
                }).unwrap_or(false)
            });
            let page = Document {
                web, state: binding.state.clone(), signals, routes: Routes::Official,
                active: ticket.clone(), deadline, executor: cx.background_executor().clone(),
                navigation: binding.navigation, url: binding.url.clone(),
                scope: Scope::Timeline(current), root_node: Cell::new(None),
            };
            let result = page.timeline_read(binding.kind, action, selection).await;
            let current = page.current().is_ok();
            let _ = this.update_in(cx, |v, w, cx| {
                let visible = current && v.timeline_visible(w) && binding.current(&v.personal_browser);
                let Some(t) = &mut v.personal_browser.timeline else { return };
                if !Rc::ptr_eq(&t.ticket, &ticket) { return; }
                if visible {
                    t.preview = result.ok();
                    t.working = None;
                    t.refresh = Instant::now() + Duration::from_secs(2);
                } else {
                    v.personal_browser.timeline = None;
                }
                cx.notify();
            });
        }).detach();
    }

    fn dismiss_timeline(&mut self, ticket: &Rc<Cell<bool>>, cx: &mut Context<Self>) {
        if self.personal_browser.timeline.as_ref().is_some_and(|t| Rc::ptr_eq(ticket, &t.ticket)) {
            self.personal_browser.timeline = None;
            cx.notify();
        }
    }

    pub(super) fn timeline_controls(&self, busy: bool, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let pane = &self.personal_browser;
        let locked = busy || !pane.timeline_ready();
        let mut group = div().id("personal.timeline").role(Role::Group)
            .aria_label("Conversation timeline").min_w_0().flex().flex_col().gap_1();
        let Some(t) = &pane.timeline else {
            let binding = pane.timeline_binding(cx)?;
            return Some(group.child(Button::new("personal.timeline.open").label("Prompt timeline")
                .on_activate(locked, cx.listener(move |v, _, w, cx| {
                    if !v.timeline_visible(w) || v.busy() || !binding.current(&v.personal_browser)
                        || !v.personal_browser.timeline_ready() || v.personal_browser.timeline.is_some()
                    {
                        return;
                    }
                    let ticket = Rc::new(Cell::new(true));
                    v.personal_browser.timeline = Some(Timeline {
                        binding: binding.clone(), ticket: ticket.clone(), working: None, preview: None,
                        refresh: Instant::now(),
                    });
                    v.timeline_action(&ticket, Action::Locate, w, cx);
                }))));
        };
        if !t.binding.current(pane) { return None; }
        group = group.w_full().max_h(px(148.)).overflow_y_scroll();
        let locked = locked || !matches!(t.working, None | Some(Action::Refresh));
        let ticket = t.ticket.clone();
        let mut controls = div().flex().flex_wrap().gap_1();
        if let Some(p) = &t.preview {
            let s = p.selection;
            let last = s.count - 1;
            let prev = s.index.saturating_sub(1);
            let next = (s.index + 1).min(last);
            let key = t.ticket.clone();
            group = group.capture_key_down(cx.listener(move |v, event: &KeyDownEvent, w, cx| {
                let m = &event.keystroke.modifiers;
                if m.control || m.alt || m.shift || m.platform || event.prefer_character_input
                    || crate::ordinary_startup_view::shortcuts::native_composition()
                {
                    return;
                }
                let index = match event.keystroke.key.as_str() {
                    "home" => 0,
                    "end" => last,
                    "up" | "left" => prev,
                    "down" | "right" => next,
                    "pageup" => s.index.saturating_sub(5),
                    "pagedown" => (s.index + 5).min(last),
                    "escape" => {
                        v.dismiss_timeline(&key, cx);
                        w.prevent_default();
                        cx.stop_propagation();
                        return;
                    }
                    _ => return,
                };
                v.timeline_action(&key, Action::Preview(index), w, cx);
                w.prevent_default();
                cx.stop_propagation();
            }));
            controls = controls.child(format!("Prompt {} of {}", s.index + 1, s.count));
            for (id, label, action, disabled) in [
                ("personal.timeline.first", "First", Action::Preview(0), s.index == 0),
                ("personal.timeline.previous", "Previous", Action::Preview(prev), s.index == 0),
                ("personal.timeline.next", "Next", Action::Preview(next), s.index == last),
                ("personal.timeline.last", "Last", Action::Preview(last), s.index == last),
                ("personal.timeline.prompt", "Go to prompt", Action::JumpPrompt, false),
                ("personal.timeline.reply", "Go to reply", Action::JumpReply, s.reply.is_none()),
            ] {
                let ticket = t.ticket.clone();
                controls = controls.child(Button::new(id).label(label)
                    .on_activate(locked || disabled, cx.listener(move |v, _, w, cx| {
                        v.timeline_action(&ticket, action, w, cx);
                    })));
            }
        } else if t.working.is_some() {
            controls = controls.child("Finding prompts…");
        } else {
            controls = controls.child("Couldn’t verify the conversation. Open a loaded chat and try again.");
        }
        let close = t.ticket.clone();
        group = group.child(controls
            .child(Button::new("personal.timeline.current").label("Find current prompt")
                .on_activate(locked, cx.listener(move |v, _, w, cx| {
                    v.timeline_action(&ticket, Action::Locate, w, cx);
                })))
            .child(Button::new("personal.timeline.close").label("Close timeline")
                .on_activate(false, cx.listener(move |v, _, _, cx| v.dismiss_timeline(&close, cx)))));
        if let Some(p) = &t.preview {
            for (id, label, text) in [
                ("personal.timeline.question", "Prompt", &p.prompt),
                ("personal.timeline.answer", "Reply", &p.reply),
            ] {
                if let Some(text) = text {
                    group = group.child(div().id(id).role(Role::Label)
                        .overflow_x_scroll().whitespace_nowrap().child(format!("{label} · {text}")));
                }
            }
        }
        Some(group)
    }
}
