//! Single-use HTTPS transport for an already reviewed remote MCP endpoint.
//! No proxy, cookies, redirects, ambient credentials, retries or pooled sockets.
use super::discovery_oauth_flow::{Exchange, Registration, ResourceRequest, Tokens};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{
    HeaderMap, Method, Request,
    body::Incoming,
    client::conn::http1,
    header::{self, HeaderName, HeaderValue},
};
use hyper_util::rt::TokioIo;
use musebench_public_web::{discovery_destination, discovery_tls};
use serde_json::Value;
use std::{
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    task::{Context, Poll},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
};
use tokio_rustls::{TlsConnector, rustls::pki_types::ServerName};
use url::{Host, Position, Url};
use zeroize::{Zeroize, Zeroizing};

#[path = "discovery_https_legacy.rs"]
mod legacy;
pub(super) use legacy::{Legacy, post_legacy};

type Checked<T> = Result<T, &'static str>;
const FAILED: &str = "Remote discovery unavailable or cancelled.";
const REJECTED: &str = "Remote discovery request outside approved bounds.";
const INVALID: &str = "Remote discovery response outside approved bounds.";
const MAX_HEAD: usize = 16_384;
const MAX_JSON: usize = 131_072;
const MAX_BODY: usize = 2_097_152;
const MAX_WIRE: usize = 4_194_304;
const MAX_FRAME: usize = 1_048_576;
const SESSION: &str = "mcp-session-id";
const VERSION: &str = "mcp-protocol-version";

pub(super) struct Response {
    pub(super) status: u16,
    pub(super) content_type: String,
    pub(super) session: Option<String>,
    pub(super) body: Vec<u8>,
}

