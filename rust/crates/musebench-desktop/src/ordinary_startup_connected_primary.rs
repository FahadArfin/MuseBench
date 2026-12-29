include!("ordinary_startup_primary_view.rs");
include!("ordinary_prompt_strip.rs");
include!("ordinary_startup_primary_attachments.rs");
include!("ordinary_startup_primary_files.rs");
include!("ordinary_startup_live_queue.rs");
use super::*;
use crate::ordinary_startup_view::composer::input::{InputKeys, submit_key};
use gpui_kit::component::{
    input::{InputEvent, Textarea, TextareaState},

};
use musebench_platform::ordinary_profile::{
    ColdComposerError, PrimaryDraftReview, PrimaryTurnReview, PrimaryQueueTurnReview, SavedQueue, SavedQueueChange,
};
struct Editor {
    files:Option<FilesUi>,
    input: Entity<TextareaState>,
    keys: InputKeys,
    saved: Arc<PrimaryDraftReview>,
    _subscription: Subscription,
}
use musebench_platform::{
    ordinary_profile::PendingInteractiveTurn, process::InteractiveTurnUpdate,
};

#[derive(Default)]
pub(super) struct PrimaryUi {
    editor: Option<Editor>,
    removal: Option<Removal>,
    review: Option<PrimaryTurnReview>,
    queue_review: Option<PrimaryQueueTurnReview>,
    queue_review_token: Arc<()>,
    pub(super) queue_choices: Option<(SavedQueue, Vec<bool>)>,
    queue_menu: Option<String>,
    pub(super) queue_root: Option<String>,
    queue_composer: Option<LiveQueueComposer>,
    pub(super) streaming: reply_stream::ReplyText,
    next_stream_save: Option<Instant>,
    uncertain: bool,
    pub(super) pending: Option<Arc<PendingInteractiveTurn>>,
    completed_watch: Option<Arc<PendingInteractiveTurn>>,
    updates: VecDeque<InteractiveTurnUpdate>,
}
enum PrimaryTurnCandidate {
    Draft(PrimaryTurnReview),
    Queue(PrimaryQueueTurnReview),
    Mobile(String, MobileReceipt),
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn mobile_send_msp(
        &mut self, selection: &Selection, receipt: MobileReceipt, text: String, cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let cli = &self.local_cli;
        let live = &cli.live;
        let ui = &live.primary;
        if !cli.owns_mobile_chat(selection) || cli.preview_blocked() || !live.initialized()
            || live.close_requested || live.mobile_stop.is_some() || live.stopped.is_some()
            || live.child_text.is_some() || live.read_review.is_some()
            || ui.uncertain || ui.editor.is_some() || ui.review.is_some() || ui.pending.is_some()
            || ui.queue_review.is_some() || ui.queue_choices.is_some() || ui.queue_composer.is_some()
            || live.owners.as_ref().is_none_or(|owner| {
                let opened = owner.peer.opened();
                owner.owned_turn.is_some() || selection.project_id != opened.project
                    || selection.task_id.as_ref() != Some(&opened.task)
            })
        {
            return Err("Finish the active request or review the selected chat on your desktop.");
        }
        self.accept_primary_candidate(PrimaryTurnCandidate::Mobile(text, receipt), cx);
        Ok(())
    }
}
enum QueueRequest {
    List,
    First,
    Select(usize, String, u64),
    Change(SavedQueue, SavedQueueChange),
}
enum QueueResponse {
    Choices((SavedQueue, Vec<bool>)),
    Review(PrimaryQueueTurnReview),
}
impl PrimaryUi {
    pub(super) fn checkpoint_composing(&self) -> bool {
        self.queue_composer.as_ref().is_some_and(|f| f.keys.pending())
            || self.editor.as_ref().is_some_and(|e| e.keys.pending())
    }
    pub(super) fn disconnected_text(&self, cx: &App) -> Option<(disconnected_text::Origin, String)> {
        if let Some(form) = &self.queue_composer {
            if form.dirty(cx) || form.keys.pending() || form.uncertain || form.writing || form.added {
                let origin = disconnected_text::Origin::Queue {
                    mode: form.mode,
                    editing: form.editing.is_some(),
                };
                return Some((origin, form.input.read(cx).value().to_string()));
            }
        }
        let editor = self.editor.as_ref()?;
        let text = editor.input.read(cx).value();
        (text.as_ref() != editor.saved.text() || editor.keys.pending())
            .then(|| (disconnected_text::Origin::Followup, text.to_string()))
    }

    pub(super) fn model_changed(&mut self, draft:Option<PrimaryDraftReview>){
        self.review=None;
        self.queue_review=None;
        self.queue_choices=None;
        self.removal=None;
        if let (Some(editor),Some(next))=(&mut self.editor,draft){
            editor.files=None;
            editor.saved=Arc::new(next);
        }
    }
    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.queue_composer.as_ref().is_some_and(|form| form.dirty(cx))
            || self.editor
            .as_ref()
            .is_some_and(|e| e.input.read(cx).value().as_ref() != e.saved.text())
    }
    pub(super) fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.queue_composer.as_ref().is_some_and(|form| form.keys.composing(&form.input, w, cx))
            || self.editor.as_ref().is_some_and(|e| e.keys.composing(&e.input, w, cx))
    }
    pub(super) fn observe(&mut self, event: InteractiveTurnUpdate) {
        if self.pending.is_none() && event.follows_completed_turn() && self.completed_watch.as_ref().is_some_and(|p|event.matches(p)){
            self.pending=self.completed_watch.take();
        }
        if !self
            .pending
            .as_ref()
            .is_some_and(|pending| event.matches(pending))
        {
            return;
        }
        if !event.follows_completed_turn() && self
            .updates
            .iter()
            .any(|old| !matches!(old.status(), "accepted" | "running"))
        {
            return;
        }
        if event.status() == "running" {
            self.streaming.replace(event.assistant_text());
        }
        if let Some(last) = self.updates.back_mut() {
            if last.status() == event.status() && last.foreground_turn_id()==event.foreground_turn_id() {
                *last = event;
                return;
            }
        }
        self.updates.push_back(event);
    }
}
