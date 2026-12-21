//! A fresh, single-use remote MCP connection for a reviewed HTTPS source.
//! Only the host supplies the endpoint, source definition and original query.
//! Never replay a call, follow redirects, reconnect SSE, or launch OAuth.
use super::discovery_https;
use musebench_core::{
    discovery_gateway::DiscoveryGateway,
    discovery_peer::{Response, ReviewedSources},
    discovery_server::Job,
};
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

#[path = "discovery_remote_wire.rs"]
mod wire;

type Checked<T> = Result<T, &'static str>;
const INVALID: &str = "Remote source failed or exceeded its bounds. Reconnect and review again.";
const CLOSED: &str = "Remote source review changed or expired. Reconnect and review again.";
const BODY: usize = 2 * 1024 * 1024;
const OPERATION: usize = 4 * 1024 * 1024;

struct Remote<'a> {
    url: &'a str,
    preferences: &'a Value,
    deadline: Instant,
    current: &'a dyn Fn() -> bool,
    legacy: Option<discovery_https::Legacy>,
    session: Option<Zeroizing<String>>,
    protocol: Option<String>,
    remaining: usize,
    bearer: Option<&'a str>,
}

fn reflected(value: &Value, secret: &str) -> bool {
    match value {
        Value::String(text) => text.contains(secret),
        Value::Array(items) => items.iter().any(|v| reflected(v, secret)),
        Value::Object(o) => o
            .iter()
            .any(|(k, v)| k.contains(secret) || reflected(v, secret)),
        _ => false,
    }
}

