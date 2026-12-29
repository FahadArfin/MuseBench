//! Explicit saved-project preview. Page changes retire the old renderer and
//! its inspection evidence before reusing the same frozen snapshot.
use super::*;
use gpui_kit::component::button::ButtonVariants as _;
use crate::{
    ordinary_code_view::sites_preview::SitesPreviewUi,
    retained_site_preview::{PreviewSpec, project::Run},
};
use musebench_platform::ordinary_profile::SavedPreviewSnapshot;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[path = "ordinary_startup_project_vite.rs"]
mod development;
#[path = "ordinary_startup_project_viewport.rs"]
mod viewport;
static NEXT: AtomicU64 = AtomicU64::new(1);
const UNAVAILABLE: &str =
    "The preview closed or its navigation failed. Reload to check the saved files again.";

// Background inspection and preparation must still belong to the exact
// selected task when they complete, even before the next render retires it.
fn preview_request_current<T: PartialEq>(
    generation: u64, expected_generation: u64, owner: Option<&T>,
    target: Option<&T>, expected: &T, closing: bool, opening: bool,
) -> bool {
    generation == expected_generation && owner == Some(expected)
        && target == Some(expected) && !closing && !opening
}

#[::core::prelude::v1::test]
fn project_preview_completion_rejects_changed_owner_and_generation() {
    let owner = "project/task";
    assert!(preview_request_current(4, 4, Some(&owner), Some(&owner), &owner, false, false));
    assert!(!preview_request_current(5, 4, Some(&owner), Some(&owner), &owner, false, false));
    assert!(!preview_request_current(4, 4, Some(&owner), Some(&"other/task"), &owner, false, false));
    assert!(!preview_request_current(4, 4, None, Some(&owner), &owner, false, false));
    assert!(!preview_request_current(4, 4, Some(&owner), Some(&owner), &owner, true, false));
    assert!(!preview_request_current(4, 4, Some(&owner), Some(&owner), &owner, false, true));
}

fn retirement_notice(result: Result<bool, ()>) -> Option<&'static str> {
    match result {
        Ok(true) => None,
        Ok(false) => Some("Preview cleanup is still pending. Retry close."),
        Err(()) => Some("Preview cleanup could not be confirmed. Retry close and keep this window open."),
    }
}

#[::core::prelude::v1::test]
fn project_preview_retirement_keeps_pending_and_failed_cleanup_visible() {
    assert!(retirement_notice(Ok(true)).is_none());
    assert!(retirement_notice(Ok(false)).unwrap().contains("pending"));
    assert!(retirement_notice(Err(())).unwrap().contains("could not be confirmed"));
    assert!(retirement_notice(Ok(true)).is_none()); // Explicit retry completed.
}

#[derive(Default)]
pub(super) struct PreviewPane {
    owner: Option<Selection>,
    focus: Option<FocusHandle>,
    generation: u64,
    snapshot: Option<Arc<SavedPreviewSnapshot>>,
    pages: Vec<String>,
    scripts: Vec<String>,
    development: development::Development,
    page: usize,
    loading: bool,
    retiring: bool,
    viewport: viewport::Viewport,
    notice: String,
    run: Option<Arc<Run>>,
    pending: Option<(PreviewSpec, Arc<Run>)>,
    ui: Option<SitesPreviewUi>,
    waiting_until: Option<Instant>,
    polling: bool,
    #[cfg(feature = "standalone")]
    pub(super) capturing_note: bool,
    #[cfg(feature = "standalone")]
    pub(super) capture_issue: Option<&'static str>,
}

impl PreviewPane {
    #[cfg(feature = "standalone")]
    pub(super) fn generation_for_notes(&self) -> u64 {
        self.generation
    }

    pub(super) fn resume_window_close_after_stop(&mut self) {
        if self.development.running() {
            self.development.close_window_after = true;
        }
    }

    pub(super) fn active(&self) -> bool {
        self.owner.is_some()
    }

    pub(super) fn owned_by(&self,owner:&Selection)->bool {
        self.owner.as_ref()==Some(owner)
    }

