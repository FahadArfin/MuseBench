//! Isolated, unregistered H3 observation checks. Synthetic bindings confer no owner authority.
use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use std::collections::BTreeMap;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposition {
    Observed,
    Unlinked,
    Duplicate,
    Unknown,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rejected;

// Parse raw JSON before a Value can collapse duplicate members at any depth.
struct Unique(Value);
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("unique JSON data")
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Unique, E> {
                Ok(Unique(Value::Bool(v)))
            }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Unique, E> {
                Ok(Unique(Value::Number(v.into())))
            }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Unique, E> {
                Ok(Unique(Value::Number(v.into())))
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Unique, E> {
                if v.is_finite() && v.fract() == 0.0 && v.abs() <= 9_007_199_254_740_991.0 {
                    return Ok(Unique(Value::Number((v as i64).into())));
                }
                Number::from_f64(v)
                    .map(|n| Unique(Value::Number(n)))
                    .ok_or_else(|| E::custom("invalid number"))
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Unique, E> {
                Ok(Unique(Value::String(v.into())))
            }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Unique, E> {
                Ok(Unique(Value::String(v)))
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique(Value::Null))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Unique, A::Error> {
                let mut out = Vec::new();
                while let Some(Unique(v)) = seq.next_element()? {
                    if out.len() >= 100 {
                        return Err(serde::de::Error::custom("array limit"));
                    }
                    out.push(v);
                }
                Ok(Unique(Value::Array(out)))
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Unique, A::Error> {
                let mut out = Map::new();
                while let Some((key, Unique(v))) = map.next_entry::<String, Unique>()? {
                    if out.len() >= 32 || out.contains_key(&key) {
                        return Err(serde::de::Error::custom("duplicate or excessive members"));
                    }
                    out.insert(key, v);
                }
                Ok(Unique(Value::Object(out)))
            }
        }
        d.deserialize_any(V)
    }
}
fn data(raw: &str) -> Result<Value, Rejected> {
    if raw.len() > 1_048_576 {
        return Err(Rejected);
    }
    let mut d = serde_json::Deserializer::from_str(raw);
    let Unique(v) = Unique::deserialize(&mut d).map_err(|_| Rejected)?;
    d.end().map_err(|_| Rejected)?;
    fn walk(v: &Value, depth: usize, n: &mut usize) -> bool {
        *n += 1;
        if *n > 10_000 || depth > 32 {
            return false;
        }
        match v {
            Value::Array(a) => a.iter().all(|x| walk(x, depth + 1, n)),
            Value::Object(o) => o.values().all(|x| walk(x, depth + 1, n)),
            _ => true,
        }
    }
    if !walk(&v, 0, &mut 0) {
        return Err(Rejected);
    }
    Ok(v)
}
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|m| m.len() == keys.len() && keys.iter().all(|k| m.contains_key(*k)))
}
fn id(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        !s.is_empty() && s.encode_utf16().count() <= 200 && !s.chars().any(|c| c <= '\u{1f}')
    })
}
fn uuid(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        let b = s.as_bytes();
        b.len() == 36
            && b.iter().enumerate().all(|(i, c)| match i {
                8 | 13 | 18 | 23 => *c == b'-',
                14 => *c == b'4',
                19 => matches!(*c, b'8' | b'9' | b'a' | b'b'),
                _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
            })
    })
}
fn serial(v: &Value, positive: bool) -> Option<u64> {
    let s = v.as_str()?;
    if s.is_empty()
        || s.len() > 20
        || !s.bytes().all(|b| b.is_ascii_digit())
        || (s.len() > 1 && s.starts_with('0'))
    {
        return None;
    }
    let n = s.parse::<u64>().ok()?;
    if positive && n == 0 {
        None
    } else {
        Some(n)
    }
}
fn counter(v: &Value) -> bool {
    v.as_u64().is_some_and(|n| n <= 9_007_199_254_740_991)
}
fn target(v: &Value) -> bool {
    exact(v, &["projectId", "taskId"]) && id(&v["projectId"]) && id(&v["taskId"])
}
fn binding(v: &Value) -> bool {
    if !exact(v, &["generation", "lease"]) || !id(&v["generation"]) {
        return false;
    }
    let l = &v["lease"];
    if !exact(
        l,
        &["leaseId", "sourceOwnerEpoch", "storeGeneration", "targets"],
    ) || !uuid(&l["leaseId"])
        || !uuid(&l["sourceOwnerEpoch"])
        || !uuid(&l["storeGeneration"])
    {
        return false;
    }
    let Some(ts) = l["targets"].as_array() else {
        return false;
    };
    if ts.is_empty() || ts.len() > 8 {
        return false;
    }
    let mut seen = std::collections::BTreeSet::new();
    ts.iter()
        .all(|t| target(t) && seen.insert(t["taskId"].as_str().unwrap().to_owned()))
}
fn cause(v: &Value) -> bool {
    match v["kind"].as_str() {
        Some("history-observation") => exact(v, &["kind"]),
        Some("history-retry") => {
            exact(
                v,
                &["kind", "version", "previousSourceSerial", "codeRevision"],
            ) && v["version"].as_u64() == Some(1)
                && serial(&v["previousSourceSerial"], true).is_some()
                && serial(&v["codeRevision"], false).is_some()
        }
        Some("code-event") => {
            exact(v, &["kind", "codeRevision", "resync"])
                && serial(&v["codeRevision"], false).is_some()
                && v["resync"].is_boolean()
        }
        Some("code-snapshot") => {
            exact(v, &["kind", "requestId", "codeRevision"])
                && id(&v["requestId"])
                && serial(&v["codeRevision"], false).is_some()
        }
        Some("code-receipt") => {
            exact(
                v,
                &["kind", "requestId", "method", "outcome", "codeRevision"],
            ) && id(&v["requestId"])
                && id(&v["method"])
                && matches!(
                    v["outcome"].as_str(),
                    Some("applied" | "rejected" | "unknown")
                )
                && serial(&v["codeRevision"], false).is_some()
        }
        _ => false,
    }
}
fn observations(v: &Value, l: &Value) -> Option<(bool, bool)> {
    let values = v.as_array()?;
    let targets = l["targets"].as_array()?;
    if values.len() != targets.len() {
        return None;
    }
    let (mut uncertain, mut unknown) = (false, false);
    for (row, t) in values.iter().zip(targets) {
        if !exact(row, &["target", "historyRevision"]) || row["target"] != *t {
            return None;
        }
        let h = &row["historyRevision"];
        if h["storeGeneration"] != l["storeGeneration"]
            || h["taskId"] != t["taskId"]
            || !counter(&h["databaseEpoch"])
        {
            return None;
        }
        match h["status"].as_str() {
            Some("current")
                if exact(
                    h,
                    &[
                        "status",
                        "storeGeneration",
                        "taskId",
                        "taskRevision",
                        "databaseEpoch",
                    ],
                ) && counter(&h["taskRevision"]) => {}
            Some("pending")
                if exact(
                    h,
                    &[
                        "status",
                        "storeGeneration",
                        "taskId",
                        "databaseEpoch",
                        "reason",
                    ],
                ) && h["reason"] == "history-transaction-unsettled" =>
            {
                uncertain = true
            }
            Some("unknown")
                if exact(
                    h,
                    &[
                        "status",
                        "storeGeneration",
                        "taskId",
                        "databaseEpoch",
                        "reason",
                    ],
                ) && matches!(
                    h["reason"].as_str(),
                    Some(
                        "external-database-change" | "write-outcome-unknown" | "revision-exhausted"
                    )
                ) =>
            {
                uncertain = true;
                unknown = true;
            }
            _ => return None,
        }
    }
    Some((uncertain, unknown))
}
struct BodyTicket {
    stamp: Value,
    binding_hash: String,
    total: u64,
    next_cursor: Option<String>,
    next_offset: u64,
    complete: bool,
}
/// Closed source observation. Parsing does not itself grant a process/lease owner.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IdleSourceOwner {
    pub id: String,
    pub generation: String,
    pub pid: u64,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IdleSourceTarget {
    pub project_id: String,
    pub task_id: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IdleSourceState {
    Started,
    Observed,
    Ended,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct IdleSourceReceipt {
    pub session_id: String,
    pub state: IdleSourceState,
    pub source_owner: IdleSourceOwner,
    pub lease_id: String,
    pub source_owner_epoch: String,
    pub target: IdleSourceTarget,
    pub history_revision: Value,
    pub code_revision: String,
    pub plan_sha256: String,
    pub phase_id: String,
    pub selection: String,
    pub retained_count: u64,
    pub ordinal_scope: String,
    pub first_ordinal: u64,
    pub last_ordinal: u64,
    pub corpus_sha256: String,
    pub retained_content_sha256: String,
    pub loaded_count: u64,
    pub loaded_first_id: String,
    pub loaded_last_id: String,
    pub loaded_ids_sha256: String,
    pub loaded_content_sha256: String,
    pub active_runtime_count: u64,
    pub controller_stream_tasks: u64,
    pub started_at_ms: u64,
    pub observed_at_ms: u64,
    pub elapsed_ms: u64,
    pub duration_ms: u64,
}
pub struct HistoryConsumer {
    binding: Value,
    body_tickets: BTreeMap<String, BodyTicket>,
    current_stamps: BTreeMap<String, Value>,
    high_water: BTreeMap<String, (u64, u64)>,
    latest: Option<u64>,
    retained: BTreeMap<u64, Value>,
    last_ack: Option<u64>,
    idle: Option<IdleSourceReceipt>,
    idle_serial: Option<u64>,
    idle_acknowledged: bool,
    unknown: bool,
    closed: bool,
}
impl HistoryConsumer {
    pub fn new(synthetic_binding: &str) -> Result<Self, Rejected> {
        let b = data(synthetic_binding)?;
        if !binding(&b) {
            return Err(Rejected);
        }
        Ok(Self {
            binding: b,
            body_tickets: BTreeMap::new(),
            current_stamps: BTreeMap::new(),
            high_water: BTreeMap::new(),
            latest: None,
            retained: BTreeMap::new(),
            last_ack: None,
            idle: None,
            idle_serial: None,
            idle_acknowledged: false,
            unknown: false,
            closed: false,
        })
    }
    pub fn ingest(&mut self, raw_frame: &str) -> Result<Disposition, Rejected> {
        if self.closed {
            return Err(Rejected);
        }
        let v = data(raw_frame)?;
        let l = &self.binding["lease"];
        if !exact(
            &v,
            &[
                "protocol",
                "generation",
                "contract",
                "endpointVersion",
                "kind",
                "domain",
                "leaseId",
                "sourceSerial",
                "cause",
                "observations",
            ],
        ) || v["protocol"] != 2
            || v["generation"] != self.binding["generation"]
            || v["contract"] != "native-code-history-v1"
            || v["endpointVersion"] != 1
            || v["kind"] != "history.native.invalidated"
            || v["domain"] != "code-history"
            || v["leaseId"] != l["leaseId"]
            || !cause(&v["cause"])
        {
            return Err(Rejected);
        }
        let n = serial(&v["sourceSerial"], true).ok_or(Rejected)?;
        let (uncertain, unknown) = observations(&v["observations"], l).ok_or(Rejected)?;
        let predecessor = if v["cause"]["kind"] == "history-retry" {
            let p = serial(&v["cause"]["previousSourceSerial"], true).ok_or(Rejected)?;
            if p >= n {
                return Err(Rejected);
            }
            Some(p)
        } else {
            None
        };
        if let Some(old) = self.retained.get(&n) {
            return if old == &v {
                Ok(Disposition::Duplicate)
            } else {
                Err(Rejected)
            };
        }
        if self.latest.is_some_and(|latest| n <= latest) {
            self.unknown = true;
            return Err(Rejected);
        }
        if self.retained.len() >= 64 {
            return Err(Rejected);
        }
        let unlinked =
            predecessor.is_some_and(|p| self.latest != Some(p) || !self.retained.contains_key(&p));
        self.update_observations(&v["observations"])?;
        self.latest = Some(n);
        self.retained.insert(n, v);
        self.unknown |= unknown;
        Ok(if uncertain || self.unknown {
            Disposition::Unknown
        } else if unlinked {
            Disposition::Unlinked
        } else {
            Disposition::Observed
        })
    }
    /// Parse a source bind response against its exact pending request; this is
    /// data validation only and does not grant native owner authority.
    pub fn from_bind(raw_request: &str, raw_response: &str) -> Result<Self, Rejected> {
        let req = data(raw_request)?;
        let res = data(raw_response)?;
        if !id(&req["generation"])
            || req["method"] != "bind"
            || !response_shape(&req, &res, &req["generation"], None, raw_response.len())
            || res.get("error").is_some()
        {
            return Err(Rejected);
        }
        let b = serde_json::json!({"generation":req["generation"],"lease":res["result"]["lease"]});
        let mut consumer = Self::new(&b.to_string())?;
        consumer.record_response(res)?;
        Ok(consumer)
    }
    /// Validate exact request/response bytes before admitting a response serial.
    pub fn ingest_response(
        &mut self,
        raw_request: &str,
        raw_response: &str,
    ) -> Result<Disposition, Rejected> {
        if self.closed || self.unknown {
            return Err(Rejected);
        }
        let req = data(raw_request)?;
        let res = data(raw_response)?;
        if req["method"] == "bind"
            || !response_shape(
                &req,
                &res,
                &self.binding["generation"],
                Some(&self.binding["lease"]),
                raw_response.len(),
            )
            || res.get("error").is_some()
        {
            return Err(Rejected);
        }
        if let Some(n) = serial(&res["result"]["sourceSerial"], true) {
            if let Some(old) = self.retained.get(&n) {
                if old == &res {
                    return Ok(Disposition::Duplicate);
                }
                self.unknown = true;
                return Err(Rejected);
            }
        }
        let method = req["method"].as_str().ok_or(Rejected)?;
        if method == "readBody" {
            let reference = req["params"]["bodyRef"].as_str().ok_or(Rejected)?;
            let ticket = self.body_tickets.get(reference).ok_or(Rejected)?;
            let cursor = req["params"].get("cursor").and_then(Value::as_str);
            let chunk = &res["result"]["chunk"];
            if ticket.complete
                || cursor != ticket.next_cursor.as_deref()
                || res["result"]["historyRevision"] != ticket.stamp
                || chunk["bodyBindingSha256"] != ticket.binding_hash
                || chunk["totalUtf16Length"].as_u64() != Some(ticket.total)
                || chunk["offset"].as_u64() != Some(ticket.next_offset)
            {
                return Err(Rejected);
            }
        }
        if method == "readPage" {
            let mut references = std::collections::BTreeSet::new();
            if !res["result"]["page"]["messages"]
                .as_array()
                .ok_or(Rejected)?
                .iter()
                .all(|m| references.insert(m["bodyRef"].as_str().unwrap()))
            {
                return Err(Rejected);
            }
        }
        if method == "readPage" || method == "readBody" {
            let stamp = &res["result"]["historyRevision"];
            let task = stamp["taskId"].as_str().ok_or(Rejected)?;
            if self.current_stamps.get(task) != Some(stamp) {
                return Err(Rejected);
            }
        }
        let idle = if matches!(method, "idleStart" | "idleObserve" | "idleEnd") {
            self.validate_idle_request(&req)?;
            let receipt: IdleSourceReceipt =
                serde_json::from_value(res["result"]["idle"].clone()).map_err(|_| Rejected)?;
            if let Some(old) = &self.idle {
                let mut baseline = old.clone();
                baseline.state = receipt.state;
                baseline.observed_at_ms = receipt.observed_at_ms;
                baseline.elapsed_ms = receipt.elapsed_ms;
                if baseline != receipt || receipt.observed_at_ms < old.observed_at_ms {
                    return Err(Rejected);
                }
            }
            Some(receipt)
        } else {
            None
        };
        let disposition = match method {
            "observe" | "readPage" | "readBody" | "idleStart" | "idleObserve" | "idleEnd" => {
                self.record_response(res.clone())?
            }
            _ => return Err(Rejected),
        };
        if disposition == Disposition::Duplicate {
            return Ok(disposition);
        }
        if let Some(receipt) = idle {
            self.idle = Some(receipt);
            self.idle_serial = serial(&res["result"]["sourceSerial"], true);
            self.idle_acknowledged = false;
        }
        if method == "readPage" {
            let mut tickets = BTreeMap::new();
            for message in res["result"]["page"]["messages"]
                .as_array()
                .ok_or(Rejected)?
            {
                let reference = message["bodyRef"].as_str().ok_or(Rejected)?.to_owned();
                let ticket = BodyTicket {
                    stamp: res["result"]["historyRevision"].clone(),
                    binding_hash: message["bodyBindingSha256"]
                        .as_str()
                        .ok_or(Rejected)?
                        .to_owned(),
                    total: message["totalUtf16Length"].as_u64().ok_or(Rejected)?,
                    next_cursor: None,
                    next_offset: 0,
                    complete: false,
                };
                if tickets.insert(reference, ticket).is_some() {
                    self.unknown = true;
                    return Err(Rejected);
                }
            }
            self.body_tickets = tickets;
        } else if method == "readBody" {
            let ticket = self
                .body_tickets
                .get_mut(req["params"]["bodyRef"].as_str().ok_or(Rejected)?)
                .ok_or(Rejected)?;
            let chunk = &res["result"]["chunk"];
            ticket.next_offset += chunk["text"]
                .as_str()
                .ok_or(Rejected)?
                .encode_utf16()
                .count() as u64;
            ticket.next_cursor = chunk["nextCursor"].as_str().map(str::to_owned);
            ticket.complete = ticket.next_cursor.is_none();
        }
        Ok(disposition)
    }
    // Only locally constructed Values use these methods; raw peer frames
    // always go through duplicate-key rejection before validation.
    pub fn validate_bind_request_value(req: &Value) -> Result<(), Rejected> {
        if req["method"] != "bind"
            || !id(&req["generation"])
            || !request_shape(req, &req["generation"], None)
        {
            return Err(Rejected);
        }
        Ok(())
    }
    pub fn validate_request_value(&self, req: &Value) -> Result<(), Rejected> {
        if self.closed
            || self.unknown
            || !request_shape(
                req,
                &self.binding["generation"],
                Some(&self.binding["lease"]),
            )
        {
            return Err(Rejected);
        }
        self.validate_idle_request(req)?;
        if req["method"] == "readBody" {
            let ticket = self
                .body_tickets
                .get(req["params"]["bodyRef"].as_str().ok_or(Rejected)?)
                .ok_or(Rejected)?;
            if ticket.complete
                || req["params"].get("cursor").and_then(Value::as_str)
                    != ticket.next_cursor.as_deref()
            {
                return Err(Rejected);
            }
        }
        Ok(())
    }
    pub fn validate_bind_request(raw: &str) -> Result<(), Rejected> {
        let req = data(raw)?;
        if req["method"] != "bind"
            || !id(&req["generation"])
            || !request_shape(&req, &req["generation"], None)
        {
            return Err(Rejected);
        }
        Ok(())
    }
    pub fn validate_request(&self, raw: &str) -> Result<(), Rejected> {
        let req = data(raw)?;
        if self.closed
            || self.unknown
            || !request_shape(
                &req,
                &self.binding["generation"],
                Some(&self.binding["lease"]),
            )
        {
            return Err(Rejected);
        }
        self.validate_idle_request(&req)?;
        if req["method"] == "readBody" {
            let ticket = self
                .body_tickets
                .get(req["params"]["bodyRef"].as_str().ok_or(Rejected)?)
                .ok_or(Rejected)?;
            if ticket.complete
                || req["params"].get("cursor").and_then(Value::as_str)
                    != ticket.next_cursor.as_deref()
            {
                return Err(Rejected);
            }
        }
        Ok(())
    }
    pub fn validate_bind_error(raw_request: &str, raw_response: &str) -> Result<(), Rejected> {
        let req = data(raw_request)?;
        let res = data(raw_response)?;
        if req["method"] != "bind"
            || !id(&req["generation"])
            || !response_shape(&req, &res, &req["generation"], None, raw_response.len())
            || res.get("error").is_none()
        {
            return Err(Rejected);
        }
        Ok(())
    }
    pub fn validate_request_error(
        &self,
        raw_request: &str,
        raw_response: &str,
    ) -> Result<(), Rejected> {
        let req = data(raw_request)?;
        let res = data(raw_response)?;
        if self.closed
            || !response_shape(
                &req,
                &res,
                &self.binding["generation"],
                Some(&self.binding["lease"]),
                raw_response.len(),
            )
            || res.get("error").is_none()
        {
            return Err(Rejected);
        }
        Ok(())
    }
    pub fn validate_close_response(
        &self,
        raw_request: &str,
        raw_response: &str,
    ) -> Result<(), Rejected> {
        if self.closed || self.unknown {
            return Err(Rejected);
        }
        let req = data(raw_request)?;
        let res = data(raw_response)?;
        if req["method"] != "close"
            || !response_shape(
                &req,
                &res,
                &self.binding["generation"],
                Some(&self.binding["lease"]),
                raw_response.len(),
            )
            || res.get("error").is_some()
        {
            return Err(Rejected);
        }
        Ok(())
    }
    pub fn unavailable(&self) -> bool {
        self.closed || self.unknown
    }
    fn update_observations(&mut self, rows: &Value) -> Result<(), Rejected> {
        let rows = rows.as_array().ok_or(Rejected)?;
        // Validate every row before mutating any target; a pending row cannot
        // erase the last current revision's monotonic high-water mark.
        for row in rows {
            let task = row["target"]["taskId"].as_str().ok_or(Rejected)?;
            let stamp = &row["historyRevision"];
            if stamp["status"] == "current" {
                let revision = stamp["taskRevision"].as_u64().ok_or(Rejected)?;
                let epoch = stamp["databaseEpoch"].as_u64().ok_or(Rejected)?;
                if self
                    .high_water
                    .get(task)
                    .is_some_and(|(old_revision, old_epoch)| {
                        revision < *old_revision || epoch < *old_epoch
                    })
                {
                    self.unknown = true;
                    return Err(Rejected);
                }
            }
        }
        for row in rows {
            let task = row["target"]["taskId"].as_str().ok_or(Rejected)?.to_owned();
            let stamp = row["historyRevision"].clone();
            if stamp["status"] == "current" {
                self.high_water.insert(
                    task.clone(),
                    (
                        stamp["taskRevision"].as_u64().ok_or(Rejected)?,
                        stamp["databaseEpoch"].as_u64().ok_or(Rejected)?,
                    ),
                );
            }
            self.body_tickets.retain(|_, ticket| {
                ticket.stamp["taskId"] != task
                    || (stamp["status"] == "current" && ticket.stamp == stamp)
            });
            self.current_stamps.insert(task, stamp);
        }
        Ok(())
    }
    fn record_response(&mut self, value: Value) -> Result<Disposition, Rejected> {
        let n = serial(&value["result"]["sourceSerial"], true).ok_or(Rejected)?;
        if let Some(old) = self.retained.get(&n) {
            if old == &value {
                return Ok(Disposition::Duplicate);
            }
            self.unknown = true;
            return Err(Rejected);
        }
        if self.latest.is_some_and(|latest| n <= latest) {
            self.unknown = true;
            return Err(Rejected);
        }
        if self.retained.len() >= 64 {
            return Err(Rejected);
        }
        let uncertain = if value["method"] == "bind" || value["method"] == "observe" {
            let (pending, unknown) =
                observations(&value["result"]["observations"], &self.binding["lease"])
                    .ok_or(Rejected)?;
            self.unknown |= unknown;
            pending
        } else {
            false
        };
        if value["method"] == "bind" || value["method"] == "observe" {
            self.update_observations(&value["result"]["observations"])?;
        }
        self.latest = Some(n);
        self.retained.insert(n, value);
        Ok(if uncertain || self.unknown {
            Disposition::Unknown
        } else {
            Disposition::Observed
        })
    }
    pub fn acknowledge(&mut self, serial_text: &str) -> Result<(), Rejected> {
        if self.closed {
            return Err(Rejected);
        }
        let id = serial(&Value::String(serial_text.into()), true).ok_or(Rejected)?;
        if self.retained.remove(&id).is_some() {
            self.last_ack = Some(id);
            if self.idle_serial == Some(id) {
                self.idle_acknowledged = true;
            }
            Ok(())
        } else if self.last_ack == Some(id) {
            Ok(())
        } else {
            Err(Rejected)
        }
    }
    fn validate_idle_request(&self, req: &Value) -> Result<(), Rejected> {
        match req["method"].as_str() {
            Some("idleStart") => {
                if self.idle.is_some()
                    || self.current_stamps.get("fixture-history")
                        != Some(&req["params"]["expectedHistoryRevision"])
                {
                    return Err(Rejected);
                }
            }
            Some("idleObserve" | "idleEnd") => {
                let receipt = self.idle.as_ref().ok_or(Rejected)?;
                if !self.idle_acknowledged
                    || receipt.state == IdleSourceState::Ended
                    || req["params"]["sessionId"] != receipt.session_id
                    || self.current_stamps.get("fixture-history") != Some(&receipt.history_revision)
                {
                    return Err(Rejected);
                }
            }
            _ => {}
        }
        Ok(())
    }
    /// Only the exact acknowledged idle response is exposed to the original owner.
    pub fn idle_receipt(&self) -> Option<&IdleSourceReceipt> {
        if self.closed || self.unknown || self.idle_serial.is_none() || !self.idle_acknowledged {
            return None;
        }
        let receipt = self.idle.as_ref()?;
        (self.current_stamps.get("fixture-history") == Some(&receipt.history_revision))
            .then_some(receipt)
    }
    pub fn latest_serial(&self) -> Option<u64> {
        self.latest
    }
    pub fn permits_code_preservation(&self) -> bool {
        false
    }
    pub fn close(&mut self) {
        self.closed = true;
        self.retained.clear();
        self.body_tickets.clear();
        self.current_stamps.clear();
        self.high_water.clear();
        self.last_ack = None;
        self.idle = None;
        self.idle_serial = None;
        self.idle_acknowledged = false;
    }
}

// Response DTO checks share the same raw unique-key parser and ledger as events.
fn bounded_text(v: &Value, units: usize, bytes: usize, min: usize) -> bool {
    v.as_str().is_some_and(|s| {
        s.encode_utf16().count() >= min && s.encode_utf16().count() <= units && s.len() <= bytes
    })
}
fn token(v: &Value) -> bool {
    bounded_text(v, 4096, usize::MAX, 1)
}
fn hash(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    })
}
fn nullable_token(v: &Value) -> bool {
    v.is_null() || token(v)
}
fn has_optional(v: &Value, required: &[&str], optional: &[&str]) -> bool {
    v.as_object().is_some_and(|m| {
        required.iter().all(|k| m.contains_key(*k))
            && m.keys()
                .all(|k| required.contains(&k.as_str()) || optional.contains(&k.as_str()))
    })
}
fn is_current_stamp(v: &Value, lease: &Value, task: Option<&str>) -> bool {
    exact(
        v,
        &[
            "status",
            "storeGeneration",
            "taskId",
            "taskRevision",
            "databaseEpoch",
        ],
    ) && v["status"] == "current"
        && v["storeGeneration"] == lease["storeGeneration"]
        && id(&v["taskId"])
        && task.is_none_or(|t| v["taskId"] == t)
        && counter(&v["taskRevision"])
        && counter(&v["databaseEpoch"])
        && lease["targets"]
            .as_array()
            .is_some_and(|ts| ts.iter().any(|t| t["taskId"] == v["taskId"]))
}
fn request_shape(req: &Value, generation: &Value, lease: Option<&Value>) -> bool {
    let method = req["method"].as_str().unwrap_or("");
    let is_bind = method == "bind";
    let mut keys = vec![
        "protocol",
        "generation",
        "contract",
        "endpointVersion",
        "kind",
        "domain",
        "requestId",
        "method",
        "params",
    ];
    if !is_bind {
        keys.push("leaseId");
    }
    if !exact(req, &keys)
        || req["protocol"] != 2
        || req["generation"] != *generation
        || req["contract"] != "native-code-history-v1"
        || req["endpointVersion"] != 1
        || req["kind"] != "history.native.request"
        || req["domain"] != "code-history"
        || !id(&req["requestId"])
    {
        return false;
    }
    if is_bind {
        if lease.is_some() || !exact(&req["params"], &["targets"]) {
            return false;
        }
        let Some(targets) = req["params"]["targets"].as_array() else {
            return false;
        };
        if targets.is_empty() || targets.len() > 8 {
            return false;
        }
        let mut tasks = std::collections::BTreeSet::new();
        return targets
            .iter()
            .all(|t| target(t) && tasks.insert(t["taskId"].as_str().unwrap()));
    }
    let Some(lease) = lease else {
        return false;
    };
    if req["leaseId"] != lease["leaseId"] {
        return false;
    }
    let p = &req["params"];
    match method {
        "observe" => exact(p, &[]) || (exact(p, &["codeWatermark"]) && p["codeWatermark"] == true),
        "close" => exact(p, &[]),
        "idleStart" => {
            exact(
                p,
                &[
                    "target",
                    "expectedHistoryRevision",
                    "expectedCodeRevision",
                    "loadedIdsSha256",
                    "loadedContentSha256",
                ],
            ) && p["target"]["projectId"] == "fixture-project-history"
                && p["target"]["taskId"] == "fixture-history"
                && target(&p["target"])
                && lease["targets"]
                    .as_array()
                    .is_some_and(|targets| targets.contains(&p["target"]))
                && is_current_stamp(
                    &p["expectedHistoryRevision"],
                    lease,
                    Some("fixture-history"),
                )
                && serial(&p["expectedCodeRevision"], false).is_some()
                && hash(&p["loadedIdsSha256"])
                && hash(&p["loadedContentSha256"])
        }
        "idleObserve" | "idleEnd" => exact(p, &["sessionId"]) && uuid(&p["sessionId"]),
        "ack" => exact(p, &["sourceSerial"]) && serial(&p["sourceSerial"], true).is_some(),
        "readPage" => {
            has_optional(
                p,
                &["taskId", "expectedHistoryRevision", "pageSize"],
                &["cursor"],
            ) && id(&p["taskId"])
                && is_current_stamp(&p["expectedHistoryRevision"], lease, p["taskId"].as_str())
                && p["pageSize"]
                    .as_u64()
                    .is_some_and(|n| (1..=100).contains(&n))
                && (!p.as_object().unwrap().contains_key("cursor") || token(&p["cursor"]))
        }
        "readBody" => {
            has_optional(p, &["bodyRef"], &["cursor"])
                && token(&p["bodyRef"])
                && (!p.as_object().unwrap().contains_key("cursor") || token(&p["cursor"]))
        }
        _ => false,
    }
}
fn valid_preview(v: &Value) -> bool {
    let keys = [
        "id",
        "role",
        "at",
        "textPreview",
        "previewIncomplete",
        "captureTruncated",
        "bodyRef",
        "bodyBindingSha256",
        "totalUtf16Length",
        "attachments",
    ];
    if !has_optional(v, &keys, &["turnId"])
        || !id(&v["id"])
        || !matches!(v["role"].as_str(), Some("user" | "assistant" | "system"))
        || !bounded_text(&v["at"], 100, 100, 0)
        || !bounded_text(&v["textPreview"], 8192, 8192, 0)
        || !v["previewIncomplete"].is_boolean()
        || !v["captureTruncated"].is_boolean()
        || !token(&v["bodyRef"])
        || !hash(&v["bodyBindingSha256"])
        || !v["totalUtf16Length"]
            .as_u64()
            .is_some_and(|n| n <= 1_048_576)
    {
        return false;
    }
    if v.as_object().unwrap().contains_key("turnId") && !id(&v["turnId"]) {
        return false;
    }
    let units = v["textPreview"].as_str().unwrap().encode_utf16().count() as u64;
    let total = v["totalUtf16Length"].as_u64().unwrap();
    if units > total || v["previewIncomplete"].as_bool() != Some(units < total) {
        return false;
    }
    v["attachments"].as_array().is_some_and(|a| {
        a.len() <= 20
            && a.iter().all(|x| {
                exact(x, &["id", "name", "mime"])
                    && id(&x["id"])
                    && bounded_text(&x["name"], 200, 200, 0)
                    && bounded_text(&x["mime"], 100, 100, 0)
            })
    })
}
fn valid_page(v: &Value, page_size: u64) -> bool {
    if !exact(v, &["messages", "nextCursor", "coverage", "total"])
        || !nullable_token(&v["nextCursor"])
        || !matches!(
            v["coverage"].as_str(),
            Some("app-received" | "retained-legacy")
        )
        || !counter(&v["total"])
    {
        return false;
    }
    let Some(items) = v["messages"].as_array() else {
        return false;
    };
    if items.len() > 100
        || items.len() as u64 > page_size
        || v["total"].as_u64().unwrap() < items.len() as u64
        || (!v["nextCursor"].is_null() && items.is_empty())
    {
        return false;
    }
    let mut ids = std::collections::BTreeSet::new();
    items
        .iter()
        .all(|x| valid_preview(x) && ids.insert(x["id"].as_str().unwrap().to_owned()))
}
fn valid_chunk(v: &Value) -> bool {
    use sha2::{Digest, Sha256};
    if !exact(
        v,
        &[
            "text",
            "offset",
            "totalUtf16Length",
            "bodyBindingSha256",
            "chunkSha256",
            "nextCursor",
            "captureTruncated",
            "coverage",
        ],
    ) || !bounded_text(&v["text"], 12000, 65536, 0)
        || !v["offset"].as_u64().is_some_and(|n| n <= 1_048_576)
        || !v["totalUtf16Length"]
            .as_u64()
            .is_some_and(|n| n <= 1_048_576)
        || !hash(&v["bodyBindingSha256"])
        || !hash(&v["chunkSha256"])
        || !nullable_token(&v["nextCursor"])
        || !v["captureTruncated"].is_boolean()
        || !matches!(
            v["coverage"].as_str(),
            Some("app-received" | "retained-legacy")
        )
    {
        return false;
    }
    let s = v["text"].as_str().unwrap();
    let units = s.encode_utf16().count() as u64;
    let offset = v["offset"].as_u64().unwrap();
    let total = v["totalUtf16Length"].as_u64().unwrap();
    let end = offset + units;
    if format!("{:x}", Sha256::digest(s.as_bytes())) != v["chunkSha256"].as_str().unwrap()
        || end > total
    {
        return false;
    }
    if total == 0 {
        offset == 0 && s.is_empty() && v["nextCursor"].is_null()
    } else {
        !s.is_empty() && (end == total) == v["nextCursor"].is_null()
    }
}
fn valid_failure(v: &Value) -> bool {
    if !has_optional(v, &["code", "message"], &["reason"])
        || !bounded_text(&v["message"], 500, usize::MAX, 1)
    {
        return false;
    }
    match v["code"].as_str() {
        Some("pending") => v["reason"] == "history-transaction-unsettled",
        Some("unknown") => matches!(
            v["reason"].as_str(),
            Some("external-database-change" | "write-outcome-unknown" | "revision-exhausted")
        ),
        Some("invalid" | "unavailable" | "stale" | "capacity" | "closing") => {
            !v.as_object().unwrap().contains_key("reason")
        }
        _ => false,
    }
}
fn idle_shape(v: &Value, req: &Value, generation: &Value, lease: &Value) -> bool {
    let Ok(r) = serde_json::from_value::<IdleSourceReceipt>(v.clone()) else {
        return false;
    };
    let expected = match req["method"].as_str() {
        Some("idleStart") => IdleSourceState::Started,
        Some("idleObserve") => IdleSourceState::Observed,
        Some("idleEnd") => IdleSourceState::Ended,
        _ => return false,
    };
    if !uuid(&v["sessionId"])
        || r.state != expected
        || !id(&v["sourceOwner"]["id"])
        || v["sourceOwner"]["generation"] != *generation
        || !(1..=u32::MAX as u64).contains(&r.source_owner.pid)
        || v["leaseId"] != lease["leaseId"]
        || v["sourceOwnerEpoch"] != lease["sourceOwnerEpoch"]
        || r.target.project_id != "fixture-project-history"
        || r.target.task_id != "fixture-history"
        || !lease["targets"]
            .as_array()
            .is_some_and(|targets| targets.contains(&v["target"]))
        || !is_current_stamp(&r.history_revision, lease, Some("fixture-history"))
        || serial(&v["codeRevision"], false).is_none()
        || !hash(&v["planSha256"])
        || !id(&v["phaseId"])
        || !token(&v["selection"])
        || r.retained_count != 10000
        || r.ordinal_scope != "sealed-corpus-zero-based"
        || r.first_ordinal != 0
        || r.last_ordinal != 9999
        || r.loaded_count != 600
        || r.loaded_first_id != "message-09400"
        || r.loaded_last_id != "message-09999"
        || r.active_runtime_count != 0
        || r.controller_stream_tasks != 0
        || r.duration_ms != 120000
        || ![
            "corpusSha256",
            "retainedContentSha256",
            "loadedIdsSha256",
            "loadedContentSha256",
        ]
        .iter()
        .all(|key| hash(&v[*key]))
        || !["startedAtMs", "observedAtMs", "elapsedMs"]
            .iter()
            .all(|key| counter(&v[*key]))
        || r.observed_at_ms.checked_sub(r.started_at_ms) != Some(r.elapsed_ms)
        || r.elapsed_ms > 130000
    {
        return false;
    }
    if expected == IdleSourceState::Started {
        r.elapsed_ms == 0
            && v["target"] == req["params"]["target"]
            && r.history_revision == req["params"]["expectedHistoryRevision"]
            && v["codeRevision"] == req["params"]["expectedCodeRevision"]
            && v["loadedIdsSha256"] == req["params"]["loadedIdsSha256"]
            && v["loadedContentSha256"] == req["params"]["loadedContentSha256"]
    } else {
        v["sessionId"] == req["params"]["sessionId"]
            && (expected != IdleSourceState::Ended || r.elapsed_ms >= 120000)
    }
}
fn response_shape(
    req: &Value,
    v: &Value,
    generation: &Value,
    lease: Option<&Value>,
    raw_len: usize,
) -> bool {
    if !request_shape(req, generation, lease) {
        return false;
    }
    let is_bind = req["method"] == "bind";
    let mut keys = vec![
        "protocol",
        "generation",
        "contract",
        "endpointVersion",
        "kind",
        "domain",
        "requestId",
        "method",
    ];
    if !is_bind {
        keys.push("leaseId");
    }
    if !has_optional(v, &keys, &["result", "error"])
        || v["protocol"] != 2
        || v["generation"] != *generation
        || v["contract"] != "native-code-history-v1"
        || v["endpointVersion"] != 1
        || v["kind"] != "history.native.response"
        || v["domain"] != "code-history"
        || v["requestId"] != req["requestId"]
        || v["method"] != req["method"]
        || (!is_bind && v["leaseId"] != req["leaseId"])
    {
        return false;
    }
    let obj = v.as_object().unwrap();
    if obj.contains_key("result") == obj.contains_key("error") {
        return false;
    }
    if obj.contains_key("error") {
        return valid_failure(&v["error"]);
    }
    let r = &v["result"];
    match req["method"].as_str() {
        Some("bind") => {
            let b = serde_json::json!({"generation":generation,"lease":r["lease"]});
            exact(r, &["lease", "sourceSerial", "observations"])
                && binding(&b)
                && r["lease"]["targets"] == req["params"]["targets"]
                && serial(&r["sourceSerial"], true).is_some()
                && observations(&r["observations"], &r["lease"]).is_some()
        }
        Some("observe") => {
            (if req["params"]["codeWatermark"] == true {
                exact(r, &["sourceSerial", "observations", "codeRevision"])
                    && serial(&r["codeRevision"], false).is_some()
            } else {
                exact(r, &["sourceSerial", "observations"])
            }) && serial(&r["sourceSerial"], true).is_some()
                && observations(&r["observations"], lease.unwrap()).is_some()
        }
        Some("readPage") => {
            raw_len + 4 <= 524_288
                && exact(
                    r,
                    &["sourceSerial", "codeRevision", "historyRevision", "page"],
                )
                && serial(&r["sourceSerial"], true).is_some()
                && serial(&r["codeRevision"], false).is_some()
                && is_current_stamp(
                    &r["historyRevision"],
                    lease.unwrap(),
                    req["params"]["taskId"].as_str(),
                )
                && r["historyRevision"] == req["params"]["expectedHistoryRevision"]
                && valid_page(&r["page"], req["params"]["pageSize"].as_u64().unwrap())
        }
        Some("readBody") => {
            exact(
                r,
                &["sourceSerial", "codeRevision", "historyRevision", "chunk"],
            ) && serial(&r["sourceSerial"], true).is_some()
                && serial(&r["codeRevision"], false).is_some()
                && is_current_stamp(&r["historyRevision"], lease.unwrap(), None)
                && valid_chunk(&r["chunk"])
        }
        Some("idleStart" | "idleObserve" | "idleEnd") => {
            exact(r, &["sourceSerial", "codeRevision", "idle"])
                && serial(&r["sourceSerial"], true).is_some()
                && serial(&r["codeRevision"], false).is_some()
                && r["codeRevision"] == r["idle"]["codeRevision"]
                && idle_shape(&r["idle"], req, generation, lease.unwrap())
        }
        Some("ack") => {
            exact(r, &["acknowledgedSourceSerial"])
                && r["acknowledgedSourceSerial"] == req["params"]["sourceSerial"]
        }
        Some("close") => {
            exact(r, &["admissionClosed", "pendingReads"])
                && r["admissionClosed"] == true
                && r["pendingReads"] == 0
        }
        _ => false,
    }
}
