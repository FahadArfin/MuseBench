use super::*;
use super::composer::input::{edit_key, queue_move, EditKey, InputKeys};
use gpui_kit::component::{input::{InputEvent, Textarea, TextareaState}};
use musebench_platform::ordinary_profile::{
    ColdComposerError, OrdinarySavedComposer, OrdinarySavedNavigation, SavedQueue, SavedQueueChange as Change, SavedQueueRow,
};

#[path="ordinary_startup_queue_sequence.rs"]
mod sequence;
#[path="ordinary_startup_queue_handoff.rs"]
mod handoff;
#[path="ordinary_startup_queue_attachments.rs"]
mod attachments;
// Result adoption is separate from the platform's write authority. Matching
// project/task IDs cannot identify a replacement profile or editor instance.
fn queue_owner_current<T>(expected:&Arc<T>, current:&Arc<T>, generation:&str, current_generation:&str) -> bool {
    Arc::ptr_eq(expected,current) && generation==current_generation
}
fn queue_operation_current(active:Option<&Arc<()>>, expected:&Arc<()>) -> bool {
    active.is_some_and(|value|Arc::ptr_eq(value,expected))
}
fn queue_editor_current(expected:&Option<Arc<()>>, current:&Option<Arc<()>>) -> bool {
    match (expected,current) { (None,None)=>true, (Some(a),Some(b))=>Arc::ptr_eq(a,b), _=>false }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn queue_result_rejects_same_ids_after_profile_or_editor_replacement() {
    let first=Arc::new(());let replacement=Arc::new(());
    assert!(queue_owner_current(&first,&first,"generation-a","generation-a"));
    assert!(!queue_owner_current(&first,&replacement,"generation-a","generation-a"));
    assert!(!queue_owner_current(&first,&first,"generation-a","generation-b"));
    let editor=Arc::new(());let replacement_editor=Arc::new(());
    assert!(queue_editor_current(&Some(editor.clone()),&Some(editor.clone())));
    assert!(!queue_editor_current(&None,&Some(editor.clone())));
    assert!(!queue_editor_current(&Some(editor),&Some(replacement_editor)));
    let operation=Arc::new(()); let later=Arc::new(());
    assert!(queue_operation_current(Some(&operation),&operation));
    assert!(!queue_operation_current(Some(&later),&operation));
    assert!(!queue_operation_current(None,&operation));
}

pub(super) fn last_editable_prompt(held: bool, rows: &[SavedQueueRow]) -> Option<&SavedQueueRow> {
    rows.last().filter(|row| held && row.editable && row.delivery == "ready")
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn last_paused_prompt_never_skips_locked_tail_or_accepts_running_queue() {
    let row = SavedQueueRow {
        id: "first".into(), text: "one".into(), mode: "chat".into(), revision: 1,
        attachments: false, files: 0, images: 0, annotations: 0, delivery: "ready".into(),
        reviewed_context: false, workflow: None, workflow_step: None, handoff_from: None, editable: true, removable: true, side_eligible: true,
    };
    let mut rows = vec![row.clone(), SavedQueueRow { id: "last".into(), ..row }];
    assert!(last_editable_prompt(true, &[]).is_none());
    assert!(last_editable_prompt(false, &rows).is_none());
    assert_eq!(last_editable_prompt(true, &rows).unwrap().id, "last");
    rows[1].editable = false;
    assert!(last_editable_prompt(true, &rows).is_none());
    rows[1].editable = true;
    rows[1].delivery = "sending".into();
    assert!(last_editable_prompt(true, &rows).is_none());
}

#[derive(Clone)]
struct QueueControlSnapshot {
    editor: Arc<()>,
    snapshot: Arc<()>,
    profile: Arc<OrdinaryProfile>,
    generation: String,
    owner: Option<Selection>,
    text: String,
    mode: String,
    attachments: Option<Change>,
}
fn queue_control_matches(same_editor:bool, same_text:bool, same_mode:bool, same_attachments:bool)->bool {
    same_editor && same_text && same_mode && same_attachments
}
fn queue_editor_surface_current(visible:bool, code:bool, same_owner:bool, same_snapshot:bool, covered:bool)->bool {
    visible && code && same_owner && same_snapshot && !covered
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn stale_queue_edit_controls_do_not_act_on_newer_drafts() {
    assert!(queue_control_matches(true,true,true,true));
    assert!(!queue_control_matches(false,true,true,true));
    assert!(!queue_control_matches(true,false,true,true));
    assert!(!queue_control_matches(true,true,false,true));
    assert!(!queue_control_matches(true,true,true,false));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn stale_queue_controls_cannot_use_covered_or_replaced_surface() {
    assert!(queue_editor_surface_current(true,true,true,true,false));
    assert!(!queue_editor_surface_current(false,true,true,true,false));
    assert!(!queue_editor_surface_current(true,false,true,true,false));
    assert!(!queue_editor_surface_current(true,true,false,true,false));
    assert!(!queue_editor_surface_current(true,true,true,false,false));
    assert!(!queue_editor_surface_current(true,true,true,true,true));
}

struct QueueEdit {
    identity: Arc<()>,
    // Only compared to a fresh read. Never scheduled as a retry.
    pending_readback: Option<Change>,
    id: String,
    revision: u64,
    attachments: Option<attachments::Attachments>,
    text: String,
    displayed: String,
    original_mode: String,
    mode: String,
}
impl QueueEdit {
    // The full saved queue must already have passed observes_prompt_edit.
    // Newer local text can continue only against the exact successor row.
    fn successor<'a>(&self, rows: &'a [SavedQueueRow], text: &str, mode: &str) -> Option<&'a SavedQueueRow> {
        let next = self.revision.checked_add(1)?;
        rows.iter().find(|row| row.id == self.id && row.revision == next
            && row.editable && row.delivery == "ready" && row.text == text && row.mode == mode)
    }

    fn resume_after_save(
        &mut self, review: &SavedQueue, text: String, mode: String,
        w: &mut Window, cx: &mut Context<OrdinaryStartupView>,
    ) -> bool {
        if !review.held || !review.editable_task { return false; }
        let Some(row) = self.successor(&review.rows, &text, &mode) else { return false };
        // Replace only attachment fields that still match the submission.
        // Never use the previous revision's file choices or note indices.
        if self.attachments.is_some() {
            self.attachments = if row.files == 0 && row.annotations == 0 && row.images == 0 {
                None
            } else {
                let Some(fresh) = attachments::Attachments::open(review, &self.id, w, cx) else { return false };
                Some(fresh)
            };
        }
        if self.text != text { self.displayed = text.clone(); }
        self.text = text;
        self.original_mode = mode;
        self.revision = row.revision;
        self.pending_readback = None;
        true
    }

    fn value(&self, input: &Entity<TextareaState>, cx: &Context<OrdinaryStartupView>) -> String {
        let current = input.read(cx).value();
        if current.as_ref() == self.displayed.as_str() {
            self.text.clone()
        } else {
            current.to_string()
        }
    }
    fn changed(&self, text: &str, cx:&Context<OrdinaryStartupView>) -> bool {
        self.text != text || self.original_mode != self.mode
            || self.attachments.as_ref().is_some_and(|a| a.changed(cx))
    }
    fn can_save(&self, text: &str, cx:&Context<OrdinaryStartupView>) -> bool {
        self.changed(text, cx) && !text.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()).is_empty()
            && self.attachments.as_ref().is_none_or(|a| !a.changed(cx) || a.valid(cx))
            && !text.contains('\0') && text.encode_utf16().take(16001).count() <= 16000
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn interrupted_queue_edit_requires_the_exact_saved_successor() {
    let edit = QueueEdit {
        identity: Arc::new(()),
        id: "item".into(), revision: 3, attachments: None, text: "initial".into(),
        displayed: "initial".into(), mode: "plan".into(), original_mode: "chat".into(),
        pending_readback: Some(Change::EditPrompt {
            item: "item".into(), text: "submitted".into(), mode: "chat".into(),
        }),
    };
    let mut row = SavedQueueRow {
        id: "item".into(), revision: 4, text: "submitted".into(), mode: "chat".into(),
        editable: true, delivery: "ready".into(), attachments: true, files: 1,
        annotations: 1, images: 0, reviewed_context: false, workflow: None, workflow_step: None,
        handoff_from: None, removable: true, side_eligible: true,
    };
    let matches = |row: &SavedQueueRow| {
        edit.successor(std::slice::from_ref(row), "submitted", "chat").is_some()
    };
    assert!(matches(&row));
    for revision in [3, 5] {
        assert!(!matches(&SavedQueueRow { revision, ..row.clone() }));
    }
    assert!(!matches(&SavedQueueRow { id: "other".into(), ..row.clone() }));
    assert!(!matches(&SavedQueueRow { text: "other".into(), ..row.clone() }));
    assert!(!matches(&SavedQueueRow { mode: "plan".into(), ..row.clone() }));
    assert!(!matches(&SavedQueueRow { editable: false, ..row.clone() }));
    row.delivery = "unknown".into();
    assert!(!matches(&row));
}

fn queue_jump_label(index: usize, row: &SavedQueueRow) -> String {
    let status = match row.delivery.as_str() {
        "unknown" => "Check outcome",
        "sending" => "Sending",
        _ if !row.editable => "Locked",
        _ if row.mode == "plan" => "Plan",
        _ => "Chat",
    };
    let media = if row.attachments { " · Attached" } else { "" };
    format!("{} · {status}{media}", index + 1)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_queue_jump_preserves_position_and_prioritizes_delivery() {
    let mut row = SavedQueueRow {
        id: "item".into(), text: "private".into(), mode: "plan".into(), revision: 1,
        attachments: true, files: 1, images: 0, annotations: 0, delivery: "ready".into(),
        reviewed_context: false, workflow: None, workflow_step: None, handoff_from: None, editable: true, removable: true, side_eligible: true,
    };
    assert_eq!(queue_jump_label(3, &row), "4 · Plan · Attached");
    row.editable = false;
    assert_eq!(queue_jump_label(3, &row), "4 · Locked · Attached");
    row.delivery = "unknown".into();
    assert_eq!(queue_jump_label(3, &row), "4 · Check outcome · Attached");
    row.delivery = "sending".into();
    assert_eq!(queue_jump_label(3, &row), "4 · Sending · Attached");
}

fn row_details(index: usize, row: &SavedQueueRow) -> String {
    let mut details = vec![format!("{} · {} · revision {}", index + 1, row.mode, row.revision)];
    if let Some(title) = &row.workflow {
        details.push(format!("Workflow {title}"));
        if let Some((step, total, phase)) = &row.workflow_step {
            details.push(format!("Step {} of {total} · {phase}", *step + 1));
        }
    }
    if let Some(title) = &row.handoff_from { details.push(format!("Context from {title}")); }
    if row.files > 0 { details.push(format!("Files {}", row.files)); }
    if row.images > 0 { details.push(format!("Screenshots {}", row.images)); }
    if row.annotations > 0 { details.push(format!("Page annotations {}", row.annotations)); }
    if row.reviewed_context { details.push("Reviewed recent context".into()); }
    match row.delivery.as_str() {
        "sending" => details.push("Sending…".into()),
        "unknown" => details.push("Outcome unknown. Check the session before creating another request.".into()),
        _ => {}
    }
    details.join(" · ")
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn queue_workflow_progress_shows_original_step_and_unknown_outcome() {
    let mut row = SavedQueueRow {
        id: "prompt".into(), text: "Review".into(), mode: "chat".into(), revision: 2,
        attachments: false, files: 0, images: 0, annotations: 0, delivery: "unknown".into(),
        reviewed_context: false, workflow: Some("Release".into()),
        workflow_step: Some((2, 3, "Verify".into())), handoff_from: None,
        editable: false, removable: true, side_eligible: false,
    };
    let details = row_details(0, &row);
    assert!(details.starts_with("1 · chat · revision 2 · Workflow Release · Step 3 of 3 · Verify"));
    assert!(details.contains("Outcome unknown"));
    row.workflow_step = None;
    assert!(row_details(0, &row).contains("Workflow Release · Outcome unknown"));
}

#[derive(Clone)]
struct PromptDrag {
    snapshot: std::sync::Arc<()>,
    index: usize,
}
pub(super) struct PromptDragLabel(pub(super) usize);
impl gpui_kit::Render for PromptDragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        div().bg(rgb(0x365882)).text_color(rgb(0xffffff)).p_2()
            .child(format!("Move prompt {}", self.0 + 1))
    }
}

// Saved attachment labels are untrusted text, not clickable paths or URLs.
fn retained_label(text: &str) -> String {
    let mut output=String::new();
    for c in text.chars() {
        if c.is_control() || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') {
            output.extend(c.escape_unicode());
        } else {output.push(c);}
    }
    output
}

struct QueueScreenshot {
    item: Option<String>,
    index: usize,
    count: usize,
    original: bool,
    annotated: bool,
    pixels: std::sync::Arc<RenderImage>,
}
struct PendingMove {
    profile: Arc<OrdinaryProfile>,
    generation: String,
    owner: Selection,
    before: SavedQueue,
    action: Change,
    token: Arc<()>,
}
impl PendingMove {
    fn matches(&self, profile:&Arc<OrdinaryProfile>, generation:&str, owner:&Selection)->bool {
        queue_owner_current(&self.profile,profile,&self.generation,generation) && &self.owner==owner
    }
}

pub(super) struct QueuePane {
    sequence:sequence::SequenceUi,
    handoff: Option<handoff::HandoffUi>,
    visible: bool,
    review: Option<SavedQueue>,
    scroll: gpui_kit::ScrollHandle,
    row_focus: std::collections::HashMap<String, FocusHandle>,
    expanded_prompt: Option<String>,
    snapshot: std::sync::Arc<()>,
    image: Option<QueueScreenshot>,
    retained_text: Option<(String,Vec<String>,Vec<String>)>,
    edit: Option<QueueEdit>,
    input: Entity<TextareaState>,
    _change: Subscription,
    keys: InputKeys,
    pub writing: bool,
    unknown: bool,
    pending_moves: Vec<PendingMove>,
    operation: Option<Arc<()>>,
    notice: String,
}
fn same_side_snapshot(issued: &std::sync::Arc<()>, current: &std::sync::Arc<()>) -> bool {
    std::sync::Arc::ptr_eq(issued, current)
}

#[::core::prelude::v1::test]
fn queued_side_issued_snapshot_rejects_reopened_queue() {
    let issued = std::sync::Arc::new(());
    let current = issued.clone();
    assert!(same_side_snapshot(&issued, &current));
    // Dismiss/reopen rotates the token even when the same row reappears.
    let reopened = std::sync::Arc::new(());
    assert!(!same_side_snapshot(&issued, &reopened));
    assert!(same_side_snapshot(&reopened, &reopened.clone()));
}

impl QueuePane {
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder("Queued prompt")
        });
        let watch = cx.subscribe_in(&input, window, |_, _, e, _, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        });
        let keys = InputKeys::new(&input, window, cx, |view, input, key, w, cx| {
            if view.section != Section::Code || view.busy() || !view.prompt_queue.visible
                || view.prompt_queue.image.is_some() || view.prompt_queue.edit.is_none() || &view.prompt_queue.input != input
                || view.gallery.open() || view.session_browser_open() || view.closing || view.organizing()
                || view.plan.open() || view.project_preview.active() || view.workspace_tools_open() || view.feedback.is_some()
            { return false; }
            match edit_key(key) {
                Some(EditKey::Save) => view.save_queue_prompt(w, cx),
                Some(EditKey::Discard) => view.discard_queue_prompt(w, cx),
                None => return false,
            }
            true
        });
        Self {
            sequence:Default::default(),
            handoff: None,
            visible: false,
            review: None,
            scroll: gpui_kit::ScrollHandle::new(),
            row_focus: Default::default(),
            expanded_prompt: None,
            snapshot: Default::default(),
            image: None,
            retained_text: None,
            edit: None,
            input,
            _change: watch,
            keys,
            writing: false,
            unknown: false,
            pending_moves: Vec::new(),
            operation: None,
            notice: String::new(),
        }
    }
    pub(super) fn private_review_visible(&self) -> bool {
        // Handoffs retain the sender's file snapshots. A local attachment edit
        // can additionally expose browser notes and project file candidates.
        self.visible && (self.image.is_some() || self.retained_text.is_some() || self.handoff.is_some()
            || self.edit.as_ref().is_some_and(|edit| edit.attachments.is_some())
            || self.review.as_ref().is_some_and(|queue|
                queue.rows.iter().any(|row| row.handoff_from.is_some())))
    }
    pub(super) fn composing(&self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        (self.edit.is_some() || self.handoff.as_ref().is_some_and(|h| h.editing()))
            && self.keys.composing(&self.input, window, cx)
            || self.edit.as_ref().and_then(|e| e.attachments.as_ref()).is_some_and(|a| a.composing(window,cx))
    }
    pub(super) fn dirty(&self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        if let Some(handoff) = &self.handoff {
            return handoff.changed(self.input.read(cx).value().as_ref()) || self.composing(window, cx);
        }
        self.edit.as_ref().is_some_and(|edit| {
            edit.pending_readback.is_some() || edit.changed(&edit.value(&self.input, cx), cx)
                || self.composing(window, cx)
        })
    }
    pub(super) fn side_snapshot_current(&self, issued: &std::sync::Arc<()>) -> bool {
        same_side_snapshot(issued, &self.snapshot) && self.side_source().is_some()
    }
    pub(super) fn side_source(&self) -> Option<&SavedQueue> {
        self.review.as_ref().filter(|q| self.visible && q.editable_task && !self.unknown
            && self.image.is_none() && self.edit.is_none() && self.handoff.is_none())
    }
    fn replace_review(&mut self, review: Option<SavedQueue>, cx: &mut Context<OrdinaryStartupView>) {
        // Preserve the focused prompt by ID when a keyboard move changes its index.
        let mut prior = std::mem::take(&mut self.row_focus);
        if let Some(queue) = &review {
            for row in &queue.rows {
                let handle = prior.remove(&row.id).unwrap_or_else(|| cx.focus_handle());
                self.row_focus.insert(row.id.clone(), handle);
            }
        }
        self.snapshot = Default::default();
        self.retained_text = None;
        self.expanded_prompt = None;
        self.review = review;
    }
    pub(super) fn dismiss(&mut self) {
        self.sequence=Default::default();
        self.handoff = None;
        self.visible = false;
        self.review = None;
        self.row_focus.clear();
        self.snapshot = Default::default();
        self.scroll = gpui_kit::ScrollHandle::new();
        self.image = None;
        self.retained_text = None;
        self.edit = None;
        self.unknown = false;
    }
}
impl OrdinaryStartupView {
    pub(super) fn review_queue_shortcut(&mut self, text: &str, mode: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_queue.edit.is_some() || self.prompt_queue.handoff.is_some() || self.prompt_queue.unknown {
            self.status = "Finish the queue edit or refresh the saved queue first.".into();
            cx.notify();
            return;
        }
        // A keyboard request uses the same reviewed queue and exact saved
        // draft as the visible Add button. A missing review only opens it.
        let current = self.prompt_queue.visible && self.prompt_queue.review.as_ref().is_some_and(|q| {
            q.editable_task && q.draft.as_ref().is_some_and(|(body, kind)| body == text && kind == mode)
        });
        self.queue_action(current.then_some(Change::AddDraft), w, cx);
    }

