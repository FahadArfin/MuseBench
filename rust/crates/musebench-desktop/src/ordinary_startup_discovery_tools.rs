//! Discovery only offers a private request. Inspection and each local launch
//! or remote operation need separate foreground actions. No choice is saved.
use super::*;
use musebench_platform::process::{DiscoveryRequest, DiscoverySource};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

#[derive(Default)]
pub(super) struct DiscoveryTools {
    opt_in: bool,
    choice: Arc<()>,
    prior: Option<(Arc<InteractiveMspSession>, DiscoverySource)>,
    prompt: Option<Prompt>,
    notice: Option<&'static str>,
}

struct Prompt {
    id: u64,
    peer: Arc<InteractiveMspSession>,
    hwnd: isize,
    turn: String,
    request: Option<Arc<DiscoveryRequest>>,
    text: String,
    stage: Stage,
    _activation: Subscription,
}

enum Stage {
    Offered,
    Inspecting,
    Choose(Vec<DiscoverySource>, usize, bool),
    Confirm(DiscoverySource),
    Running(Stop),
}

struct Stop(Arc<AtomicBool>);
impl Drop for Stop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
enum Action {
    Decline,
    Inspect(usize),
    Choose(usize, usize),
    Confirm { send_token: bool },
}

fn foreground(w: &Window) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::GetForegroundWindow};
    if !w.is_window_active() || !w.is_visible() {
        return None;
    }
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw() else {
        return None;
    };
    let hwnd = handle.hwnd.get();
    (read_control::owned_visible(hwnd) && unsafe { GetForegroundWindow() == HWND(hwnd as _) })
        .then_some(hwnd)
}

// Keep the whole JSON request. Escape invisible formatting and directional
// characters using JSON escapes, preserving the exact string values. Reject
// requests we cannot display in full instead of offering truncated evidence.
fn request_text(request: &DiscoveryRequest) -> Option<String> {
    use std::fmt::Write;
    let action = request.action();
    let args = &action.args;
    let fields = args.as_object()?;
    if action.search {
        if fields.len() != 1 || args["query"].as_str()?.encode_utf16().count() > 200 {
            return None;
        }
    } else if fields.len() != 4
        || !args["arguments"].is_object()
        || args["tool"].as_str()?.is_empty()
        || args["sourceId"].as_str()?.is_empty()
        || args["catalogRevision"].as_str()?.is_empty()
        || serde_json::to_vec(&args["arguments"]).ok()?.len() > 65_536
    {
        return None;
    }
    let json = serde_json::to_string_pretty(args).ok()?;
    let mut text = String::new();
    for c in json.chars() {
        if (c.is_control() && c != '\n')
            || matches!(c,
            '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}')
        {
            write!(text, "\\u{:04x}", c as u32).ok()?;
        } else {
            text.push(c);
        }
        if text.len() > 131_072 {
            return None;
        }
    }
    Some(text)
}

fn matches_turn(owner: &Owners, request: &DiscoveryRequest) -> bool {
    let opened = owner.peer.opened();
    !owner.needs_recovery
        && owner.peer.terminal().is_none()
        && opened.verified_binding()
        && owner.peer.discovery_enabled()
        && request.project() == opened.project
        && request.task() == opened.task
        && request.session_id() == opened.session_id
        && owner.owned_turn.as_deref() == Some(request.turn_id())
        && request.current()
}

// Treat sign-in metadata as untrusted display text. Require the same visible
// URL and scope characters accepted by the public-client flow. No truncation.
fn reviewable_sign_in(source: &DiscoverySource) -> bool {
    let scopes = source.signed_in_scopes();
    let Some(issuer) = source.signed_in_issuer() else {
        return scopes.is_empty();
    };
    source.endpoint.is_some()
        && issuer.len() <= 16_384
        && issuer.starts_with("https://")
        && issuer.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
        && url::Url::parse(issuer).is_ok_and(|url| {
            url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
        })
        && scopes.len() <= 256
        && scopes.iter().all(|s| {
            (1..=200).contains(&s.len())
                && s.bytes().all(|b| matches!(b, 0x21 | 0x23..=0x5b | 0x5d..=0x7e))
        })
}

