//! Browser-owned Ctrl+F6 is an asynchronous focus handoff, never navigation.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::Cell, rc::Rc};
use windows::core::Interface;
use webview2_com::{AcceleratorKeyPressedEventHandler, FocusChangedEventHandler, Microsoft::Web::WebView2::Win32::*};
use windows::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::{GetKeyState, SetFocus, VIRTUAL_KEY, VK_CONTROL, VK_F6, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT},
        WindowsAndMessaging::{GetForegroundWindow, GetGUIThreadInfo, IsChild, IsWindowVisible, GUITHREADINFO,
            GUI_INMENUMODE, GUI_INMOVESIZE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE},
    },
};

pub(super) struct BrowserRoute {
    pub(super) view: Entity<gpui_webview::WebView>,
    pub(super) controller: ICoreWebView2Controller,
    pub(super) navigation: u64,
    pub(super) generation: u64,
    pub(super) retained: Option<(Rc<()>, Rc<()>)>,
    pub(super) target: FocusHandle,
}

#[derive(Clone, Copy)]
struct ExitRequest {
    focus: HWND,
    expires: Instant,
}

pub(super) struct Handoff {
    // Neither a retained WebView nor a COM controller is held by this
    // registration. Native teardown can release the partition independently.
    view: WeakEntity<gpui_webview::WebView>,
    controller_identity: usize,
    navigation: u64,
    generation: u64,
    retained: Option<(Rc<()>, Rc<()>)>,
    target: FocusHandle,
    host: HWND,
    child: HWND,
    pending: Rc<Cell<Option<ExitRequest>>>,
    wake: async_channel::Sender<()>,
    accelerator: i64,
    lost_focus: i64,
}

fn host_window(window: &Window) -> Option<HWND> {
    let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
    Some(HWND(raw.hwnd.get() as *mut std::ffi::c_void))
}

fn child_window(controller: &ICoreWebView2Controller) -> Option<HWND> {
    // The UI-thread-owned controller is borrowed for this synchronous COM
    // call. ParentWindow writes into our stack slot and retains no pointer.
    let mut child = HWND::default();
    unsafe { controller.ParentWindow(&mut child) }.ok()?;
    (!child.is_invalid()).then_some(child)
}

fn current_focus(controller: &ICoreWebView2Controller, host: HWND, child: HWND) -> Option<HWND> {
    // The caller holds the UI-thread controller throughout. Win32 and COM
    // write only during these calls; HWNDs are identities, revalidated below
    // before use, and are never closed by this registration.
    let mut visible = windows::core::BOOL::default();
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let modal = GUI_INMENUMODE | GUI_INMOVESIZE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE;
    if child_window(controller) != Some(child) || child == host || shortcuts::native_composition() {
        return None;
    }
    unsafe {
        if GetForegroundWindow() != host || !IsWindowVisible(host).as_bool()
            || !IsWindowVisible(child).as_bool() || !IsChild(host, child).as_bool()
            || controller.IsVisible(&mut visible).is_err() || !visible.as_bool()
            || GetGUIThreadInfo(0, &mut info).is_err() || info.hwndActive != host
            || (info.flags & modal).0 != 0 || info.hwndFocus.is_invalid()
            || (info.hwndFocus != child && !IsChild(child, info.hwndFocus).as_bool())
        {
            return None;
        }
    }
    // The IME check uses this UI thread's GetFocus. Do not infer a different
    // input queue's composition state from that call.
    #[link(name = "user32")]
    unsafe extern "system" { fn GetFocus() -> isize; }
    (unsafe { GetFocus() } == info.hwndFocus.0 as isize).then_some(info.hwndFocus)
}

impl Handoff {
    fn same(&self, route: &BrowserRoute) -> bool {
        self.controller_identity == route.controller.as_raw() as usize
            && self.view.upgrade().is_some_and(|view| view.entity_id() == route.view.entity_id())
            && self.navigation == route.navigation && self.generation == route.generation
            && self.target == route.target
            && match (&self.retained, &route.retained) {
                (None, None) => true,
                (Some((a, b)), Some((c, d))) => Rc::ptr_eq(a, c) && Rc::ptr_eq(b, d),
                _ => false,
            }
    }

