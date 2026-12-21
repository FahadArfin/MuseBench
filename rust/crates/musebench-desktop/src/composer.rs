use gpui_kit::{
    component::{
        button::Button,
        input::{InputEditsEvent, InputEvent, Redo, Textarea, TextareaState, Undo},
        Disableable,
    },
    *,
};
use musebench_bridge::HostError;
use musebench_core::{
    model::{CleanSnapshotReconciliation, ComposerModel, DraftSaveState, DraftSaveTicket},
    protocol::{DraftReceipt, DraftSummary},
};
use sha2::{Digest, Sha256};
use std::time::Instant;

#[path = "composer_focus_diagnostic.rs"]
mod focus_diagnostic;

fn failed_save_applies(
    model: &mut ComposerModel,
    ticket: &DraftSaveTicket,
    error: &HostError,
) -> bool {
    match error {
        HostError::UnknownOutcome => model.mark_unknown(ticket).is_ok(),
        HostError::Conflict | HostError::Stale => model.reject_save(ticket, true).is_ok(),
        _ => model.reject_save(ticket, false).is_ok(),
    }
}
fn admit_input_change(
    model: &mut ComposerModel,
    text: &str,
    closing: bool,
) -> Result<bool, musebench_core::model::ModelError> {
    if closing {
        return Ok(false);
    }
    model.edit(text).map(|_| true)
}
fn set_close_fence(closing: &mut bool, fenced: bool, set_disabled: impl FnOnce(bool)) {
    // Apply both directions synchronously to the editing engine, without
    // replacing its value or undo history. Cancellation does not replay saves.
    *closing = fenced;
    set_disabled(fenced);
}
fn draft_close_ready(
    model: &ComposerModel,
    has_error: bool,
    requires_review: bool,
    editing_text: &str,
) -> bool {
    model.save_state() == &DraftSaveState::Saved
        && !has_error
        && !requires_review
        && editing_text == model.text()
}
fn meaningful_composer_bounds(bounds: [f32; 4]) -> bool {
    bounds.iter().all(|v| v.is_finite()) && bounds[2] >= 16. && bounds[3] >= 16.
}

/// Uses the child's own LayoutId; the measured rectangle is the Textarea root,
/// and a revision is acknowledged only after that exact child is painted.
struct MeasuredTextarea {
    inner: AnyElement,
    owner: WeakEntity<ComposerPanel>,
    revision: u64,
}
impl IntoElement for MeasuredTextarea {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for MeasuredTextarea {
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
        let value = [
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ];
        let viewport = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        if !meaningful_composer_bounds(value) || !bounds.intersects(&viewport) {
            return;
        }
        let revision = self.revision;
        let _ = self.owner.update(cx, |this, cx| {
            if this.prepainted_edit_revision != revision || this.bounds != Some(value) {
                this.prepainted_edit_revision = revision;
                this.bounds = Some(value);
                cx.emit(ComposerEvent::Changed);
            }
        });
    }
}

pub const COMPOSER: &str = "pilot.composer";

/// Complete Code composer. The platform editing engine owns selection, IME and
/// text undo. This view owns no transport; its parent uses one CodeServiceHandle.
pub struct FullDraftComposer {
    pub input: Entity<TextareaState>,
    pub model: musebench_core::model::PromptShelfState,
    pub closing: bool,
    pub error: Option<String>,
    pub(crate) continuation_view: Option<(String, u64)>,
    _subscription: Subscription,
    _measurement_subscription: Subscription,
    _measurement_blur_subscription: Subscription,
    _measurement_activation_subscription: Subscription,
    _measurement_visibility_subscription: Subscription,
    measurement: Option<FullDraftMeasurement>,
    focus_diagnostic: std::cell::RefCell<Option<focus_diagnostic::FocusDiagnostic>>,
}
pub struct FullDraftChanged;
impl EventEmitter<FullDraftChanged> for FullDraftComposer {}

