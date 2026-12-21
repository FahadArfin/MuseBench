use super::*;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::time::{Duration, Instant};

const MAX_HEAD: usize = 8192;
const MAX_BODY: usize = 70_000;

struct DeadlineSocket {
    io: TcpStream,
    until: Instant,
}
impl DeadlineSocket {
    fn remaining(&self) -> std::io::Result<Duration> {
        self.until
            .checked_duration_since(Instant::now())
            .filter(|v| !v.is_zero())
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "Pairing request timed out")
            })
    }
}
impl Read for DeadlineSocket {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.io.set_read_timeout(Some(self.remaining()?))?;
        self.io.read(buf)
    }
}
impl Write for DeadlineSocket {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.io.set_write_timeout(Some(self.remaining()?))?;
        self.io.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.io.flush()
    }
}

type Reply = (u16, Value);

fn error(code: u16, reason: &str) -> Reply {
    (code, serde_json::json!({"error":reason}))
}

fn request<R: Read>(stream: &mut R, shared: &Arc<Shared>, profile: &Arc<OrdinaryProfile>, read: &mut Option<(String, Option<String>)>, receipt: &mut Option<companion::ReceiptDelivery>, delivery: &mut Option<companion::DeliveryOwner>) -> Reply {
    let epoch = shared.code.epoch();
    let mut bytes = Zeroizing::new(Vec::new());
    let end = loop {
        if let Some(at) = bytes.windows(4).position(|v| v == b"\r\n\r\n") {
            break at + 4;
        }
        if bytes.len() >= MAX_HEAD {
            return error(400, "Request headers are too large.");
        }
        let mut buf = [0u8; 1024];
        let Ok(n) = stream.read(&mut buf) else {
            return error(400, "Could not read the pairing request.");
        };
        if n == 0 {
            return error(400, "Incomplete pairing request.");
        }
        bytes.extend_from_slice(&buf[..n]);
    };
    if end > MAX_HEAD {
        return error(400, "Request headers are too large.");
    }
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut parsed = httparse::Request::new(&mut headers);
    if !matches!(
        parsed.parse(&bytes[..end]),
        Ok(httparse::Status::Complete(_))
    ) {
        return error(400, "Invalid request.");
    }
    if parsed.headers.iter().any(|h| {
        h.name.eq_ignore_ascii_case("origin") || h.name.eq_ignore_ascii_case("sec-fetch-site")
    }) {
        return error(403, "Use the paired MuseBench app.");
    }
    let pairing_route = parsed.method == Some("POST") && parsed.path == Some("/v1/pair");
    let state_route = parsed.method == Some("GET") && parsed.path == Some("/v1/state");
    let receipt_route = parsed.method == Some("GET") && parsed.path.is_some_and(|p| p == "/v1/receipt" || p.starts_with("/v1/receipt?"));
    let read_route = state_route || receipt_route
        || parsed.method == Some("GET") && parsed.path.is_some_and(|p| p.starts_with("/v1/chat?"));
    let command_route = parsed.method == Some("POST") && parsed.path == Some("/v1/command");
    let single = |key: &str| {
        let mut values = parsed
            .headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case(key));
        let value = values
            .next()
            .and_then(|h| std::str::from_utf8(h.value).ok())?;
        values.next().is_none().then_some(value)
    };
    if single("Host") != Some(shared.authority.as_str())
        || !read_route && single("Content-Type") != Some("application/json")
        || parsed
            .headers
            .iter()
            .any(|h| h.name.eq_ignore_ascii_case("transfer-encoding"))
    {
        return error(400, "Invalid local pairing request.");
    }
    let token = single("Authorization")
        .and_then(|v| v.strip_prefix("Bearer "))
        .filter(|v| {
            v.len() == 43
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        });
    if read_route {
        if bytes.len() != end
            || parsed
                .headers
                .iter()
                .any(|h| h.name.eq_ignore_ascii_case("content-length"))
                && single("Content-Length") != Some("0")
        {
            return error(400, "Invalid companion request.");
        }
        let Some(bearer) = token else {
            return error(401, "Pair this device again.");
        };
        let hash: [u8; 32] = Sha256::digest(bearer.as_bytes()).into();
        if receipt_route {
            return companion::lookup_receipt(profile, shared, hash, parsed.path.unwrap_or_default(), epoch, receipt);
        }
        return companion::handle(
            profile,
            shared,
            hash,
            parsed.path.unwrap_or_default(),
            None,
            epoch,
            state_route && single("X-MuseBench-Snapshot") == Some("1"),
            read,
            delivery,
        );
    }
    let Some(size) = single("Content-Length")
        .and_then(|n| n.parse::<usize>().ok())
        .filter(|n| *n <= MAX_BODY)
    else {
        return error(413, "Invalid request size.");
    };
    let Some(bearer) = token else {
        return error(401, "Pairing expired or already used.");
    };
    let hash: [u8; 32] = Sha256::digest(bearer.as_bytes()).into();
    if bytes.len() > end + size {
        return error(400, "Invalid request length.");
    }
    let previous = bytes.len();
    bytes.resize(end + size, 0);
    if stream.read_exact(&mut bytes[previous..]).is_err() {
        return error(400, "Incomplete request.");
    }
    // Drain the bounded POST before closing so Winsock delivers the JSON rejection to the client.
    // Authorization distinguishes revocation from a temporarily disabled Code session.
    if command_route {
        return companion::handle(
            profile,
            shared,
            hash,
            "/v1/command",
            Some(&bytes[end..]),
            epoch,
            false,
            read,
            delivery,
        );
    }
    if !pairing_route {
        return error(404, "Unknown companion route.");
    }
    let Ok(json) = serde_json::from_slice::<Value>(&bytes[end..]) else {
        return error(400, "Invalid JSON.");
    };
    let Some(name) = json["name"]
        .as_str()
        .filter(|v| v.encode_utf16().count() <= 80 && !v.trim().is_empty())
    else {
        return error(400, "Enter a device name.");
    };
    redeem(profile, shared, hash, name)
}

