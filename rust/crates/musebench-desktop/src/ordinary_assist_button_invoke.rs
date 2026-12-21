use std::{
    cell::Cell,
    sync::Mutex,
    thread,
};
use windows::Win32::{
    System::{
        Com::{CoCancelCall, CoDisableCallCancellation, CoEnableCallCancellation},
        Threading::GetCurrentThreadId,
    },
    UI::WindowsAndMessaging::{EVENT_SYSTEM_FOREGROUND, MSG, PM_NOREMOVE, PeekMessageW, WINEVENT_OUTOFCONTEXT},
};

pub(super) enum Operation<'a> {
    Invoke,
    Replace(&'a str),
    Key(&'a str, &'a [String]),
}

enum Prepared {
    Invoke(IUIAutomationInvokePattern),
    Replace(IUIAutomationValuePattern, windows::core::BSTR),
    Key(input::Chord),
}

// Installed only on the short-lived action apartment. Remember only whether
// foreground ownership changed, never data about the new foreground window.
thread_local! {
    static FOCUS: Cell<(isize, bool)> = const { Cell::new((0, false)) };
}

unsafe extern "system" fn changed(
    _hook: HWINEVENTHOOK, _event: u32, hwnd: HWND, _object: i32, _child: i32,
    _thread: u32, _when: u32,
) {
    let _ = FOCUS.try_with(|state| {
        let (expected, intact) = state.get();
        state.set((expected, intact && expected == hwnd.0 as isize));
    });
}

struct Foreground(HWINEVENTHOOK);
impl Foreground {
    unsafe fn begin(hwnd: HWND) -> Result<Self, &'static str> {
        if GetForegroundWindow() != hwnd { return Err(STALE); }
        FOCUS.with(|state| state.set((hwnd.0 as isize, true)));
        let hook = SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND,
            None, Some(changed), 0, 0, WINEVENT_OUTOFCONTEXT);
        if hook.0.is_null() { return Err(UNAVAILABLE); }
        let focus = Self(hook);
        if !foreground(hwnd) { return Err(STALE); }
        Ok(focus)
    }
}
impl Drop for Foreground {
    fn drop(&mut self) {
        unsafe { let _ = UnhookWinEvent(self.0); }
        FOCUS.with(|state| state.set((0, false)));
    }
}

pub(super) fn foreground(expected: HWND) -> bool {
    // Enter the message queue so out-of-context foreground notifications are
    // delivered. Never consume, dispatch, synthesize or replay input.
    unsafe {
        let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
        GetForegroundWindow() == expected
            && FOCUS.with(|state| state.get() == (expected.0 as isize, true))
    }
}

// Pin the cancellable call's thread ID until the supervising thread's
// cancellation request has returned. Never cancel a recycled thread ID.
struct Calls<'a>(&'a Mutex<Option<u32>>);
impl<'a> Calls<'a> {
    unsafe fn begin(id: &'a Mutex<Option<u32>>) -> Result<Self, &'static str> {
        let mut slot = id.lock().map_err(|_| STALE)?;
        CoEnableCallCancellation(None).map_err(|_| UNAVAILABLE)?;
        *slot = Some(GetCurrentThreadId());
        Ok(Self(id))
    }
}
impl Drop for Calls<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.lock() { *slot = None; }
        unsafe { let _ = CoDisableCallCancellation(None); }
    }
}

unsafe fn verify_node(
    guard: &Guard,
    client: &Client,
    el: &IUIAutomationElement,
    expected: &Node,
) -> Result<(), &'static str> {
    guard.visible()?;
    let fresh = el.BuildUpdatedCache(&client.cache).map_err(|_| STALE)?;
    let root = expected.parent.is_none();
    let meta = Metadata::read(guard, &fresh, root).ok_or(STALE)?;
    if !meta.enabled || meta.password || meta.role != expected.role
        || runtime_id(&fresh).as_ref() != Some(&expected.runtime)
    {
        return Err(STALE);
    }
    let text = label(guard, &fresh, &meta).ok_or(STALE)?;
    let actual = Node::read(guard, &fresh, &meta, &text, expected.parent).ok_or(STALE)?;
    if &actual != expected { return Err(STALE); }
    guard.visible()
}