// Only display an unambiguous transport. Never infer the destination from
// model arguments or supply a URL from the UI to the transport.
fn reviewable(source: &DiscoverySource) -> bool {
    if !reviewable_sign_in(source) {
        return false;
    }
    match source.endpoint.as_deref() {
        Some(endpoint) => {
            source.command.is_empty()
                && source.cwd.is_empty()
                && source.sha256.is_empty()
                && endpoint.len() <= 2000
                && endpoint.bytes().all(|byte| byte.is_ascii_graphic())
                && !endpoint.contains(['@', '\\'])
                && url::Url::parse(endpoint).is_ok_and(|url| {
                    url.scheme() == "https"
                        && url.has_host()
                        && url.username().is_empty()
                        && url.password().is_none()
                        && url.query().is_none()
                        && url.fragment().is_none()
                })
        }
        None => {
            !source.command.is_empty()
                && !source.cwd.is_empty()
                && source.sha256.len() == 64
                && source.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        }
    }
}

fn same_destination(prior: &DiscoverySource, source: &DiscoverySource) -> bool {
    prior.name == source.name
        && prior.endpoint == source.endpoint
        && prior.signed_in_issuer() == source.signed_in_issuer()
        && prior.signed_in_scopes() == source.signed_in_scopes()
        && prior.command == source.command
        && prior.cwd == source.cwd
        && prior.sha256 == source.sha256
}

impl Prompt {
    fn current(&self, owner: &Owners) -> bool {
        Arc::ptr_eq(&self.peer, &owner.peer)
            && !owner.needs_recovery
            && owner.peer.discovery_enabled()
            && owner.peer.terminal().is_none()
            && owner.owned_turn.as_deref() == Some(self.turn.as_str())
            && match &self.request {
                Some(request) => matches_turn(owner, request),
                None => matches!(self.stage, Stage::Running(_)),
            }
    }
}

impl DiscoveryTools {
    pub(super) fn pending(&self) -> bool {
        self.prompt.is_some()
    }
    pub(super) fn awaiting_review(&self) -> bool {
        self.prompt.as_ref().is_some_and(|p| p.request.is_some())
    }
    pub(super) fn revoke(&mut self) {
        // Request::drop declines an unanswered request. A running operation
        // instead receives its cancellation flag via Stop::drop.
        if let Some(prompt) = self.prompt.take() {
            self.notice = Some(if matches!(prompt.stage, Stage::Running(_)) {
                "Cancellation requested. Data may already have been sent or changes made."
            } else {
                "Discovery request declined."
            });
        }
    }
    pub(super) fn clear_choice(&mut self) {
        self.opt_in = false;
        self.choice = Arc::new(());
    }
    pub(super) fn take_choice(&mut self) -> bool {
        let enabled = self.opt_in;
        self.clear_choice();
        enabled
    }
    fn prior_for(&self, peer: &Arc<InteractiveMspSession>) -> Option<&DiscoverySource> {
        self.prior
            .as_ref()
            .filter(|(bound, _)| Arc::ptr_eq(bound, peer))
            .map(|(_, source)| source)
    }
}

impl Live {
    pub(super) fn stop_discovery(&mut self) {
        self.discovery.revoke();
        self.discovery.prior = None;
        if let Some(owner) = &self.owners {
            if owner.peer.discovery_enabled() {
                owner.peer.disable_discovery();
            }
        }
    }
}

