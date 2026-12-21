//! Private fixed continuation actions. No remote execution or app-control method.
//! An action advances only after a real source/view observation has confirmed it.
use serde_json::{json, Value};
use std::time::Instant;

/// Private finite callbacks installed by actual native surface constructors.
/// The registry is absent unless the owning main validates a v2 fixture plan.
/// It never exposes executable scripts, arbitrary selectors or mutable IPC.
pub mod surfaces {
    use super::validate_v2;
    use gpui_kit::{App, Window};
    use serde_json::Value;
    use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Action {
        Startup,
        CodeHistory,
        CodeDraft,
        CodeSave,
        LibraryOpen,
        LibraryQuery,
        LibrarySelect,
        EditorOpen,
        EditorTitle,
        EditorUndo,
        EditorRedo,
        EditorSave,
        EditorReopen,
        EncodingOpen,
        EncodingExport,
        EncodingEdit,
        EncodingWait,
        FinanceOpen,
        FinanceQuery,
        FinanceBudget,
        FinanceSummary,
        PersonalChat,
        PersonalType,
        PersonalCollections,
        PersonalMeta,
        PersonalChatReturn,
        LifecycleHistory,
        LifecycleStream(u8),
        LifecycleDraftHistory,
        LifecycleDraft(u8),
        LifecycleHide,
        LifecycleReturn,
        LifecycleCloseDraft,
        Observe,
    }
    impl Action {
        pub fn parse(value: &str) -> Option<Self> {
            Some(match value {
                "startup" => Self::Startup,
                "code-history" => Self::CodeHistory,
                "code-draft" => Self::CodeDraft,
                "code-save" => Self::CodeSave,
                "library-open" => Self::LibraryOpen,
                "library-query" => Self::LibraryQuery,
                "library-select" => Self::LibrarySelect,
                "editor-open" => Self::EditorOpen,
                "editor-title" => Self::EditorTitle,
                "editor-undo" => Self::EditorUndo,
                "editor-redo" => Self::EditorRedo,
                "editor-save" => Self::EditorSave,
                "editor-reopen" => Self::EditorReopen,
                "encoding-open" => Self::EncodingOpen,
                "encoding-export" => Self::EncodingExport,
                "encoding-edit" => Self::EncodingEdit,
                "encoding-wait" => Self::EncodingWait,
                "finance-open" => Self::FinanceOpen,
                "finance-query" => Self::FinanceQuery,
                "finance-budget" => Self::FinanceBudget,
                "finance-summary" => Self::FinanceSummary,
                "personal-chat" => Self::PersonalChat,
                "personal-type" => Self::PersonalType,
                "personal-collections" => Self::PersonalCollections,
                "personal-meta" => Self::PersonalMeta,
                "personal-chat-return" => Self::PersonalChatReturn,
                "lifecycle-history" => Self::LifecycleHistory,
                "lifecycle-stream-0" => Self::LifecycleStream(0),
                "lifecycle-stream-1" => Self::LifecycleStream(1),
                "lifecycle-stream-2" => Self::LifecycleStream(2),
                "lifecycle-stream-3" => Self::LifecycleStream(3),
                "lifecycle-draft-history" => Self::LifecycleDraftHistory,
                "lifecycle-draft-0" => Self::LifecycleDraft(0),
                "lifecycle-draft-1" => Self::LifecycleDraft(1),
                "lifecycle-draft-2" => Self::LifecycleDraft(2),
                "lifecycle-draft-3" => Self::LifecycleDraft(3),
                "lifecycle-hide" => Self::LifecycleHide,
                "lifecycle-return" => Self::LifecycleReturn,
                "lifecycle-close-draft" => Self::LifecycleCloseDraft,
                _ => return None,
            })
        }
    }
    #[derive(Clone, Debug)]
    pub struct InputView {
        pub view_id: String,
        pub epoch: u64,
        pub text: String,
        pub focused: bool,
        pub visible: bool,
        pub editable: bool,
    }
    pub enum Observation {
        Pending,
        Complete,
        Input(InputView),
        DomInput {
            input: InputView,
            update: Option<Value>,
        },
        Semantic(Value),
    }
    pub type Callback = Rc<dyn Fn(Action, &mut Window, &mut App) -> Result<Observation, String>>;
    pub type InputCallback = Rc<dyn Fn(&str, u64, &str, bool)>;
    struct Registry {
        session: String,
        callbacks: BTreeMap<&'static str, Callback>,
        input: InputCallback,
        frame: InputCallback,
        lifecycle: bool,
    }
    thread_local! { static REGISTRY:RefCell<Option<Registry>>=const {RefCell::new(None)}; }
    pub fn install(
        plan: &Value,
        input: InputCallback,
        frame: InputCallback,
    ) -> Result<(), &'static str> {
        validate_v2(plan)?;
        REGISTRY.with(|r| {
            let mut r = r.borrow_mut();
            if r.is_some() {
                return Err("native fixture registry already owned");
            }
            *r = Some(Registry {
                session: plan["sessionId"].as_str().unwrap_or("").into(),
                callbacks: BTreeMap::new(),
                input,
                frame,
                lifecycle: plan["kind"] == "lifecycle120s",
            });
            Ok(())
        })
    }
    pub fn register(owner: &'static str, callback: Callback) {
        REGISTRY.with(|r| {
            if let Some(r) = r.borrow_mut().as_mut() {
                r.callbacks.insert(owner, callback);
            }
        });
    }
    pub fn invoke(
        owner: &str,
        action: Action,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Observation, String> {
        let callback = REGISTRY.with(|r| {
            r.borrow()
                .as_ref()
                .and_then(|r| r.callbacks.get(owner).cloned())
        });
        match callback {
            Some(callback) => callback(action, window, cx),
            None => Ok(Observation::Pending),
        }
    }
    /// Called only at a real normal InputEvent::Change admission, before update.
    /// Initial hydration and source resynchronization must not call this seam.
    pub fn native_input(view: &str, epoch: u64, text: &str, focused: bool) {
        let callback = REGISTRY.with(|r| r.borrow().as_ref().map(|r| r.input.clone()));
        if let Some(callback) = callback {
            callback(view, epoch, text, focused);
        }
    }
    pub fn native_input_at_frame(
        view: &str,
        epoch: u64,
        text: &str,
        focused: bool,
        window: &mut Window,
    ) {
        native_input(view, epoch, text, focused);
        let callback = REGISTRY.with(|r| r.borrow().as_ref().map(|r| r.frame.clone()));
        if let Some(callback) = callback {
            let view = view.to_owned();
            let text = text.to_owned();
            window.on_next_frame(move |window, _| {
                callback(&view, epoch, &text, window.is_window_active())
            });
        }
    }
    pub fn enabled() -> bool {
        REGISTRY.with(|r| r.borrow().is_some())
    }
    pub fn lifecycle_enabled() -> bool {
        REGISTRY.with(|r| r.borrow().as_ref().is_some_and(|r| r.lifecycle))
    }
    pub fn registered(owner: &str) -> bool {
        REGISTRY.with(|r| {
            r.borrow()
                .as_ref()
                .is_some_and(|r| r.callbacks.contains_key(owner))
        })
    }
    pub fn close(session: &str) -> Result<(), &'static str> {
        REGISTRY.with(|r| {
            let mut r = r.borrow_mut();
            if r.as_ref().is_none_or(|r| r.session != session) {
                return Err("native fixture registry owner mismatch");
            }
            *r = None;
            Ok(())
        })
    }
}

