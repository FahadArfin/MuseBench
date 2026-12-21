//! Outbound protocol for one explicitly reviewed MCP source. The transport
//! owns timeouts, process lifetime and final approval. No paths, commands or
//! environment values are selected from a peer frame.
use crate::discovery_gateway::{PendingCall, SubmittedCall};
use serde_json::{json, Value};

const FRAME: usize = 2 * 1024 * 1024;
const CATALOG: usize = 512 * 1024;
const STDERR: usize = 65536;
const PROTOCOL: &str = "2025-11-25";
type Checked<T> = Result<T, &'static str>;
const CLOSED: &str = "Source closed. Reconnect and review the source again.";
const INVALID: &str = "Invalid response from the selected tool source.";

#[derive(PartialEq)]
enum State {
    New,
    Initializing,
    Ready,
    Listing,
    Listed,
    Calling,
    Closed,
}

pub struct SourcePeer {
    id: String,
    revision: String,
    state: State,
    serial: u32,
    pending: Vec<u8>,
    stderr: usize,
    last_catalog: Option<Value>,
}

pub enum Response {
    Initialized(Vec<u8>),
    Catalog,
    Changed,
    Ignored,
    Result(Value),
}

fn encode(message: Value) -> Checked<Vec<u8>> {
    let mut bytes = serde_json::to_vec(&message).map_err(|_| INVALID)?;
    if bytes.len() > FRAME {
        return Err(INVALID);
    }
    bytes.push(b'\n');
    Ok(bytes)
}

impl SourcePeer {
    pub fn new(id: &str, revision: &str) -> Checked<Self> {
        let binding = json!({"sources":[{"id":id,"revision":revision}]});
        crate::tool_discovery::discovery_identity(&binding).ok_or(INVALID)?;
        Ok(Self {
            id: id.into(),
            revision: revision.into(),
            state: State::New,
            serial: 0,
            pending: Vec::new(),
            stderr: 0,
            last_catalog: None,
        })
    }
    pub fn binding(&self) -> (&str, &str) {
        (&self.id, &self.revision)
    }
    pub fn close(&mut self) {
        self.last_catalog = None;
        self.pending.clear();
        self.state = State::Closed;
    }
    pub fn diagnostic_bytes(&mut self, bytes: usize) -> Checked<()> {
        self.stderr = self.stderr.saturating_add(bytes);
        if self.stderr > STDERR || self.state == State::Closed {
            self.close();
            return Err(CLOSED);
        }
        Ok(())
    }
    fn request(&mut self, method: &str, params: Option<&Value>, state: State) -> Checked<Vec<u8>> {
        let next = self.serial.checked_add(1).ok_or(CLOSED)?;
        let mut message = json!({"jsonrpc":"2.0","id":next,"method":method});
        if let Some(params) = params {
            message["params"] = params.clone();
        }
        let frame = encode(message)?;
        self.serial = next;
        self.state = state;
        Ok(frame)
    }
    pub fn initialize(&mut self) -> Checked<Vec<u8>> {
        if self.state != State::New {
            return Err(CLOSED);
        }
        self.request(
            "initialize",
            Some(&json!({"protocolVersion":PROTOCOL,"capabilities":{},
          "clientInfo":{"name":"musebench-discovery","version":"1.0.0"}})),
            State::Initializing,
        )
    }
    pub fn list(&mut self) -> Checked<Vec<u8>> {
        if !matches!(self.state, State::Ready | State::Listed) {
            return Err(CLOSED);
        }
        self.last_catalog = None;
        self.request("tools/list", None, State::Listing)
    }
    pub fn catalog(&self) -> Checked<(&str, &Value)> {
        if self.state != State::Listed {
            return Err(CLOSED);
        }
        Ok((&self.id, self.last_catalog.as_ref().ok_or(CLOSED)?))
    }
    /// The owner must present the same revision it verified immediately
    /// before submission. Hand the wire bytes to the transport exactly once.
    pub fn submit<'peer, 'grant>(
        &'peer mut self,
        pending: PendingCall<'grant>,
        verified_revision: &str,
    ) -> Checked<Exchange<'peer, 'grant>> {
        if pending.source_id() != self.id
            || verified_revision != self.revision
            || self.state != State::Listed
            || !self.pending.is_empty()
            || !self
                .last_catalog
                .as_ref()
                .is_some_and(|catalog| pending.matches_source(verified_revision, catalog))
        {
            return Err(CLOSED);
        }
        let bytes = self.request("tools/call", Some(pending.params()), State::Calling)?;
        self.last_catalog = None;
        let sent = pending.submit();
        Ok(Exchange {
            peer: self,
            sent: Some(sent),
            bytes: Some(bytes),
        })
    }
    /// Feed at most one complete line. Return the unconsumed tail to the
    /// caller, which must drain it before issuing another request.
    pub fn push(&mut self, input: &mut &[u8]) -> Checked<Option<Response>> {
        if self.state == State::Closed {
            return Err(CLOSED);
        }
        let Some(end) = input.iter().position(|b| *b == b'\n') else {
            if input.len() > FRAME - self.pending.len() {
                self.close();
                return Err(INVALID);
            }
            self.pending.extend_from_slice(input);
            *input = &[];
            return Ok(None);
        };
        if end > FRAME - self.pending.len() {
            self.close();
            return Err(INVALID);
        }
        self.pending.extend_from_slice(&input[..end]);
        *input = &input[end + 1..];
        let frame = std::mem::take(&mut self.pending);
        if frame.is_empty() {
            return Ok(Some(Response::Ignored));
        }
        let result = serde_json::from_slice::<Value>(&frame)
            .map_err(|_| INVALID)
            .and_then(|value| self.receive(value));
        if result.is_err() {
            self.close()
        }
        result.map(Some)
    }