    // Keep the owner and UI until hiding and controller cleanup succeed.
    // A pending environment and a failed controller close are retryable.
    fn retire(&mut self, cx: &App) -> bool {
        if self.development.running() {
            self.development.request_stop(false, cx);
            return false;
        }
        self.retiring = true;
        #[cfg(feature = "standalone")]
        {
            self.capturing_note = false;
            self.capture_issue = None;
        }
        self.generation = NEXT.fetch_add(1, Ordering::Relaxed);
        if let Some((_, run)) = self.pending.take() { run.revoke(); }
        if let Some(run) = self.run.take() { run.revoke(); }
        self.waiting_until = None;
        self.polling = false;
        self.loading = false;
        if let Some(ui) = self.ui.as_mut() {
            if let Some(notice) = retirement_notice(ui.retire_document(cx)) {
                self.notice = notice.into();
                return false;
            }
            self.ui = None;
        }
        self.development = Default::default();
        self.retiring = false;
        true
    }

    fn attach_prepared(&mut self, spec: PreviewSpec, run: Arc<Run>) {
        match SitesPreviewUi::local_document(spec) {
            Ok(ui) => {
                self.run = Some(run);
                self.ui = Some(ui);
                self.waiting_until = Some(Instant::now() + Duration::from_secs(25));
                self.notice = "Waiting for the browser to display the verified page…".into();
            }
            Err(_) => {
                run.revoke();
                self.notice = "The private WebView2 viewer could not open.".into();
            }
        }
    }

    fn consent_controls(&self, disabled: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut section = div().w_full().flex().flex_col().gap_1().text_sm();
        let Some((_, run)) = &self.pending else {
            return section;
        };
        let Some(review) = run.script_review() else {
            return section;
        };
        let generation = self.generation;
        let count = review.scripts.len();
        let inline = review.inline;
        let expired = Instant::now() >= review.until;
        let heading = format!("Review local JavaScript · {count} files · {inline} inline scripts");
        section=section.child(div().id("ordinary.project.preview.script-heading").text_sm().aria_label(heading.clone()).child(heading))
          .child("Run only trusted scripts. They can update this page using verified local files. No network, dev server or app controls. Approval ends on navigation.");
        for path in &review.scripts {
            section = section.child(div().text_sm().child(path.clone()));
        }
        if expired {
            return section.child("Review expired. Reload files to review again.");
        }
        section.child(
            Button::new("ordinary.project.preview.approve-js")
                .label("Run local scripts for this page")
                .on_activate(
                    disabled,
                    cx.listener(move |view, _, _, cx| view.approve_project_page(generation, cx)),
                ),
        )
    }

