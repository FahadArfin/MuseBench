//! Durable local admission for one independently reviewed Netlify publication.
//! No provider request, token, request body or local file is owned by this layer.
use crate::ordinary_profile::{OrdinaryProfile, ProfileError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

const PURPOSE: &str = "MuseBench Netlify publication fence";
const MAX_RECORDS: usize = 2048;
const MAX_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FenceError {
    Invalid,
    Unavailable,
    Stale,
    Pending,
    Full,
}

impl std::fmt::Display for FenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Invalid => "Publication review or local receipt is invalid.",
            Self::Unavailable => "The local publication outcome could not be confirmed.",
            Self::Stale => "The publication review changed. Refresh and review it again.",
            Self::Pending => {
                "A previous publication is unresolved. Review its confirmed remote outcome first."
            }
            Self::Full => "The local publication receipt limit was reached.",
        })
    }
}
impl std::error::Error for FenceError {}

fn profile_error(error: ProfileError) -> FenceError {
    match error {
        ProfileError::Collision => FenceError::Stale,
        _ => FenceError::Unavailable,
    }
}

fn identifier(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !matches!(value, "." | "..")
}

fn site_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn version_uuid(value:&str)->bool {
    value.len()==36 && value.bytes().enumerate().all(|(i,b)| {
        if [8,13,18,23].contains(&i){b==b'-'}else{b.is_ascii_digit() || (b'a'..=b'f').contains(&b)}
    })
}
fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum PublicationAction {
    Publish,
    Restore { deploy_id: String },
    Create { team_id: String, name: String },
}

/// Stable local and remote identities plus the exact version/review digest.
/// This is local evidence only; the caller separately verifies the current
/// remote account, destination and frozen payload immediately before admission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PublicationBinding {
    pub account_id: String,
    pub local_site_id: String,
    pub site_id: String,
    pub version_id: String,
    pub content_sha256: String,
    pub action: PublicationAction,
}

impl PublicationBinding {
    /// Keep the original receipt schema and Publish action readable by old
    /// versions. Historical sources encode both immutable identities in the
    /// existing bounded version field; ordinary draft revisions remain intact.
    pub(super) fn historical_version(&self)->Option<(&str,&str)> {
        if !matches!(self.action,PublicationAction::Publish){return None;}
        let (id,hash)=self.version_id.strip_prefix("version.")?.split_once('.')?;
        (version_uuid(id) && valid_digest(hash)).then_some((id,hash))
    }
    fn validate(&self) -> Result<(), FenceError> {
        if !identifier(&self.account_id)
            || !identifier(&self.local_site_id)
            || !identifier(&self.site_id)
            || !identifier(&self.version_id)
            || !valid_digest(&self.content_sha256)
        {
            return Err(FenceError::Invalid);
        }
        let valid = match &self.action {
            PublicationAction::Publish => self.site_id != "new" && (!self.version_id.starts_with("version.")
                || (version_uuid(&self.local_site_id) && self.historical_version().is_some())),
            PublicationAction::Restore { deploy_id } => {
                self.site_id != "new"
                    && identifier(deploy_id)
                    && self.local_site_id == "netlify"
                    && self.version_id == "remote"
            }
            PublicationAction::Create { team_id, name } => {
                self.site_id == "new"
                    && self.local_site_id == "netlify"
                    && self.version_id == "remote"
                    && identifier(team_id)
                    && site_name(name)
            }
        };
        if valid {
            Ok(())
        } else {
            Err(FenceError::Invalid)
        }
    }

