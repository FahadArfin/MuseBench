//! Actual offline Personal host. All WebView2 controllers stay on the UI thread;
//! only marked-profile preparation runs on an IO worker. Source owns domain state.
#[cfg(test)]
use ::core::prelude::v1::test;
use crate::{
    continuation_shell::{
        LifecycleBindings, NativeConstructor, NativeSurface, SurfaceClose, SurfaceHooks,
    },
    personal::PersonalPanel,
    personal_scripts::{compile_personal_script, PersonalDocumentBinding, PersonalScriptRequest},
    personal_service::{
        PersonalCallbackLease, PersonalResult, PersonalServiceHandle, PersonalViewRequest,
    },
    webview::PreparedStorage,
};
use gpui_kit::*;
use gpui_kit::{component::button::Button, prelude::FluentBuilder};
use musebench_core::personal_protocol::{
    DocumentBinding, FixtureOrigins, PersonalBounds, ViewOperation,
};
use musebench_platform::{background::OwnerReceipt, profile::PilotProfile};
use serde_json::{json, Value};
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    rc::Rc,
    sync::{
        mpsc::{sync_channel, Receiver, SyncSender},
        Arc,
    },
    time::{Duration, Instant},
};
use webview2_com::{
    take_pwstr, DownloadStartingEventHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler, SourceChangedEventHandler,
    WebResourceRequestedEventHandler, WindowCloseRequestedEventHandler,
};
use windows::{
    core::{w, Interface, BOOL, PWSTR},
    Win32::System::Com::IStream,
};
use wry::{WebViewExtWindows, WebViewBuilderExtWindows, WebViewInitializationLease};
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use crate::editor_runtime::initialization::{CleanupState, InitializationCleanup, InitializationPoll, InitializationTask};
type NativeError = Box<dyn std::error::Error>;
#[path = "personal_runtime_profile.rs"]
mod profile;
use profile::{personal_partition_path, PersonalProfileOwner};

// Convert logical coordinates only after validating the physical range. Rust's
// float-to-integer cast saturates, which must not silently redirect an input.
fn personal_physical_coordinate(logical: f64, scale: f64) -> Option<i32> {
    let value = (logical * scale).round();
    if value.is_finite() && (0.0..=f64::from(i32::MAX)).contains(&value) {
        Some(value as i32)
    } else {
        None
    }
}

// Opt-in, bounded, path-free diagnostics for the disposable Personal fixture.
fn personal_diagnostic(stage: &'static str) {
    use std::sync::{OnceLock, atomic::{AtomicUsize, Ordering}};
    static ENABLED: OnceLock<bool> = OnceLock::new();
    static START: OnceLock<Instant> = OnceLock::new();
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    if !*ENABLED.get_or_init(|| std::env::var_os("MUSEBENCH_PERSONAL_DIAGNOSTIC").is_some_and(|v|v == "1")) { return; }
    if COUNT.fetch_add(1,Ordering::Relaxed) >= 64 { return; }
    eprintln!("personal-diagnostic: {}ms {}", START.get_or_init(Instant::now).elapsed().as_millis(), stage);
}
struct MeasurementPersonalSourceEvidence {
    binding: DocumentBinding,
    hash: String,
    action_id: String,
    callback_serial: u64,
}
struct Document {
    id: String,
    role: String,
    measurement_destination: Option<String>,
    measurement_partition: Option<PathBuf>,
    measurement_placement_confirmed: bool,
    measurement_placed_at_paint: u64,
    measurement_source: Option<MeasurementPersonalSourceEvidence>,
    url: String,
    epoch: u64,
    navigation_id: Option<u64>,
    loading: bool,
    load_ok: bool,
    closed: bool,
    visible: bool,
    bounds: PersonalBounds,
    point: Option<(DocumentBinding, Value)>,
}
impl Document {
    fn measurement_accept_source(
        &mut self,
        binding: &DocumentBinding,
        current: &DocumentBinding,
        action: &str,
        callback_serial: u64,
        expected_hash: &str,
        value: &Value,
    ) -> bool {
        let Some(destination) = self.measurement_destination.as_deref() else {
            return false;
        };
        let expected_origin = match destination {
            "bot" | "ideas" => "https://muse.ai",
            "chat" => "https://www.meta.ai",
            _ => return false,
        };
        if self.role != "personal"
            || self.closed
            || self.loading
            || !self.load_ok
            || self.epoch == 0
            || binding != current
            || self.binding(&current.generation, current.account_generation) != *current
            || current.origin != expected_origin
            || !crate::continuation_measurement_contract::valid_text(action)
            || callback_serial == 0
            || self
                .measurement_source
                .as_ref()
                .is_some_and(|prior| callback_serial <= prior.callback_serial)
            || !measurement_hash_valid(expected_hash)
            || value["actionId"] != action
            || value["viewId"] != binding.view_id
            || value["epoch"] != binding.navigation_epoch
            || value["accountGeneration"] != binding.account_generation
            || value["sourceHash"] != expected_hash
        {
            return false;
        }
        self.measurement_source = Some(MeasurementPersonalSourceEvidence {
            binding: binding.clone(),
            hash: expected_hash.into(),
            action_id: action.into(),
            callback_serial,
        });
        true
    }
    fn measurement_source_ready(&self, binding: &DocumentBinding, expected_hash: &str) -> bool {
        if self.role != "personal"
            || self.closed
            || self.loading
            || !self.load_ok
            || self.epoch == 0
            || self.binding(&binding.generation, binding.account_generation) != *binding
            || !measurement_hash_valid(expected_hash)
        {
            return false;
        }
        self.measurement_source.as_ref().is_some_and(|source| {
            source.binding == *binding
                && source.hash == expected_hash
                && source.callback_serial > 0
                && crate::continuation_measurement_contract::valid_text(&source.action_id)
        })
    }
    fn measurement_identity(&self, destination: &str, prepared: &std::path::Path) -> bool {
        self.role == "personal"
            && self.measurement_destination.as_deref() == Some(destination)
            && self.measurement_partition.as_deref() == Some(prepared)
            && !self.id.is_empty()
            && !self.closed
            && !self.loading
            && self.load_ok
            && self.epoch > 0
    }
    fn measurement_paint_eligible(
        &self,
        paint: &PersonalBounds,
        clip: &PersonalBounds,
        viewport: &PersonalBounds,
        active: bool,
        occluded: bool,
    ) -> bool {
        fn valid(b: &PersonalBounds) -> bool {
            [b.x, b.y, b.width, b.height].iter().all(|x| x.is_finite())
                && b.width > 0.
                && b.height > 0.
        }
        fn contains(outer: &PersonalBounds, inner: &PersonalBounds) -> bool {
            inner.x >= outer.x
                && inner.y >= outer.y
                && inner.x + inner.width <= outer.x + outer.width
                && inner.y + inner.height <= outer.y + outer.height
        }
        self.measurement_placement_confirmed
            && self.visible
            && !self.closed
            && !self.loading
            && self.load_ok
            && active
            && !occluded
            && valid(paint)
            && valid(clip)
            && valid(viewport)
            && paint.x == self.bounds.x
            && paint.y == self.bounds.y
            && paint.width == self.bounds.width
            && paint.height == self.bounds.height
            && contains(clip, paint)
            && contains(viewport, paint)
    }
    fn same_document(&mut self, url: String, new_document: bool) -> Option<(u64, u64)> {
        if new_document
            || self.closed
            || self.loading
            || !self.load_ok
            || self.url == url
            || self.url.split('/').take(3).ne(url.split('/').take(3))
        {
            return None;
        }
        let previous = self.epoch;
        self.epoch = self.epoch.checked_add(1)?;
        self.measurement_placement_confirmed = false;
        self.url = url;
        self.navigation_id = None;
        self.point = None;
        Some((previous, self.epoch))
    }

