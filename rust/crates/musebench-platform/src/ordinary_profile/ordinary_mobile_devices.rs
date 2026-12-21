use super::*;
#[path = "mobile_pairing.rs"]
mod pairing;
use crate::protection::{SecretPurpose, open_ordinary_record, seal_ordinary_record};
pub use pairing::{MobilePairingHost, MobilePairingInvitation};
pub use pairing::{MobileCodeRequest,MobileCommandReceipt,MobileCompanionRead};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Read;
use zeroize::Zeroizing;

const VAULT: &str = "native-mobile";
const RECORD: &str = "mobile-devices.bin";
const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobileDevicesError {
    Unavailable,
    Invalid,
    Conflict,
    Unknown,
}

#[derive(Clone, PartialEq, Eq)]
pub struct SavedMobileDevice {
    id: String,
    pub name: String,
    pub created_at: u64,
}

impl SavedMobileDevice {
    // The non-secret identifier distinguishes duplicate phone names even
    // when they were paired in the same second. Never expose the token hash.
    pub fn display_id(&self) -> &str { &self.id }
}

pub struct SavedMobileDevices {
    roots: OrdinarySourceRoots,
    directory: Option<DirectoryLease>,
    record: Option<(Identity, [u8; 32])>,
    devices: Vec<SavedMobileDevice>,
    legacy: bool,
}

// Never wait on a writer while holding a background worker. Filesystem calls
// inside the acquired transaction can still block. Callers retry conflicts
// explicitly and must keep these operations off the foreground thread.
fn mobile_transaction(lock: &std::sync::Mutex<bool>) -> Result<std::sync::MutexGuard<'_, bool>, MobileDevicesError> {
    lock.try_lock().map_err(|error| match error {
        std::sync::TryLockError::WouldBlock => MobileDevicesError::Conflict,
        std::sync::TryLockError::Poisoned(_) => MobileDevicesError::Unknown,
    })
}

#[cfg(test)]
#[test]
fn mobile_transaction_rejects_contended_writer_without_waiting() {
    let lock = std::sync::Mutex::new(false);
    let held = mobile_transaction(&lock).unwrap();
    assert!(matches!(mobile_transaction(&lock), Err(MobileDevicesError::Conflict)));
    drop(held);
    assert!(mobile_transaction(&lock).is_ok());
}

fn optional<T>(result: Result<T, ProfileError>) -> Result<Option<T>, MobileDevicesError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(ProfileError::MissingEntry) => Ok(None),
        Err(_) => Err(MobileDevicesError::Unavailable),
    }
}

fn read_record(parent: &File) -> Result<Option<(Identity, Vec<u8>)>, MobileDevicesError> {
    let Some(file) = optional(ordinary_appearance_store::open_fixed(parent, RECORD, false))? else {
        return Ok(None);
    };
    let id = file_identity(&file).map_err(|_| MobileDevicesError::Unavailable)?;
    check_regular(&file, id).map_err(|_| MobileDevicesError::Invalid)?;
    let size = file
        .metadata()
        .map_err(|_| MobileDevicesError::Unavailable)?
        .len();
    if !(1..=MAX_BYTES as u64).contains(&size) {
        return Err(MobileDevicesError::Invalid);
    }
    let mut bytes = Vec::with_capacity(size as usize);
    (&file)
        .take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| MobileDevicesError::Unavailable)?;
    if bytes.len() as u64 != size {
        return Err(MobileDevicesError::Conflict);
    }
    Ok(Some((id, bytes)))
}

fn decode(bytes: &[u8]) -> Result<Value, MobileDevicesError> {
    let mut plain = Zeroizing::new(bytes.to_vec());
    let data = open_ordinary_record(&mut plain, SecretPurpose::MobileDevices)
        .map_err(|_| MobileDevicesError::Invalid)?;
    serde_json::from_slice(data).map_err(|_| MobileDevicesError::Invalid)
}

