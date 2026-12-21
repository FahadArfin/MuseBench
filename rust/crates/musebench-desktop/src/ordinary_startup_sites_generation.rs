use super::*;
use crate::{
    muse_image_picker::{FilePoll, MuseImagePicker},
    ordinary_code_actor::SitesTicket,
};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use musebench_bridge::HostError;
use musebench_platform::ordinary_profile::SitesGenerationDelta;
use musebench_platform::windows_services::VerifiedMuseExecutable;
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

type Selection = (String, String, String);
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Form {
    prompt: Entity<TextareaState>,
    model: Entity<InputState>,
    _inputs: Vec<Subscription>,
}
struct Selected {
    image: Arc<VerifiedMuseExecutable>,
    grant: String,
    _picker: MuseImagePicker,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Message {
    role: String,
    text: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct InterruptedReview {
    site_id: String,
    prompt_id: String,
    display_prompt: String,
    status: String,
    token: String,
}
impl InterruptedReview {
    fn valid_for(&self, selection: &Selection) -> bool {
        self.site_id == selection.0 && self.status == "interrupted"
            && musebench_core::protocol::valid_identifier(&self.prompt_id)
            && !self.display_prompt.trim().is_empty()
            && self.display_prompt.encode_utf16().count() <= 12000
            && !self.display_prompt.contains('\0')
            && self.token.len() == 64
            && self.token.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ResultView {
    messages: Vec<Message>,
    status: String,
    saved: bool,
    blocked: bool,
    interrupted_review: Option<InterruptedReview>,
    #[serde(default)]
    bundle_delta: Option<SitesGenerationDelta>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControllerRecoveryResult {
    needed: bool,
    token: Option<String>,
    summary: String,
}
struct ControllerReview {
    token: String,
    summary: String,
    expires: Instant,
}
fn valid_controller_token(value: &str) -> bool {
    value.len()==64 && value.bytes().all(|b|b.is_ascii_digit() || matches!(b,b'a'..=b'f'))
}
enum Pending {
    History(SitesTicket),
    Acknowledge(SitesTicket),
    ControllerReview(SitesTicket),
    ControllerCommit(SitesTicket),
    ControllerCancel(SitesTicket),
    Generate(SitesTicket),
    ReloadList,
    Reopen,
}
#[derive(Default)]
pub(in crate::ordinary_startup_view) struct GenerationUi {
    form: Option<Form>,
    selection: Option<Selection>,
    title: String,
    review: Option<(String, String)>,
    consent: bool,
    picker: Option<(String, MuseImagePicker)>,
    selected: Option<Selected>,
    pending: Option<Pending>,
    cancel: Option<Arc<AtomicBool>>,
    stopping: bool,
    messages: Vec<Message>,
    bundle_delta: Option<SitesGenerationDelta>,
    delta_page: usize,
    status: String,
    history_ready: bool,
    blocked: bool,
    interrupted: Option<InterruptedReview>,
    ack_review: Option<String>,
    controller_review: Option<ControllerReview>,
}
impl GenerationUi {
    pub(in crate::ordinary_startup_view) fn active(&self) -> bool {
        self.form.is_some()
    }
    pub(in crate::ordinary_startup_view) fn busy(&self) -> bool {
        self.pending.is_some() || self.picker.is_some()
    }
    pub(super) fn needs_poll(&self) -> bool {
        self.busy() || self.controller_review.is_some()
    }
    pub(super) fn reviewing_controller(&self) -> bool {
        self.controller_review.is_some()
    }
    pub(super) fn dismiss_controller_review(&mut self, owner: &LocalSitesActor) {
        let (Some(review), Some(selection)) = (self.controller_review.take(), self.selection.clone()) else { return; };
        self.invalidate_history();
        match owner.cancel_sites_controller_recovery(selection, review.token) {
            Ok(ticket) => {
                self.pending = Some(Pending::ControllerCancel(ticket));
                self.status = "Dismissing controller review…".into();
            }
            Err(_) => self.status = "Controller review dismissal could not be confirmed. The review will expire. No prompt was sent.".into(),
        }
    }
    fn can_generate(&self) -> bool {
        self.history_ready && !self.blocked && self.controller_review.is_none()
    }
    fn invalidate_history(&mut self) {
        self.history_ready = false;
        self.controller_review = None;
        self.interrupted = None;
        self.ack_review = None;
        self.bundle_delta = None;
        self.delta_page = 0;
        self.invalidate_review();
    }
    pub(in crate::ordinary_startup_view) fn stop(&mut self) {
        self.ack_review = None;
        self.review = None;
        self.consent = false;
        self.stopping = true;
        if let Some(flag) = &self.cancel {
            flag.store(true, Ordering::Release);
        }
        if let Some((_, picker)) = &mut self.picker {
            picker.revoke();
        }
        self.selected = None;
        if self.picker.is_some() || self.cancel.is_some() {
            self.status = "Stopping Muse…".into();
        }
    }
    fn invalidate_review(&mut self) {
        self.review = None;
        self.consent = false;
    }
    pub(super) fn poll(&mut self, ui: &mut SitesUi, owner: &LocalSitesActor, active: bool,
        w: &mut Window, cx: &mut App,
    ) -> bool {
        let changed_during_run = self.cancel.is_some() && self.selection != ui.generation_selection(cx);
        if (!active || changed_during_run) && self.busy() && !self.stopping {
            self.stop();
        }
        if let Some((grant, mut picker)) = self.picker.take() {
            let current = active && !self.stopping && self.selection == ui.generation_selection(cx);
            match picker.poll(current, w, cx) {
                FilePoll::Waiting | FilePoll::Verifying => {
                    self.picker = Some((grant, picker));
                }
                FilePoll::Ready(image) if current => {
                    self.selected = Some(Selected { image: Arc::new(image), grant, _picker: picker });
                    self.status = "Muse CLI selected. Review the scope before sending.".into();
                }
                FilePoll::Cancelled => self.status = "Selection cancelled.".into(),
                _ => self.status = picker.failure_notice().into(),
            }
            return true;
        }
        // Leaving the generation panel or changing its saved selection
        // revokes a local database review; no source recovery is performed.
        if !self.busy() && self.controller_review.as_ref().is_some_and(|review|
            !active || self.selection != ui.generation_selection(cx) || Instant::now() >= review.expires) {
            self.dismiss_controller_review(owner);
            return true;
        }
        let Some(pending) = self.pending.take() else { return false; };
        let (result, generated, acknowledged) = match pending {
            Pending::History(ticket) => match ticket.poll() {
                Some(result) => (result, false, false),
                None => { self.pending = Some(Pending::History(ticket)); return false; }
            },
            Pending::Acknowledge(ticket) => match ticket.poll() {
                Some(result) => (result, false, true),
                None => { self.pending = Some(Pending::Acknowledge(ticket)); return false; }
            },
            Pending::Generate(ticket) => match ticket.poll() {
                Some(result) => (result, true, false),
                None => { self.pending = Some(Pending::Generate(ticket)); return false; }
            },
            Pending::ControllerReview(ticket)=>{
                let Some(result)=ticket.poll() else {
                    self.pending=Some(Pending::ControllerReview(ticket));return false;
                };
                let current=active && !self.stopping && self.selection==ui.generation_selection(cx);
                self.stopping=false;
                self.invalidate_history();
                match result.ok().and_then(|value|serde_json::from_value::<ControllerRecoveryResult>(value).ok()) {
                    Some(result) if !result.needed && result.token.is_none()
                        && !result.summary.is_empty() && result.summary.len()<=8192 && !result.summary.contains('\0')=>{
                        self.status=result.summary;
                    }
                    Some(result) if result.needed && result.token.as_deref().is_some_and(valid_controller_token)
                        && !result.summary.is_empty() && result.summary.len()<=8192 && !result.summary.contains('\0')=>{
                        if let Some(token)=result.token {
                            if current {
                                self.controller_review=Some(ControllerReview{token,summary:result.summary,expires:Instant::now()+Duration::from_secs(300)});
                                self.status="Review the local controller recovery before confirming.".into();
                            } else {
                                self.controller_review=Some(ControllerReview{token,summary:result.summary,expires:Instant::now()+Duration::from_secs(300)});
                                self.dismiss_controller_review(owner);
                            }
                        }
                    }
                    _=>self.status="The local controller interruption could not be verified. Its saved data was left untouched.".into(),
                }
                return true;
            }
            Pending::ControllerCommit(ticket)=>{
                let Some(result)=ticket.poll() else {
                    self.pending=Some(Pending::ControllerCommit(ticket));return false;
                };
                self.stopping=false;
                self.invalidate_history();
                self.selected=None;
                match result {
                    Ok(value) if value==serde_json::json!({"recovered":true})=>{
                        self.status="Local controller recovery confirmed. No Muse request was sent. Reloading saved conversation…".into();
                        if active && self.selection==ui.generation_selection(cx) {
                            if let Some(selection)=self.selection.clone() {
                                match owner.generation_history(selection) {
                                    Ok(ticket)=>self.pending=Some(Pending::History(ticket)),
                                    Err(_)=>self.status="Local controller recovery confirmed. Reload the saved conversation before continuing.".into(),
                                }
                            }
                        }
                    }
                    Err(HostError::Stale|HostError::Conflict|HostError::Rejected)=>{
                        self.status="Controller recovery was refused or its review expired. Review the current controller again.".into();
                    }
                    _=>{
                        ui.unknown=true;
                        self.status="Controller recovery outcome could not be confirmed. Reopen Sites before another action. No prompt was sent.".into();
                    }
                }
                return true;
            }
            Pending::ControllerCancel(ticket)=>{
                let Some(result)=ticket.poll() else {
                    self.pending=Some(Pending::ControllerCancel(ticket));return false;
                };
                self.stopping=false;
                self.invalidate_history();
                self.status=if matches!(result,Ok(value) if value==serde_json::json!({"cancelled":true})) {
                    "Local controller review dismissed. No prompt was sent."
                } else {
                    "Controller review dismissal could not be confirmed. The review will expire. No prompt was sent."
                }.into();
                return true;
            }
            Pending::ReloadList => {
                if ui.busy() {
                    self.pending = Some(Pending::ReloadList);
                    return false;
                }
                if let Some(selection) = &self.selection {
                    if ui.launch_selection().as_ref() != Some(selection)
                        && ui.reopen_generated_site(owner, &selection.0) {
                        self.pending = Some(Pending::Reopen);
                        return true;
                    }
                }
                self.selection = None;
                self.status = "The saved site could not be reopened. Return to Sites to check its saved files.".into();
                return true;
            }
            Pending::Reopen => {
                if ui.busy() {
                    self.pending = Some(Pending::Reopen);
                    return false;
                }
                let previous = self.selection.take();
                self.selection = ui.generation_selection(cx).filter(|s|
                    previous.as_ref().is_some_and(|old| old.0 == s.0 && old.1 != s.1));
                if self.selection.is_none() {
                    self.status = "The saved site could not be reopened. Return to Sites to check its saved files.".into();
                }
                return true;
            }
        };
        self.cancel = None;
        self.stopping = false;
        self.invalidate_history();
        match result {
            Ok(value) => match serde_json::from_value::<ResultView>(value) {
                Ok(result) if result.interrupted_review.as_ref().is_none_or(|review| {
                    result.blocked && self.selection.as_ref().is_some_and(|s| review.valid_for(s))
                }) && result.bundle_delta.as_ref().is_none_or(|delta| self.selection.as_ref().is_some_and(|s|
                    delta.valid_for(&s.0,&delta.prompt_id) && (!generated || !result.saved || delta.before_hash==s.2))) => {
                    self.messages = result.messages;
                    self.bundle_delta = result.bundle_delta;
                    self.delta_page = 0;
                    self.status = result.status;
                    self.history_ready = true;
                    self.blocked = result.blocked;
                    self.interrupted = result.interrupted_review;
                    if acknowledged {
                        // A subsequent send requires a newly entered prompt
                        // and explicit consent; never replay the interrupted one.
                        self.selected = None;
                        if let Some(form) = &self.form {
                            form.prompt.update(cx, |input, cx| input.set_value("", w, cx));
                        }
                    }
                    if generated && result.saved {
                        self.invalidate_review();
                        ui.load_list(owner);
                        self.pending = Some(Pending::ReloadList);
                    }
                }
                _ => {
                    self.status = "Muse's result could not be verified. Reload the saved conversation before continuing.".into();
                    if generated { ui.unknown = true; }
                }
            },
            Err(HostError::UnknownOutcome | HostError::Disconnected) if generated => {
                ui.unknown = true;
                self.status = "The build outcome is uncertain. Reopen Sites to check the saved files before trying again.".into();
            }
            Err(_) if acknowledged => {
                self.status = "Acknowledgement could not be confirmed. Reload the saved conversation to check its status before continuing.".into();
            }
            Err(HostError::Stale | HostError::Conflict) if !generated && !acknowledged
                && self.selection.is_some() && self.selection==ui.generation_selection(cx)=>{
                // A stable saved-site selection can coexist with a closed
                // SQLite controller that still has interrupted sidecars.
                // Leave the selection reviewable; the actor independently
                // verifies it before offering local controller recovery.
                self.status="Saved conversation is unavailable. Reload it or review local controller recovery.".into();
            }
            Err(HostError::Stale | HostError::Conflict) => {
                self.selection = None;
                self.status = "The saved site changed. Return to Sites and reload before trying again.".into();
            }
            Err(_) => self.status = if generated {
                "Muse did not return a confirmed result. Reload the saved conversation before reviewing a new request."
            } else {
                "The saved conversation could not be loaded. Retry loading the conversation."
            }.into(),
        }
        true
    }
}
impl Drop for GenerationUi {
    fn drop(&mut self) { self.stop(); }
}
impl OrdinaryStartupView {
    fn generation_delta_page(&mut self, expected:&SitesGenerationDelta, page:usize, forward:bool,w:&mut Window,cx:&mut Context<Self>) {
        let Some(selection)=self.generation_scope(w,cx) else{return;};
        let g=&mut self.sites.as_mut().unwrap().generation;
        if g.busy() || !g.history_ready || g.delta_page!=page || g.bundle_delta.as_ref()!=Some(expected)
            || expected.site_id!=selection.0 {return;}
        let pages=expected.rows.len().div_ceil(8).max(1);
        let next=if forward {if page+1>=pages{return;}page+1}else{let Some(previous)=page.checked_sub(1) else{return;};previous};
        g.delta_page=next;
        cx.notify();
    }
    fn generation_scope(&self, w: &mut Window, cx: &mut Context<Self>) -> Option<Selection> {
        if self.closing || self.opening || self.has_full_view() || self.section != Section::Sites {
            return None;
        }
        let sites = self.sites.as_ref()?;
        if sites.released || sites.preview.active() || sites.launch.current.is_some()
            || sites.launch.ticket.is_some() || sites.launch.dirty(w, cx)
            || sites.ui.composing(w, cx) || sites.generation.busy() {
            return None;
        }
        sites.ui.generation_selection(cx)
    }
    fn open_site_generation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(selection) = self.generation_scope(w, cx) else { return; };
        let Some(sites) = &mut self.sites else { return; };
        if sites.generation.active() { return; }
        let Some(info) = sites.ui.launch_info(cx) else { return; };
        let prompt = cx.new(|cx| TextareaState::new(w, cx).auto_grow(3, 8)
            .placeholder("Describe the site changes you want"));
        let model = cx.new(|cx| InputState::new(w, cx).placeholder("Muse model identifier"));
        let inputs = vec![
            cx.subscribe_in(&prompt, w, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(sites) = &mut this.sites { sites.generation.invalidate_review(); }
                    cx.notify();
                }
            }),
            cx.subscribe_in(&model, w, |this, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(sites) = &mut this.sites { sites.generation.invalidate_review(); }
                    cx.notify();
                }
            }),
        ];
        let mut generation = GenerationUi::default();
        generation.form = Some(Form { prompt, model, _inputs: inputs });
        generation.selection = Some(selection.clone());
        generation.title = info.title;
        match sites.owner.generation_history(selection) {
            Ok(ticket) => generation.pending = Some(Pending::History(ticket)),
            Err(_) => generation.status = "The saved conversation could not be loaded.".into(),
        }
        sites.generation = generation;
        cx.notify();
    }
    fn site_generation_values(&self, w: &mut Window, cx: &mut Context<Self>)
        -> Option<(Selection, String, String)> {
        let selection = self.generation_scope(w, cx)?;
        let generation = &self.sites.as_ref()?.generation;
        if generation.selection.as_ref() != Some(&selection) || !generation.can_generate() { return None; }
        let form = generation.form.as_ref()?;
        if form.prompt.update(cx, |f,cx| f.marked_text_range(w,cx).is_some())
            || form.model.update(cx, |f,cx| f.marked_text_range(w,cx).is_some()) { return None; }
        let prompt = form.prompt.read(cx).value().to_string();
        let model = form.model.read(cx).value().to_string();
        if prompt.trim().is_empty() || model.trim().is_empty() || model.trim() != model
            || prompt.contains('\0') || model.chars().any(char::is_control) { return None; }
        Some((selection, prompt, model))
    }
    fn choose_site_muse(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(selection) = self.generation_scope(w, cx) else { return; };
        let generation = &mut self.sites.as_mut().unwrap().generation;
        if generation.selection.as_ref() != Some(&selection) || !generation.can_generate() { return; }
        generation.invalidate_review();
        generation.selected = None;
        generation.stopping = false;
        let grant = format!("site-build-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        match MuseImagePicker::begin(&grant, w, cx) {
            Ok(picker) => {
                generation.picker = Some((grant, picker));
                generation.status = "Select a Muse CLI executable.".into();
            }
            Err(_) => generation.status = "Muse CLI file picker could not be opened.".into(),
        }
        cx.notify();
    }
    fn review_site_generation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((_, prompt, model)) = self.site_generation_values(w, cx) else { return; };
        let generation = &mut self.sites.as_mut().unwrap().generation;
        if generation.selected.is_none() { return; }
        generation.review = Some((prompt, model));
        generation.consent = false;
        generation.status.clear();
        cx.notify();
    }
    fn send_site_generation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((selection, prompt, model)) = self.site_generation_values(w, cx) else { return; };
        let sites = self.sites.as_mut().unwrap();
        let generation = &mut sites.generation;
        if !generation.consent || generation.review.as_ref() != Some(&(prompt.clone(), model.clone())) { return; }
        let Some(selected) = &generation.selected else { return; };
        if !selected.image.is_current_for(&selected.grant) {
            generation.selected = None;
            generation.invalidate_review();
            generation.status = "The Muse CLI verification expired. Choose the executable again.".into();
            cx.notify();
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let result = sites.owner.generate(selection, selected.image.clone(), selected.grant.clone(),
            prompt, model, cancel.clone());
        generation.invalidate_review();
        generation.stopping = false;
        match result {
            Ok(ticket) => {
                generation.pending = Some(Pending::Generate(ticket));
                generation.cancel = Some(cancel);
                generation.status = "Muse is working on the reviewed site files…".into();
            }
            Err(_) => generation.status = "The build could not start. Review before trying again.".into(),
        }
        cx.notify();
    }
    fn reload_site_generation_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(selection) = self.generation_scope(w, cx) else { return; };
        let sites = self.sites.as_mut().unwrap();
        if sites.generation.selection.as_ref() != Some(&selection) { return; }
        sites.generation.invalidate_history();
        match sites.owner.generation_history(selection) {
            Ok(ticket) => sites.generation.pending = Some(Pending::History(ticket)),
            Err(_) => sites.generation.status = "The saved conversation could not be loaded.".into(),
        }
        cx.notify();
    }
    fn review_sites_controller_recovery(&mut self,w:&mut Window,cx:&mut Context<Self>) {
        let Some(selection)=self.generation_scope(w,cx) else {return;};
        let sites=self.sites.as_mut().unwrap();
        let generation=&mut sites.generation;
        if generation.selection.as_ref()!=Some(&selection) || generation.history_ready
            || generation.controller_review.is_some() {return;}
        generation.invalidate_history();
        generation.selected=None;
        generation.stopping=false;
        match sites.owner.review_sites_controller_recovery(selection) {
            Ok(ticket)=>{
                generation.pending=Some(Pending::ControllerReview(ticket));
                generation.status="Reviewing the interrupted local Sites controller…".into();
            }
            Err(_)=>generation.status="Controller recovery review could not start.".into(),
        }
        cx.notify();
    }
    fn resolve_sites_controller_recovery(&mut self,target:&Selection,expected:&str,confirm:bool,
        w:&mut Window,cx:&mut Context<Self>) {
        let selection=if confirm {
            let Some(selection)=self.generation_scope(w,cx) else {return;};
            selection
        } else {
            target.clone()
        };
        let Some(sites)=self.sites.as_mut() else {return;};
        let generation=&mut sites.generation;
        if sites.released || generation.busy() || &selection!=target || generation.selection.as_ref()!=Some(target)
            || generation.controller_review.as_ref().is_none_or(|review|review.token!=expected) {
            return;
        }
        let result=if confirm {
            sites.owner.commit_sites_controller_recovery(selection,expected.into())
        }else{
            sites.owner.cancel_sites_controller_recovery(selection,expected.into())
        };
        match result {
            Ok(ticket)=>{
                generation.invalidate_history();
                generation.pending=Some(if confirm {Pending::ControllerCommit(ticket)}else{Pending::ControllerCancel(ticket)});
                generation.status=if confirm {"Recovering the reviewed local controller…"}else{"Dismissing controller review…"}.into();
            }
            Err(_)=>generation.status="The reviewed controller action could not start. No prompt was sent.".into(),
        }
        cx.notify();
    }
    fn review_site_interruption(&mut self, target: &Selection, expected: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(selection) = self.generation_scope(w, cx) else { return; };
        let generation = &mut self.sites.as_mut().unwrap().generation;
        if &selection != target || !generation.history_ready || !generation.blocked || generation.selection.as_ref() != Some(&selection)
            || generation.interrupted.as_ref().is_none_or(|review| review.token != expected || !review.valid_for(&selection)) {
            return;
        }
        generation.ack_review = Some(expected.to_owned());
        cx.notify();
    }
    fn acknowledge_site_interruption(&mut self, target: &Selection, expected: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(selection) = self.generation_scope(w, cx) else { return; };
        let sites = self.sites.as_mut().unwrap();
        let generation = &mut sites.generation;
        if &selection != target || !generation.history_ready || !generation.blocked || generation.selection.as_ref() != Some(&selection)
            || generation.ack_review.as_deref() != Some(expected)
            || generation.interrupted.as_ref().is_none_or(|review| review.token != expected || !review.valid_for(&selection)) {
            return;
        }
        generation.invalidate_history();
        match sites.owner.generation_acknowledge(selection, expected.to_owned()) {
            Ok(ticket) => {
                generation.pending = Some(Pending::Acknowledge(ticket));
                generation.status = "Recording your acknowledgement…".into();
            }
            Err(_) => generation.status = "Acknowledgement could not start. Reload the saved conversation.".into(),
        }
        cx.notify();
    }
    pub(super) fn site_generation_button(&self, cx: &mut Context<Self>) -> Div {
        let Some(sites) = &self.sites else { return div(); };
        if !sites.ui.local_editor || sites.ui.launch_selection().is_none() { return div(); }
        div().child(Button::new("ordinary.sites.build.open").label("Build with Muse")
            .on_activate(self.site_actions_blocked() || self.preview_active()
                || sites.ui.generation_selection(cx).is_none() || sites.launch.ticket.is_some(),
                cx.listener(|this,_,w,cx| this.open_site_generation(w,cx))))
    }
    pub(super) fn site_generation_panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let sites = self.sites.as_ref().unwrap();
        let g = &sites.generation;
        let form = g.form.as_ref().unwrap();
        let busy = g.busy();
        let blocked = busy || self.closing || self.opening || g.selection.is_none()
            || g.selection != sites.ui.generation_selection(cx);
        let send_blocked = blocked || !g.can_generate();
        let mut panel = div().id("ordinary.sites.build").size_full().overflow_y_scroll()
            .flex().flex_col().gap_2()
            .child(div().id("ordinary.sites.build.heading").role(Role::Heading).child("Build with Muse"))
            .child(g.title.clone());
        if !g.status.is_empty() {
            panel = panel.child(div().id("ordinary.sites.build.status").role(Role::Status).child(g.status.clone()));
        }
        if let (Some(review),Some(selection))=(&g.controller_review,&g.selection) {
            let token=review.token.clone();
            let target=selection.clone();
            let cancel_token=token.clone();
            let cancel_target=target.clone();
            panel=panel.child(div().id("ordinary.sites.build.controller.recovery.review").role(Role::Group)
                .flex().flex_col().gap_1()
                .child("Local Sites controller recovery")
                .child(review.summary.clone())
                .child("The review expires after five minutes. Confirm only if you want to recover the saved local controller for every site.")
                .child("This recovery concerns the private local controller shared by all Sites generation histories. It will not send a Muse request, replay an earlier prompt or acknowledge an unknown execution.")
                .child(Button::new("ordinary.sites.build.controller.recovery.confirm")
                    .label("Confirm local controller recovery")
                    .on_activate(blocked,cx.listener(move|this,_,w,cx|
                        this.resolve_sites_controller_recovery(&target,&token,true,w,cx))))
                .child(Button::new("ordinary.sites.build.controller.recovery.cancel")
                    .label("Cancel controller recovery")
                    .on_activate(busy || self.closing || self.opening,cx.listener(move|this,_,w,cx|
                        this.resolve_sites_controller_recovery(&cancel_target,&cancel_token,false,w,cx)))));
        } else if !g.history_ready {
            panel=panel.child(Button::new("ordinary.sites.build.controller.recovery.open")
                .label("Review local controller recovery")
                .on_activate(blocked,cx.listener(|this,_,w,cx|this.review_sites_controller_recovery(w,cx))));
        }
        if let (Some(review), Some(selection)) = (&g.interrupted, &g.selection) {
            let expected = review.token.clone();
            let target = selection.clone();
            let review_blocked = blocked || !g.history_ready || !g.blocked;
            if g.ack_review.as_deref() == Some(expected.as_str()) {
                let cancel_token = expected.clone();
                let cancel_target = target.clone();
                panel = panel.child(div().id("ordinary.sites.build.interrupted.review").role(Role::Group)
                    .flex().flex_col().gap_1()
                    .child("Interrupted build · previous outcome unknown")
                    .child(review.display_prompt.clone())
                    .child("Return to the local site and inspect its saved files before acknowledging. Acknowledging records your review of this interruption. The earlier request remains in history with its unknown outcome and will not be retried.")
                    .child(Button::new("ordinary.sites.build.interrupted.acknowledge")
                        .label("I reviewed the saved draft — acknowledge interruption")
                        .on_activate(review_blocked, cx.listener(move |this,_,w,cx| this.acknowledge_site_interruption(&target,&expected,w,cx))))
                    .child(Button::new("ordinary.sites.build.interrupted.cancel").label("Cancel interruption review")
                        .on_activate(review_blocked, cx.listener(move |this,_,_,cx| {
                            let Some(sites) = &mut this.sites else { return; };
                            if sites.generation.selection.as_ref() != Some(&cancel_target)
                                || sites.generation.ack_review.as_deref() != Some(cancel_token.as_str()) { return; }
                            sites.generation.ack_review = None;
                            cx.notify();
                        }))));
            } else {
                panel = panel.child(Button::new("ordinary.sites.build.interrupted.open").label("Review interrupted build")
                    .on_activate(review_blocked, cx.listener(move |this,_,w,cx| this.review_site_interruption(&target,&expected,w,cx))));
            }
        }
        for (index, message) in g.messages.iter().enumerate() {
            panel = panel.child(div().id(format!("ordinary.sites.build.message.{index}"))
                .flex().flex_col().gap_1().child(message.role.clone()).child(message.text.clone()));
        }
        if let Some(delta)=g.bundle_delta.as_ref().filter(|delta|g.selection.as_ref().is_some_and(|s|delta.site_id==s.0)) {
            let pages=delta.rows.len().div_ceil(8).max(1);
            let page=g.delta_page.min(pages-1);
            let start=page*8;
            let end=(start+8).min(delta.rows.len());
            let total=delta.added+delta.removed+delta.changed;
            let mut preview=div().id("ordinary.sites.build.delta").role(Role::Group).flex().flex_col().gap_1()
                .child(div().id("ordinary.sites.build.delta.heading").role(Role::Heading).child("Latest confirmed build · saved file changes"))
                .child(format!("{} added · {} changed · {} removed · {} unchanged",delta.added,delta.changed,delta.removed,delta.unchanged))
                .child(format!("Build {}",delta.prompt_id))
                .child(format!("Before: {}",delta.before_hash)).child(format!("After: {}",delta.after_hash));
            if g.selection.as_ref().is_some_and(|s|s.2!=delta.after_hash) {
                preview=preview.child("Historical result. The currently selected saved draft has a different bundle hash.");
            }
            if total==0 {preview=preview.child("No saved file content changed.");}
            for row in &delta.rows[start..end] {
                let path:String=row.path.chars().flat_map(char::escape_debug).collect();
                let size=|v:Option<usize>| v.map_or_else(||"absent".into(),|n|format!("{n} bytes"));
                preview=preview.child(format!("{} {path} · {} → {}",row.status(),size(row.before_bytes),size(row.after_bytes)));
            }
            if total>delta.rows.len() {
                preview=preview.child(format!("{} additional changed files omitted from the bounded preview.",total-delta.rows.len()));
            }
            if pages>1 {
                let previous=delta.clone(); let next=delta.clone();
                preview=preview.child(div().flex().flex_wrap().gap_1()
                    .child(Button::new("ordinary.sites.build.delta.previous").label("Previous changed files")
                        .on_activate(blocked || page==0,cx.listener(move|view,_,w,cx|view.generation_delta_page(&previous,page,false,w,cx))))
                    .child(format!("Page {} of {pages}",page+1))
                    .child(Button::new("ordinary.sites.build.delta.next").label("Next changed files")
                        .on_activate(blocked || page+1>=pages,cx.listener(move|view,_,w,cx|view.generation_delta_page(&next,page,true,w,cx)))));
            }
            panel=panel.child(preview.child("Read-only metadata from the verified saved result. No file contents or execution action are included."));
        }
        panel = panel
            .child(Button::new("ordinary.sites.build.history").label("Reload saved conversation")
                .on_activate(blocked || g.controller_review.is_some(), cx.listener(|this,_,w,cx| this.reload_site_generation_history(w,cx))))
            .child(g.selected.as_ref().map(|selected| format!("Verified Muse CLI {}", selected.image.cli_version()))
                .unwrap_or_else(|| "Muse CLI".into()))
            .child(Button::new("ordinary.sites.build.choose").label(if g.selected.is_some() {
                "Choose a different Muse CLI"
            } else { "Choose verified Muse CLI" })
                .on_activate(send_blocked, cx.listener(|this,_,w,cx| this.choose_site_muse(w,cx))))
            .child(Input::new(&form.model).aria_label("Muse model").disabled(send_blocked))
            .child(Textarea::new(&form.prompt).aria_label("Site build prompt").disabled(send_blocked))
            .child(Button::new("ordinary.sites.build.review").label("Review build request")
                .on_activate(send_blocked || g.selected.is_none() || form.prompt.read(cx).value().trim().is_empty()
                    || form.model.read(cx).value().trim().is_empty(),
                    cx.listener(|this,_,w,cx| this.review_site_generation(w,cx))));
        if let Some((prompt, model)) = &g.review {
            panel = panel.child(div().id("ordinary.sites.build.scope").role(Role::Group)
                .flex().flex_col().gap_1()
                .child(format!("Model: {model}"))
                .child(prompt.clone())
                .child("Muse can access the current site's saved files through sandboxed read_file and write_file tools. Shell and web tools are disabled. The request and any site content read are shared with the selected Muse model. The provider's retention settings apply. The conversation is stored locally. Confirmed edits are saved to this local draft."))
                .child(Button::new("ordinary.sites.build.consent").label(if g.consent {
                    "Consent given · change"
                } else { "I consent to these file permissions and model access" })
                    .on_activate(send_blocked, cx.listener(|this,_,w,cx| {
                        if this.site_generation_values(w,cx).is_some() {
                            let g = &mut this.sites.as_mut().unwrap().generation;
                            if g.review.is_some() { g.consent = !g.consent; cx.notify(); }
                        }
                    })))
                .child(Button::new("ordinary.sites.build.send").label("Send reviewed request")
                    .on_activate(send_blocked || !g.consent || g.selected.is_none(),
                        cx.listener(|this,_,w,cx| this.send_site_generation(w,cx))));
        }
        if g.cancel.is_some() || g.picker.is_some() {
            panel = panel.child(Button::new("ordinary.sites.build.stop").label("Stop")
                .on_activate(g.stopping,cx.listener(|this,_,_,cx| {
                    this.sites.as_mut().unwrap().generation.stop(); cx.notify();
                })));
        }
        panel.child(Button::new("ordinary.sites.build.close").label("Return to local site")
            .on_activate(busy || g.controller_review.is_some(), cx.listener(|this,_,_,cx| {
                let generation = &mut this.sites.as_mut().unwrap().generation;
                if !generation.busy() { *generation = Default::default(); cx.notify(); }
            })))
    }
}


