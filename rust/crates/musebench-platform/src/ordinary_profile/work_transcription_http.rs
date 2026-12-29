// Native-only Work Studio transport. The caller owns user consent and job journaling.
use super::OrdinarySourceRoots;
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{
    Request,
    client::conn::http1,
    header::{self, HeaderValue},
};
use hyper_util::rt::TokioIo;
use musebench_core::work::transcription::{parse_response, validate_wav};
use musebench_public_web::{discovery_destination, discovery_tls};
use sha2::{Digest, Sha256};
use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};
use tokio::net::TcpStream;
use tokio_rustls::{TlsConnector, rustls::pki_types::ServerName};
use zeroize::Zeroizing;

const HOST: &str = "api.meta.ai";
const AUTH: &str = "AUTH_UNAVAILABLE";
const REMOTE: &str = "REMOTE_UNCERTAIN";
const NOT_SENT: &str = "REQUEST_NOT_SENT";
const INVALID: &str = "INVALID_OUTPUT";
const MAX_RESPONSE: usize = 4 * 1024 * 1024;
type Transcript = (String, Vec<serde_json::Value>);

// Keep existing provider job identities compatible with electron/code-billing.mjs.
fn identity(key: &str) -> String {
    let hash = Sha256::new()
        .chain_update(b"musebench-media-connection\0")
        .chain_update(key.as_bytes())
        .finalize();
    format!("muse-api-{}", &format!("{hash:x}")[..24])
}

pub(super) fn connection(roots: &OrdinarySourceRoots) -> Result<String, &'static str> {
    let lease = roots.billing_lease().map_err(|_| AUTH)?;
    let id = identity(lease.api_key().ok_or(AUTH)?);
    lease.revalidate().map_err(|_| AUTH)?;
    Ok(id)
}

fn multipart(wav: &[u8]) -> Result<(String, Full<Bytes>), &'static str> {
    let mut random = [0u8; 16];
    getrandom::fill(&mut random).map_err(|_| "INVALID_REQUEST")?;
    let boundary = format!("MuseBench{:032x}", u128::from_be_bytes(random));
    let mut body = Zeroizing::new(Vec::with_capacity(wav.len() + 1024));
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"request\"; filename=\"blob\"\r\nContent-Type: application/json\r\n\r\n").as_bytes());
    body.extend_from_slice(
        br#"{"model":"muse-voice-transcribe-1.0","mode":"ENDPOINTING","audioEncoding":"WAV"}"#,
    );
    body.extend_from_slice(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"audio\"; filename=\"audio.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend_from_slice(wav);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Ok((
        format!("multipart/form-data; boundary={boundary}"),
        Full::new(Bytes::from_owner(body)),
    ))
}

pub(super) fn bearer(key: &str) -> Result<HeaderValue, &'static str> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(7 + key.len()));
    bytes.extend_from_slice(b"Bearer ");
    bytes.extend_from_slice(key.as_bytes());
    let mut value = HeaderValue::from_maybe_shared(Bytes::from_owner(bytes)).map_err(|_| AUTH)?;
    value.set_sensitive(true);
    Ok(value)
}

pub(super) fn submit(
    roots: &OrdinarySourceRoots,
    connection: &str,
    job_id: &str,
    wav: &[u8],
    live: impl Fn() -> bool,
) -> Result<Transcript, &'static str> {
    if job_id.is_empty()
        || job_id.len() > 256
        || !job_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        || tokio::runtime::Handle::try_current().is_ok()
    {
        return Err("INVALID_REQUEST");
    }
    validate_wav(wav)?;
    request_once(
        roots,
        connection,
        live,
        &format!("/v1/asr/transcribe?sessionId={job_id}"),
        multipart(wav)?,
        MAX_RESPONSE,
        |_, bytes| parse_response(bytes),
    )
}

// Only the fixed provider routes in this module can construct a request.
fn request_once<T>(
    roots: &OrdinarySourceRoots,
    connection: &str,
    live: impl Fn() -> bool,
    path: &str,
    (content_type, body): (String, Full<Bytes>),
    limit: usize,
    decode: impl FnOnce(Option<String>, &[u8]) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    if tokio::runtime::Handle::try_current().is_ok() {
        return Err("INVALID_REQUEST");
    }
    let lease = roots.billing_lease().map_err(|_| AUTH)?;
    let key = lease.api_key().ok_or(AUTH)?;
    if identity(key) != connection || !live() {
        return Err(AUTH);
    }
    authorized_request(
        HOST,
        key,
        || lease.revalidate().map_err(|_| AUTH),
        live,
        path,
        (content_type, body),
        limit,
        decode,
    )
}

// Dictation never consults the Code billing lease.
pub(super) fn submit_voice(
    roots: &OrdinarySourceRoots,
    profile: &super::OrdinaryProfile,
    secret: &super::muse_live::VoiceSecret,
    id: &str,
    audio: &[u8],
    live: impl Fn() -> bool,
) -> Result<Transcript, &'static str> {
    validate_wav(audio)?;
    if tokio::runtime::Handle::try_current().is_ok() || !live() {
        return Err(NOT_SENT);
    }
    let verify = || {
        roots.revalidate().map_err(|_| AUTH)?;
        if profile.active_voice_secret().map_err(|_| AUTH)?.key != secret.key {
            return Err(AUTH);
        }
        Ok(())
    };
    verify()?;
    authorized_request(
        secret.voice_host().map_err(|_| AUTH)?,
        &secret.key,
        verify,
        live,
        &format!("/v1/asr/transcribe?sessionId={id}"),
        multipart(audio)?,
        MAX_RESPONSE,
        |_, bytes| parse_response(bytes),
    )
}