unsafe fn verify_path(
    guard: &Guard,
    client: &Client,
    element: &IUIAutomationElement,
    target: &ButtonTarget,
) -> Result<(), &'static str> {
    let raw = client.api.RawViewWalker().map_err(|_| STALE)?;
    let nodes = &target.observation.nodes;
    let mut child = element.clone();
    let mut index = target.index;
    for _ in 0..=32 {
        let expected = nodes.get(index).ok_or(STALE)?;
        verify_node(guard, client, &child, expected)?;
        let Some(parent) = expected.parent else {
            let root = client.api.ElementFromHandleBuildCache(guard.hwnd(), &client.cache).map_err(|_| STALE)?;
            if index != 0 || !client.api.CompareElements(&child, &root).is_ok_and(|v| v.as_bool())
                || !root.GetCurrentPatternAs::<IUIAutomationWindowPattern>(UIA_WindowPatternId)
                    .and_then(|p| p.CurrentIsModal()).is_ok_and(|v| !v.as_bool())
            {
                return Err(STALE);
            }
            return verify_node(guard, client, &root, expected);
        };
        if parent >= index { return Err(STALE); }
        let control = client.tree.GetParentElementBuildCache(&child, &client.cache).map_err(|_| STALE)?;
        guard.visible()?;
        // Refuse a skipped or injected raw ancestor, even if the visible
        // control-view labels and rectangles look unchanged.
        let actual = raw.GetParentElementBuildCache(&child, &client.cache).map_err(|_| STALE)?;
        if !client.api.CompareElements(&control, &actual).is_ok_and(|v| v.as_bool()) {
            return Err(STALE);
        }
        child = actual;
        index = parent;
    }
    Err(STALE)
}

unsafe fn hit_test(
    guard: &Guard,
    client: &Client,
    element: &IUIAutomationElement,
    expected: &Node,
) -> Result<(), &'static str> {
    let [x, y, w, h] = expected.bounds;
    let point = POINT { x: x.checked_add(w / 2).ok_or(STALE)?, y: y.checked_add(h / 2).ok_or(STALE)? };
    guard.visible()?;
    let handle = WindowFromPoint(point);
    if handle.is_invalid() || !guard.owns(handle, false) { return Err(STALE); }
    // Read-only hit testing. Never translate these coordinates into input.
    let hit = client.api.ElementFromPointBuildCache(point, &client.cache).map_err(|_| STALE)?;
    if !client.api.CompareElements(element, &hit).is_ok_and(|v| v.as_bool())
        || WindowFromPoint(point) != handle
    {
        return Err(STALE);
    }
    verify_node(guard, client, &hit, expected)
}

unsafe fn dispatch(
    guard: &Guard,
    target: &ButtonTarget,
    operation: Operation<'_>,
    current: &dyn Fn() -> bool,
    started: &AtomicBool,
    id: &Mutex<Option<u32>>,
) -> Result<(), &'static str> {
    let _focus = Foreground::begin(guard.hwnd())?;
    let keyboard = if matches!(&operation, Operation::Key(..)) {
        Some(input::FocusWatch::begin(guard)?)
    } else { None };
    guard.exact()?;
    let _apartment = Apartment::open()?;
    let _calls = Calls::begin(id)?;
    let client = Client::new()?;
    let (now, element) = collect(guard, &client, Some(target.index))?;
    let element = element.ok_or(STALE)?;
    let matched = now.buttons.iter().find(|b| b.index == target.index).ok_or(STALE)?;
    if matched.reference != target.reference || matched.label != target.label
        || matched.invocable != target.invocable || matched.editable != target.editable
        || matched.key_target != target.key_target
        || matched.observation.nodes != target.observation.nodes
    {
        return Err(STALE);
    }
    let expected = target.observation.nodes.get(target.index).ok_or(STALE)?;
    verify_path(guard, &client, &element, target)?;
    guard.exact()?;
    let prepared = match operation {
        Operation::Invoke if expected.invocable && expected.button() =>
            Prepared::Invoke(element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .map_err(|_| STALE)?),
        Operation::Replace(text) if expected.editable && expected.role == "Edit"
            && Action::valid_text(text) => {
            let value = element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .map_err(|_| STALE)?;
            Prepared::Replace(value, windows::core::BSTR::from(text))
        }
        Operation::Key(key, modifiers) if expected.key_target =>
            Prepared::Key(input::Chord::new(key, modifiers)?),
        _ => return Err(STALE),
    };
    hit_test(guard, &client, &element, expected)?;
    verify_node(guard, &client, &element, expected)?;
    guard.exact()?;
    match &prepared {
        Prepared::Replace(pattern, _) => {
            if pattern.CurrentIsReadOnly().map_err(|_| STALE)?.as_bool()
                || element.CurrentIsPassword().map_err(|_| STALE)?.as_bool()
                || element.CurrentControlType().map_err(|_| STALE)? != UIA_EditControlTypeId
            {
                return Err(STALE);
            }
        }
        Prepared::Key(_) => {
            keyboard.as_ref().ok_or(STALE)?.verify(guard, &client, &element, expected)?;
        }
        Prepared::Invoke(_) => {}
    }
    if !current() { return Err(STALE); }
    guard.visible()?;
    if let Prepared::Key(chord) = &prepared {
        keyboard.as_ref().ok_or(STALE)?.ready(guard, expected, chord)?;
    }
    if guard.deadline.saturating_duration_since(Instant::now()) <= Duration::from_millis(300) {
        return Err(TIMEOUT);
    }
    // No fallback and no retries. After this boundary an error is an
    // uncertain outcome, never evidence that no side effect occurred.
    started.store(true, Ordering::Release);
    match prepared {
        Prepared::Invoke(pattern) => pattern.Invoke().map_err(|_| UNCERTAIN)?,
        Prepared::Replace(pattern, value) => {
            // This is one complete value replacement. The review discloses
            // that existing text is overwritten. Never read back the result.
            pattern.SetValue(&value).map_err(|_| UNCERTAIN)?;
        }
        Prepared::Key(chord) => chord.deliver()?,
    }
    guard.live().map_err(|_| UNCERTAIN)
}