    fn queue_control_current(&self, expected:&QueueControlSnapshot, cx:&Context<Self>)->bool {
        let same_owner = expected.owner.is_some() && self.selected == expected.owner
            && self.saved.sidebar.active == expected.owner
            && queue_owner_current(&expected.profile,&self.saved.profile,&expected.generation,&self.saved.generation);
        if !queue_editor_surface_current(self.prompt_queue.visible, self.section == Section::Code,
            same_owner, Arc::ptr_eq(&expected.snapshot,&self.prompt_queue.snapshot),
            self.prompt_queue.image.is_some() || self.prompt_queue.handoff.is_some() || self.closing || self.opening) { return false; }
        let Some(edit)=self.prompt_queue.edit.as_ref() else {return false};
        let same_attachments=match (&expected.attachments, &edit.attachments) {
            (None,None)=>true,
            (Some(Change::EditFiles{files,notes,remove_images,..}),Some(current))=>
                current.matches_submission(files,notes,remove_images,cx),
            _=>false,
        };
        queue_control_matches(Arc::ptr_eq(&expected.editor,&edit.identity),
            expected.text==edit.value(&self.prompt_queue.input,cx), expected.mode==edit.mode, same_attachments)
    }

    fn discard_queue_prompt(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.prompt_queue.image.is_some() || self.prompt_queue.composing(w, cx) { return; }
        self.prompt_queue.edit = None;
        if self.prompt_queue.unknown {
            self.prompt_queue.notice = "Refresh the saved queue before editing again.".into();
        }
        self.keyboard.history.focus(w, cx);
        cx.notify();
    }

