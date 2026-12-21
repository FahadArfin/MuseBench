//! A frozen local project preview with per-page script consent. Only files verified against
//! the selected task's recorded revision enter the in-memory response table.
use super::*;
use musebench_platform::ordinary_profile::{
    OrdinaryProfile, OrdinaryProjectDocuments, SavedPreviewSnapshot,
};
use std::{
    collections::BTreeSet,
    fs::File,
    io::Read,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use webview2_com::{
    ProcessFailedEventHandler, SourceChangedEventHandler, WebResourceResponseReceivedEventHandler,
};

#[path = "retained_project_stream.rs"]
mod body_stream;
#[path = "retained_project_css.rs"]
mod css;
#[path = "retained_project_preview_manifest.rs"]
mod manifest;
#[path = "retained_project_modules.rs"]
mod modules;

const CHANGED: &str =
    "The saved project or its files changed. Reload the preview to check the current revision.";
const MISSING: &str =
    "A required file is missing, unavailable or different from the saved revision.";
const STORAGE: &str = "Private preview storage is unavailable.";
const LIMIT: &str = "Choose a page under 2 MiB with at most 16 MiB of local assets.";
fn project_policy(plan: &manifest::Plan, origin: &str) -> String {
    let (scripts, sandbox) = if plan.script_count == 0 {
        ("'none'".into(), "sandbox")
    } else {
        (
            std::iter::once(origin)
                .chain(plan.hashes.iter().map(String::as_str))
                .collect::<Vec<_>>()
                .join(" "),
            "sandbox allow-scripts",
        )
    };
    format!(
        "default-src 'none'; script-src {scripts}; script-src-attr 'none'; style-src 'unsafe-inline' {origin}; img-src {origin}; font-src {origin}; connect-src 'none'; frame-src 'none'; child-src 'none'; worker-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; {sandbox}"
    )
}
pub(crate) struct ScriptReview {
    pub(crate) scripts: Vec<String>,
    pub(crate) inline: usize,
    pub(crate) revision: String,
    pub(crate) page: String,
    pub(crate) until: Instant,
}

struct Response {
    bytes: Arc<[u8]>,
    consumed: Arc<std::sync::atomic::AtomicU64>,
    marker: String,
    headers: String,
}
impl Response {
    fn new(token: &str, path: &str, mime: &str, bytes: Vec<u8>, policy: &str) -> Self {
        let marker = format!(
            "{token}-{:x}-{:x}",
            Sha256::digest(path.as_bytes()),
            Sha256::digest(&bytes)
        );
        let headers = format!(
            "Content-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nContent-Security-Policy: {policy}\r\nX-Content-Type-Options: nosniff\r\nX-DNS-Prefetch-Control: off\r\nReferrer-Policy: no-referrer\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Expose-Headers: X-MuseBench-Preview-Run\r\nX-MuseBench-Preview-Run: {marker}\r\n",
            bytes.len(),
        );
        Self {
            bytes: bytes.into(),
            consumed: Arc::default(),
            marker,
            headers,
        }
    }
}

#[derive(Default)]
struct Evidence {
    navigation: Option<u64>,
    completed: bool,
    sent: BTreeSet<String>,
    received: BTreeSet<String>,
    witness: Option<Arc<AtomicBool>>,
}
impl Evidence {
    fn invalidate(&mut self) {
        if let Some(active) = self.witness.take() {
            active.store(false, Ordering::Release);
        }
    }

    fn source_changed(&mut self, expected: &str, actual: &str, new_document: bool) -> bool {
        self.invalidate();
        if new_document {
            return !self.completed && self.navigation.is_some() && expected == actual;
        }
        // A fragment scroll can retain the exact served document. The next
        // placed-surface poll may mint a new witness, never reuse the old one.
        self.completed && actual.split('#').next() == Some(expected)
    }

    fn witness(&mut self, navigation: u64, expected: usize) -> Option<Arc<AtomicBool>> {
        if self.navigation != Some(navigation) || !self.completed || self.received.len() != expected
        {
            return None;
        }
        Some(
            self.witness
                .get_or_insert_with(|| Arc::new(AtomicBool::new(true)))
                .clone(),
        )
    }
}
// UI callbacks fail closed on contention. Revocation separately waits for
// the short in-memory evidence guard so an issued witness is invalidated.
fn available<T>(mutex: &Mutex<T>) -> Option<std::sync::MutexGuard<'_, T>> {
    mutex.try_lock().ok()
}

