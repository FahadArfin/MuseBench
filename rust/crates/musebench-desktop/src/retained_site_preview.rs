//! Sealed Sites preview. Original custom scheme and source response CSP are
//! preserved; this view has no native message handler, host objects or IPC.
use crate::webview::PreviewStorage;
use base64::{engine::general_purpose::STANDARD, Engine};
use gpui_kit::*;
use musebench_core::retained_services_protocol::PreviewBundle;
#[cfg(any(test, not(feature = "standalone")))]
use musebench_core::retained_services_protocol::{PreviewChunk, RetainedContext, RetainedRequest};
#[cfg(any(test, not(feature = "standalone")))]
use musebench_platform::profile::PilotProfile;
use sha2::{Digest, Sha256};
use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};
use webview2_com::{
    take_pwstr, CoreWebView2CustomSchemeRegistration, CoreWebView2EnvironmentOptions,
    CreateCoreWebView2EnvironmentCompletedHandler, DownloadStartingEventHandler,
    Microsoft::Web::WebView2::Win32::*, NavigationStartingEventHandler,
    NavigationCompletedEventHandler, PermissionRequestedEventHandler, WebResourceRequestedEventHandler, LaunchingExternalUriSchemeEventHandler,
};
use windows::{
    core::{w, Interface, HSTRING, PCWSTR, PWSTR},
    Win32::{System::Com::IStream, UI::Shell::SHCreateMemStream},
};
use wry::{WebViewBuilderExtWindows, WebViewExtWindows};
type Error = Box<dyn std::error::Error>;
#[cfg(any(test, not(feature = "standalone")))]
pub struct PreviewTransfer {
    pub context: RetainedContext,
    bundle: PreviewBundle,
    index: usize,
    buffer: Vec<u8>,
}
#[cfg(any(test, not(feature = "standalone")))]
fn parse_preview_escape(bytes: &[u8]) -> Result<u8, &'static str> {
    if bytes.len() != 2 || !bytes.iter().all(u8::is_ascii_hexdigit) {
        return Err("preview path invalid");
    }
    let hex = std::str::from_utf8(bytes).map_err(|_| "preview path invalid")?;
    u8::from_str_radix(hex, 16).map_err(|_| "preview path invalid")
}
#[cfg(any(test, not(feature = "standalone")))]
impl PreviewTransfer {
    pub fn new(context: RetainedContext, bundle: PreviewBundle) -> Result<Self, String> {
        if bundle.resources.is_empty()
            || bundle.resources.len() > 200
            || bundle
                .resources
                .iter()
                .any(|r| r.bytes > 5 * 1024 * 1024 || !r.body.is_empty())
            || bundle.resources.iter().map(|r| r.bytes).sum::<usize>() > 25 * 1024 * 1024
        {
            return Err("preview manifest exceeds source bounds".into());
        }
        let base = origin(&bundle.url).ok_or("preview origin invalid")?;
        if !base.ends_with(&format!(".{}.preview", bundle.hash))
            || !base.starts_with(&format!(
                "musebench-site://{}.",
                context
                    .selection
                    .as_deref()
                    .ok_or("site selection required")?
            ))
        {
            return Err("preview site or hash mismatch".into());
        }
        let mut manifest = Vec::new();
        let mut previous = String::new();
        for resource in &bundle.resources {
            if origin(&resource.url) != Some(base)
                || resource.sha256.len() != 64
                || !resource.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err("preview resource identity invalid".into());
            }
            let path = &resource.url[base.len() + 1..];
            let mut decoded = Vec::new();
            let bytes = path.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'%' {
                    if i + 2 >= bytes.len() {
                        return Err("preview path invalid".into());
                    }
                    decoded.push(
                        parse_preview_escape(&bytes[i + 1..i + 3])?,
                    );
                    i += 3;
                } else {
                    decoded.push(bytes[i]);
                    i += 1;
                }
            }
            let path = String::from_utf8(decoded).map_err(|_| "preview path encoding invalid")?;
            if path.encode_utf16().cmp(previous.encode_utf16()) != std::cmp::Ordering::Greater {
                return Err("preview resource order invalid".into());
            }
            previous = path.clone();
            manifest.push(serde_json::json!([path, resource.bytes, resource.sha256]));
        }
        let hash = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&manifest).map_err(|_| "preview manifest invalid")?)
        );
        if hash != bundle.hash {
            return Err("preview manifest hash mismatch".into());
        }
        Ok(Self {
            context,
            bundle,
            index: 0,
            buffer: Vec::new(),
        })
    }
    pub fn next(&self) -> RetainedRequest {
        RetainedRequest::PreviewChunk {
            context: self.context.clone(),
            id: self.bundle.id.clone(),
            index: self.index,
            offset: self.buffer.len(),
        }
    }
    pub fn accept(&mut self, chunk: PreviewChunk) -> Result<bool, String> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| "clock unavailable")?
            .as_millis();
        if now > u128::from(self.bundle.expires_at)
            || chunk.id != self.bundle.id
            || self.index >= self.bundle.resources.len()
            || chunk.index != self.index
            || chunk.offset != self.buffer.len()
        {
            return Err("preview transfer stale".into());
        }
        // Reject oversized encoded input before base64 allocates its output.
        if chunk.body.len() > 4 * ((32768 + 2) / 3) {
            return Err("preview chunk bound invalid".into());
        }
        let bytes = STANDARD
            .decode(chunk.body)
            .map_err(|_| "preview chunk invalid")?;
        let expected = self.bundle.resources[self.index].bytes;
        if bytes.len() > 32768
            || self.buffer.len() + bytes.len() > expected
            || bytes.is_empty() && expected != 0
        {
            return Err("preview chunk bound invalid".into());
        }
        if chunk.done != (self.buffer.len() + bytes.len() == expected) {
            return Err("preview chunk completion invalid".into());
        }
        let prior_len = self.buffer.len();
        self.buffer.extend(bytes);
        if chunk.done {
            let resource = &mut self.bundle.resources[self.index];
            if format!("{:x}", Sha256::digest(&self.buffer)) != resource.sha256 {
                self.buffer.truncate(prior_len);
                return Err("preview file hash mismatch".into());
            }
            resource.body = STANDARD.encode(&self.buffer);
            self.buffer.clear();
            self.index += 1;
        }
        Ok(self.index == self.bundle.resources.len())
    }
    pub fn finish(self) -> PreviewBundle {
        self.bundle
    }
}
#[path="browser_preview_pixels.rs"] pub(crate) mod pixels;
#[path="retained_html_document.rs"] pub(crate) mod html;
#[path="retained_project_preview.rs"] pub(crate) mod project;
#[path="retained_sites_pages.rs"] mod pages;
struct Resource {
    bytes: Vec<u8>,
    headers: String,
}
enum PreviewOwner {
    Html(Arc<html::Document>),
    Project(Arc<project::Run>),
    #[cfg(any(test, not(feature = "standalone")))]
    Pilot(Arc<PilotProfile>),
    Ordinary(musebench_platform::process::OrdinarySitesPreviewResources),
}
impl PreviewOwner {
    fn revocation_token(&self) -> Option<std::sync::Weak<()>> {
        match self { Self::Html(_) | Self::Project(_) => None, #[cfg(any(test, not(feature = "standalone")))] Self::Pilot(_) => None, Self::Ordinary(owner) => Some(owner.revocation_token()) }
    }
    fn revalidate(&self) -> Result<(), Error> {
        match self {
            #[cfg(any(test, not(feature = "standalone")))]
            Self::Pilot(profile) => profile.revalidate_owned_paths().map_err(Into::into),
            Self::Html(document)=>document.verify(),
            Self::Project(run)=>run.verify(),
            Self::Ordinary(resources) => resources.revalidate().map_err(Into::into),
        }
    }
}
pub struct PreviewSpec {
    storage: Arc<PreviewStorage>,
    owner: PreviewOwner,
    url: String,
    resources: BTreeMap<String, Resource>,
}
impl PreviewSpec {
    /// Call on the bounded background worker before native WebView creation.
    #[cfg(any(test, not(feature = "standalone")))]
    pub fn prepare(profile: Arc<PilotProfile>, bundle: PreviewBundle) -> Result<Self, String> {
        let (url, resources) = seal(bundle).map_err(|e| e.to_string())?;
        profile
            .revalidate_owned_paths()
            .map_err(|e| e.to_string())?;
        let storage = PreviewStorage::prepare(&profile.data_dir, "retained-sites-preview")
            .map_err(|e| e.to_string())?;
        Ok(Self {
            storage: Arc::new(storage),
            owner: PreviewOwner::Pilot(profile),
            url,
            resources,
        })
    }
    pub fn prepare_ordinary(
        owner: musebench_platform::process::OrdinarySitesPreviewResources,
        bundle: PreviewBundle,
    ) -> Result<Self, String> {
        let (url, resources) = seal(bundle).map_err(|e| e.to_string())?;
        let data = owner.source_data_directory().map_err(|e| e.to_string())?;
        let storage = PreviewStorage::prepare(&data, "ordinary-sites-preview")
            .map_err(|e| e.to_string())?;
        owner.revalidate().map_err(|e| e.to_string())?;
        Ok(Self { storage: Arc::new(storage), owner: PreviewOwner::Ordinary(owner), url, resources })
    }
}
fn origin(url: &str) -> Option<&str> {
    let rest = url.strip_prefix("musebench-site://")?;
    let end = rest.find('/')?;
    let host = &rest[..end];
    let labels: Vec<_> = host.split('.').collect();
    if labels.len() != 3
        || labels[0].len() != 36
        || labels[1].len() != 64
        || labels[2] != "preview"
        || !labels[0]
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-')
        || !labels[1].bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some(&url[.."musebench-site://".len() + end])
}
// Validate the original path before URL normalization, as the source handler does.
pub(crate) fn preview_path(url: &str, expected_origin: &str) -> Option<String> {
    if url.encode_utf16().count() > 3000 {
        return None;
    }
    let suffix = url.strip_prefix(expected_origin)?;
    if !suffix.is_empty() && !suffix.starts_with(['/', '?', '#']) {
        return None;
    }
    let raw = suffix.split(['?', '#']).next().unwrap_or("");
    let raw = if raw.is_empty() { "/" } else { raw };
    if raw.encode_utf16().count() > 1600 || !raw.starts_with('/') {
        return None;
    }
    let bytes = raw.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            let value = u8::from_str_radix(hex, 16).ok()?;
            if value == b'/' || value == b'\\' {
                return None;
            }
            decoded.push(value);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(decoded).ok()?;
    if decoded
        .chars()
        .any(|c| c <= '\u{1f}' || c == '\u{7f}' || "\\:%?#<>\"|*".contains(c))
    {
        return None;
    }
    let path = decoded.strip_prefix('/')?;
    let parts: Vec<_> = path.split('/').collect();
    if parts.iter().enumerate().any(|(index, part)| {
        (part.is_empty() && index + 1 < parts.len())
            || part.starts_with('.')
            || part.ends_with(['.', ' '])
    }) {
        return None;
    }
    Some(path.into())
}
fn preview_resource<'a>(
    resources: &'a BTreeMap<String, Resource>,
    url: &str,
    expected_origin: &str,
) -> Option<&'a Resource> {
    let path = preview_path(url, expected_origin)?;
    let file = if path.is_empty() { "index.html" } else { &path };
    resources.get(file).or_else(|| {
        resources.get(&format!(
            "{}{}index.html",
            file,
            if file.ends_with('/') { "" } else { "/" }
        ))
    })
}
fn seal(bundle: PreviewBundle) -> Result<(String, BTreeMap<String, Resource>), Error> {
    let base = origin(&bundle.url)
        .ok_or("invalid source preview origin")?
        .to_owned();
    let mut resources = BTreeMap::new();
    let mut bytes = 0;
    if bundle.resources.len() > 200 {
        return Err("preview resource bound exceeded".into());
    }
    for resource in bundle.resources {
        if origin(&resource.url) != Some(base.as_str()) || resource.url.contains(['\r', '\n', '\\'])
        {
            return Err("preview resource identity mismatch".into());
        }
        let csp = resource
            .headers
            .get("content-security-policy")
            .ok_or("source CSP required")?;
        if !csp.contains("connect-src 'none'")
            || !csp.contains("sandbox allow-scripts")
            || csp.contains("allow-same-origin")
            || !csp.contains(&base)
        {
            return Err("source preview CSP rejected".into());
        }
        // Apply the same per-resource limit used by the transfer manifest.
        // Direct sealing must enforce it before decoding as well.
        if resource.bytes > 5 * 1024 * 1024 {
            return Err("preview resource bound exceeded".into());
        }
        // Bound the encoded body before decoding, including the remaining total budget.
        let remaining = 25 * 1024 * 1024 - bytes;
        if resource.body.len() > 4 * ((remaining + 2) / 3) {
            return Err("preview resource bound exceeded".into());
        }
        let content = STANDARD.decode(resource.body)?;
        if content.len() != resource.bytes {
            return Err("preview resource length mismatch".into());
        }
        bytes += content.len();
        if bytes > 25 * 1024 * 1024 {
            return Err("preview resource bound exceeded".into());
        }
        let mut headers = String::new();
        for (key, value) in resource.headers {
            if ![
                "content-type",
                "content-security-policy",
                "cache-control",
                "x-content-type-options",
                "referrer-policy",
                "access-control-allow-origin",
            ]
            .contains(&key.as_str())
                || value.contains(['\r', '\n'])
            {
                return Err("source response headers rejected".into());
            }
            headers.push_str(&format!("{key}: {value}\r\n"));
        }
        let path = preview_path(&resource.url, &base).ok_or("preview resource path invalid")?;
        if resources.contains_key(&path) {
            return Err("duplicate preview resource".into());
        }
        resources.insert(
            path,
            Resource {
                bytes: content,
                headers,
            },
        );
    }
    if preview_resource(&resources, &bundle.url, &base).is_none() {
        return Err("preview document absent".into());
    }
    Ok((bundle.url, resources))
}
#[path="retained_site_preview_links.rs"] mod links;
/// Metadata from the already sealed bundle; no document code is executed.
#[derive(Default)]
pub(crate) struct SitePreviewHealth {
    pub files: usize,
    pub bytes: usize,
    pub empty_count: usize,
    pub empty_paths: Vec<String>,
    pub(super) links: links::Hints,
}
fn site_preview_health<'a>(rows: impl Iterator<Item = (&'a str, usize)>) -> SitePreviewHealth {
    let mut health = SitePreviewHealth::default();
    for (path, bytes) in rows {
        health.files += 1;
        health.bytes = health.bytes.saturating_add(bytes);
        if bytes == 0 {
            health.empty_count += 1;
            if health.empty_paths.len() < 8 { health.empty_paths.push(path.to_owned()); }
        }
    }
    health
}

