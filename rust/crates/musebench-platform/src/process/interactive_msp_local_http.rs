//! One bounded HTTP/1.1 request per loopback socket, no keep-alive,
//! redirection, chunking, compression, proxy headers or content negotiation.
use super::{Action, Channel, ChatImageAction, DesktopReadAction, DiscoveryAction};
use musebench_core::{
    discovery_gateway::DiscoveryGateway, discovery_server,
    tool_discovery::discovery_result_wire_bytes,
    work::json::{js_json_utf8_len, js_stringify, utf16_len},
};
use super::desktop_input::{coordinate, launch_id, reference as desktop_ref, DELTA_LIMIT};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use musebench_core::workspace_mcp::{Job, MAX_FRAME_BYTES, MAX_RESULT_BYTES};
use std::{
    io::{self, Read, Write},
    net::TcpStream,
    thread,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const HEADER_BYTES: usize = 4096;
const BODY_BYTES: usize = 16_384;
const OUTPUT_BYTES: usize = 13 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
enum BrowserBody {
    #[serde(rename = "list_chat_images")]
    List {},
    #[serde(rename = "view_chat_image")]
    Chat { id: String },
    #[serde(rename = "view_image")]
    Project { path: String },
    #[serde(rename = "status")]
    Status {},
    #[serde(rename = "capture")]
    Capture {},
    #[serde(rename = "navigate")]
    Navigate { url: String },
    #[serde(rename = "dom")]
    Dom {},
    #[serde(rename = "inspect")]
    Inspect { x: f64, y: f64 },
    #[serde(rename = "click")]
    Click {
        #[serde(rename = "documentId")] document: String,
        #[serde(rename = "ref")] reference: String,
    },
    #[serde(rename = "type")]
    Type {
        #[serde(rename = "documentId")] document: String,
        #[serde(rename = "ref")] reference: String,
        text: String,
    },
    #[serde(rename = "key")]
    Key {
        #[serde(rename = "documentId")] document: String,
        key: String,
    },
    #[serde(rename = "scroll")]
    Scroll {
        #[serde(rename = "documentId")] document: String,
        #[serde(rename = "deltaX")] x: i32,
        #[serde(rename = "deltaY")] y: i32,
    },
}

#[derive(Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
enum DesktopBody {
    #[serde(rename = "status")]
    Status {},
    #[serde(rename = "apps")]
    Apps {},
    #[serde(rename = "windows")]
    Windows { #[serde(rename = "appId")] app_id: String },
    #[serde(rename = "open")]
    Open {
        #[serde(rename = "appId")] app: String,
        #[serde(rename = "windowId", default, deserialize_with = "present")] window: Option<String>,
    },
    #[serde(rename = "inspect")]
    Inspect { #[serde(rename = "windowId")] window_id: String },
    #[serde(rename = "capture")]
    Capture { #[serde(rename = "windowId")] window_id: String },
    #[serde(rename = "click")]
    Click {
        #[serde(rename = "windowId")] window: String,
        #[serde(rename = "observationId")] observation: String,
        #[serde(rename = "ref", default, deserialize_with = "present")] reference: Option<String>,
        #[serde(default, deserialize_with = "present")] x: Option<f64>,
        #[serde(default, deserialize_with = "present")] y: Option<f64>,
    },
    #[serde(rename = "type")]
    Type {
        #[serde(rename = "windowId")] window: String,
        #[serde(rename = "observationId")] observation: String,
        #[serde(rename = "ref")] reference: String,
        text: String,
    },
    #[serde(rename = "key")]
    Key {
        #[serde(rename = "windowId")] window: String,
        #[serde(rename = "observationId")] observation: String,
        #[serde(rename = "ref")] reference: String,
        key: String,
        #[serde(default)] modifiers: Vec<String>,
    },
    #[serde(rename = "scroll")]
    Scroll {
        #[serde(rename = "windowId")] window: String,
        #[serde(rename = "observationId")] observation: String,
        x: f64,
        y: f64,
        #[serde(rename = "deltaX")] delta_x: i32,
        #[serde(rename = "deltaY")] delta_y: i32,
    },
    #[serde(rename = "drag")]
    Drag {
        #[serde(rename = "windowId")] window: String,
        #[serde(rename = "observationId")] observation: String,
        x: f64,
        y: f64,
        #[serde(rename = "toX")] to_x: f64,
        #[serde(rename = "toY")] to_y: f64,
    },
    #[serde(rename = "release")]
    Release {},
}

fn app_id(id: &str) -> bool {
    !id.trim().is_empty() && id.encode_utf16().count() <= 200 && !id.chars().any(char::is_control)
}

fn opaque_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

// A missing alternative is allowed. An explicit null or a mixed ref/point
// is never equivalent to omitting that alternative.
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

fn observed(window: &str, observation: &str) -> bool {
    opaque_id(window) && opaque_id(observation)
}

fn browser_key(key: &str) -> bool {
    matches!(key, "Enter" | "Escape" | "Tab" | "ArrowUp" | "ArrowDown" | "ArrowLeft"
        | "ArrowRight" | "Backspace" | "Delete" | "Home" | "End" | "PageUp" | "PageDown")
}

// Revalidate even when the local client says it already parsed the URL.
// This is a destination for the reviewed chat browser, never an HTTP
// endpoint for the relay. Review and navigation receive the same string.
fn browser_address(raw: &str) -> Option<String> {
    let (scheme,rest) = raw.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if raw.encode_utf16().count() > 4096 || raw.contains('\\')
        || raw.chars().any(|c| c.is_control() || c.is_whitespace()
            || matches!(c, '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        || !(scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        || authority.is_empty() || authority.contains('@')
    {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    (url.has_host() && url.username().is_empty() && url.password().is_none()
        && url.port() != Some(0) && url.as_str().len() <= 4096).then(||url.into())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DiscoveryBody {
    name: String,
    arguments: Value,
}

// This checks the wire shape only. Source identity, a prior search, a fresh
// matching catalog and a reviewed schema remain mandatory at the supervisor.
fn discovery(body: &[u8]) -> Option<DiscoveryAction> {
    if body.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') { return None; }
    let DiscoveryBody { name, arguments: args } = serde_json::from_slice(body).ok()?;
    let search = match name.as_str() {
        "discovery_search" => {
            DiscoveryGateway::validate_search(&args).ok()?;
            true
        }
        "discovery_call" => {
            let source = args.get("sourceId")?.as_str()?.strip_prefix("global:")?;
            let revision = args.get("catalogRevision")?.as_str()?;
            let tool = args.get("tool")?.as_str()?;
            if args.as_object()?.len() != 4 || !args.get("arguments")?.is_object()
                || !(1..=100).contains(&source.len())
                || !source.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
                || revision.len() != 64
                || !revision.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
                || tool.is_empty() || utf16_len(tool) > 200
                || js_json_utf8_len(&args["arguments"]).ok()? > 65_536
            {
                return None;
            }
            false
        }
        _ => return None,
    };
    // The stdio helper alone knows the JSON-RPC ID. A ticket binds the reply.
    Some(DiscoveryAction { token: 0, search, args })
}

// Select the schema from the authenticated endpoint before parsing. Browser
// capture takes no arguments. Desktop capture always needs a window ID.
fn action(channel: Channel, body: &[u8]) -> Option<Action> {
    Some(match channel {
        Channel::Discovery => Action::Discovery(discovery(body)?),
        Channel::Workspace(toolset) => Action::Workspace(Job::from_request(body, toolset)?),
        Channel::Images => Action::Image(match serde_json::from_slice::<BrowserBody>(body).ok()? {
            BrowserBody::List {} => ChatImageAction::List,
            BrowserBody::Chat { id } if !id.is_empty() && id.len() <= 200
                && id.bytes().all(|b| b.is_ascii_graphic()) => ChatImageAction::Chat(id),
            BrowserBody::Project { path } if !path.trim().is_empty()
                && path.encode_utf16().count() <= 4096 && !path.chars().any(char::is_control) =>
                    ChatImageAction::Project(path),
            BrowserBody::Status {} => ChatImageAction::BrowserStatus,
            BrowserBody::Capture {} => ChatImageAction::BrowserCapture,
            BrowserBody::Navigate { url } => ChatImageAction::BrowserNavigate(browser_address(&url)?),
            BrowserBody::Dom {} => ChatImageAction::BrowserDom,
            BrowserBody::Inspect { x, y } if (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y) =>
                ChatImageAction::BrowserInspect { x, y },
            BrowserBody::Click { document, reference } if opaque_id(&document) && opaque_id(&reference) =>
                ChatImageAction::BrowserClick { document, reference },
            BrowserBody::Type { document, reference, text }
                if opaque_id(&document) && opaque_id(&reference)
                    && !text.is_empty() && text.encode_utf16().count() <= 4000
                    && !text.bytes().any(|b| matches!(b, 0..=8 | 11..=31 | 127)) =>
                ChatImageAction::BrowserType { document, reference, text },
            BrowserBody::Key { document, key } if opaque_id(&document) && browser_key(&key) =>
                ChatImageAction::BrowserKey { document, key },
            BrowserBody::Scroll { document, x, y }
                if opaque_id(&document) && (-2000..=2000).contains(&x) && (-2000..=2000).contains(&y) =>
                ChatImageAction::BrowserScroll { document, x, y },
            _ => return None,
        }),
        Channel::Desktop => Action::Desktop(match serde_json::from_slice::<DesktopBody>(body).ok()? {
            DesktopBody::Status {} => DesktopReadAction::Status,
            DesktopBody::Apps {} => DesktopReadAction::Apps,
            DesktopBody::Windows { app_id: app } if app_id(&app) => DesktopReadAction::Windows(app),
            DesktopBody::Open { app, window: Some(window) } if app_id(&app) && opaque_id(&window) =>
                DesktopReadAction::Focus { app, window },
            DesktopBody::Open { app, window: None } if launch_id(&app) =>
                DesktopReadAction::Launch { app },
            DesktopBody::Inspect { window_id } if opaque_id(&window_id) => DesktopReadAction::Inspect(window_id),
            DesktopBody::Capture { window_id } if opaque_id(&window_id) => DesktopReadAction::Capture(window_id),
            DesktopBody::Click { window, observation, reference: Some(reference), x: None, y: None }
                if observed(&window, &observation) && desktop_ref(&reference) =>
                DesktopReadAction::Invoke { window, observation, reference },
            DesktopBody::Click { window, observation, reference: None, x: Some(x), y: Some(y) }
                if observed(&window, &observation) && coordinate(x) && coordinate(y) =>
                DesktopReadAction::Point { window, observation, x, y },
            DesktopBody::Type { window, observation, reference, text }
                if observed(&window, &observation) && desktop_ref(&reference)
                    && DesktopReadAction::valid_text(&text) =>
                DesktopReadAction::Type { window, observation, reference, text },
            DesktopBody::Key { window, observation, reference, key, modifiers }
                if observed(&window, &observation) && desktop_ref(&reference)
                    && DesktopReadAction::valid_key(&key, &modifiers) =>
                DesktopReadAction::Key { window, observation, reference, key, modifiers },
            DesktopBody::Scroll { window, observation, x, y, delta_x, delta_y }
                if observed(&window, &observation) && coordinate(x) && coordinate(y)
                    && (-DELTA_LIMIT..=DELTA_LIMIT).contains(&delta_x)
                    && (-DELTA_LIMIT..=DELTA_LIMIT).contains(&delta_y) =>
                DesktopReadAction::Scroll { window, observation, x, y, delta_x, delta_y },
            DesktopBody::Drag { window, observation, x, y, to_x, to_y }
                if observed(&window, &observation) && [x, y, to_x, to_y].into_iter().all(coordinate) =>
                DesktopReadAction::Drag { window, observation, x, y, to_x, to_y },
            DesktopBody::Release {} => DesktopReadAction::Release,
            _ => return None,
        }),
    })
}

fn parse_headers(bytes: &[u8], port: u16, secret: &[u8; 32], max_body: usize) -> Result<usize, u16> {
    let mut headers = [httparse::EMPTY_HEADER; 5];
    let mut request = httparse::Request::new(&mut headers);
    if !bytes.starts_with(b"POST /call HTTP/1.1\r\n")
        || bytes.iter().filter(|&&b| b == b'\n').count() != 7
        || bytes.windows(2).filter(|p| *p == b"\r\n").count() != 7
        || request.parse(bytes).ok() != Some(httparse::Status::Complete(bytes.len()))
        || request.method != Some("POST") || request.path != Some("/call")
        || request.version != Some(1) || request.headers.len() != 5
    {
        return Err(403);
    }
    // Exactly five distinct fields. This excludes Origin, duplicate lengths,
    // alternate hosts, additional authorization and transfer encodings.
    let field = |name: &str| request.headers.iter().find(|h| h.name.eq_ignore_ascii_case(name))
        .map(|h| h.value).ok_or(403u16);
    let authorization = field("Authorization")?;
    let digest: [u8; 32] = Sha256::digest(authorization).into();
    if !bool::from(secret.ct_eq(&digest))
        || field("Host")? != format!("127.0.0.1:{port}").as_bytes()
        || field("Content-Type")? != b"application/json"
        || field("Connection")? != b"close"
    {
        return Err(403);
    }
    let length = field("Content-Length")?;
    if length.is_empty() || length[0] == b'0' || !length.iter().all(u8::is_ascii_digit) {
        return Err(400);
    }
    let size = std::str::from_utf8(length).ok().and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n <= max_body).ok_or(413u16)?;
    Ok(size)
}

pub(super) fn connected(stream: &TcpStream) -> bool {
    // A FIN, reset or additional bytes (HTTP pipelining) cancel the only call.
    matches!(stream.peek(&mut [0u8; 1]), Err(e) if e.kind() == io::ErrorKind::WouldBlock)
}

pub(super) fn read(
    mut stream: &TcpStream,
    channel: Channel,
    port: u16,
    secret: &[u8; 32],
    live: impl Fn() -> bool,
) -> Result<Action, u16> {
    let deadline = Instant::now() + Duration::from_secs(7);
    let max_body = match channel {
        Channel::Workspace(_) => MAX_FRAME_BYTES,
        Channel::Discovery => discovery_server::MAX_FRAME_BYTES,
        _ => BODY_BYTES,
    };
    let mut bytes = Zeroizing::new(vec![0u8; HEADER_BYTES + max_body]);
    let mut used = 0usize;
    let mut bounds = None;
    while Instant::now() < deadline && live() {
        let start = used.saturating_sub(3);
        match stream.read(&mut bytes[used..]) {
            Ok(0) => return Err(400),
            Ok(n) => used += n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Err(400),
        }
        if bounds.is_none() {
            if let Some(at) = bytes[start..used].windows(4).position(|part| part == b"\r\n\r\n") {
                let end = start + at + 4;
                if end > HEADER_BYTES { return Err(413); }
                let size = parse_headers(&bytes[..end], port, secret, max_body)?;
                bounds = Some((end, end + size));
            } else if used >= HEADER_BYTES {
                return Err(413);
            }
        }
        if let Some((offset, end)) = bounds {
            if used > end { return Err(400); }
            if used == end {
                if !connected(stream) { return Err(400); }
                return action(channel, &bytes[offset..end]).ok_or(400);
            }
        }
    }
    Err(409)
}

struct Limited(Zeroizing<Vec<u8>>, usize);
impl Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.1 - self.0.len() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

// None means no reply was attempted. Some(false) means a reply may have
// already been partially written, so a second HTTP response is forbidden.
pub(super) fn discovery_result(
    socket: &TcpStream, value: Value, search: bool, live: impl Fn() -> bool,
) -> Option<bool> {
    let limit = if search { discovery_server::MAX_SEARCH_BYTES } else { discovery_server::MAX_FRAME_BYTES };
    if !value.is_object() || discovery_result_wire_bytes(&value) > limit { return None; }
    let envelope = serde_json::json!({ "result": value });
    let body = Zeroizing::new(js_stringify(&envelope).ok()?);
    if body.len() > limit || !live() { return None; }
    match reply(socket, 200, body.as_bytes(), live) {
        Delivery::Sent => Some(true),
        Delivery::Partial => Some(false),
        Delivery::Unsent => None,
    }
}

pub(super) fn discovery_unknown(socket: &TcpStream) {
    let body = br#"{"result":{"outcome":"unknown","error":"No final receipt was received. The operation may have executed. It was not retried. Reconnect and review before further calls."}}"#;
    reply(socket, 200, body, || true);
}

enum Delivery { Unsent, Partial, Sent }

fn reply(mut socket: &TcpStream, code: u16, body: &[u8], live: impl Fn() -> bool) -> Delivery {
    let mut delivery = Delivery::Unsent;
    if socket.set_nonblocking(true).is_err() { return delivery; }
    let status = match code {
        200 => "200 OK",
        400 => "400 Bad Request",
        403 => "403 Forbidden",
        413 => "413 Content Too Large",
        429 => "429 Too Many Requests",
        _ => "409 Conflict",
    };
    let headers = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let deadline = Instant::now() + Duration::from_secs(4);
    for mut slice in [headers.as_bytes(), body] {
        while !slice.is_empty() {
            if Instant::now() >= deadline || !live() { return delivery; }
            match socket.write(&slice[..slice.len().min(64 * 1024)]) {
                Ok(0) => return delivery,
                Ok(n) => {
                    delivery = Delivery::Partial;
                    slice = &slice[n..];
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(5)),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return delivery,
            }
        }
    }
    Delivery::Sent
}

pub(super) fn result(socket: &TcpStream, value: Value, live: impl Fn() -> bool) {
    bounded_result(socket, value, OUTPUT_BYTES, live)
}

pub(super) fn workspace_result(socket: &TcpStream, value: Value, live: impl Fn() -> bool) {
    bounded_result(socket, value, MAX_RESULT_BYTES + br#"{"result":}"#.len(), live)
}

fn bounded_result(socket: &TcpStream, value: Value, limit: usize, live: impl Fn() -> bool) {
    #[derive(Serialize)]
    struct Response<'a> { result: &'a Value }
    let mut packet = Limited(Zeroizing::new(Vec::new()), limit);
    if !value.is_object() || serde_json::to_writer(&mut packet, &Response { result: &value }).is_err() {
        return error(socket, 413, "Tool result unavailable or too large.");
    }
    reply(socket, 200, &packet.0, live);
}

pub(super) fn error(socket: &TcpStream, code: u16, message: &'static str) {
    let message = if message.is_empty() || message.len() > 400 || message.chars().any(char::is_control) {
        "Tool unavailable."
    } else {
        message
    };
    let body = serde_json::json!({ "error": message }).to_string();
    reply(socket, code, body.as_bytes(), || true);
}