    fn admits_remote_id(&self, id: &str) -> bool {
        identifier(id)
            && id != "new"
            && match &self.action {
                PublicationAction::Restore { deploy_id } => id == deploy_id,
                PublicationAction::Publish | PublicationAction::Create { .. } => true,
            }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
enum State {
    Intent,
    Awaiting { remote_id: String },
    Complete { remote_id: String },
    Failed { remote_id: String },
    Rejected,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    schema_version: u8,
    purpose: String,
    profile_identity: [u8; 16],
    sequence: u16,
    predecessor_sha256: Option<String>,
    binding: PublicationBinding,
    state: State,
}

impl Record {
    fn encode(&self) -> Result<Vec<u8>, FenceError> {
        let bytes = serde_json::to_vec(self).map_err(|_| FenceError::Invalid)?;
        if bytes.is_empty() || bytes.len() > MAX_BYTES {
            return Err(FenceError::Invalid);
        }
        Ok(bytes)
    }
}

struct Ledger {
    profile_identity: [u8; 16],
    count: usize,
    tail: Option<(Record, String)>,
}

impl Ledger {
    fn read(profile: &OrdinaryProfile) -> Result<Self, FenceError> {
        Self::read_with(profile, |_| {})
    }

    fn read_with(profile:&OrdinaryProfile,mut observe:impl FnMut(&Record))->Result<Self,FenceError> {
        let identity = profile.hosting_fence_identity().map_err(profile_error)?;
        let rows = profile.hosting_fence_read_all().map_err(profile_error)?;
        if rows.len() > MAX_RECORDS {
            return Err(FenceError::Invalid);
        }
        let mut ledger = Self {
            profile_identity: identity,
            count: 0,
            tail: None,
        };
        for bytes in rows {
            if bytes.is_empty() || bytes.len() > MAX_BYTES {
                return Err(FenceError::Invalid);
            }
            let record: Record = serde_json::from_slice(&bytes).map_err(|_| FenceError::Invalid)?;
            if record.encode()? != bytes {
                return Err(FenceError::Invalid);
            }
            ledger.validate_next(&record)?;
            observe(&record);
            ledger.count += 1;
            ledger.tail = Some((record, digest(&bytes)));
        }
        if profile.hosting_fence_identity().map_err(profile_error)? != identity {
            return Err(FenceError::Stale);
        }
        Ok(ledger)
    }

    fn tip(&self) -> Option<&str> {
        self.tail.as_ref().map(|(_, digest)| digest.as_str())
    }

    fn is_pending(&self) -> bool {
        self.tail.as_ref().is_some_and(|(record, _)| {
            !matches!(record.state, State::Complete { .. } | State::Failed { .. } | State::Rejected)
        })
    }

    fn validate_next(&self, next: &Record) -> Result<(), FenceError> {
        next.binding.validate()?;
        if next.schema_version != 1
            || next.purpose != PURPOSE
            || next.profile_identity != self.profile_identity
            || next.sequence as usize != self.count
            || next.predecessor_sha256.as_deref() != self.tip()
        {
            return Err(FenceError::Invalid);
        }
        let previous = self.tail.as_ref().map(|(record, _)| record);
        let valid = match (&next.state, previous) {
            (State::Intent, None) => true,
            (State::Intent, Some(prior)) => {
                matches!(prior.state, State::Complete { .. } | State::Failed { .. } | State::Rejected)
            }
            (State::Rejected, Some(prior)) => {
                matches!(prior.state, State::Intent) && prior.binding == next.binding
            }
            (State::Awaiting { remote_id }, Some(prior)) => {
                matches!(prior.state, State::Intent)
                    && prior.binding == next.binding
                    && next.binding.admits_remote_id(remote_id)
            }
            (State::Failed { remote_id }, Some(prior)) => {
                matches!(&prior.state, State::Awaiting { remote_id: expected } if expected == remote_id)
                    && prior.binding == next.binding
                    && matches!(next.binding.action, PublicationAction::Publish)
                    && next.binding.admits_remote_id(remote_id)
            }
            (State::Complete { remote_id }, Some(prior)) => {
                let prior_matches = match &prior.state {
                    State::Intent => true,
                    State::Awaiting {
                        remote_id: expected,
                    } => expected == remote_id,
                    State::Complete { .. } | State::Failed { .. } | State::Rejected => false,
                };
                prior_matches
                    && prior.binding == next.binding
                    && next.binding.admits_remote_id(remote_id)
            }
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(FenceError::Invalid)
        }
    }

    fn append(
        &self,
        profile: &OrdinaryProfile,
        binding: PublicationBinding,
        state: State,
    ) -> Result<String, FenceError> {
        if self.count >= MAX_RECORDS {
            return Err(FenceError::Full);
        }
        if profile.hosting_fence_identity().map_err(profile_error)? != self.profile_identity {
            return Err(FenceError::Stale);
        }
        let record = Record {
            schema_version: 1,
            purpose: PURPOSE.into(),
            profile_identity: self.profile_identity,
            sequence: u16::try_from(self.count).map_err(|_| FenceError::Full)?,
            predecessor_sha256: self.tip().map(str::to_owned),
            binding,
            state,
        };
        self.validate_next(&record)?;
        let bytes = record.encode()?;
        // The profile owner uses an exclusive create at this exact sequence,
        // sync and identity/byte readback. A partial or uncertain receipt
        // blocks future admission; never attempt to overwrite it.
        profile
            .hosting_fence_create(record.sequence, &bytes)
            .map_err(profile_error)?;
        Ok(digest(&bytes))
    }
}

pub(super) struct PublicationReceiptSummary {
    pub sequence:u16,
    pub binding:PublicationBinding,
    pub remote_id:Option<String>,
    pub status:&'static str,
}

/// One row per reviewed Publish request: a terminal receipt, or the sole
/// unresolved tail. Revalidate the entire chain before returning projections.
pub(super) fn publication_history(profile:&OrdinaryProfile,account:&str,site:&str,page:usize)->Result<(Vec<PublicationReceiptSummary>,usize,Option<u16>),FenceError> {
    const PAGE:usize=30;
    if page>=MAX_RECORDS.div_ceil(PAGE){return Err(FenceError::Invalid);}
    let retained=(page+1)*PAGE;
    let mut latest=std::collections::VecDeque::new();
    let mut total=0usize;
    let matches=|record:&Record| record.binding.account_id==account && record.binding.local_site_id==site
        && matches!(record.binding.action,PublicationAction::Publish);
    let mut append=|record:&Record,status:&'static str,remote_id:Option<String>|{
        total+=1;
        if latest.len()==retained{latest.pop_front();}
        latest.push_back(PublicationReceiptSummary{sequence:record.sequence,binding:record.binding.clone(),remote_id,status});
    };
    let ledger=Ledger::read_with(profile,|record|{
        if matches(record){match &record.state {
            State::Complete{remote_id}=>append(record,"Published at verification",Some(remote_id.clone())),
            State::Failed{remote_id}=>append(record,"Failed",Some(remote_id.clone())),
            State::Rejected=>append(record,"Rejected",None),
            _=>{},
        }}
    })?;
    if let Some((record,_))=ledger.tail.as_ref().filter(|(record,_)|matches(record)) {
        match &record.state {
            State::Intent=>append(record,"Unknown",None),
            State::Awaiting{remote_id}=>append(record,"Pending",Some(remote_id.clone())),
            _=>{},
        }
    }
    let head=latest.back().map(|row|row.sequence);
    if page>0 && page*PAGE>=total{return Err(FenceError::Stale);}
    Ok((latest.into_iter().rev().skip(page*PAGE).take(PAGE).collect(),total,head))
}

/// An inert review of one exact local ledger tip and publication binding.
/// It cannot perform a network mutation. Admission consumes this review.
pub struct PublicationReview {
    binding: PublicationBinding,
    profile_identity: [u8; 16],
    tip: Option<String>,
}

pub fn review(
    profile: &OrdinaryProfile,
    binding: &PublicationBinding,
) -> Result<PublicationReview, FenceError> {
    binding.validate()?;
    let ledger = Ledger::read(profile)?;
    if ledger.is_pending() {
        return Err(FenceError::Pending);
    }
    // Reserve an intent, an optional asynchronous remote-id receipt, and its
    // eventual confirmed completion. A publication cannot strand the final
    // receipt due solely to approaching the fixed record bound.
    if ledger.count > MAX_RECORDS - 3 {
        return Err(FenceError::Full);
    }
    Ok(PublicationReview {
        binding: binding.clone(),
        profile_identity: ledger.profile_identity,
        tip: ledger.tip().map(str::to_owned),
    })
}

impl PublicationReview {
    /// Called only after the caller independently confirms its exact frozen
    /// user binding. Success means the intent is durable before any send.
    pub fn admit(self, profile: &OrdinaryProfile) -> Result<PublicationFence, FenceError> {
        let ledger = Ledger::read(profile)?;
        if ledger.profile_identity != self.profile_identity || ledger.tip() != self.tip.as_deref() {
            return Err(FenceError::Stale);
        }
        if ledger.is_pending() {
            return Err(FenceError::Pending);
        }
        if ledger.count > MAX_RECORDS - 3 {
            return Err(FenceError::Full);
        }
        let intent = ledger.append(profile, self.binding.clone(), State::Intent)?;
        Ok(PublicationFence {
            binding: self.binding,
            profile_identity: self.profile_identity,
            intent,
        })
    }
}

/// Live one-shot ownership of a durable intent. Dropping this capability
/// leaves the record unresolved across restart, including an uncertain POST.
pub struct PublicationFence {
    binding: PublicationBinding,
    profile_identity: [u8; 16],
    intent: String,
}

impl PublicationFence {
    fn finish(
        self,
        profile: &OrdinaryProfile,
        remote_id: &str,
        awaiting: bool,
    ) -> Result<(), FenceError> {
        if !self.binding.admits_remote_id(remote_id) {
            return Err(FenceError::Invalid);
        }
        let state = if awaiting {
            State::Awaiting {
                remote_id: remote_id.into(),
            }
        } else {
            State::Complete {
                remote_id: remote_id.into(),
            }
        };
        self.finish_intent(profile, state)
    }

