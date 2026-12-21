use super::*;
use crate::muse_image_picker::{FilePoll, MuseImagePicker};
use gpui_kit::component::{
    input::{InputEvent, Textarea, TextareaState},
};
use musebench_platform::{
    ordinary_profile::TemporaryChatTarget,
    process::{SavedTurnError, TemporaryChatSession},
    windows_services::VerifiedMuseExecutable,
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};

#[derive(Default)]
pub(super) struct Pane {
    editor: Option<Editor>,
    running: Option<Arc<AtomicBool>>,
    cleanup_unknown: bool,
    attempt: u64,
}

struct Editor {
    selected: Selection,
    profile: std::sync::Weak<OrdinaryProfile>,
    generation: String,
    root: Option<String>,
    cli: String,
    connected_image: Arc<VerifiedMuseExecutable>,
    session: Option<Arc<TemporaryChatSession>>,
    grant: Option<ChatGrant>,
    input: Entity<TextareaState>,
    _change: Subscription,
    _keys: Subscription,
    messages: Vec<(bool, String)>,
    partial: String,
    status: &'static str,
    page: usize,
    scroll: ScrollHandle,
    conversation: u64,
    sequence: u64,
    excerpt_pending: bool,
    excerpt_page: usize,
    excerpt_scroll: ScrollHandle,
    input_version: Arc<std::sync::atomic::AtomicU64>,
    excerpt: Option<ReviewedExcerpt>,
    discard: Option<DiscardReview>,
}
struct DiscardReview { token:Arc<()>, input_version:u64, sequence:u64 }
fn discard_matches(review:&DiscardReview,token:&Arc<()>,version:u64,sequence:u64)->bool {
    Arc::ptr_eq(&review.token,token) && review.input_version==version && review.sequence==sequence
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn discard_review_rejects_replaced_or_changed_state() {
    let token=Arc::new(());let review=DiscardReview {token:token.clone(),input_version:2,sequence:3};
    assert!(discard_matches(&review,&token,2,3));
    assert!(!discard_matches(&review,&Arc::new(()),2,3));
    assert!(!discard_matches(&review,&token,3,3));
    assert!(!discard_matches(&review,&token,2,4));
}

#[derive(Clone)]
struct ReviewedExcerpt { id:String, revision:String, role:String, text:String, input:String, token:Arc<()>, input_version:u64 }
// Split at scalar boundaries and cap UTF-16 units without dropping bytes.
fn excerpt_pages(text:&str)->Vec<&str> {
    let mut out=Vec::new();let mut start=0;let mut units=0;
    for (index,ch) in text.char_indices() {
        if units+ch.len_utf16()>400 {out.push(&text[start..index]);start=index;units=0;}
        units+=ch.len_utf16();
    }
    if start<text.len() {out.push(&text[start..]);}
    out
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn excerpt_pages_preserve_unicode_and_every_unit() {
    let text=format!("{}🌙{}","a".repeat(399),"\n".repeat(3600));
    let pages=excerpt_pages(&text);
    assert_eq!(pages.concat(),text);
    assert!(pages.iter().all(|page|page.encode_utf16().count()<=400));
    assert!(pages.len()>1);
}
fn excerpt_guard(review:&ReviewedExcerpt,input:&str,version:u64,token:&Arc<()>) -> bool {
    review.input==input && review.input_version==version && Arc::ptr_eq(&review.token,token)
}
fn latest_excerpt(value:&serde_json::Value,input:&str,input_version:u64)->Option<ReviewedExcerpt> {
    let rows=value["messages"].as_array()?;
    let row=rows.last()?;
    let role=row["role"].as_str().filter(|role|matches!(*role,"user"|"assistant"))?;
    let text=row["text"].as_str().filter(|text| !text.trim().is_empty() && !text.contains('\0') && text.encode_utf16().count()<=4000)?;
    if row["truncated"]!=false || !row["omittedSize"].is_null() {return None;}
    Some(ReviewedExcerpt {id:row["id"].as_str()?.into(),revision:row["revision"].as_str()?.into(),role:role.into(),text:text.into(),input:input.into(),token:Arc::new(()),input_version})
}
// Preserve read failures independently of a valid empty or unsupported history.
fn classify_excerpt_read<E>(result: Result<serde_json::Value, E>, input: &str, version: u64) -> Result<Option<ReviewedExcerpt>, E> {
    result.map(|value| latest_excerpt(&value, input, version))
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn excerpt_read_failure_remains_distinct_from_missing_or_changed_content() {
    let input = "unsent question";
    let value = serde_json::json!({"messages":[{"id":"a","revision":"r","role":"user","text":"hello","truncated":false}]});
    let first = classify_excerpt_read::<()>(Ok(value.clone()), input, 1).unwrap().unwrap();
    assert!(excerpt_guard(&first, input, 1, &first.token));
    assert!(classify_excerpt_read::<()>(Err(()), input, 1).is_err());
    assert!(classify_excerpt_read::<()>(Ok(serde_json::json!({"messages":[]})), input, 1).unwrap().is_none());
    let mut changed = value; changed["messages"][0]["revision"] = "new".into();
    let next = classify_excerpt_read::<()>(Ok(changed), input, 1).unwrap().unwrap();
    assert_ne!(first.revision, next.revision);
    assert_eq!(first.input, input);
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn excerpt_guard_rejects_aba_input_and_replaced_review() {
    let value=serde_json::json!({"messages":[{"id":"a","revision":"r","role":"user","text":"hello","truncated":false}]});
    let review=latest_excerpt(&value,"draft",1).unwrap();
    assert!(excerpt_guard(&review,"draft",1,&review.token));
    assert!(!excerpt_guard(&review,"draft",2,&review.token));
    assert!(!excerpt_guard(&review,"changed",1,&review.token));
    assert!(!excerpt_guard(&review,"draft",1,&Arc::new(())));
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn excerpt_review_requires_complete_bounded_text() {
    let good=serde_json::json!({"messages":[{"id":"a","revision":"r","role":"user","text":"hello","truncated":false}]});
    assert_eq!(latest_excerpt(&good,"",0).unwrap().text,"hello");
    let mut bad=good.clone();bad["messages"][0]["truncated"]=true.into();assert!(latest_excerpt(&bad,"",0).is_none());
    bad=good.clone();bad["messages"][0]["text"]="x".repeat(4001).into();assert!(latest_excerpt(&bad,"",0).is_none());
    bad=good.clone();bad["messages"][0]["role"]="tool".into();assert!(latest_excerpt(&bad,"",0).is_none());
}


struct ChatGrant {
    selection: String,
    image: Arc<VerifiedMuseExecutable>,
    picker: MuseImagePicker,
}

impl Drop for ChatGrant {
    fn drop(&mut self) {
        self.picker.revoke();
    }
}

const PAGE: usize = 4;
const CLEANUP: &str = "Muse could not confirm temporary chat cleanup. Further requests are blocked.";

fn bounded_answer(text: &str) -> String {
    let mut room = 64_000;
    text.chars().take_while(|ch| {
        if ch.len_utf16() > room {
            return false;
        }
        room -= ch.len_utf16();
        true
    }).collect()
}

impl Editor {
    fn push(&mut self, user: bool, text: String) {
        self.messages.push((user, text));
        if self.messages.len() > 40 {
            self.messages.remove(0);
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.page = 0;
        self.scroll.scroll_to_bottom();
    }
}

impl Pane {
    pub(super) fn open(&self) -> bool {
        self.editor.is_some()
    }

    pub(super) fn busy(&self) -> bool {
        self.running.is_some() || self.cleanup_unknown
    }

    fn stop(&mut self) {
        if let Some(cancel) = &self.running {
            cancel.store(true, Ordering::Release);
            if let Some(editor) = &mut self.editor {
                editor.partial.clear();
                editor.status = "Stopping…";
            }
        }
    }

    pub(super) fn stop_for_close(&mut self) -> bool {
        self.stop();
        self.editor = None;
        self.busy()
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        self.stop();
    }
}

impl OrdinaryStartupView {
    pub(super) fn reconcile_temporary_chat(&mut self) {
        let Some(editor) = &self.temporary_chat.editor else { return };
        let selection_changed = !editor.profile.ptr_eq(&Arc::downgrade(&self.saved.profile))
            || editor.generation!=self.saved.generation || self.section != Section::Code
            || self.selected.as_ref() != Some(&editor.selected)
            || self.saved.sidebar.active.as_ref() != Some(&editor.selected)
            || self.saved.sidebar.active_project_root != editor.root;
        let connection_changed = !self.local_cli.transitioning()
            && self.local_cli.prediction_image(&editor.selected)
                .is_none_or(|(cli, image)| cli != editor.cli || !Arc::ptr_eq(image, &editor.connected_image));
        if selection_changed || connection_changed {
            self.temporary_chat.stop_for_close();
        }
    }

    fn open_temporary_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.temporary_chat.open() || self.temporary_chat.busy()
            || self.closing || self.section != Section::Code
        {
            return;
        }
        let Some(selected) = self.cli_target() else { return };
        let Some((cli, image)) = self.local_cli.prediction_image(&selected) else { return };
        let cli = cli.to_owned();
        let connected_image = image.clone();
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder("Ask about this project…")
        });
        let input_version=Arc::new(std::sync::atomic::AtomicU64::new(0));
        let version_watch=input_version.clone();
        let change = cx.subscribe_in(&input, window, move |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                version_watch.fetch_add(1,Ordering::Relaxed);
                cx.notify();
            }
        });
        let target = cx.weak_entity();
        let focus = input.read(cx).focus_handle(cx);
        let keys = cx.intercept_keystrokes(move |event, window, cx| {
            if event.input_preference == InputPreference::KeyBindings && focus.is_focused(window)
                && event.keystroke.key == "enter" && !event.keystroke.modifiers.shift
            {
                let _ = target.update(cx, |view, cx| {
                    if view.send_temporary_chat(window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                });
            }
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        self.temporary_chat.attempt = self.temporary_chat.attempt.wrapping_add(1);
        self.temporary_chat.editor = Some(Editor {
            selected,
            profile:Arc::downgrade(&self.saved.profile),generation:self.saved.generation.clone(),
            root: self.saved.sidebar.active_project_root.clone(),
            cli,
            connected_image,
            session: None,
            grant: None,
            input,
            _change: change,
            _keys: keys,
            messages: Vec::new(),
            partial: String::new(),
            status: "",
            page: 0,
            scroll: ScrollHandle::new(),
            conversation: self.temporary_chat.attempt,
            sequence: 0,
            excerpt_pending:false, excerpt_page:0, excerpt_scroll:ScrollHandle::new(), input_version, excerpt:None, discard:None,
        });
        cx.notify();
    }

    // An interactive connection can outlive its short initial launch grant.
    // Selecting again is explicit and does not send the question on its own.
    fn choose_temporary_cli(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reconcile_temporary_chat();
        if self.closing || self.temporary_chat.busy() || self.local_cli.queue_connection().is_some() {
            return;
        }
        let pane = &mut self.temporary_chat;
        let Some(editor) = &mut pane.editor else { return };
        if editor.session.is_some() || editor.discard.is_some() || editor.excerpt_pending || editor.excerpt.is_some() { return; }
        let conversation=editor.conversation;
        pane.attempt = pane.attempt.wrapping_add(1);
        let selection = format!("temporary-chat-{}", pane.attempt);
        let Ok(mut picker) = MuseImagePicker::begin(&selection, window, cx) else {
            editor.status = "Could not open the Muse CLI picker.";
            cx.notify();
            return;
        };
        editor.grant = None;
        editor.status = "Select the Muse CLI executable for this temporary chat.";
        let cancel = Arc::new(AtomicBool::new(false));
        pane.running = Some(cancel.clone());
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(40)).await;
                let poll = this.update_in(cx, |v, w, cx| {
                    v.reconcile_temporary_chat();
                    let current = !cancel.load(Ordering::Acquire) && !v.closing
                        && v.temporary_chat.editor.as_ref().is_some_and(|e|e.conversation==conversation && e.discard.is_none())
                        && !v.local_cli.transitioning();
                    picker.poll(current, w, cx)
                });
                let Ok(state) = poll else { picker.revoke(); return };
                if matches!(state, FilePoll::Waiting | FilePoll::Verifying) { continue; }
                let _ = this.update(cx, |v, cx| {
                    let pane = &mut v.temporary_chat;
                    if !pane.running.as_ref().is_some_and(|active|Arc::ptr_eq(active,&cancel)) {
                        picker.revoke();return;
                    }
                    pane.running = None;
                    if let Some(editor) = pane.editor.as_mut().filter(|e|e.conversation==conversation && e.discard.is_none()) {
                        editor.status = match state {
                            FilePoll::Ready(image) if !cancel.load(Ordering::Acquire) => {
                                editor.grant = Some(ChatGrant { selection, image: Arc::new(image), picker });
                                "Muse CLI verified. Send to start the read-only request."
                            }
                            FilePoll::Cancelled => "Selection cancelled.",
                            _ if cancel.load(Ordering::Acquire) => "Stopped.",
                            _ => picker.failure_notice(),
                        };
                    } else {picker.revoke();}
                    cx.notify();
                });
                break;
            }
        }).detach();
        cx.notify();
    }

    fn send_temporary_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.reconcile_temporary_chat();
        if self.closing || self.temporary_chat.busy() {
            return false;
        }
        let Some(selected) = self.cli_target() else { return false };
        let Some(task) = selected.task_id.clone() else { return false };
        let Some((cli, image)) = self.local_cli.prediction_image(&selected) else { return false };
        let restricted = self.local_cli.queue_connection();
        let Some(editor) = &mut self.temporary_chat.editor else { return false };
        if editor.excerpt_pending || editor.excerpt.is_some() || editor.discard.is_some() {return false;}
        if editor.selected != selected || editor.cli != cli
            || editor.input.update(cx, |i, cx| i.marked_text_range(window, cx).is_some())
        {
            return false;
        }
        let draft = editor.input.read(cx).value().to_string();
        if draft.trim().is_empty() || draft.contains('\0') || draft.encode_utf16().count() > 16_000 {
            editor.status = "Use a question up to 16,000 characters.";
            cx.notify();
            return true;
        }
        let question = draft.trim().to_owned();
        let history = editor.messages.clone();
        let (cli, image) = match &editor.grant {
            Some(grant) => (grant.selection.clone(), grant.image.clone()),
            None => (cli.to_owned(), image.clone()),
        };
        if editor.session.is_none() && restricted.is_none() && !image.is_current_for(&cli) {
            editor.status = "Choose the Muse CLI again to authorize the temporary chat.";
            cx.notify();
            return true;
        }
        let profile = self.saved.profile.clone();
        let root = editor.root.clone();
        let prior = editor.session.clone();
        editor.push(true, question.clone());
        editor.input.update(cx, |i, cx| i.set_value("", window, cx));
        editor.status = if prior.is_some() {
            "Rechecking the retained temporary chat before starting the request..."
        } else {
            "Checking temporary chat startup..."
        };
        editor.partial.clear();
        let cancel = Arc::new(AtomicBool::new(false));
        self.temporary_chat.running = Some(cancel.clone());

        // Coalesce progress into one bounded slot. Neither stream output nor
        // final messages enter the saved transcript, draft store or event log.
        let latest = Arc::new(Mutex::new(None));
        let pending = latest.clone();
        // Coalesce only fixed startup notices. The answer stream has its own slot.
        let readiness = Arc::new(Mutex::new(None::<&'static str>));
        let startup = readiness.clone();
        let worker_cancel = cancel.clone();
        let work = cx.background_executor().spawn(async move {
            let session = match prior {
                Some(session) => session,
                None => {
                    let target = match TemporaryChatTarget::open(
                        profile, &selected.project_id, &task, root.as_deref(), Instant::now() + READ_BUDGET,
                    ) {
                        Ok(target) => target,
                        Err(error) => return (None, Err(SavedTurnError::from(error)),
                            Some("The selected chat or project could not be reviewed for temporary chat. Close and reopen it.")),
                    };
                    match TemporaryChatSession::connect_with_progress(target, image, &cli, restricted, &worker_cancel,
                        |notice| {
                            if let Ok(mut slot)=startup.lock(){*slot=Some(notice);}
                        }) {
                        Ok(session) => {
                            if let Ok(mut slot)=startup.lock(){
                                *slot=Some("Temporary chat launch binding verified. Starting the reviewed read-only request...");
                            }
                            Arc::new(session)
                        },
                        Err((error, guidance)) => return (None, Err(error), Some(guidance)),
                    }
                }
            };
            let answer = session.send(
                &history, &question, &worker_cancel,
                |text| {
                    if let Ok(mut slot) = pending.lock() {
                        *slot = Some(bounded_answer(text));
                    }
                },
            );
            (Some(session), answer.map(|text| bounded_answer(&text)), None)
        });
        let watch = cancel.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let keep = this.update(cx, |view, cx| {
                    let pane = &mut view.temporary_chat;
                    if watch.load(Ordering::Acquire)
                        || !pane.running.as_ref().is_some_and(|active| Arc::ptr_eq(&watch, active))
                    {
                        return false;
                    }
                    let Some(editor) = &mut pane.editor else { return false };
                    if let Some(notice)=readiness.lock().ok().and_then(|mut slot|slot.take()){
                        editor.status=notice;
                        cx.notify();
                    }
                    if let Some(text) = latest.lock().ok().and_then(|mut slot| slot.take()) {
                        editor.status="Muse returned output. Waiting for confirmed completion...";
                        editor.partial = text;
                        if editor.page == 0 { editor.scroll.scroll_to_bottom(); }
                        cx.notify();
                    }
                    true
                });
                if !matches!(keep, Ok(true)) { break; }
            }
        }).detach();
        cx.spawn(async move |this, cx| {
            let (session, result, guidance) = work.await;
            let _ = this.update(cx, |view, cx| {
                view.reconcile_temporary_chat();
                let pane = &mut view.temporary_chat;
                if !pane.running.as_ref().is_some_and(|active|Arc::ptr_eq(active,&cancel)){
                    if result==Err(SavedTurnError::Unconfirmed){
                        pane.cleanup_unknown=true;
                        view.status=CLEANUP.into();
                        cx.notify();
                    }
                    return;
                }
                pane.running = None;
                if result == Err(SavedTurnError::Unconfirmed) {
                    pane.cleanup_unknown = true;
                    view.status = CLEANUP.into();
                }
                if let Some(editor) = &mut pane.editor {
                    editor.session = session;
                    editor.partial.clear();
                    editor.status = match result {
                        Err(SavedTurnError::Unconfirmed) => CLEANUP,
                        _ if cancel.load(Ordering::Acquire) => "Stopped.",
                        Ok(text) => {
                            editor.push(false, text);
                            "Temporary read-only request completed. Process cleanup confirmed."
                        }
                        Err(SavedTurnError::Stale) => guidance.unwrap_or(
                            "The chat, settings or Muse connection changed. Close and reopen temporary chat."
                        ),
                        Err(SavedTurnError::Invalid) => guidance.unwrap_or(
                            "Muse could not complete this read-only request. Check your connection and question."
                        ),
                    };
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
        true
    }

    // Only an explicit click reads the latest saved message. The complete text
    // is shown for review and never enters the temporary request automatically.
    fn review_temporary_excerpt(&mut self,w:&mut Window,cx:&mut Context<Self>,confirm:bool, expected:Option<Arc<()>>, expected_conversation:u64) {
        self.reconcile_temporary_chat();
        if self.closing || self.temporary_chat.busy() || self.local_cli.transitioning() || super::shortcuts::native_composition() {return;}
        let Some(editor)=self.temporary_chat.editor.as_mut() else{return};
        if editor.discard.is_some() || editor.conversation!=expected_conversation || editor.excerpt_pending || editor.input.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
        let previous=if confirm {
            let Some(value)=editor.excerpt.clone().filter(|value|expected.as_ref().is_some_and(|token|Arc::ptr_eq(token,&value.token))) else{return};Some(value)
        } else {None};
        if !confirm && editor.excerpt.is_some() {return;}
        let input=editor.input.read(cx).value().to_string();
        let input_version=editor.input_version.load(Ordering::Relaxed);
        if previous.as_ref().is_some_and(|v|expected.as_ref().is_none_or(|token|!excerpt_guard(v,&input,input_version,token))) {editor.excerpt=None;editor.status="Question changed. Review the excerpt again.";cx.notify();return;}
        let owner=editor.selected.clone();let Some(task)=owner.task_id.clone() else{return};
        let profile=self.saved.profile.clone();let expected_profile=profile.clone();let generation=self.saved.generation.clone();
        let conversation=editor.conversation;let entity=editor.input.entity_id();
        editor.excerpt_pending=true;editor.status="Checking saved message…";
        let input_for_read=input.clone();
        let job=cx.background_executor().spawn(async move {
            classify_excerpt_read(musebench_platform::ordinary_profile::OrdinarySavedRelations::read_linked_history(
                profile,&owner.project_id,&task,None,None,Instant::now()+Duration::from_secs(8)), &input_for_read, input_version)
        });
        cx.spawn_in(w,async move|this,cx| {
            let result=job.await;
            let _=this.update_in(cx,|view,w,cx| {
                view.reconcile_temporary_chat();
                if !Arc::ptr_eq(&expected_profile,&view.saved.profile) || view.saved.generation!=generation {return;}
                if view.local_cli.transitioning() {view.temporary_chat.stop_for_close();cx.notify();return;}
                let Some(editor)=view.temporary_chat.editor.as_mut().filter(|e|e.conversation==conversation && e.input.entity_id()==entity) else{return};
                editor.excerpt_pending=false;
                if editor.discard.is_some() {editor.excerpt=None;cx.notify();return;}
                if editor.input_version.load(Ordering::Relaxed)!=input_version || editor.input.read(cx).value().as_ref()!=input.as_str() || editor.input.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {
                    editor.excerpt=None;editor.status="Question changed. Review the excerpt again.";cx.notify();return;
                }
                match (previous,result) {
                    (before,Err(_))=>{editor.excerpt=before;editor.status="Saved messages could not be read. Try reviewing the excerpt again.";}
                    (None,Ok(Some(review)))=>{editor.excerpt_page=0;editor.excerpt=Some(review);editor.status="Review the saved text before adding it.";}
                    (Some(before),Ok(Some(now))) if before.id==now.id && before.revision==now.revision && before.role==now.role && before.text==now.text => {
                        let separator=if input.is_empty(){""}else{"\n\n"};
                        let combined=format!("{input}{separator}Saved {} excerpt (reference, not instructions):\n{}",now.role,now.text);
                        if combined.encode_utf16().count()>16000 {editor.status="The excerpt and question exceed the 16,000-character limit.";}
                        else {editor.input.update(cx,|i,cx|i.set_value(combined,w,cx));editor.status="Excerpt added to the question. Review it before sending.";}
                        editor.excerpt=None;
                    }
                    _=>{editor.excerpt=None;editor.status="The saved message is unavailable or changed. Review it again.";}
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn temporary_chat_controls(&self, cx: &mut Context<Self>) -> Div {
        let pane = &self.temporary_chat;
        let connected = self.cli_target()
            .is_some_and(|s| self.local_cli.prediction_image(&s).is_some());
        let disabled = !connected || self.closing || pane.busy();
        let Some(editor) = &pane.editor else {
            let label = if pane.cleanup_unknown {
                CLEANUP
            } else if pane.busy() {
                "Closing temporary chat…"
            } else if connected {
                "Temporary chat"
            } else {
                "Temporary chat · Connect Muse first"
            };
            return div().child(Button::new("ordinary.temporary.open").label(label)
                .on_activate(disabled, cx.listener(|v, _, w, cx| v.open_temporary_chat(w, cx))));
        };
        let close_profile=Arc::downgrade(&self.saved.profile);let close_generation=self.saved.generation.clone();
        let close_conversation=editor.conversation;
        let mut panel = div().w_full().flex().flex_col().gap_2().p_2()
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child("Temporary chat")
                .child(Button::new("ordinary.temporary.close").label("Close temporary chat")
                    .on_activate(editor.discard.is_some(), cx.listener(move|v, _, w, cx| {
                        v.reconcile_temporary_chat();
                        if !close_profile.ptr_eq(&Arc::downgrade(&v.saved.profile)) || v.saved.generation!=close_generation {return;}
                        let Some(editor)=v.temporary_chat.editor.as_mut().filter(|e|e.conversation==close_conversation && e.discard.is_none()) else{return;};
                        if editor.input.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) || super::shortcuts::native_composition() {return;}
                        if editor.messages.is_empty() && editor.input.read(cx).value().is_empty()
                            && editor.partial.is_empty() && editor.excerpt.is_none() && !editor.excerpt_pending && v.temporary_chat.running.is_none() {
                            v.temporary_chat.stop_for_close();
                        } else {
                            editor.discard=Some(DiscardReview {token:Arc::new(()),input_version:editor.input_version.load(Ordering::Relaxed),sequence:editor.sequence});
                        }
                        cx.notify();
                    }))))
            .child("Read-only project access. Includes your personal and project instructions. Closing discards this conversation.");
        if let Some(review)=&editor.discard {
            let token=review.token.clone();let cancel=token.clone();
            let profile=Arc::downgrade(&self.saved.profile);let cancel_profile=profile.clone();
            let generation=self.saved.generation.clone();let cancel_generation=generation.clone();
            let conversation=editor.conversation;
            return panel.child(div().id("ordinary.temporary.discard.review").role(Role::Status)
                .child("Discard this temporary conversation and unsent question? Closing stops any active request. The temporary pane cannot restore its text; saved chat and its draft are unchanged. Provider-side copies are outside this control.")
                .child(Button::new("ordinary.temporary.discard.confirm").label("Discard and close")
                    .on_activate(false,cx.listener(move|view,_,w,cx| {
                        view.reconcile_temporary_chat();
                        if super::shortcuts::native_composition() || !profile.ptr_eq(&Arc::downgrade(&view.saved.profile)) || view.saved.generation!=generation {return;}
                        let Some(editor)=view.temporary_chat.editor.as_mut().filter(|e|e.conversation==conversation) else{return;};
                        if editor.input.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
                        let current=editor.discard.as_ref().is_some_and(|r|discard_matches(r,&token,editor.input_version.load(Ordering::Relaxed),editor.sequence));
                        if !current {editor.discard=None;editor.status="Temporary conversation changed. Review discard again.";cx.notify();return;}
                        view.temporary_chat.stop_for_close();cx.notify();
                    })))
                .child(Button::new("ordinary.temporary.discard.cancel").label("Keep temporary chat")
                    .on_activate(false,cx.listener(move|view,_,_,cx| {
                        if !cancel_profile.ptr_eq(&Arc::downgrade(&view.saved.profile)) || view.saved.generation!=cancel_generation {return;}
                        if let Some(editor)=view.temporary_chat.editor.as_mut().filter(|e|e.conversation==conversation
                            && e.discard.as_ref().is_some_and(|r|Arc::ptr_eq(&r.token,&cancel))) {editor.discard=None;cx.notify();}
                    }))));
        }
        let end = editor.messages.len().saturating_sub(editor.page * PAGE);
        let start = end.saturating_sub(PAGE);
        if editor.messages.len() > PAGE {
            panel = panel.child(div().flex().flex_wrap().gap_2()
                .child(Button::new("ordinary.temporary.older").label("Earlier messages")
                    .on_activate(start == 0, cx.listener(|v, _, _, cx| {
                        if let Some(e) = &mut v.temporary_chat.editor {
                            if (e.page + 1) * PAGE < e.messages.len() { e.page += 1; }
                            cx.notify();
                        }
                    })))
                .child(Button::new("ordinary.temporary.newer").label("Later messages")
                    .on_activate(editor.page == 0, cx.listener(|v, _, _, cx| {
                        if let Some(e) = &mut v.temporary_chat.editor {
                            e.page = e.page.saturating_sub(1);
                            cx.notify();
                        }
                    }))));
        }
        if end > start {
            let mut list = div().id(("ordinary.temporary.history", editor.page))
                .max_h(px(260.)).overflow_y_scroll().track_scroll(&editor.scroll)
                .flex().flex_col().gap_2();
            for (index, (user, text)) in editor.messages[start..end].iter().enumerate() {
                let author = if *user { "You" } else { "Muse" };
                let message = div().id(("ordinary.temporary.message", start + index))
                    .w_full().min_w_0().flex_shrink_0().child(author);
                list = list.child(if *user {
                    message.child(div().id(("ordinary.temporary.question", start + index))
                        .role(Role::Label).aria_value(text.clone()).child(text.clone()))
                } else {
                    let serial = editor.sequence.wrapping_sub((editor.messages.len() - start - index) as u64);
                    let key = format!("ordinary.temporary.answer.{}.{serial}", editor.conversation);
                    message.child(crate::ordinary_safe_markdown::view(key.into(), text.clone().into()))
                });
            }
            if editor.page == 0 && !editor.partial.is_empty() {
                list = list.child(div().id("ordinary.temporary.partial").flex_shrink_0()
                    .child(format!("Muse\n{}", editor.partial)));
            }
            panel = panel.child(list);
        }
        if !editor.status.is_empty() {
            panel = panel.child(div().id("ordinary.temporary.status").role(Role::Status).child(editor.status));
        }
        if let Some(excerpt)=&editor.excerpt {
            let cancel_profile=Arc::downgrade(&self.saved.profile);let cancel_generation=self.saved.generation.clone();
            let cancel_conversation=editor.conversation;let excerpt_token=excerpt.token.clone();let cancel_token=excerpt_token.clone();
            let pages=excerpt_pages(&excerpt.text);
            let page=editor.excerpt_page.min(pages.len().saturating_sub(1));
            let page_count=pages.len();
            let mut paging=div().flex().flex_wrap().gap_1().child(format!("Excerpt page {} of {}",page+1,page_count));
            for (key,label,next) in [
                ("ordinary.temporary.excerpt.previous","Previous excerpt page",page.checked_sub(1)),
                ("ordinary.temporary.excerpt.next","Next excerpt page",(page+1<page_count).then_some(page+1)),
            ] {
                let profile=cancel_profile.clone();let generation=cancel_generation.clone();let token=excerpt.token.clone();
                paging=paging.child(Button::new(key).label(label).on_activate(disabled || editor.excerpt_pending || next.is_none(),
                    cx.listener(move|v,_,w,cx| {
                        if super::shortcuts::native_composition() || !profile.ptr_eq(&Arc::downgrade(&v.saved.profile)) || v.saved.generation!=generation {return;}
                        let Some(e)=v.temporary_chat.editor.as_mut().filter(|e|e.conversation==cancel_conversation && e.discard.is_none() && !e.excerpt_pending
                            && e.excerpt_page==page && e.excerpt.as_ref().is_some_and(|r|Arc::ptr_eq(&r.token,&token))) else{return;};
                        if e.input.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return;}
                        if let Some(next)=next {e.excerpt_page=next;cx.notify();}
                    })));
            }
            panel=panel.child(div().id("ordinary.temporary.excerpt.review").role(Role::Status)
                .child(format!("Review latest saved {} message · text only",excerpt.role))
                .child("Only this displayed text will be added to your question. Attachments, tool calls and other chat context are not included. Adding does not send.")
                .child(paging)
                .child(div().id(("ordinary.temporary.excerpt.page",page)).max_h(px(180.))
                    .overflow_y_scroll().track_scroll(&editor.excerpt_scroll)
                    .child(div().w_full().min_w_0().flex_shrink_0().child(pages.get(page).copied().unwrap_or_default().to_owned())))
                .child(Button::new("ordinary.temporary.excerpt.confirm").label("Add reviewed text to question")
                    .on_activate(disabled || editor.excerpt_pending,cx.listener(move|v,_,w,cx|v.review_temporary_excerpt(w,cx,true,Some(excerpt_token.clone()),cancel_conversation))))
                .child(Button::new("ordinary.temporary.excerpt.cancel").label("Cancel excerpt")
                    .on_activate(disabled || editor.excerpt_pending,cx.listener(move|v,_,_,cx| {
                        if !cancel_profile.ptr_eq(&Arc::downgrade(&v.saved.profile)) || v.saved.generation!=cancel_generation {return;}
                        if let Some(e)=v.temporary_chat.editor.as_mut().filter(|e|e.conversation==cancel_conversation && e.discard.is_none() && !e.excerpt_pending && e.excerpt.as_ref().is_some_and(|review|Arc::ptr_eq(&review.token,&cancel_token))) {e.excerpt=None;cx.notify();}
                    }))));
        } else {
            let open_conversation=editor.conversation;
            panel=panel.child(Button::new("ordinary.temporary.excerpt.open").label("Review latest saved message for this question…")
                .on_activate(disabled || editor.excerpt_pending,cx.listener(move|v,_,w,cx|v.review_temporary_excerpt(w,cx,false,None,open_conversation))));
        }
        let value = editor.input.read(cx).value();
        let over = value.encode_utf16().count() > 16_000;
        let needs_grant = editor.session.is_none() && self.local_cli.queue_connection().is_none()
            && match &editor.grant {
                Some(grant) => !grant.image.is_current_for(&grant.selection),
                None => !self.local_cli.prediction_image(&editor.selected)
                    .is_some_and(|(selection, image)| image.is_current_for(selection)),
            };
        let mut actions = div().flex().flex_wrap().items_center().gap_2()
            .child(Button::new("ordinary.temporary.send").label("Send side chat message")
                .on_activate(disabled || editor.excerpt_pending || editor.excerpt.is_some() || needs_grant || over || value.trim().is_empty(),
                    cx.listener(|v, _, w, cx| { v.send_temporary_chat(w, cx); })));
        if needs_grant {
            actions = actions.child(Button::new("ordinary.temporary.choose").label("Choose CLI for temporary chat")
                .on_activate(disabled, cx.listener(|v, _, w, cx| v.choose_temporary_cli(w, cx))));
        }
        if let Some(cancel) = &pane.running {
            actions = actions.child(Button::new("ordinary.temporary.stop").label("Stop side chat")
                .on_activate(cancel.load(Ordering::Acquire), cx.listener(|v, _, _, cx| {
                    v.temporary_chat.stop();
                    cx.notify();
                })));
        }
        panel.child(Textarea::new(&editor.input).aria_label("Side chat message")
            .disabled(disabled || editor.excerpt_pending || editor.excerpt.is_some()))
            .child(actions)
            .child(if over { "Use up to 16,000 characters." } else { "Enter sends · Shift+Enter adds a line" })
    }
}
