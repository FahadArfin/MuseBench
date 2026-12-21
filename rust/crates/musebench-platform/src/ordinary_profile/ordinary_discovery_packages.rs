use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, time::Instant};

const MAX_BYTES: usize = 256 * 1024;
const MAX_ENTRIES: usize = 256;
const MAX_PACKAGES: usize = 32;

fn denied<T>() -> Result<T, ProfileError> {
    Err(ProfileError::IdentityChanged)
}

fn timely(deadline: Instant) -> Result<(), ProfileError> {
    if Instant::now() >= deadline { denied() } else { Ok(()) }
}

pub(super) fn safe_part(s: &str) -> bool {
    !s.is_empty() && s.len() <= 240 && !s.ends_with(['.', ' '])
        && !s.chars().any(|c| c.is_control() || r#"\/:"<>*?|"#.contains(c))
        && !matches!(s.split('.').next().unwrap_or("").to_ascii_uppercase().as_str(),
            "CON" | "AUX" | "PRN" | "NUL" | "CONIN$" | "CONOUT$" |
            "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9" |
            "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9")
}

fn directory(parent: &File, name: &str) -> Result<File, ProfileError> {
    if !safe_part(name) { return denied(); }
    let file = open_relative(parent, name, false, false)?;
    check_directory(&file)?;
    Ok(file)
}

// No write or delete sharing. Reading is relative to an already retained parent.
pub(super) fn regular(parent: &File, name: &str, limit: usize) -> Result<(File, Vec<u8>), ProfileError> {
    if !safe_part(name) { return denied(); }
    let file = nt_open_shared(Some(parent), name, false, true, Some(1))?;
    check_regular(&file, file_identity(&file)?)?;
    let size = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
    if size > limit as u64 { return denied(); }
    let mut bytes = vec![0; size as usize];
    let mut offset = 0;
    while offset < bytes.len() {
        let n = file.seek_read(&mut bytes[offset..], offset as u64).map_err(|_| ProfileError::IdentityChanged)?;
        if n == 0 { return denied(); }
        offset += n;
    }
    Ok((file, bytes))
}

fn children(parent: &File, limit: usize, deadline: Instant) -> Result<BTreeMap<String,bool>, ProfileError> {
    let path = normalized_path(parent, 1)?;
    let mut names = BTreeMap::new();
    for entry in std::fs::read_dir(path).map_err(|_| ProfileError::IdentityChanged)? {
        timely(deadline)?;
        let entry = entry.map_err(|_| ProfileError::IdentityChanged)?;
        let name = entry.file_name().into_string().map_err(|_| ProfileError::IdentityChanged)?;
        let kind = entry.file_type().map_err(|_| ProfileError::IdentityChanged)?;
        if names.len() >= limit || !safe_part(&name) || !(kind.is_dir() || kind.is_file())
            || names.insert(name, kind.is_dir()).is_some() { return denied(); }
    }
    Ok(names)
}

#[derive(Default)]
pub struct DiscoveryPackages {
    // Keep the inventory, cache ancestors and every opened file pinned until the
    // original worker publishes its result. Re-enumerate package directories then.
    retained: Vec<File>,
    regulars: Vec<(File, Identity)>,
    listings: Vec<(File, BTreeMap<String,bool>)>,
    entries: usize,
    bytes: usize,
}

impl DiscoveryPackages {
    fn walk(&mut self, parent: File, prefix: &str, records: &mut Vec<Value>, deadline: Instant) -> Result<(), ProfileError> {
        timely(deadline)?;
        let names = children(&parent, MAX_ENTRIES - self.entries, deadline)?;
        self.entries += names.len();
        for (component, is_dir) in &names {
            timely(deadline)?;
            let name = if prefix.is_empty() { component.clone() } else { format!("{prefix}/{component}") };
            if name.len() > 240 { return denied(); }
            if *is_dir {
                records.push(json!({"name":name,"kind":"directory"}));
                self.walk(directory(&parent,component)?, &name, records, deadline)?;
            } else {
                let (file, data) = regular(&parent, component, MAX_BYTES - self.bytes)?;
                self.bytes += data.len();
                records.push(json!({"name":name,"kind":"file","data":STANDARD.encode(data)}));
                let identity = file_identity(&file)?;
                self.regulars.push((file, identity));
            }
        }
        self.listings.push((parent, names));
        Ok(())
    }

    pub fn verify(&self, deadline: Instant) -> Result<(), ProfileError> {
        for (file, identity) in &self.regulars {
            timely(deadline)?;
            check_regular(file, *identity)?;
        }
        for (parent, names) in &self.listings {
            timely(deadline)?;
            if children(parent, names.len(), deadline)? != *names { return denied(); }
        }
        Ok(())
    }
}

impl OrdinarySourceRoots {
    pub(crate) fn discovery_packages(&self, deadline: Instant) -> Result<(Value, DiscoveryPackages), ProfileError> {
        self.revalidate()?;
        let mut lease = DiscoveryPackages::default();
        let profile = &self.handles.directories[3].file;
        let mut parent = profile;
        for name in [".local", "share", "muse", "plugins"] {
            let child = directory(parent, name)?;
            lease.retained.push(child);
            parent = lease.retained.last().unwrap();
        }
        let (inventory, bytes) = regular(parent, "installed.json", MAX_BYTES)?;
        let doc: Value = serde_json::from_slice(&bytes).map_err(|_| ProfileError::IdentityChanged)?;
        let plugins = doc["plugins"].as_object().ok_or(ProfileError::IdentityChanged)?;
        if plugins.is_empty() || plugins.len() > MAX_PACKAGES { return denied(); }
        let cache = directory(parent, "cache")?;
        let mut packages = BTreeMap::new();
        for record in plugins.values() {
            timely(deadline)?;
            let cache_path = record["cache_path"].as_str().ok_or(ProfileError::IdentityChanged)?;
            if packages.contains_key(cache_path) { continue; }
            let parts: Vec<_> = cache_path.split(['/', '\\']).collect();
            if parts.len() < 3 || parts.len() > 16 || parts[..2] != ["plugins","cache"]
                || cache_path.len() > 240 || !parts.iter().all(|p| safe_part(p)) { return denied(); }
            let mut current = directory(&cache, parts[2])?;
            for part in &parts[3..] {
                let child = directory(&current, part)?;
                lease.retained.push(current);
                current = child;
            }
            let mut records = Vec::new();
            lease.walk(current, "", &mut records, deadline)?;
            packages.insert(cache_path, records);
        }
        lease.retained.push(cache);
        let identity = file_identity(&inventory)?;
        lease.regulars.push((inventory, identity));
        lease.verify(deadline)?;
        self.revalidate()?;
        let value = json!({"inventoryRevision":format!("{:x}",Sha256::digest(bytes)),"packages":packages});
        Ok((value, lease))
    }
}