    fn finish_intent(self, profile: &OrdinaryProfile, state: State) -> Result<(), FenceError> {
        let ledger = Ledger::read(profile)?;
        if ledger.profile_identity != self.profile_identity
            || ledger.tip() != Some(self.intent.as_str())
            || !ledger.tail.as_ref().is_some_and(|(record, _)| {
                record.binding == self.binding && matches!(record.state, State::Intent)
            })
        {
            return Err(FenceError::Stale);
        }
        ledger.append(profile, self.binding, state)?;
        Ok(())
    }

    /// After the caller has independently read back the actual remote site or
    /// deploy id, retain a confirmed final outcome.
    pub fn complete(
        self,
        profile: &OrdinaryProfile,
        confirmed_remote_id: &str,
    ) -> Result<(), FenceError> {
        self.finish(profile, confirmed_remote_id, false)
    }

    /// Settle solely a definite provider rejection of the initial mutating
    /// request (the caller must prove a 401, 403 or 429 response to that POST).
    /// Later request failures, uncertain sends and awaiting receipts cannot
    /// use this transition. It grants no automatic retry.
    pub fn rejected(self, profile: &OrdinaryProfile) -> Result<(), FenceError> {
        self.finish_intent(profile, State::Rejected)
    }

    /// An exact remotely verified id exists but final publication is still
    /// pending. This receipt allows only subsequent read-only reconciliation,
    /// never issuing the original provider mutation again.
    pub fn mark_remote_pending(
        self,
        profile: &OrdinaryProfile,
        verified_remote_id: &str,
    ) -> Result<(), FenceError> {
        self.finish(profile, verified_remote_id, true)
    }
}

/// Read-only pending evidence. An intent with no verified remote id is not
/// eligible for automatic settlement or retry after a crash.
#[derive(Clone, PartialEq, Eq)]
pub struct PendingPublication {
    pub binding: PublicationBinding,
    pub remote_id: Option<String>,
    profile_identity: [u8; 16],
    tip: String,
}

pub fn pending(profile: &OrdinaryProfile) -> Result<Option<PendingPublication>, FenceError> {
    let ledger = Ledger::read(profile)?;
    let Some((record, tip)) = ledger.tail else {
        return Ok(None);
    };
    let remote_id = match record.state {
        State::Intent => None,
        State::Awaiting { remote_id } => Some(remote_id),
        State::Complete { .. } | State::Failed { .. } | State::Rejected => return Ok(None),
    };
    Ok(Some(PendingPublication {
        binding: record.binding,
        remote_id,
        profile_identity: ledger.profile_identity,
        tip,
    }))
}

/// Settle only the same reviewed awaiting receipt after a separate live GET
/// confirms the exact recorded remote id and the destination's published
/// state. No network dispatch authority is minted by reconciliation.
pub fn reconcile_confirmed(
    profile: &OrdinaryProfile,
    reviewed: &PendingPublication,
    confirmed_remote_id: &str,
) -> Result<(), FenceError> {
    reconcile_awaiting(profile, reviewed, confirmed_remote_id, State::Complete {
        remote_id: confirmed_remote_id.into(),
    })
}

/// Settle a known failed publication only after an explicit user confirmation
/// and a fresh provider read proving this exact site's deployment is in the
/// terminal error state and is not its live published deployment. An Intent
/// without a remotely verified id cannot use this transition. No retry grant
/// is created by recording a terminal failure.
pub(super) fn reconcile_failed(
    profile: &OrdinaryProfile,
    reviewed: &PendingPublication,
    confirmed_site_id: &str,
    confirmed_remote_id: &str,
) -> Result<(), FenceError> {
    if reviewed.binding.site_id != confirmed_site_id
        || !matches!(reviewed.binding.action, PublicationAction::Publish)
    {
        return Err(FenceError::Invalid);
    }
    reconcile_awaiting(profile, reviewed, confirmed_remote_id, State::Failed {
        remote_id: confirmed_remote_id.into(),
    })
}

fn reconcile_awaiting(
    profile: &OrdinaryProfile,
    reviewed: &PendingPublication,
    confirmed_remote_id: &str,
    state: State,
) -> Result<(), FenceError> {
    if reviewed.remote_id.as_deref() != Some(confirmed_remote_id)
        || !reviewed.binding.admits_remote_id(confirmed_remote_id)
    {
        return Err(FenceError::Invalid);
    }
    let ledger = Ledger::read(profile)?;
    if ledger.profile_identity != reviewed.profile_identity || ledger.tip() != Some(reviewed.tip.as_str())
        || !ledger.tail.as_ref().is_some_and(|(record, _)| record.binding == reviewed.binding
            && matches!(&record.state, State::Awaiting { remote_id } if remote_id == confirmed_remote_id))
    {
        return Err(FenceError::Stale);
    }
    ledger.append(profile, reviewed.binding.clone(), state)?;
    Ok(())
}


#[cfg(test)]
mod failed_disposition_tests {
    use super::*;

