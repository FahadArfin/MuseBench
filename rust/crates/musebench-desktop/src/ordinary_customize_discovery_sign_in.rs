//! One private review. Only the explicitly requested browser callback may
//! outlive foreground focus. The platform owns every network destination.
use super::*;
use musebench_platform::ordinary_profile::{DiscoveryLogin, DiscoverySignIn};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Request {
    Probe,
    Metadata(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LoginAction {
    ToggleRefresh,
    Manual,
    ReviewRegistration,
    Register,
    OpenBrowser,
}

const REGISTRATION_UNCERTAIN: &str = "Registration could not be confirmed. The provider may already have created a client. Check with the provider before starting another registration. MuseBench will not retry.";
const REGISTERED: &str = "The provider registered a public client. Closing this review leaves that registration in place.";

pub(super) struct Step {
    index: usize,
    id: u64,
    hwnd: isize,
    profile: std::sync::Weak<OrdinaryProfile>,
    guard: PreviewGuard,
    _activation: Subscription,
    request: Option<Request>,
    review: Option<DiscoverySignIn>,
    expires: Instant,
    review_until: Instant,
    refresh: bool,
    login: Login,
}

enum Login {
    None,
    Form { client: Entity<InputState>, port: Entity<InputState> },
    ReviewRegistration { port: u16 },
    Registering,
    Preparing,
    Confirm { login: DiscoveryLogin, client: String, port: u16, registered: bool },
    Waiting { registered: bool },
}

impl Login {
    fn closed_notice(&self, default: &'static str) -> &'static str {
        match self {
            Self::Registering => REGISTRATION_UNCERTAIN,
            Self::Confirm { registered: true, .. } | Self::Waiting { registered: true } => REGISTERED,
            _ => default,
        }
    }
}

pub(super) fn foreground(hwnd: isize) -> bool {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetForegroundWindow};
    read_control::owned_visible(hwnd) && unsafe { GetForegroundWindow() == HWND(hwnd as _) }
}

// Only display the exact, printable strings. Leave interpretation of the
// metadata and the choice of allowed endpoints to the platform.
fn address(s: &str) -> bool {
    s.len() <= 16_384 && s.starts_with("https://")
        && s.bytes().all(|b| b.is_ascii_graphic()) && !s.contains(['\\', '?', '#'])
        && url::Url::parse(s).is_ok_and(|url| {
            url.domain().is_some() && url.username().is_empty() && url.password().is_none()
                && (url.as_str() == s || url.as_str().strip_suffix('/') == Some(s) && url.path() == "/")
        })
}

fn displayable(review: &DiscoverySignIn) -> bool {
    let endpoints = [review.issuer(), review.authorization_endpoint(), review.token_endpoint()];
    let complete = review.destinations().is_empty();
    address(review.endpoint())
        && review.resource().is_none_or(address)
        && review.registration_endpoint().is_none_or(|s| complete && address(s))
        && (!complete || review.resource().is_some())
        && endpoints.iter().all(|v| v.is_some() == complete && v.is_none_or(address))
        && review.destinations().len() <= 48
        && review.destinations().iter().all(|s| address(s))
        && review.scopes().len() <= 256
        && review.scopes().iter().all(|s| !s.is_empty() && s.len() <= 200 && s.bytes().all(|b| b.is_ascii_graphic()))
}

impl OrdinaryStartupView {
    pub(super) fn begin_discovery_sign_in(
        &mut self, scope: Scope, index: usize, approval: Option<(u64, Request)>,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(selection) = scope.selection.clone() else { return };
        let Some(hwnd) = foreground_window(w) else { return };
        let pane = &mut self.customize.discovery;
        let Some(row) = pane.report.as_ref().and_then(|r| r.rows.get(index)) else { return };
        if pane.scope.as_ref() != Some(&scope) || pane.expanded != Some(index)
            || !pane.filter.includes(row) || !Filter::Remote.includes(row) {
            return;
        }
        let target = row.clone();
        let now = Instant::now();
        let (prior, review_until, expires) = match (approval, pane.preview.get_mut()) {
            (None, Preview::Empty) => (None, now + Duration::from_secs(300), now + Duration::from_secs(300)),
            (Some((id, request)), Preview::SignIn(step))
                if step.index == index && step.id == id && step.hwnd == hwnd
                    && step.profile.ptr_eq(&Arc::downgrade(&self.saved.profile))
                    && !step.guard.0.load(Ordering::Acquire) && now < step.expires => {
                let Some(review) = &step.review else { return };
                match request {
                    Request::Probe if !review.can_probe() || review.resource().is_some() => return,
                    Request::Metadata(choice) if review.destinations().get(choice).is_none() => return,
                    _ => {}
                }
                (Some((review.clone(), request)), step.review_until, step.expires.min(now + Duration::from_secs(30)))
            }
            _ => return,
        };
        self.app_control.suspend_document_frame();
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let ticket = Arc::new(());
        let cancelled = Arc::new(AtomicBool::new(false));
        let activation = cx.observe_window_activation(w, move |view, w, cx| {
            if w.is_window_active() && w.is_visible() && foreground_window(w) == Some(hwnd) {
                return;
            }
            let pane = &mut view.customize.discovery;
            let Preview::SignIn(step) = pane.preview.get_mut() else { return };
            if step.id != id || matches!(step.login, Login::Waiting { .. }) { return; }
            step.guard.0.store(true, Ordering::Release);
            // Preserve an outstanding job's ticket until it can clear pending.
            if step.review.is_some() && !matches!(step.login, Login::Registering) {
                pane.notice = step.login.closed_notice("Sign-in review closed when this window lost focus.");
                *pane.preview.get_mut() = Preview::Empty;
                pane.stamp = Arc::new(());
            }
            cx.notify();
        });
        let request = approval.map(|(_, request)| request);
        let login = if selection.task_id.is_some() && prior.as_ref().is_some_and(|(v, _)| v.resource().is_some()) {
            Login::Form {
                client: cx.new(|cx| InputState::new(w, cx).placeholder("Registered public client ID")
                    .validate(|s, _| s.len() <= 16_384 && s.bytes().all(|b| b.is_ascii_graphic()))),
                port: cx.new(|cx| InputState::new(w, cx).placeholder("Registered port, 1024–65535")
                    .validate(|s, _| s.len() <= 5 && s.bytes().all(|b| b.is_ascii_digit()))),
            }
        } else { Login::None };
        *pane.preview.get_mut() = Preview::SignIn(Box::new(Step {
            index, id, hwnd, guard: PreviewGuard(cancelled.clone()), _activation: activation,
            profile: Arc::downgrade(&self.saved.profile),
            request, review: None, expires, review_until, refresh: false, login,
        }));
        pane.stamp = ticket.clone();
        pane.notice = match request {
            Some(Request::Probe) => "Requesting a sign-in challenge with one anonymous HTTPS GET…",
            Some(Request::Metadata(_)) => "Reading metadata from the approved address…",
            None => "Rechecking the saved HTTPS source offline…",
        };
        self.customize.pending = true;
        let profile = self.saved.profile.clone();
        let stop = cancelled.clone();
        let job = cx.background_executor().spawn(async move {
            let active = || {
                if Instant::now() >= expires || !foreground(hwnd) {
                    stop.store(true, Ordering::Release);
                }
                !stop.load(Ordering::Acquire)
            };
            if !active() { return Err(ColdComposerError::Stale); }
            let owner = SavedCustomize::open(profile, &selection.project_id,
                selection.task_id.as_deref(), expires.min(Instant::now() + READ_BUDGET))?;
            if !active() { return Err(ColdComposerError::Stale); }
            let result = match prior {
                Some((review, Request::Probe)) => owner.probe_discovery_sign_in(
                    &target, &review, expires, &active,
                ),
                Some((review, Request::Metadata(choice))) => owner.read_discovery_metadata(
                    &target, &review, choice, expires, &active,
                ),
                None => owner.review_discovery_sign_in(&target, Instant::now() + Duration::from_secs(20)),
            }?;
            if !active() || !displayable(&result) { return Err(ColdComposerError::Stale); }
            Ok(result)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let ticking = this.update(cx, |view, cx| {
                if !Arc::ptr_eq(&ticket, &view.customize.discovery.stamp) { return false; }
                let current = Scope::current(view).as_ref() == Some(&scope);
                view.customize.pending = false;
                let pane = &mut view.customize.discovery;
                pane.stamp = Arc::new(());
                cx.notify();
                if !current || pane.scope.as_ref() != Some(&scope) || pane.expanded != Some(index)
                    || !matches!(pane.preview.get_mut(), Preview::SignIn(step) if step.id == id
                        && step.profile.ptr_eq(&Arc::downgrade(&view.saved.profile))) {
                    *pane = Pane::default();
                    return false;
                }
                if cancelled.load(Ordering::Acquire) || !foreground(hwnd) || Instant::now() >= expires {
                    *pane.preview.get_mut() = Preview::Empty;
                    pane.notice = if request.is_some() {
                        "Sign-in review canceled or expired. The approved request may already have been sent."
                    } else { "Offline sign-in review canceled." };
                } else if let Ok(review) = result {
                    let Preview::SignIn(step) = pane.preview.get_mut() else { return false };
                    if review.destinations().is_empty() { step.expires = step.review_until; }
                    step.review = Some(review);
                    pane.notice = "";
                    return true;
                } else {
                    *pane.preview.get_mut() = Preview::Empty;
                    pane.report = None;
                    pane.expanded = None;
                    pane.notice = match request {
                        Some(Request::Probe) => "No usable sign-in challenge was returned. The server may have received the anonymous GET. No further request was sent.",
                        Some(Request::Metadata(_)) => "Could not verify this metadata. The request may have been sent. Refresh the sources to start a new review.",
                        None => "Could not revalidate this HTTPS source. Refresh the sources and check its saved review.",
                    };
                }
                false
            });
            if !matches!(ticking, Ok(true)) { return; }
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep = this.update(cx, |view, cx| {
                    let current = Scope::current(view).as_ref() == Some(&scope);
                    let pane = &mut view.customize.discovery;
                    let Preview::SignIn(step) = pane.preview.get_mut() else { return false };
                    if step.id != id || matches!(step.login, Login::Waiting { .. }) { return false; }
                    cx.notify();
                    if current && Instant::now() < step.expires && foreground(hwnd) { return true; }
                    if matches!(step.login, Login::Registering) {
                        step.guard.0.store(true, Ordering::Release);
                        return false;
                    }
                    pane.notice = step.login.closed_notice("Sign-in review expired or lost focus. Review the source again to continue.");
                    *pane.preview.get_mut() = Preview::Empty;
                    pane.stamp = Arc::new(());
                    false
                });
                if !matches!(keep, Ok(true)) { break; }
            }
        }).detach();
        cx.notify();
    }

    pub(super) fn discovery_login_action(
        &mut self, scope: Scope, id: u64, operation: LoginAction, w: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(selection) = scope.selection.clone().filter(|s| s.task_id.is_some()) else { return };
        let pane = &mut self.customize.discovery;
        if pane.scope.as_ref() != Some(&scope) { return; }
        let Preview::SignIn(step) = pane.preview.get_mut() else { return };
        let Some(review) = step.review.as_ref().filter(|r| r.destinations().is_empty()) else { return };
        let Some(row) = pane.report.as_ref().and_then(|r| r.rows.get(step.index)) else { return };
        if step.id != id || foreground_window(w) != Some(step.hwnd) || step.guard.0.load(Ordering::Acquire)
            || !step.profile.ptr_eq(&Arc::downgrade(&self.saved.profile))
            || pane.expanded != Some(step.index) || !Filter::Remote.includes(row)
            || !pane.filter.includes(row) || Instant::now() >= step.expires { return; }
        self.app_control.suspend_document_frame();
        let ticket = Arc::new(());
        let stop = step.guard.0.clone();
        if operation == LoginAction::ToggleRefresh {
            if !matches!(step.login, Login::Form { .. }) || !review.supports_refresh() { return; }
            step.refresh = !step.refresh;
            pane.stamp = ticket;
            pane.notice = "";
            cx.notify();
            return;
        }
        let refresh = step.refresh;
        if refresh && !review.supports_refresh() { return; }
        if operation != LoginAction::OpenBrowser {
            let register = operation == LoginAction::Register;
            let (client, port) = match (&step.login, operation) {
                (Login::ReviewRegistration { port }, LoginAction::Register)
                    if review.registration_endpoint().is_some() => (None, *port),
                (Login::Form { client, port }, LoginAction::Manual | LoginAction::ReviewRegistration) => {
                    if [client, port].iter().any(|field|
                        field.update(cx, |s, cx| s.marked_text_range(w, cx).is_some())) { return; }
                    let name = client.read(cx).value().to_string();
                    let number = port.read(cx).value().to_string();
                    let Some(port) = number.parse::<u16>().ok().filter(|n| *n >= 1024 && n.to_string() == number) else {
                        pane.notice = "Enter the local callback port, from 1024 to 65535.";
                        cx.notify();
                        return;
                    };
                    if operation == LoginAction::ReviewRegistration {
                        if review.registration_endpoint().is_none() { return; }
                        if !name.is_empty() {
                            pane.notice = "Clear the existing client ID to register a new public client.";
                            cx.notify();
                            return;
                        }
                        // Freeze the reviewed port before offering the one-shot POST.
                        step.login = Login::ReviewRegistration { port };
                        pane.stamp = ticket;
                        pane.notice = "";
                        cx.notify();
                        return;
                    }
                    if name.is_empty() || !name.bytes().all(|b| b.is_ascii_graphic()) {
                        pane.notice = "Enter the registered public client ID.";
                        cx.notify();
                        return;
                    }
                    (Some(name), port)
                }
                _ => return,
            };
            let prior = review.clone();
            let target = row.clone();
            let hwnd = step.hwnd;
            let until = step.expires.min(Instant::now() + Duration::from_secs(30));
            step.login = if register { Login::Registering } else { Login::Preparing };
            pane.stamp = ticket.clone();
            pane.notice = "";
            // Keep the pane ticket through cancellation so an uncertain
            // registration cannot be followed by a second click in flight.
            if register { self.customize.pending = true; }
            let profile = self.saved.profile.clone();
            let job = cx.background_executor().spawn(async move {
                let active = || {
                    if Instant::now() >= until || !foreground(hwnd) {
                        stop.store(true, Ordering::Release);
                    }
                    !stop.load(Ordering::Acquire)
                };
                if !active() { return Err(ColdComposerError::Stale); }
                let owner = SavedCustomize::open(profile, &selection.project_id, selection.task_id.as_deref(), until)?;
                if !active() { return Err(ColdComposerError::Stale); }
                match client {
                    Some(name) if !register => {
                        let login = owner.prepare_discovery_login(&target, &prior, &name, port, refresh, until)?;
                        Ok((login, name))
                    }
                    None if register => {
                        let (login, name) = owner.prepare_registered_login(&target, &prior, port, refresh, until, &active)?;
                        if !active() || name.is_empty() || name.len() > 16_384
                            || !name.bytes().all(|b| b.is_ascii_graphic()) { return Err(ColdComposerError::Stale); }
                        Ok((login, name))
                    }
                    _ => Err(ColdComposerError::Stale),
                }
            });
            cx.spawn(async move |this, cx| {
                let result = job.await;
                let _ = this.update(cx, |view, cx| {
                    let current = Scope::current(view).as_ref() == Some(&scope);
                    let pane = &mut view.customize.discovery;
                    if !Arc::ptr_eq(&ticket, &pane.stamp) { return; }
                    if register { view.customize.pending = false; }
                    pane.stamp = Arc::new(());
                    cx.notify();
                    if let Preview::SignIn(step) = pane.preview.get_mut() {
                        if current && step.id == id && foreground(hwnd) && Instant::now() < step.expires
                            && step.profile.ptr_eq(&Arc::downgrade(&view.saved.profile))
                            && !step.guard.0.load(Ordering::Acquire) {
                            if let Ok((login, client)) = result {
                                step.login = Login::Confirm { login, client, port, registered: register };
                                return;
                            }
                        }
                    }
                    *pane.preview.get_mut() = Preview::Empty;
                    pane.notice = if register { REGISTRATION_UNCERTAIN } else {
                        "Could not prepare browser sign-in. Check the client ID and available callback port, then review the source again."
                    };
                });
            }).detach();
            cx.notify();
            return;
        }
        let Login::Confirm { registered, .. } = &step.login else { return };
        let registered = *registered;
        let Login::Confirm { login, .. } = std::mem::replace(&mut step.login, Login::Waiting { registered }) else { return };
        pane.stamp = ticket.clone();
        // This is the sole use of the generated URL. Never copy its state
        // or proof key into a GPUI element, notice, log or clipboard.
        cx.open_url(login.url());
        let monitor = ticket.clone();
        let bound = scope.clone();
        // The browser must be able to take focus. Keep checking the chat,
        // pane and ticket without holding the global Customize busy flag.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let live = this.update(cx, |view, cx| {
                let current = Scope::current(view).as_ref() == Some(&bound);
                let pane = &mut view.customize.discovery;
                if !Arc::ptr_eq(&monitor, &pane.stamp) { return false; }
                if current && matches!(pane.preview.get_mut(), Preview::SignIn(s) if s.id == id
                    && s.profile.ptr_eq(&Arc::downgrade(&view.saved.profile)) && matches!(s.login, Login::Waiting { .. })) {
                    return true;
                }
                *pane.preview.get_mut() = Preview::Empty;
                pane.stamp = Arc::new(());
                pane.notice = if registered { REGISTERED } else { "Sign-in canceled because the active chat or settings view changed." };
                cx.notify();
                false
            });
            if !matches!(live, Ok(true)) { break; }
        }).detach();
        let job = cx.background_executor().spawn(async move {
            login.finish(&|| !stop.load(Ordering::Acquire))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                let current = Scope::current(view).as_ref() == Some(&scope);
                let pane = &mut view.customize.discovery;
                if !Arc::ptr_eq(&ticket, &pane.stamp) {
                    if let Ok(grant) = result { grant.revoke(); }
                    return;
                }
                let valid = current && pane.scope.as_ref() == Some(&scope)
                    && matches!(pane.preview.get_mut(), Preview::SignIn(s) if s.id == id
                        && s.profile.ptr_eq(&Arc::downgrade(&view.saved.profile))
                        && matches!(s.login, Login::Waiting { .. }) && !s.guard.0.load(Ordering::Acquire));
                *pane.preview.get_mut() = Preview::Empty;
                pane.stamp = Arc::new(());
                pane.notice = match result {
                    Ok(grant) if valid && grant.active() => {
                        if let Some(old) = view.discovery_grant.take() { old.revoke(); }
                        view.discovery_grant = Some(grant);
                        "Signed in for this chat and HTTPS endpoint for up to one hour. Tool requests and any refresh still need approval."
                    }
                    Ok(grant) => { grant.revoke(); if registered { REGISTERED } else { "Sign-in became stale. No new sign-in was retained." } }
                    Err(_) if registered => "Sign-in failed or expired. The new public client remains registered with the provider.",
                    Err(_) => "Sign-in failed, expired or was canceled. Review the source again to retry.",
                };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn discovery_sign_in_controls(
        &self, step: &Step, scope: &Scope, busy: bool, cx: &mut Context<Self>,
    ) -> Div {
        let pane = &self.customize.discovery;
        let id = step.id;
        let phase = match &step.login {
            Login::ReviewRegistration { .. } => "registration",
            Login::Registering => "registering",
            Login::Confirm { .. } => "confirm",
            Login::Waiting { .. } => "waiting",
            _ => "review",
        };
        let key = |part: &str| SharedString::from(format!("settings.customize.discovery.signIn.{id}.{phase}.{part}"));
        let button = |part: &str, label: String, action: Action, cx: &mut Context<Self>| {
            let stamp = pane.stamp.clone();
            let shown = scope.clone();
            Button::new(key(part)).label(label).on_activate(
                busy || self.customize.pending || Instant::now() >= step.expires,
                cx.listener(move |view, _, w, cx| view.discovery_action(&stamp, Some(&shown), action, w, cx)),
            )
        };
        let ticket = pane.stamp.clone();
        let waiting = matches!(step.login, Login::Waiting { .. });
        let registering = matches!(step.login, Login::Registering);
        let dismiss = Button::new(key("dismiss"))
            .label(if waiting { "Cancel sign-in" } else if registering { "Cancel registration request" } else { "Close sign-in review" })
            .on_activate(step.guard.0.load(Ordering::Acquire), cx.listener(move |view, _, _, cx| {
                let pane = &mut view.customize.discovery;
                if !Arc::ptr_eq(&ticket, &pane.stamp) { return; }
                let Preview::SignIn(current) = pane.preview.get_mut() else { return };
                if current.id != id { return; }
                current.guard.0.store(true, Ordering::Release);
                if current.review.is_some() && !matches!(current.login, Login::Registering) {
                    pane.notice = current.login.closed_notice(if waiting {
                        "Sign-in canceled here. Close the browser tab if it is still open."
                    } else { "" });
                    *pane.preview.get_mut() = Preview::Empty;
                    pane.stamp = Arc::new(());
                }
                cx.notify();
            }));
        let mut panel = div().flex().flex_col().gap_2().min_w_0();
        let Some(row) = pane.report.as_ref().and_then(|r| r.rows.get(step.index))
            .filter(|r| pane.expanded == Some(step.index) && pane.filter.includes(r) && Filter::Remote.includes(r)) else {
            return panel.child("The selected source changed. Review the source again.").child(dismiss);
        };
        panel = panel.child(div().id(key("heading")).role(Role::Heading)
            .child(format!("Private sign-in review · {}", row.name))).child(dismiss);
        if waiting {
            if matches!(step.login, Login::Waiting { registered: true }) { panel = panel.child(REGISTERED); }
            return panel.child(div().id(key("waiting")).role(Role::Status)
                .child("Finish signing in in your browser within five minutes of preparing sign-in. Keep this chat and review open."))
                .child("Canceling stops MuseBench from keeping a new sign-in. Provider approvals may already have changed.");
        }
        if registering {
            let status = if step.guard.0.load(Ordering::Acquire) {
                "Canceling the registration request…"
            } else { "Requesting one public client registration…" };
            return panel.child(div().id(key("registering")).role(Role::Status).child(status))
                .child("Canceling cannot undo a registration the provider has already accepted. MuseBench will not retry.");
        }
        if matches!(step.login, Login::Preparing) {
            return panel.child(div().id(key("preparing")).role(Role::Status)
                .child("Rechecking this source and reserving the local callback port. You can open the browser after the next review."));
        }
        let Some(review) = &step.review else {
            let stopping = step.guard.0.load(Ordering::Acquire);
            panel = panel.child(div().id(key("pending")).role(Role::Status).child(
                if stopping { "Canceling review…" } else { pane.notice }
            ));
            if step.request.is_some() { panel = panel.child("The approved request may already have been sent."); }
            return panel;
        };
        if !pane.notice.is_empty() {
            panel = panel.child(div().id(key("notice")).role(Role::Status).child(pane.notice));
        }
        let seconds = step.expires.saturating_duration_since(Instant::now()).as_secs();
        let confirmed = matches!(step.login, Login::Confirm { .. });
        let complete = review.destinations().is_empty();
        let description = if matches!(step.login, Login::ReviewRegistration { .. }) {
            "Review a new public client registration. No registration request has been sent yet."
        } else if confirmed {
            "Confirm the browser destination, token server, callback and requested access below."
        } else if complete {
            "The server supplied these sign-in details. Check every address and scope before continuing."
        } else if review.resource().is_some() {
            "Choose one issuer metadata address supplied by this server. Metadata review must finish within 30 seconds of approving the first request."
        } else if step.request == Some(Request::Probe) {
            "The server returned a sign-in challenge. Review one resource metadata address. The 30-second window started when you approved the challenge request."
        } else {
            "No request has been sent. Choose a challenge or resource metadata address within five minutes. The first request starts a 30-second window to finish reading metadata."
        };
        panel = panel.child(description)
            .child(format!("Review expires in {}:{:02}", seconds / 60, seconds % 60));
        // Treat provider strings as inert, separate labels. A fresh scroll
        // identity prevents an old horizontal offset from hiding the host.
        let border = cx.theme().border;
        let evidence = |part: &str, title: &str, value: &str| {
            let text = value.to_owned();
            div().flex().flex_col().min_w_0().gap_1()
                .child(title.to_owned())
                .child(div().id(key(&format!("{part}.frame"))).p_2()
                    .border_1().border_color(border).max_h(px(145.)).overflow_scroll()
                    .child(div().id(key(part)).role(Role::Label).whitespace_nowrap()
                        .aria_label(title.to_owned()).aria_value(text.clone()).child(text)))
        };
        panel = panel.child(evidence("endpoint", "Saved HTTPS endpoint", review.endpoint()));
        if let Some(resource) = review.resource() {
            panel = panel.child(evidence("resource", "Protected resource", resource));
        }
        if let (Some(issuer), Some(auth), Some(token)) =
            (review.issuer(), review.authorization_endpoint(), review.token_endpoint()) {
            panel = panel.child(evidence("issuer", "Issuer", issuer))
                .child(evidence("authorization", "Browser authorization endpoint", auth))
                .child(evidence("token", "Authorization code exchange endpoint", token));
        }
        if review.resource().is_some() {
            panel = if review.scopes().is_empty() {
                panel.child("No explicit scopes were supplied. The provider may apply its default access.")
            } else {
                panel.child(evidence("scopes", "Requested scopes", &review.scopes().join("\n")))
            };
        }
        if !complete {
            if review.can_probe() && review.resource().is_none() {
                panel = panel.child("Optional sign-in challenge")
                    .child("Send one anonymous HTTPS GET to the saved endpoint above. The server sees your IP address. MuseBench reads the authentication challenge without credentials or tool calls. You decide whether to contact any suggested metadata server.")
                    .child(button("probe", "Request sign-in challenge once".into(),
                        Action::SignIn(step.index, Some((id, Request::Probe))), cx));
            }
            panel = panel.child("Treat server data as untrusted. Each metadata button approves one HTTPS GET to the address above it. The server can see your IP address. MuseBench sends no credentials and follows no redirects or alternate addresses.");
            for (choice, address) in review.destinations().iter().enumerate() {
                let title = format!("Metadata address {}", choice + 1);
                let part = format!("url.{choice}");
                panel = panel.child(evidence(&part, &title, address))
                    .child(button(&format!("get.{choice}"), format!("Request metadata from address {} once", choice + 1),
                        Action::SignIn(step.index, Some((id, Request::Metadata(choice)))), cx));
            }
            return panel;
        }
        panel = panel.child("Sign-in applies only to this chat and the reviewed HTTPS endpoint. It stays in memory unless you separately choose Save & close. The original one-hour limit always applies. Tool requests need separate approval.");
        if review.supports_refresh() {
            panel = panel.child(if step.refresh {
                "Manual refresh is on. MuseBench can keep a refresh token in memory for this session. Each refresh needs separate approval and cannot extend the one-hour limit from the original sign-in."
            } else {
                "Manual refresh is off. MuseBench will discard any refresh token the provider sends."
            });
            if matches!(step.login, Login::Form { .. }) {
                let label = if step.refresh { "Turn off session refresh" } else { "Allow manual refresh for this session" };
                panel = panel.child(button("toggleRefresh", label.into(), Action::Login(id, LoginAction::ToggleRefresh), cx));
            }
        }
        if let Some(old) = self.discovery_grant.as_ref() {
            panel = panel.child(format!("A successful sign-in will replace the session sign-in for {}.", old.name()));
        }
        match &step.login {
            Login::Form { client, port } => {
                panel = panel.child("Loopback callback port · 1024–65535")
                    .child(Input::new(port).aria_label("Loopback callback port"))
                    .child("Use the port registered for http://127.0.0.1:<port>/oauth/mcp/callback or choose an available port for a new registration.")
                    .child("Existing public client ID")
                    .child(Input::new(client).aria_label("Registered public client ID"))
                    .child("Never enter a client secret, password or token.")
                    .child(button("prepare", "Review browser sign-in".into(), Action::Login(id, LoginAction::Manual), cx));
                if review.registration_endpoint().is_some() {
                    panel = panel.child("Need a new client? Leave the ID blank and review the provider’s registration request before sending anything.")
                        .child(button("reviewRegistration", "Review new client registration".into(),
                            Action::Login(id, LoginAction::ReviewRegistration), cx));
                }
                panel
            }
            Login::ReviewRegistration { port } => {
                let Some(address) = review.registration_endpoint() else { return panel };
                panel.child(evidence("registration", "Client registration endpoint · HTTPS POST", address))
                    .child(evidence("callback", "Redirect URI", &format!("http://127.0.0.1:{port}/oauth/mcp/callback")))
                    .child("This POST requests a native public client named MuseBench, a code response and no token endpoint authentication. It sends the redirect URI and any requested scopes shown above.")
                    .child(if step.refresh {
                        "Requested grants · authorization_code and refresh_token"
                    } else { "Requested grant · authorization_code" })
                    .child("This creates a registration at the provider. Canceling or losing the response may leave it in place. MuseBench sends the request once and will show the assigned client ID before you decide whether to open the browser.")
                    .child(button("register", "Register public client once".into(), Action::Login(id, LoginAction::Register), cx))
            }
            Login::Confirm { client, port, registered, .. } => {
                if *registered {
                    panel = panel.child(REGISTERED);
                    if let Some(address) = review.registration_endpoint() {
                        panel = panel.child(evidence("registration", "Registration endpoint", address));
                    }
                }
                panel.child(evidence("client", if *registered { "Assigned public client ID" } else { "Public client ID" }, client))
                    .child(evidence("callback", "Local callback", &format!("http://127.0.0.1:{port}/oauth/mcp/callback")))
                    .child("Opening the browser sends this public client ID, resource, callback and requested scopes to the authorization endpoint. If approved, MuseBench exchanges the returned code at the token endpoint. Finish within five minutes of preparing sign-in.")
                    .child(button("launch", "Open browser and sign in".into(), Action::Login(id, LoginAction::OpenBrowser), cx))
            }
            _ => panel.child("Open a saved chat to sign in for that chat."),
        }
    }
}

// Only a redacted, matching source can open this private destination review.
// The grant stays in memory and the transport consumes its renewal once.
pub(super) struct Refresh {
    index: usize,
    hwnd: isize,
    profile: std::sync::Weak<OrdinaryProfile>,
    endpoint: String,
    guard: PreviewGuard,
    _activation: Subscription,
}

impl OrdinaryStartupView {
    pub(super) fn discovery_refresh_action(
        &mut self, scope: Scope, index: usize, confirm: bool, w: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(selection) = scope.selection.clone().filter(|s| s.task_id.is_some()) else { return };
        let Some(hwnd) = foreground_window(w) else { return };
        let pane = &mut self.customize.discovery;
        let Some(row) = pane.report.as_ref().and_then(|r| r.rows.get(index)) else { return };
        if pane.scope.as_ref() != Some(&scope) || pane.expanded != Some(index)
            || !pane.filter.includes(row) || !Filter::Remote.includes(row) { return; }
        let Some(grant) = self.discovery_grant.as_ref().filter(|g| g.can_refresh() && g.matches_row(row)) else {
            pane.notice = "This session can no longer be refreshed. Sign in again.";
            *pane.preview.get_mut() = Preview::Empty;
            pane.stamp = Arc::new(());
            cx.notify();
            return;
        };
        let Some(url) = grant.refresh_endpoint().filter(|s| address(s)) else { return };
        self.app_control.suspend_document_frame();
        if !confirm {
            if !matches!(pane.preview.get_mut(), Preview::Empty) { return; }
            let stop = Arc::new(AtomicBool::new(false));
            let cancel = stop.clone();
            let activation = cx.observe_window_activation(w, move |view, w, cx| {
                if w.is_window_active() && w.is_visible() && foreground_window(w) == Some(hwnd) { return; }
                let pane = &mut view.customize.discovery;
                if !matches!(pane.preview.get_mut(), Preview::Refresh(r) if Arc::ptr_eq(&cancel, &r.guard.0)) { return; }
                cancel.store(true, Ordering::Release);
                if !view.customize.pending {
                    *pane.preview.get_mut() = Preview::Empty;
                    pane.stamp = Arc::new(());
                    pane.notice = "Refresh review closed when this window lost focus.";
                }
                cx.notify();
            });
            pane.stamp = Arc::new(());
            *pane.preview.get_mut() = Preview::Refresh(Refresh {
                index, hwnd, profile: Arc::downgrade(&self.saved.profile),
                endpoint: url.to_owned(), guard: PreviewGuard(stop), _activation: activation,
            });
            cx.notify();
            return;
        }
        let Preview::Refresh(review) = pane.preview.get_mut() else { return };
        if review.index != index || review.hwnd != hwnd || review.endpoint != url
            || !review.profile.ptr_eq(&Arc::downgrade(&self.saved.profile))
            || review.guard.0.load(Ordering::Acquire) { return; }
        let ticket = Arc::new(());
        let cancelled = review.guard.0.clone();
        let stop = cancelled.clone();
        let profile = self.saved.profile.clone();
        let target = row.clone();
        let prior = grant.clone();
        pane.stamp = ticket.clone();
        self.customize.pending = true;
        let until = Instant::now() + Duration::from_secs(30);
        let job = cx.background_executor().spawn(async move {
            let active = || {
                if Instant::now() >= until || !foreground(hwnd) {
                    stop.store(true, Ordering::Release);
                }
                !stop.load(Ordering::Acquire)
            };
            if !active() { return Err(ColdComposerError::Stale); }
            let owner = SavedCustomize::open(profile, &selection.project_id, selection.task_id.as_deref(), until)?;
            owner.refresh_discovery_login(&target, &prior, until, &active)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                let current = Scope::current(view).as_ref() == Some(&scope);
                let pane = &mut view.customize.discovery;
                if !Arc::ptr_eq(&ticket, &pane.stamp) {
                    if let Ok(grant) = result { grant.revoke(); }
                    return;
                }
                view.customize.pending = false;
                let valid = current && pane.expanded == Some(index) && foreground(hwnd)
                    && !cancelled.load(Ordering::Acquire)
                    && matches!(pane.preview.get_mut(), Preview::Refresh(r) if r.index == index
                        && r.profile.ptr_eq(&Arc::downgrade(&view.saved.profile))
                        && Arc::ptr_eq(&cancelled, &r.guard.0));
                *pane.preview.get_mut() = Preview::Empty;
                pane.stamp = Arc::new(());
                if let Ok(grant) = result {
                    if valid && grant.active() {
                        if let Some(old) = view.discovery_grant.take() { old.revoke(); }
                        view.discovery_grant = Some(grant);
                        pane.notice = "Sign-in refreshed. The original one-hour session limit still applies.";
                        cx.notify();
                        return;
                    }
                    grant.revoke();
                }
                if view.discovery_grant.as_ref().is_some_and(|g| !g.can_refresh() && !g.active()) {
                    if let Some(old) = view.discovery_grant.take() { old.revoke(); }
                }
                pane.notice = "Refresh was canceled or could not be confirmed. The previous sign-in may have been consumed. No retry was sent.";
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn discovery_refresh_controls(
        &self, review: &Refresh, scope: &Scope, busy: bool, cx: &mut Context<Self>,
    ) -> Div {
        let pane = &self.customize.discovery;
        let stamp = pane.stamp.clone();
        let cancel = Button::new("settings.customize.discovery.cancelRefresh").label("Cancel refresh")
            .on_activate(review.guard.0.load(Ordering::Acquire), cx.listener(move |view, _, _, cx| {
                let pane = &mut view.customize.discovery;
                if !Arc::ptr_eq(&stamp, &pane.stamp) { return; }
                let Preview::Refresh(r) = pane.preview.get_mut() else { return };
                r.guard.0.store(true, Ordering::Release);
                if !view.customize.pending {
                    *pane.preview.get_mut() = Preview::Empty;
                    pane.stamp = Arc::new(());
                }
                cx.notify();
            }));
        let panel = div().flex().flex_col().min_w_0().gap_2().child(cancel);
        if self.customize.pending {
            return panel.child(div().id("settings.customize.discovery.refreshStatus").role(Role::Status)
                .child(if review.guard.0.load(Ordering::Acquire) { "Canceling refresh…" } else { "Refreshing this session once…" }))
                .child("A request already sent may have consumed this sign-in.");
        }
        let index = review.index;
        let Some(row) = pane.report.as_ref().and_then(|r| r.rows.get(index))
            .filter(|row| self.discovery_grant.as_ref().is_some_and(|g|
                g.matches_row(row) && g.refresh_endpoint() == Some(review.endpoint.as_str()))) else {
            return panel.child("This sign-in can no longer be refreshed.");
        };
        let stamp = pane.stamp.clone();
        let shown = scope.clone();
        panel.child(div().id("settings.customize.discovery.refreshHeading").role(Role::Heading)
                .child(format!("Review session refresh · {}", row.name)))
            .child("Send this session’s refresh token, public client ID, resource and existing scopes once to the HTTPS token endpoint below. The provider must preserve those scopes.")
            .child(div().id(("settings.customize.discovery.refreshAddress", index))
                .p_2().border_1().border_color(cx.theme().border).overflow_scroll()
                .child(div().id("settings.customize.discovery.refreshText").role(Role::Label)
                    .aria_label("Token endpoint").aria_value(review.endpoint.clone())
                    .whitespace_nowrap().child(review.endpoint.clone())))
            .child("Sending this request consumes the previous sign-in even if the response is lost. The refreshed sign-in stays in memory unless you separately choose Save & close. The one-hour limit still starts at the original login. No automatic refresh or retry.")
            .child(Button::new("settings.customize.discovery.confirmRefresh").label("Refresh session once")
                .on_activate(busy, cx.listener(move |view, _, w, cx| {
                    view.discovery_action(&stamp, Some(&shown), Action::ConfirmRefresh(index), w, cx)
                })))
    }
}