fn rows(record: &Value) -> Result<Vec<SavedMobileDevice>, MobileDevicesError> {
    let invalid = MobileDevicesError::Invalid;
    let devices = record["devices"].as_array().ok_or(invalid)?;
    let receipts = record["receipts"].as_array().ok_or(invalid)?;
    if record["version"].as_u64() != Some(1)
        || devices.len() > 20
        || receipts.len() > 2000
        || receipts.iter().any(|entry| !entry.is_object())
    {
        return Err(invalid);
    }
    let mut ids = std::collections::HashSet::new();
    devices
        .iter()
        .map(|d| {
            let id = d["id"].as_str().ok_or(invalid)?;
            let name = d["name"].as_str().ok_or(invalid)?;
            let created_at = d["createdAt"]
                .as_u64()
                .filter(|n| *n <= 9_007_199_254_740_991)
                .ok_or(invalid)?;
            if id.is_empty()
                || id.len() > 100
                || !id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
                || !ids.insert(id)
                || name.encode_utf16().count() > 300
                || name.chars().any(|c| c < ' ' || c == '\u{7f}')
            {
                return Err(invalid);
            }
            Ok(SavedMobileDevice {
                id: id.into(),
                name: name.into(),
                created_at,
            })
        })
        .collect()
}

fn recover_mobile_receipts(record:&mut Value)->Result<(),MobileDevicesError>{
    for item in record["receipts"].as_array_mut().ok_or(MobileDevicesError::Invalid)? {
        if item["status"]=="pending" { item["status"]=Value::String("unknown".into()); }
    }
    Ok(())
}

impl SavedMobileDevices {
    pub fn open(profile: Arc<OrdinaryProfile>) -> Result<Self, MobileDevicesError> {
        let roots =
            OrdinarySourceRoots::prepare(profile).map_err(|_| MobileDevicesError::Unavailable)?;
        let transaction = mobile_transaction(&roots.profile.mobile_write)?;
        if *transaction {
            return Err(MobileDevicesError::Unknown);
        }
        roots
            .revalidate()
            .map_err(|_| MobileDevicesError::Unavailable)?;
        let data = &roots.handles.directories[0];
        let legacy = optional(ordinary_appearance_store::open_fixed(
            &data.file, RECORD, false,
        ))?;
        if let Some(f) = &legacy {
            check_regular(
                f,
                file_identity(f).map_err(|_| MobileDevicesError::Invalid)?,
            )
            .map_err(|_| MobileDevicesError::Invalid)?;
        }
        let directory = optional(open_render_directory(&data.file, VAULT, false))?
            .map(DirectoryLease::from_file)
            .transpose()
            .map_err(|_| MobileDevicesError::Unavailable)?;
        let mut devices = Vec::new();
        let mut record = None;
        if let Some(dir) = &directory {
            check_parent(&data.facts, &dir.facts).map_err(|_| MobileDevicesError::Unavailable)?;
            if let Some((id, bytes)) = read_record(&dir.file)? {
                devices = rows(&decode(&bytes)?)?;
                record = Some((id, Sha256::digest(bytes).into()));
            }
        }
        drop(transaction);
        Ok(Self {
            roots,
            directory,
            record,
            devices,
            legacy: legacy.is_some(),
        })
    }

    pub fn devices(&self) -> &[SavedMobileDevice] {
        &self.devices
    }
    pub fn requires_legacy_pairing(&self) -> bool {
        self.legacy
    }

    /// The selection is an index in this immutable, authenticated read.
    pub fn disconnect(mut self, index: usize) -> Result<Self, MobileDevicesError> {
        let id = self
            .devices
            .get(index)
            .ok_or(MobileDevicesError::Conflict)?
            .id
            .clone();
        self.update(|record| {
            let members = record["devices"]
                .as_array_mut()
                .ok_or(MobileDevicesError::Invalid)?;
            if members.get(index).and_then(|v| v["id"].as_str()) != Some(id.as_str()) {
                return Err(MobileDevicesError::Conflict);
            }
            members.remove(index);
            Ok(())
        })?;
        Ok(self)
    }