impl Remote<'_> {
    fn live(&self) -> bool {
        Instant::now() < self.deadline && (self.current)()
    }

    fn check(&self) -> Checked<()> {
        if self.live() {
            Ok(())
        } else {
            Err(CLOSED)
        }
    }

    fn headers<T>(&self, send: impl FnOnce(&Value) -> T) -> T {
        let mut headers = self.preferences.clone();
        if let Some(session) = &self.session {
            headers["MCP-Session-Id"] = json!(session.as_str());
        }
        if let Some(protocol) = &self.protocol {
            headers["MCP-Protocol-Version"] = json!(protocol);
        }
        let result = send(&headers);
        if let Some(Value::String(secret)) = headers.get_mut("MCP-Session-Id") {
            secret.zeroize();
        }
        result
    }

    fn post(&mut self, frame: &[u8], init: bool) -> Checked<discovery_https::Response> {
        self.check()?;
        let body = frame.strip_suffix(b"\n").ok_or(INVALID)?;
        self.remaining = self.remaining.checked_sub(body.len()).ok_or(INVALID)?;
        let mut response = self.headers(|headers| {
            if let Some(stream) = &self.legacy {
                return discovery_https::post_legacy(
                    stream,
                    headers,
                    body,
                    self.deadline,
                    self.current,
                    self.bearer,
                );
            }
            #[cfg(test)]
            if self.url == stub::URL {
                return stub::post(headers, body);
            }
            discovery_https::post(
                self.url,
                headers,
                body,
                self.deadline,
                self.current,
                self.bearer,
            )
        })?;
        // Only a definitive incompatibility on the first initialize can
        // switch transports. Never replay a catalog or tool request.
        if init && self.legacy.is_none() && matches!(response.status, 404 | 405) {
            self.check()?;
            self.legacy = Some(discovery_https::Legacy::connect(
                self.url,
                self.preferences,
                self.deadline,
                self.current,
                self.bearer,
            )?);
            return self.post(frame, true);
        }
        match response.status {
            301..=308 => return Err("DISCOVERY_REDIRECT"),
            401 | 403 => return Err("DISCOVERY_AUTHORIZATION"),
            200 | 202 => {}
            _ => return Err(INVALID),
        }
        if let Some(value) = response.session.take() {
            let session = Zeroizing::new(value);
            if self.legacy.is_some() {
                return Err(INVALID);
            }
            if !(1..=1024).contains(&session.len())
                || !session.bytes().all(|b| b.is_ascii_graphic())
            {
                return Err(INVALID);
            }
            if init {
                self.session = Some(session);
            } else if self.session.as_deref() != Some(&*session) {
                return Err(INVALID);
            }
        }
        self.check()?;
        if response.body.len() > BODY {
            return Err(INVALID);
        }
        self.remaining = self
            .remaining
            .checked_sub(response.body.len())
            .ok_or(INVALID)?;
        Ok(response)
    }

    fn accepted(response: &discovery_https::Response, legacy: bool) -> Checked<()> {
        if response.status == 202
            && (response.body.is_empty() || legacy && response.body == b"Accepted")
        {
            Ok(())
        } else {
            Err(INVALID)
        }
    }

    fn request(&mut self, frame: &[u8], init: bool) -> Checked<Vec<u8>> {
        let response = self.post(frame, init)?;
        let reply = if let Some(stream) = self.legacy.as_mut() {
            Self::accepted(&response, true)?;
            let reply = wire::legacy_reply(&mut self.remaining, || stream.reply(self.current))?;
            stream.finish_reply()?;
            let (_, session) = stream
                .endpoint()
                .split_once('?')
                .and_then(|(_, q)| q.split_once('='))
                .ok_or(INVALID)?;
            if session.is_empty() || reflected(&reply, session) {
                return Err(INVALID);
            }
            reply
        } else {
            if response.status != 200 {
                return Err(INVALID);
            }
            let body = Zeroizing::new(response.body);
            wire::decode(&response.content_type, &body)?
        };
        if self.bearer.is_some_and(|token| reflected(&reply, token)) {
            return Err(INVALID);
        }
        if init {
            let version = reply["result"]["protocolVersion"].as_str().ok_or(INVALID)?;
            if !matches!(
                version,
                "2024-11-05" | "2025-03-26" | "2025-06-18" | "2025-11-25"
            ) {
                return Err(INVALID);
            }
            self.protocol = Some(version.to_owned());
        } else if self
            .session
            .as_ref()
            .is_some_and(|secret| reflected(&reply["result"], secret.as_str()))
        {
            return Err(INVALID);
        }
        let mut bytes = serde_json::to_vec(&reply).map_err(|_| INVALID)?;
        bytes.push(b'\n');
        self.check()?;
        Ok(bytes)
    }

    fn feed(
        &mut self,
        peers: &mut ReviewedSources,
        id: &str,
        frame: &[u8],
        init: bool,
    ) -> Checked<Response> {
        let bytes = self.request(frame, init)?;
        let mut input = bytes.as_slice();
        let result = peers.feed(id, &mut input)?.ok_or(INVALID)?;
        if !input.is_empty() {
            return Err(INVALID);
        }
        Ok(result)
    }

    fn perform(
        &mut self,
        peers: &mut ReviewedSources,
        selection: &Value,
        search: &Value,
        call: Option<&Job>,
        approve: &dyn Fn() -> bool,
    ) -> Checked<Value> {
        self.check()?;
        let (id, frame) = peers.initialize(selection)?.pop().ok_or(INVALID)?;
        // Search starts the reviewed connection. For calls the source and
        // request have already been selected, but wait until the second
        // listing and argument validation before marking dispatch.
        if call.is_none() && !(self.live() && approve()) {
            return Err(CLOSED);
        }
        let Response::Initialized(ack) = self.feed(peers, &id, &frame, true)? else {
            return Err(INVALID);
        };
        let ack = self.post(&ack, false)?;
        Self::accepted(&ack, self.legacy.is_some())?;
        let (source, frame) = peers
            .begin_search(selection, search)?
            .pop()
            .ok_or(INVALID)?;
        if source != id || !matches!(self.feed(peers, &id, &frame, false)?, Response::Catalog) {
            return Err(INVALID);
        }
        self.check()?;
        let listing = peers.finish_search(selection)?;
        let Some(job) = call else {
            return Ok(listing);
        };

        // Bind the approved request to a tool actually disclosed in the
        // bounded search. Filtered, omitted and unsupported tools stay inert.
        let args = &job.args;
        let row = &listing["sources"][0];
        if job.search
            || row["sourceId"] != args["sourceId"]
            || row["catalogRevision"] != args["catalogRevision"]
            || !row["tools"]
                .as_array()
                .is_some_and(|tools| tools.iter().any(|t| t["name"] == args["tool"]))
        {
            return Err(CLOSED);
        }
        let (source, frame) = peers.refresh_for_call(selection, args)?;
        if source != id || !matches!(self.feed(peers, &id, &frame, false)?, Response::Catalog) {
            return Err(INVALID);
        }
        self.check()?;
        let mut exchange = peers.approve_once(selection, |source, params| {
            source == id
                && params["name"] == args["tool"]
                && params["arguments"] == args["arguments"]
                && self.live()
                && approve()
        })?;
        // No retry, including after timeout, cancellation, malformed receipts,
        // session changes or a lost connection after a possible submission.
        if let Some(frame) = exchange.take_frame() {
            if let Ok(bytes) = self.request(&frame, false) {
                let mut input = bytes.as_slice();
                if self.live() {
                    if let Ok(Some(receipt)) = exchange.push(&mut input) {
                        return Ok(receipt);
                    }
                }
            }
        }
        exchange.unknown()
    }

    fn end(&self) {
        if self.session.is_some() && (self.current)() {
            // Cleanup is best effort, once, with a separate short budget.
            let until = Instant::now() + Duration::from_millis(500);
            let _ = self.headers(|headers| {
                #[cfg(test)]
                if self.url == stub::URL {
                    return stub::delete(headers);
                }
                discovery_https::delete(self.url, headers, until, self.current, self.bearer)
            });
        }
    }
}