fn invalidate_evidence(mutex: &Mutex<Evidence>) {
    let mut evidence = mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    evidence.invalidate();
}

pub(crate) struct Run {
    folder: Mutex<OrdinaryProjectDocuments>,
    held: File,
    leaf: String,
    pub(super) base: String,
    url: String,
    responses: BTreeMap<String, Response>,
    request: Option<ScriptReview>,
    authorized: AtomicBool,
    live: Arc<AtomicBool>,
    evidence: Mutex<Evidence>,
}
impl Run {
    pub(crate) fn prepare(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        snapshot: &SavedPreviewSnapshot,
        relative: &str,
        deadline: Instant,
    ) -> Result<(PreviewSpec, Arc<Self>), &'static str> {
        let (folder, held) = OrdinaryProjectDocuments::open_preview_html(
            profile.clone(),
            project,
            task,
            relative,
            deadline,
        )
        .map_err(|_| CHANGED)?;
        let (parent, leaf) = relative.rsplit_once('/').unwrap_or(("", relative));
        let mut bytes = Vec::new();
        (&held)
            .take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| CHANGED)?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err(LIMIT);
        }
        if bytes.is_empty() || !snapshot.verify_html(relative, &bytes) {
            return Err(CHANGED);
        }
        let document = std::str::from_utf8(&bytes).map_err(|_| "The page must use UTF-8.")?;
        let mut random = [0u8; 24];
        getrandom::fill(&mut random).map_err(|_| STORAGE)?;
        let token = random
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let mut plan = manifest::inspect(document)?;
        let interactive = plan.script_count > 0;
        // Module fetches are CORS requests from an opaque sandbox origin.
        // Use a unique reserved HTTPS origin for the intercepted responses
        // so Chromium can issue ordinary module and stylesheet requests.
        // There is no server. The all-source filter responds to every request
        // with a denial or a byte-verified member of this one manifest.
        let origin = if interactive {
            format!("https://mb-{token}.invalid")
        } else {
            "musebench-files://file".to_owned()
        };
        let base = format!("{origin}/{token}");
        let url = format!("{base}/{}", html::percent_name(leaf));
        if preview_path(&url, &base).as_deref() != Some(leaf) {
            return Err(manifest::UNSUPPORTED);
        }
        let policy = project_policy(&plan, &origin);
        let mut queue: std::collections::VecDeque<_> = plan.entries.keys().cloned().collect();
        let mut responses = BTreeMap::new();
        let mut remaining = 16usize * 1024 * 1024;
        let mut scripts = Vec::new();
        let mut seen: BTreeSet<String> = plan.entries.keys().cloned().collect();
        while let Some(path) = queue.pop_front() {
            if Instant::now() >= deadline {
                return Err(MISSING);
            }
            let mime = plan.entries[&path];
            let bytes = folder
                .html_resource(&held, leaf, &path, deadline)
                .map_err(|_| MISSING)?;
            remaining = remaining.checked_sub(bytes.len()).ok_or(LIMIT)?;
            let full = if parent.is_empty() {
                path.clone()
            } else {
                format!("{parent}/{path}")
            };
            if bytes.is_empty() || !snapshot.verify_resource(&full, &bytes) {
                return Err(MISSING);
            }
            if matches!(mime, "text/css" | "text/javascript") {
                let text = std::str::from_utf8(&bytes).map_err(|_| manifest::UNSUPPORTED)?;
                let kind = if mime == "text/css" {
                    manifest::Source::CssAsset
                } else {
                    if !interactive {
                        return Err(manifest::UNSUPPORTED);
                    }
                    scripts.push(full);
                    manifest::Source::Script
                };
                let deps = plan
                    .extend(&path, text, kind)
                    .ok_or(manifest::UNSUPPORTED)?;
                for dep in deps {
                    if seen.insert(dep.clone()) {
                        queue.push_back(dep);
                    }
                }
            }
            responses.insert(
                path.clone(),
                Response::new(&token, &path, mime, bytes, &policy),
            );
        }
        if responses.contains_key(leaf) || Instant::now() >= deadline {
            return Err(MISSING);
        }
        responses.insert(
            leaf.to_owned(),
            Response::new(&token, leaf, "text/html; charset=utf-8", bytes, &policy),
        );
        let request = interactive.then(|| ScriptReview {
            scripts,
            inline: plan.hashes.len(),
            revision: snapshot.revision.clone(),
            page: relative.to_owned(),
            until: Instant::now() + Duration::from_secs(120),
        });
        profile.revalidate().map_err(|_| STORAGE)?;
        let data = std::fs::canonicalize(profile.data_dir()).map_err(|_| STORAGE)?;
        let storage = PreviewStorage::for_project(&data, deadline).map_err(|_| STORAGE)?;
        profile.revalidate().map_err(|_| STORAGE)?;
        let run = Arc::new(Self {
            folder: Mutex::new(folder),
            held,
            leaf: leaf.to_owned(),
            base,
            url: url.clone(),
            responses,
            request,
            authorized: AtomicBool::new(!interactive),
            live: Arc::new(AtomicBool::new(true)),
            evidence: Mutex::default(),
        });
        run.verify_location().map_err(|_| CHANGED)?;
        Ok((
            PreviewSpec {
                storage: Arc::new(storage),
                owner: PreviewOwner::Project(run.clone()),
                url,
                resources: BTreeMap::new(),
            },
            run,
        ))
    }

    pub(crate) fn script_review(&self) -> Option<&ScriptReview> {
        self.request
            .as_ref()
            .filter(|_| !self.authorized.load(Ordering::Acquire))
    }

    pub(crate) fn interactive(&self) -> bool {
        self.request.is_some()
    }

    // The caller supplies the selection captured by the consent button. Check
    // the current owner and complete project revision again before attaching
    // this single-use immutable response set to a new browser instance.
    pub(crate) fn approve_scripts(
        &self,
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: &str,
        prior: &SavedPreviewSnapshot,
        path: &str,
    ) -> Result<(), &'static str> {
        let request = self.script_review().ok_or(CHANGED)?;
        let deadline = request.until.min(Instant::now() + Duration::from_secs(20));
        if Instant::now() >= deadline
            || !self.live()
            || !prior.matches_owner(project, task)
            || request.revision != prior.revision
            || path != request.page
        {
            return Err(CHANGED);
        }
        let current =
            SavedPreviewSnapshot::inspect(profile, project, task, deadline).map_err(|_| CHANGED)?;
        if current.revision != request.revision || !current.matches_owner(project, task) {
            return Err(CHANGED);
        }
        // Recheck every response even if a workspace records the same revision.
        let prefix = path.rsplit_once('/').map(|pair| pair.0);
        for (name, entry) in &self.responses {
            let resource = prefix.map_or_else(|| name.clone(), |folder| format!("{folder}/{name}"));
            if !current.verify_resource(&resource, &entry.bytes) {
                return Err(CHANGED);
            }
        }
        if !self.live()
            || Instant::now() >= deadline
            || self
                .authorized
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return Err(CHANGED);
        }
        self.verify().map_err(|_| CHANGED)
    }
    pub(super) fn verify(&self) -> Result<(), Error> {
        if !self.authorized.load(Ordering::Acquire) {
            return Err(CHANGED.into());
        }
        self.verify_location()
    }
    fn verify_location(&self) -> Result<(), Error> {
        if !self.live() {
            return Err(CHANGED.into());
        }
        // Verification performs bounded filesystem checks. Never wait for
        // another verifier on the UI or WebView callback thread.
        available(&self.folder).ok_or(CHANGED)?
            .verify_html_file(
                &self.held,
                &self.leaf,
                Instant::now() + Duration::from_secs(2),
            )
            .map_err(|_| CHANGED.into())
    }

    pub(super) fn live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }

    pub(crate) fn revoke(&self) {
        self.live.store(false, Ordering::Release);
        // Revocation must invalidate an already issued witness even during
        // contention. Evidence guards contain only bounded in-memory work,
        // never COM calls, filesystem I/O or calls back into Run. No guard
        // holder can reenter revoke while retaining the guard.
        invalidate_evidence(&self.evidence);
    }

    /// The caller must have observed the placed, visible WebView's completed
    /// navigation ID. No later navigation can reactivate this witness.
    pub(crate) fn witness(&self, navigation: u64) -> Option<Arc<AtomicBool>> {
        let mut evidence = self.evidence.try_lock().ok()?;
        if !self.live() {
            return None;
        }
        if evidence.completed
            && evidence.navigation == Some(navigation)
            && evidence.received.contains(&self.leaf)
        {
            // Require the tagged main document. For requests whose response
            // event WebView2 omitted, require an actual full read from this
            // navigation's immutable stream. A mismatched event still revokes.
            for (path, response) in &self.responses {
                if evidence.sent.contains(path)
                    && !response.bytes.is_empty()
                    && response.consumed.load(Ordering::Acquire) == response.bytes.len() as u64
                {
                    evidence.received.insert(path.clone());
                }
            }
        }
        evidence.witness(navigation, self.responses.len())
    }

    pub(crate) fn response_counts(&self) -> (usize, usize) {
        let confirmed = self
            .evidence
            .try_lock()
            .map(|e| e.received.len())
            .unwrap_or_default();
        (confirmed, self.responses.len())
    }

    pub(crate) fn displayed(&self, navigation: u64) -> bool {
        self.live()
            && self.evidence.try_lock().is_ok_and(|e| {
                e.completed && e.navigation == Some(navigation) && e.received.contains(&self.leaf)
            })
    }

    pub(super) fn allow_navigation(&self, url: &str) -> bool {
        if url.split('#').next() != Some(self.url.as_str()) {
            self.revoke();
        }
        self.live()
    }

    fn path(&self, url: &str) -> Option<String> {
        if !self.live() || !self.authorized.load(Ordering::Acquire) || url.contains(['?', '#']) {
            return None;
        }
        let path = preview_path(url, &self.base)?;
        self.responses.contains_key(&path).then_some(path)
    }

    pub(super) unsafe fn respond(
        &self,
        environment: &ICoreWebView2Environment,
        args: &ICoreWebView2WebResourceRequestedEventArgs,
    ) -> windows::core::Result<()> {
        // WebView owns the environment and event arguments for this callback
        // on its UI apartment. Borrowed COM references do not escape. The
        // response stream owns cloned bytes and revocation state independently
        // of the callback and Run lifetime.
        // Start denied. A malformed request or failed COM operation can never
        // cause a fallback to the network.
        let denied = environment.CreateWebResourceResponse(
            None::<&IStream>,
            403,
            w!("Denied"),
            w!("Content-Type: text/plain\r\nCache-Control: no-store\r\n"),
        )?;
        args.SetResponse(&denied)?;
        let request = args.Request()?;
        let mut value = PWSTR::null();
        request.Uri(&mut value)?;
        let url = take_pwstr(value);
        let Some(path) = self.path(&url) else {
            // Chromium may ask for its default favicon without any authored link.
            if self
                .base
                .rsplit_once('/')
                .is_none_or(|(origin, _)| url != format!("{origin}/favicon.ico"))
            {
                self.revoke();
            }
            return Ok(());
        };
        request.Method(&mut value)?;
        let method = take_pwstr(value);
        let mut partial = windows::core::BOOL::default();
        request.Headers()?.Contains(w!("Range"), &mut partial)?;
        if method != "GET" || partial.as_bool() {
            self.revoke();
            return Ok(());
        }
        let resource = &self.responses[&path];
        let stream = body_stream::response(
            resource.bytes.clone(),
            self.live.clone(),
            resource.consumed.clone(),
        );
        let response = environment.CreateWebResourceResponse(
            &stream,
            200,
            w!("OK"),
            &HSTRING::from(&resource.headers),
        )?;
        args.SetResponse(&response)?;
        let recorded = self.evidence.try_lock().is_ok_and(|mut evidence| {
            if evidence.navigation.is_none() { return false; }
            evidence.sent.insert(path);
            true
        });
        if !recorded { self.revoke(); }
        Ok(())
    }

    pub(super) unsafe fn bind(
        self: &Arc<Self>,
        native: &ICoreWebView2,
    ) -> windows::core::Result<()> {
        if !self.live() || !self.authorized.load(Ordering::Acquire) {
            return Err(windows::core::Error::from(
                windows::Win32::Foundation::E_ACCESSDENIED,
            ));
        }
        // WebView owns each registered handler until the WebView releases it.
        // Each closure owns an Arc<Run>, and borrows event arguments only for
        // the callback on the WebView UI apartment. Revocation closes the
        // serving gate and invalidates witnesses before browser teardown.
        native.Settings()?.SetIsScriptEnabled(self.interactive())?;
        let run = self.clone();
        native.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else {
                    run.revoke();
                    return Ok(());
                };
                let mut value = PWSTR::null();
                let mut id = 0;
                let first = args.Uri(&mut value).is_ok()
                    && take_pwstr(value) == run.url
                    && run.live()
                    && args.NavigationId(&mut id).is_ok()
                    && run
                        .evidence
                        .try_lock()
                        .is_ok_and(|mut e| e.navigation.replace(id).is_none());
                if !first {
                    run.revoke();
                    args.SetCancel(true)?;
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let run = self.clone();
        native.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |web, args| {
                let mut id = 0;
                let mut success = windows::core::BOOL::default();
                let mut value = PWSTR::null();
                let valid = web.is_some_and(|web| {
                    web.Source(&mut value).is_ok() && take_pwstr(value) == run.url
                }) && args.is_some_and(|args| {
                    args.NavigationId(&mut id).is_ok()
                        && args.IsSuccess(&mut success).is_ok()
                        && success.as_bool()
                }) && run.evidence.try_lock().is_ok_and(|mut e| {
                    e.completed = e.navigation == Some(id);
                    e.completed
                });
                if !valid {
                    run.revoke();
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let run = self.clone();
        native.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |web, args| {
                let mut value = PWSTR::null();
                let mut changed = windows::core::BOOL::default();
                let source_ready = args.is_some_and(|args| args.IsNewDocument(&mut changed).is_ok())
                    && web.is_some_and(|web| web.Source(&mut value).is_ok());
                let valid = if source_ready {
                    let source = take_pwstr(value);
                    run.evidence.try_lock().is_ok_and(|mut e| {
                        e.source_changed(&run.url, &source, changed.as_bool())
                    })
                } else {
                    false
                };
                if !valid {
                    run.revoke();
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let run = self.clone();
        native.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                run.revoke();
                Ok(())
            })),
            &mut 0,
        )?;
        let run = self.clone();
        native
            .cast::<ICoreWebView2_2>()?
            .add_WebResourceResponseReceived(
                &WebResourceResponseReceivedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else {
                        run.revoke();
                        return Ok(());
                    };
                    let mut value = PWSTR::null();
                    args.Request()?.Uri(&mut value)?;
                    let Some(path) = run.path(&take_pwstr(value)) else {
                        return Ok(());
                    };
                    let response = args.Response()?;
                    let mut status = 0;
                    let mut marker = PWSTR::null();
                    let valid = response.StatusCode(&mut status).is_ok()
                        && status == 200
                        && response
                            .Headers()?
                            .GetHeader(w!("X-MuseBench-Preview-Run"), &mut marker)
                            .is_ok()
                        && take_pwstr(marker) == run.responses[&path].marker
                        && run.evidence.try_lock().is_ok_and(|mut e| {
                            if !e.sent.contains(&path) {
                                return false;
                            }
                            e.received.insert(path);
                            true
                        });
                    if !valid {
                        run.revoke();
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn preview_contention_fails_closed_and_poisoned_witness_is_revoked() {
        let mutex = Mutex::new(Evidence {
            navigation: Some(9), completed: true, ..Default::default()
        });
        let mut held = available(&mutex).unwrap();
        held.received.insert("index.html".into());
        let witness = held.witness(9, 1).unwrap();
        assert!(available(&mutex).is_none());
        drop(held);
        let _ = std::panic::catch_unwind(|| {
            let _guard = mutex.lock().unwrap();
            panic!("fixture poison");
        });
        assert!(available(&mutex).is_none());
        invalidate_evidence(&mutex);
        assert!(!witness.load(Ordering::Acquire));
    }

    #[::core::prelude::v1::test]
    fn complete_exact_navigation_is_required_and_fragments_expire_prior_reviews() {
        let source = "musebench-files://file/token/index.html";
        let mut e = Evidence {
            navigation: Some(9),
            ..Default::default()
        };
        assert!(e.source_changed(source, source, true));
        e.received.insert("index.html".into());
        assert!(e.witness(9, 1).is_none());
        e.completed = true;
        assert!(e.witness(9, 2).is_none());
        e.received.insert("style.css".into());
        assert!(e.witness(10, 2).is_none());
        let first = e.witness(9, 2).unwrap();
        assert!(e.source_changed(source, &format!("{source}#collection"), false));
        assert!(!first.load(Ordering::Acquire));
        let second = e.witness(9, 2).unwrap();
        assert!(second.load(Ordering::Acquire));
        assert!(!e.source_changed(source, &format!("{source}?different=1"), false));
        assert!(!second.load(Ordering::Acquire));
        assert!(!e.source_changed(source, source, true));
    }
}
