//! The inventory stays redacted. A separate private review is consumed on
//! each launch or metadata read. Every operation acquires a fresh owner.
use super::*;
use musebench_platform::ordinary_profile::{DiscoveryCatalog, DiscoveryRow};
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[path = "ordinary_customize_discovery_sign_in.rs"]
mod sign_in;
#[path = "ordinary_customize_discovery_saved.rs"]
mod saved;

const PAGE: usize = 8;

fn foreground_window(w: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetForegroundWindow};
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    let owner = handle.hwnd.get();
    (read_control::owned_visible(owner) && unsafe { GetForegroundWindow() == HWND(owner as _) })
        .then_some(owner)
}

#[derive(Clone, PartialEq, Eq)]
struct Scope {
    selection: Option<Selection>,
    root: Option<String>,
    generation: String,
    tab: &'static str,
}
impl Scope {
    fn current(view: &OrdinaryStartupView) -> Option<Self> {
        if !cfg!(feature = "standalone") || view.closing || view.opening
            || view.section != Section::Appearance || view.selected != view.saved.sidebar.active {
            return None;
        }
        Some(Self {
            selection: view.selected.clone(),
            root: view.saved.sidebar.active_project_root.clone(),
            generation: view.saved.generation.clone(),
            tab: view.customize.shown_tab()?,
        })
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Profile,
    OnDemand,
    Issues,
    Verifiable,
    Remote,
    Project,
    Plugins,
}
impl Filter {
    fn includes(self, row: &DiscoveryRow) -> bool {
        match self {
            Self::All => true,
            Self::Profile => row.source == "Profile",
            Self::OnDemand => row.on_demand.is_some(),
            Self::Issues => row.on_demand.as_ref().is_some_and(|r| !r.issues.is_empty()),
            Self::Verifiable => row.on_demand.as_ref().is_some_and(|r| r.can_verify_executable()),
            Self::Remote => row.on_demand.as_ref().is_some_and(|r| r.can_review_remote()),
            Self::Project => matches!(row.source.as_str(), "Project" | "Ancestor"),
            Self::Plugins => row.source == "Plugin",
        }
    }
}

struct Search {
    field: Entity<InputState>,
    _watch: Subscription,
}
impl Search {
    fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let field = cx.new(|cx| InputState::new(w, cx)
            .placeholder("Search sources, reviews and conflicts")
            .validate(|s, _| s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control)));
        let watch = cx.subscribe_in(&field, w, |view, input, event, _, cx| {
            // A late input event cannot invalidate the in-flight read ticket.
            if view.customize.pending { return; }
            let pane = &mut view.customize.discovery;
            if matches!(event, InputEvent::Change)
                && pane.search.as_ref().is_some_and(|s| s.field.entity_id() == input.entity_id()) {
                pane.offset = 0;
                pane.expanded = None;
                *pane.preview.get_mut() = Preview::Empty;
                pane.stamp = Arc::new(());
                cx.notify();
            }
        });
        Self { field, _watch: watch }
    }
}

// Only the pane owns this guard. Dropping it requests cancellation even
// when a pending job loses its view or its entire scope is dismissed.
struct PreviewGuard(Arc<AtomicBool>);
impl Drop for PreviewGuard {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct LaunchReview {
    owner: isize,
    id: u64,
}

#[derive(Default)]
enum Preview {
    #[default]
    Empty,
    Verified {
        index: usize,
        sha256: String,
        paths: Option<(String, String, musebench_platform::ordinary_profile::DiscoveryStartup)>,
        review: Option<LaunchReview>,
    },
    Endpoint {
        index: usize,
        url: String,
        headers: serde_json::Value,
        launch: LaunchReview,
    },
    Running(PreviewGuard),
    SignIn(Box<sign_in::Step>),
    Refresh(sign_in::Refresh),
    Saved(saved::Review),
    Listed { index: usize, names: Vec<String> },
}

#[derive(Default)]
pub(super) struct Pane {
    scope: Option<Scope>,
    stamp: Arc<()>,
    report: Option<DiscoveryCatalog>,
    search: Option<Search>,
    filter: Filter,
    offset: usize,
    expanded: Option<usize>,
    preview: RefCell<Preview>,
    notice: &'static str,
}
impl Customize {
    pub(in crate::ordinary_startup_view) fn discovery_private(&self) -> bool {
        self.discovery.scope.is_some()
    }
}

#[derive(Clone, Copy)]
enum Action {
    Inspect,
    Filter(Filter),
    Page(usize),
    Readiness(usize),
    Verify(usize),
    SignIn(usize, Option<(u64, sign_in::Request)>),
    Login(u64, sign_in::LoginAction),
    ReviewRefresh(usize),
    ConfirmRefresh(usize),
    ReviewSaved(saved::Operation),
    ConfirmSaved(saved::Operation),
    ForgetGrant,
    ReviewCatalog(usize),
    ConfirmCatalog(usize, u64),
    DismissReview,
    Servers,
    Plugins,
    Close,
}

enum CatalogRequest {
    Local(String, musebench_platform::ordinary_profile::DiscoveryStartup),
    Remote(String, serde_json::Value),
}

enum Inspection {
    Sources(DiscoveryCatalog),
    Endpoint(usize, String, serde_json::Value),
    Executable(usize, String, Option<(String, String, musebench_platform::ordinary_profile::DiscoveryStartup)>),
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn open_demand_source_review(
        &mut self, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !cfg!(feature = "standalone") || !self.select_customize_tab("mcp", w, cx) { return; }
        let Some(scope) = Scope::current(self) else { return };
        if self.customize.discovery.scope.is_some() || scope.selection.is_none() { return; }
        let stamp = self.customize.discovery.stamp.clone();
        self.customize.discovery.filter = Filter::OnDemand;
        self.discovery_action(&stamp, Some(&scope), Action::Inspect, w, cx);
    }