struct FullDraftMeasurement {
    state: crate::continuation_measurement_code::CodeInputState,
    clock: crate::continuation_measurement_code::CodeInputClock,
    render_generation: u64,
    capture_serial: u64,
}
impl FullDraftComposer {
    // Called only by the private measurement preflight or marked continuation
    // renderer. Diagnostic observations cannot arm or satisfy an input request.
    pub(crate) fn diagnose_fixture_focus(&self, window: &Window, cx: &App) {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if !*ENABLED.get_or_init(|| {
            std::env::var("MUSEBENCH_RUST_FIXTURE_FOCUS_DIAGNOSTIC").as_deref() == Ok("1")
                && std::env::var("MUSEBENCH_RUST_FIXTURE_ALLOW").as_deref() == Ok("synthetic-only")
        }) {
            return;
        }
        self.focus_diagnostic
            .borrow_mut()
            .get_or_insert_with(Default::default)
            .observe(&self.input, self.measurement.is_some(), window, cx);
    }
    pub(crate) fn measurement_attach(
        &mut self,
        plan: crate::continuation_measurement_contract::ValidatedMeasurementPlan,
        owner: crate::continuation_measurement_code::CodeInputOwner,
        clock: crate::continuation_measurement_code::CodeInputClock,
    ) -> Result<(), crate::continuation_measurement_contract::MeasurementError> {
        if let Some(existing) = &mut self.measurement {
            if existing.clock.origin() == clock.origin() && existing.state.can_reuse(&plan, &owner) {
                return Ok(());
            }
            if existing.clock.origin() == clock.origin() {
                return existing.state.rebind_after_completion(&plan, owner);
            }
            return Err(crate::continuation_measurement_contract::MeasurementError("input observer already belongs to another owner"));
        }
        if owner.generation != self.model.generation {
            return Err(crate::continuation_measurement_contract::MeasurementError(
                "invalid FullDraft owner",
            ));
        }
        let state = crate::continuation_measurement_code::CodeInputState::new(
            plan,
            owner,
            clock.elapsed_ms(),
        )?;
        self.measurement = Some(FullDraftMeasurement {
            state,
            clock,
            render_generation: 0,
            capture_serial: 0,
        });
        Ok(())
    }
    fn measurement_validate_current(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, crate::continuation_measurement_contract::MeasurementError> {
        let context = self.measurement_context(window, cx).ok_or(
            crate::continuation_measurement_contract::MeasurementError("observer unavailable"),
        )?;
        let engine = crate::continuation_measurement_contract::digest(
            self.input.read(cx).value().as_bytes(),
        );
        let model =
            crate::continuation_measurement_contract::digest(self.model.draft.text.as_bytes());
        let m = self.measurement.as_mut().unwrap();
        m.state
            .validate_current(&context, &engine, &model, m.clock.elapsed_ms())
    }
    // Read-only pending gate; a completed application paint is still required.
    pub(crate) fn measurement_startup_armable(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, crate::continuation_measurement_contract::MeasurementError> {
        if !self.measurement_validate_current(window, cx)? { return Ok(false); }
        Ok(self.measurement.as_ref().is_some_and(|m| m.state.ready()))
    }
    pub(crate) fn measurement_arm_startup(
        &mut self,
        q: crate::continuation_measurement_ledger::InputRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), crate::continuation_measurement_contract::MeasurementError> {
        if !self.measurement_validate_current(window, cx)? {
            return Err(crate::continuation_measurement_contract::MeasurementError(
                "input not currently ready",
            ));
        }
        let m = self.measurement.as_mut().unwrap();
        m.state.arm_startup(q, m.clock.elapsed_ms())?;
        cx.notify();
        Ok(())
    }
    pub(crate) fn measurement_arm_action(
        &mut self,
        a: &crate::continuation_measurement_contract::MeasurementAction,
        q: crate::continuation_measurement_ledger::InputRequest,
        origin: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), crate::continuation_measurement_contract::MeasurementError> {
        if !self.measurement_validate_current(window, cx)? {
            return Err(crate::continuation_measurement_contract::MeasurementError(
                "input not currently ready",
            ));
        }
        let m = self.measurement.as_mut().unwrap();
        m.state.arm_action(a, q, origin, m.clock.elapsed_ms())?;
        cx.notify();
        Ok(())
    }
    pub(crate) fn measurement_arm_status(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<
        crate::continuation_measurement_code::CodeArmStatus,
        crate::continuation_measurement_contract::MeasurementError,
    > {
        self.measurement_validate_current(window, cx)?;
        let m = self.measurement.as_mut().unwrap();
        m.state.status(m.clock.elapsed_ms())
    }
    // Code may now be hidden: this checks retained identity and value, not focus.
    pub(crate) fn measurement_startup_proof_current(&self, proof: &crate::continuation_measurement_code::CodeStartupProof, cx: &App) -> Option<crate::continuation_measurement_code::CodeStartupContinuity> {
        let m = self.measurement.as_ref()?;
        if self.closing || self.error.is_some() || self.model.is_unknown() { return None; }
        m.state.startup_continuity(proof, m.clock.origin(), self.input.read(cx).value().as_ref(), &self.model.draft.text)
    }
    pub(crate) fn measurement_take_startup_input(&mut self, window: &mut Window, cx: &mut Context<Self>)
        -> Result<Option<crate::continuation_measurement_code::CodeStartupProof>, crate::continuation_measurement_contract::MeasurementError> {
        let context = self.measurement_context(window, cx).ok_or(crate::continuation_measurement_contract::MeasurementError("observer unavailable"))?;
        let engine = self.input.read(cx).value().to_string();
        let model = self.model.draft.text.clone();
        let m = self.measurement.as_mut().ok_or(crate::continuation_measurement_contract::MeasurementError("observer unavailable"))?;
        m.state.take_startup_proof(&context, &engine, &model, m.clock.elapsed_ms(), m.clock.origin())
    }
    pub(crate) fn measurement_take_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<
        Option<crate::continuation_measurement_code::CodeInputEvidence>,
        crate::continuation_measurement_contract::MeasurementError,
    > {
        let context = self.measurement_context(window, cx).ok_or(
            crate::continuation_measurement_contract::MeasurementError("observer unavailable"),
        )?;
        let m = self.measurement.as_mut().unwrap();
        m.state.validate_identity(&context, m.clock.elapsed_ms())?;
        m.state.take_evidence(m.clock.elapsed_ms())
    }
    // Fixed-shape diagnostics only: no draft text, IDs, paths or tokens.
    pub(crate) fn measurement_wait_diagnostic(&self, window: &Window, cx: &App) {
        let input = self.input.read(cx);
        let (observer, ready, layout, renders) = self.measurement.as_ref().map_or((false, false, 0, 0), |m| (true, m.state.ready(), m.state.layout_epoch(), m.render_generation));
        eprintln!("measurement-draft: composer_present=true observer={observer} observer_ready={ready} layout_epoch={layout} render_generation={renders} focused={} editable={} shelf_loaded={} model_pending={} model_unknown={} closing={} error={} window_active={} window_visible={} draft_revision={}",
            input.focus_handle(cx).is_focused(window), input.is_editable(), self.model.shelf.is_some(), self.model.is_pending(), self.model.is_unknown(), self.closing, self.error.is_some(), window.is_window_active(), window.is_visible(), self.model.draft.expected_draft_revision.0);
    }
    pub(crate) fn measurement_layout_epoch(&self) -> u64 {
        self.measurement
            .as_ref()
            .map_or(0, |m| m.state.layout_epoch())
    }
    pub(crate) fn measurement_activity_paint(&mut self, view: &crate::continuation_measurement_ledger::ViewIdentity, source: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<u64> {
        if !self.measurement_validate_current(window, cx).ok()? { return None; }
        let m = self.measurement.as_ref()?;
        if &m.state.owner().view != view || m.state.owner().source_id != source || !m.state.ready() { return None; }
        Some(m.state.layout_epoch())
    }
    fn measurement_context(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<crate::continuation_measurement_code::CodeInputContext> {
        let mut owner = self.measurement.as_ref()?.state.owner().clone();
        owner.generation = self.model.generation.clone();
        let composing = self.input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        });
        let input = self.input.read(cx);
        Some(crate::continuation_measurement_code::CodeInputContext {
            owner,
            window_active: window.is_window_active(),
            window_visible: window.is_visible(),
            focused: input.focus_handle(cx).is_focused(window),
            enabled: input.is_editable(),
            shelf_loaded: self.model.shelf.is_some(),
            composing,
            closing: self.closing,
            has_error: self.error.is_some(),
        })
    }
}
struct FullDraftMeasuredTextarea {
    inner: AnyElement,
    owner: WeakEntity<FullDraftComposer>,
    generation: u64,
    render_event_serial: u64,
    capture_serial: u64,
    render_arm_serial: u64,
}
impl IntoElement for FullDraftMeasuredTextarea {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for FullDraftMeasuredTextarea {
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
        fn values(b: Bounds<Pixels>) -> [f32; 4] {
            [
                f32::from(b.origin.x),
                f32::from(b.origin.y),
                f32::from(b.size.width),
                f32::from(b.size.height),
            ]
        }
        let viewport = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
        let mask = window.content_mask().bounds;
        let generation = self.generation;
        let render_event_serial = self.render_event_serial;
        let capture_serial = self.capture_serial;
        let render_arm_serial = self.render_arm_serial;
        let _ = self.owner.update(cx, |this, cx| {
            if this
                .measurement
                .as_ref()
                .is_none_or(|m| m.render_generation != generation)
            {
                return;
            }
            let Some(context) = this.measurement_context(window, cx) else {
                return;
            };
            let engine = crate::continuation_measurement_contract::digest(
                this.input.read(cx).value().as_bytes(),
            );
            let model =
                crate::continuation_measurement_contract::digest(this.model.draft.text.as_bytes());
            let m = this.measurement.as_mut().unwrap();
            let epoch = m.state.layout_epoch().saturating_add(1);
            let _ =
                m.state
                    .observe_layout(crate::continuation_measurement_code::CodeLayoutSnapshot {
                        context,
                        event_serial: m.state.last_event(),
                        render_event_serial,
                        capture_serial,
                        render_arm_serial,
                        engine_sha256: engine,
                        model_sha256: model,
                        layout_epoch: epoch,
                        elapsed_ms: m.clock.elapsed_ms(),
                        child_bounds: values(bounds),
                        viewport_bounds: values(viewport),
                        mask_bounds: values(mask),
                    });
        });
    }
}
impl FullDraftComposer {
    pub fn new(
        generation: String,
        draft: musebench_core::code_protocol::CodeDraftSaveParams,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 6)
                .placeholder("Write a prompt; Enter inserts a new line")
        });
        input.update(cx, |input, cx| {
            input.set_value(draft.text.clone(), window, cx)
        });
        let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            if matches!(event, InputEvent::Change) && !this.closing {
                let text = input.read(cx).value().to_string();
                if text != this.model.draft.text {
                    if let Some((view, epoch)) = &this.continuation_view {
                        crate::continuation_workloads::surfaces::native_input_at_frame(
                            view,
                            *epoch,
                            &text,
                            window.is_window_active()
                                && input.read(cx).focus_handle(cx).is_focused(window),
                            window,
                        );
                    }
                }
                this.model.set_composing(input.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                }));
                this.error =
                    this.model.edit_text(&text).err().map(|_| {
                        "Draft exceeds the supported limit. Shorten it before saving.".into()
                    });
                if this.error.is_none()
                    && input.read(cx).value().as_ref() == this.model.draft.text.as_str()
                {
                    if let Some(m) = this.measurement.as_mut() {
                        m.capture_serial = m.state.candidate_serial(&text).unwrap_or(0);
                    }
                }
                cx.emit(FullDraftChanged);
                cx.notify();
            }
        });
        let measurement_subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEditsEvent, window, cx| {
                let Some(handler_elapsed_ms) =
                    this.measurement.as_ref().map(|m| m.clock.elapsed_ms())
                else {
                    return;
                };
                let Some(context) = this.measurement_context(window, cx) else {
                    return;
                };
                if let Some((_, text)) = event.edits().last() {
                    let m = this.measurement.as_mut().unwrap();
                    let serial = m.state.last_event().saturating_add(1);
                    m.capture_serial = 0;
                    let _ = m.state.observe_edit(
                        crate::continuation_measurement_code::CodeEditSnapshot {
                            context,
                            event_serial: serial,
                            text: text.to_string(),
                            elapsed_ms: handler_elapsed_ms,
                        },
                    );
                }
            },
        );
        let input_focus = input.read(cx).focus_handle(cx);
        let measurement_blur_subscription = cx.on_blur(&input_focus, window, |this, _, _| {
            if let Some(m) = this.measurement.as_mut() { m.state.startup_context_lost(); }
        });
        let measurement_activation_subscription = cx.observe_window_activation(window, |this, window, _| {
            if !window.is_window_active() { if let Some(m) = this.measurement.as_mut() { m.state.startup_context_lost(); } }
        });
        let measurement_visibility_subscription = cx.observe_window_visibility(window, |this, _, window, _| {
            if !window.is_visible() { if let Some(m) = this.measurement.as_mut() { m.state.startup_context_lost(); } }
        });
        Self {
            input,
            model: musebench_core::model::PromptShelfState::new(generation, draft),
            closing: false,
            error: None,
            continuation_view: None,
            _subscription: subscription,
            _measurement_subscription: measurement_subscription,
            _measurement_blur_subscription: measurement_blur_subscription,
            _measurement_activation_subscription: measurement_activation_subscription,
            _measurement_visibility_subscription: measurement_visibility_subscription,
            measurement: None,
            focus_diagnostic: Default::default(),
        }
    }
    pub fn capture(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let composing = self.input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        });
        self.model.set_composing(composing);
        let text = self.input.read(cx).value().to_string();
        if self.model.edit_text(&text).is_err() {
            self.error = Some("Shorten the editing buffer before saving.".into());
            return false;
        }
        !composing && self.error.is_none()
    }
    pub fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let composing = self.input.update(cx, |input, cx| {
            input.marked_text_range(window, cx).is_some()
        });
        self.model.set_composing(composing);
        if !composing && self.input.read(cx).value().as_ref() != self.model.draft.text.as_str() {
            if let Some(m) = self.measurement.as_mut() {
                let _ = m.state.programmatic_sync(m.clock.elapsed_ms());
            }
            let text = self.model.draft.text.clone();
            self.input
                .update(cx, |input, cx| input.set_value(text, window, cx));
        }
        cx.notify();
    }
    pub fn fence(&mut self, cx: &mut Context<Self>) {
        self.closing = true;
        if let Some(m) = self.measurement.as_mut() {
            let _ = m.state.invalidate("FullDraft closed");
        }
        self.input
            .update(cx, |input, cx| input.set_disabled(true, cx));
        cx.notify();
    }
    pub fn has_unsaved_buffer(&self, cx: &App) -> bool {
        self.error.is_some()
            || self.model.enter() == musebench_core::model::EnterBehavior::CompleteComposition
            || self.input.read(cx).value().as_ref() != self.model.draft.text.as_str()
            || self.model.is_dirty()
    }
}
impl Render for FullDraftComposer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.measurement.is_some() || self.continuation_view.is_some() {
            self.diagnose_fixture_focus(window, cx);
        }
        let child = Textarea::new(&self.input)
            .accessibility_id("code.chat.composer")
            .aria_label("Code prompt, multiline with native selection and undo")
            .disabled(self.closing || self.model.shelf.is_none())
            .into_any_element();
        let child = if let Some(m) = self.measurement.as_mut() {
            m.render_generation = m.render_generation.saturating_add(1);
            FullDraftMeasuredTextarea {
                inner: child,
                owner: cx.weak_entity(),
                generation: m.render_generation,
                render_event_serial: m.state.last_event(),
                capture_serial: m.capture_serial,
                render_arm_serial: m.state.render_arm_serial(),
            }
            .into_any_element()
        } else {
            child
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(child)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("code.chat.undo")
                            .label("Undo text")
                            .disabled(self.closing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.input.update(cx, |input, cx| input.focus(window, cx));
                                window.dispatch_action(Box::new(Undo), cx);
                            })),
                    )
                    .child(
                        Button::new("code.chat.redo")
                            .label("Redo text")
                            .disabled(self.closing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.input.update(cx, |input, cx| input.focus(window, cx));
                                window.dispatch_action(Box::new(Redo), cx);
                            })),
                    )
                    .child(format!(
                        "{:?} · {} files · {} images · {} annotations",
                        self.model.state,
                        self.model.draft.files.len(),
                        self.model.draft.images.len(),
                        self.model.draft.annotations.len()
                    )),
            )
            .children(self.error.clone())
    }
}
pub enum ComposerEvent {
    Changed,
    Save(DraftSaveTicket),
}
impl EventEmitter<ComposerEvent> for ComposerPanel {}
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposerObservation {
    pub project_id: String,
    pub task_id: Option<String>,
    pub utf16_length: usize,
    pub text_sha256: String,
    pub edit_revision: u64,
    pub save_state: String,
    pub requires_review: bool,
    pub error_classification: Option<ComposerErrorClass>,
    pub expected_draft_revision: String,
    pub authoritative_draft_revision: String,
    pub editing_buffer_matches_model: bool,
    pub change_count: u64,
    pub save_count: u64,
    pub durable_count: u64,
    pub coalesced_changes: u64,
    pub last_frame_latency_ms: Option<f64>,
    pub frame_count: u64,
    pub prepainted_edit_revision: u64,
    pub bounds: Option<[f32; 4]>,
}
#[derive(Debug, Clone, Copy, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ComposerErrorClass {
    InputTooLong,
    UnknownOutcome,
    Conflict,
    Rejected,
}
pub struct ComposerPanel {
    pub input: Entity<TextareaState>,
    model: ComposerModel,
    _subscriptions: Vec<Subscription>,
    error: Option<String>,
    error_classification: Option<ComposerErrorClass>,
    authoritative_draft_revision: String,
    requires_review: bool,
    change_count: u64,
    save_count: u64,
    durable_count: u64,
    coalesced_changes: u64,
    last_frame_latency_ms: Option<f64>,
    frame_count: u64,
    prepainted_edit_revision: u64,
    bounds: Option<[f32; 4]>,
    closing: bool,
}
impl ComposerPanel {
    pub fn new(
        generation: &str,
        draft: DraftSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 8)
                .placeholder("Write a fixture draft — Enter inserts a new line")
        });
        input.update(cx, |input, cx| {
            input.set_value(draft.text.clone(), window, cx)
        });
        let subscription = cx.subscribe_in(&input, window, |this, input, event, window, cx| {
            if matches!(event, InputEvent::Change) {
                let text = input.read(cx).value().to_string();
                let started = Instant::now();
                match admit_input_change(&mut this.model, &text, this.closing) {
                    Ok(true) => {
                        this.error = None;
                        if !this.requires_review {
                            this.error_classification = None;
                        }
                        this.change_count += 1;
                        this.save(false, cx);
                    }
                    Ok(false) => return,
                    Err(_) => {
                        this.error_classification = Some(ComposerErrorClass::InputTooLong);
                        this.error =
                            Some("Draft exceeds 16,000 UTF-16 units. Edit it before saving.".into())
                    }
                }
                let weak = cx.entity().downgrade();
                window.on_next_frame(move |_, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        this.last_frame_latency_ms = Some(started.elapsed().as_secs_f64() * 1000.);
                        this.frame_count += 1;
                        cx.emit(ComposerEvent::Changed);
                        cx.notify();
                    });
                });
                cx.emit(ComposerEvent::Changed);
                cx.notify();
            }
            // Textarea's editing engine owns IME/multiline/undo/redo. There is
            // deliberately no PressEnter->Send handler or provider operation.
        });
        Self {
            input,
            authoritative_draft_revision: draft.draft_revision.clone(),
            model: ComposerModel::new(generation, draft),
            _subscriptions: vec![subscription],
            error: None,
            error_classification: None,
            requires_review: false,
            change_count: 0,
            save_count: 0,
            durable_count: 0,
            coalesced_changes: 0,
            last_frame_latency_ms: None,
            frame_count: 0,
            prepainted_edit_revision: 0,
            bounds: None,
            closing: false,
        }
    }
    pub fn prepare_close(&mut self, cx: &mut Context<Self>) -> bool {
        // Read the actual editing engine before fencing edits; an emitted Change
        // may still be queued when the platform close request arrives.
        let latest = self.input.read(cx).value().to_string();
        // Fence the real engine synchronously, before any all-saved decision;
        // waiting for a future Textarea render leaves a key/Undo admission gap.
        let input = self.input.clone();
        set_close_fence(&mut self.closing, true, |disabled| {
            input.update(cx, |input, cx| input.set_disabled(disabled, cx))
        });
        if latest != self.model.text() && self.model.edit(&latest).is_err() {
            self.error_classification = Some(ComposerErrorClass::InputTooLong);
            self.error = Some("Latest draft exceeds 16,000 UTF-16 units and is not saved.".into());
        }
        self.save(false, cx);
        self.close_ready(cx)
    }
    pub fn cancel_close(&mut self, cx: &mut Context<Self>) {
        let input = self.input.clone();
        set_close_fence(&mut self.closing, false, |disabled| {
            input.update(cx, |input, cx| input.set_disabled(disabled, cx))
        });
        // Retain the exact editing buffer, undo history, pending save ownership,
        // and recovery errors. A later valid edit follows the ordinary save path.
        cx.notify();
    }
    pub fn close_ready(&self, cx: &App) -> bool {
        draft_close_ready(
            &self.model,
            self.error.is_some(),
            self.requires_review,
            &self.input.read(cx).value(),
        )
    }
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.update(cx, |input, cx| input.focus(window, cx));
    }
    pub fn has_focus(&self, window: &Window, cx: &App) -> bool {
        self.input.read(cx).focus_handle(cx).is_focused(window)
    }
    pub fn synthetic_edit(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| {
            input.replace_all(text.to_string(), window, cx)
        });
    }
    fn save(&mut self, explicit: bool, cx: &mut Context<Self>) {
        if explicit {
            self.requires_review = false;
        }
        if self.requires_review || self.error.is_some() {
            return;
        }
        match self.model.begin_save() {
            Ok(ticket) => {
                self.save_count += 1;
                cx.emit(ComposerEvent::Save(ticket));
            }
            Err(musebench_core::model::ModelError::SaveInFlight) => self.coalesced_changes += 1,
            _ => (),
        }
    }
    pub fn finished(
        &mut self,
        ticket: &DraftSaveTicket,
        result: Result<DraftReceipt, HostError>,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = &result {
            if !failed_save_applies(&mut self.model, ticket, error) {
                return;
            }
        }
        match result {
            Ok(receipt) => {
                let revision = receipt.draft_revision.clone();
                if self.model.complete_save(ticket, receipt).is_ok() {
                    self.authoritative_draft_revision = revision;
                    self.durable_count += 1;
                    // A newer oversized native edit was never admitted to the
                    // model. An older durable receipt must not clear its warning
                    // or make the unsaved editing buffer look saved.
                    let oversized_buffer = matches!(self.error_classification, Some(ComposerErrorClass::InputTooLong))
                        && self.input.read(cx).value() != self.model.text();
                    if !oversized_buffer {
                        self.error = None;
                        self.error_classification = None;
                    }
                    self.save(false, cx);
                }
            }
            Err(HostError::UnknownOutcome) => {
                self.error_classification = Some(ComposerErrorClass::UnknownOutcome);
                self.requires_review = true;
                self.error = Some(
                    "Save outcome unknown. Reconnect and review the recovered draft before saving."
                        .into(),
                );
            }
            Err(HostError::Conflict | HostError::Stale) => {
                self.error_classification = Some(ComposerErrorClass::Conflict);
                self.requires_review = true;
                self.error = Some(
                    "Draft changed in the host. Your text is retained; refresh and review it."
                        .into(),
                );
            }
            Err(_) => {
                self.error_classification = Some(ComposerErrorClass::Rejected);
                self.error =
                    Some("Draft save was rejected. Your text remains in this editor.".into());
            }
        }
        cx.emit(ComposerEvent::Changed);
        cx.notify();
    }
    pub fn recover(
        &mut self,
        generation: &str,
        draft: DraftSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if draft.project_id != self.model.owner().project_id
            || draft.task_id != self.model.owner().task_id
        {
            return;
        }
        self.authoritative_draft_revision = draft.draft_revision.clone();
        if matches!(
            self.model.save_state(),
            DraftSaveState::Unknown | DraftSaveState::Conflict
        ) {
            // A queued native edit must enter the model before recovery can
            // replace the editing buffer. Oversized text stays in the engine.
            let editing_text = self.input.read(cx).value().to_string();
            if editing_text != self.model.text() && self.model.edit(&editing_text).is_err() {
                return;
            }
            if self.model.recover(generation, draft).is_ok() {
                self.requires_review = true;
                self.error = None;
            }
        } else if !self.requires_review && self.error.is_none() {
            // Marked IME text emits no Change event, and its current preedit
            // can equal the durable text. Read the real engine immediately
            // before reconciliation; set_value would clear its composition
            // and undo transaction even when the model still looks pristine.
            if self.input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            }) {
                return;
            }
            let editing_text = self.input.read(cx).value().to_string();
            if self
                .model
                .reconcile_clean_snapshot(generation, draft, &editing_text)
                == CleanSnapshotReconciliation::TextChanged
            {
                self.input.update(cx, |input, cx| {
                    input.set_value(self.model.text().to_string(), window, cx)
                });
            }
        }
    }
    pub fn host_restarted(
        &mut self,
        generation: &str,
        draft: DraftSummary,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.authoritative_draft_revision = draft.draft_revision.clone();
        let editing_text = self.input.read(cx).value().to_string();
        if editing_text != self.model.text() && self.model.edit(&editing_text).is_err() {
            self.requires_review = true;
            self.error_classification = Some(ComposerErrorClass::InputTooLong);
            return;
        }
        let unresolved = matches!(
            self.model.save_state(),
            DraftSaveState::Saving | DraftSaveState::Unknown | DraftSaveState::Conflict
        );
        if self.model.recover(generation, draft).is_ok() {
            self.input.update(cx, |input, cx| {
                input.set_value(self.model.text().to_string(), window, cx)
            });
            self.requires_review = unresolved;
            self.error = None;
        }
    }
    pub fn observation(&self, cx: &App) -> ComposerObservation {
        let text = self.input.read(cx).value();
        ComposerObservation {
            project_id: self.model.owner().project_id.clone(),
            task_id: self.model.owner().task_id.clone(),
            utf16_length: text.encode_utf16().count(),
            text_sha256: format!("{:x}", Sha256::digest(text.as_bytes())),
            edit_revision: self.model.edit_revision(),
            save_state: format!("{:?}", self.model.save_state()),
            requires_review: self.requires_review,
            error_classification: self.error_classification,
            expected_draft_revision: self
                .model
                .pending_expected_revision()
                .unwrap_or(&self.model.owner().draft_revision)
                .to_string(),
            authoritative_draft_revision: self.authoritative_draft_revision.clone(),
            editing_buffer_matches_model: text.as_ref() == self.model.text(),
            change_count: self.change_count,
            save_count: self.save_count,
            durable_count: self.durable_count,
            coalesced_changes: self.coalesced_changes,
            last_frame_latency_ms: self.last_frame_latency_ms,
            frame_count: self.frame_count,
            prepainted_edit_revision: self.prepainted_edit_revision,
            bounds: self.bounds,
        }
    }
}
impl Render for ComposerPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let weak = cx.entity().downgrade();
        let revision = self.model.edit_revision();
        let status = self.error.clone().unwrap_or_else(|| {
            if self.requires_review {
                "Recovered draft retained. Review it and choose Save draft.".into()
            } else {
                match self.model.save_state() {
                    DraftSaveState::Saved => "Draft saved durably • fixture only".into(),
                    DraftSaveState::Saving => "Saving draft…".into(),
                    _ => "Draft retained locally".into(),
                }
            }
        });
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(MeasuredTextarea {
                inner: Textarea::new(&self.input)
                    .accessibility_id(COMPOSER)
                    .aria_label("Fixture draft, multiline, no provider send")
                    .disabled(self.closing)
                    .into_any_element(),
                owner: weak,
                revision,
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Button::new("pilot.chat.save-draft")
                            .label("Save draft")
                            .accessibility_id("pilot.chat.save-draft")
                            .accessibility_label("Save fixture draft durably")
                            .disabled(self.error.is_some())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.save(true, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("pilot.chat.undo")
                            .label("Undo")
                            .accessibility_id("pilot.chat.undo")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.focus(window, cx);
                                window.dispatch_action(Box::new(Undo), cx);
                            })),
                    )
                    .child(
                        Button::new("pilot.chat.redo")
                            .label("Redo")
                            .accessibility_id("pilot.chat.redo")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.focus(window, cx);
                                window.dispatch_action(Box::new(Redo), cx);
                            })),
                    )
                    .child(
                        div()
                            .id("pilot.chat.draft-status")
                            .role(Role::Status)
                            .aria_label(status.clone())
                            .child(status),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        admit_input_change, draft_close_ready, failed_save_applies, meaningful_composer_bounds,
        set_close_fence,
    };
    use gpui_kit::{AppContext, EntityInputHandler, TestAppContext, WindowOptions};
    use musebench_bridge::HostError;
    use musebench_core::{model::ComposerModel, protocol::DraftSummary};

    #[gpui_kit::test]
    fn attachment_composer_ime_snapshot_keeps_native_selection_and_undo(cx: &mut TestAppContext) {
        use musebench_core::code_protocol::*;
        let payload:CodeDraftSaveParams=serde_json::from_value(serde_json::json!({"owner":{"projectId":"p","taskId":"task"},"expectedDraftRevision":"1","text":"a","mode":"plan","files":[],"images":[{"id":"a".repeat(64),"name":"owned.png","mime":"image/png","bytes":68}],"annotations":[]})).unwrap();
        cx.update(gpui_kit::init);
        let (handle, composer) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| super::FullDraftComposer::new("g".into(), payload, window, cx))
            })
            .unwrap()
        });
        let input = cx.update(|cx| composer.read(cx).input.clone());
        cx.update_window(handle,|_,window,cx|{
            composer.update(cx,|c,_|{let initial:CodeShelf=serde_json::from_value(serde_json::json!({"draftRevision":"1","draft":{"text":"a","mode":"plan","files":[],"images":c.model.draft.images},"entries":[]})).unwrap();c.model.load(initial).unwrap();});
            input.update(cx,|input,cx|{input.set_disabled(false,cx);input.set_value("z",window,cx);input.replace_all("a",window,cx);input.replace_and_mark_text_in_range(Some(0..1),"a",Some(1..1),window,cx);});
            composer.update(cx,|c,cx|{
                assert!(!c.capture(window,cx));
                let shelf:CodeShelf=serde_json::from_value(serde_json::json!({"draftRevision":"2","draft":{"text":"remote","mode":"plan","files":[],"images":[{"id":"a".repeat(64),"name":"owned.png","mime":"image/png","bytes":68}]},"entries":[]})).unwrap();
                c.model.load(shelf).unwrap();c.sync(window,cx);
                assert_eq!(c.input.read(cx).value(),"a");assert_eq!(c.model.draft.images.len(),1);
            });
            input.update(cx,|input,cx|{assert_eq!(input.selected_text_range(false,window,cx).unwrap().range,1..1);input.replace_text_in_range(None,"日本",window,cx);input.focus(window,cx);});
            window.refresh();window.draw(cx).clear(cx);
        }).unwrap();
        cx.update(|cx| assert_eq!(composer.read(cx).model.draft.text, "日本"));
        cx.dispatch_action(handle, super::Undo);
        cx.update(|cx| {
            assert_eq!(input.read(cx).value(), "a");
            assert_eq!(composer.read(cx).model.draft.images.len(), 1);
        });
        cx.dispatch_action(handle, super::Undo);
        cx.update(|cx| assert_eq!(input.read(cx).value(), "z"));
    }

    #[gpui_kit::test]
    fn same_text_marked_composition_defers_snapshot_without_resetting_native_history(
        cx: &mut TestAppContext,
    ) {
        let summary = |text: &str, revision: &str| DraftSummary {
            project_id: "p".into(),
            task_id: Some("task".into()),
            text: text.into(),
            mode: "code".into(),
            draft_revision: revision.into(),
            has_attachments: false,
        };
        cx.update(gpui_kit::init);
        let (handle, composer) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| super::ComposerPanel::new("g", summary("a", "A"), window, cx))
            })
            .unwrap()
        });
        let input = cx.update(|cx| composer.read(cx).input.clone());
        // Seed real native undo history while keeping the model's pristine
        // baseline "a". set_value emits no Change; replace_all emits only "a".
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |input, cx| {
                input.set_value("z", window, cx);
                input.replace_all("a", window, cx);
            });
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |input, cx| {
                // Real IME input protocol: equal current text still has a live
                // marked range, and does not emit InputEvent::Change.
                input.replace_and_mark_text_in_range(Some(0..1), "a", Some(1..1), window, cx);
                assert_eq!(input.marked_text_range(window, cx), Some(0..1));
            });
            composer.update(cx, |composer, cx| {
                assert_eq!(composer.model.edit_revision(), 0);
                composer.recover("g", summary("b", "B"), window, cx);
                assert_eq!(composer.input.read(cx).value(), "a");
                assert_eq!(composer.model.text(), "a");
                assert_eq!(composer.model.owner().draft_revision, "A");
                assert_eq!(composer.model.edit_revision(), 0);
                assert_eq!(composer.model.pending_expected_revision(), None);
                // Same-text metadata also waits for completion of composition.
                composer.recover("g", summary("a", "C"), window, cx);
                assert_eq!(composer.model.owner().draft_revision, "A");
            });
            input.update(cx, |input, cx| {
                assert_eq!(input.marked_text_range(window, cx), Some(0..1));
                assert_eq!(
                    input.selected_text_range(false, window, cx).unwrap().range,
                    1..1
                );
                input.replace_text_in_range(None, "日本", window, cx);
                assert_eq!(input.marked_text_range(window, cx), None);
                assert_eq!(input.value(), "日本");
            });
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            assert_eq!(composer.read(cx).model.edit_revision(), 1);
            assert_eq!(
                composer.read(cx).model.pending_expected_revision(),
                Some("A")
            );
            composer.update(cx, |composer, cx| composer.focus(window, cx));
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.dispatch_action(handle, super::Undo);
        cx.update(|cx| {
            assert_eq!(
                input.read(cx).value(),
                "a",
                "IME commit remains one native undo gesture"
            )
        });
        cx.dispatch_action(handle, super::Undo);
        cx.update(|cx| {
            assert_eq!(
                input.read(cx).value(),
                "z",
                "preexisting native undo history was retained"
            )
        });
    }
    #[gpui_kit::test]
    fn older_save_receipt_preserves_oversized_native_edit_warning(cx: &mut TestAppContext) {
        use musebench_core::protocol::DraftReceipt;
        let draft = DraftSummary { project_id: "p".into(), task_id: Some("task".into()),
            text: "old".into(), mode: "code".into(), draft_revision: "one".into(), has_attachments: false };
        cx.update(gpui_kit::init);
        let (handle, composer) = cx.update(|cx| gpui_kit::open_window(WindowOptions::default(), cx,
            |window, cx| cx.new(|cx| super::ComposerPanel::new("g", draft, window, cx))).unwrap());
        let ticket = cx.update(|cx| composer.update(cx, |panel, _| {
            panel.model.edit("valid pending").unwrap();
            panel.model.begin_save().unwrap()
        }));
        let input = cx.update(|cx| composer.read(cx).input.clone());
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |input, cx| input.replace_all("x".repeat(16001), window, cx));
        }).unwrap();
        cx.update(|cx| composer.update(cx, |panel, cx| {
            assert!(matches!(panel.error_classification, Some(super::ComposerErrorClass::InputTooLong)));
            panel.finished(&ticket, Ok(DraftReceipt { project_id: "p".into(), task_id: Some("task".into()),
                durable: true, draft_revision: "two".into() }), cx);
            assert!(matches!(panel.error_classification, Some(super::ComposerErrorClass::InputTooLong)));
            assert!(panel.error.is_some());
            assert_eq!(panel.input.read(cx).value().len(), 16001);
            assert!(!panel.close_ready(cx));
        }));
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |input, cx| input.replace_all("corrected", window, cx));
        }).unwrap();
        cx.update(|cx| {
            assert!(composer.read(cx).error.is_none());
            assert_eq!(composer.read(cx).model.text(), "corrected");
        });
    }

    #[test]
    fn cancel_close_preserves_oversized_input_and_reenables_editing_before_a_later_close() {
        let draft = DraftSummary {
            project_id: "p".into(),
            task_id: Some("task".into()),
            text: "durable".into(),
            mode: "code".into(),
            draft_revision: "token".into(),
            has_attachments: false,
        };
        let mut model = ComposerModel::new("g", draft);
        let mut engine_text = "🧭".repeat(8001);
        let retained = engine_text.clone();
        let mut closing = false;
        let mut engine_disabled = false;
        assert!(admit_input_change(&mut model, &engine_text, closing).is_err());
        set_close_fence(&mut closing, true, |disabled| engine_disabled = disabled);
        assert!(closing && engine_disabled);
        assert!(!admit_input_change(&mut model, "queued edit", closing).unwrap());
        set_close_fence(&mut closing, false, |disabled| engine_disabled = disabled);
        assert!(!closing && !engine_disabled);
        assert_eq!(engine_text, retained);
        engine_text = "shortened 你好 🧭".into();
        assert!(admit_input_change(&mut model, &engine_text, closing).unwrap());
        let ticket = model.begin_save().unwrap();
        assert_eq!(ticket.request().text, engine_text);
        set_close_fence(&mut closing, true, |disabled| engine_disabled = disabled);
        assert!(closing && engine_disabled);
        assert!(!admit_input_change(&mut model, "late Undo", closing).unwrap());
        assert_eq!(model.text(), engine_text);
        assert_eq!(ticket.request().expected_draft_revision, "token");
        model
            .complete_save(
                &ticket,
                musebench_core::protocol::DraftReceipt {
                    project_id: "p".into(),
                    task_id: Some("task".into()),
                    durable: true,
                    draft_revision: "shortened-durable".into(),
                },
            )
            .unwrap();
        assert!(draft_close_ready(&model, false, false, &engine_text));
    }
    #[test]
    fn older_durable_receipt_cannot_close_over_the_actual_oversized_editing_buffer() {
        let draft = DraftSummary {
            project_id: "p".into(),
            task_id: Some("task".into()),
            text: "durable".into(),
            mode: "code".into(),
            draft_revision: "token".into(),
            has_attachments: false,
        };
        let mut model = ComposerModel::new("g", draft);
        model.edit("accepted before overflow").unwrap();
        let ticket = model.begin_save().unwrap();
        let buffer = "x".repeat(16001);
        assert!(model.edit(&buffer).is_err());
        model
            .complete_save(
                &ticket,
                musebench_core::protocol::DraftReceipt {
                    project_id: "p".into(),
                    task_id: Some("task".into()),
                    durable: true,
                    draft_revision: "two".into(),
                },
            )
            .unwrap();
        assert!(!draft_close_ready(&model, false, false, &buffer));
        assert!(draft_close_ready(&model, false, false, model.text()));
    }
    #[test]
    fn queued_input_change_cannot_mutate_frozen_text_or_save_ticket_after_close() {
        let draft = DraftSummary {
            project_id: "p".into(),
            task_id: Some("task".into()),
            text: "A".into(),
            mode: "code".into(),
            draft_revision: "one".into(),
            has_attachments: false,
        };
        let mut model = ComposerModel::new("g", draft);
        assert!(admit_input_change(&mut model, "B", false).unwrap());
        let ticket = model.begin_save().unwrap();
        let revision = model.edit_revision();
        assert!(!admit_input_change(&mut model, "late queued key or Undo state", true).unwrap());
        assert_eq!(model.text(), "B");
        assert_eq!(model.edit_revision(), revision);
        assert_eq!(ticket.request().text, "B");
    }
    #[test]
    fn close_waits_for_coalesced_latest_text_and_its_durable_receipt() {
        use musebench_core::protocol::DraftReceipt;
        let draft = DraftSummary {
            project_id: "p".into(),
            task_id: Some("task".into()),
            text: "A".into(),
            mode: "code".into(),
            draft_revision: "one".into(),
            has_attachments: false,
        };
        let mut model = ComposerModel::new("generation", draft);
        model.edit("B").unwrap();
        let earlier = model.begin_save().unwrap();
        model.edit("C: latest text").unwrap();
        assert!(!draft_close_ready(&model, false, false, model.text()));
        model
            .complete_save(
                &earlier,
                DraftReceipt {
                    project_id: "p".into(),
                    task_id: Some("task".into()),
                    durable: true,
                    draft_revision: "two".into(),
                },
            )
            .unwrap();
        assert!(!draft_close_ready(&model, false, false, model.text()));
        let latest = model.begin_save().unwrap();
        assert_eq!(latest.request().text, "C: latest text");
        model
            .complete_save(
                &latest,
                DraftReceipt {
                    project_id: "p".into(),
                    task_id: Some("task".into()),
                    durable: true,
                    draft_revision: "three".into(),
                },
            )
            .unwrap();
        assert!(draft_close_ready(&model, false, false, model.text()));
        assert!(!draft_close_ready(&model, true, false, model.text()));
        assert!(!draft_close_ready(&model, false, true, model.text()));
    }
    #[test]
    fn obsolete_failed_save_does_not_apply_after_generation_recovery() {
        let draft = DraftSummary {
            project_id: "p".into(),
            task_id: Some("task".into()),
            text: "A".into(),
            mode: "code".into(),
            draft_revision: "old".into(),
            has_attachments: false,
        };
        for error in [
            HostError::UnknownOutcome,
            HostError::Conflict,
            HostError::Rejected,
        ] {
            let mut model = ComposerModel::new("old-generation", draft.clone());
            model.edit("B").unwrap();
            let ticket = model.begin_save().unwrap();
            let mut recovered = draft.clone();
            recovered.draft_revision = "fresh".into();
            model.recover("new-generation", recovered).unwrap();
            let text = model.text().to_owned();
            let state = model.save_state().clone();
            assert!(!failed_save_applies(&mut model, &ticket, &error));
            assert_eq!(model.text(), text);
            assert_eq!(model.save_state(), &state);
            let current = model.begin_save().unwrap();
            assert_eq!(current.request().expected_draft_revision, "fresh");
            assert_eq!(current.request().text, text);
        }
    }
    #[test]
    fn sibling_spacer_cannot_certify_meaningful_composer_geometry() {
        assert!(!meaningful_composer_bounds([393., 714., 694., 1.]));
        assert!(meaningful_composer_bounds([393., 620., 694., 90.]));
        assert!(!meaningful_composer_bounds([0., 0., 0., 90.]));
        assert!(!meaningful_composer_bounds([f32::NAN, 0., 100., 90.]));
    }
}