#[cfg(test)]
mod site_preview_health_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn bounded_empty_resource_summary_has_explicit_total() {
        let health = site_preview_health((0..10).map(|_| ("empty.css", 0))
            .chain(std::iter::once(("index.html", 42))));
        assert_eq!((health.files, health.bytes, health.empty_count), (11, 42, 10));
        assert_eq!(health.empty_paths.len(), 8);
        assert!(health.empty_paths.iter().all(|p| p == "empty.css"));
        let empty = site_preview_health(std::iter::empty());
        assert_eq!((empty.files, empty.bytes, empty.empty_count), (0, 0, 0));
    }
}

const SITE_EVENT_LIMIT: usize = 24;
#[derive(Default)]
struct SiteEvents {
    rows: std::collections::VecDeque<&'static str>,
    dropped: usize,
    revision: u64,
}
impl SiteEvents {
    fn push(&mut self, event: &'static str) {
        if self.rows.len() == SITE_EVENT_LIMIT { self.rows.pop_front(); self.dropped=self.dropped.saturating_add(1); }
        self.rows.push_back(event);
        self.revision=self.revision.saturating_add(1);
    }
    fn clear(&mut self) { self.rows.clear(); self.dropped=0; }
}
fn record_site_event(events: &Option<Rc<RefCell<SiteEvents>>>, live: &Cell<bool>,
    owner: &Option<std::sync::Weak<()>>, event: &'static str) {
    if live.get() && owner.as_ref().is_some_and(|token|token.strong_count()!=0) {
        if let Some(events)=events { events.borrow_mut().push(event); }
    }
}
#[cfg(test)]
mod site_event_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn history_is_bounded_and_requires_live_owner() {
        let token=Arc::new(());let owner=Some(Arc::downgrade(&token));
        let live=Cell::new(true);let events=Some(Rc::new(RefCell::new(SiteEvents::default())));
        for _ in 0..30 {record_site_event(&events,&live,&owner,"Saved resource served");}
        let log=events.as_ref().unwrap().borrow();
        assert_eq!(log.rows.len(),SITE_EVENT_LIMIT);assert_eq!(log.dropped,6);drop(log);
        drop(token);record_site_event(&events,&live,&owner,"Resource denied");
        assert_eq!(events.as_ref().unwrap().borrow().revision,30);
        events.as_ref().unwrap().borrow_mut().clear();
        assert!(events.as_ref().unwrap().borrow().rows.is_empty());
    }
}