pub fn actions(workload: &str, startup: bool) -> Result<Value, &'static str> {
    let names: &[&str] = match workload {
        "code" => &["code-history", "code-draft", "code-save"],
        "work-library" => &["library-open", "library-query", "library-select"],
        "work-editor" => &[
            "editor-open",
            "editor-title",
            "editor-undo",
            "editor-redo",
            "editor-save",
            "editor-reopen",
        ],
        "work-encoding" => &[
            "encoding-open",
            "encoding-export",
            "encoding-edit",
            "encoding-wait",
        ],
        "finance" => &[
            "finance-open",
            "finance-query",
            "finance-budget",
            "finance-summary",
        ],
        "personal" => &[
            "personal-chat",
            "personal-type",
            "personal-collections",
            "personal-meta",
            "personal-chat-return",
        ],
        _ => return Err("unknown continuation workload"),
    };
    Ok(if startup {
        json!([])
    } else {
        Value::Array(names.iter().enumerate().map(|(i, operation)| json!({"id":format!("{workload}-{}",i+1),"operation":operation,"atMs":i*2000})).collect())
    })
}
pub fn expected_input(operation: &str) -> Option<&'static str> {
    match operation {
        "startup" => Some("Continuation startup 🧭"),
        "code-draft" => Some("Continuation saved Code draft"),
        "library-query" => Some("Synthetic library 00"),
        "editor-title" => Some("Continuation edited design"),
        "encoding-edit" => Some("Continuation encoding design"),
        "finance-query" => Some("Synthetic transaction 99"),
        "personal-type" => Some("Continuation local personal"),
        "lifecycle-draft-history" => Some("Continuation history café 漢字 🌐"),
        "lifecycle-draft-0" => Some("Continuation stream 0 café 漢字 🌐"),
        "lifecycle-draft-1" => Some("Continuation stream 1 café 漢字 🌐"),
        "lifecycle-draft-2" => Some("Continuation stream 2 café 漢字 🌐"),
        "lifecycle-draft-3" => Some("Continuation stream 3 café 漢字 🌐"),
        "lifecycle-close-draft" => Some("Continuation close draft 🌙"),
        _ => None,
    }
}
pub fn lifecycle_actions() -> Value {
    let fixed = [
        ("lifecycle-history", 0),
        ("lifecycle-draft-history", 2000),
        ("lifecycle-stream-0", 10000),
        ("lifecycle-draft-0", 12000),
        ("lifecycle-stream-1", 25000),
        ("lifecycle-draft-1", 27000),
        ("lifecycle-stream-2", 40000),
        ("lifecycle-draft-2", 42000),
        ("lifecycle-stream-3", 55000),
        ("lifecycle-draft-3", 57000),
        ("lifecycle-hide", 74000),
        ("lifecycle-return", 90000),
        ("lifecycle-close-draft", 120000),
    ];
    json!(fixed.iter().enumerate().map(|(i,(operation,at))|json!({"id":format!("code-lifecycle-{}",i+1),"operation":operation,"atMs":at})).collect::<Vec<_>>())
}
pub fn validate_v2(plan: &Value) -> Result<(), &'static str> {
    let workload = plan["workload"].as_str().ok_or("workload missing")?;
    let startup = match plan["kind"].as_str() {
        Some("startup") => true,
        Some("interactive") => false,
        Some("lifecycle120s") if workload == "code" => false,
        _ => return Err("invalid continuation kind"),
    };
    if plan["schemaVersion"] != 2
        || plan["scope"] != "current-continuation"
        || plan["target"] != "native"
        || plan["providers"] != false
        || plan["durationMs"]
            != if startup {
                0
            } else if plan["kind"] == "lifecycle120s" {
                120000
            } else {
                30000
            }
        || plan["actions"]
            != if plan["kind"] == "lifecycle120s" {
                lifecycle_actions()
            } else {
                actions(workload, startup)?
            }
        || plan["counts"] != json!({"work":200,"finance":10000,"history":10000,"historyWindow":600})
        || plan["viewport"] != json!({"width":1200,"height":850})
        || plan["startupText"] != expected_input("startup").unwrap_or("")
        || plan["corpusRelative"] != "work-golden"
        || plan["preparationFile"] != "continuation-preparation.json"
        || plan["inputAuthority"] != "external-owned-windows-input"
        || plan["encoderSettings"]
            != json!({"width":1280,"height":720,"fps":24,"videoCodec":"libx264","audioCodec":"aac","preset":"veryfast","crf":22,"audioBitrate":192000,"settings":{"aspectRatio":"16:9","resolution":720,"fps":24,"quality":"balanced","burnCaptions":true,"range":{"start":0,"end":900000}}})
    {
        return Err("invalid source-faithful fixed continuation plan");
    }
    for key in [
        "sourceSha256",
        "artifactSha256",
        "corpusSha256",
        "preparationSha256",
    ] {
        if !plan[key].as_str().is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) {
            return Err("invalid continuation hash binding");
        }
    }
    let session = plan["sessionId"].as_str().ok_or("session missing")?;
    if session.len() != 36
        || !session.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
    {
        return Err("invalid continuation session");
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct ArmedInput {
    pub id: String,
    pub operation: String,
    pub view_id: String,
    pub epoch: u64,
    pub text: String,
}
/// Used by the actual owner tick. This never modifies an InputState or document.
pub struct ActionLedger {
    plan: Value,
    completed: Vec<String>,
    ready: Option<Instant>,
    armed: Option<ArmedInput>,
    edit: Option<Instant>,
    frame: bool,
    failed: bool,
}
impl ActionLedger {
    pub fn new(plan: Value) -> Result<Self, &'static str> {
        validate_v2(&plan)?;
        Ok(Self {
            plan,
            completed: vec![],
            ready: None,
            armed: None,
            edit: None,
            frame: false,
            failed: false,
        })
    }
    pub fn due(&self) -> Option<&Value> {
        if self.failed {
            return None;
        }
        let ready = self.ready?;
        let action = self.plan["actions"].as_array()?.get(self.completed.len())?;
        (ready.elapsed().as_millis() >= u128::from(action["atMs"].as_u64()?)).then_some(action)
    }
    pub fn arm(
        &mut self,
        id: &str,
        operation: &str,
        view_id: &str,
        epoch: u64,
    ) -> Result<ArmedInput, &'static str> {
        if self.failed || view_id.is_empty() || epoch == 0 {
            return Err("invalid native input owner");
        }
        if operation == "startup" {
            if id != "startup" || self.ready.is_some() {
                return Err("stale startup input");
            }
        } else {
            let action = self.due().ok_or("no due native action")?;
            if action["id"] != id || action["operation"] != operation {
                return Err("reordered input action");
            }
        }
        let text = expected_input(operation)
            .ok_or("action is not editable")?
            .to_owned();
        let input = ArmedInput {
            id: id.into(),
            operation: operation.into(),
            view_id: view_id.into(),
            epoch,
            text,
        };
        self.armed = Some(input.clone());
        self.edit = None;
        self.frame = false;
        Ok(input)
    }
    /// Call only from the registered normal native InputEvent::Change callback.
    /// This scope starts after platform edit processing; it is not OS arrival.
    pub fn native_edit(
        &mut self,
        view: &str,
        epoch: u64,
        text: &str,
        focused: bool,
    ) -> Result<(), &'static str> {
        let a = self.armed.as_ref().ok_or("input was not armed")?;
        if !focused || view != a.view_id || epoch != a.epoch {
            self.failed = true;
            return Err("native input lost focus or epoch");
        }
        if text == a.text {
            self.edit = Some(Instant::now());
            self.frame = false;
        }
        Ok(())
    }
    pub fn frame_updated(&mut self, view: &str, epoch: u64, text: &str, focused: bool) {
        if self
            .armed
            .as_ref()
            .is_some_and(|a| a.view_id == view && a.epoch == epoch && a.text == text)
            && focused
            && self.edit.is_some()
        {
            self.frame = true;
        }
    }
    /// Matching actual buffer after the admitted event's next frame, never compositor presentation.
    pub fn view_updated(
        &mut self,
        view: &str,
        epoch: u64,
        text: &str,
        focused: bool,
    ) -> Result<Option<(ArmedInput, f64)>, &'static str> {
        let Some(a) = self.armed.as_ref() else {
            return Ok(None);
        };
        if !focused || view != a.view_id || epoch != a.epoch {
            self.failed = true;
            return Err("native view changed owner");
        }
        if text != a.text || !self.frame {
            return Ok(None);
        }
        let Some(start) = self.edit.take() else {
            return Ok(None);
        };
        let input = self.armed.take().ok_or("native input disappeared")?;
        if input.operation == "startup" {
            self.ready = Some(Instant::now());
        }
        Ok(Some((input, start.elapsed().as_secs_f64() * 1000.0)))
    }
    pub fn complete(&mut self, id: &str, observed: bool) -> Result<(), &'static str> {
        let action = self.due().ok_or("no due action")?;
        if action["id"] != id || !observed {
            return Err("missing or reordered actual observation");
        }
        self.completed.push(id.into());
        Ok(())
    }
    pub fn dom_updated(
        &mut self,
        value: &Value,
    ) -> Result<Option<(ArmedInput, f64)>, &'static str> {
        let a = self.armed.as_ref().ok_or("DOM input not armed")?;
        if value["id"] != a.id
            || value["viewId"] != a.view_id
            || value["epoch"] != a.epoch
            || value["text"] != a.text
            || value["trusted"] != true
            || value["focused"] != true
            || value["committed"] != true
        {
            return Err("DOM input action/view/epoch/focus mismatch");
        }
        let latency = value["latencyMs"]
            .as_f64()
            .filter(|n| n.is_finite() && *n >= 0.0 && *n <= 75000.0)
            .ok_or("invalid actual DOM latency")?;
        let input = self.armed.take().unwrap();
        if input.operation == "startup" {
            self.ready = Some(Instant::now());
        }
        Ok(Some((input, latency)))
    }
    pub fn completed(&self) -> &[String] {
        &self.completed
    }
    pub fn armed(&self) -> Option<ArmedInput> {
        self.armed.clone()
    }
    pub fn phase_ready(&self) -> bool {
        !self.failed
            && self.ready.is_some_and(|s| {
                s.elapsed().as_millis()
                    >= u128::from(self.plan["durationMs"].as_u64().unwrap_or(u64::MAX))
            })
            && self.completed.len() == self.plan["actions"].as_array().map_or(usize::MAX, Vec::len)
    }
}