impl OrdinaryStartupView {
    pub(super) fn discovery_connection_choice(
        &self,
        row: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.local_cli.live.discovery;
        let enabled = state.opt_in;
        let choice = state.choice.clone();
        let target = self.cli_target();
        row.child(Button::new("ordinary.saved.cli.discovery.enable")
            .label(if enabled { "Turn off discovery requests" } else { "Allow discovery requests" })
            .on_activate(disabled || target.is_none(), cx.listener(move |v, _, w, cx| {
                let Some(owner) = target.as_ref() else { return };
                let live = &v.local_cli.live;
                if foreground(w).is_none() || shortcuts::native_composition()
                    || v.busy() || v.closing || v.opening || v.cli_target().as_ref() != Some(owner)
                    || v.local_cli.review.as_ref() != Some(&(owner.clone(), Check::Connect))
                    || !Arc::ptr_eq(&choice, &live.discovery.choice) || live.extensions_blocked
                    || !live.review.as_ref().is_some_and(|r| r.can_review_extensions()
                        && r.saved_session_id().is_none() && !r.can_recover_saved_msp())
                {
                    return;
                }
                let state = &mut v.local_cli.live.discovery;
                state.opt_in = !enabled;
                state.choice = Arc::new(());
                cx.notify();
            })))
            .child(if enabled {
                "Discovery requests are on for this connection only. Each search or call needs your approval to launch a local program or contact an HTTPS endpoint. Searches share matching tool schemas with the model."
            } else {
                "Discovery requests are off. Enabling requests lets Muse ask you to review local or HTTPS sources. You still decide whether to run a program or contact a server."
            })
            .child("HTTPS requests are anonymous by default. In Customize, you can sign in for this chat on an eligible endpoint using a manually registered public client.")
    }

    pub(super) fn discovery_session_controls(&self, cx: &mut Context<Self>) -> Option<Div> {
        let live = &self.local_cli.live;
        let peer = &live.owners.as_ref()?.peer;
        if !peer.discovery_enabled() {
            return None;
        }
        let peer = peer.clone();
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_1()
            .child("Discovery requests are on for this connection. Each search or call needs approval.")
            .child(
                Button::new("ordinary.saved.cli.discovery.stop")
                    .label("Turn off discovery requests")
                    .on_activate(
                        false,
                        cx.listener(move |v, _, _, cx| {
                            if v.local_cli
                                .live
                                .owners
                                .as_ref()
                                .is_some_and(|o| Arc::ptr_eq(&o.peer, &peer))
                            {
                                v.local_cli.live.stop_discovery();
                                v.local_cli.notice =
                                    "Discovery requests are off for this connection.".into();
                                cx.notify();
                            }
                        }),
                    ),
            );
        if let Some(text) = live.discovery.notice {
            panel = panel.child(
                div()
                    .id("ordinary.saved.cli.discovery.status")
                    .role(Role::Status)
                    .child(text),
            );
        }
        Some(panel)
    }

    fn discovery_available(&self, attempt: u64) -> bool {
        cfg!(feature = "standalone")
            && self.tool_review_available(attempt)
            && !self.local_cli.live.images.pending()
            && !self.local_cli.live.desktop.pending()
            && self.local_cli.live.mobile_stop.is_none()
            && !self.plan.open()
            && !self.workspace_tools_open()
            && !self.context_review_open()
            && !self.organizing()
            && self.feedback.is_none()
            && !self.project_preview.active()
    }

    pub(super) fn poll_discovery(
        &mut self,
        attempt: u64,
        keep: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hwnd = (keep && self.discovery_available(attempt))
            .then(|| foreground(w))
            .flatten();
        let Some(cli) = self.connection_runtime_mut(attempt) else {
            return;
        };
        let live = &mut cli.live;
        let Some(owner) = &live.owners else { return };
        let state = &mut live.discovery;
        if !keep || !owner.peer.discovery_enabled() {
            let changed = state.pending();
            state.revoke();
            state.prior = None;
            if changed {
                cx.notify();
            }
            return;
        }
        if state
            .prompt
            .as_ref()
            .is_some_and(|p| Some(p.hwnd) != hwnd || !p.current(owner))
        {
            state.revoke();
            cx.notify();
        }
        // Execution replies on the worker. Leave the next foreground ticket
        // queued until the returned catalog is bound on the UI thread.
        if state.pending() {
            return;
        }
        // Drain parked or ineligible requests now. They must not be replayed
        // after navigation, a turn change or restoring the foreground window.
        let Some(request) = owner.peer.take_discovery_request() else {
            return;
        };
        let Some(hwnd) = hwnd else { return };
        if !matches_turn(owner, &request) {
            return;
        }
        if !request.action().search && state.prior_for(&owner.peer).is_none() {
            state.notice =
                Some("Approve a search on this connection before reviewing a tool call.");
            cx.notify();
            return;
        }
        let Some(text) = request_text(&request) else {
            state.notice = Some(
                "Discovery request declined because the complete request could not be displayed.",
            );
            cx.notify();
            return;
        };
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let activation = cx.observe_window_activation(w, move |view, w, cx| {
            if foreground(w) == Some(hwnd) {
                return;
            }
            if let Some(cli) = view.connection_runtime_mut(attempt) {
                if cli
                    .live
                    .discovery
                    .prompt
                    .as_ref()
                    .is_some_and(|p| p.id == id)
                {
                    cli.live.discovery.revoke();
                    cx.notify();
                }
            }
        });
        state.notice = None;
        state.prompt = Some(Prompt {
            id,
            peer: owner.peer.clone(),
            hwnd,
            turn: request.turn_id().to_owned(),
            request: Some(Arc::new(request)),
            text,
            stage: Stage::Offered,
            _activation: activation,
        });
        self.app_control.suspend_document_frame();
        cx.notify();
    }

