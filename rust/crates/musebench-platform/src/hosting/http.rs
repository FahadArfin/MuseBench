//! Fixed-host, single-attempt Netlify HTTPS transport. Call only on a background worker.
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{
    Request,
    client::conn::http1,
    header::{self, HeaderValue},
};
use hyper_util::rt::TokioIo;
use musebench_public_web::{discovery_destination, discovery_tls};
use serde_json::Value;
use std::{
    cell::Cell,
    marker::PhantomData,
    net::SocketAddr,
    rc::Rc,
    time::{Duration, Instant},
};
use tokio::net::TcpStream;
use tokio_rustls::{TlsConnector, rustls::pki_types::ServerName};
use zeroize::Zeroizing;

const HOST: &str = "api.netlify.com";
const BASE: &str = "/api/v1";
const REQUEST_BYTES: usize = 5 * 1024 * 1024;
const RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(30);
const INVALID: &str = "INVALID_INPUT";
const NETWORK: &str = "NETWORK_ERROR";
const UNKNOWN: &str = "REMOTE_UNCERTAIN";
const PROVIDER: &str = "PROVIDER_ERROR";

thread_local! {
    static DEADLINE: Cell<Option<Instant>> = const { Cell::new(None) };
}

// A synchronous operation may issue multiple requests on its own worker.
// Nested operations can shorten the deadline and restore the outer one on
// return. This guard cannot move to another thread.
struct Budget {
    previous: Option<Instant>,
    _worker: PhantomData<Rc<()>>,
}
impl Drop for Budget {
    fn drop(&mut self) {
        let _ = DEADLINE.try_with(|slot| slot.set(self.previous));
    }
}

pub(super) fn budget(duration: Duration) -> impl Drop {
    let now = Instant::now();
    let deadline = now.checked_add(duration).unwrap_or(now);
    let previous = DEADLINE.with(|slot| {
        let previous = slot.get();
        slot.set(Some(previous.map_or(deadline, |outer| outer.min(deadline))));
        previous
    });
    Budget {
        previous,
        _worker: PhantomData,
    }
}

fn remaining(mutating: bool) -> Result<Duration, &'static str> {
    let remaining = DEADLINE.with(|slot| {
        slot.get().map_or(TIMEOUT, |end| {
            end.saturating_duration_since(Instant::now()).min(TIMEOUT)
        })
    });
    if remaining.is_zero() {
        Err(ambiguous(mutating, NETWORK))
    } else {
        Ok(remaining)
    }
}

fn ambiguous(mutating: bool, read_error: &'static str) -> &'static str {
    if mutating { UNKNOWN } else { read_error }
}

fn bearer(token: &str) -> Result<HeaderValue, &'static str> {
    if token.is_empty() || token.len() > 4096 || !token.bytes().all(|b| (0x21..=0x7e).contains(&b))
    {
        return Err("AUTH_REQUIRED");
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(7 + token.len()));
    bytes.extend_from_slice(b"Bearer ");
    bytes.extend_from_slice(token.as_bytes());
    let mut header =
        HeaderValue::from_maybe_shared(Bytes::from_owner(bytes)).map_err(|_| "AUTH_REQUIRED")?;
    header.set_sensitive(true);
    Ok(header)
}

fn checked_target(path: &str) -> Result<String, &'static str> {
    if !path.starts_with('/')
        || path.starts_with("//")
        || path.len() > 8192
        || !path
            .bytes()
            .all(|b| (0x21..=0x7e).contains(&b) && !matches!(b, b'#' | b'\\'))
    {
        return Err(INVALID);
    }
    // Require origin-form and reject normalization (including encoded dot
    // segments). Queries and encoded static asset filenames remain intact.
    let target = format!("{BASE}{path}");
    let url = url::Url::parse(&format!("https://{HOST}{target}")).map_err(|_| INVALID)?;
    if url.host_str() != Some(HOST)
        || url.path() != target.split_once('?').map_or(target.as_str(), |(p, _)| p)
        || url.query() != target.split_once('?').map(|(_, q)| q)
    {
        return Err(INVALID);
    }
    Ok(target)
}

