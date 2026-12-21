fn changes_desktop(action: &Action) -> bool {
    needs_observation(action) || matches!(action, Action::Focus { .. } | Action::Launch {..})
}

fn needs_observation(action: &Action) -> bool {
    matches!(action, Action::Invoke {..} | Action::Key {..} | Action::Type {..}
        | Action::Point {..} | Action::Scroll {..} | Action::Drag {..})
}

impl DesktopTools {
    fn permits(&self, action: &Action) -> bool {
        match action {
            Action::Launch {..} => self.allow_launch,
            Action::Focus { .. } => self.allow_focus,
            Action::Invoke { .. } => self.allow_focus && self.allow_buttons,
            Action::Type {..} | Action::Key {..} => self.allow_focus && self.allow_input,
            Action::Point {..} | Action::Scroll {..} | Action::Drag {..} => self.allow_focus && self.allow_pointer,
            _ => true,
        }
    }
}

impl OrdinaryStartupView {
    fn desktop_action_choices(&self, heading: Div, attempt: u64, serial: u64, cx: &mut Context<Self>) -> Div {
        let tools = &self.local_cli.live.desktop;
        let (focus, buttons) = (tools.allow_focus, tools.allow_buttons);
        let launch = tools.allow_launch;
        let heading = heading.child(Button::new("ordinary.saved.cli.desktop.launch")
            .label(if launch { "Disable launch requests" } else { "Allow registered app launch requests" })
            .on_activate(false, cx.listener(move |v, _, w, cx| {
                if !v.tool_review_available(attempt) || !w.is_window_active() || !w.is_visible() { return; }
                let a = &mut v.local_cli.live.desktop;
                if !a.connected || a.stopped || a.pending() || a.serial != serial || a.allow_launch != launch { return; }
                a.allow_launch = !launch;
                a.directory = Directory::default();
                cx.notify();
            })));
        let mut heading = heading.child(Button::new("ordinary.saved.cli.desktop.focus")
            .label(if focus { "Disable focus and all input requests" } else { "Allow focus requests" })
            .on_activate(false, cx.listener(move |v, _, w, cx| {
                if !v.tool_review_available(attempt) || !w.is_window_active() || !w.is_visible() { return; }
                let a = &mut v.local_cli.live.desktop;
                if !a.connected || a.stopped || a.pending() || a.serial != serial || a.allow_focus != focus { return; }
                a.allow_focus = !focus;
                a.allow_buttons = false;
                a.allow_input = false;
                a.allow_pointer = false;
                a.directory.observation = None;
                cx.notify();
            })));
        if focus {
            heading = heading.child(Button::new("ordinary.saved.cli.desktop.invoke")
                .label(if buttons { "Disable button requests" } else { "Allow button requests" })
                .on_activate(false, cx.listener(move |v, _, w, cx| {
                    if !v.tool_review_available(attempt) || !w.is_window_active() || !w.is_visible() { return; }
                    let a = &mut v.local_cli.live.desktop;
                    if !a.connected || a.stopped || a.pending() || a.serial != serial || !a.allow_focus
                        || a.allow_buttons != buttons { return; }
                    a.allow_buttons = !buttons;
                    a.directory.observation = None;
                    cx.notify();
                }))).child(if buttons {
                    "Inspect controls again. Each press requires approval and switches to that window."
                } else {
                    "Switching windows requires your approval each time."
                });
            for (pointer, enabled) in [(false, tools.allow_input), (true, tools.allow_pointer)] {
                let label = match (pointer, enabled) {
                    (true, false) => "Allow click, drag and scroll requests",
                    (true, true) => "Disable pointer requests",
                    (false, false) => "Allow field replacement and key requests",
                    (false, true) => "Disable field and key requests",
                };
                heading = heading.child(Button::new(if pointer { "ordinary.saved.cli.desktop.pointer" }
                    else { "ordinary.saved.cli.desktop.input" }).label(label)
                    .on_activate(false, cx.listener(move |v, _, w, cx| {
                        if !v.tool_review_available(attempt) || !w.is_window_active() || !w.is_visible() { return; }
                        let a = &mut v.local_cli.live.desktop;
                        if !a.connected || a.stopped || a.pending() || a.serial != serial || !a.allow_focus { return; }
                        let choice = if pointer { &mut a.allow_pointer } else { &mut a.allow_input };
                        if *choice != enabled { return; }
                        *choice = !enabled;
                        a.directory.observation = None;
                        cx.notify();
                    })));
            }
            if tools.allow_input || tools.allow_pointer {
                heading = heading.child("Each action needs a fresh inspection or screenshot and your approval. Ctrl+Alt+Esc stops the request.");
            }
        }
        heading
    }

