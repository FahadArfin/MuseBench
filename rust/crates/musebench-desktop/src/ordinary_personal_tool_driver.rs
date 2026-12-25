//! Only the original Muse dock's named navigation controls are addressable.
//! No page script, account data, text extraction, or operating system input.
use super::tool_navigation::{Control, Decision, Navigation, Observation, Tool};
use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{cell::Cell, collections::BTreeSet};
use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, take_pwstr};
use windows::core::PWSTR;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ServiceStatus {
    Waiting,
    Running,
    Confirmed,
    Unavailable,
    Uncertain,
}

#[derive(Clone)]
pub(super) struct ServiceRequest {
    pub(super) tool: Tool,
    pub(super) status: Rc<Cell<ServiceStatus>>,
    allowed: Rc<Cell<bool>>,
    attempted: Rc<Cell<bool>>,
    deadline: Instant,
    owner_hwnd: isize,
    selected: Rc<dyn Fn() -> bool>,
    reported: ServiceStatus,
    document: Option<u64>,
}
impl ServiceRequest {
    pub(super) fn new(
        tool: Tool,
        allowed: Rc<Cell<bool>>,
        deadline: Instant,
        owner_hwnd: isize,
        selected: Rc<dyn Fn() -> bool>,
    ) -> Self {
        Self {
            tool,
            allowed,
            deadline,
            owner_hwnd,
            selected,
            status: Rc::new(Cell::new(ServiceStatus::Waiting)),
            attempted: Rc::new(Cell::new(false)),
            reported: ServiceStatus::Waiting,
            document: None,
        }
    }
    pub(super) fn cancel(&self) {
        self.allowed.set(false);
        self.status.set(if self.attempted.get() {
            ServiceStatus::Uncertain
        } else {
            ServiceStatus::Unavailable
        });
    }
}

