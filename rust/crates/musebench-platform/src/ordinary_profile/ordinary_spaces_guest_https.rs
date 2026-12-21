// Single invitation-bound HTTPS exchange using the existing public TLS trust store.
use super::{BODY, HEADER, RESPONSE, GuestError, canonical_origin, decode_response};
use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{HeaderMap, Request, client::conn::http1, header};
use hyper_util::rt::TokioIo;
use musebench_public_web::{discovery_destination, discovery_tls};
use serde_json::Value;
use std::{
    cell::Cell,
    io,
    net::{IpAddr, SocketAddr},
    pin::Pin,
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::TcpStream,
};
use tokio_rustls::{TlsConnector, rustls::pki_types::ServerName};
use url::{Host, Url};
use zeroize::Zeroizing;

const DNS: &str = "Could not resolve the saved host. Check the invitation hostname, your internet connection and the host’s public DNS.";
const ADDRESS: &str = "The host does not resolve entirely to public addresses. Ask the owner for a new public HTTPS invitation.";
const CONNECT: &str = "Could not reach the Spaces host. Ask the owner to check that sharing, the HTTPS endpoint and its port are available.";
const TLS: &str = "Could not establish trusted HTTPS. Ask the owner to check the certificate’s hostname, expiry and public trust chain, and check your device clock.";
const RESPONSE_ERROR: &str = "The HTTPS host did not return a usable Spaces response. Ask the owner to check the /v1 endpoint and avoid redirects.";

fn destination(origin: &str) -> Result<(Url, ServerName<'static>, u16), GuestError> {
    if !origin.starts_with("https://") || canonical_origin(origin).as_deref() != Some(origin) {
        return Err(GuestError::Invalid);
    }
    let url = Url::parse(origin).map_err(|_| GuestError::Invalid)?;
    let name = match url.host().ok_or(GuestError::Invalid)? {
        Host::Domain(host) => ServerName::try_from(host.to_owned()).map_err(|_| GuestError::Invalid)?,
        Host::Ipv4(ip) => ServerName::IpAddress(IpAddr::V4(ip).into()),
        Host::Ipv6(ip) => ServerName::IpAddress(IpAddr::V6(ip).into()),
    };
    let port = url.port_or_known_default().filter(|p| *p != 0).ok_or(GuestError::Invalid)?;
    Ok((url, name, port))
}

pub(super) fn post(origin: &str, token: Option<&str>, payload: &[u8], deadline: Instant, mutation: bool) -> Result<Value, GuestError> {
    if payload.len() > BODY || Instant::now() >= deadline || tokio::runtime::Handle::try_current().is_ok() {
        return Err(GuestError::Invalid);
    }
    let (url, name, port) = destination(origin)?;
    let authority = origin.strip_prefix("https://").ok_or(GuestError::Invalid)?;
    let mut request = Request::post("/v1")
        .header(header::HOST, authority)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json")
        .header(header::CONNECTION, "close")
        .header(header::CONTENT_LENGTH, payload.len())
        .body(Full::new(Bytes::from_owner(Zeroizing::new(payload.to_vec()))))
        .map_err(|_| GuestError::Invalid)?;
    if let Some(token) = token {
        if !super::credential(token) {
            return Err(GuestError::Invalid);
        }
        let mut bytes = Zeroizing::new(Vec::with_capacity(7 + token.len()));
        bytes.extend_from_slice(b"Bearer ");
        bytes.extend_from_slice(token.as_bytes());
        let mut authorization = header::HeaderValue::from_maybe_shared(Bytes::from_owner(bytes))
            .map_err(|_| GuestError::Invalid)?;
        authorization.set_sensitive(true);
        request.headers_mut().insert(header::AUTHORIZATION, authorization);
    }
    let deadline = deadline.min(Instant::now() + Duration::from_secs(12));
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| GuestError::Unavailable)?;
    let sent = Cell::new(false);
    let phase = Cell::new(DNS);
    let result = runtime.block_on(async {
        tokio::time::timeout_at(deadline.into(), exchange(url, name, port, request, deadline, &sent, &phase, mutation))
            .await
            .unwrap_or_else(|_| Err(phase_failure(sent.get(), mutation, phase.get())))
    });
    // A cancelled OS DNS lookup retains the shared slot until completion. It
    // cannot connect to any destination after this runtime has stopped.
    runtime.shutdown_timeout(Duration::ZERO);
    result
}

fn failure(sent: bool, mutation: bool) -> GuestError {
    if sent && mutation { GuestError::UnknownOutcome } else { GuestError::Unavailable }
}

fn phase_failure(sent: bool, mutation: bool, message: &'static str) -> GuestError {
    match failure(sent, mutation) {
        GuestError::UnknownOutcome => GuestError::UnknownOutcome,
        _ => GuestError::Connectivity(message),
    }
}

