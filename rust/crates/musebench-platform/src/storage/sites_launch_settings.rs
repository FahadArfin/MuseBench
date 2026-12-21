use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

use super::StorageError;

pub(crate) const PATH: &str = "sites/launch-settings.json";
pub(crate) const LIMIT: u64 = 64 * 1024;
const INVALID: StorageError = StorageError("CORRUPT");

// Keep the shared original registry and its fingerprint byte-identical.
// Only a snapshot with this native-only asset needs the extended registry.
pub(crate) fn extended_registry(base: &str) -> String {
    base.replace(
        "\"sites/library.json\",\"sites/generation/manifest.json\"",
        "\"sites/library.json\",\"sites/generation/manifest.json\",\"sites/launch-settings.json\"",
    )
}

#[cfg(windows)]
pub(crate) fn registry_fingerprint(has_launch_settings: bool) -> String {
    use sha2::{Digest, Sha256};
    let base = include_str!("review_registry.json");
    if has_launch_settings {
        format!("{:x}", Sha256::digest(extended_registry(base).as_bytes()))
    } else {
        format!("{:x}", Sha256::digest(base.as_bytes()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SiteLaunchPreferences {
    pub audience: String,
    pub domain: String,
    pub discoverable: bool,
    pub version_id: String,
}

impl Default for SiteLaunchPreferences {
    fn default() -> Self {
        Self {
            audience: "private".into(),
            domain: String::new(),
            discoverable: false,
            version_id: String::new(),
        }
    }
}

fn uuid(value: &str) -> bool {
    value.len() == 36 && value.bytes().enumerate().all(|(i, b)| {
        if [8, 13, 18, 23].contains(&i) { b == b'-' }
        else { b.is_ascii_digit() || (b'a'..=b'f').contains(&b) }
    })
}

fn valid_domain(domain: &str) -> bool {
    domain.is_empty() || (domain.len() <= 253 && domain.contains('.') &&
        domain.split('.').all(|s| {
            (1..=63).contains(&s.len()) && s.as_bytes()[0].is_ascii_alphanumeric()
                && s.as_bytes()[s.len() - 1].is_ascii_alphanumeric()
                && s.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || b == b'-')
        }))
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    site_id: String,
    preferences: SiteLaunchPreferences,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    version: u8,
    records: Vec<Record>,
}

pub(crate) fn versions(library: &Value) -> Result<BTreeMap<String, BTreeSet<String>>, StorageError> {
    if library["version"] != 1 { return Err(INVALID); }
    let rows = library["sites"].as_array().filter(|rows| rows.len() <= 50).ok_or(INVALID)?;
    let mut sites = BTreeMap::new();
    for row in rows {
        let id = row["item"]["id"].as_str().filter(|id| uuid(id)).ok_or(INVALID)?;
        let versions = row["versions"].as_array().filter(|v| v.len() <= 30).ok_or(INVALID)?;
        let mut ids = BTreeSet::new();
        for version in versions {
            let id = version["id"].as_str().filter(|id| uuid(id)).ok_or(INVALID)?;
            if !ids.insert(id.into()) { return Err(INVALID); }
        }
        if sites.insert(id.into(), ids).is_some() { return Err(INVALID); }
    }
    Ok(sites)
}

pub(crate) fn decode(bytes: &[u8]) -> Result<BTreeMap<String, SiteLaunchPreferences>, StorageError> {
    if bytes.is_empty() || bytes.len() as u64 > LIMIT { return Err(INVALID); }
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if envelope.version != 1 || envelope.records.is_empty() || envelope.records.len() > 50 {
        return Err(INVALID);
    }
    let mut records = BTreeMap::new();
    for record in envelope.records {
        let p = &record.preferences;
        if !uuid(&record.site_id) || !matches!(p.audience.as_str(), "private" | "public" | "unlisted")
            || !valid_domain(&p.domain) || (p.discoverable && p.audience != "public")
            || (!p.version_id.is_empty() && !uuid(&p.version_id))
            || records.insert(record.site_id, record.preferences).is_some()
        {
            return Err(INVALID);
        }
    }
    Ok(records)
}

pub(crate) fn encode(records: BTreeMap<String, SiteLaunchPreferences>) -> Result<Option<Vec<u8>>, StorageError> {
    if records.is_empty() { return Ok(None); }
    // Reject oversized or invalid values before serializing untrusted strings.
    if records.len() > 50 || records.iter().any(|(id, p)| {
        !uuid(id) || !matches!(p.audience.as_str(), "private" | "public" | "unlisted")
            || !valid_domain(&p.domain) || (p.discoverable && p.audience != "public")
            || (!p.version_id.is_empty() && !uuid(&p.version_id))
    }) { return Err(INVALID); }
    let envelope = Envelope { version: 1, records: records.into_iter().map(|(site_id, preferences)| {
        Record { site_id, preferences }
    }).collect() };
    let bytes = serde_json::to_vec(&envelope).map_err(|_| INVALID)?;
    decode(&bytes)?;
    Ok(Some(bytes))
}

pub(crate) fn verify(bytes: &[u8], library: &Value) -> Result<usize, StorageError> {
    let records = decode(bytes)?;
    let sites = versions(library)?;
    for (id, p) in &records {
        let versions = sites.get(id).ok_or(INVALID)?;
        if !p.version_id.is_empty() && !versions.contains(&p.version_id) { return Err(INVALID); }
    }
    Ok(records.len())
}

#[cfg(test)]
mod encode_limits_tests {
    use super::*;

    #[test]
    fn encode_rejects_oversized_values_before_serializing() {
        let mut records = BTreeMap::new();
        let p = SiteLaunchPreferences { domain: "x".repeat(100_000), ..Default::default() };
        records.insert("00000000-0000-0000-0000-000000000000".to_string(), p);
        assert!(encode(records).is_err());
    }
}
