#[cfg(test)]
mod personal_native_tests {
    use super::*;
    use musebench_core::personal::PersonalDestination;
    use raw_window_handle::{
        HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
    };
    use std::{
        cell::RefCell,
        io::{Read, Write},
        net::{Ipv4Addr, TcpListener},
        num::NonZeroIsize,
        path::Path,
        rc::Rc,
        sync::{
            Arc, Mutex,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        time::{Duration, Instant},
    };
    use windows::{
        Win32::{
            Foundation::HWND,
            System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
            UI::WindowsAndMessaging::*,
        },
        core::w,
    };
    use wry::{WebContext, WebView, WebViewBuilder};

    struct Owner(HWND);
    impl HasWindowHandle for Owner {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            let raw = Win32WindowHandle::new(
                NonZeroIsize::new(self.0.0 as isize).ok_or(HandleError::Unavailable)?,
            );
            Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(raw)) })
        }
    }
    fn pump() {
        let mut m = MSG::default();
        for _ in 0..128 {
            if !unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
                break;
            }
            unsafe {
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }
    fn evaluate(view: &WebView, script: &str) -> String {
        let answer = Arc::new(Mutex::new(None));
        let out = answer.clone();
        view.evaluate_script_with_callback(script, move |v| {
            if let Ok(mut s) = out.lock() {
                *s = Some(v)
            }
        })
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            pump();
            if let Some(v) = answer.lock().unwrap().take() {
                return v;
            }
            assert!(Instant::now() < deadline, "WebView evaluation timed out");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn wait_for_browser_exit(mut drain: BrowserDrain) {
        let until = Instant::now() + Duration::from_secs(15);
        while drain.waiting() && Instant::now() < until {
            pump();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!drain.pending(), "fixture browser exit was not confirmed");
    }

    fn loaded(view: &WebView, expected: &str) {
        let until = Instant::now() + Duration::from_secs(12);
        loop {
            let value = evaluate(view, "location.href");
            if serde_json::from_str::<String>(&value).ok().as_deref() == Some(expected) {
                return;
            }
            assert!(Instant::now() < until, "fixture navigation failed");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    struct LocalServer {
        port: u16,
        hits: Arc<AtomicUsize>,
        requests: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
        worker: Option<std::thread::JoinHandle<()>>,
    }
    impl LocalServer {
        fn start() -> Self {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            listener.set_nonblocking(true).unwrap();
            let hits = Arc::new(AtomicUsize::new(0));
            let stop = Arc::new(AtomicBool::new(false));
            let requests = Arc::new(Mutex::new(Vec::new()));
            let received = requests.clone();
            let count = hits.clone();
            let done = stop.clone();
            let worker = std::thread::spawn(move || {
                while !done.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut socket, _)) => {
                            count.fetch_add(1, Ordering::Relaxed);
                            let _ = socket.set_read_timeout(Some(Duration::from_millis(400)));
                            let mut request = [0; 4096];
                            let Ok(n) = socket.read(&mut request) else {
                                continue;
                            };
                            if n == 0 {
                                continue;
                            }
                            let first = String::from_utf8_lossy(&request[..n])
                                .lines()
                                .next()
                                .unwrap_or("")
                                .to_owned();
                            let redirect = first.starts_with("GET /redirect-fixture ");
                            received.lock().unwrap().push(first);
                            if redirect {
                                let _ = socket.write_all(b"HTTP/1.1 302 Found\r\nLocation: /updated\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                                continue;
                            }
                            let body = "<!doctype html><html><head><title>Disposable fixture</title></head><body>Personal fixture</body></html>";
                            let _ = write!(
                                socket,
                                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                                body.len(),
                                body
                            );
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(10))
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                port,
                hits,
                requests,
                stop,
                worker: Some(worker),
            }
        }
        fn origin(&self) -> String {
            format!("http://127.0.0.1:{}", self.port)
        }
    }
    impl Drop for LocalServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }
    fn make_view(
        owner: &Owner,
        dir: &Path,
        origin: &str,
    ) -> (
        WebContext,
        WebView,
        Rc<RefCell<TabState>>,
        Rc<RefCell<BrowserSignals>>,
    ) {
        let mut context = WebContext::new(Some(dir.to_path_buf()));
        let view = WebViewBuilder::new_with_web_context(&mut context)
            .with_visible(false)
            .with_focused(false)
            .with_devtools(false)
            .with_clipboard(false)
            .without_host_ipc()
            .build_as_child(owner)
            .unwrap();
        let state = Rc::new(RefCell::new(TabState::default()));
        let bridge = Rc::new(RefCell::new(BrowserSignals::default()));
        let routes = Routes::Fixture {
            origin: origin.to_owned(),
        };
        secure_tab(
            &view,
            dir,
            Kind::Destination(PersonalDestination::Bot),
            state.clone(),
            bridge.clone(),
            &routes,
        )
        .unwrap();
        (context, view, state, bridge)
    }
    #[::core::prelude::v1::test]
    fn personal_native_webview_retains_hidden_document_and_isolates_profiles() {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap() };
        let mut seed = [0u8; 16];
        getrandom::fill(&mut seed).unwrap();
        let temp = std::env::temp_dir().join(format!(
            "musebench-personal-fixture-{:032x}",
            u128::from_le_bytes(seed)
        ));
        std::fs::create_dir(&temp).unwrap();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let server = LocalServer::start();
            let blocked = LocalServer::start();
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("STATIC"),
                    w!("Personal fixture"),
                    WS_OVERLAPPED,
                    0,
                    0,
                    800,
                    600,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .unwrap();
            let owner = Owner(hwnd);
            let (mut context_a, view_a, state_a, signals_a) =
                make_view(&owner, &temp.join("a"), &server.origin());
            let page = format!("{}/page", server.origin());
            view_a.load_url(&page).unwrap();
            loaded(&view_a, &page);
            assert_eq!(evaluate(&view_a, "typeof window.ipc"), "\"undefined\"");
            assert_eq!(
                evaluate(
                    &view_a,
                    "localStorage.setItem('fixture','retained'); localStorage.getItem('fixture')"
                ),
                "\"retained\""
            );
            let marker = format!("marker-{:032x}", u128::from_le_bytes(seed));
            let setup = format!(
                "document.body.innerHTML='<input id=unsaved>';document.getElementById('unsaved').value='not saved';window.__personalFixture='{}';true",
                marker
            );
            assert_eq!(evaluate(&view_a, &setup), "true");
            view_a.set_visible(false).unwrap();
            view_a.set_visible(true).unwrap();
            state_a.borrow_mut().visible = true;
            assert_eq!(
                evaluate(&view_a, "localStorage.getItem('fixture')"),
                "\"retained\""
            );
            let retained:serde_json::Value=serde_json::from_str(&evaluate(&view_a,"({value:document.getElementById('unsaved').value,marker:window.__personalFixture})")).unwrap();
            assert_eq!(retained["value"], "not saved");
            assert_eq!(retained["marker"], marker);
            let open = format!(
                "setTimeout(()=>window.open('{}/popup','_blank'),0);true",
                server.origin()
            );
            view_a.evaluate_script(&open).unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while signals_a.borrow().popup.is_none() && Instant::now() < until {
                pump();
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                signals_a.borrow().popup.is_some(),
                "same-origin popup was not intercepted"
            );
            let pending = { signals_a.borrow_mut().popup.take() }.unwrap();
            assert!(can_answer(&pending, &state_a.borrow()));
            let env = unsafe {
                view_a
                    .webview()
                    .cast::<ICoreWebView2_2>()
                    .unwrap()
                    .Environment()
                    .unwrap()
            };
            let mut account_context = WebContext::new(Some(temp.join("a")));
            let account = WebViewBuilder::new_with_web_context(&mut account_context)
                .without_host_ipc()
                .with_visible(false)
                .with_focused(false)
                .with_devtools(false)
                .with_clipboard(false)
                .with_environment(env)
                .build_as_child(&owner)
                .unwrap();
            let account_state = Rc::new(RefCell::new(TabState::default()));
            secure_tab(
                &account,
                &temp.join("a"),
                Kind::Account,
                account_state.clone(),
                signals_a.clone(),
                &Routes::Fixture {
                    origin: server.origin(),
                },
            )
            .unwrap();
            pending.attach(&account.webview()).unwrap();
            let popup_page = format!("{}/popup", server.origin());
            loaded(&account, &popup_page);
            assert_eq!(evaluate(&account, "typeof window.ipc"), "\"undefined\"");
            assert_eq!(evaluate(&account, "window.opener !== null"), "true");
            assert_eq!(
                evaluate(
                    &account,
                    "window.opener.__personalReturned='confirmed';true"
                ),
                "true"
            );
            assert_eq!(
                evaluate(&view_a, "window.__personalReturned"),
                "\"confirmed\""
            );
            account_state.borrow_mut().visible = true;
            signals_a.borrow_mut().notice = "";
            let nested = format!(
                "setTimeout(()=>window.open('{}/nested','_blank'),0);true",
                server.origin()
            );
            account.evaluate_script(&nested).unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while signals_a.borrow().notice.is_empty() && Instant::now() < until {
                pump();
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                signals_a.borrow().notice,
                "The requested pop-up was blocked."
            );
            assert!(signals_a.borrow().popup.is_none());
            signals_a.borrow_mut().notice = "";
            let denied = format!(
                "setTimeout(()=>window.open('{}/popup','_blank'),0);true",
                blocked.origin()
            );
            view_a.evaluate_script(&denied).unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while signals_a.borrow().notice.is_empty() && Instant::now() < until {
                pump();
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                signals_a.borrow().notice,
                "The requested pop-up was blocked."
            );
            assert!(signals_a.borrow().popup.is_none());
            let until = Instant::now() + Duration::from_millis(1100);
            while Instant::now() < until {
                pump();
                std::thread::sleep(Duration::from_millis(10));
            }
            let popup_requests = blocked.requests.lock().unwrap().clone();
            eprintln!(
                "blocked popup: accepted sockets={}, HTTP requests={popup_requests:?}",
                blocked.hits.load(Ordering::Relaxed)
            );
            assert!(
                popup_requests.is_empty(),
                "blocked popup issued HTTP: {popup_requests:?}"
            );
            let shared = WebViewBuilder::new_with_web_context(&mut context_a)
                .with_visible(false)
                .with_focused(false)
                .with_devtools(false)
                .with_clipboard(false)
                .without_host_ipc()
                .build_as_child(&owner)
                .unwrap();
            let shared_state = Rc::new(RefCell::new(TabState::default()));
            let shared_signals = Rc::new(RefCell::new(BrowserSignals::default()));
            secure_tab(
                &shared,
                &temp.join("a"),
                Kind::Destination(PersonalDestination::Chat),
                shared_state,
                shared_signals,
                &Routes::Fixture {
                    origin: server.origin(),
                },
            )
            .unwrap();
            shared.load_url(&page).unwrap();
            loaded(&shared, &page);
            assert_eq!(
                evaluate(&shared, "localStorage.getItem('fixture')"),
                "\"retained\""
            );
            let (_context_b, view_b, state_b, signals_b) =
                make_view(&owner, &temp.join("b"), &server.origin());
            view_b.load_url(&page).unwrap();
            loaded(&view_b, &page);
            assert_eq!(evaluate(&view_b, "localStorage.getItem('fixture')"), "null");
            view_a
                .load_url(&format!("{}/blocked", blocked.origin()))
                .unwrap();
            let until = Instant::now() + Duration::from_millis(1200);
            while Instant::now() < until {
                pump();
                std::thread::sleep(Duration::from_millis(10));
            }
            let navigation_requests = blocked.requests.lock().unwrap().clone();
            eprintln!(
                "blocked navigation: accepted sockets={}, HTTP requests={navigation_requests:?}",
                blocked.hits.load(Ordering::Relaxed)
            );
            assert!(
                navigation_requests.is_empty(),
                "blocked navigation issued HTTP: {navigation_requests:?}"
            );
            assert_eq!(evaluate(&view_a, "location.href"), format!("\"{page}\""));
            // Hold a genuine popup deferral while the opener changes document.
            // A previous document must not be able to attach a new account view.
            state_b.borrow_mut().visible = true;
            let delayed = format!("setTimeout(()=>window.open('{}/expired-popup','_blank'),0);true", server.origin());
            view_b.evaluate_script(&delayed).unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while signals_b.borrow().popup.is_none() && Instant::now() < until {
                pump();
                std::thread::sleep(Duration::from_millis(10));
            }
            let expired = signals_b.borrow_mut().popup.take().expect("deferred fixture popup");
            assert!(can_answer(&expired, &state_b.borrow()));
            let next = format!("{}/updated", server.origin());
            view_b.load_url(&format!("{}/redirect-fixture", server.origin())).unwrap();
            let until = Instant::now() + Duration::from_secs(5);
            while can_answer(&expired, &state_b.borrow()) && Instant::now() < until {
                pump();
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(!can_answer(&expired, &state_b.borrow()));
            drop(expired);
            loaded(&view_b, &next);
            assert!(!server.requests.lock().unwrap().iter().any(|line| line.contains("/expired-popup")));

            let mut drain = BrowserDrain::default();
            drain.bind_browsers([view_a.webview(), shared.webview(), account.webview(), view_b.webview()].into_iter());
            assert!(!drain.unverifiable && drain.waiting());
            drop(view_b);
            drop(_context_b);
            drop(account);
            drop(account_context);
            drop(shared);
            drop(view_a);
            drop(context_a);
            wait_for_browser_exit(drain);
            let (context_c, view_c, _state_c, _signals_c) =
                make_view(&owner, &temp.join("a"), &server.origin());
            view_c.load_url(&page).unwrap();
            loaded(&view_c, &page);
            assert_eq!(
                evaluate(&view_c, "localStorage.getItem('fixture')"),
                "\"retained\""
            );
            let cold:serde_json::Value=serde_json::from_str(&evaluate(&view_c,"({input:document.getElementById('unsaved')===null,marker:typeof window.__personalFixture})")).unwrap();
            assert_eq!(cold["input"], true);
            assert_eq!(cold["marker"], "undefined");
            let mut reopened = BrowserDrain::default();
            reopened.bind_browsers(std::iter::once(view_c.webview()));
            assert!(!reopened.unverifiable && reopened.waiting());
            drop(view_c);
            drop(context_c);
            wait_for_browser_exit(reopened);
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
        }));
        unsafe { CoUninitialize() };
        let base = std::fs::canonicalize(std::env::temp_dir()).ok();
        let target = std::fs::canonicalize(&temp).ok();
        if target.as_ref().and_then(|p| p.parent()) == base.as_deref()
            && temp
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.starts_with("musebench-personal-fixture-"))
        {
            let _ = std::fs::remove_dir_all(&temp);
        }
        if let Err(e) = result {
            std::panic::resume_unwind(e)
        }
    }
}