    fn discovery_action(
        &mut self, stamp: &Arc<()>, shown: Option<&Scope>, action: Action,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        let state = &self.customize;
        if self.busy() || state.pending || !w.is_visible() || !w.is_window_active()
            || !Arc::ptr_eq(stamp, &state.discovery.stamp) || shortcuts::native_composition()
            || state.discovery.search.as_ref().is_some_and(|s|
                s.field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some())) {
            return;
        }
        if matches!(action, Action::Close) {
            self.customize.discovery = Pane::default();
            self.keyboard.settings.focus(w, cx);
            cx.notify();
            return;
        }
        let Some(scope) = Scope::current(self) else { return; };
        if shown != Some(&scope) || state.discovery.scope.as_ref().is_some_and(|previous| previous != &scope)
            || state.confirm || state.hooks_dirty(cx) || state.skill_edits(cx) || state.server_edits(cx)
            || state.plugin_edits(cx) || state.instructions.active() || state.project_mcp.active() {
            return;
        }
        static NEXT_REVIEW: AtomicU64 = AtomicU64::new(1);
        match action {
            Action::Inspect | Action::Verify(_) => {
                let ticket = Arc::new(());
                let foreground = foreground_window(w);
                let verify = if let Action::Verify(index) = action {
                    let pane = &mut self.customize.discovery;
                    let Some(row) = pane.report.as_ref().and_then(|report| report.rows.get(index)) else { return };
                    if scope.selection.is_none() || pane.expanded != Some(index) || !pane.filter.includes(row)
                        || !row.on_demand.as_ref().is_some_and(|review| review.can_verify_executable() || review.can_review_remote() && foreground.is_some()) {
                        return;
                    }
                    let target = row.clone();
                    *pane.preview.get_mut() = Preview::Empty;
                    pane.stamp = ticket.clone();
                    pane.notice = if target.kind == "streamable-http" {
                        "Checking the saved address and preferences locally…"
                    } else {
                        "Rechecking this source and reading the local executable without running it…"
                    };
                    Some((index, target))
                } else {
                    let search = self.customize.discovery.search.take().unwrap_or_else(|| Search::new(w, cx));
                    let filter = self.customize.discovery.filter;
                    self.customize.discovery = Pane {
                        scope: Some(scope.clone()), stamp: ticket.clone(), filter, search: Some(search),
                        notice: "Reading local tool sources and saved access reviews…", ..Default::default()
                    };
                    None
                };
                self.customize.pending = true;
                let profile = self.saved.profile.clone();
                let selection = scope.selection.clone();
                let job = cx.background_executor().spawn(async move {
                    let owner = match selection {
                        Some(selected) => SavedCustomize::open(profile, &selected.project_id,
                            selected.task_id.as_deref(), Instant::now() + READ_BUDGET)?,
                        None => SavedCustomize::profile_only(profile, Instant::now() + READ_BUDGET)?,
                    };
                    // The verified plugin inventory can include large packages.
                    let until = Instant::now() + Duration::from_secs(20);
                    match verify {
                        Some((index, row)) if row.kind == "streamable-http" =>
                            owner.review_discovery_destination(&row, until)
                                .map(|(url, headers)| Inspection::Endpoint(index, url, headers)),
                        Some((index, row)) => owner.verify_discovery_executable(&row, until)
                            .map(|(digest, paths)| Inspection::Executable(index, digest, paths)),
                        None => owner.review_discovery(until).map(Inspection::Sources),
                    }
                });
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    let _ = this.update(cx, |view, cx| {
                        if !Arc::ptr_eq(&ticket, &view.customize.discovery.stamp) { return; }
                        let current = Scope::current(view).as_ref() == Some(&scope);
                        view.customize.pending = false;
                        let pane = &mut view.customize.discovery;
                        pane.stamp = Arc::new(());
                        if !current {
                            *pane = Pane::default();
                        } else {
                            match result {
                                Ok(Inspection::Sources(report)) => {
                                    pane.report = Some(report);
                                    pane.notice = "";
                                }
                                Ok(Inspection::Executable(index, sha256, paths)) if pane.expanded == Some(index) => {
                                    *pane.preview.get_mut() = Preview::Verified { index, sha256, paths, review: None };
                                    pane.notice = "";
                                }
                                Ok(Inspection::Endpoint(index, url, headers)) if pane.expanded == Some(index) && foreground.is_some() => {
                                    let launch = LaunchReview { owner: foreground.unwrap(), id: NEXT_REVIEW.fetch_add(1, Ordering::Relaxed) };
                                    *pane.preview.get_mut() = Preview::Endpoint { index, url, headers, launch };
                                    pane.notice = "";
                                }
                                Ok(Inspection::Endpoint(..)) | Ok(Inspection::Executable(..)) | Err(ColdComposerError::Stale) => {
                                    pane.report = None;
                                    pane.expanded = None;
                                    pane.notice = "The source, project or file could not be revalidated. Refresh the sources.";
                                }
                                Err(_) => {
                                    pane.report = None;
                                    pane.expanded = None;
                                    pane.notice = if matches!(action, Action::Verify(_)) {
                                        "Verification failed. Check the saved review and source settings, then refresh."
                                    } else {
                                        "Could not verify these local settings. Refresh when other changes have finished."
                                    };
                                }
                            }
                        }
                        cx.notify();
                    });
                }).detach();
            }
            Action::SignIn(index, approval) => {
                self.begin_discovery_sign_in(scope, index, approval, w, cx);
                return;
            }
            Action::Login(id, operation) => {
                self.discovery_login_action(scope, id, operation, w, cx);
                return;
            }
            Action::ReviewRefresh(index) | Action::ConfirmRefresh(index) => {
                self.discovery_refresh_action(scope, index, matches!(action, Action::ConfirmRefresh(_)), w, cx);
                return;
            }
            Action::ReviewSaved(operation) | Action::ConfirmSaved(operation) => {
                self.discovery_saved_action(scope, operation, matches!(action, Action::ConfirmSaved(_)), w, cx);
                return;
            }
            Action::ForgetGrant => {
                if foreground_window(w).is_none() || state.discovery.scope.as_ref() != Some(&scope) { return; }
                if let Some(grant) = self.discovery_grant.take() { grant.revoke(); }
                self.customize.discovery.stamp = Arc::new(());
                self.customize.discovery.notice = "Forgot the sign-in for this session. Provider account settings stay unchanged.";
            }
            Action::ReviewCatalog(index) | Action::ConfirmCatalog(index, _) => {
                let Some(selection) = scope.selection.clone() else { return };
                let Some(owner) = foreground_window(w) else { return };
                if !state.discovery_private() || state.discovery.scope.as_ref() != Some(&scope) {
                    return;
                }
                let pane = &mut self.customize.discovery;
                let Some(row) = pane.report.as_ref().and_then(|report| report.rows.get(index)) else { return };
                if pane.expanded != Some(index) || !pane.filter.includes(row) { return; }
                let Some(readiness) = row.on_demand.as_ref() else { return };
                self.app_control.suspend_document_frame();
                if matches!(action, Action::ReviewCatalog(_)) {
                    let Preview::Verified { index: verified, paths: Some(_), review, .. } =
                        pane.preview.get_mut() else { return };
                    if *verified != index || !readiness.can_verify_executable() || review.is_some() { return; }
                    // A new ID also prevents a queued semantic activation or a
                    // horizontal scroll position carrying into another review.
                    *review = Some(LaunchReview { owner, id: NEXT_REVIEW.fetch_add(1, Ordering::Relaxed) });
                    pane.stamp = Arc::new(());
                    cx.notify();
                    return;
                }
                let Action::ConfirmCatalog(_, id) = action else { return };
                let bound = |launch: &LaunchReview| launch.owner == owner && launch.id == id;
                let request = match pane.preview.get_mut() {
                    Preview::Endpoint { index: i, url, headers, launch }
                        if *i == index && readiness.can_review_remote() && bound(launch) =>
                            CatalogRequest::Remote(std::mem::take(url), headers.take()),
                    Preview::Verified { index: i, sha256, paths: Some((_, _, settings)), review: Some(launch) }
                        if *i == index && readiness.can_verify_executable() && bound(launch) =>
                            CatalogRequest::Local(std::mem::take(sha256), std::mem::take(settings)),
                    _ => return,
                };
                let target = row.clone();
                let ticket = Arc::new(());
                let cancelled = Arc::new(AtomicBool::new(false));
                // Consume the private paths and confirmation before dispatch.
                // The platform derives its inputs from the reviewed row again.
                *pane.preview.get_mut() = Preview::Running(PreviewGuard(cancelled.clone()));
                pane.stamp = ticket.clone();
                pane.notice = if matches!(&request, CatalogRequest::Remote(..)) { "Requesting tool names from the reviewed HTTPS source…" } else { "Rechecking the file and listing tool names. The program may run with your Windows permissions." };
                self.customize.pending = true;
                let profile = self.saved.profile.clone();
                let stop = cancelled.clone();
                let job = cx.background_executor().spawn(async move {
                    if stop.load(Ordering::Acquire) { return Err(ColdComposerError::Stale); }
                    let owner = SavedCustomize::open(profile, &selection.project_id,
                        selection.task_id.as_deref(), Instant::now() + READ_BUDGET)?;
                    if stop.load(Ordering::Acquire) { return Err(ColdComposerError::Stale); }
                    let until = Instant::now() + Duration::from_secs(40);
                    match request {
                        CatalogRequest::Local(digest, settings) => owner.preview_discovery_catalog(&target, &digest, &settings, until, &stop),
                        CatalogRequest::Remote(url, headers) => owner.preview_remote_catalog(&target, &url, &headers, until, &stop),
                    }
                });
                cx.spawn(async move |this, cx| {
                    let result = job.await;
                    let _ = this.update(cx, |view, cx| {
                        if !Arc::ptr_eq(&ticket, &view.customize.discovery.stamp) { return; }
                        let current = Scope::current(view).as_ref() == Some(&scope);
                        view.customize.pending = false;
                        let pane = &mut view.customize.discovery;
                        pane.stamp = Arc::new(());
                        if !current || pane.expanded != Some(index) || !matches!(
                            pane.preview.get_mut(), Preview::Running(guard) if Arc::ptr_eq(&guard.0, &cancelled)
                        ) {
                            *pane = Pane::default();
                        } else if cancelled.load(Ordering::Acquire) {
                            *pane.preview.get_mut() = Preview::Empty;
                            pane.notice = "Preview canceled. The source may already have received the request.";
                        } else {
                            match result {
                                Ok(names) => {
                                    *pane.preview.get_mut() = Preview::Listed { index, names };
                                    pane.notice = "";
                                }
                                Err(_) => {
                                    *pane.preview.get_mut() = Preview::Empty;
                                    pane.report = None;
                                    pane.expanded = None;
                                    pane.notice = "No catalog could be verified. The source may already have received the request. Refresh and review the source again.";
                                }
                            }
                        }
                        cx.notify();
                    });
                }).detach();
            }
            Action::DismissReview => {
                let pane = &mut self.customize.discovery;
                *pane.preview.get_mut() = Preview::Empty;
                pane.stamp = Arc::new(());
            }
            Action::Servers | Action::Plugins => {
                // Never dispatch a grant or select an entry by a display name.
                // The existing settings reviews verify identities independently.
                let tab = if matches!(action, Action::Servers) { "mcp" } else { "plugins" };
                if scope.tab != tab && !self.select_customize_tab(tab, w, cx) { return; }
                self.customize.discovery = Pane::default();
                self.refresh_customize(cx);
            }
            Action::Filter(filter) => {
                let pane = &mut self.customize.discovery;
                pane.filter = filter;
                pane.offset = 0;
                pane.expanded = None;
                *pane.preview.get_mut() = Preview::Empty;
                pane.stamp = Arc::new(());
            }
            Action::Page(offset) => {
                let pane = &mut self.customize.discovery;
                if !pane.report.as_ref().is_some_and(|report| offset < report.rows.len()) { return; }
                pane.offset = offset;
                pane.expanded = None;
                *pane.preview.get_mut() = Preview::Empty;
                pane.stamp = Arc::new(());
            }
            Action::Readiness(index) => {
                let pane = &mut self.customize.discovery;
                let Some(row) = pane.report.as_ref().and_then(|report| report.rows.get(index)) else { return };
                if row.on_demand.is_none() || !pane.filter.includes(row) { return; }
                pane.expanded = (pane.expanded != Some(index)).then_some(index);
                *pane.preview.get_mut() = Preview::Empty;
                pane.stamp = Arc::new(());
            }
            Action::Close => return,
        }
        cx.notify();
    }

    pub(super) fn discovery_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.customize;
        let pane = &state.discovery;
        let current = Scope::current(self);
        let button = |id: &'static str, label: &'static str, disabled: bool, action: Action,
                      cx: &mut Context<Self>| {
            let stamp = pane.stamp.clone();
            let scope = current.clone();
            Button::new(id).label(label).on_activate(busy || state.pending || disabled,
                cx.listener(move |view, _, w, cx| view.discovery_action(&stamp, scope.as_ref(), action, w, cx)))
        };
        let mut panel = div().flex().flex_col().gap_2().min_w_0();
        let Some(scope) = &pane.scope else {
            return panel.child(div().flex().child(button("settings.customize.discovery.open", "Tool sources",
                current.is_none(), Action::Inspect, cx).ghost().rounded_full()));
        };
        let close = button("settings.customize.discovery.close", "Close tool sources", false, Action::Close, cx);
        if current.as_ref() != Some(scope) {
            // Do not revive paths, a launch decision or results if the user
            // later returns to an otherwise identical selection.
            pane.preview.replace(Preview::Empty);
            return panel.child("The active project or chat changed. Close this view and inspect again.").child(close);
        }
        let preview = pane.preview.borrow();
        if let Preview::SignIn(step) = &*preview {
            return self.discovery_sign_in_controls(step, scope, busy, cx);
        }
        if let Preview::Refresh(review) = &*preview {
            return self.discovery_refresh_controls(review, scope, busy, cx);
        }
        if let Preview::Saved(review) = &*preview {
            return self.discovery_saved_controls(review, scope, busy, cx);
        }
        if let Preview::Running(guard) = &*preview {
            // The shared busy flag disables every other control, including
            // navigation, until the process supervisor has returned.
            let stopping = guard.0.load(Ordering::Acquire);
            let cancel = |id: &'static str, label: &'static str, dismiss: bool, cx: &mut Context<Self>| {
                let ticket = pane.stamp.clone();
                Button::new(id).label(label).on_activate(stopping, cx.listener(move |view, _, _, cx| {
                    let state = &mut view.customize;
                    if !state.pending || !Arc::ptr_eq(&ticket, &state.discovery.stamp) { return; }
                    let pending = state.discovery.preview.get_mut();
                    let Preview::Running(current) = pending else { return; };
                    current.0.store(true, Ordering::Release);
                    if dismiss {
                        // Keep the job ticket until shutdown completes. A
                        // missing guard tells completion to close the pane.
                        *pending = Preview::Empty;
                        state.discovery.report = None;
                        state.discovery.notice = "Canceling the preview and closing tool sources…";
                    }
                    cx.notify();
                }))
            };
            return panel
                .child(div().id("settings.customize.discovery.status").role(Role::Status)
                    .child(if stopping { "Canceling the catalog preview…" } else { pane.notice }))
                .child("Canceling cannot undo an earlier request or changes made by a program.")
                .child(div().flex().flex_wrap().gap_2()
                    .child(cancel("settings.customize.discovery.cancelPreview", "Cancel preview", false, cx))
                    .child(cancel("settings.customize.discovery.cancelClose", "Cancel and close", true, cx)));
        }
        if let Preview::Endpoint { index, url, headers, launch } = &*preview {
            let cancel = button("settings.customize.discovery.dismiss", "Cancel request review",
                false, Action::DismissReview, cx);
            let Some(row) = pane.report.as_ref().and_then(|report| report.rows.get(*index))
                .filter(|row| pane.expanded == Some(*index) && pane.filter.includes(row)) else {
                return panel.child("This review is no longer current.").child(cancel);
            };
            let ticket = pane.stamp.clone();
            let shown = scope.clone();
            let action = Action::ConfirmCatalog(*index, launch.id);
            let id = |part: &str| SharedString::from(format!("settings.customize.discovery.endpoint.{}.{part}", launch.id));
            let evidence = format!("HTTPS endpoint\n{url}\n\nLanguage and cache headers\n{headers:#}");
            return panel
                .child(div().id(id("heading")).role(Role::Heading)
                    .child(format!("Review anonymous catalog request · {}", row.name)))
                .child(div().id(id("details")).role(Role::Group)
                    .aria_label("Exact HTTPS destination and public request preferences")
                    .p_2().border_1().border_color(cx.theme().border).max_h(px(300.)).overflow_scroll()
                    .child(div().id(id("address")).role(Role::Label).whitespace_nowrap()
                        .aria_value(evidence.clone()).child(evidence)))
                .child("MuseBench will connect to this address and request tool names without an access token. The server can log your IP address and request preferences. No tool will be called.")
                .child("If the first request returns 404 or 405, MuseBench can open an event stream and use a server-selected session path on this same HTTPS origin. Redirects are blocked.")
                .child(div().flex().flex_wrap().gap_2()
                    .child(cancel)
                    .child(Button::new(id("confirm")).label("Connect once and list tool names")
                        .on_activate(busy || state.pending, cx.listener(move |view, _, w, cx| {
                            view.discovery_action(&ticket, Some(&shown), action, w, cx);
                        }))));
        }
        if let Preview::Verified { index, sha256, paths: Some((command, cwd, arguments)), review: Some(launch) } = &*preview {
            let cancel = button("settings.customize.discovery.dismiss", "Cancel launch review",
                false, Action::DismissReview, cx);
            let Some(row) = pane.report.as_ref().and_then(|report| report.rows.get(*index))
                .filter(|row| pane.expanded == Some(*index) && pane.filter.includes(row)) else {
                return panel.child("This review is no longer current.").child(cancel);
            };
            let ticket = pane.stamp.clone();
            let shown = scope.clone();
            let action = Action::ConfirmCatalog(*index, launch.id);
            let id = |part: &str| SharedString::from(format!("settings.customize.discovery.launch.{}.{part}", launch.id));
            let evidence = format!("Executable\n{command}\n\nProgram arguments in order\n{:#?}\n\nEnvironment options\n{:#?}\n\nWorking folder\n{cwd}\n\nSHA-256\n{sha256}", arguments.arguments(), arguments.environment());
            return panel
                .child(div().id("settings.customize.discovery.launchReview").role(Role::Heading)
                    .child(format!("Review one catalog preview · {}", row.name)))
                .child("Only continue if you trust this exact x64 program and its working folder.")
                .child(div().id(id("details")).role(Role::Group)
                    .aria_label("Exact executable, program arguments, environment options, working folder and SHA-256")
                    .p_2().border_1().border_color(cx.theme().border).max_h(px(300.)).overflow_scroll()
                    .child(div().id(id("paths")).role(Role::Label).whitespace_nowrap()
                        .aria_value(evidence.clone()).child(evidence)))
                .child("MuseBench will start this program once with the arguments and environment options shown above. It uses a separate home folder for this configuration. Review any scripts or files named in the arguments. The fingerprint covers only the executable.")
                .child("There is no sandbox. The program has your full Windows account and network access. Even listing names can have arbitrary effects, including reading personal files, changing data or sending it elsewhere.")
                .child("MuseBench will request the tool list only. It will call no tools and save no access grant.")
                .child(div().flex().flex_wrap().gap_2()
                    .child(cancel)
                    .child(Button::new(id("confirm")).label("Launch once and list tool names")
                        .on_activate(busy || state.pending, cx.listener(move |view, _, w, cx| {
                            view.discovery_action(&ticket, Some(&shown), action, w, cx);
                        }))));
        }
        panel = panel
            .child(div().id("settings.customize.discovery.heading").role(Role::Heading)
                .child(if scope.selection.is_some() { "Tool sources for this project and profile" } else { "Tool sources for this profile" }))
            .child("This local snapshot shows configuration and saved grants. Refreshing sources and verifying files never start servers.")
            .child("Provider sign-in is separate. An unverified status does not mean you are signed out.")
            .child(div().flex().flex_wrap().gap_2()
                .child(button("settings.customize.discovery.refresh", "Refresh sources", false, Action::Inspect, cx))
                .child(close));
        if !pane.notice.is_empty() {
            panel = panel.child(div().id("settings.customize.discovery.status")
                .role(Role::Status).child(pane.notice));
        }
        if state.pending { return panel; }
        if let Some(grant) = self.discovery_grant.as_ref() {
            let status = if grant.can_refresh() { "Session sign-in · manual refresh available" }
                else if grant.active() { "Session sign-in" } else { "Inactive sign-in" };
            panel = panel.child(div().flex().flex_wrap().gap_2()
                .child(format!("{status} · {}", grant.name()))
                .child(button("settings.customize.discovery.forget", "Forget session sign-in", false, Action::ForgetGrant, cx)));
        }
        panel = panel.child("Sign-ins stay in memory unless you choose Save & close on a matching HTTPS source. This profile can hold one protected sign-in. MuseBench only checks for it when you confirm an action.")
            .child(button("settings.customize.discovery.reviewErase", "Review erasing saved sign-in",
                false, Action::ReviewSaved(saved::Operation::Erase), cx));
        panel = panel.child(div().flex().flex_wrap().gap_2()
            .child(button("settings.customize.discovery.servers", "Inspect MCP settings", false, Action::Servers, cx))
            .child(button("settings.customize.discovery.plugins", "Inspect installed plugins", false, Action::Plugins, cx)));
        if scope.selection.is_some() {
            panel = panel.child("For project and ancestor sources, open MCP settings and choose Review project servers and instructions.");
        }
        let Some(report) = &pane.report else { return panel; };
        for (i, limitation) in report.limitations.iter().enumerate() {
            panel = panel.child(div().id(("settings.customize.discovery.limitation", i))
                .role(Role::Label).child(limitation.clone()));
        }
        let Some(search) = &pane.search else { return panel; };
        let query = search.field.read(cx).value().trim().to_lowercase();
        panel = panel.child(Input::new(&search.field).aria_label("Search tool sources"));
        let mut filters = div().flex().flex_wrap().gap_1();
        for (id, label, filter) in [
            ("settings.customize.discovery.all", "All sources", Filter::All),
            ("settings.customize.discovery.profile", "Profile", Filter::Profile),
            ("settings.customize.discovery.disabled", "On-demand review", Filter::OnDemand),
            ("settings.customize.discovery.project", "Project and ancestors", Filter::Project),
            ("settings.customize.discovery.extensions", "Plugins", Filter::Plugins),
        ] {
            if filter == Filter::Project && scope.selection.is_none() { continue; }
            filters = filters.child(button(id, label, pane.filter == filter, Action::Filter(filter), cx));
        }
        panel = panel.child(filters);
        if matches!(pane.filter, Filter::OnDemand | Filter::Issues | Filter::Verifiable | Filter::Remote) {
            let disabled = report.rows.iter().filter(|row| row.on_demand.is_some()).count();
            let needs_review = report.rows.iter().filter_map(|row| row.on_demand.as_ref())
                .filter(|review| !review.issues.is_empty()).count();
            panel = panel.child("Only profile servers with their direct connection explicitly disabled appear here. Local previews require launch confirmation. For eligible HTTPS sources, review sign-in details offline before deciding whether to request metadata.");
            if disabled == 0 {
                return panel.child("No disabled profile definitions were found for review. Inspect MCP settings to check direct connections.");
            }
            let verifiable = report.rows.iter().filter(|row| Filter::Verifiable.includes(row)).count();
            let remote = report.rows.iter().filter(|row| Filter::Remote.includes(row)).count();
            panel = panel.child(div().flex().flex_wrap().gap_1()
                .child(button("settings.customize.discovery.issues", "Show issues",
                    pane.filter == Filter::Issues || needs_review == 0, Action::Filter(Filter::Issues), cx))
                .child(button("settings.customize.discovery.local", "Show verifiable executables",
                    pane.filter == Filter::Verifiable || verifiable == 0, Action::Filter(Filter::Verifiable), cx))
                .child(button("settings.customize.discovery.remote", "Show HTTPS sign-in reviews",
                    pane.filter == Filter::Remote || remote == 0, Action::Filter(Filter::Remote), cx)))
                .child(format!("Disabled profile sources · {disabled} total · {needs_review} with issues · {verifiable} eligible for file verification · {remote} eligible for HTTPS review"));
        }
        // Keep each disclosure bound to the original snapshot index across
        // filters. No display name or filtered position identifies a source.
        let rows: Vec<_> = report.rows.iter().enumerate().filter(|(_, row)| {
            let matches = |field: &str| field.to_lowercase().contains(&query);
            pane.filter.includes(row) && (query.is_empty()
                || [&row.name, &row.source, &row.kind, &row.status, &row.grant, &row.oauth]
                    .into_iter().any(|field| matches(field))
                || row.on_demand.as_ref().is_some_and(|review| {
                    matches("on-demand") || matches(review.summary)
                        || review.issues.iter().any(|field| matches(field))
                        || review.checks.iter().any(|field| matches(field))
                }))
        }).collect();
        if rows.is_empty() {
            return panel.child(if report.rows.is_empty() {
                "No tool sources were available for this inspection."
            } else { "No sources match this search and filter." });
        }
        let offset = pane.offset.min((rows.len() - 1) / PAGE * PAGE);
        panel = panel.child(format!("Sources {}–{} of {}", offset + 1, (offset + PAGE).min(rows.len()), rows.len()));
        for &(i, row) in rows.iter().skip(offset).take(PAGE) {
            let kind = match row.kind.as_str() {
                "stdio" => "Local process",
                "streamable-http" => "HTTP",
                "unknown" => "Unknown transport",
                other => other,
            };
            let mut card = div().id(("settings.customize.discovery.row", i)).role(Role::Group)
                .aria_label(format!("{} · {}", row.source, row.name))
                .flex().flex_col().gap_1().min_w_0().p_2().border_1().border_color(cx.theme().border)
                .child(format!("{} · {} · {kind}", row.name, row.source))
                .child(format!("Configuration · {}", row.status))
                .child(format!("Access review · {}", row.grant))
                .child(format!("OAuth · {}", row.oauth));
            if let Some(review) = &row.on_demand {
                let expanded = pane.expanded == Some(i);
                let ticket = pane.stamp.clone();
                let shown = scope.clone();
                let label = if expanded { "Hide checks" } else { "Show checks" };
                card = card.child(div().flex().flex_wrap().gap_2()
                    .child(div().id(("settings.customize.discovery.summary", i)).role(Role::Label)
                        .aria_label("On-demand review").aria_value(format!("On-demand · {}", review.summary))
                        .child(format!("On-demand · {}", review.summary)))
                    .child(Button::new(("settings.customize.discovery.checks", i))
                        .label(format!("{label} · {}", row.name))
                        .on_activate(busy || state.pending, cx.listener(move |view, _, w, cx| {
                            view.discovery_action(&ticket, Some(&shown), Action::Readiness(i), w, cx)
                        }))));
                if expanded {
                    let mut details = div().id(("settings.customize.discovery.readiness", i))
                        .role(Role::Group).aria_label(format!("On-demand checks for {}", row.name))
                        .flex().flex_col().gap_1().min_w_0();
                    for (index, &issue) in review.issues.iter().enumerate() {
                        details = details.child(div().id(("settings.customize.discovery.issue", index))
                            .role(Role::Label).aria_label("Issue").aria_value(format!("Issue · {issue}")).child(format!("• {issue}")));
                    }
                    for (index, check) in review.checks.iter().enumerate() {
                        details = details.child(div().id(("settings.customize.discovery.check", index))
                            .role(Role::Label).aria_label("Check").aria_value(check.clone()).child(check.clone()));
                    }
                    if review.can_review_remote() && scope.selection.is_some() {
                        if scope.selection.as_ref().is_some_and(|s| s.task_id.is_some()) {
                            if self.discovery_grant.as_ref().is_some_and(|g| g.matches_row(row) && g.can_save()) {
                                details = details.child(button("settings.customize.discovery.reviewSave",
                                    "Review save & close", false, Action::ReviewSaved(saved::Operation::Save(i)), cx));
                            } else if !self.discovery_grant.as_ref().is_some_and(|g| g.active() || g.can_refresh()) {
                                details = details.child(button("settings.customize.discovery.reviewRestore",
                                    "Review restoring saved sign-in", false, Action::ReviewSaved(saved::Operation::Restore(i)), cx));
                            }
                        }
                        if scope.selection.as_ref().is_some_and(|s| s.task_id.is_some())
                            && self.discovery_grant.as_ref().is_some_and(|grant| grant.can_refresh()
                            && grant.matches_row(row) && grant.refresh_endpoint().is_some()) {
                            details = details.child(button("settings.customize.discovery.reviewRefresh",
                                "Review session refresh", false, Action::ReviewRefresh(i), cx));
                        }
                        details = details
                            .child("Inspect the saved HTTPS address privately. Each request, including any optional sign-in challenge, needs separate approval.")
                            .child(button("settings.customize.discovery.remotePreview", "Review anonymous catalog request",
                                false, Action::Verify(i), cx))
                            .child(button("settings.customize.discovery.reviewSignIn", "Review sign-in metadata",
                                false, Action::SignIn(i, None), cx));
                    }
                    if review.can_verify_executable() {
                        details = details
                            .child("Read the configured x64 console .exe on a local NTFS drive (up to 64 MiB) and check its working folder. Nothing will run.")
                            .child(button("settings.customize.discovery.verify", "Verify local executable",
                                false, Action::Verify(i), cx));
                        match &*preview {
                            Preview::Verified { index, sha256: hash, paths, .. } if *index == i => {
                                details = details
                                .child(div().id("settings.customize.discovery.verified").role(Role::Status)
                                    .child("File identity, format and working folder checked. SHA-256 at inspection time"))
                                .child(div().id("settings.customize.discovery.sha256").role(Role::Label)
                                    .aria_label(format!("SHA-256 · {hash}")).aria_value(hash.clone()).overflow_scroll().child(hash.clone()))
                                .child("Compare this fingerprint with a trusted copy. This check cannot establish the publisher or predict behavior.");
                                if paths.is_some() {
                                    details = details
                                        .child("Preview tool names by starting this local program once. Review the paths and risks before deciding.")
                                        .child(button("settings.customize.discovery.reviewCatalog", "Review catalog launch",
                                            false, Action::ReviewCatalog(i), cx));
                                } else {
                                    details = details.child("A catalog preview requires an optional local server with a bounded argument list and supported environment options.");
                                }
                            }
                            _ => {}
                        }
                    }
                    if let Preview::Listed { index, names } = &*preview {
                        if *index == i {
                                let listed = names.len().min(8);
                                details = details
                                    .child(div().id("settings.customize.discovery.listed").role(Role::Status)
                                        .child(format!("Preview · {listed} untrusted tool names")))
                                    .child("Up to eight supported names are shown after filtering. Source names are untrusted. MuseBench called no tools.");
                                if listed > 0 {
                                    let text = names[..listed].join("\n");
                                    details = details.child(div().id("settings.customize.discovery.names").role(Role::Group)
                                        .aria_label("Untrusted tool names").max_h(px(240.)).overflow_scroll()
                                        .child(div().id("settings.customize.discovery.names.text").role(Role::Label)
                                            .whitespace_nowrap().aria_value(text.clone()).child(text)));
                                }
                        }
                    }
                    card = card.child(details.child("Calling tools on demand is unavailable here."));
                }
            }
            panel = panel.child(card);
        }
        if rows.len() > PAGE {
            panel = panel.child(div().flex().flex_wrap().gap_2()
                .child(button("settings.customize.discovery.previous", "Previous sources", offset == 0,
                    Action::Page(offset.saturating_sub(PAGE)), cx))
                .child(button("settings.customize.discovery.next", "More sources", offset + PAGE >= rows.len(),
                    Action::Page(offset + PAGE), cx)));
        }
        panel
    }
}
