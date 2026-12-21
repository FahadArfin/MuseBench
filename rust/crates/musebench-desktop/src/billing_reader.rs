//! Opt-in, field-scoped reader for a dedicated Meta billing document.
use super::*;
use musebench_core::billing::{parse_billing_text, BillingAmounts};
use serde_json::{json, Value};
use webview2_com::{
    take_pwstr, CallDevToolsProtocolMethodCompletedHandler,
    DevToolsProtocolEventReceivedEventHandler, FrameChildFrameCreatedEventHandler,
    FrameCreatedEventHandler, FrameDestroyedEventHandler,
};
use windows::core::PWSTR;

#[path = "billing_reader_projection.rs"]
mod projection;

#[derive(Clone)]
pub(crate) struct BillingObservation {
    pub amounts: BillingAmounts,
    pub account_id: Option<String>,
    page: std::rc::Weak<RefCell<PageState>>,
    revision: u64,
    source: String,
}

impl BillingWindows {
    pub(crate) fn open_reader(&mut self, cx: &mut App) -> Result<(), String> {
        self.open(Destination::Reader, cx)
    }

    pub(crate) fn observe_reader<T: 'static>(&self, cx: &mut Context<T>) -> Option<Subscription> {
        let (_, reader) = self.windows.get(&Destination::Reader)?;
        Some(cx.observe(reader, |_, _, cx| cx.notify()))
    }

    pub(crate) fn read_billing(
        &self,
        cx: &mut App,
    ) -> Option<async_channel::Receiver<Option<BillingObservation>>> {
        let (_, entity) = self.windows.get(&Destination::Reader)?;
        entity.update(cx, |window, cx| {
            if window.closing || window.session.borrow().closing {
                return None;
            }
            let web = window.view.as_ref()?.read(cx).raw().webview();
            let routes = window.session.borrow().routes.clone();
            let source = source(&web)?;
            let account_id = team(&source)?;
            if !routes.reader_path(&source, false) {
                return None;
            }
            let page = window.page.clone();
            let revision = page.borrow().revision;
            if page.borrow().reading || !current(&page, revision) {
                return None;
            }
            page.borrow_mut().reading = true;
            let (tx, rx) = async_channel::bounded(1);
            let executor = cx.background_executor().clone();
            cx.foreground_executor()
                .spawn(async move {
                    let read = Read {
                        web,
                        page: page.clone(),
                        revision,
                        source: source.clone(),
                        routes,
                        executor,
                        deadline: Instant::now() + Duration::from_secs(2),
                    };
                    let value = read
                        .run()
                        .await
                        .and_then(|text| parse_billing_text(&text))
                        .map(|amounts| BillingObservation {
                            amounts,
                            account_id,
                            page: Rc::downgrade(&page),
                            revision,
                            source,
                        });
                    page.borrow_mut().reading = false;
                    let _ = tx.try_send(value);
                })
                .detach();
            Some(rx)
        })
    }

    pub(crate) fn billing_link_proof(
        &self,
        item: &BillingObservation,
        cx: &App,
    ) -> Option<(String, Arc<std::sync::atomic::AtomicBool>)> {
        let id = item.account_id.as_ref()?;
        if id.is_empty()
            || id.len() > 200
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            || !self.billing_observation_current(item, cx)
        {
            return None;
        }
        let page = item.page.upgrade()?;
        let proof = Arc::new(std::sync::atomic::AtomicBool::new(true));
        page.borrow_mut().link = LinkValidity(Arc::downgrade(&proof));
        self.session.borrow_mut().link = LinkValidity(Arc::downgrade(&proof));
        Some((id.clone(), proof))
    }

    pub(crate) fn billing_observation_current(&self, item: &BillingObservation, cx: &App) -> bool {
        let Some((_, entity)) = self.windows.get(&Destination::Reader) else {
            return false;
        };
        let window = entity.read(cx);
        !window.closing
            && !window.session.borrow().closing
            && item.page.upgrade().is_some_and(|page| {
                Rc::ptr_eq(&page, &window.page) && current(&page, item.revision)
            })
            && window
                .view
                .as_ref()
                .and_then(|v| source(&v.read(cx).raw().webview()))
                .as_ref()
                == Some(&item.source)
    }
}