    fn receive(&mut self, mut value: Value) -> Checked<Response> {
        if value["jsonrpc"] != "2.0" {
            return Err(INVALID);
        }
        if let Some(method) = value.get("method") {
            // Never service peer-initiated requests such as sampling,
            // elicitation, roots or task creation.
            if value.get("id").is_some()
                || !method.is_string()
                || value.get("result").is_some()
                || value.get("error").is_some()
            {
                return Err(INVALID);
            }
            if method == "notifications/tools/list_changed" {
                if self.state == State::Listing {
                    // The in-flight response could describe a snapshot taken
                    // before this notification. Do not admit or retry it.
                    return Err(INVALID);
                }
                if self.state == State::Listed {
                    self.last_catalog = None;
                    self.state = State::Ready;
                    return Ok(Response::Changed);
                }
            }
            return Ok(Response::Ignored);
        }
        if value["id"].as_u64() != Some(self.serial as u64)
            || value.get("error").is_some()
            || !value["result"].is_object()
        {
            return Err(INVALID);
        }
        let result = value["result"].take();
        match self.state {
            State::Initializing => {
                if !matches!(
                    result["protocolVersion"].as_str(),
                    Some("2024-11-05" | "2025-03-26" | "2025-06-18" | PROTOCOL)
                ) || !result["capabilities"]["tools"].is_object()
                    || !result["serverInfo"]["name"].is_string()
                    || !result["serverInfo"]["version"].is_string()
                {
                    return Err(INVALID);
                }
                self.state = State::Ready;
                Ok(Response::Initialized(encode(
                    json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
                )?))
            }
            State::Listing => {
                if result.get("nextCursor").is_some_and(|c| c != "")
                    || result["tools"].as_array().is_none_or(|t| t.len() > 200)
                    || serde_json::to_vec(&result).map_err(|_| INVALID)?.len() > CATALOG
                {
                    return Err(INVALID);
                }
                self.last_catalog = Some(result);
                self.state = State::Listed;
                Ok(Response::Catalog)
            }
            State::Calling if result["content"].is_array() => {
                self.state = State::Ready;
                Ok(Response::Result(result))
            }
            _ => Err(INVALID),
        }
    }
}

