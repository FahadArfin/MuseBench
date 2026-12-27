use super::*;
use crate::ordinary_startup_view::settings_routes::mobile::MobileReceipt;
#[cfg(all(test,feature="standalone",debug_assertions))]
#[path="ordinary_composer_prediction_private_test.rs"] pub(super) mod prediction_window;
#[cfg(all(test,feature="standalone",debug_assertions))]
#[path="ordinary_startup_multichat_private_test.rs"] pub(super) mod private_window;
#[cfg(all(test,feature="standalone",debug_assertions))]
#[path="ordinary_saved_reply_private_test.rs"] pub(super) mod reply_window;
#[cfg(all(test,feature="standalone",debug_assertions))]
#[path="ordinary_connected_composer_private_test.rs"] pub(super) mod composer_window;
#[cfg(all(test,feature="standalone",debug_assertions))]
#[path="ordinary_four_stream_private_test.rs"] pub(super) mod four_stream_window;
#[path = "ordinary_startup_connected.rs"]
mod connected;
#[path = "ordinary_startup_disconnected_text.rs"]
mod disconnected_text;
#[path = "ordinary_startup_connected_checkpoint.rs"]
mod connected_checkpoint;
#[path = "ordinary_startup_cold_recent_context.rs"]
mod cold_recent;
#[path="ordinary_startup_background_chats.rs"]
mod background;
pub(super) use background::BackgroundChats;
#[path = "ordinary_startup_saved_turn.rs"]
mod saved_turn;
#[path="ordinary_startup_cli_reviewer.rs"]
mod reviewer;
#[path = "ordinary_startup_control_history.rs"]
mod control_history;
#[path = "ordinary_startup_exec_access.rs"]
mod exec_access;
use crate::muse_image_picker::{FilePoll, MuseImagePicker};
use musebench_platform::process::{SavedCliCheck, SavedCliDiagnostic, SavedMspReview};
#[path = "ordinary_cli_diagnostics.rs"]
mod diagnostics;

enum DiagnosticResult {
    Project(SavedCliDiagnostic),
    Account(String),
}