impl Pane {
    pub(super) fn may_open_service(&self, kind: Kind) -> bool {
        let Kind::Tool(tool) = kind else { return true };
        self.visible
            && !self.unknown
            && !self.closing
            && self.selected == Some(kind)
            && self.tab(Kind::Account).is_none()
            && self.signals.borrow().popup.is_none()
            && self.service.as_ref().is_some_and(|request| {
                request.tool == tool
                    && request.allowed.get()
                    && Instant::now() < request.deadline
                    && crate::ordinary_startup_view::read_control::owned_visible(request.owner_hwnd)
            })
    }
    pub(in crate::ordinary_startup_view) fn service_result(&self, id: &str) -> Option<bool> {
        let Some(request) = self.service.as_ref() else {
            return Some(false);
        };
        if request.tool.id() != id || self.selected != Some(Kind::Tool(request.tool)) {
            return Some(false);
        }
        let state = self
            .tab(Kind::Tool(request.tool))
            .map(|tab| tab.state.borrow());
        match request.status.get() {
            ServiceStatus::Confirmed => Some(
                request.allowed.get()
                    && state.is_some_and(|s| {
                        Some(s.navigation) == request.document
                            && s.visible
                            && !s.closed
                            && s.committed_site
                            && !s.loading
                            && !s.failed
                            && !s.auth
                            && !s.expired
                    }),
            ),
            ServiceStatus::Unavailable | ServiceStatus::Uncertain => Some(false),
            _ => None,
        }
    }
    pub(super) fn poll_service(&mut self, cx: &App) -> bool {
        let Some(request) = self.service.as_ref() else {
            return false;
        };
        let tool = request.tool;
        let kind = Kind::Tool(tool);
        if !self.visible
            || self.selected != Some(kind)
            || self.unknown
            || self.closing
            || !request.allowed.get()
            || self.tab(Kind::Account).is_some()
            || self.signals.borrow().popup.is_some()
        {
            request.cancel();
        } else if request.status.get() == ServiceStatus::Waiting {
            if Instant::now() >= request.deadline {
                request.cancel();
            } else if let Some(tab) = self.tab(kind) {
                let state = tab.state.borrow();
                if state.failed || state.auth || state.expired || state.closed {
                    request.cancel();
                } else if state.visible
                    && state.committed_site
                    && !state.loading
                    && state.navigation != 0
                {
                    let nav = state.navigation;
                    drop(state);
                    let web = tab.view.read(cx).raw().webview();
                    let routes = Routes::Official;
                    #[cfg(test)]
                    let routes = self.fixture_routes.clone().unwrap_or(routes);
                    let driver = Driver {
                        web,
                        state: tab.state.clone(),
                        signals: self.signals.clone(),
                        routes,
                        request: request.clone(),
                        navigation: nav,
                        executor: cx.background_executor().clone(),
                    };
                    request.status.set(ServiceStatus::Running);
                    self.service.as_mut().unwrap().document = Some(nav);
                    cx.foreground_executor()
                        .spawn(async move {
                            driver.run().await;
                        })
                        .detach();
                }
            }
        }
        let request = self.service.as_mut().unwrap();
        let status = request.status.get();
        if status == request.reported {
            return false;
        }
        request.reported = status;
        self.message = match status {
            ServiceStatus::Waiting | ServiceStatus::Running => "Opening the Muse shortcut…",
            ServiceStatus::Confirmed => match tool {
                Tool::Search => "Muse Search is open.",
                Tool::Feed => "Muse Feed is open.",
                Tool::Spaces => "",
                Tool::Library => "Muse Library is open.",
            },
            ServiceStatus::Unavailable if tool == Tool::Spaces => "Open Spaces or Library in Muse after signing in.",
            ServiceStatus::Unavailable => "This shortcut is unavailable on the current Muse page.",
            ServiceStatus::Uncertain => {
                "Muse could not confirm the shortcut. Check the page before trying again."
            }
        }
        .into();
        true
    }
}
struct Driver {
    web: ICoreWebView2,
    state: Rc<RefCell<TabState>>,
    signals: Rc<RefCell<BrowserSignals>>,
    routes: Routes,
    request: ServiceRequest,
    navigation: u64,
    executor: BackgroundExecutor,
}
impl Driver {
    fn route(&self) -> Result<[u8; 32], ()> {
        if !(self.request.selected)()
            || !crate::ordinary_startup_view::read_control::owned_visible(self.request.owner_hwnd)
        {
            return Err(());
        }
        let s = self.state.borrow();
        if Instant::now() >= self.request.deadline
            || !self.request.allowed.get()
            || !s.visible
            || s.closed
            || s.loading
            || s.failed
            || s.auth
            || s.expired
            || !s.committed_site
            || s.navigation != self.navigation
        {
            return Err(());
        }
        let signals = self.signals.borrow();
        if signals.popup.is_some() || signals.invalidate.is_some() {
            return Err(());
        }
        let mut raw = PWSTR::null();
        unsafe {
            self.web.Source(&mut raw).map_err(|_| ())?;
        }
        let url = take_pwstr(raw);
        let approved = match &self.routes {
            Routes::Official => {
                musebench_core::personal_browser::display_origin(&url).as_deref()
                    == Some("https://muse.ai")
            }
            #[cfg(test)]
            Routes::Fixture { origin } => security::fixture_url(origin, &url),
        };
        if !approved || url.len() > 16384 {
            return Err(());
        }
        let path = url
            .split_once("://")
            .and_then(|(_, v)| v.split_once('/'))
            .map(|(_, v)| v.split(['/', '?', '#']).next().unwrap_or(""))
            .unwrap_or("");
        if ["login", "signin", "sign-in", "auth", "oauth", "signup"]
            .iter()
            .any(|p| p.eq_ignore_ascii_case(path))
        {
            return Err(());
        }
        Ok(Sha256::digest(url.as_bytes()).into())
    }
    // This closed set is called only with arguments derived from fixed selectors
    // and handles returned by the current top document's DOM agent.
    async fn call(&self, method: &'static str, params: Value) -> Result<Value, ()> {
        bounded_document_call(&self.web,&self.executor,method,params,||self.route().map(|_|())).await
    }
}

pub(super) async fn bounded_document_call(
    web: &ICoreWebView2,
    executor: &BackgroundExecutor,
    method: &'static str,
    params: Value,
    current: impl Fn() -> Result<(), ()>,
) -> Result<Value, ()> {
        current()?;
        // Submission borrows the WebView on the UI executor. The completion
        // owns its sender and parsed reply; cancellation drops the receiver.
        let (tx, rx) = async_channel::bounded(1);
        unsafe {
            web
                .CallDevToolsProtocolMethod(
                    &HSTRING::from(method),
                    &HSTRING::from(params.to_string()),
                    &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                        move |hr, raw| {
                            let value = if hr.is_ok() && raw.len() <= 192 * 1024 {
                                serde_json::from_str::<Value>(&raw).ok()
                            } else {
                                None
                            };
                            let _ = tx.try_send(value);
                            Ok(())
                        },
                    )),
                )
                .map_err(|_| ())?;
        }
        loop {
            current()?;
            match rx.try_recv() {
                Ok(Some(result)) if result.get("error").is_none() => return Ok(result),
                Err(async_channel::TryRecvError::Empty) => {
                    executor.timer(Duration::from_millis(4)).await
                }
                _ => return Err(()),
            }
        }
    }
