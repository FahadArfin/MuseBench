use gpui_kit::component::{input::{Input, InputEvent, InputState}};
use musebench_platform::ordinary_profile::SpacesArchiveReview;

fn valid_import_display(value: &str) -> bool {
    let value = value.trim();
    !value.is_empty() && value.encode_utf16().count() <= 100 && !value.chars().any(char::is_control)
}

// A queued activation must not import under a name edited after its review.
fn reviewed_import_display(expected: &str, current: &str) -> bool {
    expected == current && valid_import_display(current)
}

fn filter_activation_current(expected: (usize, &str, &str), current: (usize, &str, &str)) -> bool {
    expected == current
}

fn adjacent_matching_room(rooms: &[usize], current: usize, next: bool) -> Option<usize> {
    if next { rooms.iter().copied().find(|room| *room > current) }
    else { rooms.iter().rev().copied().find(|room| *room < current) }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MatchStep { Record(usize), Page(usize) }

fn adjacent_match(pages:&[usize], page:usize, index:usize, count:usize, next:bool) -> Option<MatchStep> {
    if index>=count { return None; }
    if next && index+1<count { return Some(MatchStep::Record(index+1)); }
    if !next && index>0 { return Some(MatchStep::Record(index-1)); }
    let position=pages.iter().position(|value|*value==page)?;
    let target=if next { pages.get(position+1) } else { position.checked_sub(1).and_then(|i|pages.get(i)) }?;
    Some(MatchStep::Page(*target))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn matching_record_navigation_crosses_page_boundaries() {
    let pages=[1,4,7];
    assert_eq!(adjacent_match(&pages,4,0,2,true),Some(MatchStep::Record(1)));
    assert_eq!(adjacent_match(&pages,4,1,2,true),Some(MatchStep::Page(7)));
    assert_eq!(adjacent_match(&pages,4,0,2,false),Some(MatchStep::Page(1)));
    assert_eq!(adjacent_match(&pages,1,0,1,false),None);
    assert_eq!(adjacent_match(&pages,7,0,1,true),None);
    assert_eq!(adjacent_match(&pages,4,2,2,true),None);
    assert_eq!(adjacent_match(&pages,3,0,1,true),None);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn matching_room_navigation_works_from_matching_and_nonmatching_rooms() {
    let rooms = [1, 4, 8];
    assert_eq!(adjacent_matching_room(&rooms, 1, true), Some(4));
    assert_eq!(adjacent_matching_room(&rooms, 3, false), Some(1));
    assert_eq!(adjacent_matching_room(&rooms, 3, true), Some(4));
    assert_eq!(adjacent_matching_room(&rooms, 8, true), None);
    assert_eq!(adjacent_matching_room(&[], 0, false), None);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn filter_activation_rejects_new_room_filter_or_input() {
    let old = (1, "north", "new");
    assert!(filter_activation_current(old, old));
    assert!(!filter_activation_current(old, (2, "north", "new")));
    assert!(!filter_activation_current(old, (1, "south", "new")));
    assert!(!filter_activation_current(old, (1, "north", "newer")));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn import_confirmation_rejects_name_changed_after_render() {
    assert!(reviewed_import_display("  Owner  ", "  Owner  "));
    assert!(!reviewed_import_display("Owner", "Other"));
    assert!(!reviewed_import_display("Owner", " Owner "));
    assert!(!reviewed_import_display(" ", " "));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn import_owner_name_validation_counts_utf16_and_rejects_controls() {
    assert!(valid_import_display("  Local owner  "));
    assert!(!valid_import_display("   "));
    assert!(!valid_import_display("Owner\nName"));
    assert!(valid_import_display(&"🌙".repeat(50)));
    assert!(!valid_import_display(&"🌙".repeat(51)));
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct PreviewCursor {
    page: usize,
    revisions: usize,
    comments: usize,
}

fn matching_room_selection_current(expected_room: usize, expected_preview: PreviewCursor,
    current_room: usize, current_preview: PreviewCursor) -> bool {
    expected_room == current_room && expected_preview == current_preview
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn ordinary_room_activation_rejects_changed_search_or_preview() {
    let cursor=PreviewCursor {page:1,revisions:2,comments:3};
    let valid=|current:PreviewCursor,applied:&str,input:&str| {
        matching_room_selection_current(1,cursor,1,current)
            && filter_activation_current((1,"old","old"),(1,applied,input))
    };
    assert!(valid(cursor,"old","old"));
    assert!(!valid(PreviewCursor {page:2,..cursor},"old","old"));
    assert!(!valid(cursor,"new","new"));
    assert!(!valid(cursor,"old","unfinished"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn matching_room_activation_rejects_changed_page_or_history_cursor() {
    let initial = PreviewCursor { page: 1, revisions: 2, comments: 3 };
    assert!(matching_room_selection_current(4, initial, 4, initial));
    assert!(!matching_room_selection_current(4, initial, 5, initial));
    assert!(!matching_room_selection_current(4, initial, 4, PreviewCursor { page: 2, ..initial }));
    assert!(!matching_room_selection_current(4, initial, 4, PreviewCursor { revisions: 3, ..initial }));
    assert!(!matching_room_selection_current(4, initial, 4, PreviewCursor { comments: 4, ..initial }));
}

struct ImportReview {
    binding: (u64, Value),
    archive: SpacesArchiveReview,
    rooms: Vec<(String, String)>,
    room: usize,
    preview: PreviewCursor,
    room_cursors: Vec<PreviewCursor>,
    page_cursors: std::collections::BTreeMap<(usize,usize),PreviewCursor>,
    filter: Entity<InputState>,
    applied_filter: String,
    page_count: usize,
    matching_pages: Vec<usize>,
    matching_rooms: Vec<usize>,
    match_contexts: Vec<(String,String,Option<usize>,Option<usize>)>,
    match_cursor: usize,
    _filter_change: Subscription,
    display: Entity<InputState>,
    _display_change: Subscription,
    expires: Instant,
}

impl ImportReview {
    fn refresh_matching_rooms(&mut self) {
        self.matching_rooms.clear();
        if self.applied_filter.is_empty() { return; }
        for (index, (room, _)) in self.rooms.iter().enumerate() {
            if self.archive.room_content_search(room, &self.applied_filter)
                .is_some_and(|(_, pages)| !pages.is_empty()) {
                self.matching_rooms.push(index);
            }
        }
    }

    fn refresh_page_matches(&mut self) {
        self.matching_pages.clear();
        self.page_count = 0;
        self.match_contexts.clear();
        self.match_cursor = 0;
        let Some((room, _)) = self.rooms.get(self.room) else { return; };
        let Some((count,matching)) = self.archive.room_content_search(room,&self.applied_filter) else { return; };
        self.page_count = count;
        self.matching_pages = matching;
        if !self.matching_pages.contains(&self.preview.page) {
            if let Some(&page) = self.matching_pages.first() {
                self.select_page(page);
                return;
            }
        }
        self.refresh_match_contexts();
    }

    fn refresh_match_contexts(&mut self) {
        self.match_cursor = 0;
        self.match_contexts.clear();
        if self.applied_filter.is_empty() || !self.matching_pages.contains(&self.preview.page) { return; }
        let Some((room,_)) = self.rooms.get(self.room) else{return;};
        self.match_contexts = self.archive.room_page_match_contexts(room,self.preview.page,&self.applied_filter)
            .unwrap_or_default();
    }

    fn select_page(&mut self, page: usize) {
        self.page_cursors.insert((self.room,self.preview.page),self.preview);
        self.preview = self.page_cursors.get(&(self.room,page)).copied()
            .unwrap_or(PreviewCursor { page, ..Default::default() });
        self.refresh_match_contexts();
    }

    fn select_room(&mut self, room: usize) {
        self.room_cursors[self.room] = self.preview;
        self.room = room;
        self.preview = self.room_cursors[room];
        self.refresh_page_matches();
    }
}

impl LocalSpaces {
    fn apply_archive(
        &self, review: SpacesArchiveReview, source_room: &str, display: &str,
        expected_serial: u64, current: impl Fn() -> bool, deadline: Instant,
    ) -> Result<Value, SpacesRequestError> {
        if !current() || self.pending.swap(true, Ordering::AcqRel) {
            return Err(SpacesRequestError::Rejected);
        }
        let _pending = Pending(&self.pending);
        // Archive import runs on a background executor. Cancellation and the
        // deadline also cover waiting for the owner, before any mutation.
        let mut owner = loop {
            if !current() || Instant::now() >= deadline { return Err(SpacesRequestError::Stale); }
            match self.owner.try_lock() {
                Ok(owner) => break owner,
                Err(std::sync::TryLockError::Poisoned(_)) => return Err(SpacesRequestError::Stale),
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(5).min(deadline.saturating_duration_since(Instant::now())));
                }
            }
        };
        if !current() { return Err(SpacesRequestError::Stale); }
        let owner = owner.as_mut().ok_or(SpacesRequestError::Stale)?;
        let before = owner.sharing_port();
        let result = owner.apply_content_archive(
            review, source_room, display, expected_serial, current, deadline,
        );
        let after = owner.sharing_port();
        if before != after {
            if let Ok(mut slot) = self.hosting.lock() {
                *slot = Some(after.map_or(SpacesHosting::Unavailable, SpacesHosting::Listening));
            }
        }
        result
    }
}

impl OrdinaryStartupView {
    fn import_context(&self, cx: &App) -> Option<(LocalSpaces, (u64, Value))> {
        if self.section != Section::Spaces || self.closing || self.opening || self.has_full_view() {
            return None;
        }
        let spaces = self.spaces.as_ref().filter(|s| !s.released)?;
        if !Arc::ptr_eq(&spaces.actor.profile, &self.saved.profile) { return None; }
        Some((spaces.actor.clone(), spaces.ui.import_archive_binding(cx)?))
    }

    fn import_current(
        &self, actor: &LocalSpaces, binding: &(u64, Value), token: &Operation, cx: &App,
    ) -> bool {
        token.load(Ordering::Acquire) && self.spaces.as_ref().and_then(|s| s.archive.as_ref())
            .is_some_and(|s| Arc::ptr_eq(s.operation(), token))
            && self.import_context(cx).is_some_and(|(now, selected)| {
                Arc::ptr_eq(&now.profile, &actor.profile) && Arc::ptr_eq(&now.owner, &actor.owner)
                    && &selected == binding
            })
    }

    fn spaces_import_button(&self, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.import_context(cx).is_none() { return panel; }
        panel.child(Button::new("ordinary.spaces.archive.import")
            .label("Review detached Spaces content for import…")
            .on_activate(self.busy(), cx.listener(|v, _, w, cx| v.pick_spaces_import(w, cx))))
    }

    fn pick_spaces_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !w.is_visible() || !w.is_window_active() || self.busy()
            || self.spaces.as_ref().is_some_and(|s| s.archive.is_some()) { return; }
        let Some((actor, binding)) = self.import_context(cx) else { return; };
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.ui.composing(w, cx) { return; }
        let Ok(RawWindowHandle::Win32(hwnd)) = w.window_handle().map(|h| h.as_raw()) else { return; };
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let Ok(mut runtime) = PlatformRuntime::new(hwnd.hwnd.get() as usize, serial,
            format!("spaces-content-import-{serial}")) else { return; };
        let token = Arc::new(AtomicBool::new(true));
        spaces.archive = Some(State { operation: token.clone(), phase: Phase::ImportPicking });
        let request = PlatformRequest::PickOpen {
            purpose: FilePurpose::SpacesContentImport,
            filters: vec![FileFilter { name: "Detached Spaces content (JSON)".into(),
                extensions: vec!["json".into()] }],
        };
        let Ok(modal) = NativeModalUi::begin(&mut runtime, request, 1, w, cx, None) else {
            runtime.revoke();
            spaces.archive = None;
            self.status = "The Windows open dialog could not be opened.".into();
            cx.notify();
            return;
        };
        cx.spawn_in(w, async move |this, cx| {
            let current = |this: &WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let valid = this.update_in(cx, |v,w,cx| {
                    w.is_visible() && v.import_current(&actor, &binding, &token, cx)
                }).unwrap_or(false);
                if !valid { token.store(false, Ordering::Release); }
                valid
            };
            let (accepted, reply) = loop {
                let valid = current(&this, cx);
                if !valid { let _ = runtime.set_document_epoch(2); }
                match modal.request.reply.poll() {
                    Ok(None) => cx.background_executor().timer(Duration::from_millis(40)).await,
                    result => break (valid, result),
                }
            };
            let accepted = accepted && current(&this, cx);
            let restored = this.update_in(cx, |v,w,cx| {
                let valid = accepted && w.is_visible() && v.import_current(&actor,&binding,&token,cx);
                modal.finish(&mut runtime, if valid { 1 } else { 2 }, w,cx)
            }).is_ok_and(|r| r.is_ok_and(|m| m.current));
            let result = async {
                if !accepted || !restored || !current(&this,cx) { return Err("Detached content import cancelled."); }
                let Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant)))) = reply else {
                    return Err("Detached content import cancelled.");
                };
                let pending = runtime.consume_spaces_content_import(grant.clone())
                    .map_err(|_| "The chosen JSON file could not be opened.")?;
                let mut cancelled = false;
                let file = loop {
                    if !cancelled && !current(&this,cx) {
                        cancelled = true;
                        let _ = runtime.set_document_epoch(2);
                    }
                    match pending.poll() {
                        Ok(None) => cx.background_executor().timer(Duration::from_millis(30)).await,
                        Ok(Some(Ok(file))) if !cancelled => break file,
                        _ => return Err("The reviewed JSON file could not be opened."),
                    }
                };
                if !grant.is_current() || !current(&this,cx) {
                    return Err("Detached content import cancelled.");
                }
                let review = cx.background_executor().spawn(async move {
                    SpacesArchiveReview::open(file, Instant::now()+Duration::from_secs(30))
                }).await.map_err(|_| "The JSON is unsupported, changed, or exceeds the detached archive limits.")?;
                if !grant.is_current() || !current(&this,cx) { return Err("Detached content import cancelled."); }
                Ok(review)
            }.await;
            runtime.revoke();
            while matches!(runtime.poll_closed(), Ok(false)) {
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            let _ = this.update_in(cx, |v,w,cx| {
                let valid = w.is_visible() && v.import_current(&actor,&binding,&token,cx);
                let Some(spaces) = v.spaces.as_mut().filter(|s| s.archive.as_ref().is_some_and(|a|
                    matches!(a.phase,Phase::ImportPicking) && Arc::ptr_eq(a.operation(),&token))) else { return; };
                match result {
                    Ok(archive) if valid => {
                        let rooms = archive.rooms();
                        if rooms.is_empty() {
                            spaces.archive = None;
                            v.status = "The detached archive contains no rooms to import.".into();
                        } else {
                            let display = cx.new(|cx| InputState::new(w,cx).placeholder("Your local owner display name"));
                            let display_change = cx.subscribe_in(&display,w,|_,_,event,_,cx| {
                                if matches!(event, InputEvent::Change) { cx.notify(); }
                            });
                            let filter = cx.new(|cx| InputState::new(w,cx)
                                .placeholder("Page text, title, author or comment")
                                .validate(|value, _| value.encode_utf16().count() <= 200));
                            let filter_token = token.clone();
                            let filter_change = cx.subscribe_in(&filter,w,move|v,field,event,w,cx|{
                                if matches!(event,InputEvent::PressEnter{secondary:false,shift:false}) {
                                    v.apply_spaces_page_filter(&filter_token,field,false,None,w,cx);
                                } else if matches!(event,InputEvent::Change) {
                                    cx.notify();
                                }
                            });
                            let room_cursors = vec![PreviewCursor::default(); rooms.len()];
                            if let Some(state)=&mut spaces.archive {
                                let mut review = ImportReview {
                                    binding, archive, rooms, room: 0, preview: PreviewCursor::default(),
                                    room_cursors, page_cursors: Default::default(), filter, applied_filter: String::new(),
                                    page_count: 0, matching_pages: Vec::new(), matching_rooms: Vec::new(), match_contexts: Vec::new(), match_cursor: 0,
                                    _filter_change: filter_change, display, _display_change: display_change,
                                    expires: Instant::now()+Duration::from_secs(300),
                                };
                                review.refresh_page_matches();
                                state.phase = Phase::ImportReview(review);
                            }
                        }
                    }
                    Err(message) => { spaces.archive=None; v.status=message.into(); }
                    _ => { spaces.archive=None; v.status="The local Spaces selection changed. Review the file again.".into(); }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn confirm_spaces_import(
        &mut self, token: Operation, room: String, reviewed_display: String,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.busy() || !w.is_visible() || !w.is_window_active() || !token.load(Ordering::Acquire) { return; }
        let Some((actor,binding)) = self.import_context(cx) else { return; };
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.ui.composing(w,cx) { return; }
        let Some(state) = spaces.archive.as_mut().filter(|a|Arc::ptr_eq(a.operation(),&token)) else { return; };
        let Phase::ImportReview(review) = &state.phase else { return; };
        if review.binding != binding || Instant::now()>=review.expires
            || !review.rooms.get(review.room).is_some_and(|(id,_)| id == &room) { return; }
        if review.display.update(cx, |input,cx| input.marked_text_range(w,cx).is_some())
            || review.filter.update(cx, |input,cx| input.marked_text_range(w,cx).is_some()) { return; }
        let current_display = review.display.read(cx).value();
        if !reviewed_import_display(&reviewed_display, current_display.as_ref()) {
            self.status="The local owner name changed. Review the current name before confirming.".into();
            cx.notify();
            return;
        }
        let display = current_display.trim().to_string();
        let Phase::ImportReview(review) = std::mem::replace(&mut state.phase,Phase::ImportApplying) else { return; };
        let expires=review.expires;
        let source=actor.clone();
        let worker_token=token.clone();
        let deadline=expires.min(Instant::now()+Duration::from_secs(30));
        let expected_serial=binding.0;
        let archive=review.archive;
        let job=cx.background_executor().spawn(async move {
            source.apply_archive(archive,&room,&display,expected_serial,
                || worker_token.load(Ordering::Acquire) && Instant::now()<expires,deadline)
        });
        cx.spawn_in(w, async move |this,cx| {
            let mut job=std::pin::pin!(job);
            let result=loop {
                let valid=this.update_in(cx,|v,w,cx|w.is_visible()
                    && v.import_current(&actor,&binding,&token,cx)).unwrap_or(false);
                if !valid || Instant::now()>=expires {token.store(false,Ordering::Release);}
                use std::{future::Future,task::Poll};
                let mut timer=std::pin::pin!(cx.background_executor().timer(Duration::from_millis(30)));
                if let Some(result)=std::future::poll_fn(|context|{
                    if let Poll::Ready(result)=job.as_mut().poll(context){return Poll::Ready(Some(result));}
                    if timer.as_mut().poll(context).is_ready(){return Poll::Ready(None);}
                    Poll::Pending
                }).await {break result;}
            };
            let _=this.update_in(cx,|v,w,cx|{
                let current=w.is_visible() && v.import_current(&actor,&binding,&token,cx);
                let Some(spaces)=v.spaces.as_mut().filter(|s|s.archive.as_ref().is_some_and(|state|
                    matches!(state.phase,Phase::ImportApplying)&&Arc::ptr_eq(state.operation(),&token))) else{return;};
                spaces.archive=None;
                match result {
                    Ok(state) => {
                        // The transaction already returned the freshly verified
                        // room. A second list request could fail after commit
                        // while leaving the prior room's controls mounted.
                        if current && spaces.ui.accept_detached_import(&binding,state,w,cx) {
                            v.status="Imported the reviewed room with new local ownership. The imported room is selected.".into();
                        } else {
                            spaces.ui.fence_detached_import_view(w,cx);
                            v.status="The room was imported, but the updated view could not be verified. Reopen MuseBench and inspect saved Spaces before importing again.".into();
                        }
                    }
                    Err(SpacesRequestError::UnknownOutcome) => {
                        // The native owner is fenced; a list request on this
                        // instance cannot resolve an unknown create outcome.
                        spaces.ui.fence_detached_import_view(w,cx);
                        v.status="The import outcome could not be confirmed. Reopen MuseBench and review saved Spaces before importing again.".into();
                    }
                    Err(_) => {
                        if current { spaces.ui.load(&spaces.actor); }
                        v.status="The reviewed file or local destination changed, or the room exceeds import limits. Review again.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn apply_spaces_page_filter(
        &mut self, token: &Operation, field: &Entity<InputState>, clear: bool,
        expected: Option<(usize, String, String)>, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.busy() || !token.load(Ordering::Acquire) { return; }
        let Some((_, binding)) = self.import_context(cx) else { return; };
        let Some(state) = self.spaces.as_mut().and_then(|s| s.archive.as_mut())
            .filter(|s| Arc::ptr_eq(s.operation(), token)) else { return; };
        let Phase::ImportReview(review) = &mut state.phase else { return; };
        if review.binding != binding || Instant::now() >= review.expires
            || &review.filter != field
            || field.update(cx, |input,cx| input.marked_text_range(w,cx).is_some()) { return; }
        let input = field.read(cx).value();
        if expected.as_ref().is_some_and(|(room, applied, text)|
            !filter_activation_current((*room, applied.as_str(), text.as_str()),
                (review.room, review.applied_filter.as_str(), input.as_ref()))) { return; }
        let query = if clear {
            field.update(cx, |input,cx| input.set_value("",w,cx));
            String::new()
        } else {
            field.read(cx).value().trim().to_string()
        };
        if query.encode_utf16().count() > 200 || query.chars().any(char::is_control) { return; }
        review.applied_filter = query;
        review.refresh_matching_rooms();
        review.refresh_page_matches();
        cx.notify();
    }

    fn spaces_import_preview(
        &self, mut panel: Stateful<Div>, review: &ImportReview, token: &Operation,
        current: bool, cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some((room, _)) = review.rooms.get(review.room) else { return panel; };
        let cursor = review.preview;
        let filter = review.filter.clone();
        let apply_token = token.clone();
        let clear_token = token.clone();
        let apply_field = filter.clone();
        let clear_field = filter.clone();
        let expected = (review.room, review.applied_filter.clone(), filter.read(cx).value().to_string());
        let apply_expected = expected.clone();
        let clear_expected = expected;
        panel = panel.child(div().id("ordinary.spaces.archive.import.preview.heading").role(Role::Heading)
            .child("Source content preview"))
            .child(Input::new(&filter).aria_label("Filter source pages").disabled(self.busy() || !current))
            .child(div().flex().flex_wrap().gap_2()
                .child(Button::new("ordinary.spaces.archive.import.filter.apply").label("Filter pages")
                    .on_activate(self.busy() || !current,cx.listener(move|v,_,w,cx|
                        v.apply_spaces_page_filter(&apply_token,&apply_field,false,Some(apply_expected.clone()),w,cx))))
                .child(Button::new("ordinary.spaces.archive.import.filter.clear").label("Clear filter")
                    .on_activate(self.busy() || !current,cx.listener(move|v,_,w,cx|
                        v.apply_spaces_page_filter(&clear_token,&clear_field,true,Some(clear_expected.clone()),w,cx)))))
            .child("Search saved page text, titles, historical authors, artifact titles and summaries, retained revisions and comments in this room. This filter affects the preview only.")
            .child("Press Enter in the filter to apply. Matching record controls continue across matching pages in this room. Use Tab and Shift+Tab to move between controls; revisiting a room or page restores its preview position.")
            .child(div().id("ordinary.spaces.archive.import.filter.count").role(Role::Status)
                .child(format!("{} matching pages out of {}",review.matching_pages.len(),review.page_count)));
        if !review.applied_filter.is_empty() {
            panel = panel.child(format!("Applied filter: {}",review.applied_filter));
        }
        if filter.read(cx).value().trim() != review.applied_filter {
            panel = panel.child("Filter has changed. Apply it to update the results.");
        }
        let Some(preview) = review.archive.room_content_preview(
            room, cursor.page, cursor.revisions, cursor.comments,
        ) else { return panel.child("The review preview is unavailable."); };
        panel = panel.child(format!("Original room created {}", preview.created_at));
        if !preview.description.text.is_empty() {
            panel = panel.child(div().w_full().min_w_0().child(preview.description.text));
        }
        if preview.description.truncated {
            panel = panel.child("Room description preview shortened.");
        }
        let Some(page) = preview.page else { return panel.child("This room has no saved pages."); };
        let Some(match_index) = review.matching_pages.iter().position(|index| *index == cursor.page)
            else { return panel.child("No source pages match this filter."); };
        let mut navigation = div().flex().flex_wrap().gap_2();
        let page_back = match_index.checked_sub(1).and_then(|index|review.matching_pages.get(index))
            .map(|page| PreviewCursor { page:*page, ..Default::default() });
        let page_next = review.matching_pages.get(match_index+1)
            .map(|page| PreviewCursor { page:*page, ..Default::default() });
        let first = (match_index > 0).then(|| PreviewCursor { page:review.matching_pages[0], ..Default::default() });
        let last = (match_index + 1 < review.matching_pages.len())
            .then(|| PreviewCursor { page:review.matching_pages[review.matching_pages.len()-1], ..Default::default() });
        for (id, label, target) in [
            ("ordinary.spaces.archive.import.page.first", "First matching page", first),
            ("ordinary.spaces.archive.import.page.previous", "Previous matching page", page_back),
            ("ordinary.spaces.archive.import.page.next", "Next matching page", page_next),
            ("ordinary.spaces.archive.import.page.last", "Last matching page", last),
        ] {
            navigation = navigation.child(self.spaces_preview_button(id,label,target,review,token,current,cx));
        }
        panel = panel.child(format!("Page {} of {} · Match {} of {} · {}", cursor.page + 1, preview.page_count,
            match_index + 1,review.matching_pages.len(),page.content_kind))
            .child(navigation)
            .child(div().w_full().min_w_0().child(page.title))
            .child(format!("Saved revision {} · Historical author: {} · {}", page.revision, page.author, page.updated_at));
        if !review.applied_filter.is_empty() {
            panel = panel.child(self.spaces_match_context(review,token,current,cx));
        }
        let artifact = page.artifact_title.is_some();
        if let Some(title) = page.artifact_title {
            panel = panel.child(format!("Artifact: {title}"));
        }
        panel = panel.child(if artifact { "Saved artifact summary" } else { "Saved note preview" });
        if page.excerpt.text.is_empty() {
            panel = panel.child(if artifact { "No saved artifact summary." } else { "Empty saved note." });
        } else {
            panel = panel.child(div().w_full().min_w_0().child(page.excerpt.text));
        }
        if page.excerpt.truncated {
            panel = panel.child("Preview shortened. The complete saved content is included in the import.");
        }
        panel = panel.child(div().id("ordinary.spaces.archive.import.preview.revisions").role(Role::Heading)
                .child(format!("Retained revisions ({})", page.revision_count)));
        for revision in page.revisions {
            panel = panel.child(div().p_1().border_1().border_color(cx.theme().border)
                .child(format!("Revision {} · Historical author: {} · {}", revision.revision, revision.author, revision.at))
                .child(div().w_full().min_w_0().child(revision.title)));
        }
        panel = panel.child(div().flex().flex_wrap().gap_2()
            .child(self.spaces_preview_button("ordinary.spaces.archive.import.revisions.previous","Previous revisions",
                page.revision_previous.map(|revisions| PreviewCursor { revisions, ..cursor }),review,token,current,cx))
            .child(self.spaces_preview_button("ordinary.spaces.archive.import.revisions.next","Next revisions",
                page.revision_next.map(|revisions| PreviewCursor { revisions, ..cursor }),review,token,current,cx)))
            .child(div().id("ordinary.spaces.archive.import.preview.comments").role(Role::Heading)
                .child(format!("Comments ({})", page.comment_count)));
        if page.comments.is_empty() {
            panel = panel.child("No comments on this page.");
        }
        for comment in page.comments {
            let mut card = div().flex().flex_col().gap_1().p_1().border_1().border_color(cx.theme().border)
                .child(format!("Historical author: {} · {} · {}", comment.author, comment.created_at,
                    if comment.resolved { "Resolved" } else { "Open" }))
                .child(div().w_full().min_w_0().child(comment.excerpt.text));
            if comment.excerpt.truncated { card = card.child("Comment preview shortened."); }
            panel = panel.child(card);
        }
        if page.comment_count > 0 {
            panel = panel.child(div().flex().flex_wrap().gap_2()
                .child(self.spaces_preview_button("ordinary.spaces.archive.import.comments.previous","Previous comments",
                    page.comment_previous.map(|comments| PreviewCursor { comments, ..cursor }),review,token,current,cx))
                .child(self.spaces_preview_button("ordinary.spaces.archive.import.comments.next","Next comments",
                    page.comment_next.map(|comments| PreviewCursor { comments, ..cursor }),review,token,current,cx)));
        }
        panel
    }

    fn spaces_match_context(&self, review:&ImportReview, token:&Operation, current:bool,
        cx:&mut Context<Self>,
    ) -> Div {
        let Some((label,excerpt,revisions,comments)) = review.match_contexts.get(review.match_cursor)
            else { return div().child("The matching context is unavailable."); };
        let index = review.match_cursor;
        let total = review.match_contexts.len();
        let mut panel = div().flex().flex_col().gap_1().border_1().border_color(cx.theme().border).p_2()
            .child(div().id("ordinary.spaces.archive.import.context.heading").role(Role::Heading).child(format!("Matching context {} of {} on this page",index+1,total)))
            .child(label.clone())
            .child(div().w_full().min_w_0().child(excerpt.clone()));
        let mut navigation = div().flex().flex_wrap().gap_2();
        for (id,label,next) in [
            ("ordinary.spaces.archive.import.context.previous","Previous matching record",false),
            ("ordinary.spaces.archive.import.context.next","Next matching record",true),
        ] {
            let target=adjacent_match(&review.matching_pages,review.preview.page,index,total,next);
            let token=token.clone();
            let room=review.room;
            let cursor=review.preview;
            let filter=review.applied_filter.clone();
            navigation=navigation.child(Button::new(id).label(label)
                .on_activate(self.busy() || !current || target.is_none(),cx.listener(move|v,_,_,cx|{
                    let Some(target)=target else{return;};
                    if v.busy() || !token.load(Ordering::Acquire){return;}
                    let Some((_,binding))=v.import_context(cx) else{return;};
                    let Some(state)=v.spaces.as_mut().and_then(|s|s.archive.as_mut())
                        .filter(|state|Arc::ptr_eq(state.operation(),&token)) else{return;};
                    let Phase::ImportReview(review)=&mut state.phase else{return;};
                    if review.binding!=binding || Instant::now()>=review.expires || review.room!=room
                        || review.preview!=cursor || review.applied_filter!=filter || review.match_cursor!=index
                        || adjacent_match(&review.matching_pages,cursor.page,index,review.match_contexts.len(),next)!=Some(target) {return;}
                    match target {
                        MatchStep::Record(index)=>review.match_cursor=index,
                        MatchStep::Page(page)=>{
                            let Some((room_id,_))=review.rooms.get(room) else{return;};
                            let Some(contexts)=review.archive.room_page_match_contexts(room_id,page,&filter) else{return;};
                            if contexts.is_empty(){return;}
                            review.select_page(page);
                            if !next {review.match_cursor=review.match_contexts.len().saturating_sub(1);}
                        }
                    }
                    cx.notify();
                })));
        }
        let jump = revisions.map(|revisions|PreviewCursor {revisions,..review.preview})
            .or_else(||comments.map(|comments|PreviewCursor {comments,..review.preview}));
        if let Some(target)=jump {
            navigation=navigation.child(self.spaces_preview_button("ordinary.spaces.archive.import.context.jump",
                "Show matching history entry",Some(target),review,token,current,cx));
        }
        panel=panel.child(navigation);
        panel
    }

    fn spaces_preview_button(
        &self, id: &'static str, label: &'static str, target: Option<PreviewCursor>,
        review: &ImportReview, token: &Operation, current: bool, cx: &mut Context<Self>,
    ) -> Button {
        let token = token.clone();
        let room = review.room;
        let cursor = review.preview;
        let filter = review.applied_filter.clone();
        let match_cursor = review.match_cursor;
        Button::new(id).label(label).on_activate(self.busy() || !current || target.is_none(),
            cx.listener(move |v, _, _, cx| {
                let Some(target) = target else { return; };
                if !token.load(Ordering::Acquire) || v.busy() { return; }
                let Some((_, binding)) = v.import_context(cx) else { return; };
                let Some(state) = v.spaces.as_mut().and_then(|s| s.archive.as_mut())
                    .filter(|s| Arc::ptr_eq(s.operation(), &token)) else { return; };
                let Phase::ImportReview(review) = &mut state.phase else { return; };
                if review.binding != binding || Instant::now() >= review.expires
                    || review.room != room || review.preview != cursor || review.applied_filter != filter
                    || review.match_cursor != match_cursor
                    || !review.matching_pages.contains(&target.page) { return; }
                let Some((id, _)) = review.rooms.get(room) else { return; };
                let target = if target.page != cursor.page {
                    review.page_cursors.get(&(room,target.page)).copied().unwrap_or(target)
                } else { target };
                if review.archive.room_content_preview(id,target.page,target.revisions,target.comments).is_some() {
                    if target.page != cursor.page {
                        review.select_page(target.page);
                    } else {
                        review.preview = target;
                    }
                    cx.notify();
                }
            }))
    }

    fn spaces_import_controls(&self, panel: Stateful<Div>, state: &State, cx: &mut Context<Self>) -> Stateful<Div> {
        let panel=panel.child(div().id("ordinary.spaces.archive.import.heading").role(Role::Heading)
            .child("Import detached local Spaces content"));
        let Phase::ImportReview(review)=&state.phase else {
            return panel.child(div().id("ordinary.spaces.archive.import.status").role(Role::Status).child(
                if matches!(state.phase,Phase::ImportPicking) {"Checking the selected JSON archive…"}
                else {"Importing the reviewed room…"}));
        };
        let Some((room,name))=review.rooms.get(review.room) else{return panel;};
        let token=state.operation().clone();
        let current=self.import_context(cx).is_some_and(|(_,binding)|binding==review.binding)
            && Instant::now()<review.expires;
        let mut panel=panel.child(review.archive.summary().to_owned())
            .child(format!("{} bytes · SHA-256 {}",review.archive.bytes(),review.archive.digest()))
            .child("Choose one source room to copy into this local Spaces library. The import creates new content and local ownership. Historical author display names are retained. Original member identities, sharing authority, connections and credentials are excluded.")
            .child(format!("Room {} of {} · {name}",review.room+1,review.rooms.len()))
            .child(format!("Source room ID {room}"))
            .child(review.archive.room_summary(room).unwrap_or_default());
        if !current {
            panel = panel.child(div().id("ordinary.spaces.archive.import.stale").role(Role::Status)
                .child("This review expired or the destination changed. Discard it, then select the archive again to review the current destination."));
        }
        for (label,id,target,disabled) in [
            ("First room","ordinary.spaces.archive.import.first",0,review.room==0),
            ("Previous room","ordinary.spaces.archive.import.previous",review.room.saturating_sub(1),review.room==0),
            ("Next room","ordinary.spaces.archive.import.next",review.room+1,review.room+1>=review.rooms.len()),
            ("Last room","ordinary.spaces.archive.import.last",review.rooms.len()-1,review.room+1>=review.rooms.len()),
        ] {
            let selection_token=token.clone();
            let selected_room=review.room;
            let selected_preview=review.preview;
            let selected_filter=review.applied_filter.clone();
            let selected_input=review.filter.read(cx).value().to_string();
            panel=panel.child(Button::new(id).label(label).on_activate(self.busy()||disabled||!current,
                cx.listener(move|v,_,w,cx|{
                    if v.busy() || !selection_token.load(Ordering::Acquire) { return; }
                    let Some((_,binding)) = v.import_context(cx) else { return; };
                    if let Some(state)=v.spaces.as_mut().and_then(|s|s.archive.as_mut())
                        .filter(|s|Arc::ptr_eq(s.operation(),&selection_token)) {
                        if let Phase::ImportReview(review)=&mut state.phase {
                            if review.binding==binding && Instant::now()<review.expires
                                && matching_room_selection_current(selected_room,selected_preview,review.room,review.preview)
                                && filter_activation_current((selected_room,selected_filter.as_str(),selected_input.as_str()),
                                    (review.room,review.applied_filter.as_str(),review.filter.read(cx).value().as_ref()))
                                && !review.filter.update(cx,|field,cx|field.marked_text_range(w,cx).is_some())
                                && target<review.rooms.len() {
                                review.select_room(target);
                                cx.notify();
                            }
                        }
                    }
                })));
        }
        if !review.applied_filter.is_empty() {
            panel = panel.child(div().id("ordinary.spaces.archive.import.matching-rooms").role(Role::Status)
                .child(format!("{} rooms contain matching saved pages. Selecting a room changes the room offered for import; confirmation imports it in full.", review.matching_rooms.len())));
            for (id, label, next) in [
                ("ordinary.spaces.archive.import.match-room.previous", "Previous room with matches", false),
                ("ordinary.spaces.archive.import.match-room.next", "Next room with matches", true),
            ] {
                let target = adjacent_matching_room(&review.matching_rooms, review.room, next);
                let selection_token = token.clone();
                let selected_room = review.room;
                let selected_preview = review.preview;
                let filter = review.applied_filter.clone();
                let input = review.filter.read(cx).value().to_string();
                panel = panel.child(Button::new(id).label(label).on_activate(self.busy() || !current || target.is_none(),
                    cx.listener(move |v,_,w,cx| {
                        let Some(target) = target else { return; };
                        if v.busy() || !selection_token.load(Ordering::Acquire) { return; }
                        let Some((_, binding)) = v.import_context(cx) else { return; };
                        let Some(state) = v.spaces.as_mut().and_then(|s|s.archive.as_mut())
                            .filter(|s|Arc::ptr_eq(s.operation(),&selection_token)) else { return; };
                        let Phase::ImportReview(review) = &mut state.phase else { return; };
                        if review.binding != binding || Instant::now() >= review.expires
                            || !matching_room_selection_current(selected_room, selected_preview, review.room, review.preview)
                            || review.applied_filter != filter
                            || review.filter.read(cx).value().as_ref() != input.as_str()
                            || review.filter.update(cx, |field,cx| field.marked_text_range(w,cx).is_some())
                            || adjacent_matching_room(&review.matching_rooms,review.room,next) != Some(target) { return; }
                        review.select_room(target);
                        cx.notify();
                    })));
            }
        }
        panel = self.spaces_import_preview(panel, review, &token, current, cx);
        let room=room.clone();
        let confirm_token=token.clone();
        let display = review.display.read(cx).value();
        let display_valid = valid_import_display(display.as_ref());
        let reviewed_display = display.to_string();
        panel.child(Input::new(&review.display).aria_label("Your local owner display name").disabled(self.busy()||!current))
            .child(if display_valid { "Local owner name is ready." } else { "Enter a nonempty local owner name, up to 100 UTF-16 units, without control characters." })
            .child("Confirmation imports the complete selected room, including pages outside the preview filter. It creates new room and page identities; existing rooms with the same name remain separate. The new room uses the import time as its creation time; the original room creation time is shown in this review but is not retained. Saved page, revision and comment timestamps are retained. If the file or destination changes, review again. If the outcome is uncertain, inspect saved Spaces before retrying.")
            .child(Button::new("ordinary.spaces.archive.import.confirm").label("Import reviewed room")
                .on_activate(self.busy()||!current||!display_valid,cx.listener(move|v,_,w,cx|
                    v.confirm_spaces_import(confirm_token.clone(),room.clone(),reviewed_display.clone(),w,cx))))
            .child(Button::new("ordinary.spaces.archive.import.discard").label("Discard import review")
                .on_activate(self.busy(),cx.listener(move|v,_,_,cx|{
                    if let Some(spaces)=v.spaces.as_mut(){
                        if spaces.archive.as_ref().is_some_and(|s|matches!(s.phase,Phase::ImportReview(_))
                            && Arc::ptr_eq(s.operation(),&token)){spaces.archive=None;}
                    }
                    cx.notify();
                })))
    }
}
