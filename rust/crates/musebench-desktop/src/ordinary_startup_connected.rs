use super::*;
#[path = "ordinary_startup_chat_image_tools.rs"]
mod image_tools;
#[path = "ordinary_startup_discovery_tools.rs"]
mod discovery_tools;
#[path = "ordinary_session_mcp.rs"]
mod session_mcp;
#[path = "ordinary_session_roster.rs"]
mod session_roster;
#[path = "ordinary_startup_assist_tools.rs"]
mod assist;
#[path = "ordinary_startup_connection_hooks.rs"]
mod hook_commands;
use musebench_core::msp_handshake::{ChildInspectionView, ChildReadTarget};
use musebench_core::msp_inventory::Inventory;
use musebench_platform::process::ChildControlInput;
use musebench_platform::{
    ordinary_profile::{
        OrdinaryMspReview, OrdinaryMspSession, SavedExecLinkReview,
        SavedChildReceipt,
    },
    process::{
        InputAnswer, InteractiveChildAction, InteractiveClose, InteractiveMspEvent,
        InteractiveMspSession, InteractiveOpenAdmission, InteractivePendingReceipt,
        InteractivePendingView, InteractiveReadResult, InteractiveReadStatus, PendingRequestBody,
        PendingResponseAction, ReviewedInteractiveRequest,
    },
    windows_services::VerifiedMuseExecutable,
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
};

#[derive(Clone)]
struct Owners {
    peer: Arc<InteractiveMspSession>,
    saved: Arc<Mutex<OrdinaryMspSession>>,
    owned_turn: Option<String>,
    needs_recovery: bool,
    navigation:Option<musebench_platform::ordinary_profile::SavedChatNavigation>,
}

#[derive(Default)]
pub(super) struct Live {
    restored_queue: Arc<[musebench_core::msp_handshake::QueueRow]>,
    workspace: Option<musebench_core::workspace_mcp::Toolset>,
    discovery: discovery_tools::DiscoveryTools,
    images: image_tools::ImageTools,
    desktop: assist::DesktopTools,
    hooks: Option<hook_commands::HookReview>,
    extensions_blocked: bool,
    review: Option<OrdinaryMspReview>,
    review_token: Arc<()>,
    review_read: Option<Arc<()>>,
    exec_link: Option<SavedExecLinkReview>,
    fresh_confirm: bool,
    continue_confirm: bool,
    owners: Option<Owners>,
    _grant: Option<MuseImagePicker>,
    children: Vec<ChildReadTarget>,
    dispatch: view::child_overview::Dispatch,
    observed_history: view::child_overview::ObservedHistory,
    page: usize,
    office: bool,
    room_open: bool,
    zoom:usize,
    departments: std::collections::BTreeMap<(String,String),usize>,
    office_selection: Option<(String,String)>,
    models: Option<view::Catalog>,
    model_options: Option<Arc<musebench_platform::ordinary_profile::PrimaryModelOptions>>,
    model_choice: Option<String>,
    model_browse: super::catalog_ui::Browse,
    servers: session_mcp::Review,
    roster: session_roster::Review,
    stopped: Option<InteractiveClose>,
    retry: Option<musebench_platform::process::InteractiveRetryView>,
    close_requested: bool,
    after_disconnect: Option<(bool, Option<(Selection, String)>)>,
    mobile_stop: Option<MobileReceipt>,
    inspection: Option<(String, u64, ChildInspectionView)>,
    history_page: usize,
    history_dirty: bool,
    receipts: Option<Vec<SavedChildReceipt>>,
    receipt_page: usize,
    receipt_body: Option<String>,
    replies: VecDeque<InteractiveReadResult>,
    read_review: Option<(String, u64, ChildControlInput)>,
    prompts: prompts::Prompts,
    steering: steering::Steering,
    fork: fork::Fork,
    primary: primary::PrimaryUi,
    resumed: resumed::ResumedUi,
    usage:usage::ContextUi,
    fork_events: VecDeque<musebench_platform::process::InteractiveForkCreated>,
    compaction: compaction::Compaction,
    recent: recent::RecentUi,
    child_text: Option<child_controls::ChildText>,
    workflow_pages: BTreeMap<String, child_controls::WorkflowPage>,
}

