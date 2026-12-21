use musebench_public_web::releases::ReleaseListing;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest { version: String, commit: String, targets: Vec<Target> }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target { version: String, commit: String, platform: String, arch: String, files: Vec<File> }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File { name: String, size: u64, sha256: String }

#[cfg(test)]
#[path = "ordinary_release_evidence_test.rs"]
mod tests;

pub(super) struct Published {
    pub version: String,
    pub notes: String,
    pub published_at: Option<String>,
    pub source_commit: Option<String>,
    pub windows: Vec<String>,
}

fn hex(value: &str, len: usize) -> bool {
    value.len() == len && value.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
pub(super) fn verify(list: ReleaseListing) -> Result<Published, ()> {
    let mut result = Published { version: list.version.clone(), notes:list.notes, published_at:list.published_at, source_commit: None, windows: Vec::new() };
    let Some(bytes) = list.release_manifest else { return Ok(result) };
    let reference = list.assets.iter().find(|a| a.name == "release-manifest.json").ok_or(())?;
    if bytes.len() as u64 != reference.size || reference.sha256.as_deref() != Some(&format!("{:x}", Sha256::digest(&bytes))) { return Err(()); }
    let doc: Manifest = serde_json::from_slice(&bytes).map_err(|_| ())?;
    if doc.version != list.version || !hex(&doc.commit, 40) || doc.targets.is_empty() || doc.targets.len() > 7 { return Err(()); }
    let mut unique = HashSet::new();
    let stable = format!("MuseBench-Setup-{}.exe", list.version);
    let experimental = format!("MuseBench-Native-Experimental-Setup-{}.exe", list.version);
    for target in &doc.targets {
        if target.version != doc.version || target.commit != doc.commit || !unique.insert((&target.platform, &target.arch))
            || target.files.is_empty() || target.files.len() > 256 { return Err(()); }
        if target.platform != "win32" || target.arch != "x64" { continue; }
        let mut seen = HashSet::new();
        for file in &target.files {
            if !seen.insert(&file.name) || !hex(&file.sha256,64) || file.size == 0 || file.name.is_empty() || file.name.len() > 181
                || !file.name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'.'|b'-'|b'_')) { return Err(()); }
            if ![stable.as_str(), experimental.as_str(), "latest.yml", "native-manifest.json"].contains(&file.name.as_str()) { continue; }
            let asset = list.assets.iter().find(|a| a.name == file.name).ok_or(())?;
            if file.size != asset.size || asset.sha256.as_ref().is_some_and(|digest| digest != &file.sha256) { return Err(()); }
            if file.name == stable || file.name == experimental {
                result.windows.push(format!("{} · {} bytes · SHA-256 {}", file.name, file.size, file.sha256));
            }
        }
        if !seen.iter().any(|n| n.as_str() == "latest.yml") || result.windows.is_empty() { return Err(()); }
        if seen.iter().any(|n| n.as_str() == experimental) && !seen.iter().any(|n| n.as_str() == "native-manifest.json") { return Err(()); }
    }
    result.source_commit = Some(doc.commit);
    Ok(result)
}
