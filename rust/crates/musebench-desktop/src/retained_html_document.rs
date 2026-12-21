//! One local HTML window. Only a retained, independently authorized project can supply side resources.
use super::*;
use crate::ordinary_http_range::{ordinary_range,OrdinaryRange};
use musebench_platform::ordinary_profile::{OrdinaryProfile, OrdinaryProjectDocuments};
use std::{
    fs::File,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, Instant},
};

pub(crate) type FolderOwner = Arc<Mutex<OrdinaryProjectDocuments>>;
pub(crate) struct HtmlFile {
    pub name: String,
    pub held: File,
    pub bytes: Arc<[u8]>,
}
pub(crate) struct Document {
    profile: Arc<OrdinaryProfile>,
    selected: Arc<HtmlFile>,
    folder: Option<FolderOwner>,
    cache: Mutex<(BTreeMap<String, Arc<[u8]>>, usize)>,
    live: Arc<AtomicBool>,
    pub base: String,
}
const POLICY:&str="default-src 'none'; script-src 'unsafe-inline' musebench-files://file; style-src 'unsafe-inline' musebench-files://file; img-src musebench-files://file data: blob:; font-src musebench-files://file data:; media-src musebench-files://file blob:; connect-src musebench-files://file; frame-src musebench-files://file blob:; worker-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'; sandbox allow-scripts";
impl Document {
    pub(crate) fn prepare(
        profile: Arc<OrdinaryProfile>,
        file: Arc<HtmlFile>,
        folder: Option<FolderOwner>,
        selected: Option<(String, String)>,
        live: Arc<AtomicBool>,
    ) -> Result<PreviewSpec, &'static str> {
        let deadline = Instant::now() + Duration::from_secs(8);
        let folder = match (folder, selected) {
            (Some(f), _) => Some(f),
            (None, Some((p, t))) => OrdinaryProjectDocuments::for_chosen_html(
                profile.clone(),
                &p,
                &t,
                &file.held,
                deadline,
            )
            .ok()
            .map(|f| Arc::new(Mutex::new(f))),
            _ => None,
        };
        let mut token = [0u8; 24];
        getrandom::fill(&mut token).map_err(|_| "Could not create a private document origin.")?;
        let token = token.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let base = format!("musebench-files://file/{token}");
        let url = format!("{base}/{}", percent_name(&file.name));
        let this = Arc::new(Self {
            profile,
            selected: file,
            folder,
            cache: Mutex::default(),
            live,
            base,
        });
        if this.path(&url).as_deref() != Some(this.selected.name.as_str()) {
            return Err("The selected filename is unsupported by the local HTML viewer.");
        }
        this.verify()
            .map_err(|_| "The selected HTML document changed.")?;
        let data = std::fs::canonicalize(this.profile.data_dir())
            .map_err(|_| "The HTML preview storage is unavailable.")?;
        let storage = PreviewStorage::prepare(&data, "ordinary-local-html")
            .map_err(|_| "The HTML preview storage is unavailable.")?;
        Ok(PreviewSpec {
            storage: Arc::new(storage),
            owner: PreviewOwner::Html(this),
            url,
            resources: BTreeMap::new(),
        })
    }
    pub(super) fn live(&self) -> bool {
        self.live.load(Ordering::Acquire)
    }
    pub(super) fn verify(&self) -> Result<(), Error> {
        if !self.live() {
            return Err("document preview closed".into());
        }
        self.profile.revalidate()?;
        if let Some(folder) = &self.folder {
            folder
                .try_lock()
                .map_err(|_| "HTML owner unavailable")?
                .verify_html_file(
                    &self.selected.held,
                    &self.selected.name,
                    Instant::now() + Duration::from_secs(2),
                )
                .map_err(|_| "HTML project changed")?;
        }
        Ok(())
    }
    pub(super) fn path(&self, url: &str) -> Option<String> {
        if url.split('#').next()?.contains('?') {
            return None;
        }
        let path = preview_path(url, &self.base)?;
        if path.is_empty() || path.encode_utf16().count() > 1000 || path.ends_with('/') {
            return None;
        }
        Some(path)
    }
    pub(super) fn source(&self, url: &str) -> Option<(Arc<[u8]>, &'static str)> {
        let path = self.path(url)?;
        let mime = musebench_platform::services::html_resource_mime(&path)?;
        self.verify().ok()?;
        if path == self.selected.name {
            return Some((self.selected.bytes.clone(), mime));
        }
        let folder = self.folder.as_ref()?;
        // Never retain the cache lock during filesystem work. A busy owner
        // denies this request rather than blocking the resource worker.
        {
            let cache = self.cache.try_lock().ok()?;
            if let Some(bytes) = cache.0.get(&path) {
                return Some((bytes.clone(), mime));
            }
            if cache.0.len() >= 200 {
                return None;
            }
        }
        let bytes = folder
            .try_lock()
            .ok()?
            .html_resource(
                &self.selected.held,
                &self.selected.name,
                &path,
                Instant::now() + Duration::from_secs(2),
            )
            .ok()?;
        if !self.live() {
            return None;
        }
        let mut cache = self.cache.try_lock().ok()?;
        // Another worker may have inserted this resource while the lock was
        // released. Count each retained resource once.
        if let Some(existing) = cache.0.get(&path) {
            return Some((existing.clone(), mime));
        }
        if cache.0.len() >= 200 {
            return None;
        }
        let total = cache
            .1
            .checked_add(bytes.len())
            .filter(|n| *n <= 64 * 1024 * 1024)?;
        let bytes: Arc<[u8]> = bytes.into();
        cache.0.insert(path, bytes.clone());
        cache.1 = total;
        Some((bytes, mime))
    }
    pub(super) unsafe fn respond(
        environment: &ICoreWebView2Environment,
        args: &ICoreWebView2WebResourceRequestedEventArgs,
        content: Option<(Arc<[u8]>, &'static str)>,
        range: Option<&str>,
        method: &str,
    ) -> windows::core::Result<()> {
        let Some((data, mime)) = content else {
            let response = environment.CreateWebResourceResponse(
                None::<&IStream>,
                403,
                w!("Preview resource denied"),
                w!("Cache-Control: no-store\r\n"),
            )?;
            return args.SetResponse(&response);
        };
        let len = data.len();
        let (status, phrase, span, cr) = match ordinary_range(range,len) {
            OrdinaryRange::Full => (200, w!("OK"), 0..len, String::new()),
            OrdinaryRange::Partial(first,last) => (
                206,
                w!("Partial Content"),
                first..last + 1,
                format!("Content-Range: bytes {first}-{last}/{len}\r\n"),
            ),
            OrdinaryRange::Unsatisfiable => (
                416,
                w!("Range Not Satisfiable"),
                0..0,
                format!("Content-Range: bytes */{len}\r\n"),
            ),
        };
        let headers=format!("Content-Type: {mime}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{cr}Access-Control-Allow-Origin: *\r\nAccess-Control-Allow-Methods: GET, HEAD\r\nAccess-Control-Allow-Headers: Range\r\nAccess-Control-Expose-Headers: Content-Range, Accept-Ranges, Content-Length\r\nCross-Origin-Resource-Policy: cross-origin\r\nContent-Security-Policy: {POLICY}\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nCache-Control: no-store\r\nPermissions-Policy: camera=(), microphone=(), geolocation=(), display-capture=(), clipboard-read=(), clipboard-write=(), usb=(), serial=()\r\n",span.len());
        // SHCreateMemStream creates an independent memory stream from the
        // supplied bytes. The local Arc stays alive through its creation,
        // and the response retains the COM stream after this call returns.
        let stream = if method == "GET" && !span.is_empty() {
            Some(
                SHCreateMemStream(Some(&data[span]))
                    .ok_or_else(windows::core::Error::from_win32)?,
            )
        } else {
            None
        };
        let response = environment.CreateWebResourceResponse(
            stream.as_ref(),
            status,
            phrase,
            &HSTRING::from(headers),
        )?;
        args.SetResponse(&response)?;
        Ok(())
    }
}
pub(super) fn percent_name(name: &str) -> String {
    use std::fmt::Write;
    let mut url = String::new();
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            url.push(byte as char);
        } else {
            let _ = write!(url, "%{byte:02X}");
        }
    }
    url
}