    fn binding(action: PublicationAction) -> PublicationBinding {
        PublicationBinding {
            account_id: "account".into(),
            local_site_id: "netlify".into(),
            site_id: "site".into(),
            version_id: "remote".into(),
            content_sha256: "a".repeat(64),
            action,
        }
    }

    fn next(ledger: &Ledger, binding: PublicationBinding, state: State) -> Record {
        Record {
            schema_version: 1,
            purpose: PURPOSE.into(),
            profile_identity: ledger.profile_identity,
            sequence: ledger.count as u16,
            predecessor_sha256: ledger.tip().map(str::to_owned),
            binding,
            state,
        }
    }

    fn accept(ledger: &mut Ledger, record: Record) {
        ledger.validate_next(&record).unwrap();
        ledger.count += 1;
        let stamp = digest(&record.encode().unwrap());
        ledger.tail = Some((record, stamp));
    }

    #[test]
    fn failure_requires_exact_awaiting_publish_and_becomes_terminal() {
        let mut ledger = Ledger { profile_identity: [1; 16], count: 0, tail: None };
        let publish = binding(PublicationAction::Publish);
        let failed = State::Failed { remote_id: "deploy".into() };
        let intent = next(&ledger, publish.clone(), State::Intent);
        accept(&mut ledger, intent);
        assert!(ledger.is_pending());
        assert!(ledger.validate_next(&next(&ledger, publish.clone(), failed.clone())).is_err());
        let awaiting = next(&ledger, publish.clone(), State::Awaiting { remote_id: "deploy".into() });
        accept(&mut ledger, awaiting);
        assert!(ledger.is_pending());
        let wrong_deploy = State::Failed { remote_id: "other-deploy".into() };
        assert!(ledger.validate_next(&next(&ledger, publish.clone(), wrong_deploy)).is_err());
        let mut wrong_site = publish.clone();
        wrong_site.site_id = "other-site".into();
        assert!(ledger.validate_next(&next(&ledger, wrong_site, failed.clone())).is_err());
        let terminal = next(&ledger, publish.clone(), failed.clone());
        accept(&mut ledger, terminal);
        assert!(!ledger.is_pending());
        assert!(ledger.validate_next(&next(&ledger, publish.clone(), failed)).is_err());
        assert!(ledger.validate_next(&next(&ledger, publish, State::Intent)).is_ok());
    }

