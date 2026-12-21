// One explicitly approved window, one client-area image. The caller owns the
// approval callback. No HWND is looked up by title, and no monitor is opened.
use super::catalog::WindowIdentity;

pub(super) fn capture(
    window: &WindowIdentity,
    current: &dyn Fn() -> bool,
) -> Result<image::RgbaImage, &'static str> {
    #[cfg(windows)]
    {
        native::once(window, current)
    }
    #[cfg(not(windows))]
    {
        let _ = (window, current);
        Err("Window capture requires Windows.")
    }
}

#[cfg(windows)]
mod native {
    use super::WindowIdentity;
    use std::{
        mem::size_of,
        sync::{
            atomic::{AtomicBool, Ordering},
            mpsc::{self, RecvTimeoutError, SyncSender},
            Arc,
        },
        time::{Duration, Instant},
    };
    use windows::{
        core::{Interface, IInspectable, BOOL},
        Foundation::TypedEventHandler,
        Graphics::{
            Capture::{
                Direct3D11CaptureFrame, Direct3D11CaptureFramePool, GraphicsCaptureItem,
                GraphicsCaptureSession,
            },
            DirectX::{Direct3D11::IDirect3DDevice, DirectXPixelFormat},
            SizeInt32,
        },
        Win32::{
            Foundation::{HMODULE, HWND, LPARAM, POINT, RECT},
            Graphics::{
                Direct3D::D3D_DRIVER_TYPE_HARDWARE,
                Direct3D11::*,
                Dwm::{DwmGetWindowAttribute, DwmIsCompositionEnabled, DWMWA_EXTENDED_FRAME_BOUNDS},
                Dxgi::{
                    Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                    IDXGIAdapter, IDXGIDevice, DXGI_ERROR_WAS_STILL_DRAWING,
                },
                Gdi::ClientToScreen,
            },
            System::WinRT::{
                Direct3D11::{CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess},
                Graphics::Capture::IGraphicsCaptureItemInterop,
                RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED,
            },
            UI::{
                HiDpi::{
                    GetDpiForWindow, SetThreadDpiAwarenessContext,
                    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
                },
                WindowsAndMessaging::*,
            },
        },
    };
    use zeroize::Zeroizing;

    type Reply<T> = Result<T, &'static str>;
    const CHANGED: &str = "The approved window or its sharing permission changed.";
    const BLOCKED: &str = "The window cannot be isolated for a client-only capture.";
    const UNSUPPORTED: &str = "Windows cannot provide a protected single-window capture here.";
    const TIMEOUT: &str = "The window did not provide an image in time.";
    const EMPTY: &str = "The window returned empty or protected pixels.";
    const LIMIT: &str = "The window exceeds the capture size limit.";
    const MAX_BYTES: usize = 64_000_000;
    const WAIT: Duration = Duration::from_secs(5);
    const POLL: Duration = Duration::from_millis(10);

    // A blocked display driver must not block the caller or admit a second
    // capture. The slot belongs to the worker until its WinRT objects close.
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    struct Slot;
    impl Drop for Slot {
        fn drop(&mut self) {
            ACTIVE.store(false, Ordering::Release);
        }
    }

    struct Pixels {
        width: u32,
        height: u32,
        bytes: Zeroizing<Vec<u8>>,
    }
    enum Event {
        Confirm(SyncSender<()>),
        Done(Reply<Pixels>),
    }
    struct Revoke(Arc<AtomicBool>);
    impl Drop for Revoke {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }
    struct Job {
        window: WindowIdentity,
        cancelled: Arc<AtomicBool>,
        deadline: Instant,
        events: SyncSender<Event>,
    }
    impl Job {
        fn check(&self) -> Reply<()> {
            if self.cancelled.load(Ordering::Acquire) {
                return Err(CHANGED);
            }
            if Instant::now() >= self.deadline {
                return Err(TIMEOUT);
            }
            Ok(())
        }

