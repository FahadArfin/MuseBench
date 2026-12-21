//! Only this reader opens sockets for the preview. It sends one origin-form
//! GET directly to the reviewed listener. No proxy, credentials, cookies,
//! redirects, browser request headers or response control headers cross it.
use crate::ordinary_vite_owner::owns_loopback;
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream},
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex},
    time::{Duration, Instant},
};

pub(super) struct Gate {
    process: musebench_platform::process::ViteProcess,
    port: u16,
    origin: String,
    live: Arc<AtomicBool>,
    revoked: AtomicBool,
    failure: std::sync::OnceLock<&'static str>,
    witness: Mutex<Option<Arc<AtomicBool>>>,
}

pub(super) struct Resource {
    pub bytes: Vec<u8>,
    pub headers: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Document,
    Script,
    Stylesheet,
    Asset,
}

impl Gate {
    pub fn new(process: musebench_platform::process::ViteProcess, port: u16, live: Arc<AtomicBool>) -> Self {
        Self {
            process, port, live, origin: format!("http://127.0.0.1:{port}"),
            revoked: AtomicBool::new(false), failure: std::sync::OnceLock::new(), witness: Mutex::default(),
        }
    }

    pub fn root(&self) -> String { format!("{}/", self.origin) }

    pub fn invalidate(&self) {
        if let Some(old) = self.witness.lock().unwrap_or_else(|e| e.into_inner()).take() {
            old.store(false, Ordering::Release);
        }
    }

    // Only fixed descriptions leave this gate. Never surface project URLs,
    // server output, private paths or request data in the status message.
    pub fn reject(&self, reason: &'static str) {
        let _ = self.failure.set(reason);
        self.revoke();
    }