impl Driver {
    async fn root(&self) -> Result<u64, ()> {
        let existing = self.state.borrow().service_document;
        if let Some((nav, root)) = existing {
            if nav == self.navigation {
                return Ok(root);
            }
        }
        self.call("DOM.enable", json!({})).await?;
        self.call("CSS.enable", json!({})).await?;
        let report = self
            .call("DOM.getDocument", json!({"depth":0,"pierce":false}))
            .await?;
        if report["root"]["nodeType"] != 9 {
            return Err(());
        }
        let root = report["root"]["nodeId"]
            .as_u64()
            .filter(|n| *n != 0)
            .ok_or(())?;
        self.state.borrow_mut().service_document = Some((self.navigation, root));
        Ok(root)
    }
    async fn nodes(&self, root: u64, selector: &str) -> Result<Vec<u64>, ()> {
        let result = self
            .call(
                "DOM.querySelectorAll",
                json!({"nodeId":root,"selector":selector}),
            )
            .await?;
        let list = result["nodeIds"]
            .as_array()
            .filter(|v| v.len() <= 64)
            .ok_or(())?;
        list.iter()
            .map(|n| n.as_u64().filter(|n| *n > 0).ok_or(()))
            .collect()
    }
    async fn point(&self, node: u64) -> Result<Option<(i64, i64)>, ()> {
        let styles = self
            .call("CSS.getComputedStyleForNode", json!({"nodeId":node}))
            .await?;
        let values = styles["computedStyle"].as_array().ok_or(())?;
        for (key, hidden) in [
            ("display", &["none"][..]),
            ("visibility", &["hidden", "collapse"][..]),
            ("opacity", &["0"][..]),
        ] {
            let value = values
                .iter()
                .find(|v| v["name"] == key)
                .and_then(|v| v["value"].as_str())
                .ok_or(())?;
            if hidden.contains(&value) {
                return Ok(None);
            }
        }
        let box_model = self.call("DOM.getBoxModel", json!({"nodeId":node})).await?;
        let quad = box_model["model"]["border"]
            .as_array()
            .filter(|q| q.len() == 8)
            .ok_or(())?;
        let points = quad
            .iter()
            .map(|n| {
                n.as_f64()
                    .filter(|v| v.is_finite() && v.abs() < 1_000_000.)
                    .ok_or(())
            })
            .collect::<Result<Vec<_>, _>>()?;
        if (points[0] - points[4]).abs() < 2. || (points[1] - points[5]).abs() < 2. {
            return Ok(None);
        }
        Ok(Some((
            ((points[0] + points[2] + points[4] + points[6]) / 4.).round() as i64,
            ((points[1] + points[3] + points[5] + points[7]) / 4.).round() as i64,
        )))
    }
    async fn observe(&self, root: u64) -> Result<Observation, ()> {
        let dock = self.nodes(root, "[data-hatch-dock]").await?;
        let control = if let [dock] = dock.as_slice() {
            let selector = self.request.tool.selector();
            let controls = self.nodes(*dock, selector).await?;
            if let [node] = controls.as_slice() {
                if self.point(*node).await?.is_none() {
                    None
                } else {
                    let flags = format!(
                        "{selector}:is([aria-expanded=true],[aria-selected=true],[aria-current]:not([aria-current=false]):not([aria-current=\"\"]),[data-active=true],[data-state=active],[data-state=open],[aria-pressed=true])"
                    );
                    let active = self.nodes(*dock, &flags).await?.as_slice() == [*node];
                    let disabled =
                        format!("{selector}:is(:disabled,[disabled],[aria-disabled=true])");
                    let enabled = self.nodes(*dock, &disabled).await?.is_empty();
                    Some(Control {
                        node: *node,
                        enabled,
                        active,
                    })
                }
            } else {
                None
            }
        } else {
            None
        };
        let mut dialogs = BTreeSet::new();
        let list = self.nodes(root, "[role=dialog]:not([hidden])").await?;
        if list.len() > 32 {
            return Err(());
        }
        for node in list {
            if self.point(node).await?.is_some() {
                dialogs.insert(node);
            }
        }
        Ok(Observation {
            tab: Rc::as_ptr(&self.state) as usize as u64,
            document: self.navigation,
            authorized: true,
            visible: true,
            route: self.route()?,
            control,
            dialogs,
        })
    }
    async fn hit_control(&self, root: u64, node: u64, x: i64, y: i64) -> Result<(), ()> {
        let selector = self.request.tool.selector();
        let docks = self.nodes(root, "[data-hatch-dock]").await?;
        let [dock] = docks.as_slice() else {
            return Err(());
        };
        let enabled =
            format!("{selector}:not(:disabled):not([disabled]):not([aria-disabled=true])");
        if self.nodes(*dock, &enabled).await?.as_slice() != [node] {
            return Err(());
        }
        let hit = self
            .call(
                "DOM.getNodeForLocation",
                json!({"x":x,"y":y,"includeUserAgentShadowDOM":false}),
            )
            .await?;
        let target = if let Some(front) = hit["nodeId"].as_u64().filter(|n| *n != 0) {
            front
        } else {
            let backend = hit["backendNodeId"]
                .as_u64()
                .filter(|n| *n != 0)
                .ok_or(())?;
            let resolved = self
                .call(
                    "DOM.pushNodesByBackendIdsToFrontend",
                    json!({"backendNodeIds":[backend]}),
                )
                .await?;
            resolved["nodeIds"]
                .as_array()
                .filter(|ids| ids.len() == 1)
                .and_then(|ids| ids[0].as_u64())
                .filter(|n| *n != 0)
                .ok_or(())?
        };
        if target != node && !self.nodes(node, "*").await?.contains(&target) {
            return Err(());
        }
        Ok(())
    }
    async fn activate(&self, root: u64, node: u64) -> Result<(), ()> {
        let (x, y) = self.point(node).await?.ok_or(())?;
        if x < 0 || y < 0 {
            return Err(());
        }
        let route = self.route()?;
        for (phase, buttons) in [("mousePressed", 1), ("mouseReleased", 0)] {
            self.hit_control(root, node, x, y).await?;
            if self.route()? != route {
                return Err(());
            }
            self.request.attempted.set(true);
            self.call(
                "Input.dispatchMouseEvent",
                json!({"type":phase,"x":x,"y":y,"button":"left","buttons":buttons,"clickCount":1}),
            )
            .await?;
        }
        Ok(())
    }
    async fn perform(&self) -> Result<(), ()> {
        let root = self.root().await?;
        // NavigationCompleted can precede a hydrated provider dock. Only poll
        // for its presence; this stage never activates a control.
        loop {
            match self.nodes(root, "[data-hatch-dock]").await?.as_slice() {
                [_] => break,
                [] => self.executor.timer(Duration::from_millis(80)).await,
                _ => return Err(()),
            }
        }
        let mut navigation = Navigation::new(
            self.request.tool,
            Rc::as_ptr(&self.state) as usize as u64,
            self.navigation,
        );
        let mut until = self.request.deadline;
        let mut attempted_from = None;
        loop {
            if Instant::now() >= until {
                let _ = navigation.expire();
                return Err(());
            }
            let observation = self.observe(root).await?;
            if !self.request.attempted.get() {
                let prior = self.state.borrow();
                let unchanged = prior.service_witness.as_ref() == Some(&observation);
                // A retained Feed or Library can reload its exact, previously
                // confirmed route. Never infer a route from the action name.
                let verified_route = self.request.tool != Tool::Search
                    && prior.service_verified_route == Some(observation.route)
                    && observation.control.is_some();
                drop(prior);
                if unchanged || verified_route {
                    self.state.borrow_mut().service_witness = Some(observation);
                    return Ok(());
                }
            }
            match navigation.observe(observation.clone()) {
                Decision::Complete => {
                    let mut state = self.state.borrow_mut();
                    if self.request.tool != Tool::Search
                        && attempted_from.is_some_and(|prior| prior != observation.route)
                    {
                        state.service_verified_route = Some(observation.route);
                    }
                    state.service_witness = Some(observation);
                    return Ok(());
                }
                Decision::Activate(node) => {
                    attempted_from = Some(observation.route);
                    self.activate(root, node).await?;
                    until = until.min(Instant::now() + Duration::from_millis(1500));
                }
                Decision::Wait => (),
                _ => return Err(()),
            }
            self.executor.timer(Duration::from_millis(60)).await;
        }
    }
    async fn run(self) {
        let result = self.perform().await;
        if result.is_ok() && self.route().is_ok() {
            self.request.status.set(ServiceStatus::Confirmed);
        } else {
            self.request.cancel();
            self.state.borrow_mut().service_witness = None;
        }
    }
}