/// A lost transport after submission must never silently replay an effect.
pub struct Exchange<'peer, 'grant> {
    peer: &'peer mut SourcePeer,
    sent: Option<SubmittedCall<'grant>>,
    bytes: Option<Vec<u8>>,
}
impl Exchange<'_, '_> {
    pub fn take_frame(&mut self) -> Option<Vec<u8>> {
        self.bytes.take()
    }
    pub fn push(&mut self, input: &mut &[u8]) -> Checked<Option<Value>> {
        if self.bytes.is_some() || self.sent.is_none() {
            return Err(CLOSED);
        }
        match self.peer.push(input)? {
            Some(Response::Result(value)) => {
                // A trailing unsolicited frame makes this exchange ambiguous.
                // Retain the submission until the transport reports unknown.
                if !input.is_empty() {
                    return Err(INVALID);
                }
                Ok(Some(self.sent.take().ok_or(CLOSED)?.finish(Some(&value))))
            }
            None | Some(Response::Ignored) => Ok(None),
            _ => Err(INVALID),
        }
    }
    pub fn unknown(mut self) -> Checked<Value> {
        self.peer.close();
        Ok(self.sent.take().ok_or(CLOSED)?.finish(None))
    }
}
impl Drop for Exchange<'_, '_> {
    fn drop(&mut self) {
        if self.sent.is_some() {
            self.peer.close()
        }
    }
}

use crate::discovery_gateway::DiscoveryGateway;

/// A single selection is bound to this set of initialized peers. The caller
/// supplies fresh identities from the authority, never from the MCP request.
pub struct ReviewedSources {
    binding: Value,
    gateway: DiscoveryGateway,
    peers: Vec<SourcePeer>,
    operation: Option<Operation>,
}

enum Operation {
    Search(Value),
    Call(usize, Value),
}

