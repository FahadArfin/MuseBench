//! Chat browser tools and Desktop Assist run in separate stdio processes. These
//! helpers share framing and loopback HTTP, never a token or tool registry.
use super::native_control::{
    Dispatch, Job, LocalTransport, envelope, error, id, params, result, serve_local, tool_error,
};
use serde_json::{Value, json};
use std::{
    io,
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
use zeroize::Zeroizing;

#[path = "../../shared/desktop_input.rs"]
pub(super) mod desktop_input;

const FRAME: usize = 16 * 1024;
const REPLY: usize = 13 * 1024 * 1024;
const IMAGE: usize = 12 * 1024 * 1024;
const METADATA: usize = 128 * 1024;

pub(super) trait Service {
    const SERVER: &'static str;
    const PREFIX: &'static str;
    const ENDPOINT: &'static str;
    const TOKEN: &'static str;
    const INSTRUCTIONS: &'static str;
    const TOOLS: &'static [Tool];
    const INVALID: &'static str;
    const UNAVAILABLE: &'static str;
    const EXPIRED: &'static str;
    const STDIO_FRAME: usize = FRAME;
    fn operation(name: &'static str) -> &'static str { name }
    fn destructive(tool: &Tool) -> bool { !tool.read }
    fn extra_fields(_name: &str) -> &'static [(&'static str, Input)] { &[] }
    fn optional(_name: &str, _field: &str) -> bool { false }
    fn valid_arguments(_name: &str, _args: &Value) -> bool { true }
    fn content(name: &str, request: &Value, value: Value) -> Option<Value>;
}

// Fields are required by default. Listing, admission and forwarding use the
// same field definitions and preserve omission of optional arguments.
#[derive(Clone, Copy)]
pub(super) enum Input {
    Text(usize),
    OpaqueId,
    UnitCoordinate,
    WindowCoordinate,
    Integer(i32, i32),
    Choice(&'static [&'static str]),
    Choices(&'static [&'static str], usize),
}

impl Input {
    fn schema(self) -> Value {
        match self {
            Self::Text(max) => json!({"type":"string","minLength":1,"maxLength":max}),
            Self::OpaqueId => json!({"type":"string","minLength":32,"maxLength":32,"pattern":"^[0-9a-f]{32}$"}),
            Self::UnitCoordinate => json!({"type":"number","minimum":0,"exclusiveMaximum":1}),
            Self::WindowCoordinate => json!({"type":"number","minimum":0,"maximum":1}),
            Self::Integer(min, max) => json!({"type":"integer","minimum":min,"maximum":max}),
            Self::Choice(values) => json!({"type":"string","enum":values}),
            Self::Choices(values, max) => json!({
                "type":"array","items":{"type":"string","enum":values},"maxItems":max,"uniqueItems":true
            }),
        }
    }

    pub(super) fn accepts(self, value: &Value) -> bool {
        match self {
            Self::Text(max) => bounded(value, max),
            Self::OpaqueId => value.as_str().is_some_and(|id| id.len() == 32
                && id.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))),
            Self::UnitCoordinate => value.as_f64().is_some_and(|n| (0.0..1.0).contains(&n)),
            Self::WindowCoordinate => value.as_f64().is_some_and(desktop_input::coordinate),
            Self::Integer(min, max) => value.as_f64().is_some_and(|n| n.fract() == 0.0
                && (f64::from(min)..=f64::from(max)).contains(&n)),
            Self::Choice(values) => value.as_str().is_some_and(|s| values.contains(&s)),
            Self::Choices(values, max) => value.as_array().is_some_and(|entries| {
                entries.len() <= max && entries.iter().enumerate().all(|(index, entry)| {
                    Self::Choice(values).accepts(entry) && !entries[..index].contains(entry)
                })
            }),
        }
    }
}

pub(super) struct Tool {
    pub(super) name: &'static str,
    pub(super) description: &'static str,
    pub(super) field: Option<(&'static str, usize)>,
    pub(super) read: bool,
}

impl Tool {
    fn fields<S: Service>(&self) -> impl Iterator<Item = (&'static str, Input)> {
        self.field.into_iter().map(|(key, limit)| (key, Input::Text(limit)))
            .chain(S::extra_fields(self.name).iter().copied())
    }

