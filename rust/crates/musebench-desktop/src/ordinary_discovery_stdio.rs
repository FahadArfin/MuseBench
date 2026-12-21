//! Stdio client for a host-owned discovery lease. No source processes,
//! approval decisions or credentials from reviewed sources belong here.
use super::ordinary_workspace_stdio::{with_pipes, Active, Bytes, Packet, Relay};
use musebench_core::{
    discovery_gateway::DiscoveryGateway,
    discovery_server::{Event, Job, Session, SetupError, MAX_FRAME_BYTES, MAX_PENDING},
    tool_discovery::{bound_discovery_result, discovery_result_wire_bytes},
    work::json::{js_json_utf8_len, utf16_len},
};
use serde_json::{json, Value};
use std::{
    io,
    sync::mpsc::{Receiver, RecvTimeoutError, SyncSender},
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

// Allow for the relay's 7 s read, 120 s processing and 4 s response budgets.
const TIMEOUT: Duration = Duration::from_secs(140);
const UNAVAILABLE: &str =
    "Source selection changed or connection unavailable. Reconnect and review again.";
const UNKNOWN:&str="No final broker receipt was received. The operation may have executed. It was not retried. Reconnect and review again.";

struct Flight {
    stream: Active,
    token: u64,
    // Only calls carry an identity. Do not retain arguments after transmission.
    identity: Option<Value>,
}

fn call_identity(args: &Value) -> Option<Value> {
    let source = args["sourceId"].as_str()?;
    let name = source.strip_prefix("global:")?;
    let revision = args["catalogRevision"].as_str()?;
    let tool = args["tool"].as_str()?;
    if args.as_object()?.len() != 4
        || !(1..=100).contains(&name.len())
        || !name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        || revision.len() != 64
        || !revision
            .bytes()
            .all(|c| matches!(c,b'0'..=b'9'|b'a'..=b'f'))
        || !(1..=200).contains(&utf16_len(tool))
        || !args["arguments"].is_object()
        || js_json_utf8_len(&args["arguments"]).ok()? > 65_536
    {
        return None;
    }
    Some(json!({"sourceId":source,"catalogRevision":revision,"tool":tool}))
}

impl Flight {
    fn start(relay: &Relay, job: Job) -> Result<Self, &'static str> {
        let (name, identity) = if job.search {
            DiscoveryGateway::validate_search(&job.args)?;
            ("discovery_search", None)
        } else {
            (
                "discovery_call",
                Some(call_identity(&job.args).ok_or("Invalid discovery call.")?),
            )
        };
        let request = json!({"name":name,"arguments":job.args});
        let body = Zeroizing::new(serde_json::to_vec(&request).map_err(|_| UNAVAILABLE)?);
        let stream = relay
            .start_bytes(job.token, body, MAX_FRAME_BYTES, Instant::now() + TIMEOUT)
            .ok_or(UNAVAILABLE)?;
        Ok(Self {
            stream,
            token: job.token,
            identity,
        })
    }

    fn uncertain(&self) -> bool {
        self.identity.is_some() && self.stream.transmitted()
    }

    fn lost(self, session: &mut Session) -> Event {
        if self.uncertain() {
            if let Some(mut receipt) = self.identity {
                receipt["outcome"] = json!("unknown");
                receipt["error"] = json!(UNKNOWN);
                return session.complete(self.token, Ok(receipt));
            }
        }
        session.complete(self.token, Err(UNAVAILABLE))
    }

    // Only the broker's fixed rejection codes signal rejection before
    // submission. A submitted effect always requires a bound receipt.
    fn resolve(
        self,
        session: &mut Session,
        relay: &Relay,
        packet: Option<Packet>,
    ) -> (Event, bool) {
        let token = self.token;
        match packet {
            Some(Packet::Error(_))
                if self.uncertain()
                    && !matches!(self.stream.status(), Some(400 | 403 | 409 | 413 | 429)) =>
            {
                (self.lost(session), true)
            }
            Some(Packet::Error(reason)) => {
                let setup = if self.identity.is_none() && self.stream.status() == Some(409) {
                    match reason.as_str() {
                        "DISCOVERY_AUTHORIZATION" => Some(SetupError::Authorization),
                        "DISCOVERY_REDIRECT" => Some(SetupError::Redirect),
                        _ => None,
                    }
                } else {
                    None
                };
                let event = match setup {
                    Some(kind) => session.setup_error(token, kind),
                    None => session.complete(token, Err(UNAVAILABLE)),
                };
                (event, false)
            }
            Some(Packet::Result(value)) if self.valid(relay, &value) => {
                let terminal = self.identity.is_some() && value["outcome"] == "unknown";
                (session.complete(token, Ok(value)), terminal)
            }
            _ => (self.lost(session), true),
        }
    }

    fn valid(&self, relay: &Relay, value: &Value) -> bool {
        let Ok(bytes) = serde_json::to_vec(value) else {
            return false;
        };
        let bytes = Zeroizing::new(bytes);
        if !relay.allowed(&bytes) {
            return false;
        }
        let Some(identity) = &self.identity else {
            return value["sources"].as_array().is_some_and(|v| v.len() <= 4);
        };
        if ["sourceId", "catalogRevision", "tool"]
            .iter()
            .any(|&k| identity[k] != value[k])
            || discovery_result_wire_bytes(value) > MAX_FRAME_BYTES
        {
            return false;
        }
        match value["outcome"].as_str() {
            Some("completed" | "failed") => {
                if value["truncated"] == true {
                    value["preview"].is_object() && value["notice"].is_string()
                } else {
                    bound_discovery_result(identity, &value["result"])
                        .is_some_and(|checked| checked["outcome"] == value["outcome"])
                }
            }
            Some("unknown") => value["error"].is_string(),
            _ => false,
        }
    }
}