    fn update<T>(
        &mut self,
        change: impl FnOnce(&mut Value) -> Result<T, MobileDevicesError>,
    ) -> Result<T, MobileDevicesError> {
        let expected = self.record;
        let profile = self.roots.profile.clone();
        let mut unknown = mobile_transaction(&profile.mobile_write)?;
        if *unknown {
            return Err(MobileDevicesError::Unknown);
        }
        self.roots
            .revalidate()
            .map_err(|_| MobileDevicesError::Unavailable)?;
        if self.directory.is_none() {
            let data = &self.roots.handles.directories[0];
            let dir = DirectoryLease::from_file(
                open_render_directory(&data.file, VAULT, true)
                    .map_err(|_| MobileDevicesError::Conflict)?,
            )
            .map_err(|_| MobileDevicesError::Invalid)?;
            check_parent(&data.facts, &dir.facts).map_err(|_| MobileDevicesError::Invalid)?;
            self.directory = Some(dir);
        }
        let dir = self
            .directory
            .as_ref()
            .ok_or(MobileDevicesError::Conflict)?;
        dir.revalidate().map_err(|_| MobileDevicesError::Conflict)?;
        let current = || match (read_record(&dir.file)?, expected) {
            (Some((id, bytes)), Some((expected_id, hash)))
                if id == expected_id && <[u8; 32]>::from(Sha256::digest(&bytes)) == hash =>
            {
                Ok(Some(bytes))
            }
            (None, None) => Ok(None),
            _ => Err(MobileDevicesError::Conflict),
        };
        let mut record = match current()? {
            Some(bytes) => decode(&bytes)?,
            None => serde_json::json!({"version":1,"devices":[],"receipts":[],"port":0}),
        };
        if rows(&record)? != self.devices {
            return Err(MobileDevicesError::Conflict);
        }
        // A running companion owns its outstanding receipts until resolution.
        if !profile.mobile_pairing_active.load(std::sync::atomic::Ordering::Acquire) {
            recover_mobile_receipts(&mut record)?;
        }
        let value = change(&mut record)?;
        let devices = rows(&record)?;
        let mut plain =
            Zeroizing::new(serde_json::to_vec(&record).map_err(|_| MobileDevicesError::Invalid)?);
        let cipher = seal_ordinary_record(&mut plain, SecretPurpose::MobileDevices)
            .map_err(|_| MobileDevicesError::Unavailable)?;
        if cipher.len() > MAX_BYTES || decode(&cipher)? != record {
            return Err(MobileDevicesError::Invalid);
        }
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| MobileDevicesError::Unavailable)?;
        let mut temp = ordinary_appearance_store::open_fixed(
            &dir.file,
            &format!(".devices-{}.tmp", hex(&nonce)),
            true,
        )
        .map_err(|_| MobileDevicesError::Unavailable)?;
        let id = file_identity(&temp).map_err(|_| MobileDevicesError::Unavailable)?;
        let before = (|| {
            check_regular(&temp, id).map_err(|_| MobileDevicesError::Unavailable)?;
            temp.write_all(&cipher)
                .and_then(|_| temp.sync_all())
                .map_err(|_| MobileDevicesError::Unavailable)?;
            self.roots
                .revalidate()
                .map_err(|_| MobileDevicesError::Unavailable)?;
            dir.revalidate().map_err(|_| MobileDevicesError::Conflict)?;
            current()?;
            Ok(())
        })();
        if let Err(error) = before {
            let _ = mark_delete_on_close(&temp);
            return Err(error);
        }
        *unknown = true;
        ordinary_appearance_store::publish_mobile_devices(&temp, expected.is_some())
            .map_err(|_| MobileDevicesError::Unknown)?;
        drop(temp);
        let (published, stored) = read_record(&dir.file)
            .map_err(|_| MobileDevicesError::Unknown)?
            .ok_or(MobileDevicesError::Unknown)?;
        if published != id || stored != cipher || self.roots.revalidate().is_err() {
            return Err(MobileDevicesError::Unknown);
        }
        *unknown = false;
        drop(unknown);
        self.record = Some((published, Sha256::digest(&stored).into()));
        self.devices = devices;
        Ok(value)
    }
}
