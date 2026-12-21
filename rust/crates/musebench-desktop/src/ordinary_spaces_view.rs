use super::*;
use crate::ordinary_code_actor::SpacesTicket;
use serde_json::{json, Value};
#[path = "ordinary_spaces_discussion.rs"]
mod discussion;
#[path="ordinary_spaces_drafts.rs"]
mod drafts;
#[path = "ordinary_spaces_pages.rs"]
mod pages;
#[path="ordinary_spaces_markdown.rs"]
mod markdown_page;
#[path = "ordinary_spaces_comparison.rs"]
mod comparison;
use comparison::{Comparison, GuestHistory, SpacesComparison};
use pages::SpacesPages;
#[path = "ordinary_spaces_note_editor.rs"]
mod note_editor;
use note_editor::{Discard, DiscardReview, SpacesNoteEditor};
use discussion::{valid_discussion, SpacesDiscussion};
#[path = "ordinary_spaces_collaboration_view.rs"]
mod collaboration;
use collaboration::{ShareUi,SpacesCollaboration};
use musebench_platform::ordinary_profile::spaces_guest_origin;

const HTTPS_SPACES_PEER: &str = "HTTPS \u{b7} certificate checked on connection";

fn fenced_review_valid(unknown: bool, stale: bool, verified: bool,
    reviewed: Option<[u8; 32]>, current: Option<[u8; 32]>) -> bool {
    unknown && stale && verified && reviewed.is_some() && reviewed == current
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn fenced_review_requires_verified_unchanged_drafts() {
    let basis = Some([1; 32]);
    assert!(fenced_review_valid(true, true, true, basis, basis));
    assert!(!fenced_review_valid(true, true, false, basis, basis));
    assert!(!fenced_review_valid(true, true, true, basis, Some([2; 32])));
    assert!(!fenced_review_valid(false, true, true, basis, basis));
    assert!(!fenced_review_valid(true, false, true, basis, basis));
    assert!(!fenced_review_valid(true, true, true, None, None));
}

fn draft_copy_allowed(blocked: bool, busy: bool, visible: bool, active: bool,
    composing: bool, recovery: bool, same_basis: bool) -> bool {
    !blocked && !busy && visible && active && !composing && recovery && same_basis
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn conflict_copy_requires_current_owner_and_unblocked_foreground() {
    assert!(draft_copy_allowed(false,false,true,true,false,true,true));
    assert!(!draft_copy_allowed(true,false,true,true,false,true,true));
    assert!(!draft_copy_allowed(false,true,true,true,false,true,true));
    assert!(!draft_copy_allowed(false,false,false,true,false,true,true));
    assert!(!draft_copy_allowed(false,false,true,false,false,true,true));
    assert!(!draft_copy_allowed(false,false,true,true,true,true,true));
    assert!(!draft_copy_allowed(false,false,true,true,false,false,true));
    assert!(!draft_copy_allowed(false,false,true,true,false,true,false));
}

fn canonical_spaces_origin(value: &str) -> bool {
    spaces_guest_origin(value).as_deref() == Some(value)
}

// Saved host labels are presentation only. Never display a URL containing
// credentials, paths, queries, fragments or a different canonical spelling.
fn space_host_label(space: &Value) -> Option<&str> {
    if space["guest"] == true {
        space["origin"].as_str().filter(|origin| canonical_spaces_origin(origin))
    } else {
        Some("This computer")
    }
}

fn spaces_review_peer(origin: &str, peer: &str) -> bool {
    if origin.starts_with("https://") {
        peer == HTTPS_SPACES_PEER
    } else {
        !peer.is_empty() && peer.len() <= 560 && !peer.chars().any(char::is_control)
    }
}

fn local_time(value: &Value) -> String {
    value.as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&chrono::Local).format("%b %d, %Y · %H:%M").to_string())
        .unwrap_or_else(|| "Time unavailable".to_owned())
}