// The credential path cannot be selected through the supplied header map.
#[derive(Clone, Copy)]
enum Operation<'a> {
    Metadata,
    Challenge,
    Registration,
    Token,
    LegacyStream(Option<&'a str>),
    LegacyPost(Option<&'a str>),
    Post(Option<&'a str>),
    Delete(Option<&'a str>),
}

impl Operation<'_> {
    fn oauth(self) -> bool {
        matches!(
            self,
            Self::Metadata | Self::Challenge | Self::Registration | Self::Token
        )
    }
}

pub(super) fn post(
    url: &str,
    headers: &Value,
    body: &[u8],
    deadline: Instant,
    current: &dyn Fn() -> bool,
    bearer: Option<&str>,
) -> Checked<Response> {
    if body.is_empty() || body.len() > 262_144 {
        return Err(REJECTED);
    }
    exchange(
        url,
        headers,
        body,
        Operation::Post(bearer),
        deadline,
        current,
    )
}

pub(super) fn delete(
    url: &str,
    headers: &Value,
    deadline: Instant,
    current: &dyn Fn() -> bool,
    bearer: Option<&str>,
) -> Checked<()> {
    let deadline = deadline.min(Instant::now() + Duration::from_millis(500));
    let mut response = exchange(
        url,
        headers,
        &[],
        Operation::Delete(bearer),
        deadline,
        current,
    )?;
    response.body.zeroize();
    response.session.zeroize();
    if (200..300).contains(&response.status) {
        Ok(())
    } else {
        Err(FAILED)
    }
}

/// Explicit anonymous GET only. A challenge supplies untrusted metadata
/// hints, never authority to follow a new location or send credentials.
pub(crate) fn challenge(
    endpoint: &str,
    deadline: Instant,
    current: &dyn Fn() -> bool,
) -> Checked<Zeroizing<String>> {
    ResourceRequest::new(endpoint, None)?;
    let response = exchange(
        endpoint,
        &serde_json::json!({}),
        &[],
        Operation::Challenge,
        deadline,
        current,
    )?;
    // Challenge requests use this buffer only for the selected ASCII header.
    // The HTTP entity is never read, even if it contains diagnostic JSON.
    let value = Zeroizing::new(String::from_utf8(response.body).map_err(|_| INVALID)?);
    if !matches!(response.status, 401 | 403) || !current() || Instant::now() >= deadline {
        return Err(FAILED);
    }
    ResourceRequest::new(endpoint, Some(value.as_str()))?;
    Ok(value)
}

/// The approved JSON document and registration endpoint are inseparable.
/// Consume one registration, including when no final response is available.
pub(crate) fn registration(
    reg: Registration,
    deadline: Instant,
    current: &dyn Fn() -> bool,
) -> Checked<Zeroizing<String>> {
    let response = exchange(
        reg.url(),
        &serde_json::json!({}),
        reg.body(),
        Operation::Registration,
        deadline,
        current,
    )?;
    let body = Zeroizing::new(response.body);
    if !matches!(response.status, 200 | 201)
        || body.is_empty()
        || body.len() > MAX_JSON
        || !current()
        || Instant::now() >= deadline
    {
        return Err(FAILED);
    }
    let id = reg.parse(&body)?;
    if !current() || Instant::now() >= deadline {
        return Err(FAILED);
    }
    Ok(id)
}

pub(crate) fn metadata(
    url: &str,
    deadline: Instant,
    current: &dyn Fn() -> bool,
) -> Checked<zeroize::Zeroizing<Vec<u8>>> {
    let response = exchange(
        url,
        &serde_json::json!({}),
        &[],
        Operation::Metadata,
        deadline,
        current,
    )?;
    let body = zeroize::Zeroizing::new(response.body);
    let media = response
        .content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim();
    if response.status != 200
        || !media.eq_ignore_ascii_case("application/json")
        || response.session.is_some()
        || body.is_empty()
        || body.len() > MAX_JSON
        || !current()
    {
        return Err(INVALID);
    }
    Ok(body)
}

/// The form and its destination come from the same consumed PKCE grant.
/// No caller-provided URL, authorization header or redirect can retarget it.
pub(crate) fn exchange_code(
    grant: Exchange,
    deadline: Instant,
    current: &dyn Fn() -> bool,
) -> Checked<Tokens> {
    let response = exchange(
        grant.url(),
        &serde_json::json!({}),
        grant.body(),
        Operation::Token,
        deadline,
        current,
    )?;
    let body = Zeroizing::new(response.body);
    if response.status != 200
        || body.is_empty()
        || body.len() > MAX_JSON
        || !current()
        || Instant::now() >= deadline
    {
        return Err(FAILED);
    }
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| FAILED)?
        .as_millis()
        .try_into()
        .map_err(|_| FAILED)?;
    let tokens = grant.parse(&body, now_ms)?;
    if !current() || Instant::now() >= deadline {
        return Err(FAILED);
    }
    Ok(tokens)
}

fn sensitive(bytes: Zeroizing<Vec<u8>>) -> Checked<HeaderValue> {
    let mut field =
        HeaderValue::from_maybe_shared(Bytes::from_owner(bytes)).map_err(|_| REJECTED)?;
    field.set_sensitive(true);
    Ok(field)
}

fn authorization(value: &str) -> Checked<HeaderValue> {
    if value.is_empty() || value.len() > 16_384 {
        return Err(REJECTED);
    }
    let token = value.trim_end_matches('=');
    if token.is_empty()
        || !token
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._~+/".contains(&c))
    {
        return Err(REJECTED);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(7 + value.len()));
    bytes.extend_from_slice(b"Bearer ");
    bytes.extend_from_slice(value.as_bytes());
    sensitive(bytes)
}

fn valid_session(value: &str) -> bool {
    (1..=1024).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_graphic())
}

fn public_header(name: &str, value: &str) -> bool {
    match name {
        "Accept-Language" => {
            let bytes = value.as_bytes();
            matches!(bytes.len(), 2 | 5)
                && bytes[..2].iter().all(u8::is_ascii_lowercase)
                && (bytes.len() == 2 || bytes[2] == b'-' && bytes[3..].iter().all(u8::is_ascii_uppercase))
        }
        "Cache-Control" => matches!(value, "no-store" | "no-cache"),
        "Pragma" => value == "no-cache",
        _ => false,
    }
}

pub(super) fn public_preferences(value: &Value) -> bool {
    value.as_object().is_some_and(|fields| fields.len() <= 3 && fields.iter().all(|(k,v)|
        v.as_str().is_some_and(|text| public_header(k, text))))
}

