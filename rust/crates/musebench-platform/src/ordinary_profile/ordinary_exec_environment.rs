use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

// Values exist only while the private revision is being computed. Keep this
// separate from the serializable snapshot, saved approvals and launch leases.
pub(in crate::ordinary_profile::native) struct Binding {
    entries: BTreeMap<String, Zeroizing<String>>,
    stamp: [u8; 32],
}

impl Binding {
    pub(in crate::ordinary_profile::native) fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(&key.to_ascii_uppercase()).map(|value| value.as_str())
    }

    pub(in crate::ordinary_profile::native) fn stamp(&self) -> [u8; 32] {
        self.stamp
    }
}

pub(in crate::ordinary_profile::native) fn binding(
    roots: &OrdinarySourceRoots,
) -> Result<Binding, ProfileError> {
    roots.revalidate()?;
    // This is the same directory and DOS spelling used by CliEnvironment::open.
    // A review must not create directories, read ambient variables or open a payer.
    let path = normalized_path(&roots.handles.directories[3].file, 0)?;
    let home = path.strip_prefix(r"\\?\").ok_or(ProfileError::InvalidRequest)?;
    let block = Zeroizing::new(
        crate::process::isolated_environment_for_home(Path::new(home))
            .map_err(|_| ProfileError::InvalidRequest)?,
    );
    let mut entries = BTreeMap::new();
    let stamp = inspect(&block, None, |name, units| {
        let value = String::from_utf16(units).map_err(|_| ProfileError::InvalidRequest)?;
        entries.insert(name.to_ascii_uppercase(), Zeroizing::new(value));
        Ok(())
    })?;
    roots.revalidate()?;
    Ok(Binding { entries, stamp })
}

// Match exact field names and order, including casing. Unknown fields, duplicate
// names (even case variants), interior empty records and trailing data fail closed.
// A future addition to the child block needs review here before it can be bound.
fn inspect(
    block: &[u16],
    provider: Option<&str>,
    mut collect: impl FnMut(&str, &[u16]) -> Result<(), ProfileError>,
) -> Result<[u8; 32], ProfileError> {
    if block.len() > 32767 || !block.ends_with(&[0, 0]) {
        return Err(ProfileError::IdentityChanged);
    }
    let mut rows = block[..block.len() - 2].split(|&unit| unit == 0);
    let mut hash = Sha256::new();
    for name in [
        "APPDATA", "COMSPEC", "HOME", "HOMEDRIVE", "HOMEPATH", "LOCALAPPDATA",
        "META_API_KEY", "OS", "PATH", "PATHEXT", "PROCESSOR_ARCHITECTURE",
        "SystemDrive", "SystemRoot", "TEMP", "TMP", "USERPROFILE", "windir",
        "XDG_CACHE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME",
    ] {
        if name == "META_API_KEY" && provider.is_none() {
            continue;
        }
        let row = rows.next().ok_or(ProfileError::IdentityChanged)?;
        // The fixed field names are ASCII. An '=' within a path is data.
        if row.get(name.len()) != Some(&(b'=' as u16))
            || !row[..name.len()].iter().copied().eq(name.encode_utf16())
        {
            return Err(ProfileError::IdentityChanged);
        }
        let value = &row[name.len() + 1..];
        if name == "META_API_KEY" {
            // Compare directly against the retained payer. Never copy, decode,
            // hash or pass the provider entry to the project revision builder.
            let expected = provider.ok_or(ProfileError::IdentityChanged)?;
            if !value.iter().copied().eq(expected.encode_utf16()) {
                return Err(ProfileError::IdentityChanged);
            }
            continue;
        }
        collect(name, value)?;
        for unit in row {
            hash.update(unit.to_le_bytes());
        }
        hash.update([0, 0]);
    }
    if rows.next().is_some() {
        return Err(ProfileError::IdentityChanged);
    }
    hash.update([0, 0]);
    Ok(hash.finalize().into())
}

impl ExecConfig {
    // The caller supplies the very buffer passed to CreateProcessW. Recomputing
    // a fresh environment here would miss changes to the final child block.
    pub(crate) fn revalidate_launch(&self, block: &[u16]) -> Result<(), ProfileError> {
        self.revalidate()?;
        let Some(expected) = self.hooks.as_ref().and_then(HookDocument::project_environment_stamp)
        else {
            return Ok(());
        };
        let actual = inspect(block, self.environment.provider_api_key(), |_, _| Ok(()))?;
        if actual != expected {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(())
    }
}
