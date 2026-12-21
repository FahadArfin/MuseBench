//! Separate continuation window. The caller retains the sole process/profile owner.
#[path = "measurement_workspace_shell.rs"]
mod workspace_measurement;
#[path = "continuation_idle_shell.rs"]
mod idle_shell;
#[path = "measurement_finance_shell.rs"]
mod finance_measurement;
#[path = "measurement_work_shell.rs"]
mod prepared_work_shell;
use crate::{
    accessibility::{bind_frame_control_actions, FrameActionToken, FrameControlSemantics},
    app_control::{inspect_window, now_ms, ControlHandle, InspectedControl, UiCall, UiRequests},
    host_service::HostHandle,
    work::WorkPanel,
    work_service::WorkServiceHandle,
};
#[path = "work_destination_lifecycle.rs"]
pub(crate) mod lifecycle;
#[path = "continuation_observation.rs"]
pub(crate) mod observation;
use gpui_kit::component::Disableable;
use gpui_kit::*;
use musebench_core::{app_control::*, work_library::WorkNavigation};
use musebench_platform::{
    accessibility::{AccessibilityAction, FocusOwner},
    background::{CloseGate, OwnerReceipt},
    services::NativeActionContext,
};
use observation::NativeObservation;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::json;
use std::{cell::RefCell, collections::BTreeMap, rc::Rc, time::Duration};

pub struct WindowIdentity {
    pub generation: String,
    pub native_generation: u64,
    pub window_id: String,
}
/// A surface owns persistence and may return a receipt only after its real drain.
/// Begin must fence new edits; both operations must be nonblocking on GPUI.
#[derive(Clone, Debug)]
pub enum SurfaceClose {
    Begin { request_id: String },
    Poll { request_id: String },
}
pub type CloseBinding = Rc<dyn Fn(SurfaceClose, &mut Window, &mut App) -> Option<OwnerReceipt>>;
pub type VisibilityBinding = Rc<dyn Fn(bool, &mut Window, &mut App) -> Result<(), &'static str>>;
pub type ResumeBinding = Rc<dyn Fn(&str, &mut Window, &mut App) -> bool>;
pub type SnapshotBinding = Rc<dyn Fn(&App) -> serde_json::Value>;
#[derive(Default, Clone)]
pub struct SurfaceHooks {
    pub visibility: Option<VisibilityBinding>,
    pub resume_close: Option<ResumeBinding>,
    pub snapshot: Option<SnapshotBinding>,
}
pub type LifecycleBindings = Rc<RefCell<BTreeMap<String, SurfaceHooks>>>;
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NativeRoute {
    Work,
    #[allow(
        dead_code,
        reason = "Retained typed navigation destination; current host requests routes by identity"
    )]
    Code,
    #[allow(
        dead_code,
        reason = "Retained typed navigation destination; current host requests routes by identity"
    )]
    Settings,
}
impl NativeRoute {
    fn id(self) -> &'static str {
        match self {
            Self::Work => "work",
            Self::Code => "code",
            Self::Settings => "settings",
        }
    }
}
#[derive(Clone, Default)]
pub struct NavigationInbox(Rc<RefCell<Vec<(String, NativeRoute)>>>);
impl NavigationInbox {
    /// Internal native owner callback; deliberately absent from app-control.
    pub fn request(&self, source_owner: &str, route: NativeRoute) -> bool {
        let mut queue = self.0.borrow_mut();
        if queue.len() >= 32 || source_owner.is_empty() || source_owner.len() > 200 {
            return false;
        }
        queue.push((source_owner.into(), route));
        true
    }
}
pub struct NativeSurface {
    pub view: AnyView,
    pub owner_id: String,
    pub close: CloseBinding,
}
pub type NativeConstructor =
    Rc<dyn Fn(&HostHandle, &mut Window, &mut App) -> Result<NativeSurface, &'static str>>;
pub type WorkConstructor = Rc<
    dyn Fn(
        WorkNavigation,
        &HostHandle,
        &mut Window,
        &mut App,
    ) -> Result<NativeSurface, &'static str>,
>;
#[derive(Default)]
pub struct NativeBindings {
    pub work_profile: Option<std::sync::Arc<musebench_platform::profile::PilotProfile>>,
    pub(crate) measurement_root: Option<Rc<RefCell<crate::MeasurementRoot>>>,
    pub code: Option<NativeConstructor>,
    pub code_schedules: Option<NativeConstructor>,
    /// Library is the only Personal semantic target accepted by this seam.
    pub personal_library: Option<NativeConstructor>,
    pub finance: Option<NativeConstructor>,
    pub work_navigation: Option<WorkConstructor>,
    pub settings: Option<NativeConstructor>,
    /// Sites is a Work destination; Spaces/Mobile are Settings services.
    pub sites: Option<NativeConstructor>,
    pub spaces: Option<NativeConstructor>,
    pub mobile: Option<NativeConstructor>,
    pub lifecycle: LifecycleBindings,
    pub navigation: NavigationInbox,
}

/// Fallible ownership acquisition happens before entering GPUI's entity builder.
/// This opaque value is consumed exactly once by its owning window.
pub struct PreparedContinuation {
    host: HostHandle,
    control: ControlHandle,
    requests: UiRequests,
    identity: WindowIdentity,
    bindings: NativeBindings,
    observation: NativeObservation,
    work_service: WorkServiceHandle,
}
pub fn prepare(
    host: HostHandle,
    control: ControlHandle,
    requests: UiRequests,
    identity: WindowIdentity,
    bindings: NativeBindings,
) -> Result<PreparedContinuation, &'static str> {
    if control.lifecycle_snapshot()["windowGeneration"] != identity.generation {
        return Err("wrong-window-generation");
    }
    let observation = NativeObservation::new(
        identity.native_generation,
        identity.window_id.clone(),
        control.clone(),
    )?;
    // Preparation runs before application.run; only this bootstrap path may
    // wait briefly for admission. Lazy UI constructors remain nonblocking.
    let work_service = host
        .new_work_channel_for_startup(Duration::from_secs(8))
        .map_err(|_| "work-unavailable")?;
    Ok(PreparedContinuation {
        host,
        control,
        requests,
        identity,
        bindings,
        observation,
        work_service,
    })
}
impl PreparedContinuation {
    pub fn build(
        self,
        window: &mut Window,
        cx: &mut Context<ContinuationShell>,
    ) -> ContinuationShell {
        ContinuationShell::build_prepared(self, window, cx)
    }
}