    fn install(route: BrowserRoute, window: &Window) -> Option<(Self, async_channel::Receiver<()>)> {
        let host = host_window(window)?;
        let child = child_window(&route.controller)?;
        let controller_identity = route.controller.as_raw() as usize;
        if child == host || !unsafe { IsChild(host, child) }.as_bool() { return None; }
        let pending = Rc::new(Cell::new(None));
        let blurred = pending.clone();
        let request = pending.clone();
        let (wake, receiver) = async_channel::bounded(1);
        let signal = wake.clone();
        // WebView2 invokes these handlers on its owning UI apartment.
        // Closures own their Rc state; the controller owns the registrations
        // until retire removes them or controller teardown releases them.
        let mut lost_focus = 0;
        let mut accelerator = 0;
        unsafe {
            route.controller.add_LostFocus(&FocusChangedEventHandler::create(Box::new(move |_, _| {
                blurred.set(None);
                Ok(())
            })), &mut lost_focus).ok()?;
            let registered = route.controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |sender, args| {
                    let (Some(controller), Some(args)) = (sender, args) else { return Ok(()) };
                    if signal.is_closed() || controller.as_raw() as usize != controller_identity { return Ok(()); }
                    let mut event = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    let mut key = 0;
                    let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                    args.KeyEventKind(&mut event)?;
                    if event != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN { return Ok(()); }
                    args.VirtualKey(&mut key)?;
                    if key != u32::from(VK_F6.0) { return Ok(()); }
                    args.PhysicalKeyStatus(&mut status)?;
                    let pressed = |k: VIRTUAL_KEY| GetKeyState(i32::from(k.0)) < 0;
                    if !pressed(VK_CONTROL) || pressed(VK_SHIFT) || pressed(VK_MENU)
                        || pressed(VK_LWIN) || pressed(VK_RWIN) || status.IsMenuKeyDown.as_bool()
                        || status.WasKeyDown.as_bool() || status.IsKeyReleased.as_bool() || status.RepeatCount > 1
                    {
                        return Ok(());
                    }
                    let Some(focus) = current_focus(&controller, host, child) else { return Ok(()) };
                    if signal.is_closed() { return Ok(()); }
                    args.SetHandled(true)?;
                    request.set(Some(ExitRequest { focus, expires: Instant::now() + Duration::from_millis(750) }));
                    let _ = signal.try_send(());
                    Ok(())
                })), &mut accelerator);
            if registered.is_err() {
                let _ = route.controller.remove_LostFocus(lost_focus);
                return None;
            }
        }
        Some((Self {
            view: route.view.downgrade(), controller_identity,
            navigation: route.navigation, generation: route.generation, retained: route.retained,
            target: route.target, host, child, pending, wake, accelerator, lost_focus,
        }, receiver))
    }

    fn retire(self, cx: &App) {
        self.pending.set(None);
        self.wake.close();
        // The weak entity may already have been dropped by the owning browser.
        // Its closed controller then owns disposal of the inert event handlers.
        if let Some(view) = self.view.upgrade() {
            use wry::WebViewExtWindows;
            let controller = view.read(cx).raw().controller();
            if controller.as_raw() as usize == self.controller_identity {
                unsafe {
                    let _ = controller.remove_AcceleratorKeyPressed(self.accelerator);
                    let _ = controller.remove_LostFocus(self.lost_focus);
                }
            }
        }
    }
}

impl Drop for Handoff {
    fn drop(&mut self) {
        // Window teardown has no App to upgrade the weak entity. Never retain
        // a native controller just to unregister an already inert callback.
        self.pending.set(None);
        self.wake.close();
    }
}

impl OrdinaryStartupView {
    fn current_browser_route(&self, window: &Window, cx: &App) -> Option<BrowserRoute> {
        if self.closing || self.opening || self.has_full_view() || self.feedback.is_some()
            || self.document_viewer.is_some() || self.gallery.open() {
            return None;
        }
        #[cfg(feature = "standalone")]
        if self.palette.is_some() { return None; }
        if self.project_preview.active() { return self.preview_browser_route(cx); }
        #[cfg(feature = "standalone")]
        if self.session_browser_open() { return self.session_browser_route(window, cx); }
        #[cfg(feature = "standalone")]
        if self.section == Section::Personal { return self.personal_browser_route(window, cx); }
        None
    }

    pub(super) fn retire_browser_handoff(&mut self, cx: &App) {
        if let Some(owner) = self.keyboard.browser_handoff.take() { owner.retire(cx); }
    }

    pub(super) fn sync_browser_handoff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(route) = self.current_browser_route(window, cx) else {
            self.retire_browser_handoff(cx);
            return;
        };
        if self.keyboard.browser_handoff.as_ref().is_some_and(|owner| owner.same(&route)) { return; }
        self.retire_browser_handoff(cx);
        let Some((owner, receiver)) = Handoff::install(route, window) else {
            self.status = "Browser keyboard handoff is unavailable. Use the workspace controls to return to the workspace.".into();
            cx.notify();
            return;
        };
        let pending = owner.pending.clone();
        self.keyboard.browser_handoff = Some(owner);
        cx.spawn_in(window, async move |view, cx| {
            while receiver.recv().await.is_ok() {
                let result = view.update_in(cx, |view, window, cx| {
                    let Some(owner) = view.keyboard.browser_handoff.as_ref() else { return false };
                    if !Rc::ptr_eq(&owner.pending, &pending) { return false; }
                    let current = view.current_browser_route(window, cx);
                    let Some(route) = current.filter(|route| owner.same(route)) else {
                        view.retire_browser_handoff(cx);
                        return false;
                    };
                    let Some(request) = pending.take() else { return true };
                    if Instant::now() >= request.expires || !window.is_visible() || !window.is_window_active()
                        || host_window(window) != Some(owner.host) || view.saved.profile.revalidate().is_err()
                        || current_focus(&route.controller, owner.host, owner.child) != Some(request.focus)
                    {
                        return true;
                    }
                    let focus = owner.target.clone();
                    let host = owner.host;
                    // No COM callback is active here. Only transfer the owned
                    // input queue to its existing native host and verify it.
                    if unsafe { SetFocus(Some(host)) }.is_ok() && shortcuts::foreground_workspace_focus(window) {
                        focus.focus(window, cx);
                        cx.notify();
                    }
                    true
                });
                if !matches!(result, Ok(true)) { break; }
            }
        }).detach();
    }
}