    fn discovery_current(&self, attempt: u64, id: u64, w: &Window) -> bool {
        let live = &self.local_cli.live;
        self.discovery_available(attempt)
            && live.discovery.prompt.as_ref().is_some_and(|p| {
                p.id == id
                    && foreground(w) == Some(p.hwnd)
                    && live.owners.as_ref().is_some_and(|owner| p.current(owner))
            })
    }

    fn discovery_action_once(
        &mut self,
        attempt: u64,
        id: u64,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.discovery_current(attempt, id, w);
        let Some(cli) = self.connection_runtime_mut(attempt) else {
            return;
        };
        let state = &mut cli.live.discovery;
        if !state.prompt.as_ref().is_some_and(|p| p.id == id) {
            return;
        }
        if !current || matches!(action, Action::Decline) {
            state.revoke();
            cx.notify();
            return;
        }
        if shortcuts::native_composition() {
            return;
        }
        let profile = self.saved.profile.clone();
        let state = &mut self.local_cli.live.discovery;
        let Some(prompt) = &mut state.prompt else {
            return;
        };
        let Some(request) = prompt.request.as_ref() else {
            return;
        };
        match action {
            Action::Inspect(offset) => {
                match &prompt.stage {
                    Stage::Offered if offset == 0 => {}
                    Stage::Choose(_, current, more)
                        if request.action().search
                            && ((*more && offset == current + 4)
                                || (*current >= 4 && offset == current - 4)) => {}
                    _ => return,
                }
                let prior = if request.action().search {
                    None
                } else {
                    let Some((peer, source)) = &state.prior else {
                        return;
                    };
                    if !Arc::ptr_eq(peer, &prompt.peer) {
                        return;
                    }
                    Some(source.clone())
                };
                let request = request.clone();
                let grant = self.discovery_grant.clone();
                prompt.stage = Stage::Inspecting;
                let job = cx.background_executor().spawn(async move {
                    request.review(
                        profile,
                        prior.as_ref(),
                        offset,
                        Instant::now() + Duration::from_secs(30),
                        grant.as_ref(),
                    )
                });
                cx.spawn_in(w, async move |view, cx| {
                    let result = job.await;
                    let _ = view.update_in(cx, |v, w, cx| {
                        let current = v.discovery_current(attempt, id, w);
                        let Some(cli) = v.connection_runtime_mut(attempt) else { return };
                        let state = &mut cli.live.discovery;
                        let Some(prompt) = state.prompt.as_mut().filter(|p| p.id == id) else { return };
                        if !current || !matches!(prompt.stage, Stage::Inspecting) {
                            state.revoke();
                        } else if let Ok((mut sources, more)) = result {
                            let search = prompt.request.as_ref().is_some_and(|r| r.action().search);
                            let valid = sources.iter().all(reviewable);
                            if valid && search && (more || offset>0 || !sources.is_empty()) && sources.len()<=4 {
                                prompt.stage = Stage::Choose(sources,offset,more);
                            } else if valid && !search && sources.len() == 1
                                && state.prior.as_ref().is_some_and(|(peer, prior)| {
                                    Arc::ptr_eq(peer, &prompt.peer) && same_destination(prior, &sources[0])
                                })
                            {
                                prompt.stage = Stage::Confirm(sources.remove(0));
                            } else {
                                state.revoke();
                                state.notice = Some("No eligible source matched this request. Review disabled profile servers in Customize.");
                            }
                        } else {
                            state.revoke();
                            state.notice = Some("This request expired or the source could not be verified. Inspection ended before launch or connection.");
                        }
                        cx.notify();
                    });
                }).detach();
            }
            Action::Choose(page, index) if request.action().search => {
                let Stage::Choose(sources, offset, _) = &prompt.stage else {
                    return;
                };
                if *offset != page {
                    return;
                }
                let Some(source) = sources.get(index) else {
                    return;
                };
                prompt.stage = Stage::Confirm(source.clone());
            }
            Action::Confirm { send_token } => {
                let Stage::Confirm(source) = &prompt.stage else {
                    return;
                };
                let signed_in = source.signed_in_issuer().is_some();
                // Never switch an outstanding confirmation between anonymous
                // and signed-in operation. The worker verifies the exact grant.
                if signed_in != send_token || (signed_in && !self.discovery_grant.as_ref()
                    .is_some_and(|grant| grant.active() && grant.name() == source.name.as_str()))
                {
                    state.revoke();
                    state.notice = Some("Sign-in changed or expired. Review it in Customize and request a new search.");
                    cx.notify();
                    return;
                }
                if !reviewable(source)
                    || request_text(request).as_deref() != Some(prompt.text.as_str())
                {
                    state.revoke();
                    cx.notify();
                    return;
                }
                let source = source.clone();
                let Some(request) = prompt.request.take().and_then(|r| Arc::try_unwrap(r).ok())
                else {
                    state.revoke();
                    cx.notify();
                    return;
                };
                // Consume this confirmation before starting the job. No retry,
                // alternate destination or editable arguments are available here.
                let cancel = Arc::new(AtomicBool::new(false));
                prompt.stage = Stage::Running(Stop(cancel.clone()));
                prompt.text = String::new();
                let job = cx
                    .background_executor()
                    .spawn(async move { request.execute(profile, source, &cancel) });
                cx.spawn_in(w, async move |view, cx| {
                    let result = job.await;
                    let _ = view.update_in(cx, |v, w, cx| {
                        let current = v.discovery_current(attempt, id, w);
                        let Some(cli) = v.connection_runtime_mut(attempt) else { return };
                        let state = &mut cli.live.discovery;
                        if !state.prompt.as_ref().is_some_and(|p| p.id == id) { return; }
                        if !current {
                            state.revoke();
                        } else if let Some(prompt) = state.prompt.take() {
                            match result {
                                Ok(source) => {
                                    state.prior = Some((prompt.peer, source));
                                    state.notice = Some("The request completed. Each new search or call needs a separate approval.");
                                }
                                Err("DISCOVERY_AUTHORIZATION") => state.notice = Some(if signed_in {
                                    "The endpoint rejected this chat’s authorization. Review sign-in in Customize before requesting a new search. MuseBench did not retry."
                                } else {
                                    "The endpoint requires authorization. No access token was sent. For an eligible endpoint, sign in under Customize using a manually registered public client, then request a new search."
                                }),
                                Err("DISCOVERY_REDIRECT") => state.notice = Some("The endpoint requested a redirect. MuseBench did not follow it. Review the configured HTTPS address."),
                                Err(_) => state.notice = Some("The result could not be verified. Data may have been sent or changes made. Check before requesting another operation."),
                            }
                        }
                        cx.notify();
                    });
                }).detach();
            }
            _ => return,
        }
        cx.notify();
    }

