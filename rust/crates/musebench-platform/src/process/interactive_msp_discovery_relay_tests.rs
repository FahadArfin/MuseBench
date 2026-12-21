//! Synthetic foreground turn, real loopback framing. No source is launched.
use super::super::InteractiveMspOpened;
use super::*;
use serde_json::json;
use std::io::{Read, Write};
use std::net::SocketAddr;

const WAIT: Duration = Duration::from_secs(3);
const TURN: (&str, &str) = ("fixture-session", "fixture-turn");

struct Fixture {
    session: InteractiveMspSession,
    relay: Relay,
    bearer: Zeroizing<String>,
}

impl Fixture {
    fn new() -> Self {
        let owner = Arc::new(Shared::new());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut random = Zeroizing::new([0u8; 32]);
        getrandom::fill(&mut random[..]).unwrap();
        let token = Zeroizing::new(URL_SAFE_NO_PAD.encode(&random[..]));
        let gate = Arc::new(Gate {
            channel: Channel::Discovery,
            workspace: None,
            disabled: AtomicBool::new(false),
            owner: Arc::downgrade(&owner),
            project: "fixture-project".into(),
            task: "fixture-task".into(),
            authorized: Arc::new(|id, deadline| id == TURN.0 && Instant::now() < deadline),
            port,
            bearer_hash: Sha256::new()
                .chain_update(b"Bearer ")
                .chain_update(token.as_bytes())
                .finalize()
                .into(),
            token: Mutex::new(Some(token)),
            live: AtomicBool::new(true),
            busy: owner.local_tool_busy.clone(),
            observation_valid: AtomicBool::new(false),
            observed: Mutex::new(None),
            pending: Mutex::new(None),
        });
        assert!(owner.discovery.set(gate.clone()).is_ok());
        let (_, bearer) = gate.take_capability().unwrap();
        assert!(gate.take_capability().is_err());
        let session = InteractiveMspSession {
            opened: InteractiveMspOpened {
                project: gate.project.clone(),
                task: gate.task.clone(),
                session_id: TURN.0.into(),
                command_id: "command".into(),
                resumed: false,
                seeded: false,
                status: "active".into(),
                reviewer_attached: false,
                children: Vec::new(),
                resume_summary: Default::default(),
                host_version: None,
                stamp: Arc::new((
                    gate.project.clone(),
                    gate.task.clone(),
                    TURN.0.into(),
                    "command".into(),
                    false,
                    false,
                    "active".into(),
                    false,
                    Some(TURN.1.into()),
                    false,
                )),
            },
            tx: mpsc::sync_channel(1).0,
            events: super::super::event_channel().1,
            shared: owner,
        };
        let incoming = gate.clone();
        let worker = Some(thread::spawn(move || listen(listener, incoming)));
        Self {
            session,
            relay: Relay { gate, worker },
            bearer,
        }
    }

    fn post(&self, name: &str, args: Value, authorized: bool) -> TcpStream {
        self.relay.gate.observe(Some(TURN));
        let port = self.relay.gate.port;
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let mut client = TcpStream::connect_timeout(&addr, WAIT).unwrap();
        client.set_read_timeout(Some(WAIT)).unwrap();
        client.set_write_timeout(Some(WAIT)).unwrap();
        let body = json!({"name":name,"arguments":args}).to_string();
        let token = if authorized {
            self.bearer.as_str()
        } else {
            "wrong-channel"
        };
        let http = Zeroizing::new(format!(
            "POST /call HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ));
        client.write_all(http.as_bytes()).unwrap();
        client
    }

    fn take(&self) -> DiscoveryRequest {
        let deadline = Instant::now() + WAIT;
        loop {
            self.relay.gate.observe(Some(TURN));
            if let Some(request) = self.session.take_discovery_request() {
                return request;
            }
            assert!(
                Instant::now() < deadline,
                "no discovery request reached the foreground gate"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn response(client: TcpStream, status: u16) -> Value {
    let mut raw = String::new();
    client.take(4096).read_to_string(&mut raw).unwrap();
    let (headers, body) = raw.split_once("\r\n\r\n").unwrap();
    assert!(headers.starts_with(&format!("HTTP/1.1 {status} ")));
    serde_json::from_str(body).unwrap()
}

fn call() -> Value {
    json!({"sourceId":"global:fixture","catalogRevision":"a".repeat(64),"tool":"inspect","arguments":{}})
}

#[test]
fn discovery_foreground_grant_denial_and_turn_change() {
    let fixture = Fixture::new();
    let query = json!({"query":"fixture"});
    response(fixture.post("discovery_search", query.clone(), false), 403);
    response(
        fixture.post(
            "discovery_search",
            json!({"query":"fixture","extra":1}),
            true,
        ),
        400,
    );
    let mut bad = call();
    bad["command"] = json!("rejected");
    response(fixture.post("discovery_call", bad, true), 400);
    assert!(fixture.session.take_discovery_request().is_none());

    let client = fixture.post("discovery_search", query.clone(), true);
    let request = fixture.take();
    assert!(request.action().search);
    assert_eq!(request.action().args, query);
    let connection = request.connection_identity();
    let approval = request.approval_identity();
    response(fixture.post("discovery_call", call(), true), 429);
    assert!(request.mark_dispatch());
    assert!(!request.mark_dispatch());
    let result = json!({"sources":[],"omitted":0});
    request.respond(Ok(result.clone()));
    assert_eq!(response(client, 200)["result"], result);

    let client = fixture.post("discovery_call", call(), true);
    let request = fixture.take();
    assert!(!request.action().search);
    assert!(Weak::ptr_eq(&connection, &request.connection_identity()));
    assert!(!Weak::ptr_eq(&approval, &request.approval_identity()));
    request.decline();
    response(client, 409);
    assert!(fixture.session.discovery_enabled());

    let client = fixture.post("discovery_call", call(), true);
    let request = fixture.take();
    fixture.relay.gate.observe(None);
    fixture.relay.gate.observe(Some(TURN));
    assert!(!request.current());
    assert!(!request.mark_dispatch());
    drop(request);
    response(client, 409);
    fixture.session.disable_discovery();
    assert!(!fixture.session.discovery_enabled());
    assert!(fixture.relay.gate.turn().is_none());
}

#[test]
fn discovery_dispatched_loss_retires_the_connection() {
    for failure in ["dropped", "unknown", "revoked"] {
        let fixture = Fixture::new();
        let client = fixture.post("discovery_call", call(), true);
        let request = fixture.take();
        assert!(request.mark_dispatch());
        match failure {
            "unknown" => request.respond(Ok(json!({"outcome":"unknown"}))),
            "revoked" => {
                fixture.session.shared.revoke_local_tools();
                assert!(!request.current());
                drop(request);
            }
            _ => drop(request),
        }
        assert_eq!(response(client, 200)["result"]["outcome"], "unknown");
        assert!(!fixture.session.discovery_enabled());
        fixture.relay.gate.observe(Some(TURN));
        assert!(fixture.relay.gate.turn().is_none());
        assert!(!fixture.relay.gate.busy.load(Ordering::Acquire));
    }
}
