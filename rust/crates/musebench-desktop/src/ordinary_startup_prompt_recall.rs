//! Text-only review. Keep one extra page independent of the timeline and draft.
use super::*;
use gpui_kit::component::Selectable;

pub(super) struct Recall {
    owner: Selection,
    profile: Arc<OrdinaryProfile>,
    workspace_generation: String,
    generation: Option<String>,
    input: Entity<InputState>,
    _change: Subscription,
    index: usize,
    notice: &'static str,
    earlier: Option<PromptPage>,
    complete: Option<Preview>,
    pending: bool,
    saved_scope: bool,
    saved_result: Option<SavedPromptResult>,
    saved_query: String,
    version: u64,
}

#[derive(Deserialize)]
struct PromptPage {
    messages: Vec<Message>,
    before: Option<String>,
}

impl PromptPage {
    fn checked(mut self, cursor: &str) -> Option<Self> {
        if self.before.as_deref() == Some(cursor)
            || self.messages.iter().any(|m| m.id == cursor)
        {
            return None;
        }
        self.messages.retain(|m| m.recall_candidate_units().is_some());
        Some(self)
    }
}

#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all="camelCase")]
struct SavedPromptHit {
    id:String,
    revision:String,
    units:usize,
    excerpt:String,
    excerpt_shortened:bool,
}

#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all="camelCase")]
struct SavedPromptResult {
    source_revision:String,
    coverage:String,
    index:usize,
    total:usize,
    hit:Option<SavedPromptHit>,
}

impl SavedPromptResult {
    fn checked(self,index:usize,source:Option<&str>)->Option<Self> {
        (self.index==index && self.total<=25_000
            && self.source_revision.len()==64 && self.source_revision.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && source.is_none_or(|expected|expected==self.source_revision)
            && matches!(self.coverage.as_str(),"app-received"|"retained-legacy")
            && if self.total==0 {self.index==0 && self.hit.is_none()}
                else {self.index<self.total && self.hit.as_ref().is_some_and(|hit|
                    !hit.id.is_empty() && hit.id.len()<=800 && hit.revision.len()==64
                    && (1..=16_000).contains(&hit.units) && !hit.excerpt.is_empty()
                    && hit.excerpt.encode_utf16().count()<=1102 && !hit.excerpt.contains('\0'))})
            .then_some(self)
    }
}

#[derive(Clone, PartialEq)]
struct Preview {
    id: String,
    revision: String,
    units: usize,
    text: Option<String>,
}
impl Preview {
    fn matches_row(&self, row: &Message) -> bool {
        self.id == row.id && self.revision == row.response_revision()
            && row.recall_candidate_units() == Some(self.units)
    }
}

fn matches<'a>(messages: &'a [Message], query: &str, complete: Option<&Preview>) -> Vec<&'a Message> {
    let needle = query.trim().to_lowercase();
    messages
        .iter()
        .rev()
        .filter(|m| {
            m.recall_candidate_units().is_some()
                && (needle.is_empty() || complete.filter(|p| p.matches_row(m))
                    .and_then(|p| p.text.as_deref())
                    .or_else(|| m.recall_text())
                    .unwrap_or_else(|| m.loaded_body()).to_lowercase().contains(&needle))
        })
        .collect()
}

fn recall_step(index: usize, total: usize, backwards: bool) -> Option<usize> {
    if total == 0 || index >= total { return None; }
    Some(if backwards { index.checked_sub(1).unwrap_or(total - 1) } else { (index + 1) % total })
}

