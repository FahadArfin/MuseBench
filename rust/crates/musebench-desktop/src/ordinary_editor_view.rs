use super::*;
use crate::editor_runtime::{
    EditorCloseState, EditorInitialization, EditorInitializationCleanup, EditorInitializationPoll,
    OwnedEditorRuntime, TrustedEditorSpec,
};
use crate::ordinary_code_actor::EditorResourcesTicket;
use std::thread::JoinHandle;

type Owner = (String, Revision, u64, &'static str);
#[derive(Default)]
pub(super) struct OrdinaryEditorUi {
    owner: Option<Owner>,
    editable: bool,
    pub completed_edit: bool,
    resources: Option<EditorResourcesTicket>,
    preparing: Option<JoinHandle<Result<TrustedEditorSpec, String>>>,
    initializing: Option<EditorInitialization>,
    runtime: Option<OwnedEditorRuntime>,
    closing: bool,
    pub parent_close: bool,
    pub message: String,
    shown: bool,
    placed: Option<[f32; 4]>,
}
impl OrdinaryEditorUi {
    pub fn heading(&self) -> &'static str {
        match (self.owner.as_ref().map(|owner| owner.3), self.editable) {
            (Some("slides"), true) => "Edit saved slide deck",
            (Some("design"), true) => "Edit saved design",
            (Some("image"), true) => "Edit saved image project",
            (Some("motion"), true) => "Edit saved motion project",
            (Some("video"), true) => "Edit saved video timeline",
            (Some("document"), true) => "Edit saved document",
            _ => "Saved document, read only",
        }
    }
    pub fn active(&self) -> bool {
        self.owner.is_some()
            || self.resources.is_some()
            || self.preparing.is_some()
            || self.initializing.is_some()
            || self.runtime.is_some()
    }
    pub fn open(
        &mut self,
        actor: &OrdinaryCodeActor,
        owner: Owner,
        editable: bool,
    ) -> Result<(), musebench_bridge::HostError> {
        if self.active() {
            return Err(musebench_bridge::HostError::Rejected);
        }
        self.resources = Some(actor.editor_resources()?);
        self.owner = Some(owner);
        self.editable = editable;
        self.closing = false;
        self.parent_close = false;
        self.message = "Opening saved Work item…".into();
        Ok(())
    }
    pub fn request_close(&mut self, parent: bool, cx: &mut Context<OrdinaryCodeView>) {
        self.parent_close |= parent;
        self.closing = true;
        self.message = "Closing saved Work item…".into();
        if let Some(init) = self.initializing.as_mut() {
            init.cancel();
        }
        if let Some(runtime) = self.runtime.as_mut() {
            if runtime.entity().is_some() && runtime.set_visible(false, cx).is_err() {
                self.message = "Editor visibility is unconfirmed; keep this window open.".into();
                self.shown = true;
            } else {
                self.shown = false;
            }
        } else {
            self.shown = false;
        }
        self.placed = None;
    }
    pub fn poll(
        &mut self,
        actor: &OrdinaryCodeActor,
        window: &mut Window,
        cx: &mut Context<OrdinaryCodeView>,
    ) -> bool {
        let mut changed = false;
        if let Some(ticket) = self.resources.take() {
            if let Some(result) = ticket.poll() {
                changed = true;
                if !self.closing {
                    match result {
                        Ok(resources) => {
                            let item = self.owner.as_ref().map(|v| v.0.clone()).unwrap_or_default();
                            let mut nonce = [0u8; 16];
                            if getrandom::fill(&mut nonce).is_err() {
                                self.message = "Saved Work item identity is unavailable.".into();
                                self.closing = true;
                                return true;
                            }
                            let view = format!(
                                "ordinary-editor-{}",
                                nonce
                                    .iter()
                                    .map(|byte| format!("{byte:02x}"))
                                    .collect::<String>()
                            );
                            let editable = self.editable;
                            let kind = self.owner.as_ref().map(|v| v.3).unwrap_or("document");
                            match std::thread::Builder::new()
                                .name("ordinary-editor-prepare".into())
                                .spawn(move || {
                                    TrustedEditorSpec::prepare_ordinary(
                                        resources, view, item, editable, kind,
                                    )
                                }) {
                                Ok(task) => self.preparing = Some(task),
                                Err(_) => {
                                    self.message = "Saved Work item could not be opened.".into();
                                    self.closing = true;
                                }
                            }
                        }
                        Err(_) => {
                            self.message = "Saved Work item resources are unavailable.".into();
                            self.closing = true;
                        }
                    }
                }
            } else {
                self.resources = Some(ticket);
            }
        }
        if self
            .preparing
            .as_ref()
            .is_some_and(|task| task.is_finished())
        {
            let result = self.preparing.take().expect("finished").join();
            changed = true;
            if !self.closing {
                match result {
                    Ok(Ok(spec)) => {
                        let Some((item, revision, document_revision, kind)) = self.owner.clone() else {
                            self.closing = true;
                            return true;
                        };
                        match actor
                            .editor_channel(item, revision, document_revision, self.editable, kind)
                            .map_err(|_| ())
                            .and_then(|service| {
                                EditorInitialization::begin(spec, service, window).map_err(|_| ())
                            }) {
                            Ok(init) => self.initializing = Some(init),
                            Err(_) => {
                                self.message = "Saved Work item could not start.".into();
                                self.closing = true;
                            }
                        }
                    }
                    _ => {
                        self.message = "Saved Work item preparation failed.".into();
                        self.closing = true;
                    }
                }
            }
        }
        if let Some(init) = self.initializing.as_mut() {
            match init.poll(self.closing, window, cx) {
                EditorInitializationPoll::Ready(runtime) => {
                    self.runtime = Some(*runtime);
                    self.initializing = None;
                    changed = true;
                }
                EditorInitializationPoll::Failed | EditorInitializationPoll::TimedOut => {
                    self.message =
                        "Saved Work item initialization failed; waiting for cleanup.".into();
                    self.closing = true;
                    changed = true;
                }
                EditorInitializationPoll::Cancelled => {
                    changed = true;
                }
                _ => {}
            }
        }
        if self.closing {
            if let Some(init) = self.initializing.as_ref() {
                match init.cleanup_state() {
                    EditorInitializationCleanup::Settled => {
                        self.initializing = None;
                        changed = true;
                    }
                    EditorInitializationCleanup::Unknown => {
                        self.message =
                            "Editor cleanup is unconfirmed; keep this window open.".into();
                    }
                    EditorInitializationCleanup::Pending => {}
                }
            }
        }
        if let Some(runtime) = self.runtime.as_mut() {
            let before = runtime.snapshot();
            runtime.poll(cx);
            let snapshot = runtime.snapshot();
            changed |= snapshot != before;
            if !self.closing
                && snapshot["bound"] == true
                && self.message == "Opening saved Work item…"
            {
                self.message = if self.editable {
                    "Editing saved Work item."
                } else {
                    "Saved Work item is read only."
                }
                .into();
                changed = true;
            }
            if self.closing
                && matches!(runtime.close_state(), EditorCloseState::Open)
                && snapshot["bound"] == true
            {
                if runtime.request_close(cx).is_err() {
                    self.message =
                        "The editor could not close safely; keep this window open.".into();
                }
                changed = true;
            }
            match runtime.close_state() {
                EditorCloseState::Confirmed => {
                    self.completed_edit = self.editable;
                    self.runtime = None;
                    changed = true;
                }
                EditorCloseState::Blocked(_) => {
                    self.message = "Editor cleanup is unconfirmed; keep this window open.".into();
                }
                _ => {}
            }
        }
        if self.closing
            && self.resources.is_none()
            && self.preparing.is_none()
            && self.initializing.is_none()
            && self.runtime.is_none()
        {
            self.owner = None;
            self.closing = false;
            self.shown = false;
            self.placed = None;
            changed = true;
        }
        changed
    }
    fn place(
        &mut self,
        bounds: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        viewport: [f32; 2],
        cx: &mut Context<OrdinaryCodeView>,
    ) {
        let Some(runtime) = self.runtime.as_mut() else {
            return;
        };
        let rect = [
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ];
        let fits = rect.iter().all(|v| v.is_finite())
            && rect[2] > 0.
            && rect[3] > 0.
            && bounds.intersect(&clip) == bounds
            && viewport.iter().all(|v| v.is_finite() && *v > 0.)
            && rect[0] >= 0.
            && rect[1] >= 0.
            && rect[0] + rect[2] <= viewport[0]
            && rect[1] + rect[3] <= viewport[1];
        let eligible = !self.closing
            && runtime.snapshot()["bound"] == true
            && matches!(runtime.close_state(), EditorCloseState::Open);
        if !fits || !eligible {
            if self.shown {
                if runtime.set_visible(false, cx).is_err() {
                    self.message = "Editor visibility is unconfirmed.".into();
                } else {
                    self.shown = false;
                }
            }
            self.placed = None;
            return;
        }
        let Some(entity) = runtime.entity() else {
            return;
        };
        if self.placed != Some(rect) || !self.shown {
            let placed = entity
                .read(cx)
                .set_bounds(wry::Rect {
                    position: wry::dpi::LogicalPosition::new(
                        f64::from(rect[0]),
                        f64::from(rect[1]),
                    )
                    .into(),
                    size: wry::dpi::LogicalSize::new(f64::from(rect[2]), f64::from(rect[3])).into(),
                })
                .is_ok()
                && runtime.set_visible(true, cx).is_ok();
            if placed {
                self.placed = Some(rect);
                self.shown = true;
            } else {
                let hidden = runtime.set_visible(false, cx).is_ok();
                self.message = if hidden {
                    "Editor placement is unconfirmed."
                } else {
                    "Editor visibility is unconfirmed."
                }.into();
                // A failed hide may leave the native surface visible. Keep
                // retrying the hide when placement becomes ineligible.
                self.shown = !hidden;
                self.placed = None;
            }
        }
    }
    pub fn entity(&self) -> Option<Entity<gpui_webview::WebView>> {
        self.runtime.as_ref()?.entity()
    }
}
pub(super) struct Placement {
    pub inner: AnyElement,
    pub owner: WeakEntity<OrdinaryCodeView>,
}
impl IntoElement for Placement {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl Element for Placement {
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
        let clip = window.content_mask().bounds;
        let size = window.viewport_size();
        let viewport = [f32::from(size.width), f32::from(size.height)];
        let _ = self
            .owner
            .update(cx, |this, cx| this.editor.place(bounds, clip, viewport, cx));
    }
}
