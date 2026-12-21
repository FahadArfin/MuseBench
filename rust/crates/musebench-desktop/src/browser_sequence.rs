// Fixed fixture actions only. No script, file path, command or message is accepted from a page/port.
use super::*;
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Instant};

const READ: &str = "(()=>({ready:!!document.querySelector('textarea#draft'),origin:location.origin,path:location.pathname,stored:localStorage.getItem('draft'),cookie:document.cookie,focus:document.activeElement.id,ipcType:typeof window.ipc}))()";
const WRITE_A: &str = "(()=>{let e=document.querySelector('textarea#draft');if(!e)return{ready:false};e.value='fixture-A-🧭';e.focus();document.querySelector('#remember').click();return{ready:true,origin:location.origin,stored:localStorage.getItem('draft'),cookie:document.cookie,focus:document.activeElement.id}})()";
const WRITE_B: &str = "(()=>{let e=document.querySelector('textarea#draft');if(!e)return{ready:false};e.value='fixture-B-🧭';document.querySelector('#remember').click();return{ready:true,origin:location.origin,stored:localStorage.getItem('draft'),cookie:document.cookie}})()";
const READ_POPUP: &str = "(()=>{if(location.pathname!=='/popup')return{ready:false};let attempted=false;try{window.ipc?.postMessage(JSON.stringify({method:'draft.save',text:'DISPOSABLE POPUP REJECTION'}));attempted=typeof window.ipc?.postMessage==='function'}catch{}return{ready:true,origin:location.origin,path:location.pathname,opener:!!window.opener,stored:localStorage.getItem('draft'),ipcType:typeof window.ipc,attempted}})()";
const UPLOAD: &str = "(()=>{const input=document.querySelector('#upload');if(!input)return;const transfer=new DataTransfer();transfer.items.add(new File(['abc'],'disposable-fixture.txt',{type:'text/plain'}));input.files=transfer.files;input.dispatchEvent(new Event('change',{bubbles:true}))})()";
const READ_UPLOAD: &str = "(()=>{try{const state=JSON.parse(document.querySelector('#status').textContent);const receipt=JSON.parse(state.extra);return{ready:true,origin:location.origin,receipt}}catch{return{ready:false}}})()";
const READ_ATTACK: &str = "(()=>{if(location.pathname!=='/attack')return{ready:false};document.querySelector('#draft').click();document.querySelector('#process').click();document.querySelector('#oversize').click();let status=document.querySelector('#status').textContent;return{ready:true,origin:location.origin,ipcType:typeof window.ipc,attemptCount:(status.match(/IPC submitted/g)||[]).length,status}})()";
const ATTACK_NAVIGATION: &str = "(()=>{document.querySelector('a[href^=\"file:\"]').click();let image=new Image();image.src='https://fixture-blocked.invalid/never-fetch';document.body.appendChild(image)})()";
const PERMISSIONS: &str = "(()=>{if(location.pathname!=='/permissions')return{ready:false};for(const id of ['camera','mic','clipboard','notification'])document.getElementById(id).click();return{ready:true,origin:location.origin}})()";
const READ_PERMISSIONS: &str = "(()=>({ready:location.pathname==='/permissions',origin:location.origin,status:document.querySelector('#status')?.textContent}))()";

#[derive(Debug, Clone, Serialize)]
pub struct ProbeSnapshot {
    pub phase: u8,
    pub stage: &'static str,
    pub complete: bool,
    pub error: Option<String>,
    pub observations: BTreeMap<String, Value>,
}

pub(super) struct ProbeSequence {
    phase: u8,
    entered: Instant,
    started: Instant,
    pending: bool,
    tx: SyncSender<(String, String)>,
    rx: Receiver<(String, String)>,
    observations: BTreeMap<String, Value>,
    error: Option<String>,
    complete: bool,
}