impl ReviewedSources {
    pub fn new(selection: &Value, definitions: &[Value]) -> Checked<Self> {
        let binding = crate::tool_discovery::discovery_selection(selection).ok_or(CLOSED)?;
        let reviewed = binding["sources"].as_array().ok_or(CLOSED)?;
        if definitions.len() != reviewed.len() {
            return Err(CLOSED);
        }
        let mut peers = Vec::new();
        for (definition, row) in definitions.iter().zip(reviewed) {
            if definition["id"] != row["id"]
                || definition["revision"] != row["revision"]
                || definition.get("authBindingRevision") != row.get("authBindingRevision")
            {
                return Err(CLOSED);
            }
            peers.push(SourcePeer::new(
                row["id"].as_str().ok_or(CLOSED)?,
                row["revision"].as_str().ok_or(CLOSED)?,
            )?);
        }
        Ok(Self {
            binding,
            gateway: DiscoveryGateway::new(definitions)?,
            peers,
            operation: None,
        })
    }
    pub fn close(&mut self) {
        self.operation = None;
        self.gateway.close();
        for peer in &mut self.peers {
            peer.close()
        }
    }
    fn recheck(&mut self, now: &Value) -> Checked<()> {
        if !self.gateway.matches_review(now)
            || !crate::tool_discovery::same_discovery(&self.binding, now)
        {
            self.close();
            return Err(CLOSED);
        }
        Ok(())
    }
    pub fn initialize(&mut self, now: &Value) -> Checked<Vec<(String, Vec<u8>)>> {
        self.recheck(now)?;
        self.peers
            .iter_mut()
            .map(|p| Ok((p.id.clone(), p.initialize()?)))
            .collect()
    }
    pub fn feed(&mut self, id: &str, input: &mut &[u8]) -> Checked<Option<Response>> {
        let peer = self.peers.iter_mut().find(|p| p.id == id).ok_or(CLOSED)?;
        peer.push(input)
    }
    pub fn begin_search(&mut self, now: &Value, args: &Value) -> Checked<Vec<(String, Vec<u8>)>> {
        self.recheck(now)?;
        DiscoveryGateway::validate_search(args)?;
        if self.operation.is_some() {
            return Err("Another discovery request is active.");
        }
        let requests = self
            .peers
            .iter_mut()
            .map(|p| Ok((p.id.clone(), p.list()?)))
            .collect::<Checked<Vec<_>>>()?;
        self.operation = Some(Operation::Search(args.clone()));
        Ok(requests)
    }
    pub fn finish_search(&mut self, now: &Value) -> Checked<Value> {
        self.recheck(now)?;
        let Some(Operation::Search(args)) = &self.operation else {
            return Err(INVALID);
        };
        let catalogs = self
            .peers
            .iter()
            .map(SourcePeer::catalog)
            .collect::<Checked<Vec<_>>>()?;
        let result = self.gateway.search(args, &catalogs);
        self.operation = None;
        result
    }
    /// Request a second listing on the same peer. A search result alone
    /// cannot be used to submit a tool operation.
    pub fn refresh_for_call(&mut self, now: &Value, args: &Value) -> Checked<(String, Vec<u8>)> {
        self.recheck(now)?;
        if self.operation.is_some() {
            return Err("Another discovery request is active.");
        }
        let id = self.gateway.call_source(args)?;
        let index = self.peers.iter().position(|p| p.id == id).ok_or(CLOSED)?;
        let frame = self.peers[index].list()?;
        self.operation = Some(Operation::Call(index, args.clone()));
        Ok((id.to_owned(), frame))
    }
    /// The callback receives only the exact source, tool and arguments after
    /// the refreshed catalog and schema have been verified. The transport
    /// must check its cancellation and session fence before returning true.
    pub fn approve_once(
        &mut self,
        now: &Value,
        approve: impl FnOnce(&str, &Value) -> bool,
    ) -> Checked<Exchange<'_, '_>> {
        self.recheck(now)?;
        let Some(Operation::Call(index, args)) = self.operation.take() else {
            return Err(INVALID);
        };
        let peer = &mut self.peers[index];
        let pending = self.gateway.preflight(&args, peer.catalog()?.1)?;
        if !approve(pending.source_id(), pending.params()) {
            return Err("Tool request was not approved.");
        }
        let revision = peer.revision.clone();
        peer.submit(pending, &revision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(id: u32, result: Value) -> Vec<u8> {
        encode(json!({"jsonrpc":"2.0","id":id,"result":result})).unwrap()
    }
    #[test]
    fn changed_during_initial_listing_closes_peer() {
        let mut peer = SourcePeer::new("global:sample", &"a".repeat(64)).unwrap();
        peer.initialize().unwrap();
        let init = response(1,json!({"protocolVersion":PROTOCOL,"serverInfo":{"name":"fixture","version":"1"},"capabilities":{"tools":{}}}));
        assert!(matches!(peer.push(&mut init.as_slice()).unwrap(),Some(Response::Initialized(_))));
        peer.list().unwrap();
        let changed = encode(json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"})).unwrap();
        assert!(peer.push(&mut &changed[..8]).unwrap().is_none());
        assert!(peer.push(&mut &changed[8..]).is_err());
        assert!(peer.catalog().is_err());
        assert!(peer.push(&mut response(2,json!({"tools":[]})).as_slice()).is_err());
        assert!(peer.list().is_err());
    }

    #[test]
    fn changed_during_refresh_invalidates_listing_before_approval() {
        use std::cell::Cell;
        let revision = "a".repeat(64);
        let id = "global:sample";
        let selected = json!({"reviewed":true,"sources":[{"id":id,"revision":revision}]});
        let defs = [json!({"id":id,"name":"sample","revision":revision,"disabledTools":[]})];
        let mut owner = ReviewedSources::new(&selected, &defs).unwrap();
        owner.initialize(&selected).unwrap();
        let init = response(1, json!({"protocolVersion":PROTOCOL,"serverInfo":{"name":"fixture","version":"1"},"capabilities":{"tools":{}}}));
        assert!(matches!(owner.feed(id, &mut init.as_slice()).unwrap(),Some(Response::Initialized(_))));
        let catalog = json!({"tools":[{"name":"hello","inputSchema":{"type":"object","properties":{}}}]});
        owner.begin_search(&selected, &json!({"query":""})).unwrap();
        assert!(matches!(owner.feed(id,&mut response(2,catalog.clone()).as_slice()).unwrap(),Some(Response::Catalog)));
        let found = owner.finish_search(&selected).unwrap();
        let call = json!({"sourceId":id,"tool":"hello","catalogRevision":found["sources"][0]["catalogRevision"],"arguments":{}});
        owner.refresh_for_call(&selected,&call).unwrap();
        let changed = encode(json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"})).unwrap();
        assert!(owner.feed(id,&mut changed.as_slice()).is_err());
        assert!(owner.feed(id,&mut response(3,catalog).as_slice()).is_err());
        let approvals = Cell::new(0);
        assert!(owner.approve_once(&selected,|_,_| { approvals.set(approvals.get()+1); true }).is_err());
        assert_eq!(approvals.get(),0);
        assert!(owner.refresh_for_call(&selected,&call).is_err());
    }

    #[test]
    fn changed_after_listing_invalidates_catalog_until_fresh_listing() {
        let mut peer = SourcePeer::new("global:sample", &"a".repeat(64)).unwrap();
        peer.initialize().unwrap();
        let init = response(1,json!({"protocolVersion":PROTOCOL,"serverInfo":{"name":"fixture","version":"1"},"capabilities":{"tools":{}}}));
        assert!(matches!(peer.push(&mut init.as_slice()).unwrap(),Some(Response::Initialized(_))));
        peer.list().unwrap();
        let catalog = json!({"tools":[]});
        assert!(matches!(peer.push(&mut response(2,catalog.clone()).as_slice()).unwrap(),Some(Response::Catalog)));
        let changed = encode(json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"})).unwrap();
        assert!(matches!(peer.push(&mut changed.as_slice()).unwrap(),Some(Response::Changed)));
        assert!(peer.catalog().is_err());
        peer.list().unwrap();
        assert!(matches!(peer.push(&mut response(3,catalog).as_slice()).unwrap(),Some(Response::Catalog)));
        assert!(peer.catalog().is_ok());
    }
    #[test]
    fn reviewed_catalog_and_single_use_receipt() {
        let revision = "a".repeat(64);
        let selected =
            json!({"reviewed":true,"sources":[{"id":"global:sample","revision":revision}]});
        let defs = [
            json!({"id":"global:sample","name":"sample","revision":revision,"disabledTools":["blocked"]}),
        ];
        let mut owner = ReviewedSources::new(&selected, &defs).unwrap();
        assert_eq!(owner.initialize(&selected).unwrap().len(), 1);
        let id = "global:sample";
        let init = response(
            1,
            json!({"protocolVersion":PROTOCOL,"serverInfo":{"name":"fixture","version":"1"},"capabilities":{"tools":{}}}),
        );
        assert!(owner.feed(id, &mut &init[..7]).unwrap().is_none());
        assert!(matches!(
            owner.feed(id, &mut &init[7..]).unwrap(),
            Some(Response::Initialized(_))
        ));
        let catalog = json!({"tools":[{"name":"hello","inputSchema":{"type":"object","properties":{}}},{"name":"blocked","inputSchema":{"type":"object"}}]});
        owner.begin_search(&selected, &json!({"query":""})).unwrap();
        owner
            .feed(id, &mut response(2, catalog.clone()).as_slice())
            .unwrap();
        let result = owner.finish_search(&selected).unwrap();
        assert_eq!(result["sources"][0]["tools"].as_array().unwrap().len(), 1);
        let call = json!({"sourceId":id,"tool":"hello","catalogRevision":result["sources"][0]["catalogRevision"],"arguments":{}});
        assert!(owner.approve_once(&selected, |_, _| true).is_err());
        owner.refresh_for_call(&selected, &call).unwrap();
        owner
            .feed(id, &mut response(3, catalog.clone()).as_slice())
            .unwrap();
        assert!(owner.approve_once(&selected, |_, _| false).is_err());
        owner.refresh_for_call(&selected, &call).unwrap();
        owner
            .feed(id, &mut response(4, catalog.clone()).as_slice())
            .unwrap();
        {
            let mut exchange = owner
                .approve_once(&selected, |source, params| {
                    source == id && params["name"] == "hello"
                })
                .unwrap();
            assert!(exchange.take_frame().is_some());
            assert!(exchange.take_frame().is_none());
            let receipt = exchange
                .push(&mut response(5, json!({"content":[{"type":"text","text":"ok"}]})).as_slice())
                .unwrap()
                .unwrap();
            assert_eq!(receipt["result"]["content"][0]["text"], "ok");
        }
        owner.refresh_for_call(&selected, &call).unwrap();
        owner
            .feed(id, &mut response(6, catalog).as_slice())
            .unwrap();
        let mut exchange = owner.approve_once(&selected, |_, _| true).unwrap();
        exchange.take_frame().unwrap();
        assert_eq!(exchange.unknown().unwrap()["outcome"], "unknown");
        assert!(owner.refresh_for_call(&selected, &call).is_err());
    }
}