    fn approve_desktop_action(&mut self, attempt: u64, serial: u64, w: &mut Window, cx: &mut Context<Self>) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if !self.assist_current(attempt, serial) || !w.is_visible() || !w.is_window_active() { return; }
        let Ok(RawWindowHandle::Win32(handle)) = HasWindowHandle::window_handle(w).map(|h| h.as_raw()) else { return };
        let foreground = handle.hwnd.get();
        let assist = &mut self.local_cli.live.desktop;
        if assist.review.as_ref().is_none_or(|r| !assist.permits(r.request.action())) { return; }
        let Some(review) = &mut assist.review else { return };
        if review.preparing || review.sending || !review.registered.load(Ordering::Acquire) { return; }
        let Some(preview) = review.preview.take() else { return };
        let request = review.request.clone();
        let ticket = review.live.clone();
        let stop = review.registered.clone();
        review.sending = true;
        let until = Instant::now() + Duration::from_secs(6);
        let job = cx.background_executor().spawn(async move {
            dispatch_once(preview, request, foreground, ticket, stop, until)
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |v, w, cx| {
                if v.local_cli.attempt != attempt || v.local_cli.live.desktop.serial != serial { return; }
                // The reviewed operation intentionally moves the focus. An
                // unrelated window or a different chat never gets the receipt.
                let current = w.is_visible() && v.assist_current(attempt, serial);
                let a = &mut v.local_cli.live.desktop;
                let Some(review) = a.review.take() else { return };
                let still_live = review.live.swap(false, Ordering::AcqRel);
                let request = review.request.clone();
                drop(review);
                match (result, Arc::try_unwrap(request)) {
                    (Ok((directory, value)), Ok(request)) if current && still_live && request.current() => {
                        let invoked = needs_observation(request.action());
                        let launched = matches!(request.action(), Action::Launch {..});
                        a.directory = directory;
                        request.respond(Ok(value));
                        v.status = if launched {
                            "Windows accepted the start request. Check the program before continuing."
                        } else if invoked {
                            "Windows accepted the request. Check the result in the app."
                        } else { "Windows confirmed the selected window has focus." }.into();
                    }
                    _ => {
                        a.stop();
                        v.status = "Desktop Assist stopped. The action could not be confirmed. Check the app. Do not repeat the action.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

fn dispatch_once(
    preview: Prepared, request: Arc<Request>, foreground: isize,
    ticket: Arc<AtomicBool>, registered: Arc<AtomicBool>, deadline: Instant,
) -> Read<(Directory, Value)> {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow}};
    if !preview.valid_for(&request, &ticket) { return Err(EXPIRED); }
    if let Action::Launch {app} = request.action() {
        let target = preview.directory.app(app)?;
        let deadline = deadline.min(preview.directory.expires.ok_or(EXPIRED)?);
        let approving = || ticket.load(Ordering::Acquire) && registered.load(Ordering::Acquire)
            && Instant::now() < deadline && request.current()
            && unsafe { GetForegroundWindow() }.0 as isize == foreground
            && preview.policy.permits_review();
        if !approving() || !target.launchable() || !target.current() || !approving()
            || !request.mark_dispatch() { return Err(EXPIRED); }
        let pid = target.launch(&approving)?;
        if pid == 0 { return Err(EXPIRED); }
        return Ok((Directory::default(), json!({"opened":true,"pid":pid})));
    }
    let id = match request.action() {
        Action::Focus {window, ..} | Action::Invoke {window, ..}
        | Action::Type {window, ..} | Action::Key {window, ..}
        | Action::Point {window, ..} | Action::Drag {window, ..} | Action::Scroll {window, ..} => window.clone(),
        _ => return Err(STOPPED),
    };
    let Prepared { mut directory, policy, value, .. } = preview;
    let selected = directory.window(&id)?.target.clone();
    let button = match request.action() {
        Action::Invoke { observation, reference, .. } | Action::Type { observation, reference, .. }
        | Action::Key { observation, reference, .. } => Some(directory.button(&id, observation, reference)?.clone()),
        _ => None,
    };
    let frame = match request.action() {
        Action::Point {observation,..} | Action::Scroll {observation,..} | Action::Drag {observation,..} =>
            Some(directory.frame(&id, observation)?.clone()),
        _ => None,
    };
    let mut deadline = deadline.min(directory.expires.ok_or(EXPIRED)?);
    if needs_observation(request.action()) {
        deadline = deadline.min(directory.observation.as_ref().ok_or(EXPIRED)?.expires);
    }
    // Any attempt consumes all observed control and coordinate references.
    directory.observation = None;
    let active = move || ticket.load(Ordering::Acquire) && registered.load(Ordering::Acquire)
        && Instant::now() < deadline;
    let target = HWND(selected.hwnd as *mut _);
    if !active() || !request.current() || !policy.permits_review() || !selected.current_if(&active)
        || unsafe { GetForegroundWindow() }.0 as isize != foreground || !active() || !request.mark_dispatch()
    { return Err(EXPIRED); }
    // Windows enforces foreground ownership. Never synthesize a shortcut,
    // attach another input queue, restore a hidden app or retry a focus change.
    if !unsafe { SetForegroundWindow(target) }.as_bool() || unsafe { GetForegroundWindow() } != target
        || !active() || !request.current() || !selected.current_if(&active) || !policy.permits_review()
    { return Err(EXPIRED); }
    if needs_observation(request.action()) {
        let hwnd = selected.hwnd;
        let action = request.action().clone();
        let current = move || active() && unsafe { GetForegroundWindow() }.0 as isize == hwnd
            && request.current() && policy.permits_review() && active();
        if let Some(button) = button {
            if matches!(action, Action::Invoke {..}) {
                inspect::invoke(&selected, &button, current)?;
            } else {
                inspect::act(&selected, &button, &action, current)?;
            }
        } else {
            let frame = frame.ok_or(EXPIRED)?;
            drop(frame.verify(&selected, &current)?);
            pointer::dispatch(&selected, &action, current, frame.dimensions)?;
        }
        // Any action may navigate or close the window.
        directory.windows.clear();
    }
    Ok((directory, value))
}