pub(crate) type CapturedSurface = (ICoreWebView2Controller, ICoreWebView2, u64);
pub struct SitePreview {
    site_pages: pages::SitePages,
    site_health: SitePreviewHealth,
    site_events: Option<Rc<RefCell<SiteEvents>>>,
    navigation: Rc<Cell<(u64, bool)>>,
    spec: PreviewSpec,
    url: String,
    resources: Option<BTreeMap<String, Resource>>,
    ready: Rc<RefCell<Option<Result<ICoreWebView2Environment, String>>>>,
    live: Rc<Cell<bool>>,
    entity: Option<Entity<gpui_webview::WebView>>,
    controller: Option<ICoreWebView2Controller>,
    context: Option<wry::WebContext>,
    failed: bool,
    closing: bool,
    environment_pending: bool,
    cleanup_unknown: bool,
}
impl SitePreview {
    pub fn begin(mut spec: PreviewSpec) -> Result<Self, Error> {
        spec.owner.revalidate()?;
        let url = spec.url.clone();
        let site_pages = pages::SitePages::new(&spec);
        let site_events = matches!(&spec.owner, PreviewOwner::Ordinary(_)).then(||Rc::new(RefCell::new(SiteEvents::default())));
        let mut site_health = site_preview_health(spec.resources.iter().map(|(path, resource)|
            (path.as_str(), resource.bytes.len())));
        if matches!(&spec.owner, PreviewOwner::Ordinary(_)) {
            site_health.links = links::inspect(&spec.resources);
        }
        let resources = std::mem::take(&mut spec.resources);
        let ready = Rc::new(RefCell::new(None));
        let completed = ready.clone();
        let hold = spec.storage.clone();
        let scheme=if matches!(spec.owner,PreviewOwner::Html(_) | PreviewOwner::Project(_)) {"musebench-files"}else{"musebench-site"};
        let registration = CoreWebView2CustomSchemeRegistration::new(scheme.into());
        let options = CoreWebView2EnvironmentOptions::default();
        let raw = spec
            .storage
            .partition
            .to_str()
            .ok_or("preview partition Unicode required")?;
        let directory = raw.strip_prefix(r"\\?\").unwrap_or(raw);
        unsafe {
            registration.set_has_authority_component(true);
            registration.set_treat_as_secure(true);
            registration.set_allowed_origins(vec!["*".into()]);
            options.set_scheme_registrations(vec![Some(registration.into())]);
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                &HSTRING::from(directory),
                &ICoreWebView2EnvironmentOptions::from(options),
                &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
                    move |result, environment| {
                        let _pin = &hold;
                        *completed.borrow_mut() = Some(
                            result
                                .map_err(|_| "preview environment unavailable".into())
                                .and_then(|_| {
                                    environment.ok_or_else(|| "preview environment absent".into())
                                }),
                        );
                        Ok(())
                    },
                )),
            )?;
        }
        Ok(Self {
            site_pages,
            site_health,
            site_events,
            navigation: Rc::new(Cell::new((0, false))),
            spec,
            url,
            resources: Some(resources),
            ready,
            live: Rc::new(Cell::new(true)),
            entity: None,
            controller: None,
            context: None,
            failed: false,
            closing: false,
            environment_pending: true,
            cleanup_unknown: false,
        })
    }
    pub fn poll(&mut self, window: &mut Window, cx: &mut App) {
        if self.entity.is_some() || self.failed || self.closing {
            return;
        }
        let Some(result) = self.ready.borrow_mut().take() else {
            return;
        };
        self.environment_pending = false;
        let Ok(environment) = result else {
            self.failed = true;
            return;
        };
        if self.build(environment, window, cx).is_err() {
            self.failed = true;
            self.live.set(false);
            if let Some(controller) = self.controller.take() {
                if unsafe { controller.Close() }.is_err() {
                    self.controller = Some(controller);
                    self.cleanup_unknown = true;
                }
            }
            self.entity = None;
        }
    }
    fn build(
        &mut self,
        environment: ICoreWebView2Environment,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), Error> {
        self.spec.owner.revalidate()?;
        let mut context = wry::WebContext::new(None);
        let html=match &self.spec.owner {PreviewOwner::Html(d)=>Some(d.clone()),_=>None};
        let project=match &self.spec.owner {PreviewOwner::Project(run)=>Some(run.clone()),_=>None};
        let project_navigation=project.clone();
        let base=if let Some(run)=&project {run.base.clone()}else if let Some(d)=&html {d.base.clone()}else{origin(&self.url).ok_or("preview origin unavailable")?.to_string()};
        let allowed=base.clone();
        let html_navigation=html.clone();
        let navigation = self.live.clone();
        let navigation_owner = self.spec.owner.revocation_token();
        let builder = wry::WebViewBuilder::new_with_web_context(&mut context)
            .without_host_ipc()
            .with_incognito(project.is_some())
            .with_environment(environment.clone())
            .with_visible(false)
            .with_focused(false)
            .with_devtools(false)
            .with_clipboard(false)
            .with_navigation_handler(move |url| {
                navigation.get() && project_navigation.as_ref().is_none_or(|run|run.allow_navigation(&url))
                    && navigation_owner.as_ref().is_none_or(|token|token.strong_count()!=0) && match &html_navigation {Some(d)=>d.live()&&d.path(&url).is_some(), None=>preview_path(&url,&allowed).is_some()}
            })
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false);
        let view = gpui_webview::WebView::build(builder, window, cx)?;
        let native = view.raw().webview();
        let controller = view.raw().controller();
        self.controller = Some(controller);
        let resources = self.resources.take().ok_or("preview already consumed")?;
        let live = self.live.clone();
        let resource_owner = self.spec.owner.revocation_token();
        let resource_origin=base;
        let html_resource=html.clone();
        let worker=cx.background_executor().clone();
        let ui=cx.foreground_executor().clone();
        let pending=Rc::new(Cell::new(0usize));
        unsafe {
            let settings = native.Settings()?;
            settings.SetIsWebMessageEnabled(false)?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            if let Some(run) = &project {
                // The URL changes on every approval, even when WebView2 can
                // reuse a previously validated browser directory.
                let mut private = windows::core::BOOL::default();
                native.cast::<ICoreWebView2_13>()?.Profile()?.IsInPrivateModeEnabled(&mut private)?;
                let mut folder = PWSTR::null();
                native.cast::<ICoreWebView2_2>()?.Environment()?
                    .cast::<ICoreWebView2Environment7>()?.UserDataFolder(&mut folder)?;
                // Release the WebView2 allocation even when the private-mode check fails.
                let folder = take_pwstr(folder);
                if !private.as_bool()
                    || std::fs::canonicalize(folder)? != self.spec.storage.partition
                {
                    return Err("Project preview storage isolation failed.".into());
                }
                run.bind(&native)?;
            }
            if html.is_some() || project.is_some() {
                settings.SetAreDefaultContextMenusEnabled(false)?;
                settings.cast::<ICoreWebView2Settings3>()?.SetAreBrowserAcceleratorKeysEnabled(false)?;
                let autofill=settings.cast::<ICoreWebView2Settings4>()?;
                autofill.SetIsGeneralAutofillEnabled(false)?;
                autofill.SetIsPasswordAutosaveEnabled(false)?;
                view.raw().controller().cast::<ICoreWebView2Controller4>()?.SetAllowExternalDrop(false)?;
                native.cast::<ICoreWebView2_18>()?.add_LaunchingExternalUriScheme(
                    &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_,args|{
                        if let Some(args)=args{args.SetCancel(true)?;} Ok(())
                    })), &mut 0)?;
            }
            native
                .cast::<ICoreWebView2_22>()?
                .AddWebResourceRequestedFilterWithRequestSourceKinds(
                    w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )?;
            let mut token = 0;
            // The preview only returns pixels for one completed, still-owned document.
            let starting = self.navigation.clone();
            let start_events=self.site_events.clone();let start_live=self.live.clone();let start_owner=self.spec.owner.revocation_token();
            native.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut id = 0;
                        args.NavigationId(&mut id)?;
                        starting.set((id, false));
                        record_site_event(&start_events,&start_live,&start_owner,"Navigation started");
                    }
                    Ok(())
                })), &mut token,
            )?;
            let completed = self.navigation.clone();
            let capture_origin = resource_origin.clone();
            let end_events=self.site_events.clone();let end_live=self.live.clone();let end_owner=self.spec.owner.revocation_token();
            native.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |web, args| {
                    if let (Some(web), Some(args)) = (web, args) {
                        let mut id = 0;
                        args.NavigationId(&mut id)?;
                        if id == completed.get().0 {
                            let mut success = windows::core::BOOL::default();
                            args.IsSuccess(&mut success)?;
                            let mut source = PWSTR::null();
                            web.Source(&mut source)?;
                            // Release the returned string on unsuccessful navigations too.
                            let source = take_pwstr(source);
                            let verified=success.as_bool() && preview_path(&source, &capture_origin).is_some();
                            completed.set((id, verified));
                            record_site_event(&end_events,&end_live,&end_owner,if verified {"Navigation completed"} else {"Navigation failed or could not be confirmed"});
                        }
                    }
                    Ok(())
                })), &mut token,
            )?;
            let request_events=self.site_events.clone();let request_owner=self.spec.owner.revocation_token();
            native.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    if let Some(run)=&project {
                        let result=run.respond(&environment,&args);
                        if result.is_err(){run.revoke();}
                        return result;
                    }
                    if html_resource.is_some(){
                        html::Document::respond(&environment,&args,None,None,"GET")?;
                    }
                    let request = args.Request()?;
                    let mut uri = PWSTR::null();
                    request.Uri(&mut uri)?;
                    let url = take_pwstr(uri);
                    let mut method = PWSTR::null();
                    request.Method(&mut method)?;
                    let method = take_pwstr(method);
                    if let Some(document)=&html_resource {
                        if live.get() && document.live() && matches!(method.as_str(),"GET"|"HEAD") && document.path(&url).is_some() && pending.get()<201 {
                            let headers=request.Headers()?;
                            let mut present=windows::core::BOOL::default();headers.Contains(w!("Range"),&mut present)?;
                            let range=if present.as_bool(){let mut value=PWSTR::null();headers.GetHeader(w!("Range"),&mut value)?;Some(take_pwstr(value))}else{None};
                            // Read only by retained directory handles off the window thread. COM deferrals
                            // and replies remain on the window thread and recheck lifetime after the read.
                            let deferral=args.GetDeferral()?;
                            let document=document.clone();
                            let active=live.clone();
                            let view=document.clone();
                            let work=worker.spawn(async move{document.source(&url)});
                            let environment=environment.clone();
                            let pending=pending.clone();
                            pending.set(pending.get()+1);
                            let args=args.clone();
                            ui.spawn(async move{
                                let content=work.await.filter(|_|active.get() && view.live());
                                let result=html::Document::respond(&environment,&args,content,range.as_deref(),&method);
                                if result.is_err(){
                                    let _=html::Document::respond(&environment,&args,None,None,"GET");
                                }
                                let _=deferral.Complete();
                                pending.set(pending.get()-1);
                            }).detach();
                            return Ok(());
                        }
                    } else if live.get() && resource_owner.as_ref().is_none_or(|token|token.strong_count()!=0) && method == "GET" {
                        if let Some(resource) = preview_resource(&resources, &url, &resource_origin)
                        {
                            let stream = SHCreateMemStream(Some(&resource.bytes))
                                .ok_or_else(windows::core::Error::from_win32)?;
                            let response = environment.CreateWebResourceResponse(
                                &stream,
                                200,
                                w!("OK"),
                                &HSTRING::from(&resource.headers),
                            )?;
                            args.SetResponse(&response)?;
                            record_site_event(&request_events,&live,&request_owner,"Saved resource served");
                            return Ok(());
                        }
                    }
                    let response = environment.CreateWebResourceResponse(
                        None::<&IStream>,
                        403,
                        w!("Preview resource denied"),
                        w!("Content-Type: text/plain\r\nCache-Control: no-store\r\n"),
                    )?;
                    args.SetResponse(&response)?;
                    record_site_event(&request_events,&live,&request_owner,"Resource denied");
                    Ok(())
                })),
                &mut token,
            )?;
            native.add_FrameNavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let permit=if let Some(d)=&html {
                            let mut url=PWSTR::null();args.Uri(&mut url)?;
                            let url=take_pwstr(url);
                            d.live() && d.path(&url).is_some()
                        }else{false};
                        args.SetCancel(!permit)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            native.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                        args.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?
                            .SetSavesInProfile(false)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            native.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                        args.SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            native.Navigate(&HSTRING::from(&self.url))?;
        }
        self.entity = Some(cx.new(|_| view));
        self.context = Some(context);
        Ok(())
    }
    /// Cheap revocation check; full owner validation still happens before build.
    pub(crate) fn zoom_document(&self,percent:u32)->Result<(),()>{
        if !matches!(self.spec.owner,PreviewOwner::Html(_)) || !(50..=200).contains(&percent) || !self.live.get(){return Err(());}
        if let Some(controller)=&self.controller {unsafe{controller.SetZoomFactor(f64::from(percent)/100.)}.map_err(|_|())?;}
        Ok(())
    }
    pub fn owner_live(&self) -> bool {
        match &self.spec.owner { PreviewOwner::Project(run)=>run.live(), PreviewOwner::Html(doc)=>doc.live(), #[cfg(any(test, not(feature = "standalone")))] PreviewOwner::Pilot(_) => true, PreviewOwner::Ordinary(owner) => owner.is_live() }
    }
    pub(crate) fn site_health(&self) -> Option<&SitePreviewHealth> {
        if !self.live.get() || !self.owner_live() || self.closing || self.failed { return None; }
        Some(&self.site_health)
    }
    pub(crate) fn site_event_snapshot(&self) -> Option<(u64,usize,Vec<&'static str>)> {
        if !self.live.get() || !self.owner_live() || self.closing || self.failed { return None; }
        let events=self.site_events.as_ref()?.borrow();
        Some((events.revision,events.dropped,events.rows.iter().copied().collect()))
    }
    pub(crate) fn capture_surface(&self, cx: &App) -> Option<CapturedSurface> {
        if !self.live.get() || !self.owner_live() || self.closing || self.failed || self.cleanup_unknown { return None; }
        let (id, ready) = self.navigation.get();
        if !ready { return None; }
        let raw = self.entity.as_ref()?.read(cx).raw();
        Some((raw.controller(), raw.webview(), id))
    }
    pub fn reopen_start_page(&self) -> Result<(), ()> {
        if self.closing || !self.live.get() || !self.owner_live() { return Err(()); }
        self.spec.owner.revalidate().map_err(|_| ())?;
        let controller = self.controller.as_ref().ok_or(())?;
        unsafe { controller.CoreWebView2().and_then(|core| core.Navigate(&HSTRING::from(&self.url))) }.map_err(|_| ())
    }
    pub fn set_visible_checked(&self, visible: bool, cx: &App) -> Result<(), ()> {
        if !visible {
            if let PreviewOwner::Project(run)=&self.spec.owner {run.revoke();}
        }
        if visible && (!self.live.get() || !self.owner_live()) { return Err(()); }
        if let Some(view)=&self.entity { view.read(cx).set_visible(visible && self.live.get()).map_err(|_| ())?; }
        Ok(())
    }
    pub fn entity(&self) -> Option<Entity<gpui_webview::WebView>> {
        if self.live.get() {
            self.entity.clone()
        } else {
            None
        }
    }
    pub fn set_visible(&self, visible: bool, cx: &App) {
        if let Some(view) = &self.entity {
            let _ = view.read(cx).set_visible(visible && self.live.get());
        }
    }
    pub fn revoke(&mut self) -> bool {
        if let Some(events)=&self.site_events { events.borrow_mut().clear(); }
        if let PreviewOwner::Project(run)=&self.spec.owner {run.revoke();}
        if self.cleanup_unknown {
            return false;
        }
        self.live.set(false);
        self.closing = true;
        if let Some(controller) = self.controller.take() {
            if unsafe { controller.Close() }.is_err() {
                self.controller = Some(controller);
                self.failed = true;
                self.cleanup_unknown = true;
                return false;
            }
        }
        self.entity = None;
        self.context = None;
        self.resources = None;
        if self.environment_pending && self.ready.borrow().is_none() {
            return false;
        }
        self.ready.borrow_mut().take();
        self.environment_pending = false;
        true
    }
    // Only an explicit owner retry can clear uncertainty; keep the controller
    // alive after a failed Close so the same instance can be retried.
    pub(crate) fn retry_cleanup(&mut self) -> bool {
        self.cleanup_unknown = false;
        self.revoke()
    }
    pub fn failed(&self) -> bool {
        self.failed
    }
    pub fn cleanup_unknown(&self) -> bool {
        self.cleanup_unknown
    }
}
impl Drop for SitePreview {
    fn drop(&mut self) {
        if let PreviewOwner::Project(run)=&self.spec.owner {run.revoke();}
        self.live.set(false);
        if let Some(controller) = self.controller.take() {
            let _ = unsafe { controller.Close() };
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use musebench_core::retained_services_protocol::PreviewResource;
    #[::core::prelude::v1::test]
    fn malformed_percent_escape_rejects_non_ascii_without_panicking() {
        assert_eq!(parse_preview_escape(&[0xc3, 0xa9]), Err("preview path invalid"));
        assert_eq!(parse_preview_escape(b"2f"), Ok(b'/'));
        assert_eq!(parse_preview_escape(b"+1"), Err("preview path invalid"));
    }
    #[::core::prelude::v1::test]
    fn original_origin_does_not_admit_http_or_another_site() {
        let original = format!(
            "musebench-site://{}.{}.preview/index.html",
            "a".repeat(36),
            "b".repeat(64)
        );
        assert!(origin(&original).is_some());
        assert!(origin(&original.replace("musebench-site:", "https:")).is_none());
        assert!(origin("musebench-site://localhost/index.html").is_none());
    }
    #[::core::prelude::v1::test]
    fn maximum_source_bundle_seals_after_800_bounded_verified_chunks() {
        let bytes = vec![b'a'; 5 * 1024 * 1024];
        let digest = format!("{:x}", Sha256::digest(&bytes));
        let paths = ["a.txt", "b.txt", "c.txt", "d.txt", "index.html"];
        let metadata: Vec<_> = paths
            .iter()
            .map(|path| serde_json::json!([path, bytes.len(), digest]))
            .collect();
        let hash = format!(
            "{:x}",
            Sha256::digest(serde_json::to_vec(&metadata).unwrap())
        );
        let site = "11111111-1111-4111-8111-111111111111";
        let origin = format!("musebench-site://{site}.{hash}.preview");
        let csp = format!(
            "default-src 'none'; script-src {origin} 'unsafe-inline'; connect-src 'none'; sandbox allow-scripts"
        );
        let manifest = PreviewBundle {
            id: "manifest".into(),
            offset: 0,
            total_resources: 5,
            expires_at: u64::MAX,
            hash,
            url: format!("{origin}/index.html"),
            resources: paths
                .iter()
                .map(|path| PreviewResource {
                    url: format!("{origin}/{path}"),
                    headers: BTreeMap::from([
                        ("content-type".into(), "text/html".into()),
                        ("content-security-policy".into(), csp.clone()),
                    ]),
                    bytes: bytes.len(),
                    sha256: digest.clone(),
                    body: String::new(),
                })
                .collect(),
        };
        let context = RetainedContext {
            scope_id: "project".into(),
            generation: "host".into(),
            revision: 1,
            selection: Some(site.into()),
        };
        let mut transfer = PreviewTransfer::new(context, manifest).unwrap();
        assert!(transfer.accept(PreviewChunk {
            id: "manifest".into(), index: 0, offset: 0,
            body: "A".repeat(4 * ((32768 + 2) / 3) + 4), done: false,
        }).is_err());
        assert!(transfer.accept(PreviewChunk {
            id: "manifest".into(), index: 0, offset: 0,
            body: STANDARD.encode(b"unexpected completion"), done: true,
        }).is_err());
        assert_eq!(transfer.buffer.len(), 0);
        let mut calls = 0;
        for index in 0..5 {
            for (offset, data) in bytes.chunks(32768).enumerate() {
                let offset = offset * 32768;
                let done = offset + data.len() == bytes.len();
                if index == 0 && done {
                    let mut corrupt = data.to_vec();
                    corrupt[0] ^= 1;
                    assert!(transfer.accept(PreviewChunk {
                        id: "manifest".into(), index, offset,
                        body: STANDARD.encode(&corrupt), done: true,
                    }).is_err());
                    assert_eq!(transfer.buffer.len(), offset);
                }
                let complete = transfer
                    .accept(PreviewChunk {
                        id: "manifest".into(),
                        index,
                        offset,
                        body: STANDARD.encode(data),
                        done,
                    })
                    .unwrap();
                calls += 1;
                assert_eq!(complete, index == 4 && done);
            }
        }
        assert_eq!(calls, 800);
        assert!(transfer.accept(PreviewChunk {
            id: "manifest".into(), index: 5, offset: 0, body: String::new(), done: true,
        }).is_err());
        let (_, resources) = seal(transfer.finish()).unwrap();
        assert_eq!(
            resources.values().map(|r| r.bytes.len()).sum::<usize>(),
            25 * 1024 * 1024
        );
    }
    #[::core::prelude::v1::test]
    fn sealed_preview_rejects_mismatched_resource_size() {
        let fixture = || {
            let bytes = b"offline";
            let digest = format!("{:x}", Sha256::digest(bytes));
            let metadata = serde_json::json!([["index.html", bytes.len(), digest]]);
            let hash = format!("{:x}", Sha256::digest(serde_json::to_vec(&metadata).unwrap()));
            let site = "11111111-1111-4111-8111-111111111111";
            let origin = format!("musebench-site://{site}.{hash}.preview");
            let csp = format!(
                "default-src 'none'; script-src {origin} 'unsafe-inline'; connect-src 'none'; sandbox allow-scripts"
            );
            let url = format!("{origin}/index.html");
            PreviewBundle {
                id: "manifest".into(),
                offset: 0,
                total_resources: 1,
                expires_at: u64::MAX,
                hash,
                url: url.clone(),
                resources: vec![PreviewResource {
                    url,
                    headers: BTreeMap::from([
                        ("content-type".into(), "text/html".into()),
                        ("content-security-policy".into(), csp),
                    ]),
                    bytes: bytes.len(),
                    sha256: digest,
                    body: STANDARD.encode(bytes),
                }],
            }
        };
        assert!(seal(fixture()).is_ok());
        let mut full = fixture();
        full.resources[0].bytes += 1;
        assert!(seal(full).is_err());
    }

    fn actual_source_preview(unicode: bool) -> (PreviewBundle, serde_json::Value) {
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let script = r#"
import {bundleFromFiles} from './src/sites/files.mjs';
import {sitePreviewUrl,createSitePreviewHandler,isSitePreviewUrl} from './electron/sites-protocol.mjs';
import {createHash} from 'node:crypto';
const files=[{path:'index.html',data:'<script src="app.js?v=1"></script><a href="about/">About</a>'},{path:'app.js',data:'globalThis.loaded=true'},{path:'about/index.html',data:'About source page'}];
if(process.argv[1]==='unicode')files.push({path:'\u{1f600}.txt',data:'supplementary'},{path:'\uE000.txt',data:'BMP'});
const bundle=bundleFromFiles(files),site='11111111-1111-4111-8111-111111111111',handler=createSitePreviewHandler({getBundle:async()=>bundle}),url=sitePreviewUrl(site,bundle.hash),origin=url.slice(0,url.lastIndexOf('/'));
const resources=[];for(const file of bundle.files){const url=sitePreviewUrl(site,bundle.hash,file.path),response=await handler(new Request(url));resources.push({url,headers:Object.fromEntries(response.headers),bytes:file.bytes,sha256:createHash('sha256').update(Buffer.from(file.data,'base64')).digest('hex'),body:file.data});}
const cases=[];for(const path of ['app.js?v=1#section','about/','about','', '?cache=1','about/index.html?x=2#y','app.js%2F','app.js%5c','%252e%252e/app.js','../app.js','%2e%2e/app.js','about//index.html','about/%00index.html']){const requestUrl=origin+'/'+path;const safe=isSitePreviewUrl(requestUrl);const response=safe?await handler(new Request(requestUrl)):null;cases.push({url:requestUrl,expected:response?.status===200?await response.text():null});}
console.log(JSON.stringify({preview:{id:'actual-source-manifest',expiresAt:Date.now()+120000,url,hash:bundle.hash,offset:0,totalResources:resources.length,resources},cases,paths:bundle.files.map(f=>f.path)}));
"#;
        let output = std::process::Command::new(
            repo.join("artifacts/rust-migration/runtime-download/node.exe"),
        )
        .current_dir(&repo)
        .args([
            "--input-type=module",
            "-e",
            script,
            if unicode { "unicode" } else { "ascii" },
        ])
        .output()
        .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let oracle: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let bundle: PreviewBundle = serde_json::from_value(oracle["preview"].clone()).unwrap();
        (bundle, oracle)
    }
    fn transfer_actual_source(mut manifest: PreviewBundle) -> PreviewBundle {
        let bodies: Vec<_> = manifest
            .resources
            .iter_mut()
            .map(|resource| std::mem::take(&mut resource.body))
            .collect();
        let mut transfer = PreviewTransfer::new(
            RetainedContext {
                scope_id: "fixture-project".into(),
                generation: "fixture-generation".into(),
                revision: 1,
                selection: Some("11111111-1111-4111-8111-111111111111".into()),
            },
            manifest,
        )
        .unwrap();
        for (index, body) in bodies.into_iter().enumerate() {
            transfer
                .accept(PreviewChunk {
                    id: "actual-source-manifest".into(),
                    index,
                    offset: 0,
                    body,
                    done: true,
                })
                .unwrap();
        }
        transfer.finish()
    }
    #[::core::prelude::v1::test]
    fn actual_source_preview_query_directory_and_denial_rules_match() {
        let (bundle, oracle) = actual_source_preview(false);
        let (url, resources) = seal(transfer_actual_source(bundle)).unwrap();
        let expected_origin = origin(&url).unwrap();
        for case in oracle["cases"].as_array().unwrap() {
            let found =
                preview_resource(&resources, case["url"].as_str().unwrap(), expected_origin)
                    .map(|r| String::from_utf8(r.bytes.clone()).unwrap());
            assert_eq!(
                found,
                case["expected"].as_str().map(str::to_owned),
                "{}",
                case["url"]
            );
        }
        assert!(preview_resource(
            &resources,
            &url.replace("musebench-site:", "https:"),
            expected_origin
        )
        .is_none());
        assert!(preview_resource(
            &resources,
            &url.replace(
                "11111111-1111-4111-8111-111111111111",
                "22222222-2222-4222-8222-222222222222"
            ),
            expected_origin
        )
        .is_none());
    }
    #[::core::prelude::v1::test]
    fn actual_source_utf16_mixed_unicode_manifest_keeps_its_hash_and_order() {
        let (bundle, oracle) = actual_source_preview(true);
        let paths = oracle["paths"].as_array().unwrap();
        let emoji = paths.iter().position(|p| p == "\u{1f600}.txt").unwrap();
        let bmp = paths.iter().position(|p| p == "\u{e000}.txt").unwrap();
        assert!(emoji < bmp);
        let hash = bundle.hash.clone();
        let full = transfer_actual_source(bundle);
        assert_eq!(full.hash, hash);
        let (url, resources) = seal(full).unwrap();
        let base = origin(&url).unwrap();
        assert_eq!(
            preview_resource(&resources, &format!("{base}/%F0%9F%98%80.txt"), base)
                .unwrap()
                .bytes,
            b"supplementary"
        );
        assert_eq!(
            preview_resource(&resources, &format!("{base}/%EE%80%80.txt"), base)
                .unwrap()
                .bytes,
            b"BMP"
        );
    }
}