struct AttachedSurface {
    view: AnyView,
    owner_id: String,
    close: CloseBinding,
}
struct Closing {
    host_shutdown: bool,
    gate: CloseGate,
    request_id: String,
    recorded: Vec<String>,
    painted: bool,
    preflight: lifecycle::GlobalPreflight,
    preflight_attempts: u16,
}
// Weak reference preserves the single retained owner without extending its lifetime.
enum MixedScheduleStep<'a> { Activity, Action(&'a crate::continuation_measurement_contract::MeasurementAction) }
struct MixedStartupBinding {
    workspace: WeakEntity<crate::code_workspace::CodeWorkspace>,
    chat: WeakEntity<crate::code_context::CodeContextView>,
    request: Option<crate::continuation_measurement_ledger::InputRequest>,
    issued: bool,
}
struct MixedEditorBinding {
    entity: WeakEntity<crate::work_destination::WorkDestination>,
    owner_id: String,
    item_id: String,
}
struct DestinationClosing {
    owner_id: String,
    request_id: String,
    receipt: Option<OwnerReceipt>,
}
pub struct ContinuationShell {
    host: HostHandle,
    control: ControlHandle,
    requests: UiRequests,
    identity: WindowIdentity,
    bindings: NativeBindings,
    work: Entity<WorkPanel>,
    work_events: Rc<RefCell<Vec<WorkNavigation>>>,
    attached: BTreeMap<String, AttachedSurface>,
    route: String,
    route_epoch: u64,
    disposed: bool,
    visibility_unknown: bool,
    observation: NativeObservation,
    focus: BTreeMap<String, FocusHandle>,
    pending_navigation: Option<UiCall>,
    pending_background: Option<crate::platform_host::WindowAction>,
    closing: Option<Closing>,
    close_serial: u64,
    destination_closing: Option<DestinationClosing>,
    window_visible: bool,
    _subscriptions: Vec<Subscription>,
    measurement_owner:
        Option<Rc<RefCell<crate::continuation_measurement_runtime::MeasurementRunOwner>>>,
    measurement_mixed_editor: Option<MixedEditorBinding>,
    measurement_mixed_startup: Option<MixedStartupBinding>,
    prepared_workspace: workspace_measurement::WorkspaceSchedule,
    measurement_prephase_stage: u8,
    measurement_guarded_stage: u8,
    measurement_idle_stage: u8,
    measurement_idle_view: Option<Rc<RefCell<crate::code_context::measurement_idle::IdleCodeViewOwner>>>,
    measurement_guarded_chat_routed: bool,
    measurement_trace_mark: u8,
    measurement_code_consumer: Option<crate::measurement_code_consumer::CodeMeasurementConsumer>,
    measurement_finance_consumer: Option<crate::finance::measurement_consumer::PreparedFinanceConsumer>,
    measurement_work_consumer: Option<crate::measurement_work_consumer::PreparedWorkConsumer>,
    measurement_prephase_proof: Option<crate::continuation_measurement_code::CodeStartupProof>,
    measurement_startup_failed: bool,
    measurement_startup_acquired: bool,
    measurement_failure_reason: Option<&'static str>,
    measurement_input_handoff: crate::continuation_measurement_input_handoff::InputHandoff,
    status: String,
}
impl ContinuationShell {
    fn build_prepared(
        prepared: PreparedContinuation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let PreparedContinuation {
            host,
            control,
            requests,
            identity,
            bindings,
            observation,
            work_service,
        } = prepared;
        let work_events = Rc::new(RefCell::new(Vec::new()));
        let events = work_events.clone();
        let work =
            cx.new(|_| WorkPanel::new(work_service, move |event| events.borrow_mut().push(event)));
        if let Some(profile) = &bindings.work_profile {
            let _ = work.update(cx, |panel, _| {
                panel.attach_files(&host, profile.clone(), window)
            });
        }
        let fixture_work = work.downgrade();
        crate::continuation_workloads::surfaces::register(
            "work-library",
            Rc::new(move |action, window, cx| {
                fixture_work
                    .update(cx, |view, cx| view.continuation_action(action, window, cx))
                    .map_err(|_| "native Work library closed".to_owned())?
            }),
        );
        if crate::native_work_golden::enabled() {
            let golden_work = work.downgrade();
            crate::native_work_golden::register(
                "library",
                Rc::new(move |ticket, _, cx| {
                    if ticket.operation == crate::native_work_golden::GoldenOperation::Create {
                        let kind = crate::native_work_golden::creation_kind()
                            .ok_or("Native Create plan absent")?;
                        let kind = serde_json::from_value(serde_json::Value::String(kind))
                            .map_err(|_| "Native Create kind rejected")?;
                        let value = golden_work
                            .update(cx, |view, _| view.golden_create(ticket.id, kind))
                            .map_err(|_| "Golden Work owner closed".to_string())??;
                        return Ok(value.map(|(receipt, empty_inventory)| {
                            crate::native_work_golden::GoldenAdapterObservation::Created {
                                receipt,
                                empty_inventory,
                            }
                        }));
                    }
                    let id = crate::native_work_golden::planned_item()
                        .ok_or("Golden native plan absent")?;
                    let requested = golden_work
                        .update(cx, |view, _| view.golden_open(&id))
                        .map_err(|_| "Golden Work owner closed".to_string())??;
                    if requested && crate::native_work_golden::creation_case() {
                        return Ok(Some(
                            crate::native_work_golden::GoldenAdapterObservation::OpenRequested,
                        ));
                    }
                    Ok(None)
                }),
            );
        }
        let focus = [
            "work",
            "code",
            "codeSchedules",
            "library",
            "finance",
            "settings",
            "sites",
            "spaces",
            "mobile",
        ]
        .into_iter()
        .map(|id| (id.to_owned(), cx.focus_handle()))
        .collect();
        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = weak.update(cx, |this, cx| match this.host.background_enabled() {
                Ok(true) if this.closing.is_none() => {
                    if this
                        .surface_visibility(&this.route, false, window, cx)
                        .is_ok()
                        && set_owned_window_visibility(window, false)
                    {
                        this.window_visible = false;
                        this.observation.revoke();
                    } else {
                        this.fence_visibility(
                            "Background window visibility is unconfirmed.".into(),
                        );
                    }
                }
                Ok(_) => this.begin_close(window, cx),
                Err(_) => {
                    this.status = "Background ownership is busy; close was not admitted.".into();
                    cx.notify();
                }
            });
            // Only poll_close removes this window, after the complete gate.
            false
        });
        let weak = cx.entity().downgrade();
        let visibility = window.observe_window_visibility(move |visibility, window, cx| {
            if !visibility.is_visible() {
                let _ = weak.update(cx, |this, cx| {
                    if this.disposed {
                        return;
                    }
                    let _ = this.surface_visibility(&this.route, false, window, cx);
                    this.window_visible = false;
                    this.observation.revoke();
                });
            }
        });
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            if this
                .update_in(cx, |this, window, cx| this.poll(window, cx))
                .is_err()
            {
                break;
            }
        })
        .detach();
        Self {
            host,
            control,
            requests,
            identity,
            bindings,
            work,
            work_events,
            attached: BTreeMap::new(),
            route: "work".into(),
            route_epoch: 0,
            disposed: false,
            visibility_unknown: false,
            observation,
            focus,
            pending_navigation: None,
            pending_background: None,
            closing: None,
            close_serial: 0,
            destination_closing: None,
            window_visible: true,
            _subscriptions: vec![visibility],
            measurement_owner: None,
            measurement_mixed_editor: None,
            measurement_mixed_startup: None,
            prepared_workspace: Default::default(),
            measurement_prephase_stage: 0,
            measurement_guarded_stage: 0,
            measurement_idle_stage: 0,
            measurement_idle_view: None,
            measurement_guarded_chat_routed: false,
            measurement_trace_mark: u8::MAX,
            measurement_code_consumer: None,
            measurement_finance_consumer: None,
            measurement_work_consumer: None,
            measurement_prephase_proof: None,
            measurement_startup_failed: false,
            measurement_startup_acquired: false,
            measurement_failure_reason: None,
            measurement_input_handoff: Default::default(),
            status: String::new(),
        }
    }
    // The root lifecycle owner and trusted bootstrap remain separate.
    fn measurement_attach_owner(
        &mut self,
        owner: Rc<RefCell<crate::continuation_measurement_runtime::MeasurementRunOwner>>,
    ) -> Result<(), &'static str> {
        self.measurement_workspace()?;
        if self.measurement_owner.is_some() {
            return Err("measurement owner already attached");
        }
        self.measurement_owner = Some(owner);
        Ok(())
    }
    // Tests-first: resolve the actual retained Personal entity; source-only
    // preparation may be hidden, action and input require the visible route.
    fn measurement_mixed_personal(&self, require_visible: bool) -> Result<Entity<crate::personal_runtime::PersonalRuntime>, &'static str> {
        if self.disposed || self.visibility_unknown || self.closing.is_some() || self.destination_closing.is_some() || (require_visible && (!self.window_visible || self.route != "library")) {
            return Err("mixed Personal route unavailable");
        }
        let surface = self.attached.get("library").ok_or("mixed Personal owner unavailable")?;
        if surface.owner_id != "personal-library" { return Err("mixed Personal owner mismatch"); }
        surface.view.clone().downcast::<crate::personal_runtime::PersonalRuntime>().map_err(|_| "mixed Personal entity mismatch")
    }
    // Tests-first: only the owner already retained by the real root may attach.
    fn measurement_attach_mixed_owner(&mut self, owner: Rc<RefCell<crate::continuation_measurement_runtime::MeasurementRunOwner>>) -> Result<(), &'static str> {
        if self.disposed || self.visibility_unknown || self.closing.is_some() || self.destination_closing.is_some() || self.measurement_owner.is_some() { return Err("mixed measurement shell unavailable"); }
        let retained = self.bindings.measurement_root.as_ref().ok_or("mixed measurement root absent")?.try_borrow().map_err(|_| "mixed measurement root busy")?.retained().ok_or("mixed measurement owner absent")?;
        if !Rc::ptr_eq(&retained, &owner) || !owner.try_borrow().map_err(|_| "mixed measurement owner busy")?.measurement_mixed_attachable() { return Err("mixed measurement owner mismatch"); }
        self.measurement_owner = Some(owner); Ok(())
    }
    // Tests-first actual owner preparation route; no readiness receipt is minted here.
    fn measurement_mixed_prepare(&mut self, now: std::time::Instant, cx: &mut Context<Self>) -> Result<bool, String> {
        let personal = self.measurement_mixed_personal(false).map_err(str::to_owned)?;
        let owner = self.measurement_owner.as_ref().ok_or("mixed measurement owner absent")?.clone();
        let retained = self.bindings.measurement_root.as_ref().ok_or("mixed measurement root absent")?.try_borrow().map_err(|_| "mixed measurement root busy")?.retained().ok_or("mixed measurement owner absent")?;
        if !Rc::ptr_eq(&owner, &retained) { return Err("mixed measurement owner mismatch".into()); }
        let result = owner.try_borrow_mut().map_err(|_| "mixed measurement owner busy")?.measurement_mixed_prepare(now, || {
            personal.update(cx, |personal, cx| {
                if !personal.measurement_prepare_destinations_step(cx)? { return Ok(false); }
                let ready = personal.measurement_prepare_source_step()?;
                if ready && !personal.measurement_personal_sources_ready() { return Err("Personal source readiness changed".into()); }
                Ok(ready)
            })
        });
        result
    }
    // Tests-first: only the actual visible retained editor may receive actions.
    fn measurement_mixed_work(&mut self, cx: &App) -> Result<Entity<crate::work_destination::WorkDestination>, &'static str> {
        if self.disposed || self.visibility_unknown || !self.window_visible || self.route != "workDestination" || self.closing.is_some() || self.destination_closing.is_some() { return Err("mixed Work route unavailable"); }
        let run = self.measurement_owner.as_ref().ok_or("mixed measurement owner absent")?;
        let retained = self.bindings.measurement_root.as_ref().ok_or("mixed measurement root absent")?.try_borrow().map_err(|_| "mixed measurement root busy")?.retained().ok_or("mixed measurement owner absent")?;
        if !Rc::ptr_eq(run, &retained) { return Err("mixed measurement owner mismatch"); }
        let surface = self.attached.get("workDestination").ok_or("mixed Work owner absent")?;
        let owner_id = surface.owner_id.clone();
        let work = surface.view.clone().downcast::<crate::work_destination::WorkDestination>().map_err(|_| "mixed Work entity mismatch")?;
        let item = work.read(cx).measurement_editor_item().ok_or("mixed Work item unavailable")?;
        if !work.read(cx).measurement_editor_owned_by(&owner_id) { return Err("mixed Work owner mismatch"); }
        if let Some(binding) = &self.measurement_mixed_editor {
            let original = binding.entity.upgrade().ok_or("mixed Work owner retired")?;
            if original.entity_id() != work.entity_id() || binding.owner_id != owner_id || binding.item_id != item { return Err("mixed Work identity changed"); }
        } else {
            self.measurement_mixed_editor = Some(MixedEditorBinding { entity: work.downgrade(), owner_id, item_id: item });
        }
        Ok(work)
    }
    // Fixture operator instructions are neither input nor source/paint receipts.
    // The actual owner consumes the permit inside the same ledger borrow.
    fn measurement_mixed_input_instruction(&mut self, now: std::time::Instant, window: &mut Window, cx: &mut Context<Self>) -> Result<Option<serde_json::Value>, String> {
        if self.measurement_owner.is_none() || self.disposed || self.visibility_unknown || !self.window_visible || self.closing.is_some() || self.destination_closing.is_some() { return Ok(None); }
        let owner = self.measurement_owner.as_ref().expect("checked owner").clone();
        let retained = self.bindings.measurement_root.as_ref().ok_or("mixed measurement root absent")?.try_borrow().map_err(|_| "mixed measurement root busy")?.retained().ok_or("mixed measurement owner absent")?;
        if !Rc::ptr_eq(&owner, &retained) { return Err("mixed measurement owner mismatch".into()); }
        if owner.try_borrow().map_err(|_| "workspace owner busy")?.measurement_is_work_finance()
            && self.prepared_workspace.has_left_composer() {
            return self.prepared_workspace.take_instruction(&mut self.measurement_input_handoff);
        }
        if self.route == "code" {
            if self.measurement_guarded_stage == 3 {
                if let Some(instruction) = self.measurement_code_consumer.as_ref().and_then(|consumer| consumer.input_instruction()) {
                    return self.measurement_input_handoff.issue(&instruction.action, &instruction.request, &instruction.text).map_err(str::to_owned);
                }
                return Ok(None);
            }
            if !owner.try_borrow().map_err(|_| "mixed measurement owner busy")?.measurement_startup_active() { return Ok(None); }
            // Failure or absence cannot authorize input and must not disable the
            // ordinary read-only inspector; the startup owner retains failures.
            return match self.measurement_startup_instruction(now, window, cx) {
                Ok(Some(request)) => self.measurement_input_handoff.issue_startup(&request).map_err(str::to_owned),
                Ok(None) | Err(_) => Ok(None),
            };
        }
        if self.route == "workDestination" {
            if !owner.try_borrow().map_err(|_| "mixed measurement owner busy")?.measurement_operator_active() { return Ok(None); }
            // Resolve the visible Work entity only for an actual due editor input or command.
            let due = owner.try_borrow_mut().map_err(|_| "mixed measurement owner busy")?.with_mixed_active(now, |at, ledger| {
                ledger.due_action(at).map_err(|e| e.to_string())
            })?.flatten();
            let Some(action) = due else { return Ok(None); };
            use crate::continuation_measurement_contract::MeasurementOperation as Op;
            if !matches!(&action.operation, Op::EditorTitle(_) | Op::EditorUndo | Op::EditorRedo | Op::EditorSave) { return Ok(None); }
            let work = self.measurement_mixed_work(cx).map_err(str::to_owned)?;
            let handoff = &mut self.measurement_input_handoff;
            let result = owner.try_borrow_mut().map_err(|_| "mixed measurement owner busy")?.with_mixed_active(now, |at, ledger| {
                if ledger.due_action(at).map_err(|e| e.to_string())?.as_ref() != Some(&action) { return Err("mixed measurement action changed".into()); }
                match &action.operation {
                    Op::EditorTitle(text) => {
                        let request = work.update(cx, |work, cx| work.measurement_editor_take_input_request(&action, window, cx))?;
                        match request { Some(request) => handoff.issue(&action, &request, text).map_err(str::to_owned), None => Ok(None) }
                    }
                    Op::EditorUndo | Op::EditorRedo | Op::EditorSave => {
                        let request = work.update(cx, |work, cx| work.measurement_editor_take_command_request(&action, window, cx))?;
                        match request { Some(request) => handoff.issue_command(&action, &request).map_err(str::to_owned), None => Ok(None) }
                    }
                    _ => Ok(None),
                }
            })?;
            return Ok(result.flatten());
        }
        if self.route != "library" { return Ok(None); }
        if !owner.try_borrow().map_err(|_| "mixed measurement owner busy")?.measurement_operator_active() { return Ok(None); }
        let personal = self.measurement_mixed_personal(true).map_err(str::to_owned)?;
        let handoff = &mut self.measurement_input_handoff;
        let result = owner.try_borrow_mut().map_err(|_| "mixed measurement owner busy")?.with_mixed_active(now, |at, ledger| {
            let Some(action) = ledger.due_action(at).map_err(|e| e.to_string())? else { return Ok(None); };
            if !matches!(&action.operation, crate::continuation_measurement_contract::MeasurementOperation::PersonalType(_)) { return Ok(None); }
            let permit = personal.update(cx, |personal, _| personal.measurement_personal_input_request(at, ledger, window));
            match permit {
                Some((request, text)) => handoff.issue(&action, &request, &text).map_err(str::to_owned),
                None => Ok(None),
            }
        })?;
        Ok(result.flatten())
    }
    fn measurement_startup_focus_instruction(&mut self, now: std::time::Instant, window: &Window, cx: &mut Context<Self>) -> Result<Option<serde_json::Value>, String> {
        if self.measurement_startup_acquired || self.measurement_startup_failed { return Ok(None); }
        let Some(owner) = self.measurement_owner.clone() else { return Ok(None); };
        if !owner.try_borrow().map_err(|_| "mixed measurement owner busy")?.measurement_startup_active() { return Ok(None); }
        let retained = self.bindings.measurement_root.as_ref().ok_or("mixed measurement root absent")?.try_borrow().map_err(|_| "mixed measurement root busy")?.retained().ok_or("mixed measurement owner absent")?;
        if !Rc::ptr_eq(&owner, &retained) { return Err("mixed measurement owner mismatch".into()); }
        owner.try_borrow_mut().map_err(|_| "mixed measurement owner busy")?.measurement_startup_configuration(now).map_err(str::to_owned)?;
        let Ok(workspace) = self.measurement_workspace() else { return Ok(None); };
        let Ok(chat) = workspace.read(cx).measurement_chat() else { return Ok(None); };
        Ok(chat.read(cx).measurement_startup_focus_target(window, cx))
    }
    // The exact request is retained until its real Code owner has painted the arm.
    fn measurement_startup_instruction(&mut self, now: std::time::Instant, window: &mut Window, cx: &mut Context<Self>) -> Result<Option<crate::continuation_measurement_ledger::InputRequest>, String> {
        // Idle retains the consumed startup proof while ordinary autosave and
        // source preparation settle. It must not re-arm the completed input.
        if self.measurement_idle_view.as_ref().is_some_and(|v|v.try_borrow().ok().is_some_and(|v|v.startup_proof().is_some())) {return Ok(None);}
        let Some(owner) = self.measurement_owner.clone() else { return Ok(None); };
        if self.measurement_startup_failed { if let Ok(mut current) = owner.try_borrow_mut() { current.measurement_mixed_startup_failed(); } return Err("mixed startup fenced".into()); }
        let result = (|| {
            if !owner.try_borrow().map_err(|_| "mixed measurement owner busy")?.measurement_startup_active() { return Ok(None); }
            let retained = self.bindings.measurement_root.as_ref().ok_or("mixed measurement root absent")?.try_borrow().map_err(|_| "mixed measurement root busy")?.retained().ok_or("mixed measurement owner absent")?;
            if !Rc::ptr_eq(&owner, &retained) { return Err("mixed measurement owner mismatch".into()); }
            let (plan, pre_spawn) = owner.try_borrow_mut().map_err(|_| "mixed measurement owner busy")?.measurement_startup_configuration(now).map_err(str::to_owned)?;
            let workspace = match self.measurement_workspace() {
                Ok(workspace) => workspace,
                Err(_) if self.measurement_mixed_startup.is_none() => return Ok(None),
                Err(error) => return Err(error.into()),
            };
            let chat = match workspace.read(cx).measurement_chat() {
                Ok(chat) => chat,
                Err(_) if self.measurement_mixed_startup.is_none() => return Ok(None),
                Err(error) => return Err(error.into()),
            };
            if self.measurement_mixed_startup.is_none() && !chat.read(cx).measurement_startup_attachable(window, cx) { return Ok(None); }
            if let Some(bound) = &self.measurement_mixed_startup {
                let original_workspace = bound.workspace.upgrade().ok_or("startup workspace retired")?;
                if original_workspace.entity_id() != workspace.entity_id() { return Err("startup workspace changed".into()); }
                let original = bound.chat.upgrade().ok_or("startup Chat retired")?;
                if original.entity_id() != chat.entity_id() { return Err("startup Chat changed".into()); }
            } else {
                chat.update(cx, |chat, cx| chat.measurement_attach_startup(plan, crate::continuation_measurement_code::CodeInputClock::from_origin(pre_spawn), cx)).map_err(|e| e.to_string())?;
                self.measurement_startup_acquired = true;
                self.measurement_mixed_startup = Some(MixedStartupBinding { workspace: workspace.downgrade(), chat: chat.downgrade(), request: None, issued: false });
            }
            if self.measurement_mixed_startup.as_ref().is_some_and(|binding| binding.request.is_none()) {
                if !chat.update(cx, |chat, cx| chat.measurement_startup_armable(window, cx)).map_err(|e| e.to_string())? { return Ok(None); }
                let request = chat.update(cx, |chat, cx| chat.measurement_arm_startup(window, cx)).map_err(|e| e.to_string())?;
                self.measurement_mixed_startup.as_mut().ok_or("startup binding unavailable")?.request = Some(request);
            }
            let status = chat.update(cx, |chat, cx| chat.measurement_startup_status(window, cx)).map_err(|e| e.to_string())?;
            let binding = self.measurement_mixed_startup.as_mut().ok_or("startup binding unavailable")?;
            match status {
                crate::continuation_measurement_code::CodeArmStatus::Pending | crate::continuation_measurement_code::CodeArmStatus::Complete => Ok(None),
                crate::continuation_measurement_code::CodeArmStatus::Armed if !binding.issued => { binding.issued = true; Ok(Some(binding.request.clone().ok_or("startup request unavailable")?)) },
                crate::continuation_measurement_code::CodeArmStatus::Armed => Ok(None),
                crate::continuation_measurement_code::CodeArmStatus::Idle => Err("startup arm unavailable".into()),
            }
        })();
        if result.is_err() && self.measurement_startup_acquired {
            if !self.measurement_startup_failed && owner.try_borrow().ok().is_some_and(|run| run.measurement_is_guarded() || run.measurement_is_idle() || run.measurement_is_work_finance()) {
                let category = match result.as_ref().err().map(String::as_str) {
                    Some("startup deadline exceeded") => "startup-deadline",
                    Some("clock rollback") => "clock-rollback",
                    Some("startup workspace retired" | "startup workspace changed" | "startup Chat retired" | "startup Chat changed") => "startup-view",
                    Some("startup owner unattached" | "startup owner changed" | "startup composer absent" | "startup composer unavailable" | "startup already armed" | "startup arm unavailable") => "startup-input",
                    Some("mixed measurement owner busy") => "owner-busy",
                    _ => "other",
                };
                eprintln!("measurement-shell: stage=startup-instruction-fenced category={category}");
            }
            self.measurement_startup_failed = true;
            if let Ok(mut owner) = owner.try_borrow_mut() { owner.measurement_mixed_startup_failed(); }
        }
        result
    }
    fn measurement_schedule_step<P>(now: u64, ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger, mut poll: P) -> Result<bool, String>
    where P: FnMut(u64, &mut crate::continuation_measurement_ledger::MeasurementLedger, MixedScheduleStep<'_>) -> Result<bool, String> {
        let activity = poll(now, ledger, MixedScheduleStep::Activity)?;
        let action = ledger.due_action(now).map_err(|error| error.to_string())?;
        let completed = match action { Some(action) => poll(now, ledger, MixedScheduleStep::Action(&action))?, None => false };
        Ok(activity || completed)
    }
    // Admit activity only from the same accepted action and current retained owner paint.
    fn measurement_mixed_activity(&mut self, now: u64, ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        use crate::continuation_measurement_contract::MeasurementOwner;
        use crate::continuation_measurement_ledger::{ActivityOwnerFacts, ActivityReceipt, OwnerRecord};
        let Some((bucket, progress, owner, action_id, view, source_id, action_observation)) = ledger.measurement_activity_candidate(now) else { return Ok(false); };
        let paint = match owner {
            MeasurementOwner::Editor if self.route == "workDestination" => {
                let work = self.measurement_mixed_work(cx).map_err(str::to_owned)?;
                let Some((item, source, paint)) = work.read(cx).measurement_editor_paint(window) else { return Ok(false); };
                if item != source_id || source.view_id != view.id || source.navigation_epoch != view.epoch { return Err("activity editor source changed".into()); }
                paint
            }
            MeasurementOwner::Personal if self.route == "library" => {
                let personal = self.measurement_mixed_personal(true).map_err(str::to_owned)?;
                let Some(paint) = personal.read(cx).measurement_activity_paint(&view, &source_id, window) else { return Ok(false); };
                paint
            }
            MeasurementOwner::Editor | MeasurementOwner::Personal => return Ok(false),
            _ => return Err("unexpected mixed activity owner".into()),
        };
        if !ledger.measurement_activity_paint_is_fresh(&view, paint) { return Ok(false); }
        let facts = ActivityOwnerFacts { action_id, action_observation, bucket, progress, view: view.clone(), source_id, paint_serial: paint };
        let prepared = ledger.prepare_owner_record(OwnerRecord::Activity(&facts))?;
        ledger.admit_activity(now, ActivityReceipt { observation: prepared.observation(), bucket_index: bucket, progress, owner, view, layout_epoch: paint }).map_err(|e| e.to_string())?;
        ledger.commit_owner_record(prepared)?;
        Ok(true)
    }
    // All prephase work belongs to the same retained run and its original deadline.
    fn measurement_mixed_prephase(&mut self, now: std::time::Instant, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let owner = self.measurement_owner.clone().ok_or("mixed measurement owner absent")?;
        let retained = self.bindings.measurement_root.as_ref().ok_or("mixed measurement root absent")?.try_borrow().map_err(|_| "mixed measurement root busy")?.retained().ok_or("mixed measurement owner absent")?;
        if !Rc::ptr_eq(&owner, &retained) { return Err("mixed measurement owner mismatch".into()); }
        owner.try_borrow_mut().map_err(|_| "mixed measurement owner busy")?.measurement_mixed_startup_configuration(now).map_err(str::to_owned)?;
        if self.measurement_prephase_stage == 0 {
            if self.route != "library" { self.route("library", window, cx).map_err(str::to_owned)?; }
            if !self.measurement_mixed_prepare(now, cx)? { return Ok(()); }
            self.measurement_prephase_stage = 1;
        }
        if self.measurement_prephase_stage == 2 {
            if self.route != "code" { self.route("code", window, cx).map_err(str::to_owned)?; }
            let Some(binding) = self.measurement_mixed_startup.as_ref() else { return Ok(()); };
            if binding.request.is_none() { return Ok(()); }
            let chat = binding.chat.upgrade().ok_or("startup Chat retired")?;
            let current = self.measurement_workspace().map_err(str::to_owned)?.read(cx).measurement_chat().map_err(str::to_owned)?;
            if current.entity_id() != chat.entity_id() { return Err("startup Chat changed".into()); }
            let Some(proof) = chat.update(cx, |chat, cx| chat.measurement_take_startup_input(window, cx)).map_err(|e| e.to_string())? else { return Ok(()); };
            self.measurement_prephase_proof = Some(proof);
            self.measurement_prephase_stage = 3;
        }
        if self.measurement_prephase_stage == 1 || self.measurement_prephase_stage == 3 {
            let (action, phase, target) = owner.try_borrow_mut().map_err(|_| "mixed measurement owner busy")?.measurement_mixed_editor_preparation(now).map_err(str::to_owned)?;
            if !self.attached.contains_key("workDestination") {
                if self.route != "work" { self.route("work", window, cx).map_err(str::to_owned)?; }
                self.work_navigation(WorkNavigation::OpenEditor(target.item_id.clone()), window, cx);
                if !self.attached.contains_key("workDestination") { return Err("prepared Work destination unavailable".into()); }
                return Ok(()); // A newly created native child must paint before observation.
            }
            if self.route != "workDestination" { self.route("workDestination", window, cx).map_err(str::to_owned)?; }
            let surface = self.attached.get("workDestination").ok_or("mixed Work owner absent")?;
            let candidate = surface.view.clone().downcast::<crate::work_destination::WorkDestination>().map_err(|_| "mixed Work entity mismatch")?;
            if candidate.read(cx).measurement_editor_item().as_deref() != Some(target.item_id.as_str()) { return Err("prepared Work item changed".into()); }
            let work = self.measurement_mixed_work(cx).map_err(str::to_owned)?;
            if !work.read(cx).measurement_prepared_editor_ready(window) { return Ok(()); }
            let Some(editor) = work.update(cx, |work, cx| work.measurement_prepare_editor_target(&action, phase, &target, window, cx))? else { return Ok(()); };
            if self.measurement_prephase_stage == 1 {
                self.measurement_prephase_stage = 2;
                self.route("code", window, cx).map_err(str::to_owned)?;
                return Ok(());
            }
            let binding = self.measurement_mixed_startup.as_ref().ok_or("startup binding absent")?;
            let chat = binding.chat.upgrade().ok_or("startup Chat retired")?;
            let surface = self.attached.get("code").ok_or("Code workspace retired")?;
            if surface.owner_id != "code-workspace" { return Err("Code workspace owner changed".into()); }
            let workspace = surface.view.clone().downcast::<crate::code_workspace::CodeWorkspace>().map_err(|_| "Code workspace changed")?;
            let original_workspace = binding.workspace.upgrade().ok_or("startup workspace retired")?;
            if original_workspace.entity_id() != workspace.entity_id() { return Err("startup workspace changed".into()); }
            let current = workspace.read(cx).measurement_retained_chat().map_err(str::to_owned)?;
            if current.entity_id() != chat.entity_id() { return Err("startup Chat changed".into()); }
            let personal = self.measurement_mixed_personal(false).map_err(str::to_owned)?;
            let proof = self.measurement_prephase_proof.as_ref().ok_or("startup proof absent")?;
            let started = owner.try_borrow_mut().map_err(|_| "mixed measurement owner busy")?.measurement_mixed_start(now, proof, || {
                let continuity = chat.read(cx).measurement_startup_proof_current(proof, cx).map_err(|e| e.to_string())?.ok_or("startup Code source changed")?;
                let Some(personal) = personal.read(cx).measurement_personal_ready_witness() else { return Ok(None); };
                Ok(Some((crate::continuation_measurement_ledger::MixedStartWitness { editor, personal }, continuity)))
            })?;
            if started { self.measurement_prephase_proof = None; self.measurement_prephase_stage = 4; }
        }
        Ok(())
    }
    // Only a retained, attachable local owner may activate the private consumer.
    fn measurement_attach_retained_local(&mut self) -> Result<(), String> {
        if self.disposed || self.visibility_unknown || !self.window_visible || self.closing.is_some() || self.destination_closing.is_some() { return Ok(()); }
        let Some(root) = self.bindings.measurement_root.clone() else { return Ok(()); };
        let retained = match root.try_borrow() { Ok(root) => root.retained(), Err(_) => return Ok(()) };
        match (self.measurement_owner.as_ref(), retained) {
            (Some(existing), Some(owner)) if !Rc::ptr_eq(existing, &owner) => Err("mixed measurement owner mismatch".into()),
            (Some(_), None) => Err("mixed measurement owner retired".into()),
            (Some(_), Some(_)) | (None, None) => Ok(()),
            (None, Some(owner)) => {
                let attachable = match owner.try_borrow() { Ok(owner) => owner.measurement_mixed_attachable(), Err(_) => return Ok(()) };
                if attachable { self.measurement_attach_mixed_owner(owner).map_err(str::to_owned)?; }
                Ok(())
            }
        }
    }
    // Fixed labels only; never print source content, identities, or paths.
    fn measurement_guarded_wait(&mut self, mark: u8, label: &'static str) {
        if self.measurement_trace_mark != mark {
            self.measurement_trace_mark = mark;
            eprintln!("measurement-shell: stage=guarded-readiness wait={label}");
        }
    }
    // Poll the same retained run and ledger on the shell's existing timer.
    fn measurement_guarded_tick(&mut self, now: std::time::Instant, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        let Some(root) = self.bindings.measurement_root.clone() else { return Ok(false); };
        let Some(owner) = root.try_borrow().map_err(|_| "measurement root busy")?.retained() else { return Ok(false); };
        let guarded = owner.try_borrow().map_err(|_| "measurement owner busy")?.measurement_is_guarded();
        if !guarded { return Ok(false); }
        if self.measurement_failure_reason.is_some() { return Err("guarded scheduler fenced".into()); }
        if let Some(existing) = &self.measurement_owner {
            if !Rc::ptr_eq(existing, &owner) { return Err("guarded owner changed".into()); }
        } else {
            if !owner.try_borrow().map_err(|_| "measurement owner busy")?.measurement_guarded_attachable() { return Err("guarded owner unavailable".into()); }
            self.measurement_owner = Some(owner.clone());
        }
        if self.measurement_guarded_stage == 0 {
            let armed = {
                let mut run = owner.try_borrow_mut().map_err(|_| "measurement owner busy")?;
                run.measurement_guarded_source_tick(now).map_err(str::to_owned)?;
                run.admitted_armed_hash().is_some()
            };
            let ready = self.host.is_ready();
            let closed = self.host.is_closed();
            let mark = u8::from(armed) * 4 + u8::from(ready) * 2 + u8::from(closed);
            if self.measurement_trace_mark != mark {
                self.measurement_trace_mark = mark;
                eprintln!("measurement-shell: stage=wait-armed-host armed={armed} ready={ready} closed={closed}");
            }
            if !armed || !ready { return Ok(true); }
            eprintln!("measurement-shell: stage=route-code");
            if self.route != "code" { self.route("code", window, cx).map_err(str::to_owned)?; }
            self.measurement_guarded_stage = 1;
        }
        if self.measurement_guarded_stage == 1 {
            owner.try_borrow_mut().map_err(|_| "measurement owner busy")?.check_startup(now).map_err(str::to_owned)?;
            if !self.measurement_guarded_chat_routed {
                let Ok(workspace) = self.measurement_workspace() else { self.measurement_guarded_wait(12, "chat-route"); return Ok(true); };
                if !workspace.update(cx, |workspace, cx| workspace.measurement_show_chat(window, cx)) {
                    self.measurement_guarded_wait(12, "chat-route"); return Ok(true);
                }
                self.measurement_guarded_chat_routed = true;
            }
            if self.measurement_mixed_startup.is_none() { self.measurement_guarded_wait(8, "startup-binding"); return Ok(true); }
            if self.measurement_mixed_startup.as_ref().is_some_and(|bound| bound.request.is_none()) { self.measurement_guarded_wait(9, "startup-request"); return Ok(true); }
            let bound = self.measurement_mixed_startup.as_ref().ok_or("startup binding absent")?;
            let workspace = bound.workspace.upgrade().ok_or("startup workspace retired")?;
            if workspace.entity_id() != self.measurement_workspace().map_err(str::to_owned)?.entity_id() { return Err("startup workspace changed".into()); }
            let chat = bound.chat.upgrade().ok_or("startup Chat retired")?;
            let current = workspace.read(cx).measurement_chat().map_err(str::to_owned)?;
            if current.entity_id() != chat.entity_id() { return Err("startup Chat changed".into()); }
            if !chat.update(cx, |chat, cx| chat.measurement_prepare_history(cx)).map_err(|e| e.to_string())? { self.measurement_guarded_wait(10, "history-preparation"); return Ok(true); }
            let Some(proof) = chat.update(cx, |chat, cx| chat.measurement_take_startup_input(window, cx)).map_err(|e| e.to_string())? else { self.measurement_guarded_wait(11, "startup-input"); return Ok(true); };
            let continuity = chat.read(cx).measurement_startup_proof_current(&proof, cx).map_err(|e| e.to_string())?.ok_or("startup continuity unavailable")?;
            owner.try_borrow_mut().map_err(|_| "measurement owner busy")?.measurement_guarded_ready(now, &proof, &continuity)?;
            self.measurement_guarded_stage = 2;
            return Ok(true);
        }
        if self.measurement_guarded_stage == 2 {
            if !owner.try_borrow_mut().map_err(|_| "measurement owner busy")?.measurement_guarded_active_tick(now).map_err(str::to_owned)? { return Ok(true); }
            let (plan, pre_spawn, origin_ms) = owner.try_borrow().map_err(|_| "measurement owner busy")?.measurement_guarded_run_configuration().map_err(str::to_owned)?;
            self.measurement_code_consumer = Some(crate::measurement_code_consumer::CodeMeasurementConsumer::new(plan, crate::continuation_measurement_code::CodeInputClock::from_origin(pre_spawn), origin_ms)?);
            self.measurement_guarded_stage = 3;
            return Ok(true);
        }
        if self.measurement_guarded_stage == 3 {
            let binding = self.measurement_mixed_startup.as_ref().ok_or("Code startup owner absent")?;
            let workspace = binding.workspace.upgrade().ok_or("Code workspace retired")?;
            if workspace.entity_id() != self.measurement_workspace().map_err(str::to_owned)?.entity_id() { return Err("Code workspace changed".into()); }
            let chat = binding.chat.upgrade().ok_or("Code Chat retired")?;
            if workspace.read(cx).measurement_chat().map_err(str::to_owned)?.entity_id() != chat.entity_id() { return Err("Code Chat changed".into()); }
            let consumer = self.measurement_code_consumer.as_mut().ok_or("Code consumer absent")?;
            let active = owner.try_borrow_mut().map_err(|_| "measurement owner busy")?.with_guarded_active(now, |at, ledger| {
                chat.update(cx, |chat, cx| consumer.poll(at, ledger, chat, window, cx))
            })?;
            if active.is_none() { self.measurement_guarded_stage = 4; }
        }
        if self.measurement_guarded_stage == 4 {
            // END waits for any in-flight checkpoint; never replace that worker.
            let binding = self.measurement_mixed_startup.as_ref().ok_or("Code startup owner absent")?;
            let chat = binding.chat.upgrade().ok_or("Code Chat retired")?;
            if chat.update(cx, |chat, _| chat.retire_finished_history_guard()).map_err(|error| error.to_string())? {
                owner.try_borrow_mut().map_err(|_| "measurement owner busy")?.measurement_guarded_finish(now).map_err(str::to_owned)?;
            }
        }
        if self.measurement_guarded_stage >= 3 {
            let terminal = owner.try_borrow_mut().map_err(|_| "measurement owner busy")?.measurement_guarded_progress_tick(now).map_err(str::to_owned)?;
            if terminal {
                self.measurement_guarded_stage = 5;
                self.begin_close(window, cx);
            }
        }
        Ok(true)
    }
    fn measurement_mixed_tick(&mut self, now: std::time::Instant, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        use crate::continuation_measurement_contract::MeasurementOwner;
        if self.measurement_workspace_tick(now,window,cx)? {return Ok(());}
        if self.measurement_idle_tick(now, window, cx)? { return Ok(()); }
        if self.measurement_guarded_tick(now, window, cx)? { return Ok(()); }
        self.measurement_attach_retained_local()?;
        let Some(owner) = self.measurement_owner.clone() else { return Ok(()); };
        if let Some(reason) = self.measurement_failure_reason {
            if let Ok(mut owner) = owner.try_borrow_mut() { owner.measurement_consumer_failed(reason); }
            return Err("mixed scheduler fenced".into());
        }
        let active = match owner.try_borrow() { Ok(owner) => owner.measurement_operator_active(), Err(_) => return Ok(()) };
        if !active {
            if owner.try_borrow().map_err(|_| "mixed measurement owner busy")?.measurement_startup_active() {
                return self.measurement_mixed_prephase(now, window, cx);
            }
            return Ok(());
        }
        let root = self.bindings.measurement_root.as_ref().ok_or("mixed measurement root absent")?;
        let retained = match root.try_borrow() { Ok(root) => root.retained().ok_or("mixed measurement owner absent")?, Err(_) => return Ok(()) };
        if !Rc::ptr_eq(&owner, &retained) { return Err("mixed measurement owner mismatch".into()); }
        let result = owner.try_borrow_mut().map_err(|_| "mixed measurement owner busy")?.with_mixed_active(now, |at, ledger| {
            Self::measurement_schedule_step(at, ledger, |at, ledger, step| match step {
                MixedScheduleStep::Activity => self.measurement_mixed_activity(at, ledger, window, cx),
                MixedScheduleStep::Action(action) => match action.operation.owner() {
                    MeasurementOwner::Editor => {
                        if self.route != "workDestination" { self.route("workDestination", window, cx).map_err(str::to_owned)?; }
                        let work = self.measurement_mixed_work(cx).map_err(str::to_owned)?;
                        work.update(cx, |work, cx| work.measurement_editor_poll(at, ledger, window, cx))
                    }
                    MeasurementOwner::Personal => {
                        if self.route != "library" { self.route("library", window, cx).map_err(str::to_owned)?; }
                        let personal = self.measurement_mixed_personal(true).map_err(str::to_owned)?;
                        personal.update(cx, |personal, cx| personal.measurement_personal_poll(at, ledger, window, cx))
                    }
                    _ => Err("unexpected mixed action owner".into()),
                },
            })
        })?;
        if result.is_none() { owner.try_borrow_mut().map_err(|_| "mixed measurement owner busy")?.measurement_mixed_finish(now).map_err(str::to_owned)?; }
        Ok(())
    }
    // This returns only the shell's existing, currently visible Code entity.
    fn measurement_workspace(
        &self,
    ) -> Result<Entity<crate::code_workspace::CodeWorkspace>, &'static str> {
        if self.route != "code"
            || !self.window_visible
            || self.disposed
            || self.visibility_unknown
            || self.closing.is_some()
            || self.destination_closing.is_some()
        {
            return Err("Code workspace unavailable");
        }
        let surface = self
            .attached
            .get("code")
            .ok_or("Code workspace unavailable")?;
        if surface.owner_id != "code-workspace" {
            return Err("wrong Code workspace owner");
        }
        surface
            .view
            .clone()
            .downcast::<crate::code_workspace::CodeWorkspace>()
            .map_err(|_| "wrong Code workspace entity")
    }
    #[cfg(test)]
    fn measurement_attach_owner_fixture(
        &mut self,
        owner: Rc<RefCell<crate::continuation_measurement_runtime::MeasurementRunOwner>>,
    ) -> Result<(), &'static str> {
        self.measurement_attach_owner(owner)
    }
    #[cfg(test)]
    fn measurement_workspace_fixture(
        &self,
    ) -> Result<Entity<crate::code_workspace::CodeWorkspace>, &'static str> {
        self.measurement_workspace()
    }
    fn available(&self, route: &str) -> bool {
        route == "work"
            || self.attached.contains_key(route)
            || match route {
                "code" => self.bindings.code.is_some(),
                "codeSchedules" => self.bindings.code_schedules.is_some(),
                "library" => self.bindings.personal_library.is_some(),
                "finance" => self.bindings.finance.is_some(),
                "settings" => self.bindings.settings.is_some(),
                "sites" => self.bindings.sites.is_some(),
                "spaces" => self.bindings.spaces.is_some(),
                "mobile" => self.bindings.mobile.is_some(),
                _ => false,
            }
    }
    fn attach(&mut self, route: &str, surface: NativeSurface) -> Result<(), &'static str> {
        if surface.owner_id == "work"
            || surface.owner_id.is_empty()
            || self
                .attached
                .values()
                .any(|s| s.owner_id == surface.owner_id)
        {
            return Err("invalid-surface-owner");
        }
        // Validate owner spelling with the actual gate, before adding a view.
        let mut gate = CloseGate::new(&self.identity.generation, [surface.owner_id.as_str()]);
        if !gate.begin(&self.identity.generation, "validate-surface") {
            return Err("invalid-surface-owner");
        }
        self.attached.insert(
            route.into(),
            AttachedSurface {
                view: surface.view,
                owner_id: surface.owner_id,
                close: surface.close,
            },
        );
        Ok(())
    }
    fn route(
        &mut self,
        route: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if route == "library" {
            crate::accessibility::personal_route_diagnostic(format_args!(
                "route target=library phase=enter current_is_library={} window_visible={}",
                self.route == "library", self.window_visible
            ));
        }
        let mut restore_error = None;
        let result = (|| {
            if self.visibility_unknown {
                return Err("visibility-unknown");
            }
            if self.closing.is_some() {
                return Err("closing");
            }
            if !self.available(route) {
                return Err("unavailable");
            }
            if route != "work" && !self.attached.contains_key(route) {
                let constructor = match route {
                    "code" => self.bindings.code.clone(),
                    "codeSchedules" => self.bindings.code_schedules.clone(),
                    "library" => self.bindings.personal_library.clone(),
                    "finance" => self.bindings.finance.clone(),
                    "settings" => self.bindings.settings.clone(),
                    "sites" => self.bindings.sites.clone(),
                    "spaces" => self.bindings.spaces.clone(),
                    "mobile" => self.bindings.mobile.clone(),
                    _ => None,
                }
                .ok_or("unavailable")?;
                let attempt = self
                    .surface_visibility(&self.route, false, window, cx)
                    .and_then(|_| constructor(&self.host, window, cx))
                    .and_then(|surface| self.attach(route, surface));
                if let Err(error) = attempt {
                    // Neither construction nor attachment committed a route.
                    // Restore even after an unsuccessful hide, which may have
                    // partially changed native visibility before reporting it.
                    restore_error = self
                        .surface_visibility(&self.route, self.window_visible, window, cx)
                        .err();
                    return Err(error);
                }
            }
            let leaves_work = self.route == "work" && route != "work";
            self.change_visible_route(route, window, cx)?;
            if leaves_work {
                self.work.update(cx, |work, _| work.deactivate());
            }
            self.observation.revoke();
            cx.notify();
            Ok(())
        })();
        if route == "library" {
            crate::accessibility::personal_route_diagnostic(format_args!(
                "route target=library phase=return success={} current_is_library={} visibility_unknown={}",
                result.is_ok(), self.route == "library", self.visibility_unknown
            ));
        }
        if let Err(error) = result {
            if let Some(restore) = restore_error {
                self.fence_visibility(format!("{error}; active surface restore failed: {restore}"));
            } else if !self.visibility_unknown {
                self.status = error.into();
            }
            cx.notify();
        }
        result
    }
    fn work_navigation(
        &mut self,
        event: WorkNavigation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.visibility_unknown
            || self.route != "work"
            || self.closing.is_some()
            || self.pending_navigation.is_some()
        {
            return;
        }
        if event == WorkNavigation::OpenSites {
            if let Err(error) = self.route("sites", window, cx) {
                if !self.visibility_unknown {
                    self.status = format!("Native Sites is unavailable: {error}");
                }
                cx.notify();
            }
            return;
        }
        let finance = event == WorkNavigation::OpenFinance;
        if finance && self.available("finance") {
            let _ = self.route("finance", window, cx);
            return;
        }
        let Some(constructor) = self.bindings.work_navigation.clone() else {
            self.status = "Requested native Work destination is unavailable.".into();
            cx.notify();
            return;
        };
        let destination = if finance {
            "finance"
        } else {
            "workDestination"
        };
        // Reuse one existing destination; never replace an unflushed owner.
        if self.attached.contains_key(destination) {
            self.status = "Close the existing Work destination before opening another.".into();
            let _ = self.route(destination, window, cx);
            cx.notify();
            return;
        }
        match constructor(event, &self.host, window, cx)
            .and_then(|surface| self.attach(destination, surface))
        {
            Ok(()) => {
                match self.change_visible_route(destination, window, cx) {
                    Ok(()) => self.work.update(cx, |work, _| work.deactivate()),
                    Err(error) if !self.visibility_unknown => self.status = error.into(),
                    Err(_) => {}
                }
                self.observation.revoke();
            }
            Err(error) => self.status = error.into(),
        }
        cx.notify();
    }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let measurement_failure = if self.closing.is_none() && self.destination_closing.is_none() { self.measurement_mixed_tick(std::time::Instant::now(), window, cx).err() } else { None };
        if let Some(error) = measurement_failure {
            let retained_owner = self.bindings.measurement_root.as_ref()
                .and_then(|root| root.try_borrow().ok().and_then(|root| root.retained()))
                .or_else(|| self.measurement_owner.clone());
            let workspace = retained_owner.as_ref().is_some_and(|owner| owner.try_borrow().ok().is_some_and(|owner| owner.measurement_is_work_finance()));
            let managed = workspace || retained_owner.as_ref().is_some_and(|owner| owner.try_borrow().ok().is_some_and(|owner| owner.measurement_is_guarded() || owner.measurement_is_idle()));
            let failure = if let Some(first) = self.measurement_failure_reason {
                first
            } else if workspace {
                let category = match error.as_str() {
                    "prepared workspace source closed" => "workspace-host-closed",
                    "startup deadline exceeded" => "workspace-startup-deadline",
                    "startup fenced" => "workspace-startup-fenced",
                    "fixed action deadline missed" => "workspace-action-deadline",
                    "activity bucket missed" => "workspace-activity-deadline",
                    "clock rollback" => "workspace-clock-rollback",
                    "workspace root busy" | "workspace run busy" => "workspace-owner-busy",
                    "workspace owner replaced" | "workspace binding missing" => "workspace-owner",
                    "original workspace preparation missing" => "workspace-preparation",
                    "startup chat retired" | "startup chat replaced" | "active workspace pane missing" | "verified Work pane missing" | "Work pane replaced" => "workspace-view",
                    "trusted startup input missing" | "startup draft changed" | "workspace input target changed" | "input without a due action" => "workspace-input",
                    "Work input handler/paint lineage differs" => "workspace-work-input-lineage",
                    "Work actual action/target differs" => "workspace-work-action-target",
                    "Work pending canonical action changed" | "Work canonical action differs" => "workspace-work-action-order",
                    _ if self.host.is_closed() => "workspace-host-closed",
                    _ => "workspace-scheduler-failed",
                };
                eprintln!("measurement-shell: stage=workspace-scheduler-fenced workspace_stage={} category={category} host_ready={} host_closed={}", self.prepared_workspace.stage_label(), self.host.is_ready(), self.host.is_closed());
                category
            } else if managed {
                let category = match error.as_str() {
                    "autosave composer unavailable" | "autosave composer absent" | "draft composer absent" => "draft-composer",
                    "input not currently ready" | "invalid input arm" | "invalid canonical save arm" => "draft-arm",
                    "input owner cannot be rebound" | "input observer already belongs to another owner" | "input owner or lifecycle changed" | "save owner or lifecycle changed" => "draft-owner",
                    "autosave original input mismatch" | "autosave admission lacks the exact original input payload" => "draft-input",
                    "save current payload changed" | "save shelf serial superseded" => "draft-persistence",
                    "Code input arm unavailable" => "draft-input-arm",
                    "fixed action deadline missed" => "action-deadline",
                    "activity bucket missed" => "activity-deadline",
                    "selection was not uniquely admitted and tracked" => "select-admission-uncertain",
                    "selection causal snapshot admission failed" => "select-snapshot-not-admitted",
                    "selection causal snapshot admission mismatch" => "select-snapshot-ticket",
                    "selection causal snapshot mismatch or unresolved content" => "select-snapshot-response",
                    "selection owner or lifecycle changed" => "select-owner",
                    "selection current target or epoch changed" => "select-target",
                    "selection clock regressed" => "select-clock",
                    "selection deadline elapsed" => "select-deadline",
                    "selection Applied evidence missing" | "selection Applied receipt mismatch" => "select-applied",
                    "selection paint geometry invalid" => "select-paint",
                    "history source guard failed" | "history source refresh failed" | "history source refresh unavailable" | "history source revision or owner changed" => "history-guard",
                    "source failed" => "source-failed",
                    "source unknown" => "source-unknown",
                    "guarded active owner unavailable" => "active-owner",
                    "startup deadline exceeded" => "startup-deadline",
                    "startup fenced" => "startup-fenced",
                    "clock rollback" => "clock-rollback",
                    "measurement owner busy" | "measurement root busy" | "mixed measurement owner busy" => "owner-busy",
                    "startup workspace retired" | "startup workspace changed" | "startup Chat retired" | "startup Chat changed" | "startup binding absent" => "startup-view",
                    "history preparation owner unavailable" => "history-owner",
                    "history preparation window mismatch" | "history preparation cursor unavailable" | "history preparation duplicate identities" => "history-window",
                    "startup owner unattached" | "startup owner changed" | "startup composer absent" | "startup input not armed" | "startup input evidence mismatch" | "startup continuity unavailable" => "startup-input",
                    _ if self.host.is_closed() => "guarded-host-closed",
                    _ => crate::continuation_measurement_code::draft_failure_diagnostic(error.as_str()).unwrap_or("guarded-scheduler-failed"),
                };
                eprintln!("measurement-shell: stage=scheduler-fenced category={category} guarded_stage={} host_ready={} host_closed={}", self.measurement_guarded_stage, self.host.is_ready(), self.host.is_closed());
                category
            } else {
                "mixed consumer identity or lifecycle failed"
            };
            self.measurement_failure_reason = Some(failure);
            if let Some(owner) = &retained_owner { if let Ok(mut owner) = owner.try_borrow_mut() { owner.measurement_consumer_failed(failure); } }
            if managed { if let Some(root)=&self.bindings.measurement_root { if let Ok(mut root)=root.try_borrow_mut() { root.begin_failure_report(); } } }
            // The failed fixture cannot resume its schedule. Drain native owners
            // using the regular close path while the parent retains the failure.
            if managed { self.begin_close(window, cx); }
        }

        let visible = owned_window_state(window);
        let visible = visible.0 && !visible.1;
        let _ = self
            .host
            .publish_window_state(visible, visible && window.is_window_active());
        for _ in 0..32 {
            let Some(action) = self
                .pending_background
                .take()
                .or_else(|| self.host.poll_background_action())
            else {
                break;
            };
            use crate::platform_host::WindowCommand;
            let mut quit = false;
            let handled = if self.disposed || self.visibility_unknown || self.closing.is_some() {
                Some(false)
            } else {
                match &action.command {
                    WindowCommand::OpenWindow => {
                        let visible = set_owned_window_visibility(window, true);
                        if visible {
                            window.activate_window();
                            self.window_visible = true;
                            owned_window_state(window).0.then(|| {
                                self.surface_visibility(&self.route, true, window, cx)
                                    .is_ok()
                            })
                        } else {
                            Some(false)
                        }
                    }
                    WindowCommand::Quit => {
                        quit = true;
                        Some(true)
                    }
                    WindowCommand::BackgroundState(_) => Some(true),
                    WindowCommand::Feedback(metadata) => {
                        if !self.attached.contains_key("feedback") {
                            let surface =
                                crate::native_feedback::surface(metadata.clone(), window, cx);
                            if self.attach("feedback", surface).is_err() {
                                Some(false)
                            } else {
                                Some(self.route("feedback", window, cx).is_ok())
                            }
                        } else {
                            Some(self.route("feedback", window, cx).is_ok())
                        }
                    }
                    WindowCommand::Tray(musebench_platform::background::TrayCommand::Settings) => {
                        Some(self.route("settings", window, cx).is_ok())
                    }
                    WindowCommand::Tray(command) => {
                        if self.route("code", window, cx).is_err() {
                            Some(false)
                        } else {
                            self.attached
                                .get("code")
                                .and_then(|surface| {
                                    surface
                                        .view
                                        .clone()
                                        .downcast::<crate::code_workspace::CodeWorkspace>()
                                        .ok()
                                })
                                .and_then(|view| {
                                    view.update(cx, |view, cx| {
                                        view.background_tray(command, window, cx)
                                    })
                                })
                        }
                    }
                }
            };
            let Some(handled) = handled else {
                self.pending_background = Some(action);
                break;
            };
            if self.closing.is_none() && !self.disposed {
                let state = owned_window_state(window);
                let visible = state.0 && !state.1;
                if self
                    .host
                    .publish_window_state(visible, visible && window.is_window_active())
                    .is_err()
                {
                    self.pending_background = Some(action);
                    break;
                }
            }
            if self
                .host
                .acknowledge_background_action(&action.id, handled)
                .is_err()
            {
                self.fence_visibility("Background action acknowledgment is unknown.".into());
                break;
            }
            if quit && handled {
                if !set_owned_window_visibility(window, true) {
                    self.fence_visibility("Background quit could not restore the native window. Close was deferred.".into());
                    cx.notify();
                    break;
                }
                window.activate_window();
                self.begin_close(window, cx);
            }
        }
        if self.disposed {
            return;
        }
        if self.closing.is_none() {
            match crate::native_work_golden::tick(&self.route, window, cx) {
                Ok(Some(fixture)) => {
                    if fixture.close {
                        self.begin_close(window, cx);
                    } else if let Some(route) = fixture.route {
                        if self.route != route {
                            if let Err(error) = self.route(route, window, cx) {
                                self.status = format!("Golden native route unavailable: {error}");
                            }
                        }
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    self.status = error;
                    if crate::native_work_golden::terminal_failure() { self.begin_close(window, cx); }
                }
            }
            if let Some(fixture) = crate::continuation_workloads::tick(&self.route, window, cx) {
                if fixture.close {
                    self.begin_close(window, cx);
                } else if self.route != fixture.route {
                    let _ = self.route(fixture.route, window, cx);
                }
            }
        }
        let (visible, minimized) = owned_window_state(window);
        let visible = visible && !minimized;
        if self.window_visible != visible {
            self.window_visible = visible;
            let _ = self.surface_visibility(
                &self.route.clone(),
                visible && self.closing.is_none(),
                window,
                cx,
            );
        }
        if !window.is_visible() {
            self.observation.revoke();
        }
        if self
            .pending_navigation
            .as_ref()
            .is_some_and(UiCall::is_cancelled)
        {
            if let Some(call) = self.pending_navigation.take() {
                call.fail("unknown");
            }
        }
        if let Some(call) = self.requests.try_claim(self.observation.revision, now_ms()) {
            if self.closing.is_some() {
                call.fail("closing");
            } else {
                self.dispatch(call, window, cx);
            }
        }
        let events = std::mem::take(&mut *self.work_events.borrow_mut());
        for event in events {
            self.work_navigation(event, window, cx);
        }
        let routes = std::mem::take(&mut *self.bindings.navigation.0.borrow_mut());
        for (owner, route) in routes {
            if self.closing.is_none()
                && self.pending_navigation.is_none()
                && self
                    .attached
                    .get(&self.route)
                    .is_some_and(|surface| surface.owner_id == owner)
            {
                let _ = self.route(route.id(), window, cx);
            }
        }
        self.poll_destination_close(window, cx);
        self.poll_close(window, cx);
    }
    fn surface_visibility(
        &self,
        route: &str,
        visible: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        if self.disposed {
            return Ok(());
        }
        if self.visibility_unknown {
            return Err("visibility-unknown");
        }
        let callback = self.attached.get(route).and_then(|surface| {
            self.bindings
                .lifecycle
                .borrow()
                .get(&surface.owner_id)
                .and_then(|hooks| hooks.visibility.clone())
        });
        let traced = route == "library" || route == "work";
        if traced {
            crate::accessibility::personal_route_diagnostic(format_args!(
                "visibility target={} visible={} has_callback={} phase=enter",
                if route == "library" { "library" } else { "work" }, visible, callback.is_some()
            ));
        }
        if let Some(callback) = callback {
            let result = callback(visible, window, cx);
            if traced {
                crate::accessibility::personal_route_diagnostic(format_args!(
                    "visibility target={} visible={} phase=return success={}",
                    if route == "library" { "library" } else { "work" }, visible, result.is_ok()
                ));
            }
            result?;
        }
        Ok(())
    }
    fn fence_visibility(&mut self, detail: String) {
        self.visibility_unknown = true;
        self.status =
            format!("Native visibility outcome is unknown; owners and window retained. {detail}");
        self.observation.revoke();
    }
    fn change_visible_route(
        &mut self,
        route: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), &'static str> {
        if self.visibility_unknown {
            return Err("visibility-unknown");
        }
        let mut current = self.route.clone();
        match lifecycle::transition(&mut current, route, self.window_visible, |id, visible| {
            self.surface_visibility(id, visible, window, cx)
        }) {
            Ok(()) => {
                if self.route != current {
                    self.route_epoch = self.route_epoch.saturating_add(1);
                }
                self.route = current;
                Ok(())
            }
            Err(failure) => {
                self.observation.revoke();
                if failure.rollback_failed() {
                    self.fence_visibility(format!(
                        "{}; target hide: {:?}; original restore: {:?}",
                        failure.cause, failure.hide_target, failure.restore_previous
                    ));
                    Err("visibility-unknown")
                } else {
                    Err(failure.cause)
                }
            }
        }
    }
    fn begin_destination_close(
        &mut self,
        owner_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing.is_some() || self.destination_closing.is_some() {
            return;
        }
        let Some(surface) = self.attached.get("workDestination") else {
            return;
        };
        if !lifecycle::matches_owner(&surface.owner_id, owner_id) {
            return;
        }
        self.close_serial += 1;
        let request_id = format!("destination-close-{}", self.close_serial);
        let receipt = (surface.close)(
            SurfaceClose::Begin {
                request_id: request_id.clone(),
            },
            window,
            cx,
        )
        .filter(|r| r.owner_id == owner_id);
        self.destination_closing = Some(DestinationClosing {
            owner_id: owner_id.into(),
            request_id,
            receipt,
        });
        cx.notify();
    }
    fn poll_destination_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(closing) = &mut self.destination_closing else {
            return;
        };
        let Some(surface) = self.attached.get("workDestination") else {
            return;
        };
        if !lifecycle::matches_owner(&surface.owner_id, &closing.owner_id) {
            return;
        }
        if closing.receipt.is_none() {
            closing.receipt = (surface.close)(
                SurfaceClose::Poll {
                    request_id: closing.request_id.clone(),
                },
                window,
                cx,
            )
            .filter(|r| r.owner_id == closing.owner_id);
        }
        if lifecycle::removable(closing.receipt.as_ref().map(drain)) {
            let owner = closing.owner_id.clone();
            if self.change_visible_route("work", window, cx).is_err() {
                return;
            }
            self.attached.remove("workDestination");
            self.bindings.lifecycle.borrow_mut().remove(&owner);
            self.destination_closing = None;
            self.observation.revoke();
            cx.notify();
        }
    }
    fn resume_window_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(closing) = &self.closing else {
            return;
        };
        if !closing.preflight.permits_resume() {
            self.status="The retained editor cache is still pending or unconfirmed; the window remains open.".into();
            cx.notify();
            return;
        }
        let owner_receipts = closing.gate.receipts();
        let receipts: Vec<_> = owner_receipts
            .iter()
            .map(|r| closing.recorded.contains(&r.owner_id).then(|| drain(r)))
            .collect();
        let callbacks: Option<Vec<_>> = self
            .attached
            .values()
            .filter(|s| {
                owner_receipts
                    .iter()
                    .find(|r| r.owner_id == s.owner_id)
                    .is_none_or(|r| !lifecycle::removable(Some(drain(r))))
            })
            .map(|s| {
                self.bindings
                    .lifecycle
                    .borrow()
                    .get(&s.owner_id)
                    .and_then(|h| h.resume_close.clone())
            })
            .collect();
        if !lifecycle::resumable(&receipts, callbacks.is_some()) {
            self.status = "Editing cannot resume while an owner is pending, unknown, or lacks safe cancellation.".into();
            cx.notify();
            return;
        }
        let request = closing.request_id.clone();
        for callback in callbacks.unwrap_or_default() {
            if !callback(&request, window, cx) {
                self.status = "An owner cannot resume this close safely.".into();
                cx.notify();
                return;
            }
        }
        if !self.work.update(cx, |work, _| work.resume_close()) {
            return;
        }
        // A confirmed clean owner may have irreversibly revoked its transport.
        // Retire it only on that original proof, then construct lazily next visit.
        let retired: Vec<_> = self
            .attached
            .iter()
            .filter(|(_, surface)| {
                owner_receipts
                    .iter()
                    .any(|r| r.owner_id == surface.owner_id && lifecycle::removable(Some(drain(r))))
            })
            .map(|(route, surface)| (route.clone(), surface.owner_id.clone()))
            .collect();
        for (route, owner) in retired {
            self.attached.remove(&route);
            self.bindings.lifecycle.borrow_mut().remove(&owner);
            if self.route == route {
                self.route = "work".into();
                self.route_epoch = self.route_epoch.saturating_add(1);
            }
        }
        self.closing = None;
        if let Err(error) = self.surface_visibility(&self.route, self.window_visible, window, cx) {
            self.fence_visibility(format!("Active surface restore after close failed: {error}"));
        }
        self.observation.revoke();
        cx.notify();
    }
    fn resume_destination_close(
        &mut self,
        owner: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(closing) = &self.destination_closing else {
            return;
        };
        if !lifecycle::matches_owner(&closing.owner_id, owner) {
            return;
        }
        let callback = self
            .bindings
            .lifecycle
            .borrow()
            .get(owner)
            .and_then(|hooks| hooks.resume_close.clone());
        if !lifecycle::resumable(&[closing.receipt.as_ref().map(drain)], callback.is_some()) {
            return;
        }
        if callback.expect("checked callback")(&closing.request_id, window, cx) {
            self.destination_closing = None;
            if let Err(error) = self.surface_visibility(&self.route, self.window_visible, window, cx) {
                self.fence_visibility(format!("Destination restore after close failed: {error}"));
            }
            cx.notify();
        }
    }
    fn dispatch(&mut self, mut call: UiCall, window: &mut Window, cx: &mut Context<Self>) {
        if call.is_cancelled() {
            call.fail("expired");
            return;
        }
        let (visible, minimized) = owned_window_state(window);
        if call.request().operation == SemanticOperation::Diagnostics {
            call.complete(
                self.observation.revision,
                self.control.diagnostics(visible, minimized),
            );
            return;
        }
        let Some(inspection) = self
            .observation
            .current
            .clone()
            .filter(|_| visible && !minimized)
        else {
            call.fail("window-unavailable");
            return;
        };
        match call.request().operation {
            SemanticOperation::InspectUi => {
                let mut inspection = inspection;
                let now = std::time::Instant::now();
                if self.measurement_guarded_stage == 3 {
                    if let Some(action_id) = self.measurement_code_consumer.as_ref().and_then(|c| c.draft_focus_action()) {
                        if let Ok(workspace) = self.measurement_workspace() {
                            if let Ok(chat) = workspace.read(cx).measurement_chat() {
                                if let Some(target) = chat.read(cx).measurement_draft_focus_target(action_id, window, cx) {
                                    inspection["measurementFocus"] = target;
                                    call.complete(self.observation.revision, inspection);
                                    return;
                                }
                            }
                        }
                    }
                }
                match self.measurement_startup_focus_instruction(now, window, cx) {
                    Ok(Some(target)) => { inspection["measurementFocus"] = target; call.complete(self.observation.revision, inspection); return; }
                    Ok(None) => {}
                    Err(_) => { inspection["measurementStatus"] = serde_json::json!("unavailable"); call.complete(self.observation.revision, inspection); return; }
                }
                match self.measurement_mixed_input_instruction(now, window, cx) {
                    Ok(Some(instruction)) => { inspection["measurementInput"] = instruction; call.complete(self.observation.revision, inspection); }
                    Ok(None) => call.complete(self.observation.revision, inspection),
                    Err(_) => { inspection["measurementStatus"] = serde_json::json!("unavailable"); call.complete(self.observation.revision, inspection); },
                }
            },
            SemanticOperation::Screenshot => match owned_hwnd(window) {
                Some(hwnd) => call.capture_window(hwnd, self.observation.revision),
                None => call.fail("capture-window-unavailable"),
            },
            SemanticOperation::Navigate => {
                let SemanticArgs::Navigation(args) = &call.request().args else {
                    call.fail("invalid-request");
                    return;
                };
                let route = match args.target {
                    NavigationTarget::Work => "work",
                    NavigationTarget::Code => "code",
                    NavigationTarget::CodeSchedules => "codeSchedules",
                    NavigationTarget::Library => "library",
                    _ => {
                        call.fail("unavailable");
                        return;
                    }
                };
                match self.route(route, window, cx) {
                    Ok(()) => {
                        // Actual native route mutation is committed now; only a
                        // later root paint may establish visual settlement.
                        call.commit(self.observation.revision, json!({"route":self.route}));
                        self.pending_navigation = Some(call);
                    }
                    Err(error) => call.fail(error),
                }
            }
            SemanticOperation::Diagnostics => unreachable!(),
        }
    }
    fn measurement_close_owner(
        &self,
    ) -> Result<
        Option<Rc<RefCell<crate::continuation_measurement_runtime::MeasurementRunOwner>>>,
        &'static str,
    > {
        let from_root = match &self.bindings.measurement_root {
            Some(root) => root
                .try_borrow()
                .map_err(|_| "measurement root busy")?
                .retained(),
            None => None,
        };
        if let (Some(root), Some(shell)) = (&from_root, &self.measurement_owner) {
            if !Rc::ptr_eq(root, shell) {
                return Err("measurement owner mismatch");
            }
        }
        Ok(from_root.or_else(|| self.measurement_owner.clone()))
    }
    fn fence_measurement_for_close(&self) -> Result<(), &'static str> {
        if let Some(owner) = self.measurement_close_owner()? {
            owner
                .try_borrow_mut()
                .map_err(|_| "measurement owner busy")?
                .fence_actions_for_close();
        }
        Ok(())
    }
    fn measurement_close_wait(&mut self, mark: u8, label: &'static str) {
        if (self.measurement_idle_stage > 0 || self.measurement_guarded_stage > 0
            || self.measurement_owner.as_ref().is_some_and(|owner|owner.try_borrow().ok().is_some_and(|owner|owner.measurement_is_work_finance())))
            && self.measurement_trace_mark != mark {
            self.measurement_trace_mark = mark;
            eprintln!("measurement-shell: stage=close wait={label}");
        }
    }
    fn begin_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.visibility_unknown {
            self.measurement_close_wait(100, "visibility-unknown");
            cx.notify();
            return;
        }
        if self.closing.is_some() {
            return;
        }
        if self.destination_closing.is_some() {
            self.measurement_close_wait(101, "destination-drain");
            self.status = "Resolve the current Work destination close first.".into();
            cx.notify();
            return;
        }
        if self.fence_measurement_for_close().is_err() {
            self.measurement_close_wait(102, "measurement-owner-busy");
            self.status = "Measurement close ownership is unavailable.".into();
            cx.notify();
            return;
        }
        if let Err(error) = self.surface_visibility(&self.route, false, window, cx) {
            self.measurement_close_wait(103, "surface-visibility");
            self.fence_visibility(format!("Native surface hide before close failed: {error}"));
            cx.notify();
            return;
        }
        self.close_serial += 1;
        let request_id = format!("native-close-{}", self.close_serial);
        let mut owners = vec!["work"];
        owners.extend(self.attached.values().map(|s| s.owner_id.as_str()));
        let mut gate = CloseGate::new(&self.identity.generation, owners);
        if !gate.begin(&self.identity.generation, &request_id) {
            self.measurement_close_wait(104, "owner-inventory");
            self.status = "Close owner inventory is unavailable.".into();
            cx.notify();
            return;
        }
        let mut recorded = vec![];
        for surface in self.attached.values() {
            if let Some(receipt) = (surface.close)(
                SurfaceClose::Begin {
                    request_id: request_id.clone(),
                },
                window,
                cx,
            ) {
                if receipt.owner_id == surface.owner_id
                    && gate.record(&self.identity.generation, &request_id, receipt)
                {
                    recorded.push(surface.owner_id.clone());
                }
            }
        }
        self.work.update(cx, |work, _| work.begin_close());
        self.observation.revoke();
        self.closing = Some(Closing {
            host_shutdown: false,
            gate,
            request_id,
            recorded,
            painted: false,
            preflight: lifecycle::GlobalPreflight::Unstarted,
            preflight_attempts: 0,
        });
        cx.notify();
    }
    fn poll_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let measurement_owner = self.measurement_close_owner();
        let measurement_root = self.bindings.measurement_root.clone();
        let measurement_present = matches!(&measurement_owner, Ok(Some(_)));
        let completion_root = measurement_root.clone();
        let Some(closing) = &mut self.closing else {
            return;
        };
        let mut changed = false;
        for surface in self.attached.values() {
            if closing.recorded.contains(&surface.owner_id) {
                continue;
            }
            if let Some(receipt) = (surface.close)(
                SurfaceClose::Poll {
                    request_id: closing.request_id.clone(),
                },
                window,
                cx,
            ) {
                if receipt.owner_id == surface.owner_id
                    && closing
                        .gate
                        .record(&self.identity.generation, &closing.request_id, receipt)
                {
                    closing.recorded.push(surface.owner_id.clone());
                    changed = true;
                }
            }
        }
        let snapshot = self.work.read(cx).close_state();
        if !closing.recorded.iter().any(|id| id == "work") && snapshot.pending == 0 {
            // Work owns no editable buffer. Every dispatched Work request has
            // delivered its real terminal mailbox result before this drain.
            let mut receipt = if snapshot.unknown {
                OwnerReceipt::unknown("work")
            } else {
                OwnerReceipt::confirmed("work")
            };
            receipt.dirty = snapshot.dirty;
            closing
                .gate
                .record(&self.identity.generation, &closing.request_id, receipt);
            closing.recorded.push("work".into());
            changed = true;
        }
        let native_ready = close_ready(
            &closing.gate,
            closing.painted,
            &self.control,
            self.pending_navigation.is_some() || self.pending_background.is_some(),
        );
        if native_ready && closing.preflight == lifecycle::GlobalPreflight::Unstarted {
            closing.preflight_attempts = closing.preflight_attempts.saturating_add(1);
            closing.preflight = match self.host.begin_editor_preflight() {
                Ok(()) => lifecycle::GlobalPreflight::Pending,
                Err(musebench_bridge::HostError::Rejected) => {
                    // Try-lock contention before admission has no side effects.
                    // Retry on later timer ticks only, with a finite attempt cap.
                    if closing.preflight_attempts < 120 {
                        lifecycle::GlobalPreflight::Unstarted
                    } else {
                        lifecycle::GlobalPreflight::AdmissionUnavailable
                    }
                }
                Err(_) => lifecycle::GlobalPreflight::Unknown,
            };
            changed = true;
        }
        let preflight_result = (closing.preflight == lifecycle::GlobalPreflight::Pending)
            .then(|| self.host.poll_editor_preflight())
            .flatten();
        if let Some(result) = preflight_result {
            closing.preflight = match result {
                Ok(()) => lifecycle::GlobalPreflight::Confirmed,
                Err(musebench_bridge::HostError::Rejected) => lifecycle::GlobalPreflight::Refused,
                Err(_) => lifecycle::GlobalPreflight::Unknown,
            };
            changed = true;
        }
        if native_ready && closing.preflight.permits_close() && !closing.host_shutdown {
            match self.host.begin_final_shutdown() {
                Ok(()) => {
                    closing.host_shutdown = true;
                    changed = true;
                }
                Err(musebench_bridge::HostError::Rejected) => {}
                Err(_) => {
                    closing.preflight = lifecycle::GlobalPreflight::Unknown;
                    changed = true;
                }
            }
        }
        let cleanup = closing
            .host_shutdown
            .then(|| self.host.final_cleanup())
            .flatten();
        // Host/source drain may run before join; final release requires both.
        let measurement_ready = match measurement_owner {
            Ok(None) => true,
            Ok(Some(owner)) => match measurement_root {
                Some(root) => match root.try_borrow_mut() {
                    Ok(mut root) => match root.retained() {
                        Some(retained) if Rc::ptr_eq(&retained, &owner) => {
                            let now=std::time::Instant::now();
                            if let Some(reason) = self.measurement_failure_reason {
                                if let Ok(mut failed_owner)=owner.try_borrow_mut() { failed_owner.measurement_consumer_failed(reason); }
                                root.begin_failure_report();
                            }
                            let worker_ready=if owner.try_borrow().ok().is_some_and(|owner|owner.measurement_is_work_finance()) {
                                cleanup.as_ref().is_some_and(|cleanup|root.poll_prepared_workspace_retirement(now,cleanup).unwrap_or(false))
                            } else if owner.try_borrow().ok().is_some_and(|owner|owner.measurement_is_idle()) {
                                cleanup.as_ref().is_some_and(|cleanup|root.poll_idle_retirement(now,cleanup).unwrap_or(false))
                            } else if self.measurement_failure_reason.is_some() {
                                cleanup.as_ref().is_some_and(|cleanup| root.poll_failed_guarded_retirement(now,cleanup).unwrap_or(false))
                            } else { root.poll_source_close_progress(now).unwrap_or(false) };
                            worker_ready && root.poll_failure_report().unwrap_or(false)
                        },
                        Some(_) => false,
                        None => false,
                    },
                    Err(_) => false,
                },
                None => false,
            },
            Err(_) => false,
        };
        let final_ready = final_close_ready(
            native_ready && measurement_ready,
            closing.preflight,
            closing.host_shutdown,
            cleanup.as_ref(),
        );
        let wait = if !closing.painted { (110, "native-paint") }
            else if closing.gate.receipts().iter().any(|r| r.unknown || !r.confirmed) { (111, "native-owner-drain") }
            else if closing.gate.receipts().iter().any(|r| r.dirty || r.busy || !r.persisted) { (112, "native-owner-persistence") }
            else if !native_ready { (113, "native-operations") }
            else if !closing.preflight.permits_close() { (114, "editor-preflight") }
            else if !closing.host_shutdown { (115, "host-shutdown-admission") }
            else if cleanup.is_none() { (116, "host-drain") }
            else if !measurement_ready { (117, "measurement-drain") }
            else { (118, "host-cleanup") };
        // Record only known surface roles and terminal flags. A placeholder
        // for a still-draining owner must remain distinct from a reported unknown.
        if measurement_present && wait.0 == 111 && (changed || self.measurement_trace_mark != 111) {
            for receipt in closing.gate.receipts().iter().filter(|r| r.unknown || !r.confirmed) {
                let role = if receipt.owner_id == "work" { "work" } else {
                    self.attached.iter().find_map(|(route, surface)| {
                        (surface.owner_id == receipt.owner_id).then_some(match route.as_str() {
                            "code" => "code", "personal" => "personal", "finance" => "finance",
                            "settings" => "settings", "workDestination" => "work-destination",
                            _ => "other-attached",
                        })
                    }).unwrap_or("unattached")
                };
                eprintln!("measurement-shell: close-owner={role} terminal={} unknown={} busy={} dirty={} persisted={}",
                    closing.recorded.contains(&receipt.owner_id), receipt.unknown, receipt.busy,
                    receipt.dirty, receipt.persisted);
            }
        }
        if final_ready {
            if measurement_present {
                let Some(root) = completion_root else {
                    return;
                };
                let Ok(mut root) = root.try_borrow_mut() else {
                    return;
                };
                root.record_shell_close_confirmed();
            }
            self.control.shutdown();
            self.observation.publisher.borrow_mut().close();
            // Source/private callbacks, native owner and owned child job exited
            // normally before releasing this HWND. HostOwner only joins later.
            self.disposed = true;
            window.remove_window();
        } else {
            self.measurement_close_wait(wait.0, wait.1);
            if changed { cx.notify(); }
        }
        if cleanup
            .as_ref()
            .is_some_and(|receipt| !receipt.fully_confirmed())
        {
            self.status="Host cleanup is unknown. The window and profile remain owned; no replay or replacement.".into();
            cx.notify();
        }
    }
    fn observed_selection(
        &self,
        window: &Window,
        cx: &App,
        focus: Option<String>,
    ) -> serde_json::Value {
        json!({"visibilityUnknown":self.visibility_unknown,"route":self.route,"routeEpoch":self.route_epoch,"activeOwnerId":if self.route == "work" {Some("work")} else {self.attached.get(&self.route).map(|s|s.owner_id.as_str())},"work":self.work.read(cx).snapshot(),"destination":self.attached.get(&self.route).and_then(|s|self.bindings.lifecycle.borrow().get(&s.owner_id).and_then(|h|h.snapshot.clone())).map(|snapshot|snapshot(cx)),"focusedControlId":focus,"hasNativeFocus":window.focused(cx).is_some()})
    }
    fn painted(&mut self, frame: PaintedFrame, window: &mut Window, cx: &mut Context<Self>) {
        if self.visibility_unknown {
            self.observation.revoke();
            if let Some(call) = self.pending_navigation.take() {
                call.fail("unknown");
            }
            return;
        }
        if let Some(closing) = &mut self.closing {
            closing.painted = true;
            if let Some(call) = self.pending_navigation.take() {
                call.fail("closing");
            }
            return;
        }
        let (visible, minimized) = owned_window_state(window);
        let focus = self
            .focus
            .iter()
            .find(|(_, handle)| handle.is_focused(window))
            .map(|(id, _)| format!("native.{id}"));
        let focus_owner = focus
            .clone()
            .map(FocusOwner::Native)
            .unwrap_or(FocusOwner::None);
        let snapshot = inspect_window(
            &self.identity.generation,
            0,
            vec![self.route.clone()],
            frame.controls.clone(),
            self.observed_selection(window, cx, focus),
            frame.bounds,
        );
        let frame_actions = frame.actions.clone();
        match self
            .observation
            .publish(visible && !minimized, frame.controls, focus_owner, snapshot)
        {
            Ok(changed) => {
                frame_actions.arm(
                    &self.observation.publisher.borrow(),
                    self.observation.revision,
                );
                if changed {
                    cx.notify();
                }
                if let Some(call) = self.pending_navigation.take() {
                    call.complete_navigation(
                        self.observation.revision,
                        self.observation
                            .current
                            .clone()
                            .expect("published native observation"),
                    );
                }
            }
            Err(_) => {
                if let Some(call) = self.pending_navigation.take() {
                    call.fail("window-unavailable");
                }
            }
        }
    }
}
impl Drop for ContinuationShell {
    fn drop(&mut self) {
        crate::native_work_golden::remove();
        self.observation.publisher.borrow_mut().close();
        self.control.shutdown();
        // HostOwner outlives the app, and joins after GPUI exits. Dropping a
        // window is not a persistence receipt and never stops/replaces the host.
    }
}
impl Render for ContinuationShell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = Rc::new(RefCell::new(PaintedFrame::default()));
        let mut nav = div().flex().gap_2().p_2();
        let mut navigation = vec![
            (
                "work",
                if self.route == "sites" {
                    "Return to Work"
                } else {
                    "Work"
                },
            ),
            ("code", "Code"),
            ("codeSchedules", "Schedules"),
            ("library", "Personal"),
            ("finance", "Finance"),
            (
                "settings",
                if matches!(self.route.as_str(), "spaces" | "mobile") {
                    "Return to Settings"
                } else {
                    "Settings"
                },
            ),
        ];
        if matches!(self.route.as_str(), "settings" | "spaces" | "mobile") {
            navigation.extend([("spaces", "Spaces"), ("mobile", "Mobile")]);
        }
        for (route, label) in navigation {
            if route == "settings" && !self.available(route) {
                continue;
            }
            let weak = cx.entity().downgrade();
            let live_weak = weak.clone();
            let id = format!("native.{route}");
            let route = route.to_string();
            let dispatch_route = route.clone();
            let focus = self.focus[&route].clone();
            let dispatch_focus = focus.clone();
            let generation = self.identity.native_generation;
            let mut observed = InspectedControl::new(&id, "button", label, true, false);
            observed.disabled =
                !self.available(&route) || self.closing.is_some() || self.visibility_unknown;
            observed.selected = self.route == route;
            let semantics = FrameControlSemantics {
                id: id.clone(),
                role: musebench_platform::accessibility::AccessibilityRole::Button,
                label: label.into(),
                enabled: !observed.disabled,
                selected: observed.selected,
                focusable: true,
            };
            let control = bind_frame_control_actions(
                self.observation.publisher.clone(),
                NativeActionContext {
                    generation,
                    window_id: self.identity.window_id.clone(),
                    action_id: format!("native-action-{route}"),
                },
                frame.borrow().actions.clone(),
                semantics,
                move |_| live_weak.is_upgradable(),
                move |action, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if this.closing.is_some() || this.disposed || this.visibility_unknown {
                            return;
                        }
                        match action.action {
                            AccessibilityAction::Focus => {
                                let before = dispatch_focus.is_focused(window);
                                window.focus(&dispatch_focus, cx);
                                if dispatch_route == "library" {
                                    crate::accessibility::personal_route_diagnostic(format_args!(
                                        "dispatch target=library action=focus before={} after={}",
                                        before, dispatch_focus.is_focused(window)
                                    ));
                                }
                                cx.notify();
                            }
                            AccessibilityAction::Invoke => {
                                if dispatch_route == "library" {
                                    crate::accessibility::personal_route_diagnostic(format_args!(
                                        "dispatch target=library action=invoke focused={}",
                                        dispatch_focus.is_focused(window)
                                    ));
                                }
                                let _ = this.route(&dispatch_route, window, cx);
                            }
                            _ => {}
                        }
                    });
                },
            )
            .track_focus(&focus)
            .px_3()
            .py_2()
            .child(label);
            nav = nav.child(MeasuredNative {
                inner: control.into_any_element(),
                frame: frame.clone(),
                control: Some(observed),
                owner: None,
            });
        }
        let content = if self.visibility_unknown {
            div().p_4().child("Native visibility is unconfirmed. The window and all owners remain retained; navigation and normal close are blocked.").into_any_element()
        } else if let Some(closing) = &self.closing {
            let mut view = div()
                .p_4()
                .flex()
                .flex_col()
                .gap_2()
                .child("Native close state");
            for receipt in closing.gate.receipts() {
                let state = if !closing.recorded.contains(&receipt.owner_id) {
                    "waiting for the owner's drain receipt"
                } else if receipt.unknown || !receipt.confirmed {
                    "close blocked: outcome unconfirmed; no replay or forced close"
                } else if receipt.dirty {
                    "close blocked: unsaved native changes"
                } else if receipt.busy || !receipt.persisted {
                    "close blocked: owner did not confirm persistence"
                } else {
                    "native drain confirmed"
                };
                view = view.child(format!("{}: {state}", receipt.owner_id));
            }
            if !self.control.is_idle() || self.pending_navigation.is_some() {
                view =
                    view.child("Waiting for the actual native navigation/capture owner to settle.");
            }
            view=view.child(match closing.preflight {
                lifecycle::GlobalPreflight::Unstarted=>"Retained editor cache preflight starts after the native owners settle.",
                lifecycle::GlobalPreflight::Pending=>"Checking the retained editor cache; the window stays open.",
                lifecycle::GlobalPreflight::Confirmed=>"Retained editor cache confirmed safe for normal close.",
                lifecycle::GlobalPreflight::Refused=>"Close blocked by retained editor data. Return to editing to resolve it; no automatic retry occurred.",
                lifecycle::GlobalPreflight::AdmissionUnavailable=>"Retained editor preflight could not be admitted. Return to editing and retry later; no close operation was replayed.",
                lifecycle::GlobalPreflight::Unknown=>"Retained editor outcome is unknown. Window and cache remain owned; no replay or forced close.",
            });
            view = view.child(
                gpui_kit::component::button::Button::new("resume-native-close")
                    .label("Return to editing")
                    .disabled(
                        !closing.preflight.permits_resume()
                            || !closing.gate.receipts().iter().all(|r| {
                                closing.recorded.contains(&r.owner_id)
                                    && lifecycle::resumable(
                                        &[Some(drain(r))],
                                        r.owner_id == "work"
                                            || lifecycle::removable(Some(drain(r)))
                                            || self
                                                .bindings
                                                .lifecycle
                                                .borrow()
                                                .get(&r.owner_id)
                                                .is_some_and(|h| h.resume_close.is_some()),
                                    )
                            }),
                    )
                    .on_click(
                        cx.listener(|this, _, window, cx| this.resume_window_close(window, cx)),
                    ),
            );
            view.into_any_element()
        } else if self.route == "work" {
            self.work.clone().into_any_element()
        } else if let Some(surface) = self.attached.get(&self.route) {
            if self.route == "workDestination" {
                let owner = surface.owner_id.clone();
                let resume_owner = owner.clone();
                let state = self
                    .destination_closing
                    .as_ref()
                    .map(|c| {
                        if c.receipt
                            .as_ref()
                            .is_some_and(|r| r.unknown || !r.confirmed)
                        {
                            "Close blocked: unconfirmed outcome; owner retained."
                        } else if c.receipt.as_ref().is_some_and(|r| r.dirty) {
                            "Close blocked: unsaved native changes; return to editing to save them."
                        } else {
                            "Waiting for confirmed persistence; owner retained."
                        }
                    })
                    .unwrap_or("");
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(
                        gpui_kit::component::button::Button::new("close-work-destination")
                            .label("Close and return to Work")
                            .disabled(self.destination_closing.is_some())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.begin_destination_close(&owner, window, cx)
                            })),
                    )
                    .child(state)
                    .child(
                        gpui_kit::component::button::Button::new("resume-work-destination")
                            .label("Return to editing")
                            .disabled(!self.destination_closing.as_ref().is_some_and(|c| {
                                lifecycle::resumable(
                                    &[c.receipt.as_ref().map(drain)],
                                    self.bindings
                                        .lifecycle
                                        .borrow()
                                        .get(&c.owner_id)
                                        .is_some_and(|h| h.resume_close.is_some()),
                                )
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.resume_destination_close(&resume_owner, window, cx)
                            })),
                    )
                    .child(div().flex_1().min_h_0().child(surface.view.clone()))
                    .into_any_element()
            } else {
                surface.view.clone().into_any_element()
            }
        } else {
            div().child("Native surface unavailable").into_any_element()
        };
        MeasuredNative {
            inner: div()
                .size_full()
                .flex()
                .flex_col()
                .child(nav)
                .child(div().flex_1().min_h_0().child(content))
                .child(div().px_3().child(self.status.clone()))
                .into_any_element(),
            frame,
            control: None,
            owner: Some(cx.entity().downgrade()),
        }
    }
}
fn drain(receipt: &OwnerReceipt) -> lifecycle::Drain {
    lifecycle::Drain {
        confirmed: receipt.confirmed,
        persisted: receipt.persisted,
        dirty: receipt.dirty,
        busy: receipt.busy,
        unknown: receipt.unknown,
    }
}