    pub(in crate::ordinary_startup_view) fn discovery_approval(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let attempt = self.local_cli.attempt;
        let live = &self.local_cli.live;
        let prompt = live.discovery.prompt.as_ref()?;
        if !self.discovery_available(attempt) || !prompt.current(live.owners.as_ref()?) {
            return None;
        }
        let id = prompt.id;
        let key =
            |part: &str| SharedString::from(format!("ordinary.saved.cli.discovery.{id}.{part}"));
        let button = |part: &str, label: &'static str, action: Action, cx: &mut Context<Self>| {
            Button::new(key(part)).label(label).on_activate(
                false,
                cx.listener(move |view, _, w, cx| {
                    view.discovery_action_once(attempt, id, action, w, cx);
                }),
            )
        };
        let panel = div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .p_2()
            .min_w_0()
            .border_1()
            .rounded_md()
            .border_color(cx.theme().border);
        if let Stage::Running(stop) = &prompt.stage {
            return Some(panel
                .child(div().id(key("running")).role(Role::Status)
                    .child(if stop.0.load(Ordering::Acquire) { "Canceling the approved request…" }
                        else { "Processing the approved discovery request. Canceling cannot undo changes." }))
                .child(button("cancel", "Cancel request", Action::Decline, cx)));
        }
        let request = prompt.request.as_ref()?;
        let search = request.action().search;
        let prior_remote = !search
            && live
                .discovery
                .prior_for(&prompt.peer)
                .is_some_and(|source| source.endpoint.is_some());
        let heading = if search {
            "Review a tool search"
        } else {
            "Review one tool call"
        };
        let mut actions = div().flex().flex_wrap().gap_2().child(button(
            "decline",
            "Decline",
            Action::Decline,
            cx,
        ));
        let evidence = |part: &str, label: &'static str, text: String| {
            div()
                .id(key(part))
                .role(Role::Group)
                .aria_label(label)
                .max_h(px(145.))
                .min_w_0()
                .overflow_scroll()
                .child(
                    div()
                        .id(key(&format!("{part}.text")))
                        .role(Role::Label)
                        .whitespace_nowrap()
                        .aria_value(text.clone())
                        .child(text),
                )
        };
        let mut body = div()
            .id(key(if matches!(prompt.stage, Stage::Confirm(_)) {
                "confirmation"
            } else {
                "body"
            }))
            .max_h(px(270.))
            .overflow_y_scroll()
            .min_w_0()
            .child(if search {
                "Untrusted search query from Muse"
            } else {
                "Untrusted request from Muse · exact tool and full JSON arguments"
            })
            .child(evidence(
                "request",
                "Exact request in JSON",
                prompt.text.clone(),
            ));
        match &prompt.stage {
            Stage::Offered => {
                body = body.child(if search {
                    "Inspect up to four approved, disabled sources at a time. MuseBench checks local executable fingerprints and saved HTTPS addresses. You choose one source to review."
                } else if prior_remote {
                    "Recheck the saved HTTPS endpoint from the approved search on this connection."
                } else {
                    "Recheck the local executable fingerprint from the approved search on this connection."
                }).child("Inspection runs no programs and contacts no servers.");
                actions = actions.child(button(
                    "inspect",
                    if search {
                        "Inspect eligible sources"
                    } else if prior_remote {
                        "Inspect the HTTPS endpoint"
                    } else {
                        "Inspect the local program"
                    },
                    Action::Inspect(0),
                    cx,
                ));
            }
            Stage::Inspecting => {
                body = body.child("Checking saved source details locally…");
            }
            Stage::Choose(sources, offset, more) => {
                if *offset > 0 {
                    body = body.child(button(
                        &format!("previous.{offset}"),
                        "Inspect previous four",
                        Action::Inspect(offset - 4),
                        cx,
                    ));
                }
                if *more {
                    body = body.child(button(
                        &format!("next.{offset}"),
                        "Inspect next four",
                        Action::Inspect(offset + 4),
                        cx,
                    ));
                }
                if sources.is_empty() {
                    body = body.child("No eligible sources in this group.");
                } else {
                    body = body.child("Choose one source for this search. You will review the destination before approving any activity.");
                }
                for (index, source) in sources.iter().enumerate() {
                    let remote = source.endpoint.is_some();
                    body = body.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_2()
                            .child(image_tools::visible(&source.name))
                            .child(if source.signed_in_issuer().is_some() {
                                "Remote HTTPS · signed in for this chat"
                            } else if remote {
                                "Remote HTTPS · anonymous"
                            } else {
                                "Local program"
                            })
                            .child(button(
                                &format!("choose.{offset}.{index}"),
                                if remote {
                                    "Review HTTPS endpoint"
                                } else {
                                    "Review local program"
                                },
                                Action::Choose(*offset, index),
                                cx,
                            )),
                    );
                }
            }
            Stage::Confirm(source) => {
                let label = if let Some(endpoint) = &source.endpoint {
                    let details = format!(
                        "Source · {}\nHTTPS endpoint · {endpoint}\nLanguage and cache headers · {}",
                        image_tools::visible(&source.name), source.reviewed_headers()
                    );
                    body = body
                        .child(evidence("endpoint", "Exact remote HTTPS endpoint and request preferences", details))
                        .child(if search {
                            "MuseBench will contact this endpoint for its tool list and filter the list locally. The server can log the connection. It receives no search query."
                        } else {
                            "MuseBench will check this endpoint’s tool list again, then send the tool name and the full displayed arguments once. Check for secrets in the arguments. The server may store that data or make external changes. The model receives the result."
                        });
                    body = body.child("If the initial connection returns 404 or 405, MuseBench can open a legacy event stream here and send requests to a session path chosen by the server on this same HTTPS origin. The tool call itself is never retried.");
                    if let Some(issuer) = source.signed_in_issuer() {
                        let scopes = source.signed_in_scopes();
                        let scope_text = if scopes.is_empty() {
                            "No explicit scopes listed.".to_owned()
                        } else {
                            scopes.iter().enumerate()
                                .map(|(i, s)| format!("Scope {} · {s}", i + 1))
                                .collect::<Vec<_>>().join("\n")
                        };
                        body = body
                            .child("Signed in for this chat. Each HTTPS request for this operation will send the access token in the Authorization header using the Bearer scheme.")
                            .child(evidence("issuer", "Exact token issuer", format!("Issuer · {issuer}")))
                            .child(evidence("scopes", "Access token scopes", scope_text))
                            .child("The endpoint above and any legacy session path on its HTTPS origin receive the token. MuseBench will not follow redirects.");
                        if search {
                            "Send token and share matching schemas"
                        } else {
                            "Send token and arguments to call this tool once"
                        }
                    } else if search {
                        body = body.child("Anonymous request. MuseBench sends no access token and will not follow redirects. Sign-in for eligible public clients is available under Customize.");
                        "Contact endpoint and share matching schemas"
                    } else {
                        body = body.child("Anonymous request. MuseBench sends no access token and will not follow redirects.");
                        "Send arguments and call this tool once"
                    }
                } else {
                    let details = format!(
                        "Source · {}\nExecutable · {}\nProgram arguments in order\n{:#?}\nEnvironment options\n{:#?}\nWorking folder · {}\nSHA-256 · {}",
                        image_tools::visible(&source.name),
                        image_tools::visible(&source.command),
                        source.program_startup().arguments(),
                        source.program_startup().environment(),
                        image_tools::visible(&source.cwd),
                        source.sha256
                    );
                    body = body
                        .child(evidence("source", "Local program, startup arguments, environment options, working folder and SHA-256", details))
                        .child(if search {
                            "MuseBench will start the program to list its tools and filter the list locally. The program receives no search query."
                        } else {
                            "MuseBench will start the program to list tools again, pass the displayed arguments to the named tool once and share its result with the model. It can change data or perform external actions."
                        })
                        .child("The program starts once with the listed startup arguments and environment options. The executable fingerprint does not cover any scripts or files named in those arguments. Your private CLI home may contain saved credentials.")
                        .child("There is no sandbox. The program has your full Windows account and network access. Even listing tools can have arbitrary effects, including reading personal files, changing data or sending it elsewhere.");
                    if search {
                        "Launch once and share matching schemas"
                    } else {
                        "Launch once and call this tool"
                    }
                };
                if search {
                    body = body.child("A successful search shares matching tool schemas with the model and replaces the previous source for this connection. Every call needs separate approval.");
                }
                // Keep approval after the destination and warning. Decline is always visible.
                body = body.child(button("confirm", label, Action::Confirm {
                    send_token: source.signed_in_issuer().is_some(),
                }, cx));
            }
            Stage::Running(_) => return None,
        }
        Some(
            panel
                .child(div().id(key("title")).role(Role::Heading).child(heading))
                .child(body)
                .child(actions),
        )
    }
}