fn prepare(
    raw: &str,
    headers: &Value,
    body: &[u8],
    operation: Operation<'_>,
) -> Checked<(Url, Request<Full<Bytes>>)> {
    let (method, bearer) = match operation {
        Operation::Metadata | Operation::Challenge => (Method::GET, None),
        Operation::Token | Operation::Registration
            if !body.is_empty() && body.len() <= MAX_JSON =>
        {
            (Method::POST, None)
        }
        Operation::Token | Operation::Registration => return Err(REJECTED),
        Operation::LegacyStream(token) => (Method::GET, token),
        Operation::Post(token) | Operation::LegacyPost(token) => (Method::POST, token),
        Operation::Delete(token) => (Method::DELETE, token),
    };
    let oauth = operation.oauth();
    let legacy_post = matches!(operation, Operation::LegacyPost(_));
    if raw.len() > 16_384
        || !raw.starts_with("https://")
        || raw
            .bytes()
            .any(|b| b <= 32 || matches!(b, 127 | b'\\' | b'#') || (b == b'?' && !legacy_post))
        || raw[8..]
            .split('/')
            .next()
            .is_none_or(|s| s.is_empty() || s.contains('@'))
    {
        return Err(REJECTED);
    }
    let url = Url::parse(raw).map_err(|_| REJECTED)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.host().is_none()
        || url.port().is_some()
        || url.query().is_some() != legacy_post
        || url.fragment().is_some()
        || url.as_str().len() > 16_384
        || ((oauth
            || bearer.is_some()
            || legacy_post
            || matches!(operation, Operation::LegacyStream(_)))
            && url.as_str() != raw
            && !(url.path() == "/" && url.as_str().strip_suffix('/') == Some(raw)))
    {
        return Err(REJECTED);
    }
    let mut req = Request::builder()
        .method(method.clone())
        .uri(&url[Position::BeforePath..Position::AfterQuery])
        .header(
            header::HOST,
            &url[Position::BeforeHost..Position::AfterPort],
        )
        .header(header::CONNECTION, "close")
        .header(
            header::ACCEPT,
            if matches!(operation, Operation::LegacyStream(_)) {
                "text/event-stream"
            } else if oauth {
                "application/json"
            } else {
                "application/json, text/event-stream"
            },
        )
        .header(header::ACCEPT_ENCODING, "identity")
        .header(header::CONTENT_LENGTH, body.len());
    if method == Method::POST {
        req = req.header(
            header::CONTENT_TYPE,
            if matches!(operation, Operation::Token) {
                "application/x-www-form-urlencoded"
            } else {
                "application/json"
            },
        );
    }
    let mut req = req
        .body(Full::new(Bytes::from_owner(Zeroizing::new(body.to_vec()))))
        .map_err(|_| REJECTED)?;
    let fields = headers
        .as_object()
        .filter(|m| m.len() <= 5 && (!oauth || m.is_empty()))
        .ok_or(REJECTED)?;
    for (key, raw) in fields {
        if !(1..=100).contains(&key.len()) {
            return Err(REJECTED);
        }
        let name = HeaderName::from_bytes(key.as_bytes()).map_err(|_| REJECTED)?;
        let value = raw.as_str().ok_or(REJECTED)?;
        if req.headers().contains_key(&name)
            || value.len() > 4096
            || !value.bytes().all(|b| (32..=126).contains(&b))
        {
            return Err(REJECTED);
        }
        match name.as_str() {
            _ if public_header(key, value) => {}
            SESSION if valid_session(value) => {}
            VERSION
                if (1..=64).contains(&value.len())
                    && value.bytes().all(|b| b.is_ascii_graphic()) => {}
            _ => return Err(REJECTED),
        }
        req.headers_mut()
            .insert(name, sensitive(Zeroizing::new(value.as_bytes().to_vec()))?);
    }
    if let Some(token) = bearer {
        req.headers_mut()
            .insert(header::AUTHORIZATION, authorization(token)?);
    }
    if method == Method::DELETE && !req.headers().contains_key(SESSION) {
        return Err(REJECTED);
    }
    Ok((url, req))
}

fn exchange(
    raw: &str,
    headers: &Value,
    body: &[u8],
    operation: Operation<'_>,
    deadline: Instant,
    current: &dyn Fn() -> bool,
) -> Checked<Response> {
    if Instant::now() >= deadline || !current() || tokio::runtime::Handle::try_current().is_ok() {
        return Err(FAILED);
    }
    let (url, request) = prepare(raw, headers, body, operation)?;
    let deadline = if operation.oauth() {
        deadline.min(Instant::now() + Duration::from_secs(30))
    } else {
        deadline
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| FAILED)?;
    let result = runtime.block_on(async {
        // Time-slice one pinned future. A timeout never restarts the request.
        let live = || Instant::now() < deadline && current() && Instant::now() < deadline;
        let mut pending = std::pin::pin!(request_once(&url, request, &live, operation));
        while live() {
            let wait = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(20));
            if let Ok(result) = tokio::time::timeout(wait, pending.as_mut()).await {
                if live() {
                    return result;
                }
                if let Ok(mut response) = result {
                    response.body.zeroize();
                    response.session.zeroize();
                }
                return Err(FAILED);
            }
        }
        Err(FAILED)
    });
    // Timed-out OS resolution retains its shared slot but cannot open sockets.
    runtime.shutdown_timeout(Duration::ZERO);
    result
}