    fn schema<S: Service>(&self) -> Value {
        let mut properties = json!({});
        let mut required = Vec::new();
        for (field, input) in self.fields::<S>() {
            properties[field] = input.schema();
            if !S::optional(self.name, field) { required.push(field); }
        }
        json!({
            "name": format!("{}{}", S::PREFIX, self.name), "description": self.description,
            "inputSchema": {"type":"object","properties":properties,"required":required,"additionalProperties":false},
            "annotations": {"readOnlyHint":self.read,"destructiveHint":S::destructive(self),"idempotentHint":self.read,"openWorldHint":true}
        })
    }

    fn accepts<S: Service>(&self, args: &Value) -> bool {
        let Some(map) = args.as_object() else { return false };
        map.keys().all(|key| self.fields::<S>().any(|(field, _)| field == key))
            && self.fields::<S>().all(|(key, input)| match map.get(key) {
                Some(value) => input.accepts(value),
                None => S::optional(self.name, key),
            })
            && S::valid_arguments(self.name, args)
    }
}

pub(super) fn bounded(value: &Value, limit: usize) -> bool {
    value.as_str().is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= limit)
}

fn dispatch<S: Service>(job: Job, initialized: &mut bool) -> Dispatch {
    let Job::Message(message) = job else { return Dispatch::Silent };
    if !envelope(&message) {
        return Dispatch::Reply(error(Value::Null, -32600, "Invalid request."));
    }
    let Some(key) = message.get("id").and_then(id) else { return Dispatch::Silent };
    let p = &message["params"];
    let reply = match message["method"].as_str() {
        Some("initialize") => {
            if *initialized || !p.is_object() || !p["protocolVersion"].is_string() {
                error(key, -32602, "Invalid initialization.")
            } else {
                *initialized = true;
                let version = match p["protocolVersion"].as_str() {
                    Some(v @ ("2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25")) => v,
                    _ => "2025-11-25",
                };
                result(key, json!({
                    "protocolVersion":version, "capabilities":{"tools":{}},
                    "serverInfo":{"name":S::SERVER,"version":"1.0.0"},
                    "instructions":S::INSTRUCTIONS
                }))
            }
        }
        Some("ping") => result(key, json!({})),
        _ if !*initialized => error(key, -32002, "Initialize first."),
        Some("tools/list") => {
            if message.get("params").is_some() && !params(p, &[]) {
                error(key, -32602, "Invalid tool list.")
            } else {
                result(key, json!({"tools": S::TOOLS.iter().map(|tool| tool.schema::<S>()).collect::<Vec<_>>() }))
            }
        }
        Some("tools/call") => {
            if params(p, &["name", "arguments"]) {
                let name = p["name"].as_str().and_then(|name| name.strip_prefix(S::PREFIX));
                if let Some(tool) = S::TOOLS.iter().find(|t| Some(t.name) == name && t.accepts::<S>(&p["arguments"])) {
                    return Dispatch::Call(key, tool.name.into(), p["arguments"].clone());
                }
            }
            error(key, -32602, S::INVALID)
        }
        _ => error(key, -32601, "Method not found."),
    };
    Dispatch::Reply(reply)
}

struct Connection {
    port: u16,
    token: Zeroizing<String>,
}

impl Connection {
    fn from_environment<S: Service>() -> Option<Self> {
        let endpoint = std::env::var(S::ENDPOINT).ok()?;
        let digits = endpoint.strip_prefix("http://127.0.0.1:")?.strip_suffix("/call")?;
        let port = digits.parse::<u16>().ok()?;
        if port == 0 || digits != port.to_string() { return None; }
        let token = Zeroizing::new(std::env::var(S::TOKEN).ok()?);
        // A canonical unpadded base64url encoding of 32 bytes has two zero
        // trailing bits. Never treat strings supplied in tool input as tokens.
        if token.len() != 43
            || !token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || !b"AEIMQUYcgkosw048".contains(&token.as_bytes()[42])
        {
            return None;
        }
        Some(Self { port, token })
    }

