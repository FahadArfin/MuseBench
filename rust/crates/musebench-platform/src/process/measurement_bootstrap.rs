//! Private four-frame measurement exchange. It does not confer owner authority.
//! The caller retains the same channel and owner on success and failure.
use base64::{
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
    Engine as _,
};
use serde::{
    de::{Deserializer, MapAccess, SeqAccess, Visitor},
    Deserialize, Serialize,
};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fmt, time::Instant};
use zeroize::{Zeroize, Zeroizing};

#[derive(Debug)]
pub struct Ready {
    pub source_owner_id: String,
    pub source_generation: String,
    pub child_pid: u32,
    pub plan_sha256: String,
    pub phase_id: String,
}
/// Production implementations must make each operation cancellable at the
/// supplied absolute deadline and retain the original owner on uncertainty.
pub trait Channel {
    fn write(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), ()>;
    // Same owned channel serializes checking already observed bytes and commit.
    // Later bytes must pass strict active parsing; no kernel arrival ordering is assumed.
    fn commit_if_idle(&mut self, bytes: &[u8], deadline: Instant) -> Result<(), ()>;
    fn read(&mut self, deadline: Instant) -> Result<Option<Vec<u8>>, ()>;
    fn fence(&mut self);
}
/// Only a private same-owner verifier may implement production admission.
pub trait ParentGate {
    fn verify_before_commit(&mut self, ready: &Ready, deadline: Instant) -> Result<(), ()>;
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct SecretString(String);
impl<'de> Deserialize<'de> for SecretString {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(Self)
    }
}
impl Drop for SecretString {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ApplicationOwner {
    id: String,
    generation: String,
    pid: u32,
    created_at: String,
}
impl Drop for ApplicationOwner {
    fn drop(&mut self) {
        self.id.zeroize();
        self.generation.zeroize();
        self.created_at.zeroize();
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Bootstrap {
    kind: String,
    version: u8,
    nonce: SecretString,
    plan_base64: SecretString,
    plan_sha256: String,
    phase_id: String,
    application_owner: ApplicationOwner,
}
impl Drop for Bootstrap {
    fn drop(&mut self) {
        self.kind.zeroize();
        self.plan_sha256.zeroize();
        self.phase_id.zeroize();
    }
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PrivateReply {
    kind: String,
    version: u8,
    nonce: SecretString,
    plan_sha256: String,
    phase_id: String,
    source_generation: String,
    child_pid: u32,
    source_owner_id: String,
}
impl Drop for PrivateReply {
    fn drop(&mut self) {
        self.kind.zeroize();
        self.plan_sha256.zeroize();
        self.phase_id.zeroize();
        self.source_generation.zeroize();
        self.source_owner_id.zeroize();
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Commit<'a> {
    kind: &'static str,
    version: u8,
    nonce: &'a str,
    plan_sha256: &'a str,
    phase_id: &'a str,
    source_generation: &'a str,
    child_pid: u32,
    source_owner_id: &'a str,
}
struct WipeInput<'a>(&'a mut [u8]);
impl Drop for WipeInput<'_> {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

// Walk arbitrary plan JSON without storing values, rejecting duplicate members
// before any parser could collapse them. serde_json's recursion bound remains in force.
struct Unique;
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct U;
        impl<'de> Visitor<'de> for U {
            type Value = Unique;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("unique JSON")
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Unique, E> {
                if v.is_finite() {
                    Ok(Unique)
                } else {
                    Err(E::custom("nonfinite"))
                }
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_string<E: serde::de::Error>(self, mut v: String) -> Result<Unique, E> {
                v.zeroize();
                Ok(Unique)
            }
            fn visit_none<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Unique, E> {
                Ok(Unique)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                while a.next_element::<Unique>()?.is_some() {}
                Ok(Unique)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Unique, A::Error> {
                let mut seen = BTreeSet::new();
                while let Some((key, _)) = a.next_entry::<SecretString, Unique>()? {
                    if !seen.insert(key) {
                        return Err(serde::de::Error::custom("duplicate member"));
                    }
                }
                Ok(Unique)
            }
        }
        d.deserialize_any(U)
    }
}
fn unique_json(raw: &[u8]) -> Result<(), ()> {
    let mut parser = serde_json::Deserializer::from_slice(raw);
    Unique::deserialize(&mut parser).map_err(|_| ())?;
    parser.end().map_err(|_| ())
}
fn label(s: &str) -> bool {
    !s.is_empty() && s.len() <= 160 && !s.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
}
fn hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn source_id(s: &str) -> bool {
    let Some(u) = s.strip_prefix("source-") else {
        return false;
    };
    let b = u.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            14 => *c == b'4',
            19 => matches!(*c, b'8' | b'9' | b'a' | b'b'),
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
        })
}
fn iso_utc(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 24
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'.'
        || b[23] != b'Z'
        || b.iter()
            .enumerate()
            .any(|(i, c)| ![4, 7, 10, 13, 16, 19, 23].contains(&i) && !c.is_ascii_digit())
    {
        return false;
    }
    let number = |range: std::ops::Range<usize>| -> u32 { s[range].parse().unwrap_or(u32::MAX) };
    let (year, month, day, hour, minute, second) = (
        number(0..4),
        number(5..7),
        number(8..10),
        number(11..13),
        number(14..16),
        number(17..19),
    );
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        _ => 0,
    };
    day >= 1 && day <= days && hour <= 23 && minute <= 59 && second <= 59
}
fn validate_bootstrap(raw: &[u8], generation: &str, child_pid: u32) -> Result<Bootstrap, ()> {
    if raw.is_empty() || raw.len() > 24_576 || !label(generation) || child_pid == 0 {
        return Err(());
    }
    let value: Bootstrap = serde_json::from_slice(raw).map_err(|_| ())?;
    if value.kind != "measurement.bootstrap"
        || value.version != 1
        || !label(&value.phase_id)
        || !hash(&value.plan_sha256)
        || !label(&value.application_owner.id)
        || !label(&value.application_owner.generation)
        || value.application_owner.pid == 0
        || !iso_utc(&value.application_owner.created_at)
    {
        return Err(());
    }
    let nonce = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(value.nonce.0.as_bytes())
            .map_err(|_| ())?,
    );
    let encoded_nonce = Zeroizing::new(URL_SAFE_NO_PAD.encode(&*nonce));
    if nonce.len() != 32 || encoded_nonce.as_str() != value.nonce.0.as_str() {
        return Err(());
    }
    let plan = Zeroizing::new(
        STANDARD
            .decode(value.plan_base64.0.as_bytes())
            .map_err(|_| ())?,
    );
    let encoded_plan = Zeroizing::new(STANDARD.encode(&*plan));
    if plan.is_empty()
        || plan.len() > 16_384
        || encoded_plan.as_str() != value.plan_base64.0.as_str()
        || format!("{:x}", Sha256::digest(&*plan)) != value.plan_sha256
    {
        return Err(());
    }
    unique_json(&plan)?;
    Ok(value)
}
fn framed(raw: &[u8], max: usize) -> Result<Zeroizing<Vec<u8>>, ()> {
    if raw.is_empty() || raw.len() > max {
        return Err(());
    }
    let mut frame = Zeroizing::new(Vec::with_capacity(raw.len() + 4));
    frame.extend_from_slice(&(raw.len() as u32).to_le_bytes());
    frame.extend_from_slice(raw);
    Ok(frame)
}
fn before(deadline: Instant) -> Result<(), ()> {
    if Instant::now() < deadline {
        Ok(())
    } else {
        Err(())
    }
}
fn read_private<C: Channel>(channel: &mut C, deadline: Instant) -> Result<PrivateReply, ()> {
    let mut bytes = Zeroizing::new(Vec::new());
    loop {
        before(deadline)?;
        let Some(chunk) = channel.read(deadline)? else {
            continue;
        };
        let chunk = Zeroizing::new(chunk);
        if chunk.is_empty()
            || bytes
                .len()
                .checked_add(chunk.len())
                .is_none_or(|n| n > 1028)
        {
            return Err(());
        }
        bytes.extend_from_slice(&chunk);
        if bytes.len() < 4 {
            continue;
        }
        let len = u32::from_le_bytes(bytes[..4].try_into().map_err(|_| ())?) as usize;
        if len == 0 || len > 1024 {
            return Err(());
        }
        if bytes.len() > len + 4 {
            return Err(());
        }
        if bytes.len() == len + 4 {
            before(deadline)?;
            return serde_json::from_slice(&bytes[4..]).map_err(|_| ());
        }
    }
}
fn matches(
    reply: &PrivateReply,
    kind: &str,
    bootstrap: &Bootstrap,
    generation: &str,
    child_pid: u32,
) -> bool {
    reply.kind == kind
        && reply.version == 1
        && reply.nonce.0 == bootstrap.nonce.0
        && reply.plan_sha256 == bootstrap.plan_sha256
        && reply.phase_id == bootstrap.phase_id
        && reply.source_generation == generation
        && reply.child_pid == child_pid
        && source_id(&reply.source_owner_id)
}
// These fixed labels expose the failed protocol boundary without exposing frames.
struct ExchangeDiagnostic { started: Instant, deadline: Instant, phase: &'static str, complete: bool }
impl Drop for ExchangeDiagnostic {
    fn drop(&mut self) {
        if !self.complete {
            eprintln!("continuation-exchange: phase={} elapsed_ms={} deadline_expired={}", self.phase, self.started.elapsed().as_millis(), Instant::now() >= self.deadline);
        }
    }
}
fn inner<C: Channel, G: ParentGate>(
    channel: &mut C,
    gate: &mut G,
    raw: &[u8],
    generation: &str,
    child_pid: u32,
    deadline: Instant,
) -> Result<Ready, ()> {
    let mut diagnostic = ExchangeDiagnostic { started: Instant::now(), deadline, phase: "bootstrap-validation", complete: false };
    before(deadline)?;
    let bootstrap = validate_bootstrap(raw, generation, child_pid)?;
    let outgoing = framed(raw, 24_576)?;
    before(deadline)?;
    diagnostic.phase = "bootstrap-write";
    channel.write(&outgoing, deadline)?;
    drop(outgoing);
    before(deadline)?;
    diagnostic.phase = "ready-read";
    let ready = read_private(channel, deadline)?;
    diagnostic.phase = "ready-identity";
    if !matches(
        &ready,
        "measurement.ready",
        &bootstrap,
        generation,
        child_pid,
    ) {
        return Err(());
    }
    let observation = Ready {
        source_owner_id: ready.source_owner_id.clone(),
        source_generation: ready.source_generation.clone(),
        child_pid: ready.child_pid,
        plan_sha256: ready.plan_sha256.clone(),
        phase_id: ready.phase_id.clone(),
    };
    before(deadline)?;
    diagnostic.phase = "owner-gate";
    gate.verify_before_commit(&observation, deadline)?;
    before(deadline)?;
    diagnostic.phase = "commit-encode";
    let commit = Commit {
        kind: "measurement.commit",
        version: 1,
        nonce: &ready.nonce.0,
        plan_sha256: &ready.plan_sha256,
        phase_id: &ready.phase_id,
        source_generation: &ready.source_generation,
        child_pid: ready.child_pid,
        source_owner_id: &ready.source_owner_id,
    };
    let body = Zeroizing::new(serde_json::to_vec(&commit).map_err(|_| ())?);
    let frame = framed(&body, 1024)?;
    drop(body);
    before(deadline)?;
    diagnostic.phase = "commit-write";
    channel.commit_if_idle(&frame, deadline)?;
    drop(frame);
    before(deadline)?;
    diagnostic.phase = "active-read";
    let active = read_private(channel, deadline)?;
    diagnostic.phase = "active-identity";
    if !matches(
        &active,
        "measurement.active",
        &bootstrap,
        generation,
        child_pid,
    ) || active.source_owner_id != ready.source_owner_id
    {
        return Err(());
    }
    before(deadline)?;
    diagnostic.complete = true;
    Ok(observation)
}
/// Protocol observation only. Authority requires the original retained owner,
/// its private gate and cancellable channel; no public admission is created.
pub fn exchange<C: Channel, G: ParentGate>(
    channel: &mut C,
    gate: &mut G,
    bootstrap_raw: &mut [u8],
    generation: &str,
    expected_child_pid: u32,
    deadline: Instant,
) -> Result<Ready, ()> {
    let raw = WipeInput(bootstrap_raw);
    let result = inner(
        channel,
        gate,
        &*raw.0,
        generation,
        expected_child_pid,
        deadline,
    );
    drop(raw); // Wipe caller bootstrap before a potentially blocking fence.
    if result.is_err() {
        channel.fence();
    }
    result
}
