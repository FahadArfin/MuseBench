use super::*;
use musebench_platform::ordinary_profile::{ColdComposerError, SavedActivityInbox};

const PAGE: usize = 8;
fn activity_owner_current<T>(expected:&Arc<T>, generation:&str, current:&Arc<T>, current_generation:&str)->bool {
    Arc::ptr_eq(expected,current) && generation==current_generation
}
fn activity_token_current(active:Option<&Arc<()>>, expected:&Arc<()>) -> bool {
    active.is_some_and(|token|Arc::ptr_eq(token,expected))
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn activity_results_are_bound_to_profile_generation_and_operation() {
    let profile=Arc::new(()); let replacement=Arc::new(());
    assert!(activity_owner_current(&profile,"a",&profile,"a"));
    assert!(!activity_owner_current(&profile,"a",&replacement,"a"));
    assert!(!activity_owner_current(&profile,"a",&profile,"b"));
    let token=Arc::new(()); let newer=Arc::new(());
    assert!(activity_token_current(Some(&token),&token));
    assert!(!activity_token_current(Some(&newer),&token));
    assert!(!activity_token_current(None,&token));
}
fn activity_focus_fallback_allowed(owner: bool, gone: bool, visible: bool, route: bool,
    foreground: bool, unchanged: bool, composing: bool) -> bool {
    owner && gone && visible && route && foreground && unchanged && !composing
}

fn retired_project_stop_gone(replacement_bound:bool, no_live:bool, same_live:bool, stopping:bool) -> bool {
    !replacement_bound && (no_live || same_live && stopping)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn retired_project_stop_never_targets_a_replacement() {
    assert!(retired_project_stop_gone(false,true,false,false));
    assert!(retired_project_stop_gone(false,false,true,true));
    assert!(!retired_project_stop_gone(true,true,false,false));
    assert!(!retired_project_stop_gone(false,false,false,true));
    assert!(!retired_project_stop_gone(false,false,true,false));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn disappeared_activity_focus_respects_owner_focus_and_composition() {
    assert!(activity_focus_fallback_allowed(true,true,true,true,true,true,false));
    assert!(!activity_focus_fallback_allowed(false,true,true,true,true,true,false));
    assert!(!activity_focus_fallback_allowed(true,false,true,true,true,true,false));
    assert!(!activity_focus_fallback_allowed(true,true,false,true,true,true,false));
    assert!(!activity_focus_fallback_allowed(true,true,true,false,true,true,false));
    assert!(!activity_focus_fallback_allowed(true,true,true,true,false,true,false));
    assert!(!activity_focus_fallback_allowed(true,true,true,true,true,false,false));
    assert!(!activity_focus_fallback_allowed(true,true,true,true,true,true,true));
}

#[derive(Clone)]
struct ActivityRowFocus {
    key: String,
    focus: FocusHandle,
    open_focus: FocusHandle,
    mark_focus: FocusHandle,
    profile: std::sync::Weak<OrdinaryProfile>,
    generation: String,
    anchor: ScrollAnchor,
}
#[derive(Default)]
pub(super) struct Inbox {
    row_focus: std::cell::RefCell<Vec<ActivityRowFocus>>,
    project_focus: std::cell::RefCell<Option<(std::sync::Weak<std::sync::atomic::AtomicBool>, FocusHandle)>>,
    visible: bool,
    running: bool,
    unread_only: bool,
    start: usize,
    snapshot: Option<Arc<SavedActivityInbox>>,
    snapshot_owner: Option<(Arc<OrdinaryProfile>, String)>,
    write_token: Option<Arc<()>>,
    observed_owner: Option<(Arc<OrdinaryProfile>, String)>,
    serial: u64,
    next: Option<Instant>,
    reading: bool,
    notice: String,
    pending: Option<Open>,
    history: (u64, Option<Selection>),
    observing: bool,
    observed: VecDeque<String>,
    retry: Option<Instant>,
    request_notice: bool,
}

struct Open {
    snapshot: Arc<SavedActivityInbox>,
    index: usize,
    deadline: Instant,
    archived: Option<u64>,
    pending_history: Option<u64>,
}

impl Inbox {
    pub(super) fn opening(&self) -> bool { self.pending.is_some() }

    fn row_handles(&self, profile: &Arc<OrdinaryProfile>, generation:&str, keys: &[String], scroll: &ScrollHandle, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Vec<ActivityRowFocus> {
        let mut rows = self.row_focus.borrow_mut();
        let previous = std::mem::take(&mut *rows);
        *rows = keys.iter().map(|key| {
            previous.iter().find(|row| &row.key == key
                && row.generation==generation && row.profile.upgrade().is_some_and(|old| Arc::ptr_eq(&old, profile))).cloned().unwrap_or_else(|| ActivityRowFocus {
                key: key.clone(),
                focus: cx.focus_handle(),
                open_focus: cx.focus_handle(),
                mark_focus: cx.focus_handle(),
                profile: Arc::downgrade(profile), generation:generation.to_owned(),
                anchor: ScrollAnchor::for_handle(scroll.clone()),
            })
        }).collect();
        let next = rows.clone();
        // Retain the displaced row's exact focused control until the next
        // frame; never redirect another control or a replacement profile.
        let focused = w.focused(cx);
        let displaced = previous.iter().find(|old| {
            old.generation == generation && old.profile.upgrade().is_some_and(|p| Arc::ptr_eq(&p, profile))
                && !next.iter().any(|row| row.focus == old.focus)
                && focused.as_ref().is_some_and(|f| *f == old.focus || *f == old.open_focus || *f == old.mark_focus)
        }).cloned();
        drop(rows);
        if let (Some(old), Some(prior)) = (displaced, focused) {
            let expected_profile = profile.clone();
            let expected_generation = generation.to_owned();
            cx.defer_in(w, move |view, w, cx| {
                let inbox = &view.notices.inbox;
                let same_owner = activity_owner_current(&expected_profile, &expected_generation,
                    &view.saved.profile, &view.saved.generation);
                let gone = !inbox.row_focus.borrow().iter().any(|row| row.focus == old.focus);
                if activity_focus_fallback_allowed(same_owner, gone, inbox.visible && !inbox.opening(),
                    view.section == Section::Code && !view.chat_focus_active() && !view.closing && !view.opening,
                    w.is_visible() && w.is_window_active(), w.focused(cx).as_ref() == Some(&prior),
                    shortcuts::native_composition()) {
                    view.keyboard.tools.focus(w, cx);
                }
            });
        }
        next
    }

    fn retire_project_stop_focus(&self, profile:&Arc<OrdinaryProfile>, generation:&str,
        selected:Option<Selection>, w:&mut Window, cx:&mut Context<OrdinaryStartupView>) {
        let Some((owner,prior))=self.project_focus.borrow_mut().take() else {return;};
        if !prior.is_focused(w) {return;}
        let expected_profile=profile.clone(); let expected_generation=generation.to_owned();
        cx.defer_in(w,move|view,w,cx| {
            let inbox=&view.notices.inbox;
            let live=view.navigation.activity_project_stop();
            let same_live=live.as_ref().is_some_and(|current|owner.upgrade().is_some_and(|old|Arc::ptr_eq(&old,current)));
            let stopping=live.as_ref().is_some_and(|current|current.load(std::sync::atomic::Ordering::Acquire));
            let gone=retired_project_stop_gone(inbox.project_focus.borrow().is_some(),live.is_none(),same_live,stopping);
            let same_owner=activity_owner_current(&expected_profile,&expected_generation,&view.saved.profile,&view.saved.generation)
                && view.selected==selected;
            if activity_focus_fallback_allowed(same_owner,gone,inbox.visible && inbox.running && !inbox.opening(),
                view.section==Section::Code && !view.chat_focus_active() && !view.closing && !view.opening,
                w.is_visible() && w.is_window_active(),w.focused(cx).as_ref()==Some(&prior),shortcuts::native_composition()) {
                view.keyboard.tools.focus(w,cx);
            }
        });
    }

    fn row_current(&self, row: &ActivityRowFocus, running: bool, profile: &Arc<OrdinaryProfile>, generation:&str) -> bool {
        self.visible && self.running == running && !self.opening()
            && row.generation==generation && row.profile.upgrade().is_some_and(|owner| Arc::ptr_eq(&owner, profile))
            && self.row_focus.borrow().iter().any(|current| current.key == row.key && current.focus == row.focus)
    }

    fn recent_row_current(&self, row: &ActivityRowFocus, profile: &Arc<OrdinaryProfile>, generation:&str, snapshot: &Arc<SavedActivityInbox>, index: usize) -> bool {
        if !self.row_current(row, false, profile, generation) || !self.current(snapshot,profile,generation) { return false; }
        let visible = snapshot.rows().iter().enumerate().filter(|(_, event)| !self.unread_only || event.read_at.is_none());
        let count = visible.clone().count();
        let start = self.start.min(count.saturating_sub(1) / PAGE * PAGE);
        visible.skip(start).take(PAGE).any(|(i, _)| i == index)
    }

    fn project_stop_focus(&self, command: &Arc<std::sync::atomic::AtomicBool>, cx: &mut App) -> FocusHandle {
        let mut binding = self.project_focus.borrow_mut();
        if let Some((owner, focus)) = binding.as_ref() {
            if owner.upgrade().is_some_and(|old| Arc::ptr_eq(&old, command)) { return focus.clone(); }
        }
        let focus = cx.focus_handle();
        *binding = Some((Arc::downgrade(command), focus.clone()));
        focus
    }

    fn move_row_focus(&self, row: &ActivityRowFocus, key: &str, w: &mut Window, cx: &mut App) -> bool {
        let rows = self.row_focus.borrow();
        let Some(index) = rows.iter().position(|current| current.key == row.key && current.focus == row.focus) else { return false; };
        let next = match key {
            "up" => index.saturating_sub(1),
            "down" => (index + 1).min(rows.len() - 1),
            "home" => 0,
            "end" => rows.len() - 1,
            _ => return false,
        };
        if next != index {
            let target = rows[next].clone();
            drop(rows);
            target.focus.focus(w, cx);
            target.anchor.scroll_to(w, cx);
        }
        true
    }

    fn snapshot_owned(&self, snapshot:&Arc<SavedActivityInbox>, profile:&Arc<OrdinaryProfile>, generation:&str)->bool {
        self.snapshot.as_ref().is_some_and(|s|Arc::ptr_eq(s,snapshot))
            && self.snapshot_owner.as_ref().is_some_and(|(p,g)|activity_owner_current(p,g,profile,generation))
    }
    fn current(&self, snapshot: &Arc<SavedActivityInbox>, profile:&Arc<OrdinaryProfile>, generation:&str) -> bool {
        self.visible && !self.running && !self.opening() && self.snapshot_owned(snapshot,profile,generation)
    }
}

// Cycle only distinct, unread, non-archived conversations in this snapshot.
fn next_unread_index(rows: &[(bool, bool, bool)], current: Option<usize>) -> Option<usize> {
    if rows.is_empty() { return None; }
    let start=current.filter(|i| *i < rows.len()).map_or(0, |i| (i + 1) % rows.len());
    (0..rows.len()).map(|offset| (start + offset) % rows.len())
        .find(|&i| { let (unread, archived, is_current)=rows[i]; unread && !archived && !is_current })
}

impl Pane {
    pub(in crate::ordinary_startup_view) fn history_loaded(&mut self, selection: Option<&Selection>) {
        self.inbox.history.0 = self.inbox.history.0.wrapping_add(1);
        self.inbox.history.1 = selection.cloned();
    }
    pub(in crate::ordinary_startup_view) fn history_serial(&self) -> u64 {
        self.inbox.history.0
    }
    pub(in crate::ordinary_startup_view) fn refresh_activity(&mut self) {
        self.inbox.serial = self.inbox.serial.wrapping_add(1);
        self.inbox.next = None;
    }
}

// Use the existing run observation timer. The badge can refresh while the
// menu is closed. No background read can acknowledge an event.
pub(super) fn poll(this: &mut OrdinaryStartupView, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
    if this.workspace_read_pending() || this.opening || this.navigation.writing { return; }
    if let Some(open) = this.notices.inbox.pending.take() {
        if !this.notices.inbox.snapshot_owned(&open.snapshot,&this.saved.profile,&this.saved.generation) {
            this.notices.inbox.notice="The activity view changed. No event was marked read.".into(); cx.notify(); return;
        }
        let Some(row) = open.snapshot.rows().get(open.index) else { return; };
        let opened = this.section == Section::Code && Instant::now() < open.deadline
            && match open.archived {
                Some(serial) => this.opened_archived_activity(&row.project_id, &row.task_id, serial),
                None => this.activity_chat_open(&Selection {
                    project_id: row.project_id.clone(), task_id: Some(row.task_id.clone()),
                }, open.pending_history),
            };
        if !opened {
            this.notices.inbox.notice = "Could not confirm the open chat. Activity was left unchanged.".into();
            cx.notify();
            return;
        }
        this.notices.inbox.visible = false;
        if row.read_at.is_none() {
            let ids = vec![row.id.clone()];
            this.save_activity(open.snapshot, ids, true, true, w, cx);
        }
        cx.notify();
        return;
    }
    if this.section == Section::Code && this.notices.inbox.next.is_none_or(|at| Instant::now() >= at) {
        this.load_activity(w, cx);
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn activity_chat_open(
        &self, selection: &Selection, pending: Option<u64>,
    ) -> bool {
        self.section == Section::Code && !self.session_browser_open() && !self.gallery.open()
            && !self.closing && !self.opening && !self.workspace_read_pending() && !self.navigation.writing
            && self.selected.as_ref() == Some(selection) && self.saved.sidebar.active == self.selected
            && self.notices.inbox.history.1.as_ref() == Some(selection)
            && pending.is_none_or(|serial| self.notices.history_serial() != serial)
    }

    fn load_activity(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.notices.inbox.reading || self.closing || self.opening || self.workspace_read_pending() { return; }
        let inbox = &mut self.notices.inbox;
        inbox.reading = true;
        let serial = inbox.serial;
        inbox.next = Some(Instant::now() + Duration::from_secs(15));
        let profile = self.saved.profile.clone();
        let expected_profile=profile.clone(); let expected_generation=self.saved.generation.clone();
        cx.spawn_in(w, async move |this, cx| {
            let read = cx.background_executor().spawn(async move {
                SavedActivityInbox::read(profile, Instant::now() + Duration::from_secs(3))
            }).await;
            let _ = this.update(cx, |this, cx| {
                let inbox = &mut this.notices.inbox;
                inbox.reading = false;
                if serial != inbox.serial || this.closing || !activity_owner_current(&expected_profile,&expected_generation,&this.saved.profile,&this.saved.generation) { cx.notify(); return; }
                match read {
                    Ok(next) => {
                        let count = next.rows().iter().filter(|r| !inbox.unread_only || r.read_at.is_none()).count();
                        let last = count.saturating_sub(1) / PAGE * PAGE;
                        inbox.start = inbox.start.min(last);
                        inbox.snapshot = Some(Arc::new(next));
                        inbox.snapshot_owner=Some((expected_profile,expected_generation));
                    }
                    Err(_) => {
                        inbox.snapshot = None;
                        inbox.snapshot_owner = None;
                        inbox.notice = "Recent activity is unavailable. Refresh to try again.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    fn activity_changed(&mut self) {
        self.notices.refresh_activity();
        #[cfg(feature = "standalone")]
        self.tray.refresh_activity();
    }

    fn save_activity(
        &mut self, snapshot: Arc<SavedActivityInbox>, ids: Vec<String>, read: bool, opened: bool,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.closing || self.workspace_read_pending() || self.opening || self.navigation.writing
            || !self.notices.inbox.snapshot_owned(&snapshot,&self.saved.profile,&self.saved.generation)
            || (!opened && (self.chat_selection_busy() || !self.notices.inbox.current(&snapshot,&self.saved.profile,&self.saved.generation)))
        { return; }
        let owners = self.navigation_owners();
        let expected_profile=self.saved.profile.clone(); let expected_generation=self.saved.generation.clone();
        let token=Arc::new(()); self.notices.inbox.write_token=Some(token.clone());
        self.loading = true;
        self.notices.refresh_activity();
        self.notices.inbox.notice = "Updating activity…".into();
        cx.spawn_in(w, async move |this, cx| {
            let result = cx.background_executor().spawn(async move {
                let deadline = Instant::now() + Duration::from_secs(4);
                if opened {
                    snapshot.mark_opened(&ids[0], &owners, deadline)
                } else {
                    snapshot.set_read(&ids, read, &owners, deadline)
                }
            }).await;
            let _ = this.update_in(cx, |this, w, cx| {
                if !activity_token_current(this.notices.inbox.write_token.as_ref(),&token) {return;}
                this.notices.inbox.write_token=None;
                this.loading = false;
                if !activity_owner_current(&expected_profile,&expected_generation,&this.saved.profile,&this.saved.generation) {
                    cx.notify(); return;
                }
                this.activity_changed();
                this.notices.inbox.snapshot = None;
                this.notices.inbox.snapshot_owner = None;
                let notice = match result {
                    Ok(()) => "",
                    Err(ColdComposerError::Unknown) => "The activity update could not be confirmed. Check the refreshed inbox.",
                    Err(_) => "The activity changed or could not be updated. Check the refreshed inbox.",
                };
                this.notices.inbox.notice = notice.into();
                if opened && !notice.is_empty() { this.status = notice.into(); }
                this.load_activity(w, cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    // Shortcut is intentionally limited to the open Recent activity view:
    // it uses the same held snapshot and open/acknowledgement path as a row.
    pub(in crate::ordinary_startup_view) fn open_next_unread_activity(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let inbox=&self.notices.inbox;
        let Some(snapshot)=inbox.snapshot.as_ref().cloned() else { return false; };
        if inbox.running || !inbox.current(&snapshot,&self.saved.profile,&self.saved.generation)
            || self.section != Section::Code || self.closing || self.opening || self.workspace_read_pending()
            || self.navigation.writing || self.chat_selection_busy() { return false; }
        let rows: Vec<_> = snapshot.rows().iter().map(|row| {
            let current=self.selected.as_ref().is_some_and(|s|s.project_id==row.project_id
                && s.task_id.as_deref()==Some(row.task_id.as_str()));
            (row.read_at.is_none(),row.archived,current)
        }).collect();
        let current=rows.iter().position(|row|row.2);
        let Some(index)=next_unread_index(&rows,current) else { return false; };
        self.open_activity_event(snapshot,index,w,cx);
        true
    }

    fn open_activity_event(
        &mut self, snapshot: Arc<SavedActivityInbox>, index: usize, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.section != Section::Code || self.closing || self.navigation.writing
            || self.chat_selection_busy() || !self.notices.inbox.current(&snapshot,&self.saved.profile,&self.saved.generation)
        { return; }
        let Some(row) = snapshot.rows().get(index) else { return; };
        let mut pending_history = None;
        let mut archived = None;
        if row.archived {
            let Some(token) = self.read_archived_activity(
                row.project_id.clone(), row.task_id.clone(), row.title.clone(), row.updated_at.clone(), w, cx,
            ) else { return; };
            archived = Some(token);
        } else {
            let selection = Selection { project_id: row.project_id.clone(), task_id: Some(row.task_id.clone()) };
            if !self.activity_chat_open(&selection, None) {
                pending_history = Some(self.notices.history_serial());
                self.navigate_saved(navigation::Action::Task(row.project_id.clone(), row.task_id.clone()), w, cx);
                if !self.navigation.writing { return; }
            }
        }
        self.notices.inbox.pending = Some(Open {
            snapshot, index, archived, pending_history, deadline: Instant::now() + Duration::from_secs(15),
        });
        self.notices.inbox.notice = "Opening chat…".into();
        cx.notify();
    }

    pub(super) fn observe_activity_requests(
        &mut self, held: &[serde_json::Value], w: &mut Window, cx: &mut Context<Self>,
    ) {
        let same_owner=self.notices.inbox.observed_owner.as_ref().is_some_and(|(p,g)|
            Arc::ptr_eq(p,&self.saved.profile) && g==&self.saved.generation);
        if !same_owner {
            let inbox=&mut self.notices.inbox;
            if inbox.observing {return;}
            inbox.observed.clear(); inbox.retry=None; inbox.request_notice=false;
            inbox.observed_owner=Some((self.saved.profile.clone(),self.saved.generation.clone()));
        }
        let inbox = &self.notices.inbox;
        if inbox.observing || inbox.retry.is_some_and(|at| Instant::now() < at) { return; }
        for row in held {
            if !row["pendingKind"].is_string() { continue; }
            let (Some(project), Some(task), Some(run)) = (
                row["projectId"].as_str(), row["taskId"].as_str(), row["runId"].as_str(),
            ) else { continue; };
            let owner = Selection { project_id: project.into(), task_id: Some(task.into()) };
            let mut requests = self.activity_requests(&owner);
            let mut keys = Vec::new();
            requests.retain(|r| {
                let key = SavedActivityInbox::request_id(run, r);
                if self.notices.inbox.observed.contains(&key) { return false; }
                keys.push(key);
                true
            });
            if requests.is_empty() { continue; }
            self.notices.inbox.observing = true;
            let run = run.to_owned();
            let owners = self.navigation_owners();
            let profile = self.saved.profile.clone();
            let expected_profile=profile.clone(); let expected_generation=self.saved.generation.clone();
            cx.spawn_in(w, async move |this, cx| {
                let result = cx.background_executor().spawn(async move {
                    SavedActivityInbox::record_requests(
                        profile, &run, &requests, &owners, Instant::now() + Duration::from_secs(2),
                    )
                }).await;
                let _ = this.update(cx, |this, cx| {
                    let inbox = &mut this.notices.inbox;
                    inbox.observing = false;
                    if !activity_owner_current(&expected_profile,&expected_generation,&this.saved.profile,&this.saved.generation) {cx.notify();return;}
                    inbox.request_notice = result.is_err();
                    if result.is_ok() || result == Err(ColdComposerError::Unknown) {
                        // Never retry an uncertain commit. A fresh read reconciles the badge.
                        for key in keys {
                            if inbox.observed.len() == 300 { inbox.observed.pop_front(); }
                            inbox.observed.push_back(key);
                        }
                        this.activity_changed();
                    } else {
                        inbox.retry = Some(Instant::now() + Duration::from_secs(3));
                    }
                    cx.notify();
                });
            }).detach();
            break;
        }
    }
}

include!("ordinary_startup_activity_controls.rs");

#[cfg(test)]
mod unread_shortcut_tests {
    use super::next_unread_index;
    #[::core::prelude::v1::test]
    fn chooses_next_other_unread_and_skips_archived() {
        let rows=[(true,false,true),(true,true,false),(false,false,false),(true,false,false)];
        assert_eq!(next_unread_index(&rows,Some(0)),Some(3));
        assert_eq!(next_unread_index(&[(true,false,false),(true,false,true)],Some(1)),Some(0));
        assert_eq!(next_unread_index(&[(true,false,true)],Some(0)),None);
        assert_eq!(next_unread_index(&[],None),None);
    }
}
