use super::*;
use crate::muse_image_picker::{FilePoll, MuseImagePicker};
use musebench_platform::windows_services::VerifiedMuseExecutable;
use std::sync::atomic::{AtomicBool, Ordering};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, IsWindow}};

fn window_id(window: &Window) -> Option<isize> {
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
    Some(handle.hwnd.get())
}

fn live_window(window: isize) -> bool {
    let hwnd = HWND(window as _);
    let mut pid = 0;
    unsafe { IsWindow(Some(hwnd)).as_bool() && GetWindowThreadProcessId(hwnd, Some(&mut pid)) != 0
        && pid == std::process::id() }
}

fn interactive(window: &Window, owner: isize) -> bool {
    window_id(window) == Some(owner) && live_window(owner) && window.is_visible() && window.is_window_active()
        && unsafe { GetForegroundWindow() } == HWND(owner as _) && !shortcuts::native_composition()
}

pub(super) fn admitted(row: &ServerRow, login: bool) -> bool {
    if !row.supported || row.conflicted || !row.approved { return false; }
    let Some(draft) = row.details.as_ref().filter(|draft| name_of(draft) == row.name && displayable(draft)) else { return false };
    let Ok(ServerDraft::Https { name, url }) = draft.validated() else { return false };
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 || !bytes[0].is_ascii_alphanumeric()
        || !bytes.iter().all(|b| b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'-')) { return false; }
    let Ok(parsed) = url::Url::parse(&url) else { return false };
    if parsed.domain().is_none_or(|host| !host.contains('.')) || parsed.port().is_some() { return false; }
    !login || !matches!(url.as_str(), "https://developers.openai.com/mcp"
        | "https://docs.mcp.cloudflare.com/mcp" | "https://learn.microsoft.com/api/mcp")
}

#[derive(Clone)]
struct Intent {
    binding: Binding,
    stamp: Arc<()>,
    row: ServerRow,
    login: bool,
    attempt: u64,
    window: isize,
    expires: Instant,
}

impl Intent {
    fn current(&self, v: &OrdinaryStartupView) -> bool {
        cfg!(feature = "standalone") && Instant::now() < self.expires
            && v.customize.servers.review.as_ref().is_some_and(|review| review.auth_expires_at() == self.expires)
            && v.customize.attempt == self.attempt
            && Binding::current(v).as_ref() == Some(&self.binding)
            && v.customize.servers.binding.as_ref() == Some(&self.binding)
            && Arc::ptr_eq(&v.customize.servers.stamp, &self.stamp)
            && v.customize.servers.selected() == Some(&self.row)
            && v.customize.servers.form.is_none()
            && v.customize.servers.recipe.is_none()
            && v.customize.servers.request.is_none()
            && !v.customize.mcp_auth_uncertain.contains(&self.row.name)
            && v.customize.owner.as_ref().is_some_and(|(target, _)| target == &self.binding.selection)
            && admitted(&self.row, self.login)
    }
}

pub(super) struct Proposal {
    intent: Intent,
    selection: String,
    image: VerifiedMuseExecutable,
    picker: MuseImagePicker,
}

impl Proposal {
    fn current(&self, v: &OrdinaryStartupView) -> bool {
        self.intent.current(v) && self.image.is_current_for(&self.selection)
    }
}

pub(super) struct Operation {
    attempt: u64,
    live: Arc<AtomicBool>,
}

impl Drop for Operation {
    fn drop(&mut self) { self.live.store(false, Ordering::Release); }
}

