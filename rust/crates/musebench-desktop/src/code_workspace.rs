//! Retained native Code tabs over one existing host and each leaf's own facade.
#![allow(unexpected_cfgs)] // The direct rustc lifecycle harness excludes GPUI.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CodeTab {
    Projects,
    Chat,
    Review,
    Runtime,
    Queue,
    Activity,
    Inbox,
}
impl CodeTab {
    pub(crate) const ALL: [Self; 7] = [
        Self::Projects,
        Self::Chat,
        Self::Review,
        Self::Runtime,
        Self::Queue,
        Self::Activity,
        Self::Inbox,
    ];
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Projects => "projects",
            Self::Chat => "chat",
            Self::Review => "review",
            Self::Runtime => "runtime",
            Self::Queue => "queue",
            Self::Activity => "activity",
            Self::Inbox => "inbox",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Projects => "Projects",
            Self::Chat => "Chat",
            Self::Review => "Review",
            Self::Runtime => "Runtime",
            Self::Queue => "Queue",
            Self::Activity => "Activity",
            Self::Inbox => "Inbox",
        }
    }
    pub(crate) fn owner(self) -> &'static str {
        match self {
            Self::Projects => "code-projects",
            Self::Chat => "code-chat-context",
            Self::Review => "code-review",
            Self::Runtime => "code-runtime",
            Self::Queue => "code-queue",
            Self::Activity => "code-session-activity",
            Self::Inbox => "code-activity",
        }
    }
}

/// Terminal metadata only; never contains the leaf's buffers or source content.
#[derive(Clone, Debug)]
pub(crate) struct LeafDrain {
    pub(crate) owner_id: String,
    pub(crate) persisted: bool,
    pub(crate) dirty: bool,
    pub(crate) busy: bool,
    pub(crate) confirmed: bool,
    pub(crate) unknown: bool,
}
pub(crate) struct Closing {
    request_id: String,
    receipts: BTreeMap<CodeTab, LeafDrain>,
    invalid_owner: bool,
    resumed: BTreeSet<CodeTab>,
}
/// The production retention/close model is also exercised by the pure harness.
pub(crate) struct WorkspaceLifecycle<T> {
    generation: String,
    pub(crate) selected: CodeTab,
    pub(crate) retained: BTreeMap<CodeTab, T>,
    pub(crate) closing: Option<Closing>,
    seen_requests: BTreeSet<String>,
}
impl<T> WorkspaceLifecycle<T> {
    pub(crate) fn new(generation: &str) -> Self {
        Self {
            generation: generation.into(),
            selected: CodeTab::Projects,
            retained: BTreeMap::new(),
            closing: None,
            seen_requests: BTreeSet::new(),
        }
    }
    pub(crate) fn select_with(
        &mut self,
        tab: CodeTab,
        create: impl FnOnce() -> Result<T, &'static str>,
    ) -> Result<(), &'static str> {
        if self.closing.is_some() {
            return Err("Code workspace is closing; tab changes are fenced.");
        }
        if let std::collections::btree_map::Entry::Vacant(entry) = self.retained.entry(tab) {
            entry.insert(create()?);
        }
        self.selected = tab;
        Ok(())
    }
    pub(crate) fn begin(&mut self, generation: &str, request_id: &str) -> bool {
        if generation != self.generation
            || self.closing.is_some()
            || self.retained.is_empty()
            || request_id.is_empty()
            || request_id.len() > 200
            || self.seen_requests.len() >= 256
            || self.seen_requests.contains(request_id)
        {
            return false;
        }
        self.seen_requests.insert(request_id.into());
        self.closing = Some(Closing {
            request_id: request_id.into(),
            receipts: BTreeMap::new(),
            invalid_owner: false,
            resumed: BTreeSet::new(),
        });
        true
    }
    pub(crate) fn record(
        &mut self,
        generation: &str,
        request_id: &str,
        expected: CodeTab,
        receipt: LeafDrain,
    ) -> bool {
        let Some(closing) = &mut self.closing else {
            return false;
        };
        if generation != self.generation
            || request_id != closing.request_id
            || !self.retained.contains_key(&expected)
            || closing.receipts.contains_key(&expected)
        {
            return false;
        }
        if receipt.owner_id != expected.owner() {
            closing.invalid_owner = true;
            return false;
        }
        // A callback is not a settled receipt while its own work is busy.
        if receipt.busy {
            return false;
        }
        closing.receipts.insert(expected, receipt);
        true
    }
    pub(crate) fn aggregate(&self) -> Option<LeafDrain> {
        let closing = self.closing.as_ref()?;
        if closing.receipts.len() != self.retained.len() {
            return None;
        }
        let unknown = closing.invalid_owner || closing.receipts.values().any(|r| r.unknown);
        Some(LeafDrain {
            owner_id: "code-workspace".into(),
            persisted: !unknown && closing.receipts.values().all(|r| r.persisted),
            dirty: closing.receipts.values().any(|r| r.dirty),
            busy: false,
            confirmed: !unknown && closing.receipts.values().all(|r| r.confirmed),
            unknown,
        })
    }
    pub(crate) fn can_resume(&self, request_id: &str) -> bool {
        self.closing.as_ref().is_some_and(|closing| {
            closing.request_id == request_id
                && self
                    .aggregate()
                    .is_some_and(|r| r.confirmed && !r.busy && !r.unknown)
        })
    }
    pub(crate) fn resume_with(
        &mut self,
        request_id: &str,
        mut resume: impl FnMut(CodeTab, &T) -> bool,
    ) -> bool {
        if !self.can_resume(request_id) {
            return false;
        }
        let closing = self.closing.as_mut().expect("validated close request");
        for (&tab, owner) in &self.retained {
            if !closing.resumed.contains(&tab) {
                if !resume(tab, owner) {
                    return false;
                }
                // A later callback may fail. Keep the global fence and never
                // replay a callback that already safely resumed its own owner.
                closing.resumed.insert(tab);
            }
        }
        self.closing = None;
        true
    }
}