fn current(page: &RefCell<PageState>, revision: u64) -> bool {
    let s = page.borrow();
    !s.closed
        && !s.close_requested
        && s.reader_enabled
        && s.reader_committed
        && s.reader_loading_frames.is_empty()
        && !s.reader_tracking_lost
        && s.revision == revision
}
pub(super) fn source(web: &ICoreWebView2) -> Option<String> {
    let mut url = PWSTR::null();
    unsafe { web.Source(&mut url) }.ok()?;
    Some(take_pwstr(url))
}
pub(super) fn set_visible(window: &Window, visible: bool) -> bool {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{ShowWindow, SW_HIDE, SW_SHOW},
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    let _ = unsafe {
        ShowWindow(
            HWND(handle.hwnd.get() as *mut _),
            if visible { SW_SHOW } else { SW_HIDE },
        )
    };
    true
}
pub(super) fn allows(routes: &Routes, dest: Destination, raw: &str) -> bool {
    if !routes.allows(raw) {
        return false;
    }
    if dest != Destination::Reader {
        return true;
    }
    match routes {
        Routes::Official => url::Url::parse(raw).ok().is_some_and(|u| {
            matches!(
                u.host_str(),
                Some(
                    "dev.meta.ai"
                        | "billing.dev.meta.ai"
                        | "auth.meta.com"
                        | "auth.meta.ai"
                        | "accountscenter.meta.com"
                )
            )
        }),
        #[cfg(test)]
        Routes::Fixture(_) | Routes::ReaderFixture { .. } => true,
    }
}
impl Routes {
    fn reader_path(&self, raw: &str, embedded: bool) -> bool {
        if !allows(self, Destination::Reader, raw) {
            return false;
        }
        let Ok(url) = url::Url::parse(raw) else {
            return false;
        };
        let origin = match self {
            Self::Official => {
                if embedded {
                    "https://billing.dev.meta.ai"
                } else {
                    "https://dev.meta.ai"
                }
            }
            #[cfg(test)]
            Self::Fixture(origin) => origin,
            #[cfg(test)]
            Self::ReaderFixture {
                top,
                embedded: inner,
            } => {
                if embedded {
                    inner
                } else {
                    top
                }
            }
        };
        url.origin().ascii_serialization() == origin
            && if embedded {
                url.path() == "/payment_settings/"
            } else {
                matches!(url.path(), "/billing" | "/billing/")
            }
    }
}
fn team(raw: &str) -> Option<Option<String>> {
    let url = url::Url::parse(raw).ok()?;
    let mut teams = url.query_pairs().filter(|(k, _)| k == "team_id");
    let value = teams.next().map(|(_, v)| v.into_owned());
    if teams.next().is_some()
        || value
            .as_ref()
            .is_some_and(|v| v.len() > 256 || v.chars().any(char::is_control))
    {
        return None;
    }
    Some(value.filter(|v| !v.is_empty()))
}
fn invalidate(page: &RefCell<PageState>) {
    let mut s = page.borrow_mut();
    s.link.revoke();
    s.revision = s.revision.wrapping_add(1);
    s.changed = true;
}
fn watch_frame(
    frame: ICoreWebView2Frame,
    page: Rc<RefCell<PageState>>,
) -> windows::core::Result<()> {
    let track = frame.cast::<ICoreWebView2Frame7>()?;
    let gone = page.clone();
    unsafe {
        let nav = frame.cast::<ICoreWebView2Frame2>()?;
        let mut id = 0;
        frame.cast::<ICoreWebView2Frame5>()?.FrameId(&mut id)?;
        let start = page.clone();
        nav.add_NavigationStarting(
            &webview2_com::FrameNavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(a) = args {
                    let mut n = 0;
                    a.NavigationId(&mut n)?;
                    start.borrow_mut().reader_loading_frames.insert(id, n);
                    invalidate(&start);
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let end = page.clone();
        nav.add_NavigationCompleted(
            &webview2_com::FrameNavigationCompletedEventHandler::create(Box::new(
                move |_, args| {
                    if let Some(a) = args {
                        let mut n = 0;
                        a.NavigationId(&mut n)?;
                        let mut s = end.borrow_mut();
                        if s.reader_loading_frames.get(&id) == Some(&n) {
                            s.reader_loading_frames.remove(&id);
                        }
                        drop(s);
                        invalidate(&end);
                    }
                    Ok(())
                },
            )),
            &mut 0,
        )?;
        frame.add_Destroyed(
            &FrameDestroyedEventHandler::create(Box::new(move |_, _| {
                gone.borrow_mut().reader_loading_frames.remove(&id);
                let count = gone.borrow().reader_frames;
                gone.borrow_mut().reader_frames = count.saturating_sub(1);
                invalidate(&gone);
                Ok(())
            })),
            &mut 0,
        )?;
        let next = page.clone();
        track.add_FrameCreated(
            &FrameChildFrameCreatedEventHandler::create(Box::new(move |_, args| {
                observe_frame(args, next.clone());
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}
fn observe_frame(args: Option<ICoreWebView2FrameCreatedEventArgs>, page: Rc<RefCell<PageState>>) {
    invalidate(&page);
    let mut s = page.borrow_mut();
    s.reader_frames = s.reader_frames.saturating_add(1);
    let overflow = s.reader_frames > 64;
    drop(s);
    if overflow
        || args
            .and_then(|a| unsafe { a.Frame() }.ok())
            .is_none_or(|f| watch_frame(f, page.clone()).is_err())
    {
        page.borrow_mut().reader_tracking_lost = true;
    }
}
pub(super) fn install(
    web: &ICoreWebView2,
    page: Rc<RefCell<PageState>>,
) -> Result<(), BrowserError> {
    let count = page.clone();
    unsafe {
        web.cast::<ICoreWebView2_4>()?.add_FrameCreated(
            &FrameCreatedEventHandler::create(Box::new(move |_, args| {
                observe_frame(args, count.clone());
                Ok(())
            })),
            &mut 0,
        )?;
        for name in [
            "Page.frameNavigated",
            "Page.navigatedWithinDocument",
            "Page.frameDetached",
            "Page.frameAttached",
        ] {
            let s = page.clone();
            web.GetDevToolsProtocolEventReceiver(&HSTRING::from(name))?
                .add_DevToolsProtocolEventReceived(
                    &DevToolsProtocolEventReceivedEventHandler::create(Box::new(move |_, _| {
                        invalidate(&s);
                        Ok(())
                    })),
                    &mut 0,
                )?;
        }
        web.CallDevToolsProtocolMethod(
            &HSTRING::from("Page.enable"),
            &HSTRING::from("{}"),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, _| {
                page.borrow_mut().reader_enabled = hr.is_ok();
                invalidate(&page);
                Ok(())
            })),
        )?;
    }
    Ok(())
}

#[derive(PartialEq, Eq)]
struct Frame {
    id: String,
    loader: String,
    url: String,
}
struct Read {
    web: ICoreWebView2,
    page: Rc<RefCell<PageState>>,
    revision: u64,
    source: String,
    routes: Routes,
    executor: BackgroundExecutor,
    deadline: Instant,
}
impl Read {
    fn valid(&self) -> bool {
        Instant::now() < self.deadline
            && current(&self.page, self.revision)
            && source(&self.web).as_ref() == Some(&self.source)
    }
    async fn call(&self, method: &'static str, params: Value) -> Option<Value> {
        self.call_in(None, method, params).await
    }
    async fn call_in(
        &self,
        session: Option<&str>,
        method: &'static str,
        params: Value,
    ) -> Option<Value> {
        if !self.valid() {
            return None;
        }
        let (tx, rx) = async_channel::bounded(1);
        unsafe {
            let completion =
                CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, raw| {
                    let result = if hr.is_ok() && raw.len() <= 128 * 1024 {
                        serde_json::from_str::<Value>(&raw).ok()
                    } else {
                        None
                    };
                    let _ = tx.try_send(result);
                    Ok(())
                }));
            let method = HSTRING::from(method);
            let params = HSTRING::from(params.to_string());
            if let Some(session) = session {
                self.web
                    .cast::<ICoreWebView2_11>()
                    .ok()?
                    .CallDevToolsProtocolMethodForSession(
                        &HSTRING::from(session),
                        &method,
                        &params,
                        &completion,
                    )
                    .ok()?;
            } else {
                self.web
                    .CallDevToolsProtocolMethod(&method, &params, &completion)
                    .ok()?;
            }
        }
        loop {
            if !self.valid() {
                return None;
            }
            match rx.try_recv() {
                Ok(Some(v)) if v.get("error").is_none() => return Some(v),
                Err(async_channel::TryRecvError::Empty) => {
                    self.executor.timer(Duration::from_millis(4)).await
                }
                _ => return None,
            }
        }
    }
    async fn target(&self) -> Option<Frame> {
        let tree = self.call("Page.getFrameTree", json!({})).await?;
        let mut nodes = vec![tree.get("frameTree")?];
        let mut root = None;
        let mut found = None;
        let mut count = 0;
        let top_team = team(&self.source)?;
        while let Some(node) = nodes.pop() {
            count += 1;
            if count > 65 {
                return None;
            }
            let f = node.get("frame")?;
            let raw = format!(
                "{}{}",
                f["url"].as_str()?,
                f["urlFragment"].as_str().unwrap_or("")
            );
            let frame = Frame {
                id: f["id"].as_str()?.into(),
                loader: f["loaderId"].as_str()?.into(),
                url: raw,
            };
            if count == 1 {
                if frame.url != self.source || !self.routes.reader_path(&frame.url, false) {
                    return None;
                }
                root = Some(frame);
            } else if self.routes.reader_path(&frame.url, true)
                && (top_team.is_none() || team(&frame.url)? == top_team)
            {
                if found.replace(frame).is_some() {
                    return None;
                }
            }
            if let Some(children) = node.get("childFrames") {
                nodes.extend(children.as_array()?);
            }
        }
        if self.page.borrow().reader_frames + 1 != count {
            return None;
        }
        found.or(root)
    }
    async fn run(&self) -> Option<String> {
        let frame = self.target().await?;
        let embedded = self.routes.reader_path(&frame.url, true);
        let text = projection::project(self, &frame, embedded).await?;
        if text.len() > 8192 || self.target().await? != frame {
            return None;
        }
        Some(text)
    }
}