        // Ask the caller again immediately before opening the selected window,
        // reading the owner's identity, or starting the capture session.
        fn confirm(&self) -> Reply<()> {
            self.check()?;
            let (tx, rx) = mpsc::sync_channel(1);
            self.events.try_send(Event::Confirm(tx)).map_err(|_| CHANGED)?;
            rx.recv_timeout(self.deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| CHANGED)?;
            self.check()
        }

        fn identity(&self) -> Reply<()> {
            self.confirm()?;
            // The catalog rechecks the held process and start time, executable,
            // token, elevation, input desktop, title, class, HWND and bounds.
            if !self.window.current_if(&|| self.confirm().is_ok()) {
                return Err(CHANGED);
            }
            self.check()
        }

        fn hwnd(&self) -> HWND {
            HWND(self.window.hwnd as *mut _)
        }
    }

    pub(super) fn once(window: &WindowIdentity, current: &dyn Fn() -> bool) -> Reply<image::RgbaImage> {
        let deadline = Instant::now() + WAIT;
        if !current() {
            return Err(CHANGED);
        }
        if ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return Err("Another window capture is still closing.");
        }
        let slot = Slot;
        let revoke = Revoke(Arc::new(AtomicBool::new(false)));
        let (events, receive) = mpsc::sync_channel(1);
        let job = Job {
            window: window.clone(),
            cancelled: revoke.0.clone(),
            deadline,
            events,
        };
        std::thread::Builder::new()
            .name("MuseBench approved window image".into())
            .spawn(move || {
                let _slot = slot;
                let pixels = capture_one(&job);
                let _ = job.events.try_send(Event::Done(pixels));
            })
            .map_err(|_| UNSUPPORTED)?;
        loop {
            if !current() {
                return Err(CHANGED);
            }
            let remaining = deadline.checked_duration_since(Instant::now()).ok_or(TIMEOUT)?;
            match receive.recv_timeout(remaining.min(POLL)) {
                Ok(Event::Confirm(tx)) => {
                    if !current() || Instant::now() >= deadline {
                        return Err(CHANGED);
                    }
                    tx.try_send(()).map_err(|_| CHANGED)?;
                }
                Ok(Event::Done(result)) => {
                    let mut pixels = result?;
                    if !current() || Instant::now() >= deadline {
                        return Err(CHANGED);
                    }
                    return image::RgbaImage::from_raw(
                        pixels.width, pixels.height, std::mem::take(&mut *pixels.bytes),
                    ).ok_or(EMPTY);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Err(UNSUPPORTED),
            }
        }
    }