    async fn call<S: Service>(&self, name: &str, mut args: Value) -> Option<Value> {
        let tool = S::TOOLS.iter().find(|t| t.name == name && t.accepts::<S>(&args))?;
        let mut request = json!({"type":S::operation(tool.name)});
        for (key, input) in tool.fields::<S>() {
            if args.get(key).is_none() { continue; }
            // JSON Schema also accepts integral numbers written as 1.0.
            // The relay expects canonical integers after the range check.
            request[key] = match input {
                Input::Integer(..) => Value::from(args[key].as_f64()? as i32),
                _ => args[key].take(),
            };
        }
        let body = Zeroizing::new(serde_json::to_vec(&request).ok()?);
        if body.len() > FRAME || body.windows(self.token.len()).any(|s| s == self.token.as_bytes()) {
            return None;
        }

        // No resolver, proxy, redirects, background HTTP driver or retries.
        // Dropping this future on cancellation/EOF closes the approval socket.
        let remote = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let mut socket = TcpStream::connect(remote).await.ok()?;
        if socket.peer_addr().ok()? != remote
            || socket.local_addr().ok()?.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST)
        {
            return None;
        }
        let headers = Zeroizing::new(format!(
            "POST /call HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.port, self.token.as_str(), body.len(),
        ));
        socket.write_all(headers.as_bytes()).await.ok()?;
        drop(headers);
        socket.write_all(&body).await.ok()?;
        let (status, reply) = read_response(&mut socket).await?;
        let Value::Object(mut packet) = reply else { return None };
        if packet.len() != 1 { return None; }
        if let Some(reason) = packet.get("error").and_then(Value::as_str) {
            if reason.is_empty() || reason.contains(self.token.as_str())
                || reason.to_ascii_lowercase().contains("bearer ")
            {
                return None;
            }
            let message = reason.chars().filter(|c| !c.is_control()).take(400).collect::<String>();
            return Some(tool_error(&message));
        }
        if status != 200 { return None; }
        let value = packet.remove("result")?;
        S::content(tool.name, &request, value)
    }
}

fn parse_headers(bytes: &[u8]) -> Option<(u16, usize)> {
    let mut lines = std::str::from_utf8(bytes).ok()?.split("\r\n");
    let (code, _) = lines.next()?.strip_prefix("HTTP/1.1 ")?.split_once(' ')?;
    let status = code.parse::<u16>().ok()?;
    if code.len() != 3 || !matches!(status, 200 | 400..=599) { return None; }
    let mut length = None;
    let mut json = false;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        let value = value.trim();
        if name.is_empty() || !name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
            return None;
        }
        match name.to_ascii_lowercase().as_str() {
            "content-type" => {
                if json || !value.split(';').next()?.trim().eq_ignore_ascii_case("application/json") {
                    return None;
                }
                json = true;
            }
            "content-length" => {
                if length.is_some() || !value.bytes().all(|c| c.is_ascii_digit()) { return None; }
                length = Some(value.parse::<usize>().ok()?);
            }
            "transfer-encoding" | "content-encoding" | "location" => return None,
            _ => {}
        }
    }
    if !json { return None; }
    Some((status, length.filter(|&n| n != 0 && n <= REPLY)?))
}

async fn read_response(socket: &mut TcpStream) -> Option<(u16, Value)> {
    let mut buffer = [0u8; 4096];
    let mut used = 0usize;
    let end = loop {
        let n = socket.read(&mut buffer[used..]).await.ok()?;
        if n == 0 { return None; }
        let start = used.saturating_sub(3);
        used += n;
        if let Some(i) = buffer[start..used].windows(4).position(|w| w == b"\r\n\r\n") {
            break start + i;
        }
        if used == buffer.len() { return None; }
    };
    let (status, length) = parse_headers(&buffer[..end])?;
    let prefix = &buffer[end + 4..used];
    if prefix.len() > length { return None; }
    let mut body = Zeroizing::new(vec![0; length]);
    body[..prefix.len()].copy_from_slice(prefix);
    socket.read_exact(&mut body[prefix.len()..]).await.ok()?;
    Some((status, serde_json::from_slice(&body).ok()?))
}


#[derive(Clone, Copy)]
pub(super) enum Image {
    ChatJpeg,
    WindowPng,
}

fn sextet(b: u8) -> Option<u8> {
    Some(match b {
        b'A'..=b'Z' => b - b'A',
        b'a'..=b'z' => b - b'a' + 26,
        b'0'..=b'9' => b - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        _ => return None,
    })
}