/// The provider owner supplies a reviewed token and validated operation path.
/// Empty credentials are admitted solely for the original anonymous OAuth ticket flow.
pub(super) fn request(
    token: &str,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    binary: bool,
) -> Result<Value, &'static str> {
    if !matches!(method, "GET" | "POST" | "PUT")
        || body.is_some_and(|b| b.len() > REQUEST_BYTES)
        || (method == "GET" && body.is_some())
        || binary != (method == "PUT")
        || (binary && body.is_none())
        || tokio::runtime::Handle::try_current().is_ok()
    {
        return Err(INVALID);
    }
    let mutating = method != "GET";
    remaining(mutating)?;
    let target = checked_target(path)?;
    let oauth_path = path.split_once('?').map_or(path, |(p, _)| p);
    let anonymous = token.is_empty()
        && (oauth_path == "/oauth/tickets" || oauth_path.starts_with("/oauth/tickets/"));
    let mut builder = Request::builder()
        .method(method)
        .uri(target)
        .header(header::HOST, HOST)
        .header(header::ACCEPT, "application/json")
        .header(header::USER_AGENT, "MuseBench-Sites/0.1")
        .header(header::CONNECTION, "close");
    if !anonymous {
        builder = builder.header(header::AUTHORIZATION, bearer(token)?);
    }
    if body.is_some() {
        builder = builder.header(
            header::CONTENT_TYPE,
            if binary {
                "application/octet-stream"
            } else {
                "application/json"
            },
        );
    }
    let request = builder
        .body(Full::new(Bytes::from_owner(Zeroizing::new(
            body.unwrap_or_default().to_vec(),
        ))))
        .map_err(|_| INVALID)?;
    remaining(mutating)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| NETWORK)?;
    let result = runtime.block_on(async {
        let timeout = remaining(mutating)?;
        tokio::time::timeout(timeout, send(request, mutating))
            .await
            .map_err(|_| ambiguous(mutating, NETWORK))?
    });
    runtime.shutdown_timeout(Duration::ZERO);
    result
}

fn json_content_type(value: &HeaderValue) -> bool {
    let Ok(value) = value.to_str() else {
        return false;
    };
    let mime = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    mime == "application/json"
        || mime.strip_prefix("application/").is_some_and(|subtype| {
            subtype.strip_suffix("+json").is_some_and(|prefix| {
                !prefix.is_empty()
                    && prefix
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
            })
        })
}

async fn send(request: Request<Full<Bytes>>, mutating: bool) -> Result<Value, &'static str> {
    let uncertain = ambiguous(mutating, NETWORK);
    let malformed = ambiguous(mutating, PROVIDER);
    let url = url::Url::parse(&format!("https://{HOST}/")).map_err(|_| INVALID)?;
    let destination = SocketAddr::new(
        discovery_destination(&url).await.map_err(|_| uncertain)?,
        443,
    );
    let socket = TcpStream::connect(destination)
        .await
        .map_err(|_| uncertain)?;
    if socket.peer_addr().ok() != Some(destination) {
        return Err(uncertain);
    }
    let tls = TlsConnector::from(discovery_tls().map_err(|_| uncertain)?)
        .connect(ServerName::try_from(HOST).map_err(|_| INVALID)?, socket)
        .await
        .map_err(|_| uncertain)?;
    let (mut sender, connection) = http1::Builder::new()
        .max_buf_size(16_384)
        .max_headers(128)
        .handshake(TokioIo::new(tls))
        .await
        .map_err(|_| uncertain)?;
    let _driver = tokio::spawn(async move {
        let _ = connection.await;
    });
    let response = sender.send_request(request).await.map_err(|_| uncertain)?;
    match response.status().as_u16() {
        200..=299 => {}
        401 => return Err("AUTH_REQUIRED"),
        403 => return Err("FORBIDDEN"),
        429 => return Err("RATE_LIMITED"),
        300..=399 | 408 | 500..=599 => return Err(malformed),
        _ => return Err(PROVIDER),
    }
    if response
        .headers()
        .get(header::CONTENT_LENGTH)
        .is_some_and(|length| {
            length
                .to_str()
                .ok()
                .and_then(|s| s.parse::<usize>().ok())
                .is_none_or(|n| n > RESPONSE_BYTES)
        })
    {
        return Err(malformed);
    }
    if response.status().as_u16() == 204 {
        return Ok(Value::Null);
    }
    if !response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(json_content_type)
    {
        return Err(malformed);
    }
    let mut body = response.into_body();
    let mut bytes = Zeroizing::new(Vec::new());
    while let Some(frame) = body.frame().await {
        let frame = frame.map_err(|_| uncertain)?;
        if let Ok(data) = frame.into_data() {
            if data.len() > RESPONSE_BYTES - bytes.len() {
                return Err(malformed);
            }
            bytes.extend_from_slice(&data);
        }
    }
    serde_json::from_slice(&bytes).map_err(|_| malformed)
}