pub(crate) fn run(
    url: &str,
    preferences: &Value,
    deadline: Instant,
    current: &dyn Fn() -> bool,
    definition: &Value,
    search: &Value,
    call: Option<&Job>,
    approve: &dyn Fn() -> bool,
    bearer: Option<&str>,
) -> Checked<Value> {
    DiscoveryGateway::validate_search(search)?;
    if !url.starts_with("https://")
        || !current()
        || Instant::now() >= deadline
        || definition.get("authBindingRevision").is_some() != bearer.is_some()
        || definition.get("headers").is_some()
        || !discovery_https::public_preferences(preferences)
        || call.is_some_and(|job| job.search || job.args["sourceId"] != definition["id"])
    {
        return Err(CLOSED);
    }
    let mut identity = json!({"id":definition["id"],"revision":definition["revision"]});
    if let Some(revision) = definition.get("authBindingRevision") {
        identity["authBindingRevision"] = revision.clone();
    }
    let selection = json!({"reviewed":true,"sources":[identity]});
    let mut peers = ReviewedSources::new(&selection, std::slice::from_ref(definition))?;
    let mut remote = Remote {
        url,
        preferences,
        deadline,
        current,
        legacy: None,
        session: None,
        protocol: None,
        remaining: OPERATION,
        bearer,
    };
    let result = remote.perform(&mut peers, &selection, search, call, approve);
    peers.close();
    remote.end();
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_progress_and_log_events_precede_one_charged_reply() {
        const PROGRESS: &[u8] = b"data: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\",\"params\":{\"progress\":1}}\r\n\r\n";
        const LOG: &[u8] =
            b"event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"notifications/message\"}\n\n";
        const RESULT: &[u8] = b"data: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"tools\":[]}}\n\n";
        let total = PROGRESS.len() + LOG.len() + RESULT.len();
        let mut remaining = total;
        let mut events = [PROGRESS, LOG, RESULT, RESULT].into_iter();
        let reply = wire::legacy_reply(&mut remaining, || {
            Ok(Zeroizing::new(events.next().unwrap().to_vec()))
        })
        .unwrap();
        assert_eq!(reply["id"], 2);
        assert_eq!(remaining, 0);
        assert_eq!(events.len(), 1);
        assert!(wire::decode("text/event-stream", PROGRESS).is_err());
        assert!(wire::decode("text/event-stream", &[PROGRESS, LOG, RESULT].concat()).is_ok());

        for bad in ["notifications/tools/list_changed", "sampling/createMessage"] {
            let changed = format!("data: {{\"jsonrpc\":\"2.0\",\"method\":\"{bad}\"}}\n\n");
            let mut events = [changed.as_bytes(), RESULT].into_iter();
            let mut budget = OPERATION;
            assert!(wire::legacy_reply(&mut budget, || {
                Ok(Zeroizing::new(events.next().unwrap().to_vec()))
            })
            .is_err());
            assert_eq!(events.len(), 1);
        }
        let mut short = total - 1;
        let mut events = [PROGRESS, LOG, RESULT].into_iter();
        assert!(wire::legacy_reply(&mut short, || {
            Ok(Zeroizing::new(events.next().unwrap().to_vec()))
        })
        .is_err());
        let mut remaining = OPERATION;
        assert!(wire::legacy_reply(&mut remaining, || Ok(Zeroizing::new(LOG.to_vec()))).is_err());
        assert_eq!(remaining, OPERATION - 128 * LOG.len());
    }

    #[test]
    fn json_and_sse_require_one_complete_inert_reply() {
        let data = r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[]}}"#;
        let expected = wire::decode("application/json; charset=utf-8", data.as_bytes()).unwrap();
        let stream = format!(": keepalive\r\n\r\nevent: message\r\ndata: {data}\r\n\r\n");
        assert_eq!(
            wire::decode("text/event-stream", stream.as_bytes()).unwrap(),
            expected
        );
        assert!(wire::decode("text/event-stream", stream.repeat(2).as_bytes()).is_err());
        assert!(wire::decode("text/event-stream", stream.trim_end().as_bytes()).is_err());
        assert!(wire::decode(
            "application/json",
            br#"{"jsonrpc":"2.0","id":2,"result":{"task":{}}}"#
        )
        .is_err());
    }
}

#[cfg(test)]
#[path = "discovery_remote_stub.rs"]
mod stub;