    fn binding(&self, generation: &str, account: u64) -> DocumentBinding {
        DocumentBinding {
            generation: generation.into(),
            view_id: self.id.clone(),
            navigation_epoch: self.epoch,
            account_generation: account,
            origin: self.url.split('/').take(3).collect::<Vec<_>>().join("/"),
        }
    }
}
fn measurement_hash_valid(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn measurement_fixture_hashes(value: &Value) -> Option<BTreeMap<String, String>> {
    let map = value.as_object()?;
    if map.len() != 3 {
        return None;
    }
    ["bot", "ideas", "chat"]
        .into_iter()
        .map(|key| {
            let hash = map.get(key)?.as_str()?;
            measurement_hash_valid(hash).then(|| (key.to_owned(), hash.to_owned()))
        })
        .collect()
}
fn measurement_fixture_source(
    hashes: &BTreeMap<String, String>,
    destination: &str,
    observed_hash: &str,
) -> Option<(String, u64)> {
    if !matches!(destination, "bot" | "ideas" | "chat") {
        return None;
    }
    let expected = hashes.get(destination)?;
    (measurement_hash_valid(expected) && expected == observed_hash)
        .then(|| (format!("personal-fixture:{expected}"), 0))
}
fn measurement_three_retained(documents: &[&Document], prepared: &std::path::Path) -> bool {
    let personal: Vec<_> = documents
        .iter()
        .copied()
        .filter(|d| d.role == "personal" && !d.closed)
        .collect();
    if personal.len() != 3 {
        return false;
    }
    let mut ids = std::collections::BTreeSet::new();
    ["bot", "ideas", "chat"].into_iter().all(|destination| {
        let mut matches = personal
            .iter()
            .filter(|d| d.measurement_identity(destination, prepared));
        let Some(doc) = matches.next() else {
            return false;
        };
        matches.next().is_none() && ids.insert(doc.id.as_str())
    })
}
fn measurement_child_focus(
    binding: &DocumentBinding,
    action: &str,
    serial: u64,
    started_paint: u64,
    current_paint: u64,
    value: &Value,
) -> bool {
    serial > 0
        && started_paint > 0
        && started_paint == current_paint
        && value["actionId"] == action
        && value["viewId"] == binding.view_id
        && value["epoch"] == binding.navigation_epoch
        && value["accountGeneration"] == binding.account_generation
        && value["inputSerial"] == serial
        && value["currentElement"] == true
        && value["focused"] == true
        && value["visible"] == true
        && value["editable"] == true
}
struct Surface {
    view: gpui_webview::WebView,
    lease: WebViewInitializationLease,
    close_requested: Rc<Cell<bool>>,
    _context: wry::WebContext,
    document: Rc<RefCell<Document>>,
}
impl Drop for Surface {
    fn drop(&mut self) {
        self.document.borrow_mut().closed = true;
    }
}
// The shell close gate retains the actual GPUI parent while these slots exist.
// The copied handle alone does not extend the parent HWND lifetime.
struct PersonalParentHandle {
    raw: RawWindowHandle,
}
impl HasWindowHandle for PersonalParentHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the GPUI shell owns the Win32 parent on the foreground STA.
        // This wrapper is used only by the STA initialization future. The shell
        // close gate retains the parent while initialization, surfaces or their
        // retirement leases remain. poll_initializations checks the current
        // parent before accepting a late result. The borrow lasts only for this
        // wrapper borrow. Unexpected teardown cannot prove native cleanup and
        // retains unsettled leases; the raw value itself owns no HWND.
        Ok(unsafe { WindowHandle::borrow_raw(self.raw) })
    }
}
struct PersonalInitKeepalive {
    _profile: PersonalProfileOwner,
    _storage: Rc<PreparedStorage>,
}
struct PreparedPersonalNative {
    raw: wry::WebView,
    context: wry::WebContext,
}
struct PersonalInitialization {
    task: InitializationTask<PreparedPersonalNative, NativeError, WebViewInitializationLease>,
    lease: WebViewInitializationLease,
    callback: Option<PersonalCallbackLease>,
    parent: RawWindowHandle,
    account_generation: u64,
    storage: Rc<PreparedStorage>,
    destination: String,
    role: String,
    url: String,
    finished: bool,
    cancelled: bool,
}
struct ScriptCallback {
    id: String,
    raw: String,
    lease: Option<PersonalCallbackLease>,
}
impl Drop for ScriptCallback {
    fn drop(&mut self) {
        // A terminal payload may be consumed by the UI or deliberately discarded
        // after its owner closes. Release its allocation before its shared permit.
        drop(std::mem::take(&mut self.raw));
        if let Some(lease) = self.lease.take() {
            lease.consume();
        }
    }
}
struct ScriptJob {
    request: PersonalViewRequest,
    binding: DocumentBinding,
    key: String,
    started: Instant,
    polling: bool,
}
struct Controls {
    queue: VecDeque<Value>,
    bounds: Option<PersonalBounds>,
    visible: bool,
    serial: u64,
    measurement_paint_serial: u64,
    measurement_paint: Option<MeasurementPersonalPaint>,
}
#[derive(Clone)]
struct MeasurementPersonalPaint {
    serial: u64,
    bounds: PersonalBounds,
    clip: PersonalBounds,
    viewport: PersonalBounds,
}
#[derive(Default)]
struct PersonalCloseState {
    request: Option<String>,
    ticket: Option<String>,
    receipt: Option<OwnerReceipt>,
}
impl PersonalCloseState {
    fn begin(&mut self, action: SurfaceClose) -> Option<OwnerReceipt> {
        let (id, begin) = match action {
            SurfaceClose::Begin { request_id } => (request_id, true),
            SurfaceClose::Poll { request_id } => (request_id, false),
        };
        if self.request.as_ref().is_some_and(|old| *old != id) || self.request.is_none() && !begin {
            return Some(OwnerReceipt::unknown("personal-library"));
        }
        self.request.get_or_insert(id);
        self.receipt.clone()
    }
    fn poll(&mut self, service: &PersonalServiceHandle, drained: bool) {
        if self.request.is_none() || self.receipt.is_some() {
            return;
        }
        if let Some(ticket) = &self.ticket {
            if !drained {
                return;
            }
            if let Some(result) = service.poll(ticket) {
                self.receipt = Some(match result {
                    Ok(value)
                        if value["persisted"] == true
                            && value["dirty"] == false
                            && value["confirmed"] == true
                            && value["unknown"] == false
                            && !service.failed() =>
                    {
                        OwnerReceipt::confirmed("personal-library")
                    }
                    _ => OwnerReceipt::unknown("personal-library"),
                });
            }
        } else if drained {
            match service.submit("close", json!({})) {
                Ok(id) => self.ticket = Some(id),
                Err("busy") => {}
                Err(_) => self.receipt = Some(OwnerReceipt::unknown("personal-library")),
            }
        }
    }
}
#[derive(Default)]
struct ContinuationPersonal {
    action: Option<crate::continuation_workloads::surfaces::Action>,
    pending: Option<(String, DocumentBinding)>,
    value: Option<Value>,
    error: Option<String>,
    serial: u64,
    pages: Vec<String>,
    hashes: std::collections::BTreeSet<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MeasurementPersonalProbePurpose {
    Preparation,
    ActionSource,
    Arm,
    InputL1,
    InputL2,
}
// Each pending callback remains bound to its original action and owner.
#[derive(Clone)]
struct MeasurementPersonalPending {
    id: String,
    binding: DocumentBinding,
    action_id: String,
    input_serial: u64,
    callback_serial: u64,
    purpose: MeasurementPersonalProbePurpose,
    paint_serial: Option<u64>,
}
struct MeasurementPersonalCompletion {
    pending: MeasurementPersonalPending,
    value: Value,
}
// The caller resolves the retained owner document and supplies its current
// service/account context and fixture-owned hash map.
fn measurement_personal_source_callback(
    pending: &MeasurementPersonalPending,
    callback_id: &str,
    document: &mut Document,
    owner: (&str, u64),
    hashes: &BTreeMap<String, String>,
    callback_serial: u64,
    raw: &str,
) -> bool {
    if callback_id != pending.id || raw.len() > 16 * 1024 {
        return false;
    }
    let Some(destination) = document.measurement_destination.as_deref() else {
        return false;
    };
    let Some(expected_hash) = hashes.get(destination) else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(raw) else {
        return false;
    };
    if value["inputSerial"] != pending.input_serial {
        return false;
    }
    let current = document.binding(owner.0, owner.1);
    document.measurement_accept_source(
        &pending.binding,
        &current,
        &pending.action_id,
        callback_serial,
        expected_hash,
        &value,
    )
}
// Build a witness only from the same checked, current retained documents.
fn measurement_personal_documents_witness(
    documents: &[&Document], partition: &std::path::Path, generation: &str, account: u64,
    hashes: &BTreeMap<String, String>,
) -> Option<crate::continuation_measurement_ledger::PersonalReadyWitness> {
    use crate::continuation_measurement_ledger::{PersonalReadyDocument, PersonalReadyWitness};
    if !measurement_personal_documents_ready(documents, partition, generation, account, hashes) { return None; }
    let mut result = Vec::new();
    for document in documents.iter().copied().filter(|d| d.role == "personal" && !d.closed) {
        let destination = document.measurement_destination.as_ref()?.clone();
        let source = document.measurement_source.as_ref()?;
        let binding = document.binding(generation, account);
        result.push(PersonalReadyDocument { destination, view_id: binding.view_id, generation: binding.generation,
            account_generation: binding.account_generation, navigation_epoch: binding.navigation_epoch,
            origin: binding.origin, source_sha256: source.hash.clone(), source_action_id: source.action_id.clone(), callback_serial: source.callback_serial });
    }
    result.sort_by(|a,b| a.destination.cmp(&b.destination));
    let documents: [PersonalReadyDocument; 3] = result.try_into().ok()?;
    use std::os::windows::ffi::OsStrExt;
    let partition_bytes: Vec<u8> = partition.as_os_str().encode_wide().flat_map(u16::to_le_bytes).collect();
    Some(PersonalReadyWitness { partition_sha256: crate::continuation_measurement_contract::digest(&partition_bytes), documents })
}
fn measurement_personal_documents_ready(
    documents: &[&Document],
    partition: &std::path::Path,
    generation: &str,
    account: u64,
    hashes: &BTreeMap<String, String>,
) -> bool {
    if hashes.len() != 3 || !measurement_three_retained(documents, partition) {
        return false;
    }
    documents
        .iter()
        .filter(|document| document.role == "personal" && !document.closed)
        .all(|document| {
            let Some(destination) = document.measurement_destination.as_deref() else {
                return false;
            };
            let Some(hash) = hashes.get(destination) else {
                return false;
            };
            document.measurement_source_ready(&document.binding(generation, account), hash)
        })
}
// Route over the actual pending slot and
// callback reservation, with a resolver bound to the actual retained surface.
fn measurement_route_source_callback<F>(
    pending: &mut Option<MeasurementPersonalPending>,
    callbacks: &mut BTreeMap<String, (String, Instant)>,
    id: &str,
    resolve: F,
) -> bool
where
    F: FnOnce(&MeasurementPersonalPending) -> bool,
{
    let Some(job) = pending.as_ref() else {
        return false;
    };
    if job.id != id
        || callbacks
            .get(id)
            .is_none_or(|(view, _)| view != &job.binding.view_id)
        || !resolve(job)
    {
        return false;
    }
    callbacks.remove(id);
    pending.take();
    true
}
// One canonical Personal action remains owned until its ledger completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MeasurementPersonalStep {
    StartNavigation,
    PollNavigation,
    WaitSource,
    PollListener,
    PollHandler,
    PollL2,
}
#[derive(Default)]
struct MeasurementPersonalActionState {
    active: Option<crate::continuation_measurement_contract::MeasurementAction>,
    last_completed: Option<u16>,
    step: Option<MeasurementPersonalStep>,
    failed: bool,
}
impl MeasurementPersonalActionState {
    fn poll<F>(
        &mut self,
        now: u64,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        mut run: F,
    ) -> Result<bool, String>
    where
        F: FnMut(
            MeasurementPersonalStep,
            &crate::continuation_measurement_contract::MeasurementAction,
            &mut crate::continuation_measurement_ledger::MeasurementLedger,
        ) -> Result<bool, String>,
    {
        use crate::continuation_measurement_contract::MeasurementOwner;
        if self.failed {
            return Err("Personal measurement already failed".into());
        }
        let result = (|| {
            let Some(action) = ledger.due_action(now).map_err(|e| e.to_string())? else {
                if self.active.is_some() {
                    return Err("Personal active action is no longer due".into());
                }
                return Ok(false);
            };
            if action.operation.owner() != MeasurementOwner::Personal {
                if self.active.is_some() {
                    return Err("Personal active action changed owner".into());
                }
                return Ok(false);
            }
            if self.active.is_none() {
                if self
                    .last_completed
                    .is_some_and(|index| action.index <= index)
                {
                    return Err("Personal action replayed".into());
                }
                self.active = Some(action.clone());
                self.step = Some(MeasurementPersonalStep::StartNavigation);
            }
            if self.active.as_ref() != Some(&action) {
                return Err("Personal action changed".into());
            }
            let step = self.step.ok_or("Personal action step absent")?;
            let before = ledger.snapshot().actions_completed;
            if !run(step, &action, ledger)? {
                return Ok(false);
            }
            match step {
                MeasurementPersonalStep::StartNavigation => {
                    if ledger.snapshot().actions_completed != before {
                        return Err("Personal advanced before completion".into());
                    }
                    self.step = Some(MeasurementPersonalStep::PollNavigation);
                    Ok(false)
                }
                MeasurementPersonalStep::PollNavigation => {
                    if ledger.snapshot().actions_completed != before {
                        return Err("Personal advanced before source proof".into());
                    }
                    self.step = Some(MeasurementPersonalStep::WaitSource);
                    Ok(false)
                }
                MeasurementPersonalStep::WaitSource if matches!(action.operation, crate::continuation_measurement_contract::MeasurementOperation::PersonalType(_)) => {
                    if ledger.snapshot().actions_completed != before { return Err("Personal advanced before listener".into()); }
                    self.step = Some(MeasurementPersonalStep::PollListener); Ok(false)
                }
                MeasurementPersonalStep::PollListener | MeasurementPersonalStep::PollHandler => {
                    if ledger.snapshot().actions_completed != before { return Err("Personal advanced before final paint".into()); }
                    self.step = Some(if step == MeasurementPersonalStep::PollListener { MeasurementPersonalStep::PollHandler } else { MeasurementPersonalStep::PollL2 }); Ok(false)
                }
                MeasurementPersonalStep::WaitSource | MeasurementPersonalStep::PollL2 => {
                    if before.checked_add(1) != Some(ledger.snapshot().actions_completed) { return Err("Personal completion did not advance ledger".into()); }
                    self.last_completed = Some(action.index); self.active = None; self.step = None; Ok(true)
                }
            }
        })();
        if result.is_err() {
            self.failed = true;
        }
        result
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MeasurementPersonalNavigation {
    Wait,
    Select(&'static str),
    UseCurrentBot,
}
fn measurement_personal_navigation(
    operation: &crate::continuation_measurement_contract::MeasurementOperation,
    prepared: bool,
    ready: bool,
) -> MeasurementPersonalNavigation {
    use crate::continuation_measurement_contract::MeasurementOperation as Op;
    if !prepared || !ready {
        return MeasurementPersonalNavigation::Wait;
    }
    match operation {
        Op::PersonalChat | Op::PersonalChatReturn => MeasurementPersonalNavigation::Select("bot"),
        Op::PersonalType(_) => MeasurementPersonalNavigation::UseCurrentBot,
        Op::PersonalCollections => MeasurementPersonalNavigation::Select("ideas"),
        Op::PersonalMeta => MeasurementPersonalNavigation::Select("chat"),
        _ => MeasurementPersonalNavigation::Wait,
    }
}
// The caller resolves this Document from the retained owner and supplies the
// original issued ID and current service/account/fixture authority.
fn measurement_take_preparation(
    completion: &mut Option<MeasurementPersonalCompletion>,
    expected_id: &str,
    document: &Document,
    owner: (&str, u64),
    hashes: &BTreeMap<String, String>,
) -> Result<bool, String> {
    let Some(result) = completion.as_ref() else {
        return Ok(false);
    };
    let job = &result.pending;
    let destination = document
        .measurement_destination
        .as_deref()
        .ok_or("Personal destination absent")?;
    let hash = hashes
        .get(destination)
        .ok_or("Personal fixture hash absent")?;
    let current = document.binding(owner.0, owner.1);
    let source_matches = document.measurement_source.as_ref().is_some_and(|source| {
        source.binding == current
            && source.hash == *hash
            && source.action_id == job.action_id
            && source.callback_serial == job.callback_serial
    });
    let value = &result.value;
    if job.id != expected_id
        || job.callback_serial == 0
        || job.binding != current
        || !document.measurement_source_ready(&current, hash)
        || !source_matches
        || value["actionId"] != job.action_id
        || value["viewId"] != current.view_id
        || value["epoch"] != current.navigation_epoch
        || value["accountGeneration"] != current.account_generation
        || value["inputSerial"] != job.input_serial
        || value["sourceHash"] != *hash
    {
        return Err("Personal preparation completion stale or foreign".into());
    }
    completion.take();
    Ok(true)
}
struct MeasurementPersonalCommand {
    action: crate::continuation_measurement_contract::MeasurementAction,
    destination: String,
    ticket: String,
    sequence: u64,
    account_generation: u64,
}
fn measurement_personal_next_source(
    documents: &[&Document],
    partition: &std::path::Path,
    owner: (&str, u64),
    hashes: &BTreeMap<String, String>,
) -> Result<Option<String>, String> {
    if hashes.len() != 3 || !measurement_three_retained(documents, partition) {
        return Err("Personal retained sources unavailable".into());
    }
    for destination in ["bot", "ideas", "chat"] {
        let hash = hashes
            .get(destination)
            .filter(|hash| measurement_hash_valid(hash))
            .ok_or("Personal fixture hash unavailable")?;
        let document = documents
            .iter()
            .copied()
            .find(|document| document.measurement_identity(destination, partition))
            .ok_or("Personal document unavailable")?;
        let binding = document.binding(owner.0, owner.1);
        let origin = if destination == "chat" {
            "https://www.meta.ai"
        } else {
            "https://muse.ai"
        };
        if binding.origin != origin {
            return Err("Personal document origin invalid".into());
        }
        if !document.measurement_source_ready(&binding, hash) {
            return Ok(Some(destination.into()));
        }
    }
    Ok(None)
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum MeasurementPreparationStep {
    Select,
    Await {
        destination: String,
        callback_id: String,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum MeasurementPreparationOutcome {
    Pending,
    Issued {
        destination: String,
        callback_id: String,
    },
    Consumed,
    Complete,
}
#[derive(Default)]
struct MeasurementPreparationState {
    pending: Option<(String, String)>,
    failed: bool,
}
impl MeasurementPreparationState {
    fn poll<F>(&mut self, mut run: F) -> Result<bool, String>
    where
        F: FnMut(MeasurementPreparationStep) -> Result<MeasurementPreparationOutcome, String>,
    {
        if self.failed {
            return Err("Personal preparation already failed".into());
        }
        let step = match &self.pending {
            Some((destination, callback_id)) => MeasurementPreparationStep::Await {
                destination: destination.clone(),
                callback_id: callback_id.clone(),
            },
            None => MeasurementPreparationStep::Select,
        };
        let result = match run(step.clone()) {
            Ok(MeasurementPreparationOutcome::Pending) => Ok(false),
            Ok(MeasurementPreparationOutcome::Issued {
                destination,
                callback_id,
            }) if step == MeasurementPreparationStep::Select
                && matches!(destination.as_str(), "bot" | "ideas" | "chat")
                && crate::continuation_measurement_contract::valid_text(&callback_id) =>
            {
                self.pending = Some((destination, callback_id));
                Ok(false)
            }
            Ok(MeasurementPreparationOutcome::Consumed)
                if matches!(step, MeasurementPreparationStep::Await { .. }) =>
            {
                self.pending = None;
                Ok(false)
            }
            Ok(MeasurementPreparationOutcome::Complete)
                if step == MeasurementPreparationStep::Select =>
            {
                Ok(true)
            }
            Ok(_) => Err("Personal preparation transition invalid".into()),
            Err(error) => Err(error),
        };
        if result.is_err() {
            self.failed = true;
        }
        result
    }
}
struct MeasurementPersonalInputState {
    action: crate::continuation_measurement_contract::MeasurementAction,
    binding: DocumentBinding,
    request: crate::continuation_measurement_ledger::InputRequest,
    expected: String,
    listener_ready: bool,
    input_issued: bool,
    l1: Option<u64>,
}
// Controlled documents owned by the actual runtime for shell integration tests.
// No WebView or native source claim is made by this fixture.
#[cfg(test)]
struct ControlledPersonalDocuments {
    documents: Vec<Document>,
    partition: PathBuf,
    hashes: BTreeMap<String, String>,
}
pub struct PersonalRuntime {
    panel: Entity<PersonalPanel>,
    service: PersonalServiceHandle,
    window_id: String,
    _profile: PersonalProfileOwner,
    storage: Option<Rc<PreparedStorage>>,
    prepared: Receiver<Result<PreparedStorage, String>>,
    origins: Option<FixtureOrigins>,
    measurement_fixture_hashes: Option<BTreeMap<String, String>>,
    fixture_ticket: Option<String>,
    surfaces: BTreeMap<String, Surface>,
    account: Rc<Cell<u64>>,
    controls: Rc<RefCell<Controls>>,
    pending: BTreeMap<String, u64>,
    next: u64,
    applied: u64,
    scripts: BTreeMap<String, ScriptJob>,
    creations: BTreeMap<String, (PersonalViewRequest, Instant)>,
    initializations: BTreeMap<String, PersonalInitialization>,
    retiring_leases: Vec<WebViewInitializationLease>,
    script_tx: SyncSender<ScriptCallback>,
    script_rx: Receiver<ScriptCallback>,
    callback_views: BTreeMap<String, (String, Instant)>,
    initial_navigation: bool,
    last_poll: Instant,
    visible: bool,
    occluded: bool,
    status: String,
    events: Rc<RefCell<Vec<Value>>>,
    closed: u64,
    closing: PersonalCloseState,
    flushes: Vec<PersonalViewRequest>,
    continuation: Option<ContinuationPersonal>,
    measurement_action: MeasurementPersonalActionState,
    measurement_input: Option<MeasurementPersonalInputState>,
    #[cfg(test)]
    measurement_test_paint_override: Option<u64>,
    #[cfg(test)]
    measurement_test_documents: Option<ControlledPersonalDocuments>,
    measurement_preparation: MeasurementPreparationState,
    #[cfg(test)]
    measurement_preparation_calls: u64,
    #[cfg(test)]
    measurement_destination_preparation_calls: u64,
    measurement_preparation_serial: u64,
    measurement_prephase_navigation: Option<crate::continuation_measurement_contract::MeasurementAction>,
    measurement_prephase_wait: Option<&'static str>,
    measurement_command: Option<MeasurementPersonalCommand>,
    measurement_last_navigation: Option<u16>,
    measurement_navigation_settled: Option<u16>,
    measurement_input_serial: u64,
    measurement_pending: Option<MeasurementPersonalPending>,
    measurement_callback_serial: u64,
    measurement_value: Option<MeasurementPersonalCompletion>,
}
impl PersonalRuntime {
    fn measurement_other_work_clear(&self) -> bool {
        !self.service.failed()
            && self.closing.request.is_none()
            && self.fixture_ticket.is_none()
            && self.pending.is_empty()
            && self.creations.is_empty()
            && self.initializations.is_empty()
            && self.retiring_leases.is_empty()
            && self.scripts.is_empty()
            && self.callback_views.is_empty()
            && self.flushes.is_empty()
            && self.measurement_command.is_none()
    }
    fn measurement_preparation_quiescent(&self) -> bool {
        self.measurement_other_work_clear()
            && !self.measurement_preparation.failed
            && self.measurement_preparation.pending.is_none()
            && self.measurement_pending.is_none()
            && self.measurement_value.is_none()
    }
    #[allow(dead_code)]
    pub(crate) fn measurement_personal_sources_ready(&self) -> bool { self.measurement_personal_ready() }
    pub(crate) fn measurement_personal_ready_witness(&self) -> Option<crate::continuation_measurement_ledger::PersonalReadyWitness> {
        if !self.measurement_personal_ready() { return None; }
        #[cfg(test)]
        if let Some(controlled) = &self.measurement_test_documents {
            let docs: Vec<_> = controlled.documents.iter().collect();
            return measurement_personal_documents_witness(&docs, &controlled.partition, self.service.generation(), self.account.get(), &controlled.hashes);
        }
        let storage = self.storage.as_ref()?;
        let documents: Vec<_> = self.surfaces.values().map(|surface| surface.document.borrow()).collect();
        let refs: Vec<&Document> = documents.iter().map(|document| &**document).collect();
        measurement_personal_documents_witness(&refs, &storage.partition, self.service.generation(), self.account.get(), self.measurement_fixture_hashes.as_ref()?)
    }
    // Uses the same Document acceptance and witness validation as production,
    // with controlled source callbacks and without native WebView surfaces.
    #[cfg(test)]
    pub(crate) fn measurement_settle_service_fixture(&mut self, endpoint: &crate::personal_service::PersonalServiceEndpoint) {
        let request = endpoint.try_recv().expect("controlled fixture request").value;
        endpoint.accept(json!({"protocol":2,"generation":self.service.generation(),"kind":"personal.native.response","domain":"personal","requestId":request["requestId"],"method":"fixture","result":{}})).unwrap();
        self.service.poll(request["requestId"].as_str().unwrap()).expect("controlled fixture completion").unwrap();
        self.fixture_ticket = None;
    }
    #[cfg(test)]
    pub(crate) fn measurement_seed_documents_fixture(&mut self) {
        let partition = PathBuf::from("prepared-partition");
        let hashes = BTreeMap::from([("bot".to_string(), "a".repeat(64)), ("ideas".to_string(), "b".repeat(64)), ("chat".to_string(), "c".repeat(64))]);
        self.account.set(7);
        let mut documents = Vec::new();
        for (serial, destination) in ["bot", "ideas", "chat"].into_iter().enumerate() {
            let mut doc = tests::personal_measurement_document(&format!("view-{destination}"), destination);
            if destination == "chat" { doc.url = "https://www.meta.ai/".into(); }
            let binding = doc.binding(self.service.generation(), self.account.get());
            let hash = &hashes[destination];
            let probe = json!({"actionId":"source-check","viewId":binding.view_id,"epoch":binding.navigation_epoch,"accountGeneration":binding.account_generation,"sourceHash":hash});
            assert!(doc.measurement_accept_source(&binding, &binding, "source-check", serial as u64 + 1, hash, &probe));
            documents.push(doc);
        }
        self.measurement_test_documents = Some(ControlledPersonalDocuments { documents, partition, hashes });
    }
    #[cfg(test)]
    pub(crate) fn measurement_invalidate_document_fixture(&mut self, destination: &str) {
        if let Some(controlled) = &mut self.measurement_test_documents {
            if let Some(doc) = controlled.documents.iter_mut().find(|doc| doc.measurement_destination.as_deref() == Some(destination)) { doc.epoch += 1; }
        }
    }
    fn measurement_personal_ready(&self) -> bool {
        #[cfg(test)]
        if let Some(controlled) = &self.measurement_test_documents {
            let docs: Vec<_> = controlled.documents.iter().collect();
            return self.measurement_preparation_quiescent() && measurement_personal_documents_ready(&docs, &controlled.partition, self.service.generation(), self.account.get(), &controlled.hashes);
        }
        if !self.measurement_personal_prepared() || !self.measurement_preparation_quiescent() {
            return false;
        }
        let (Some(storage), Some(hashes)) = (&self.storage, &self.measurement_fixture_hashes)
        else {
            return false;
        };
        let documents: Vec<_> = self
            .surfaces
            .values()
            .map(|surface| surface.document.borrow())
            .collect();
        let refs: Vec<&Document> = documents.iter().map(|document| &**document).collect();
        measurement_personal_documents_ready(
            &refs,
            &storage.partition,
            self.service.generation(),
            self.account.get(),
            hashes,
        )
    }
    #[allow(dead_code)]
    fn measurement_personal_prepared(&self) -> bool {
        let Some(storage) = &self.storage else {
            return false;
        };
        if self.measurement_fixture_hashes.is_none()
            || self.origins.is_none()
            || self.service.failed()
            || self.closing.request.is_some()
        {
            return false;
        }
        let documents: Vec<_> = self
            .surfaces
            .values()
            .map(|s| s.document.borrow())
            .collect();
        let refs: Vec<&Document> = documents.iter().map(|d| &**d).collect();
        if !measurement_three_retained(&refs, &storage.partition) {
            return false;
        }
        refs.iter()
            .filter(|d| d.role == "personal" && !d.closed)
            .all(|d| {
                let expected_origin = match d.measurement_destination.as_deref() {
                    Some("bot" | "ideas") => "https://muse.ai",
                    Some("chat") => "https://www.meta.ai",
                    _ => return false,
                };
                let binding = d.binding(self.service.generation(), self.account.get());
                binding.origin == expected_origin && self.current(&binding)
            })
    }
    #[allow(dead_code)]
    // A current retained source and real eligible paint for an accepted Personal action.
    pub(crate) fn measurement_activity_paint(&self, view: &crate::continuation_measurement_ledger::ViewIdentity, source: &str, window: &Window) -> Option<u64> {
        if !self.measurement_personal_ready() { return None; }
        let surface = self.surfaces.get(&view.id)?;
        let document = surface.document.borrow();
        let binding = document.binding(self.service.generation(), self.account.get());
        if binding.view_id != view.id || binding.navigation_epoch != view.epoch { return None; }
        let destination = document.measurement_destination.as_ref()?;
        let hash = self.measurement_fixture_hashes.as_ref()?.get(destination)?;
        if source != format!("personal-fixture:{hash}") { return None; }
        self.measurement_current_paint(&binding, window)
    }
    fn measurement_current_paint(&self, binding: &DocumentBinding, window: &Window) -> Option<u64> {
        if self.service.failed()
            || self.closing.request.is_some()
            || !self.visible
            || self.occluded
            || !self.current(binding)
        {
            return None;
        }
        let visible = self
            .surfaces
            .values()
            .filter(|s| {
                let d = s.document.borrow();
                d.role == "personal" && d.visible && !d.closed
            })
            .count();
        if visible != 1 {
            return None;
        }
        let surface = self.surfaces.get(&binding.view_id)?;
        let document = surface.document.borrow();
        let controls = self.controls.borrow();
        let paint = controls.measurement_paint.as_ref()?;
        (paint.serial > document.measurement_placed_at_paint
            && document.measurement_paint_eligible(
                &paint.bounds,
                &paint.clip,
                &paint.viewport,
                window.is_window_active(),
                self.occluded,
            ))
        .then_some(paint.serial)
    }
    pub fn new(profile:Arc<PilotProfile>,service:PersonalServiceHandle,window_id:String,window:&mut Window,cx:&mut Context<Self>)->Self {
        Self::new_owned(PersonalProfileOwner::Pilot(profile),service,window_id,window,cx)
    }
    pub(crate) fn new_ordinary(profile:Arc<musebench_platform::process::OrdinaryPersonalResources>,service:PersonalServiceHandle,window:&mut Window,cx:&mut Context<Self>)->Self {
        Self::new_owned(PersonalProfileOwner::Ordinary(profile),service,"ordinary-personal".into(),window,cx)
    }
    fn new_owned(profile:PersonalProfileOwner,service:PersonalServiceHandle,window_id:String,window:&mut Window,cx:&mut Context<Self>)->Self {
        let (tx, prepared) = sync_channel(1);
        let owned = profile.clone();
        std::thread::spawn(move || {
            let result = (|| {
                owned.revalidate_owned_paths().map_err(|e| e.to_string())?;
                PreparedStorage::prepare(&owned.data_directory()?, "musebench-personal-muse")
                    .map_err(|e| e.to_string())
            })();
            let _ = tx.send(result);
        });
        let controls = Rc::new(RefCell::new(Controls {
            queue: VecDeque::new(),
            bounds: None,
            visible: false,
            serial: 0,
            measurement_paint_serial: 0,
            measurement_paint: None,
        }));
        let commands = controls.clone();
        let bounds = controls.clone();
        let visibility = controls.clone();
        let panel = cx.new(|_| {
            PersonalPanel::new(
                service.generation().into(),
                window_id.clone(),
                move |command| {
                    let mut c = commands.borrow_mut();
                    if c.queue.len() < 32 {
                        c.queue.push_back(command.wire());
                    }
                },
                move |b| {
                    let next = PersonalBounds {
                        x: f32::from(b.origin.x) as f64,
                        y: f32::from(b.origin.y) as f64,
                        width: f32::from(b.size.width) as f64,
                        height: f32::from(b.size.height) as f64,
                    };
                    let mut c = bounds.borrow_mut();
                    if c.bounds.as_ref().is_none_or(|old| {
                        old.x != next.x
                            || old.y != next.y
                            || old.width != next.width
                            || old.height != next.height
                    }) {
                        c.bounds = Some(next);
                        c.serial += 1;
                    }
                },
                move |v| {
                    let mut c = visibility.borrow_mut();
                    if c.visible != v {
                        c.visible = v;
                        c.serial += 1;
                    }
                },
            )
        });
        let paint_controls = controls.clone();
        let paint_service = service.clone();
        panel.update(cx, |panel, _| {
            panel
                .install_measurement_paint(move |paint| {
                    let to_bounds = |b: Bounds<Pixels>| PersonalBounds {
                        x: f64::from(f32::from(b.origin.x)),
                        y: f64::from(f32::from(b.origin.y)),
                        width: f64::from(f32::from(b.size.width)),
                        height: f64::from(f32::from(b.size.height)),
                    };
                    let mut c = paint_controls.borrow_mut();
                    let Some(serial) = c.measurement_paint_serial.checked_add(1) else {
                        c.measurement_paint = None;
                        paint_service.mark_unknown();
                        return;
                    };
                    c.measurement_paint_serial = serial;
                    c.measurement_paint = Some(MeasurementPersonalPaint {
                        serial,
                        bounds: to_bounds(paint.bounds),
                        clip: to_bounds(paint.clip),
                        viewport: PersonalBounds {
                            x: 0.,
                            y: 0.,
                            width: f64::from(f32::from(paint.viewport.width)),
                            height: f64::from(f32::from(paint.viewport.height)),
                        },
                    });
                })
                .expect("new Personal panel measurement paint sink");
        });
        let fixture_ticket = service.submit("fixture", json!({})).ok();
        let (script_tx, script_rx) = sync_channel(32);
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            if this
                .update_in(cx, |this, window, cx| this.tick(window, cx))
                .is_err()
            {
                break;
            }
        })
        .detach();
        Self {
            panel,
            service,
            window_id,
            _profile: profile,
            storage: None,
            prepared,
            origins: None,
            measurement_fixture_hashes: None,
            fixture_ticket,
            surfaces: BTreeMap::new(),
            account: Rc::new(Cell::new(0)),
            controls,
            pending: BTreeMap::new(),
            next: 0,
            applied: 0,
            scripts: BTreeMap::new(),
            creations: BTreeMap::new(),
            initializations: BTreeMap::new(),
            retiring_leases: Vec::new(),
            script_tx,
            script_rx,
            callback_views: BTreeMap::new(),
            initial_navigation: true,
            last_poll: Instant::now(),
            visible: false,
            occluded: false,
            status: "Preparing offline Personal fixture".into(),
            events: Rc::new(RefCell::new(Vec::new())),
            closed: 0,
            closing: PersonalCloseState::default(),
            flushes: Vec::new(),
            continuation: crate::continuation_workloads::surfaces::enabled()
                .then(ContinuationPersonal::default),
            measurement_action: MeasurementPersonalActionState::default(),
            measurement_input: None,
            #[cfg(test)]
            measurement_test_paint_override: None,
            #[cfg(test)]
            measurement_test_documents: None,
            measurement_preparation: MeasurementPreparationState::default(),
            #[cfg(test)]
            measurement_preparation_calls: 0,
            #[cfg(test)]
            measurement_destination_preparation_calls: 0,
            measurement_preparation_serial: 0,
            measurement_prephase_navigation: None,
            measurement_prephase_wait: None,
            measurement_command: None,
            measurement_last_navigation: None,
            measurement_navigation_settled: None,
            measurement_input_serial: 0,
            measurement_pending: None,
            measurement_callback_serial: 0,
            measurement_value: None,
        }
    }
    fn continuation_action(
        &mut self,
        action: crate::continuation_workloads::surfaces::Action,
        window: &mut Window,
    ) -> Result<crate::continuation_workloads::surfaces::Observation, String> {
        use crate::continuation_workloads::surfaces::{Action, InputView, Observation};
        if self.closing.request.is_some()
            || self.service.failed()
            || self.measurement_pending.is_some()
            || self.measurement_value.is_some()
        {
            return Err("Personal owner unavailable".into());
        }
        let state = self
            .continuation
            .as_mut()
            .ok_or("Personal fixture registry absent")?;
        if let Some(error) = &state.error {
            return Err(error.clone());
        }
        if state.action != Some(action) {
            if state.pending.is_some() {
                return Ok(Observation::Pending);
            }
            state.action = Some(action);
            state.value = None;
            let destination = match action {
                Action::PersonalChat | Action::PersonalChatReturn => Some("bot"),
                Action::PersonalCollections => Some("ideas"),
                Action::PersonalMeta => Some("chat"),
                Action::PersonalType | Action::Observe => None,
                _ => return Err("unsupported fixed Personal action".into()),
            };
            if let Some(destination) = destination {
                if !self.submit_command(json!({"type":"navigate","destination":destination})) {
                    return Err("Personal source navigation not admitted".into());
                }
            }
        }
        if !self.pending.is_empty() || !self.creations.is_empty() || !self.initializations.is_empty() || !self.retiring_leases.is_empty() {
            return Ok(Observation::Pending);
        }
        let role = match action {
            Action::PersonalCollections => "ideas",
            Action::PersonalMeta => "chat",
            _ => "bot",
        };
        let Some(surface) = self.surfaces.values().find(|s| {
            let d = s.document.borrow();
            d.role == "personal"
                && d.measurement_destination.as_deref() == Some(role)
                && d.visible
                && !d.closed
                && !d.loading
                && d.load_ok
        }) else {
            return Ok(Observation::Pending);
        };
        let binding = surface
            .document
            .borrow()
            .binding(self.service.generation(), self.account.get());
        let value = self.continuation.as_mut().unwrap().value.take();
        if let Some(value) = value {
            if value["viewId"] != binding.view_id || value["epoch"] != binding.navigation_epoch {
                return Err("Personal fixture observation stale".into());
            }
            let hash = value["sourceHash"]
                .as_str()
                .filter(|s| {
                    s.len() == 64
                        && s.bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                })
                .ok_or("Personal actual fixture HTML identity missing")?;
            let state = self.continuation.as_mut().unwrap();
            state.hashes.insert(hash.into());
            match action {
                Action::PersonalType => {
                    return Ok(Observation::DomInput {
                        input: InputView {
                            view_id: binding.view_id,
                            epoch: binding.navigation_epoch,
                            text: value["text"].as_str().unwrap_or("").into(),
                            focused: window.is_window_active() && value["focused"] == true,
                            visible: value["visible"] == true,
                            editable: value["editable"] == true,
                        },
                        update: value.get("update").filter(|v| !v.is_null()).cloned(),
                    });
                }
                Action::Observe => {
                    return Ok(Observation::Semantic(
                        json!({"pages":state.pages,"htmlHashes":state.hashes,"text":value["text"],"visibleCount":self.surfaces.values().filter(|s|s.document.borrow().visible).count(),"retainedCount":self.surfaces.len()}),
                    ));
                }
                _ => {
                    state.pages.push(
                        match action {
                            Action::PersonalCollections => "collections",
                            Action::PersonalMeta => "meta",
                            _ => "chat",
                        }
                        .into(),
                    );
                    return Ok(Observation::Complete);
                }
            }
        }
        let state = self.continuation.as_mut().unwrap();
        if state.pending.is_some() {
            return Ok(Observation::Pending);
        }
        state.serial += 1;
        let id = format!("continuation-personal-{}", state.serial);
        let script=include_str!("continuation_personal.js").replace("__BINDING__",&json!({"viewId":binding.view_id,"epoch":binding.navigation_epoch,"arm":action==Action::PersonalType}).to_string());
        state.pending = Some((id.clone(), binding.clone()));
        self.callback_views
            .insert(id.clone(), (binding.view_id, Instant::now()));
        let tx = self.script_tx.clone();
        let service = self.service.clone();
        if surface
            .view
            .raw()
            .evaluate_script_with_callback(&script, move |raw| {
                if tx
                    .try_send(ScriptCallback {
                        id: id.clone(),
                        raw,
                        lease: None,
                    })
                    .is_err()
                {
                    service.mark_unknown();
                }
            })
            .is_err()
        {
            self.service.mark_unknown();
            return Err("Personal fixed observation callback unavailable".into());
        }
        Ok(Observation::Pending)
    }
    // Called by the private measurement action consumer after canonical action
    // admission; the ordinary Personal service never calls this path.
    fn measurement_issue_source_probe(
        &mut self,
        binding: DocumentBinding,
        action_id: &str,
        input_serial: u64,
        expected: &str,
        purpose: MeasurementPersonalProbePurpose,
        paint_serial: Option<u64>,
    ) -> Result<(), String> {
        if self.service.failed()
            || self.closing.request.is_some()
            || self.measurement_pending.is_some()
            || self.measurement_value.is_some()
            || self
                .continuation
                .as_ref()
                .is_some_and(|state| state.pending.is_some())
            || !self.current(&binding)
            || !crate::continuation_measurement_contract::valid_text(action_id)
            || !crate::continuation_measurement_contract::valid_text(expected)
            || input_serial == 0
        {
            return Err("Personal measurement owner unavailable".into());
        }
        let Some(surface) = self.surfaces.get(&binding.view_id) else {
            return Err("Personal measurement view unavailable".into());
        };
        let document = surface.document.borrow();
        let Some(destination) = document.measurement_destination.as_deref() else {
            return Err("Personal measurement destination unavailable".into());
        };
        if document.role != "personal"
            || self
                .measurement_fixture_hashes
                .as_ref()
                .and_then(|hashes| hashes.get(destination))
                .is_none_or(|hash| !measurement_hash_valid(hash))
        {
            return Err("Personal measurement source unavailable".into());
        }
        drop(document);
        let Some(serial) = self.measurement_callback_serial.checked_add(1) else {
            self.service.mark_unknown();
            return Err("Personal callback serial exhausted".into());
        };
        let id = format!("measurement-personal-{serial}");
        let script = include_str!("continuation_measurement_personal.js").replace("__BINDING__", &json!({"actionId":action_id,"viewId":binding.view_id.clone(),"epoch":binding.navigation_epoch,"accountGeneration":binding.account_generation,"inputSerial":input_serial,"expected":expected,"arm":purpose == MeasurementPersonalProbePurpose::Arm}).to_string());
        self.measurement_callback_serial = serial;
        self.measurement_pending = Some(MeasurementPersonalPending {
            id: id.clone(),
            binding: binding.clone(),
            action_id: action_id.into(),
            input_serial,
            callback_serial: serial,
            purpose,
            paint_serial,
        });
        self.callback_views
            .insert(id.clone(), (binding.view_id.clone(), Instant::now()));
        let tx = self.script_tx.clone();
        let service = self.service.clone();
        if surface
            .view
            .raw()
            .evaluate_script_with_callback(&script, move |raw| {
                if tx
                    .try_send(ScriptCallback {
                        id: id.clone(),
                        raw,
                        lease: None,
                    })
                    .is_err()
                {
                    service.mark_unknown();
                }
            })
            .is_err()
        {
            self.service.mark_unknown();
            return Err("Personal measurement callback unavailable".into());
        }
        Ok(())
    }
    // Private Task6 owner route. The current slice stops after real navigation;
    // source/input receipt paths are deliberately unavailable until their tests.
    pub(crate) fn measurement_personal_poll(&mut self, now: u64, ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        self.measurement_personal_poll_inner(now, ledger, None, window, cx)
    }
    #[cfg(test)]
    fn measurement_personal_poll_fixture(&mut self, now: u64, ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger, observation: crate::continuation_measurement_ledger::Observation, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        self.measurement_personal_poll_inner(now, ledger, Some(observation), window, cx)
    }
    fn measurement_personal_poll_inner(&mut self, now: u64, ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger, observation: Option<crate::continuation_measurement_ledger::Observation>, window: &mut Window, cx: &mut Context<Self>) -> Result<bool, String> {
        // Preparation must have completed before phase start. The shell uses
        // the private preparation entry during the original readiness window.
        if self.measurement_action.active.is_none() {
            let due = match ledger.due_action(now) {
                Ok(due) => due,
                Err(error) => {
                    if self.measurement_preparation.pending.is_some()
                        || self.measurement_pending.is_some()
                        || self.measurement_value.is_some()
                    {
                        self.measurement_preparation.failed = true;
                        self.service.mark_unknown();
                    }
                    return Err(error.to_string());
                }
            };
            let Some(action) = due else {
                return Ok(false);
            };
            if action.operation.owner()
                != crate::continuation_measurement_contract::MeasurementOwner::Personal
            {
                return Ok(false);
            }
            if !self.measurement_personal_ready() {
                if self.measurement_preparation.pending.is_some()
                    || self.measurement_pending.is_some()
                    || self.measurement_value.is_some()
                {
                    self.measurement_preparation.failed = true;
                    self.service.mark_unknown();
                }
                return Err("Personal preparation incomplete before phase".into());
            }
        }
        let mut state = std::mem::take(&mut self.measurement_action);
        let result = state.poll(now, ledger, |step, action, ledger| {
            if self.service.failed() || self.closing.request.is_some() {
                return Err("Personal owner unavailable".into());
            }
            match step {
                MeasurementPersonalStep::StartNavigation => {
                    match measurement_personal_navigation(
                        &action.operation,
                        self.measurement_personal_prepared(),
                        self.measurement_personal_ready(),
                    ) {
                        MeasurementPersonalNavigation::Wait => Ok(false),
                        MeasurementPersonalNavigation::Select(destination) => {
                            self.measurement_start_navigation(action, destination)
                        }
                        MeasurementPersonalNavigation::UseCurrentBot => {
                            Ok(self.surfaces.values().any(|surface| {
                                let document = surface.document.borrow();
                                document.role == "personal"
                                    && document.measurement_destination.as_deref() == Some("bot")
                                    && document.visible
                                    && !document.closed
                                    && !document.loading
                                    && document.load_ok
                                    && document.epoch > 0
                            }))
                        }
                    }
                }
                MeasurementPersonalStep::PollNavigation => if matches!(
                    &action.operation,
                    crate::continuation_measurement_contract::MeasurementOperation::PersonalType(_)
                ) {
                    Ok(true)
                } else {
                    self.measurement_poll_navigation(action, cx)
                },
                MeasurementPersonalStep::WaitSource | MeasurementPersonalStep::PollListener | MeasurementPersonalStep::PollHandler | MeasurementPersonalStep::PollL2 => {
                    if self.fixture_ticket.is_some() || self.measurement_command.is_some() || !self.pending.is_empty() || !self.creations.is_empty() || !self.initializations.is_empty() || !self.retiring_leases.is_empty() || !self.scripts.is_empty() || !self.flushes.is_empty() { return Ok(false); }
                    let destination = match &action.operation {
                        crate::continuation_measurement_contract::MeasurementOperation::PersonalChat | crate::continuation_measurement_contract::MeasurementOperation::PersonalChatReturn | crate::continuation_measurement_contract::MeasurementOperation::PersonalType(_) => "bot",
                        crate::continuation_measurement_contract::MeasurementOperation::PersonalCollections => "ideas",
                        crate::continuation_measurement_contract::MeasurementOperation::PersonalMeta => "chat",
                        _ => return Err("Personal operation invalid".into()),
                    };
                    let candidates: Vec<_> = self.surfaces.values().filter_map(|surface| {
                        let doc = surface.document.borrow();
                        (doc.role == "personal" && doc.measurement_destination.as_deref() == Some(destination) && doc.visible && !doc.closed && !doc.loading && doc.load_ok).then(|| surface.document.clone())
                    }).collect();
                    if candidates.len() > 1 { return Err("Personal destination ambiguous".into()); }
                    let Some(document) = candidates.first() else { return Ok(false); };
                    let binding = document.borrow().binding(self.service.generation(), self.account.get());
                    let Some(paint) = self.measurement_current_paint(&binding, window) else { return Ok(false); };
                    if self.measurement_pending.is_some() { return Ok(false); }
                    if self.measurement_value.is_some() {
                        let doc = document.borrow();
                        return match step {
                            MeasurementPersonalStep::WaitSource if matches!(action.operation, crate::continuation_measurement_contract::MeasurementOperation::PersonalType(_)) => self.measurement_start_type(action, &doc, ledger, now, paint),
                            MeasurementPersonalStep::WaitSource => match &observation { Some(value) => self.measurement_complete_navigation(action, &doc, ledger, now, value.clone(), paint), None => self.measurement_complete_navigation_owned(action, &doc, ledger, now, paint) },
                            MeasurementPersonalStep::PollListener => self.measurement_accept_type_listener(&doc, paint),
                            MeasurementPersonalStep::PollHandler => match &observation { Some(value) => self.measurement_admit_type_l1(&doc, ledger, now, value.clone(), paint), None => self.measurement_admit_type_l1_owned(&doc, ledger, now, paint) },
                            MeasurementPersonalStep::PollL2 => match &observation { Some(value) => self.measurement_admit_type_l2(&doc, ledger, now, value.clone(), paint), None => self.measurement_admit_type_l2_owned(&doc, ledger, now, paint) },
                            _ => unreachable!(),
                        };
                    }
                    let (purpose, serial, expected) = match step {
                        MeasurementPersonalStep::WaitSource => {
                            let serial = self.measurement_input_serial.checked_add(1).ok_or("Personal input serial exhausted")?;
                            self.measurement_input_serial = serial;
                            (MeasurementPersonalProbePurpose::ActionSource, serial, action.operation.input_text().unwrap_or("source-probe").to_owned())
                        }
                        _ => {
                            let input = self.measurement_input.as_ref().ok_or("Personal input absent")?;
                            if input.binding != binding || input.action != *action { return Err("Personal input binding changed".into()); }
                            let purpose = match step { MeasurementPersonalStep::PollListener => MeasurementPersonalProbePurpose::Arm, MeasurementPersonalStep::PollHandler => MeasurementPersonalProbePurpose::InputL1, MeasurementPersonalStep::PollL2 => MeasurementPersonalProbePurpose::InputL2, _ => unreachable!() };
                            if step == MeasurementPersonalStep::PollListener && paint != input.request.layout_epoch { return Err("Personal listener missed armed L0".into()); }
                            if step == MeasurementPersonalStep::PollHandler && !input.input_issued { return Ok(false); }
                            if step == MeasurementPersonalStep::PollHandler && paint <= input.request.layout_epoch { return Ok(false); }
                            if step == MeasurementPersonalStep::PollL2 && input.l1.is_none_or(|l1| paint <= l1) { return Ok(false); }
                            (purpose, input.request.input_serial, input.expected.clone())
                        }
                    };
                    self.measurement_issue_source_probe(binding, &action.id, serial, &expected, purpose, Some(paint))?;
                    Ok(false)
                },
            }
        });
        self.measurement_action = state;
        result
    }
    fn measurement_start_navigation(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        destination: &str,
    ) -> Result<bool, String> {
        if self.service.failed()
            || self.closing.request.is_some()
            || self.measurement_command.is_some()
            || self
                .measurement_last_navigation
                .is_some_and(|index| action.index <= index)
            || !matches!(measurement_personal_navigation(&action.operation, true, true), MeasurementPersonalNavigation::Select(expected) if expected == destination)
        {
            return Err("Personal navigation unavailable or replayed".into());
        }
        let sequence = self
            .next
            .checked_add(1)
            .ok_or("Personal command serial exhausted")?;
        let context = json!({"generation":self.service.generation(),"windowId":self.window_id,"actionId":action.id});
        let ticket = match self.service.submit(
            "command",
            json!({"context":context,"input":{"type":"navigate","destination":destination}}),
        ) {
            Ok(ticket) => ticket,
            Err("busy") => return Ok(false),
            Err(_) => {
                self.service.mark_unknown();
                return Err("Personal command outcome unknown".into());
            }
        };
        self.next = sequence;
        self.measurement_last_navigation = Some(action.index);
        self.measurement_command = Some(MeasurementPersonalCommand {
            action: action.clone(),
            destination: destination.into(),
            ticket,
            sequence,
            account_generation: self.account.get(),
        });
        Ok(true)
    }
    fn measurement_poll_navigation(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let Some(command) = self.measurement_command.as_ref() else {
            return Err("Personal command absent or consumed".into());
        };
        if command.action != *action || self.service.failed() || self.closing.request.is_some() {
            return Err("Personal command stale or unknown".into());
        }
        if command.sequence < self.applied {
            self.service.mark_unknown();
            return Err("Personal command superseded".into());
        }
        let Some(result) = self.service.poll(&command.ticket) else {
            return Ok(false);
        };
        let value = match result {
            Ok(value) => value,
            Err(_) => {
                self.service.mark_unknown();
                return Err("Personal command outcome unknown".into());
            }
        };
        if value["generation"] != self.service.generation()
            || value["windowId"] != self.window_id
            || value["accountGeneration"].as_u64() != Some(command.account_generation)
            || self.account.get() != command.account_generation
            || value["destination"] != command.destination
            || !value["error"].is_null()
        {
            self.service.mark_unknown();
            return Err("Personal command response stale or invalid".into());
        }
        if command.sequence >= self.applied {
            let accepted = self.panel.update(cx, |panel, cx| {
                let accepted = panel.apply_snapshot(value);
                if accepted {
                    cx.notify();
                }
                accepted
            });
            if !accepted {
                self.service.mark_unknown();
                return Err("Personal command snapshot invalid".into());
            }
            self.applied = command.sequence;
        }
        self.measurement_navigation_settled = Some(action.index);
        self.measurement_command = None;
        Ok(true)
    }
    // Trusted shell calls only before ledger phase origin, under its existing readiness deadline.
    #[cfg(test)]
    pub(crate) fn measurement_preparation_calls_fixture(&self) -> u64 { self.measurement_preparation_calls }
    #[cfg(test)]
    pub(crate) fn measurement_destination_preparation_calls_fixture(&self) -> u64 { self.measurement_destination_preparation_calls }
    fn measurement_prephase_document_present(&self, destination: &str) -> bool {
        let Some(storage) = &self.storage else { return false; };
        self.surfaces.values().any(|surface| {
            let document = surface.document.borrow();
            document.measurement_identity(destination, &storage.partition) && !document.loading && document.load_ok
                && self.current(&document.binding(self.service.generation(), self.account.get()))
        })
    }
    // Pre-origin only: reuse the owned service command and exact settlement path.
    pub(crate) fn measurement_prepare_destinations_step(&mut self, cx: &mut Context<Self>) -> Result<bool, String> {
        #[cfg(test)]
        { self.measurement_destination_preparation_calls = self.measurement_destination_preparation_calls.saturating_add(1); }
        // Controlled test Documents still pass the shared readiness/source validator.
        #[cfg(test)]
        if self.measurement_test_documents.is_some() { return Ok(self.measurement_personal_ready()); }
        use crate::continuation_measurement_contract::{MeasurementAction, MeasurementOperation};
        if self.service.failed() || self.closing.request.is_some() || self.measurement_action.active.is_some()
            || self.measurement_pending.is_some() || self.measurement_value.is_some() { return Err("Personal prephase unavailable".into()); }
        if self.fixture_ticket.is_some() || self.storage.is_none() || self.measurement_fixture_hashes.is_none()
            || !self.pending.is_empty() || !self.creations.is_empty() || !self.initializations.is_empty() || !self.retiring_leases.is_empty() || !self.scripts.is_empty() || !self.flushes.is_empty() || !self.callback_views.is_empty() { return Ok(false); }
        if let Some(action) = self.measurement_prephase_navigation.clone() {
            if !self.measurement_poll_navigation(&action, cx)? { return Ok(false); }
            let destination = match action.operation { MeasurementOperation::PersonalChat => "bot", MeasurementOperation::PersonalCollections => "ideas", MeasurementOperation::PersonalMeta => "chat", _ => return Err("Personal prephase action invalid".into()) };
            self.measurement_prephase_navigation = None;
            self.measurement_last_navigation = None;
            self.measurement_navigation_settled = None;
            self.measurement_prephase_wait = Some(destination);
            return Ok(false);
        }
        if self.measurement_command.is_some() { return Err("Personal prephase command ownership changed".into()); }
        if let Some(waiting) = self.measurement_prephase_wait {
            if !self.measurement_prephase_document_present(waiting) { return Ok(false); }
            self.measurement_prephase_wait = None;
        }
        let Some(destination) = ["bot", "ideas", "chat"].into_iter().find(|destination| !self.measurement_prephase_document_present(destination)) else { return Ok(true); };
        let operation = match destination { "bot" => MeasurementOperation::PersonalChat, "ideas" => MeasurementOperation::PersonalCollections, "chat" => MeasurementOperation::PersonalMeta, _ => unreachable!() };
        let id = self.next.checked_add(1).ok_or("Personal prephase serial exhausted")?;
        let action = MeasurementAction { index: 0, id: format!("personal-prepare-nav-{id}"), cycle: 0, at_ms: 0, deadline_ms: 0, operation };
        if self.measurement_start_navigation(&action, destination)? { self.measurement_prephase_navigation = Some(action); }
        Ok(false)
    }
    pub(crate) fn measurement_prepare_source_step(&mut self) -> Result<bool, String> {
        #[cfg(test)]
        { self.measurement_preparation_calls = self.measurement_preparation_calls.saturating_add(1); }
        // Controlled test Documents still pass the shared readiness/source validator.
        #[cfg(test)]
        if self.measurement_test_documents.is_some() { return Ok(self.measurement_personal_ready()); }
        if self.service.failed()
            || self.closing.request.is_some()
            || self.measurement_preparation.failed
            || self.measurement_action.active.is_some()
            || self.measurement_command.is_some()
        {
            return Err("Personal preparation owner unavailable".into());
        }
        if !self.measurement_personal_prepared() {
            if self.measurement_preparation.pending.is_some()
                || self.measurement_pending.is_some()
                || self.measurement_value.is_some()
            {
                self.service.mark_unknown();
                return Err("Personal preparation owner changed".into());
            }
            return Ok(false);
        }
        if self.measurement_preparation.pending.is_none()
            && !self.measurement_preparation_quiescent()
        {
            return Ok(false);
        }
        let mut preparation = std::mem::take(&mut self.measurement_preparation);
        let result = preparation.poll(|step| match step {
            MeasurementPreparationStep::Select => {
                if self.measurement_pending.is_some() || self.measurement_value.is_some() {
                    return Err("Personal preparation callback already owned".into());
                }
                let (destination, binding) = {
                    let storage = self
                        .storage
                        .as_ref()
                        .ok_or("Personal storage unavailable")?;
                    let hashes = self
                        .measurement_fixture_hashes
                        .as_ref()
                        .ok_or("Personal hashes unavailable")?;
                    let documents: Vec<_> = self
                        .surfaces
                        .values()
                        .map(|surface| surface.document.borrow())
                        .collect();
                    let refs: Vec<&Document> =
                        documents.iter().map(|document| &**document).collect();
                    let Some(destination) = measurement_personal_next_source(
                        &refs,
                        &storage.partition,
                        (self.service.generation(), self.account.get()),
                        hashes,
                    )?
                    else {
                        return Ok(MeasurementPreparationOutcome::Complete);
                    };
                    let document = refs
                        .iter()
                        .copied()
                        .find(|document| {
                            document.measurement_identity(&destination, &storage.partition)
                        })
                        .ok_or("Personal source document unavailable")?;
                    (
                        destination,
                        document.binding(self.service.generation(), self.account.get()),
                    )
                };
                let serial = self
                    .measurement_preparation_serial
                    .checked_add(1)
                    .ok_or("Personal preparation serial exhausted")?;
                self.measurement_preparation_serial = serial;
                let action_id = format!("personal-prepare-{serial}");
                self.measurement_issue_source_probe(
                    binding,
                    &action_id,
                    serial,
                    "source-probe",
                    MeasurementPersonalProbePurpose::Preparation,
                    None,
                )?;
                let pending = self
                    .measurement_pending
                    .as_ref()
                    .ok_or("Personal callback not retained")?;
                Ok(MeasurementPreparationOutcome::Issued {
                    destination,
                    callback_id: pending.id.clone(),
                })
            }
            MeasurementPreparationStep::Await {
                destination,
                callback_id,
            } => {
                if let Some(pending) = &self.measurement_pending {
                    if pending.id != callback_id {
                        return Err("Personal preparation callback changed".into());
                    }
                    return Ok(MeasurementPreparationOutcome::Pending);
                }
                if !self.measurement_other_work_clear() {
                    return Ok(MeasurementPreparationOutcome::Pending);
                }
                let completion = self
                    .measurement_value
                    .as_ref()
                    .ok_or("Personal preparation callback lost")?;
                if completion.pending.id != callback_id {
                    return Err("Personal preparation completion changed".into());
                }
                let surface = self
                    .surfaces
                    .get(&completion.pending.binding.view_id)
                    .ok_or("Personal preparation view missing")?;
                let document = surface.document.borrow();
                if document.measurement_destination.as_deref() != Some(destination.as_str()) {
                    return Err("Personal preparation destination changed".into());
                }
                let hashes = self
                    .measurement_fixture_hashes
                    .as_ref()
                    .ok_or("Personal hashes unavailable")?;
                if !measurement_take_preparation(
                    &mut self.measurement_value,
                    &callback_id,
                    &document,
                    (self.service.generation(), self.account.get()),
                    hashes,
                )? {
                    return Err("Personal preparation completion absent".into());
                }
                Ok(MeasurementPreparationOutcome::Consumed)
            }
        });
        self.measurement_preparation = preparation;
        if result.is_err() {
            self.service.mark_unknown();
        }
        result
    }
    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        let visible = visible && self.closing.request.is_none();
        self.visible = visible;
        self.controls.borrow_mut().visible = visible;
        self.controls.borrow_mut().serial += 1;
        self.hide_now();
        cx.notify();
    }
    #[allow(
        dead_code,
        reason = "Retained native occlusion hook; complete platform occlusion event integration remains unaccepted"
    )]
    pub fn set_occluded(&mut self, value: bool, cx: &mut Context<Self>) {
        self.occluded = value;
        self.hide_now();
        if let Ok(id) = self.service.submit("occlusion", json!({"value":value})) {
            self.track(id);
        }
        cx.notify();
    }
    pub(crate) fn close(&mut self, action: SurfaceClose, cx: &mut Context<Self>) -> Option<OwnerReceipt> {
        personal_diagnostic("close-handler-enter");
        let begin_id = match &action {
            SurfaceClose::Begin { request_id } => Some(request_id.clone()),
            SurfaceClose::Poll { .. } => None,
        };
        let result = self.closing.begin(action);
        if begin_id
            .as_deref()
            .is_some_and(|id| self.closing.request.as_deref() == Some(id))
            && !self.service.failed()
            && self.measurement_pending.is_none()
        {
            // This completion has already settled; close discards it without admission.
            self.measurement_value.take();
        }
        self.controls.borrow_mut().queue.clear();
        self.set_visible(false, cx);
        result
    }
    fn hide_now(&mut self) {
        for surface in self.surfaces.values() {
            if !self.visible || self.occluded {
                if surface.view.set_visible(false).is_err() { self.service.mark_unknown(); }
                let mut document = surface.document.borrow_mut();
                document.visible = false;
                document.measurement_placement_confirmed = false;
            } else if surface.document.borrow().role == "account" {
                let shown = surface.view.set_visible(true).is_ok();
                if !shown { self.service.mark_unknown(); }
                surface.document.borrow_mut().visible = shown;
            }
        }
    }
    pub fn snapshot(&self) -> Value {
        json!({"status":self.status,"fixtureOnly":true,"liveViews":self.surfaces.iter().map(|(id,s)|{let d=s.document.borrow();json!({"viewId":id,"role":d.role,"navigationEpoch":d.epoch,"loading":d.loading,"visible":d.visible,"closed":d.closed})}).collect::<Vec<_>>(),"accountGeneration":self.account.get(),"closed":self.closed,"pendingScripts":self.scripts.len(),"pendingCallbacks":self.callback_views.len(),"closing":self.closing.request,"closeReceipt":self.closing.receipt,"events":self.events.borrow().clone()})
    }
    fn track(&mut self, id: String) {
        self.next += 1;
        self.pending.insert(id, self.next);
    }
    fn submit_command(&mut self, input: Value) -> bool {
        self.next += 1;
        let context = json!({"generation":self.service.generation(),"windowId":self.window_id,"actionId":format!("personal-action-{}",self.next)});
        match self
            .service
            .submit("command", json!({"context":context,"input":input}))
        {
            Ok(id) => {
                self.pending.insert(id, self.next);
                true
            }
            Err(e) => {
                self.status = format!("Personal {e}");
                false
            }
        }
    }
    fn retire_surface(&mut self, surface: Surface) -> bool {
        let lease = surface.lease.clone();
        drop(surface);
        if lease.cleanup_state() == CleanupState::Settled {
            true
        } else {
            self.retiring_leases.push(lease);
            false
        }
    }

    fn poll_initializations(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<_> = self.initializations.keys().cloned().collect();
        for id in ids {
            let Some(mut init) = self.initializations.remove(&id) else {
                continue;
            };
            if !init.finished {
                let Some((_, started)) = self.creations.get(&id) else {
                    init.task.cancel();
                    init.finished = true;
                    if init.lease.cleanup_state() == CleanupState::Settled {
                        if let Some(callback) = init.callback.take() {
                            callback.consume();
                        }
                    } else {
                        self.initializations.insert(id, init);
                    }
                    continue;
                };
                let started = *started;
                let parent = HasWindowHandle::window_handle(window)
                    .map(|handle| handle.as_raw())
                    .ok();
                let cancel = self.closing.request.is_some()
                    || init.cancelled
                    || self.service.failed()
                    || self.account.get() != init.account_generation
                    || parent != Some(init.parent);
                let outcome = init.task.poll(
                    || u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    cancel,
                );
                match outcome {
                    InitializationPoll::Pending => {}
                    InitializationPoll::Ready(prepared) => {
                        let state = init.lease.snapshot();
                        let opener_current = self.creations.get(&id).is_some_and(|(request, _)| {
                            match &request.operation {
                                ViewOperation::Create { opener, .. } => {
                                    opener.as_ref().is_none_or(|opener| {
                                        self.surfaces.get(&opener.view_id).is_some_and(|surface| {
                                            let document = surface.document.borrow();
                                            !document.closed
                                                && document.role == "personal"
                                                && document.epoch == opener.navigation_epoch
                                                && document
                                                    .binding(self.service.generation(), self.account.get())
                                                    .origin == opener.origin
                                                && document.visible
                                        })
                                    })
                                }
                                _ => false,
                            }
                        });
                        let current = !cancel
                            && self.closing.request.is_none()
                            && !self.service.failed()
                            && self.account.get() == init.account_generation
                            && HasWindowHandle::window_handle(window)
                                .map(|handle| handle.as_raw())
                                .ok() == Some(init.parent)
                            && self.storage.as_ref().is_some_and(|storage| Rc::ptr_eq(storage, &init.storage))
                            && self._profile.revalidate_owned_paths().is_ok()
                            && opener_current
                            && state.pending_callbacks == 0
                            && state.abandoned_callbacks == 0
                            && self.creations.contains_key(&id)
                            && !self.surfaces.contains_key(&id);
                        let accepted = if current {
                            self.finish_open(
                                id.clone(),
                                init.destination.clone(),
                                init.role.clone(),
                                init.url.clone(),
                                prepared,
                                init.lease.clone(),
                                started,
                                init.account_generation,
                                window,
                                cx,
                            )
                            .is_ok()
                        } else {
                            drop(prepared);
                            false
                        };
                        if accepted {
                            if let Some(callback) = init.callback.take() {
                                callback.consume();
                            }
                            continue;
                        }
                        init.task.reject_ready();
                        init.finished = true;
                    }
                    InitializationPoll::Failed(_)
                    | InitializationPoll::TimedOut
                    | InitializationPoll::Cancelled
                    | InitializationPoll::Finished => {
                        init.finished = true;
                    }
                }
                if init.finished {
                    if let Some((request, _)) = self.creations.remove(&id) {
                        if self.service.complete_view(request, Err("unknown")).is_err() {
                            self.service.mark_unknown();
                        }
                    }
                    self.service.mark_unknown();
                }
            }
            if init.finished && init.lease.cleanup_state() == CleanupState::Settled {
                if let Some(callback) = init.callback.take() {
                    callback.consume();
                }
            } else {
                self.initializations.insert(id, init);
            }
        }
        self.retiring_leases
            .retain(|lease| lease.cleanup_state() != CleanupState::Settled);
    }
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self._profile.revalidate_ordinary().is_err(){self.service.mark_unknown();}
        if self.storage.is_none() {
            if let Ok(result) = self.prepared.try_recv() {
                match result {
                    Ok(storage) => self.storage = Some(Rc::new(storage)),
                    Err(_) => {
                        self.status = "Personal profile unavailable".into();
                        self.service.mark_unknown();
                    }
                }
            }
        }
        if let Some(id) = self.fixture_ticket.clone() {
            if let Some(result) = self.service.poll(&id) {
                self.fixture_ticket = None;
                match result
                    .and_then(|v| {
                        self.measurement_fixture_hashes =
                            measurement_fixture_hashes(&v["sourceHashes"]);
                        serde_json::from_value(v["origins"].clone()).map_err(|_| "denied")
                    })
                    .and_then(FixtureOrigins::new)
                {
                    Ok(map) => {
                        self.origins = Some(map);
                        self.status = "Offline Personal fixture ready".into();
                        personal_diagnostic("fixture-origins-ready");
                    }
                    Err(_) => {
                        self.status = "Personal fixture unavailable".into();
                        self.service.mark_unknown();
                    }
                }
            }
        }
        let ready = self.storage.is_some() && self.origins.is_some();
        if !ready && self.service.failed() {
            while let Some(request) = self.service.try_view() {
                let _ = self.service.complete_view(request, Err("unknown"));
            }
        }
        if ready {
            for _ in 0..32 {
                let Some(request) = self.service.try_view() else {
                    break;
                };
                self.dispatch_view(request, window, cx);
            }
        }
        self.poll_initializations(window, cx);
        let opening: Vec<_> = self.creations.keys().cloned().collect();
        for id in opening {
            if self.initializations.contains_key(&id) {
                continue;
            }
            let finished = self.surfaces.get(&id).is_some_and(|s| {
                let d = s.document.borrow();
                !d.closed && d.epoch > 0 && !d.loading
            });
            let expired = self.creations[&id].1.elapsed() >= Duration::from_secs(15);
            if finished || expired {
                let (request, _) = self.creations.remove(&id).unwrap();
                if expired {
                    if let Some(surface) = self.surfaces.remove(&id) {
                        self.retire_surface(surface);
                    }
                    self.closed += 1;
                }
                if self
                    .service
                    .complete_view(
                        request,
                        if expired {
                            Err("unknown")
                        } else {
                            Ok(json!({"confirmed":true}))
                        },
                    )
                    .is_err()
                {
                    self.service.mark_unknown();
                }
            }
        }
        self.poll_scripts();
        // Close-only drain of the exact issued command. Its settled value is
        // discarded; it cannot become an action or source receipt.
        if self.closing.request.is_some() && !self.service.failed() {
            if let Some(command) = self.measurement_command.as_ref() {
                if let Some(result) = self.service.poll(&command.ticket) {
                    let settled = result.is_ok_and(|value| {
                        value["generation"] == self.service.generation()
                            && value["windowId"] == self.window_id
                            && value["accountGeneration"].as_u64()
                                == Some(command.account_generation)
                            && self.account.get() == command.account_generation
                            && value["destination"] == command.destination
                            && value["error"].is_null()
                    });
                    if settled {
                        self.measurement_command = None;
                    } else {
                        self.service.mark_unknown();
                    }
                }
            }
        }
        let flushes = std::mem::take(&mut self.flushes);
        for request in flushes {
            let ViewOperation::Flush { view_id } = &request.operation else {
                unreachable!()
            };
            if self
                .scripts
                .values()
                .any(|job| job.binding.view_id == *view_id)
                || self.creations.contains_key(view_id)
                || self.callback_views.values().any(|(id, _)| id == view_id)
            {
                self.flushes.push(request);
            } else if self
                .service
                .complete_view(request, Ok(json!({"persisted":true,"dirty":false})))
                .is_err()
            {
                self.service.mark_unknown();
            }
        }
        let ids: Vec<_> = self.pending.keys().cloned().collect();
        for id in ids {
            if let Some(result) = self.service.poll(&id) {
                let seq = self.pending.remove(&id).unwrap_or(0);
                match result {
                    Ok(value) if seq >= self.applied => {
                        if self.panel.update(cx, |panel, cx| {
                            let accepted = panel.apply_snapshot(value);
                            if accepted {
                                cx.notify()
                            }
                            accepted
                        }) {
                            self.applied = seq;
                        }
                    }
                    Err(e) => self.status = format!("Personal {e}; inspect before retry"),
                    _ => {}
                }
            }
        }
        if let Some(bounds) = self.controls.borrow().bounds.clone() {
            for surface in self.surfaces.values() {
                let mut d = surface.document.borrow_mut();
                if d.role == "account"
                    && !d.closed
                    && (d.bounds.x != bounds.x
                        || d.bounds.y != bounds.y
                        || d.bounds.width != bounds.width
                        || d.bounds.height != bounds.height)
                {
                    if surface
                        .view
                        .set_bounds(wry::Rect {
                            position: wry::dpi::LogicalPosition::new(bounds.x, bounds.y).into(),
                            size: wry::dpi::LogicalSize::new(bounds.width, bounds.height).into(),
                        })
                        .is_err()
                    {
                        self.service.mark_unknown();
                    }
                    d.bounds = bounds.clone();
                }
            }
        }
        if ready && self.closing.request.is_none() {
            // Keep initial measured bounds/visibility dirty until admission. A
            // delayed fixture/profile never needs a resize to become visible.
            let layout = {
                let c = self.controls.borrow();
                if c.serial > 0 {
                    c.bounds.as_ref().map(
                        |b| json!({"type":"layout","visible":c.visible&&!self.occluded,"bounds":b}),
                    )
                } else {
                    None
                }
            };
            if let Some(input) = layout {
                if self.submit_command(input) {
                    self.controls.borrow_mut().serial = 0;
                }
            }
            if self.initial_navigation
                && self.submit_command(json!({"type":"navigate","destination":"chat"}))
            {
                self.initial_navigation = false;
            }
            loop {
                let input = self.controls.borrow().queue.front().cloned();
                let Some(input) = input else {
                    break;
                };
                if !self.submit_command(input) {
                    break;
                }
                self.controls.borrow_mut().queue.pop_front();
            }
            if self.pending.is_empty()
                && self.measurement_command.is_none()
                && self.measurement_preparation.pending.is_none()
                && self.measurement_pending.is_none()
                && self.measurement_value.is_none()
                && self.last_poll.elapsed() > Duration::from_millis(300)
            {
                if let Ok(id) = self.service.submit("snapshot", json!({})) {
                    self.track(id)
                }
                self.last_poll = Instant::now();
            }
        }
        self.closing.poll(
            &self.service,
            self.pending.is_empty()
                && self.fixture_ticket.is_none()
                && self.storage.is_some()
                && self.scripts.is_empty()
                && self.creations.is_empty()
                && self.initializations.is_empty()
                && self.retiring_leases.is_empty()
                && self.flushes.is_empty()
                && self.measurement_pending.is_none()
                && self.measurement_command.is_none()
                && self.measurement_value.is_none()
                && self.callback_views.is_empty(),
        );
        if self.service.failed() {
            self.visible = false;
            self.hide_now();
            self.status = "Personal operation outcome unknown; retained owner fenced".into();
        }
        let retired: Vec<_> = self
            .surfaces
            .iter()
            .filter(|(_, s)| s.document.borrow().closed)
            .map(|(id, _)| id.clone())
            .collect();
        for id in retired {
            if let Some(surface) = self.surfaces.remove(&id) {
                let notify = surface.close_requested.get();
                let settled = self.retire_surface(surface);
                if notify && (!settled || self.service.event(&id, "closed", json!({})).is_err()) {
                    self.service.mark_unknown();
                }
            }
            self.closed += 1;
        }
    }
    fn dispatch_view(
        &mut self,
        request: PersonalViewRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self._profile.revalidate_ordinary().is_err(){
            self.service.mark_unknown();let _=self.service.complete_view(request,Err("unknown"));return;
        }
        let result = match request.operation.clone() {
            ViewOperation::Create {
                id,
                destination,
                partition,
                role,
                url,
                opener,
            } => {
                let valid_opener = opener.as_ref().is_none_or(|opener| {
                    self.surfaces.get(&opener.view_id).is_some_and(|surface| {
                        let d = surface.document.borrow();
                        !d.closed
                            && d.role == "personal"
                            && d.epoch == opener.navigation_epoch
                            && d.binding(self.service.generation(), self.account.get())
                                .origin
                                == opener.origin
                            && d.visible
                    })
                });
                if self.closing.request.is_some()
                    || self.surfaces.contains_key(&id)
                    || self.creations.contains_key(&id)
                    || self.surfaces.len() + self.initializations.len() >= 32
                {
                    Err("denied")
                } else if !valid_opener {
                    Err("stale")
                } else if partition != "musebench-personal-muse" {
                    Err("denied")
                } else {
                    // The original deadline starts before the first native call.
                    let started = Instant::now();
                    match self.begin_personal_initialization(
                        &request, destination, role, url, window,
                    ) {
                        Ok(initialization) => {
                            self.creations.insert(id.clone(), (request, started));
                            self.initializations.insert(id, initialization);
                            return;
                        }
                        Err(_) => Err("unavailable"),
                    }
                }
            }

            ViewOperation::AccountGeneration {
                account_generation, ..
            } => {
                if account_generation < self.account.get() {
                    Err("stale")
                } else {
                    self.account.set(account_generation);
                    for s in self.surfaces.values() {
                        let mut document = s.document.borrow_mut();
                        document.point = None;
                        document.measurement_placement_confirmed = false;
                    }
                    Ok(json!({"confirmed":true}))
                }
            }
            ViewOperation::Catalog {
                operation,
                args,
                binding,
            } => {
                self.start_script(request, operation, args, binding);
                return;
            }
            ViewOperation::ActivatePoint { point, binding } => self.activate_point(&binding, point),
            ViewOperation::Close { view_id } => {
                if let Some(initialization) = self.initializations.get_mut(&view_id) {
                    initialization.cancelled = true;
                    Err("unknown")
                } else if let Some(surface) = self.surfaces.remove(&view_id) {
                    surface.document.borrow_mut().closed = true;
                    let confirmed = self.retire_surface(surface);
                    self.closed += 1;
                    if confirmed {
                        Ok(json!({"confirmed":true}))
                    } else {
                        Err("unknown")
                    }
                } else if !self.retiring_leases.is_empty() {
                    Err("unknown")
                } else {
                    Ok(json!({"confirmed":true}))
                }
            }
            ViewOperation::Layout {
                view_id,
                visible,
                bounds,
            } => self
                .surfaces
                .get_mut(&view_id)
                .ok_or("stale")
                .and_then(|s| {
                    let mut d = s.document.borrow_mut();
                    if d.closed {
                        return Err("stale");
                    };
                    let prior_confirmed = d.measurement_placement_confirmed;
                    let has_bounds = bounds.is_some();
                    d.measurement_placement_confirmed = false;
                    if let Some(b) = bounds {
                        let size = window.viewport_size();
                        let x = b.x.max(0.).min(f32::from(size.width) as f64);
                        let y = b.y.max(0.).min(f32::from(size.height) as f64);
                        let width = b
                            .width
                            .max(0.)
                            .min((f32::from(size.width) as f64 - x).max(0.));
                        let height = b
                            .height
                            .max(0.)
                            .min((f32::from(size.height) as f64 - y).max(0.));
                        s.view
                            .set_bounds(wry::Rect {
                                position: wry::dpi::LogicalPosition::new(x, y).into(),
                                size: wry::dpi::LogicalSize::new(width, height).into(),
                            })
                            .map_err(|_| "unavailable")?;
                        d.bounds = PersonalBounds {
                            x,
                            y,
                            width,
                            height,
                        };
                    }
                    let was_visible = d.visible;
                    d.visible = visible
                        && self.visible
                        && !self.occluded
                        && d.bounds.width > 0.
                        && d.bounds.height > 0.;
                    s.view.set_visible(d.visible).map_err(|_| "unavailable")?;
                    if d.visible && !was_visible {
                        s.view.raw().focus().map_err(|_| "unavailable")?;
                    }
                    d.measurement_placement_confirmed =
                        d.visible && (has_bounds || prior_confirmed);
                    if d.measurement_placement_confirmed {
                        d.measurement_placed_at_paint =
                            self.controls.borrow().measurement_paint_serial;
                    }
                    Ok(json!({"confirmed":true}))
                }),
            ViewOperation::Focus { view_id } => {
                self.surfaces.get(&view_id).ok_or("stale").and_then(|s| {
                    if !s.document.borrow().visible {
                        return Err("denied");
                    }
                    s.view
                        .raw()
                        .focus()
                        .map(|_| json!({"confirmed":true}))
                        .map_err(|_| "unavailable")
                })
            }
            ViewOperation::History { view_id, action } => self
                .surfaces
                .get(&view_id)
                .ok_or("stale")
                .and_then(|s| unsafe {
                    let native = s.view.raw().webview();
                    let result = match action.as_str() {
                        "back" => native.GoBack(),
                        "forward" => native.GoForward(),
                        "reload" => native.Reload(),
                        _ => return Err("denied"),
                    };
                    result
                        .map(|_| json!({"confirmed":true}))
                        .map_err(|_| "unavailable")
                }),
            ViewOperation::Flush { view_id } => {
                if self.scripts.values().any(|j| j.binding.view_id == view_id)
                    || self.callback_views.values().any(|(id, _)| *id == view_id)
                {
                    self.flushes.push(request);
                    return;
                } else {
                    Ok(json!({"persisted":true,"dirty":false}))
                }
            }
            ViewOperation::Stop { view_id } => {
                self.surfaces
                    .get(&view_id)
                    .ok_or("stale")
                    .and_then(|s| unsafe {
                        s.view
                            .raw()
                            .webview()
                            .Stop()
                            .map(|_| json!({"confirmed":true}))
                            .map_err(|_| "unknown")
                    })
            }
        };
        if self.service.complete_view(request, result).is_err() {
            self.service.mark_unknown();
        }
    }
    fn begin_personal_initialization(
        &self,
        request: &PersonalViewRequest,
        destination: String,
        role: String,
        url: String,
        window: &Window,
    ) -> Result<PersonalInitialization, NativeError> {
        let origins = self.origins.as_ref().ok_or("fixture unavailable")?;
        if !(role == "account" && url == "about:blank") && origins.to_native(&url).is_none() {
            return Err("fixture URL denied".into());
        }
        let storage = self.storage.as_ref().ok_or("storage unavailable")?.clone();
        let runtime = personal_partition_path(&storage.partition)?;
        let parent = HasWindowHandle::window_handle(window)?.as_raw();
        if !matches!(parent, RawWindowHandle::Win32(_)) {
            return Err("Personal parent must be a Windows window".into());
        }
        self._profile.revalidate_owned_paths()?;
        let keepalive = Rc::new(PersonalInitKeepalive {
            _profile: self._profile.clone(),
            _storage: storage.clone(),
        });
        let lease = WebViewInitializationLease::new(keepalive);
        let native_lease = lease.clone();
        let handle = PersonalParentHandle { raw: parent };
        let future = async move {
            let mut context = wry::WebContext::new(Some(runtime));
            let builder = wry::WebViewBuilder::new_with_web_context(&mut context)
                .without_host_ipc()
                .with_initialization_lease(native_lease)
                .with_visible(false)
                .with_focused(false)
                .with_devtools(false)
                .with_clipboard(false);
            personal_diagnostic("webview-async-build-enter");
            let raw = builder.build_as_child_async(&handle).await?;
            personal_diagnostic("webview-async-build-returned");
            Ok(PreparedPersonalNative { raw, context })
        };
        Ok(PersonalInitialization {
            task: InitializationTask::new(future, lease.clone()),
            lease,
            callback: Some(request.callback_lease()),
            parent,
            account_generation: self.account.get(),
            storage,
            destination,
            role,
            url,
            finished: false,
            cancelled: false,
        })
    }

