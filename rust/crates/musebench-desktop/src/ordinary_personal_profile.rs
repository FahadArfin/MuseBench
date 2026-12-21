use super::collection_document::{source_url, Document, Scope};
use super::*;
use gpui_kit::component::{input::{Input, InputState}, Disableable};
use musebench_platform::ordinary_profile::SavedLocalProfile;
use std::{cell::Cell, sync::atomic::{AtomicBool, Ordering}};
#[path = "ordinary_personal_avatar.rs"]
mod avatar;

pub(super) struct Editor {
    owner: String,
    state: Rc<RefCell<TabState>>,
    navigation: u64,
    history: u64,
    active: Arc<AtomicBool>,
    reviewing: Rc<Cell<bool>>,
    form: Option<Form>,
    pending: bool,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.reviewing.set(false);
        self.active.store(false, Ordering::Release);
    }
}

struct Form {
    provider: String,
    record: Option<SavedLocalProfile>,
    name: Entity<InputState>,
    handle: Entity<InputState>,
    bio: Entity<InputState>,
    avatar: avatar::Picture,
    saved: bool,
}

impl Form {
    fn new(record: SavedLocalProfile, provider: String, saved: bool, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let mut field = |placeholder: &'static str, value: &str, limit: usize, handle: bool| {
            let input = cx.new(|cx| {
                InputState::new(w, cx).placeholder(placeholder).validate(move |text, _| {
                    text.encode_utf16().count() <= limit
                        && !text.chars().any(|c| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
                        && (!handle || text.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-')))
                })
            });
            input.update(cx, |input, cx| input.set_value(value.to_owned(), w, cx));
            input
        };
        Self {
            name: field("Display name", record.name(), 60, false),
            handle: field("Local handle", record.handle(), 30, true),
            bio: field("Bio", record.bio(), 160, false),
            avatar: avatar::Picture::new(&record, &provider),
            record: Some(record), provider, saved,
        }
    }
}

impl Pane {
    pub(in crate::ordinary_startup_view) fn profile_private(&self) -> bool {
        self.local_profile.is_some()
    }

    pub(super) fn profile_working(&self) -> bool {
        self.local_profile.as_ref().is_some_and(|editor| editor.pending)
    }

    fn profile_source(&self) -> Option<(&Tab, &str)> {
        if !self.visible || self.closing || self.unknown || self.preparing || self.creating.is_some()
            || self.selected != Some(Kind::MetaHistory) || self.tab(Kind::Account).is_some()
            || self.signals.borrow().popup.is_some() || self.signals.borrow().invalidate.is_some()
        {
            return None;
        }
        let tab = self.tab(Kind::MetaHistory)?;
        let s = tab.state.borrow();
        if !s.visible || !s.committed_site || s.loading || s.closed || s.expired || s.auth
            || s.failed || s.process_failed || s.account_boundary
        {
            return None;
        }
        Some((tab, self.meta.profile_owner(tab)?))
    }