    fn bounds(width: i32, height: i32) -> Reply<usize> {
        if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) {
            return Err(LIMIT);
        }
        let bytes = width as usize * height as usize * 4;
        if bytes > MAX_BYTES {
            return Err(LIMIT);
        }
        Ok(bytes)
    }

    #[derive(PartialEq)]
    struct Geometry {
        frame: RECT,
        client: RECT,
        dpi: u32,
        children: Vec<(isize, u32, u16, RECT)>,
    }
    struct ChildScan {
        pid: u32,
        root: HWND,
        visited: usize,
        allowed: bool,
        visible: Vec<(isize, u32, u16, RECT)>,
    }

    unsafe extern "system" fn child(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: EnumChildWindows calls synchronously with the stack-local
        // ChildScan. No reference to the scan is retained by this callback.
        let scan = unsafe { &mut *(data.0 as *mut ChildScan) };
        scan.visited += 1;
        scan.allowed = false;
        if scan.visited > 512 {
            return BOOL(0);
        }
        // SAFETY: all output buffers are live for their respective calls.
        unsafe {
            if IsWindowVisible(hwnd).as_bool() {
                let mut pid = 0;
                let thread = GetWindowThreadProcessId(hwnd, Some(&mut pid));
                let mut info = WINDOWINFO { cbSize: size_of::<WINDOWINFO>() as u32, ..Default::default() };
                let mut class = [0u16; 256];
                let len = GetClassNameW(hwnd, &mut class);
                if thread == 0 || pid != scan.pid || GetAncestor(hwnd, GA_ROOT) != scan.root
                    || GetWindowInfo(hwnd, &mut info).is_err() || !(1..255).contains(&len)
                {
                    return BOOL(0);
                }
                let class = String::from_utf16_lossy(&class[..len as usize]).to_ascii_lowercase();
                if (class == "edit" || class.starts_with("richedit"))
                    && info.dwStyle.0 & ES_PASSWORD as u32 != 0
                {
                    return BOOL(0);
                }
                scan.visible.push((hwnd.0 as isize, thread, info.atomWindowType, info.rcWindow));
            }
        }
        scan.allowed = true;
        BOOL(1)
    }

    impl Geometry {
        fn measure(job: &Job) -> Reply<Self> {
            job.identity()?;
            let owner = &job.window;
            bounds(owner.width, owner.height)?;
            let hwnd = job.hwnd();
            let mut info = WINDOWINFO { cbSize: size_of::<WINDOWINFO>() as u32, ..Default::default() };
            let mut frame = RECT::default();
            let mut local = RECT::default();
            let mut origin = POINT::default();
            let mut affinity = u32::MAX;
            let mut scan = ChildScan {
                pid: owner.pid, root: hwnd, visited: 0, allowed: true, visible: Vec::new(),
            };
            let dpi;
            // SAFETY: each output pointer has the exact Win32 layout. The
            // child callback borrows scan only during this synchronous call.
            unsafe {
                dpi = GetDpiForWindow(hwnd);
                if dpi == 0 || !DwmIsCompositionEnabled().map_err(|_| BLOCKED)?.as_bool()
                    || GetAncestor(hwnd, GA_ROOT) != hwnd
                    || !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool()
                {
                    return Err(BLOCKED);
                }
                GetWindowDisplayAffinity(hwnd, &mut affinity).map_err(|_| BLOCKED)?;
                GetWindowInfo(hwnd, &mut info).map_err(|_| CHANGED)?;
                GetClientRect(hwnd, &mut local).map_err(|_| CHANGED)?;
                if !ClientToScreen(hwnd, &mut origin).as_bool()
                    || affinity != WDA_NONE.0
                    || info.dwStyle.0 & (WS_CHILD.0 | WS_DISABLED.0) != 0
                    || info.dwExStyle.0 & (WS_EX_LAYOUTRTL.0 | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) != 0
                {
                    return Err(BLOCKED);
                }
                DwmGetWindowAttribute(
                    hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&mut frame as *mut RECT).cast(),
                    size_of::<RECT>() as u32,
                ).map_err(|_| BLOCKED)?;
                if !EnumChildWindows(Some(hwnd), Some(child), LPARAM((&mut scan as *mut ChildScan) as isize)).as_bool()
                    || !scan.allowed
                {
                    return Err(BLOCKED);
                }
            }
            let outer = info.rcWindow;
            let client = info.rcClient;
            if outer.left != owner.x || outer.top != owner.y
                || outer.right.checked_sub(outer.left) != Some(owner.width)
                || outer.bottom.checked_sub(outer.top) != Some(owner.height)
                || frame.left < outer.left || frame.top < outer.top
                || frame.right > outer.right || frame.bottom > outer.bottom
                || client.left < frame.left || client.top < frame.top
                || client.right > frame.right || client.bottom > frame.bottom
                || local.left != 0 || local.top != 0 || origin.x != client.left || origin.y != client.top
                || client.right.checked_sub(client.left) != Some(local.right)
                || client.bottom.checked_sub(client.top) != Some(local.bottom)
            {
                return Err(BLOCKED);
            }
            bounds(local.right, local.bottom)?;
            job.check()?;
            Ok(Self { frame, client, dpi, children: scan.visible })
        }

        fn size(&self) -> SizeInt32 {
            SizeInt32 {
                Width: self.frame.right - self.frame.left,
                Height: self.frame.bottom - self.frame.top,
            }
        }

        fn verify(&self, job: &Job) -> Reply<()> {
            if *self != Self::measure(job)? {
                return Err(CHANGED);
            }
            Ok(())
        }
    }

    include!("ordinary_assist_capture_gpu.rs");
}