fn canonical_base64(data: &str, image: Image) -> bool {
    if data.len() < 8 || data.len() % 4 != 0 { return false; }
    let encoded = data.trim_end_matches('=');
    let padding = data.len() - encoded.len();
    if padding > 2 || !encoded.bytes().all(|b| sextet(b).is_some()) { return false; }
    let mut tail = 0u32;
    for &byte in &encoded.as_bytes()[encoded.len() - 4..] {
        tail = (tail << 6) | u32::from(sextet(byte).unwrap());
    }
    let unused = padding * 2;
    if tail & ((1 << unused) - 1) != 0 { return false; }
    let end = (tail >> unused) & 0xffff;
    match image {
        Image::ChatJpeg => data.starts_with("/9j/") && end == 0xffd9,
        Image::WindowPng => data.starts_with("iVBORw0KGgoAAAANSUhEU") && end == 0x6082,
    }
}

// Decode only the signature and IHDR fields. A capture must describe exactly
// the dimensions of the approved window image delivered to the model.
fn png_size_matches(data: &str, value: &Value) -> bool {
    let Some(head) = data.as_bytes().get(..32) else { return false };
    let mut bytes = [0u8; 24];
    for (input, output) in head.chunks_exact(4).zip(bytes.chunks_exact_mut(3)) {
        let mut word = 0u32;
        for &digit in input {
            let Some(n) = sextet(digit) else { return false };
            word = (word << 6) | u32::from(n);
        }
        output.copy_from_slice(&word.to_be_bytes()[1..]);
    }
    let w = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
    let h = u32::from_be_bytes(bytes[20..24].try_into().unwrap());
    &bytes[..16] == b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR" && w > 0 && h > 0
        && value["width"].as_u64() == Some(u64::from(w))
        && value["height"].as_u64() == Some(u64::from(h))
}

pub(super) fn render(mut value: Value, envelope: &str, image: Option<Image>) -> Option<Value> {
    let part = if let Some(format) = image {
        let (prefix, mime) = match format {
            Image::ChatJpeg => ("data:image/jpeg;base64,", "image/jpeg"),
            Image::WindowPng => ("data:image/png;base64,", "image/png"),
        };
        let fields = value.as_object_mut()?;
        fields.remove("thumbnailDataUrl");
        let Value::String(mut data) = fields.remove("imageDataUrl")? else { return None };
        if data.len() > IMAGE { return None; }
        let base64 = data.strip_prefix(prefix)?;
        if !canonical_base64(base64, format)
            || matches!(format, Image::WindowPng) && !png_size_matches(base64, &value)
        {
            return None;
        }
        data.drain(..prefix.len());
        let mut item = json!({"type":"image","mimeType":mime});
        item["data"] = Value::String(data);
        Some(item)
    } else {
        if value.get("imageDataUrl").is_some() || value.get("thumbnailDataUrl").is_some() {
            return None;
        }
        None
    };
    let mut metadata = json!({});
    metadata[envelope] = value;
    let text = serde_json::to_string(&metadata).ok()?;
    if text.len() > METADATA {
        return Some(tool_error("Metadata output limit exceeded."));
    }
    let mut output = json!({"content":[{"type":"text","text":text}]});
    if let Some(part) = part {
        output["content"].as_array_mut()?.push(part);
    }
    Some(output)
}

pub(super) fn run<S: Service>() -> io::Result<()> {
    let connection = Connection::from_environment::<S>()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, S::UNAVAILABLE))?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let session = &connection;
    let result = runtime.block_on(serve_local(
        tokio::io::stdin(),
        tokio::io::stdout(),
        move |name, args| async move {
            // The host reserves up to two minutes for the user to approve.
            match timeout(Duration::from_secs(125), session.call::<S>(&name, args)).await {
                Ok(Some(value)) => value,
                Ok(None) => tool_error(S::UNAVAILABLE),
                Err(_) => tool_error(S::EXPIRED),
            }
        },
        LocalTransport {
            dispatch: dispatch::<S>,
            frame_limit: S::STDIO_FRAME,
            pending_limit: 4,
            reply_limit: REPLY,
            strict_frames: true,
            forbidden_output: Some(connection.token.as_str()),
        },
    ));
    runtime.shutdown_timeout(Duration::ZERO);
    result
}