#[derive(Default)]
struct PaintedFrame {
    actions: FrameActionToken,
    controls: Vec<InspectedControl>,
    bounds: [f64; 4],
}
/// Measures the child's actual layout and calls the window owner only after
/// every descendant was painted. No geometry constants or next-frame timer.
struct MeasuredNative {
    inner: AnyElement,
    frame: Rc<RefCell<PaintedFrame>>,
    control: Option<InspectedControl>,
    owner: Option<WeakEntity<ContinuationShell>>,
}
impl IntoElement for MeasuredNative {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for MeasuredNative {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.inner.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(window, cx);
        let viewport = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let clipped = bounds.intersect(&viewport);
        let rect = [
            f32::from(clipped.origin.x) as f64,
            f32::from(clipped.origin.y) as f64,
            f32::from(clipped.size.width) as f64,
            f32::from(clipped.size.height) as f64,
        ];
        if let Some(mut control) = self.control.take() {
            if rect.iter().all(|n| n.is_finite()) && rect[2] > 0. && rect[3] > 0. {
                control.bounds = json!({"x":rect[0],"y":rect[1],"width":rect[2],"height":rect[3]});
                self.frame.borrow_mut().controls.push(control);
            }
        }
        if let Some(owner) = self.owner.take() {
            self.frame.borrow_mut().bounds = rect;
            let frame = std::mem::take(&mut *self.frame.borrow_mut());
            let _ = owner.update(cx, |this, cx| this.painted(frame, window, cx));
        }
    }
}
fn owned_hwnd(window: &Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}
fn owned_window_state(window: &Window) -> (bool, bool) {
    #[cfg(target_os = "windows")]
    if let Some(hwnd) = owned_hwnd(window) {
        use windows::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{IsIconic, IsWindowVisible},
        };
        let hwnd = HWND(hwnd as *mut _);
        // HWND comes from this Window on its owner thread, never caller args.
        return unsafe {
            (
                IsWindowVisible(hwnd).as_bool() && window.is_visible(),
                IsIconic(hwnd).as_bool(),
            )
        };
    }
    (window.is_visible(), false)
}
fn set_owned_window_visibility(window: &Window, visible: bool) -> bool {
    #[cfg(target_os = "windows")]
    if let Some(hwnd) = owned_hwnd(window) {
        use windows::Win32::{
            Foundation::HWND,
            UI::WindowsAndMessaging::{IsWindowVisible, ShowWindow, SW_HIDE, SW_RESTORE},
        };
        let hwnd = HWND(hwnd as *mut _);
        // The HWND is borrowed from the GPUI Window on its UI callback thread.
        // ShowWindow may dispatch messages synchronously. Its return value is
        // the previous visibility, so verify the resulting state separately.
        unsafe {
            let _ = ShowWindow(hwnd, if visible { SW_RESTORE } else { SW_HIDE });
            return IsWindowVisible(hwnd).as_bool() == visible;
        }
    }
    false
}
fn close_ready(
    gate: &CloseGate,
    painted: bool,
    control: &ControlHandle,
    pending_navigation: bool,
) -> bool {
    painted && gate.can_close() && control.is_idle() && !pending_navigation
}
fn final_close_ready(
    native_ready: bool,
    preflight: lifecycle::GlobalPreflight,
    host_shutdown: bool,
    cleanup: Option<&crate::host_service::Cleanup>,
) -> bool {
    native_ready
        && preflight.permits_close()
        && host_shutdown
        && cleanup.is_some_and(crate::host_service::Cleanup::fully_confirmed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::core::prelude::v1::test;
    #[test]
    fn final_window_release_waits_for_all_current_gates_and_actual_delayed_cleanup() {
        use lifecycle::GlobalPreflight::*;
        let good = crate::host_service::Cleanup {
            persistence_drained: true,
            confirmed: true,
            normal_exit: true,
            error: None,
        };
        assert!(
            !final_close_ready(true, Confirmed, true, None),
            "a delayed actor receipt keeps HWND owned"
        );
        for preflight in [Pending, Refused, Unknown] {
            assert!(!final_close_ready(true, preflight, true, Some(&good)));
        }
        assert!(!final_close_ready(false, Confirmed, true, Some(&good)));
        assert!(!final_close_ready(true, Confirmed, false, Some(&good)));
        for bad in [
            crate::host_service::Cleanup {
                normal_exit: false,
                ..good.clone()
            },
            crate::host_service::Cleanup {
                confirmed: false,
                ..good.clone()
            },
            crate::host_service::Cleanup {
                persistence_drained: false,
                ..good.clone()
            },
            crate::host_service::Cleanup {
                error: Some("unknown".into()),
                ..good.clone()
            },
        ] {
            assert!(!final_close_ready(true, Confirmed, true, Some(&bad)));
        }
        assert!(final_close_ready(true, Confirmed, true, Some(&good)));
    }

    // Real private route/deactivation mechanics around supplied Work data and mailbox.
    // This is not an actual Work store, Finance workload, OS input, or frame proof.
    #[gpui_kit::test]
    fn idle_end_close_handoff_retries_same_root_after_deferred_admission(cx: &mut TestAppContext) {
        with_work_measurement_route_fixture(cx, |shell, window, cx, _, _, _| {
            let root = Rc::new(RefCell::new(crate::MeasurementRoot::default()));
            shell.bindings.measurement_root = Some(root.clone());
            shell.measurement_idle_stage = 4;
            shell.measurement_idle_close_handoff(window, cx);
            assert!(shell.closing.is_none(), "an unfinished idle phase cannot admit close");
            shell.measurement_idle_stage = 5;
            let held = root.borrow_mut();
            shell.measurement_idle_close_handoff(window, cx);
            assert!(shell.closing.is_none(), "actual root contention must defer close");
            assert_eq!(shell.measurement_idle_stage, 5, "deferral retains the pending handoff");
            assert!(!shell.disposed);
            drop(held);
            shell.measurement_idle_close_handoff(window, cx);
            assert!(shell.closing.is_some(), "the same root admits the later normal close gate");
            assert_eq!(shell.measurement_idle_stage, 6);
            assert!(!shell.disposed, "admission alone cannot release the window");
            assert!(!root.borrow().shell_close_confirmed);
            let request = shell.closing.as_ref().unwrap().request_id.clone();
            shell.measurement_idle_close_handoff(window, cx);
            assert_eq!(shell.closing.as_ref().unwrap().request_id, request, "no replacement close attempt");
        });
    }
    fn with_work_measurement_route_fixture(
        cx: &mut TestAppContext,
        run: impl FnOnce(
            &mut ContinuationShell,
            &mut Window,
            &mut Context<ContinuationShell>,
            &Rc<std::cell::Cell<bool>>,
            &Rc<std::cell::Cell<usize>>,
            &crate::work_service::WorkServiceEndpoint,
        ),
    ) {
        use crate::host_service::{HostConfig, HostOwner};
        use musebench_platform::profile::PilotProfile;
        use std::{path::Path, sync::Arc, time::Instant};
        cx.update(gpui_kit::init);
        let folder = std::env::temp_dir().join(format!(
            "muse-work-lifecycle-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(folder.join("profiles/run")).unwrap();
        std::fs::create_dir(folder.join("project")).unwrap();
        std::fs::write(folder.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&folder, &folder.join("profiles/run")).unwrap());
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let (control, requests) = crate::app_control::channel("work-route-fixture".into());
        let mut owner = HostOwner::launch(
            profile,
            HostConfig {
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                directory: repo,
                generation: "work-route-fixture".into(),
            },
            control.clone(),
        )
        .unwrap();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while !owner.handle.is_ready() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            struct InertFinance;
            impl Render for InertFinance {
                fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                    div().child("Supplied inert Finance fixture")
                }
            }
            let fail = Rc::new(std::cell::Cell::new(false));
            let constructions = Rc::new(std::cell::Cell::new(0usize));
            let count = constructions.clone();
            let bindings = NativeBindings {
                finance: Some(Rc::new(move |_, _, cx| {
                    count.set(count.get() + 1);
                    Ok(NativeSurface {
                        owner_id: "finance-fixture".into(),
                        view: cx.new(|_| InertFinance).into(),
                        close: Rc::new(|_, _, _| None),
                    })
                })),
                ..Default::default()
            };
            let should_fail = fail.clone();
            bindings.lifecycle.borrow_mut().insert(
                "finance-fixture".into(),
                SurfaceHooks {
                    visibility: Some(Rc::new(move |visible, _, _| {
                        if visible && should_fail.get() {
                            Err("fixture-show-failed")
                        } else {
                            Ok(())
                        }
                    })),
                    ..Default::default()
                },
            );
            let mut prepared = prepare(
                owner.handle.clone(),
                control,
                requests,
                WindowIdentity {
                    generation: "work-route-fixture".into(),
                    native_generation: 1,
                    window_id: "work-route-fixture".into(),
                },
                bindings,
            )
            .unwrap();
            // Supply the bounded mailbox before the one retained WorkPanel is constructed.
            let (service, endpoint) = crate::work_service::channel("g".into());
            prepared.work_service = service;
            let (root, cx) = cx.add_window_view(|window, cx| {
                let shell = cx.new(|cx| prepared.build(window, cx));
                gpui_kit::component::Root::new(shell, window, cx)
            });
            let shell = root.read_with(cx, |root, _| {
                root.view().clone().downcast::<ContinuationShell>().unwrap()
            });
            // Drive the test platform's actual activation callback and initial render.
            cx.update(|window, _| window.activate_window());
            cx.run_until_parked();
            cx.refresh().unwrap();
            cx.run_until_parked();
            cx.update(|window, _| {
                assert!(window.is_visible(), "fixture window must be visible");
                assert!(
                    window.is_window_active(),
                    "fixture window activation callback must be processed"
                );
            });
            // Initial Work render owns an ordinary LibraryRead. Settle its actual ticket
            // before installing the supplied measurement fixture; never discard it or
            // misidentify it as the later selection mutation.
            let initial = endpoint
                .try_recv()
                .expect("Work initialization must submit its ordinary read");
            assert!(
                matches!(
                    &initial.request,
                    musebench_core::work_protocol::WorkRequest::LibraryRead(_)
                ),
                "initial mailbox command must be the Work read"
            );
            endpoint
                .complete(
                    initial.ticket,
                    Ok(serde_json::json!({"revision":"2","items":[],"nextCursor":null})),
                )
                .unwrap();
            cx.update(|_, cx| {
                shell.update(cx, |shell, cx| {
                    shell.work.update(cx, |panel, _| panel.poll());
                    assert_eq!(
                        shell.work.read(cx).close_state().pending,
                        0,
                        "initial read must settle before fixture installation"
                    );
                })
            });
            assert!(
                endpoint.try_recv().is_none(),
                "no initial Work request may remain queued"
            );
            // Even the intentionally failing RED assertion must release the owned host.
            cx.update(|window, cx| {
                shell.update(cx, |shell, cx| {
                    run(shell, window, cx, &fail, &constructions, &endpoint)
                })
            });
        }));
        assert!(
            owner.shutdown().fully_confirmed(),
            "owned fixture host cleanup must be confirmed"
        );
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
    }

    fn with_shell_measurement_route_fixture(
        cx: &mut TestAppContext,
        run: impl FnOnce(
            &mut ContinuationShell,
            &mut Window,
            &mut Context<ContinuationShell>,
            &Rc<std::cell::Cell<bool>>,
            &Rc<std::cell::Cell<usize>>,
            &crate::work_service::WorkServiceEndpoint,
            &std::sync::Arc<musebench_platform::profile::PilotProfile>,
            &std::path::Path,
        ),
    ) {
        use crate::host_service::{HostConfig, HostOwner};
        use musebench_platform::profile::PilotProfile;
        use std::{path::Path, sync::Arc, time::Instant};
        cx.update(gpui_kit::init);
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let folder = std::env::temp_dir().join(format!(
            "muse-shell-measurement-{}-{}-{}",
            std::process::id(),
            now_ms(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(folder.join("profiles/run")).unwrap();
        std::fs::create_dir(folder.join("project")).unwrap();
        std::fs::write(folder.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&folder, &folder.join("profiles/run")).unwrap());
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let (control, requests) = crate::app_control::channel("work-route-fixture".into());
        let mut owner = HostOwner::launch(
            profile.clone(),
            HostConfig {
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                directory: repo,
                generation: "work-route-fixture".into(),
            },
            control.clone(),
        )
        .unwrap();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while !owner.handle.is_ready() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            struct InertFinance;
            impl Render for InertFinance {
                fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                    div().child("Supplied inert Finance fixture")
                }
            }
            let fail = Rc::new(std::cell::Cell::new(false));
            let constructions = Rc::new(std::cell::Cell::new(0usize));
            let count = constructions.clone();
            let lifecycle = LifecycleBindings::default();
            let code_lifecycle = lifecycle.clone();
            let bindings = NativeBindings {
                lifecycle,
                code: Some(Rc::new(move |host, window, cx| {
                    crate::code_workspace::native_surface_with_hooks(
                        host,
                        "work-route-fixture",
                        &code_lifecycle,
                        window,
                        cx,
                    )
                })),
                finance: Some(Rc::new(move |_, _, cx| {
                    count.set(count.get() + 1);
                    Ok(NativeSurface {
                        owner_id: "finance-fixture".into(),
                        view: cx.new(|_| InertFinance).into(),
                        close: Rc::new(|_, _, _| None),
                    })
                })),
                ..Default::default()
            };
            let should_fail = fail.clone();
            bindings.lifecycle.borrow_mut().insert(
                "finance-fixture".into(),
                SurfaceHooks {
                    visibility: Some(Rc::new(move |visible, _, _| {
                        if visible && should_fail.get() {
                            Err("fixture-show-failed")
                        } else {
                            Ok(())
                        }
                    })),
                    ..Default::default()
                },
            );
            let mut prepared = prepare(
                owner.handle.clone(),
                control,
                requests,
                WindowIdentity {
                    generation: "work-route-fixture".into(),
                    native_generation: 1,
                    window_id: "work-route-fixture".into(),
                },
                bindings,
            )
            .unwrap();
            // Supply the bounded mailbox before the one retained WorkPanel is constructed.
            let (service, endpoint) = crate::work_service::channel("g".into());
            prepared.work_service = service;
            let (root, cx) = cx.add_window_view(|window, cx| {
                let shell = cx.new(|cx| prepared.build(window, cx));
                gpui_kit::component::Root::new(shell, window, cx)
            });
            let shell = root.read_with(cx, |root, _| {
                root.view().clone().downcast::<ContinuationShell>().unwrap()
            });
            // Drive the test platform's actual activation callback and initial render.
            cx.update(|window, _| window.activate_window());
            cx.run_until_parked();
            cx.refresh().unwrap();
            cx.run_until_parked();
            cx.update(|window, _| {
                assert!(window.is_visible(), "fixture window must be visible");
                assert!(
                    window.is_window_active(),
                    "fixture window activation callback must be processed"
                );
            });
            // Initial Work render owns an ordinary LibraryRead. Settle its actual ticket
            // before installing the supplied measurement fixture; never discard it or
            // misidentify it as the later selection mutation.
            let initial = endpoint
                .try_recv()
                .expect("Work initialization must submit its ordinary read");
            assert!(
                matches!(
                    &initial.request,
                    musebench_core::work_protocol::WorkRequest::LibraryRead(_)
                ),
                "initial mailbox command must be the Work read"
            );
            endpoint
                .complete(
                    initial.ticket,
                    Ok(serde_json::json!({"revision":"2","items":[],"nextCursor":null})),
                )
                .unwrap();
            cx.update(|_, cx| {
                shell.update(cx, |shell, cx| {
                    shell.work.update(cx, |panel, _| panel.poll());
                    assert_eq!(
                        shell.work.read(cx).close_state().pending,
                        0,
                        "initial read must settle before fixture installation"
                    );
                })
            });
            assert!(
                endpoint.try_recv().is_none(),
                "no initial Work request may remain queued"
            );
            // Even the intentionally failing RED assertion must release the owned host.
            cx.update(|window, cx| {
                shell.update(cx, |shell, cx| {
                    run(
                        shell,
                        window,
                        cx,
                        &fail,
                        &constructions,
                        &endpoint,
                        &profile,
                        &folder,
                    )
                })
            });
        }));
        assert!(
            owner.shutdown().fully_confirmed(),
            "owned fixture host cleanup must be confirmed"
        );
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
    }

    fn with_shell_visual_measurement_route_fixture(
        cx: &mut TestAppContext,
        run: impl FnOnce(
            &mut gpui_kit::VisualTestContext,
            &Entity<ContinuationShell>,
            &std::sync::Arc<musebench_platform::profile::PilotProfile>,
            &std::path::Path,
        ),
    ) {
        use crate::host_service::{HostConfig, HostOwner};
        use musebench_platform::profile::PilotProfile;
        use std::{path::Path, sync::Arc, time::Instant};
        cx.update(gpui_kit::init);
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let folder = std::env::temp_dir().join(format!(
            "muse-shell-measurement-{}-{}-{}",
            std::process::id(),
            now_ms(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(folder.join("profiles/run")).unwrap();
        std::fs::create_dir(folder.join("project")).unwrap();
        std::fs::write(folder.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&folder, &folder.join("profiles/run")).unwrap());
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let (control, requests) = crate::app_control::channel("work-route-fixture".into());
        let mut owner = HostOwner::launch(
            profile.clone(),
            HostConfig {
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                directory: repo,
                generation: "work-route-fixture".into(),
            },
            control.clone(),
        )
        .unwrap();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while !owner.handle.is_ready() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            struct InertFinance;
            impl Render for InertFinance {
                fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                    div().child("Supplied inert Finance fixture")
                }
            }
            let fail = Rc::new(std::cell::Cell::new(false));
            let constructions = Rc::new(std::cell::Cell::new(0usize));
            let count = constructions.clone();
            let lifecycle = LifecycleBindings::default();
            let code_lifecycle = lifecycle.clone();
            let bindings = NativeBindings {
                lifecycle,
                code: Some(Rc::new(move |host, window, cx| {
                    crate::code_workspace::native_surface_with_hooks(
                        host,
                        "work-route-fixture",
                        &code_lifecycle,
                        window,
                        cx,
                    )
                })),
                finance: Some(Rc::new(move |_, _, cx| {
                    count.set(count.get() + 1);
                    Ok(NativeSurface {
                        owner_id: "finance-fixture".into(),
                        view: cx.new(|_| InertFinance).into(),
                        close: Rc::new(|_, _, _| None),
                    })
                })),
                ..Default::default()
            };
            let should_fail = fail.clone();
            bindings.lifecycle.borrow_mut().insert(
                "finance-fixture".into(),
                SurfaceHooks {
                    visibility: Some(Rc::new(move |visible, _, _| {
                        if visible && should_fail.get() {
                            Err("fixture-show-failed")
                        } else {
                            Ok(())
                        }
                    })),
                    ..Default::default()
                },
            );
            let mut prepared = prepare(
                owner.handle.clone(),
                control,
                requests,
                WindowIdentity {
                    generation: "work-route-fixture".into(),
                    native_generation: 1,
                    window_id: "work-route-fixture".into(),
                },
                bindings,
            )
            .unwrap();
            // Supply the bounded mailbox before the one retained WorkPanel is constructed.
            let (service, endpoint) = crate::work_service::channel("g".into());
            prepared.work_service = service;
            let (root, cx) = cx.add_window_view(|window, cx| {
                let shell = cx.new(|cx| prepared.build(window, cx));
                gpui_kit::component::Root::new(shell, window, cx)
            });
            let shell = root.read_with(cx, |root, _| {
                root.view().clone().downcast::<ContinuationShell>().unwrap()
            });
            // Drive the test platform's actual activation callback and initial render.
            cx.update(|window, _| window.activate_window());
            cx.run_until_parked();
            cx.refresh().unwrap();
            cx.run_until_parked();
            cx.update(|window, _| {
                assert!(window.is_visible(), "fixture window must be visible");
                assert!(
                    window.is_window_active(),
                    "fixture window activation callback must be processed"
                );
            });
            // Initial Work render owns an ordinary LibraryRead. Settle its actual ticket
            // before installing the supplied measurement fixture; never discard it or
            // misidentify it as the later selection mutation.
            let initial = endpoint
                .try_recv()
                .expect("Work initialization must submit its ordinary read");
            assert!(
                matches!(
                    &initial.request,
                    musebench_core::work_protocol::WorkRequest::LibraryRead(_)
                ),
                "initial mailbox command must be the Work read"
            );
            endpoint
                .complete(
                    initial.ticket,
                    Ok(serde_json::json!({"revision":"2","items":[],"nextCursor":null})),
                )
                .unwrap();
            cx.update(|_, cx| {
                shell.update(cx, |shell, cx| {
                    shell.work.update(cx, |panel, _| panel.poll());
                    assert_eq!(
                        shell.work.read(cx).close_state().pending,
                        0,
                        "initial read must settle before fixture installation"
                    );
                })
            });
            assert!(
                endpoint.try_recv().is_none(),
                "no initial Work request may remain queued"
            );
            // The callback owns the VisualTestContext across distinct update/draw cycles.
            run(cx, &shell, &profile, &folder);
        }));
        assert!(
            owner.shutdown().fully_confirmed(),
            "owned fixture host cleanup must be confirmed"
        );
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
    }

    fn with_verified_shell_visual_route_fixture(
        cx: &mut TestAppContext,
        run: impl FnOnce(
            &mut gpui_kit::VisualTestContext,
            &Entity<ContinuationShell>,
            &std::sync::Arc<musebench_platform::profile::PilotProfile>,
            &Rc<RefCell<crate::continuation_measurement_runtime::MeasurementRunOwner>>,
            &std::path::Path,
        ),
    ) {
        use crate::host_service::{HostConfig, HostOwner};
        use musebench_platform::profile::PilotProfile;
        use std::{path::Path, sync::Arc, time::Instant};
        cx.update(gpui_kit::init);
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let folder = std::env::temp_dir().join(format!(
            "muse-shell-measurement-{}-{}-{}",
            std::process::id(),
            now_ms(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(folder.join("profiles/run")).unwrap();
        std::fs::create_dir(folder.join("project")).unwrap();
        std::fs::write(folder.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&folder, &folder.join("profiles/run")).unwrap());
        // Controlled receipt and verified owner are created before the host opens stores.
        let store = b"closed fixture inventory";
        std::fs::write(profile.data_dir.join("fixture-store"), store).unwrap();
        let digest = crate::continuation_measurement_contract::digest;
        let receipt = serde_json::json!({"schemaVersion":1,"scope":"source-backed-prelaunch-not-runtime-evidence","profile":profile.data_dir.to_string_lossy(),"closed":true,"ownerReceipts":[{"name":"work","status":"closed"},{"name":"controller","status":"closed"}],"observed":{"library":{"count":200},"editorTarget":{"itemId":"20261106-0000-4000-8000-000000000000","kind":"design","revision":0,"documentSha256":"a".repeat(64)}},"files":[{"relative":"fixture-store","sha256":digest(store)}]});
        let bytes = serde_json::to_vec(&receipt).unwrap(); let preparation = digest(&bytes);
        std::fs::write(profile.data_dir.join("continuation-preparation.json"), bytes).unwrap();
        let values: serde_json::Value = serde_json::from_str(include_str!("../tests/fixtures/continuation_measurement_contract2.json")).unwrap();
        let raw = values["runs"].as_array().unwrap().iter().find(|v| v["id"] == "full120s-mixed-edit-personal120").unwrap()["canonicalPlan"].as_str().unwrap().replace(&"d".repeat(64), &preparation);
        let trust = crate::continuation_measurement_contract::TrustedMeasurementBinding { session_id:"20261109-0000-4000-8000-000000000001".into(), target:"native".into(), source_sha256:"a".repeat(64), artifact_sha256:"b".repeat(64), corpus_sha256:"c".repeat(64), preparation_sha256:preparation, plan_sha256:digest(raw.as_bytes()) };
        let validated = crate::continuation_measurement_contract::ValidatedMeasurementPlan::parse(raw.as_bytes(), &trust).unwrap();
        let ledger = crate::continuation_measurement_ledger::MeasurementLedger::new(validated, crate::continuation_measurement_ledger::PhaseOwner { id: "synthetic-app".into(), generation: "synthetic-app-generation".into(), phase_id: "synthetic-phase".into() }, 0).unwrap();
        let verified = Rc::new(RefCell::new(crate::continuation_measurement_runtime::MeasurementRunOwner::new_prepared_local_verified(profile.clone(), ledger, Instant::now()).expect("closed prepared fixture inventory")));
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let (control, requests) = crate::app_control::channel("work-route-fixture".into());
        let mut owner = HostOwner::launch(
            profile.clone(),
            HostConfig {
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                directory: repo,
                generation: "work-route-fixture".into(),
            },
            control.clone(),
        )
        .unwrap();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let deadline = Instant::now() + Duration::from_secs(15);
            while !owner.handle.is_ready() {
                assert!(Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(5));
            }
            struct InertFinance;
            impl Render for InertFinance {
                fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                    div().child("Supplied inert Finance fixture")
                }
            }
            let fail = Rc::new(std::cell::Cell::new(false));
            let constructions = Rc::new(std::cell::Cell::new(0usize));
            let count = constructions.clone();
            let lifecycle = LifecycleBindings::default();
            let code_lifecycle = lifecycle.clone();
            let bindings = NativeBindings {
                lifecycle,
                code: Some(Rc::new(move |host, window, cx| {
                    crate::code_workspace::native_surface_with_hooks(
                        host,
                        "work-route-fixture",
                        &code_lifecycle,
                        window,
                        cx,
                    )
                })),
                finance: Some(Rc::new(move |_, _, cx| {
                    count.set(count.get() + 1);
                    Ok(NativeSurface {
                        owner_id: "finance-fixture".into(),
                        view: cx.new(|_| InertFinance).into(),
                        close: Rc::new(|_, _, _| None),
                    })
                })),
                ..Default::default()
            };
            let should_fail = fail.clone();
            bindings.lifecycle.borrow_mut().insert(
                "finance-fixture".into(),
                SurfaceHooks {
                    visibility: Some(Rc::new(move |visible, _, _| {
                        if visible && should_fail.get() {
                            Err("fixture-show-failed")
                        } else {
                            Ok(())
                        }
                    })),
                    ..Default::default()
                },
            );
            let mut prepared = prepare(
                owner.handle.clone(),
                control,
                requests,
                WindowIdentity {
                    generation: "work-route-fixture".into(),
                    native_generation: 1,
                    window_id: "work-route-fixture".into(),
                },
                bindings,
            )
            .unwrap();
            // Supply the bounded mailbox before the one retained WorkPanel is constructed.
            let (service, endpoint) = crate::work_service::channel("g".into());
            prepared.work_service = service;
            let (root, cx) = cx.add_window_view(|window, cx| {
                let shell = cx.new(|cx| prepared.build(window, cx));
                gpui_kit::component::Root::new(shell, window, cx)
            });
            let shell = root.read_with(cx, |root, _| {
                root.view().clone().downcast::<ContinuationShell>().unwrap()
            });
            // Drive the test platform's actual activation callback and initial render.
            cx.update(|window, _| window.activate_window());
            cx.run_until_parked();
            cx.refresh().unwrap();
            cx.run_until_parked();
            cx.update(|window, _| {
                assert!(window.is_visible(), "fixture window must be visible");
                assert!(
                    window.is_window_active(),
                    "fixture window activation callback must be processed"
                );
            });
            // Initial Work render owns an ordinary LibraryRead. Settle its actual ticket
            // before installing the supplied measurement fixture; never discard it or
            // misidentify it as the later selection mutation.
            let initial = endpoint
                .try_recv()
                .expect("Work initialization must submit its ordinary read");
            assert!(
                matches!(
                    &initial.request,
                    musebench_core::work_protocol::WorkRequest::LibraryRead(_)
                ),
                "initial mailbox command must be the Work read"
            );
            endpoint
                .complete(
                    initial.ticket,
                    Ok(serde_json::json!({"revision":"2","items":[],"nextCursor":null})),
                )
                .unwrap();
            cx.update(|_, cx| {
                shell.update(cx, |shell, cx| {
                    shell.work.update(cx, |panel, _| panel.poll());
                    assert_eq!(
                        shell.work.read(cx).close_state().pending,
                        0,
                        "initial read must settle before fixture installation"
                    );
                })
            });
            assert!(
                endpoint.try_recv().is_none(),
                "no initial Work request may remain queued"
            );
            // The callback owns the VisualTestContext across distinct update/draw cycles.
            run(cx, &shell, &profile, &verified, &folder);
        }));
        assert!(
            owner.shutdown().fully_confirmed(),
            "owned fixture host cleanup must be confirmed"
        );
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
    }

    mod measurement_shell_registration {
        include!("../tests/continuation_measurement_shell/cases.rs");
        mod root_lifetime {
            include!("../tests/continuation_measurement_shell/root_lifetime.rs");
        }
    }

    #[gpui_kit::test]
    fn retained_work_six_cycles_follow_private_shell_routes_and_reveal(cx: &mut TestAppContext) {
        use crate::continuation_measurement_ledger::ViewIdentity;
        use crate::continuation_measurement_work::{
            WorkDirective, WorkObservation, WorkSelectionEvidence,
        };
        use crate::continuation_measurement_work_tests::work_task4_tests as f;
        with_work_measurement_route_fixture(
            cx,
            |shell, window, cx, fail, constructions, endpoint| {
                let entity = shell.work.entity_id();
                let view_id = format!("work-entity-{entity:?}");
                let mut view = ViewIdentity {
                    id: view_id.clone(),
                    epoch: shell.route_epoch.checked_add(1).unwrap(),
                };
                shell.work.update(cx, |panel, _| {
                    panel.measurement_test_install(f::ready_for_view(view.clone()))
                });
                let state = shell.work.read(cx).measurement_test_state();
                let host_address = &shell.host as *const _;
                fail.set(true);
                assert_eq!(
                    shell.route("finance", window, cx),
                    Err("fixture-show-failed")
                );
                assert_eq!(shell.route, "work");
                assert_eq!(shell.route_epoch, 0);
                assert!(
                    state.borrow().inventory_ready(),
                    "failed route cannot deactivate Work"
                );
                fail.set(false);
                let mut previous_layout = None;
                let mut previous_page = None;
                let mut previous_selection = None;
                let mut previous_serial = 0;
                let mut previous_layout_epoch = 0;
                for cycle in [0u8, 2, 4, 6, 8, 10] {
                    let scope = 11 + u64::from(cycle) * 2;
                    let layout_epoch = 2 + u64::from(cycle) * 3;
                    let query = f::action(cycle, 0);
                    assert_eq!(
                        shell
                            .work
                            .update(cx, |panel, _| panel.measurement_action(&query))
                            .unwrap(),
                        WorkObservation::Pending
                    );
                    let mut s = state.borrow_mut();
                    let request = s.input_request().unwrap();
                    assert_eq!(request.view, view);
                    assert!(request.input_serial > previous_serial);
                    previous_serial = request.input_serial;
                    if cycle > 0 {
                        let mut old = f::input(cycle, scope);
                        old.view = view.clone();
                        old.view.epoch = view.epoch.checked_sub(2).unwrap();
                        old.input_serial = request.input_serial;
                        assert!(s.observe_input(old).is_err());
                        s.observe_row_prepaint(previous_layout.clone().unwrap())
                            .unwrap();
                        assert!(s
                            .observe_applied_page(previous_page.clone().unwrap())
                            .is_err());
                        assert!(s
                            .observe_selection(previous_selection.clone().unwrap())
                            .is_err());
                        assert_eq!(s.poll_evidence().unwrap(), WorkObservation::Pending);
                    }
                    let mut input = f::input(cycle, scope);
                    input.view = view.clone();
                    input.input_serial = request.input_serial;
                    s.observe_input(input).unwrap();
                    let start = f::target(cycle) / 100 * 100;
                    s.observe_applied_page(f::page(
                        100 + u64::from(cycle),
                        scope,
                        &f::query(cycle),
                        (start..start + 100).rev().map(f::row).collect(),
                        None,
                    ))
                    .unwrap();
                    let mut row = f::layout(&query, scope, start + 99, layout_epoch);
                    row.view = view.clone();
                    s.observe_row_prepaint(row).unwrap();
                    assert_eq!(f::complete(&s).action_id, query.id);
                    let scroll = f::action(cycle, 1);
                    assert_eq!(
                        s.begin_action(&scroll, 2, scope, layout_epoch).unwrap(),
                        WorkDirective::ScrollToCurrentIndex(start + 99 - f::target(cycle))
                    );
                    let mut row = f::layout(&scroll, scope, f::target(cycle), layout_epoch + 1);
                    row.view = view.clone();
                    s.observe_row_prepaint(row).unwrap();
                    assert_eq!(f::complete(&s).action_id, scroll.id);
                    let select = f::action(cycle, 2);
                    assert_eq!(
                        s.begin_action(&select, 2, scope, layout_epoch + 1).unwrap(),
                        WorkDirective::SelectCurrentId(f::id(f::target(cycle)))
                    );
                    let ticket = f::ticket(900 + u64::from(cycle));
                    s.track_selection_ticket(ticket.clone()).unwrap();
                    let selected = WorkSelectionEvidence {
                        ticket,
                        action_id: select.id.clone(),
                        view: view.clone(),
                        source_id: "native-work-library".into(),
                        query_scope: scope,
                        selected_item_id: f::id(f::target(cycle)),
                    };
                    s.observe_selection(selected.clone()).unwrap();
                    previous_selection = Some(selected);
                    let page = f::page(
                        1000 + u64::from(cycle),
                        scope + 1,
                        &f::query(cycle),
                        (start..start + 100).rev().map(f::row).collect(),
                        None,
                    );
                    s.observe_applied_page(page.clone()).unwrap();
                    let mut row = f::layout(&select, scope + 1, f::target(cycle), layout_epoch + 2);
                    row.view = view.clone();
                    s.observe_row_prepaint(row.clone()).unwrap();
                    let complete = f::complete(&s);
                    assert_eq!(complete.action_id, select.id);
                    assert_eq!(complete.selected_item_id, Some(f::id(f::target(cycle))));
                    assert!(complete.layout_epoch > previous_layout_epoch);
                    previous_layout_epoch = complete.layout_epoch;
                    previous_page = Some(page);
                    previous_layout = Some(row);
                    drop(s);
                    shell.route("finance", window, cx).unwrap();
                    assert!(
                        state.borrow().poll_evidence().is_err(),
                        "successful hide invokes Work deactivate"
                    );
                    assert_eq!(shell.route, "finance");
                    assert_eq!(shell.attached["finance"].owner_id, "finance-fixture");
                    shell.route("work", window, cx).unwrap();
                    assert_eq!(shell.route, "work");
                    assert!(shell.window_visible);
                    assert!(
                        window.is_visible() && window.is_window_active(),
                        "fixture must confirm visible active window before reveal"
                    );
                    view.epoch = shell.route_epoch.checked_add(1).unwrap();
                    shell
                        .work
                        .update(cx, |panel, _| panel.measurement_reveal(view.clone()))
                        .expect("same retained Work must reveal after real route");
                    assert_eq!(
                        state.borrow().poll_evidence().unwrap(),
                        WorkObservation::Pending
                    );
                    assert_eq!(state.borrow().source(), "native-work-library");
                    assert!(state.borrow().inventory_ready());
                    assert_eq!(shell.work.entity_id(), entity);
                    assert!(Rc::ptr_eq(
                        &state,
                        &shell.work.read(cx).measurement_test_state()
                    ));
                    assert_eq!(&shell.host as *const _, host_address);
                    assert_eq!(constructions.get(), 1);
                    assert!(shell.work_events.borrow().is_empty());
                    assert!(endpoint.try_recv().is_none());
                }
            },
        );
    }
    #[gpui_kit::test]
    fn real_route_hidden_pending_select_drains_without_reveal_or_replay(cx: &mut TestAppContext) {
        use crate::continuation_measurement_ledger::ViewIdentity;
        use crate::continuation_measurement_work::WorkObservation;
        use serde_json::json;
        with_work_measurement_route_fixture(cx, |shell, window, cx, _, _, endpoint| {
            let entity = shell.work.entity_id();
            let id = format!("work-entity-{entity:?}");
            let view = ViewIdentity {
                id: id.clone(),
                epoch: shell.route_epoch.checked_add(1).unwrap(),
            };
            let action = shell.work.update(cx, |panel, _| {
                panel.measurement_test_install_selection(view)
            });
            let state = shell.work.read(cx).measurement_test_state();
            assert_eq!(
                shell
                    .work
                    .update(cx, |panel, _| panel.measurement_action(&action))
                    .unwrap(),
                WorkObservation::Pending
            );
            let command = endpoint
                .try_recv()
                .expect("selection must be submitted to the same mailbox");
            assert!(
                matches!(
                    &command.request,
                    musebench_core::work_protocol::WorkRequest::ItemCommand(
                        musebench_core::work_protocol::WorkItemCommand::Select { .. }
                    )
                ),
                "the owned command must be Select"
            );
            assert_eq!(
                shell.work.read(cx).close_state().pending,
                1,
                "the actual Select is the one pending operation"
            );
            assert!(
                endpoint.try_recv().is_none(),
                "no unrelated request may be mistaken for the selection"
            );
            shell.route("finance", window, cx).unwrap();
            assert!(state.borrow().poll_evidence().is_err());
            endpoint
                .complete(
                    command.ticket,
                    Ok(json!({"selectedItemId":"20261106-0000-4000-8000-000000000000"})),
                )
                .unwrap();
            shell.work.update(cx, |panel, _| panel.poll());
            assert_eq!(shell.work.read(cx).close_state().pending, 0);
            assert!(endpoint.try_recv().is_none());
            shell.route("work", window, cx).unwrap();
            let next = ViewIdentity {
                id,
                epoch: shell.route_epoch.checked_add(1).unwrap(),
            };
            assert!(shell
                .work
                .update(cx, |panel, _| panel.measurement_reveal(next))
                .is_err());
            assert!(shell
                .work
                .update(cx, |panel, _| panel.measurement_action(&action))
                .is_err());
            assert_eq!(shell.work.entity_id(), entity);
            assert!(Rc::ptr_eq(
                &state,
                &shell.work.read(cx).measurement_test_state()
            ));
            assert!(endpoint.try_recv().is_none());
            assert!(shell.work_events.borrow().is_empty());
        });
    }

    #[gpui_kit::test]
    fn sites_navigation_uses_actual_retained_owner_and_preserves_return(cx: &mut TestAppContext) {
        use crate::{
            host_service::{HostConfig, HostOwner},
            retained_services,
        };
        use musebench_core::retained_services_protocol::RetainedService;
        use musebench_platform::profile::PilotProfile;
        use std::{path::Path, sync::Arc, time::Instant};
        cx.update(gpui_kit::init);
        let folder = std::env::temp_dir().join(format!(
            "muse-route-services-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(folder.join("profiles/run")).unwrap();
        std::fs::create_dir(folder.join("project")).unwrap();
        std::fs::write(folder.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&folder, &folder.join("profiles/run")).unwrap());
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let (control, requests) = crate::app_control::channel("route-services".into());
        let mut owner = HostOwner::launch(
            profile.clone(),
            HostConfig {
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                directory: repo,
                generation: "route-services".into(),
            },
            control.clone(),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !owner.handle.is_ready() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        let lifecycle = LifecycleBindings::default();
        let sites = retained_services::native_constructor(
            RetainedService::Sites,
            "route-services".into(),
            lifecycle.clone(),
            profile.clone(),
        );
        let prepared = prepare(
            owner.handle.clone(),
            control.clone(),
            requests,
            WindowIdentity {
                generation: "route-services".into(),
                native_generation: 17,
                window_id: "route-services".into(),
            },
            NativeBindings {
                sites: Some(sites.clone()),
                spaces: Some(retained_services::native_constructor(
                    RetainedService::Spaces,
                    "route-services".into(),
                    lifecycle.clone(),
                    profile.clone(),
                )),
                mobile: Some(retained_services::native_constructor(
                    RetainedService::Mobile,
                    "route-services".into(),
                    lifecycle.clone(),
                    profile.clone(),
                )),
                code_schedules: Some(crate::schedules::native_constructor(
                    "route-services".into(),
                    lifecycle.clone(),
                )),
                settings: Some(crate::settings_destination::native_constructor(
                    "route-services".into(),
                    lifecycle.clone(),
                )),
                lifecycle: lifecycle.clone(),
                ..Default::default()
            },
        )
        .unwrap();
        let (root, cx) = cx.add_window_view(|window, cx| {
            let shell = cx.new(|cx| prepared.build(window, cx));
            gpui_kit::component::Root::new(shell, window, cx)
        });
        let shell = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ContinuationShell>().unwrap()
        });
        loop {
            let result = cx.update(|window, cx| {
                shell.update(cx, |shell, cx| {
                    sites(&shell.host, window, cx)
                        .and_then(|surface| shell.attach("sites", surface))
                })
            });
            if result.is_ok() {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "actual Sites owner admission: {result:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.work_navigation(WorkNavigation::OpenSites, window, cx);
                assert_eq!(
                    shell.route, "sites",
                    "Work Sites must use its scoped retained binding"
                );
                assert_eq!(shell.attached["sites"].owner_id, "sites");
                assert_eq!(
                    shell.observed_selection(window, cx, None)["activeOwnerId"],
                    "sites"
                );
                assert_eq!(shell.observed_selection(window, cx, None)["routeEpoch"], 1);
                let hooks = lifecycle.borrow()["sites"].clone();
                assert!(
                    hooks.visibility.is_some()
                        && hooks.resume_close.is_some()
                        && hooks.snapshot.is_some()
                );
                shell.route("work", window, cx).unwrap();
                assert_eq!(shell.route, "work");
                assert_eq!(shell.route_epoch, 2);
                shell.route("work", window, cx).unwrap();
                assert_eq!(
                    shell.route_epoch, 2,
                    "same route does not create a new owner epoch"
                );
                assert_eq!(
                    shell.attached["sites"].owner_id, "sites",
                    "return navigation cannot discard an unflushed owner"
                );
                assert_eq!(hooks.snapshot.unwrap()(cx)["visible"], false);
            })
        });
        for (route, owner_id, back) in [
            ("settings", "settings", "work"),
            ("spaces", "spaces", "settings"),
            ("mobile", "mobile", "settings"),
            ("codeSchedules", "schedules", "work"),
        ] {
            loop {
                let result = cx.update(|window, cx| {
                    shell.update(cx, |shell, cx| shell.route(route, window, cx))
                });
                if result.is_ok() {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "actual {route} admission: {result:?}"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            cx.update(|window, cx| {
                shell.update(cx, |shell, cx| {
                    assert_eq!(shell.route, route);
                    assert_eq!(shell.attached[route].owner_id, owner_id);
                    let selection = shell.observed_selection(window, cx, None);
                    assert_eq!(selection["activeOwnerId"], owner_id);
                    assert_eq!(selection["route"], route);
                    assert_eq!(selection["routeEpoch"], shell.route_epoch);
                    let hooks = lifecycle.borrow()[owner_id].clone();
                    assert!(
                        hooks.visibility.is_some()
                            && hooks.resume_close.is_some()
                            && hooks.snapshot.is_some()
                    );
                    let epoch = shell.route_epoch;
                    shell.route(back, window, cx).unwrap();
                    assert_eq!(shell.route, back);
                    assert_eq!(shell.route_epoch, epoch + 1);
                    assert_eq!(shell.attached[route].owner_id, owner_id);
                })
            });
        }
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                let epoch = shell.route_epoch;
                shell.bindings.mobile = Some(Rc::new(|_, _, _| Err("retained-host-unavailable")));
                // An already attached owner is retained even if a future constructor is unavailable.
                shell.route("mobile", window, cx).unwrap();
                assert_eq!(shell.attached["mobile"].owner_id, "mobile");
                assert_eq!(shell.route_epoch, epoch + 1);
                shell.route("settings", window, cx).unwrap();
                let before_epoch = shell.route_epoch;
                let actual_mobile = lifecycle.borrow()["mobile"].visibility.clone().unwrap();
                lifecycle.borrow_mut().get_mut("mobile").unwrap().visibility =
                    Some(Rc::new(move |visible, window, cx| {
                        actual_mobile(visible, window, cx)?;
                        if visible {
                            Err("target-show-failed")
                        } else {
                            Ok(())
                        }
                    }));
                let actual_settings = lifecycle.borrow()["settings"].visibility.clone().unwrap();
                lifecycle
                    .borrow_mut()
                    .get_mut("settings")
                    .unwrap()
                    .visibility = Some(Rc::new(move |visible, window, cx| {
                    actual_settings(visible, window, cx)?;
                    if visible {
                        Err("original-restore-failed")
                    } else {
                        Ok(())
                    }
                }));
                let mut measured =
                    InspectedControl::new("native.settings", "button", "Settings", true, false);
                measured.bounds = json!({"x":0,"y":0,"width":100,"height":30});
                shell
                    .observation
                    .publish(
                        true,
                        vec![measured],
                        FocusOwner::None,
                        json!({"route":"settings"}),
                    )
                    .unwrap();
                assert_eq!(shell.control.lifecycle_snapshot()["blocked"], false);
                assert_eq!(shell.route("mobile", window, cx), Err("visibility-unknown"));
                assert_eq!(shell.route, "settings");
                assert_eq!(shell.route_epoch, before_epoch);
                assert_eq!(
                    shell.observed_selection(window, cx, None)["activeOwnerId"],
                    "settings"
                );
                assert!(shell.visibility_unknown);
                assert!(
                    shell.status.contains("target-show-failed")
                        && shell.status.contains("original-restore-failed")
                );
                assert_eq!(
                    lifecycle.borrow()["mobile"].snapshot.as_ref().unwrap()(cx)["visible"],
                    false
                );
                assert!(shell.observation.current.is_none());
                shell.painted(PaintedFrame::default(), window, cx);
                assert!(shell.observation.current.is_none());
                assert_eq!(shell.control.lifecycle_snapshot()["blocked"], true);
                assert_eq!(shell.route("work", window, cx), Err("visibility-unknown"));
                shell.disposed = true;
                assert!(shell
                    .surface_visibility("mobile", false, window, cx)
                    .is_ok());
                assert_eq!(
                    lifecycle.borrow()["mobile"].snapshot.as_ref().unwrap()(cx)["visible"],
                    false
                );
            })
        });
        assert!(owner.shutdown().fully_confirmed());
    }
    #[gpui_kit::test]
    fn review_failed_lazy_route_restores_active_owner(cx: &mut TestAppContext) {
        use crate::host_service::{HostConfig, HostOwner};
        use musebench_platform::profile::PilotProfile;
        use std::{path::Path, sync::Arc, time::Instant};
        cx.update(gpui_kit::init);
        let fixture = std::env::temp_dir().join(format!(
            "muse-composition-review-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(fixture.join("profiles/run")).unwrap();
        std::fs::create_dir(fixture.join("project")).unwrap();
        std::fs::write(fixture.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile =
            Arc::new(PilotProfile::open(&fixture, &fixture.join("profiles/run")).unwrap());
        let (control, requests) = crate::app_control::channel("composition-test".into());
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let mut owner = HostOwner::launch(
            profile,
            HostConfig {
                directory: repo.clone(),
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: "composition-test".into(),
            },
            control.clone(),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !owner.handle.is_ready() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        struct EmptyView;
        impl Render for EmptyView {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().child("Owned test destination")
            }
        }
        let visibility = Rc::new(RefCell::new(Vec::new()));
        let fail_visibility = Rc::new(std::cell::Cell::new(0u8));
        let activation_log = Rc::new(RefCell::new(Vec::new()));
        let bindings = NativeBindings {
            code: Some(Rc::new(|_, _, _| Err("channel-busy"))),
            spaces: Some(Rc::new(|_, _, _| Err("retained-host-unavailable"))),
            mobile: Some(Rc::new(|_, _, _| Err("retained-host-unavailable"))),
            settings: Some(Rc::new(|_, _, cx| {
                Ok(NativeSurface {
                    owner_id: "work".into(),
                    view: cx.new(|_| EmptyView).into(),
                    close: Rc::new(|_, _, _| None),
                })
            })),
            ..Default::default()
        };
        let log = visibility.clone();
        let fail = fail_visibility.clone();
        let activation = activation_log.clone();
        bindings.lifecycle.borrow_mut().insert(
            "retained-owner".into(),
            SurfaceHooks {
                visibility: Some(Rc::new(move |visible, _, _| {
                    log.borrow_mut().push(visible);
                    activation.borrow_mut().push(("original", visible));
                    match (fail.get(), visible) {
                        (1, false) => Err("hide-failed"),
                        (2, true) => Err("restore-failed"),
                        _ => Ok(()),
                    }
                })),
                ..Default::default()
            },
        );
        let prepared = prepare(
            owner.handle.clone(),
            control,
            requests,
            WindowIdentity {
                generation: "composition-test".into(),
                native_generation: 1,
                window_id: "composition-fixture".into(),
            },
            bindings,
        )
        .unwrap();
        let (root, cx) = cx.add_window_view(|window, cx| {
            let shell = cx.new(|cx| prepared.build(window, cx));
            gpui_kit::component::Root::new(shell, window, cx)
        });
        let shell = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ContinuationShell>().unwrap()
        });
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell
                    .attach(
                        "workDestination",
                        NativeSurface {
                            owner_id: "retained-owner".into(),
                            view: cx.new(|_| EmptyView).into(),
                            close: Rc::new(|_, _, _| None),
                        },
                    )
                    .unwrap();
                shell.route = "workDestination".into();
                for (route, expected) in [
                    ("code", "channel-busy"),
                    ("settings", "invalid-surface-owner"),
                    ("spaces", "retained-host-unavailable"),
                    ("mobile", "retained-host-unavailable"),
                ] {
                    visibility.borrow_mut().clear();
                    assert_eq!(shell.route(route, window, cx), Err(expected));
                    assert_eq!(*visibility.borrow(), vec![false, true]);
                    assert_eq!(shell.route, "workDestination");
                    assert_eq!(shell.attached["workDestination"].owner_id, "retained-owner");
                    assert!(!shell.attached.contains_key(route));
                }
                let target_log = activation_log.clone();
                shell.bindings.lifecycle.borrow_mut().insert(
                    "sites-owner".into(),
                    SurfaceHooks {
                        visibility: Some(Rc::new(move |visible, _, _| {
                            target_log.borrow_mut().push(("target", visible));
                            if visible {
                                Err("show-failed")
                            } else {
                                Ok(())
                            }
                        })),
                        ..Default::default()
                    },
                );
                shell
                    .attach(
                        "sites",
                        NativeSurface {
                            owner_id: "sites-owner".into(),
                            view: cx.new(|_| EmptyView).into(),
                            close: Rc::new(|_, _, _| None),
                        },
                    )
                    .unwrap();
                let epoch = shell.route_epoch;
                activation_log.borrow_mut().clear();
                assert_eq!(shell.route("sites", window, cx), Err("show-failed"));
                assert_eq!(
                    shell.route, "workDestination",
                    "failed target show cannot replace the original active owner"
                );
                assert_eq!(
                    shell.route_epoch, epoch,
                    "failed activation cannot advance the route epoch"
                );
                assert_eq!(
                    shell.observed_selection(window, cx, None)["activeOwnerId"],
                    "retained-owner"
                );
                assert_eq!(
                    *activation_log.borrow(),
                    vec![
                        ("original", false),
                        ("target", true),
                        ("target", false),
                        ("original", true)
                    ]
                );
                assert_eq!(
                    shell.attached["sites"].owner_id, "sites-owner",
                    "a failed activation never discards an owner's drain obligation"
                );
                fail_visibility.set(1);
                assert_eq!(shell.route("code", window, cx), Err("hide-failed"));
                assert!(shell.status.contains("hide-failed"));
                fail_visibility.set(2);
                assert_eq!(shell.route("code", window, cx), Err("channel-busy"));
                assert!(
                    shell.status.contains("channel-busy")
                        && shell.status.contains("restore-failed")
                );
                assert_eq!(shell.route, "workDestination");
                assert_eq!(shell.attached["workDestination"].owner_id, "retained-owner");
                assert!(shell.visibility_unknown);
                assert!(shell.observation.current.is_none());
                activation_log.borrow_mut().clear();
                shell.painted(PaintedFrame::default(), window, cx);
                assert!(
                    shell.observation.current.is_none(),
                    "unknown restoration cannot publish ready on another paint"
                );
                assert_eq!(shell.route("sites", window, cx), Err("visibility-unknown"));
                assert!(
                    activation_log.borrow().is_empty(),
                    "unknown visibility cannot replay activation callbacks"
                );
                shell.begin_close(window, cx);
                assert!(
                    shell.closing.is_none(),
                    "unknown visibility cannot begin a normal close"
                );
            })
        });
        assert!(owner.shutdown().fully_confirmed());
    }
    #[gpui_kit::test]
    fn destination_retains_deferred_unknown_and_reopens_only_after_original_receipt(
        cx: &mut TestAppContext,
    ) {
        use crate::host_service::{HostConfig, HostOwner};
        use musebench_platform::profile::PilotProfile;
        use std::{cell::Cell, path::Path, sync::Arc, time::Instant};
        cx.update(gpui_kit::init);
        let fixture = std::env::temp_dir().join(format!(
            "muse-composition-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(fixture.join("profiles/run")).unwrap();
        std::fs::create_dir(fixture.join("project")).unwrap();
        std::fs::write(fixture.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile =
            Arc::new(PilotProfile::open(&fixture, &fixture.join("profiles/run")).unwrap());
        let (control, requests) = crate::app_control::channel("composition-test".into());
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let mut owner = HostOwner::launch(
            profile,
            HostConfig {
                directory: repo.clone(),
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                generation: "composition-test".into(),
            },
            control.clone(),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(15);
        while !owner.handle.is_ready() {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        }
        struct EmptyView;
        impl Render for EmptyView {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div().child("Owned test destination")
            }
        }
        let terminal = Rc::new(Cell::new(0u8));
        let serial = Rc::new(Cell::new(0u64));
        let outcome = terminal.clone();
        let next = serial.clone();
        let bindings = NativeBindings {
            work_navigation: Some(Rc::new(move |_, _, _, cx| {
                next.set(next.get() + 1);
                let id = format!("owned-view-{}", next.get());
                let receipt_owner = id.clone();
                let terminal = outcome.clone();
                Ok(NativeSurface {
                    owner_id: id,
                    view: cx.new(|_| EmptyView).into(),
                    close: Rc::new(move |_, _, _| match terminal.get() {
                        0 => None,
                        1 => Some(OwnerReceipt::unknown(&receipt_owner)),
                        _ => Some(OwnerReceipt::confirmed(&receipt_owner)),
                    }),
                })
            })),
            ..Default::default()
        };
        let prepared = prepare(
            owner.handle.clone(),
            control,
            requests,
            WindowIdentity {
                generation: "composition-test".into(),
                native_generation: 1,
                window_id: "composition-fixture".into(),
            },
            bindings,
        )
        .unwrap();
        let (root, cx) = cx.add_window_view(|window, cx| {
            let shell = cx.new(|cx| prepared.build(window, cx));
            gpui_kit::component::Root::new(shell, window, cx)
        });
        let shell = root.read_with(cx, |root, _| {
            root.view().clone().downcast::<ContinuationShell>().unwrap()
        });
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.work_navigation(WorkNavigation::OpenEditor("same-item".into()), window, cx);
                assert_eq!(shell.attached["workDestination"].owner_id, "owned-view-1");
                shell.begin_destination_close("owned-view-1", window, cx);
                shell.poll_destination_close(window, cx);
                assert!(shell.attached.contains_key("workDestination"));
                assert!(shell.destination_closing.is_some());
                terminal.set(2);
                shell.poll_destination_close(window, cx);
                assert!(!shell.attached.contains_key("workDestination"));
                assert_eq!(shell.route, "work");
                terminal.set(0);
                shell.work_navigation(WorkNavigation::OpenEditor("same-item".into()), window, cx);
                assert_eq!(shell.attached["workDestination"].owner_id, "owned-view-2");
                shell.begin_destination_close("owned-view-1", window, cx);
                assert!(
                    shell.destination_closing.is_none(),
                    "stale Back cannot close a replacement"
                );
                shell.begin_destination_close("owned-view-2", window, cx);
                terminal.set(1);
                shell.poll_destination_close(window, cx);
                terminal.set(2);
                shell.poll_destination_close(window, cx);
                assert_eq!(
                    shell.attached["workDestination"].owner_id, "owned-view-2",
                    "unknown receipt is never overwritten by a later clean queue"
                );
            })
        });
        let cleanup = owner.shutdown();
        assert!(
            cleanup.fully_confirmed(),
            "fixture host cleanup: {cleanup:?}"
        );
    }
    #[::core::prelude::v1::test]
    fn close_waits_for_real_ui_guard_and_every_registered_owner() {
        let (control, requests) = crate::app_control::channel("native-test".into());
        let mut gate = CloseGate::new("native-test", ["work", "editor"]);
        assert!(gate.begin("native-test", "close-1"));
        assert!(gate.record("native-test", "close-1", OwnerReceipt::confirmed("work")));
        assert!(
            !close_ready(&gate, true, &control, false),
            "missing editor cannot close"
        );
        assert!(gate.record("native-test", "close-1", OwnerReceipt::confirmed("editor")));
        let pending = control
            .submit(SemanticRequest {
                request_id: "capture-owner".into(),
                window_generation: "native-test".into(),
                expected_revision: 0,
                deadline_ms: now_ms() + 6000,
                operation: SemanticOperation::Screenshot,
                args: SemanticArgs::Empty(EmptyArgs {}),
            })
            .unwrap();
        let call = requests.try_claim(0, now_ms()).unwrap();
        drop(pending);
        assert!(
            !close_ready(&gate, true, &control, false),
            "cancelled caller must not drop native ownership"
        );
        drop(call);
        assert!(
            !close_ready(&gate, false, &control, false),
            "closing fence must actually paint"
        );
        assert!(
            !close_ready(&gate, true, &control, true),
            "committed navigation must settle"
        );
        assert!(close_ready(&gate, true, &control, false));
    }
    #[::core::prelude::v1::test]
    fn unknown_or_dirty_surface_never_permits_normal_close() {
        let (control, _requests) = crate::app_control::channel("native-test".into());
        for dirty in [false, true] {
            let mut gate = CloseGate::new("native-test", ["work"]);
            gate.begin("native-test", "close-1");
            let mut receipt = if dirty {
                OwnerReceipt::confirmed("work")
            } else {
                OwnerReceipt::unknown("work")
            };
            receipt.dirty = dirty;
            gate.record("native-test", "close-1", receipt);
            assert!(!close_ready(&gate, true, &control, false));
        }
    }
    #[gpui_kit::test]
    fn measurement_uses_painted_child_layout_and_excludes_fully_clipped_controls(
        cx: &mut TestAppContext,
    ) {
        let cx = cx.add_empty_window();
        let frame = Rc::new(RefCell::new(PaintedFrame::default()));
        let capture = frame.clone();
        cx.draw(
            point(px(12.), px(24.)),
            size(
                AvailableSpace::Definite(px(300.)),
                AvailableSpace::Definite(px(200.)),
            ),
            move |_, _| MeasuredNative {
                inner: div().w(px(91.)).h(px(33.)).into_any_element(),
                frame: capture,
                control: Some(InspectedControl::new(
                    "actual", "button", "Actual", true, false,
                )),
                owner: None,
            },
        );
        assert_eq!(frame.borrow().controls.len(), 1);
        assert_eq!(
            frame.borrow().controls[0].bounds,
            json!({"x":12.,"y":24.,"width":91.,"height":33.})
        );
        let capture = frame.clone();
        cx.draw(
            point(px(-1000.), px(-1000.)),
            size(
                AvailableSpace::Definite(px(300.)),
                AvailableSpace::Definite(px(200.)),
            ),
            move |_, _| MeasuredNative {
                inner: div().w(px(91.)).h(px(33.)).into_any_element(),
                frame: capture,
                control: Some(InspectedControl::new(
                    "hidden", "button", "Hidden", true, false,
                )),
                owner: None,
            },
        );
        assert_eq!(
            frame.borrow().controls.len(),
            1,
            "unpainted offscreen control must not enter inspection"
        );
    }
}
