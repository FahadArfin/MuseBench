// Native profile payer authority. Unknown Electron safeStorage bytes are never
// overwritten or interpreted as native DPAPI. No credential appears in a view.
use super::*;
use crate::protection::{ProtectedBytes, SecretBytes, SecretProtector, SecretPurpose};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use zeroize::Zeroize;
const SLOT: &str = "code-billing.bin";
const PENDING: &str = ".native-code-billing-pending.json";
const LIMIT: usize = 40000;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NativeBillingMode {
    Cli,
    Account,
    Api,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeBillingError {
    Invalid,
    Unavailable,
    Legacy,
    Stale,
    Busy,
    Unknown,
}
impl std::fmt::Display for NativeBillingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self{Self::Invalid=>"Billing selection is invalid.",Self::Unavailable=>"Protected billing settings are unavailable.",Self::Legacy=>"This protected billing record needs its original owner and explicit migration. It was preserved.",Self::Stale=>"Billing changed. Review it again before reconnecting.",Self::Busy=>"Finish queued work and close idle connections before changing billing.",Self::Unknown=>"Billing outcome or cleanup is unconfirmed. Do not retry this change."})
    }
}
impl std::error::Error for NativeBillingError {}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeBillingSnapshot {
    pub mode: NativeBillingMode,
    pub has_api_key: bool,
    pub billing_account_id: Option<String>,
    pub generation: u64,
    pub active_consumers: usize,
}
pub struct NativeBillingReview {
    profile: Arc<OrdinaryProfile>,
    hash: Option<[u8; 32]>,
    snapshot: NativeBillingSnapshot,
}
impl NativeBillingReview {
    pub fn snapshot(&self) -> &NativeBillingSnapshot {
        &self.snapshot
    }
}
pub struct NativeBillingOwner {
    roots: OrdinarySourceRoots,
}
#[derive(Debug, Default)]
pub(super) struct Coordination {
    generation: u64,
    active: usize,
    changing: bool,
    unknown: bool,
}
impl Coordination {
    // Check again after potentially blocking filesystem and DPAPI work. A
    // concurrent change must never turn an old read into a new lease.
    fn read_epoch(&self) -> Result<u64, NativeBillingError> {
        if self.unknown { return Err(NativeBillingError::Unknown); }
        if self.changing { return Err(NativeBillingError::Busy); }
        Ok(self.generation)
    }
    fn check_epoch(&self, generation: u64) -> Result<(), NativeBillingError> {
        if self.read_epoch()? != generation { return Err(NativeBillingError::Stale); }
        Ok(())
    }
}
fn profile_error(error: NativeBillingError) -> ProfileError {
    match error {
        NativeBillingError::Stale | NativeBillingError::Busy | NativeBillingError::Unknown => ProfileError::IdentityChanged,
        _ => ProfileError::InvalidRequest,
    }
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    version: u32,
    mode: NativeBillingMode,
    key: Option<String>,
    billing_account_id: Option<String>,
    #[serde(flatten)]
    extra: std::collections::BTreeMap<String, Value>,
}
fn wipe_value(v: &mut Value) {
    match v {
        Value::String(s) => s.zeroize(),
        Value::Array(a) => a.iter_mut().for_each(wipe_value),
        Value::Object(o) => o.values_mut().for_each(wipe_value),
        _ => {}
    }
}
impl Drop for Record {
    fn drop(&mut self) {
        if let Some(key) = &mut self.key {
            key.zeroize();
        }
        for value in self.extra.values_mut() {
            wipe_value(value);
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    purpose: String,
    source: StoredIdentity,
    record: Record,
}
fn valid_key(key: &str) -> bool {
    let n = key.encode_utf16().count();
    (10..=8192).contains(&n)
        && !key
            .chars()
            .any(|c| c.is_whitespace() || c == '\u{feff}' || c <= '\u{1f}' || c == '\u{7f}')
}
fn valid_record(r: &Record) -> bool {
    r.version == 1
        && r.key.as_deref().is_none_or(valid_key)
        && r.billing_account_id.as_ref().is_none_or(|v| {
            !v.is_empty()
                && v.len() <= 200
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })
        && (r.mode != NativeBillingMode::Api || r.key.is_some())
}
fn default_record() -> Record {
    Record {
        version: 1,
        mode: NativeBillingMode::Cli,
        key: None,
        billing_account_id: None,
        extra: Default::default(),
    }
}
fn hash(raw: &Option<Vec<u8>>) -> Option<[u8; 32]> {
    raw.as_ref().map(|b| Sha256::digest(b).into())
}
fn read_bytes(file: &File) -> Result<Vec<u8>, NativeBillingError> {
    let id = file_identity(file).map_err(|_| NativeBillingError::Unavailable)?;
    check_regular(file, id).map_err(|_| NativeBillingError::Unavailable)?;
    let n = file
        .metadata()
        .map_err(|_| NativeBillingError::Unavailable)?
        .len();
    if n == 0 || n > LIMIT as u64 {
        return Err(NativeBillingError::Invalid);
    }
    let mut bytes = vec![0; n as usize];
    let mut at = 0;
    while at < bytes.len() {
        let n = file
            .seek_read(&mut bytes[at..], at as u64)
            .map_err(|_| NativeBillingError::Unavailable)?;
        if n == 0 {
            return Err(NativeBillingError::Stale);
        }
        at += n;
    }
    check_regular(file, id).map_err(|_| NativeBillingError::Stale)?;
    if file
        .metadata()
        .map_err(|_| NativeBillingError::Stale)?
        .len()
        != bytes.len() as u64
    {
        return Err(NativeBillingError::Stale);
    }
    Ok(bytes)
}
fn raw(roots: &OrdinarySourceRoots) -> Result<Option<Vec<u8>>, NativeBillingError> {
    roots
        .revalidate()
        .map_err(|_| NativeBillingError::Unavailable)?;
    match ordinary_appearance_store::open_fixed(&roots.handles.directories[0].file, PENDING, false)
    {
        Err(ProfileError::MissingEntry) => {}
        _ => return Err(NativeBillingError::Unknown),
    };
    match ordinary_appearance_store::open_fixed(&roots.handles.directories[0].file, SLOT, false) {
        Ok(file) => read_bytes(&file).map(Some),
        Err(ProfileError::MissingEntry) => Ok(None),
        Err(_) => Err(NativeBillingError::Unavailable),
    }
}
fn decode(roots: &OrdinarySourceRoots, bytes: Option<&[u8]>) -> Result<Record, NativeBillingError> {
    let Some(bytes) = bytes else {
        return Ok(default_record());
    };
    if !bytes.starts_with(b"MBSP") {
        return Err(NativeBillingError::Legacy);
    }
    let plain = SecretProtector::windows()
        .unprotect(
            SecretPurpose::ProviderCredential,
            &ProtectedBytes::from_envelope(bytes.to_vec()),
        )
        .map_err(|_| NativeBillingError::Invalid)?;
    let envelope: Envelope =
        serde_json::from_slice(plain.expose()).map_err(|_| NativeBillingError::Invalid)?;
    if envelope.purpose != "MuseBench native Code billing v1"
        || !envelope
            .source
            .matches(roots.handles.directories[0].facts.identity)
        || !valid_record(&envelope.record)
    {
        return Err(NativeBillingError::Invalid);
    }
    Ok(envelope.record)
}
fn snapshot(record: &Record, state: &Coordination) -> NativeBillingSnapshot {
    NativeBillingSnapshot {
        mode: record.mode,
        has_api_key: record.key.is_some(),
        billing_account_id: record.billing_account_id.clone(),
        generation: state.generation,
        active_consumers: state.active,
    }
}
impl NativeBillingOwner {
    pub fn open(profile: Arc<OrdinaryProfile>) -> Result<Self, NativeBillingError> {
        Ok(Self {
            roots: OrdinarySourceRoots::prepare(profile)
                .map_err(|_| NativeBillingError::Unavailable)?,
        })
    }
    pub fn review(&self) -> Result<NativeBillingReview, NativeBillingError> {
        let generation = self.roots.handles.billing.lock()
            .map_err(|_| NativeBillingError::Unavailable)?.read_epoch()?;
        // Settings runs on a worker. OS reads and DPAPI have no hard deadline;
        // neither may hold the coordination mutex while waiting.
        let bytes = raw(&self.roots)?;
        let record = decode(&self.roots, bytes.as_deref())?;
        let state = self.roots.handles.billing.lock().map_err(|_| NativeBillingError::Unavailable)?;
        state.check_epoch(generation)?;
        Ok(NativeBillingReview {
            profile: self.roots.profile.clone(),
            hash: hash(&bytes),
            snapshot: snapshot(&record, &state),
        })
    }
    pub fn save_api_key(
        &self,
        review: &NativeBillingReview,
        key: SecretBytes,
        idle: impl Fn() -> bool,
    ) -> Result<NativeBillingReview, NativeBillingError> {
        let key = std::str::from_utf8(key.expose()).map_err(|_| NativeBillingError::Invalid)?;
        if !valid_key(key) {
            return Err(NativeBillingError::Invalid);
        }
        let mut change = self.begin(review, &idle)?;
        if let Some(mut old) = change.record.key.take() {
            old.zeroize();
        }
        change.record.key = Some(key.to_owned());
        change.record.mode = NativeBillingMode::Api;
        change.record.billing_account_id = None;
        change.commit(&idle)?;
        self.review()
    }
    pub fn select_api(
        &self,
        review: &NativeBillingReview,
        idle: impl Fn() -> bool,
    ) -> Result<NativeBillingReview, NativeBillingError> {
        let mut change = self.begin(review, &idle)?;
        if change.record.key.is_none() {
            return Err(NativeBillingError::Invalid);
        }
        change.record.mode = NativeBillingMode::Api;
        change.commit(&idle)?;
        self.review()
    }
    /// `current` must retain the Settings owner's freshly read, same-team billing
    /// identity and its idle/navigation generation. This links usage, not a key
    /// validation or a provider request; it cannot authorize a different account.
    pub fn link_billing(
        &self,
        review: &NativeBillingReview,
        account_id: &str,
        current: impl Fn() -> bool,
    ) -> Result<NativeBillingReview, NativeBillingError> {
        if account_id.is_empty()
            || account_id.len() > 200
            || !account_id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return Err(NativeBillingError::Invalid);
        }
        let mut change = self.begin(review, &current)?;
        if change.record.mode != NativeBillingMode::Api || change.record.key.is_none() {
            return Err(NativeBillingError::Invalid);
        }
        change.record.billing_account_id = Some(account_id.to_owned());
        change.commit(&current)?;
        self.review()
    }
    pub(crate) fn begin(
        &self,
        review: &NativeBillingReview,
        idle: &dyn Fn() -> bool,
    ) -> Result<BillingChange, NativeBillingError> {
        if !idle() {
            return Err(NativeBillingError::Busy);
        }
        let _idle = closed_code_composer::reserve_billing_idle(&self.roots)?;
        let generation = {
            let mut state = self.roots.handles.billing.lock().map_err(|_| NativeBillingError::Unavailable)?;
            if state.unknown { return Err(NativeBillingError::Unknown); }
            if state.changing || state.active != 0 { return Err(NativeBillingError::Busy); }
            if !Arc::ptr_eq(&review.profile, &self.roots.profile)
                || review.snapshot.generation != state.generation
            {
                return Err(NativeBillingError::Stale);
            }
            state.changing = true;
            state.generation
        };
        // The guard releases the reservation on every failed read or decode.
        let mut change = BillingChange {
            roots: self.roots.clone(), old: None, record: default_record(), complete: false,
        };
        let old = raw(&self.roots)?;
        if hash(&old) != review.hash { return Err(NativeBillingError::Stale); }
        let record = decode(&self.roots, old.as_deref())?;
        {
            let state = self.roots.handles.billing.lock().map_err(|_| NativeBillingError::Unavailable)?;
            if state.unknown { return Err(NativeBillingError::Unknown); }
            if !state.changing || state.generation != generation { return Err(NativeBillingError::Stale); }
        }
        change.old = old;
        change.record = record;
        Ok(change)
    }
}
pub(crate) struct BillingChange {
    roots: OrdinarySourceRoots,
    old: Option<Vec<u8>>,
    record: Record,
    complete: bool,
}
impl BillingChange {
    // The CLI may have changed its own auth store even when sign-in is cancelled.
    // Confirmed Job cleanup releases the reservation, but old identity reviews
    // must never survive that attempt. This does not select a different payer.
    pub(crate) fn invalidate_cli_identity(&self) -> Result<(), NativeBillingError> {
        let mut state = self
            .roots
            .handles
            .billing
            .lock()
            .map_err(|_| NativeBillingError::Unknown)?;
        let Some(next) = state.generation.checked_add(1) else {
            state.unknown = true;
            return Err(NativeBillingError::Unknown);
        };
        state.generation = next;
        Ok(())
    }
    pub(crate) fn account_environment(
        &self,
    ) -> Result<cli_environment::CliEnvironment, ProfileError> {
        self.roots.unbilled_cli_environment()
    }
    pub(crate) fn current(&self) -> bool {
        self.roots.revalidate().is_ok()
            && raw(&self.roots)
                .ok()
                .is_some_and(|v| hash(&v) == hash(&self.old))
    }
    pub(crate) fn unknown(&self) {
        if let Ok(mut state) = self.roots.handles.billing.lock() {
            state.unknown = true;
        }
    }
    pub(crate) fn commit_account(
        mut self,
        current: &dyn Fn() -> bool,
    ) -> Result<(), NativeBillingError> {
        self.record.mode = NativeBillingMode::Account;
        self.commit(current)
    }
    // Runs on the settings worker. Filesystem sync and DPAPI cannot be
    // interrupted safely. Check cancellation before publication and retain the
    // reservation through verification. An uncertain journal/publication outcome
    // fences subsequent changes until recovery can establish the result.
    fn commit(mut self, current: &dyn Fn() -> bool) -> Result<(), NativeBillingError> {
        let idle_roots = self.roots.clone();
        let _idle = closed_code_composer::reserve_billing_idle(&idle_roots)?;
        if !current() || !self.current() {
            return Err(NativeBillingError::Stale);
        }
        let generation = self
            .roots
            .handles
            .billing
            .lock()
            .map_err(|_| NativeBillingError::Unavailable)?
            .generation
            .checked_add(1)
            .ok_or(NativeBillingError::Unknown)?;
        let record = std::mem::replace(&mut self.record, default_record());
        let envelope = Envelope {
            purpose: "MuseBench native Code billing v1".into(),
            source: StoredIdentity::from_identity(self.roots.handles.directories[0].facts.identity),
            record,
        };
        let plain =
            Zeroizing::new(serde_json::to_vec(&envelope).map_err(|_| NativeBillingError::Invalid)?);
        if plain.len() > LIMIT - 2048 {
            return Err(NativeBillingError::Invalid);
        }
        let protected = SecretProtector::windows()
            .protect(SecretPurpose::ProviderCredential, &plain)
            .map_err(|_| NativeBillingError::Unavailable)?;
        if protected.envelope().len() > LIMIT {
            return Err(NativeBillingError::Invalid);
        }
        let bytes = protected.envelope();
        let decoded = decode(&self.roots, Some(bytes))?;
        if decoded.mode != envelope.record.mode
            || decoded.key != envelope.record.key
            || decoded.billing_account_id != envelope.record.billing_account_id
        {
            return Err(NativeBillingError::Invalid);
        }
        let parent = self.roots.controller_directory();
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| NativeBillingError::Unavailable)?;
        let name = format!(".native-code-billing-{}.tmp", hex(&nonce));
        let mut stage = ordinary_appearance_store::open_fixed(parent, &name, true)
            .map_err(|_| NativeBillingError::Unavailable)?;
        stage
            .write_all(bytes)
            .and_then(|_| stage.sync_all())
            .map_err(|_| NativeBillingError::Unavailable)?;
        let stage_id = file_identity(&stage).map_err(|_| NativeBillingError::Unavailable)?;
        // Preserve the exact prior protected bytes under a fresh exclusive recovery
        // name. Unknown source bytes never reach this publication path.
        let backup = if let Some(old) = &self.old {
            let name = format!(".native-code-billing-recovery-{}.bin", hex(&nonce));
            let mut file = ordinary_appearance_store::open_fixed(parent, &name, true)
                .map_err(|_| NativeBillingError::Unavailable)?;
            file.write_all(old)
                .and_then(|_| file.sync_all())
                .map_err(|_| NativeBillingError::Unavailable)?;
            if read_bytes(&file)? != *old {
                return Err(NativeBillingError::Unavailable);
            }
            Some(name)
        } else {
            None
        };
        if !current() || !self.current() {
            let _ = mark_delete_on_close(&stage);
            return Err(NativeBillingError::Stale);
        }
        let mut pending = ordinary_appearance_store::open_fixed(parent, PENDING, true)
            .map_err(|_| NativeBillingError::Unknown)?;
        let journal=serde_json::to_vec(&serde_json::json!({"version":1,"purpose":"Native Code billing change","previous":hash(&self.old).map(|v|hex(&v)),"next":hex(&Sha256::digest(bytes)),"stage":name,"backup":backup})).map_err(|_|NativeBillingError::Unknown)?;
        if pending
            .write_all(&journal)
            .and_then(|_| pending.sync_all())
            .is_err()
        {
            self.unknown();
            return Err(NativeBillingError::Unknown);
        }
        if !current()
            || self.roots.revalidate().is_err()
            || ordinary_appearance_store::publish_code_billing(&stage, self.old.is_some()).is_err()
        {
            self.unknown();
            return Err(NativeBillingError::Unknown);
        }
        drop(stage);
        let verified = (|| {
            let file = ordinary_appearance_store::open_fixed(parent, SLOT, false)
                .map_err(|_| NativeBillingError::Unknown)?;
            check_regular(&file, stage_id).map_err(|_| NativeBillingError::Unknown)?;
            if read_bytes(&file)? != bytes {
                return Err(NativeBillingError::Unknown);
            }
            self.roots
                .revalidate()
                .map_err(|_| NativeBillingError::Unknown)?;
            mark_delete_on_close(&pending).map_err(|_| NativeBillingError::Unknown)?;
            Ok(())
        })();
        if verified.is_err() {
            self.unknown();
            return Err(NativeBillingError::Unknown);
        }
        drop(pending);
        {
            let mut state = self
                .roots
                .handles
                .billing
                .lock()
                .map_err(|_| NativeBillingError::Unknown)?;
            state.generation = generation;
            state.changing = false;
        }
        self.complete = true;
        Ok(())
    }
}
impl Drop for BillingChange {
    fn drop(&mut self) {
        if !self.complete {
            if let Ok(mut state) = self.roots.handles.billing.lock() {
                state.changing = false;
            }
        }
    }
}
pub(crate) struct BillingLease {
    roots: OrdinarySourceRoots,
    generation: u64,
    hash: Option<[u8; 32]>,
    record: Record,
}
impl BillingLease {
    pub(crate) fn mode(&self) -> NativeBillingMode {
        self.record.mode
    }
    pub(crate) fn api_key(&self) -> Option<&str> {
        if self.record.mode == NativeBillingMode::Api {
            self.record.key.as_deref()
        } else {
            None
        }
    }
    pub(crate) fn revalidate(&self) -> Result<(), ProfileError> {
        let check = || {
            self.roots.handles.billing.lock().map_err(|_| ProfileError::IdentityChanged)?
                .check_epoch(self.generation).map_err(profile_error)
        };
        check()?;
        let bytes = raw(&self.roots).map_err(profile_error)?;
        if hash(&bytes) != self.hash { return Err(ProfileError::IdentityChanged); }
        check()?;
        Ok(())
    }
}
impl Drop for BillingLease {
    fn drop(&mut self) {
        if let Ok(mut state) = self.roots.handles.billing.lock() {
            state.active = state.active.saturating_sub(1);
        }
    }
}
impl OrdinarySourceRoots {
    pub(crate) fn billing_lease(&self) -> Result<BillingLease, ProfileError> {
        let generation = self.handles.billing.lock().map_err(|_| ProfileError::IdentityChanged)?
            .read_epoch().map_err(profile_error)?;
        let bytes = raw(self).map_err(profile_error)?;
        let record = decode(self, bytes.as_deref()).map_err(profile_error)?;
        let mut state = self.handles.billing.lock().map_err(|_| ProfileError::IdentityChanged)?;
        state.check_epoch(generation).map_err(profile_error)?;
        state.active = state.active.checked_add(1).ok_or(ProfileError::InvalidRequest)?;
        Ok(BillingLease {
            roots: self.clone(),
            generation,
            hash: hash(&bytes),
            record,
        })
    }
    pub(crate) fn check_cli_billing(&self) -> Result<(), ProfileError> {
        let generation = self.handles.billing.lock().map_err(|_| ProfileError::IdentityChanged)?
            .read_epoch().map_err(profile_error)?;
        let bytes = raw(self).map_err(profile_error)?;
        decode(self, bytes.as_deref()).map_err(profile_error)?;
        self.handles.billing.lock().map_err(|_| ProfileError::IdentityChanged)?
            .check_epoch(generation).map_err(profile_error)
    }
}