    #[test]
    fn failed_restore_cannot_be_disposed_as_failed_publication() {
        let mut ledger = Ledger { profile_identity: [2; 16], count: 0, tail: None };
        let restore = binding(PublicationAction::Restore { deploy_id: "deploy".into() });
        let intent = next(&ledger, restore.clone(), State::Intent);
        accept(&mut ledger, intent);
        let awaiting = next(&ledger, restore.clone(), State::Awaiting { remote_id: "deploy".into() });
        accept(&mut ledger, awaiting);
        let failed = next(&ledger, restore, State::Failed { remote_id: "deploy".into() });
        assert!(ledger.validate_next(&failed).is_err());
        assert!(ledger.is_pending());
    }

    #[test]
    fn historical_publication_settlement_keeps_exact_immutable_version() {
        let mut ledger = Ledger {profile_identity:[3;16],count:0,tail:None};
        let mut publish=binding(PublicationAction::Publish);
        publish.local_site_id="aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into();
        let version="bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let bundle="c".repeat(64);
        publish.version_id=format!("version.{version}.{bundle}");
        assert_eq!(publish.historical_version(),Some((version,bundle.as_str())));
        let intent=next(&ledger,publish.clone(),State::Intent);
        accept(&mut ledger,intent);
        let awaiting=next(&ledger,publish.clone(),State::Awaiting{remote_id:"deploy".into()});
        accept(&mut ledger,awaiting);
        let terminal=State::Complete{remote_id:"deploy".into()};
        let mut wrong=publish.clone();
        wrong.version_id=format!("version.{version}.{}","d".repeat(64));
        assert!(ledger.validate_next(&next(&ledger,wrong,terminal.clone())).is_err());
        let complete=next(&ledger,publish,terminal);
        accept(&mut ledger,complete);
        assert!(!ledger.is_pending());
    }
}