    fn finish_open(
        &mut self,
        id: String,
        destination: String,
        role: String,
        url: String,
        prepared: PreparedPersonalNative,
        lease: WebViewInitializationLease,
        started: Instant,
        account_generation: u64,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), NativeError> {
        let origins = self.origins.clone().ok_or("fixture unavailable")?;
        let actual = if role == "account" && url == "about:blank" {
            url.clone()
        } else {
            origins.to_native(&url).ok_or("fixture URL denied")?
        };
        let storage = self.storage.as_ref().ok_or("storage unavailable")?;
        personal_partition_path(&storage.partition)?;
        // WebView2 handlers run on the owning foreground STA and retain their
        // document and service via Rc clones. Surface owns the controller and
        // marks the document closed before its fields are released. Handlers
        // checking document state can reject late events using that flag.
        // Native controller cleanup is tracked
        // by the initialization lease. Callback teardown still needs a native
        // integration run to establish the ordering on supported WebView2.
        let document = Rc::new(RefCell::new(Document {
            id: id.clone(),
            role: role.clone(),
            measurement_destination: Some(destination),
            measurement_partition: Some(storage.partition.clone()),
            measurement_placement_confirmed: false,
            measurement_placed_at_paint: 0,
            measurement_source: None,
            url: url.clone(),
            epoch: 0,
            navigation_id: None,
            loading: false,
            load_ok: false,
            closed: false,
            visible: false,
            bounds: PersonalBounds {
                x: 0.,
                y: 0.,
                width: 800.,
                height: 500.,
            },
            point: None,
        }));
        let view = gpui_webview::WebView::new(prepared.raw, window, cx);
        let context = prepared.context;
        let close_requested = Rc::new(Cell::new(false));
        view.set_bounds(wry::Rect {
            position: wry::dpi::LogicalPosition::new(0., 0.).into(),
            size: wry::dpi::LogicalSize::new(800., 500.).into(),
        })?;
        personal_diagnostic("webview-bounds-returned");
        let native = view.raw().webview();
        unsafe {
            let d = document.clone();
            let map = origins.clone();
            let service = self.service.clone();
            native.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        args.SetHandled(true)?;
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        let url = take_pwstr(uri);
                        let d = d.borrow();
                        if !d.closed && d.role == "personal" && d.visible {
                            let source = if url == "about:blank" {
                                Some(url)
                            } else {
                                map.to_source(&url)
                            };
                            if let Some(url) = source {
                                if service
                                    .event(&d.id, "popup", json!({"url":url,"epoch":d.epoch}))
                                    .is_err()
                                {
                                    service.mark_unknown();
                                }
                            }
                        }
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            let d = document.clone();
            let service = self.service.clone();
            native.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                        args.SetHandled(true)?;
                        let d = d.borrow();
                        if service
                            .event(&d.id, "download", json!({"epoch":d.epoch}))
                            .is_err()
                        {
                            service.mark_unknown();
                        }
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            let mut browser_pid = 0;
            native.BrowserProcessId(&mut browser_pid)?;
            if self.events.borrow().len() < 128 {
                self.events.borrow_mut().push(json!({"viewId":id,"kind":"created","browserPid":browser_pid,"partition":"musebench-personal-muse","remoteIpc":false}));
            }
            let settings = native.Settings()?;
            settings.SetIsWebMessageEnabled(false)?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            settings.SetAreDefaultContextMenusEnabled(false)?;
            let mut messaging = BOOL::default();
            let mut objects = BOOL::default();
            settings.IsWebMessageEnabled(&mut messaging)?;
            settings.AreHostObjectsAllowed(&mut objects)?;
            if messaging.as_bool() || objects.as_bool() {
                return Err("remote capability disable failed".into());
            }
            let d = document.clone();
            let map = origins.clone();
            let service = self.service.clone();
            let events = self.events.clone();
            native.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        let actual = take_pwstr(uri);
                        let mut d = d.borrow_mut();
                        let source = if d.role == "account" && actual == "about:blank" { Some(actual) } else { map.to_source(&actual) };
                        let allowed = !d.closed && source.is_some();
                        personal_diagnostic(if allowed {"navigation-start-allowed"} else {"navigation-start-denied"});
                        args.SetCancel(!allowed)?;
                        if !allowed && service.event(&d.id,"navigationDenied",json!({"epoch":d.epoch})).is_err() { service.mark_unknown(); }
                        if allowed {
                            let mut navigation_id=0;
                            args.NavigationId(&mut navigation_id)?;
                            d.epoch+=1; d.navigation_id=Some(navigation_id);
                            d.measurement_placement_confirmed=false;
                            d.url=source.unwrap(); d.loading=true; d.load_ok=false; d.point=None;
                            if service.event(&d.id,"navigationStarting",json!({"navigationId":navigation_id,"url":d.url,"epoch":d.epoch})).is_err() {
                                d.closed=true;args.SetCancel(true)?;service.mark_unknown();
                            }
                        }
                        let mut e=events.borrow_mut();
                        if e.len()<128 { e.push(json!({"viewId":d.id,"kind":"navigation","allowed":allowed,"epoch":d.epoch})); }
                    }
                    Ok(())
                })), &mut 0,
            )?;
            let d = document.clone();
            let service = self.service.clone();
            native.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |sender,args| {
                    if let (Some(sender),Some(args))=(sender,args) {
                        let mut nav=0;args.NavigationId(&mut nav)?;
                        let mut d=d.borrow_mut();
                        if !d.closed && d.navigation_id==Some(nav) && d.loading {
                            let mut ok=BOOL::default();let mut back=BOOL::default();let mut forward=BOOL::default();
                            args.IsSuccess(&mut ok)?;sender.CanGoBack(&mut back)?;sender.CanGoForward(&mut forward)?;
                            d.loading=false;d.load_ok=ok.as_bool();
                            personal_diagnostic(if ok.as_bool(){"navigation-complete-success"}else{"navigation-complete-failed"});
                            if service.event(&d.id,"navigationCompleted",json!({"navigationId":nav,"epoch":d.epoch,"ok":ok.as_bool(),"back":back.as_bool(),"forward":forward.as_bool()})).is_err() { d.closed=true;service.mark_unknown(); }
                        }
                    }
                    Ok(())
                })), &mut 0,
            )?;
            let d = document.clone();
            let service = self.service.clone();
            let map = origins.clone();
            native.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |sender, args| {
                    if let (Some(sender),Some(args)) = (sender,args) {
                        let mut uri=PWSTR::null();sender.Source(&mut uri)?;
                        let mut new_document=BOOL::default();args.IsNewDocument(&mut new_document)?;
                        if let Some(url)=map.to_source(&take_pwstr(uri)) {
                            let mut d=d.borrow_mut();
                            if let Some((previous,epoch))=d.same_document(url,new_document.as_bool()) {
                                let mut back=BOOL::default();let mut forward=BOOL::default();
                                sender.CanGoBack(&mut back)?;sender.CanGoForward(&mut forward)?;
                                if service.event(&d.id,"sourceChanged",json!({"url":d.url,"previousEpoch":previous,"epoch":epoch,"back":back.as_bool(),"forward":forward.as_bool()})).is_err() {d.closed=true;service.mark_unknown();}
                            }
                        }
                    }
                    Ok(())
                })), &mut 0,
            )?;
            let d = document.clone();
            let service = self.service.clone();
            native.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                        args.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?
                            .SetSavesInProfile(false)?;
                        let d = d.borrow();
                        if service.event(&d.id, "permission", json!({"epoch":d.epoch})).is_err() { service.mark_unknown(); }
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            let map = origins.clone();
            native.add_FrameNavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        args.SetCancel(map.to_source(&take_pwstr(uri)).is_none())?;
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            native
                .cast::<ICoreWebView2_22>()?
                .AddWebResourceRequestedFilterWithRequestSourceKinds(
                    w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )?;
            let map = origins;
            let environment = view.raw().environment();
            native.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        args.Request()?.Uri(&mut uri)?;
                        let url = take_pwstr(uri);
                        if map.to_source(&url).is_none() && !url.starts_with("data:font/") {
                            let response = environment.CreateWebResourceResponse(
                                None::<&IStream>,
                                403,
                                w!("Offline Personal policy"),
                                w!("Content-Type: text/plain\r\n"),
                            )?;
                            args.SetResponse(&response)?;
                        }
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            let d = document.clone();
            let requested = close_requested.clone();
            native.add_WindowCloseRequested(
                &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                    d.borrow_mut().closed = true;
                    requested.set(true);
                    Ok(())
                })),
                &mut 0,
            )?;
        }
        let surface = Surface {
            view,
            lease,
            close_requested,
            _context: context,
            document,
        };
        if started.elapsed() >= Duration::from_secs(15)
            || self.closing.request.is_some()
            || self.service.failed()
            || self.account.get() != account_generation
        {
            return Err("Personal initialization expired or became stale".into());
        }
        personal_diagnostic("navigation-request-enter");
        match surface.view.raw().load_url(&actual) {
            Ok(()) => personal_diagnostic("navigation-request-returned"),
            Err(error) => {personal_diagnostic("navigation-request-error");return Err(error.into());},
        }
        if started.elapsed() >= Duration::from_secs(15)
            || self.closing.request.is_some()
            || self.service.failed()
            || self.account.get() != account_generation
        {
            return Err("Personal initialization expired or became stale".into());
        }
        if role == "account" && self.visible && !self.occluded {
            if let Some(bounds) = self.controls.borrow().bounds.clone() {
                surface.view.set_bounds(wry::Rect {
                    position: wry::dpi::LogicalPosition::new(bounds.x, bounds.y).into(),
                    size: wry::dpi::LogicalSize::new(bounds.width, bounds.height).into(),
                })?;
                surface.document.borrow_mut().bounds = bounds;
            }
            surface.view.set_visible(true)?;
            surface.view.raw().focus()?;
            surface.document.borrow_mut().visible = true;
        }
        if started.elapsed() >= Duration::from_secs(15)
            || self.closing.request.is_some()
            || self.service.failed()
            || self.account.get() != account_generation
        {
            return Err("Personal initialization expired or became stale".into());
        }
        self.surfaces.insert(id, surface);
        personal_diagnostic("surface-retained");
        Ok(())
    }
    fn current(&self, binding: &DocumentBinding) -> bool {
        self.surfaces.get(&binding.view_id).is_some_and(|s| {
            let d = s.document.borrow();
            !d.closed
                && !d.loading
                && d.load_ok
                && d.epoch > 0
                && d.binding(self.service.generation(), self.account.get()) == *binding
        })
    }
    fn start_script(
        &mut self,
        mut request: PersonalViewRequest,
        operation: String,
        args: Vec<Value>,
        binding: DocumentBinding,
    ) {
        if request.reserve_work_bytes(3 * 1024 * 1024).is_err() {
            if self.service.complete_view(request, Err("busy")).is_err() { self.service.mark_unknown(); }
            return;
        }
        let compiled = if !self.current(&binding) {
            Err("stale")
        } else {
            let current = PersonalDocumentBinding {
                generation: binding.generation.clone(),
                view_id: binding.view_id.clone(),
                navigation_epoch: binding.navigation_epoch,
                account_generation: binding.account_generation,
                origin: binding.origin.clone(),
            };
            compile_personal_script(
                &PersonalScriptRequest {
                    binding: current.clone(),
                    operation: operation.clone(),
                    args,
                },
                &current,
            )
        };
        let script = match compiled {
            Ok(s) => s,
            Err(_) => {
                if self.service.complete_view(request, Err("stale")).is_err() {
                    self.service.mark_unknown();
                }
                return;
            }
        };
        let mut nonce = [0u8; 16];
        if getrandom::fill(&mut nonce).is_err() {
            if self.service.complete_view(request, Err("unavailable")).is_err() {
                self.service.mark_unknown();
            }
            return;
        }
        let key = format!(
            "__personal_{}",
            nonce.iter().map(|b| format!("{b:02x}")).collect::<String>()
        );
        let quoted = serde_json::to_string(&key).unwrap();
        let origin = serde_json::to_string(&binding.origin).unwrap();
        // Fixture-only lexical alias, bound to native-observed current origin. The
        // catalog bytes remain sealed; live pathname/href track same-document routes.
        let wrapped = format!(
            "(()=>{{const key={quoted};const location=new Proxy({{}},{{get:(_,p)=>{{const u=new URL(window.location.href);if(p==='origin')return {origin};if(p==='href')return {origin}+u.pathname+u.search+u.hash;return u[p];}}}});globalThis[key]={{done:false}};Promise.resolve().then(()=>({script})).then(value=>{{const text=JSON.stringify(value??null);globalThis[key]=text.length<=262144?{{done:true,value:JSON.parse(text)}}:{{done:true,error:true}};}},()=>{{globalThis[key]={{done:true,error:true}};}});return true;}})()"
        );
        let surface = self.surfaces.get(&binding.view_id).unwrap();
        if self.events.borrow().len() < 128 {
            self.events.borrow_mut().push(json!({"viewId":binding.view_id,"kind":"catalog-start","operation":operation,"epoch":binding.navigation_epoch}));
        }
        if surface.view.raw().evaluate_script(&wrapped).is_err() {
            if self.service.complete_view(request, Err("unavailable")).is_err() {
                self.service.mark_unknown();
            }
            return;
        }
        self.scripts.insert(
            request.request_id.clone(),
            ScriptJob {
                request,
                binding,
                key,
                started: Instant::now(),
                polling: false,
            },
        );
    }
    // All receipt facts come from the completion routed through the retained owner.
    fn measurement_checked_completion(
        &self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        document: &Document,
        purpose: MeasurementPersonalProbePurpose,
        paint: u64,
    ) -> Result<bool, String> {
        let result = self
            .measurement_value
            .as_ref()
            .ok_or("Personal callback absent")?;
        let job = &result.pending;
        let current = document.binding(self.service.generation(), self.account.get());
        let destination = match &action.operation {
            crate::continuation_measurement_contract::MeasurementOperation::PersonalChat
            | crate::continuation_measurement_contract::MeasurementOperation::PersonalChatReturn
            | crate::continuation_measurement_contract::MeasurementOperation::PersonalType(_) => {
                "bot"
            }
            crate::continuation_measurement_contract::MeasurementOperation::PersonalCollections => {
                "ideas"
            }
            crate::continuation_measurement_contract::MeasurementOperation::PersonalMeta => "chat",
            _ => return Err("Personal operation invalid".into()),
        };
        let hash = self
            .measurement_fixture_hashes
            .as_ref()
            .and_then(|m| m.get(destination))
            .ok_or("Personal fixture absent")?;
        let value = &result.value;
        if self.service.failed()
            || self.closing.request.is_some()
            || job.purpose != purpose
            || job.action_id != action.id
            || job.input_serial == 0
            || job.binding != current
            || document.measurement_destination.as_deref() != Some(destination)
            || !document.measurement_source_ready(&current, hash)
            || !document.measurement_source.as_ref().is_some_and(|s| {
                s.action_id == job.action_id
                    && s.callback_serial == job.callback_serial
                    && s.binding == current
                    && s.hash == *hash
            })
            || value["actionId"] != action.id
            || value["viewId"] != current.view_id
            || value["epoch"] != current.navigation_epoch
            || value["accountGeneration"] != current.account_generation
            || value["inputSerial"] != job.input_serial
            || value["sourceHash"] != *hash
        {
            return Err("Personal callback binding stale or foreign".into());
        }
        if !self.pending.is_empty()
            || !self.creations.is_empty()
            || !self.initializations.is_empty()
            || !self.retiring_leases.is_empty()
            || !self.scripts.is_empty()
            || !self.flushes.is_empty()
            || !self.callback_views.is_empty()
        {
            return Ok(false);
        }
        let queried = job.paint_serial.ok_or("Personal paint absent")?;
        if queried > paint {
            return Err("Personal paint regressed".into());
        }
        Ok(queried == paint)
    }
    // Called only after the retained Personal owner validates its current callback and paint.
    fn personal_owner_fields(&self, action: &crate::continuation_measurement_contract::MeasurementAction, paint: u64, content: Option<&str>, input_lineage: Option<(String, u64)>) -> Result<crate::continuation_measurement_ledger::PersonalOwnerFacts, String> {
        let completion = self.measurement_value.as_ref().ok_or("Personal callback absent")?;
        let job = &completion.pending;
        let source = completion.value["sourceHash"].as_str().ok_or("Personal source hash absent")?;
        let strings = [action.id.as_str(), job.id.as_str(), job.binding.generation.as_str(), job.binding.origin.as_str(), source, job.binding.view_id.as_str(), content.unwrap_or(""), input_lineage.as_ref().map_or("", |v| v.0.as_str())];
        let size = strings.iter().try_fold(0usize, |n, text| n.checked_add(text.len())).ok_or("Personal evidence overflow")?;
        if size > 16 * 1024 { return Err("Personal evidence too large".into()); }
        Ok(crate::continuation_measurement_ledger::PersonalOwnerFacts {
            account_generation:job.binding.account_generation, action_id:action.id.clone(), callback_id:job.id.clone(), callback_serial:job.callback_serial,
            generation:job.binding.generation.clone(), input_serial:job.input_serial, navigation_epoch:job.binding.navigation_epoch,
            origin:job.binding.origin.clone(), paint_serial:paint, source_sha256:source.into(), view_id:job.binding.view_id.clone(),
            content_sha256:content.map(|text| crate::continuation_measurement_contract::digest(text.as_bytes())), input_lineage,
        })
    }
    fn measurement_complete_navigation_owned(&mut self, action: &crate::continuation_measurement_contract::MeasurementAction, document: &Document, ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger, now: u64, paint: u64) -> Result<bool, String> {
        if self.measurement_navigation_settled != Some(action.index) { return Err("Personal command not settled".into()); }
        if !self.measurement_checked_completion(action, document, MeasurementPersonalProbePurpose::ActionSource, paint)? { self.measurement_value.take(); return Ok(false); }
        let fields = self.personal_owner_fields(action, paint, None, None)?;
        let prepared = ledger.prepare_owner_record(crate::continuation_measurement_ledger::OwnerRecord::PersonalAction(&fields))?;
        let accepted = self.measurement_complete_navigation(action, document, ledger, now, prepared.observation(), paint)?;
        if accepted { ledger.commit_owner_record(prepared)?; }
        Ok(accepted)
    }
    fn measurement_complete_navigation(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        document: &Document,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        now: u64,
        observation: crate::continuation_measurement_ledger::Observation,
        current_paint: u64,
    ) -> Result<bool, String> {
        if self.measurement_navigation_settled != Some(action.index) {
            return Err("Personal command not settled".into());
        }
        if !self.measurement_checked_completion(
            action,
            document,
            MeasurementPersonalProbePurpose::ActionSource,
            current_paint,
        )? {
            self.measurement_value.take();
            return Ok(false);
        }
        let job = &self.measurement_value.as_ref().unwrap().pending;
        let hash = &self.measurement_fixture_hashes.as_ref().unwrap()
            [document.measurement_destination.as_ref().unwrap()];
        ledger
            .admit_action(
                now,
                crate::continuation_measurement_ledger::ActionReceipt {
                    observation,
                    action_id: action.id.clone(),
                    operation: action.operation.clone(),
                    owner: crate::continuation_measurement_contract::MeasurementOwner::Personal,
                    view: crate::continuation_measurement_ledger::ViewIdentity {
                        id: job.binding.view_id.clone(),
                        epoch: job.binding.navigation_epoch,
                    },
                    source_id: format!("personal-fixture:{hash}"),
                    baseline_revision: 0,
                    revision: 0,
                    layout_epoch: current_paint,
                },
            )
            .map_err(|e| e.to_string())?;
        self.measurement_value.take();
        self.measurement_navigation_settled = None;
        Ok(true)
    }
    fn measurement_start_type(
        &mut self,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        document: &Document,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        now: u64,
        l0: u64,
    ) -> Result<bool, String> {
        if self.measurement_input.is_some() {
            return Err("Personal input already armed".into());
        }
        if !self.measurement_checked_completion(
            action,
            document,
            MeasurementPersonalProbePurpose::ActionSource,
            l0,
        )? {
            self.measurement_value.take();
            return Ok(false);
        }
        let expected = action
            .operation
            .input_text()
            .ok_or("Personal input text absent")?
            .to_owned();
        let job = &self.measurement_value.as_ref().unwrap().pending;
        let hash = &self.measurement_fixture_hashes.as_ref().unwrap()
            [document.measurement_destination.as_ref().unwrap()];
        let request = crate::continuation_measurement_ledger::InputRequest {
            action_id: action.id.clone(),
            view: crate::continuation_measurement_ledger::ViewIdentity {
                id: job.binding.view_id.clone(),
                epoch: job.binding.navigation_epoch,
            },
            source_id: format!("personal-fixture:{hash}"),
            baseline_revision: 0,
            input_serial: job.input_serial,
            layout_epoch: l0,
        };
        ledger
            .arm_input(now, request.clone())
            .map_err(|e| e.to_string())?;
        self.measurement_input = Some(MeasurementPersonalInputState {
            action: action.clone(),
            binding: job.binding.clone(),
            request,
            expected,
            listener_ready: false,
            input_issued: false,
            l1: None,
        });
        self.measurement_value.take();
        Ok(true)
    }
    fn measurement_accept_type_listener(
        &mut self,
        document: &Document,
        current_paint: u64,
    ) -> Result<bool, String> {
        let input = self
            .measurement_input
            .as_ref()
            .ok_or("Personal input absent")?;
        let action = input.action.clone();
        let serial = input.request.input_serial;
        if current_paint != input.request.layout_epoch {
            return Err("Personal listener paint differs from armed L0".into());
        }
        if input.binding != document.binding(self.service.generation(), self.account.get()) {
            return Err("Personal input binding changed".into());
        }
        if !self.measurement_checked_completion(
            &action,
            document,
            MeasurementPersonalProbePurpose::Arm,
            current_paint,
        )? {
            self.measurement_value.take();
            return Ok(false);
        }
        let value = &self.measurement_value.as_ref().unwrap().value;
        if self
            .measurement_value
            .as_ref()
            .unwrap()
            .pending
            .input_serial
            != serial
        {
            return Err("Personal input serial changed".into());
        }
        let ready = [
            "listenerArmed",
            "currentElement",
            "focused",
            "visible",
            "editable",
        ]
        .iter()
        .all(|key| value[*key] == true);
        self.measurement_value.take();
        if ready {
            self.measurement_input.as_mut().unwrap().listener_ready = true;
        }
        Ok(ready)
    }
    // The only production caller resolves the paint from this retained owner.
    fn measurement_take_input_permit(
        &mut self,
        now: u64,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        paint: Option<u64>,
    ) -> Option<(crate::continuation_measurement_ledger::InputRequest, String)> {
        let due = match ledger.due_action(now) {
            Ok(action) => action,
            Err(_) => {
                self.measurement_action.failed = true;
                return None;
            }
        }?;
        let input = self.measurement_input.as_ref()?;
        if self.service.failed()
            || self.closing.request.is_some()
            || self.measurement_action.failed
            || !input.listener_ready
            || input.input_issued
            || input.l1.is_some()
            || self.measurement_action.active.as_ref() != Some(&input.action)
            || due != input.action
            || !self.pending.is_empty()
            || !self.creations.is_empty()
            || !self.initializations.is_empty()
            || !self.retiring_leases.is_empty()
            || !self.scripts.is_empty()
            || !self.flushes.is_empty()
            || !self.callback_views.is_empty()
            || self.fixture_ticket.is_some()
            || self.measurement_command.is_some()
            || self.measurement_pending.is_some()
            || self.measurement_value.is_some()
            || paint != Some(input.request.layout_epoch)
        {
            return None;
        }
        let result = (input.request.clone(), input.expected.clone());
        self.measurement_input.as_mut().unwrap().input_issued = true;
        Some(result)
    }
    #[cfg(test)]
    pub(crate) fn measurement_seed_operator_fixture(&mut self, action: &crate::continuation_measurement_contract::MeasurementAction, ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger) {
        let doc = tests::personal_measurement_document("bot-view", "bot");
        let request = fix1_tests::controlled_type_state(self, &doc, action, None);
        ledger.arm_input(12_002, request).unwrap();
        self.fixture_ticket = None;
        self.measurement_test_paint_override = Some(10);
    }
    // The async Arm witness is time-bound. Trusted input and fresh L1/L2
    // callbacks remain mandatory before any action receipt can be admitted.
    pub(crate) fn measurement_personal_input_request(
        &mut self,
        now: u64,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        window: &Window,
    ) -> Option<(crate::continuation_measurement_ledger::InputRequest, String)> {
        let binding = self.measurement_input.as_ref()?.binding.clone();
        #[cfg(test)]
        let paint = self.measurement_test_paint_override.or_else(|| self.measurement_current_paint(&binding, window));
        #[cfg(not(test))]
        let paint = self.measurement_current_paint(&binding, window);
        self.measurement_take_input_permit(now, ledger, paint)
    }
    fn measurement_type_callback(
        &mut self,
        document: &Document,
        purpose: MeasurementPersonalProbePurpose,
        paint: u64,
    ) -> Result<bool, String> {
        let input = self
            .measurement_input
            .as_ref()
            .ok_or("Personal input absent")?;
        let action = input.action.clone();
        let serial = input.request.input_serial;
        let expected = input.expected.clone();
        if input.binding != document.binding(self.service.generation(), self.account.get()) {
            return Err("Personal input binding changed".into());
        }
        if !input.listener_ready || !input.input_issued {
            return Err("Personal input permit absent".into());
        }
        if !self.measurement_checked_completion(&action, document, purpose, paint)? {
            self.measurement_value.take();
            return Ok(false);
        }
        let result = self.measurement_value.as_ref().unwrap();
        let value = &result.value;
        let update = &value["update"];
        if result.pending.input_serial != serial
            || [
                "listenerArmed",
                "currentElement",
                "focused",
                "visible",
                "editable",
            ]
            .iter()
            .any(|key| value[*key] != true)
        {
            return Err("Personal input owner changed".into());
        }
        if update.is_null() {
            self.measurement_value.take();
            return Ok(false);
        }
        if value["text"] != expected
            || update["text"] != expected
            || update["actionId"] != action.id
            || update["viewId"] != result.pending.binding.view_id
            || update["epoch"] != result.pending.binding.navigation_epoch
            || update["accountGeneration"] != result.pending.binding.account_generation
            || update["inputSerial"] != serial
            || update["trusted"] != true
            || update["committed"] != true
        {
            return Err("Personal input event mismatch".into());
        }
        Ok(true)
    }
    fn measurement_admit_type_l1_owned(&mut self, document: &Document, ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger, now: u64, paint: u64) -> Result<bool, String> {
        if !self.measurement_type_callback(document, MeasurementPersonalProbePurpose::InputL1, paint)? { return Ok(false); }
        let input = self.measurement_input.as_ref().ok_or("Personal input absent")?;
        if input.l1.is_some() || paint <= input.request.layout_epoch { return Err("Personal input paint not later".into()); }
        let fields = self.personal_owner_fields(&input.action, paint, Some(&input.expected), None)?;
        let prepared = ledger.prepare_owner_record(crate::continuation_measurement_ledger::OwnerRecord::PersonalInput(&fields))?;
        let accepted = self.measurement_admit_type_l1(document, ledger, now, prepared.observation(), paint)?;
        if accepted { ledger.commit_owner_record(prepared)?; }
        Ok(accepted)
    }
    fn measurement_admit_type_l2_owned(&mut self, document: &Document, ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger, now: u64, paint: u64) -> Result<bool, String> {
        if !self.measurement_type_callback(document, MeasurementPersonalProbePurpose::InputL2, paint)? { return Ok(false); }
        let input = self.measurement_input.as_ref().ok_or("Personal input absent")?;
        if input.l1.is_none_or(|l1| paint <= l1) { return Err("Personal final paint not later".into()); }
        let lineage = ledger.input_observation_lineage().ok_or("Personal accepted input absent")?;
        let fields = self.personal_owner_fields(&input.action, paint, Some(&input.expected), Some(lineage))?;
        let prepared = ledger.prepare_owner_record(crate::continuation_measurement_ledger::OwnerRecord::PersonalCompletion(&fields))?;
        let accepted = self.measurement_admit_type_l2(document, ledger, now, prepared.observation(), paint)?;
        if accepted { ledger.commit_owner_record(prepared)?; }
        Ok(accepted)
    }
    fn measurement_admit_type_l1(
        &mut self,
        document: &Document,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        now: u64,
        observation: crate::continuation_measurement_ledger::Observation,
        current_paint: u64,
    ) -> Result<bool, String> {
        if !self.measurement_type_callback(
            document,
            MeasurementPersonalProbePurpose::InputL1,
            current_paint,
        )? {
            return Ok(false);
        }
        let input = self.measurement_input.as_ref().unwrap();
        if input.l1.is_some() || current_paint <= input.request.layout_epoch {
            return Err("Personal input paint not later".into());
        }
        ledger
            .admit_input(
                now,
                crate::continuation_measurement_ledger::InputReceipt {
                    observation,
                    action_id: input.action.id.clone(),
                    view: input.request.view.clone(),
                    source_id: input.request.source_id.clone(),
                    revision: 0,
                    input_serial: input.request.input_serial,
                    content_sha256: crate::continuation_measurement_contract::digest(
                        input.expected.as_bytes(),
                    ),
                    layout_epoch: current_paint,
                    handler_observed: true,
                    visible: true,
                    focused: true,
                    editable: true,
                },
            )
            .map_err(|e| e.to_string())?;
        self.measurement_input.as_mut().unwrap().l1 = Some(current_paint);
        self.measurement_value.take();
        Ok(true)
    }
    fn measurement_admit_type_l2(
        &mut self,
        document: &Document,
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        now: u64,
        observation: crate::continuation_measurement_ledger::Observation,
        current_paint: u64,
    ) -> Result<bool, String> {
        if !self.measurement_type_callback(
            document,
            MeasurementPersonalProbePurpose::InputL2,
            current_paint,
        )? {
            return Ok(false);
        }
        let input = self.measurement_input.as_ref().unwrap();
        if input.l1.is_none_or(|l1| current_paint <= l1) {
            return Err("Personal final paint not later".into());
        }
        ledger
            .admit_action(
                now,
                crate::continuation_measurement_ledger::ActionReceipt {
                    observation,
                    action_id: input.action.id.clone(),
                    operation: input.action.operation.clone(),
                    owner: crate::continuation_measurement_contract::MeasurementOwner::Personal,
                    view: input.request.view.clone(),
                    source_id: input.request.source_id.clone(),
                    baseline_revision: 0,
                    revision: 0,
                    layout_epoch: current_paint,
                },
            )
            .map_err(|e| e.to_string())?;
        self.measurement_value.take();
        self.measurement_input.take();
        Ok(true)
    }
    // One routing body owns both the production surface resolver and the
    // controlled Document resolver used by the headless owner test.
    fn measurement_dispatch_source_callback(
        &mut self,
        id: &str,
        raw: &str,
        document: Option<&mut Document>,
    ) {
        if self.service.failed() || self.measurement_value.is_some() {
            self.service.mark_unknown();
            return;
        }
        if self.closing.request.is_some() {
            let generation = self.service.generation().to_owned();
            let account = self.account.get();
            let settled = measurement_route_source_callback(
                &mut self.measurement_pending,
                &mut self.callback_views,
                id,
                |job| {
                    if raw.len() > 16 * 1024
                        || job.binding.generation != generation
                        || job.binding.account_generation != account
                    {
                        return false;
                    }
                    let Ok(value) = serde_json::from_str::<Value>(raw) else {
                        return false;
                    };
                    value["actionId"] == job.action_id
                        && value["viewId"] == job.binding.view_id
                        && value["epoch"] == job.binding.navigation_epoch
                        && value["accountGeneration"] == job.binding.account_generation
                        && value["inputSerial"] == job.input_serial
                },
            );
            if !settled {
                self.service.mark_unknown();
            }
            return;
        }
        let generation = self.service.generation().to_owned();
        let account = self.account.get();
        let hashes = self.measurement_fixture_hashes.as_ref();
        let mut accepted = None;
        let admitted = measurement_route_source_callback(
            &mut self.measurement_pending,
            &mut self.callback_views,
            id,
            |job| {
                let Some(hashes) = hashes else {
                    return false;
                };
                let Some(document) = document else {
                    return false;
                };
                if !measurement_personal_source_callback(
                    job,
                    id,
                    document,
                    (&generation, account),
                    hashes,
                    job.callback_serial,
                    raw,
                ) {
                    return false;
                }
                let Ok(value) = serde_json::from_str::<Value>(raw) else {
                    return false;
                };
                accepted = Some(MeasurementPersonalCompletion {
                    pending: job.clone(),
                    value,
                });
                true
            },
        );
        if admitted {
            self.measurement_value = accepted;
        } else {
            self.service.mark_unknown();
        }
    }
    #[cfg(test)]
    fn measurement_poll_controlled_source(
        &mut self,
        document: &mut Document,
    ) -> Result<(), String> {
        let callback = self
            .script_rx
            .try_recv()
            .map_err(|_| "Personal callback absent")?;
        if !callback.id.starts_with("measurement-personal-") {
            self.service.mark_unknown();
            return Err("Personal callback foreign".into());
        }
        self.measurement_dispatch_source_callback(&callback.id, &callback.raw, Some(document));
        Ok(())
    }
    fn poll_scripts(&mut self) {
        if self
            .callback_views
            .values()
            .any(|(_, started)| started.elapsed() > Duration::from_secs(15))
        {
            // Deadline changes certainty, never ownership of an outstanding COM call.
            self.service.mark_unknown();
        }

        while let Ok(callback) = self.script_rx.try_recv() {
            let id = callback.id.clone();
            let raw = &callback.raw;
            if id.starts_with("measurement-personal-") {
                let document = self
                    .measurement_pending
                    .as_ref()
                    .filter(|job| job.id == id)
                    .and_then(|job| self.surfaces.get(&job.binding.view_id))
                    .map(|surface| surface.document.clone());
                if let Some(document) = document {
                    self.measurement_dispatch_source_callback(
                        &id,
                        raw,
                        Some(&mut document.borrow_mut()),
                    );
                } else {
                    self.measurement_dispatch_source_callback(&id, raw, None);
                }
                continue;
            }
            self.callback_views.remove(&id);
            if id.starts_with("continuation-personal-") {
                let pending = self.continuation.as_mut().and_then(|s| s.pending.take());
                if let Some((expected, binding)) = pending {
                    let current = expected == id && self.current(&binding);
                    let state = self.continuation.as_mut().unwrap();
                    if current && raw.len() <= 16384 {
                        match serde_json::from_str::<Value>(raw) {
                            Ok(value) => state.value = Some(value),
                            Err(_) => {
                                state.error = Some("Personal fixed callback malformed".into())
                            }
                        }
                    } else {
                        state.error = Some("Personal fixed callback stale or oversized".into());
                    }
                } else {
                    self.service.mark_unknown();
                }
                continue;
            }
            // The callback's Drop retains its permit through parsing/discard,
            // even when its semantic job has already been revoked.
            let Some(mut job) = self.scripts.remove(&id) else {
                continue;
            };
            job.polling = false;
            if !self.current(&job.binding) {
                if self.service.complete_view(job.request, Err("stale")).is_err() { self.service.mark_unknown(); }
                continue;
            }
            let parsed = if raw.len() <= 256 * 1024 {
                serde_json::from_str::<Value>(raw).ok()
            } else {
                None
            };
            if let Some(value) = parsed {
                if value["done"] == true {
                    let result = if value["error"] == true {
                        Err("unavailable")
                    } else {
                        Ok(value.get("value").cloned().unwrap_or(Value::Null))
                    };
                    if self.events.borrow().len() < 128 {
                        self.events.borrow_mut().push(json!({"viewId":job.binding.view_id,"kind":"catalog-complete","operation":match &job.request.operation {ViewOperation::Catalog{operation,..}=>operation.as_str(),_=>"denied"},"epoch":job.binding.navigation_epoch,"ok":result.is_ok()}));
                    }
                    if let Ok(ref result) = result {
                        if matches!(&job.request.operation,ViewOperation::Catalog{operation,..}if operation=="meta.schedules.activate")
                            && result.is_object()
                        {
                            if let Some(s) = self.surfaces.get(&job.binding.view_id) {
                                s.document.borrow_mut().point =
                                    Some((job.binding.clone(), result.clone()));
                            }
                        }
                    }
                    let _ = self.service.complete_view(job.request, result);
                    continue;
                }
            }
            self.scripts.insert(id, job);
        }
        let ids: Vec<_> = self.scripts.keys().cloned().collect();
        for id in ids {
            let stale = self
                .scripts
                .get(&id)
                .is_some_and(|j| !self.current(&j.binding));
            let expired = self.scripts[&id].started.elapsed() > Duration::from_secs(15);
            if stale || expired {
                let job = self.scripts.remove(&id).unwrap();
                if expired {
                    if let Some(s) = self.surfaces.remove(&job.binding.view_id) {
                        self.retire_surface(s);
                        self.closed += 1;
                    }
                    self.service.mark_unknown();
                }
                let _ = self
                    .service
                    .complete_view(job.request, Err(if expired { "unknown" } else { "stale" }));
                continue;
            }
            let job = self.scripts.get_mut(&id).unwrap();
            if job.polling {
                continue;
            }
            let Some(surface) = self.surfaces.get(&job.binding.view_id) else {
                continue;
            };
            let key = serde_json::to_string(&job.key).unwrap();
            let script = format!(
                "(()=>{{const value=globalThis[{key}];if(value?.done)delete globalThis[{key}];return value||{{done:false}};}})()"
            );
            let tx = self.script_tx.clone();
            let callback_id = id.clone();
            let lease = RefCell::new(Some(job.request.callback_lease()));
            let service = self.service.clone();
            self.callback_views
                .insert(id.clone(), (job.binding.view_id.clone(), Instant::now()));
            job.polling = true;
            if surface
                .view
                .raw()
                .evaluate_script_with_callback(&script, move |raw| {
                    let Some(lease) = lease.borrow_mut().take() else {
                        return;
                    };
                    if let Err(error) = tx.try_send(ScriptCallback {
                        id: callback_id.clone(),
                        raw,
                        lease: Some(lease),
                    }) {
                        // The callback has terminated. Failed delivery is still unknown,
                        // but discard its actual payload before consuming the permit.
                        service.mark_unknown();
                        drop(error);
                    }
                })
                .is_err()
            {
                // No retry or optimistic cancellation when the callback owner was
                // dropped without a terminal result. Its Drop preserves capacity.
                self.service.mark_unknown();
            }
        }
    }
    fn activate_point(&mut self, binding: &DocumentBinding, point: Value) -> PersonalResult {
        if !self.current(binding) {
            return Err("stale");
        }
        let surface = self.surfaces.get(&binding.view_id).ok_or("stale")?;
        let mut d = surface.document.borrow_mut();
        let receipt = d.point.take().ok_or("denied")?;
        if receipt.0 != *binding || receipt.1 != point || !d.visible {
            return Err("denied");
        };
        let x = point["x"].as_f64().ok_or("denied")?;
        let y = point["y"].as_f64().ok_or("denied")?;
        if !x.is_finite()
            || !y.is_finite()
            || x < 0.
            || y < 0.
            || x >= d.bounds.width
            || y >= d.bounds.height
        {
            return Err("denied");
        }
        // Target only this controller's own Wry child HWND. No global cursor move or
        // arbitrary native coordinates are accepted. Receipt is already consumed.
        use windows::Win32::Graphics::Gdi::MapWindowPoints;
        use windows::Win32::{
            Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
            UI::WindowsAndMessaging::{
                ChildWindowFromPointEx, GetClassNameW, IsChild, IsWindowVisible, PostMessageW,
                CWP_SKIPDISABLED, CWP_SKIPINVISIBLE, CWP_SKIPTRANSPARENT, WM_LBUTTONDOWN,
                WM_LBUTTONUP, WM_MOUSEMOVE,
            },
        };
        unsafe {
            let controller = surface.view.raw().controller();
            let mut parent = HWND::default();
            controller
                .ParentWindow(&mut parent)
                .map_err(|_| "unavailable")?;
            if !IsWindowVisible(parent).as_bool() {
                return Err("denied");
            }
            let mut rect = RECT::default();
            controller.Bounds(&mut rect).map_err(|_| "unavailable")?;
            let scale = (i64::from(rect.right) - i64::from(rect.left)) as f64 / d.bounds.width;
            if !scale.is_finite() || scale <= 0. {
                return Err("denied");
            }
            let mut at = POINT {
                x: personal_physical_coordinate(x, scale).ok_or("denied")?,
                y: personal_physical_coordinate(y, scale).ok_or("denied")?,
            };
            let mut target = parent;
            for _ in 0..8 {
                let child = ChildWindowFromPointEx(
                    target,
                    at,
                    CWP_SKIPDISABLED | CWP_SKIPINVISIBLE | CWP_SKIPTRANSPARENT,
                );
                if child.0.is_null() || child == target {
                    break;
                }
                if !IsChild(parent, child).as_bool() {
                    return Err("denied");
                }
                let mut points = [at];
                MapWindowPoints(Some(target), Some(child), &mut points);
                at = points[0];
                target = child;
            }
            let mut name = [0u16; 128];
            let len = GetClassNameW(target, &mut name);
            if len <= 0 || !String::from_utf16_lossy(&name[..len as usize]).starts_with("Chrome_") {
                return Err("unavailable");
            }
            surface.view.raw().focus().map_err(|_| "unavailable")?;
            if at.x < 0 || at.y < 0 || at.x > 32767 || at.y > 32767 {
                return Err("denied");
            };
            let position = LPARAM(((at.y as u32) << 16 | at.x as u32) as isize);
            PostMessageW(Some(target), WM_MOUSEMOVE, WPARAM(0), position)
                .map_err(|_| "unavailable")?;
            PostMessageW(Some(target), WM_LBUTTONDOWN, WPARAM(1), position)
                .map_err(|_| "unknown")?;
            PostMessageW(Some(target), WM_LBUTTONUP, WPARAM(0), position).map_err(|_| "unknown")?;
        }
        Ok(json!(true))
    }
}
/// Only the explicit offline Personal flag may install this native route.
pub fn native_constructor(
    profile: Arc<PilotProfile>,
    generation: String,
    lifecycle: LifecycleBindings,
    fixture_enabled: bool,
) -> NativeConstructor {
    Rc::new(move |host, window, cx| {
        if !fixture_enabled {
            return Err("personal-fixture-disabled");
        }
        if lifecycle
            .try_borrow()
            .map_err(|_| "personal-lifecycle-busy")?
            .contains_key("personal-library")
        {
            return Err("personal-already-owned");
        }
        let service = host
            .new_personal_channel()
            .map_err(|_| "personal-host-unavailable")?;
        if service.generation() != generation {
            return Err("personal-generation-mismatch");
        }
        let runtime = cx.new(|cx| {
            PersonalRuntime::new(
                profile.clone(),
                service,
                "continuation-fixture".into(),
                window,
                cx,
            )
        });
        let fixture = runtime.downgrade();
        crate::continuation_workloads::surfaces::register(
            "personal",
            Rc::new(move |action, window, cx| {
                fixture
                    .update(cx, |this, _| this.continuation_action(action, window))
                    .map_err(|_| "Personal fixture owner closed".to_owned())?
            }),
        );
        let visibility = runtime.downgrade();
        let snapshot = runtime.downgrade();
        lifecycle
            .try_borrow_mut()
            .map_err(|_| "personal-lifecycle-busy")?
            .insert(
                "personal-library".into(),
                SurfaceHooks {
                    visibility: Some(Rc::new(move |visible, _, cx| {
                        visibility
                            .update(cx, |this, cx| this.set_visible(visible, cx))
                            .map_err(|_| "personal-owner-unavailable")
                    })),
                    resume_close: Some(Rc::new(move |_, _, _| false)),
                    snapshot: Some(Rc::new(move |cx| {
                        snapshot
                            .read_with(cx, |this, _| this.snapshot())
                            .unwrap_or_else(|_| json!({"unknown":true}))
                    })),
                },
            );
        let close = runtime.downgrade();
        Ok(NativeSurface {
            view: runtime.into(),
            owner_id: "personal-library".into(),
            close: Rc::new(move |action, _, cx| {
                close
                    .update(cx, |this, cx| this.close(action, cx))
                    .ok()
                    .flatten()
            }),
        })
    })
}
impl Render for PersonalRuntime {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let account_open = self
            .surfaces
            .values()
            .any(|s| s.document.borrow().role == "account");
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().text_size(px(11.)).child(self.status.clone()))
            .when(account_open, |view| {
                view.child(
                    Button::new("personal.runtime.close-account")
                        .label("Close account window")
                        .accessibility_id("personal.runtime.close-account")
                        .on_click(cx.listener(|this, _, _, cx| {
                            let ids: Vec<_> = this
                                .surfaces
                                .iter()
                                .filter(|(_, s)| s.document.borrow().role == "account")
                                .map(|(id, _)| id.clone())
                                .collect();
                            for id in ids {
                                if let Some(surface) = this.surfaces.remove(&id) {
                                    let settled = this.retire_surface(surface);
                                    this.closed += 1;
                                    if !settled || this.service.event(&id, "closed", json!({})).is_err() {
                                        this.service.mark_unknown();
                                    }
                                }
                            }
                            cx.notify();
                        })),
                )
            })
            .child(self.panel.clone())
    }
}
impl Drop for PersonalRuntime {
    fn drop(&mut self) {
        // Close native children before the profile/storage lease fields drop.
        // An abandoned pending operation never becomes a confirmed receipt.
        if !self.scripts.is_empty()
            || !self.creations.is_empty()
            || !self.initializations.is_empty()
            || !self.retiring_leases.is_empty()
            || !self.callback_views.is_empty()
        {
            self.service.mark_unknown();
        }
        for (_, surface) in std::mem::take(&mut self.surfaces) {
            self.retire_surface(surface);
        }
        for (_, mut init) in std::mem::take(&mut self.initializations) {
            init.task.cancel();
            if init.lease.cleanup_state() == CleanupState::Settled {
                if let Some(callback) = init.callback.take() {
                    callback.consume();
                }
            } else {
                // Unexpected entity loss cannot claim callback or parent cleanup.
                std::mem::forget(init);
            }
        }
        for lease in std::mem::take(&mut self.retiring_leases) {
            if lease.cleanup_state() != CleanupState::Settled {
                std::mem::forget(lease);
            }
        }
        self.scripts.clear();
        self.creations.clear();
        while let Ok(callback) = self.script_rx.try_recv() {
            drop(callback);
        }
    }
}

