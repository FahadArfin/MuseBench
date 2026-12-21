//! Private stdio adapter for the packaged app's workspace reader. The codec
//! chooses operations. Only the owning session can select a workspace or read it.
use musebench_core::workspace_mcp::{
    Event, Job, Session, Toolset, MAX_FRAME_BYTES, MAX_PENDING, MAX_RESULT_BYTES,
};
use serde::Deserialize;
use serde_json::Value;
use std::{
    collections::VecDeque,
    io::{self, BufRead, Read, Write},
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream},
    sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

const HEADER_LIMIT: usize = 4096;
const CALL_LIMIT: Duration = Duration::from_secs(35);
const UNAVAILABLE: &str = "SEMANTIC_UNAVAILABLE";
const EXPIRED: &str = "SEMANTIC_TIMEOUT";
pub(super) type Bytes = Zeroizing<Vec<u8>>;

pub(super) struct Relay {
    port: u16,
    token: Zeroizing<String>,
}

impl Relay {
    fn configured() -> Option<(Self, Toolset)> {
        let tools = Toolset::parse(&std::env::var("MUSEBENCH_WORKSPACE_TOOLSET").ok()?)?;
        let relay = Self::from_env("MUSEBENCH_WORKSPACE_ENDPOINT", "MUSEBENCH_WORKSPACE_TOKEN")?;
        Some((relay, tools))
    }

    pub(super) fn from_env(endpoint_key: &str, token_key: &str) -> Option<Self> {
        let endpoint = std::env::var(endpoint_key).ok()?;
        let digits = endpoint
            .strip_prefix("http://127.0.0.1:")?
            .strip_suffix("/call")?;
        let port = digits.parse::<u16>().ok()?;
        let token = Zeroizing::new(std::env::var(token_key).ok()?);
        // Canonical unpadded base64url for the session's 32 random bytes.
        if port == 0
            || digits != port.to_string()
            || token.len() != 43
            || !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            || !b"AEIMQUYcgkosw048".contains(&token.as_bytes()[42])
        {
            return None;
        }
        Some(Self { port, token })
    }

    pub(super) fn allowed(&self, bytes: &[u8]) -> bool {
        std::str::from_utf8(bytes).is_ok_and(|s| !s.contains(self.token.as_str()))
    }

    fn start(&self, job: Job, deadline: Instant) -> Option<Active> {
        let token = job.token;
        let body = Zeroizing::new(job.to_request());
        self.start_bytes(token, body, MAX_FRAME_BYTES, deadline)
    }

    pub(super) fn start_bytes(
        &self,
        token: u64,
        body: Bytes,
        limit: usize,
        deadline: Instant,
    ) -> Option<Active> {
        if body.is_empty() || body.len() > limit || !self.allowed(&body) {
            return None;
        }
        // The only destination is the literal local listener. No DNS, proxy,
        // redirect handling, retries or connection reuse.
        let remote = SocketAddr::from((Ipv4Addr::LOCALHOST, self.port));
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(150));
        let socket = TcpStream::connect_timeout(&remote, timeout).ok()?;
        if socket.peer_addr().ok()? != remote
            || socket.local_addr().ok()?.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST)
        {
            return None;
        }
        socket.set_nonblocking(true).ok()?;
        let mut request = Zeroizing::new(Vec::with_capacity(HEADER_LIMIT + body.len()));
        write!(&mut *request,
            "POST /call HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            self.port, self.token.as_str(), body.len()
        ).ok()?;
        request.extend_from_slice(&body);
        Some(Active {
            token,
            deadline,
            socket,
            request,
            sent: 0,
            response: Zeroizing::new(Vec::new()),
            bounds: None,
        })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Packet {
    Result(Value),
    Error(String),
}

fn headers(bytes: &[u8]) -> Option<(u16, usize)> {
    let mut lines = std::str::from_utf8(bytes).ok()?.split("\r\n");
    let (code, reason) = lines.next()?.strip_prefix("HTTP/1.1 ")?.split_once(' ')?;
    let status = code.parse::<u16>().ok()?;
    if code.len() != 3 || !matches!(status, 200 | 400..=599) || reason.chars().any(char::is_control)
    {
        return None;
    }
    let mut length = None;
    let mut json = false;
    let mut close = false;
    let mut no_store = false;
    let mut dated = false;
    for line in lines {
        let (name, value) = line.split_once(':')?;
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || value.chars().any(char::is_control)
        {
            return None;
        }
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "content-type"
                if !json
                    && (value.eq_ignore_ascii_case("application/json")
                        || value.eq_ignore_ascii_case("application/json; charset=utf-8")) =>
            {
                json = true
            }
            "content-length" if length.is_none() && value.bytes().all(|b| b.is_ascii_digit()) => {
                let n = value.parse::<usize>().ok()?;
                if n == 0 || n > MAX_RESULT_BYTES + 32 {
                    return None;
                }
                length = Some(n);
            }
            "connection" if !close && value.eq_ignore_ascii_case("close") => close = true,
            "cache-control" if !no_store && value.eq_ignore_ascii_case("no-store") => {
                no_store = true
            }
            "date" if !dated && value.is_ascii() => dated = true,
            _ => return None,
        }
    }
    json.then_some((status, length?))
}