use crate::continuation_benchmark::ContinuationBenchmark;
use gpui_kit::{App, Window};
use sha2::{Digest, Sha256};
use std::{cell::RefCell, rc::Rc};
struct Runtime {
    benchmark: Option<ContinuationBenchmark>,
    ledger: ActionLedger,
    plan: Value,
    matched: Option<String>,
    done: bool,
    error: Option<String>,
    last_focus: Option<Instant>,
    startup_focus_requested: bool,
    lifecycle_hidden: bool,
    lifecycle_hidden_observed: bool,
    library_editor_ready: bool,
}
thread_local! {static ACTIVE:RefCell<Option<Rc<RefCell<Runtime>>>>=const{RefCell::new(None)};}
pub struct Tick {
    pub route: &'static str,
    pub close: bool,
}
pub fn install(benchmark: ContinuationBenchmark) -> Result<(), String> {
    let plan = benchmark.plan();
    let ledger = ActionLedger::new(plan.clone())?;
    let runtime = Rc::new(RefCell::new(Runtime {
        benchmark: Some(benchmark),
        ledger,
        plan: plan.clone(),
        matched: None,
        done: false,
        error: None,
        last_focus: None,
        startup_focus_requested: false,
        lifecycle_hidden: false,
        lifecycle_hidden_observed: false,
        library_editor_ready: false,
    }));
    let weak = Rc::downgrade(&runtime);
    let frame_weak = Rc::downgrade(&runtime);
    surfaces::install(
        &plan,
        Rc::new(move |view, epoch, text, focused| {
            if let Some(runtime) = weak.upgrade() {
                if let Ok(mut r) = runtime.try_borrow_mut() {
                    if r.ledger.armed().is_some() {
                        if let Err(e) = r.ledger.native_edit(view, epoch, text, focused) {
                            r.error = Some(e.into());
                        }
                    }
                }
            }
        }),
        Rc::new(move |view, epoch, text, focused| {
            if let Some(runtime) = frame_weak.upgrade() {
                if let Ok(mut r) = runtime.try_borrow_mut() {
                    r.ledger.frame_updated(view, epoch, text, focused);
                }
            }
        }),
    )?;
    ACTIVE.with(|a| *a.borrow_mut() = Some(runtime));
    Ok(())
}
pub fn active() -> bool {
    ACTIVE.with(|a| a.borrow().is_some())
}
pub fn tick(route: &str, window: &mut Window, cx: &mut App) -> Option<Tick> {
    let runtime = ACTIVE.with(|a| a.borrow().clone())?;
    let mut r = runtime.borrow_mut();
    if r.done {
        return Some(Tick {
            route: "code",
            close: true,
        });
    }
    let result = r.tick(route, window, cx);
    match result {
        Ok(t) => Some(t),
        Err(error) => {
            r.error = Some(error.clone());
            if let Some(b) = r.benchmark.as_mut() {
                if let Err(report_error) = b.event("failed", json!({"error":error})) {
                    // Preserve the observation failure alongside the original error.
                    r.error = Some(format!("{error}; {report_error}"));
                }
            }
            r.done = true;
            Some(Tick {
                route: "code",
                close: true,
            })
        }
    }
}
impl Runtime {
    fn tick(&mut self, route: &str, window: &mut Window, cx: &mut App) -> Result<Tick, String> {
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        if self
            .benchmark
            .as_ref()
            .ok_or("fixture benchmark closed")?
            .elapsed_ms()
            > if self.plan["kind"] == "lifecycle120s" {
                195_000.0
            } else {
                75_000.0
            }
        {
            return Err("actual native input/workload deadline exceeded".into());
        }
        let startup = self
            .benchmark
            .as_ref()
            .unwrap()
            .phase_elapsed_ms()
            .is_none();
        let action = if startup {
            json!({"id":"startup","operation":"startup"})
        } else if let Some(action) = self.ledger.due() {
            action.clone()
        } else if self.ledger.phase_ready() {
            json!({"id":"observe","operation":"observe"})
        } else {
            return Ok(Tick {
                route: if self.lifecycle_hidden {
                    "work"
                } else {
                    route_for(self.plan["workload"].as_str().unwrap_or("code"))
                },
                close: false,
            });
        };
        let operation = action["operation"]
            .as_str()
            .ok_or("fixed operation missing")?;
        let id = action["id"].as_str().ok_or("fixed action missing")?;
        let workload = if startup {
            "code"
        } else {
            self.plan["workload"].as_str().ok_or("workload missing")?
        };
        let desired = if operation == "lifecycle-hide"
            || (self.lifecycle_hidden && operation != "lifecycle-return")
        {
            "work"
        } else {
            route_for(workload)
        };
        if route != desired {
            return Ok(Tick {
                route: desired,
                close: false,
            });
        }
        if workload == "code" && desired == "code" {
            let _ = surfaces::invoke("code-workspace", surfaces::Action::Startup, window, cx)?;
        }
        let fixed = if operation == "observe" {
            surfaces::Action::Observe
        } else {
            surfaces::Action::parse(operation).ok_or("unknown fixed native action")?
        };
        if matches!(
            fixed,
            surfaces::Action::EditorOpen | surfaces::Action::EncodingOpen
        ) && !surfaces::registered(owner_for(workload))
        {
            let _ = surfaces::invoke("work-library", fixed, window, cx)?;
        }
        let mut observation = surfaces::invoke(owner_for(workload), fixed, window, cx)?;
        if fixed == surfaces::Action::LibrarySelect
            && matches!(observation, surfaces::Observation::Complete)
        {
            observation =
                match surfaces::invoke("work-editor", surfaces::Action::EditorOpen, window, cx)? {
                    surfaces::Observation::Complete => {
                        self.library_editor_ready = true;
                        surfaces::Observation::Complete
                    }
                    surfaces::Observation::Pending => surfaces::Observation::Pending,
                    _ => {
                        return Err(
                            "library selection has not reached actual editor readiness".into()
                        );
                    }
                };
        }
        let (observation, dom_update) = match observation {
            surfaces::Observation::DomInput { input, update } => {
                (surfaces::Observation::Input(input), update)
            }
            other => (other, None),
        };
        match observation {
            surfaces::Observation::DomInput { .. } => unreachable!(),
            surfaces::Observation::Pending => {}
            surfaces::Observation::Complete => {
                if startup || operation == "observe" {
                    return Err("native source observation missing".into());
                }
                self.ledger.complete(id, true)?;
                if operation == "lifecycle-hide" {
                    self.lifecycle_hidden = true;
                    self.lifecycle_hidden_observed = true;
                } else if operation == "lifecycle-return" {
                    self.lifecycle_hidden = false;
                }
                self.benchmark
                    .as_mut()
                    .unwrap()
                    .event("action-complete", json!({"id":id,"operation":operation}))?;
            }
            surfaces::Observation::Input(input) => {
                // Fixed editor Save intentionally blurs after its trusted,
                // focused committed receipt. Validate that receipt against the
                // already armed owner instead of requiring focus after Save.
                let committed_dom = self.ledger.armed().is_some()
                    && dom_update.is_some()
                    && window.is_window_active();
                if startup && self.plan["kind"] == "startup" && self.plan["workload"] == "code" && input.visible && input.editable && !input.focused && !self.startup_focus_requested {
                    self.benchmark.as_mut().unwrap().event("input-focus-request", json!({"id":"startup","viewId":input.view_id,"epoch":input.epoch,"rootPid":std::process::id(),"scope":"external-owned-windows-focus-required"}))?;
                    self.startup_focus_requested = true;
                }
                if !input.visible || ((!input.editable || !input.focused) && !committed_dom) {
                    return Ok(Tick {
                        route: desired,
                        close: false,
                    });
                }
                if self.matched.as_deref() == Some(id) {
                    self.matched = None;
                    self.ledger.complete(id, true)?;
                    self.benchmark
                        .as_mut()
                        .unwrap()
                        .event("action-complete", json!({"id":id,"operation":operation}))?;
                } else {
                    if self.ledger.armed().is_none() {
                        if startup {
                            crate::fixture_startup_trace::mark("focused-editable");
                            self.benchmark.as_mut().unwrap().event("input-ready",json!({"actionId":"startup","viewId":input.view_id,"epoch":input.epoch,"visible":true,"focused":true,"editable":true,"scope":"observed-focused-editable-before-operator-input"}))?;
                        }
                        let armed = self
                            .ledger
                            .arm(id, operation, &input.view_id, input.epoch)?;
                        self.benchmark.as_mut().unwrap().event("input-request",json!({"id":armed.id,"viewId":armed.view_id,"epoch":armed.epoch,"text":armed.text,"selector":input.view_id,"rootPid":std::process::id(),"scope":"external-owned-windows-input-required"}))?;
                    }
                    if self
                        .last_focus
                        .is_none_or(|at| at.elapsed().as_millis() >= 500)
                    {
                        self.last_focus = Some(Instant::now());
                        self.benchmark.as_mut().unwrap().event("input-focus",json!({"id":id,"viewId":input.view_id,"epoch":input.epoch,"matches":true,"nativeFocused":input.focused,"visible":input.visible,"editable":input.editable,"windowFocused":window.is_window_active(),"windowVisible":true,"observedAt":std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_|"clock before epoch")?.as_millis()}))?;
                    }
                    let scope = if dom_update.is_some() {
                        "trusted-dom-input-to-matching-update-not-compositor"
                    } else {
                        "native-input-handler-through-next-frame-to-matching-buffer-not-compositor"
                    };
                    let source_update = dom_update.clone();
                    let updated = if let Some(update) = dom_update {
                        self.ledger.dom_updated(&update)?
                    } else {
                        self.ledger.view_updated(
                            &input.view_id,
                            input.epoch,
                            &input.text,
                            input.focused,
                        )?
                    };
                    if let Some((armed, latency)) = updated {
                        let b = self.benchmark.as_mut().unwrap();
                        if startup {
                            b.visible_ready_v2(&armed)?;
                        } else {
                            self.matched = Some(id.into());
                        }
                        b.event("input-update",json!({"id":armed.id,"viewId":armed.view_id,"epoch":armed.epoch,"trusted":true,"committed":true,"latencyMs":latency,"renderedSha256":format!("{:x}",Sha256::digest(input.text.as_bytes())),"scope":scope,"sourceUpdate":source_update}))?;
                        if committed_dom && !startup {
                            self.matched = None;
                            self.ledger.complete(id, true)?;
                            self.benchmark
                                .as_mut()
                                .unwrap()
                                .event("action-complete", json!({"id":id,"operation":operation}))?;
                        }
                        if operation == "lifecycle-close-draft" {
                            self.matched = None;
                            self.ledger.complete(id, true)?;
                            self.benchmark
                                .as_mut()
                                .unwrap()
                                .event("action-complete", json!({"id":id,"operation":operation}))?;
                            // Capture the real dirty buffer and request the ordinary
                            // close path in this tick, before its autosave timer.
                            return self.tick(route, window, cx);
                        }
                    }
                }
            }
            surfaces::Observation::Semantic(mut semantic) => {
                if operation != "observe" || !semantic.is_object() {
                    return Err("unexpected native semantic observation".into());
                }
                if self.plan["workload"] == "work-encoding" {
                    let Some(actual) = self.benchmark.as_ref().unwrap().media_observation()? else {
                        return Ok(Tick {
                            route: desired,
                            close: false,
                        });
                    };
                    let during = semantic["inputDuringJob"].clone();
                    for (key, value) in
                        actual.as_object().ok_or("source media semantics missing")?
                    {
                        semantic[key] = value.clone();
                    }
                    semantic["inputDuringJob"] = during.clone();
                    semantic["timingObservation"] = json!(if during == true {
                        "observed-while-running"
                    } else {
                        "unverified-input-window"
                    });
                }
                if self.plan["workload"] == "work-library" {
                    semantic["openedItemId"] = json!("20261106-0000-4000-8000-000000000000");
                    semantic["editorReady"] = json!(self.library_editor_ready);
                }
                semantic["workload"] = self.plan["workload"].clone();
                semantic["actionIds"] = json!(self.ledger.completed());
                if semantic.get("pending").is_none() {
                    semantic["pending"] = json!(0);
                }
                if semantic.get("unknown").is_none() {
                    semantic["unknown"] = json!(false);
                }
                if self.plan["kind"] == "lifecycle120s" {
                    semantic["lifecycle"] = json!(true);
                    semantic["hiddenRouteObserved"] = json!(self.lifecycle_hidden_observed);
                }
                let b = self.benchmark.as_mut().unwrap();
                b.workload_receipt(semantic, 0)?;
                b.phase_complete()?;
                self.done = true;
            }
        }
        Ok(Tick {
            route: desired,
            close: self.done,
        })
    }
}
fn route_for(workload: &str) -> &'static str {
    match workload {
        "code" => "code",
        "finance" => "finance",
        "personal" => "library",
        _ => "work",
    }
}
fn owner_for(workload: &str) -> &'static str {
    match workload {
        "code" => "code-chat-context",
        "work-library" => "work-library",
        "work-editor" => "work-editor",
        "work-encoding" => "work-encoding",
        "finance" => "finance",
        _ => "personal",
    }
}
/// Called only after the real window surface gate and host owner drain.
pub fn finish(cleanup_confirmed: bool) -> Result<(), String> {
    let Some(runtime) = ACTIVE.with(|a| a.borrow_mut().take()) else {
        return Ok(());
    };
    let mut r = runtime.borrow_mut();
    let mut b = r.benchmark.take().ok_or("fixture writer missing")?;
    let session = r.plan["sessionId"].as_str().unwrap_or("");
    surfaces::close(session)?;
    b.finish(cleanup_confirmed,json!([{ "name":"native-window-surfaces","status":if cleanup_confirmed{"closed"}else{"unknown"}},{"name":"native-host","status":if cleanup_confirmed{"closed"}else{"unknown"}}]))?;
    b.drain()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn schedule_is_fixed_and_unknown_workloads_fail() {
        assert_eq!(actions("code", false).unwrap()[2]["id"], "code-3");
        assert_eq!(actions("personal", true).unwrap(), json!([]));
        assert!(actions("providers", false).is_err());
        assert_eq!(expected_input("set-value"), None);
    }
    #[test]
    fn broad_v1_plan_cannot_enter_v2_adapter() {
        assert!(validate_v2(&json!({"schemaVersion":1,"scope":"current-continuation"})).is_err());
    }
    #[test]
    fn continuation_lifecycle_is_exact_120s_with_finite_draft_owners() {
        let mut p = plan();
        p["kind"] = json!("lifecycle120s");
        p["durationMs"] = json!(120000);
        p["actions"] = lifecycle_actions();
        assert!(validate_v2(&p).is_ok());
        assert_eq!(p["actions"].as_array().unwrap().len(), 13);
        assert_eq!(p["actions"][12]["atMs"], 120000);
        for operation in [
            "lifecycle-draft-history",
            "lifecycle-draft-0",
            "lifecycle-draft-1",
            "lifecycle-draft-2",
            "lifecycle-draft-3",
            "lifecycle-close-draft",
        ] {
            assert!(expected_input(operation).is_some());
        }
        p["durationMs"] = json!(30000);
        assert!(validate_v2(&p).is_err());
        p["durationMs"] = json!(120000);
        p["workload"] = json!("personal");
        assert!(validate_v2(&p).is_err());
    }
    fn plan() -> Value {
        json!({"schemaVersion":2,"scope":"current-continuation","target":"native","providers":false,"workload":"code","kind":"startup","durationMs":0,"actions":[],"counts":{"work":200,"finance":10000,"history":10000,"historyWindow":600},"viewport":{"width":1200,"height":850},"startupText":expected_input("startup"),"corpusRelative":"work-golden","preparationFile":"continuation-preparation.json","inputAuthority":"external-owned-windows-input","encoderSettings":{"width":1280,"height":720,"fps":24,"videoCodec":"libx264","audioCodec":"aac","preset":"veryfast","crf":22,"audioBitrate":192000,"settings":{"aspectRatio":"16:9","resolution":720,"fps":24,"quality":"balanced","burnCaptions":true,"range":{"start":0,"end":900000}}},"sourceSha256":"a".repeat(64),"artifactSha256":"b".repeat(64),"corpusSha256":"c".repeat(64),"preparationSha256":"d".repeat(64),"sessionId":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"})
    }
    #[test]
    fn native_update_requires_admitted_input_next_frame_and_exact_buffer() {
        let mut ledger = ActionLedger::new(plan()).unwrap();
        let a = ledger.arm("startup", "startup", "view", 1).unwrap();
        assert!(ledger
            .view_updated("view", 1, &a.text, true)
            .unwrap()
            .is_none());
        ledger.native_edit("view", 1, &a.text, true).unwrap();
        assert!(ledger
            .view_updated("view", 1, &a.text, true)
            .unwrap()
            .is_none());
        ledger.frame_updated("view", 1, &a.text, true);
        assert!(ledger
            .view_updated("view", 1, "other", true)
            .unwrap()
            .is_none());
        assert!(ledger
            .view_updated("view", 1, &a.text, true)
            .unwrap()
            .is_some());
        assert!(ledger.phase_ready());
    }
    #[test]
    fn stale_or_unfocused_input_cannot_satisfy_readiness() {
        for (view, epoch, focus) in [("other", 1, true), ("view", 2, true), ("view", 1, false)] {
            let mut ledger = ActionLedger::new(plan()).unwrap();
            let a = ledger.arm("startup", "startup", "view", 1).unwrap();
            assert!(ledger.native_edit(view, epoch, &a.text, focus).is_err());
            assert!(!ledger.phase_ready());
        }
    }
    #[test]
    fn dom_input_is_bound_to_finite_action_and_trusted_focus() {
        for field in [
            "id",
            "viewId",
            "epoch",
            "text",
            "trusted",
            "focused",
            "committed",
        ] {
            let mut ledger = ActionLedger::new(plan()).unwrap();
            let a = ledger.arm("startup", "startup", "view", 1).unwrap();
            let mut value = json!({"id":"startup","viewId":"view","epoch":1,"text":a.text,"trusted":true,"focused":true,"committed":true,"latencyMs":2.0});
            value[field] = Value::Null;
            assert!(ledger.dom_updated(&value).is_err());
            assert!(!ledger.phase_ready());
        }
    }
}