// Test-only controlled source progression, not a runtime readiness producer.
#[cfg(test)]
pub(crate) fn measurement_operator_ledger_fixture() -> (crate::continuation_measurement_ledger::MeasurementLedger, crate::continuation_measurement_contract::MeasurementAction) { tests::personal_type_fixture() }

#[cfg(test)]
mod tests {
    #[test]
    fn personal_physical_coordinates_reject_saturation() {
        assert_eq!(super::personal_physical_coordinate(10.4, 1.0), Some(10));
        assert_eq!(super::personal_physical_coordinate(10.6, 1.0), Some(11));
        assert_eq!(super::personal_physical_coordinate(f64::MAX, 2.0), None);
        assert_eq!(super::personal_physical_coordinate(f64::NAN, 1.0), None);
        assert_eq!(super::personal_physical_coordinate(2147483648.0, 1.0), None);
    }
    #[test]
    fn personal_partition_preserves_canonical_extended_path() {
        let root = std::env::temp_dir().join(format!("musebench-personal-path-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();
        let canonical = std::fs::canonicalize(&root).unwrap();
        assert_eq!(super::personal_partition_path(&canonical).unwrap(), canonical);
        assert!(super::personal_partition_path(&root.join(".")).is_err());
        std::fs::remove_dir(root).unwrap();
    }

    use super::*;
    use crate::{personal_service, shared_budget::SharedBudget};
    use ::core::prelude::v1::test;
    pub(super) fn personal_canonical_fixture(
    ) -> crate::continuation_measurement_ledger::MeasurementLedger {
        use crate::continuation_measurement_editor_proof::EditorOpenProof;
        let (mut ledger, receipt, proof) = crate::work_destination::receipt_tests::fixture();
        ledger
            .admit_editor_open(2, receipt, EditorOpenProof::mint(proof))
            .unwrap();
        // Controlled setup of prior editor actions only; not editor runtime proof.
        ledger.test_seed_prior_editor_actions(5, 4, 1);
        personal_activity(&mut ledger, 3, 0, 4);
        ledger
    }
    fn personal_activity(
        ledger: &mut crate::continuation_measurement_ledger::MeasurementLedger,
        now: u64,
        bucket: usize,
        sequence: u64,
    ) {
        use crate::continuation_measurement_contract::MeasurementOwner;
        use crate::continuation_measurement_ledger::{ActivityReceipt, Observation, ViewIdentity};
        let observation = Observation {
            binding: ledger.binding(),
            observation_id: format!("personal-activity-{sequence}"),
            sequence,
            unknown: false,
            receipt_sha256: "e".repeat(64),
        };
        ledger
            .admit_activity(
                now,
                ActivityReceipt {
                    observation,
                    bucket_index: bucket,
                    progress: sequence,
                    owner: if bucket == 0 {
                        MeasurementOwner::Editor
                    } else {
                        MeasurementOwner::Personal
                    },
                    view: ViewIdentity {
                        id: format!("personal-activity-view-{bucket}"),
                        epoch: 1,
                    },
                    layout_epoch: sequence,
                },
            )
            .unwrap();
    }
    fn controlled_preparation_completion() -> (
        Document,
        MeasurementPersonalPending,
        BTreeMap<String, String>,
        Option<MeasurementPersonalCompletion>,
    ) {
        let mut doc = personal_measurement_document("bot-view", "bot");
        let pending = owner_pending(&doc);
        let hashes = owner_hashes();
        let raw = owner_source_raw(&pending, &hashes["bot"]);
        assert!(measurement_personal_source_callback(
            &pending,
            &pending.id,
            &mut doc,
            ("generation", 1),
            &hashes,
            pending.callback_serial,
            &raw
        ));
        let value = serde_json::from_str(&raw).unwrap();
        let completion = Some(MeasurementPersonalCompletion {
            pending: pending.clone(),
            value,
        });
        (doc, pending, hashes, completion)
    }
    #[test]
    fn mixed_personal_preparation_dispatch_retains_original_issued_id_until_consumed() {
        let mut state = MeasurementPreparationState::default();
        assert!(!state
            .poll(|step| {
                assert_eq!(step, MeasurementPreparationStep::Select);
                Ok(MeasurementPreparationOutcome::Issued {
                    destination: "bot".into(),
                    callback_id: "measurement-personal-17".into(),
                })
            })
            .unwrap());
        for outcome in [
            MeasurementPreparationOutcome::Pending,
            MeasurementPreparationOutcome::Consumed,
        ] {
            assert!(!state
                .poll(|step| {
                    assert_eq!(
                        step,
                        MeasurementPreparationStep::Await {
                            destination: "bot".into(),
                            callback_id: "measurement-personal-17".into()
                        }
                    );
                    Ok(outcome.clone())
                })
                .unwrap());
        }
        assert!(state
            .poll(|step| {
                assert_eq!(step, MeasurementPreparationStep::Select);
                Ok(MeasurementPreparationOutcome::Complete)
            })
            .unwrap());
        assert!(state.pending.is_none());
    }
    #[test]
    fn mixed_personal_preparation_dispatch_fences_error_without_losing_issued_id() {
        let mut state = MeasurementPreparationState::default();
        state
            .poll(|_| {
                Ok(MeasurementPreparationOutcome::Issued {
                    destination: "ideas".into(),
                    callback_id: "measurement-personal-18".into(),
                })
            })
            .unwrap();
        assert!(state.poll(|_| Err("callback unknown".into())).is_err());
        assert!(state.failed);
        assert_eq!(
            state
                .pending
                .as_ref()
                .map(|(d, id)| (d.as_str(), id.as_str())),
            Some(("ideas", "measurement-personal-18"))
        );
        assert!(state
            .poll(|_| panic!("failed preparation cannot resume"))
            .is_err());
    }
    #[test]
    fn mixed_personal_preparation_schedules_each_actual_current_document_once() {
        let mut bot = personal_measurement_document("view-bot", "bot");
        let mut ideas = personal_measurement_document("view-ideas", "ideas");
        let mut chat = personal_measurement_document("view-chat", "chat");
        chat.url = "https://www.meta.ai/".into();
        let hashes = owner_hashes();
        let partition = std::path::Path::new("prepared-partition");
        for destination in ["bot", "ideas", "chat"] {
            assert_eq!(
                measurement_personal_next_source(
                    &[&bot, &ideas, &chat],
                    partition,
                    ("generation", 1),
                    &hashes
                )
                .unwrap()
                .as_deref(),
                Some(destination)
            );
            let doc = match destination {
                "bot" => &mut bot,
                "ideas" => &mut ideas,
                _ => &mut chat,
            };
            let pending = owner_pending(doc);
            let raw = owner_source_raw(&pending, &hashes[destination]);
            assert!(measurement_personal_source_callback(
                &pending,
                &pending.id,
                doc,
                ("generation", 1),
                &hashes,
                pending.callback_serial,
                &raw
            ));
        }
        assert!(measurement_personal_next_source(
            &[&bot, &ideas, &chat],
            partition,
            ("generation", 1),
            &hashes
        )
        .unwrap()
        .is_none());
        assert_eq!(
            measurement_personal_next_source(
                &[&bot, &ideas, &chat],
                partition,
                ("generation", 2),
                &hashes
            )
            .unwrap()
            .as_deref(),
            Some("bot"),
            "account change requires new observations"
        );
    }
    #[test]
    fn mixed_personal_preparation_rejects_missing_duplicate_or_wrong_partition() {
        let bot = personal_measurement_document("view-bot", "bot");
        let ideas = personal_measurement_document("view-ideas", "ideas");
        let chat = personal_measurement_document("view-chat", "chat");
        let hashes = owner_hashes();
        let partition = std::path::Path::new("prepared-partition");
        assert!(measurement_personal_next_source(
            &[&bot, &ideas],
            partition,
            ("generation", 1),
            &hashes
        )
        .is_err());
        assert!(measurement_personal_next_source(
            &[&bot, &ideas, &ideas],
            partition,
            ("generation", 1),
            &hashes
        )
        .is_err());
        assert!(measurement_personal_next_source(
            &[&bot, &ideas, &chat],
            std::path::Path::new("foreign"),
            ("generation", 1),
            &hashes
        )
        .is_err());
    }
    #[test]
    fn mixed_personal_preparation_consumes_exact_current_source_once() {
        let (doc, pending, hashes, mut completion) = controlled_preparation_completion();
        assert!(measurement_take_preparation(
            &mut completion,
            &pending.id,
            &doc,
            ("generation", 1),
            &hashes
        )
        .unwrap());
        assert!(completion.is_none());
        assert!(!measurement_take_preparation(
            &mut completion,
            &pending.id,
            &doc,
            ("generation", 1),
            &hashes
        )
        .unwrap());
    }
    #[test]
    fn mixed_personal_preparation_rejects_foreign_or_stale_without_losing_completion() {
        let (mut doc, pending, hashes, mut completion) = controlled_preparation_completion();
        assert!(measurement_take_preparation(
            &mut completion,
            "foreign",
            &doc,
            ("generation", 1),
            &hashes
        )
        .is_err());
        assert!(measurement_take_preparation(
            &mut completion,
            &pending.id,
            &doc,
            ("generation", 2),
            &hashes
        )
        .is_err());
        doc.epoch += 1;
        assert!(measurement_take_preparation(
            &mut completion,
            &pending.id,
            &doc,
            ("generation", 1),
            &hashes
        )
        .is_err());
        assert!(completion.is_some());
    }
    #[test]
    fn mixed_personal_navigation_requires_three_source_readiness_before_submission() {
        use crate::continuation_measurement_contract::MeasurementOperation as Op;
        for op in [
            Op::PersonalChat,
            Op::PersonalCollections,
            Op::PersonalMeta,
            Op::PersonalChatReturn,
            Op::PersonalType("expected".into()),
        ] {
            assert_eq!(
                measurement_personal_navigation(&op, true, false),
                MeasurementPersonalNavigation::Wait
            );
        }
        assert_eq!(
            measurement_personal_navigation(&Op::PersonalChat, true, true),
            MeasurementPersonalNavigation::Select("bot")
        );
        assert_eq!(
            measurement_personal_navigation(&Op::PersonalCollections, true, true),
            MeasurementPersonalNavigation::Select("ideas")
        );
        assert_eq!(
            measurement_personal_navigation(&Op::PersonalMeta, true, true),
            MeasurementPersonalNavigation::Select("chat")
        );
        assert_eq!(
            measurement_personal_navigation(&Op::PersonalChatReturn, true, true),
            MeasurementPersonalNavigation::Select("bot")
        );
    }
    #[test]
    fn mixed_personal_type_uses_current_bot_without_a_navigation_command() {
        use crate::continuation_measurement_contract::MeasurementOperation as Op;
        assert_eq!(
            measurement_personal_navigation(&Op::PersonalType("expected".into()), true, true),
            MeasurementPersonalNavigation::UseCurrentBot
        );
    }
    #[test]
    fn mixed_personal_canonical_route_waits_for_due_and_uses_original_action_once() {
        use crate::continuation_measurement_contract::MeasurementOperation;
        let mut ledger = personal_canonical_fixture();
        let mut state = MeasurementPersonalActionState::default();
        let mut calls = Vec::new();
        assert!(!state
            .poll(9_999, &mut ledger, |_, _, _| panic!("not due"))
            .unwrap());
        assert!(!state
            .poll(10_002, &mut ledger, |step, action, _| {
                calls.push((step, action.clone()));
                Ok(true)
            })
            .unwrap());
        assert!(!state
            .poll(10_003, &mut ledger, |step, action, _| {
                calls.push((step, action.clone()));
                Ok(false)
            })
            .unwrap());
        assert_eq!(calls[0].0, MeasurementPersonalStep::StartNavigation);
        assert_eq!(calls[1].0, MeasurementPersonalStep::PollNavigation);
        assert_eq!(calls[0].1, calls[1].1);
        assert_eq!(calls[0].1.index, 5);
        assert_eq!(calls[0].1.operation, MeasurementOperation::PersonalChat);
        assert_eq!(state.active.as_ref(), Some(&calls[0].1));
    }
    #[test]
    fn mixed_personal_canonical_route_leaves_due_editor_action_untouched() {
        let (mut ledger, _, _) = crate::work_destination::receipt_tests::fixture();
        let mut state = MeasurementPersonalActionState::default();
        let mut called = false;
        assert!(!state
            .poll(2, &mut ledger, |_, _, _| {
                called = true;
                Ok(true)
            })
            .unwrap());
        assert!(!called);
        assert!(state.active.is_none());
        assert_eq!(ledger.snapshot().actions_completed, 0);
    }
    #[test]
    fn mixed_personal_canonical_route_preserves_inclusive_deadline_and_pending_owner() {
        let mut ledger = personal_canonical_fixture();
        let mut state = MeasurementPersonalActionState::default();
        state.poll(10_002, &mut ledger, |_, _, _| Ok(true)).unwrap();
        personal_activity(&mut ledger, 20_001, 1, 5);
        let mut calls = 0;
        assert!(!state
            .poll(20_002, &mut ledger, |step, _, _| {
                assert_eq!(step, MeasurementPersonalStep::PollNavigation);
                calls += 1;
                Ok(false)
            })
            .unwrap());
        assert!(state
            .poll(20_003, &mut ledger, |_, _, _| {
                calls += 1;
                Ok(true)
            })
            .is_err());
        assert_eq!(calls, 1);
        assert!(state.active.is_some());
        assert!(state.failed);
    }
    // Controlled earlier PersonalChat admission prepares the real ledger for
    // independent Type tests; it is not native navigation proof.
    pub(super) fn personal_type_fixture() -> (
        crate::continuation_measurement_ledger::MeasurementLedger,
        crate::continuation_measurement_contract::MeasurementAction,
    ) {
        use crate::continuation_measurement_contract::MeasurementOwner;
        use crate::continuation_measurement_ledger::{ActionReceipt, Observation, ViewIdentity};
        let mut ledger = personal_canonical_fixture();
        let chat = ledger.due_action(10_002).unwrap().unwrap();
        let observation = Observation {
            binding: ledger.binding(),
            observation_id: "controlled-chat".into(),
            sequence: 5,
            unknown: false,
            receipt_sha256: "e".repeat(64),
        };
        ledger
            .admit_action(
                10_002,
                ActionReceipt {
                    observation,
                    action_id: chat.id.clone(),
                    operation: chat.operation,
                    owner: MeasurementOwner::Personal,
                    view: ViewIdentity {
                        id: "bot-view".into(),
                        epoch: 1,
                    },
                    source_id: format!("personal-fixture:{}", "a".repeat(64)),
                    baseline_revision: 0,
                    revision: 0,
                    layout_epoch: 1,
                },
            )
            .unwrap();
        let action = ledger.due_action(12_002).unwrap().unwrap();
        (ledger, action)
    }
    pub(super) fn personal_measurement_document(id: &str, destination: &str) -> Document {
        Document {
            id: id.into(),
            role: "personal".into(),
            measurement_destination: Some(destination.into()),
            measurement_partition: Some(PathBuf::from("prepared-partition")),
            measurement_placement_confirmed: true,
            measurement_placed_at_paint: 0,
            measurement_source: None,
            url: "https://muse.ai/".into(),
            epoch: 1,
            navigation_id: None,
            loading: false,
            load_ok: true,
            closed: false,
            visible: true,
            bounds: PersonalBounds {
                x: 10.,
                y: 20.,
                width: 100.,
                height: 80.,
            },
            point: None,
        }
    }
    fn source_probe(binding: &DocumentBinding, action: &str, hash: &str) -> Value {
        json!({"actionId":action,"viewId":binding.view_id,"epoch":binding.navigation_epoch,"accountGeneration":binding.account_generation,"sourceHash":hash})
    }
    fn owner_hashes() -> BTreeMap<String, String> {
        [
            ("bot".into(), "a".repeat(64)),
            ("ideas".into(), "b".repeat(64)),
            ("chat".into(), "c".repeat(64)),
        ]
        .into_iter()
        .collect()
    }
    fn owner_pending(doc: &Document) -> MeasurementPersonalPending {
        MeasurementPersonalPending {
            id: "measurement-personal-1".into(),
            binding: doc.binding("generation", 1),
            action_id: "action-1".into(),
            input_serial: 7,
            callback_serial: 1,
            purpose: MeasurementPersonalProbePurpose::Preparation,
            paint_serial: None,
        }
    }
    fn owner_source_raw(pending: &MeasurementPersonalPending, hash: &str) -> String {
        let mut value = source_probe(&pending.binding, &pending.action_id, hash);
        value["inputSerial"] = json!(pending.input_serial);
        value.to_string()
    }
    #[test]
    fn mixed_personal_demux_exact_callback_consumes_its_reserved_slot_once() {
        let doc = personal_measurement_document("bot-view", "bot");
        let mut pending = Some(owner_pending(&doc));
        let mut callbacks = BTreeMap::from([(
            "measurement-personal-1".into(),
            ("bot-view".into(), Instant::now()),
        )]);
        let mut called = false;
        assert!(measurement_route_source_callback(
            &mut pending,
            &mut callbacks,
            "measurement-personal-1",
            |job| {
                called = true;
                job.binding == doc.binding("generation", 1) && job.action_id == "action-1"
            }
        ));
        assert!(called);
        assert!(pending.is_none());
        assert!(callbacks.is_empty());
        assert!(!measurement_route_source_callback(
            &mut pending,
            &mut callbacks,
            "measurement-personal-1",
            |_| true
        ));
    }
    #[test]
    fn mixed_personal_demux_foreign_callback_keeps_original_reservation() {
        let doc = personal_measurement_document("bot-view", "bot");
        let mut pending = Some(owner_pending(&doc));
        let mut callbacks = BTreeMap::from([(
            "measurement-personal-1".into(),
            ("bot-view".into(), Instant::now()),
        )]);
        let mut called = false;
        assert!(!measurement_route_source_callback(
            &mut pending,
            &mut callbacks,
            "measurement-personal-foreign",
            |_| {
                called = true;
                true
            }
        ));
        assert!(!called);
        assert!(pending.is_some());
        assert!(callbacks.contains_key("measurement-personal-1"));
        assert!(measurement_route_source_callback(
            &mut pending,
            &mut callbacks,
            "measurement-personal-1",
            |_| true
        ));
    }
    #[test]
    fn mixed_personal_demux_failed_resolution_fences_original_reservation() {
        let doc = personal_measurement_document("bot-view", "bot");
        let mut pending = Some(owner_pending(&doc));
        let mut callbacks = BTreeMap::from([(
            "measurement-personal-1".into(),
            ("bot-view".into(), Instant::now()),
        )]);
        let mut called = false;
        assert!(!measurement_route_source_callback(
            &mut pending,
            &mut callbacks,
            "measurement-personal-1",
            |_| {
                called = true;
                false
            }
        ));
        assert!(called);
        assert!(pending.is_some());
        assert!(callbacks.contains_key("measurement-personal-1"));
    }
    #[test]
    fn mixed_personal_owner_source_callback_accepts_exact_resolved_document_once() {
        let mut doc = personal_measurement_document("bot-view", "bot");
        let pending = owner_pending(&doc);
        let hashes = owner_hashes();
        let raw = owner_source_raw(&pending, &hashes["bot"]);
        assert!(measurement_personal_source_callback(
            &pending,
            &pending.id,
            &mut doc,
            ("generation", 1),
            &hashes,
            1,
            &raw
        ));
        assert!(doc.measurement_source_ready(&doc.binding("generation", 1), &hashes["bot"]));
        assert!(!measurement_personal_source_callback(
            &pending,
            &pending.id,
            &mut doc,
            ("generation", 1),
            &hashes,
            1,
            &raw
        ));
    }
    #[test]
    fn mixed_personal_owner_source_callback_rejects_foreign_id_account_and_hash() {
        let mut doc = personal_measurement_document("bot-view", "bot");
        let pending = owner_pending(&doc);
        let hashes = owner_hashes();
        let raw = owner_source_raw(&pending, &hashes["bot"]);
        assert!(!measurement_personal_source_callback(
            &pending,
            "measurement-personal-foreign",
            &mut doc,
            ("generation", 1),
            &hashes,
            1,
            &raw
        ));
        assert!(!measurement_personal_source_callback(
            &pending,
            &pending.id,
            &mut doc,
            ("generation", 2),
            &hashes,
            1,
            &raw
        ));
        let wrong = owner_source_raw(&pending, &hashes["ideas"]);
        assert!(!measurement_personal_source_callback(
            &pending,
            &pending.id,
            &mut doc,
            ("generation", 1),
            &hashes,
            1,
            &wrong
        ));
        assert!(doc.measurement_source.is_none());
        assert!(measurement_personal_source_callback(
            &pending,
            &pending.id,
            &mut doc,
            ("generation", 1),
            &hashes,
            1,
            &raw
        ));
    }
    #[test]
    fn mixed_personal_owner_ready_requires_three_current_distinct_sources() {
        let mut bot = personal_measurement_document("view-bot", "bot");
        let mut ideas = personal_measurement_document("view-ideas", "ideas");
        let mut chat = personal_measurement_document("view-chat", "chat");
        chat.url = "https://www.meta.ai/".into();
        let hashes = owner_hashes();
        for (doc, name, serial) in [
            (&mut bot, "bot", 1),
            (&mut ideas, "ideas", 2),
            (&mut chat, "chat", 3),
        ] {
            let pending = owner_pending(doc);
            let raw = owner_source_raw(&pending, &hashes[name]);
            assert!(measurement_personal_source_callback(
                &pending,
                &pending.id,
                doc,
                ("generation", 1),
                &hashes,
                serial,
                &raw
            ));
        }
        let partition = std::path::Path::new("prepared-partition");
        assert!(measurement_personal_documents_ready(
            &[&bot, &ideas, &chat],
            partition,
            "generation",
            1,
            &hashes
        ));
        assert!(!measurement_personal_documents_ready(
            &[&bot, &ideas, &chat],
            partition,
            "generation",
            2,
            &hashes
        ));
        let mut swapped = hashes.clone();
        swapped.insert("bot".into(), hashes["ideas"].clone());
        assert!(!measurement_personal_documents_ready(
            &[&bot, &ideas, &chat],
            partition,
            "generation",
            1,
            &swapped
        ));
        chat.epoch += 1;
        assert!(!measurement_personal_documents_ready(
            &[&bot, &ideas, &chat],
            partition,
            "generation",
            1,
            &hashes
        ));
    }
    #[test]
    fn mixed_personal_source_actual_document_accepts_current_hash_callback_once() {
        let mut doc = personal_measurement_document("view", "bot");
        let binding = doc.binding("generation", 1);
        let hash = "a".repeat(64);
        let value = source_probe(&binding, "action", &hash);
        assert!(doc.measurement_accept_source(&binding, &binding, "action", 1, &hash, &value));
        assert!(doc.measurement_source_ready(&binding, &hash));
        assert!(
            !doc.measurement_accept_source(&binding, &binding, "action", 1, &hash, &value),
            "callback cannot be replayed"
        );
    }
    #[test]
    fn mixed_personal_source_missing_observation_never_counts_ready() {
        let doc = personal_measurement_document("view", "bot");
        let binding = doc.binding("generation", 1);
        assert!(!doc.measurement_source_ready(&binding, &"a".repeat(64)));
    }
    #[test]
    fn mixed_personal_source_wrong_hash_never_enters_document_state() {
        let mut doc = personal_measurement_document("view", "bot");
        let binding = doc.binding("generation", 1);
        let expected = "a".repeat(64);
        let value = source_probe(&binding, "action", &"b".repeat(64));
        assert!(!doc.measurement_accept_source(&binding, &binding, "action", 1, &expected, &value));
        assert!(doc.measurement_source.is_none());
    }
    #[test]
    fn mixed_personal_source_account_change_invalidates_actual_observation() {
        let mut doc = personal_measurement_document("view", "bot");
        let old = doc.binding("generation", 1);
        let hash = "a".repeat(64);
        assert!(doc.measurement_accept_source(
            &old,
            &old,
            "action",
            1,
            &hash,
            &source_probe(&old, "action", &hash)
        ));
        let current = doc.binding("generation", 2);
        assert!(!doc.measurement_source_ready(&current, &hash));
    }
    #[test]
    fn mixed_personal_source_navigation_invalidates_actual_observation() {
        let mut doc = personal_measurement_document("view", "bot");
        let old = doc.binding("generation", 1);
        let hash = "a".repeat(64);
        assert!(doc.measurement_accept_source(
            &old,
            &old,
            "action",
            1,
            &hash,
            &source_probe(&old, "action", &hash)
        ));
        assert!(doc
            .same_document("https://muse.ai/changed".into(), false)
            .is_some());
        let current = doc.binding("generation", 1);
        assert!(!doc.measurement_source_ready(&current, &hash));
    }
    #[test]
    fn mixed_personal_source_wrong_action_or_zero_serial_is_rejected() {
        let mut doc = personal_measurement_document("view", "bot");
        let binding = doc.binding("generation", 1);
        let hash = "a".repeat(64);
        assert!(!doc.measurement_accept_source(
            &binding,
            &binding,
            "action",
            1,
            &hash,
            &source_probe(&binding, "older-action", &hash)
        ));
        assert!(!doc.measurement_accept_source(
            &binding,
            &binding,
            "action",
            0,
            &hash,
            &source_probe(&binding, "action", &hash)
        ));
        assert!(doc.measurement_source.is_none());
    }
    #[test]
    fn mixed_personal_source_rejects_foreign_current_view_generation_origin() {
        let mut doc = personal_measurement_document("view", "bot");
        let binding = doc.binding("generation", 1);
        let hash = "a".repeat(64);
        let value = source_probe(&binding, "action", &hash);
        for which in 0..3 {
            let mut current = binding.clone();
            match which {
                0 => current.view_id = "other".into(),
                1 => current.generation = "foreign".into(),
                _ => current.origin = "https://www.meta.ai".into(),
            }
            assert!(!doc.measurement_accept_source(&binding, &current, "action", 1, &hash, &value));
        }
        assert!(doc.measurement_source.is_none());
    }
    #[test]
    fn mixed_personal_source_rejects_reused_callback_serial_across_actions() {
        let mut doc = personal_measurement_document("view", "bot");
        let binding = doc.binding("generation", 1);
        let hash = "a".repeat(64);
        assert!(doc.measurement_accept_source(
            &binding,
            &binding,
            "action-1",
            1,
            &hash,
            &source_probe(&binding, "action-1", &hash)
        ));
        assert!(!doc.measurement_accept_source(
            &binding,
            &binding,
            "action-2",
            1,
            &hash,
            &source_probe(&binding, "action-2", &hash)
        ));
        assert!(doc.measurement_accept_source(
            &binding,
            &binding,
            "action-2",
            2,
            &hash,
            &source_probe(&binding, "action-2", &hash)
        ));
    }
    #[test]
    fn mixed_personal_three_documents_require_their_own_current_hashes() {
        let mut bot = personal_measurement_document("view-bot", "bot");
        let mut ideas = personal_measurement_document("view-ideas", "ideas");
        let mut chat = personal_measurement_document("view-chat", "chat");
        chat.url = "https://www.meta.ai/".into();
        for (doc, hash, serial) in [
            (&mut bot, "a".repeat(64), 1),
            (&mut ideas, "b".repeat(64), 2),
            (&mut chat, "c".repeat(64), 3),
        ] {
            let binding = doc.binding("generation", 1);
            assert!(doc.measurement_accept_source(
                &binding,
                &binding,
                "source-check",
                serial,
                &hash,
                &source_probe(&binding, "source-check", &hash)
            ));
            assert!(doc.measurement_source_ready(&binding, &hash));
        }
        assert!(measurement_three_retained(
            &[&bot, &ideas, &chat],
            std::path::Path::new("prepared-partition")
        ));
        assert!(!bot.measurement_source_ready(&bot.binding("generation", 1), &"b".repeat(64)));
        assert!(!chat.measurement_source_ready(&chat.binding("generation", 1), &"a".repeat(64)));
    }
    #[test]
    fn mixed_personal_readiness_witness_uses_all_three_current_sources_and_one_partition() {
        let mut bot = personal_measurement_document("view-bot", "bot");
        let mut ideas = personal_measurement_document("view-ideas", "ideas");
        let mut chat = personal_measurement_document("view-chat", "chat");
        chat.url = "https://www.meta.ai/".into();
        let hashes = BTreeMap::from([("bot".into(), "a".repeat(64)), ("ideas".into(), "b".repeat(64)), ("chat".into(), "c".repeat(64))]);
        for (doc, hash, serial) in [(&mut bot, &hashes["bot"], 1), (&mut ideas, &hashes["ideas"], 2), (&mut chat, &hashes["chat"], 3)] {
            let binding = doc.binding("generation", 7);
            assert!(doc.measurement_accept_source(&binding, &binding, "source-check", serial, hash, &source_probe(&binding, "source-check", hash)));
        }
        let partition = std::path::Path::new("prepared-partition");
        let witness = measurement_personal_documents_witness(&[&ideas, &chat, &bot], partition, "generation", 7, &hashes).expect("three actual source-bound documents");
        assert_eq!(witness.documents.iter().map(|d| d.destination.as_str()).collect::<Vec<_>>(), ["bot", "chat", "ideas"]);
        assert_eq!(witness.documents[0].view_id, "view-bot");
        assert_eq!(witness.documents[0].source_sha256, hashes["bot"]);
        assert_eq!(witness.documents[0].source_action_id, "source-check");
        assert_eq!(witness.documents[0].callback_serial, 1);
        assert!(measurement_personal_documents_witness(&[&bot, &ideas, &chat], partition, "generation", 8, &hashes).is_none());
        assert!(measurement_personal_documents_witness(&[&bot, &ideas, &chat], std::path::Path::new("foreign-partition"), "generation", 7, &hashes).is_none());
        bot.epoch += 1;
        assert!(measurement_personal_documents_witness(&[&bot, &ideas, &chat], partition, "generation", 7, &hashes).is_none());
    }
    #[test]    fn mixed_personal_identity_uses_actual_role_destination_and_prepared_partition() {
        let doc = personal_measurement_document("view-bot", "bot");
        assert!(doc.measurement_identity("bot", std::path::Path::new("prepared-partition")));
        assert!(!doc.measurement_identity("ideas", std::path::Path::new("prepared-partition")));
        assert!(!doc.measurement_identity("bot", std::path::Path::new("foreign-partition")));
    }
    #[test]
    fn mixed_personal_three_retained_require_distinct_ids_and_same_prepared_partition() {
        let bot = personal_measurement_document("bot-view", "bot");
        let ideas = personal_measurement_document("ideas-view", "ideas");
        let chat = personal_measurement_document("chat-view", "chat");
        let prepared = std::path::Path::new("prepared-partition");
        assert!(measurement_three_retained(&[&bot, &ideas, &chat], prepared));
        let duplicate = personal_measurement_document("bot-view", "chat");
        assert!(!measurement_three_retained(
            &[&bot, &ideas, &duplicate],
            prepared
        ));
        assert!(!measurement_three_retained(&[&bot, &ideas], prepared));
    }
    #[test]
    fn mixed_personal_fixture_hash_authority_requires_exact_complete_map() {
        let good = json!({"bot":"a".repeat(64),"ideas":"b".repeat(64),"chat":"c".repeat(64)});
        let parsed = measurement_fixture_hashes(&good).expect("fixture-owned three hash map");
        assert_eq!(parsed["ideas"], "b".repeat(64));
        for bad in [
            json!({"bot":"a".repeat(64),"ideas":"b".repeat(64)}),
            json!({"bot":"a".repeat(64),"ideas":"b".repeat(64),"chat":"C".repeat(64)}),
            json!({"bot":"a".repeat(64),"ideas":"b".repeat(64),"chat":"c".repeat(64),"extra":"d".repeat(64)}),
        ] {
            assert!(measurement_fixture_hashes(&bad).is_none());
        }
    }
    #[test]
    fn mixed_personal_fixture_source_uses_expected_hash_with_unversioned_sentinel() {
        let hashes = BTreeMap::from([
            ("bot".to_owned(), "a".repeat(64)),
            ("ideas".to_owned(), "b".repeat(64)),
            ("chat".to_owned(), "c".repeat(64)),
        ]);
        let (source, revision) = measurement_fixture_source(&hashes, "bot", &"a".repeat(64))
            .expect("exact immutable source identity");
        assert_eq!(source, format!("personal-fixture:{}", "a".repeat(64)));
        assert_eq!(
            revision, 0,
            "internal unversioned sentinel, not observed source revision"
        );
        assert!(measurement_fixture_source(&hashes, "bot", &"b".repeat(64)).is_none());
        assert!(measurement_fixture_source(&hashes, "other", &"a".repeat(64)).is_none());
    }
    #[test]
    fn mixed_personal_real_document_paint_requires_current_visible_clipped_placement() {
        let doc = personal_measurement_document("view", "bot");
        let paint = PersonalBounds {
            x: 10.,
            y: 20.,
            width: 100.,
            height: 80.,
        };
        let clip = PersonalBounds {
            x: 0.,
            y: 0.,
            width: 200.,
            height: 200.,
        };
        assert!(doc.measurement_paint_eligible(&paint, &clip, &clip, true, false));
        let small = PersonalBounds {
            x: 0.,
            y: 0.,
            width: 50.,
            height: 50.,
        };
        assert!(!doc.measurement_paint_eligible(&paint, &small, &clip, true, false));
        assert!(!doc.measurement_paint_eligible(&paint, &clip, &clip, false, false));
        assert!(!doc.measurement_paint_eligible(&paint, &clip, &clip, true, true));
    }
    #[test]
    fn mixed_personal_child_focus_is_exact_action_binding_and_same_paint() {
        let doc = personal_measurement_document("view", "bot");
        let binding = doc.binding("generation", 2);
        let value = json!({"actionId":"action","viewId":"view","epoch":1,"accountGeneration":2,"inputSerial":3,"currentElement":true,"focused":true,"visible":true,"editable":true});
        assert!(measurement_child_focus(&binding, "action", 3, 7, 7, &value));
        assert!(!measurement_child_focus(
            &binding, "action", 3, 7, 8, &value
        ));
        let mut foreign = value.clone();
        foreign["accountGeneration"] = json!(3);
        assert!(!measurement_child_focus(
            &binding, "action", 3, 7, 7, &foreign
        ));
        let mut hidden = value;
        hidden["focused"] = json!(false);
        assert!(!measurement_child_focus(
            &binding, "action", 3, 7, 7, &hidden
        ));
    }
    #[test]
    fn personal_close_waits_original_drain_and_consumes_one_exact_receipt() {
        let (service, endpoint) =
            personal_service::channel_with_budget("personal-test".into(), SharedBudget::new());
        let mut close = PersonalCloseState::default();
        assert!(close
            .begin(SurfaceClose::Begin {
                request_id: "close-1".into()
            })
            .is_none());
        close.poll(&service, false);
        assert!(endpoint.try_recv().is_none());
        close.poll(&service, true);
        let request = endpoint.try_recv().unwrap().value;
        assert_eq!(request["method"], "close");
        close.poll(&service, true);
        assert!(endpoint.try_recv().is_none());
        endpoint.accept(json!({"protocol":2,"generation":"personal-test","kind":"personal.native.response","domain":"personal","requestId":request["requestId"],"method":"close","result":{"persisted":true,"dirty":false,"confirmed":true,"unknown":false}})).unwrap();
        assert!(!endpoint.is_retired());
        close.poll(&service, false);
        assert!(close
            .begin(SurfaceClose::Poll {
                request_id: "close-1".into()
            })
            .is_none());
        assert!(!endpoint.is_retired());
        close.poll(&service, true);
        assert!(endpoint.is_retired());
        assert!(
            close
                .begin(SurfaceClose::Poll {
                    request_id: "close-1".into()
                })
                .unwrap()
                .confirmed
        );
        assert!(
            close
                .begin(SurfaceClose::Begin {
                    request_id: "close-2".into()
                })
                .unwrap()
                .unknown
        );
        close.poll(&service, true);
        assert!(endpoint.try_recv().is_none());
    }
    #[test]
    fn personal_unknown_close_stays_latched_and_cannot_retire() {
        let (service, endpoint) =
            personal_service::channel_with_budget("g".into(), SharedBudget::new());
        let mut close = PersonalCloseState::default();
        close.begin(SurfaceClose::Begin {
            request_id: "c".into(),
        });
        close.poll(&service, true);
        let request = endpoint.try_recv().unwrap().value;
        endpoint.accept(json!({"protocol":2,"generation":"g","kind":"personal.native.response","domain":"personal","requestId":request["requestId"],"method":"close","result":{"persisted":false,"dirty":true,"confirmed":false,"unknown":true}})).unwrap();
        close.poll(&service, true);
        assert!(!endpoint.is_retired());
        assert!(
            close
                .begin(SurfaceClose::Poll {
                    request_id: "c".into()
                })
                .unwrap()
                .unknown
        );
        close.poll(&service, true);
        assert!(endpoint.try_recv().is_none());
    }
}

#[cfg(test)]
mod fix1_tests {
    use super::*;
    use crate::{personal_service, shared_budget::SharedBudget};
    use ::core::prelude::v1::test;
    use gpui_kit::component::Root;
    fn profile() -> Arc<PilotProfile> {
        let root = std::env::temp_dir().join(format!(
            "musebench-personal-fix1-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("profiles/run")).unwrap();
        std::fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        Arc::new(PilotProfile::open(&root, &root.join("profiles/run")).unwrap())
    }

    #[test]
    fn same_document_transition_revokes_catalog_binding_and_exact_schedule_point() {
        let mut document = Document {
            id: "v".into(),
            role: "personal".into(),
            measurement_destination: None,
            measurement_partition: None,
            measurement_placement_confirmed: false,
            measurement_placed_at_paint: 0,
            measurement_source: None,
            url: "https://www.meta.ai/scheduled".into(),
            epoch: 3,
            navigation_id: Some(1),
            loading: false,
            load_ok: true,
            closed: false,
            visible: true,
            bounds: PersonalBounds {
                x: 0.,
                y: 0.,
                width: 640.,
                height: 480.,
            },
            point: None,
        };
        let binding = document.binding("g", 1);
        document.point = Some((binding.clone(), json!({"x":20,"y":30})));
        assert_eq!(
            document.same_document("https://www.meta.ai/".into(), false),
            Some((3, 4))
        );
        assert_ne!(document.binding("g", 1), binding);
        assert!(document.point.is_none());
        assert!(!document.loading);
        assert!(document.load_ok);
        assert!(document
            .same_document("https://www.meta.ai/".into(), false)
            .is_none());
        assert_eq!(document.epoch, 4);
    }
    #[gpui_kit::test]
    fn mixed_personal_command_uses_one_exact_action_ticket_and_settles_once(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        let action = ledger.due_action(10_002).unwrap().unwrap();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, cx| {
                drop(endpoint.try_recv().unwrap()); // fixture request is independent
                runtime.measurement_action.active = Some(action.clone());
                runtime.measurement_action.step = Some(MeasurementPersonalStep::StartNavigation);
                runtime.measurement_start_navigation(&action, "bot").unwrap();
                let request = endpoint.try_recv().unwrap().value;
                assert_eq!(request["method"], "command");
                assert_eq!(request["params"]["context"]["actionId"], action.id);
                assert_eq!(request["params"]["input"]["destination"], "bot");
                assert!(!runtime.measurement_poll_navigation(&action, cx).unwrap());
                assert!(runtime.measurement_start_navigation(&action, "bot").is_err());
                assert!(endpoint.try_recv().is_none(), "pending command cannot replay");
                let ticket = request["requestId"].as_str().unwrap();
                assert!(endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":"foreign","method":"command","result":{}})).is_err());
                assert!(!runtime.measurement_poll_navigation(&action, cx).unwrap());
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":ticket,"method":"command","result":{"generation":"fix1","windowId":"continuation-fixture","accountGeneration":0,"destination":"bot"}})).unwrap();
                assert!(runtime.measurement_poll_navigation(&action, cx).unwrap());
                assert!(runtime.measurement_poll_navigation(&action, cx).is_err(), "completion is one-use");
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_command_blocks_competing_periodic_snapshot(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let storage =
            PreparedStorage::prepare(&profile.data_dir, "musebench-personal-muse").unwrap();
        let (service, endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        let action = ledger.due_action(10_002).unwrap().unwrap();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, cx| {
                let fixture = endpoint.try_recv().unwrap().value;
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":fixture["requestId"],"method":"fixture","result":{"origins":{"https://muse.ai":"http://127.0.0.1:41001","https://www.meta.ai":"http://127.0.0.1:41002","https://auth.meta.com":"http://127.0.0.1:41003"}}})).unwrap();
                runtime.storage = Some(Rc::new(storage)); runtime.initial_navigation = false; runtime.last_poll = Instant::now(); runtime.tick(window, cx);
                assert!(runtime.fixture_ticket.is_none() && runtime.pending.is_empty());
                runtime.measurement_action.active = Some(action.clone());
                assert!(runtime.measurement_start_navigation(&action, "bot").unwrap());
                let command = endpoint.try_recv().unwrap().value; assert_eq!(command["method"], "command");
                runtime.last_poll = Instant::now() - Duration::from_secs(1);
                runtime.tick(window, cx);
                assert!(endpoint.try_recv().is_none(), "periodic snapshot must not compete with the owned command");
                assert!(runtime.measurement_command.is_some());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_command_close_drains_only_exact_settled_ticket(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let storage =
            PreparedStorage::prepare(&profile.data_dir, "musebench-personal-muse").unwrap();
        let (service, endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        let action = ledger.due_action(10_002).unwrap().unwrap();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, cx| {
                let fixture = endpoint.try_recv().unwrap().value;
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":fixture["requestId"],"method":"fixture","result":{"origins":{"https://muse.ai":"http://127.0.0.1:41001","https://www.meta.ai":"http://127.0.0.1:41002","https://auth.meta.com":"http://127.0.0.1:41003"}}})).unwrap();
                runtime.storage = Some(Rc::new(storage)); runtime.initial_navigation = false; runtime.last_poll = Instant::now(); runtime.tick(window, cx);
                assert!(runtime.fixture_ticket.is_none() && runtime.storage.is_some() && runtime.pending.is_empty());
                runtime.measurement_action.active = Some(action.clone());
                assert!(runtime.measurement_start_navigation(&action, "bot").unwrap());
                let request = endpoint.try_recv().unwrap().value;
                runtime.close(SurfaceClose::Begin { request_id: "close-1".into() }, cx);
                runtime.tick(window, cx);
                assert!(runtime.measurement_command.is_some(), "pending ticket must remain owned");
                assert!(runtime.closing.ticket.is_none(), "native close cannot pass pending ticket");
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":request["requestId"],"method":"command","result":{"generation":"fix1","windowId":"continuation-fixture","accountGeneration":0,"destination":"bot"}})).unwrap();
                runtime.tick(window, cx);
                assert!(runtime.measurement_command.is_none(), "settled exact ticket must drain on close without proof");
                assert!(!runtime.service.failed()); assert!(runtime.measurement_value.is_none());
                assert!(runtime.closing.ticket.is_some(), "native close may proceed only after exact settlement");
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_prephase_owns_actual_navigation_until_matching_settlement(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let storage = PreparedStorage::prepare(&profile.data_dir, "musebench-personal-muse").unwrap();
        let (service, endpoint) = personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, cx| {
                let fixture = endpoint.try_recv().unwrap().value;
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":fixture["requestId"],"method":"fixture","result":{"origins":{"https://muse.ai":"http://127.0.0.1:41001","https://www.meta.ai":"http://127.0.0.1:41002","https://auth.meta.com":"http://127.0.0.1:41003"},"sourceHashes":{"bot":"a".repeat(64),"ideas":"b".repeat(64),"chat":"c".repeat(64)}}})).unwrap();
                runtime.storage = Some(Rc::new(storage)); runtime.initial_navigation = false; runtime.last_poll = Instant::now(); runtime.tick(window, cx);
                assert!(runtime.fixture_ticket.is_none() && runtime.pending.is_empty());
                assert!(!runtime.measurement_prepare_destinations_step(cx).expect("real prephase navigation admitted"));
                let request = endpoint.try_recv().expect("actual Personal navigation command").value;
                assert_eq!(request["method"], "command"); assert_eq!(request["params"]["input"]["type"], "navigate");
                assert_eq!(request["params"]["input"]["destination"], "bot");
                assert!(!runtime.measurement_prepare_destinations_step(cx).unwrap(), "pending command cannot be replayed");
                assert!(endpoint.try_recv().is_none());
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":request["requestId"],"method":"command","result":{"generation":"fix1","windowId":"continuation-fixture","accountGeneration":0,"destination":"bot"}})).unwrap();
                assert!(!runtime.measurement_prepare_destinations_step(cx).expect("matching completion settles"));
                assert!(!runtime.service.failed());
                assert!(endpoint.try_recv().is_none(), "next command waits for actual retained document");
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]    fn mixed_personal_prephase_account_change_and_close_keep_exact_command_ownership(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for close in [false, true] {
            let profile = profile();
            let storage = PreparedStorage::prepare(&profile.data_dir, "musebench-personal-muse").unwrap();
            let (service, endpoint) = personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
            cx.add_window_view(|window, cx| {
                let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
                view.update(cx, |runtime, cx| {
                    let fixture = endpoint.try_recv().unwrap().value;
                    endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":fixture["requestId"],"method":"fixture","result":{"origins":{"https://muse.ai":"http://127.0.0.1:41001","https://www.meta.ai":"http://127.0.0.1:41002","https://auth.meta.com":"http://127.0.0.1:41003"},"sourceHashes":{"bot":"a".repeat(64),"ideas":"b".repeat(64),"chat":"c".repeat(64)}}})).unwrap();
                    runtime.storage = Some(Rc::new(storage)); runtime.initial_navigation = false; runtime.last_poll = Instant::now(); runtime.tick(window, cx);
                    assert!(!runtime.measurement_prepare_destinations_step(cx).unwrap());
                    let request = endpoint.try_recv().expect("actual prephase command").value;
                    if close { runtime.close(SurfaceClose::Begin { request_id: "close-1".into() }, cx); } else { runtime.account.set(1); }
                    endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":request["requestId"],"method":"command","result":{"generation":"fix1","windowId":"continuation-fixture","accountGeneration":0,"destination":"bot"}})).unwrap();
                    if close {
                        runtime.tick(window, cx);
                        assert!(runtime.measurement_command.is_none(), "exact settled command drains on close");
                        assert!(!runtime.service.failed());
                        let close_request = endpoint.try_recv().expect("normal close command follows settled prephase command");
                        assert_eq!(close_request.value["method"], "close");
                    } else {
                        assert!(runtime.measurement_prepare_destinations_step(cx).is_err(), "changed account fences old completion");
                        assert!(runtime.service.failed());
                        assert!(runtime.measurement_command.is_some(), "unknown source remains owned");
                    }
                    assert!(endpoint.try_recv().is_none(), "no second prephase command can be issued");
                });
                Root::new(view, window, cx)
            });
        }
    }
    #[gpui_kit::test]    fn mixed_personal_command_close_keeps_unknown_ticket_fenced(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let storage =
            PreparedStorage::prepare(&profile.data_dir, "musebench-personal-muse").unwrap();
        let (service, endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        let action = ledger.due_action(10_002).unwrap().unwrap();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, cx| {
                let fixture = endpoint.try_recv().unwrap().value;
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":fixture["requestId"],"method":"fixture","result":{"origins":{"https://muse.ai":"http://127.0.0.1:41001","https://www.meta.ai":"http://127.0.0.1:41002","https://auth.meta.com":"http://127.0.0.1:41003"}}})).unwrap();
                runtime.storage = Some(Rc::new(storage)); runtime.initial_navigation = false; runtime.last_poll = Instant::now(); runtime.tick(window, cx);
                assert!(runtime.fixture_ticket.is_none() && runtime.storage.is_some() && runtime.pending.is_empty());
                runtime.measurement_action.active = Some(action.clone());
                assert!(runtime.measurement_start_navigation(&action, "bot").unwrap());
                let request = endpoint.try_recv().unwrap().value;
                runtime.close(SurfaceClose::Begin { request_id: "close-1".into() }, cx);
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":request["requestId"],"method":"command","error":{"code":"unknown"}})).unwrap();
                runtime.tick(window, cx);
                assert!(runtime.service.failed()); assert!(runtime.measurement_command.is_some()); assert!(runtime.closing.ticket.is_none());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_command_rejects_superseding_real_snapshot(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        let action = ledger.due_action(10_002).unwrap().unwrap();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, cx| {
                drop(endpoint.try_recv().unwrap()); runtime.measurement_action.active = Some(action.clone());
                assert!(runtime.measurement_start_navigation(&action, "bot").unwrap());
                let command = endpoint.try_recv().unwrap().value;
                let snapshot_id = runtime.service.submit("snapshot", json!({})).unwrap();
                runtime.track(snapshot_id.clone());
                let snapshot = endpoint.try_recv().unwrap().value;
                assert_eq!(snapshot["requestId"], snapshot_id);
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":snapshot_id,"method":"snapshot","result":{"generation":"fix1","windowId":"continuation-fixture","accountGeneration":0,"destination":"ideas"}})).unwrap();
                runtime.tick(window, cx);
                assert!(runtime.applied > runtime.measurement_command.as_ref().unwrap().sequence, "later snapshot actually applied first");
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":command["requestId"],"method":"command","result":{"generation":"fix1","windowId":"continuation-fixture","accountGeneration":0,"destination":"bot"}})).unwrap();
                assert!(runtime.measurement_poll_navigation(&action, cx).is_err());
                assert!(runtime.service.failed()); assert!(runtime.measurement_command.is_some());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_command_error_fences_original_action(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        let action = ledger.due_action(10_002).unwrap().unwrap();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, cx| {
                drop(endpoint.try_recv().unwrap());
                runtime.measurement_action.active = Some(action.clone());
                runtime.measurement_action.step = Some(MeasurementPersonalStep::StartNavigation);
                runtime.measurement_start_navigation(&action, "bot").unwrap();
                let request = endpoint.try_recv().unwrap().value;
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":request["requestId"],"method":"command","error":{"code":"unknown"}})).unwrap();
                assert!(runtime.measurement_poll_navigation(&action, cx).is_err());
                assert!(runtime.service.failed()); assert_eq!(runtime.measurement_action.active.as_ref(), Some(&action));
                assert!(runtime.measurement_start_navigation(&action, "bot").is_err());
            });
            Root::new(view, window, cx)
        });
    }
    // Controlled source callback setup for semantic owner/ledger tests; does
    // not claim a native surface, paint, or trusted OS input.
    fn controlled_personal_completion(
        runtime: &mut PersonalRuntime,
        doc: &mut Document,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        purpose: MeasurementPersonalProbePurpose,
        paint: u64,
    ) {
        let binding = doc.binding("fix1", 0);
        let hash = "a".repeat(64);
        let hashes = BTreeMap::from([
            ("bot".into(), hash.clone()),
            ("ideas".into(), "b".repeat(64)),
            ("chat".into(), "c".repeat(64)),
        ]);
        let callback_serial = doc.measurement_source.as_ref().map_or(77, |prior| prior.callback_serial.checked_add(1).expect("fixture callback serial"));
        let pending = MeasurementPersonalPending {
            id: format!("measurement-personal-{callback_serial}"),
            binding: binding.clone(),
            action_id: action.id.clone(),
            input_serial: 1,
            callback_serial,
            purpose,
            paint_serial: Some(paint),
        };
        let expected = action.operation.input_text().unwrap_or("source");
        let value = json!({"actionId":action.id,"viewId":binding.view_id,"epoch":binding.navigation_epoch,"accountGeneration":binding.account_generation,"inputSerial":1,"sourceHash":hash,"listenerArmed":true,"currentElement":true,"focused":true,"visible":true,"editable":true,"text":expected,"update":{"actionId":action.id,"viewId":binding.view_id,"epoch":binding.navigation_epoch,"accountGeneration":binding.account_generation,"inputSerial":1,"text":expected,"trusted":true,"committed":true}});
        assert!(measurement_personal_source_callback(
            &pending,
            &pending.id,
            doc,
            ("fix1", 0),
            &hashes,
            callback_serial,
            &value.to_string()
        ));
        runtime.measurement_fixture_hashes = Some(hashes);
        runtime.measurement_value = Some(MeasurementPersonalCompletion { pending, value });
    }
    fn controlled_personal_observation(
        ledger: &crate::continuation_measurement_ledger::MeasurementLedger,
        sequence: u64,
    ) -> crate::continuation_measurement_ledger::Observation {
        crate::continuation_measurement_ledger::Observation {
            binding: ledger.binding(),
            observation_id: format!("controlled-personal-{sequence}"),
            sequence,
            unknown: false,
            receipt_sha256: "e".repeat(64),
        }
    }
    pub(super) fn controlled_type_state(
        runtime: &mut PersonalRuntime,
        doc: &Document,
        action: &crate::continuation_measurement_contract::MeasurementAction,
        l1: Option<u64>,
    ) -> crate::continuation_measurement_ledger::InputRequest {
        use crate::continuation_measurement_ledger::{InputRequest, ViewIdentity};
        let binding = doc.binding("fix1", 0);
        let request = InputRequest {
            action_id: action.id.clone(),
            view: ViewIdentity {
                id: binding.view_id.clone(),
                epoch: binding.navigation_epoch,
            },
            source_id: format!("personal-fixture:{}", "a".repeat(64)),
            baseline_revision: 0,
            input_serial: 1,
            layout_epoch: 10,
        };
        runtime.measurement_action.active = Some(action.clone());
        runtime.measurement_action.step = Some(MeasurementPersonalStep::WaitSource);
        runtime.measurement_input = Some(MeasurementPersonalInputState {
            action: action.clone(),
            binding,
            request: request.clone(),
            expected: action.operation.input_text().unwrap().into(),
            listener_ready: true,
            input_issued: false,
            l1,
        });
        request
    }
    #[gpui_kit::test]
    fn mixed_personal_review_handoff_consumes_exact_witness_once(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let doc = super::tests::personal_measurement_document("bot-view", "bot");
                let expected = controlled_type_state(runtime, &doc, &action, None);
                ledger.arm_input(12_002, expected.clone()).unwrap();
                runtime.fixture_ticket = None; // controlled prior preparation, not native setup
                assert!(
                    runtime
                        .measurement_take_input_permit(12_002, &mut ledger, Some(11))
                        .is_none(),
                    "different paint cannot consume witness"
                );
                let (permit, text) = runtime
                    .measurement_take_input_permit(12_002, &mut ledger, Some(10))
                    .expect("matching owner paint and due action yield one permit");
                assert_eq!(permit.action_id, expected.action_id);
                assert_eq!(permit.input_serial, expected.input_serial);
                assert_eq!(text, action.operation.input_text().unwrap());
                assert!(
                    runtime
                        .measurement_take_input_permit(12_002, &mut ledger, Some(10))
                        .is_none(),
                    "witness cannot be replayed"
                );
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_review_listener_must_match_ledger_l0(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (_ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                controlled_type_state(runtime, &doc, &action, None);
                runtime.measurement_input.as_mut().unwrap().listener_ready = false;
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::Arm,
                    11,
                );
                let accepted = runtime.measurement_accept_type_listener(&doc, 11);
                assert!(
                    !matches!(accepted, Ok(true)),
                    "listener on later paint must not authorize the L0 request"
                );
                assert!(!runtime.measurement_input.as_ref().unwrap().listener_ready);
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_review_pending_ordinary_command_blocks_receipt(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        let action = ledger.due_action(10_002).unwrap().unwrap();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                runtime.measurement_action.active = Some(action.clone());
                runtime.measurement_navigation_settled = Some(action.index);
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::ActionSource,
                    10,
                );
                runtime.pending.insert("later-ordinary-command".into(), 99);
                let before = ledger.snapshot().actions_completed;
                let observation = controlled_personal_observation(&ledger, 5);
                let result = runtime.measurement_complete_navigation(
                    &action,
                    &doc,
                    &mut ledger,
                    10_002,
                    observation,
                    10,
                );
                assert!(
                    !matches!(result, Ok(true)),
                    "unsettled ordinary command must fence action receipt"
                );
                assert_eq!(ledger.snapshot().actions_completed, before);
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_review_expired_action_never_exposes_cached_input(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let doc = super::tests::personal_measurement_document("bot-view", "bot");
                controlled_type_state(runtime, &doc, &action, None);
                assert!(
                    ledger.due_action(200_000).is_err(),
                    "ledger reaches terminal deadline first"
                );
                assert!(
                    runtime
                        .measurement_personal_input_request(200_000, &mut ledger, window)
                        .is_none(),
                    "expired action cannot expose cached listener"
                );
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_review_missing_owned_view_never_exposes_cached_input(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let doc = super::tests::personal_measurement_document("bot-view", "bot");
                controlled_type_state(runtime, &doc, &action, None);
                assert!(
                    runtime.surfaces.is_empty(),
                    "no retained native owner view exists"
                );
                assert!(
                    runtime
                        .measurement_personal_input_request(12_002, &mut ledger, window)
                        .is_none(),
                    "cached listener cannot authorize an absent owner view"
                );
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_review_deadline_then_exact_arm_callback_drains_only_on_close(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, cx| {
                let binding = DocumentBinding { generation: "fix1".into(), view_id: "v".into(), navigation_epoch: 1, account_generation: 0, origin: "https://muse.ai".into() };
                runtime.measurement_action.active = Some(action.clone()); runtime.measurement_action.step = Some(MeasurementPersonalStep::PollListener);
                runtime.measurement_pending = Some(MeasurementPersonalPending { id: "measurement-personal-1".into(), binding, action_id: action.id.clone(), input_serial: 1, callback_serial: 1, purpose: MeasurementPersonalProbePurpose::Arm, paint_serial: Some(10) });
                runtime.callback_views.insert("measurement-personal-1".into(), ("v".into(), Instant::now()));
                let observation = controlled_personal_observation(&ledger, 6);
                assert!(runtime.measurement_personal_poll_fixture(200_000, &mut ledger, observation, window, cx).is_err());
                assert!(runtime.measurement_pending.is_some(), "deadline does not retire an outstanding callback");
                runtime.close(SurfaceClose::Begin { request_id: "close-1".into() }, cx);
                let raw = json!({"actionId":action.id,"viewId":"v","epoch":1,"accountGeneration":0,"inputSerial":1,"sourceHash":"a".repeat(64)}).to_string();
                runtime.script_tx.try_send(ScriptCallback { id: "measurement-personal-1".into(), raw, lease: None }).ok().unwrap();
                runtime.poll_scripts();
                assert!(runtime.measurement_pending.is_none(), "settled exact callback is discarded after close without action proof");
                assert!(!runtime.callback_views.contains_key("measurement-personal-1"));
                assert!(runtime.measurement_value.is_none());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_final_navigation_joins_exact_source_and_paint_to_ledger(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        let action = ledger.due_action(10_002).unwrap().unwrap();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                runtime.measurement_action.active = Some(action.clone());
                runtime.measurement_action.step = Some(MeasurementPersonalStep::WaitSource);
                runtime.measurement_last_navigation = Some(action.index);
                runtime.measurement_navigation_settled = Some(action.index); // controlled settled command setup
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::ActionSource,
                    10,
                );
                let observation = controlled_personal_observation(&ledger, 5);
                assert!(runtime
                    .measurement_complete_navigation(
                        &action,
                        &doc,
                        &mut ledger,
                        10_002,
                        observation,
                        10
                    )
                    .unwrap());
                assert_eq!(ledger.snapshot().actions_completed, 6);
                assert!(runtime.measurement_value.is_none());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn owner_receipt_personal_actual_checked_callback_and_paint_reaches_same_ledger(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        let action = ledger.due_action(10_002).unwrap().unwrap();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                runtime.measurement_action.active = Some(action.clone());
                runtime.measurement_action.step = Some(MeasurementPersonalStep::WaitSource);
                runtime.measurement_last_navigation = Some(action.index);
                runtime.measurement_navigation_settled = Some(action.index); // controlled settled command setup
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::ActionSource,
                    10,
                );
                assert!(runtime
                    .measurement_complete_navigation_owned(
                        &action,
                        &doc,
                        &mut ledger,
                        10_002,
                        10
                    )
                    .unwrap());
                assert_eq!(ledger.snapshot().actions_completed, 6);
                let observed = ledger.latest_observation_fixture().expect("accepted source callback and paint create an observation");
                assert_eq!(observed.binding, ledger.binding());
                assert_eq!(observed.sequence, 5);
                assert!(!observed.unknown);
                assert_ne!(observed.receipt_sha256, "e".repeat(64), "caller synthetic digest was not accepted");
                assert!(crate::continuation_measurement_contract::valid_hash(&observed.receipt_sha256));
                assert_eq!(observed.observation_id, "owner-observation-5");
                let expected = br#"{"accountGeneration":0,"actionId":"mixed-edit-personal120-6","callbackId":"measurement-personal-77","callbackSerial":77,"domain":"musebench.measurement.owner-observation.v1","generation":"fix1","inputSerial":1,"kind":"personal-action","navigationEpoch":1,"origin":"https://muse.ai","ownerGeneration":"generation","ownerId":"owner","paintSerial":10,"phaseId":"phase","planSha256":"8de2edcccdda32722e6c0bfe42780b4f90c2015b861e0ac807c76c27920b7f9d","sequence":5,"sessionId":"20261109-0000-4000-8000-000000000001","sourceSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","target":"native","viewId":"bot-view"}"#;
                assert_eq!(ledger.latest_owned_receipt_bytes_fixture().as_deref(), Some(expected.as_slice()));
                assert_eq!(observed.receipt_sha256, "c3fb9f3ac2d2cb738d471fbc3efbb82dd21f99dbc887bbb06e0a9f88989f964a");
                assert!(runtime.measurement_value.is_none());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn owner_receipt_personal_pending_command_mints_nothing(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        let action = ledger.due_action(10_002).unwrap().unwrap();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                runtime.measurement_action.active = Some(action.clone());
                runtime.measurement_navigation_settled = Some(action.index);
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::ActionSource,
                    10,
                );
                runtime.pending.insert("later-ordinary-command".into(), 99);
                let before = ledger.snapshot().actions_completed;
                let result = runtime.measurement_complete_navigation_owned(
                    &action,
                    &doc,
                    &mut ledger,
                    10_002,
                    10,
                );
                assert!(matches!(result, Ok(false)), "unsettled ordinary command must remain pending"); assert!(ledger.latest_owned_receipt_bytes_fixture().is_none(), "pending poll cannot mint receipt bytes");
                assert_eq!(ledger.snapshot().actions_completed, before);
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_final_type_arms_ledger_before_exposing_input(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                runtime.measurement_action.active = Some(action.clone());
                runtime.measurement_action.step = Some(MeasurementPersonalStep::WaitSource);
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::ActionSource,
                    10,
                );
                let before = ledger.snapshot().event_count;
                assert!(runtime
                    .measurement_start_type(&action, &doc, &mut ledger, 12_002, 10)
                    .unwrap());
                assert_eq!(
                    ledger.snapshot().event_count,
                    before + 1,
                    "ledger arm precedes native input exposure"
                );
                assert!(
                    !runtime.measurement_input.as_ref().unwrap().listener_ready,
                    "listener callback not received"
                );
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_final_listener_exposes_only_exact_armed_request(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (_ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                let request = controlled_type_state(runtime, &doc, &action, None);
                runtime.measurement_input.as_mut().unwrap().listener_ready = false;
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::Arm,
                    10,
                );
                assert!(runtime.measurement_accept_type_listener(&doc, 10).unwrap());
                let input = runtime.measurement_input.as_ref().unwrap();
                assert!(input.listener_ready);
                let (exposed, text) = (input.request.clone(), input.expected.clone());
                assert_eq!(exposed.action_id, request.action_id);
                assert_eq!(exposed.input_serial, request.input_serial);
                assert_eq!(text, action.operation.input_text().unwrap());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_final_unarmed_or_unfocused_listener_never_exposes_request(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (_ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                controlled_type_state(runtime, &doc, &action, None);
                runtime.measurement_input.as_mut().unwrap().listener_ready = false;
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::Arm,
                    10,
                );
                runtime.measurement_value.as_mut().unwrap().value["listenerArmed"] = json!(false);
                assert!(!runtime.measurement_accept_type_listener(&doc, 10).unwrap());
                assert!(!runtime.measurement_input.as_ref().unwrap().listener_ready);
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn owner_receipt_personal_l1_l2_uses_distinct_accepted_callback_paints(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) = personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                let request = controlled_type_state(runtime, &doc, &action, None);
                runtime.measurement_input.as_mut().unwrap().input_issued = true;
                ledger.arm_input(12_002, request).unwrap();
                controlled_personal_completion(runtime, &mut doc, &action, MeasurementPersonalProbePurpose::InputL1, 11);
                assert!(runtime.measurement_admit_type_l1_owned(&doc, &mut ledger, 12_003, 11).unwrap());
                let l1 = ledger.latest_observation_fixture().expect("L1 observation from trusted callback and paint");
                assert_eq!(l1.sequence, 6);
                assert_eq!(l1.observation_id, "owner-observation-6");
        let expected = br#"{"accountGeneration":0,"actionId":"mixed-edit-personal120-7","callbackId":"measurement-personal-77","callbackSerial":77,"contentSha256":"3e77a1f92d8c3c9490c152089ae162326fa797ca98f96ce8c47f89410d4aa652","domain":"musebench.measurement.owner-observation.v1","generation":"fix1","inputSerial":1,"kind":"personal-input","navigationEpoch":1,"origin":"https://muse.ai","ownerGeneration":"generation","ownerId":"owner","paintSerial":11,"phaseId":"phase","planSha256":"8de2edcccdda32722e6c0bfe42780b4f90c2015b861e0ac807c76c27920b7f9d","sequence":6,"sessionId":"20261109-0000-4000-8000-000000000001","sourceSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","target":"native","viewId":"bot-view"}"#;
        assert_eq!(ledger.latest_owned_receipt_bytes_fixture().as_deref(), Some(expected.as_slice()));
        assert_eq!(l1.receipt_sha256, "ab8a0cbf388e8ce6c73da51d4c1345b76b89359dfa632e84f3391d4df435899e");

                assert_eq!(runtime.measurement_input.as_ref().unwrap().l1, Some(11));
                controlled_personal_completion(runtime, &mut doc, &action, MeasurementPersonalProbePurpose::InputL2, 12);
                assert!(runtime.measurement_admit_type_l2_owned(&doc, &mut ledger, 12_004, 12).unwrap());
                let l2 = ledger.latest_observation_fixture().expect("L2 observation from later callback and paint");
                assert_eq!(l2.sequence, 7);
                assert_eq!(l2.observation_id, "owner-observation-7");
        let expected = br#"{"accountGeneration":0,"actionId":"mixed-edit-personal120-7","callbackId":"measurement-personal-78","callbackSerial":78,"contentSha256":"3e77a1f92d8c3c9490c152089ae162326fa797ca98f96ce8c47f89410d4aa652","domain":"musebench.measurement.owner-observation.v1","generation":"fix1","inputObservationId":"owner-observation-6","inputObservationSequence":6,"inputSerial":1,"kind":"personal-input-completion","navigationEpoch":1,"origin":"https://muse.ai","ownerGeneration":"generation","ownerId":"owner","paintSerial":12,"phaseId":"phase","planSha256":"8de2edcccdda32722e6c0bfe42780b4f90c2015b861e0ac807c76c27920b7f9d","sequence":7,"sessionId":"20261109-0000-4000-8000-000000000001","sourceSha256":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","target":"native","viewId":"bot-view"}"#;
        assert_eq!(ledger.latest_owned_receipt_bytes_fixture().as_deref(), Some(expected.as_slice()));
        assert_eq!(l2.receipt_sha256, "d8282d5ebc836e8a58d923b8096fee0d2a445f6e22bc59d0587dbd5b6556552d");

                assert_ne!(l1.receipt_sha256, l2.receipt_sha256);
                assert_ne!(l1.receipt_sha256, "e".repeat(64));
                assert_ne!(l2.receipt_sha256, "e".repeat(64));
                assert_eq!(ledger.snapshot().actions_completed, 7);
                assert!(runtime.measurement_input.is_none());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_final_l1_accepts_only_matching_trusted_handler_at_new_paint(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                let request = controlled_type_state(runtime, &doc, &action, None);
                runtime.measurement_input.as_mut().unwrap().input_issued = true;
                ledger.arm_input(12_002, request).unwrap();
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::InputL1,
                    11,
                );
                let before = ledger.snapshot().event_count;
                let observation = controlled_personal_observation(&ledger, 6);
                assert!(runtime
                    .measurement_admit_type_l1(&doc, &mut ledger, 12_003, observation, 11)
                    .unwrap());
                assert_eq!(ledger.snapshot().event_count, before + 1);
                assert_eq!(runtime.measurement_input.as_ref().unwrap().l1, Some(11));
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_final_wrong_handler_text_never_advances_ledger(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                let request = controlled_type_state(runtime, &doc, &action, None);
                runtime.measurement_input.as_mut().unwrap().input_issued = true;
                ledger.arm_input(12_002, request).unwrap();
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::InputL1,
                    11,
                );
                runtime.measurement_value.as_mut().unwrap().value["update"]["text"] =
                    json!("wrong");
                let before = ledger.snapshot().event_count;
                let observation = controlled_personal_observation(&ledger, 6);
                assert!(runtime
                    .measurement_admit_type_l1(&doc, &mut ledger, 12_003, observation, 11)
                    .is_err());
                assert_eq!(ledger.snapshot().event_count, before);
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_final_superseded_l1_query_never_admits_input(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                let request = controlled_type_state(runtime, &doc, &action, None);
                runtime.measurement_input.as_mut().unwrap().input_issued = true;
                ledger.arm_input(12_002, request).unwrap();
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::InputL1,
                    11,
                );
                let before = ledger.snapshot().event_count;
                let observation = controlled_personal_observation(&ledger, 6);
                assert!(
                    !runtime
                        .measurement_admit_type_l1(&doc, &mut ledger, 12_003, observation, 12)
                        .unwrap(),
                    "later paint requires a fresh query"
                );
                assert_eq!(ledger.snapshot().event_count, before);
                assert_eq!(runtime.measurement_input.as_ref().unwrap().l1, None);
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn owner_receipt_personal_superseded_paint_cannot_mint_input(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                let request = controlled_type_state(runtime, &doc, &action, None);
                runtime.measurement_input.as_mut().unwrap().input_issued = true;
                ledger.arm_input(12_002, request).unwrap();
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::InputL1,
                    11,
                );
                let before = ledger.snapshot().event_count;
                assert!(
                    !runtime
                        .measurement_admit_type_l1_owned(&doc, &mut ledger, 12_003, 12)
                        .unwrap(),
                    "later paint requires a fresh query"
                );
                assert_eq!(ledger.snapshot().event_count, before);
                assert!(ledger.latest_owned_receipt_bytes_fixture().is_none(), "superseded paint cannot mint input evidence");
                assert_eq!(runtime.measurement_input.as_ref().unwrap().l1, None);
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_final_l2_completes_only_after_distinct_accepted_l1(cx: &mut TestAppContext) {
        use crate::continuation_measurement_ledger::InputReceipt;
        use sha2::Digest;
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, action) = super::tests::personal_type_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                let request = controlled_type_state(runtime, &doc, &action, Some(11));
                runtime.measurement_input.as_mut().unwrap().input_issued = true;
                ledger.arm_input(12_002, request.clone()).unwrap();
                let input_observation = controlled_personal_observation(&ledger, 6);
                ledger
                    .admit_input(
                        12_003,
                        InputReceipt {
                            observation: input_observation,
                            action_id: action.id.clone(),
                            view: request.view.clone(),
                            source_id: request.source_id.clone(),
                            revision: 0,
                            input_serial: 1,
                            content_sha256: format!(
                                "{:x}",
                                sha2::Sha256::digest(
                                    action.operation.input_text().unwrap().as_bytes()
                                )
                            ),
                            layout_epoch: 11,
                            handler_observed: true,
                            visible: true,
                            focused: true,
                            editable: true,
                        },
                    )
                    .unwrap();
                controlled_personal_completion(
                    runtime,
                    &mut doc,
                    &action,
                    MeasurementPersonalProbePurpose::InputL2,
                    12,
                );
                let observation = controlled_personal_observation(&ledger, 7);
                assert!(runtime
                    .measurement_admit_type_l2(&doc, &mut ledger, 12_004, observation, 12)
                    .unwrap());
                assert_eq!(ledger.snapshot().actions_completed, 7);
                assert!(runtime.measurement_value.is_none());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_owner_callback_exact_preparation_is_received_and_consumed_once(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                let binding = doc.binding("fix1", 0); let hash = "a".repeat(64);
                let hashes = BTreeMap::from([("bot".into(), hash.clone()), ("ideas".into(), "b".repeat(64)), ("chat".into(), "c".repeat(64))]);
                runtime.measurement_fixture_hashes = Some(hashes.clone());
                runtime.measurement_preparation.pending = Some(("bot".into(), "measurement-personal-1".into()));
                runtime.measurement_pending = Some(MeasurementPersonalPending { id: "measurement-personal-1".into(), binding: binding.clone(), action_id: "personal-prepare-1".into(), input_serial: 1, callback_serial: 1, purpose: MeasurementPersonalProbePurpose::Preparation, paint_serial: None });
                runtime.callback_views.insert("measurement-personal-1".into(), ("bot-view".into(), Instant::now()));
                let raw = json!({"actionId":"personal-prepare-1","viewId":"bot-view","epoch":1,"accountGeneration":0,"inputSerial":1,"sourceHash":hash}).to_string();
                runtime.script_tx.try_send(ScriptCallback { id: "measurement-personal-1".into(), raw, lease: None }).ok().unwrap();
                runtime.measurement_poll_controlled_source(&mut doc).unwrap();
                assert!(!runtime.service.failed()); assert!(runtime.measurement_pending.is_none()); assert!(runtime.callback_views.is_empty());
                assert!(doc.measurement_source_ready(&binding, &hash));
                assert!(measurement_take_preparation(&mut runtime.measurement_value, "measurement-personal-1", &doc, ("fix1", 0), &hashes).unwrap());
                assert!(!measurement_take_preparation(&mut runtime.measurement_value, "measurement-personal-1", &doc, ("fix1", 0), &hashes).unwrap());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_owner_callback_foreign_keeps_original_owner_fenced(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let mut doc = super::tests::personal_measurement_document("bot-view", "bot");
                let binding = doc.binding("fix1", 0);
                runtime.measurement_fixture_hashes = Some(BTreeMap::from([
                    ("bot".into(), "a".repeat(64)),
                    ("ideas".into(), "b".repeat(64)),
                    ("chat".into(), "c".repeat(64)),
                ]));
                runtime.measurement_preparation.pending =
                    Some(("bot".into(), "measurement-personal-1".into()));
                runtime.measurement_pending = Some(MeasurementPersonalPending {
                    id: "measurement-personal-1".into(),
                    binding,
                    action_id: "personal-prepare-1".into(),
                    input_serial: 1,
                    callback_serial: 1,
                    purpose: MeasurementPersonalProbePurpose::Preparation,
                    paint_serial: None,
                });
                runtime.callback_views.insert(
                    "measurement-personal-1".into(),
                    ("bot-view".into(), Instant::now()),
                );
                runtime
                    .script_tx
                    .try_send(ScriptCallback {
                        id: "measurement-personal-foreign".into(),
                        raw: "{}".into(),
                        lease: None,
                    })
                    .ok()
                    .unwrap();
                runtime
                    .measurement_poll_controlled_source(&mut doc)
                    .unwrap();
                assert!(runtime.service.failed());
                assert!(runtime.measurement_pending.is_some());
                assert!(runtime
                    .callback_views
                    .contains_key("measurement-personal-1"));
                assert!(runtime.measurement_value.is_none());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_preparation_quiescence_tracks_real_fixture_and_command_settlement(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, cx| {
                runtime.initial_navigation = false; runtime.last_poll = Instant::now();
                let fixture = endpoint.try_recv().unwrap().value;
                assert!(!runtime.measurement_preparation_quiescent(), "fixture response is still outstanding");
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":fixture["requestId"],"method":"fixture","result":{"origins":{"https://muse.ai":"http://127.0.0.1:41001","https://www.meta.ai":"http://127.0.0.1:41002","https://auth.meta.com":"http://127.0.0.1:41003"}}})).unwrap();
                runtime.tick(window, cx);
                assert!(runtime.measurement_preparation_quiescent());
                let ticket = runtime.service.submit("snapshot", json!({})).unwrap(); runtime.track(ticket.clone());
                let request = endpoint.try_recv().unwrap().value; assert_eq!(request["requestId"], ticket);
                assert!(!runtime.measurement_preparation_quiescent(), "generic service work is outstanding");
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":ticket,"method":"snapshot","result":{"generation":"fix1","windowId":"continuation-fixture","accountGeneration":0,"destination":"bot"}})).unwrap();
                runtime.last_poll = Instant::now(); runtime.tick(window, cx); assert!(runtime.measurement_preparation_quiescent());
                runtime.callback_views.insert("outstanding-callback".into(), ("view".into(), Instant::now()));
                assert!(!runtime.measurement_preparation_quiescent(), "an owned callback is outstanding");
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_preparation_entry_waits_and_late_unready_action_fails(
        cx: &mut TestAppContext,
    ) {
        use crate::continuation_measurement_ledger::Observation;
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, cx| {
                let observation = Observation {
                    binding: ledger.binding(),
                    observation_id: "startup-observation".into(),
                    sequence: 5,
                    unknown: false,
                    receipt_sha256: "e".repeat(64),
                };
                assert!(
                    !runtime.measurement_prepare_source_step().unwrap(),
                    "unprepared entry must wait"
                );
                assert!(
                    runtime
                        .measurement_personal_poll_fixture(10_002, &mut ledger, observation, window, cx)
                        .is_err(),
                    "post-origin preparation cannot bootstrap"
                );
                assert!(
                    runtime.measurement_action.active.is_none(),
                    "unready action must not be retained"
                );
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_late_phase_keeps_unsettled_preparation_callback_fenced(
        cx: &mut TestAppContext,
    ) {
        use crate::continuation_measurement_ledger::Observation;
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, cx| {
                let binding = DocumentBinding {
                    generation: "fix1".into(),
                    view_id: "v".into(),
                    navigation_epoch: 1,
                    account_generation: 0,
                    origin: "https://muse.ai".into(),
                };
                runtime.measurement_pending = Some(MeasurementPersonalPending {
                    id: "measurement-personal-1".into(),
                    binding,
                    action_id: "personal-prepare-1".into(),
                    input_serial: 1,
                    callback_serial: 1,
                    purpose: MeasurementPersonalProbePurpose::Preparation,
                    paint_serial: None,
                });
                runtime.measurement_preparation.pending =
                    Some(("bot".into(), "measurement-personal-1".into()));
                runtime.callback_views.insert(
                    "measurement-personal-1".into(),
                    ("v".into(), Instant::now()),
                );
                let observation = Observation {
                    binding: ledger.binding(),
                    observation_id: "late-prep-observation".into(),
                    sequence: 5,
                    unknown: false,
                    receipt_sha256: "e".repeat(64),
                };
                assert!(runtime
                    .measurement_personal_poll_fixture(10_002, &mut ledger, observation, window, cx)
                    .is_err());
                assert!(runtime.service.failed());
                assert!(runtime.measurement_preparation.failed);
                assert!(runtime.measurement_pending.is_some());
                assert!(runtime
                    .callback_views
                    .contains_key("measurement-personal-1"));
                assert!(runtime.measurement_action.active.is_none());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_preparation_owner_waits_unprepared_and_fences_unknown(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                assert!(!runtime.measurement_prepare_source_step().unwrap());
                assert!(runtime.measurement_pending.is_none());
                assert!(!runtime.measurement_personal_ready());
                runtime.service.mark_unknown();
                assert!(runtime.measurement_prepare_source_step().is_err());
                assert!(runtime.measurement_pending.is_none());
                assert!(!runtime.measurement_personal_ready());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_owner_poll_rejects_unprepared_due_action(cx: &mut TestAppContext) {
        use crate::continuation_measurement_ledger::Observation;
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let mut ledger = super::tests::personal_canonical_fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, cx| {
                let observation = Observation {
                    binding: ledger.binding(),
                    observation_id: "pending-observation".into(),
                    sequence: 5,
                    unknown: false,
                    receipt_sha256: "e".repeat(64),
                };
                assert!(runtime
                    .measurement_personal_poll_fixture(10_002, &mut ledger, observation, window, cx)
                    .is_err());
                assert_eq!(ledger.snapshot().actions_completed, 5);
                assert!(runtime.measurement_pending.is_none());
                assert!(!runtime.service.failed());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_owner_poll_does_not_claim_editor_action(cx: &mut TestAppContext) {
        use crate::continuation_measurement_ledger::Observation;
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (mut ledger, _, _) = crate::work_destination::receipt_tests::fixture();
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, cx| {
                let observation = Observation {
                    binding: ledger.binding(),
                    observation_id: "idle-observation".into(),
                    sequence: 3,
                    unknown: false,
                    receipt_sha256: "e".repeat(64),
                };
                assert!(!runtime
                    .measurement_personal_poll_fixture(2, &mut ledger, observation, window, cx)
                    .unwrap());
                assert_eq!(ledger.snapshot().actions_completed, 0);
                assert!(!runtime.service.failed());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_actual_owner_foreign_callback_fences_original_pending(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let binding = DocumentBinding {
                    generation: "fix1".into(),
                    view_id: "v".into(),
                    navigation_epoch: 1,
                    account_generation: 0,
                    origin: "https://muse.ai".into(),
                };
                runtime.measurement_pending = Some(MeasurementPersonalPending {
                    id: "measurement-personal-1".into(),
                    binding,
                    action_id: "action-1".into(),
                    input_serial: 1,
                    callback_serial: 1,
                    purpose: MeasurementPersonalProbePurpose::Preparation,
                    paint_serial: None,
                });
                runtime.callback_views.insert(
                    "measurement-personal-1".into(),
                    ("v".into(), Instant::now()),
                );
                runtime
                    .script_tx
                    .try_send(ScriptCallback {
                        id: "measurement-personal-foreign".into(),
                        raw: "{}".into(),
                        lease: None,
                    })
                    .ok()
                    .unwrap();
                runtime.poll_scripts();
                assert!(
                    runtime.service.failed(),
                    "foreign callback must latch unknown"
                );
                assert!(
                    runtime.measurement_pending.is_some(),
                    "original pending owner must remain retained"
                );
                assert!(runtime
                    .callback_views
                    .contains_key("measurement-personal-1"));
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_close_drains_exact_settled_callback_without_proof(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx));
            view.update(cx, |runtime, cx| {
                let binding = DocumentBinding { generation: "fix1".into(), view_id: "v".into(), navigation_epoch: 1, account_generation: 0, origin: "https://muse.ai".into() };
                runtime.measurement_pending = Some(MeasurementPersonalPending { id: "measurement-personal-1".into(), binding, action_id: "action-1".into(), input_serial: 1, callback_serial: 1, purpose: MeasurementPersonalProbePurpose::Preparation, paint_serial: None });
                runtime.callback_views.insert("measurement-personal-1".into(), ("v".into(), Instant::now()));
                assert!(runtime.close(SurfaceClose::Begin { request_id: "close-1".into() }, cx).is_none());
                assert!(runtime.measurement_pending.is_some());
                assert!(runtime.callback_views.contains_key("measurement-personal-1"));
                let raw = json!({"actionId":"action-1","viewId":"v","epoch":1,"accountGeneration":0,"inputSerial":1,"sourceHash":"a".repeat(64)}).to_string();
                runtime.script_tx.try_send(ScriptCallback { id: "measurement-personal-1".into(), raw, lease: None }).ok().unwrap();
                runtime.poll_scripts();
                assert!(!runtime.service.failed(), "known settled callback must not become unknown merely because close began");
                assert!(runtime.measurement_pending.is_none());
                assert!(!runtime.callback_views.contains_key("measurement-personal-1"));
                assert!(runtime.measurement_value.is_none(), "close drain cannot create proof");
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_close_retires_known_unconsumed_completion_without_proof(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, cx| {
                let binding = DocumentBinding {
                    generation: "fix1".into(),
                    view_id: "v".into(),
                    navigation_epoch: 1,
                    account_generation: 0,
                    origin: "https://muse.ai".into(),
                };
                let pending = MeasurementPersonalPending {
                    id: "measurement-personal-1".into(),
                    binding,
                    action_id: "action-1".into(),
                    input_serial: 1,
                    callback_serial: 1,
                    purpose: MeasurementPersonalProbePurpose::Preparation,
                    paint_serial: None,
                };
                runtime.measurement_value = Some(MeasurementPersonalCompletion {
                    pending,
                    value: json!({"actionId":"action-1"}),
                });
                assert!(runtime
                    .close(
                        SurfaceClose::Begin {
                            request_id: "close-1".into()
                        },
                        cx
                    )
                    .is_none());
                assert!(
                    runtime.measurement_value.is_none(),
                    "close must retire a known unconsumed completion without admitting it"
                );
                assert!(!runtime.service.failed());
                assert!(runtime.measurement_pending.is_none());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_close_foreign_callback_keeps_pending_unknown(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, cx| {
                let binding = DocumentBinding {
                    generation: "fix1".into(),
                    view_id: "v".into(),
                    navigation_epoch: 1,
                    account_generation: 0,
                    origin: "https://muse.ai".into(),
                };
                runtime.measurement_pending = Some(MeasurementPersonalPending {
                    id: "measurement-personal-1".into(),
                    binding,
                    action_id: "action-1".into(),
                    input_serial: 1,
                    callback_serial: 1,
                    purpose: MeasurementPersonalProbePurpose::Preparation,
                    paint_serial: None,
                });
                runtime.callback_views.insert(
                    "measurement-personal-1".into(),
                    ("v".into(), Instant::now()),
                );
                runtime.close(
                    SurfaceClose::Begin {
                        request_id: "close-1".into(),
                    },
                    cx,
                );
                runtime
                    .script_tx
                    .try_send(ScriptCallback {
                        id: "measurement-personal-foreign".into(),
                        raw: "{}".into(),
                        lease: None,
                    })
                    .ok()
                    .unwrap();
                runtime.poll_scripts();
                assert!(runtime.service.failed());
                assert!(runtime.measurement_pending.is_some());
                assert!(runtime
                    .callback_views
                    .contains_key("measurement-personal-1"));
                assert!(runtime.measurement_value.is_none());
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn mixed_personal_actual_owner_account_change_fences_late_callback(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let (service, _endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        cx.add_window_view(|window, cx| {
            let view = cx.new(|cx| {
                PersonalRuntime::new(profile, service, "continuation-fixture".into(), window, cx)
            });
            view.update(cx, |runtime, _| {
                let binding = DocumentBinding {
                    generation: "fix1".into(),
                    view_id: "v".into(),
                    navigation_epoch: 1,
                    account_generation: 0,
                    origin: "https://muse.ai".into(),
                };
                runtime.measurement_pending = Some(MeasurementPersonalPending {
                    id: "measurement-personal-1".into(),
                    binding,
                    action_id: "action-1".into(),
                    input_serial: 1,
                    callback_serial: 1,
                    purpose: MeasurementPersonalProbePurpose::Preparation,
                    paint_serial: None,
                });
                runtime.callback_views.insert(
                    "measurement-personal-1".into(),
                    ("v".into(), Instant::now()),
                );
                runtime.account.set(1);
                runtime
                    .script_tx
                    .try_send(ScriptCallback {
                        id: "measurement-personal-1".into(),
                        raw: "{}".into(),
                        lease: None,
                    })
                    .ok()
                    .unwrap();
                runtime.poll_scripts();
                assert!(
                    runtime.service.failed(),
                    "late account callback must latch unknown"
                );
                assert!(
                    runtime.measurement_pending.is_some(),
                    "failed action must not be relabeled as success"
                );
            });
            Root::new(view, window, cx)
        });
    }
    #[gpui_kit::test]
    fn delayed_preparation_preserves_initial_visible_bounds_and_early_action(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let profile = profile();
        let storage =
            PreparedStorage::prepare(&profile.data_dir, "musebench-personal-muse").unwrap();
        let (service, endpoint) =
            personal_service::channel_with_budget("fix1".into(), SharedBudget::new());
        let (prepared_tx, prepared_rx) = sync_channel(1);
        cx.add_window_view(|window,cx| {
            let view=cx.new(|cx|PersonalRuntime::new(profile,service,"continuation-fixture".into(),window,cx));
            view.update(cx,|runtime,cx| {
                runtime.prepared=prepared_rx;
                runtime.set_visible(true,cx);
                {let mut controls=runtime.controls.borrow_mut();controls.bounds=Some(PersonalBounds{x:12.,y:30.,width:640.,height:480.});controls.serial+=1;controls.queue.push_back(json!({"type":"navigate","destination":"ideas"}));}
                let request=endpoint.try_recv().unwrap().value;
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":request["requestId"],"method":"fixture","result":{"origins":{"https://muse.ai":"http://127.0.0.1:41001","https://www.meta.ai":"http://127.0.0.1:41002","https://auth.meta.com":"http://127.0.0.1:41003"}}})).unwrap();
                for _ in 0..3 {runtime.tick(window,cx);}
                assert_eq!(runtime.controls.borrow().queue.len(),1,"early action must remain queued until preparation");
                assert!(runtime.controls.borrow().serial>0,"initial layout remains dirty without resize");
                assert!(prepared_tx.send(Ok(storage)).is_ok());runtime.tick(window,cx);
                let mut commands=Vec::new();while let Some(frame)=endpoint.try_recv(){if frame.value["method"]=="command"{commands.push(frame.value["params"]["input"].clone());}}
                assert!(commands.iter().any(|input|input["type"]=="layout"&&input["visible"]==true&&input["bounds"]["width"]==640.));
                assert!(commands.iter().any(|input|input["type"]=="navigate"&&input["destination"]=="ideas"));
            });
            Root::new(view,window,cx)
        });
    }
    #[gpui_kit::test]
    fn stale_native_callback_keeps_full_allowance_until_terminal_consumption(
        cx: &mut TestAppContext,
    ) {
        cx.update(gpui_kit::init);
        let budget = SharedBudget::new();
        let (service, endpoint) =
            personal_service::channel_with_budget("fix1".into(), budget.clone());
        let profile = profile();
        cx.add_window_view(|window,cx| {
            let view=cx.new(|cx|PersonalRuntime::new(profile,service,"continuation-fixture".into(),window,cx));
            view.update(cx,|runtime,cx| {
                let fixture=endpoint.try_recv().unwrap().value;
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":fixture["requestId"],"method":"fixture","result":{}})).unwrap();
                runtime.service.poll(fixture["requestId"].as_str().unwrap()).unwrap().unwrap();runtime.fixture_ticket=None;
                let binding=DocumentBinding{generation:"fix1".into(),view_id:"v".into(),navigation_epoch:1,account_generation:0,origin:"https://www.meta.ai".into()};
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.view.request","requestId":"personal-view-held","method":"catalog","params":{"operation":"auth.read","args":[],"binding":binding}})).unwrap();
                let mut request=runtime.service.try_view().unwrap();request.reserve_work_bytes(3*1024*1024).unwrap();
                let lease=request.callback_lease();runtime.callback_views.insert("personal-view-held".into(),("v".into(),Instant::now()));
                runtime.scripts.insert("personal-view-held".into(),ScriptJob{request,binding,key:"held".into(),started:Instant::now(),polling:true});
                // No current document means a navigation/close has revoked this job.
                runtime.poll_scripts();drop(endpoint.try_recv().unwrap());
                assert_eq!(budget.snapshot(),(1,3*1024*1024),"stale reply must not release the outstanding callback allowance");

                assert_eq!(runtime.callback_views.len(),1);
                let close=runtime.service.submit("close",json!({})).unwrap();drop(endpoint.try_recv().unwrap());
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.native.response","domain":"personal","requestId":close,"method":"close","result":{"persisted":true,"dirty":false,"confirmed":true,"unknown":false}})).unwrap();
                runtime.service.poll(&close).unwrap().unwrap();assert!(!endpoint.is_retired());
                endpoint.accept(json!({"protocol":2,"generation":"fix1","kind":"personal.view.request","requestId":"personal-view-flush","method":"flush","params":{"viewId":"v"}})).unwrap();
                runtime.dispatch_view(runtime.service.try_view().unwrap(),window,cx);
                assert_eq!(runtime.flushes.len(),1,"flush must wait for revoked native callback");assert!(endpoint.try_recv().is_none());
                runtime.script_tx.try_send(ScriptCallback{id:"personal-view-held".into(),raw:"{\\\"done\\\":true}".into(),lease:Some(lease)}).ok().unwrap();
                assert!(budget.snapshot().1>=3*1024*1024,"queued terminal bytes remain reserved");assert!(!endpoint.is_retired());
                runtime.poll_scripts();assert!(runtime.callback_views.is_empty());assert!(!endpoint.is_retired());
                runtime.tick(window,cx);assert!(runtime.flushes.is_empty());
                let flushed=endpoint.try_recv().unwrap();assert_eq!(flushed.value["method"],"flush");assert_eq!(flushed.value["result"]["persisted"],true);drop(flushed);
                assert_eq!(budget.snapshot(),(0,0));assert!(endpoint.is_retired());

            });
            Root::new(view,window,cx)
        });
    }
}