impl Live {
    pub(super) fn checkpoint_text(&self, cx: &App) -> Option<(disconnected_text::Origin, String)> {
        self.primary.disconnected_text(cx)
    }
    pub(super) fn checkpoint_composing(&self) -> bool {
        self.primary.checkpoint_composing()
    }
    pub(in crate::ordinary_startup_view) fn composing(&self,w:&mut Window,cx:&mut Context<OrdinaryStartupView>)->bool{
        self.primary.dirty(cx) || self.primary.composing(w,cx) || self.prompts.composing(w,cx) || self.steering.composing(w,cx) || self.child_text.as_ref().is_some_and(|f|f.composing(w,cx))
    }
    pub(super) fn billing_shutdown_pending(&self) -> bool { self.close_requested && self.connected() }
    pub(super) fn billing_change_blocked(&self, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.running_turn() || self.needs_attention() || self.primary.pending.is_some()
            || self.primary.dirty(cx) || self.child_text.is_some()
    }
    pub(super) fn initialized(&self) -> bool {
        self.owners.as_ref().is_some_and(|o| o.peer.terminal().is_none() && o.peer.opened().verified_binding())
    }
    pub(super) fn reply_text(&self) -> Option<&reply_stream::ReplyText> {
        (self.primary.pending.is_some() && !self.needs_attention() && self.running_turn())
            .then_some(&self.primary.streaming)
    }
    pub(super) fn reply_text_mut(&mut self) -> Option<&mut reply_stream::ReplyText> {
        self.reply_text()?;
        Some(&mut self.primary.streaming)
    }
    pub(super) fn running_turn(&self) -> bool {
        self.owners.as_ref().is_some_and(|o| o.owned_turn.is_some() && o.peer.terminal().is_none())
    }
    pub(super) fn pending_kind(&self)->Option<&'static str>{
        self.prompts.pending_kind(self.owners.as_ref()?)
            .or_else(|| self.discovery.awaiting_review().then_some("approval"))
    }
    pub(super) fn needs_attention(&self) -> bool {
        self.owners.as_ref().is_some_and(|o| o.needs_recovery)
            || self.prompts.has_pending() || self.images.pending() || self.desktop.pending()
            || self.discovery.pending()
    }
    pub(super) fn history_peer(&self) -> Option<(Arc<InteractiveMspSession>, Arc<Mutex<OrdinaryMspSession>>)> {
        let owners=self.owners.as_ref()?;
        Some((owners.peer.clone(),owners.saved.clone()))
    }
    pub(super) fn connected(&self) -> bool {
        self.owners.is_some()
    }
    pub(super) fn clear_review(&mut self) {
        self.workspace = None;
        self.discovery.clear_choice();
        self.images.opt_in = false;
        self.desktop.clear_review();
        self.hooks = None;
        self.extensions_blocked = false;
        self.review = None;
        self.review_token = Arc::new(());
        self.exec_link = None;
        self.fresh_confirm = false;
        self.continue_confirm = false;
    }
}

struct OpenFailure {
    message: &'static str,
    uncertain: bool,
}