fn check_cli_account(
    profile: Arc<OrdinaryProfile>,
    image: &musebench_platform::windows_services::VerifiedMuseExecutable,
    selection: &str,
) -> Result<DiagnosticResult, ProcessError> {
    use diagnostics::{Auth, Billing};
    use musebench_platform::ordinary_profile::{NativeBillingMode, NativeBillingOwner};
    use musebench_platform::process::NativeAccountState;

    let deadline = Instant::now() + Duration::from_secs(18);
    let current = || Instant::now() < deadline && image.is_current_for(selection);
    if !current() {
        return Err(ProcessError::Disconnected);
    }
    let payer = NativeBillingOwner::open(profile.clone()).map_err(|_| ProcessError::Rejected)?;
    let before = payer.review().map_err(|_| ProcessError::Rejected)?;
    let source = match before.snapshot().mode {
        NativeBillingMode::Api => Billing::Api,
        NativeBillingMode::Account => Billing::Account,
        NativeBillingMode::Cli => Billing::Cli,
    };
    // The isolated account reader excludes API billing. Never substitute a
    // stored key, read usage, or open an interactive session to test access.
    let auth = if matches!(source, Billing::Api) {
        Auth::Unavailable
    } else {
        match OrdinaryWorker::read_saved_account(profile, image, selection, false, deadline, current) {
            Ok(receipt) => match receipt.state {
                NativeAccountState::AccountLogin => Auth::Account,
                NativeAccountState::ApiKey => Auth::Key,
                NativeAccountState::EnvironmentApiKey | NativeAccountState::EnvApiKey => Auth::EnvironmentKey,
                NativeAccountState::Unauthenticated | NativeAccountState::NotLoggedIn => Auth::SignedOut,
                NativeAccountState::None | NativeAccountState::Unknown => Auth::Unknown,
            },
            Err(ProcessError::Rejected) => Auth::Unavailable,
            Err(error) => return Err(error),
        }
    };
    let after = payer.review().map_err(|_| ProcessError::Disconnected)?;
    if !current() || before.snapshot() != after.snapshot() {
        return Err(ProcessError::Disconnected);
    }
    Ok(DiagnosticResult::Account(diagnostics::account_summary(
        image.cli_version(), source, auth,
    )))
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Check {
    #[default]
    Startup,
    RestrictedAccess,
    SwitchAccess,
    Host,
    Account,
    Models,
    Inventory,
    Connect,
    Turn,
}

#[path="ordinary_model_catalog_ui.rs"]
mod catalog_ui;
include!("ordinary_startup_saved_models.rs");

#[derive(Default)]
pub(super) struct LocalCli {
    owner: Option<Selection>,
    navigation: Option<musebench_platform::ordinary_profile::SavedChatNavigation>,
    review: Option<(Selection, Check)>,
    expanded: bool,
    composer_access: Option<(Selection, Check)>,
    access_options: bool,
    inventory: Option<musebench_core::msp_inventory::Inventory>,
    catalog: Option<OfflineCatalog>,
    catalog_browse: catalog_ui::Browse,
    previous_session: Option<(String,Instant)>,
    page: usize,
    picker: Option<MuseImagePicker>,
    checking_version: bool,
    version_serial: u64,
    version_notice: String,
    selection: String,
    prediction_image: Option<(String, Arc<musebench_platform::windows_services::VerifiedMuseExecutable>)>,
    attempt: u64,
    check: Check,
    reviewed_session: Option<SavedMspReview>,
    running: bool,
    uncertain: bool,
    last_completed: Option<Selection>,
    account_expiry: Option<(Instant, String, gpui_kit::Task<()>)>,
    live: connected::Live,
    disconnect_draft: Option<Arc<disconnected_text::Draft>>,
    checkpoint: Option<connected_checkpoint::Checkpoint>,
    cold_recent: cold_recent::OfflineUi,
    turn: saved_turn::SavedTurn,
    reviewer:reviewer::ReviewerUi,
    history: control_history::ControlHistory,
    access: Option<exec_access::RestrictedAccess>,
    notice: String,
}

impl LocalCli {
    pub(super) fn composing(&self,w:&mut Window,cx:&mut Context<OrdinaryStartupView>)->bool {self.disconnect_draft.is_some() || self.checkpoint.as_ref().is_some_and(|c| c.saving()) || self.live.composing(w,cx)}
    pub(super) fn prediction_image(&self, selected: &Selection) -> Option<(&str, &Arc<musebench_platform::windows_services::VerifiedMuseExecutable>)> {
        if self.owner.as_ref() != Some(selected) || self.uncertain || self.transitioning() { return None; }
        if !self.access.as_ref().is_some_and(|access| access.connection.is_connected()) && !self.live.connected() { return None; }
        let (selection,image) = self.prediction_image.as_ref()?;
        (selection == &self.selection).then_some((selection.as_str(),image))
    }
    pub(super) fn retire_disconnected_access(&mut self) {
        if self.access.as_ref().is_some_and(|a| !a.connection.is_connected()) {
            self.access = None;
            self.last_completed = None;
        }
    }
    pub(super) fn fence_uncertain_queue(&mut self) {
        self.uncertain = true;
        self.retire_disconnected_access();
        self.last_completed = None;
        self.notice = "The last queued run needs review. Check its saved receipt before trying again.".into();
    }
    pub(super) fn show_connection(&mut self) { self.expanded=true; }
    pub(in crate::ordinary_startup_view) fn queue_connection(&self)->Option<Arc<musebench_platform::process::SavedRestrictedConnection>>{self.access.as_ref().map(|a|a.connection.clone())}
    pub(super) fn connected_muse(&self)->bool {self.live.connected()}
    pub(super) fn owns_mobile_chat(&self, selection: &Selection) -> bool {
        self.owner.as_ref() == Some(selection) && self.picker.is_none()
    }
    pub(super) fn control_runtime(&self, selected: Option<&Selection>) -> serde_json::Value {
        let session = self.live.initialized();
        let restricted = self.access.as_ref().is_some_and(|a| a.connection.is_connected());
        let host_version = selected.and_then(|owner| {
            if !session && !restricted { return None; }
            self.prediction_image(owner).map(|(_, image)| image.cli_version())
        });
        let active = self.turn.active() || self.live.running_turn();
        serde_json::json!({"status":if active {"running"} else if session || restricted {"connected"} else {"disconnected"},
            "transport":if session {Some("msp")} else if restricted || active {Some("exec")} else {None},
            "hostVersion":host_version,"liveVerified":selected.is_some() && self.last_completed.as_ref()==selected,
            "sessionInitialized":session,"restrictedAccess":restricted,"needsAttention":self.uncertain || self.live.needs_attention()})
    }
    pub(super) fn transcript_running(&self, selected:&Selection)->bool {
        self.owner.as_ref()==Some(selected) && !self.uncertain && !self.live.needs_attention()
            && (self.turn.active() || self.live.running_turn())
    }
    pub(super) fn preview_blocked(&self) -> bool {
        self.transitioning() || self.turn.active() || self.live.running_turn() || self.live.needs_attention()
            || self.uncertain || self.review.is_some()
    }
    pub(super) fn busy(&self) -> bool {
        self.transitioning() || self.live.connected()
    }
    pub(super) fn transitioning(&self) -> bool {
        self.picker.is_some() || self.running || self.checking_version
    }
    pub(super) fn history_peer(&self) -> Option<(Arc<musebench_platform::process::InteractiveMspSession>, Arc<std::sync::Mutex<musebench_platform::ordinary_profile::OrdinaryMspSession>>)> {
        self.live.history_peer()
    }
    pub(super) fn leave(&mut self) {
        if self.disconnect_draft.is_some() { return; }
        self.account_expiry = None;
        self.cold_recent = Default::default();
        self.last_completed = None;
        self.review = None;
        self.reviewed_session = None;
        self.live.clear_review();
        self.turn.clear_review();
        self.reviewer=Default::default();
        self.history = Default::default();
        self.access = None;
        self.expanded = false;
        self.composer_access = None;
        self.access_options = false;
        self.inventory = None;
        self.catalog = None;
        self.catalog_browse=Default::default();
        self.previous_session=None;
        self.page = 0;
        self.prediction_image = None;
        self.owner = None;
        self.version_notice.clear();
        self.notice.clear();
    }
}

impl OrdinaryStartupView {
    pub(super) fn version_check_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let expected = Arc::downgrade(&self.saved.profile);
        let last = self.local_cli.version_serial;
        div().flex().flex_col().gap_1()
            .child("Verified Windows builds include 1.5.5-R11585.1 for chat with shell disabled, 1.5.1-R11278.1 and 1.4.14. This check runs only --version.")
            .child(Button::new("ordinary.settings.connection.version")
                .label("Check executable version…")
                .on_activate(busy || self.local_cli.busy() || self.local_cli.uncertain || !self.new_chat_process_available(),
                    cx.listener(move |this, _, w, cx| {
                        if expected.upgrade().is_some_and(|p| Arc::ptr_eq(&p, &this.saved.profile))
                            && this.local_cli.version_serial == last {
                            this.start_local_version_check(w, cx);
                        }
                    })))
            .child(div().id("ordinary.settings.connection.version.status").role(Role::Status)
                .child(if self.background_chats.version_cleanup_unknown {
                    "CLI shutdown could not be confirmed. Further checks are blocked.".to_owned()
                } else { self.local_cli.version_notice.clone() }))
    }

    fn start_local_version_check(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.opening || self.closing || self.local_cli.busy()
            || self.local_cli.uncertain || !self.new_chat_process_available()
            || self.selected_settings_category() != Some("connection") { return; }
        let Some(serial) = self.next_connection_attempt() else { return; };
        let profile = self.saved.profile.clone();
        let key = format!("{}-version-{serial}", self.saved.generation);
        let Ok(mut picker) = MuseImagePicker::begin(&key, w, cx) else {
            self.local_cli.version_notice = "Could not open the executable picker.".into();
            cx.notify();
            return;
        };
        self.local_cli.version_serial = serial;
        self.local_cli.checking_version = true;
        self.local_cli.version_notice = "Waiting for a verified executable…".into();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let mut failure = "Executable selection cancelled.";
            let image = loop {
                cx.background_executor().timer(Duration::from_millis(40)).await;
                let Ok(event) = this.update_in(cx, |v, window, cx| {
                    let current = !v.closing && !v.local_cli.uncertain && v.local_cli.checking_version
                        && v.local_cli.version_serial == serial && Arc::ptr_eq(&profile, &v.saved.profile)
                        && v.selected_settings_category() == Some("connection");
                    picker.poll(current, window, cx)
                }) else { return; };
                match event {
                    FilePoll::Waiting | FilePoll::Verifying => continue,
                    FilePoll::Ready(image) => break Some(image),
                    FilePoll::Failed => { failure = picker.failure_notice(); break None; }
                    FilePoll::Cancelled => break None,
                }
            };
            let mut uncertain = false;
            let notice = if let Some(image) = image {
                let version = image.cli_version();
                let owner = profile.clone();
                let result = cx.background_executor().spawn(async move {
                    OrdinaryWorker::check_local_cli_version(owner, &image, &key, Instant::now() + Duration::from_secs(5))
                }).await;
                match result {
                    Ok(true) => format!("Selected executable reported Muse CLI {version}. Workspace startup, sign-in and model access remain unchecked."),
                    Ok(false) => "The executable did not report its expected version.".into(),
                    Err(ProcessError::CleanupUnknown) => {
                        uncertain = true;
                        "CLI shutdown could not be confirmed. Further checks are blocked.".into()
                    }
                    Err(_) => "The local version check did not complete. Choose the original executable again.".into(),
                }
            } else { failure.to_owned() };
            drop(picker);
            let _ = this.update(cx, |v, cx| {
                if !Arc::ptr_eq(&profile, &v.saved.profile) { return; }
                v.background_chats.version_cleanup_unknown |= uncertain;
                if v.local_cli.version_serial == serial {
                    v.local_cli.checking_version = false;
                    v.local_cli.version_notice = if v.selected_settings_category() == Some("connection") && !v.closing {
                        notice
                    } else { String::new() };
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn muse_requires_recovery(&self) -> bool {
        self.background_chats.version_cleanup_unknown || self.local_cli.uncertain
    }

    pub(super) fn cli_target(&self) -> Option<Selection> {
        let target = self.selected.as_ref()?;
        if self.saved.sidebar.active.as_ref() != Some(target) {
            return None;
        }
        let task = target.task_id.as_ref()?;
        self.saved
            .sidebar.known_tasks()
            .any(|r| r.id == *task && r.project_id == target.project_id && r.mode == "muse")
            .then(|| target.clone())
    }

    pub(super) fn composer_restricted(&self) -> bool {
        self.local_cli.access.as_ref().is_some_and(|a| a.connection.is_connected())
    }

    pub(super) fn review_composer_access(&mut self, full: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.local_cli.live.connected() || self.selected_chat_busy() || self.closing
            || self.local_cli.uncertain || self.cli_target().is_none() { return; }
        let Some(owner) = self.cli_target() else { return };
        if self.local_cli.review.is_some() && self.local_cli.review != self.local_cli.composer_access { return; }
        self.local_cli.composer_access = None;
        self.local_cli.access_options = false;
        self.local_cli.live.clear_review();
        self.local_cli.review = None;
        self.local_cli.notice.clear();
        if full {
            if self.local_cli.access.is_some() {
                if !self.allow_native_navigation(w, cx) { return; }
                self.local_cli.access = None;
                self.local_cli.last_completed = None;
            }
            self.review_muse_connection(w, cx);
        } else if self.local_cli.access.is_none() {
            self.review_local_cli(Check::RestrictedAccess, cx);
        }
        let check = if full { Check::Connect } else { Check::RestrictedAccess };
        if self.local_cli.running || self.local_cli.review.as_ref() == Some(&(owner.clone(), check)) {
            self.local_cli.composer_access = Some((owner, check));
            self.local_cli.expanded = false;
        }
        cx.notify();
    }

    fn review_local_cli(&mut self, check: Check, cx: &mut Context<Self>) {
        let busy=if check==Check::RestrictedAccess {self.selected_chat_busy()}else{self.busy()};
        if busy || self.closing || self.local_cli.uncertain {
            return;
        }
        let Some(owner) = self.cli_target() else {
            return;
        };
        self.local_cli.review = None;
        self.local_cli.reviewed_session = None;
        if matches!(check, Check::Host | Check::Account | Check::Models | Check::RestrictedAccess) {
            self.local_cli.review = Some((owner, check));
            cx.notify();
            return;
        }
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let project = owner.project_id.clone();
        self.local_cli.running = true;
        let review = cx.background_executor().spawn(async move {
            OrdinaryWorker::review_saved_msp(
                profile,
                &project,
                &task,
                Instant::now() + Duration::from_secs(5),
            )
        });
        cx.spawn(async move |this, cx| {
            let result = review.await;
            let _ = this.update(cx, |this, cx| {
                if !std::sync::Arc::ptr_eq(&expected_profile, &this.saved.profile) {
                    return;
                }
                this.local_cli.running = false;
                if this.cli_target().as_ref() != Some(&owner) {
                    cx.notify();
                    return;
                }
                this.local_cli.owner = Some(owner.clone());
                this.local_cli.notice = match result {
                    Ok(Some(saved)) => {
                        this.local_cli.reviewed_session = Some(saved);
                        this.local_cli.review = Some((owner, check));
                        String::new()
                    }
                    Ok(None) => {
                        "This chat has no eligible saved interactive session to inspect.".into()
                    }
                    Err(_) => "Could not verify the saved session for this chat.".into(),
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn cli_operation_owner(&self,check:Check)->Option<Selection>{
        if check==Check::Turn && self.local_cli.reviewer.request.is_some(){self.reviewer_target()}else{self.cli_target()}
    }
    fn select_local_cli(&mut self, check: Check, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_cli(check, false, window, cx);
    }

    fn choose_cli(&mut self, check: Check, installed: bool, window: &mut Window, cx: &mut Context<Self>) {
        if installed && (check != Check::Turn || !self.inline_review_current(window, cx)) { return; }
        if check==Check::SwitchAccess {return;}
        if check == Check::Connect && self.unapproved_connection_hooks() { return; }
        let busy=if matches!(check,Check::Connect|Check::RestrictedAccess){self.selected_chat_busy()}else{self.busy()};
        if busy || self.closing || self.local_cli.uncertain {
            return;
        }
        if !matches!(check, Check::Connect | Check::RestrictedAccess) {
            self.local_cli.composer_access = None;
        }
        if self.background_chats.version_cleanup_unknown {
            self.local_cli.notice = "CLI shutdown could not be confirmed. Further checks are blocked.".into();
            cx.notify();
            return;
        }
        if !self.new_chat_process_available(){
            self.local_cli.notice="Four other chats hold a connection or await shutdown confirmation. Open one to review it before starting another.".into();cx.notify();return;
        }
        let Some(owner) = self.cli_operation_owner(check) else {
            return;
        };
        if matches!(check, Check::Turn | Check::Connect | Check::RestrictedAccess) && !self.allow_native_navigation(window, cx) {
            return;
        }
        if check != Check::Startup && self.local_cli.review.take() != Some((owner.clone(), check)) {
            return;
        }
        self.local_cli.inventory = None;
        self.local_cli.catalog = None;
        self.local_cli.page = 0;
        self.local_cli.review = None;
        let Some(attempt) = self.next_connection_attempt() else {
            return;
        };
        self.local_cli.attempt = attempt;
        self.local_cli.account_expiry = None;
        let selection = format!("{}-cli-{attempt}", self.saved.generation);
        if self.local_cli.owner.as_ref()!=Some(&owner){self.local_cli.catalog_browse=Default::default();}
        self.local_cli.owner = Some(owner);
        #[cfg(all(test,feature="standalone",debug_assertions))]
        if installed {
            if let Some((image, selection)) = self.fixture_chat_discovery.take() {
                self.local_cli.selection = selection.clone();
                let picker = MuseImagePicker::private_window_lifetime(&selection, window);
                self.execute_saved_turn(image, picker, window, cx);
                return;
            }
            // Ordinary test sends are restricted to an explicitly armed inert
            // peer. Only the sign-out probe can discover the installed image,
            // and its platform worker refuses admission even if signed in.
            if !matches!(std::env::var("MB_TEST_FEATURES").as_deref(), Ok("enter-signed-out" | "enter-overlap")) {
                self.inline_picker_failure(check, false);
                cx.notify();
                return;
            }
        }
        let picker = if installed {
            MuseImagePicker::begin_installed(&selection, window)
        } else {
            MuseImagePicker::begin(&selection, window, cx)
        };
        match picker {
            Ok(picker) => {
                self.local_cli.picker = Some(picker);
                self.local_cli.check = check;
                self.local_cli.selection = selection;
                self.local_cli.notice = if installed { "Checking Muse Code…" } else { "Select the Muse CLI executable." }.into();
            }
            Err(_) => {
                if check == Check::Connect { self.local_cli.live.clear_review(); }
                self.local_cli.notice = "Could not open the Muse CLI file picker.".into();
                self.inline_picker_failure(check, false);
                cx.notify();
                return;
            }
        }
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(40))
                    .await;
                if !this
                    .update_in(cx, |this, window, cx| this.poll_local_cli(window, cx))
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn poll_local_cli(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let current = !self.closing
            && self.local_cli.owner == self.cli_operation_owner(self.local_cli.check)
            && self.section == Section::Code;
        let Some(mut picker) = self.local_cli.picker.take() else {
            return false;
        };
        let image = match picker.poll(current, window, cx) {
            FilePoll::Waiting => {
                self.local_cli.picker = Some(picker);
                return true;
            }
            FilePoll::Verifying => {
                self.local_cli.notice = "Checking the selected executable…".into();
                self.local_cli.picker = Some(picker);
                cx.notify();
                return true;
            }
            FilePoll::Ready(image) if current => image,
            FilePoll::Cancelled => {
                if self.local_cli.check == Check::Connect { self.local_cli.live.clear_review(); }
                self.local_cli.composer_access = None;
                self.local_cli.notice = "Selection cancelled.".into();
                self.inline_picker_failure(self.local_cli.check, true);
                cx.notify();
                return false;
            }
            _ => {
                if self.local_cli.check == Check::Connect { self.local_cli.live.clear_review(); }
                self.local_cli.notice = if current {
                    format!("{} Protocol, catalog and sign-in unchecked.", picker.failure_notice())
                } else {
                    "The selection changed. Choose the CLI again.".into()
                };
                if current { self.inline_picker_failure(self.local_cli.check, false); }
                cx.notify();
                return false;
            }
        };
        let Some(owner) = self.cli_operation_owner(self.local_cli.check) else {
            return false;
        };
        let Some(task) = owner.task_id.clone() else {
            return false;
        };
        let selection = self.local_cli.selection.clone();
        let profile = self.saved.profile.clone();
        let payload = self.saved.inputs.clone();
        if self.local_cli.check == Check::RestrictedAccess {
            self.connect_restricted_access(owner, image, picker, cx);
            return false;
        }
        if self.local_cli.check == Check::Turn {
            if self.local_cli.turn.inline() && !self.inline_review_current(window, cx) {
                self.interrupt_inline_send(cx);
                return false;
            }
            self.execute_saved_turn(Arc::new(image), picker, window, cx);
            return false;
        }
        if self.local_cli.check == Check::Connect {
            self.open_reviewed_muse(image, picker, window, cx);
            return false;
        }
        let check = match self.local_cli.check {
            Check::RestrictedAccess | Check::Connect | Check::Turn | Check::SwitchAccess => unreachable!(),
            Check::Account => None,
            Check::Startup => Some(SavedCliCheck::RestrictedStartup),
            Check::Host => Some(SavedCliCheck::ReviewedInteractiveCapabilities),
            Check::Models => Some(SavedCliCheck::ReviewedModels),
            Check::Inventory => {
                let Some(review) = self.local_cli.reviewed_session.take() else {
                    return false;
                };
                Some(SavedCliCheck::ReviewedSavedInventory(review))
            }
        };
        self.local_cli.running = true;
        self.local_cli.notice = if check.is_none() {
            "Checking this profile’s billing method and CLI sign-in…".into()
        } else {
            "Checking Muse CLI against the selected project's configuration…".into()
        };
        let attempt = self.local_cli.attempt;
        let expected = owner.clone();
        let cli_version = image.cli_version();
        let job = cx.background_executor().spawn(async move {
            let mut startup_failure = None;
            let result = match check {
                None => check_cli_account(profile, &image, &selection),
                Some(check) => OrdinaryWorker::check_saved_cli_with_readiness(
                    profile,
                    &owner.project_id,
                    &task,
                    &image,
                    &selection,
                    check,
                    &payload.app_image(),
                    Instant::now() + Duration::from_secs(22),
                    |reason| startup_failure = reason,
                ).map(DiagnosticResult::Project),
            };
            (result, chrono::Local::now(), Instant::now(), startup_failure)
        });
        // The picker owns a UI-thread platform runtime. Hold it until the
        // supervised CLI closes, so its executable grant stays valid.
        cx.spawn_in(window, async move |this, cx| {
            let (result, checked_at, completed, startup_failure) = job.await;
            drop(picker);
            let _ = this.update(cx, |this, cx| {
                let uncertain = matches!(result, Err(ProcessError::CleanupUnknown));
                if this.local_cli.attempt != attempt {
                    // A late completion must never clear a newer operation.
                    this.local_cli.uncertain |= uncertain;
                    cx.notify();
                    return;
                }
                this.local_cli.running = false;
                this.local_cli.uncertain |= uncertain;
                if this.closing || this.section != Section::Code
                    || this.local_cli.owner.as_ref() != Some(&expected)
                    || this.cli_operation_owner(this.local_cli.check).as_ref() != Some(&expected)
                {
                    this.local_cli.catalog = None;
                    this.local_cli.inventory = None;
                    cx.notify();
                    return;
                }
                use diagnostics::Evidence;
                let report = |evidence| diagnostics::summary(cli_version, evidence);
                use DiagnosticResult::Project;
                let account_snapshot = matches!(&result, Ok(DiagnosticResult::Account(_)));
                let notice = match result {
                    Ok(DiagnosticResult::Account(message)) => message,
                    Ok(Project(SavedCliDiagnostic::RestrictedStartup)) => format!("Sandbox, configuration and echo checks passed. Muse CLI exited.\n{}", report(Evidence::Startup)),
                    Ok(Project(SavedCliDiagnostic::Models(rows,review))) => {
                        match OfflineCatalog::new(rows,review){
                            Some(catalog)=>{
                                let message = diagnostics::summary(cli_version, Evidence::Catalog {
                                    source: &catalog.source,
                                    count: catalog.entries.len(),
                                });
                                this.local_cli.catalog_browse.refresh(&catalog.source_key);
                                this.local_cli.catalog=Some(catalog);
                                message
                            }
                            None=>report(Evidence::Catalog { source: "", count: 0 }),
                        }
                    }
                    Ok(Project(SavedCliDiagnostic::Interactive(r))) => {
                        let capabilities=diagnostics::host_capabilities(r.session_mcp,r.sandbox_available,r.ask_me_available);
                        format!("Host {} exited.\n{capabilities}\n{}",r.host_version,report(Evidence::Host))
                    }
                    Ok(Project(SavedCliDiagnostic::Inventory(rows))) => {
                        let count=rows.servers.len()+rows.omitted;
                        this.local_cli.inventory=Some(rows);
                        format!("Muse reported {count} servers for the saved session and exited.\n{}", report(Evidence::Inventory))
                    }
                    Err(ProcessError::CleanupUnknown) => "Muse CLI shutdown could not be confirmed. Reopen the workspace before checking again.".into(),
                    Err(error) => {
                        let operation = match this.local_cli.check {
                            Check::Account => "Sign-in and billing check",
                            Check::Models => "Model discovery",
                            Check::Host => "Interactive host inspection",
                            Check::Inventory => "Saved session inspection",
                            _ => "Restricted startup",
                        };
                        let next = match error {
                            ProcessError::MigrationRecoveryRequired | ProcessError::ProjectCheckRecoveryRequired => error.to_string(),
                            _ if this.local_cli.check == Check::Account => "Recheck the selected CLI and billing method in Settings → Billing.".into(),
                            ProcessError::Disconnected => "The check lost its connection. Recheck the active chat and CLI selection.".into(),
                            _ if this.local_cli.check == Check::Startup && startup_failure.is_some() => startup_failure.unwrap_or_default().into(),
                            _ => "Review the selected project and profile before retrying.".into(),
                        };
                        format!("{}\n{next}", report(Evidence::Incomplete { operation }))
                    }
                };
                let stamp = checked_at.format("%Y-%m-%d %H:%M:%S %:z").to_string();
                this.local_cli.notice = format!("{notice}\nSnapshot · {stamp} · Run the check again after changes.");
                if account_snapshot {
                    // Match the existing offline catalog's two-minute presentation
                    // window. Expiry never triggers another account read.
                    let expires = completed + Duration::from_secs(120);
                    let timer = cx.spawn(async move |view, cx| {
                        cx.background_executor().timer(expires.saturating_duration_since(Instant::now())).await;
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                    this.local_cli.account_expiry = Some((expires, this.local_cli.notice.clone(), timer));
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
        false
    }

    fn access_actions() -> Div {
        let row = div().flex().flex_wrap().justify_end().gap_2();
        #[cfg(all(test,feature="standalone",debug_assertions))]
        let row = row.on_children_prepainted(private_window::chat_enter::remember_cancel);
        row
    }

    pub(super) fn composer_access_current(&self) -> bool {
        let cli = &self.local_cli;
        cli.composer_access.as_ref().is_some_and(|(owner, check)| {
            !cli.expanded && !cli.live.connected() && self.cli_target().as_ref() == Some(owner)
                && !cli.turn.active() && (cli.review.as_ref() == cli.composer_access.as_ref()
                    || (cli.review.is_none() && (cli.transitioning() || !cli.notice.is_empty())
                        && (cli.check == *check || *check == Check::Connect)))
        })
    }

    pub(super) fn composer_access_card(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        if !self.composer_access_current() { return None; }
        let cli = &self.local_cli;
        let full = matches!(cli.composer_access, Some((_, Check::Connect)));
        let disabled = self.selected_chat_busy() || cli.uncertain || self.closing;
        let body = div().flex().flex_col().min_w_0().w_full().gap_2().text_size(px(13.));
        let body = if cli.review.is_none() {
            let owner = cli.composer_access.clone();
            body.child(cli.notice.clone()).children((!cli.transitioning()).then(||
                Button::new("access.dismiss").ghost().compact().rounded_full().label("Dismiss")
                    .on_activate(false, cx.listener(move |v,_,_,cx| {
                        if v.local_cli.composer_access == owner && !v.local_cli.transitioning() {
                            v.local_cli.composer_access = None;
                            cx.notify();
                        }
                    }))))
        } else if full {
            self.confirm_connection_controls(body, disabled, cx)
        } else {
            self.confirm_restricted_access(body, disabled, cx)
        };
        let title = if full { "Full access" } else { "Restricted access" };
        Some(div().w_full().min_w_0().flex_shrink_0().mb_2().p_3().rounded(px(18.))
            .bg(cx.theme().popover).border_1().border_color(cx.theme().border)
            .child(div().id("composer.access.review").role(Role::Group).aria_label(title)
                .max_h(px((f32::from(window.viewport_size().height)*0.38).clamp(120.,340.)))
                .overflow_y_scroll().flex().flex_col().gap_2()
                .child(div().flex().items_center().justify_between().flex_shrink_0()
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
                        .text_color(if full { rgb(0xffa462).into() } else { cx.theme().primary }).child(title))
                    .children(full.then(|| self.access_options_button(disabled, cx)).flatten()))
                .child(body.flex_shrink_0())))
    }

    pub(super) fn cli_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        if let Some(draft) = &self.local_cli.disconnect_draft {
            return self.disconnected_text_panel(draft, cx);
        }
        let selected_busy=self.selected_chat_busy();
        let mut row = div().flex().flex_wrap().items_center().gap_2();
        if self.local_cli.turn.inline() && !self.local_cli.live.connected() && !self.local_cli.expanded {
            return row;
        }
        if self.local_cli.turn.active() {
            return self.active_saved_turn(cx);
        }
        if let Some(panel) = self.reviewer_stop_outcome(cx) { return panel; }
        let Some(owner)=self.cli_target() else{
            let Some(owner)=self.reviewer_target() else{return row;};
            let disabled=busy || self.local_cli.uncertain || self.closing;
            if self.local_cli.review.as_ref()==Some(&(owner,Check::Turn)){
                if let Some(request)=self.local_cli.reviewer.request.as_ref(){return self.reviewer_confirm(request,disabled,cx);}
            }
            let panel=self.reviewer_controls(disabled,cx);
            return if self.local_cli.notice.is_empty(){panel}else{
                panel.child(div().id("ordinary.saved.reviewer.notice").role(Role::Status).child(self.local_cli.notice.clone()))
            };
        };
        if self.local_cli.live.connected() {
            return self.connected_muse_controls(cx).children(self.connected_checkpoint_controls(cx));
        }
        if let Some(panel) = self.connected_checkpoint_controls(cx) {
            row = row.child(panel);
        }
        let disabled = busy || self.local_cli.uncertain || self.closing;
        if self.composer_access_current() { return row; }
        if !self.local_cli.expanded && !self.chat_tools_expanded && self.saved.inputs.worker().is_none() {
            return row;
        }
        row = row.child(
            Button::new("ordinary.saved.cli.panel").ghost().icon(ShellIcon::Plug)
                .label(if self.local_cli.expanded {
                    "Hide Muse connection"
                } else {
                    "Muse connection"
                })
                .on_activate(
                    selected_busy,
                    cx.listener(|this, _, _, cx| {
                        this.local_cli.expanded = !this.local_cli.expanded;
                        this.local_cli.review = None;
                        cx.notify();
                    }),
                ),
        );
        if !self.local_cli.expanded {
            return row;
        }
        row = row.child(self.cold_recent_controls(disabled, cx));
        if self.local_cli.cold_recent.reviewing() { return row; }
        row = row.child(
            Button::new("ordinary.saved.cli.check")
                .label("Check local Muse CLI")
                .on_activate(
                    disabled,
                    cx.listener(|this, _, w, cx| this.select_local_cli(Check::Startup, w, cx)),
                ),
        );
        if let Some((_, check)) = self
            .local_cli
            .review
            .as_ref()
            .filter(|(reviewed, _)| reviewed == &owner)
        {
            let check = *check;
            let text = match check {
                Check::SwitchAccess => return self.confirm_access_change(row,selected_busy || self.local_cli.uncertain || self.closing,cx),
                Check::RestrictedAccess => return self.confirm_restricted_access(row, selected_busy || self.local_cli.uncertain || self.closing, cx),
                Check::Turn => return self.saved_turn_confirm(selected_busy || self.local_cli.uncertain || self.closing, cx),
                Check::Connect => return self.confirm_connection_controls(row, selected_busy || self.local_cli.uncertain || self.closing, cx),
                Check::Models => "Read the model list with your selected Muse CLI and configured provider. This may contact the provider. No chat is opened and no prompt is sent.",
                Check::Account => "Read this profile’s billing method. For account or CLI billing, the selected CLI may contact Muse to check sign-in. API billing skips the sign-in check. No chat, model request or usage refresh.",
                Check::Inventory => {
                    "Resume the saved Muse session briefly with Full access to read its connected tool servers. The host receives the app’s public page reader configuration and closes after the inventory is read."
                }
                _ => {
                    "The interactive host starts briefly with Full access to read its identity and permission profiles. It closes without opening a session."
                }
            };
            row = row
                .child(div().child(text))
                .child(
                    Button::new("ordinary.saved.cli.confirm-host")
                        .label(match check {
                            Check::Models => "Choose CLI and read models",
                            Check::Account => "Choose CLI and check sign-in",
                            _ => "Use Full access for this check",
                        })
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, w, cx| this.select_local_cli(check, w, cx)),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.cli.cancel-host")
                        .label("Cancel")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.local_cli.review = None;
                                cx.notify();
                            }),
                        ),
                );
        } else {
            row = row.child(self.reviewer_controls(disabled,cx));
            row = self.restricted_access_controls(row, selected_busy || self.local_cli.uncertain || self.closing, cx);
            row = row.child(
                Button::new("ordinary.saved.cli.saved-responses")
                    .label("Saved Muse requests")
                    .on_activate(busy || self.closing, cx.listener(|this, _, _, cx| this.read_control_history(cx))),
            );
            if self.local_cli.owner.as_ref() == Some(&owner) {
                row = row.child(self.render_control_history(busy, cx));
            }
            row = row.child(
                Button::new("ordinary.saved.cli.last-turn")
                    .label("Review last Muse run")
                    .on_activate(
                        busy || self.closing,
                        cx.listener(|this, _, w, cx| this.read_last_saved_turn(w, cx)),
                    ),
            );
            let access_owner=owner.clone();
            let access_attempt=self.local_cli.attempt;
            let restricted=self.local_cli.access.is_some();
            row = row.child(
                Button::new("ordinary.saved.cli.review-connect")
                    .label(if self.local_cli.uncertain {
                        "Review last Muse connection"
                    } else if self.local_cli.access.is_some() {
                        "Disconnect restricted access and review Full access…"
                    } else {
                        "Review Muse connection…"
                    })
                    .on_activate(
                        selected_busy || self.closing,
                        cx.listener(move|this, _, w, cx| {
                            if this.cli_target().as_ref()!=Some(&access_owner) || this.local_cli.attempt!=access_attempt
                                || this.local_cli.access.is_some()!=restricted || this.local_cli.live.connected(){return;}
                            if restricted{
                                if this.selected_chat_busy() || this.closing || this.local_cli.uncertain || !this.allow_native_navigation(w,cx){return;}
                                this.local_cli.access=None;
                                this.local_cli.last_completed=None;
                            }
                            this.review_muse_connection(w,cx);
                        }),
                    ),
            );
            for (id, label, check) in [
                (
                    "ordinary.saved.cli.review-account",
                    "Check sign-in and billing…",
                    Check::Account,
                ),
                (
                    "ordinary.saved.cli.review-models",
                    "Read models without opening a chat…",
                    Check::Models,
                ),
                (
                    "ordinary.saved.cli.review-host",
                    "Inspect interactive host…",
                    Check::Host,
                ),
                (
                    "ordinary.saved.cli.review-inventory",
                    "Read saved session tools…",
                    Check::Inventory,
                ),
            ] {
                row = row.child(Button::new(id).label(label).on_activate(
                    disabled,
                    cx.listener(move |this, _, _, cx| {
                        this.review_local_cli(check, cx);
                    }),
                ));
            }
        }
        if self.local_cli.owner.as_ref()==Some(&owner) && self.local_cli.review.is_none(){
            row=row.child(self.offline_model_controls(&owner,disabled,cx));
        }
        if let Some(list) = self
            .local_cli
            .inventory
            .as_ref()
            .filter(|_| self.local_cli.owner.as_ref() == Some(&owner))
        {
            let offset = self.local_cli.page * 10;
            for server in list.servers.iter().skip(offset).take(10) {
                row = row.child(div().child(format!(
                    "{} · {} · {} · {}",
                    server.name, server.source, server.transport, server.oauth
                )));
            }
            if self.local_cli.page > 0 {
                row = row.child(
                    Button::new("ordinary.saved.cli.previous")
                        .label("Previous servers")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.local_cli.page = this.local_cli.page.saturating_sub(1);
                                cx.notify();
                            }),
                        ),
                );
            }
            if offset + 10 < list.servers.len() {
                row = row.child(
                    Button::new("ordinary.saved.cli.next")
                        .label("More servers")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.local_cli.page += 1;
                                cx.notify();
                            }),
                        ),
                );
            }
            if list.omitted > 0 {
                row = row.child(div().child(format!(
                    "{} additional servers omitted by the inventory limit.",
                    list.omitted
                )));
            }
        }
        if self.local_cli.owner.as_ref() == Some(&owner) && !self.local_cli.notice.is_empty() {
            // A parked chat can return after its timer fired in the background.
            let notice = match &self.local_cli.account_expiry {
                Some((expires, snapshot, _)) if snapshot == &self.local_cli.notice && Instant::now() >= *expires =>
                    "Sign-in and billing snapshot expired. Run the check again to refresh.".to_owned(),
                _ => self.local_cli.notice.clone(),
            };
            row = row.child(
                div()
                    .id("ordinary.saved.cli.notice")
                    .role(Role::Status)
                    .aria_label(notice.clone())
                    .child(notice),
            );
        }
        row
    }
}