    fn save_queue_prompt(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.prompt_queue.image.is_some() { return; }
        let Some(edit) = self.prompt_queue.edit.as_ref() else { return };
        let text = edit.value(&self.prompt_queue.input, cx);
        if !edit.can_save(&text, cx) || self.prompt_queue.review.as_ref().is_none_or(|q|
            !q.held || !q.editable_task || !q.rows.iter().any(|row| row.id == edit.id && row.editable && row.revision == edit.revision)) { return; }
        let change = if let Some(a) = edit.attachments.as_ref().filter(|a| a.changed(cx)) {
            a.action(edit, text, cx)
        } else {
            Change::EditPrompt { item: edit.id.clone(), text, mode: edit.mode.clone() }
        };
        self.queue_action(Some(change), w, cx);
    }
    fn drop_queue_prompt(
        &mut self, drag: &PromptDrag, destination: usize, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let pane = &self.prompt_queue;
        if !std::sync::Arc::ptr_eq(&drag.snapshot, &pane.snapshot)
            || !pane.visible || pane.edit.is_some() || pane.image.is_some()
            || pane.handoff.is_some() || pane.unknown || self.session_browser_open()
        { return; }
        let Some(queue) = pane.review.as_ref().filter(|q| q.editable_task) else { return };
        if let Some(action) = queue.move_to_position(drag.index, destination) {
            self.queue_action(Some(action), window, cx);
        }
    }