impl OrdinaryStartupView {
    pub(super) fn begin_configured_mcp_auth(
        &mut self, binding: Binding, login: bool, w: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(window) = window_id(w) else { return };
        if !cfg!(feature = "standalone") || self.busy() || !interactive(w, window)
            || self.customize.servers.auth.is_some()
            || self.customize.servers.auth_run.is_some() || self.saved.profile.revalidate().is_err()
        {
            return;
        }
        let Some(expires) = self.customize.servers.review.as_ref().map(|review| review.auth_expires_at()) else { return };
        if Instant::now() >= expires {
            self.customize.notice = "The configured server review expired. Refresh the server list before choosing Muse CLI.".into();
            cx.notify();
            return;
        }
        let Some(row) = self.customize.servers.selected().cloned() else { return };
        if !admitted(&row, login) || self.customize.mcp_auth_uncertain.contains(&row.name) { return; }
        let Some(attempt) = self.customize.attempt.checked_add(1) else { return };
        let selection = format!("{}-configured-mcp-auth-{attempt}", binding.generation);
        let Ok(mut picker) = MuseImagePicker::begin(&selection, w, cx) else {
            self.customize.notice = "Windows could not open the Muse CLI picker.".into();
            cx.notify();
            return;
        };
        let intent = Intent { binding, stamp: self.customize.servers.stamp.clone(), row, login, attempt, window, expires };
        self.customize.attempt = attempt;
        self.customize.pending = true;
        self.customize.notice = "Choose the original Muse CLI executable. Final sign-in or sign-out confirmation follows.".into();
        cx.spawn_in(w, async move |view, cx| {
            let image = loop {
                cx.background_executor().timer(Duration::from_millis(40)).await;
                let Ok(result) = view.update_in(cx, |v, w, cx| {
                    let current = v.customize.pending && intent.current(v) && window_id(w) == Some(intent.window) && live_window(intent.window);
                    let result = picker.poll(current, w, cx);
                    if !current || matches!(result, FilePoll::Failed | FilePoll::Cancelled) {
                        if v.customize.attempt == attempt {
                            v.customize.pending = false;
                            v.customize.notice = if current && matches!(result, FilePoll::Failed) {
                                picker.failure_notice()
                            } else {
                                "CLI selection closed. No OAuth command was submitted."
                            }.into();
                            cx.notify();
                        }
                        return FilePoll::Cancelled;
                    }
                    result
                }) else { return };
                match result {
                    FilePoll::Ready(image) => break image,
                    FilePoll::Waiting | FilePoll::Verifying => continue,
                    _ => return,
                }
            };
            let _ = view.update_in(cx, |v, _, cx| {
                if v.customize.attempt != attempt || !v.customize.pending { return; }
                v.customize.pending = false;
                let proposal = Proposal { intent, selection, image, picker };
                if proposal.current(v) {
                    v.customize.servers.auth = Some(Box::new(proposal));
                    v.customize.notice = "Muse CLI verified. Review this exact configured server and confirm the OAuth command.".into();
                } else {
                    v.customize.notice = "The server review or CLI selection changed. Inspect the server again.".into();
                }
                cx.notify();
            });
            // Repaint an idle confirmation when the original server review expires.
            cx.background_executor().timer(expires.saturating_duration_since(Instant::now())).await;
            let _ = view.update_in(cx, |v, _, cx| {
                if v.customize.servers.auth.as_ref().is_some_and(|p| p.intent.attempt == attempt) {
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn configured_mcp_auth_review(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_2().min_w_0();
        let Some(proposal) = &self.customize.servers.auth else { return panel };
        let attempt = proposal.intent.attempt;
        let cancel = Button::new(SharedString::from(format!("settings.customize.mcp.auth.{attempt}.cancel"))).label("Cancel")
            .on_activate(busy, cx.listener(move |v, _, _, cx| {
                if !v.busy() && v.customize.servers.auth.as_ref().is_some_and(|p| p.intent.attempt == attempt) {
                    v.customize.servers.auth = None;
                    v.customize.servers.changed();
                    v.customize.notice = "OAuth review cancelled. No CLI command was submitted.".into();
                    cx.notify();
                }
            }));
        if !proposal.current(self) {
            return panel.child("This review or executable selection expired. Cancel and inspect the server again.").child(cancel);
        }
        let row = &proposal.intent.row;
        let Some(ServerDraft::Https { url, .. }) = &row.details else { return panel.child(cancel) };
        let (title, verb, effect) = if proposal.intent.login {
            ("Review server sign-in", "login", "Muse CLI may open the server's OAuth sign-in in your browser. Review the provider's permissions there.")
        } else {
            ("Review server sign-out", "logout", "Remove this named server's locally saved OAuth credentials from the official Muse CLI.")
        };
        let command = format!("muse mcp {verb} \"{}\"", row.name);
        panel = panel.child(div().id("ordinary.mcp.oauth.review.heading").role(Role::Heading).child(title))
            .child(format!("Server: {}", row.name))
            .child(url.clone())
            .child(format!("Reviewed configuration · SHA-256 {}", row.revision))
            .child(format!("Verified Muse CLI {}", proposal.image.cli_version()))
            .child(div().id("settings.customize.mcp.auth.command").role(Role::Label)
                .aria_value(command.clone()).child(command))
            .child(effect)
            .child("The CLI command applies to this profile. A successful exit does not prove the server's current sign-in state. Allow up to three minutes. Check connected tool servers afterward.")
            .child(cancel)
            .child(Button::new(SharedString::from(format!("settings.customize.mcp.auth.{attempt}.confirm")))
                .label(if proposal.intent.login { "Confirm sign-in with Muse CLI" } else { "Confirm sign-out with Muse CLI" })
                .on_activate(busy, cx.listener(move |v, _, w, cx| v.confirm_configured_mcp_auth(attempt, w, cx))));
        panel
    }

    fn confirm_configured_mcp_auth(&mut self, attempt: u64, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition()
            || self.saved.profile.revalidate().is_err()
        {
            return;
        }
        let Some(proposal) = &self.customize.servers.auth else { return };
        if proposal.intent.attempt != attempt || !interactive(w, proposal.intent.window) { return; }
        if !proposal.current(self) {
            self.customize.notice = "The server review or CLI selection expired or changed. Cancel and inspect again.".into();
            cx.notify();
            return;
        }
        let state = &mut self.customize;
        let Some(proposal) = state.servers.auth.take() else { return };
        let Proposal { intent, selection, image, picker } = *proposal;
        let Some((_, mut owner)) = state.owner.take() else { return };
        let Some(review) = state.servers.review.take() else { return };
        state.pending = true;
        let live = Arc::new(AtomicBool::new(true));
        state.servers.auth_run = Some(Operation { attempt, live: live.clone() });
        state.notice = "Waiting for the reviewed OAuth command. Finish any sign-in in the provider's browser page.".into();
        let name = intent.row.name.clone();
        let revision = intent.row.revision.clone();
        let login = intent.login;
        let window = intent.window;
        let until = Instant::now() + Duration::from_secs(180);
        let job = cx.background_executor().spawn(async move {
            let result = owner.configured_mcp_auth(review, &name, &revision, login, &image, &selection, until,
                || live.load(Ordering::Acquire) && live_window(window));
            let refreshed = if result.is_ok() { Some(owner.review_servers(Instant::now() + READ_BUDGET)) } else { None };
            (owner, result, refreshed)
        });
        cx.spawn(async move |view, cx| {
            let _lease = picker;
            let (owner, result, refreshed) = job.await;
            let _ = view.update(cx, |v, cx| {
                if matches!(result, Err(ColdComposerError::Unknown)) {
                    v.customize.mcp_auth_uncertain.insert(intent.row.name.clone());
                }
                if v.customize.attempt != attempt || !v.customize.servers.auth_run.as_ref().is_some_and(|run| run.attempt == attempt) {
                    return;
                }
                v.customize.pending = false;
                v.customize.servers.auth_run = None;
                cx.notify();
                if Binding::current(v).as_ref() != Some(&intent.binding)
                    || v.customize.servers.binding.as_ref() != Some(&intent.binding) { return; }
                let state = &mut v.customize;
                state.servers.changed();
                state.notice = match result {
                    Ok(()) => {
                        state.owner = Some((intent.binding.selection, owner));
                        let refresh_failed = refreshed.as_ref().is_some_and(|result| result.is_err());
                        let refreshed = refreshed.and_then(|result| result.ok());
                        state.servers.selected = refreshed.as_ref().and_then(|rows| rows.rows.iter().position(|row| row.name == intent.row.name));
                        state.servers.review = refreshed;
                        if refresh_failed {
                            "Muse CLI OAuth command completed, but the server list could not be refreshed. Inspect connected tool servers again before another action."
                        } else if intent.login {
                            "Muse CLI sign-in command completed. The reviewed settings are unchanged. Check connected tool servers for current OAuth status."
                        } else {
                            "Muse CLI sign-out command completed. The reviewed settings are unchanged. Check connected tool servers for current OAuth status."
                        }
                    }
                    Err(ColdComposerError::Unknown) => {
                        "The OAuth command's outcome is unconfirmed. Credentials may have changed. Check sign-in with the official CLI or connected tool servers before reopening the workspace. This server's OAuth actions are blocked for this workspace session."
                    }
                    Err(_) => "The CLI or reviewed server could not be verified. No OAuth command was submitted. Inspect again before another review.",
                }.into();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn configured_mcp_auth_running(&self, cx: &mut Context<Self>) -> Option<Div> {
        let run = self.customize.servers.auth_run.as_ref()?;
        let attempt = run.attempt;
        let stopping = !run.live.load(Ordering::Acquire);
        Some(div().flex().flex_col().gap_1()
            .child(Button::new(SharedString::from(format!("settings.customize.mcp.auth.{attempt}.stop")))
                .label(if stopping { "Waiting for CLI cleanup" } else { "Stop waiting for OAuth command" })
                .on_activate(stopping, cx.listener(move |v, _, _, cx| {
                    if let Some(run) = v.customize.servers.auth_run.as_ref().filter(|r| r.attempt == attempt) {
                        run.live.store(false, Ordering::Release);
                        v.customize.notice = "Stopping the CLI command. OAuth may already have changed; wait for cleanup and inspect its outcome.".into();
                        cx.notify();
                    }
                }))))
    }
}
