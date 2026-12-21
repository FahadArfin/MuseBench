use bytes::Bytes;
use chrono::{SecondsFormat, Utc};
use http_body_util::{BodyExt, Empty};
use hyper::{body::Incoming, client::conn::http1, header, Request, Response};
use hyper_util::rt::TokioIo;
use regex::Regex;
use serde_json::json;
use std::{
    future::Future,
    io::Read,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    sync::Semaphore,
    time::timeout,
};
use tokio_rustls::{
    rustls::{
        self,
        pki_types::{CertificateDer, ServerName},
        ClientConfig, RootCertStore,
    },
    TlsConnector,
};
use url::{Host, Url};

type Result<T> = std::result::Result<T, &'static str>;
const NETWORK: &str = "PUBLIC_WEB_NETWORK";
const DESTINATION: &str = "PUBLIC_WEB_DESTINATION";
const URL: &str = "PUBLIC_WEB_URL";
const REDIRECT: &str = "PUBLIC_WEB_REDIRECT";
const HEADER: usize = 16384;
const WIRE: usize = 1048576;
const BODY: usize = 2097152;
const ROOTS: &[u8] = include_bytes!("source-roots.derlist");
pub(super) static TLS: LazyLock<Result<Arc<ClientConfig>>> = LazyLock::new(|| {
    let mut roots = RootCertStore::empty();
    let mut data = ROOTS;
    while !data.is_empty() {
        let size = u32::from_be_bytes(
            data.get(..4)
                .ok_or(NETWORK)?
                .try_into()
                .map_err(|_| NETWORK)?,
        ) as usize;
        let cert = data.get(4..4 + size).ok_or(NETWORK)?;
        roots.add(CertificateDer::from(cert)).map_err(|_| NETWORK)?;
        data = &data[4 + size..];
    }
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .map_err(|_| NETWORK)?
            .with_root_certificates(roots)
            .with_no_client_auth();
    Ok(Arc::new(config))
});
static DNS_SLOTS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2)));
static CPU_SLOTS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2)));
async fn bounded_cpu<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let slot = CPU_SLOTS
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| NETWORK)?;
    tokio::task::spawn_blocking(move || {
        let _slot = slot;
        work()
    })
    .await
    .map_err(|_| NETWORK)?
}
static CHARSET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i-u:charset)[ \t\r\n\x0b\x0c]*=[ \t\r\n\x0b\x0c]*["']?([^ \t\r\n\x0b\x0c;"']+)"#,
    )
    .unwrap()
});