fn authorize_pair_delivery(profile: &Arc<OrdinaryProfile>, shared: &Shared, result: &Value) -> Result<(), Reply> {
    let unavailable = || error(503, "The saved pairing could not be confirmed.");
    let token = result["token"].as_str().ok_or_else(unavailable)?;
    let device = result["deviceId"].as_str().ok_or_else(unavailable)?;
    let hash: [u8;32] = Sha256::digest(token.as_bytes()).into();
    match device_record(profile, shared, &hash) {
        Ok(Some((id, _))) if id == device => {
            if shared.stopping.load(Ordering::Acquire) || !shared.endpoint.current() {
                return Err(unavailable());
            }
            Ok(())
        }
        Ok(_) => Err(error(401, "Pair this device again.")),
        Err(_) => Err(unavailable()),
    }
}

pub(super) fn serve(
    io: TcpStream,
    tls: &Arc<rustls::ServerConfig>,
    shared: &Arc<Shared>,
    profile: &Arc<OrdinaryProfile>,
) {
    if !shared.endpoint.accepts(&io) {
        return;
    }
    // Winsock accept inherits the listening socket's nonblocking mode. TLS exchanges use absolute bounded I/O.
    if io.set_nonblocking(false).is_err() {
        return;
    }
    let _ = io.set_nodelay(true);
    let Ok(connection) = rustls::ServerConnection::new(tls.clone()) else {
        return;
    };
    let mut tls = rustls::StreamOwned::new(
        connection,
        DeadlineSocket {
            io,
            until: Instant::now() + Duration::from_secs(10),
        },
    );
    let code_at_accept = shared.code.epoch();
    let mut read = None;
    let mut receipt = None;
    let mut delivery = None;
    let (mut code, mut result) = request(&mut tls, shared, profile, &mut read, &mut receipt, &mut delivery);
    if let Some(guard) = &receipt {
        // This response is independent of snapshot publication. Revalidate
        // the exact protected receipt owner immediately before serialization.
        (code, result) = guard.response(profile, shared);
    }
    let paired = code == 200 && result.get("token").is_some();
    let mut body = serde_json::to_vec(&result).ok().map(Zeroizing::new);
    if matches!(code, 200 | 202) {
        // The payload can be large. Check the protected delivery owner after
        // serialization, immediately before writing any success bytes.
        // This cannot undo an already admitted command or its receipt.
        let authorized = if paired {
            authorize_pair_delivery(profile, shared, &result)
        } else if shared.stopping.load(Ordering::Acquire) {
            Err(error(503, "The desktop could not confirm this request."))
        } else if code_at_accept != shared.code.epoch() {
            Err(companion::code_disabled())
        } else if let Some(guard) = &delivery {
            guard.authorize(profile, shared)
        } else if let Some(guard) = &receipt {
            guard.authorize(profile, shared)
        } else {
            Err(error(503, "The desktop could not confirm this request."))
        };
        if let Err(reply) = authorized {
            (code, result) = reply;
            body = serde_json::to_vec(&result).ok().map(Zeroizing::new);
        }
    }
    let reason = match code {
        200 => "OK",
        202 => "Accepted",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Content Too Large",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Bad Request",
    };
    let mut sent = false;
    if let Some(body) = body {
        if write!(tls,"HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",body.len()).is_ok() &&
            tls.write_all(&body).is_ok() { sent = tls.flush().is_ok(); }
    }
    if let Some((device, activity)) = read {
        let current = sent && code == 200 && (activity.is_none()
            || delivery.as_ref().is_some_and(|guard| guard.authorize(profile, shared).is_ok()));
        // A revocation while the write was in flight must not publish a new
        // usable snapshot for the revoked device.
        shared.code.finish_read(code_at_accept, device, activity, current, &result);
    }
    if paired && !(sent && code == 200) {
        // The device is already persisted. Never issue a second credential
        // automatically after an interrupted response.
        shared.delivery_failed.store(true, Ordering::Release);
    }
    tls.conn.send_close_notify();
    let _ = tls.flush();
    let _ = tls.sock.io.shutdown(Shutdown::Both);
}
