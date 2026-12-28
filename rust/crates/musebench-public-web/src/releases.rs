//! Anonymous, user-initiated metadata checks against the original release repository.
use bytes::Bytes;
use http_body_util::{BodyExt, Empty};
use hyper::{client::conn::http1, header, Request};
use hyper_util::rt::TokioIo;
use serde_json::Value;
use std::{net::SocketAddr, time::Duration};
use tokio::{io::{AsyncRead, AsyncWrite}, net::TcpStream, time::timeout};
use tokio_rustls::{rustls::pki_types::ServerName, TlsConnector};
use url::Url;

#[path="native_channel.rs"] pub mod native_channel;
#[path="release_notes.rs"] mod notes;

const REPO: &str = "FahadArfin/MuseBench";
const MAX_LIST: usize = 512 * 1024;
const MAX_MANIFEST: usize = 128 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckError { Unavailable, RateLimited, Invalid }
use CheckError::*;

#[derive(Debug)]
pub struct ReleaseListing {
    pub version: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub assets: Vec<Asset>,
    pub release_manifest: Option<Vec<u8>>,
}
#[derive(Debug, Clone)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    pub sha256: Option<String>,
    pub id: u64,
}

fn parse_listing(bytes: &[u8]) -> Result<ReleaseListing, CheckError> {
    let v: Value = serde_json::from_slice(bytes).map_err(|_| Invalid)?;
    let tag = v["tag_name"].as_str().ok_or(Invalid)?;
    let version = tag.strip_prefix('v').ok_or(Invalid)?;
    let parts: Vec<_> = version.split('.').collect();
    if parts.len() != 3 || parts.iter().any(|p| p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit())) {
        return Err(Invalid);
    }
    let release = format!("https://github.com/{REPO}/releases");
    let api = format!("https://api.github.com/repos/{REPO}/releases");
    let id = v["id"].as_u64().filter(|id| *id > 0).ok_or(Invalid)?;
    if v["draft"] != false || v["prerelease"] != false || v["html_url"] != format!("{release}/tag/{tag}")
        || v["url"] != format!("{api}/{id}") { return Err(Invalid); }
    let rows = v["assets"].as_array().filter(|rows| rows.len() <= 512).ok_or(Invalid)?;
    let windows = format!("MuseBench-Setup-{version}.exe");
    let experiment = format!("MuseBench-Native-Experimental-Setup-{version}.exe");
    let mut assets = Vec::<Asset>::new();
    for row in rows {
        let name = row["name"].as_str().ok_or(Invalid)?;
        if ![windows.as_str(), experiment.as_str(), "latest.yml", "release-manifest.json", "native-manifest.json"].contains(&name) { continue; }
        let asset_id = row["id"].as_u64().filter(|id| *id > 0).ok_or(Invalid)?;
        let size = row["size"].as_u64().filter(|size| (1..=u32::MAX.into()).contains(size)).ok_or(Invalid)?;
        if assets.iter().any(|a| a.id == asset_id || a.name == name) || row["state"] != "uploaded"
            || row["url"] != format!("{api}/assets/{asset_id}") || row["browser_download_url"] != format!("{release}/download/{tag}/{name}") {
            return Err(Invalid);
        }
        let sha256 = if row["digest"].is_null() { None } else {
            let hash = row["digest"].as_str().and_then(|d| d.strip_prefix("sha256:"))
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).ok_or(Invalid)?;
            Some(hash.into())
        };
        assets.push(Asset { name: name.into(), id: asset_id, size, sha256 });
    }
    Ok(ReleaseListing { version: version.into(), assets, release_manifest: None,
        notes: notes::plain(v["body"].as_str().unwrap_or_default()),
        published_at: v["published_at"].as_str().and_then(notes::published_date),
    })
}