pub(super) fn public_url(s: &str) -> Result<Url> {
    if s.is_empty()
        || s.encode_utf16().count() > 4096
        || s.bytes().any(|c| c <= 32 || c == 127 || c == b'\\')
    {
        return Err(URL);
    }
    let mut u = Url::parse(s).map_err(|_| URL)?;
    if !matches!(u.scheme(), "http" | "https")
        || u.host().is_none()
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port().is_some()
    {
        return Err(URL);
    }
    u.set_fragment(None);
    Ok(u)
}
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let n = u32::from(ip);
            ![
                (0x00000000, 8),
                (0x0a000000, 8),
                (0x64400000, 10),
                (0x7f000000, 8),
                (0xa9fe0000, 16),
                (0xac100000, 12),
                (0xc0000000, 24),
                (0xc0000200, 24),
                (0xc0586300, 24),
                (0xc0a80000, 16),
                (0xc6120000, 15),
                (0xc6336400, 24),
                (0xcb007100, 24),
                (0xe0000000, 3),
            ]
            .iter()
            .any(|(base, prefix)| (n >> (32 - prefix)) == (*base >> (32 - prefix)))
        }
        IpAddr::V6(ip) => {
            let [first, second, ..] = ip.segments();
            (first & 0xe000) == 0x2000
                && first != 0x2002
                && !(first == 0x2001 && matches!(second, 0 | 2 | 0xdb8 | 0x10 | 0x20))
                && !(first == 0x3fff && second & 0xf000 == 0)
        }
    }
}
pub(super) fn reviewed(rows: impl IntoIterator<Item = IpAddr>) -> Result<IpAddr> {
    let mut first = None;
    for (i, ip) in rows.into_iter().enumerate() {
        if i >= 32 || !is_public(ip) {
            return Err(DESTINATION);
        }
        first.get_or_insert(ip);
    }
    first.ok_or(DESTINATION)
}
pub(super) async fn destination(u: &Url) -> Result<IpAddr> {
    match u.host().ok_or(URL)? {
        Host::Ipv4(ip) => reviewed([IpAddr::V4(ip)]),
        Host::Ipv6(ip) => reviewed([IpAddr::V6(ip)]),
        Host::Domain(host) => {
            // An OS resolver may finish after cancellation. Keep its slot until
            // the actual lookup returns. The detached lookup can never open a socket.
            let permit = DNS_SLOTS
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| NETWORK)?;
            let host = host.to_owned();
            tokio::task::spawn_blocking(move || {
                let _held = permit;
                let rows = (host.as_str(), 0).to_socket_addrs().map_err(|_| NETWORK)?;
                reviewed(rows.map(|a| a.ip()))
            })
            .await
            .map_err(|_| NETWORK)?
        }
    }
}
pub(super) enum Hop {
    Redirect(String),
    Page {
        status: u16,
        mime: String,
        html: bool,
        body: String,
    },
}
pub(super) struct Connection(pub(super) tokio::task::JoinHandle<()>);
impl Drop for Connection {
    fn drop(&mut self) {
        self.0.abort();
    }
}
pub(super) async fn transact<S>(u: &Url, stream: S) -> Result<Hop>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let (mut sender, connection) = http1::Builder::new()
        .max_buf_size(HEADER)
        .max_headers(1639)
        .handshake::<_, Empty<Bytes>>(TokioIo::new(stream))
        .await
        .map_err(|_| NETWORK)?;
    let _connection = Connection(tokio::spawn(async move {
        let _ = connection.await;
    }));
    let authority = &u[url::Position::BeforeHost..url::Position::AfterHost];
    let path = &u[url::Position::BeforePath..url::Position::AfterQuery];
    let request = Request::get(path)
        .header(header::HOST, authority)
        .header(header::CONNECTION, "close")
        .header(
            header::ACCEPT,
            "text/html,application/xhtml+xml,text/plain;q=0.9",
        )
        .header(header::ACCEPT_ENCODING, "gzip, deflate, br")
        .header(header::USER_AGENT, "MuseBench-PublicWeb/1.0")
        .body(Empty::new())
        .map_err(|_| NETWORK)?;
    let response = sender.send_request(request).await.map_err(|_| NETWORK)?;
    read_response(response).await
}
async fn request(u: Url) -> Result<Hop> {
    let ip = destination(&u).await?;
    let addr = SocketAddr::new(ip, u.port_or_known_default().ok_or(URL)?);
    let socket = TcpStream::connect(addr).await.map_err(|_| NETWORK)?;
    if socket.peer_addr().map_err(|_| NETWORK)? != addr {
        return Err(DESTINATION);
    }
    if u.scheme() == "https" {
        let host = match u.host().ok_or(URL)? {
            Host::Domain(name) => ServerName::try_from(name.to_owned()).map_err(|_| NETWORK)?,
            Host::Ipv4(ip) => ServerName::IpAddress(IpAddr::V4(ip).into()),
            Host::Ipv6(ip) => ServerName::IpAddress(IpAddr::V6(ip).into()),
        };
        let stream = TlsConnector::from(TLS.as_ref().map_err(|_| NETWORK)?.clone())
            .connect(host, socket)
            .await
            .map_err(|_| NETWORK)?;
        transact(&u, stream).await
    } else {
        transact(&u, socket).await
    }
}
async fn read_response(response: Response<Incoming>) -> Result<Hop> {
    let status = response.status().as_u16();
    let headers = response.headers();
    if headers
        .iter()
        .map(|(k, v)| k.as_str().len() + v.as_bytes().len() + 8)
        .sum::<usize>()
        > HEADER
    {
        return Err("PUBLIC_WEB_HEADERS");
    }
    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        let raw = headers.get(header::LOCATION).ok_or(REDIRECT)?.as_bytes();
        let s: String = raw.iter().map(|&b| char::from(b)).collect();
        if s.encode_utf16().count() > 4096 {
            return Err(REDIRECT);
        }
        return Ok(Hop::Redirect(s));
    }
    if !(200..300).contains(&status) {
        return Err("PUBLIC_WEB_HTTP");
    }
    let content = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_owned();
    let mime = content
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if !matches!(
        mime.as_str(),
        "text/html" | "application/xhtml+xml" | "text/plain"
    ) {
        return Err("PUBLIC_WEB_CONTENT_TYPE");
    }
    if headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .is_some_and(|v| v > WIRE as u64)
    {
        return Err("PUBLIC_WEB_WIRE_LIMIT");
    }
    let encoding = headers
        .get(header::CONTENT_ENCODING)
        .map(|v| v.to_str().unwrap_or(""))
        .unwrap_or("identity")
        .trim()
        .to_ascii_lowercase();
    if !matches!(encoding.as_str(), "identity" | "gzip" | "deflate" | "br") {
        return Err("PUBLIC_WEB_ENCODING");
    }
    let mut body = response.into_body();
    let mut wire = Vec::new();
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|_| NETWORK)?;
        if let Some(chunk) = frame.data_ref() {
            if chunk.len() > WIRE - wire.len() {
                return Err("PUBLIC_WEB_WIRE_LIMIT");
            }
            wire.extend_from_slice(chunk);
        }
    }
    bounded_cpu(move || {
        let output = decode_body(&encoding, &wire)?;
        let label = CHARSET
            .captures(&content)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str())
            .unwrap_or("utf-8");
        let decoder = encoding_rs::Encoding::for_label_no_replacement(label.as_bytes())
            .ok_or("PUBLIC_WEB_CHARSET")?;
        let (text, _) = decoder.decode_with_bom_removal(&output);
        Ok(Hop::Page {
            status,
            html: mime != "text/plain",
            mime,
            body: text.into_owned(),
        })
    })
    .await
}
pub(super) fn decode_body(encoding: &str, wire: &[u8]) -> Result<Vec<u8>> {
    let decoder: Box<dyn Read + '_> = match encoding {
        "identity" => return Ok(wire.to_vec()),
        "gzip" => Box::new(flate2::read::MultiGzDecoder::new(wire)),
        "deflate" => Box::new(flate2::read::ZlibDecoder::new(wire)),
        "br" => return decode_brotli(wire),
        _ => return Err("PUBLIC_WEB_ENCODING"),
    };
    let mut out = Vec::new();
    decoder
        .take((BODY + 1) as u64)
        .read_to_end(&mut out)
        .map_err(|_| NETWORK)?;
    if out.len() > BODY {
        return Err("PUBLIC_WEB_BODY_LIMIT");
    }
    Ok(out)
}
fn decode_brotli(wire: &[u8]) -> Result<Vec<u8>> {
    use brotli_decompressor::{BrotliDecompressStream, BrotliResult, BrotliState, StandardAlloc};
    // The original Brotli decoder accepts standard RFC 7932 windows only.
    // The Rust convenience reader additionally accepts the large-window extension.
    let mut state = BrotliState::new_strict(
        StandardAlloc::default(),
        StandardAlloc::default(),
        StandardAlloc::default(),
    );
    let (mut input, mut offset, mut total) = (wire.len(), 0, 0);
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let (mut available, mut written) = (buf.len(), 0);
        let status = BrotliDecompressStream(
            &mut input,
            &mut offset,
            wire,
            &mut available,
            &mut written,
            &mut buf,
            &mut total,
            &mut state,
        );
        if written > BODY - out.len() {
            return Err("PUBLIC_WEB_BODY_LIMIT");
        }
        out.extend_from_slice(&buf[..written]);
        match status {
            BrotliResult::ResultSuccess => return Ok(out),
            BrotliResult::NeedsMoreOutput if written > 0 => (),
            _ => return Err(NETWORK),
        }
    }
}
pub(super) async fn read_with<F, Fut>(value: String, mut fetch: F) -> Result<String>
where
    F: FnMut(Url) -> Fut,
    Fut: Future<Output = Result<Hop>>,
{
    let requested = public_url(&value)?;
    let mut current = requested.clone();
    for hops in 0..=3 {
        match fetch(current.clone()).await? {
            Hop::Redirect(s) => {
                if hops == 3 {
                    return Err("PUBLIC_WEB_REDIRECT_LIMIT");
                }
                let next = current.join(&s).map_err(|_| REDIRECT)?;
                if current.scheme() == "https" && next.scheme() != "https" {
                    return Err(REDIRECT);
                }
                current = public_url(next.as_str())?;
            }
            Hop::Page {
                status,
                mime,
                html,
                body,
            } => {
                let (title, text, truncated) =
                    bounded_cpu(move || Ok(crate::text::extract(&body, html))).await?;
                let fetched = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
                // The two text strings are already encoded, preserving a single
                // UTF-16 surrogate exactly at the original UI's clipping boundary.
                let page=format!("{{\"requestedUrl\":{},\"sourceUrl\":{},\"title\":{title},\"fetchedAt\":{},\"status\":{status},\"contentType\":{},\"text\":{text},\"truncated\":{truncated},\"notice\":{}}}",
                    json!(requested.as_str()),json!(current.as_str()),json!(fetched),json!(mime),json!(crate::NOTICE));
                if page.len() > 131072 {
                    return Err("PUBLIC_WEB_OUTPUT_LIMIT");
                }
                return Ok(page);
            }
        }
    }
    Err("PUBLIC_WEB_REDIRECT_LIMIT")
}
pub(crate) async fn read_page(url: String) -> Result<String> {
    timeout(Duration::from_secs(15), read_with(url, request))
        .await
        .map_err(|_| "PUBLIC_WEB_TIMEOUT")?
}
