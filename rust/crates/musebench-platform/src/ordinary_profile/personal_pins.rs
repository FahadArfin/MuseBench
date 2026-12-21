use super::*;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Read;

const SLOT: &str = "meta-chat-pins.json";
const MAX_BYTES: usize = 2_000_000;
#[cfg(test)]
thread_local! { static FAIL_AFTER_PIN_REPLACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }
#[cfg(test)]
pub(super) fn fail_after_pin_replace_for_fixture() {
    FAIL_AFTER_PIN_REPLACE.with(|flag| flag.set(true));
}
#[derive(Debug)]
pub(crate) struct PinWriteError {
    pub(crate) uncertain: bool,
}

fn account(s: &str) -> bool {
    s.strip_prefix("meta:").is_some_and(|id| {
        id.len() == 64
            && id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}
include!("personal_pin_rows.rs");

enum PinStore<'a> {
    Offline(&'a OrdinaryPersonalLease),
    Saved(&'a OrdinarySourceRoots),
}
impl PinStore<'_> {
    fn parent(&self) -> &File {
        match self {
            Self::Offline(lease) => &lease.directory.file,
            Self::Saved(roots) => &roots.handles.directories[0].file,
        }
    }
    fn revalidate(&self) -> Result<(), ProfileError> {
        match self {
            Self::Offline(lease) => lease.revalidate(),
            Self::Saved(roots) => roots.revalidate(),
        }
    }
    fn pin_file(&self) -> Result<(PinFile, String), ProfileError> {
        use ordinary_appearance_store::open_fixed;
        self.revalidate()?;
        let file = match open_fixed(self.parent(), SLOT, false) {
            Ok(file) => file,
            Err(ProfileError::MissingEntry) => {
                return Ok((
                    PinFile::parse(br#"{"version":1,"accounts":{}}"#)?,
                    "absent".into(),
                ))
            }
            Err(e) => return Err(e),
        };
        check_regular(&file, file_identity(&file)?)?;
        let len = file
            .metadata()
            .map_err(|_| ProfileError::IdentityChanged)?
            .len();
        if len > MAX_BYTES as u64 {
            return Err(ProfileError::InvalidRequest);
        }
        let mut bytes = Vec::with_capacity(len as usize);
        std::io::Read::take(&file, MAX_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| ProfileError::IdentityChanged)?;
        if bytes.len() as u64 != len {
            return Err(ProfileError::IdentityChanged);
        }
        let data = PinFile::parse(&bytes)?;
        self.revalidate()?;
        Ok((data, hex(&Sha256::digest(&bytes))))
    }
    pub(crate) fn read_pin_rows(&self, owner: &str) -> Result<Value, ProfileError> {
        if !account(owner) {
            return Err(ProfileError::InvalidRequest);
        }
        let (data, basis) = self.pin_file()?;
        Ok(
            json!({"basis":basis,"rows":data.rows(owner)?.iter().map(Row::view).collect::<Vec<_>>()}),
        )
    }
    pub(crate) fn set_pin(
        &self,
        owner: &str,
        basis: &str,
        row: &Value,
        id: &str,
        pinned: bool,
    ) -> Result<(), PinWriteError> {
        let mut uncertain = false;
        self.write_pin(owner, basis, row, id, pinned, &mut uncertain)
            .map_err(|_| PinWriteError { uncertain })
    }
    fn write_pin(
        &self,
        owner: &str,
        basis: &str,
        row: &Value,
        id: &str,
        pinned: bool,
        uncertain: &mut bool,
    ) -> Result<(), ProfileError> {
        use ordinary_appearance_store::{open_fixed, replace_pins};
        if !account(owner) {
            return Err(ProfileError::InvalidRequest);
        }
        let raw = selected_row(row)?;
        let row = Row::parse(owner, &raw)?.ok_or(ProfileError::InvalidRequest)?;
        if row.id != id {
            return Err(ProfileError::InvalidRequest);
        }
        let (data, current) = self.pin_file()?;
        if current != basis {
            return Err(ProfileError::IdentityChanged);
        }
        let bytes = data.update(owner, row, pinned)?;
        if bytes.len() > MAX_BYTES {
            return Err(ProfileError::InvalidRequest);
        }
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| ProfileError::CreationFailed)?;
        let mut stage = open_fixed(
            self.parent(),
            &format!(".meta-chat-pins-{}.tmp", hex(&nonce)),
            true,
        )?;
        let expected = file_identity(&stage)?;
        check_regular(&stage, expected)?;
        if stage
            .write_all(&bytes)
            .and_then(|_| stage.sync_all())
            .is_err()
            || !self.pin_file().is_ok_and(|(_, hash)| hash == basis)
        {
            mark_delete_on_close(&stage)?;
            return Err(ProfileError::IdentityChanged);
        }
        *uncertain = true;
        replace_pins(&stage).map_err(|_| ProfileError::IdentityChanged)?;
        #[cfg(test)]
        if FAIL_AFTER_PIN_REPLACE.with(|flag| flag.replace(false)) {
            return Err(ProfileError::IdentityChanged);
        }
        drop(stage);
        let target = open_fixed(self.parent(), SLOT, false)?;
        check_regular(&target, expected)?;
        if self.pin_file()?.1 != hex(&Sha256::digest(&bytes)) {
            return Err(ProfileError::IdentityChanged);
        }
        self.revalidate()
    }
}

impl OrdinaryPersonalLease {
    pub(crate) fn read_pin_rows(&self, owner: &str) -> Result<Value, ProfileError> {
        PinStore::Offline(self).read_pin_rows(owner)
    }
    pub(crate) fn set_pin(
        &self,
        owner: &str,
        basis: &str,
        row: &Value,
        id: &str,
        pinned: bool,
    ) -> Result<(), PinWriteError> {
        PinStore::Offline(self).set_pin(owner, basis, row, id, pinned)
    }
}

/// The ordinary user-data file is shared with the original Meta chat pin store.
pub struct SavedMetaChatPins(OrdinarySourceRoots);
/// Exact, validated source bytes prepared for a portable snapshot.
pub struct PortableMetaChatPins {
    pub bytes: Vec<u8>,
    pub basis: String,
    pub account_count: usize,
    pub pin_count: usize,
    // A selected copy is an immutable snapshot. It never becomes the active
    // profile's pin store, and publication cannot substitute a different file.
    selected_digest: Option<[u8; 32]>,
}
impl PortableMetaChatPins {
    pub fn is_selected_copy(&self) -> bool {
        self.selected_digest.is_some()
    }

    pub(super) fn verify_selected_copy(&self) -> Result<(), ProfileError> {
        let expected = self.selected_digest.ok_or(ProfileError::InvalidRequest)?;
        if self.bytes.len() > MAX_BYTES
            || expected != <[u8; 32]>::from(Sha256::digest(&self.bytes))
            || self.basis != hex(&expected)
            || validate_portable_pins(&self.bytes) != Some((self.account_count, self.pin_count))
        {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(())
    }

    fn selected_snapshot(bytes: Vec<u8>) -> Result<Self, ProfileError> {
        let (account_count, pin_count) = validate_portable_pins(&bytes)
            .ok_or(ProfileError::InvalidRequest)?;
        let digest: [u8; 32] = Sha256::digest(&bytes).into();
        Ok(Self { bytes, basis: hex(&digest), account_count, pin_count, selected_digest: Some(digest) })
    }

    /// Consume only the read handle selected by the user. No source paths,
    /// sibling files, account credentials or profile leases are imported.
    pub fn review_selected_copy(mut file: File) -> Result<Self, ProfileError> {
        use std::io::Seek;
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        let len = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
        if len == 0 || len > MAX_BYTES as u64 { return Err(ProfileError::InvalidRequest); }
        let mut bytes = Vec::with_capacity(len as usize);
        file.rewind().map_err(|_| ProfileError::IdentityChanged)?;
        Read::by_ref(&mut file).take(len + 1).read_to_end(&mut bytes).map_err(|_| ProfileError::IdentityChanged)?;
        if bytes.len() as u64 != len { return Err(ProfileError::IdentityChanged); }
        let snapshot = Self::selected_snapshot(bytes)?;
        file.rewind().map_err(|_| ProfileError::IdentityChanged)?;
        let mut verified = Vec::with_capacity(len as usize);
        Read::by_ref(&mut file).take(len + 1).read_to_end(&mut verified).map_err(|_| ProfileError::IdentityChanged)?;
        check_regular(&file, identity)?;
        if snapshot.bytes != verified { return Err(ProfileError::IdentityChanged); }
        Ok(snapshot)
    }
}

#[cfg(test)]
mod selected_pin_copy_tests {
    use super::*;
    #[test]
    fn selected_pin_copy_binds_payload_and_reviewed_counts() {
        let mut snapshot = PortableMetaChatPins::selected_snapshot(
            br#"{"version":1,"accounts":{}}"#.to_vec()).unwrap();
        assert!(snapshot.verify_selected_copy().is_ok());
        snapshot.pin_count = 1;
        assert!(snapshot.verify_selected_copy().is_err());
        snapshot.pin_count = 0;
        snapshot.bytes.push(b' ');
        snapshot.basis = hex(&Sha256::digest(&snapshot.bytes));
        assert!(snapshot.verify_selected_copy().is_err());
        for bytes in [
            br#"{"version":1,"accounts":{},"token":"synthetic"}"#.as_slice(),
            br#"{"version":1,"accounts":{},"accounts":{}}"#.as_slice(),
            br#"{"version":1,"accounts":{"bad":[]}}"#.as_slice(),
        ] {
            assert!(PortableMetaChatPins::selected_snapshot(bytes.to_vec()).is_err());
        }
    }
}
impl SavedMetaChatPins {
    pub fn open(profile: Arc<OrdinaryProfile>) -> Result<Self, ProfileError> {
        OrdinarySourceRoots::prepare(profile).map(Self)
    }
    pub fn read(&self, owner: &str) -> Result<Value, ProfileError> {
        PinStore::Saved(&self.0).read_pin_rows(owner)
    }
    pub fn prepare_portable(&self) -> Result<PortableMetaChatPins, ProfileError> {
        use ordinary_appearance_store::open_fixed;
        let store = PinStore::Saved(&self.0);
        store.revalidate()?;
        let file = open_fixed(store.parent(), SLOT, false)?;
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        let len = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
        if len > MAX_BYTES as u64 { return Err(ProfileError::InvalidRequest); }
        let mut bytes = Vec::with_capacity(len as usize);
        std::io::Read::take(&file, MAX_BYTES as u64 + 1).read_to_end(&mut bytes)
            .map_err(|_| ProfileError::IdentityChanged)?;
        if bytes.len() as u64 != len { return Err(ProfileError::IdentityChanged); }
        let (account_count, pin_count) = validate_portable_pins(&bytes).ok_or(ProfileError::InvalidRequest)?;
        let basis = hex(&Sha256::digest(&bytes));
        let current = open_fixed(store.parent(), SLOT, false).map_err(|_| ProfileError::IdentityChanged)?;
        check_regular(&current, identity)?;
        let mut verified = Vec::new();
        std::io::Read::take(&current, MAX_BYTES as u64 + 1).read_to_end(&mut verified)
            .map_err(|_| ProfileError::IdentityChanged)?;
        if verified != bytes { return Err(ProfileError::IdentityChanged); }
        store.revalidate()?;
        Ok(PortableMetaChatPins { bytes, basis, account_count, pin_count, selected_digest: None })
    }
    /// An error indicates whether publication may already have happened.
    pub fn set_reviewed_checked(
        &self, owner: &str, basis: &str, row: &Value, id: &str, pinned: bool,
    ) -> Result<(), bool> {
        PinStore::Saved(&self.0).set_pin(owner, basis, row, id, pinned)
            .map_err(|error| error.uncertain)
    }
    pub fn set_reviewed(
        &self,
        owner: &str,
        basis: &str,
        row: &Value,
        id: &str,
        pinned: bool,
    ) -> Result<(), ProfileError> {
        PinStore::Saved(&self.0)
            .set_pin(owner, basis, row, id, pinned)
            .map_err(|_| ProfileError::IdentityChanged)
    }
}