#[cfg(not(workspace_lifecycle_only))]
mod native {
    use super::*;
    use crate::{
        code_activity, code_context, code_review,
        continuation_shell::{LifecycleBindings, NativeSurface, SurfaceClose, SurfaceHooks},
        host_service::HostHandle,
        projects, prompt_queue, runtime_controls, session_activity,
    };
    use gpui_kit::{
        component::{button::Button, Disableable, Selectable},
        *,
    };
    use musebench_platform::background::OwnerReceipt;
    use serde_json::json;
    use std::rc::Rc;

    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct WorkspaceObservation<'a> {
        selected_tab: &'static str,
        created_tabs: Vec<&'static str>,
        pending: Vec<TabPending>,
        pending_owners: usize,
        close: Option<CloseObservation<'a>>,
    }
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct TabPending {
        tab: &'static str,
        requests: Option<u64>,
    }
    #[derive(serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    struct CloseObservation<'a> {
        request_id: &'a str,
        settled: bool,
        persisted: bool,
        dirty: bool,
        confirmed: bool,
        unknown: bool,
        resumed_owners: usize,
    }

    pub struct CodeWorkspace {
        host: HostHandle,
        generation: String,
        lifecycle: LifecycleBindings,
        profile: Option<std::sync::Arc<musebench_platform::profile::PilotProfile>>,
        model: WorkspaceLifecycle<NativeSurface>,
        focus: BTreeMap<CodeTab, FocusHandle>,
        visible: bool,
        status: String,
        project_folder_subscription: Option<Subscription>,
    }

    /// Only Projects is created initially. Every later tab retains its entity,
    /// facade, invalidation cursor, receipts and buffers until this owner drops.
    pub fn native_surface_with_hooks(
        host: &HostHandle,
        generation: &str,
        lifecycle: &LifecycleBindings,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<NativeSurface, &'static str> {
        native_surface_with_profile(host, generation, lifecycle, None, window, cx)
    }

    pub fn native_surface_with_profile(
        host: &HostHandle,
        generation: &str,
        lifecycle: &LifecycleBindings,
        profile: Option<std::sync::Arc<musebench_platform::profile::PilotProfile>>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<NativeSurface, &'static str> {
        let initial = projects::native_surface_with_hooks(host, generation, lifecycle, window, cx)?;
        let mut model = WorkspaceLifecycle::new(generation);
        model.select_with(CodeTab::Projects, || Ok(initial))?;
        let view = cx.new(|cx| CodeWorkspace {
            host: host.clone(),
            generation: generation.into(),
            lifecycle: lifecycle.clone(),
            profile,
            model,
            focus: CodeTab::ALL
                .into_iter()
                .map(|tab| (tab, cx.focus_handle()))
                .collect(),
            visible: true,
            status: String::new(),
            project_folder_subscription: None,
        });
        // Weak callbacks avoid a cycle through the shared hook registry.
        let close = view.downgrade();
        let fixture = view.downgrade();
        crate::continuation_workloads::surfaces::register(
            "code-workspace",
            Rc::new(move |action, window, cx| {
                use crate::continuation_workloads::surfaces::{Action, Observation};
                if action != Action::Startup {
                    return Err("unsupported fixed Code workspace action".into());
                }
                fixture
                    .update(cx, |this, cx| {
                        if this.model.selected != CodeTab::Chat {
                            this.select(CodeTab::Chat, window, cx);
                        }
                        Observation::Complete
                    })
                    .map_err(|_| "native Code workspace closed".into())
            }),
        );
        let visibility = view.downgrade();
        let resume = view.downgrade();
        let snapshot = view.downgrade();
        lifecycle.borrow_mut().insert(
            "code-workspace".into(),
            SurfaceHooks {
                visibility: Some(Rc::new(move |visible, window, cx| {
                    visibility
                        .update(cx, |this, cx| this.set_visible(visible, window, cx))
                        .map_err(|_| "Code workspace owner is unavailable.")?
                })),
                resume_close: Some(Rc::new(move |request, window, cx| {
                    resume
                        .update(cx, |this, cx| this.resume_close(request, window, cx))
                        .unwrap_or(false)
                })),
                snapshot: Some(Rc::new(move |cx| {
                    snapshot
                        .upgrade()
                        .map(|view| view.read(cx).snapshot(cx))
                        .unwrap_or(json!({"available":false}))
                })),
            },
        );
        Ok(NativeSurface {
            view: view.into(),
            owner_id: "code-workspace".into(),
            close: Rc::new(move |request, window, cx| {
                close
                    .update(cx, |this, cx| this.close(request, window, cx))
                    .ok()
                    .flatten()
            }),
        })
    }

    impl CodeWorkspace {
        #[cfg(test)]
        pub(crate) fn measurement_select_chat_fixture(
            &mut self,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            self.select(CodeTab::Chat, window, cx);
        }
        #[cfg(test)]
        pub(crate) fn measurement_select_projects_fixture(
            &mut self,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            self.select(CodeTab::Projects, window, cx);
        }
        // Guarded startup selects the real retained tab; this supplies no focus
        // or input witness and never replaces an existing Chat owner.
        pub(crate) fn measurement_show_chat(
            &mut self,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> bool {
            if !self.visible || self.model.closing.is_some() {
                return false;
            }
            if self.model.selected != CodeTab::Chat {
                self.select(CodeTab::Chat, window, cx);
            }
            self.measurement_chat().is_ok()
        }
        pub(crate) fn measurement_chat(
            &self,
        ) -> Result<Entity<code_context::CodeContextView>, &'static str> {
            if !self.visible {
                return Err("Chat unavailable");
            }
            self.measurement_retained_chat()
        }
        // Identity/data revalidation only. This does not claim hidden Code is visible or focused.
        pub(crate) fn measurement_retained_chat(
            &self,
        ) -> Result<Entity<code_context::CodeContextView>, &'static str> {
            if self.model.selected != CodeTab::Chat
                || self.model.closing.is_some()
                || !self.status.is_empty()
            {
                return Err("Chat unavailable");
            }
            let surface = self
                .model
                .retained
                .get(&CodeTab::Chat)
                .ok_or("Chat unavailable")?;
            if surface.owner_id != CodeTab::Chat.owner() {
                return Err("wrong Chat owner");
            }
            surface
                .view
                .clone()
                .downcast::<code_context::CodeContextView>()
                .map_err(|_| "wrong Chat entity")
        }
        #[cfg(test)]
        pub(crate) fn measurement_chat_fixture(
            &self,
        ) -> Result<Entity<code_context::CodeContextView>, &'static str> {
            self.measurement_chat()
        }
        pub(crate) fn background_tray(
            &mut self,
            command: &musebench_platform::background::TrayCommand,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> Option<bool> {
            if self.model.closing.is_some() {
                return Some(false);
            }
            if self.model.selected != CodeTab::Chat {
                self.select(CodeTab::Chat, window, cx);
                if self.model.selected != CodeTab::Chat {
                    return Some(false);
                }
            }
            // Selection has completed. A missing or mismatched retained
            // surface cannot become ready by retrying this same action.
            let Some(surface) = self.model.retained.get(&CodeTab::Chat) else {
                return Some(false);
            };
            let Ok(view) = surface
                .view
                .clone()
                .downcast::<code_context::CodeContextView>()
            else {
                return Some(false);
            };
            view.update(cx, |view, cx| view.background_tray(command, window, cx))
        }
        fn leaf_visible(
            &self,
            tab: CodeTab,
            visible: bool,
            window: &mut Window,
            cx: &mut App,
        ) -> Result<(), &'static str> {
            let hook = self
                .lifecycle
                .borrow()
                .get(tab.owner())
                .and_then(|h| h.visibility.clone());
            if let Some(hook) = hook {
                hook(visible, window, cx)?;
            }
            Ok(())
        }
        fn set_visible(
            &mut self,
            visible: bool,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> Result<(), &'static str> {
            // A return-to-edit callback reopens the exact retained leaf first.
            self.leaf_visible(
                self.model.selected,
                visible && self.model.closing.is_none(),
                window,
                cx,
            )?;
            self.visible = visible;
            cx.notify();
            Ok(())
        }
        fn select(&mut self, tab: CodeTab, window: &mut Window, cx: &mut Context<Self>) {
            if self.model.closing.is_some() || tab == self.model.selected {
                return;
            }
            let previous = self.model.selected;
            if let Err(error) = self.leaf_visible(previous, false, window, cx) {
                self.status = error.into();
                cx.notify();
                return;
            }
            let host = &self.host;
            let generation = &self.generation;
            let lifecycle = &self.lifecycle;
            let profile = self.profile.clone();
            let result = self.model.select_with(tab, || match tab {
                CodeTab::Projects => {
                    projects::native_surface_with_hooks(host, generation, lifecycle, window, cx)
                }
                CodeTab::Chat => {
                    code_context::native_surface_with_hooks(host, generation, lifecycle, window, cx)
                }
                CodeTab::Review => code_review::native_surface_with_profile(
                    host, generation, lifecycle, profile, window, cx,
                ),
                CodeTab::Runtime => runtime_controls::native_surface_with_hooks(
                    host, generation, lifecycle, window, cx,
                ),
                CodeTab::Queue => {
                    prompt_queue::native_surface_with_hooks(host, generation, lifecycle, window, cx)
                }
                CodeTab::Activity => session_activity::native_surface_with_hooks(
                    host, generation, lifecycle, window, cx,
                ),
                CodeTab::Inbox => code_activity::native_surface_with_hooks(
                    host, generation, lifecycle, window, cx,
                ),
            });
            match result {
                Ok(()) => {
                    self.status.clear();
                    if tab == CodeTab::Chat && self.project_folder_subscription.is_none() {
                        if let Some(chat) =
                            self.model.retained.get(&CodeTab::Chat).and_then(|surface| {
                                surface
                                    .view
                                    .clone()
                                    .downcast::<crate::code_context::CodeContextView>()
                                    .ok()
                            })
                        {
                            self.project_folder_subscription = Some(cx.subscribe_in(
                                &chat,
                                window,
                                |this,
                                 _,
                                 intent: &crate::code_context::OpenFixtureProjectFolder,
                                 window,
                                 cx| {
                                    if !this.visible
                                        || this.model.closing.is_some()
                                        || this.model.selected != CodeTab::Chat
                                    {
                                        return;
                                    }
                                    this.select(CodeTab::Projects, window, cx);
                                    if this.model.selected == CodeTab::Projects {
                                        if let Some(projects) =
                                            this.model.retained.get(&CodeTab::Projects).and_then(
                                                |surface| {
                                                    surface
                                                        .view
                                                        .clone()
                                                        .downcast::<crate::projects::ProjectsView>()
                                                        .ok()
                                                },
                                            )
                                        {
                                            projects.update(cx, |view, cx| {
                                                view.request_project_folder(
                                                    intent.generation.clone(),
                                                    intent.selection.clone(),
                                                    intent.target.clone(),
                                                    window,
                                                    cx,
                                                )
                                            });
                                        }
                                    }
                                },
                            ));
                        }
                    }
                    if let Err(error) = self.leaf_visible(tab, self.visible, window, cx) {
                        self.status = error.into();
                    }
                }
                Err(error) => {
                    self.status = error.into();
                    if self
                        .leaf_visible(previous, self.visible, window, cx)
                        .is_err()
                    {
                        self.status =
                            "Previous Code tab could not restore visibility safely.".into();
                    }
                }
            }
            cx.notify();
        }
        fn close(
            &mut self,
            request: SurfaceClose,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> Option<OwnerReceipt> {
            let (request_id, begin) = match request {
                SurfaceClose::Begin { request_id } => {
                    let begin = self.model.begin(&self.generation, &request_id);
                    (request_id, begin)
                }
                SurfaceClose::Poll { request_id } => (request_id, false),
            };
            if self
                .model
                .closing
                .as_ref()
                .is_none_or(|c| c.request_id != request_id)
            {
                return None;
            }
            if begin {
                // Fence composite admission before invoking any actual leaf.
                if let Err(error) = self.leaf_visible(self.model.selected, false, window, cx) {
                    self.status = error.into();
                }
            }
            let callbacks: Vec<_> = self
                .model
                .retained
                .iter()
                .filter(|(tab, _)| {
                    begin
                        || self
                            .model
                            .closing
                            .as_ref()
                            .is_some_and(|c| !c.receipts.contains_key(*tab))
                })
                .map(|(&tab, surface)| (tab, surface.close.clone()))
                .collect();
            for (tab, close) in callbacks {
                let request = if begin {
                    SurfaceClose::Begin {
                        request_id: request_id.clone(),
                    }
                } else {
                    SurfaceClose::Poll {
                        request_id: request_id.clone(),
                    }
                };
                if let Some(receipt) = close(request, window, cx) {
                    self.model.record(
                        &self.generation,
                        &request_id,
                        tab,
                        LeafDrain {
                            owner_id: receipt.owner_id,
                            persisted: receipt.persisted,
                            dirty: receipt.dirty,
                            busy: receipt.busy,
                            confirmed: receipt.confirmed,
                            unknown: receipt.unknown,
                        },
                    );
                }
            }
            cx.notify();
            self.model.aggregate().map(|receipt| OwnerReceipt {
                owner_id: receipt.owner_id,
                persisted: receipt.persisted,
                dirty: receipt.dirty,
                busy: receipt.busy,
                confirmed: receipt.confirmed,
                unknown: receipt.unknown,
            })
        }
        fn resume_close(
            &mut self,
            request: &str,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> bool {
            // Validate every callback before changing a single local leaf fence.
            let callbacks: Option<BTreeMap<_, _>> = self
                .model
                .retained
                .keys()
                .map(|&tab| {
                    self.lifecycle
                        .borrow()
                        .get(tab.owner())
                        .and_then(|h| h.resume_close.clone())
                        .map(|hook| (tab, hook))
                })
                .collect();
            let Some(callbacks) = callbacks else {
                self.status =
                    "Code editing remains fenced: a retained tab has no safe resume callback."
                        .into();
                cx.notify();
                return false;
            };
            if !self
                .model
                .resume_with(request, |tab, _| callbacks[&tab](request, window, cx))
            {
                self.status = "Code editing remains fenced: the exact close request is pending, unknown, or a retained tab could not resume.".into();
                cx.notify();
                return false;
            }
            self.status =
                "Code editing resumed; retained tab buffers and receipts are preserved.".into();
            if let Err(error) = self.leaf_visible(self.model.selected, self.visible, window, cx) {
                self.status = error.into();
            }
            cx.notify();
            true
        }
        fn snapshot(&self, cx: &App) -> serde_json::Value {
            let receipt = self.model.aggregate();
            let pending = self
                .model
                .retained
                .keys()
                .map(|&tab| {
                    let snapshot = self
                        .lifecycle
                        .borrow()
                        .get(tab.owner())
                        .and_then(|h| h.snapshot.clone());
                    // Project only the typed count. Never forward a leaf's prompt,
                    // source, status text, target metadata, or full JSON snapshot.
                    TabPending {
                        tab: tab.id(),
                        requests: snapshot.and_then(|snapshot| {
                            snapshot(cx)
                                .get("pending")
                                .and_then(serde_json::Value::as_u64)
                        }),
                    }
                })
                .collect();
            serde_json::to_value(WorkspaceObservation {
                selected_tab: self.model.selected.id(),
                created_tabs: self.model.retained.keys().map(|tab| tab.id()).collect(),
                pending,
                pending_owners: self
                    .model
                    .closing
                    .as_ref()
                    .map_or(0, |c| self.model.retained.len() - c.receipts.len()),
                close: self.model.closing.as_ref().map(|c| CloseObservation {
                    request_id: &c.request_id,
                    settled: receipt.is_some(),
                    persisted: receipt.as_ref().is_some_and(|r| r.persisted),
                    dirty: receipt.as_ref().is_some_and(|r| r.dirty),
                    confirmed: receipt.as_ref().is_some_and(|r| r.confirmed),
                    unknown: c.invalid_owner || receipt.as_ref().is_some_and(|r| r.unknown),
                    resumed_owners: c.resumed.len(),
                }),
            })
            .expect("typed Code metadata serializes without fallible values")
        }
    }
    impl Render for CodeWorkspace {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let mut navigation = div()
                .id("code.workspace.tabs")
                .role(Role::Group)
                .aria_label("Code workspace tabs")
                .flex()
                .flex_wrap()
                .gap_2()
                .p_2();
            for tab in CodeTab::ALL {
                let id = SharedString::from(format!("code.workspace.tab.{}", tab.id()));
                navigation = navigation.child(
                    Button::new(id.clone())
                        .accessibility_id(id)
                        .label(tab.label())
                        .track_focus(&self.focus[&tab])
                        .selected(tab == self.model.selected)
                        .disabled(self.model.closing.is_some())
                        .on_click(
                            cx.listener(move |this, _, window, cx| this.select(tab, window, cx)),
                        ),
                );
            }
            let body = if let Some(closing) = &self.model.closing {
                let mut body = div()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child("Code workspace close state");
                for tab in self.model.retained.keys() {
                    let state = match closing.receipts.get(tab) {
                        None => "Waiting for this tab's admitted work to settle.",
                        Some(r) if r.unknown || !r.confirmed => {
                            "Blocked: outcome unconfirmed; tab retained."
                        }
                        Some(r) if r.dirty => {
                            "Blocked: unsaved forms retained; return to editing is available after all tabs settle."
                        }
                        Some(r) if !r.persisted => "Blocked: persistence was not confirmed.",
                        Some(_) => "Drain and persistence confirmed.",
                    };
                    body = body.child(format!("{}: {state}", tab.label()));
                }
                if closing.invalid_owner {
                    body = body.child("Blocked: a tab returned an unexpected owner receipt.");
                }
                body.into_any_element()
            } else {
                self.model.retained[&self.model.selected]
                    .view
                    .clone()
                    .into_any_element()
            };
            div()
                .id("code.workspace")
                .role(Role::Group)
                .aria_label("Code workspace")
                .size_full()
                .flex()
                .flex_col()
                .child(navigation)
                .child(div().flex_1().min_h_0().child(body))
                .child(div().px_3().child(self.status.clone()))
        }
    }
    impl Drop for CodeWorkspace {
        fn drop(&mut self) {
            // The shell owns the composite hook. This owner retires only its
            // nested hooks when the actual retained composite is dropped.
            for tab in self.model.retained.keys() {
                self.lifecycle.borrow_mut().remove(tab.owner());
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::code_activity::CodeActivityView;
        use ::core::prelude::v1::test;
        use std::{
            path::Path,
            sync::Arc,
            time::{Duration, Instant},
        };

        #[gpui_kit::test]
        fn actual_workspace_lazily_retains_inbox_and_drains_its_exact_owner(
            cx: &mut gpui_kit::TestAppContext,
        ) {
            cx.update(gpui_kit::init);
            let fixture = std::env::temp_dir().join(format!(
                "muse-code-workspace-inbox-{}-{}",
                std::process::id(),
                crate::app_control::now_ms()
            ));
            std::fs::create_dir_all(fixture.join("profiles/run")).unwrap();
            std::fs::create_dir(fixture.join("project")).unwrap();
            std::fs::write(fixture.join(".musebench-rust-pilot-fixture.json"), r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
            let profile = Arc::new(
                musebench_platform::profile::PilotProfile::open(
                    &fixture,
                    &fixture.join("profiles/run"),
                )
                .unwrap(),
            );
            let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../..")
                .canonicalize()
                .unwrap();
            let (control, _) = crate::app_control::channel("workspace-inbox".into());
            let mut host = crate::host_service::HostOwner::launch(
                profile.clone(),
                crate::host_service::HostConfig {
                    directory: repo.clone(),
                    node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                    generation: "workspace-inbox".into(),
                },
                control,
            )
            .unwrap();
            let ready_by = Instant::now() + Duration::from_secs(30);
            while !host.handle.is_ready() {
                assert!(
                    Instant::now() < ready_by,
                    "fixture host did not become ready"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            let lifecycle = LifecycleBindings::default();
            let (root, cx) = cx.add_window_view(|window, cx| {
                let surface = native_surface_with_hooks(
                    &host.handle,
                    "workspace-inbox",
                    &lifecycle,
                    window,
                    cx,
                )
                .unwrap();
                gpui_kit::component::Root::new(surface.view, window, cx)
            });
            let workspace = root.read_with(cx, |root, _| {
                root.view().clone().downcast::<CodeWorkspace>().unwrap()
            });
            workspace.read_with(cx, |view, _| {
                assert_eq!(view.model.retained.len(), 1);
                assert_eq!(view.model.selected, CodeTab::Projects);
                assert!(!view.model.retained.contains_key(&CodeTab::Inbox));
            });
            cx.update(|window, cx| {
                workspace.update(cx, |view, cx| view.select(CodeTab::Inbox, window, cx))
            });
            let inbox = workspace.read_with(cx, |view, _| {
                assert_eq!(view.model.selected, CodeTab::Inbox);
                assert_eq!(view.model.retained.len(), 2);
                view.model.retained[&CodeTab::Inbox]
                    .view
                    .clone()
                    .downcast::<CodeActivityView>()
                    .unwrap()
            });
            assert_eq!(CodeTab::Inbox.id(), "inbox");
            assert_eq!(CodeTab::Inbox.owner(), "code-activity");
            assert!(lifecycle.borrow().contains_key("code-activity"));
            cx.update(|window, cx| {
                workspace.update(cx, |view, cx| {
                    view.select(CodeTab::Projects, window, cx);
                    view.select(CodeTab::Inbox, window, cx);
                })
            });
            workspace.read_with(cx, |view, _| {
                assert_eq!(view.model.retained.len(), 2);
                assert_eq!(
                    view.model.retained[&CodeTab::Inbox]
                        .view
                        .clone()
                        .downcast::<CodeActivityView>()
                        .unwrap(),
                    inbox
                );
            });
            let request = "workspace-inbox-close";
            cx.update(|window, cx| {
                workspace.update(cx, |view, cx| {
                    view.close(
                        SurfaceClose::Begin {
                            request_id: request.into(),
                        },
                        window,
                        cx,
                    );
                })
            });
            let settled_by = Instant::now() + Duration::from_secs(30);
            loop {
                cx.update(|window, cx| {
                    workspace.update(cx, |view, cx| {
                        view.close(
                            SurfaceClose::Poll {
                                request_id: request.into(),
                            },
                            window,
                            cx,
                        );
                    })
                });
                if workspace.read_with(cx, |view, _| view.model.aggregate().is_some()) {
                    break;
                }
                assert!(
                    Instant::now() < settled_by,
                    "workspace close did not settle"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            workspace.read_with(cx, |view, _| {
                let receipts = &view.model.closing.as_ref().unwrap().receipts;
                assert_eq!(receipts.len(), 2);
                assert_eq!(receipts[&CodeTab::Projects].owner_id, "code-projects");
                assert_eq!(receipts[&CodeTab::Inbox].owner_id, "code-activity");
                assert!(view.model.aggregate().unwrap().confirmed);
            });
            cx.update(|window, cx| {
                workspace.update(cx, |view, cx| {
                    assert!(!view.resume_close("foreign-close", window, cx));
                    assert!(view.resume_close(request, window, cx));
                })
            });
            workspace.read_with(cx, |view, _| {
                assert_eq!(view.model.selected, CodeTab::Inbox);
                assert_eq!(view.model.retained.len(), 2);
                assert!(view.model.closing.is_none());
            });
            assert!(host.shutdown().fully_confirmed());
            drop(inbox);
            drop(workspace);
            drop(root);
            drop(host);
            drop(profile);
            std::fs::remove_dir_all(fixture).unwrap();
        }
    }
}
#[cfg(not(workspace_lifecycle_only))]
#[allow(
    unused_imports,
    reason = "Public compatibility re-export; integration test roots instantiate only the workspace type"
)]
pub use native::{native_surface_with_hooks, native_surface_with_profile, CodeWorkspace};

#[cfg(test)]
#[path = "../tests/code_workspace/lifecycle.rs"]
mod tests;