#[cfg(test)]
mod coordination_tests {
    use super::*;
    #[test]
    fn billing_read_epoch_rejects_concurrent_change_and_unknown() {
        use std::sync::{mpsc, Mutex};
        let state = Arc::new(Mutex::new(Coordination::default()));
        let (started, wait_started) = mpsc::channel();
        let (resume, wait_resume) = mpsc::channel();
        let reader_state = state.clone();
        let reader = std::thread::spawn(move || {
            let epoch = reader_state.lock().unwrap().read_epoch().unwrap();
            started.send(()).unwrap();
            // Simulate a slow protected read without holding the mutex.
            wait_resume.recv().unwrap();
            let result = reader_state.lock().unwrap().check_epoch(epoch);
            result
        });
        wait_started.recv().unwrap();
        {
            let mut state = state.try_lock().expect("read must release the coordination lock");
            state.changing = true;
            assert_eq!(state.read_epoch(), Err(NativeBillingError::Busy));
            state.generation += 1;
            state.changing = false;
        }
        resume.send(()).unwrap();
        assert_eq!(reader.join().unwrap(), Err(NativeBillingError::Stale));
        let mut state = state.lock().unwrap();
        state.unknown = true;
        assert_eq!(state.read_epoch(), Err(NativeBillingError::Unknown));
    }
}