    fn poll(
        &mut self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Arc<AtomicBool>> {
        let ui = self.ui.as_mut()?;
        if ui.poll_document(window, cx).is_err() {
            if self.retire(cx) { self.notice = UNAVAILABLE.into(); }
            return None;
        }
        let navigation = ui.capture_surface(cx).map(|(_, _, id)| id);
        let witness = navigation.and_then(|id| self.run.as_ref()?.witness(id));
        if witness.is_some() {
            self.waiting_until = None;
            self.notice.clear();
        } else if navigation
            .is_some_and(|id| self.run.as_ref().is_some_and(|run| run.displayed(id)))
        {
            // CSS fonts and images may be conditional. Keep the rendered page usable
            // without granting checkpoint acceptance for unconfirmed responses.
            self.waiting_until = None;
            let (loaded, total) = self.run.as_ref()?.response_counts();
            self.notice = format!("Page displayed. Confirmed {loaded} of {total} files. Checkpoint review requires all referenced files.");
        } else if self.waiting_until.is_none() {
            // A once-visible surface can lose placement on resize or native failure.
            // Do not leave its earlier inspection available for a delayed action.
            if self.retire(cx) { self.notice = UNAVAILABLE.into(); }
            return None;
        } else if self
            .waiting_until
            .is_some_and(|until| Instant::now() >= until)
        {
            if self.retire(cx) {
                self.notice = "The complete page and its local resources could not be confirmed. Check for missing files or a hidden preview, then reload.".into();
            }
            return None;
        }
        if !self.polling {
            self.polling = true;
            let generation = self.generation;
            let timer = cx.background_executor().timer(Duration::from_millis(
                if self.waiting_until.is_none() {
                    400
                } else {
                    60
                },
            ));
            cx.spawn(async move |this, cx| {
                timer.await;
                let _ = this.update(cx, |view, cx| {
                    if view.project_preview.generation == generation {
                        view.project_preview.polling = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        witness
    }
}

impl OrdinaryStartupView {
    pub(super) fn preview_browser_route(&self, cx: &App) -> Option<browser_handoff::BrowserRoute> {
        let pane = &self.project_preview;
        if pane.owner.is_none() || self.project_preview_target() != pane.owner.as_ref()
            || self.checkpoints.writing || pane.loading || pane.retiring { return None; }
        let (view, controller, navigation) = if pane.development.active() {
            pane.development.viewer.as_ref()?.keyboard_surface(cx)?
        } else {
            let ui = pane.ui.as_ref()?;
            let (controller, _, navigation) = ui.capture_surface(cx)?;
            (ui.entity()?, controller, navigation)
        };
        Some(browser_handoff::BrowserRoute {
            view, controller, navigation, generation: pane.generation, retained: None,
            target: pane.focus.as_ref()?.clone(),
        })
    }

    #[cfg(feature="standalone")]
    pub(super) fn annotation_page(&self, cx: &App) -> Option<(browser_handoff::BrowserRoute, String)> {
        let pane = &self.project_preview;
        if pane.development.active() || self.session_browser_retained() || self.temporary_chat.open() {
            return None;
        }
        let route = self.preview_browser_route(cx)?;
        if !pane.run.as_ref()?.displayed(route.navigation) { return None; }
        Some((route, pane.pages.get(pane.page)?.clone()))
    }

    fn project_preview_target(&self) -> Option<&Selection> {
        self.selected.as_ref().filter(|s| {
            self.section == Section::Code
                && s.task_id.is_some()
                && self.saved.sidebar.active.as_ref() == Some(*s)
        })
    }

    pub(super) fn project_preview_button(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        self.preview_entry(busy, false, cx)
    }

    pub(super) fn project_preview_shortcut(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        self.preview_entry(busy, true, cx)
    }

    fn preview_entry(&self, busy: bool, shortcut: bool, cx: &mut Context<Self>) -> Div {
        let Some(owner) = self.project_preview_target().cloned() else {
            return div();
        };
        let button = if shortcut {
            Button::new("ordinary.project.preview.shortcut").ghost().compact().rounded_full()
                .icon(ShellIcon::Monitor).tooltip("Preview and annotate project HTML")
                .accessibility_label("Preview and annotate project HTML")
        } else {
            Button::new("ordinary.project.preview").icon(ShellIcon::Monitor).label("Preview project")
        };
        div().child(
            button
                .on_activate(
                    busy || self.project_preview.active() || self.temporary_chat.open() || self.navigation.reviewing_navigation(),
                    cx.listener(move |view, _, window, cx| {
                        if view.busy()
                            || view.project_preview.active()
                            || view.closing
                            || view.plan.open()
                            || view.navigation.reviewing_navigation()
                            || view.temporary_chat.open()
                            || view.project_preview_target() != Some(&owner)
                            || !view.allow_same_chat_project_preview(&owner,window,cx)
                            || view.project_preview_target()!=Some(&owner)
                        {
                            return;
                        }
                        view.app_control.suspend_document_frame();
                        let focus = cx.focus_handle();
                        focus.focus(window, cx);
                        view.project_preview.owner = Some(owner.clone());
                        view.project_preview.focus = Some(focus);
                        view.reload_project_preview(window, cx);
                    }),
                ),
        )
    }

    pub(super) fn stop_project_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.checkpoints.writing || !self.project_preview.active() {
            return;
        }
        if self.project_preview.development.running() {
            if self.project_preview.development.closing_preview() { return; }
            self.project_preview.development.request_stop(true, cx);
            self.project_preview.notice =
                "Stopping Vite and waiting for its processes to close…".into();
            cx.notify();
            return;
        }
        if !self.project_preview.retire(cx) { cx.notify(); return; }
        self.project_preview = PreviewPane::default();
        self.keyboard.history.focus(window, cx);
        cx.notify();
    }

    fn reload_project_preview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.project_preview.owner.clone() else {
            return;
        };
        if self.checkpoints.writing
            || self.project_preview.development.active()
            || self.project_preview.loading
            || self.project_preview.retiring
            || self.project_preview_target() != Some(&owner)
        {
            return;
        }
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let pane = &mut self.project_preview;
        let requested = pane.pages.get(pane.page).cloned();
        if !pane.retire(cx) { cx.notify(); return; }
        pane.snapshot = None;
        pane.pages.clear();
        pane.scripts.clear();
        pane.page = 0;
        pane.loading = true;
        pane.notice = "Checking project files…".into();
        let generation = pane.generation;
        let profile = self.saved.profile.clone();
        let request_owner = owner.clone();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(35);
            SavedPreviewSnapshot::inspect(profile, &owner.project_id, &task, deadline).map(
                |snapshot| {
                    let pages = snapshot.html_paths();
                    let scripts = snapshot.vite_scripts();
                    (Arc::new(snapshot), pages, scripts)
                },
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, window, cx| {
                if !preview_request_current(view.project_preview.generation, generation,
                    view.project_preview.owner.as_ref(), view.project_preview_target(), &request_owner,
                    view.closing, view.opening) {
                    if view.project_preview.generation == generation {
                        view.project_preview.loading = false;
                        view.project_preview.notice = "The selected project changed. Reload the preview.".into();
                        cx.notify();
                    }
                    return;
                }
                let pane = &mut view.project_preview;
                pane.loading = false;
                match result {
                    Ok((snapshot, pages,scripts)) if !pages.is_empty() || !scripts.is_empty() => {
                        let page = pages.iter().position(|name| Some(name) == requested.as_ref())
                            .or_else(|| pages.iter().position(|name| name == "index.html")).unwrap_or(0);
                        pane.pages = pages;
                        pane.snapshot = Some(snapshot);
                        pane.scripts=scripts;
                        if pane.pages.is_empty(){
                            pane.notice="No saved HTML page. Review a local Vite command to open this project.".into();
                        }else{
                            view.open_project_page(page, window, cx);
                        }
                    }
                    Ok(_) => pane.notice = "No saved HTML pages found. Add an index.html or choose a project with a saved HTML page.".into(),
                    Err(_) => pane.notice = "The selected project could not be verified. Finish pending work and reload the preview.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn approve_project_page(&mut self, generation: u64, cx: &mut Context<Self>) {
        if self.checkpoints.writing
            || self.closing
            || self.opening
            || self.project_preview.development.active()
            || self.project_preview.loading
            || self.project_preview.generation != generation
        {
            return;
        }
        let Some(owner) = self.project_preview_target().cloned() else {
            return;
        };
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let pane = &mut self.project_preview;
        if pane.owner.as_ref() != Some(&owner) {
            return;
        }
        let Some(snapshot) = pane.snapshot.clone() else {
            return;
        };
        let Some(path) = pane.pages.get(pane.page).cloned() else {
            return;
        };
        let Some((spec, run)) = pane.pending.take() else {
            return;
        };
        if !run.script_review().is_some_and(|request| {
            request.page == path
                && request.revision == snapshot.revision
                && Instant::now() < request.until
        }) {
            run.revoke();
            pane.notice = "Page review expired. Reload the saved files.".into();
            cx.notify();
            return;
        }
        pane.loading = true;
        pane.notice = "Rechecking the approved revision…".into();
        let profile = self.saved.profile.clone();
        let project = owner.project_id.clone();
        let checked = run.clone();
        let job = cx.background_executor().spawn(async move {
            checked.approve_scripts(profile, &project, &task, &snapshot, &path)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                if view.project_preview.generation != generation {
                    run.revoke();
                    return;
                }
                view.project_preview.loading = false;
                if view.closing
                    || view.opening
                    || view.checkpoints.writing
                    || view.project_preview_target() != Some(&owner)
                    || view.project_preview.owner.as_ref() != Some(&owner)
                {
                    run.revoke();
                    view.project_preview.notice =
                        "The selected project changed. Reload the preview to review it.".into();
                } else {
                    match result {
                        Ok(()) => view.project_preview.attach_prepared(spec, run),
                        Err(reason) => {
                            run.revoke();
                            view.project_preview.notice = reason.into();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn open_project_page(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.project_preview.owner.clone() else {
            return;
        };
        if self.checkpoints.writing
            || self.project_preview.development.active()
            || self.project_preview.loading
            || self.project_preview.retiring
            || self.project_preview_target() != Some(&owner)
        {
            return;
        }
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let pane = &mut self.project_preview;
        let Some(snapshot) = pane.snapshot.clone() else {
            return;
        };
        let Some(path) = pane.pages.get(page).cloned() else {
            return;
        };
        if !snapshot.matches_owner(&owner.project_id, &task) {
            return;
        }
        if !pane.retire(cx) { cx.notify(); return; }
        pane.page = page;
        pane.loading = true;
        pane.notice = "Verifying the page and local resources…".into();
        let generation = pane.generation;
        let profile = self.saved.profile.clone();
        let request_owner = owner.clone();
        let job = cx.background_executor().spawn(async move {
            Run::prepare(
                profile,
                &owner.project_id,
                &task,
                &snapshot,
                &path,
                Instant::now() + Duration::from_secs(20),
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                if !preview_request_current(view.project_preview.generation, generation,
                    view.project_preview.owner.as_ref(), view.project_preview_target(), &request_owner,
                    view.closing, view.opening) {
                    if let Ok((_, run)) = result { run.revoke(); }
                    if view.project_preview.generation == generation {
                        view.project_preview.loading = false;
                        view.project_preview.notice = "The selected project changed. Reload the preview.".into();
                        cx.notify();
                    }
                    return;
                }
                let pane = &mut view.project_preview;
                pane.loading = false;
                match result {
                    Ok((spec, run)) if run.script_review().is_some() => {
                        pane.pending = Some((spec, run));
                        pane.notice = "Scripts are off until you approve this page.".into();
                    }
                    Ok((spec, run)) => pane.attach_prepared(spec, run),
                    Err(reason) => pane.notice = reason.into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_project_preview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let witness = if self.project_preview.retiring {
            None
        } else if self.project_preview_target() == self.project_preview.owner.as_ref() {
            if self.project_preview.development.active() {
                self.project_preview.development.poll(window, cx)
            } else {
                self.project_preview.poll(window, cx)
            }
        } else {
            if self.project_preview.retire(cx) {
                self.project_preview.notice =
                    "The selected chat changed. Close this preview and open the project again.".into();
            }
            None
        };
        self.sync_browser_handoff(window, cx);
        let pane = &self.project_preview;
        let page = pane.page;
        let count = pane.pages.len();
        let writing = self.checkpoints.writing;
        let busy = writing || pane.loading || pane.development.active() || pane.retiring;

        let mut tools = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .child(
                Button::new("ordinary.project.preview.stop")
                    .ghost().compact().rounded_full().icon(ShellIcon::ArrowLeft)
                    .label(if pane.development.closing_preview() { "Closing…" } else if pane.retiring { "Retry close" } else { "Chat" })
                    .tooltip("Close preview and return to chat")
                    .on_activate(
                        writing || pane.development.closing_preview(),
                        cx.listener(|view, _, w, cx| view.stop_project_preview(w, cx)),
                    ),
            )
            .child(
                Button::new("ordinary.project.preview.reload")
                    .ghost().compact().rounded_full().icon(ShellIcon::RefreshCw)
                    .tooltip("Reload saved files").accessibility_label("Reload files")
                    .on_activate(
                        busy,
                        cx.listener(|view, _, w, cx| view.reload_project_preview(w, cx)),
                    ),
            )
            .child(pane.viewport.controls(writing, cx));
        #[cfg(feature="standalone")]
        if !pane.development.active() {
            let generation = pane.generation;
            let retained = self.session_browser_retained();
            tools = tools.child(Button::new("ordinary.project.preview.annotate")
                .primary().rounded_full().icon(ShellIcon::PencilLine).label("Annotate")
                .accessibility_label("Annotate page")
                .tooltip(if retained { "Close the hidden chat browser first" } else { "Mark a snapshot and send comments to this chat" })
                .on_activate(busy || pane.capturing_note || retained || self.annotation_page(cx).is_none(),
                    cx.listener(move |s, _, w, cx| {
                        if s.project_preview.generation == generation && s.project_preview.page == page {
                            s.annotate_project_snapshot(w, cx);
                        }
                    })));
        }
        if count > 1 && !pane.development.active() {
            tools = tools
                .child(
                    Button::new("ordinary.project.preview.previous")
                        .ghost().compact().rounded_full().icon(ShellIcon::ChevronLeft)
                        .tooltip("Previous page").accessibility_label("Previous page")
                        .on_activate(
                            busy || page == 0,
                            cx.listener(move |view, _, w, cx| {
                                view.open_project_page(page.saturating_sub(1), w, cx)
                            }),
                        ),
                )
                .child(format!("{} of {count}", page + 1))
                .child(
                    Button::new("ordinary.project.preview.next")
                        .ghost().compact().rounded_full().icon(ShellIcon::ChevronRight)
                        .tooltip("Next page").accessibility_label("Next page")
                        .on_activate(
                            busy || page + 1 >= count,
                            cx.listener(move |view, _, w, cx| {
                                view.open_project_page(page + 1, w, cx)
                            }),
                        ),
                );
        }
        let mut header = div()
            .id("ordinary.project.preview.controls")
            .flex_shrink_0()
            .max_h(px(
                (f32::from(window.viewport_size().height) * 0.42).max(80.)
            ))
            .overflow_y_scroll()
            .text_sm()
            .child(tools)
            .child(self.development_controls(busy, cx));
        let selected_page = if pane.development.active() {
            // Never reuse the previous static page's path for a development server.
            pane.pages.iter().find(|path| path.as_str() == "index.html")
        } else {
            pane.pages.get(page)
        };
        let mut context = div().flex().items_center().flex_wrap().gap_2()
            .text_sm().text_color(cx.theme().muted_foreground);
        if witness.is_some() {
            let ready = if pane.development.running() {
                "Local Vite"
            } else if pane.run.as_ref().is_some_and(|run| run.interactive()) {
                "Local scripts enabled until reload"
            } else {
                "Local files only · Scripts off"
            };
            context = context.child(
                div()
                    .id("ordinary.project.preview.ready")
                    .role(Role::Status)
                    .aria_label(ready)
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(ready),
            );
        }
        if let (Some(snapshot), Some(path)) = (&pane.snapshot, selected_page) {
            let revision = snapshot.revision.chars().take(12).collect::<String>();
            let label = format!("{path}  ·  Revision {revision}");
            context = context.child(div().text_sm().overflow_hidden().child(label));
            if let Some(active) = witness.clone() {
                context = context.child(self.project_review_controls(
                    snapshot.clone(),
                    path.clone(),
                    active,
                    cx,
                ));
            }
        }
        header = header.child(context);
        if pane.development.active() {
            if let Some(snapshot) = pane.snapshot.as_ref().filter(|_| selected_page.is_none()) {
                header = header.child(format!(
                    "Development preview · Revision {}",
                    &snapshot.revision[..12]
                ));
                if let Some(active) = witness {
                    header = header.child(self.project_review_controls(snapshot.clone(),String::new(),active,cx));
                }
            }
        } else if pane.pending.is_some() {
            header = header.child(pane.consent_controls(busy, cx));
        } else if witness.is_none() {
            let scope = if pane.run.as_ref().is_some_and(|run| run.interactive()) {
                "Local scripts enabled until reload"
            } else {
                "Local files only · Scripts off"
            };
            header = header.child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(scope),
            );
        }
        #[cfg(feature = "standalone")]
        if let Some(issue) = pane.capture_issue {
            header = header.child(div().id("ordinary.project.preview.capture.issue")
                .role(Role::Status).aria_label(issue).child(issue));
        }
        if !pane.notice.is_empty() {
            header = header.child(
                div()
                    .id("ordinary.project.preview.status")
                    .role(Role::Status)
                    .aria_label(pane.notice.clone())
                    .child(pane.notice.clone()),
            );
        }
        let mut frame = pane.viewport.frame(pane.generation, cx);
        if let Some(viewer) = pane.development.viewer.as_ref().and_then(|ui| {
            ui.document_element(cx, |view| view.project_preview.development.viewer.as_mut())
        }) {
            frame = frame.child(viewer);
        } else if let Some(viewer) = pane
            .ui
            .as_ref()
            .filter(|_| !pane.retiring)
            .and_then(|ui| ui.document_element(cx, |view| view.project_preview.ui.as_mut()))
        {
            frame = frame.child(viewer);
        }
        let preview_owner = pane.owner.clone();
        let preview_generation = pane.generation;
        let preview_focus = pane.focus.as_ref().expect("active project preview").clone();
        let escape_focus = preview_focus.clone();
        div()
            .id("ordinary.project.preview.pane")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&crate::accessibility::tab_target(&preview_focus, true))
            .border_1().border_color(cx.theme().border).focus_visible(|style| style.border_color(cx.theme().ring))
            .role(Role::Group)
            .aria_label("Project preview. Ctrl+F6 returns here from the browser.")
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key != "escape" || key.modifiers.control || key.modifiers.alt
                    || key.modifiers.platform || key.modifiers.shift || event.is_held
                    || event.prefer_character_input || shortcuts::native_composition()
                    || !shortcuts::foreground_workspace_focus(window)
                    || !escape_focus.is_focused(window)
                    || view.project_preview.focus.as_ref() != Some(&escape_focus)
                    || view.project_preview.generation != preview_generation
                    || preview_owner.is_none() || view.project_preview.owner != preview_owner
                    || view.project_preview_target() != preview_owner.as_ref()
                    || view.closing || view.opening || view.checkpoints.writing
                {
                    return;
                }
                view.stop_project_preview(window, cx);
                window.prevent_default();
                cx.stop_propagation();
            }))
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(frame),
            )
            .into_any_element()
    }
}
