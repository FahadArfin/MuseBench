use super::{OrdinarySourceRoots, OrdinarySpacesOwner, ProfileError};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
mod dispatch {
    include!("ordinary_spaces_hub_dispatch.rs");
}
mod artifact {
    include!("ordinary_spaces_hub_artifact.rs");
}
const BODY: usize = 800 * 1024;
const HEADER: usize = 16 * 1024;
const RESPONSE: usize = 8 * 1024 * 1024;
pub(super) fn local_member_action(db:&rusqlite::Connection, input:&Value, member:&super::library::LocalMembership, at:&str)->Result<Value,ProfileError>{
    dispatch::authenticated(db,input,&member.space,&member.token_hash,at).map_err(|_|ProfileError::InvalidRequest)
}
pub(super) fn validated_artifact(input:&Value)->Result<Value,ProfileError>{
    let data=artifact::normalize(input).map_err(|_|ProfileError::InvalidRequest)?;
    serde_json::from_str(&data).map_err(|_|ProfileError::InvalidRequest)
}
type HubResult<T> = Result<T, HubError>;
#[derive(Clone, Copy, Debug)]
struct HubError(u16, &'static str, &'static str);
const INPUT: HubError = HubError(400, "INVALID_INPUT", "Invalid Spaces request.");
const STORE: HubError = HubError(503, "CLOSED", "The Spaces database is unavailable.");
const TIMEOUT: HubError = HubError(408, "REQUEST_TIMEOUT", "Spaces request timed out.");
const TOO_LARGE: HubError = HubError(413, "BODY_TOO_LARGE", "Request exceeds 800 KiB.");
impl From<rusqlite::Error> for HubError {
    fn from(_: rusqlite::Error) -> Self {
        STORE
    }
}

