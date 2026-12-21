use super::{DictationRecoveryStore, OrdinaryProfile, OrdinarySourceRoots};
use crate::protection::{ProtectedBytes, SecretProtector, SecretPurpose};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, &'static str>;
const ERROR: &str =
    "The protected connected draft could not be verified. Reopen recovery before trying again.";
const DOMAIN: &[u8] = b"MuseBench/ConnectedText/v1\0";

fn valid(kind: &str, text: &str) -> bool {
    matches!(
        kind,
        "followup" | "chat-new" | "plan-new" | "chat-edit" | "plan-edit"
    ) && !text.contains('\0')
        && text.encode_utf16().count() <= 16_000
}

fn identity(profile: &Arc<OrdinaryProfile>) -> Result<[u8; 16]> {
    let roots = OrdinarySourceRoots::prepare(profile.clone()).map_err(|_| ERROR)?;
    roots.revalidate().map_err(|_| ERROR)?;
    let id = roots.handles.directories[0].facts.identity;
    let mut result = [0; 16];
    result[..8].copy_from_slice(&id.volume.to_le_bytes());
    result[8..].copy_from_slice(&id.file.to_le_bytes());
    Ok(result)
}

fn tag(profile: &[u8; 16], project: &str, task: &str) -> Result<[u8; 32]> {
    if !musebench_core::protocol::valid_identifier(project)
        || !musebench_core::protocol::valid_identifier(task)
    {
        return Err(ERROR);
    }
    let encoded = serde_json::to_vec(&(DOMAIN, profile, project, task)).map_err(|_| ERROR)?;
    Ok(Sha256::digest(encoded).into())
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}
const HISTORY_LIMIT: usize = 128;
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ClearHistory {
    version: u8,
    sequence: u64,
    floor: u64,
    entries: Vec<ClearEntry>,
}
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ClearEntry {
    owner: String,
    sequence: u64,
}

fn parse_history(value: Option<&str>) -> Result<ClearHistory> {
    let Some(value) = value else {
        return Ok(ClearHistory {
            version: 1,
            sequence: 0,
            floor: 0,
            entries: Vec::new(),
        });
    };
    if value.len() > 32_768 {
        return Err(ERROR);
    }
    let history: ClearHistory = serde_json::from_str(value).map_err(|_| ERROR)?;
    if history.version != 1
        || history.floor > history.sequence
        || history.entries.len() > HISTORY_LIMIT
    {
        return Err(ERROR);
    }
    let mut previous = history.floor;
    for entry in &history.entries {
        if previous.checked_add(1) != Some(entry.sequence)
            || entry.sequence > history.sequence
            || entry.owner.len() != 64
            || !entry
                .owner
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(ERROR);
        }
        previous = entry.sequence;
    }
    if previous != history.sequence {
        return Err(ERROR);
    }
    Ok(history)
}
fn owner_hex(owner: &[u8; 32]) -> String {
    use std::fmt::Write;
    let mut value = String::with_capacity(64);
    for byte in owner {
        write!(&mut value, "{byte:02x}").expect("writing to a String is infallible");
    }
    value
}

pub(super) fn advance_connected_generation(previous: Option<&str>, owner: &str) -> Result<String> {
    let mut history = parse_history(previous)?;
    if owner.len() != 64
        || !owner
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(ERROR);
    }
    history.sequence = history.sequence.checked_add(1).ok_or(ERROR)?;
    history.entries.push(ClearEntry {
        owner: owner.to_owned(),
        sequence: history.sequence,
    });
    if history.entries.len() > HISTORY_LIMIT {
        history.floor = history.entries.remove(0).sequence;
    }
    serde_json::to_string(&history).map_err(|_| ERROR)
}

fn generation(store: &DictationRecoveryStore) -> Result<ClearHistory> {
    let read = store.read_connected_generation().map_err(|_| ERROR)?;
    parse_history(read.text())
}

fn seal(owner: &[u8; 32], kind: &str, text: &str) -> Result<String> {
    if !valid(kind, text) {
        return Err(ERROR);
    }
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| ERROR)?;
    let mut plain = Zeroizing::new(Vec::new());
    plain.extend_from_slice(DOMAIN);
    plain.extend_from_slice(owner);
    plain.extend_from_slice(&nonce);
    plain.push(kind.len() as u8);
    plain.extend_from_slice(kind.as_bytes());
    plain.extend_from_slice(text.as_bytes());
    let sealed = SecretProtector::windows()
        .protect(SecretPurpose::LocalProfile, &plain)
        .map_err(|_| ERROR)?;
    Ok(STANDARD.encode(sealed.envelope()))
}