    pub fn reason(&self) -> &'static str {
        self.failure.get().copied().unwrap_or("The local page could not be verified in the private viewer.")
    }

    pub fn revoke(&self) {
        self.revoked.store(true, Ordering::Release);
        self.invalidate();
    }

    pub fn enabled(&self) -> bool {
        !self.revoked.load(Ordering::Acquire) && self.live.load(Ordering::Acquire)
    }

    pub fn owned(&self) -> bool {
        if self.enabled() && owns_loopback(&self.process, self.port) && self.enabled() {
            return true;
        }
        self.reject("The selected Vite process no longer owns the local listener.");
        false
    }

    pub fn witness(&self) -> Option<Arc<AtomicBool>> {
        if !self.owned() { return None; }
        let mut current = self.witness.lock().ok()?;
        if !self.enabled() { return None; }
        Some(current.get_or_insert_with(|| Arc::new(AtomicBool::new(true))).clone())
    }

    pub fn target<'a>(&self, url: &'a str) -> Option<&'a str> {
        let path = url.strip_prefix(&self.origin)?.split('#').next()?;
        if url.len() > 16384 || !path.starts_with('/') || path.starts_with("//")
            || !url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
        {
            return None;
        }
        // Vite serves modules under /@id/ and /@vite/ and uses query
        // strings for transforms. Never invoke its editor or file routes.
        let mut remaining = path.split('?').next()?;
        let mut route = Vec::new();
        while let Some(&first) = remaining.as_bytes().first() {
            if first == b'%' {
                let value = u8::from_str_radix(remaining.get(1..3)?, 16).ok()?;
                if value.is_ascii_control() || b"/\\%?#".contains(&value) { return None; }
                route.push(value);
                remaining = remaining.get(3..)?;
            } else {
                route.push(first);
                remaining = &remaining[1..];
            }
        }
        let route = std::str::from_utf8(&route).ok()?.to_ascii_lowercase();
        if route.contains("__open-in-editor")
            || route.split('/').any(|segment| matches!(segment, "." | ".." | "@fs")) {
            return None;
        }
        Some(path)
    }

    pub fn fetch(&self, url: &str, kind: Kind) -> Option<Resource> {
        const MAX_BODY: usize = 8 * 1024 * 1024;
        const MAX_HEADERS: usize = 32 * 1024;
        let target = self.target(url)?;
        let address = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port));
        let deadline = Instant::now() + Duration::from_secs(12);
        if !self.owned() { return None; }
        let mut socket = TcpStream::connect_timeout(&address, Duration::from_secs(2)).ok()?;
        socket.set_write_timeout(Some(Duration::from_secs(2))).ok()?;
        if socket.peer_addr().ok()? != address || !self.owned() { return None; }
        // HTTP/1.0 and close delimit the body even when a transformed
        // module has no content length. Reject encoded/ambiguous replies.
        // Vite uses Accept to distinguish CSS links from JS imports of
        // CSS. The same path may produce a different transform for each.
        let accept = match kind {
            Kind::Document => "text/html",
            Kind::Stylesheet => "text/css,*/*;q=0.1",
            Kind::Script | Kind::Asset => "*/*",
        };
        let request = format!(
            "GET {target} HTTP/1.0\r\nHost: {address}\r\nAccept: {accept}\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n"
        );
        socket.write_all(request.as_bytes()).ok()?;
        let mut bytes = Vec::new();
        let mut chunk = [0; 16384];
        let mut start = None;
        loop {
            if !self.enabled() { return None; }
            socket.set_read_timeout(Some(deadline.checked_duration_since(Instant::now())?)).ok()?;
            let count = socket.read(&mut chunk).ok()?;
            if count == 0 { break; }
            let prior = bytes.len().saturating_sub(3);
            bytes.extend_from_slice(&chunk[..count]);
            if start.is_none() {
                start = bytes[prior..].windows(4).position(|s| s == b"\r\n\r\n")
                    .map(|i| i + prior + 4);
                if start.unwrap_or(bytes.len()) > MAX_HEADERS { return None; }
            }
            if bytes.len() > MAX_HEADERS + MAX_BODY { return None; }
        }
        let start = start?;
        let length = bytes.len() - start;
        if length > MAX_BODY || !self.owned() { return None; }
        let mut lines = std::str::from_utf8(&bytes[..start - 4]).ok()?.split("\r\n");
        let status = lines.next()?;
        if !status.starts_with("HTTP/1.1 200 ") && !status.starts_with("HTTP/1.0 200 ") {
            return None;
        }
        let mut mime = None;
        let mut size = None;
        for line in lines {
            let (name, value) = line.split_once(':')?;
            if !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') { return None; }
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                "content-type" if mime.is_none() => mime = Some(value.split(';').next()?.trim()),
                "content-length" if size.is_none() => size = Some(value.parse::<usize>().ok()?),
                "content-type" | "content-length" | "transfer-encoding" | "content-encoding" |
                "content-disposition" | "content-range" | "location" | "upgrade" => return None,
                _ => (),
            }
        }
        let mime = mime?.to_ascii_lowercase();
        if size.is_some_and(|n| n != length) || mime.len() > 100 || !mime.contains('/')
            || !mime.bytes().all(|b| b.is_ascii_alphanumeric() || b"/.+_-".contains(&b))
            || kind == Kind::Document && (mime != "text/html" || length == 0)
            || kind == Kind::Stylesheet && mime != "text/css"
            || kind == Kind::Script && !matches!(mime.as_str(),
                "text/javascript" | "application/javascript" | "application/ecmascript" | "text/ecmascript")
        {
            return None;
        }
        // Never propagate server-provided redirects, cookies, resource hints
        // or CSP. Explicit HTTP origin excludes Vite's HMR WebSocket.
        let policy = format!(
            "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; \
             img-src 'self' data:; font-src 'self' data:; media-src 'self'; connect-src {}; \
             base-uri 'self'; frame-ancestors 'none'; frame-src 'none'; worker-src 'none'; \
             object-src 'none'; form-action 'none'; sandbox allow-scripts allow-same-origin",
            self.origin
        );
        let charset = if mime.starts_with("text/") || kind == Kind::Script { "; charset=utf-8" } else { "" };
        let headers = format!(
            "Content-Type: {mime}{charset}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\n\
             Permissions-Policy: clipboard-read=(), clipboard-write=(), camera=(), microphone=(), geolocation=(), fullscreen=(), payment=(), usb=()\r\n\
             X-Content-Type-Options: nosniff\r\nX-DNS-Prefetch-Control: off\r\n\
             Content-Security-Policy: {policy}\r\n"
        );
        bytes.drain(..start);
        // Some Vite versions inject the absolute disk path of their env module
        // into the client. Route just this static bootstrap import through
        // Vite's public module name. The viewer never sends any /@fs/ GET.
        if kind == Kind::Script && target.split('?').next() == Some("/@vite/client") {
            if let Some(tail) = bytes.strip_prefix(b"import \"/@fs/") {
                let end = tail.iter().position(|b| *b == b'"')?;
                if end <= 4096 && tail[..end].ends_with(b"/vite/dist/client/env.mjs")
                    && tail[end..].starts_with(b"\";")
                    && !tail[..end].iter().any(|b| b.is_ascii_control() || *b == b'\\')
                {
                    let stop = bytes.len() - tail.len() + end;
                    bytes.splice(b"import \"".len()..stop, b"/@vite/env".iter().copied());
                }
            }
        }
        Some(Resource { bytes, headers })
    }
}