pub(super) struct Active {
    token: u64,
    deadline: Instant,
    socket: TcpStream,
    request: Bytes,
    sent: usize,
    response: Bytes,
    bounds: Option<(u16, usize, usize)>,
}

impl Active {
    pub(super) fn transmitted(&self) -> bool {
        self.sent != 0
    }
    pub(super) fn status(&self) -> Option<u16> {
        self.bounds.map(|b| b.0)
    }
    pub(super) fn deadline(&self) -> Instant {
        self.deadline
    }
    // The event loop owns the sole socket. Dropping Active cancels the call
    // even if the relay is still waiting for the app to finish reading.
    pub(super) fn poll(&mut self) -> io::Result<Option<Packet>> {
        while self.sent < self.request.len() {
            match self.socket.write(&self.request[self.sent..]) {
                Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
                Ok(n) => self.sent += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            }
        }
        let mut chunk = [0u8; 8192];
        loop {
            let n = match self.socket.read(&mut chunk) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) => return Err(e),
            };
            let start = self.response.len().saturating_sub(3);
            self.response.extend_from_slice(&chunk[..n]);
            if self.bounds.is_none() {
                let at = self.response[start..]
                    .windows(4)
                    .position(|w| w == b"\r\n\r\n");
                match at.map(|i| start + i) {
                    Some(end) if end + 4 <= HEADER_LIMIT => {
                        let (status, len) =
                            headers(&self.response[..end]).ok_or(io::ErrorKind::InvalidData)?;
                        self.bounds = Some((status, end + 4, end + 4 + len));
                    }
                    None if self.response.len() < HEADER_LIMIT => continue,
                    _ => return Err(io::ErrorKind::InvalidData.into()),
                }
            }
            if let Some((status, offset, end)) = self.bounds {
                if self.response.len() < end {
                    continue;
                }
                if self.response.len() != end {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let packet: Packet = serde_json::from_slice(&self.response[offset..])
                    .map_err(|_| io::ErrorKind::InvalidData)?;
                return match &packet {
                    Packet::Result(value) if status == 200 && value.is_object() => Ok(Some(packet)),
                    Packet::Error(_) if status == 429 => {
                        Ok(Some(Packet::Error("SEMANTIC_BUSY".into())))
                    }
                    Packet::Error(_) if status == 413 => {
                        Ok(Some(Packet::Error("SEMANTIC_LIMIT".into())))
                    }
                    Packet::Error(_) if status != 200 => Ok(Some(packet)),
                    _ => Err(io::ErrorKind::InvalidData.into()),
                };
            }
        }
    }
}

// Each pipe can block independently. The controller keeps polling the socket
// and reading cancellations even if the client has stopped draining stdout.
fn input_frames(sender: SyncSender<Bytes>, limit: usize, trim_cr: bool) {
    let mut input = io::stdin().lock();
    loop {
        let mut frame = Zeroizing::new(Vec::new());
        if (&mut input)
            .take(limit as u64 + 2)
            .read_until(b'\n', &mut frame)
            .is_err()
            || frame.pop() != Some(b'\n')
        {
            return;
        }
        if trim_cr && frame.last() == Some(&b'\r') {
            frame.pop();
        }
        if frame.len() > limit || sender.send(frame).is_err() {
            return;
        }
    }
}

fn output_frames(receiver: Receiver<Bytes>) -> io::Result<()> {
    let mut output = io::stdout().lock();
    for frame in receiver {
        output.write_all(&frame)?;
        output.flush()?;
    }
    Ok(())
}

struct Controller {
    relay: Relay,
    session: Session,
    queue: VecDeque<(Job, Instant)>,
    active: Option<Active>,
    output: SyncSender<Bytes>,
}