// Charge the full HTTP stream, including chunk extensions and interim headers.
struct Meter<S> {
    stream: S,
    remaining: usize,
}
impl<S: AsyncRead + Unpin> AsyncRead for Meter<S> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buf.filled().len();
        std::task::ready!(Pin::new(&mut self.stream).poll_read(cx, buf))?;
        let bytes = buf.filled().len() - before;
        if bytes > self.remaining {
            buf.set_filled(before);
            return Poll::Ready(Err(io::ErrorKind::InvalidData.into()));
        }
        self.remaining -= bytes;
        Poll::Ready(Ok(()))
    }
}
impl<S: AsyncWrite + Unpin> AsyncWrite for Meter<S> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

async fn request_once(
    url: &Url,
    request: Request<Full<Bytes>>,
    live: &dyn Fn() -> bool,
    operation: Operation<'_>,
) -> Checked<Response> {
    let (response, _sender) = send_once(url, request, live, operation.oauth()).await?;
    read_response(response, live, operation).await
}

async fn send_once(
    url: &Url,
    request: Request<Full<Bytes>>,
    live: &dyn Fn() -> bool,
    oauth: bool,
) -> Checked<(hyper::Response<Incoming>, http1::SendRequest<Full<Bytes>>)> {
    let server = match url.host().ok_or(REJECTED)? {
        Host::Domain(host) => ServerName::try_from(host.to_owned()).map_err(|_| REJECTED)?,
        Host::Ipv4(ip) => ServerName::IpAddress(IpAddr::V4(ip).into()),
        Host::Ipv6(ip) => ServerName::IpAddress(IpAddr::V6(ip).into()),
    };
    let addr = SocketAddr::new(discovery_destination(url).await.map_err(|_| REJECTED)?, 443);
    if !live() {
        return Err(FAILED);
    }
    let socket = TcpStream::connect(addr).await.map_err(|_| FAILED)?;
    if socket.peer_addr().ok() != Some(addr) || !live() {
        return Err(FAILED);
    }
    let tls = TlsConnector::from(discovery_tls().map_err(|_| FAILED)?)
        .connect(server, socket)
        .await
        .map_err(|_| FAILED)?;
    let stream = TokioIo::new(Meter {
        stream: tls,
        remaining: if oauth { 1_048_576 } else { MAX_WIRE },
    });
    let (mut sender, connection) = http1::Builder::new()
        .max_buf_size(MAX_HEAD)
        .max_headers(128)
        .handshake::<_, Full<Bytes>>(stream)
        .await
        .map_err(|_| FAILED)?;
    let _driver = tokio::spawn(async move {
        let _ = connection.await;
    });
    if !live() {
        return Err(FAILED);
    }
    let response = sender.send_request(request).await.map_err(|_| FAILED)?;
    Ok((response, sender))
}

fn field<'a>(headers: &'a HeaderMap, key: &str) -> Checked<Option<&'a str>> {
    let mut values = headers.get_all(key).iter();
    let first = values
        .next()
        .map(|v| v.to_str().map_err(|_| INVALID))
        .transpose()?;
    if values.next().is_some() {
        return Err(INVALID);
    }
    Ok(first)
}

fn check_headers(headers: &HeaderMap, limit: usize) -> Checked<()> {
    if headers
        .iter()
        .map(|(k, v)| k.as_str().len() + v.as_bytes().len() + 4)
        .sum::<usize>()
        > MAX_HEAD
        || field(headers, "content-encoding")?.is_some_and(|s| !s.eq_ignore_ascii_case("identity"))
        || field(headers, "transfer-encoding")?.is_some_and(|s| {
            !s.eq_ignore_ascii_case("chunked") || headers.contains_key(header::CONTENT_LENGTH)
        })
        || field(headers, "content-length")?
            .is_some_and(|s| s.parse::<usize>().map_or(true, |n| n > limit))
        || headers.contains_key(header::UPGRADE)
    {
        return Err(INVALID);
    }
    Ok(())
}