fn rights(role: &str) -> &'static str {
    match role {
        "owner" => "You can manage members and invitations, publish, restore, edit and comment.",
        "editor" => "You can publish, edit and restore pages, comment and resolve feedback.",
        "commenter" => "You can leave comments and resolve or reopen your own feedback.",
        _ => "You can read all pages, comments and revision history.",
    }
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Purpose {
    List,
    ParkedList,
    ParkedSelect,
    Create,
    Select,
    Refresh,
    CheckEdits,
    ReadLatest,
    Reload,
    Sync,
    CheckAccess,
    ReviewFencedDrafts,
    CopyFencedDrafts,
    Open,
    Save,
    Compare,
    ReadRevision { revision: u64, head: u64 },
    CompareGuest { revision: u64, head: u64, artifact: bool },
    Restore,
    Comments,
    JumpComment(u64),
    PostComment(discussion::SubmittedComment),
    ResolveComment,
    People,
    ChangePeople,
    Artifact,
    ReviewJoin,
    Join,
    ReviewGuest,
    ReviewRecovery,
    ResolveRecovery,
    ForgetRecovery,
    WorkList,
    WorkReview,
    PublishWork,
    CopyToWork,
}
struct ParkedNavigation {
    origin: Value,
    target: Option<String>,
    serial: u64,
}
impl ParkedNavigation {
    fn identity(state: &Value) -> Option<Value> {
        Some(json!([
            state["activeId"].as_str()?,
            state["snapshot"]["space"]["id"].as_str()?,
            state["snapshot"]["space"]["createdAt"].as_str()?,
            state["snapshot"]["self"]["id"].as_str()?,
            state["snapshot"]["self"]["joinedAt"].as_str()?,
            state["snapshot"]["self"]["role"].as_str()?,
            guest_id(state).is_some(),
            state["page"]["id"],
            state["page"]["revision"],
            state["serial"].as_u64()?,
        ]))
    }
    fn capture(state: &Value, params: &Value, purpose: Purpose) -> Option<Self> {
        let serial = state["serial"].as_u64()?;
        let target = match purpose {
            Purpose::ParkedList if params["operation"] == "list" && guest_id(state).is_some() => None,
            Purpose::ParkedSelect if params["operation"] == "select" && params["serial"] == serial => {
                let id = params["id"].as_str()?;
                if state["activeId"] == id || guest_id(state).is_some()
                    || !Self::local_membership(state, id) {
                    return None;
                }
                Some(id.to_owned())
            }
            _ => return None,
        };
        Some(Self { origin: Self::identity(state)?, target, serial })
    }
    fn local_membership(state: &Value, id: &str) -> bool {
        state["spaces"].as_array().is_some_and(|rows| {
            let mut matches = rows.iter().filter(|row| row["id"] == id);
            matches.next().is_some_and(|row| row["guest"].is_null() || row["guest"] == false) && matches.next().is_none()
        })
    }
    fn qualifies(&self, before: Option<&Value>, after: &Value) -> bool {
        if before.and_then(Self::identity).as_ref() != Some(&self.origin)
            || after["conflict"] != false || !after["page"].is_null()
            || guest_id(after).is_some() {
            return false;
        }
        if let Some(target) = &self.target {
            after["activeId"] == *target && Self::local_membership(after, target)
                && self.serial.checked_add(1) == after["serial"].as_u64()
                && Self::identity(after).is_some()
        } else {
            // Returning from a guest closes its live session and reads a cold
            // local membership list; that operation starts at serial zero.
            after["serial"] == 0 && after["snapshot"].is_null()
                && (after["activeId"].is_null() || after["activeId"].as_str()
                    .is_some_and(|id| Self::local_membership(after, id)))
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SpacesLandingForm {
    #[default]
    Browse,
    Create,
    Join,
}

pub(crate) struct SpacesUi {
    pub(crate) landing_form: SpacesLandingForm,
    pub(super) share: ShareUi,
    pub page_search: Entity<InputState>,
    pub people_search: Entity<InputState>,
    pub work_search: Entity<InputState>,
    scheduled_work_search: Option<String>,
    work_search_epoch: u64,
    pub name: Entity<InputState>,
    pub description: Entity<TextareaState>,
    pub display: Entity<InputState>,
    pub title: Entity<InputState>,
    pub body: Entity<TextareaState>,
    pub comment: Entity<TextareaState>,
    ticket: Option<(Purpose, SpacesTicket)>,
    parked_navigation: Option<ParkedNavigation>,
    fenced_draft_basis: Option<[u8; 32]>,
    fenced_draft_review: Option<[u8; 32]>,
    fenced_copy_ready: Option<[u8; 32]>,
    fenced_draft_until: Option<std::time::Instant>,
    fenced_draft_epoch: u64,
    fenced_draft_activation: Option<gpui_kit::Subscription>,
    state: Option<Value>,
    note_drafts:drafts::NoteDrafts,
    comment_drafts: drafts::CommentDrafts,
    read_pages: drafts::ReadPages,
    page_filter: pages::PageFilter,
    discard_review: Option<DiscardReview>,
    draft_review: Option<note_editor::DraftReview>,
    saved_revision:Option<u64>,
    saved_title: String,
    saved_body: String,
    restore_candidate: Option<(String,u64,u64,u64)>,
    comparison: Option<Comparison>,
    guest_history: GuestHistory,
    last_synced: Option<chrono::DateTime<chrono::Local>>,
    show_history: bool,
    preview_markdown:bool,
    new_note:bool,
    history_offset: usize,
    show_comments: bool,
    jump_input: Entity<InputState>,
    jump_target: Option<String>,
    pub discussion_search: Entity<InputState>,
    discussion_query: String,
    discussion_match: Option<String>,
    show_resolved: bool,
    membership_stale: bool,
    forget_receipt: Option<String>,
    deferred_receipt: Option<String>,
    recovered_membership: Option<String>,
    reconnect: Option<Reconnect>,
    pub(crate) unknown: bool,
    message: String,
}
impl SpacesUi {
    /// Standalone detached archive actions require an already reviewed local
    /// owner room. The actual archive owner checks every eligible room again.
    pub(crate) fn owned_archive_binding(&self, cx: &App) -> Option<Value> {
        if self.busy() || self.unknown || self.membership_stale || self.dirty(cx)
            || self.new_note || self.share.reviewing() || self.secret_visible(cx) || self.restore_candidate.is_some()
            || self.comparison.is_some() || self.draft_review.is_some() || self.discard_review.is_some()
        {
            return None;
        }
        let state = self.state.as_ref()?;
        if state["conflict"] != false || state.get("pendingJoin").is_some()
            || guest_id(state).is_some() || state["snapshot"]["self"]["role"] != "owner"
            || !ParkedNavigation::local_membership(state, state["activeId"].as_str()?) {
            return None;
        }
        ParkedNavigation::identity(state)
    }
    /// Bind a detached import to the current local owner or verified empty library.
    pub(crate) fn import_archive_binding(&self, cx: &App) -> Option<(u64, Value)> {
        let state = self.state.as_ref()?;
        let serial = state["serial"].as_u64()?;
        if let Some(identity) = self.owned_archive_binding(cx) {
            return Some((serial, identity));
        }
        if self.busy() || self.unknown || self.membership_stale || self.dirty(cx)
            || self.new_note || self.share.reviewing() || self.secret_visible(cx) || self.restore_candidate.is_some()
            || self.comparison.is_some() || self.draft_review.is_some() || self.discard_review.is_some()
            || state["conflict"] != false || state.get("pendingJoin").is_some()
            || !state["activeId"].is_null() || !state["snapshot"].is_null() || !state["page"].is_null()
            || !state["spaces"].as_array()?.is_empty() {
            return None;
        }
        Some((serial, json!(["empty", serial])))
    }
    /// A detached import returns a newly verified active room. Admit it through
    /// the ordinary create response path without spending a second request.
    pub(crate) fn accept_detached_import(
        &mut self, binding: &(u64, Value), state: Value, window: &mut Window, cx: &mut App,
    ) -> bool {
        if self.import_archive_binding(cx).as_ref() != Some(binding)
            || !valid_state(&state) || state["conflict"] != false
            || state.get("pendingJoin").is_some() || !state["page"].is_null()
            || state["serial"].as_u64() != binding.0.checked_add(1)
            || state["snapshot"]["self"]["role"] != "owner"
            || !state["snapshot"]["space"]["id"].is_string()
        {
            return false;
        }
        let Some(id) = state["activeId"].as_str().map(str::to_owned) else { return false; };
        if !ParkedNavigation::local_membership(&state, &id)
            || self.state.as_ref().is_some_and(|old| old["spaces"].as_array()
                .is_some_and(|rows| rows.iter().any(|row| row["id"] == id))) {
            return false;
        }
        let serial = state["serial"].clone();
        let (sender, receiver) = std::sync::mpsc::sync_channel(1);
        if sender.try_send(Ok(state)).is_err() { return false; }
        self.ticket = Some((Purpose::Create, SpacesTicket::Bridge(receiver)));
        self.poll(window, cx);
        self.state.as_ref().is_some_and(|fresh| fresh["activeId"] == id
            && fresh["serial"] == serial && fresh["snapshot"]["self"]["role"] == "owner")
    }

    /// Unknown or stale import delivery cannot be replayed against an old
    /// membership. Preserve the window's private parked drafts for review.
    pub(crate) fn fence_detached_import_view(&mut self, window: &mut Window, cx: &mut App) {
        self.hide_unverified_space_preserving_drafts(window, cx);
        self.unknown = true;
        self.message = "Reopen MuseBench and review saved Spaces before importing again.".into();
    }

    pub(crate) fn search_room(&self)->Option<&str> { self.state.as_ref()?.get("activeId")?.as_str() }
    pub(crate) fn can_revisit_room(&self, id: &str) -> bool {
        if self.unknown { return false; }
        let Some(state) = &self.state else { return false; };
        let Some(rooms) = state["spaces"].as_array() else { return false; };
        // A guest connection must go through its normal invitation and identity review.
        !rooms.iter().any(|r| r["id"] == state["activeId"] && r["guest"] == true)
            && rooms.iter().any(|r| r["id"] == id && r["guest"] != true)
    }
    pub(crate) fn work_search_epoch(&self) -> u64 { self.work_search_epoch }
    pub(crate) fn schedule_work_search(&mut self,epoch:u64,room:Option<&str>,query:String,cx:&App) {
        if self.work_search_epoch==epoch && self.search_room()==room
            && self.work_search.read(cx).value().as_ref()==query { self.scheduled_work_search=Some(query); }
    }
    pub(crate) fn search_private_work(&mut self,actor:&dyn SpacesRequests,cx:&App) {
        if self.busy() {return;}
        let Some(query)=self.scheduled_work_search.take() else {return;};
        if self.unknown || !self.share.showing_work_catalog() || self.work_search.read(cx).value().as_ref()!=query || query.encode_utf16().count()>500 {return;}
        let Some(serial)=self.state.as_ref().and_then(|s|s["serial"].as_u64()) else {return;};
        self.start(actor,json!({"operation":"listWork","serial":serial,"query":query,"cursor":null}),Purpose::WorkList);
    }
    pub(crate) fn hide_invitation(&mut self){self.share.hide_invitation(); self.clear_fenced_draft_review();}
    pub(crate) fn secret_visible(&self,cx:&App)->bool{self.share.secret_visible(cx)}
    pub(crate) fn invitation_input(&self)->&Entity<InputState>{&self.share.input}
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            landing_form: SpacesLandingForm::Browse,
            share: ShareUi::new(window,cx),
            work_search: cx.new(|cx| InputState::new(window,cx).placeholder("Search your saved work")),
            scheduled_work_search: None,
            work_search_epoch: 0,
            page_search: cx.new(|cx| InputState::new(window,cx).placeholder("Search pages")),
            people_search: cx.new(|cx| InputState::new(window,cx).placeholder("Search names, roles or invitation status")),
            description: cx.new(|cx| TextareaState::new(window,cx).auto_grow(2,4).placeholder("Optional description")),
            name: cx.new(|cx| InputState::new(window, cx).placeholder("Space name")),
            display: cx.new(|cx| InputState::new(window, cx).placeholder("Your display name")),
            title: cx.new(|cx| InputState::new(window, cx).placeholder("Page title")),
            comment: cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8).placeholder("Write a comment")),
            body: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(5, 12)
                    .placeholder("Page text")
            }),
            ticket: None,
            parked_navigation: None,
            fenced_draft_basis: None,
            fenced_draft_review: None,
            fenced_copy_ready: None,
            fenced_draft_until: None,
            fenced_draft_epoch: 0,
            fenced_draft_activation: None,
            state: None,
            note_drafts:Default::default(),
            comment_drafts:Default::default(),
            read_pages: Default::default(),
            page_filter: Default::default(),
            discard_review: None,
            draft_review: None,
            saved_revision:None,
            saved_title: String::new(),
            saved_body: String::new(),
            restore_candidate: None,
            comparison: None,
            guest_history: GuestHistory::default(),
            last_synced: None,
            show_history: false,
            preview_markdown:false,
            new_note:false,
            history_offset: 0,
            show_comments: false,
            jump_input: cx.new(|cx| InputState::new(window,cx)
                .validate(|s, _| s.len() <= 3 && s.bytes().all(|b| b.is_ascii_digit()))
                .placeholder("Number")),
            jump_target: None,
            discussion_search: cx.new(|cx| InputState::new(window,cx)
                .placeholder("Search loaded comment text")
                .validate(|value,_| value.encode_utf16().count() <= 200)),
            discussion_query: String::new(),
            discussion_match: None,
            show_resolved: false,
            membership_stale: false,
            forget_receipt: None,
            deferred_receipt: None,
            recovered_membership: None,
            reconnect: None,
            unknown: false,
            message: String::new(),
        }
    }
    pub(crate) fn sync_open_room(&mut self,actor:&dyn SpacesRequests,window:&mut Window,cx:&mut App) {
        if self.busy() || self.unknown || self.membership_stale { return; }
        let preserve = self.new_note || self.dirty(cx) || self.share.reviewing()
            || self.restore_candidate.is_some()
            || self.comparison.as_ref().is_some_and(|comparison| !comparison.guest)
            || self.composing(window,cx);
        let Some(state)=self.state.as_ref() else { return; };
        if !state["snapshot"].is_object() || state.get("pendingJoin").is_some() { return; }
        if preserve || state["conflict"] == true || state["page"]["type"]=="note" && !self.preview_markdown {
            if let Some(id) = guest_id(state) {
                if let Some(ticket) = actor.check_guest_access(id.to_owned(), state["serial"].as_u64().unwrap_or(0)) {
                    self.ticket = Some((Purpose::CheckAccess, ticket));
                }
            }
            return;
        }
        if let Some(serial)=state["serial"].as_u64(){
            self.start(actor,json!({"operation":"refresh","serial":serial}),Purpose::Sync);
        }
    }
    pub(crate) fn load(&mut self, actor:&dyn SpacesRequests) { self.start(actor,json!({"operation":"list"}),Purpose::List); }
    pub fn busy(&self) -> bool {
        self.ticket.is_some()
    }
    fn clear_room_filters(&mut self, window: &mut Window, cx: &mut App) {
        self.page_filter = Default::default();
        self.page_search.update(cx, |input,cx| input.set_value("",window,cx));
        self.people_search.update(cx, |input,cx| input.set_value("",window,cx));
        self.work_search.update(cx, |input,cx| input.set_value("",window,cx));
        self.scheduled_work_search = None;
        self.work_search_epoch = self.work_search_epoch.wrapping_add(1);
        self.share.reset_directory_page();
    }

    pub(crate) fn directory_query_changed(&mut self) {
        self.share.reset_directory_page();
    }
    pub fn dirty(&self, cx: &App) -> bool {
        self.note_dirty(cx) || self.other_edits(cx)
    }
    // Only navigation inside the same live Spaces window may retain private
    // drafts. Invitation/create forms and unverified or conflicted access
    // still require their existing review before moving away.
    fn can_park_room_drafts(&self, cx: &App) -> bool {
        !self.busy() && !self.unknown && !self.membership_stale && !self.space_form_dirty(cx)
            && self.state.as_ref().is_some_and(|state| state["snapshot"].is_object()
                && state["conflict"] == false)
    }
    // Reviewing a saved revision or a discussion must neither submit nor
    // replace the editor's private draft. Only allow same-page operations.
    fn can_review_page(&self, id: &str, serial: u64, w: &mut Window, cx: &mut App) -> bool {
        !self.busy() && !self.unknown && !self.membership_stale && !self.new_note
            && !self.space_form_dirty(cx) && !self.composing(w, cx)
            && self.state.as_ref().is_some_and(|s| s["page"]["id"] == id
                && s["serial"] == serial && s["conflict"] == false)
    }
    fn other_edits(&self,cx:&App)->bool{
        self.space_form_dirty(cx) || !self.comment.read(cx).value().is_empty()
    }
    fn space_form_dirty(&self,cx:&App)->bool{
        !self.share.input.read(cx).value().is_empty() || self.share.join.is_some()
            || !self.name.read(cx).value().is_empty()
            || !self.description.read(cx).value().is_empty()
            || !self.display.read(cx).value().is_empty()
    }
    pub fn composing(&self, window: &mut Window, cx: &mut App) -> bool {
        self.discussion_search.update(cx, |v, cx| v.marked_text_range(window,cx).is_some()) ||
        self.jump_input.update(cx, |v, cx| v.marked_text_range(window,cx).is_some()) ||
        self.share.input.update(cx, |v, cx| v.marked_text_range(window,cx).is_some()) || self.comment.update(cx, |v, cx| v.marked_text_range(window, cx).is_some()) ||
        self.description.update(cx, |v,cx| v.marked_text_range(window,cx).is_some()) || self.name
            .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self
                .display
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self
                .title
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
            || self
                .body
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
    }
    fn start(&mut self, actor: &dyn SpacesRequests, params: Value, purpose: Purpose) {
        if self.busy() || self.unknown {
            return;
        }
        if self.membership_stale && !matches!(purpose,
            Purpose::List | Purpose::ReviewRecovery | Purpose::ResolveRecovery | Purpose::ForgetRecovery)
        {
            self.message = "Reload saved memberships before continuing.".into();
            return;
        }
        let parking = matches!(purpose, Purpose::ParkedList | Purpose::ParkedSelect);
        let parked_navigation = if parking {
            let Some(binding) = self.state.as_ref().and_then(|state| ParkedNavigation::capture(state, &params, purpose)) else {
                self.message = "The space selection changed. Reopen its current membership before navigating.".into();
                return;
            };
            Some(binding)
        } else { None };
        let creates_invite=params["operation"]=="invite";
        match actor.spaces_request(params) {
            Ok(t) => {
                if creates_invite{self.share.clear_invitation();}
                self.parked_navigation = parked_navigation;
                self.ticket = Some((purpose, t));
            },
            Err(_) => self.message = "Local Spaces is unavailable.".into(),
        }
    }
    pub fn poll(&mut self, window: &mut Window, cx: &mut App) -> bool {
        let Some((purpose, ticket)) = self.ticket.take() else {
            return false;
        };
        let Some((result, connectivity)) = ticket.poll() else {
            self.ticket = Some((purpose, ticket));
            return false;
        };
        let parked_binding = self.parked_navigation.take();
        if matches!(purpose, Purpose::ReviewFencedDrafts | Purpose::CopyFencedDrafts) {
            let basis = self.fenced_draft_basis.take();
            let valid = fenced_review_valid(self.unknown, self.membership_stale,
                matches!(result, Ok(Value::Bool(true))), basis, self.parked_draft_review())
                && self.fenced_draft_until.is_some_and(|until| std::time::Instant::now() < until)
                && window.is_visible() && window.is_window_active()
                && self.has_fenced_drafts();
            if purpose == Purpose::CopyFencedDrafts {
                self.fenced_copy_ready = if valid && self.fenced_draft_review == basis { basis } else { None };
                if self.fenced_copy_ready.is_some() {
                    self.message = "Original access verified again. Choose Copy verified drafts to place them on the clipboard.".into();
                } else {
                    self.fenced_draft_review = None;
                    self.message = "Draft copy was not verified. Verify access again.".into();
                }
            } else {
                self.fenced_draft_review = if valid { basis } else { None };
                self.message = if valid {
                    "Original access verified for private draft review. The uncertain operation remains blocked."
                } else { "Could not verify the original access. Parked drafts remain hidden in this window." }.into();
            }
            return true;
        }
        if purpose == Purpose::CheckAccess {
            match result {
                Ok(Value::Bool(true)) => {}
                Ok(Value::Bool(false)) => {
                    if self.share.close_directory() {
                        self.message = "Memberships or invitations changed. Open the member list again to review current access.".into();
                    }
                }
                _ if connectivity.is_some() => self.hide_unverified_space_preserving_drafts(window, cx),
                _ => self.hide_unverified_space(window, cx),
            }
            if let Some(message) = connectivity {
                self.message = format!("{message} Reload memberships, then review the saved host again. Unsent edits are retained.");
            }
            return true;
        }
        let parked_navigation = matches!(purpose, Purpose::ParkedList | Purpose::ParkedSelect);
        let purpose = match purpose {
            Purpose::ParkedList => Purpose::List,
            Purpose::ParkedSelect => Purpose::Select,
            purpose => purpose,
        };
        let opening_guest = if purpose == Purpose::Select {
            self.share.join.as_ref().and_then(|j| j["id"].as_str()).map(str::to_owned)
        } else { None };
        self.restore_candidate = None;
        self.discard_review = None;
        self.draft_review = None;
        let (purpose, jump) = match purpose {
            Purpose::JumpComment(number) => (Purpose::Comments, Some(number)),
            purpose => (purpose, None),
        };
        let previous_comparison = self.comparison.take();
        self.forget_receipt = None;
        // Validate the fresh page before admitting either guest history source.
        let requested_prior = matches!(purpose, Purpose::ReadRevision { .. });
        let (purpose, guest_selection) = match purpose {
            Purpose::ReadRevision { revision, head } => (Purpose::Refresh, Some((revision, head))),
            Purpose::CompareGuest { revision, head, artifact } => (
                if artifact { Purpose::Artifact } else { Purpose::Refresh },
                Some((revision, head)),
            ),
            purpose => (purpose, None),
        };
        let mut viewed_artifact = None;
        let mut fetched_prior = None;
        let mut result=match result {
            Ok(mut reply) if requested_prior => {
                self.share.reset();
                let view = reply["view"].take();
                if !comparison::can_read_revision(&view)
                    || (!reply["prior"].is_null() && view["page"]["type"] == "artifact"
                        && !reply["artifact"].is_object())
                {
                    Err(HostError::Stale)
                } else {
                    viewed_artifact = Some(reply["artifact"].take());
                    fetched_prior = Some(reply["prior"].take());
                    Ok(view)
                }
            }
            Ok(reply) if purpose == Purpose::Compare => {
                self.share.reset();
                Comparison::receive(reply, self.state.as_ref()).map(|(state, comparison)| {
                    self.comparison = Some(comparison);
                    state
                })
            }
            Ok(reply) if matches!(purpose,Purpose::People|Purpose::ChangePeople|Purpose::Artifact|Purpose::ReviewJoin|Purpose::ReviewGuest|Purpose::WorkList|Purpose::WorkReview|Purpose::PublishWork|Purpose::CopyToWork)=>{
                if matches!(purpose, Purpose::Artifact | Purpose::PublishWork | Purpose::CopyToWork)
                    && reply["view"]["spaces"].as_array().is_some_and(|rows|
                        rows.iter().any(|r| r["guest"] == true && r["id"] == reply["view"]["activeId"]))
                {
                    viewed_artifact = Some(reply["artifact"].clone());
                }
                self.share.receive(reply,purpose,self.state.as_ref(),window,cx)
            }
            other=>{
                self.share.reset();
                other
            }
        };
        let same_page = guest_selection.is_some() || matches!(purpose, Purpose::Compare | Purpose::Restore
            | Purpose::Comments | Purpose::PostComment(_) | Purpose::ResolveComment);
        let keep_note = (same_page || purpose == Purpose::CheckEdits) && self.note_dirty(cx);
        let mut valid = result.as_mut().is_ok_and(|state| valid_state(state)
            && self.check_editor_reply(state, purpose)
            && (!same_page || self.state.as_ref().is_some_and(|prior| {
                prior["activeId"] == state["activeId"]
                    && prior["snapshot"]["self"] == state["snapshot"]["self"]
                    && prior["snapshot"]["space"]["id"] == state["snapshot"]["space"]["id"]
                    && prior["snapshot"]["space"]["createdAt"] == state["snapshot"]["space"]["createdAt"]
                    && prior["page"]["id"].is_string() && prior["page"]["id"] == state["page"]["id"]
                    && prior["page"]["revision"].as_u64() <= state["page"]["revision"].as_u64()
            })));
        if parked_navigation {
            let departure_verified = valid && parked_binding.as_ref().is_some_and(|binding|
                result.as_ref().ok().is_some_and(|state| binding.qualifies(self.state.as_ref(), state)));
            if departure_verified && (!self.can_park_room_drafts(cx)
                || !self.retain_page_before_navigation(window, cx))
            {
                // The owner already navigated. A late local editing event can
                // prevent parking, but is not evidence that a grant was revoked.
                // Hide the old shared content while keeping private parked text
                // and the current edits available through the reconnect flow.
                self.hide_unverified_space_preserving_drafts(window, cx);
                self.message = "The space changed while you were editing. Your private drafts remain in this window. Keep or copy your current edits, then reload memberships.".into();
                return true;
            }
            if result.is_ok() && !departure_verified {
                // A mismatched delivery cannot establish a new membership or
                // prove revocation of the old one. Never install its content.
                // The private drafts remain inaccessible until a verified
                // membership (including the original grant) is reopened.
                self.hide_unverified_space_preserving_drafts(window, cx);
                self.unknown = purpose == Purpose::Select;
                self.message = "The navigation response could not be verified. Private drafts are retained; reopen Spaces to verify membership before continuing.".into();
                return true;
            }
            valid = departure_verified;
        }
        if !valid || matches!(purpose, Purpose::Join | Purpose::Select | Purpose::List) {
            self.guest_history = GuestHistory::default();
        }
        if !valid && matches!(purpose, Purpose::ResolveRecovery | Purpose::ReviewRecovery) {
            self.clear_recovery_review();
        }
        match result {
            Ok(state) if valid => {
                self.observe_reconnect(&state, purpose);
                self.recovered_membership = None;
                if purpose == Purpose::List && state.get("pendingJoin").is_some() {
                    self.deferred_receipt = None;
                }
                if matches!(purpose, Purpose::List | Purpose::ResolveRecovery | Purpose::ForgetRecovery)
                    && state.get("pendingJoin").is_none()
                {
                    let previous = self.state.as_ref().and_then(|s| s["pendingJoin"]["receiptId"].as_str())
                        .or(self.deferred_receipt.as_deref());
                    if purpose != Purpose::ForgetRecovery {
                        self.recovered_membership = previous.filter(|id| state["spaces"].as_array()
                            .is_some_and(|rows| rows.iter().any(|row| row["guest"] == true
                                && row["id"].as_str() == Some(*id)))).map(str::to_owned);
                    }
                    self.deferred_receipt = None;
                }
                let membership_changed = self.state.as_ref().is_none_or(|prior| {
                    prior["activeId"] != state["activeId"]
                        || prior["snapshot"]["space"] != state["snapshot"]["space"]
                        || prior["snapshot"]["self"] != state["snapshot"]["self"]
                });
                if matches!(purpose, Purpose::ReadLatest | Purpose::Reload)
                    && (membership_changed || self.state.as_ref().is_none_or(|prior|
                        prior["page"]["id"] != state["page"]["id"]
                            || prior["page"]["revision"].as_u64() > state["page"]["revision"].as_u64()))
                {
                    self.hide_unverified_space(window, cx);
                    self.message = "The page or membership changed. Copy your edits or keep them here while reloading Spaces.".into();
                    return true;
                }
                let membership_identity_changed = self.state.as_ref().is_none_or(|prior| {
                    prior["activeId"] != state["activeId"]
                        || prior["snapshot"]["space"]["id"] != state["snapshot"]["space"]["id"]
                        || prior["snapshot"]["space"]["createdAt"] != state["snapshot"]["space"]["createdAt"]
                        || prior["snapshot"]["self"]["id"] != state["snapshot"]["self"]["id"]
                        || prior["snapshot"]["self"]["joinedAt"] != state["snapshot"]["self"]["joinedAt"]
                        || prior["snapshot"]["self"]["role"] != state["snapshot"]["self"]["role"]
                        || guest_id(prior) != guest_id(&state)
                });
                if membership_identity_changed {
                    self.last_synced = None;
                    self.clear_room_filters(window,cx);
                }
                self.membership_stale = false;
                if state["snapshot"].is_null() {
                    self.last_synced = None;
                } else if !matches!(purpose, Purpose::WorkList | Purpose::WorkReview | Purpose::ReviewGuest | Purpose::ReviewJoin) {
                    self.last_synced = Some(chrono::Local::now());
                }
                let switched_page = self.state.as_ref().map(|s| (&s["activeId"], &s["page"]["id"]))
                    != Some((&state["activeId"], &state["page"]["id"]));
                if switched_page || membership_changed || membership_identity_changed {
                    self.clear_comment_jump(window, cx);
                } else if purpose != Purpose::Sync {
                    self.jump_target = None;
                }
                if switched_page || membership_identity_changed {
                    self.show_history = false;
                    self.history_offset = 0;
                    self.show_comments = false;
                    self.show_resolved = false;
                }
                let conflict = state["conflict"] == true;
                if !conflict && matches!(purpose,Purpose::Save | Purpose::Reload){self.forget_open_draft();}
                let reviewing_saved_page = guest_selection.is_some()
                    && self.state.as_ref().is_some_and(|before| before["page"] == state["page"]);
                if !conflict && !reviewing_saved_page && matches!(purpose,Purpose::Open|Purpose::Save|Purpose::Reload|Purpose::Refresh|Purpose::Restore|Purpose::Select|Purpose::Create|Purpose::Artifact|Purpose::PublishWork|Purpose::CopyToWork) {
                    self.preview_markdown=state["page"]["type"]=="note";
                    self.new_note=false;
                }
                if conflict {
                    let unchanged_head = self.state.as_ref().is_some_and(|previous|
                        previous["page"]["id"] == state["page"]["id"]
                            && previous["page"]["revision"] == state["page"]["revision"]);
                    self.message = if unchanged_head {
                        "The space changed. No changes were saved. Review the latest updates before trying again."
                    } else if matches!(purpose, Purpose::PostComment(_)) {
                        "The shared page changed. Your comment is still here. Review the latest revision before posting."
                    } else if purpose == Purpose::ResolveComment {
                        "The page or comment changed. Review the latest discussion before changing its status."
                    } else if self.note_dirty(cx) {
                        "This page changed. Read the latest revision to keep your draft and save it separately."
                    } else {
                        "This page changed. Reload it before choosing a revision to restore."
                    }.into();
                } else {
                    let mut retained_comment = false;
                    if let Purpose::PostComment(submitted) = purpose {
                        let composing = self.comment.update(cx, |input, cx| {
                            input.marked_text_range(window, cx).is_some()
                        });
                        if submitted.can_clear(&self.comment.read(cx).value(), composing) {
                            self.forget_comment_draft();
                            self.comment.update(cx, |v, cx| v.set_value(String::new(), window, cx));
                        } else {
                            retained_comment = composing || !self.comment.read(cx).value().is_empty();
                        }
                    }
                    if matches!(purpose, Purpose::Create | Purpose::Join) {
                        self.description.update(cx, |v,cx| v.set_value(String::new(),window,cx));
                        self.name
                            .update(cx, |v, cx| v.set_value(String::new(), window, cx));
                        self.display
                            .update(cx, |v, cx| v.set_value(String::new(), window, cx));
                    }
                    if purpose == Purpose::ReadLatest || keep_note {
                        // Keep both the typed text and its base revision. A
                        // stale draft can only be published as another page.
                        if purpose == Purpose::ReadLatest || self.saved_revision != state["page"]["revision"].as_u64() {
                            self.preview_markdown = state["page"]["type"] == "note";
                        }
                        self.saved_title = if state["page"]["type"] == "note" {
                            state["page"]["title"].as_str().unwrap_or_default().to_owned()
                        } else { String::new() };
                        self.saved_body = state["page"]["body"].as_str().unwrap_or_default().to_owned();
                        if !self.note_dirty(cx) {
                            self.saved_revision = state["page"]["revision"].as_u64();
                        }
                    } else if matches!(purpose, Purpose::Open | Purpose::Save | Purpose::Reload | Purpose::Restore | Purpose::Refresh | Purpose::CheckEdits | Purpose::Sync | Purpose::Select | Purpose::PostComment(_) | Purpose::ResolveComment | Purpose::Comments | Purpose::Artifact | Purpose::PublishWork | Purpose::CopyToWork)
                        && !state["page"].is_null()
                    {
                        // Never put an artifact title in the editable note fields.
                        let title = if state["page"]["type"] == "note" {
                            state["page"]["title"].as_str().unwrap_or("").to_owned()
                        } else { String::new() };
                        let body = state["page"]["body"].as_str().unwrap_or("").to_owned();
                        self.saved_revision=state["page"]["revision"].as_u64();
                        self.saved_title = title.clone();
                        self.saved_body = body.clone();
                        if self.title.read(cx).value().as_ref()!=title {
                            self.title.update(cx, |v, cx| v.set_value(title, window, cx));
                        }
                        if self.body.read(cx).value().as_ref()!=body {
                            self.body.update(cx, |v, cx| v.set_value(body, window, cx));
                        }
                    } else if matches!(purpose, Purpose::Select | Purpose::Create | Purpose::Join | Purpose::PublishWork) || matches!(purpose, Purpose::List) && state["page"].is_null() && (!self.dirty(cx) || parked_navigation) {
                        self.saved_revision=None;
                        self.saved_title.clear();
                        self.saved_body.clear();
                        self.title
                            .update(cx, |v, cx| v.set_value(String::new(), window, cx));
                        self.body
                            .update(cx, |v, cx| v.set_value(String::new(), window, cx));
                    }
                    if !matches!(purpose,Purpose::Sync) {self.message = match purpose {
                        Purpose::ResolveRecovery if self.recovered_membership.is_some() => "Membership recovered and saved. Review the host before reconnecting.",
                        Purpose::ResolveRecovery if state.get("pendingJoin").is_none() => "Recovery finished. Reload the saved Spaces list before reconnecting.",
                        Purpose::ResolveRecovery => "The host could not confirm this membership. The local recovery record was kept.",
                        Purpose::ReviewRecovery => "Review the destination before continuing.",
                        Purpose::Join => "Space joined and membership saved.",
                        Purpose::Select => "Space opened.",
                        Purpose::ForgetRecovery => "Local join record removed.",
                        Purpose::PublishWork=>"Work artifact published.",
                        Purpose::CopyToWork=>"Private Work copy created.",
                        Purpose::Restore if state["spaces"].as_array().is_some_and(|rows|
                            rows.iter().any(|r| r["guest"] == true && r["id"] == state["activeId"])) =>
                            "The host recorded the restore as a new revision. Review the latest shared content.",
                        Purpose::Restore => "Earlier revision restored as a new revision.",
                        Purpose::ReadLatest => "Latest revision loaded. Your draft remains in the editor.",
                        Purpose::CheckEdits if self.dirty(cx) => "Latest updates loaded. Your edits are still private.",
                        Purpose::CheckEdits => "Latest page and comment updates loaded.",
                        Purpose::Reload => "Editor reloaded from the latest saved revision.",
                        Purpose::Save => "Page saved. Everyone in this space can read this revision.",
                        Purpose::PostComment(_) if retained_comment =>
                            "Your earlier comment was saved. Review the text still in the editor before posting again.",
                        Purpose::PostComment(_) => "Comment saved.",
                        Purpose::ResolveComment => "Comment status updated.",
                        _ => "Local Spaces is ready.",
                    }.into();}
                }
                self.guest_history.observe(&state, viewed_artifact.as_ref());
                if !conflict {
                    // Background refreshes update counts without clearing a
                    // manual unread flag or claiming a new revision was read.
                    let opened = guest_selection.is_none() && (matches!(purpose,
                        Purpose::Open | Purpose::Save | Purpose::Artifact | Purpose::PublishWork | Purpose::CopyToWork)
                        || state["page"]["type"] == "note" && matches!(purpose,
                            Purpose::Refresh | Purpose::ReadLatest | Purpose::Reload | Purpose::Restore));
                    self.read_pages.observe(&state, opened, matches!(purpose, Purpose::PostComment(_)));
                }
                if let Some((revision, head)) = guest_selection {
                    self.share.reset();
                    self.comparison = self.state.as_ref().filter(|_| self.show_history).and_then(|before| {
                        if let Some(prior) = &fetched_prior {
                            if !self.guest_history.accept_prior(before, &state, prior, revision, head) {
                                return None;
                            }
                        }
                        self.guest_history.compare(before, &state, revision, head)
                    });
                    self.message = if self.comparison.is_some() && requested_prior {
                        format!("Comparing revision {revision} from the host with revision {head}.")
                    } else if self.comparison.is_some() {
                        format!("Comparing the previously viewed revision {revision} with revision {head}.")
                    } else {
                        "The page or its history changed. Review the current revision before comparing.".into()
                    };
                } else if purpose == Purpose::Sync {
                    self.comparison = previous_comparison.filter(|comparison|
                        self.state.as_ref().is_some_and(|before|
                            self.guest_history.retain_comparison(comparison, before, &state)));
                    if self.comparison.is_none() && self.state.as_ref().is_some_and(|before|
                        before["page"]["id"] == state["page"]["id"]
                            && before["page"]["revision"] != state["page"]["revision"])
                    {
                        self.message = format!("The page was updated to revision {}.", state["page"]["revision"]);
                    }
                }
                let stale_note = !conflict && keep_note && self.saved_revision != state["page"]["revision"].as_u64();
                if parked_navigation && purpose == Purpose::Select && !conflict {
                    self.message = "Your private drafts were kept. Reopen their original space and page to continue.".into();
                }
                if parked_navigation && purpose == Purpose::List && !conflict {
                    self.new_note = false;
                    self.preview_markdown = false;
                    self.comment.update(cx, |input, cx| input.set_value("", window, cx));
                    self.message = "Your private drafts were kept. Reopen the space and page to continue.".into();
                }
                self.state = Some(state);
                if let Some(number) = jump.filter(|_| !conflict && self.show_comments) {
                    self.reveal_comment(number);
                }
                if stale_note {
                    self.message.push_str(" Your unsaved note was kept. Review the new revision before saving your draft separately.");
                }
                if !conflict && !same_page && (matches!(purpose, Purpose::Open | Purpose::Select | Purpose::Artifact | Purpose::PublishWork)
                    || matches!(purpose, Purpose::Refresh) && (switched_page || self.state.as_ref().is_some_and(|s| s["page"].is_null()))) {
                    self.resume_note_draft(window,cx);
                }
                if !conflict && switched_page && matches!(purpose, Purpose::Open | Purpose::Artifact | Purpose::Save | Purpose::Refresh | Purpose::Select) {
                    self.resume_comment_draft(window, cx);
                } else if !conflict && !same_page && matches!(purpose, Purpose::Open | Purpose::Artifact) {
                    self.forget_comment_draft();
                }
            }
            Ok(_) => {
                // A malformed response does not prove access was revoked.
                // Hide shared content but retain private drafts for re-verification.
                self.hide_unverified_space_preserving_drafts(window, cx);
                self.unknown = matches!(purpose, Purpose::Create | Purpose::Join | Purpose::ResolveRecovery | Purpose::ForgetRecovery | Purpose::ChangePeople | Purpose::Select | Purpose::Save | Purpose::Restore | Purpose::PostComment(_) | Purpose::ResolveComment | Purpose::PublishWork | Purpose::CopyToWork);
                self.message = if self.unknown {
                    "Spaces could not confirm the outcome. Current edits and parked drafts remain in this window; review or copy them before closing."
                } else {
                    "Spaces response could not be verified. Private drafts remain in this window; reload memberships to verify access."
                }.into();
            }
            Err(HostError::UnknownOutcome | HostError::Disconnected)
                if matches!(purpose, Purpose::Create | Purpose::Join | Purpose::ResolveRecovery | Purpose::ForgetRecovery | Purpose::ChangePeople | Purpose::Select | Purpose::Save | Purpose::Restore | Purpose::PostComment(_) | Purpose::ResolveComment | Purpose::PublishWork | Purpose::CopyToWork) =>
            {
                self.unknown = true;
                // An uncertain outcome is not proof that the grant was revoked.
                // Keep parked drafts private until the original grant is verified.
                self.hide_unverified_space_preserving_drafts(window, cx);
                self.message = if matches!(purpose,Purpose::Join|Purpose::ResolveRecovery) {"Reopen the app to check the saved join record before using another invitation."} else {"The outcome is unknown. Current edits and parked drafts remain in this window; copy current edits before closing."}.into();
            }
            Err(HostError::Stale) => {
                if connectivity.is_some() {
                    // A transport or certificate failure does not establish
                    // revoked membership. Hide content and retain private drafts.
                    self.hide_unverified_space_preserving_drafts(window, cx);
                } else {
                    self.hide_unverified_space(window, cx);
                }
                if let Some(id) = opening_guest {
                    if self.reconnect.as_ref().is_none_or(|r| r.id != id) {
                        self.reconnect = Some(Reconnect { id, guest: true, page: None, target: None });
                    }
                    self.message = "The host could not verify this membership. Check that sharing is on or ask the owner to confirm access.".into();
                }
            }
            Err(HostError::UnknownOutcome | HostError::Disconnected)
                if self.state.as_ref().is_some_and(|s| guest_id(s).is_some() && s["snapshot"].is_object()) =>
            {
                self.hide_unverified_space_preserving_drafts(window, cx);
            }
            Err(_) => {
                if matches!(purpose, Purpose::ChangePeople | Purpose::People) {
                    self.share.close_directory();
                }
                self.message = match purpose {
                    Purpose::ChangePeople => "The access change was not confirmed. Open the member list again before making another change.",
                    Purpose::ReviewJoin => "Could not review this link. Check the invitation, host address and saved memberships.",
                    Purpose::ReviewGuest => "Could not review the saved host. Check the host address and saved membership.",
                    Purpose::ReviewRecovery => "The interrupted join could not be reviewed. Check the host and reload the local library.",
                    Purpose::ResolveRecovery => "Recovery could not be confirmed. Review the current host or library again before continuing.",
                    Purpose::ForgetRecovery => "The join record could not be removed. Reload the library to check its status.",
                    Purpose::Join => "The host did not accept this invitation. Check that it is still available and review it again.",
                    Purpose::Select => "Could not open this membership. Select the space again to check its current host.",
                    _ => "Spaces request was rejected or unavailable. Your text is retained.",
                }.into()
            }
        }
        if let Some(message) = connectivity {
            let action = if purpose == Purpose::Join {
                " After the host is available, paste and review the invitation again."
            } else {
                " Reload memberships, then review the saved host again. Unsent edits are retained."
            };
            self.message = format!("{message}{action}");
        }
        true
    }
}
fn valid_state(v: &Value) -> bool {
    let base = v.as_object().is_some_and(|o| match o.get("pendingJoin") {Some(p)=>o.len()==9 && valid_join_record(p),None=>o.len()==8})
        && valid_discussion(&v["discussion"])
        && v["serial"].as_u64().is_some()
        && v["spaces"].as_array().is_some_and(|a| {
            a.len() <= 100
                && a.iter().all(|x| {
                    x["id"].as_str().is_some_and(|s| s.len() == 36)
                        && x["name"].as_str().is_some_and(|s| s.len() <= 400)
                })
        })
        && v["conflict"].is_boolean()
        && v["history"].as_array().is_some_and(|rows| rows.len() <= 30 && rows.iter().all(|row| {
            row["revision"].as_u64().is_some_and(|n| n > 0)
                && row["title"].as_str().is_some_and(|s| s.len() <= 640)
                && row["by"].as_str().is_some_and(|s| s.len() <= 400)
                && row["at"].as_str().is_some_and(|s| s.len() <= 64)
        }));
    base && (v["snapshot"].is_null() && v["page"].is_null()
        || matches!(v["snapshot"]["self"]["role"].as_str(), Some("owner"|"editor"|"commenter"|"viewer"))
            && v["snapshot"]["pages"].as_array().is_some_and(|a| {
                a.len() <= 100
                    && a.iter().all(|p| {
                        p["id"].as_str().is_some_and(|s| s.len() == 36)
                            && p["title"].as_str().is_some_and(|s| s.len() <= 640)
                    })
            })
            && (v["page"].is_null()
                || v["page"]["id"].as_str().is_some_and(|s| s.len() == 36)
                    && v["page"]["revision"].as_u64().is_some_and(|n| n > 0)
                    && v["page"]["title"].as_str().is_some_and(|s| s.len() <= 640)
                    && match v["page"]["type"].as_str() {
                        Some("note") => v["page"]["body"].as_str().is_some_and(|s| s.len() <= 400000),
                        Some("artifact") => v["snapshot"]["pages"].as_array()
                            .is_some_and(|rows|rows.contains(&v["page"])),
                        _ => false,
                    }))
}
pub(crate) trait SpacesRequests {
    fn spaces_request(&self,params:Value)->Result<SpacesTicket,HostError>;
    fn check_guest_access(&self, _membership: String, _serial: u64) -> Option<SpacesTicket> { None }
    fn check_fenced_guest_access(&self, _membership: String, _serial: u64) -> Option<SpacesTicket> { None }
    fn check_fenced_local_access(&self, _membership: String, _serial: u64) -> Option<SpacesTicket> { None }
}
#[cfg(not(feature = "standalone"))]
impl SpacesRequests for OrdinaryCodeActor {
    fn spaces_request(&self,params:Value)->Result<SpacesTicket,HostError>{OrdinaryCodeActor::spaces_request(self,params)}
}
pub(crate) trait SpacesScreen:Sized+'static {
    fn spaces_ui(&self)->&SpacesUi;
    fn spaces_ui_mut(&mut self)->&mut SpacesUi;
    fn spaces_parts(&mut self)->(&mut SpacesUi,&dyn SpacesRequests);
    fn spaces_blocked(&self)->bool;
    fn spaces_editing_blocked(&self)->bool { self.spaces_blocked() }
    fn full_spaces(&self)->bool;
}
#[cfg(not(feature = "standalone"))]
impl SpacesScreen for OrdinaryCodeView {
    fn spaces_ui(&self)->&SpacesUi{&self.spaces}
    fn spaces_ui_mut(&mut self)->&mut SpacesUi{&mut self.spaces}
    fn spaces_parts(&mut self)->(&mut SpacesUi,&dyn SpacesRequests){(&mut self.spaces,&self.actor)}
    fn spaces_blocked(&self)->bool{self.closing || self.actor_stopped}
    fn spaces_editing_blocked(&self)->bool{self.closing}
    fn full_spaces(&self)->bool{true}
}
trait SpacesActions:SpacesScreen {
    fn start_spaces(&mut self,request:Value,purpose:Purpose){
        if self.spaces_blocked(){return;}
        let (ui,actor)=self.spaces_parts();ui.start(actor,request,purpose);
    }
}
impl<T:SpacesScreen> SpacesActions for T {}
include!("ordinary_spaces_editor_refresh.rs");