struct Controller {
    relay: Relay,
    session: Session,
    active: Option<Flight>,
    output: SyncSender<Bytes>,
}

impl Controller {
    fn write(&self, reply: Vec<u8>) -> io::Result<()> {
        if reply.len() > MAX_FRAME_BYTES
            || reply.last() != Some(&b'\n')
            || !self.relay.allowed(&reply)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        self.output
            .try_send(Zeroizing::new(reply))
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }

    // Never poll the queue after an ambiguous effect. The only remaining
    // output may be its receipt, then the pipe writer must flush and close.
    fn terminal(&self, event: Event) -> io::Result<bool> {
        if let Event::Reply(bytes) = event {
            self.write(bytes)?;
        }
        Ok(false)
    }

    fn handle(&mut self, mut event: Event) -> io::Result<bool> {
        loop {
            match event {
                Event::Ignore => return Ok(true),
                Event::Close => return Ok(false),
                Event::Reply(bytes) => {
                    self.write(bytes)?;
                    event = self.session.poll();
                }
                Event::Cancelled(token) => {
                    let Some(flight) = self.active.take() else {
                        return Ok(false);
                    };
                    // Cancelled requests have no reply. After any possible
                    // effect, close the entire lease without taking more work.
                    if token != flight.token || flight.uncertain() {
                        return Ok(false);
                    }
                    drop(flight);
                    event = self.session.complete(token, Err(UNAVAILABLE));
                }
                Event::Run(job) => {
                    if self.active.is_some() {
                        return Ok(false);
                    }
                    let token = job.token;
                    match Flight::start(&self.relay, job) {
                        Ok(flight) => {
                            self.active = Some(flight);
                            return Ok(true);
                        }
                        Err(reason) => event = self.session.complete(token, Err(reason)),
                    }
                }
            }
        }
    }

    fn advance(&mut self) -> io::Result<bool> {
        let Some(mut flight) = self.active.take() else {
            return Ok(true);
        };
        let packet = if Instant::now() >= flight.stream.deadline() {
            None
        } else {
            match flight.stream.poll() {
                Ok(None) => {
                    self.active = Some(flight);
                    return Ok(true);
                }
                Ok(packet) => packet,
                Err(_) => None,
            }
        };
        let (event, terminal) = flight.resolve(&mut self.session, &self.relay, packet);
        if terminal {
            self.terminal(event)
        } else {
            self.handle(event)
        }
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
            let mut wait = if self.active.is_some() {
                Duration::from_millis(8)
            } else {
                Duration::from_millis(500)
            };
            // Prefer buffered cancellations before writing any request bytes.
            for _ in 0..MAX_PENDING {
                match input.recv_timeout(wait) {
                    Ok(frame) => {
                        let event = self.session.receive(&frame);
                        if !self.handle(event)? {
                            return Ok(());
                        }
                        wait = Duration::ZERO;
                    }
                    Err(RecvTimeoutError::Timeout) => break,
                    Err(RecvTimeoutError::Disconnected) => {
                        if let Some(flight) = self.active.take().filter(|f| f.uncertain()) {
                            let event = flight.lost(&mut self.session);
                            self.terminal(event)?;
                        }
                        return Ok(());
                    }
                }
            }
            if !self.advance()? {
                return Ok(());
            }
        }
    }
}

pub(super) fn run() -> io::Result<()> {
    let relay = Relay::from_env("MUSEBENCH_DISCOVERY_ENDPOINT", "MUSEBENCH_DISCOVERY_TOKEN")
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "Discovery is unavailable."))?;
    with_pipes(
        "discovery",
        MAX_FRAME_BYTES,
        MAX_PENDING,
        false,
        move |input, output, writer| {
            let mut controller = Controller {
                relay,
                session: Session::new(),
                active: None,
                output,
            };
            let result = controller.serve(input, writer);
            let _ = controller.session.close();
            result
        },
    )
}