fn admission_failure(error: musebench_platform::ordinary_profile::ColdComposerError) -> OpenFailure {
    let uncertain = matches!(error, musebench_platform::ordinary_profile::ColdComposerError::Unknown);
    OpenFailure {
        message: if uncertain {
            "A prior connection could not be confirmed. Reopen the saved chat and check its status before retrying."
        } else {
            "The saved chat changed or an earlier connection still needs review."
        },
        uncertain,
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn unconfirmed_session_admission_blocks_immediate_retry() {
    use musebench_platform::ordinary_profile::ColdComposerError;
    assert!(admission_failure(ColdComposerError::Unknown).uncertain);
    assert!(!admission_failure(ColdComposerError::Stale).uncertain);
}

fn admitted_connection(
    review: OrdinaryMspReview,
    image: Arc<VerifiedMuseExecutable>,
    selection: &str,
    package: &std::path::Path,
    enable_images: bool,
    enable_desktop: bool,
    workspace: Option<musebench_core::workspace_mcp::Toolset>,
    enable_discovery: bool,
    hooks: Option<musebench_platform::ordinary_profile::ReviewedSessionExtensions>,
) -> Result<Owners, OpenFailure> {
    let until = || Instant::now() + Duration::from_secs(8);
    if review.can_recover_saved_msp() {
        let failure = |error| OpenFailure {
            uncertain: error != ProcessError::Rejected,
            message: if error == ProcessError::Rejected { "Muse did not accept this saved connection. Review the selected chat before trying again." }
            else { "The saved connection could not be confirmed. Review the last opening command." },
        };
        let mut grant = review.retained_resume_reviewed(
            image, selection, package, until(), enable_images, enable_desktop, hooks,
        ).map_err(failure)?;
        if let Err(error) = grant.submit(Instant::now()+Duration::from_secs(25)) {
            let mut detail = failure(error);
            if error == ProcessError::Rejected {
                if let Some(notice) = grant.local_preflight_failure() {
                    detail.message = notice;
                }
            }
            return Err(detail);
        }
        let (peer,saved) = grant.take_session().ok_or_else(||failure(ProcessError::CleanupUnknown))?;
        return Ok(Owners {
            navigation:saved.navigation_grant(&peer,until()).ok(),
            owned_turn: saved.owned_active_turn_id().map(str::to_owned),
            needs_recovery: saved.needs_recovery(),
            peer: Arc::new(peer),
            saved: Arc::new(Mutex::new(saved)),
        });
    }
    let admission = review.prepare(until()).map_err(admission_failure)?;
    let opened = OrdinaryWorker::open_admitted_interactive_with_workspace(
        &admission,
        image,
        selection,
        true,
        package,
        Instant::now() + Duration::from_secs(25),
        enable_images,
        enable_desktop,
        hooks,
        workspace,
        enable_discovery,
    );
    match opened {
        Ok(peer) => match admission.confirm(peer.opened(), until()) {
            Ok(saved) => Ok(Owners {
                navigation:saved.navigation_grant(&peer,until()).ok(),
                owned_turn: saved.owned_active_turn_id().map(str::to_owned),
                needs_recovery: saved.needs_recovery(),
                peer: Arc::new(peer),
                saved: Arc::new(Mutex::new(saved)),
            }),
            Err(_) => {
                let _ = peer.close(until());
                Err(OpenFailure {
                    message: "Muse answered, but the saved chat could not confirm this session. Review its connection before retrying.",
                    uncertain: true,
                })
            }
        },
        Err(error) => {
            let determinate = matches!(
                error.admission,
                InteractiveOpenAdmission::NotSent | InteractiveOpenAdmission::Rejected
            );
            let cleared = determinate && error.failure != ProcessError::CleanupUnknown
                && admission.finish_unsent_or_rejected(until()).is_ok();
            let uncertain = !cleared || error.failure == ProcessError::CleanupUnknown;
            Err(OpenFailure {
                uncertain,
                message: if uncertain {
                    "The last connection could not be confirmed. Its command is recorded for review."
                } else {
                    error.local_preflight_failure().unwrap_or(
                        "Muse did not open the requested session. The saved chat is unchanged.",
                    )
                },
            })
        }
    }
}

fn connection_read_current(current: Option<&Arc<()>>, expected: &Arc<()>, same_attempt: bool) -> bool {
    same_attempt && current.is_some_and(|token| Arc::ptr_eq(token, expected))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn connection_read_completion_only_releases_its_own_operation() {
    let operation=Arc::new(()); let newer=Arc::new(());
    assert!(connection_read_current(Some(&operation), &operation, true));
    assert!(!connection_read_current(Some(&newer), &operation, true));
    assert!(!connection_read_current(None, &operation, true));
    assert!(!connection_read_current(Some(&operation), &operation, false));
}

impl OrdinaryStartupView {
    pub(super) fn review_muse_connection(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.checkpoint_ready() {
            self.status = "Review protected Muse text before connecting.".into();
            cx.notify();
            return;
        }
        if self.selected_chat_busy() || self.closing || !self.allow_native_navigation(w, cx) {
            return;
        }
        let Some(owner) = self.cli_target() else {
            return;
        };
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let project = owner.project_id.clone();
        let only_pending = self.local_cli.uncertain;
        let disconnected = self.local_cli.access.is_none();
        self.local_cli.running = true;
        self.local_cli.review = None;
        self.local_cli.live.clear_review();
        let token = self.local_cli.live.review_token.clone();
        let operation = Arc::new(());
        self.local_cli.live.review_read = Some(operation.clone());
        let attempt = self.local_cli.attempt;
        self.local_cli.owner = Some(owner.clone());
        self.local_cli.notice = "Reading the saved Muse connection…".into();
        let read = cx.background_executor().spawn(async move {
            let until=||Instant::now()+Duration::from_secs(5);
            if !only_pending {
                if let Ok(review)=OrdinaryMspReview::load(profile.clone(),&project,&task,until()){
                    let desktop = cfg!(feature = "standalone") && review.can_review_extensions()
                        && musebench_platform::ordinary_profile::SavedDesktopAssist::read(profile.clone())
                            .is_ok_and(|settings| settings.enabled);
                    let (hooks, blocked) = if cfg!(feature = "standalone") && review.can_review_extensions()
                    {
                        match review.review_session_extensions(until()) {
                            Ok(grant) => (grant, false),
                            Err(_) => (None, true),
                        }
                    } else { (None, false) };
                    return Ok((Some(review), None, desktop, hooks, blocked));
                }
            }
            if !only_pending && disconnected {
                if let Ok(link) = SavedExecLinkReview::load(profile.clone(), &project, &task, until()) {
                    return Ok((None, Some(link), false, None, false));
                }
            }
            let pending=OrdinaryMspReview::pending_status(profile,&project,&task,until()).ok().flatten();
            let message=if let Some(pending)=pending{
                let mut notice=format!("Opening command {} still needs review.",pending.command_id);
                if let Some(id)=pending.saved_session_id{notice.push_str(&format!(" Previously saved session {id}."));}
                if let Some(id)=pending.confirmed_session_id{notice.push_str(&format!(" Muse acknowledged session {id}."));}
                notice
            }else if only_pending{
                "Reopen the workspace to check whether Muse has finished shutting down.".into()
            }else{
                "This chat has no idle connection available. Review the selected chat and any pending Muse requests.".into()
            };
            Err(message)
        });
        cx.spawn(async move |this, cx| {
            let value = read.await;
            let _ = this.update(cx, |this, cx| {
                if !connection_read_current(this.local_cli.live.review_read.as_ref(), &operation,
                    this.local_cli.attempt == attempt) { return; }
                this.local_cli.live.review_read = None;
                this.local_cli.running = false;
                if !Arc::ptr_eq(&expected_profile,&this.saved.profile)
                    || !Arc::ptr_eq(&token,&this.local_cli.live.review_token) { cx.notify(); return; }
                if this.cli_target().as_ref() == Some(&owner) && this.section == Section::Code && !this.closing && !this.opening {
                    match value {
                        Ok((review, link, desktop, hooks, blocked)) => {
                            this.local_cli.live.clear_review();
                            this.local_cli.live.desktop.allowed = desktop;
                            this.local_cli.live.hooks = hooks.map(hook_commands::HookReview::new);
                            this.local_cli.live.extensions_blocked = blocked;
                            this.local_cli.live.review = review;
                            this.local_cli.live.exec_link = link;
                            this.local_cli.review = Some((owner, Check::Connect));
                            this.local_cli.notice.clear();
                        }
                        Err(message) => this.local_cli.notice = message,
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn connection_review_current(&self, token: &Arc<()>) -> bool {
        self.section == Section::Code && !self.closing && !self.opening
            && Arc::ptr_eq(token, &self.local_cli.live.review_token)
            && self.local_cli.live.review.is_some()
            && self.cli_target().is_some_and(|owner| self.local_cli.review.as_ref() == Some(&(owner, Check::Connect)))
    }
    pub(super) fn access_options_button(&self, disabled: bool, cx: &mut Context<Self>) -> Option<Button> {
        let token = self.local_cli.live.review_token.clone();
        if !self.connection_review_current(&token) { return None; }
        Some(Button::new("access.options").ghost().compact().rounded_full()
            .label(if self.local_cli.access_options { "Hide options" } else { "More options" })
            .on_activate(disabled, cx.listener(move |s,_,_,cx| {
                if s.connection_review_current(&token) {
                    s.local_cli.access_options = !s.local_cli.access_options;
                    cx.notify();
                }
            })))
    }

    pub(super) fn confirm_connection_controls(
        &self,
        row: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.local_cli.live.exec_link.is_some() { return self.exec_link_controls(row, disabled, cx); }
        let Some(review) = self.local_cli.live.review.as_ref() else {
            return row;
        };
        let mut row = row;
        if self.local_cli.live.extensions_blocked {
            row = row.child("Couldn’t verify this project’s instructions, plugins, hooks or MCP servers. Review saved permissions in Customize before connecting.");
        } else if cfg!(feature = "standalone") && review.can_review_extensions() {
            if !self.composer_access_current() || self.local_cli.access_options {
            let enabled = self.local_cli.live.images.opt_in;
            let target = self.cli_target();
            row = row.child(Button::new("ordinary.saved.cli.images.enable")
                .label(if enabled { "Disable image and browser requests" } else { "Allow image and browser requests" })
                .on_activate(disabled || target.is_none(), cx.listener(move |v, _, _, cx| {
                    let Some(owner) = target.as_ref() else { return };
                    if !v.busy() && !v.closing && v.cli_target().as_ref() == Some(owner)
                        && v.local_cli.review.as_ref() == Some(&(owner.clone(), Check::Connect))
                        && v.local_cli.live.review.as_ref().is_some_and(|r| r.can_review_extensions())
                    {
                        v.local_cli.live.images.opt_in = !enabled;
                        cx.notify();
                    }
                })));
            if enabled {
                row = row.child("This connection only. Approve each image or list before sharing. Browser requests also require you to open and enable this chat’s browser. Full access still permits other file operations.");
            }
            row = self.desktop_connection_choice(row, disabled, cx);
            if review.saved_session_id().is_none() && !review.can_recover_saved_msp() {
                use gpui_kit::component::Selectable;
                use musebench_core::workspace_mcp::Toolset;
                let current = self.local_cli.live.workspace;
                let mut options = div().flex().flex_wrap().gap_1();
                for (id,label,choice) in [
                    ("off","Workspace tools off",None),
                    ("navigation","Navigation only",Some(Toolset::Navigation)),
                    ("analysis","Navigation and analysis",Some(Toolset::Analysis)),
                ] {
                    let target=self.cli_target();
                    options=options.child(Button::new(SharedString::from(format!("ordinary.saved.cli.workspace.{id}")))
                        .label(label).selected(choice==current)
                        .on_activate(disabled || target.is_none() || current==choice,cx.listener(move|v,_,_,cx|{
                            let Some(owner)=target.as_ref() else{return};
                            if v.busy() || v.closing || v.cli_target().as_ref()!=Some(owner)
                                || v.local_cli.review.as_ref()!=Some(&(owner.clone(),Check::Connect))
                                || v.local_cli.live.extensions_blocked || v.local_cli.live.workspace!=current
                                || !v.local_cli.live.review.as_ref().is_some_and(|r|r.can_review_extensions() && r.saved_session_id().is_none() && !r.can_recover_saved_msp()) {return}
                            v.local_cli.live.workspace=choice;
                            cx.notify();
                        })));
                }
                row=row.child(options);
                if current.is_some() {
                    row=row.child("For this connection, Muse can read eligible JavaScript and TypeScript files during a turn. Paths, symbol locations, signatures and documentation may be sent to the model without a prompt for each lookup. Analysis also allows outlines, syntax checks and batches. Choose again when reconnecting.");
                }
                row = self.discovery_connection_choice(row, disabled, cx);
            }
            }
        }
        let token = self.local_cli.live.review_token.clone();
        if let Some(id) = review.saved_session_id() {
            if self.local_cli.live.fresh_confirm {
                let confirm = token.clone();
                let cancel = token.clone();
                return row.child(format!("Start fresh in this chat? Its saved connection to session {id} will be removed. Your messages, draft and run history stay in this chat."))
                    .child(Button::new("ordinary.saved.cli.fresh.confirm").label("Remove this saved connection")
                        .on_activate(disabled,cx.listener(move |this,_,_,cx| { if this.connection_review_current(&confirm) { this.detach_saved_muse(cx); } })))
                    .child(Button::new("ordinary.saved.cli.fresh.cancel").label("Keep saved connection")
                        .on_activate(disabled,cx.listener(move |this,_,_,cx| { if this.connection_review_current(&cancel) {this.local_cli.live.fresh_confirm=false;cx.notify();} })));
            }
            let fresh = token.clone();
            row = row.child(Button::new("ordinary.saved.cli.fresh.review").label("Start fresh in this chat…")
                .on_activate(disabled,cx.listener(move |this,_,_,cx| {if this.connection_review_current(&fresh) {this.local_cli.live.fresh_confirm=true;cx.notify();}})));
        }
        let action = match review.saved_session_id() {
            Some(id) => format!("Resume saved session {id}"),
            None => "Open a new Muse session".into(),
        };
        let row = self.review_connection_hooks(row, disabled, cx);
        let blocked = disabled || self.unapproved_connection_hooks();
        let trust = if self.local_cli.live.hooks.as_ref().is_some_and(|h| h.grant.uses_project_instructions()) {
            "Workspace trust is on for this connection."
        } else { "Workspace trust is off." };
        let cancel = token.clone();
        let path = review.workspace_root().to_string().replace('\\', "\\\u{200b}").replace('/', "/\u{200b}");
        let details = if self.composer_access_current() && !self.local_cli.access_options {
            if review.saved_session_id().is_some() {
                format!("Resume saved session · {trust}")
            } else { trust.to_owned() }
        } else { format!("{action} in {path} · {trust}") };
        row.child(div().w_full().child("Muse can run commands and edit files outside this project without a sandbox."))
            .child(div().w_full().text_size(px(12.)).text_color(cx.theme().muted_foreground)
                .child(details))
            .child(Self::access_actions()
                .child(Button::new("ordinary.saved.cli.cancel-connect").ghost().rounded_full().label("Cancel").on_activate(disabled,
                    cx.listener(move |this,_,_,cx|{if this.connection_review_current(&cancel) {
                        this.local_cli.review=None;
                        this.local_cli.composer_access=None;
                        this.local_cli.live.clear_review();
                        cx.notify();
                    }})))
                .child(Button::new("ordinary.saved.cli.confirm-connect").rounded_full().label("Choose CLI for full access").on_activate(blocked,
                    cx.listener(move |this,_,w,cx| {if this.connection_review_current(&token) {this.select_local_cli(Check::Connect,w,cx);}}))))
    }

    fn detach_saved_muse(&mut self, cx: &mut Context<Self>) {
        if self.busy() || self.closing || !self.local_cli.live.fresh_confirm { return; }
        let Some(owner) = self.cli_target() else { return };
        if self.local_cli.review.as_ref() != Some(&(owner.clone(), Check::Connect)) { return; }
        let Some(review) = self.local_cli.live.review.take() else { return };
        self.local_cli.review = None;
        self.local_cli.live.clear_review();
        let token = self.local_cli.live.review_token.clone();
        let expected_profile = self.saved.profile.clone();
        let attempt = self.local_cli.attempt;
        self.local_cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let until=Instant::now()+Duration::from_secs(8);
            review.retained_fresh(until)?.submit(until).map(|_| ())
        });
        cx.spawn(async move |this,cx| {
            let result = job.await;
            let _ = this.update(cx, |this,cx| {
                if this.local_cli.attempt != attempt || !Arc::ptr_eq(&expected_profile,&this.saved.profile)
                    || !Arc::ptr_eq(&token,&this.local_cli.live.review_token) { return; }
                this.local_cli.running = false;
                if this.cli_target().as_ref() == Some(&owner) {
                    this.local_cli.notice = match result {
                        Ok(()) => "Saved session removed. This chat can now start a fresh Muse connection.",
                        Err(_) => "The active or changed session could not be detached. Review its current run and connection.",
                    }.into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn open_reviewed_muse(
        &mut self,
        image: VerifiedMuseExecutable,
        picker: MuseImagePicker,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(expected_owner) = self.cli_target() else { return; };
        if self.section != Section::Code || self.closing || self.opening || !self.checkpoint_ready()
            || self.local_cli.owner.as_ref() != Some(&expected_owner)
            || !image.is_current_for(&self.local_cli.selection) { return; }
        if self.unapproved_connection_hooks() {
            self.local_cli.live.clear_review();
            self.local_cli.notice = "Review the selected extensions again before connecting.".into();
            cx.notify();
            return;
        }
        let hooks = self.local_cli.live.hooks.take().map(|h| h.grant);
        let Some(review) = self.local_cli.live.review.take() else {
            return;
        };
        let workspace = self.local_cli.live.workspace.take().filter(|_|cfg!(feature="standalone")
            && review.can_review_extensions() && review.saved_session_id().is_none() && !review.can_recover_saved_msp() && !self.local_cli.live.extensions_blocked);
        let enable_discovery = self.local_cli.live.discovery.take_choice()
            && cfg!(feature = "standalone") && review.can_review_extensions()
            && review.saved_session_id().is_none() && !review.can_recover_saved_msp()
            && !self.local_cli.live.extensions_blocked;
        let enable_images = std::mem::take(&mut self.local_cli.live.images.opt_in)
            && cfg!(feature = "standalone") && review.can_review_extensions();
        let enable_desktop = self.local_cli.live.desktop.take_choice()
            && cfg!(feature = "standalone") && review.can_review_extensions();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let expected_attempt = self.local_cli.attempt;
        self.local_cli.access = None;
        self.local_cli.last_completed = None;
        let selection = self.local_cli.selection.clone();
        let payload = self.saved.inputs.clone();
        self.local_cli.running = true;
        self.local_cli.notice =
            "Waiting for Muse to confirm the session and its permissions…".into();
        let image = Arc::new(image);
        let cli_version = image.cli_version();
        let retained_image = (selection.clone(), image.clone());
        let job = cx.background_executor().spawn(async move {
            if enable_desktop && !musebench_platform::ordinary_profile::SavedDesktopAssist::read(profile)
                .is_ok_and(|policy| policy.enabled)
            {
                return Err(OpenFailure { message: "Desktop Assist permissions changed. Review the connection again.", uncertain: false });
            }
            admitted_connection(review, image, &selection, &payload.app_image(), enable_images, enable_desktop, workspace, enable_discovery, hooks)
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let same_attempt = this.local_cli.attempt == expected_attempt
                    && Arc::ptr_eq(&expected_profile, &this.saved.profile);
                let current = same_attempt && this.local_cli.owner.as_ref() == Some(&expected_owner)
                    && this.cli_target().as_ref() == Some(&expected_owner)
                    && this.section == Section::Code && !this.closing && !this.opening;
                if !current {
                    if same_attempt {
                        // A successful stale opening still owns a running Job until
                        // the controlled shutdown settles. Keep the close gate held.
                        this.local_cli.running = result.is_ok();
                        this.local_cli.uncertain = true;
                        this.local_cli.notice = "The opening owner changed. Review the saved connection before retrying.".into();
                        cx.notify();
                    }
                    // Keep the verified picker and exact admitted session alive through
                    // controlled shutdown. The saved opening remains available for review.
                    if let Ok(owners) = result {
                        let close = cx.background_executor().spawn(async move {
                            let _ = owners.peer.close(Instant::now() + Duration::from_secs(8));
                        });
                        cx.spawn(async move |view, cx| {
                            let _picker = picker;
                            close.await;
                            let _ = view.update(cx, |this, cx| {
                                if same_attempt && this.local_cli.attempt == expected_attempt
                                    && Arc::ptr_eq(&expected_profile, &this.saved.profile) {
                                    this.local_cli.running = false;
                                    cx.notify();
                                }
                            });
                        }).detach();
                    }
                    return;
                }
                this.local_cli.running = false;
                match result {
                    Ok(owners) => {
                        this.local_cli.prediction_image=Some(retained_image);
                        let needs_recovery = owners.needs_recovery;
                        this.local_cli.navigation=owners.navigation.clone();
                        let id = owners.peer.opened().session_id.clone();
                        this.local_cli.composer_access = None;
                        this.local_cli.live = Live {
                            images: image_tools::ImageTools::connected(enable_images),
                            desktop: assist::DesktopTools::connected(enable_desktop),
                            children: owners.peer.opened().children.clone(),
                            owners: Some(owners),
                            _grant: Some(picker),
                            ..Default::default()
                        };
                        this.local_cli.notice = if needs_recovery { format!("Session {id} needs recovery. Its active turn could not be matched to this saved chat.") } else { format!("Connected to Muse CLI {cli_version} session {id}.") };
                        this.watch_connected_muse(w, cx);
                    }
                    Err(error) => {
                        this.local_cli.uncertain = error.uncertain;
                        this.local_cli.notice = error.message.into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    #[cfg(all(test,feature="standalone",debug_assertions))]
    pub(super) fn private_composer_accepted(&self)->Option<(String,Arc<InteractiveMspSession>)>{
        let live=&self.local_cli.live;
        let owner=live.owners.as_ref()?;
        if owner.owned_turn.as_deref()!=Some("owned-primary-turn"){return None;}
        Some((live.primary.pending.as_ref()?.prompt_id().to_owned(),owner.peer.clone()))
    }
    #[cfg(all(test,feature="standalone",debug_assertions))]
    pub(in crate::ordinary_startup_view) fn attach_private_window_peer(&mut self, peer:InteractiveMspSession, saved:OrdinaryMspSession, w:&mut Window,cx:&mut Context<Self>) {
        let owner=self.cli_target().unwrap();
        let grant=saved.navigation_grant(&peer,Instant::now()+Duration::from_secs(6)).unwrap();
        self.local_cli.attempt=self.next_connection_attempt().unwrap();
        self.local_cli.owner=Some(owner);
        self.local_cli.expanded=true;
        self.local_cli.navigation=Some(grant.clone());
        self.local_cli.live=Live {children:peer.opened().children.clone(),
            owners:Some(Owners{owned_turn:saved.owned_active_turn_id().map(str::to_owned),needs_recovery:saved.needs_recovery(),navigation:Some(grant),peer:Arc::new(peer),saved:Arc::new(Mutex::new(saved))}), ..Default::default()};
        self.watch_connected_muse(w,cx);
        cx.notify();
    }
    fn watch_connected_muse(&self, w: &mut Window, cx: &mut Context<Self>) {
        let attempt = self.local_cli.attempt;
        let Some(peer) = self.local_cli.live.owners.as_ref().map(|o| Arc::downgrade(&o.peer)) else {
            return;
        };
        cx.spawn_in(w, async move |this, cx| {
            use std::{future::Future, task::Poll};
            loop {
                // Maintain the discovery and recovery cadence even during a busy turn.
                let tick = cx.background_executor().timer(Duration::from_millis(180));
                let mut tick = std::pin::pin!(tick);
                loop {
                    let due = std::future::poll_fn(|context| {
                        let Some(session) = peer.upgrade() else { return Poll::Ready(None) };
                        if tick.as_mut().poll(context).is_ready() {
                            return Poll::Ready(Some(true));
                        }
                        session.poll_event_ready(context).map(|()| Some(false))
                    }).await;
                    let Some(due) = due else { return };
                    if !due {
                        // Coalesce a burst of deltas into one UI update per frame.
                        cx.background_executor().timer(Duration::from_millis(16)).await;
                    }
                    if !this.update_in(cx, |this, w, cx| {
                        let keep = this.receive_session_events(attempt, w, cx);
                        if due || !keep {
                            this.poll_discovery(attempt, keep, w, cx);
                        }
                        keep
                    }).unwrap_or(false) {
                        return;
                    }
                    if due { break; }
                }
            }
        })
        .detach();
    }

    pub(in crate::ordinary_startup_view) fn close_connected_muse(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.local_cli.live.connected() {
            return false;
        }
        if self.local_cli.running {
            self.status = "A Muse request is finishing. Close again after it completes.".into();
            cx.notify();
            return true;
        }
        if self.local_cli.live.composing(w,cx){
            self.section=Section::Code;
            self.status="Finish composing and save or discard the edited Muse follow-up before closing.".into();
            cx.notify();
            return true;
        }
        self.disconnect_muse(true, w, cx);
        true
    }

    pub(in crate::ordinary_startup_view) fn mobile_stop_msp(
        &mut self, target: &Selection, receipt: MobileReceipt, w: &mut Window, cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        let cli = &mut self.local_cli;
        let live = &mut cli.live;
        if live.close_requested || live.mobile_stop.is_some() || live.stopped.is_some()
            || live.owners.as_ref().is_none_or(|owner| {
                let opened = owner.peer.opened();
                target.project_id != opened.project || target.task_id.as_ref() != Some(&opened.task)
            })
        {
            return Err("Check the selected Muse connection on your desktop.");
        }
        // A stream update may already hold the session for a journal write.
        // Resume through its own watcher once it releases the exact owner.
        if cli.running && !live.running_turn() && live.primary.pending.is_none() {
            return Err("A desktop request is finishing. Wait for it to complete.");
        }
        live.mobile_stop = Some(receipt);
        if !cli.running { self.disconnect_muse(false, w, cx); }
        Ok(())
    }

    fn disconnect_muse(&mut self, close_window: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.disconnect_to(close_window,None,w,cx);
    }
    fn disconnect_to(&mut self, close_window:bool, restrict:Option<(Selection,String)>,w:&mut Window,cx:&mut Context<Self>){
        self.local_cli.live.images.disable();
        self.local_cli.live.desktop.stop();
        self.local_cli.live.stop_discovery();
        if self.local_cli.running { return; }
        if self.local_cli.live.composing(w,cx){
            self.local_cli.notice="Finish composing and save or discard the edited follow-up before disconnecting.".into();cx.notify();return;
        }
        if !self.local_cli.live.connected() || self.local_cli.live.close_requested { return; }
        self.local_cli.live.after_disconnect = Some((close_window, restrict));
        self.close_background_connection(self.local_cli.attempt, cx);
    }
}

include!("ordinary_startup_access_change.rs");
#[path="ordinary_startup_connected_primary.rs"]
mod primary;
#[path="ordinary_startup_connection_runtime.rs"]
mod retained_runtime;
#[path = "ordinary_startup_exec_link.rs"]
mod exec_link;
#[path = "ordinary_startup_compaction.rs"]
mod compaction;
#[path = "ordinary_startup_recent_context.rs"]
mod recent;
#[path = "ordinary_startup_child_results.rs"]
mod child_results;
#[path = "ordinary_startup_connected_view.rs"]
mod view;

#[path = "ordinary_startup_connected_prompts.rs"]
mod prompts;

#[path = "ordinary_startup_child_controls.rs"]
mod child_controls;

#[path = "ordinary_startup_connected_steering.rs"]
mod steering;
#[path="ordinary_startup_connected_fork.rs"]
mod fork;

#[path="ordinary_startup_resumed.rs"] mod resumed;

mod usage {include!("ordinary_startup_context_usage.rs");}