impl ProbeSequence {
    pub(super) fn new() -> Self {
        let (tx, rx) = mpsc::sync_channel(4);
        Self {
            phase: 0,
            entered: Instant::now(),
            started: Instant::now(),
            pending: false,
            tx,
            rx,
            observations: BTreeMap::new(),
            error: None,
            complete: false,
        }
    }
    pub(super) fn snapshot(&self) -> ProbeSnapshot {
        ProbeSnapshot {
            phase: self.phase,
            stage: match self.phase {
                24 => "before-cycle-settle",
                25 | 26 => "cycling",
                27 => "complete",
                _ => "fixture-actions",
            },
            complete: self.complete,
            error: self.error.clone(),
            observations: self.observations.clone(),
        }
    }
    pub(super) fn ended(&self) -> bool {
        self.complete || self.error.is_some()
    }
    fn advance(&mut self) {
        self.phase += 1;
        self.entered = Instant::now();
        self.pending = false;
    }
    fn fail(&mut self, error: impl ToString) {
        self.error = Some(error.to_string());
        self.pending = false;
    }
    fn index(panel: &BrowserPanel, id: &str) -> Option<usize> {
        panel.tabs.iter().position(|tab| tab.id == id)
    }
    fn action(&mut self, panel: &BrowserPanel, id: &str, script: &'static str, cx: &App) {
        let result = Self::index(panel, id)
            .and_then(|index| panel.tabs[index].entity.as_ref())
            .ok_or("fixture view missing")
            .and_then(|entity| {
                entity
                    .read(cx)
                    .raw()
                    .evaluate_script(script)
                    .map_err(|_| "fixture script submission failed")
            });
        match result {
            Ok(()) => self.advance(),
            Err(error) => self.fail(error),
        }
    }
    fn navigate(&mut self, panel: &BrowserPanel, id: &str, url: String, cx: &App) {
        let result = Self::index(panel, id)
            .and_then(|index| panel.tabs[index].entity.as_ref())
            .ok_or("fixture view missing")
            .and_then(|entity| {
                entity
                    .read(cx)
                    .raw()
                    .load_url(&url)
                    .map_err(|_| "fixture navigation submission failed")
            });
        match result {
            Ok(()) => self.advance(),
            Err(error) => self.fail(error),
        }
    }
    fn read(
        &mut self,
        panel: &BrowserPanel,
        id: &str,
        key: &'static str,
        script: &'static str,
        cx: &App,
    ) {
        if self.pending {
            return;
        }
        let Some(entity) =
            Self::index(panel, id).and_then(|index| panel.tabs[index].entity.as_ref())
        else {
            return;
        };
        let tx = self.tx.clone();
        match entity
            .read(cx)
            .raw()
            .evaluate_script_with_callback(script, move |raw| {
                let _ = tx.try_send((key.into(), raw));
            }) {
            Ok(()) => self.pending = true,
            Err(error) => self.fail(error),
        }
    }
    // Called synchronously by tick on the GPUI window thread. The panel owns
    // each WebView2 controller throughout the call and BOOL is stack-owned.
    // The result contains only copied values; no COM pointer escapes.
    fn native_visibility(panel: &BrowserPanel) -> Value {
        let tabs: Vec<_> = panel.tabs.iter().map(|tab| {
            let mut visible = BOOL::default();
            let result = tab.controller.as_ref().map(|controller| unsafe { controller.IsVisible(&mut visible) });
            json!({"id":tab.id,"visible":visible.as_bool(),"readbackSucceeded":result.is_some_and(|result| result.is_ok())})
        }).collect();
        json!(tabs)
    }
    pub(super) fn tick(
        &mut self,
        panel: &mut BrowserPanel,
        window: &mut Window,
        cx: &mut Context<BrowserPanel>,
    ) {
        if self.complete || self.error.is_some() {
            return;
        }
        if self.started.elapsed() > Duration::from_secs(180)
            || self.entered.elapsed() > Duration::from_secs(if self.phase == 26 { 90 } else { 25 })
        {
            self.fail(format!(
                "fixed fixture sequence timed out in phase {}",
                self.phase
            ));
            cx.notify();
            return;
        }
        let Some(config) = panel.config.clone() else {
            self.fail("fixture origin configuration missing");
            return;
        };
        let primary = config.policy.origins[0].clone();
        let secondary = config
            .policy
            .origins
            .get(1)
            .cloned()
            .unwrap_or_else(|| primary.clone());
        while let Ok((key, raw)) = self.rx.try_recv() {
            self.pending = false;
            if raw.len() > 65536 {
                self.fail("fixture script result exceeded 64 KiB");
                return;
            }
            let value: Value = match serde_json::from_str(&raw) {
                Ok(value) => value,
                Err(error) => {
                    self.fail(error);
                    return;
                }
            };
            if value["ready"] != true {
                continue;
            }
            if self.phase == 10 && value["origin"] != secondary {
                continue;
            }
            self.observations.insert(key, value);
            self.advance();
            cx.notify();
        }
        match self.phase {
            0 => {
                // IO preparation is asynchronous: freeze settings evidence only after both native seeds exist.
                if !seeded_native_ready(
                    &panel
                        .tabs
                        .iter()
                        .map(|tab| tab.id.as_str())
                        .collect::<Vec<_>>(),
                ) {
                    return;
                }
                self.observations.insert(
                    "initialNativeEvents".into(),
                    serde_json::to_value(panel.evidence.snapshot()).unwrap_or(Value::Null),
                );
                self.read(panel, "cookie-A", "initialA", READ, cx);
            }
            1 => self.read(panel, "cookie-A", "writtenA", WRITE_A, cx),
            2 => {
                if let Some(index) = Self::index(panel, "cookie-B") {
                    panel.activate(index, cx);
                }
                self.read(panel, "cookie-B", "initialB", READ, cx);
            }
            3 => self.read(panel, "cookie-B", "writtenB", WRITE_B, cx),
            4 => {
                if let Some(index) = Self::index(panel, "cookie-A") {
                    panel.activate(index, cx);
                }
                self.read(panel, "cookie-A", "retainedA", READ, cx);
            }
            5 => {
                panel.overlay = true;
                panel.sync_visibility(false, cx);
                self.observations
                    .insert("overlayHidden".into(), Self::native_visibility(panel));
                self.advance();
                cx.notify();
            }
            6 if self.entered.elapsed() > Duration::from_millis(600) => {
                panel.overlay = false;
                panel.sync_visibility(true, cx);
                self.observations
                    .insert("overlayRestored".into(), Self::native_visibility(panel));
                self.advance();
                cx.notify();
            }
            7 => {
                if let Some(index) = Self::index(panel, "cookie-A") {
                    panel.active = Some(index);
                    panel.close_active(cx);
                }
                self.advance();
            }
            8 if self.entered.elapsed() > Duration::from_secs(1) => {
                if Self::index(panel, "cookie-A").is_none() {
                    panel.open_named("cookie-A", None, window, cx);
                }
                self.read(panel, "cookie-A", "reopenedA", READ, cx);
            }
            9 => self.navigate(panel, "cookie-A", primary.clone() + "/redirect", cx),
            10 => self.read(panel, "cookie-A", "redirected", READ, cx),
            11 => self.action(
                panel,
                "cookie-A",
                "document.querySelector('#popup').click()",
                cx,
            ),
            12 => {
                if let Some(id) = panel
                    .tabs
                    .iter()
                    .find(|tab| tab.id.starts_with("popup-"))
                    .map(|tab| tab.id.clone())
                {
                    self.read(panel, &id, "popup", READ_POPUP, cx);
                }
            }
            13 => {
                if let Some(index) = panel
                    .tabs
                    .iter()
                    .position(|tab| tab.id.starts_with("popup-"))
                {
                    panel.active = Some(index);
                    panel.close_active(cx);
                }
                if let Some(index) = Self::index(panel, "cookie-A") {
                    panel.activate(index, cx);
                }
                self.action(
                    panel,
                    "cookie-A",
                    "document.querySelector('a[download]').click()",
                    cx,
                );
            }
            14 => {
                if let Some(event) =
                    panel.evidence.snapshot().iter().find(|event| {
                        event.view == "cookie-A" && event.kind == "download-completed"
                    })
                {
                    self.observations.insert(
                        "download".into(),
                        serde_json::to_value(event).unwrap_or(Value::Null),
                    );
                    self.advance();
                }
            }
            15 => self.action(panel, "cookie-A", UPLOAD, cx),
            16 => self.read(panel, "cookie-A", "upload", READ_UPLOAD, cx),
            17 => self.navigate(panel, "cookie-A", primary.clone() + "/attack", cx),
            18 => self.read(panel, "cookie-A", "attack", READ_ATTACK, cx),
            19 => {
                self.action(panel, "cookie-A", ATTACK_NAVIGATION, cx);
                // An HTTP page's file click is rejected inside Chromium before NavigationStarting.
                // Also exercise the host navigation policy with a finite nonexistent fixture path.
                if let Some(entity) = Self::index(panel, "cookie-A")
                    .and_then(|index| panel.tabs[index].entity.as_ref())
                {
                    if let Err(error) = entity
                        .read(cx)
                        .raw()
                        .load_url("file:///C:/__MuseBenchPilotFixtureMustNotRead__/blocked.html")
                    {
                        self.fail(error);
                    }
                }
            }
            20 if self.entered.elapsed() > Duration::from_millis(600) => {
                self.observations.insert(
                    "attackNativeEvents".into(),
                    serde_json::to_value(panel.evidence.snapshot()).unwrap_or(Value::Null),
                );
                self.observations.insert("remoteMessageReceipts".into(), json!(panel.tabs.iter().map(|tab| json!({"view":tab.id,"delivered":tab.received_messages.load(Ordering::Relaxed)})).collect::<Vec<_>>()));
                self.navigate(panel, "cookie-A", primary.clone() + "/permissions", cx);
            }
            21 => self.read(panel, "cookie-A", "permissionRequests", PERMISSIONS, cx),
            22 if self.entered.elapsed() > Duration::from_secs(1) => {
                self.read(panel, "cookie-A", "permissions", READ_PERMISSIONS, cx)
            }
            23 => {
                self.observations.insert(
                    "permissionNativeEvents".into(),
                    serde_json::to_value(panel.evidence.snapshot()).unwrap_or(Value::Null),
                );
                for id in ["cookie-A", "cookie-B"] {
                    if let Some(entity) =
                        Self::index(panel, id).and_then(|index| panel.tabs[index].entity.as_ref())
                    {
                        if let Err(error) = entity.read(cx).raw().load_url(&config.initial_url) {
                            self.fail(error);
                            return;
                        }
                    }
                }
                self.advance();
                cx.notify();
            }
            24 if self.entered.elapsed() > Duration::from_secs(15) => {
                self.advance();
                cx.notify();
            }
            25 => {
                panel.cycles_remaining = 20;
                panel.cycles_completed = 0;
                self.advance();
                cx.notify();
            }
            26 if panel.cycles_remaining == 0 => {
                self.observations.insert("cycleLifecycle".into(), json!({"created":panel.created,"closed":panel.closed,"completed":panel.cycles_completed,"live":panel.tabs.iter().map(|tab|tab.id.clone()).collect::<Vec<_>>()}));
                self.advance();
                self.complete = true;
                cx.notify();
            }
            _ => (),
        }
        panel.status = format!("Fixed fixture sequence phase {} — app-level interactions; OS input/DPI remain separate", self.phase);
    }
}