enum Body { Data(Vec<u8>), Redirect(Url) }
async fn exchange<S: AsyncRead + AsyncWrite + Send + Unpin + 'static>(stream: S, url: &Url, listing: bool, limit: usize) -> Result<Body, CheckError> {
    let (mut sender, connection) = http1::Builder::new().max_buf_size(16384).max_headers(128)
        .handshake::<_, Empty<Bytes>>(TokioIo::new(stream)).await.map_err(|_| Unavailable)?;
    let _pending = super::http::Connection(tokio::spawn(async move { let _ = connection.await; }));
    let kind = if listing { "application/vnd.github+json" } else { "application/octet-stream" };
    let req = Request::get(&url[url::Position::BeforePath..url::Position::AfterQuery])
        .header(header::HOST, url.host_str().ok_or(Invalid)?)
        .header(header::USER_AGENT, "MuseBench-Release-Check/1.0")
        .header(header::ACCEPT, kind).header(header::ACCEPT_ENCODING, "identity")
        .header(header::CONNECTION, "close").body(Empty::new()).map_err(|_| Invalid)?;
    let res = sender.send_request(req).await.map_err(|_| Unavailable)?;
    match res.status().as_u16() {
        200 => {},
        301 | 302 | 303 | 307 | 308 if !listing => {
            let location = res.headers().get(header::LOCATION).and_then(|h| h.to_str().ok()).filter(|s| s.len() <= 8192).ok_or(Invalid)?;
            let url = Url::parse(location).map_err(|_| Invalid)?;
            if url.scheme() != "https" || url.host_str() != Some("release-assets.githubusercontent.com") || url.port().is_some()
                || !url.username().is_empty() || url.password().is_some() || url.fragment().is_some()
                || !url.path().starts_with("/github-production-release-asset/") { return Err(Invalid); }
            return Ok(Body::Redirect(url));
        }
        403 | 429 => return Err(RateLimited),
        _ => return Err(Unavailable),
    }
    let mime = res.headers().get(header::CONTENT_TYPE).and_then(|h| h.to_str().ok())
        .and_then(|v| v.split(';').next()).map(str::trim).ok_or(Invalid)?;
    if !(mime.eq_ignore_ascii_case("application/json") || mime.eq_ignore_ascii_case("application/vnd.github+json")
        || !listing && mime.eq_ignore_ascii_case("application/octet-stream")) { return Err(Invalid); }
    if let Some(encoding) = res.headers().get(header::CONTENT_ENCODING) {
        if !encoding.as_bytes().eq_ignore_ascii_case(b"identity") { return Err(Invalid); }
    }
    let mut body = Vec::new();
    let mut incoming = res.into_body();
    while let Some(frame) = incoming.frame().await {
        let frame = frame.map_err(|_| Unavailable)?;
        if let Ok(data) = frame.into_data() {
            if data.len() > limit - body.len() { return Err(Invalid); }
            body.extend_from_slice(&data);
        }
    }
    Ok(Body::Data(body))
}
async fn get(url: &Url, listing: bool, limit: usize) -> Result<Body, CheckError> {
    let addr = SocketAddr::new(super::http::destination(url).await.map_err(|_| Unavailable)?, 443);
    let socket = TcpStream::connect(addr).await.map_err(|_| Unavailable)?;
    if socket.peer_addr().map_err(|_| Unavailable)? != addr { return Err(Unavailable); }
    let server = ServerName::try_from(url.host_str().ok_or(Invalid)?.to_owned()).map_err(|_| Invalid)?;
    let tls = TlsConnector::from(super::http::TLS.as_ref().map_err(|_| Unavailable)?.clone())
        .connect(server, socket).await.map_err(|_| Unavailable)?;
    exchange(tls, url, listing, limit).await
}
async fn query() -> Result<ReleaseListing, CheckError> {
    let url = Url::parse(&format!("https://api.github.com/repos/{REPO}/releases/latest")).map_err(|_| Invalid)?;
    let Body::Data(bytes) = get(&url, true, MAX_LIST).await? else { return Err(Invalid) };
    let mut listing = parse_listing(&bytes)?;
    if let Some(asset) = listing.assets.iter().find(|a| a.name == "release-manifest.json" && a.sha256.is_some()) {
        if asset.size > MAX_MANIFEST as u64 { return Err(Invalid); }
        let url = Url::parse(&format!("https://api.github.com/repos/{REPO}/releases/assets/{}", asset.id)).map_err(|_| Invalid)?;
        let reply = get(&url, false, asset.size as usize).await?;
        let final_body = match reply {
            Body::Data(data) => data,
            Body::Redirect(url) => match get(&url, false, asset.size as usize).await? {
                Body::Data(data) => data, _ => return Err(Invalid),
            },
        };
        if final_body.len() as u64 != asset.size { return Err(Invalid); }
        listing.release_manifest = Some(final_body);
    }
    Ok(listing)
}

#[cfg(test)]
#[path = "release_checks.rs"]
mod tests;

pub fn check_published_release() -> Result<ReleaseListing, CheckError> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|_| Unavailable)?;
    let result = runtime.block_on(async { timeout(Duration::from_secs(15), query()).await.map_err(|_| Unavailable)? });
    runtime.shutdown_timeout(Duration::ZERO);
    result
}