impl Controller {
    fn accept(&mut self, event: Event) -> io::Result<bool> {
        match event {
            Event::Close => return Ok(false),
            Event::Ignore => {}
            Event::Reply(reply) => {
                if reply.len() > MAX_RESULT_BYTES + 4096
                    || reply.last() != Some(&b'\n')
                    || !self.relay.allowed(&reply)
                {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                self.output
                    .try_send(Zeroizing::new(reply))
                    .map_err(|_| io::ErrorKind::BrokenPipe)?;
            }
            Event::Run(job) => {
                if self.queue.len() + usize::from(self.active.is_some()) >= MAX_PENDING {
                    return Ok(false);
                }
                // Queue time counts toward the request deadline.
                self.queue.push_back((job, Instant::now() + CALL_LIMIT));
            }
            Event::Cancelled(token) => {
                if self.active.as_ref().is_some_and(|call| call.token == token) {
                    self.active = None;
                }
                self.queue.retain(|(job, _)| job.token != token);
            }
        }
        Ok(true)
    }

    fn advance(&mut self) -> io::Result<bool> {
        let Some(call) = &mut self.active else {
            let Some((job, deadline)) = self.queue.pop_front() else {
                return Ok(true);
            };
            let token = job.token;
            if Instant::now() < deadline {
                self.active = self.relay.start(job, deadline);
                // Check for cancellation again before transmitting the body.
                if self.active.is_some() {
                    return Ok(true);
                }
            }
            let message = if Instant::now() < deadline {
                UNAVAILABLE
            } else {
                EXPIRED
            };
            let event = self.session.complete(token, Err(message));
            return self.accept(event);
        };
        let packet = if Instant::now() < call.deadline {
            call.poll()
        } else {
            Ok(None)
        };
        let event = if Instant::now() >= call.deadline {
            self.session.complete(call.token, Err(EXPIRED))
        } else {
            match packet {
                Ok(None) => return Ok(true),
                Ok(Some(Packet::Result(value))) => self.session.complete(call.token, Ok(value)),
                Ok(Some(Packet::Error(reason))) => self.session.complete(call.token, Err(&reason)),
                Err(_) => self.session.complete(call.token, Err(UNAVAILABLE)),
            }
        };
        self.active = None;
        self.accept(event)
    }

    fn serve(
        &mut self,
        input: Receiver<Bytes>,
        writer: &thread::JoinHandle<io::Result<()>>,
    ) -> io::Result<()> {
        loop {
            if writer.is_finished() {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let mut wait = match &self.active {
                Some(call) => call
                    .deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(8)),
                None if !self.queue.is_empty() => Duration::ZERO,
                None => Duration::from_millis(500),
            };
            // Prefer already buffered cancellations. Bound the drain so
            // continuous input cannot postpone an in-flight deadline.
            for _ in 0..MAX_PENDING {
                match input.recv_timeout(wait) {
                    Ok(frame) => {
                        let event = self.session.receive(&frame);
                        if !self.accept(event)? {
                            return Ok(());
                        }
                        wait = Duration::ZERO;
                    }
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                    Err(RecvTimeoutError::Timeout) => break,
                }
            }
            if !self.advance()? {
                return Ok(());
            }
        }
    }
}

pub(super) fn run() -> io::Result<()> {
    let (relay, tools) = Relay::configured().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "The workspace reader is unavailable.",
        )
    })?;
    with_pipes(
        "workspace",
        MAX_FRAME_BYTES,
        MAX_PENDING,
        true,
        move |input, output, writer| {
            let mut controller = Controller {
                relay,
                session: Session::new(tools),
                queue: VecDeque::new(),
                active: None,
                output,
            };
            let result = controller.serve(input, writer);
            controller.session.close();
            drop(controller);
            result
        },
    )
}

pub(super) fn with_pipes(
    name: &str,
    limit: usize,
    pending: usize,
    trim_cr: bool,
    serve: impl FnOnce(
        Receiver<Bytes>,
        SyncSender<Bytes>,
        &thread::JoinHandle<io::Result<()>>,
    ) -> io::Result<()>,
) -> io::Result<()> {
    let (frames, input) = mpsc::sync_channel(pending);
    let (output, replies) = mpsc::sync_channel(pending);
    thread::Builder::new()
        .name(format!("{name}-input"))
        .spawn(move || input_frames(frames, limit, trim_cr))?;
    let writer = thread::Builder::new()
        .name(format!("{name}-output"))
        .spawn(move || output_frames(replies))?;
    let result = serve(input, output, &writer);
    // Cancel the active request before waiting for any already accepted
    // replies to flush. A broken client must not hold the helper open.
    let deadline = Instant::now() + Duration::from_secs(1);
    while !writer.is_finished() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    if !writer.is_finished() {
        return Err(io::ErrorKind::TimedOut.into());
    }
    writer.join().map_err(|_| io::ErrorKind::BrokenPipe)??;
    result
}