    pub(super) fn read_last_saved_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pane = &self.prompt_queue;
        if pane.edit.is_some() || pane.handoff.is_some() || pane.image.is_some() || pane.unknown {
            self.status = "Finish the current queue review or refresh the saved queue first.".into();
            cx.notify();
            return;
        }
        self.queue_request(None, true, window, cx);
    }

    pub(super) fn read_workflow_queue(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.queue_action(None, w, cx);
    }

    fn queue_action(&mut self, action: Option<Change>, window: &mut Window, cx: &mut Context<Self>) {
        self.queue_request(action, false, window, cx);
    }

    fn queue_request(
        &mut self,
        action: Option<Change>,
        last: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.closing || self.organizing() || self.section != Section::Code
            || self.plan.open() || self.project_preview.active() || self.workspace_tools_open() || self.feedback.is_some() || self.prompt_queue.handoff.is_some()
            || self.prompt_queue.unknown && action.is_some() {
            return;
        }
        // Opening the last held prompt only reads the queue. Mutations retain
        // the normal draft review gate, including subsequent Save actions.
        if last && action.is_some() { return; }
        let pending_recheck = action.is_none() && self.selected.as_ref().is_some_and(|selected|
            self.prompt_queue.pending_moves.iter().any(|p|p.matches(&self.saved.profile,&self.saved.generation,selected)));
        if !last && !pending_recheck && self.composer.needs_review(window, cx) {
            self.status = "Save or discard the current draft before using the saved queue.".into();
            cx.notify();
            return;
        }
        if self.prompt_queue.dirty(window, cx) && !matches!(action, None | Some(Change::EditPrompt { .. } | Change::EditFiles { .. })) {
            self.status = "Save or discard the queued prompt changes first.".into();
            cx.notify();
            return;
        }
        if self.prompt_queue.composing(window, cx) {
            return;
        }
        let Some(selected) = self.selected.clone().filter(|s| s.task_id.is_some()) else {
            return;
        };
        if self.saved.sidebar.active.as_ref() != Some(&selected) {
            self.status = "Open the saved chat before using its queue.".into();
            cx.notify();
            return;
        }
        let profile = self.saved.profile.clone();
        let pending = self.prompt_queue.pending_moves.iter().find(|p|p.matches(&profile,&self.saved.generation,&selected));
        if pending.is_some() && (action.is_some() || last) {
            self.prompt_queue.notice="A previous move is unconfirmed. Refresh this queue to compare the saved state; no move will be retried.".into();
            cx.notify(); return;
        }
        let pending_action=pending.map(|p|p.action.clone());
        let pending_before=pending.map(|p|p.before.clone());
        let pending_token=pending.map(|p|p.token.clone());
        if let Some(before)=&pending_before {
            self.prompt_queue.unknown=true;
            self.prompt_queue.replace_review(Some(before.clone()),cx);
        }
        let expected_profile = profile.clone();
        let expected_generation = self.saved.generation.clone();
        let expected_editor = self.prompt_queue.edit.as_ref().map(|edit|edit.identity.clone());
        let review = self.prompt_queue.review.clone();
        self.prompt_queue.sequence = Default::default();
        let edit_id = match &action {
            Some(Change::BeginEdit(id)) => Some(id.clone()),
            _ => None,
        };
        let checking = action.is_none() && (self.prompt_queue.unknown || pending_action.is_some());
        let receipt = if checking {
            pending_action.or_else(|| self.prompt_queue.edit.as_ref().and_then(|edit| edit.pending_readback.clone()))
        } else {
            action.as_ref().filter(|a| matches!(a, Change::EditPrompt { .. } | Change::EditFiles { .. } | Change::Move { .. })).cloned()
        };
        let submitted = match &receipt {
            Some(Change::EditPrompt { item, text, mode }) => Some((item.clone(), text.clone(), mode.clone(), None)),
            Some(Change::EditFiles { item, text, mode, files, notes, remove_images }) =>
                Some((item.clone(), text.clone(), mode.clone(), Some((files.clone(), notes.clone(), remove_images.clone())))),
            _ => None,
        };
        // Scan project files on explicit review/refresh, never on the write
        // acknowledgement. A changed revision needs fresh attachment evidence.
        let open_attachments = if action.is_none() {
            self.prompt_queue.edit.as_ref().filter(|e| e.attachments.is_some()).map(|e| e.id.clone())
        } else { edit_id.clone() };
        let prior_focus = window.focused(cx);
        let requested = selected.clone();
        let edited = action.is_some();
        let transferred = matches!(action, Some(Change::AddDraft));
        let move_attempt = matches!(receipt.as_ref(), Some(Change::Move { .. }));
        let move_token = if move_attempt && action.is_some() {
            if self.prompt_queue.pending_moves.len()>=8 {
                self.prompt_queue.notice="Too many unconfirmed queue moves. Review their original chats before making another move.".into(); cx.notify(); return;
            }
            let (Some(before),Some(change))=(review.clone(),receipt.clone()) else {return;};
            let token=Arc::new(());
            self.prompt_queue.pending_moves.push(PendingMove {profile:profile.clone(),generation:expected_generation.clone(),
                owner:requested.clone(),before,action:change,token:token.clone()});
            Some(token)
        } else {pending_token};
        let operation=Arc::new(());
        self.prompt_queue.operation=Some(operation.clone());
        self.prompt_queue.visible = true;
        self.prompt_queue.image = None;
        self.loading = true;
        self.prompt_queue.writing = edited;
        self.prompt_queue.notice = if edited {
            "Updating the saved queue…"
        } else {
            "Reading the saved queue…"
        }
        .into();
        let before = pending_before.or_else(|| review.clone());
        let attempt = receipt.clone();
        let task = cx.background_executor().spawn(async move {
            let deadline = || Instant::now() + Duration::from_secs(4);
            if let Some(action) = action {
                match OrdinarySavedNavigation::change_queue(
                    profile.clone(), review.ok_or(ColdComposerError::Stale)?, action, deadline(),
                ) {
                    Ok(_) => {},
                    Err(ColdComposerError::Unknown) if move_attempt => {},
                    Err(error) => return Err(error),
                }
            }
            let mut queue = OrdinarySavedNavigation::review_queue(
                profile.clone(),
                &selected.project_id,
                selected.task_id.as_deref().unwrap(),
                deadline(),
            )
            .map_err(|e| {
                if edited {
                    ColdComposerError::Unknown
                } else {
                    e
                }
            })?;
            let edit_id = if last {
                last_editable_prompt(queue.held && queue.editable_task, &queue.rows)
                    .map(|row| row.id.clone())
            } else { edit_id };
            let open_attachments = if last { edit_id.clone() } else { open_attachments };
            if let Some(id) = open_attachments.filter(|id| queue.rows.iter()
                .any(|row| &row.id == id && row.editable && (row.files > 0 || row.annotations > 0 || row.images > 0))) {
                // Only unsupported attachment shapes can fall back to text edits.
                match queue.review_prompt_attachments(profile.clone(), &id, deadline()) {
                    Ok(()) | Err(ColdComposerError::Unsupported) => {}
                    Err(_) if edited && move_attempt => return Err(ColdComposerError::Unknown),
                    Err(e) => return Err(e),
                }
            }
            let verified = before.as_ref().zip(attempt.as_ref())
                .is_some_and(|(previous, change)| previous.observes_prompt_edit(&queue, change)
                    || previous.observes_prompt_move(&queue, change));
            // Unknown move acknowledgement can be resolved only by the exact
            // reviewed non-noop postimage; never submit another mutation.
            if move_attempt && edited && !verified {return Err(ColdComposerError::Unknown);}
            let draft = if edited || verified {
                OrdinarySavedComposer::open(profile, &selected.project_id,
                    selected.task_id.as_deref().unwrap(), deadline()).ok()
            } else { None };
            Ok::<_, ColdComposerError>((queue, draft, verified, edit_id))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let operation_current=queue_operation_current(this.prompt_queue.operation.as_ref(),&operation);
                if operation_current {
                    this.prompt_queue.operation=None;
                    this.loading=false;
                    this.prompt_queue.writing=false;
                }
                // During a move, failed post-write reads are mapped to Unknown.
                // A rejected mutation has no pending write. A later failed
                // refresh must leave the original evidence intact.
                let rejected_move = move_attempt && edited && matches!(&result,
                    Err(ColdComposerError::Stale | ColdComposerError::Unsupported));
                if rejected_move || (move_attempt && result.as_ref().is_ok_and(|(_,_,verified,_)|*verified)) {
                    if let Some(token)=&move_token {this.prompt_queue.pending_moves.retain(|p|!Arc::ptr_eq(&p.token,token));}
                }
                if !operation_current {cx.notify();return;}
                let current_editor=this.prompt_queue.edit.as_ref().map(|edit|edit.identity.clone());
                if !queue_owner_current(&expected_profile,&this.saved.profile,&expected_generation,&this.saved.generation)
                    || this.selected.as_ref() != Some(&requested)
                    || this.saved.sidebar.active.as_ref() != Some(&requested)
                    || !this.prompt_queue.visible || !queue_editor_current(&expected_editor,&current_editor) {
                    // A late read or acknowledgement must not adopt data or
                    // clear the current editor after ownership changed.
                    cx.notify();
                    return;
                }
                match result {
                    Ok((review, draft, verified, edit_id)) => {
                        if edited || verified {
                            this.refresh_queue_draft(draft, transferred, w, cx);
                        }
                        let mut interrupted = false;
                        let mut conflict = false;
                        if let Some((item, text, mode, attachments)) = submitted.filter(|_| edited || verified) {
                            let queue = &mut this.prompt_queue;
                            if let Some(edit) = queue.edit.as_mut().filter(|edit| edit.id == item) {
                                let attachment_edits = edit.attachments.as_ref().is_some_and(|a|
                                    a.composing(w, cx) || attachments.as_ref().map_or_else(
                                        || a.changed(cx), |(files, notes, removed)| !a.matches_submission(files, notes, removed, cx)));
                                if !verified || attachment_edits || edit.value(&queue.input, cx) != text
                                    || edit.mode != mode || queue.keys.composing(&queue.input, w, cx)
                                {
                                    interrupted = true;
                                    conflict = !verified || attachment_edits
                                        || !edit.resume_after_save(&review, text, mode, w, cx);
                                    if conflict {
                                        // Retain proof even if the first read returned a different
                                        // snapshot. Refresh may only compare it, never replay it.
                                        edit.pending_readback = receipt.clone();
                                    }
                                }
                            }
                        } else if !edited && this.prompt_queue.dirty(w, cx) {
                            // Refresh is allowed after an uncertain write. Retain
                            // the buffer, but never overwrite a conflicting row.
                            interrupted = true;
                            let queue = &mut this.prompt_queue;
                            if let Some(edit) = queue.edit.as_mut() {
                                conflict = queue.review.as_ref().is_none_or(|previous|
                                    !previous.same_prompt_baseline(&review, &edit.id));
                                if !conflict { edit.pending_readback = None; }
                            }
                        }
                        if checking && move_attempt && !verified {
                            conflict = true;
                        }
                        this.prompt_queue.unknown = conflict;
                        if !interrupted {
                            let note_focused = this.prompt_queue.edit.as_ref().and_then(|e| e.attachments.as_ref())
                                .is_some_and(|a| a.focused(w, cx));
                            this.prompt_queue.edit = None;
                            if w.is_visible() && w.is_window_active()
                                && (note_focused || this.prompt_queue.input.read(cx).focus_handle(cx).is_focused(w))
                            {
                                this.keyboard.history.focus(w, cx);
                            }
                        }
                        let unavailable = last && edit_id.is_none();
                        if let Some(id) = edit_id {
                            if let Some(row) = review.rows.iter().find(|r| r.id == id && r.editable && review.editable_task && review.held) {
                                this.prompt_queue
                                    .input
                                    .update(cx, |i, cx| {
                                        i.set_value(row.text.clone(), w, cx);
                                        let end = i.value().len();
                                        i.set_selected_range(end..end, cx);
                                    });
                                this.prompt_queue.edit = Some(QueueEdit {
                                    identity: Arc::new(()),
                                    pending_readback: None,
                                    attachments: attachments::Attachments::open(&review, &id, w, cx),
                                    displayed: this.prompt_queue.input.read(cx).value().to_string(),
                                    revision: row.revision,
                                    id, text: row.text.clone(), original_mode: row.mode.clone(), mode: row.mode.clone(),
                                });
                                if w.is_visible() && w.is_window_active() && this.section == Section::Code
                                    && !this.organizing() && !this.gallery.open() && !this.session_browser_open()
                                    && !this.plan.open() && !this.project_preview.active() && !this.workspace_tools_open() && !this.feedback.is_some()
                                    && !this.closing && this.document_viewer.is_none()
                                    && (w.focused(cx).is_none() || w.focused(cx) == prior_focus)
                                    && !super::shortcuts::native_composition()
                                { this.prompt_queue.input.read(cx).focus_handle(cx).focus(w, cx); }
                            }
                        }
                        this.prompt_queue.notice = format!(
                            "{} of 5 prompts. {}",
                            if conflict { this.prompt_queue.review.as_ref().map_or(review.rows.len(), |old| old.rows.len()) } else { review.rows.len() },
                            if unavailable && review.rows.is_empty() {
                                "There are no queued prompts."
                            } else if unavailable && !review.held {
                                "Pause the queue before editing its last prompt."
                            } else if unavailable {
                                "The last prompt is locked. No earlier prompt was selected."
                            } else if last && this.composer.needs_review(w, cx) {
                                "Your draft is unchanged. Save it before saving the queue edit."
                            } else if checking && move_attempt && !verified {
                                "The earlier move is still unconfirmed. The displayed queue is the earlier reviewed snapshot; no move was retried."
                            } else if move_attempt && verified {
                                "Current saved queue matches the reviewed move. The original acknowledgement may remain unconfirmed; no move was retried."
                            } else if conflict && verified {
                                "The earlier edit was saved. Refresh to review attachments. Copy any later edits before discarding."
                            } else if conflict && edited {
                                "Save not verified. Refresh the queue to check the result. Your edits are retained."
                            } else if conflict {
                                "The saved queue or attachments changed. Copy your edits, discard them, then refresh the queue."
                            } else if interrupted && checking && verified {
                                "Verified the saved edit. Your later changes remain in the queue editor."
                            } else if interrupted && !edited {
                                "Queue refreshed. Your changes remain in the editor."
                            } else if interrupted {
                                "Saved the earlier edit. Your latest changes are still in the queue editor."
                            } else if checking && verified {
                                "Verified the saved edit. The queue remains paused."
                            } else if review.held {
                                "Queue paused."
                            } else {
                                "Queue saved."
                            }
                        );
                        // Keep the original evidence through repeated refreshes.
                        if !conflict { this.prompt_queue.replace_review(Some(review), cx); }
                    }
                    Err(ColdComposerError::Unknown) => {
                        if let Some(edit) = &mut this.prompt_queue.edit {
                            if edited { edit.pending_readback = receipt; }
                        }
                        this.prompt_queue.unknown = true;
                        this.prompt_queue.notice =
                            "The result is uncertain. Refresh the saved queue before changing it again."
                                .into();
                    }
                    Err(ColdComposerError::Stale) => {
                        this.prompt_queue.unknown = true;
                        this.prompt_queue.notice =
                            "The saved chat, queue or project files changed. Refresh before editing.".into();
                    }
                    Err(ColdComposerError::Unsupported) => {
                        if move_attempt { this.prompt_queue.unknown = true; }
                        this.prompt_queue.notice = if rejected_move {
                            "The move was rejected. Refresh the saved queue before trying again."
                        } else if move_attempt {
                            "The move remains unconfirmed. The queue could not be checked; no move was retried."
                        } else { "Open the full workspace to manage this queue." }.into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn screenshot_navigation(
        n: usize, count: usize, busy: bool, cx: &mut Context<Self>,
        open: impl Fn(&mut Self, usize, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        let mut controls = div().flex().flex_wrap().gap_2()
            .child(format!("Screenshot {} of {}", n + 1, count));
        for (id, label, adjacent) in [
            ("ordinary.prompt.image-previous", "Previous screenshot", n.checked_sub(1)),
            ("ordinary.prompt.image-next", "Next screenshot", (n + 1 < count).then_some(n + 1)),
        ] {
            let open = open.clone();
            controls = controls.child(Button::new(id).label(label)
                .on_activate(busy || adjacent.is_none(), cx.listener(move |this, _, _, cx| {
                    if let Some(index) = adjacent {
                        open(this, index, cx);
                    }
                })));
        }
        controls
    }

    fn preview_queue_image(&mut self, item: Option<String>, index: usize, original: bool, cx: &mut Context<Self>) {
        if self.busy() || self.closing || self.section != Section::Code || !self.prompt_queue.visible
            || self.prompt_queue.unknown || self.prompt_queue.handoff.is_some()
            || self.prompt_queue.edit.as_ref().is_some_and(|e| Some(&e.id) != item.as_ref())
            || self.selected != self.saved.sidebar.active || self.session_browser_open() || self.project_preview.active()
            || self.workspace_tools_open() || self.gallery.open() || self.plan.open() || self.feedback.is_some()
        { return; }
        let Some(owner) = self.selected.clone() else { return };
        let Some(task_id) = owner.task_id.clone() else { return };
        let Some(queue) = self.prompt_queue.review.clone() else { return };
        let snapshot = self.prompt_queue.snapshot.clone();
        let editor = self.prompt_queue.edit.as_ref().map(|e| (e.id.clone(), e.revision));
        let count = match item.as_deref() {
            Some(id) => queue.rows.iter().find(|row| row.id == id).map_or(0, |row| row.images),
            None => queue.draft_image_names().count(),
        };
        if index >= count || count > 4 { return; }
        let project = owner.project_id.clone();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let expected_generation = self.saved.generation.clone();
        self.loading = true;
        self.prompt_queue.image = None;
        self.prompt_queue.notice = "Reading the saved screenshot…".into();
        let task = cx.background_executor().spawn(async move {
            queue.preview_screenshot(profile, &project, &task_id, item.as_deref(),
                index, original, Instant::now() + Duration::from_secs(15))
                .map(|(mut pixels, annotated)| {
                    for pixel in pixels.pixels_mut() { pixel.0.swap(0, 2); }
                    let render = std::sync::Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]));
                    QueueScreenshot { item, index, count, original, annotated, pixels: render }
                })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                if this.section == Section::Code && this.prompt_queue.visible && this.prompt_queue.review.is_some()
                    && this.selected.as_ref() == Some(&owner) && this.saved.sidebar.active == this.selected
                    && queue_owner_current(&expected_profile, &this.saved.profile, &expected_generation, &this.saved.generation)
                    && !this.closing && this.prompt_queue.handoff.is_none()
                    && std::sync::Arc::ptr_eq(&snapshot, &this.prompt_queue.snapshot)
                    && editor == this.prompt_queue.edit.as_ref().map(|e| (e.id.clone(), e.revision))
                {
                    match result {
                        Ok(image) => {
                            this.prompt_queue.image = Some(image);
                            this.prompt_queue.notice.clear();
                        }
                        Err(_) => this.prompt_queue.notice = "Screenshot unavailable. Refresh the queue.".into(),
                    }
                }
                cx.notify();
            });
        }).detach();
    }

    fn inspect_retained_attachments(&mut self, item:String, revision:u64, cx:&mut Context<Self>) {
        if self.busy() || self.closing || self.section!=Section::Code || !self.prompt_queue.visible
            || self.prompt_queue.unknown || self.prompt_queue.edit.is_some() || self.prompt_queue.handoff.is_some()
            || self.prompt_queue.image.is_some() || self.prompt_queue.retained_text.is_some()
            || self.selected!=self.saved.sidebar.active
            || self.session_browser_open() || self.project_preview.active() || self.workspace_tools_open()
            || self.gallery.open() || self.plan.open() || self.feedback.is_some() {return;}
        let Some(owner)=self.selected.clone() else {return;};
        let Some(task)=owner.task_id.clone() else {return;};
        let Some(queue)=self.prompt_queue.review.clone().filter(|q|!q.editable_task && q.held
            && q.rows.iter().any(|row|row.id==item && row.revision==revision)) else {return;};
        let snapshot=self.prompt_queue.snapshot.clone();
        let profile=self.saved.profile.clone();let expected_profile=profile.clone();
        let expected_generation=self.saved.generation.clone();
        let project=owner.project_id.clone();let requested=item.clone();
        self.loading=true;self.prompt_queue.retained_text=None;
        self.prompt_queue.notice="Reading saved attachment labels…".into();
        let job=cx.background_executor().spawn(async move {
            queue.retained_attachment_text(profile,&project,&task,&requested,revision,Instant::now()+Duration::from_secs(15))
        });
        cx.spawn(async move|this,cx|{
            let result=job.await;
            let _=this.update(cx,|this,cx|{
                this.loading=false;
                if this.section==Section::Code && !this.closing && this.prompt_queue.visible
                    && this.selected.as_ref()==Some(&owner) && this.saved.sidebar.active==this.selected
                    && queue_owner_current(&expected_profile,&this.saved.profile,&expected_generation,&this.saved.generation)
                    && Arc::ptr_eq(&snapshot,&this.prompt_queue.snapshot)
                    && this.prompt_queue.review.as_ref().is_some_and(|q|!q.editable_task && q.held
                        && q.rows.iter().any(|row|row.id==item && row.revision==revision)) {
                    match result {
                        Ok((files,notes))=>{this.prompt_queue.retained_text=Some((item,files,notes));this.prompt_queue.notice.clear();}
                        Err(_)=>this.prompt_queue.notice="Saved attachment labels unavailable. Refresh the queue.".into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn selected_prompt_button(
        &self, queue: &SavedQueue, index: usize, disabled: bool, cx: &mut Context<Self>,
    ) -> Option<Button> {
        let row = queue.rows.get(index)?;
        let chat = row.mode == "chat";
        if !queue.held || !row.editable || !matches!(row.mode.as_str(), "chat" | "plan") || row.attachments
            || row.workflow.is_some() || row.reviewed_context || row.handoff_from.is_some()
        {
            return None;
        }
        let snapshot = self.prompt_queue.snapshot.clone();
        let owner = self.selected.clone();
        let (id, revision) = (row.id.clone(), row.revision);
        let unresolved = (chat || index != 0) && queue.rows.iter().any(|r| r.delivery != "ready");
        let button = if chat {
            Button::new(("ordinary.saved.queue-review-chat", index))
                .label(format!("Review Chat {} only · shell disabled", index + 1))
        } else if index == 0 {
            Button::new("ordinary.saved.queue-review-plan").label("Review first queued Plan for sending")
        } else {
            Button::new(("ordinary.saved.queue-review-selected", index))
                .label(format!("Review Plan {} only", index + 1))
        };
        Some(button.on_activate(disabled || unresolved || !self.can_review_single_plan()
            || chat && self.local_cli.connected_muse(),
            cx.listener(move |this, _, w, cx| {
                if !this.can_review_single_plan() || chat && this.local_cli.connected_muse()
                    || this.selected != owner || this.saved.sidebar.active != owner
                    || !std::sync::Arc::ptr_eq(&snapshot, &this.prompt_queue.snapshot)
                { return; }
                let Some(current) = this.prompt_queue.review.as_ref() else { return };
                if !current.held
                    || current.rows.get(index).is_none_or(|r| r.id != id || r.revision != revision
                        || (r.mode == "chat") != chat)
                    || (chat || index != 0) && current.rows.iter().any(|r| r.delivery != "ready")
                    || this.composer.needs_review(w, cx) || this.prompt_queue.dirty(w, cx)
                { return; }
                this.review_turn_source(Some((current.clone(), index)), w, cx);
            })))
    }

    fn queue_jumps(&self, queue: &SavedQueue, disabled: bool, cx: &mut Context<Self>) -> Div {
        let mut links = div().flex().flex_wrap().gap_2().child("Jump to prompt");
        for (index, row) in queue.rows.iter().enumerate() {
            let snapshot = self.prompt_queue.snapshot.clone();
            let owner = self.selected.clone();
            let id = row.id.clone();
            links = links.child(Button::new(("ordinary.queue.jump", index))
                .label(queue_jump_label(index, row))
                .on_activate(disabled, cx.listener(move |this, _, w, cx| {
                    let pane = &this.prompt_queue;
                    if this.busy() || this.closing || this.section != Section::Code
                        || this.plan.open() || this.project_preview.active() || this.workspace_tools_open()
                        || this.gallery.open() || this.session_browser_open() || this.feedback.is_some()
                        || owner.is_none() || this.selected != owner || this.saved.sidebar.active != owner
                        || !pane.visible || pane.edit.is_some() || pane.image.is_some() || pane.handoff.is_some()
                        || !std::sync::Arc::ptr_eq(&snapshot, &pane.snapshot)
                    { return; }
                    let Some(focus) = pane.row_focus.get(&id) else { return };
                    focus.focus(w, cx);
                    pane.scroll.scroll_to_top_of_item(index);
                    cx.notify();
                })));
        }
        let mut panel = div().flex().flex_col().gap_2().child(links);
        if let Some(n) = queue.rows.iter().position(|row| row.delivery == "unknown") {
            panel = panel.child(format!(
                "Prompt {} has an unknown outcome. Check the session before creating another request.", n + 1
            ));
        }
        panel
    }

    pub(super) fn render_prompt_queue(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut box_ = div().flex().flex_col().gap_2();
        if !self.selected.as_ref().is_some_and(|s| {
            s.task_id.as_ref().is_some_and(|id| {
                self.saved
                    .sidebar.known_tasks()
                    .any(|t| &t.id == id && t.mode == "muse")
            })
        }) {
            return box_;
        }
        if !self.prompt_queue.visible && !self.chat_tools_expanded && self.saved.inputs.worker().is_none() {
            return box_;
        }
        let title = if self.prompt_queue.visible {
            "Close saved queue"
        } else {
            "Saved prompt queue"
        };
        box_ = box_.child(
            Button::new("ordinary.saved.queue").ghost().icon(ShellIcon::ListChecks)
                .label(title)
                .on_activate(
                    busy,
                    cx.listener(|this, _, w, cx| {
                        if this.prompt_queue.visible {
                            if this.prompt_queue.dirty(w, cx) {
                                this.status = if this.prompt_queue.handoff.is_some() {
                                    "Finish or explicitly close the handoff first."
                                } else { "Save or discard the queued prompt changes first." }.into();
                            } else {
                                this.prompt_queue.dismiss();
                            }
                            cx.notify();
                        } else {
                            this.queue_action(None, w, cx);
                        }
                    }),
                ),
        );
        if !self.prompt_queue.visible {
            return box_;
        }
        box_ = box_.child(self.prompt_queue.notice.clone());
        if let Some((_,files,notes))=&self.prompt_queue.retained_text {
            box_=box_.child("Saved attachment labels · read only. Files are not opened and page URLs are not followed. Page addresses and notes may contain private data.");
            let mut list=div().id("ordinary.saved.queue.retained-text").max_h(px(240.)).overflow_y_scroll().flex().flex_col().gap_1();
            if files.is_empty() && notes.is_empty() {list=list.child("No saved file paths or page annotations.");}
            for path in files {list=list.child(format!("File · {}",retained_label(path)));}
            for note in notes {list=list.child(format!("Annotation · {}",retained_label(note)));}
            return box_.child(list).child(Button::new("ordinary.saved.queue.retained-text.back")
                .label("Back to queue").on_activate(busy,cx.listener(|this,_,_,cx|{
                    this.prompt_queue.retained_text=None;cx.notify();
                })));
        }
        if let Some(QueueScreenshot { item, index, count, original, annotated, pixels }) = &self.prompt_queue.image {
            let (target, n, next) = (item.clone(), *index, !*original);
            box_ = box_.child(format!("{} screenshot {}", if *original { "Original" } else { "Saved" }, n + 1))
                .child(div().w_full().h(px(360.)).child(img(pixels.clone()).size_full().object_fit(ObjectFit::Contain)));
            if self.prompt_queue.edit.as_ref().and_then(|e| e.attachments.as_ref())
                .is_some_and(|a| a.removes_image(n)) {
                box_ = box_.child("Removal pending. Return to the prompt edit to undo it before saving.");
            }
            if *count > 1 {
                let source = item.clone();
                let controls = Self::screenshot_navigation(n, *count, busy, cx, move |this, index, cx| {
                    this.preview_queue_image(source.clone(), index, false, cx);
                });
                box_ = box_.child(controls);
            }
            if *annotated {
                box_ = box_.child(Button::new("ordinary.queue.image-toggle")
                    .label(if next { "Show original screenshot" } else { "Show marked screenshot" })
                    .on_activate(busy, cx.listener(move |this, _, _, cx| {
                        this.preview_queue_image(target.clone(), n, next, cx);
                    })));
            }
            return box_.child(Button::new("ordinary.queue.image-back")
                .label(if self.prompt_queue.edit.is_some() { "Back to prompt edit" } else { "Back to queue" })
                .on_activate(busy, cx.listener(|this, _, w, cx| {
                    this.prompt_queue.image = None;
                    if this.prompt_queue.edit.is_some() && w.is_window_active() && w.is_visible() {
                        this.prompt_queue.input.read(cx).focus_handle(cx).focus(w, cx);
                    }
                    cx.notify();
                })));
        }
        if let Some(handoff) = &self.prompt_queue.handoff {
            return box_.child(self.queue_handoff_panel(handoff, busy, cx));
        }
        let composing = self.prompt_queue.edit.is_some() && self.prompt_queue.keys.pending()
            || self.prompt_queue.edit.as_ref().and_then(|e| e.attachments.as_ref()).is_some_and(|a| a.pending());
        let disabled = busy || self.prompt_queue.unknown || composing;
        box_ = box_.child(
            Button::new("ordinary.saved.queue-refresh")
                .label("Refresh queue")
                .on_activate(
                    busy || composing,
                    cx.listener(|this, _, w, cx| this.queue_action(None, w, cx)),
                ),
        );
        let Some(q) = &self.prompt_queue.review else {
            return box_;
        };
        if let Some(edit) = &self.prompt_queue.edit {
            let has_attachments=q.rows.iter().find(|row|row.id==edit.id)
                .map(|row|row.attachments || row.files>0 || row.images>0 || row.annotations>0);
            box_ = box_.child(if edit.attachments.is_some() {
                "Text and mode edits retain attachments. The attachment review below controls explicit file, screenshot and page-note changes."
            } else if has_attachments == Some(true) {
                "Text and mode edits retain existing attachments. Attachment editing is unavailable for this prompt; reopen its review to check supported items."
            } else if has_attachments == Some(false) {
                "No attachments are listed for this queued prompt. Saving changes text and mode only."
            } else {
                "The saved prompt is unavailable. Keep your edits and refresh the queue to review its attachments."
            });
            let text = edit.value(&self.prompt_queue.input, cx);
            let control = QueueControlSnapshot { editor:edit.identity.clone(), snapshot:self.prompt_queue.snapshot.clone(),
                profile:self.saved.profile.clone(), generation:self.saved.generation.clone(), owner:self.selected.clone(),
                text:text.clone(), mode:edit.mode.clone(), attachments:edit.attachments.as_ref().map(|a|a.action(edit,text.clone(),cx)) };
            let enable = edit.can_save(&text, cx);
            if let Some((n, row)) = q.rows.iter().enumerate().find(|(_, r)| r.id == edit.id) {
                box_ = box_.child(row_details(n, row));
                if edit.attachments.is_none() && (row.files > 0 || row.annotations > 0 || row.images > 0) {
                    box_ = box_.child("Attachment editing is unavailable for this prompt. Saving keeps the existing attachments.");
                }
            }
            box_ = box_.child(self.prompt_queue.keys.container().child(Textarea::new(&self.prompt_queue.input)
                .accessibility_id("ordinary.saved.queue.input")
                .aria_label("Edit queued prompt").readonly(busy || self.prompt_queue.unknown).disabled(self.closing)));
            let mut modes = div().flex().gap_2();
            for (mode, label) in [("chat", "Chat"), ("plan", "Plan")] {
                let expected=control.clone();
                modes = modes.child(Button::new(format!("ordinary.saved.queue-mode-{mode}"))
                    .label(if edit.mode == mode { format!("{label} (selected)") } else { label.to_owned() })
                    .on_activate(disabled || mode == edit.mode, cx.listener(move |v, _, w, cx| {
                        if v.busy() || v.closing || v.prompt_queue.unknown || v.prompt_queue.composing(w, cx)
                            || !v.queue_control_current(&expected,cx) { return; }
                        if let Some(edit) = v.prompt_queue.edit.as_mut() {
                            edit.mode = mode.into();
                            cx.notify();
                        }
                    })));
            }
            if let Some(a) = &edit.attachments {
                box_ = box_.child(a.panel(disabled,cx));
            }
            if self.prompt_queue.unknown || edit.pending_readback.is_some() {
                let expected=control.clone();
                box_=box_.child("Copying puts only the retained prompt text on the system clipboard; attachments stay in the queue.")
                    .child(Button::new("ordinary.saved.queue-copy-retained").label("Copy retained prompt text")
                        .on_activate(busy || composing || text.is_empty(), cx.listener(move |this, _, w, cx| {
                            if this.busy() || this.closing || !w.is_visible() || !w.is_window_active()
                                || this.prompt_queue.composing(w,cx) || !this.queue_control_current(&expected,cx)
                                || !(this.prompt_queue.unknown || this.prompt_queue.edit.as_ref().is_some_and(|edit|edit.pending_readback.is_some())) {return;}
                            this.prompt_queue.notice=if super::feedback::copy_report(expected.text.clone(),cx) {
                                "Retained prompt text copied. Attachments were not copied."
                            } else {"Could not confirm the clipboard copy. Keep this editor open."}.into();
                            cx.notify();
                        })));
            }
            let save_control=control.clone();
            let discard_control=control;
            return box_.child(modes)
                .child(format!("{} / 16,000 · Ctrl+Enter to save · Esc to discard", text.encode_utf16().count()))
                .child(
                    Button::new("ordinary.saved.queue-save-text")
                        .label("Save queued prompt")
                        .on_activate(
                            disabled || !enable,
                            cx.listener(move |this, _, w, cx| {
                                if this.queue_control_current(&save_control,cx) { this.save_queue_prompt(w, cx); }
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.queue-discard-text")
                        .label("Discard prompt changes")
                        .on_activate(
                            busy || composing,
                            cx.listener(move |this, _, w, cx| {
                                if this.queue_control_current(&discard_control,cx) { this.discard_queue_prompt(w, cx); }
                            }),
                        ),
                );
        }
        box_=box_.child(self.queue_sequence_controls(disabled,q,cx));
        let enabled = q.enabled;
        if let Some(button) = self.selected_prompt_button(q, 0, disabled, cx) {
            box_ = box_.child(button);
        }
        if !q.editable_task {
            let mut rows=div().id("ordinary.saved.queue.retained-rows").flex().flex_col().gap_2().max_h(px(220.)).overflow_y_scroll();
            if q.rows.len() > 1 {
                box_ = box_.child(self.queue_jumps(q, disabled, cx));
            }
            rows = rows.track_scroll(&self.prompt_queue.scroll);
            for (n, entry) in q.rows.iter().enumerate() {
                let mut card = div().id(("ordinary.queue.retained", n)).flex().flex_col().flex_none()
                    .role(Role::Group).aria_label(format!("Queued prompt {}", n + 1))
                    .focus_visible(|s| s.border_1().border_color(cx.theme().ring));
                if let Some(handle) = self.prompt_queue.row_focus.get(&entry.id) {
                    card = card.track_focus(&crate::accessibility::tab_target(handle, true));
                }
                card = card.child(row_details(n, entry)).child(entry.text.clone());
                if q.held && (entry.files > 0 || entry.annotations > 0) {
                    let item=entry.id.clone();let revision=entry.revision;
                    let snapshot=self.prompt_queue.snapshot.clone();
                    card=card.child(Button::new(("ordinary.queue.retained-text",n))
                        .label(format!("Review prompt {} saved file paths and annotations",n+1))
                        .on_activate(disabled,cx.listener(move|this,_,_,cx|{
                            if Arc::ptr_eq(&snapshot,&this.prompt_queue.snapshot) {
                                this.inspect_retained_attachments(item.clone(),revision,cx);
                            }
                        })));
                }
                if q.held && entry.images <= 4 {
                    for index in 0..entry.images {
                        let item = entry.id.clone();
                        let snapshot = self.prompt_queue.snapshot.clone();
                        card = card.child(Button::new(("ordinary.queue.retained-image", n * 4 + index))
                            .label(format!("Preview prompt {} screenshot {}", n + 1, index + 1))
                            .on_activate(disabled, cx.listener(move |this, _, _, cx| {
                                if Arc::ptr_eq(&snapshot, &this.prompt_queue.snapshot) {
                                    this.preview_queue_image(Some(item.clone()), index, false, cx);
                                }
                            })));
                    }
                }
                if n != 0 {
                    if let Some(button) = self.selected_prompt_button(q, n, disabled, cx) {
                        card = card.child(button);
                    }
                }
                rows = rows.child(card);
            }
            return box_.child(rows);
        }
        let mut controls = div()
            .flex()
            .gap_2()
            .flex_wrap()
            .child(Button::new("ordinary.saved.queue.handoff")
                .label("Send context to chat")
                .on_activate(disabled, cx.listener(|this, _, w, cx| this.open_queue_handoff(w, cx))))
            .child(
                Button::new("ordinary.saved.queue-enabled")
                    .label(if enabled {
                        "Disable queuing"
                    } else {
                        "Enable queuing"
                    })
                    .on_activate(
                        disabled,
                        cx.listener(move |this, _, w, cx| {
                            this.queue_action(Some(Change::SetEnabled(!enabled)), w, cx)
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.saved.queue-pause")
                    .label("Pause queue")
                    .on_activate(
                        disabled || q.held,
                        cx.listener(|this, _, w, cx| this.queue_action(Some(Change::Pause), w, cx)),
                    ),
            );
        if q.draft_unavailable {
            box_ = box_.child("The saved draft cannot be added to the queue yet. Add text or review its attachments in the composer; the saved draft remains unchanged.");
        }
        if let Some((text, mode)) = &q.draft {
            box_ = box_.child(format!("Saved {mode} draft · Alt+Enter in the composer to queue this draft")).child(
                div()
                    .id("ordinary.saved.queue-draft")
                    .max_h(px(96.))
                    .overflow_y_scroll()
                    .child(text.clone()),
            );
            if !q.draft_files.is_empty() {
                box_ = box_.child(format!("Attached files · {}", q.draft_files.join(", ")));
            }
            for (n, image) in q.draft_image_names().enumerate() {
                let line = format!("Screenshot {} · {image}", n + 1);
                box_ = box_.child(div().id(("ordinary.saved.queue-draft-image", n))
                    .role(Role::Label).aria_value(line.clone()).child(line))
                    .child(Button::new(("ordinary.queue.preview-draft", n))
                        .label(format!("Preview draft screenshot {}", n + 1))
                        .on_activate(disabled, cx.listener(move |this, _, _, cx| {
                            this.preview_queue_image(None, n, false, cx);
                        })));
            }
            for (n, (page, note)) in q.draft_page_notes().enumerate() {
                let line = format!("Page annotation {} · {page} · {note}", n + 1);
                box_ = box_.child(div().id(("ordinary.saved.queue-draft-note", n))
                    .role(Role::Label).aria_value(line.clone()).child(line));
            }
            controls = controls.child(
                Button::new("ordinary.saved.queue-add")
                    .label("Add saved draft to queue")
                    .on_activate(
                        disabled,
                        cx.listener(|this, _, w, cx| {
                            this.queue_action(Some(Change::AddDraft), w, cx)
                        }),
                    ),
            );
        }
        box_ = box_.child(controls);
        use gpui_kit::{assets::IconName as Mark, component::{Icon,button::ButtonVariants as _}};
        if q.rows.len() > 1 {
            box_ = box_.child(self.queue_jumps(q, disabled, cx));
        }
        let mut list = div()
            .id("ordinary.saved.queue-rows")
            .max_h(px(240.))
            .overflow_y_scroll()
            .track_scroll(&self.prompt_queue.scroll)
            .flex()
            .flex_col()
            .gap_2();
        for (n, row) in q.rows.iter().enumerate() {
            let mut buttons = div().flex().gap_2().flex_wrap();
            let expanded = self.prompt_queue.expanded_prompt.as_ref() == Some(&row.id);
            let id = row.id.clone();
            if n != 0 {
                if let Some(button) = self.selected_prompt_button(q, n, disabled, cx) {
                    buttons = buttons.child(button);
                }
            }
            for index in 0..row.images.min(4) {
                let item = id.clone();
                buttons = buttons.child(Button::new(("ordinary.queue.preview-item", n * 4 + index))
                    .label(format!("Preview prompt {} screenshot {}", n + 1, index + 1))
                    .on_activate(disabled || !q.editable_task || row.images > 4, cx.listener(move |this, _, _, cx| {
                        this.preview_queue_image(Some(item.clone()), index, false, cx);
                    })));
            }
            {
                let item = id.clone();
                let revision = row.revision;
                let snapshot = self.prompt_queue.snapshot.clone();
                buttons = buttons.child(Button::new(("queue-side-chat", n))
                    .label(format!("Review prompt {} in a side chat", n + 1))
                    .on_activate(disabled || !row.side_eligible, cx.listener(move |this, _, w, cx| {
                        if this.prompt_queue.side_snapshot_current(&snapshot)
                            && this.prompt_queue.review.as_ref().and_then(|q|q.rows.get(n))
                                .is_some_and(|r|r.id==item && r.revision==revision && r.side_eligible)
                        {
                            this.review_queue_side(item.clone(), revision, snapshot.clone(), w, cx);
                        }
                    })));
            }
            if !row.side_eligible {
                buttons = buttons.child("Side chat unavailable: this prompt is not ready or contains unsupported settings, checks or attachments.");
            }
            let up = n.checked_sub(1).map(|i| q.rows[i].id.clone());
            let down = q.rows.get(n + 2).map(|r| r.id.clone());
            for (key, label, action, denied) in [
                (
                    "queue-edit",
                    "Edit prompt",
                    Change::BeginEdit(id.clone()),
                    !row.editable,
                ),
                (
                    "queue-up",
                    "Move up",
                    Change::Move {
                        item: id.clone(),
                        before: up,
                    },
                    n == 0,
                ),
                (
                    "queue-down",
                    "Move down",
                    Change::Move {
                        item: id.clone(),
                        before: down,
                    },
                    n + 1 >= q.rows.len(),
                ),
            ] {
                buttons = buttons.child(Button::new((key, n)).label(label).on_activate(
                    disabled || denied,
                    cx.listener(move |this, _, w, cx| {
                        this.queue_action(Some(action.clone()), w, cx)
                    }),
                ));
            }
            let item = row.id.clone();
            let mut card = div().id(format!("ordinary.saved.queue.row.{item}")).role(Role::Group)
                    .aria_label(format!("Queued prompt {}", n + 1)).flex_none()
                    .focus_visible(|s| s.border_1().border_color(cx.theme().ring))
                    .on_key_down(cx.listener(move |v, event: &KeyDownEvent, w, cx| {
                        if disabled || v.busy() || v.prompt_queue.edit.is_some() || v.plan.open()
                            || v.project_preview.active() || v.workspace_tools_open() || v.feedback.is_some() || v.prompt_queue.handoff.is_some() { return; }
                        let Some(queue) = v.prompt_queue.review.as_ref() else { return };
                        if !queue.editable_task || queue.rows.get(n).is_none_or(|r| r.id != item) { return; }
                        if let Some(action) = queue_move(event, w, cx, &queue.rows, n) {
                            v.queue_action(Some(action), w, cx);
                        }
                    })).rounded_lg().bg(cx.theme().muted).p_1();
            let muted = cx.theme().muted_foreground;
            let mut line = div().flex().items_center().min_w_0().gap_1().h(px(34.));
            if let Some(handle) = self.prompt_queue.row_focus.get(&row.id) {
                card = card.track_focus(&crate::accessibility::tab_target(handle, true));
            }
            if !disabled && q.rows.len() > 1 {
                let drag = PromptDrag { snapshot: self.prompt_queue.snapshot.clone(), index: n };
                card = card.on_drop(cx.listener(move |v, drag: &PromptDrag, w, cx| {
                    v.drop_queue_prompt(drag, n, w, cx);
                }));
                line = line.child(div().id(("ordinary.queue.drag", n)).p_1()
                    .role(Role::Label).aria_label(format!("Drag prompt {} to reorder", n + 1))
                    .cursor_pointer().child(Icon::new(Mark::GripVertical).size(px(15.)).text_color(muted))
                    .on_drag(drag, |d, _, _, cx| cx.new(|_| PromptDragLabel(d.index))));
            }
            let token = self.prompt_queue.snapshot.clone();
            let menu_token = token.clone();
            let detail = row_details(n,row);
            let warning = match row.delivery.as_str() {
                "unknown" => "Delivery unknown · ", "sending" => "Sending · ",
                _ if row.mode=="plan" => "Plan · ", _ if row.attachments => "Attachments · ", _ => "",
            };
            let preview = row.text.split_whitespace().collect::<Vec<_>>().join(" ");
            let menu_id = row.id.clone();
            line = line.child(div().flex_1().min_w_0().truncate().text_sm().child(format!("{warning}{preview}")))
                .child(Button::new(("queue-remove",n)).ghost().compact().icon(Mark::Trash)
                    .accessibility_label(format!("Delete queued prompt {}",n+1)).tooltip("Delete queued prompt")
                    .on_activate(disabled || !row.removable,cx.listener(move|v,_,w,cx|{
                        if Arc::ptr_eq(&token,&v.prompt_queue.snapshot) {
                            v.queue_action(Some(Change::Remove(id.clone())),w,cx);
                        }
                    })))
                .child(Button::new(("queue-more",n)).ghost().compact().icon(Mark::Ellipsis)
                    .accessibility_label(format!("Prompt {} options",n+1)).tooltip("Edit, move or review")
                    .on_activate(disabled,cx.listener(move|v,_,_,cx|{
                        if Arc::ptr_eq(&menu_token,&v.prompt_queue.snapshot) {
                            v.prompt_queue.expanded_prompt=(!expanded).then(||menu_id.clone());
                            cx.notify();
                        }
                    })));
            card = card.child(line);
            if expanded { card=card.child(detail).child(row.text.clone()).child(buttons); }
            list = list.child(card);
        }
        box_.child(list)
    }
}