pub(super) struct LocalHub {
    port: u16,
    stop: Arc<AtomicBool>,
    workers: Vec<JoinHandle<()>>,
}
impl LocalHub {
    pub(super) fn start(roots: OrdinarySourceRoots, port: u16) -> Result<Self, ProfileError> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))
            .map_err(|error| match error.kind() {
                std::io::ErrorKind::AddrInUse => ProfileError::Collision,
                _ => ProfileError::CreationFailed,
            })?;
        let owner = OrdinarySpacesOwner::open_existing_for_hub(roots)?;
        let origin = format!(
            "http://{}",
            listener
                .local_addr()
                .map_err(|_| ProfileError::CreationFailed)?
        );
        Self::listen(listener, move |input, token, deadline| {
            owner.revalidate().map_err(|_| STORE)?;
            let _pinned = owner
                .pin_hub_config(&origin)
                .map_err(|_| STORE)?
                .ok_or(STORE)?;
            owner
                .with_hub_database(deadline, |db| Ok(dispatch::run(db, input, token)))
                .map_err(|_| STORE)?
        })
    }
    fn listen<F>(listener: TcpListener, dispatch: F) -> Result<Self, ProfileError>
    where
        F: Fn(&Value, Option<&str>, Instant) -> HubResult<Value> + Send + Sync + 'static,
    {
        let addr = listener
            .local_addr()
            .map_err(|_| ProfileError::CreationFailed)?;
        if addr.ip() != Ipv4Addr::LOCALHOST {
            return Err(ProfileError::InvalidRequest);
        }
        listener
            .set_nonblocking(true)
            .map_err(|_| ProfileError::CreationFailed)?;
        let listener = Arc::new(listener);
        let dispatch = Arc::new(dispatch);
        let mut hub = Self {
            port: addr.port(),
            stop: Default::default(),
            workers: vec![],
        };
        // Only four accepted requests can hold buffers or database connections at once.
        for _ in 0..4 {
            let (listener, stop, dispatch) = (listener.clone(), hub.stop.clone(), dispatch.clone());
            let handle = thread::Builder::new()
                .name("musebench-spaces-loopback".into())
                .spawn(move || {
                    while !stop.load(Ordering::Acquire) {
                        match listener.accept() {
                            Ok((mut socket, peer)) if peer.ip().is_loopback() => {
                                let deadline = Instant::now() + Duration::from_secs(10);
                                if socket.set_nonblocking(false).is_err()
                                    || socket
                                        .set_read_timeout(Some(Duration::from_millis(200)))
                                        .is_err()
                                    || socket
                                        .set_write_timeout(Some(Duration::from_millis(200)))
                                        .is_err()
                                {
                                    continue;
                                }
                                let result = request(&mut socket, addr.port(), &stop, deadline)
                                    .and_then(|(input, token)| {
                                        if stop.load(Ordering::Acquire)
                                            || Instant::now() >= deadline
                                        {
                                            return Err(TIMEOUT);
                                        }
                                        dispatch(&input, token.as_deref(), deadline)
                                    });
                                // Dispatch may already have committed. A failed reply
                                // cannot be rolled back here. The client treats a
                                // missing mutation response as an unknown outcome
                                // and fences further writes pending recovery.
                                let _ = respond(&mut socket, result, &stop, deadline);
                            }
                            Ok(_) => {}
                            Err(_) => thread::park_timeout(Duration::from_millis(50)),
                        }
                    }
                })
                .map_err(|_| ProfileError::CreationFailed)?;
            hub.workers.push(handle);
        }
        Ok(hub)
    }
    pub(super) fn port(&self) -> u16 {
        self.port
    }
}
impl Drop for LocalHub {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        for worker in &self.workers {
            worker.thread().unpark();
        }
        for worker in self.workers.drain(..) {
            // Drop cannot return a worker panic to its caller. Join every
            // worker even if one panicked; socket waits observe stop and
            // dispatch has a deadline, but OS I/O can still delay shutdown.
            let _ = worker.join();
        }
    }
}
struct Timed<'a> {
    stream: &'a TcpStream,
    stop: &'a AtomicBool,
    deadline: Instant,
}
impl Read for Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        loop {
            if self.stop.load(Ordering::Acquire) || Instant::now() >= self.deadline {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            match self.stream.read(buf) {
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                v => return v,
            }
        }
    }
}
fn line(input: &mut impl BufRead, budget: &mut usize) -> HubResult<String> {
    let mut buf = vec![];
    loop {
        let data = input.fill_buf().map_err(|_| TIMEOUT)?;
        if data.is_empty() {
            return Err(INPUT);
        }
        let end = data.iter().position(|c| *c == b'\n').map(|i| i + 1);
        let n = end.unwrap_or(data.len());
        *budget = budget.checked_sub(n).ok_or(HubError(
            431,
            "HEADER_TOO_LARGE",
            "Request headers too large.",
        ))?;
        buf.extend_from_slice(&data[..n]);
        input.consume(n);
        if end.is_some() {
            break;
        }
    }
    if !buf.ends_with(b"\r\n") {
        return Err(INPUT);
    }
    buf.truncate(buf.len() - 2);
    String::from_utf8(buf).map_err(|_| INPUT)
}
fn request(
    stream: &TcpStream,
    port: u16,
    stop: &AtomicBool,
    deadline: Instant,
) -> HubResult<(Value, Option<String>)> {
    let mut reader = BufReader::new(Timed {
        stream,
        stop,
        deadline,
    });
    let mut budget = HEADER;
    let start = line(&mut reader, &mut budget)?;
    let mut parts = start.split(' ');
    let (method, target, version) = (parts.next(), parts.next(), parts.next());
    if parts.next().is_some() || !matches!(version, Some("HTTP/1.1" | "HTTP/1.0")) {
        return Err(INPUT);
    }
    let mut headers = std::collections::HashMap::new();
    loop {
        let field = line(&mut reader, &mut budget)?;
        if field.is_empty() {
            break;
        }
        let (name, value) = field.split_once(':').ok_or(INPUT)?;
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"!#$%&'*+-.^_\x60|~".contains(&c))
            || value.bytes().any(|c| c < 32 && c != 9 || c == 127)
        {
            return Err(INPUT);
        }
        let name = name.to_ascii_lowercase();
        if name == "origin" {
            return Err(HubError(
                403,
                "ORIGIN_FORBIDDEN",
                "Browser-origin requests are not accepted.",
            ));
        }
        if headers
            .insert(name, value.trim_matches([' ', '\t']).to_owned())
            .is_some()
        {
            return Err(INPUT);
        }
    }
    let get = |name: &str| headers.get(name).map(String::as_str);
    if !["localhost", "127.0.0.1", "[::1]"]
        .iter()
        .any(|host| get("host").is_some_and(|v| v.eq_ignore_ascii_case(&format!("{host}:{port}"))))
    {
        return Err(HubError(403, "HOST_FORBIDDEN", "Host is not allowed."));
    }
    if target != Some("/v1") {
        return Err(HubError(404, "NOT_FOUND", "Endpoint not found."));
    }
    if method != Some("POST") {
        return Err(HubError(
            405,
            "METHOD_NOT_ALLOWED",
            "Use POST for this endpoint.",
        ));
    }
    if get("expect").is_some() {
        return Err(HubError(
            417,
            "EXPECTATION_FAILED",
            "Expect requests are not accepted.",
        ));
    }
    let mut media = get("content-type").unwrap_or("").split(';').map(str::trim);
    if !media
        .next()
        .is_some_and(|v| v.eq_ignore_ascii_case("application/json"))
        || media
            .next()
            .is_some_and(|v| !v.eq_ignore_ascii_case("charset=utf-8"))
        || media.next().is_some()
    {
        return Err(HubError(
            415,
            "UNSUPPORTED_MEDIA_TYPE",
            "Content-Type must be application/json.",
        ));
    }
    if get("content-encoding").is_some_and(|v| v != "identity") {
        return Err(HubError(
            415,
            "UNSUPPORTED_ENCODING",
            "Compressed requests are not accepted.",
        ));
    }
    let mut body = Vec::new();
    if let Some(len) = get("content-length") {
        if get("transfer-encoding").is_some()
            || len.is_empty()
            || !len.bytes().all(|c| c.is_ascii_digit())
        {
            return Err(INPUT);
        }
        let n = len.parse::<usize>().map_err(|_| TOO_LARGE)?;
        if n > BODY {
            return Err(TOO_LARGE);
        }
        body.resize(n, 0);
        reader.read_exact(&mut body).map_err(|_| TIMEOUT)?;
    } else if get("transfer-encoding").is_some_and(|x| x.eq_ignore_ascii_case("chunked")) {
        loop {
            let size = line(&mut reader, &mut budget)?;
            if size.is_empty() || !size.bytes().all(|c| c.is_ascii_hexdigit()) {
                return Err(INPUT);
            }
            let n = usize::from_str_radix(&size, 16).map_err(|_| TOO_LARGE)?;
            if n > BODY - body.len() {
                return Err(TOO_LARGE);
            }
            let old = body.len();
            body.resize(old + n, 0);
            reader.read_exact(&mut body[old..]).map_err(|_| TIMEOUT)?;
            let mut end = [0; 2];
            reader.read_exact(&mut end).map_err(|_| TIMEOUT)?;
            if end != *b"\r\n" {
                return Err(INPUT);
            }
            if n == 0 {
                break;
            }
        }
    } else if get("transfer-encoding").is_some() {
        return Err(INPUT);
    }
    let value: Value = serde_json::from_slice(&body)
        .map_err(|_| HubError(400, "INVALID_JSON", "Request must contain valid JSON."))?;
    if !value.is_object() {
        return Err(INPUT);
    }
    Ok((
        value,
        get("authorization")
            .and_then(|v| v.strip_prefix("Bearer "))
            .filter(|v| dispatch::secret(v, 43..=256))
            .map(str::to_owned),
    ))
}
fn respond(
    stream: &mut TcpStream,
    result: HubResult<Value>,
    stop: &AtomicBool,
    deadline: Instant,
) -> std::io::Result<()> {
    let (status, data) = match result {
        Ok(v) => (200, v),
        Err(HubError(status, code, message)) => (status, json!({"error":message,"code":code})),
    };
    let body = serde_json::to_vec(&data)?;
    if body.len() > RESPONSE {
        return respond(
            stream,
            Err(HubError(
                413,
                "RESPONSE_TOO_LARGE",
                "Response exceeds 8 MiB.",
            )),
            stop,
            deadline,
        );
    }
    let header = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: default-src 'none'\r\nConnection: close\r\n\r\n",
        if status == 200 { "OK" } else { "Error" },
        body.len()
    );
    for mut remaining in [header.as_bytes(), &body] {
        while !remaining.is_empty() {
            if stop.load(Ordering::Acquire) || Instant::now() >= deadline {
                return Err(std::io::ErrorKind::TimedOut.into());
            }
            match stream.write(remaining) {
                Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
                Ok(n) => remaining = &remaining[n..],
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}