pub(super) fn perform(
    window: &WindowIdentity,
    target: &ButtonTarget,
    operation: Operation<'_>,
    current: impl Fn() -> bool + Send + Sync + 'static,
) -> Result<(), &'static str> {
    let approved = &target.observation;
    let source = &approved.window;
    let deadline = approved.expires.min(Instant::now() + Duration::from_millis(3000));
    let focused = || unsafe { GetForegroundWindow().0 as isize == source.hwnd };
    if approved.used.swap(true, Ordering::AcqRel) || Instant::now() >= deadline
        || source.hwnd != window.hwnd || source.pid != window.pid || source.title != window.title
        || source.x != window.x || source.y != window.y
        || source.width != window.width || source.height != window.height
        || !focused() || !current()
    {
        return Err(STALE);
    }
    ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "An accessibility operation is still finishing.")?;
    let _admission = Admission;
    let live = || Instant::now() < deadline && focused();
    // The original pinned process, token, session and caption must still be
    // valid, even if another catalog entry has reused the numeric HWND.
    if !window.current_if(&live) || !source.current_if(&live) || !current() || !live() {
        return Err(STALE);
    }
    let current = Arc::new(current);
    let worker_current = current.clone();
    let started = Arc::new(AtomicBool::new(false));
    let dispatched = started.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_id = Arc::new(Mutex::new(None));
    let id = worker_id.clone();
    let guard = Guard {
        window: source.clone(), cancelled: cancelled.clone(), deadline, foreground: true,
    };
    let button = target.clone();
    thread::scope(|scope| {
        let worker = thread::Builder::new().name("MuseBench reviewed UIA control".into())
            .spawn_scoped(scope, move || unsafe {
                dispatch(&guard, &button, operation, worker_current.as_ref(), &dispatched, &id)
            }).map_err(|_| UNAVAILABLE)?;
        let _cancel_on_unwind = Cancel(cancelled.clone());

        // The caller is already a background task. Supervise foreground and
        // expiry independently of provider callbacks. A potentially mutating
        // worker is always joined, including on cancellation or provider error.
        let mut check_policy = Instant::now() + Duration::from_millis(100);
        while !worker.is_finished() {
            let now = Instant::now();
            let poll = now >= check_policy;
            if poll { check_policy = now + Duration::from_millis(100); }
            if !live() || cancelled.load(Ordering::Acquire) || (poll && !current()) {
                cancelled.store(true, Ordering::Release);
                if let Ok(slot) = worker_id.lock() {
                    if let Some(thread) = *slot { unsafe { let _ = CoCancelCall(thread, 0); } }
                }
                break;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let outcome = worker.join().unwrap_or(Err(UNAVAILABLE));
        if started.load(Ordering::Acquire) {
            if outcome.is_err() || cancelled.load(Ordering::Acquire) || !live() || !current() {
                return Err(UNCERTAIN);
            }
        }
        outcome
    })
}