impl Recall {
    fn preview(&self, messages: &[Message], cx: &App) -> Option<(Preview, usize, usize)> {
        if self.saved_scope {
            if self.input.read(cx).value().trim()!=self.saved_query{return None;}
            let result=self.saved_result.as_ref()?;
            let hit=result.hit.as_ref()?;
            let text=self.complete.as_ref().filter(|preview|preview.id==hit.id
                && preview.revision==hit.revision && preview.units==hit.units)
                .and_then(|preview|preview.text.clone());
            return Some((Preview{id:hit.id.clone(),revision:hit.revision.clone(),units:hit.units,text},result.index,result.total));
        }
        let messages = self.earlier.as_ref().map_or(messages, |p| p.messages.as_slice());
        let rows = matches(messages, self.input.read(cx).value().as_ref(), self.complete.as_ref());
        let index = self.index.min(rows.len().checked_sub(1)?);
        let row = rows[index];
        Some((
            Preview {
                id: row.id.clone(),
                revision: row.response_revision().to_owned(),
                units: row.recall_candidate_units()?,
                text: self.complete.as_ref().filter(|p| p.matches_row(row))
                    .and_then(|p| p.text.clone()).or_else(|| row.recall_text().map(str::to_owned)),
            },
            index,
            rows.len(),
        ))
    }

    pub(super) fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.input
            .update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
    }
}

impl OrdinaryStartupView {
    fn recall_generation(&self) -> Option<String> {
        self.local_cli
            .history_peer()
            .map(|(peer, _)| peer.opened().command_id.clone())
    }

    fn recall_allowed(&self) -> bool {
        self.section == Section::Code
            && !self.closing
            && !self.opening
            && !self.gallery.open()
            && !self.plan.open()
            && !self.workspace_tools_open()
            && !self.session_browser_open()
            && !self.organizing()
            && self.document_viewer.is_none()
            && self.feedback.is_none()
            && !self.history_tools.share_private()
            && !self.history_tools.dataset_private()
    }

    pub(super) fn recall_current(&self) -> bool {
        self.history_tools.recall.as_ref().is_some_and(|r| {
            self.recall_allowed()
                && self.history_owner().as_ref() == Some(&r.owner)
                && Arc::ptr_eq(&r.profile,&self.saved.profile)
                && self.saved.generation == r.workspace_generation
                && self.recall_generation() == r.generation
        })
    }