fn unseal(owner: &[u8; 32], encoded: &str) -> Result<(String, Zeroizing<String>)> {
    if encoded.len() > 262_144 {
        return Err(ERROR);
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| ERROR)?;
    let secret = SecretProtector::windows()
        .unprotect(
            SecretPurpose::LocalProfile,
            &ProtectedBytes::from_envelope(bytes),
        )
        .map_err(|_| ERROR)?;
    let body = secret
        .expose()
        .strip_prefix(DOMAIN)
        .and_then(|p| p.strip_prefix(owner))
        .ok_or(ERROR)?;
    let body = body.get(16..).ok_or(ERROR)?;
    let length = *body.first().ok_or(ERROR)? as usize;
    let kind = std::str::from_utf8(body.get(1..1 + length).ok_or(ERROR)?).map_err(|_| ERROR)?;
    let text = std::str::from_utf8(body.get(1 + length..).ok_or(ERROR)?).map_err(|_| ERROR)?;
    if !valid(kind, text) {
        return Err(ERROR);
    }
    Ok((kind.to_owned(), Zeroizing::new(text.to_owned())))
}

/// A short-lived observation: no recovery-store lock is held by this ticket.
pub struct ConnectedTextRecovery {
    profile: Arc<OrdinaryProfile>,
    profile_id: [u8; 16],
    owner: [u8; 32],
    value: Option<(String, Zeroizing<String>)>,
    expected: Option<[u8; 32]>,
    absent_generation: u64,
    usable: bool,
}

impl ConnectedTextRecovery {
    pub fn open(profile: Arc<OrdinaryProfile>, project: &str, task: &str) -> Result<Self> {
        let profile_id = identity(&profile)?;
        let owner = tag(&profile_id, project, task)?;
        let store = DictationRecoveryStore::open(profile.clone()).map_err(|_| ERROR)?;
        let read = store.read_connected_text(&owner).map_err(|_| ERROR)?;
        let expected = read.text().map(|s| digest(s.as_bytes()));
        let value = read.text().map(|s| unseal(&owner, s)).transpose()?;
        let absent_generation = if expected.is_none() {
            generation(&store)?.sequence
        } else {
            0
        };
        if !store.matches_read(&read).map_err(|_| ERROR)? || identity(&profile)? != profile_id {
            return Err(ERROR);
        }
        Ok(Self {
            profile,
            profile_id,
            owner,
            value,
            expected,
            absent_generation,
            usable: true,
        })
    }

    pub fn value(&self) -> Option<(&str, &str)> {
        self.value
            .as_ref()
            .map(|(kind, text)| (kind.as_str(), text.as_str()))
    }

    pub fn save(&mut self, kind: &str, text: &str) -> Result<()> {
        if !valid(kind, text) {
            return Err(ERROR);
        }
        let encoded = seal(&self.owner, kind, text)?;
        self.replace(Some(&encoded))?;
        self.value = Some((kind.to_owned(), Zeroizing::new(text.to_owned())));
        Ok(())
    }

    pub fn clear(&mut self) -> Result<()> {
        self.replace(None)?;
        self.value = None;
        Ok(())
    }

    fn replace(&mut self, next: Option<&str>) -> Result<()> {
        if !self.usable || identity(&self.profile)? != self.profile_id {
            return Err(ERROR);
        }
        let mut store = DictationRecoveryStore::open(self.profile.clone()).map_err(|_| ERROR)?;
        let read = store.read_connected_text(&self.owner).map_err(|_| ERROR)?;
        let actual = read.text().map(|s| digest(s.as_bytes()));
        let current_generation = if actual.is_none() {
            Some(generation(&store)?)
        } else {
            None
        };
        if actual != self.expected
            || current_generation.as_ref().is_some_and(|history| {
                let owner = owner_hex(&self.owner);
                self.absent_generation < history.floor
                    || self.absent_generation > history.sequence
                    || history.entries.iter().any(|entry| {
                        entry.sequence > self.absent_generation && entry.owner == owner
                    })
            })
            || !store.matches_read(&read).map_err(|_| ERROR)?
        {
            return Err(ERROR);
        }
        if actual.is_none() && next.is_none() {
            return Ok(());
        }
        // Once a write is attempted, an unconfirmed outcome requires a fresh review.
        self.usable = false;
        if let Some(next) = next {
            store.commit_target(&read, Some(next)).map_err(|_| ERROR)?;
        } else {
            store.clear_connected_text(&read).map_err(|_| ERROR)?;
        }
        self.expected = next.map(|s| digest(s.as_bytes()));
        self.absent_generation = if next.is_none() {
            generation(&store)?.sequence
        } else {
            0
        };
        self.usable = true;
        Ok(())
    }
}