    pub(super) fn discard_stale_profile(&mut self) -> bool {
        let Some(editor) = &self.local_profile else { return false };
        if self.profile_source().is_some_and(|(tab, owner)| {
            let state = tab.state.borrow();
            editor.owner == owner && Rc::ptr_eq(&editor.state, &tab.state)
                && editor.navigation == state.navigation && editor.history == state.history_epoch
        }) {
            return false;
        }
        self.local_profile = None;
        true
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn check_local_profile_account(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.request_meta(meta::Action::LocalPins, w, cx);
    }

    fn review_local_profile(&mut self, saving: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Personal || self.busy() || !self.personal_browser.same_personal_profile(&self.saved.profile) {
            return;
        }
        let pane = &mut self.personal_browser;
        if pane.discard_stale_profile()
            || (saving && pane.local_profile.is_none())
            || (!saving && pane.local_profile.as_ref().is_some_and(|editor|
                editor.pending || editor.form.as_ref().is_none_or(|form| form.record.is_some())))
            || !pane.meta.timeline_ready() || pane.timeline.is_some()
        {
            cx.notify();
            return;
        }
        let Some((tab, owner)) = pane.profile_source() else { return };
        let owner = owner.to_owned();
        let web = tab.view.read(cx).raw().webview();
        let Ok(url) = source_url(&web) else { return };
        let state = tab.state.clone();
        let navigation = state.borrow().navigation;
        let history = state.borrow().history_epoch;
        let editor = pane.local_profile.get_or_insert_with(|| Editor {
            owner: owner.clone(), state: state.clone(), navigation, history,
            active: Arc::new(AtomicBool::new(true)), reviewing: Rc::new(Cell::new(true)), form: None, pending: false,
        });
        if editor.pending { return; }
        let update = if saving {
            let Some(form) = editor.form.as_mut() else { return };
            if form.avatar.pending() { return; }
            let Some(record) = form.record.take() else { return };
            let value = |field: &Entity<InputState>| field.read(cx).value().trim().to_owned();
            Some((record, value(&form.name), value(&form.handle), value(&form.bio), form.avatar.selection()))
        } else {
            None
        };
        editor.pending = true;
        let active = editor.active.clone();
        let reviewing = editor.reviewing.clone();
        let profile = self.saved.profile.clone();
        let document = Document {
            web, state, signals: pane.signals.clone(), routes: pane.collection_routes(),
            active: reviewing, deadline: Instant::now() + Duration::from_secs(8),
            executor: cx.background_executor().clone(), navigation, url, scope: Scope::Meta, root_node: Cell::new(None),
        };
        cx.notify();
        cx.spawn_in(w, async move |view, cx| {
            let result = async {
                let (verified, provider) = document.profile_identity().await.ok()?;
                if verified != owner || document.state.borrow().history_epoch != history {
                    return None;
                }
                let allowed = active.clone();
                let deadline = document.deadline;
                let record = document.executor.spawn(async move {
                    let valid = || allowed.load(Ordering::Acquire) && Instant::now() < deadline;
                    if !valid() { return None; }
                    match update {
                        Some((record, name, handle, bio, avatar)) => record.save(&verified, name, handle, bio, avatar, valid).ok(),
                        None => SavedLocalProfile::read(profile, &verified).ok(),
                    }
                }).await?;
                if document.meta_owner().await.ok()? != owner || document.state.borrow().history_epoch != history {
                    return None;
                }
                Some((record, provider))
            }.await;
            let _ = view.update_in(cx, |this, w, cx| {
                let pane = &mut this.personal_browser;
                if pane.discard_stale_profile() {
                    cx.notify();
                    return;
                }
                if !pane.local_profile.as_ref().is_some_and(|editor| Arc::ptr_eq(&active, &editor.active)) {
                    return;
                }
                if this.section != Section::Personal || !pane.same_personal_profile(&this.saved.profile) {
                    pane.local_profile = None;
                    pane.message = "The active profile changed. Check the original profile for saved changes.".into();
                } else if let Some(editor) = &mut pane.local_profile {
                    editor.pending = false;
                    if let Some((record, provider)) = result {
                        if let (false, Some(form)) = (saving, editor.form.as_mut()) {
                            // Re-read the current record without replacing any draft fields or photo.
                            form.record = Some(record);
                            form.provider = provider;
                            form.saved = false;
                            pane.message = "Current saved profile re-read. Compare the saved text with your draft before saving again. The current saved photo is not shown.".into();
                        } else {
                            editor.form = Some(Form::new(record, provider, saving, w, cx));
                            pane.message.clear();
                        }
                    } else if let Some(form) = &mut editor.form {
                        form.record = None;
                        pane.message = "Save could not be confirmed. Your draft is still here; copy it or re-read the saved profile before retrying.".into();
                    } else {
                        pane.local_profile = None;
                        pane.message = "Couldn’t confirm the local profile. Check the account and reopen the editor.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn local_profile_controls(&mut self, busy: bool, cx: &mut Context<Self>) -> Option<Div> {
        let pane = &mut self.personal_browser;
        pane.discard_stale_profile();
        if pane.selected != Some(Kind::MetaHistory) || pane.tab(Kind::Account).is_some() {
            return None;
        }
        let mut row = div().flex().items_center().flex_wrap().gap_2();
        let Some(editor) = &pane.local_profile else {
            let verified = pane.profile_source().is_some();
            if pane.timeline.is_some() { return None; }
            return Some(row.child(Button::new("personal.profile.open")
                .label(if verified { "Edit local profile" } else { "Check account for local profile" })
                .on_activate(busy || !pane.meta.timeline_ready(), cx.listener(move |this, _, w, cx| {
                    if verified {
                        this.review_local_profile(false, w, cx);
                    } else {
                        this.check_local_profile_account(w, cx);
                    }
                }))));
        };
        let mut panel = div().flex().flex_col().gap_1();
        if let Some(form) = &editor.form {
            let title = form.record.as_ref().map(|record| record.name()).filter(|name| !name.is_empty()).unwrap_or(&form.provider);
            panel = panel.child(format!("{title} · Meta AI @{} · {}", form.provider,
                if form.saved { "Saved on this device" } else { "This device only" }))
                .child(form.avatar.controls(form.name.entity_id(), busy || editor.pending, cx));
            for (label, field) in [("Display name", &form.name), ("Handle", &form.handle), ("Bio", &form.bio)] {
                row = row.child(div().flex_1().min_w(px(145.)).child(label)
                    .child(Input::new(field).aria_label(label).disabled(busy || editor.pending)));
            }
            panel = panel.child("Leave a field blank to remove its override. Handles allow letters, numbers, dots, dashes and underscores.");
            let token = editor.active.clone();
            let submitted = form.name.entity_id();
            row = row.child(Button::new("personal.profile.save").label("Save")
                .on_activate(busy || editor.pending || form.record.is_none() || !pane.meta.timeline_ready() || form.avatar.pending(), cx.listener(move |this, _, w, cx| {
                    if this.personal_browser.local_profile.as_ref().is_some_and(|editor|
                        Arc::ptr_eq(&token, &editor.active) && editor.form.as_ref().is_some_and(|f| f.name.entity_id() == submitted))
                    {
                        this.review_local_profile(true, w, cx);
                    }
                })));
            if form.record.is_none() {
                let token = editor.active.clone();
                row = row.child(Button::new("personal.profile.rereview").label("Re-read saved profile")
                    .on_activate(busy || editor.pending, cx.listener(move |this, _, w, cx| {
                        if this.personal_browser.local_profile.as_ref().is_some_and(|editor|
                            Arc::ptr_eq(&token, &editor.active) && !editor.pending && editor.form.as_ref().is_some_and(|f| f.record.is_none())) {
                            this.review_local_profile(false, w, cx);
                        }
                    })));
                let token = editor.active.clone();
                row = row.child(Button::new("personal.profile.copy").label("Copy draft text")
                    .on_activate(editor.pending, cx.listener(move |this, _, _, cx| {
                        if let Some(form) = this.personal_browser.local_profile.as_ref().filter(|editor|
                            Arc::ptr_eq(&token, &editor.active)).and_then(|editor| editor.form.as_ref()) {
                            let text = format!("Display name: {}\nHandle: {}\nBio: {}", form.name.read(cx).value(), form.handle.read(cx).value(), form.bio.read(cx).value());
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            this.personal_browser.message = "Draft text copied. The selected photo remains in the editor.".into();
                            cx.notify();
                        }
                    })));
            } else if let Some(record) = &form.record {
                panel = panel.child(format!("Saved on device: name {} · handle {} · bio {}", record.name(), record.handle(), record.bio()));
            }
        } else {
            row = row.child("Checking your account and local profile…");
        }
        let token = editor.active.clone();
        row = row.child(Button::new("personal.profile.close").label(if editor.form.as_ref().is_some_and(|form| form.record.is_none()) { "Discard draft and close" } else { "Close" })
            .on_activate(editor.pending, cx.listener(move |this, _, _, cx| {
                let slot = &mut this.personal_browser.local_profile;
                if slot.as_ref().is_some_and(|editor| Arc::ptr_eq(&token, &editor.active)) {
                    *slot = None;
                    cx.notify();
                }
            })));
        Some(panel.child(row))
    }
}