async fn exchange(url: Url, name: ServerName<'static>, port: u16, request: Request<Full<Bytes>>, deadline: Instant, sent: &Cell<bool>, phase: &Cell<&'static str>, mutation: bool) -> Result<Value, GuestError> {
    let failed = || phase_failure(sent.get(), mutation, phase.get());
    // Resolve once and reject any private or reserved answer in the complete
    // bounded DNS set. Connect directly to the selected IP, with no proxy.
    let addr = SocketAddr::new(discovery_destination(&url).await.map_err(|error| {
        GuestError::Connectivity(if error == "PUBLIC_WEB_DESTINATION" { ADDRESS } else { DNS })
    })?, port);
    phase.set(CONNECT);
    let socket = TcpStream::connect(addr).await.map_err(|_| failed())?;
    if socket.peer_addr().ok() != Some(addr) || Instant::now() >= deadline {
        return Err(failed());
    }
    phase.set(TLS);
    let tls = TlsConnector::from(discovery_tls().map_err(|_| failed())?)
        .connect(name, socket)
        .await
        .map_err(|_| failed())?;
    phase.set(RESPONSE_ERROR);
    let (mut sender, connection) = http1::Builder::new()
        .max_buf_size(HEADER)
        .max_headers(128)
        .handshake(TokioIo::new(Meter { stream: tls, remaining: HEADER + RESPONSE }))
        .await
        .map_err(|_| failed())?;
    let _driver = tokio::spawn(async move { let _ = connection.await; });
    if Instant::now() >= deadline {
        return Err(failed());
    }
    // From the point that the request may be transmitted, a transport failure
    // cannot establish whether the mutation committed. Never retry automatically.
    sent.set(true);
    let response = sender.send_request(request).await.map_err(|_| failed())?;
    let status = response.status().as_u16();
    if (300..400).contains(&status) || response.version() != hyper::Version::HTTP_11 {
        return Err(failed());
    }
    let length = response_length(response.headers()).ok_or_else(failed)?;
    let mut body = response.into_body();
    let mut bytes = Zeroizing::new(Vec::new());
    while let Some(frame) = body.frame().await {
        if Instant::now() >= deadline {
            return Err(failed());
        }
        let data = frame.map_err(|_| failed())?.into_data().map_err(|_| failed())?;
        if data.len() > RESPONSE - bytes.len() {
            return Err(failed());
        }
        bytes.extend_from_slice(&data);
    }
    if length.is_some_and(|n| n != bytes.len()) || Instant::now() >= deadline {
        return Err(failed());
    }
    match decode_response(status, &bytes, mutation) {
        Err(GuestError::Unavailable | GuestError::UnknownOutcome) if !mutation => Err(failed()),
        result => result,
    }
}

// Accept the hub's fixed-length JSON or a reverse proxy's bounded chunked JSON.
// No close-delimited, compressed, upgraded or ambiguously framed responses.
fn response_length(headers: &HeaderMap) -> Option<Option<usize>> {
    if headers.iter().map(|(key, value)| key.as_str().len() + value.as_bytes().len() + 4).sum::<usize>() > HEADER
        || headers.contains_key(header::UPGRADE)
        || headers.get_all(header::CONTENT_ENCODING).iter().count() > 1
        || headers.get(header::CONTENT_ENCODING).is_some_and(|v| !v.as_bytes().eq_ignore_ascii_case(b"identity"))
    {
        return None;
    }
    let lengths = headers.get_all(header::CONTENT_LENGTH);
    let transfers = headers.get_all(header::TRANSFER_ENCODING);
    if lengths.iter().count() > 1 || transfers.iter().count() > 1 {
        return None;
    }
    match (lengths.iter().next(), transfers.iter().next()) {
        (Some(raw), None) => raw.to_str().ok()?.parse::<usize>().ok().filter(|n| *n <= RESPONSE).map(Some),
        (None, Some(raw)) if raw.as_bytes().eq_ignore_ascii_case(b"chunked") => Some(None),
        _ => None,
    }
}

// Charge all bytes delivered by TLS, including HTTP framing and interim headers.
struct Meter<S> { stream: S, remaining: usize }

impl<S: AsyncRead + Unpin> AsyncRead for Meter<S> {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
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
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stream).poll_write(cx, buf)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stream).poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spaces_https_exact_origin_and_port() {
        let (url, name, port) = destination("https://example.com:8443").unwrap();
        assert_eq!(url.host_str(), Some("example.com"));
        assert_eq!(name, ServerName::try_from("example.com").unwrap());
        assert_eq!(port, 8443);
        assert_eq!(destination("https://example.com").unwrap().2, 443);
        for invalid in ["http://127.0.0.1:2222", "https://example.com/path", "https://example.com/", "https://example.com?x=1", "https://user@example.com", "https://example.com:443"] {
            assert!(destination(invalid).is_err());
        }
    }

    #[test]
    fn spaces_https_response_framing_and_limit() {
        let mut headers = HeaderMap::new();
        assert_eq!(response_length(&headers), None);
        headers.insert(header::CONTENT_LENGTH, header::HeaderValue::from_static("123"));
        assert_eq!(response_length(&headers), Some(Some(123)));
        headers.append(header::CONTENT_LENGTH, header::HeaderValue::from_static("123"));
        assert_eq!(response_length(&headers), None);
        headers.insert(header::CONTENT_LENGTH, header::HeaderValue::from_static("8388609"));
        assert_eq!(response_length(&headers), None);
        headers.remove(header::CONTENT_LENGTH);
        headers.insert(header::TRANSFER_ENCODING, header::HeaderValue::from_static("chunked"));
        assert_eq!(response_length(&headers), Some(None));
        headers.insert(header::CONTENT_LENGTH, header::HeaderValue::from_static("123"));
        assert_eq!(response_length(&headers), None);
        headers.remove(header::CONTENT_LENGTH);
        headers.insert(header::CONTENT_ENCODING, header::HeaderValue::from_static("gzip"));
        assert_eq!(response_length(&headers), None);
    }

    #[test]
    fn spaces_https_mutation_transport_failure_does_not_claim_rejection() {
        assert_eq!(failure(false, true), GuestError::Unavailable);
        assert_eq!(failure(true, false), GuestError::Unavailable);
        assert_eq!(failure(true, true), GuestError::UnknownOutcome);
    }
}