fn authorized_request<T>(
    host: &'static str,
    key: &str,
    check: impl Fn() -> Result<(), &'static str>,
    live: impl Fn() -> bool,
    path: &str,
    (content_type, body): (String, Full<Bytes>),
    limit: usize,
    decode: impl FnOnce(Option<String>, &[u8]) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let request = Request::post(path)
        .header(header::HOST, host)
        .header(header::ACCEPT, "application/json")
        .header(header::CONTENT_TYPE, content_type)
        .header(header::AUTHORIZATION, bearer(key)?)
        .header(header::CONNECTION, "close")
        .body(body)
        .map_err(|_| "INVALID_REQUEST")?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| NOT_SENT)?;
    let until = Instant::now() + Duration::from_secs(180);
    let current = || Instant::now() < until && live();
    let verify = || {
        check()?;
        current().then_some(()).ok_or(NOT_SENT)
    };
    let sent = std::cell::Cell::new(false);
    let result = runtime.block_on(async {
        // Poll a single POST, never resubmit on cancellation or timeout.
        let mut pending = std::pin::pin!(post_once(host, request, &verify, &sent, limit, |_, id, bytes| decode(id, bytes)));
        while current() {
            if let Ok(result) =
                tokio::time::timeout(Duration::from_millis(50), pending.as_mut()).await
            {
                return result;
            }
        }
        Err(if sent.get() { REMOTE } else { NOT_SENT })
    });
    runtime.shutdown_timeout(Duration::ZERO);
    let output = result?;
    // A valid response was received. If the local binding has since expired,
    // retain the known remote completion without publishing its output.
    verify().map_err(|_| "REMOTE_COMPLETED")?;
    Ok(output)
}

pub(super) async fn post_once<T>(
    host: &'static str,
    request: Request<Full<Bytes>>,
    verify: &dyn Fn() -> Result<(), &'static str>,
    sent: &std::cell::Cell<bool>,
    limit: usize,
    decode: impl FnOnce(u16, Option<String>, &[u8]) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    // One public address, verified TLS for the fixed host, no redirects, proxies or cookies.
    let url = url::Url::parse(&format!("https://{host}/")).map_err(|_| NOT_SENT)?;
    let addr = SocketAddr::new(
        discovery_destination(&url).await.map_err(|_| NOT_SENT)?,
        443,
    );
    verify()?;
    let socket = TcpStream::connect(addr).await.map_err(|_| NOT_SENT)?;
    if socket.peer_addr().ok() != Some(addr) {
        return Err(NOT_SENT);
    }
    let tls = TlsConnector::from(discovery_tls().map_err(|_| NOT_SENT)?)
        .connect(ServerName::try_from(host).map_err(|_| NOT_SENT)?, socket)
        .await
        .map_err(|_| NOT_SENT)?;
    let (mut sender, connection) = http1::Builder::new()
        .max_buf_size(16_384)
        .max_headers(128)
        .handshake(TokioIo::new(tls))
        .await
        .map_err(|_| NOT_SENT)?;
    let _driver = tokio::spawn(async move {
        let _ = connection.await;
    });
    verify()?;
    let image_request = matches!(
        request.uri().path(),
        "/v1/images/generations" | "/v1/images/edits"
    );
    // From this point the POST may reach the provider even if no reply arrives.
    sent.set(true);
    let response = sender.send_request(request).await.map_err(|_| REMOTE)?;
    match response.status().as_u16() {
        200..=299 => {}
        401 | 403 => return Err("AUTH_REJECTED"),
        400 if image_request => return Err("PROMPT_REJECTED"),
        // The image adapter has no definitive no-charge result for 413.
        413 if image_request => return Err(REMOTE),
        400 | 413 => return Err("REFERENCE_REJECTED"),
        429 => return Err("RATE_LIMIT"),
        _ => return Err(REMOTE),
    }
    if let Some(length) = response.headers().get(header::CONTENT_LENGTH) {
        if length
            .to_str()
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .is_none_or(|n| n > limit)
        {
            return Err(INVALID);
        }
    }
    let request_id = response
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .filter(|s| {
            !s.is_empty() && s.len() <= 256 && s.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
        })
        .map(str::to_owned);
    let status = response.status().as_u16();
    let mut body = response.into_body();
    let mut bytes = Zeroizing::new(Vec::new());
    while let Some(frame) = body.frame().await {
        let data = frame
            .map_err(|_| REMOTE)?
            .into_data()
            .map_err(|_| INVALID)?;
        if data.len() > limit - bytes.len() {
            return Err(INVALID);
        }
        bytes.extend_from_slice(&data);
    }
    decode(status, request_id, &bytes)
}

mod images {
    include!("work_image_http.rs");
}
pub(super) use images::submit_image;

include!("muse_completion.rs");