async fn read_response(
    response: hyper::Response<Incoming>,
    live: &dyn Fn() -> bool,
    operation: Operation<'_>,
) -> Checked<Response> {
    let oauth = operation.oauth();
    let limit = if oauth { MAX_JSON } else { MAX_BODY };
    let status = response.status().as_u16();
    let mut result = Response {
        status,
        content_type: String::new(),
        session: None,
        body: Vec::new(),
    };
    let headers = response.headers();
    if matches!(operation, Operation::Challenge) {
        if !matches!(status, 401 | 403)
            || headers.contains_key(header::UPGRADE)
            || headers
                .iter()
                .map(|(k, v)| k.as_str().len() + v.as_bytes().len() + 4)
                .sum::<usize>()
                > MAX_HEAD
        {
            return Err(INVALID);
        }
        let value = field(headers, "www-authenticate")?.ok_or(INVALID)?;
        if value.is_empty()
            || value.len() > MAX_HEAD
            || !value.bytes().all(|b| (32..=126).contains(&b))
        {
            return Err(INVALID);
        }
        result.body = value.as_bytes().to_vec();
        return Ok(result);
    }
    if !response.status().is_success() {
        // Status is needed to classify redirects and authorization problems.
        // Never follow a Location or surface a remote error body or header.
        return Ok(result);
    }
    check_headers(headers, limit)?;
    let content_type = field(headers, "content-type")?.unwrap_or_default();
    let media = content_type.split(';').next().unwrap_or_default().trim();
    if oauth {
        if !(status == 200 || matches!(operation, Operation::Registration) && status == 201)
            || !media.eq_ignore_ascii_case("application/json")
            || headers.contains_key(SESSION)
        {
            return Err(INVALID);
        }
    }
    result.content_type = if oauth { media } else { content_type }.to_owned();
    let mut session = Zeroizing::new(field(headers, SESSION)?.map(str::to_owned));
    if session.as_deref().is_some_and(|s| !valid_session(s)) {
        return Err(INVALID);
    }
    let events = !oauth && media.eq_ignore_ascii_case("text/event-stream");
    let mut scanner = Events::default();
    // Reserve the entire OAuth budget once so partial secrets are scrubbed
    // even on cancellation, oversized input or a failed final frame.
    let mut payload = Zeroizing::new(Vec::with_capacity(if oauth { MAX_JSON } else { 0 }));
    let mut body = response.into_body();
    while let Some(frame) = body.frame().await {
        if !live() {
            return Err(FAILED);
        }
        let data = frame
            .map_err(|_| FAILED)?
            .into_data()
            .map_err(|_| INVALID)?;
        let start = payload.len();
        if data.len() > limit - start {
            return Err(INVALID);
        }
        payload.extend_from_slice(&data);
        if events && scanner.complete(&payload, start)? {
            break;
        }
    }
    result.session = session.take();
    result.body = std::mem::take(&mut *payload);
    Ok(result)
}

// A stream may stay open after the reply. Scan each byte once, including
// CRLF boundaries split across reads. The protocol owner validates every
// event and matches the final ID; this only decides when to stop reading.
#[derive(Default)]
struct Events {
    line: usize,
    event: usize,
    count: usize,
    cr: bool,
}
impl Events {
    fn complete(&mut self, body: &[u8], start: usize) -> Checked<bool> {
        for (i, &b) in body.iter().enumerate().skip(start) {
            if self.cr && b == b'\n' {
                if self.event == i {
                    self.event += 1;
                }
                self.line = i + 1;
                self.cr = false;
                continue;
            }
            self.cr = b == b'\r';
            if i - self.event > MAX_FRAME {
                return Err(INVALID);
            }
            if !matches!(b, b'\r' | b'\n') {
                continue;
            }
            if self.line == i {
                self.count += 1;
                if self.count > 128 {
                    return Err(INVALID);
                }
                let text = std::str::from_utf8(&body[self.event..i]).map_err(|_| INVALID)?;
                let mut data = String::new();
                for line in text.trim_start_matches('\u{feff}').split(['\r', '\n']) {
                    if let Some(value) = line.strip_prefix("data:") {
                        data.push_str(value.strip_prefix(' ').unwrap_or(value));
                        data.push('\n');
                    }
                }
                if !data.trim().is_empty() {
                    let value: Value = serde_json::from_str(&data).map_err(|_| INVALID)?;
                    if value.get("id").is_some() {
                        if !body[i + 1..].iter().all(u8::is_ascii_whitespace) {
                            return Err(INVALID);
                        }
                        return Ok(true);
                    }
                }
                self.event = i + 1;
            }
            self.line = i + 1;
        }
        Ok(false)
    }
}