pub(crate) trait SpacesControls:SpacesScreen {
    fn revisit_room(&mut self, id: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.spaces_blocked() { return false; }
        let ui = self.spaces_ui();
        if !ui.can_revisit_room(id) || ui.busy() || ui.dirty(cx) || ui.composing(w, cx) { return false; }
        if ui.search_room() == Some(id) { return true; }
        let Some(serial) = ui.state.as_ref().and_then(|s| s["serial"].as_u64()) else { return false; };
        if !self.spaces_ui_mut().retain_note_before_navigation(w, cx) { return false; }
        self.start_spaces(json!({"operation":"select", "serial":serial, "id":id}), Purpose::Select);
        true
    }

    fn spaces_landing_controls(&mut self, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        use gpui_kit::{assets::IconName, component::{ActiveTheme, Icon, button::ButtonVariants as _}};
        let editor = self.spaces_ui();
        let busy = self.spaces_blocked() || editor.busy() || editor.unknown;
        let dark = cx.theme().is_dark();
        let blue = Hsla::from(rgb(if dark { 0x75b3ff } else { 0x075bcd }));
        let form = editor.landing_form;
        let mut content = div().id("ordinary.spaces.landing.content").w_full().max_w(px(960.))
            .flex().flex_col().gap_5();
        if let Some(record) = editor.state.as_ref().and_then(|state| state.get("pendingJoin")) {
            if record["receiptId"].as_str() != editor.deferred_receipt.as_deref() {
                return panel.child(recovery_controls(self, content, record.clone(), busy, cx));
            }
        }
        content = recovery_banner(self, content, busy, cx);
        content = reconnect_banner(self, content, busy, cx);
        if !editor.message.is_empty() && editor.message != "Local Spaces is ready." && editor.message != "Space opened." {
            content = content.child(div().id("ordinary.spaces.message").role(Role::Status)
                .text_sm().text_color(cx.theme().muted_foreground).child(editor.message.clone()));
        }
        if form == SpacesLandingForm::Browse {
            let ready = !busy && editor.state.is_some() && !editor.dirty(cx);
            let mut actions = div().flex().items_center().flex_wrap().gap_2();
            for (join, id, label, hint) in [
                (true, "ordinary.spaces.landing.join", "Join with invite", "Use an invitation link to join a shared space"),
                (false, "ordinary.spaces.landing.create", "New space", "Create a private space on this computer"),
            ] {
                let button = Button::new(id).rounded(px(9.)).h(px(34.)).px_3()
                    .icon(if join {IconName::Link2} else {IconName::Plus}).label(label)
                    .tooltip(hint).accessibility_label(if join {"Join with invitation"} else {"Create a space"})
                    .on_activate(!ready, cx.listener(move |this, _, w, cx| {
                        if this.spaces_blocked() || this.spaces_ui().busy() || this.spaces_ui().unknown
                            || this.spaces_ui().state.is_none() || this.spaces_ui().landing_form != SpacesLandingForm::Browse
                            || this.spaces_ui().dirty(cx) || this.spaces_ui().composing(w, cx) { return; }
                        this.spaces_ui_mut().landing_form = if join {SpacesLandingForm::Join} else {SpacesLandingForm::Create};
                        if !join {this.spaces_ui().name.read(cx).focus_handle(cx).focus(w,cx);}
                        cx.notify();
                    }));
                let button = if join {button.outline()} else {button.primary()};
                actions = actions.child(button);
            }
            let refresh = Button::new("ordinary.spaces.load").ghost().icon(IconName::RefreshCw).accessibility_label("Refresh spaces").tooltip("Refresh spaces")
                .on_activate(busy || editor.dirty(cx), cx.listener(|this, _, w, cx| {
                    if this.spaces_blocked() || this.spaces_ui().busy() || this.spaces_ui().dirty(cx)
                        || this.spaces_ui().composing(w, cx) { return; }
                    this.start_spaces(json!({"operation":"list"}), Purpose::List);
                    cx.notify();
                }));
            content = content.child(div().w_full().flex().items_center().justify_between().flex_wrap().gap_3()
                .child(div().id("ordinary.spaces.heading").role(Role::Heading).aria_label("Local Spaces")
                    .text_size(px(28.)).font_weight(FontWeight::SEMIBOLD).child("Spaces"))
                .child(actions));
            if let Some(state) = editor.state.as_ref() {
                let serial = state["serial"].as_u64().unwrap_or(0);
                let guest_open = false;
                let full = false;
                if let Some(spaces) = state["spaces"].as_array() {
                    let mut rooms = div().w_full().flex().flex_col().gap_1()
                        .border_t_1().border_color(cx.theme().border).pt_2();
                    if spaces.is_empty() {
                        rooms = rooms.child(div().id("ordinary.spaces.library.empty").role(Role::Status)
                            .flex().items_center().gap_3().py_3()
                            .child(Icon::new(IconName::Users).size(px(22.)).text_color(blue).flex_none())
                            .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("No spaces yet"))
                                .child(div().text_sm().text_color(cx.theme().muted_foreground)
                                    .child("Create a space for pages and notes, or join one with an invite link.")))
                            .child(refresh));
                    } else {
                        rooms = rooms.child(div().flex().items_center().justify_between().px_2()
                            .child(div().id("ordinary.spaces.library.heading").role(Role::Heading)
                                .text_sm().font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().muted_foreground)
                                .child(format!("Your spaces · {}", spaces.len())))
                            .child(refresh));
                    }
                for space in spaces {
                    let Some(id) = space["id"].as_str().map(str::to_owned) else {
                        continue;
                    };
                    let name = space["name"].as_str().unwrap_or("Local space");
                    let label = if full { name.to_owned() } else {
                        space_host_label(space).map_or_else(|| name.to_owned(), |host| format!("{name} · {host}"))
                    };
                    let guest=!full&&space["guest"]==true;
                    let load_active = state["activeId"] == space["id"] && state["snapshot"].is_null() && serial == 0;
                    let refresh = load_active || (!full && state["activeId"] == space["id"]);
                    let leaves_note= !refresh && !guest;
                    let park = leaves_note && !full && editor.dirty(cx);
                    let blocked_edits = if park { !editor.can_park_room_drafts(cx) }
                        else if leaves_note { editor.other_edits(cx) } else { editor.dirty(cx) };
                    let label = if park { format!("Keep drafts and open {label}") } else { label };
                    let icon = if guest { IconName::Globe } else { IconName::FolderOpen };
                    let row = div().w_full().min_w_0().flex().items_center().gap_3()
                        .child(Icon::new(icon).size(px(18.)).text_color(blue).flex_none())
                        .child(div().flex_1().min_w_0().text_color(cx.theme().foreground)
                            .overflow_hidden().whitespace_nowrap().text_ellipsis().child(label.clone()))
                        .child(div().flex_none().text_sm().text_color(cx.theme().muted_foreground)
                            .child(if guest { "Shared" } else { "Local" }));
                    rooms = rooms.child(
                        Button::new(SharedString::from(format!("ordinary.spaces.item.{id}")))
                            .ghost().rounded(px(8.)).w_full().h(px(42.)).px_2().justify_start()
                            .tooltip(label.clone()).accessibility_label(label).child(row)
                            .on_activate((guest_open&&!guest)||busy || editor.membership_stale || blocked_edits, cx.listener(move |this, _, w, cx| {
                                if this.spaces_blocked() { return; }
                                let ui = this.spaces_ui_mut();
                                if ui.busy() || ui.unknown || ui.membership_stale || ui.state.as_ref().is_none_or(|state|
                                    state["serial"] != serial || !state["spaces"].as_array().is_some_and(|rows|
                                        rows.iter().any(|row| row["id"] == id))) { return; }
                                let park = leaves_note && !full && ui.dirty(cx);
                                if !park && (if leaves_note {ui.other_edits(cx)} else {ui.dirty(cx)}) { return; }
                                if park && (!ui.can_park_room_drafts(cx) || !ui.retain_page_before_navigation(w,cx))
                                    || leaves_note && !park && !ui.retain_note_before_navigation(w,cx) {cx.notify();return;}
                                this.start_spaces(if guest{json!({"operation":"reviewGuest","serial":serial,"id":id})}else if refresh {json!({"operation":"refresh","serial":serial})} else {json!({"operation":"select","serial":serial,"id":id})},
                                    if guest{Purpose::ReviewGuest}else if park {Purpose::ParkedSelect} else if full || !refresh { Purpose::Select } else { Purpose::Refresh },
                                );
                                cx.notify();
                            })),
                    );
                }

                    content = content.child(rooms);
                }
            } else {
                content = content.child(div().flex().items_center().gap_2()
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Spaces are unavailable or still loading."))
                    .child(refresh));
            }
            content = content.child(div().flex().items_center().gap_2().text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(Icon::new(IconName::LockKeyhole).size(px(15.)).text_color(blue))
                .child("Only published pages are shared. Chats and source files stay private."));
            return panel.child(div().w_full().flex().justify_center().child(content));
        }
        let heading = if form == SpacesLandingForm::Create { "Create a space" } else { "Join a space" };
        content = content.child(div().flex().child(
            Button::new("ordinary.spaces.landing.back").ghost().icon(IconName::ArrowLeft).label("All spaces")
                .on_activate(busy || editor.unknown, cx.listener(|this, _, w, cx| {
                    if this.spaces_blocked() || this.spaces_ui().busy() || this.spaces_ui().unknown
                        || this.spaces_ui().composing(w, cx) { return; }
                    // Returning explicitly discards only the unfinished setup form.
                    let ui = this.spaces_ui_mut();
                    ui.name.update(cx, |input, cx| input.set_value("", w, cx));
                    ui.description.update(cx, |input, cx| input.set_value("", w, cx));
                    ui.display.update(cx, |input, cx| input.set_value("", w, cx));
                    ui.share.clear_join(w, cx);
                    ui.landing_form = SpacesLandingForm::Browse;
                    cx.notify();
                }))));
        let mut setup = div().id("ordinary.spaces.landing.setup").w_full().max_w(px(560.)).rounded(px(14.)).border_1()
            .border_color(cx.theme().border).bg(if dark {rgb(0x222426)} else {rgb(0xf5f7fa)})
            .p_5().flex().flex_col().gap_3()
            .child(div().id("ordinary.spaces.create.heading").role(Role::Heading)
                .text_2xl().font_weight(FontWeight::BOLD).text_color(cx.theme().foreground).child(heading));
        if form == SpacesLandingForm::Create {
            setup = setup.child("Space name").child(Input::new(&editor.name).aria_label("New space name").disabled(busy))
                .child("Description (optional)").child(Textarea::new(&editor.description).aria_label("Space description").disabled(busy));
        } else {
            setup = setup.child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Paste an invitation or a server owner setup link, then choose your display name."));
        }
        setup = setup.child("Your display name")
            .child(Input::new(&editor.display).aria_label("Your display name")
                .disabled(busy || editor.share.join.as_ref().is_some_and(|j| j["id"].is_string())))
            .child(div().text_xs().text_color(cx.theme().muted_foreground)
                .child("Names are self-declared and visible to space members."));
        if form == SpacesLandingForm::Create {
            if let Some(state) = editor.state.as_ref() {
                let serial = state["serial"].as_u64().unwrap_or(0);
                let valid = |value: SharedString| {
                    let text = value.trim_matches(musebench_core::work::document::js_whitespace);
                    !text.is_empty() && text.encode_utf16().count() <= 100
                };
                let invalid = !valid(editor.name.read(cx).value()) || !valid(editor.display.read(cx).value())
                    || editor.description.read(cx).value().trim_matches(musebench_core::work::document::js_whitespace).encode_utf16().count() > 2000;
                let page_dirty = editor.title.read(cx).value().as_ref() != editor.saved_title
                    || editor.body.read(cx).value().as_ref() != editor.saved_body;
                setup = setup.child(div().flex().child(Button::new("ordinary.spaces.create").primary()
                    .rounded(px(10.)).h(px(40.)).px_4().icon(IconName::Plus).label("Create local space")
                    .on_activate(busy || editor.membership_stale || page_dirty || invalid || !editor.comment.read(cx).value().is_empty(),
                        cx.listener(move |this, _, window, cx| {
                            if this.spaces_ui().composing(window, cx) { return; }
                            let trim = musebench_core::work::document::js_whitespace;
                            let name = this.spaces_ui().name.read(cx).value().to_string();
                            let display = this.spaces_ui().display.read(cx).value().to_string();
                            let description = this.spaces_ui().description.read(cx).value().to_string();
                            this.start_spaces(json!({"operation":"create","serial":serial,"name":name.trim_matches(trim),
                                "displayName":display.trim_matches(trim),"description":description.trim_matches(trim)}), Purpose::Create);
                            cx.notify();
                        }))));
            }
            setup = setup.child(div().text_xs().text_color(cx.theme().muted_foreground)
                .child("New spaces run on this computer while MuseBench is open. Local invitations work on this computer only."));
        } else if let Some(state) = editor.state.as_ref() {
            setup = self.spaces_collaboration(setup, state, busy, cx);
            return panel.child(div().w_full().flex().justify_center().child(content.child(setup)));
        }
        panel.child(div().w_full().flex().justify_center().child(content.child(setup)))
    }

    fn spaces_controls(
        &mut self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        use gpui_kit::{assets::IconName, component::{ActiveTheme, button::ButtonVariants as _}};
        let editor = self.spaces_ui();
        let editing_blocked = self.spaces_editing_blocked()
            || editor.ticket.as_ref().is_some_and(|(purpose, _)| *purpose != Purpose::CheckAccess);
        let busy = self.spaces_blocked() || editor.busy() || editor.unknown;
        let full = self.full_spaces();
        if !full && !editor.unknown && editor.state.as_ref().is_none_or(|state| state["snapshot"].is_null()) {
            return self.spaces_landing_controls(panel, cx);
        }
        let guest_open=editor.state.as_ref().is_some_and(|s|s["snapshot"].is_object()&&s["spaces"].as_array().is_some_and(|rows|rows.iter().any(|r|r["id"]==s["activeId"]&&r["guest"]==true)));
        panel = panel.child(div().flex().flex_col().gap_1().pb_2()
            .child(div().id("ordinary.spaces.heading").aria_label("Local Spaces")
                .role(Role::Heading).text_2xl().font_weight(FontWeight::BOLD)
                .text_color(cx.theme().foreground).child("Spaces"))
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Organize notes and shared work in your spaces.")));
        panel = panel.child(div().flex().child(
                Button::new("ordinary.spaces.load").ghost().icon(IconName::RefreshCw)
                    .label(if guest_open && editor.dirty(cx) && !full {"Keep drafts and return to Spaces library"}
                        else if guest_open {"Return to Spaces library"} else {"Load local spaces"})
                    .justify_start().on_activate(busy || editor.dirty(cx) && (!full || !editor.membership_stale)
                        && !(guest_open && !full && editor.can_park_room_drafts(cx)),
                        cx.listener(move |this, _, w, cx| {
                            if this.spaces_blocked() { return; }
                            let ui = this.spaces_ui_mut();
                            let current_guest = ui.state.as_ref().is_some_and(|state|
                                state["snapshot"].is_object() && guest_id(state).is_some());
                            if current_guest != guest_open { return; }
                            let park = current_guest && !full && ui.dirty(cx);
                            if ui.dirty(cx) && !park && (!full || !ui.membership_stale) { return; }
                            if park && (!ui.can_park_room_drafts(cx) || !ui.retain_page_before_navigation(w, cx)) {
                                cx.notify(); return;
                            }
                            this.spaces_ui_mut().landing_form = SpacesLandingForm::Browse;
                            this.start_spaces(json!({"operation":"list"}), if park {Purpose::ParkedList} else {Purpose::List});
                            cx.notify();
                        })),
            ));
        if !full {
            if let Some(record) = editor.state.as_ref().and_then(|s| s.get("pendingJoin")) {
                if record["receiptId"].as_str() != editor.deferred_receipt.as_deref() {
                    return recovery_controls(self, panel, record.clone(), busy, cx);
                }
            }
            panel = recovery_banner(self, panel, busy, cx);
            panel = reconnect_banner(self, panel, busy, cx);
        }
        let joining = !full && (editor.share.join.is_some() || !editor.share.input.read(cx).value().is_empty());
        let mut form = div().w_full().rounded_xl().border_1().border_color(cx.theme().border)
            .p_3().flex().flex_col().gap_2()
            .child(div().id("ordinary.spaces.create.heading").role(Role::Heading)
                .text_base().font_weight(FontWeight::BOLD).text_color(cx.theme().foreground)
                .child("Create a space"))
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Give the space a name and choose your display name."))
            .child(Input::new(&editor.name).aria_label("New space name")
                .disabled(editing_blocked || joining && editor.name.read(cx).value().is_empty()))
            .child(Input::new(&editor.display).aria_label("Your display name")
                .disabled(editing_blocked || editor.share.join.as_ref().is_some_and(|j|j["id"].is_string())));
        if !full {
            form = form.child(Textarea::new(&editor.description).aria_label("Space description")
                .disabled(editing_blocked || joining && editor.description.read(cx).value().is_empty()));
        }
        if let Some(state) = editor.state.clone() {
            let serial = state["serial"].as_u64().unwrap_or(0);
            let page_dirty = editor.title.read(cx).value().as_ref() != editor.saved_title
                || editor.body.read(cx).value().as_ref() != editor.saved_body;
            let valid_name = |value: SharedString| {
                let text=value.trim_matches(musebench_core::work::document::js_whitespace);
                !text.is_empty() && text.encode_utf16().count() <= 100
            };
            let invalid_details = !valid_name(editor.name.read(cx).value()) || !valid_name(editor.display.read(cx).value())
                || !full && editor.description.read(cx).value().trim_matches(musebench_core::work::document::js_whitespace).encode_utf16().count() > 2000;
            form = form.child(div().flex().child(
                Button::new("ordinary.spaces.create").primary().icon(IconName::Plus)
                    .label("Create local space")
                    .on_activate(guest_open || joining || busy || editor.membership_stale || page_dirty || invalid_details || !editor.comment.read(cx).value().is_empty(), cx.listener(move |this, _, window, cx| {
                        if this.spaces_ui().composing(window, cx) {
                            this.spaces_ui_mut().message = "Finish composing first.".into();
                        } else {
                            let name = this.spaces_ui().name.read(cx).value().to_string();
                            let display = this.spaces_ui().display.read(cx).value().to_string();
                            let trim = musebench_core::work::document::js_whitespace;
                            let mut request=json!({"operation":"create","serial":serial,"name":name.trim_matches(trim),"displayName":display.trim_matches(trim)});
                            if !full {
                                request["description"]=json!(this.spaces_ui().description.read(cx).value().trim_matches(trim));
                            }
                            this.start_spaces(request, Purpose::Create);
                        }
                        cx.notify();
                    })),
            ));
            if let Some(spaces) = state["spaces"].as_array() {
                let mut rooms = div().w_full().flex().flex_col().gap_2()
                    .child(div().id("ordinary.spaces.library.heading").role(Role::Heading)
                        .text_lg().font_weight(FontWeight::BOLD).text_color(cx.theme().foreground)
                        .child("Your spaces"));
                if spaces.is_empty() {
                    rooms = rooms.child(div().id("ordinary.spaces.library.empty").role(Role::Status)
                        .w_full().rounded_lg().border_1().border_color(cx.theme().border)
                        .p_4().flex().flex_col().gap_1()
                        .child(div().text_base().text_color(cx.theme().foreground).child("No spaces yet"))
                        .child(div().text_sm().text_color(cx.theme().muted_foreground)
                            .child("Create a space to start sharing notes.")));
                }
                for space in spaces {
                    let Some(id) = space["id"].as_str().map(str::to_owned) else {
                        continue;
                    };
                    let name = space["name"].as_str().unwrap_or("Local space");
                    let label = if full { name.to_owned() } else {
                        space_host_label(space).map_or_else(|| name.to_owned(), |host| format!("{name} · {host}"))
                    };
                    let guest=!full&&space["guest"]==true;
                    let load_active = state["activeId"] == space["id"] && state["snapshot"].is_null() && serial == 0;
                    let refresh = load_active || (!full && state["activeId"] == space["id"]);
                    let leaves_note= !refresh && !guest;
                    let park = leaves_note && !full && editor.dirty(cx);
                    let blocked_edits = if park { !editor.can_park_room_drafts(cx) }
                        else if leaves_note { editor.other_edits(cx) } else { editor.dirty(cx) };
                    let label = if park { format!("Keep drafts and open {label}") } else { label };
                    rooms = rooms.child(
                        Button::new(SharedString::from(format!("ordinary.spaces.item.{id}")))
                            .outline().border_color(if state["activeId"] == space["id"] {
                                cx.theme().primary
                            } else { cx.theme().border })
                            .rounded(px(9.)).w_full().justify_start().h(px(44.))
                            .icon(if guest { IconName::Globe } else { IconName::Layers })
                            .label(label)
                            .on_activate((guest_open&&!guest)||busy || editor.membership_stale || blocked_edits, cx.listener(move |this, _, w, cx| {
                                if this.spaces_blocked() { return; }
                                let ui = this.spaces_ui_mut();
                                if ui.busy() || ui.unknown || ui.membership_stale || ui.state.as_ref().is_none_or(|state|
                                    state["serial"] != serial || !state["spaces"].as_array().is_some_and(|rows|
                                        rows.iter().any(|row| row["id"] == id))) { return; }
                                let park = leaves_note && !full && ui.dirty(cx);
                                if !park && (if leaves_note {ui.other_edits(cx)} else {ui.dirty(cx)}) { return; }
                                if park && (!ui.can_park_room_drafts(cx) || !ui.retain_page_before_navigation(w,cx))
                                    || leaves_note && !park && !ui.retain_note_before_navigation(w,cx) {cx.notify();return;}
                                this.start_spaces(if guest{json!({"operation":"reviewGuest","serial":serial,"id":id})}else if refresh {json!({"operation":"refresh","serial":serial})} else {json!({"operation":"select","serial":serial,"id":id})},
                                    if guest{Purpose::ReviewGuest}else if park {Purpose::ParkedSelect} else if full || !refresh { Purpose::Select } else { Purpose::Refresh },
                                );
                                cx.notify();
                            })),
                    );
                }
                panel = panel.child(rooms);
            }
            panel = panel.child(form);
            if !full {panel=self.spaces_collaboration(panel,&state,busy,cx);}
            if let Some(role)=state["snapshot"]["self"]["role"].as_str() {
                let can_edit=matches!(role,"owner"|"editor");
                if guest_open && !editor.membership_stale {
                    let name = state["snapshot"]["self"]["name"].as_str().unwrap_or_default();
                    let room = state["snapshot"]["space"]["name"].as_str().unwrap_or_default();
                    panel = panel.child(div().id("ordinary.spaces.guest.membership").role(Role::Group)
                        .child(format!("{room} · {name} · {role}\n{}", rights(role))));
                }
                if let Some(time) = &editor.last_synced {
                    panel = panel.child(div().id("ordinary.spaces.last-sync").role(Role::Paragraph)
                        .child(format!("Last synced {}", time.format("%b %d · %H:%M:%S"))));
                }
                panel = panel.child(refresh_control(self, &state, serial, busy, full, cx));
                if can_edit && !state["page"].is_null() {
                    let parked = editor.draft_summary(&state, None, cx).is_some();
                    let at_limit = state["snapshot"]["pages"].as_array().is_none_or(|pages|pages.len()>=100);
                    panel = panel.child(
                        Button::new("ordinary.spaces.newpage")
                            .label(if parked { "Resume new page draft" } else { "New page" })
                            .on_activate(busy || editor.space_form_dirty(cx) || editor.membership_stale
                                || state["conflict"] == true || at_limit && !parked, cx.listener(|this, _, window, cx| {
                                this.spaces_ui_mut().begin_new_note(window,cx);
                                cx.notify();
                            })),
                    );
                }

                panel = panel.child(format!(
                    "{} · {role}",
                    state["snapshot"]["space"]["name"]
                        .as_str()
                        .unwrap_or("Local space")
                ));
                if !full {
                    if let Some(host) = state["spaces"].as_array().and_then(|rows| rows.iter()
                        .find(|row| row["id"] == state["activeId"])).and_then(space_host_label) {
                        panel = panel.child(div().id("ordinary.spaces.host").role(Role::Paragraph)
                            .child(format!("Host · {host}")));
                    }
                }
                if let Some(description)=state["snapshot"]["space"]["description"].as_str().filter(|s|!s.is_empty()){
                    panel=panel.child(div().id("ordinary.spaces.description").role(Role::Paragraph).child(description.to_owned()));
                }
                panel = self.space_page_list(panel, &state, serial, busy, cx);
                let artifact = state["page"]["type"] == "artifact";
                let conflict = state["conflict"] == true || editor.note_draft_stale();
                let reviewing = !full && editor.active_review(cx).is_some();
                let preview=editor.preview_markdown || !can_edit || reviewing;
                if !full {
                    panel = self.review_note_controls(panel, &state, busy || editing_blocked, cx);
                }
                let text=editor.body.read(cx).value();
                if !reviewing && !artifact && can_edit && (!text.is_empty() || preview || !state["page"].is_null()) {
                    panel=panel.child(Button::new("ordinary.spaces.page.preview-mode")
                        .label(if preview { "Edit page Markdown" } else if conflict { "Preview latest saved revision" } else { "Preview page Markdown" })
                        .on_activate(editing_blocked,cx.listener(move|this,_,w,cx|{
                            if this.spaces_ui().composing(w,cx) {return;}
                            this.spaces_ui_mut().preview_markdown=!preview;
                            if preview { this.spaces_ui().body.update(cx,|input,cx| input.focus(w,cx)); }
                            cx.notify();
                        })));
                }
                if artifact {
                    let page = &state["page"];
                    let title = page["title"].as_str().unwrap_or_default();
                    let revision = page["revision"].as_u64().unwrap_or_default();
                    let author = page["updatedBy"].as_str().unwrap_or_default();
                    panel = panel.child(div().id("ordinary.spaces.artifact.heading")
                        .role(Role::Heading).child(format!("{title} · shared Work · revision {revision} · {author}")));
                    if !full && !editor.share.reviewing() && !conflict {
                        let id = page["id"].clone();
                        panel = panel.child(Button::new("ordinary.spaces.artifact.reopen")
                            .label("Preview this revision and copy to Work")
                            .on_activate(busy || editor.dirty(cx) || editor.membership_stale, cx.listener(move |this, _, _, cx| {
                                this.start_spaces(json!({"operation":"readArtifact","serial":serial,"pageId":id,"expectedRevision":revision}), Purpose::Artifact);
                                cx.notify();
                            })));
                    }
                    if conflict && page_dirty && can_edit {
                        panel = panel.child("Your unsaved note draft")
                            .child(Input::new(&editor.title).aria_label("Page title").disabled(editing_blocked))
                            .child(Textarea::new(&editor.body).aria_label("Page text").disabled(editing_blocked));
                    }
                } else if reviewing {
                    // The review owns the preview until the user returns to editing.
                } else if preview && conflict && state["page"]["type"] == "note" {
                    let title = state["page"]["title"].as_str().unwrap_or_default().to_owned();
                    let body = state["page"]["body"].as_str().unwrap_or_default().to_owned();
                    panel=panel.child("Latest saved revision")
                        .child(markdown_page::render(&state,title.into(),body.into()));
                } else if preview && (!state["page"].is_null() || can_edit) {
                    panel=panel.child(markdown_page::render(&state,editor.title.read(cx).value(),text));
                } else if can_edit {
                    panel=panel.child(Input::new(&editor.title).aria_label("Page title").disabled(editing_blocked))
                        .child(Textarea::new(&editor.body).aria_label("Page text").disabled(editing_blocked));
                }
                let page_id = state["page"]["id"].as_str().map(str::to_owned);
                let rev = state["page"]["revision"].as_u64();
                if let Some(id) = page_id.as_deref() {
                    panel = self.spaces_discussion(panel, &state, id, serial, busy || editor.membership_stale
                        || editor.space_form_dirty(cx) || state["conflict"] == true, cx);
                }
                if page_id.is_some() {
                    panel = panel.child(
                        Button::new("ordinary.spaces.history")
                            .label(if editor.show_history { "Hide page history" } else { "Show page history" })
                            .on_activate(false, cx.listener(|this, _, _, cx| {
                                this.spaces_ui_mut().show_history = !this.spaces_ui().show_history;
                                this.spaces_ui_mut().history_offset = 0;
                                this.spaces_ui_mut().comparison = None;
                                this.spaces_ui_mut().restore_candidate = None;
                                cx.notify();
                            })),
                    );
                    if editor.show_history {
                        const PER_PAGE: usize = 5;
                        let history = state["history"].as_array().map(Vec::as_slice).unwrap_or_default();
                        panel = panel.child("The most recent 30 revisions are kept. Restoring one creates a new revision.");
                        if comparison::can_read_revision(&state) && !history.is_empty() {
                            panel = panel.child("Read an earlier version from the host to compare it with the saved page. Comparing leaves the page and your draft unchanged.");
                        } else if guest_open && !history.is_empty() {
                            panel = panel.child("The host shares revision summaries. Comparisons use up to 30 previews or 4 MiB in this window and require a fresh host check. Leaving the space clears the previews.");
                            if artifact {
                                panel = panel.child(if rev.is_some_and(|head| editor.guest_history.has(&state, head)) {
                                    "This Work revision is available for comparison in this session."
                                } else {
                                    "Open the Work preview to keep this revision available for comparison."
                                });
                            }
                        }
                        if history.is_empty() {panel=panel.child("No revision history is available.");}
                        let last = history.len().saturating_sub(1) / PER_PAGE * PER_PAGE;
                        let offset = editor.history_offset.min(last);
                        for entry in history.iter().skip(offset).take(PER_PAGE) {
                            let revision = entry["revision"].as_u64().unwrap_or_default();
                            let title = entry["title"].as_str().unwrap_or_default();
                            let author = entry["by"].as_str().unwrap_or_default();
                            let at = local_time(&entry["at"]);
                            let current = if Some(revision) == rev { " · Current" } else { "" };
                            let label = format!("Revision {revision} · {title} · {author} · {at}{current}");
                            panel=panel.child(div().id(SharedString::from(format!("ordinary.spaces.history.{revision}")))
                                .role(Role::Group).aria_label(label.clone()).child(label));
                            if let (Some(id),Some(head))=(page_id.clone(),rev) {
                                if revision<head && !full && (guest_open || role == "owner") {
                                    panel = self.comparison_controls(panel, &id, serial, head, revision,
                                        busy || editor.space_form_dirty(cx) || state["conflict"]==true || editor.membership_stale, cx);
                                }
                                if revision<head && can_edit {
                                    panel=panel.child(Button::new(SharedString::from(format!("ordinary.spaces.history.restore.{revision}")))
                                        .label(format!("Choose revision {revision} to restore"))
                                        .on_activate(!can_edit||busy || editor.space_form_dirty(cx) || state["conflict"]==true
                                            || editor.membership_stale || full && editor.dirty(cx), cx.listener(move|this,_,window,cx|{
                                            if this.spaces_ui().can_review_page(&id,serial,window,cx)
                                                && (!full || !this.spaces_ui().dirty(cx)) {
                                                this.spaces_ui_mut().restore_candidate=Some((id.clone(),serial,head,revision));
                                            } else { this.spaces_ui_mut().message="Finish or discard your edits before restoring.".into(); }
                                            cx.notify();
                                        })));
                                }
                            }
                        }
                        for (key,label,destination) in [
                            ("ordinary.spaces.history.newer","Newer revisions",offset.checked_sub(PER_PAGE)),
                            ("ordinary.spaces.history.older","Older revisions",(offset < last).then_some(offset+PER_PAGE)),
                        ] {
                            if let Some(destination)=destination {
                                panel=panel.child(Button::new(key).label(label).on_activate(false, cx.listener(move|this,_,_,cx|{
                                    this.spaces_ui_mut().history_offset=destination;
                                    this.spaces_ui_mut().restore_candidate=None;
                                    this.spaces_ui_mut().comparison=None;
                                    cx.notify();
                                })));
                            }
                        }
                    }
                }
                if let Some((selected_id, selected_serial, head, revision))=editor.restore_candidate.clone() {
                    let current=page_id.as_ref()==Some(&selected_id) && serial==selected_serial && rev==Some(head) && state["conflict"]!=true;
                    let label=format!("Restore revision {revision} over current revision {head}? This creates a new revision and keeps recent history.");
                    let summary_only = guest_open && !editor.guest_history.has(&state, revision);
                    if let Some(entry) = state["history"].as_array().and_then(|rows| rows.iter().find(|row| row["revision"] == revision)) {
                        panel = panel.child(format!("{} · {} · {}", entry["title"].as_str().unwrap_or_default(),
                            entry["by"].as_str().unwrap_or_default(), local_time(&entry["at"])));
                    }
                    if summary_only {
                        panel = panel.child("Only this summary is available. Restoring replaces the shared content and may switch the page between Markdown and Work.");
                    }
                    if page_dirty || !editor.comment.read(cx).value().is_empty() {
                        panel = panel.child("Your note draft and unsent comment will stay private. After restoring, you may need to save the draft as a separate page.");
                    }
                    panel=panel.child(div().id("ordinary.spaces.restore.confirmation").role(Role::Status).aria_label(label.clone()).child(label))
                        .child(Button::new("ordinary.spaces.restore.confirm").label(if summary_only { "Restore without preview" } else { "Confirm restore revision" }).on_activate(busy||editor.space_form_dirty(cx)||full&&editor.dirty(cx)||!current||editor.membership_stale, cx.listener(move|this,_,window,cx|{
                            let ui = this.spaces_ui();
                            let still_current = ui.can_review_page(&selected_id,selected_serial,window,cx)
                                && ui.restore_candidate.as_ref().is_some_and(|(id,s,h,r)| id == &selected_id
                                    && *s == selected_serial && *h == head && *r == revision)
                                && ui.state.as_ref().is_some_and(|s|s["page"]["revision"] == head
                                    && matches!(s["snapshot"]["self"]["role"].as_str(), Some("owner"|"editor"))
                                    && s["history"].as_array().is_some_and(|rows|rows.iter().any(|r|r["revision"]==revision)));
                            if !still_current||full&&ui.dirty(cx){this.spaces_ui_mut().message="Review the current page before restoring.".into();}
                            else {this.spaces_ui_mut().restore_candidate=None;this.start_spaces(json!({"operation":"restorePage","serial":selected_serial,"pageId":selected_id,"expectedRevision":head,"revision":revision}),Purpose::Restore);}
                            cx.notify();
                        })))
                        .child(Button::new("ordinary.spaces.restore.cancel").label("Cancel restore").on_activate(busy, cx.listener(|this,_,_,cx|{this.spaces_ui_mut().restore_candidate=None;cx.notify();})));
                }
                if page_id.is_some() && conflict {
                    if let (Some(base), Some(head)) = (editor.saved_revision.filter(|_|page_dirty), rev) {
                        panel = panel.child(format!("Your draft is based on revision {base}. The latest saved revision is {head}."));
                    }
                    if page_dirty && can_edit && !full {
                        let blocked = busy || editor.space_form_dirty(cx) || editor.membership_stale;
                        if state["conflict"] == true {
                            panel = panel.child(Button::new("ordinary.spaces.draft.latest")
                                .label("Read latest revision and keep my draft")
                                .on_activate(blocked, cx.listener(move |this, _, w, cx| {
                                    if this.spaces_ui().composing(w, cx) {return;}
                                    this.start_spaces(json!({"operation":"refresh","serial":serial}), Purpose::ReadLatest);
                                    cx.notify();
                                })));
                        } else {
                            let full = state["snapshot"]["pages"].as_array().is_none_or(|v|v.len()>=100);
                            let missing = editor.title.read(cx).value().trim_matches(musebench_core::work::document::js_whitespace).is_empty();
                            panel = panel.child(Button::new("ordinary.spaces.draft.newpage")
                                .label("Save draft as new shared page")
                                .on_activate(blocked || full || missing, cx.listener(move |this, _, w, cx| {
                                    // Keep a pending comment attached to the original page.
                                    if !this.spaces_ui_mut().retain_page_before_navigation(w,cx) {cx.notify();return;}
                                    let title = this.spaces_ui().title.read(cx).value();
                                    let title = title.trim_matches(musebench_core::work::document::js_whitespace);
                                    let body = this.spaces_ui().body.read(cx).value();
                                    if title.is_empty() || title.encode_utf16().count()>160 || body.encode_utf16().count()>100000 {
                                        this.spaces_ui_mut().message = "Use a title of 1–160 characters and up to 100,000 characters of text.".into();
                                    } else {
                                        this.start_spaces(json!({"operation":"savePage","serial":serial,"pageId":null,
                                            "expectedRevision":null,"title":title,"body":body.to_string()}), Purpose::Save);
                                    }
                                    cx.notify();
                                })));
                        }
                    }
                    if !page_dirty && guest_open && state["conflict"] == true {
                        panel = panel.child(Button::new("ordinary.spaces.discussion.latest")
                            .label("Review latest page and comments")
                            .on_activate(busy || editor.space_form_dirty(cx) || editor.membership_stale,
                                cx.listener(move |this, _, w, cx| {
                                    let ui = this.spaces_ui();
                                    if ui.busy() || ui.unknown || ui.membership_stale || ui.note_dirty(cx)
                                        || ui.composing(w, cx) || ui.state.as_ref().is_none_or(|s|
                                            s["serial"] != serial || s["conflict"] != true || guest_id(s).is_none())
                                    { return; }
                                    this.start_spaces(json!({"operation":"refresh","serial":serial}), Purpose::Reload);
                                    cx.notify();
                                })));
                    }
                }
                if page_dirty || conflict && !(guest_open && state["conflict"] == true) {
                    panel = self.discard_controls(panel, Discard::Note, busy || editor.membership_stale, cx);
                }
                if !artifact && can_edit {
                    let trim = musebench_core::work::document::js_whitespace;
                    let missing_title = editor.title.read(cx).value().trim_matches(trim).is_empty();
                    let at_limit = page_id.is_none() && state["snapshot"]["pages"].as_array().is_none_or(|rows|rows.len()>=100);
                    if at_limit { panel = panel.child("This space has reached its 100-page limit."); }
                    if !preview {
                        let count = editor.body.read(cx).value().encode_utf16().count();
                        let status = if page_dirty { "Local draft" } else if page_id.is_some() { "Saved" } else { "New note" };
                        panel = panel.child(div().id("ordinary.spaces.note.status").role(Role::Paragraph)
                            .child(format!("{status} · {count} / 100,000 characters · Ctrl+S shares this note with everyone in the space.")));
                        panel = self.note_keyboard(panel, cx);
                    }
                    panel = panel.child(Button::new("ordinary.spaces.save")
                        .label(if page_id.is_some() { "Save page" } else { "Create page" })
                        .on_activate(busy || conflict || missing_title || !page_dirty || at_limit || editor.membership_stale,
                            cx.listener(|this,_,w,cx| this.save_space_note(w,cx))));
                }
            }
        } else {
            panel = panel.child(form);
        }
        if editor.dirty(cx) {
            let recovery_needed = editor.membership_stale || editor.note_draft_stale()
                || editor.state.as_ref().is_some_and(|state| state["conflict"] == true
                    || guest_id(state).is_some());
            if recovery_needed && (editor.note_dirty(cx) && (!editor.title.read(cx).value().is_empty()
                || !editor.body.read(cx).value().is_empty()) || !editor.comment.read(cx).value().is_empty()) {
                let basis = DiscardReview::current(editor, Discard::All, cx);
                panel = panel.child("Unsent drafts stay in this window. Copying places their text on the system clipboard.")
                    .child(Button::new("ordinary.spaces.draft.copy").label("Copy unsaved Spaces text")
                        .on_activate(editor.busy(), cx.listener(move |this, _, window, cx| {
                            let editor = this.spaces_ui();
                            let recovery = editor.membership_stale || editor.note_draft_stale()
                                || editor.state.as_ref().is_some_and(|state| state["conflict"] == true
                                    || guest_id(state).is_some());
                            if !draft_copy_allowed(this.spaces_blocked(), editor.busy(), window.is_visible(),
                                window.is_window_active(), editor.composing(window, cx), recovery,
                                basis == DiscardReview::current(editor, Discard::All, cx)) { return; }
                            let note_dirty = editor.note_dirty(cx);
                            let text = [if note_dirty { editor.title.read(cx).value().to_string() } else { String::new() },
                                if note_dirty { editor.body.read(cx).value().to_string() } else { String::new() },
                                editor.comment.read(cx).value().to_string()].into_iter().filter(|s| !s.is_empty())
                                .collect::<Vec<_>>().join("\n\n");
                            if text.is_empty() { return; }
                            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                            this.spaces_ui_mut().message = "Unsaved Spaces text copied to the system clipboard.".into();
                            cx.notify();
                        })));
            }
            if !editor.comment.read(cx).value().is_empty() {
                panel = self.discard_controls(panel, Discard::Comment, editing_blocked, cx);
            }
            panel = self.discard_controls(panel, Discard::All, editing_blocked, cx);
        }
        if !editor.message.is_empty() && editor.message != "Local Spaces is ready." && editor.message != "Space opened." {
            panel = panel.child(
                div()
                    .id("ordinary.spaces.message")
                    .aria_label(editor.message.clone())
                    .role(Role::Status)
                    .child(editor.message.clone()),
            );
        }
        panel
    }
}

impl<T:SpacesScreen> SpacesControls for T {}

include!("ordinary_spaces_recovery_view.rs");
include!("ordinary_spaces_reconnect.rs");

#[cfg(test)]
mod host_label_tests {
    use super::space_host_label;
    use serde_json::json;

    #[core::prelude::v1::test]
    fn spaces_host_label_only_displays_canonical_saved_origin() {
        assert_eq!(space_host_label(&json!({"name":"Room"})), Some("This computer"));
        for origin in ["https://spaces.example.com", "https://spaces.example.com:8443", "http://127.0.0.1:32117"] {
            assert_eq!(space_host_label(&json!({"guest":true,"origin":origin})), Some(origin));
        }
        for origin in ["https://spaces.example.com/private", "https://user:pass@spaces.example.com",
            "https://spaces.example.com#private", "https://spaces.example.com:443/", "http://example.com"] {
            assert!(space_host_label(&json!({"guest":true,"origin":origin})).is_none());
        }
        assert!(space_host_label(&json!({"guest":true})).is_none());
    }
}