    pub(in crate::ordinary_startup_view) fn show_prompt_recall(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(owner) = self.history_owner() else {
            return false;
        };
        if !self.recall_allowed()
            || self.composer.composing(w, cx)
            || self
                .history_tools
                .input
                .update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
        {
            return false;
        }
        if self.recall_current() {
            if let Some(r) = &self.history_tools.recall {
                r.input.update(cx, |i, cx| i.focus(w, cx));
                return true;
            }
        }
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Search prompts")
                .validate(|s, _| s.encode_utf16().count() <= 500)
        });
        let change = cx.subscribe_in(&input, w, |this, field, e, w, cx| {
            if matches!(e, InputEvent::Change) {
                if let Some(r) = this
                    .history_tools
                    .recall
                    .as_mut()
                    .filter(|r| &r.input == field)
                {
                    r.index = 0;
                    r.notice = "";
                    if r.saved_scope {
                        r.saved_result=None;
                        r.saved_query.clear();
                        r.complete=None;
                        r.version=r.version.wrapping_add(1);
                    }
                    cx.notify();
                }
            } else if let InputEvent::PressEnter { secondary: false, shift } = e {
                if !this.recall_current() { return; }
                let Some(r) = this.history_tools.recall.as_ref().filter(|r| &r.input == field && !r.pending && !r.composing(w,cx)) else { return; };
                if r.saved_scope {
                    let current = r.input.read(cx).value().trim() == r.saved_query;
                    if current {
                        if let Some(result) = r.saved_result.as_ref() {
                            if let Some(index) = recall_step(result.index, result.total, *shift) {
                                let expected = (r.version, result.source_revision.clone(), result.index, result.total);
                                this.search_saved_recall(field.clone(), Some(expected), index, w, cx);
                            }
                            return;
                        }
                    }
                    if !*shift { this.search_saved_recall(field.clone(), None, 0, w, cx); }
                } else {
                    let Some((_, index, total)) = r.preview(&this.messages, cx) else { return; };
                    let Some(next) = recall_step(index, total, *shift) else { return; };
                    if let Some(r) = this.history_tools.recall.as_mut() {
                        r.index = next;
                        r.complete = None;
                        r.notice = "";
                        cx.notify();
                    }
                }
            }
        });
        if !self.history_tools.visible {
            self.history_tools.restore_focus = w.focused(cx).as_ref().map(FocusHandle::downgrade);
        }
        self.reset_loaded_match();
        self.history_tools.pending_scan = None;
        self.history_tools.visible = false;
        self.app_control.suspend_document_frame();
        self.history_tools.recall = Some(Recall {
            owner,
            profile:self.saved.profile.clone(),
            workspace_generation: self.saved.generation.clone(),
            generation: self.recall_generation(),
            earlier: None,
            complete: None,
            pending: false,
            saved_scope:true,
            saved_result:None,
            saved_query:String::new(),
            version:0,
            input: input.clone(),
            _change: change,
            index: 0,
            notice: "",
        });
        input.update(cx, |i, cx| i.focus(w, cx));
        cx.notify();
        true
    }

    pub(super) fn close_recall(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self
            .history_tools
            .recall
            .as_ref()
            .is_some_and(|r| r.composing(w, cx))
        {
            return false;
        }
        self.history_tools.recall = None;
        let previous = self
            .history_tools
            .restore_focus
            .take()
            .as_ref()
            .and_then(WeakFocusHandle::upgrade);
        previous
            .as_ref()
            .unwrap_or(&self.keyboard.history)
            .focus(w, cx);
        cx.notify();
        true
    }

    fn set_recall_scope(&mut self,field:&Entity<InputState>,saved:bool,w:&mut Window,cx:&mut Context<Self>) {
        if !self.recall_current() || self.busy() || !w.is_visible() || !w.is_window_active(){return;}
        let Some(recall)=self.history_tools.recall.as_mut().filter(|r|&r.input==field && !r.pending
            && r.saved_scope!=saved && !r.composing(w,cx)) else{return;};
        recall.saved_scope=saved;
        recall.saved_result=None;
        recall.saved_query.clear();
        recall.complete=None;
        recall.index=0;
        recall.notice="";
        recall.version=recall.version.wrapping_add(1);
        field.update(cx,|input,cx|input.focus(w,cx));
        cx.notify();
    }

    fn search_saved_recall(
        &mut self,field:Entity<InputState>,expected:Option<(u64,String,usize,usize)>,index:usize,
        w:&mut Window,cx:&mut Context<Self>,
    ) {
        if self.busy() || !w.is_visible() || !w.is_window_active() || !self.recall_current(){return;}
        let Some(r)=self.history_tools.recall.as_ref() else{return;};
        if r.input!=field || !r.saved_scope || r.pending || r.composing(w,cx){return;}
        let source=if let Some((version,source,index_before,total))=expected{
            if r.version!=version || !r.saved_result.as_ref().is_some_and(|result|
                result.source_revision==source && result.index==index_before && result.total==total)
                || r.input.read(cx).value().trim()!=r.saved_query || index>=total {return;}
            Some(source)
        } else {
            if index!=0{return;}
            None
        };
        let query=field.read(cx).value().trim().to_owned();
        if query.contains('\0') || query.encode_utf16().count()>500 {
            if let Some(r)=&mut self.history_tools.recall{r.notice="Search text is invalid or too long.";}
            cx.notify();
            return;
        }
        let owner=r.owner.clone();
        let profile=r.profile.clone();
        let Some(task)=owner.task_id else{return;};
        let version=r.version;
        let worker_profile=profile.clone();
        let worker_query=query.clone();
        let worker_source=source.clone();
        if let Some(r)=&mut self.history_tools.recall {
            r.pending=true;
            r.complete=None;
            if source.is_none(){r.saved_result=None;r.saved_query.clear();}
            r.notice="";
        }
        self.app_control.suspend_document_frame();
        let job=cx.background_executor().spawn(async move{
            let result=OrdinaryWorker::search_saved_prompts(worker_profile,&owner.project_id,&task,&worker_query,index,
                worker_source.as_deref(),Instant::now()+Duration::from_secs(8)).ok()??;
            serde_json::from_value::<SavedPromptResult>(result).ok()?.checked(index,worker_source.as_deref())
        });
        cx.spawn_in(w,async move|view,cx|{
            let result=job.await;
            let _=view.update_in(cx,|view,w,cx|{
                if !view.recall_current() || !Arc::ptr_eq(&profile,&view.saved.profile){return;}
                let Some(r)=view.history_tools.recall.as_mut().filter(|r|r.input==field && r.pending) else{return;};
                r.pending=false;
                if !w.is_visible() || !r.saved_scope || r.version!=version || r.input.read(cx).value().trim()!=query {
                    r.saved_result=None;r.saved_query.clear();r.complete=None;
                    r.notice="The search changed. Search saved prompts again.";
                } else if let Some(result)=result {
                    view.app_control.suspend_document_frame();
                    r.saved_result=Some(result);
                    r.saved_query=query;
                    r.version=r.version.wrapping_add(1);
                    r.notice="";
                } else {
                    r.saved_result=None;
                    r.saved_query.clear();
                    r.notice="Saved prompts changed, could not be verified or exceed the search limits. Search again.";
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn use_recall(
        &mut self,
        field: &Entity<InputState>,
        preview: &Preview,
        insert: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = &self.history_tools.recall else {
            return;
        };
        if r.pending || !self.recall_current()
            || &r.input != field
            || r.composing(w, cx)
            || !r
                .preview(&self.messages, cx)
                .is_some_and(|(current, _, _)| current == *preview)
        {
            return;
        }
        let Some(text) = preview.text.as_ref() else { return };
        if r.saved_scope {
            self.use_saved_recall(field.clone(),preview.clone(),insert,w,cx);
            return;
        }
        let notice = if insert {
            if self.insert_recalled_prompt(text.clone(), w, cx) {
                self.history_tools.recall = None;
                self.history_tools.restore_focus = None;
                cx.notify();
                return;
            }
            "Draft unavailable. Copy the prompt or try again."
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            "Copied prompt text."
        };
        if let Some(r) = &mut self.history_tools.recall {
            r.notice = notice;
        }
        cx.notify();
    }

    fn use_saved_recall(&mut self,field:Entity<InputState>,expected:Preview,insert:bool,w:&mut Window,cx:&mut Context<Self>) {
        if self.busy() || !w.is_visible() || !w.is_window_active() || !self.recall_current()
            || insert && !self.can_recall_prompt(cx){return;}
        let Some(r)=self.history_tools.recall.as_ref().filter(|r|r.input==field && r.saved_scope
            && !r.pending && !r.composing(w,cx)
            && r.preview(&self.messages,cx).is_some_and(|(preview,_,_)|preview==expected)) else{return;};
        let profile=r.profile.clone();
        let owner=r.owner.clone();
        let Some(task)=owner.task_id else{return;};
        let version=r.version;
        let query=r.saved_query.clone();
        let request=expected.clone();
        let source=profile.clone();
        if let Some(r)=&mut self.history_tools.recall{r.pending=true;r.notice="";}
        let job=cx.background_executor().spawn(async move{
            let body=OrdinaryWorker::read_complete_saved_message(source,&owner.project_id,&task,
                &request.id,&request.revision,"user",Instant::now()+READ_BUDGET).ok()??;
            let matches=musebench_core::history_find::LiteralQuery::new(&query)?.contains(&body);
            (matches && request.text.as_deref()==Some(body.as_str())
                && body.encode_utf16().count()==request.units && !body.contains('\0') && !body.trim().is_empty()).then_some(body)
        });
        cx.spawn_in(w,async move|view,cx|{
            let body=job.await;
            let _=view.update_in(cx,|view,w,cx|{
                if !view.recall_current() || !Arc::ptr_eq(&profile,&view.saved.profile){return;}
                let Some(recall)=view.history_tools.recall.as_ref().filter(|r|r.input==field && r.pending) else{return;};
                let current=recall.saved_scope && recall.version==version && !recall.composing(w,cx)
                    && recall.preview(&view.messages,cx).is_some_and(|(preview,_,_)|preview==expected)
                    && w.is_visible() && w.is_window_active();
                if let Some(r)=&mut view.history_tools.recall{r.pending=false;}
                let notice=if let Some(body)=body.filter(|_|current){
                    if insert {
                        if view.insert_recalled_prompt(body,w,cx){
                            view.history_tools.recall=None;
                            view.history_tools.restore_focus=None;
                            cx.notify();
                            return;
                        }
                        "Draft unavailable. Review the prompt again or copy its text."
                    } else {
                        cx.write_to_clipboard(ClipboardItem::new_string(body));
                        "Copied verified saved prompt text."
                    }
                } else {
                    "The prompt, search or active window changed. Nothing was copied or inserted."
                };
                if let Some(r)=&mut view.history_tools.recall{r.notice=notice;}
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn load_complete_recall(&mut self, field: Entity<InputState>, expected: Preview, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.history_tools.recall else { return };
        if r.pending || r.input != field || r.composing(w, cx) || self.busy()
            || r.saved_scope && (!w.is_visible() || !w.is_window_active())
            || !self.recall_current() || expected.text.is_some()
            || !r.preview(&self.messages, cx).is_some_and(|(p, _, _)| p == expected)
        { return; }
        let Some(task) = r.owner.task_id.clone() else { return };
        let profile = r.profile.clone();
        let source = profile.clone();
        let project=r.owner.project_id.clone();
        let saved=r.saved_scope;
        let version=r.version;
        let query=r.saved_query.clone();
        let request = expected.clone();
        let Some(r) = &mut self.history_tools.recall else { return };
        r.pending = true;
        let read = cx.background_executor().spawn(async move {
            if saved {
                let body=OrdinaryWorker::read_complete_saved_message(source,&project,&task,
                    &request.id,&request.revision,"user",Instant::now()+READ_BUDGET).ok()??;
                let matches=musebench_core::history_find::LiteralQuery::new(&query)?.contains(&body);
                (matches && body.encode_utf16().count()==request.units && !body.contains('\0')
                    && !body.trim().is_empty()).then_some(body)
            } else {
                reply_actions::recall_prompt(source, &task, &request.id, &request.revision,
                    request.units, Instant::now() + READ_BUDGET)
            }
        });
        cx.spawn_in(w,async move |this, cx| {
            let text = read.await;
            let _ = this.update_in(cx, |view,w,cx| {
                if !view.recall_current() || !Arc::ptr_eq(&profile, &view.saved.profile) { return; }
                let Some(r) = &view.history_tools.recall else { return };
                if r.input != field || !r.pending { return; }
                let current = r.saved_scope==saved && (!saved || r.version==version && w.is_visible())
                    && r.preview(&view.messages, cx).is_some_and(|(p, _, _)| p == expected);
                let Some(r) = &mut view.history_tools.recall else { return };
                r.pending = false;
                if let Some(text) = text.filter(|_| current) {
                    r.complete = Some(Preview { text: Some(text), ..expected });
                    if saved{r.version=r.version.wrapping_add(1);}
                    r.notice = "";
                } else {
                    r.notice = "The complete prompt changed or could not be verified. Try again.";
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn recall_cursor<'a>(&'a self, r: &'a Recall) -> Option<&'a str> {
        match &r.earlier {
            Some(page) => page.before.as_deref(),
            None => self.before.as_deref(),
        }
    }

    fn recall_earlier(&mut self, field: Entity<InputState>, cursor: String, w: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.history_tools.recall else { return };
        if r.pending || r.saved_scope || r.input != field || r.composing(w, cx) || self.busy()
            || !self.recall_current() || self.recall_cursor(r) != Some(cursor.as_str())
        { return; }
        let Some(task) = r.owner.task_id.clone() else { return };
        let profile = self.saved.profile.clone();
        let Some(r) = &mut self.history_tools.recall else { return };
        r.pending = true;
        let requested = cursor.clone();
        let read = cx.background_executor().spawn(async move {
            let value = OrdinaryWorker::read_bootstrap_history(
                profile, &task, Some(&requested), Instant::now() + READ_BUDGET,
            ).ok()??;
            serde_json::from_value::<PromptPage>(value).ok()?.checked(&requested)
        });
        cx.spawn(async move |this, cx| {
            let page = read.await;
            let _ = this.update(cx, |view, cx| {
                if !view.recall_current() { return; }
                let Some(r) = &view.history_tools.recall else { return };
                if r.input != field || !r.pending { return; }
                let same = view.recall_cursor(r) == Some(cursor.as_str());
                let Some(r) = &mut view.history_tools.recall else { return };
                r.pending = false;
                if let Some(page) = page.filter(|_| same) {
                    r.earlier = Some(page);
                    r.complete = None;
                    r.index = 0;
                    r.notice = "";
                } else {
                    r.notice = "The older page changed or could not be read. Try again.";
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn saved_recall_panel(&self,mut panel:Div,r:&Recall,cx:&mut Context<Self>)->Div {
        let field=r.input.clone();
        let busy=self.busy();
        panel=panel.child("Browse or search complete saved user prompts, including older messages and unloaded text. Leave the search empty to browse newest first. Searches cover retained chat history within 25,000 user rows and 24 MiB of source text and metadata. Prompts over 16,000 UTF-16 units and incomplete captures are excluded.")
            .child(Button::new("ordinary.recall.saved.search").label(if r.input.read(cx).value().trim().is_empty() { "Browse saved prompts" } else { "Find saved prompts" })
                .on_activate(busy,cx.listener(move|view,_,w,cx|
                    view.search_saved_recall(field.clone(),None,0,w,cx))))
            .child("Enter searches or moves to the next match; Shift+Enter moves to the previous match. Matches are newest first.");
        if !r.notice.is_empty(){panel=panel.child(div().id("ordinary.recall.saved.notice").role(Role::Status).child(r.notice));}
        let Some(result)=r.saved_result.as_ref().filter(|_|r.input.read(cx).value().trim()==r.saved_query) else{return panel;};
        let coverage=if result.coverage=="retained-legacy"{"Retained legacy history"}else{"Saved chat history"};
        if result.total==0 {
            return panel.child(div().id("ordinary.recall.saved.count").role(Role::Status)
                .child(format!("No complete matching prompts in {coverage}.")));
        }
        let Some(hit)=result.hit.as_ref() else{return panel;};
        let Some((preview,_,_))=r.preview(&self.messages,cx) else{return panel;};
        panel=panel.child(div().id("ordinary.recall.saved.count").role(Role::Status)
            .child(format!("{} matching prompts · Result {} of {} · {coverage} · {} UTF-16 units",
                result.total,result.index+1,result.total,hit.units)));
        let mut navigation=div().flex().flex_wrap().gap_2();
        for (key,label,index) in [
            ("ordinary.recall.saved.first","First match",0),
            ("ordinary.recall.saved.newer","Newer match",(result.index+result.total-1)%result.total),
            ("ordinary.recall.saved.older","Older match",(result.index+1)%result.total),
            ("ordinary.recall.saved.last","Last match",result.total-1),
        ]{
            let field=r.input.clone();
            let expected=(r.version,result.source_revision.clone(),result.index,result.total);
            navigation=navigation.child(Button::new(key).label(label).on_activate(busy || result.total<=1 || index==result.index,
                cx.listener(move|view,_,w,cx|view.search_saved_recall(field.clone(),Some(expected.clone()),index,w,cx))));
        }
        panel=panel.child(navigation);
        if result.total>1 {panel=panel.child("Match navigation wraps within the reviewed saved result set.");}
        if preview.text.is_none() {
            let field=r.input.clone();
            let expected=preview.clone();
            return panel.child(if hit.excerpt_shortened {"Matching excerpt shortened · load the complete prompt to act."}
                else{"Matching saved prompt excerpt · verify the complete prompt to act."})
                .child(div().id("ordinary.recall.saved.excerpt").max_h(px(120.)).overflow_y_scroll().child(hit.excerpt.clone()))
                .child(Button::new("ordinary.recall.complete").label("Load complete prompt")
                    .on_activate(busy,cx.listener(move|v,_,w,cx|
                        v.load_complete_recall(field.clone(),expected.clone(),w,cx))));
        }
        let mut actions=div().flex().flex_wrap().gap_2();
        let ready=self.can_recall_prompt(cx);
        for (id,label,insert) in [
            ("ordinary.recall.insert","Insert into empty draft",true),
            ("ordinary.recall.copy","Copy prompt",false),
        ]{
            let field=r.input.clone();
            let expected=preview.clone();
            actions=actions.child(Button::new(id).label(label).on_activate(busy || insert && !ready,
                cx.listener(move|view,_,w,cx|view.use_recall(&field,&expected,insert,w,cx))));
        }
        if !ready {panel=panel.child("Copy now or insert when the draft is empty and ready.");}
        panel.child(actions).child("Complete saved prompt · Rechecked before copying or inserting")
            .child(div().id("ordinary.recall.preview").max_h(px(120.)).overflow_y_scroll()
                .child(preview.text.unwrap_or_default()))
    }

    pub(super) fn recall_panel(&self, r: &Recall, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_1().child(
            div()
                .flex()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&r.input).aria_label(if r.saved_scope{"Search saved prompts"}else{"Search loaded prompts"})),
                )
                .child(
                    Button::new("ordinary.recall.close")
                        .label("Close recall")
                        .on_activate(
                            false,
                            cx.listener(|this, _, w, cx| {
                                this.close_recall(w, cx);
                            }),
                        ),
                ),
        );
        let mut scopes=div().flex().flex_wrap().gap_2();
        for (key,label,saved) in [
            ("ordinary.recall.scope.loaded","Loaded prompts",false),
            ("ordinary.recall.scope.saved","Saved prompts",true),
        ]{
            let field=r.input.clone();
            scopes=scopes.child(Button::new(key).label(label).selected(r.saved_scope==saved)
                .on_activate(self.busy() || r.pending || r.saved_scope==saved,
                    cx.listener(move|view,_,w,cx|view.set_recall_scope(&field,saved,w,cx))));
        }
        panel=panel.child(scopes);
        if !r.saved_scope { panel=panel.child("Enter moves to the next match; Shift+Enter moves to the previous match. Navigation wraps."); }
        if r.pending { return panel.child("Reading saved prompts…"); }
        if r.saved_scope {return self.saved_recall_panel(panel,r,cx);}
        if r.earlier.is_some() {
            let field = r.input.clone();
            panel = panel.child(Button::new("ordinary.recall.loaded")
                .label("Back to current messages")
                .on_activate(false, cx.listener(move |v, _, w, cx| {
                    if let Some(r) = v.history_tools.recall.as_mut()
                        .filter(|r| r.input == field && !r.saved_scope && !r.pending && !r.composing(w,cx))
                    {
                        r.earlier = None;
                        r.complete = None;
                        r.index = 0;
                        r.notice = "";
                        cx.notify();
                    }
                })));
        }
        if let Some(cursor) = self.recall_cursor(r) {
            let cursor = cursor.to_owned();
            let field = r.input.clone();
            panel = panel.child(Button::new("ordinary.recall.earlier")
                .label("Load older prompts")
                .on_activate(self.busy(), cx.listener(move |v, _, w, cx| {
                    v.recall_earlier(field.clone(), cursor.clone(), w, cx);
                })));
        }
        if !r.notice.is_empty() { panel = panel.child(r.notice); }
        let Some((preview, index, total)) = r.preview(&self.messages, cx) else {
            return panel.child("No matching complete prompts loaded in this chat.");
        };
        let mut actions = div().flex().flex_wrap().gap_2();
        for (id, label, next, disabled) in [
            ("ordinary.recall.first", "First", 0, index == 0),
            (
                "ordinary.recall.newer",
                "Newer",
                index.saturating_sub(1),
                index == 0,
            ),
            (
                "ordinary.recall.older",
                "Older",
                index + 1,
                index + 1 >= total,
            ),
            ("ordinary.recall.last", "Last", total - 1, index + 1 >= total),
        ] {
            let input = r.input.clone();
            actions = actions.child(Button::new(id).label(label).on_activate(
                disabled,
                cx.listener(move |this, _, w, cx| {
                    if let Some(r) = this
                        .history_tools
                        .recall
                        .as_mut()
                        .filter(|r| r.input == input && !r.saved_scope && !r.pending && !r.composing(w, cx))
                    {
                        r.index = next;
                        r.notice = "";
                        cx.notify();
                    }
                }),
            ));
        }
        if preview.text.is_none() {
            let field = r.input.clone();
            let expected = preview.clone();
            return panel.child(actions)
                .child(format!("{} of {total} · Newest first · {} UTF-16 units", index + 1, preview.units))
                .child("Load and verify the complete saved prompt before copying or inserting it.")
                .child(Button::new("ordinary.recall.complete").label("Load complete prompt")
                    .on_activate(self.busy(), cx.listener(move |v, _, w, cx| {
                        v.load_complete_recall(field.clone(), expected.clone(), w, cx);
                    })));
        }
        let ready = self.can_recall_prompt(cx);
        for (id, label, insert) in [
            ("ordinary.recall.insert", "Insert into empty draft", true),
            ("ordinary.recall.copy", "Copy prompt", false),
        ] {
            let input = r.input.clone();
            let expected = preview.clone();
            actions = actions.child(Button::new(id).label(label).on_activate(
                insert && !ready,
                cx.listener(move |this, _, w, cx| {
                    this.use_recall(&input, &expected, insert, w, cx)
                }),
            ));
        }
        panel = panel.child(actions).child(format!(
            "{} of {total} · Newest first · Text only",
            index + 1
        ));
        if r.notice.is_empty() && !ready {
            panel = panel.child("Copy now or insert when the draft is empty and ready.");
        }
        panel.child(
            div()
                .id("ordinary.recall.preview")
                .max_h(px(120.))
                .overflow_y_scroll()
                .child(preview.text.unwrap_or_default()),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn recall_navigation_wraps_and_rejects_stale_indices() {
        assert_eq!(recall_step(0, 0, false), None);
        assert_eq!(recall_step(3, 3, false), None);
        assert_eq!(recall_step(0, 3, true), Some(2));
        assert_eq!(recall_step(2, 3, false), Some(0));
    }
    #[::core::prelude::v1::test]
    fn recall_filters_incomplete_prompts_and_orders_by_history() {
        let row = |role: &str, text: &str, offset: usize, len: usize, truncated: bool| -> Message {
            serde_json::from_value(serde_json::json!({"id":"id","role":role,"text":text,
                "offset":offset,"revision":"r","textLength":len,"captureTruncated":truncated}))
            .unwrap()
        };
        let rows = vec![
            row("user", "A", 0, 1, false),
            row("assistant", "A", 0, 1, false),
            row("user", "AB", 0, 3, false),
            row("user", "AC", 2, 2, false),
            row("user", "AD", 0, 2, true),
            row("user", " ", 0, 1, false),
            row("user", "a\u{1f600}", 0, 3, false),
        ];
        assert_eq!(matches(&rows, "", None).len(), 2);
        assert_eq!(matches(&rows, "a", None)[0].text, "a\u{1f600}");
        assert!(matches(&rows, "AB", None).is_empty());
        let earlier = PromptPage { messages: rows, before: Some("prior".into()) }
            .checked("next").unwrap();
        assert_eq!(earlier.messages.len(), 2);
        assert_eq!(earlier.before.as_deref(), Some("prior"));
        assert!(earlier.checked("prior").is_none());
        assert!(PromptPage {messages: vec![row("user","A",0,1,false)], before: None}
            .checked("id").is_none());
    }
}
