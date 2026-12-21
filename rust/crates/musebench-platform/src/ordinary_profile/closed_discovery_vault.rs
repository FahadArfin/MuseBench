// The native login record has its own fixed slot, DPAPI purpose and profile
// binding. Only the protected envelope ever reaches a staging file.
use crate::protection::{ProtectedBytes, SecretProtector, SecretPurpose};
use sha2::{Digest, Sha256};
use std::io::Write;
use zeroize::Zeroizing;

const SLOT: &str = "discovery-native-v1.bin";
const DOMAIN: &[u8] = b"MuseBench/DiscoveryLogin/v1\0";
const MAX_PLAIN: usize = 128 * 1024;
const MAX_ENVELOPE: usize = MAX_PLAIN + 64 * 1024 + DOMAIN.len() + 16 + 11;
const PURPOSE: SecretPurpose = SecretPurpose::DiscoveryLogin;

// The profile already holds its process lease. Serialize independent native
// windows through publication, deletion and readback.
static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn current(owner: &SavedCustomize, until: Instant) -> Result<()> {
    if owner.uncertain || Instant::now() >= until { return Err(Stale); }
    owner.roots.revalidate()?;
    if Instant::now() >= until { return Err(Stale); }
    Ok(())
}

fn binding(owner: &SavedCustomize) -> [u8; 16] {
    let id = owner.roots.handles.directories[0].facts.identity;
    let mut out = [0; 16];
    out[..8].copy_from_slice(&id.volume.to_le_bytes());
    out[8..].copy_from_slice(&id.file.to_le_bytes());
    out
}

fn decrypt(owner: &SavedCustomize, bytes: Vec<u8>) -> Result<Zeroizing<Vec<u8>>> {
    let secret = SecretProtector::windows()
        .unprotect(PURPOSE, &ProtectedBytes::from_envelope(bytes))
        .map_err(|_| Unsupported)?;
    let payload = secret.expose().strip_prefix(DOMAIN)
        .and_then(|rest| rest.strip_prefix(binding(owner).as_slice()))
        .filter(|value| value.len() <= MAX_PLAIN)
        .ok_or(Unsupported)?;
    Ok(Zeroizing::new(payload.to_vec()))
}

struct Record {
    file: File,
    id: Identity,
    revision: [u8; 32],
    plain: Zeroizing<Vec<u8>>,
}

fn envelope(file: &File, id: Identity) -> Result<Vec<u8>> {
    check_regular(file, id)?;
    let bytes = bounded_bytes(file, MAX_ENVELOPE)?;
    check_regular(file, id)?;
    if bytes.is_empty() || file.metadata().map_err(|_| Stale)?.len() != bytes.len() as u64 {
        return Err(Stale);
    }
    Ok(bytes)
}

fn load(owner: &SavedCustomize, deleting: bool, until: Instant) -> Result<Option<Record>> {
    current(owner, until)?;
    let dir = &owner.roots.handles.directories[0].file;
    let opened = if deleting {
        open_relative_for_delete(dir, SLOT, true)
    } else {
        ordinary_appearance_store::open_fixed(dir, SLOT, false)
    };
    let file = match opened {
        Ok(file) => file,
        Err(ProfileError::MissingEntry) => {
            current(owner, until)?;
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    let id = file_identity(&file)?;
    let bytes = envelope(&file, id)?;
    let revision = Sha256::digest(&bytes).into();
    let plain = decrypt(owner, bytes)?;
    current(owner, until)?;
    Ok(Some(Record { file, id, revision, plain }))
}

pub(super) fn read(
    owner: &SavedCustomize, until: Instant,
) -> Result<Option<([u8; 32], Zeroizing<Vec<u8>>)>> {
    let _guard = SERIAL.try_lock().map_err(|_| Stale)?;
    Ok(load(owner, false, until)?.map(|record| (record.revision, record.plain)))
}

fn recheck(record: &Record) -> Result<()> {
    let bytes = envelope(&record.file, record.id)?;
    if <[u8; 32]>::from(Sha256::digest(bytes)) != record.revision { return Err(Stale); }
    Ok(())
}

pub(super) fn replace(
    owner: &SavedCustomize, expected: Option<[u8; 32]>, plain: Option<&[u8]>, until: Instant,
) -> Result<()> {
    if expected.is_some() == plain.is_some() || plain.is_some_and(|bytes| bytes.len() > MAX_PLAIN) {
        return Err(Unsupported);
    }
    let _guard = SERIAL.try_lock().map_err(|_| Stale)?;
    let prior = load(owner, plain.is_none(), until)?;
    if prior.as_ref().map(|record| record.revision) != expected { return Err(Stale); }
    let Some(plain) = plain else {
        let old = prior.ok_or(Stale)?;
        recheck(&old)?;
        current(owner, until)?;
        mark_delete_on_close(&old.file).map_err(|_| Unknown)?;
        drop(old);
        return match load(owner, false, until) {
            Ok(None) => Ok(()),
            _ => Err(Unknown),
        };
    };

    let sealed = {
        let mut input = Zeroizing::new(Vec::with_capacity(DOMAIN.len() + 16 + plain.len()));
        input.extend_from_slice(DOMAIN);
        input.extend_from_slice(&binding(owner));
        input.extend_from_slice(plain);
        SecretProtector::windows().protect(PURPOSE, &input).map_err(|_| Unsupported)?
    };
    let bytes = sealed.envelope();
    if bytes.len() > MAX_ENVELOPE { return Err(Unsupported); }
    current(owner, until)?;
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| Unsupported)?;
    let name = format!(".discovery-native-{:032x}.tmp", u128::from_be_bytes(nonce));
    let dir = &owner.roots.handles.directories[0].file;
    let mut stage = nt_open_shared_inner(Some(dir), &name, true, true, Some(0), true)?;
    let prepared = (|| {
        let id = file_identity(&stage)?;
        check_regular(&stage, id)?;
        stage.write_all(bytes).and_then(|_| stage.sync_all()).map_err(|_| Stale)?;
        let stored = envelope(&stage, id)?;
        if stored != bytes || decrypt(owner, stored)?.as_slice() != plain { return Err(Stale); }
        current(owner, until)?;
        // A competing create cannot be overwritten, even after the previous
        // absence check. Only the reviewed delete operation can free the slot.
        fresh_controller::rename_new(&stage, SLOT).map_err(|_| Stale)?;
        Ok(id)
    })();
    let id = match prepared {
        Ok(id) => id,
        Err(error) => {
            mark_delete_on_close(&stage).map_err(|_| Unknown)?;
            return Err(error);
        }
    };
    drop(stage);
    let after = load(owner, false, until).map_err(|_| Unknown)?.ok_or(Unknown)?;
    if after.id != id || after.revision != <[u8; 32]>::from(Sha256::digest(bytes))
        || after.plain.as_slice() != plain
    {
        return Err(Unknown);
    }
    Ok(())
}
