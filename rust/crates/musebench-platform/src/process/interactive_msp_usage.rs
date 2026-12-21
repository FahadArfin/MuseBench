use super::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    time::{SystemTime, UNIX_EPOCH},
};

fn count(value: &Value) -> Option<u64> {
    let n = value.as_f64()?;
    (n.is_finite() && n.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(&n))
        .then_some(n as u64)
}
fn identity(v: &Value, max: usize) -> bool {
    v.as_str()
        .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= max)
}
fn valid_range(r: &Value) -> bool {
    identity(&r["stream"]["id"], 512)
        && identity(&r["stream"]["kind"], 80)
        && identity(&r["first"]["id"], 512)
        && identity(&r["last"]["id"], 512)
        && count(&r["first"]["sequence"])
            .zip(count(&r["last"]["sequence"]))
            .is_some_and(|(a, b)| a <= b)
}
#[derive(Clone, Debug)]
struct Sample {
    session: String,
    cursor: String,
    source: &'static str,
    used: u64,
    window: Option<u64>,
    pressure: &'static str,
    at_ms: i64,
}
impl Sample {
    fn read(v: &Value, session: &str, cursor: &str, source: &'static str) -> Option<Self> {
        if session.is_empty()
            || session.encode_utf16().count() > 200
            || cursor.encode_utf16().count() > 4096
            || (source == "live" && cursor.is_empty())
        {
            return None;
        }
        Some(Self {
            session: session.into(),
            cursor: cursor.into(),
            source,
            used: count(&v["usedTokens"])?,
            window: count(&v["windowTokens"]).filter(|n| *n > 0),
            pressure: match v["pressure"].as_str() {
                Some("normal") => "normal",
                Some("warning") => "warning",
                Some("blocked") => "blocked",
                _ => "unknown",
            },
            at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis()
                .try_into()
                .ok()?,
        })
    }
}
#[derive(Clone, Debug)]
pub struct InteractiveContextUsage {
    actor: Arc<()>,
    session: String,
    sequence: u64,
    sample: Option<Sample>,
}
impl InteractiveContextUsage {
    pub(crate) fn from_peer(&self, peer: &InteractiveMspSession) -> bool {
        Arc::ptr_eq(&self.actor, &peer.shared.actor) && peer.opened.session_id == self.session
    }
    pub(crate) fn sequence(&self) -> u64 {
        self.sequence
    }
    pub(crate) fn reading(&self) -> Option<(i64, Value)> {
        self.sample.as_ref().map(|s| {
            (
                s.at_ms,
                json!({"sessionId":s.session,"viewCursor":s.cursor,"source":s.source,
            "usedTokens":s.used,"windowTokens":s.window,"pressure":s.pressure,"connected":true}),
            )
        })
    }
}
#[derive(Default)]
pub(super) struct UsageTracker {
    bound: Option<(Arc<()>, String)>,
    latest: Option<Sample>,
    sequence: u64,
    dirty: bool,
    seen: HashMap<[u8; 32], [u8; 32]>,
    opening: Vec<(String, String, [u8; 32], Option<Sample>)>,
}
impl UsageTracker {
    pub(super) fn bind(
        &mut self,
        shared: &Shared,
        session: &str,
        cursor: &str,
        raw: Option<&Value>,
    ) -> Result<(), ProcessError> {
        self.bound = Some((shared.actor.clone(), session.into()));
        self.set(raw.and_then(|v| Sample::read(v, session, cursor, "restored")))?;
        for (id, cursor, hash, sample) in std::mem::take(&mut self.opening) {
            if id == session {
                self.live(cursor, hash, sample)?;
            }
        }
        Ok(())
    }
    pub(super) fn receive(&mut self, v: &Value) -> Result<(), ProcessError> {
        let p = &v["params"];
        let Some(session) = p["sessionId"].as_str() else {
            return Ok(());
        };
        if self.bound.as_ref().is_some_and(|(_, s)| s != session) {
            return Ok(());
        }
        if v["jsonrpc"] != "2.0"
            || ["id", "result", "error"]
                .iter()
                .any(|k| v.get(*k).is_some())
        {
            return Err(ProcessError::Rejected);
        }
        let cursor = p["viewCursor"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 32768)
            .ok_or(ProcessError::Rejected)?;
        let hash =
            Sha256::digest(serde_json::to_vec(v).map_err(|_| ProcessError::Rejected)?).into();
        let sample = valid_range(&p["sourceRange"])
            .then(|| Sample::read(p, session, cursor, "live"))
            .flatten();
        if self.bound.is_some() {
            return self.live(cursor.into(), hash, sample);
        }
        if self.opening.len() >= 32 || session.len() > 800 {
            return Err(ProcessError::Rejected);
        }
        self.opening
            .push((session.into(), cursor.into(), hash, sample));
        Ok(())
    }
    fn live(
        &mut self,
        cursor: String,
        hash: [u8; 32],
        sample: Option<Sample>,
    ) -> Result<(), ProcessError> {
        let key = Sha256::digest(cursor.as_bytes()).into();
        if let Some(known) = self.seen.get(&key) {
            return if known == &hash {
                Ok(())
            } else {
                Err(ProcessError::Rejected)
            };
        }
        if self.seen.len() >= 32000 {
            return Err(ProcessError::Rejected);
        }
        self.seen.insert(key, hash);
        self.set(sample)
    }
    fn set(&mut self, sample: Option<Sample>) -> Result<(), ProcessError> {
        self.latest = sample;
        self.sequence = self.sequence.checked_add(1).ok_or(ProcessError::Rejected)?;
        self.dirty = true;
        Ok(())
    }
    pub(super) fn dirty(&self) -> bool {
        self.dirty
    }
    pub(super) fn flush(
        &mut self,
        events: &EventSender,
    ) -> Result<(), ProcessError> {
        if self.dirty {
            let (actor, session) = self.bound.as_ref().ok_or(ProcessError::Rejected)?;
            events
                .try_send(InteractiveMspEvent::ContextUsage(InteractiveContextUsage {
                    actor: actor.clone(),
                    session: session.clone(),
                    sequence: self.sequence,
                    sample: self.latest.clone(),
                }))
                .map_err(|_| ProcessError::Disconnected)?;
            self.dirty = false;
        }
        Ok(())
    }
}
