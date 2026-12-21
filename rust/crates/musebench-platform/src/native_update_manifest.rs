//! Strict original-style experimental metadata review. This accepts a narrow
//! YAML subset and rejects other representations rather than guessing. It
//! establishes internal consistency only; it does not authenticate a feed.
use super::{Download, Identity, Rejected};
use serde::Deserialize;
use sha2::{Digest, Sha256};
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Native {
    schema_version: u8,
    purpose: String,
    candidate: Candidate,
    files: Vec<ManifestFile>,
    source: Inventory,
    dependencies: Dependencies,
    signing_policy: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestFile {
    path: String,
    bytes: u64,
    sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    files: Vec<ManifestFile>,
    fingerprint: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Dependencies {
    files: Vec<ManifestFile>,
    fingerprint: String,
    retained: Vec<Retained>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Retained {
    kind: String,
    version: String,
    files: Vec<String>,
    license_paths: Vec<String>,
    process_cost: String,
    resource_cost: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Candidate {
    version: String,
    commit: String,
    platform: String,
    arch: String,
    channel: String,
    app_id: String,
    source_fingerprint: String,
    artifact_fingerprint: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Release {
    version: String,
    commit: String,
    targets: Vec<Target>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    version: String,
    commit: String,
    platform: String,
    arch: String,
    files: Vec<Record>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    name: String,
    size: u64,
    sha256: String,
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn hex(s: &str, n: usize) -> bool {
    s.len() == n
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn inventory(files: &[ManifestFile]) -> Result<String, Rejected> {
    use std::collections::HashSet;
    if files.is_empty() || files.len() > 50_000 {
        return Err(Rejected);
    }
    let mut seen = HashSet::new();
    let mut previous = "";
    let mut rows = Vec::with_capacity(files.len());
    for f in files {
        let path = f.path.as_str();
        if path.is_empty()
            || path.len() > 2048
            || !path.is_ascii()
            || path.starts_with('/')
            || path <= previous
            || path
                .bytes()
                .any(|b| b < 32 || b == 127 || b == b'\\' || b == b':')
            || path.split('/').any(|p| {
                let q = p.to_ascii_lowercase();
                let base = q.split('.').next().unwrap_or("");
                p.is_empty()
                    || p == "."
                    || p == ".."
                    || p.ends_with('.')
                    || p.ends_with(' ')
                    || matches!(
                        base,
                        "con"
                            | "prn"
                            | "aux"
                            | "nul"
                            | "com1"
                            | "com2"
                            | "com3"
                            | "com4"
                            | "com5"
                            | "com6"
                            | "com7"
                            | "com8"
                            | "com9"
                            | "lpt1"
                            | "lpt2"
                            | "lpt3"
                            | "lpt4"
                            | "lpt5"
                            | "lpt6"
                            | "lpt7"
                            | "lpt8"
                            | "lpt9"
                    )
            })
            || !seen.insert(path.to_ascii_lowercase())
            || f.bytes > u32::MAX as u64
            || !hex(&f.sha256, 64)
        {
            return Err(Rejected);
        }
        previous = path;
        rows.push(format!("{}\0{}\0{}", path, f.bytes, f.sha256));
    }
    Ok(hash(rows.join("\n").as_bytes()))
}
fn validate_inventory(n: &Native) -> Result<(), Rejected> {
    use std::collections::{HashMap, HashSet};
    if inventory(&n.files)? != n.candidate.artifact_fingerprint
        || inventory(&n.source.files)? != n.candidate.source_fingerprint
        || inventory(&n.source.files)? != n.source.fingerprint
        || inventory(&n.dependencies.files)? != n.dependencies.fingerprint
    {
        return Err(Rejected);
    }
    let artifact: HashMap<_, _> = n.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let deps: HashMap<_, _> = n
        .dependencies
        .files
        .iter()
        .map(|f| (f.path.as_str(), f))
        .collect();
    for f in &n.dependencies.files {
        let a = artifact.get(f.path.as_str()).ok_or(Rejected)?;
        if a.bytes != f.bytes || a.sha256 != f.sha256 {
            return Err(Rejected);
        }
    }
    if n.dependencies.retained.len() != 3 {
        return Err(Rejected);
    }
    let mut kinds = HashSet::new();
    for r in &n.dependencies.retained {
        if !matches!(r.kind.as_str(), "node" | "webview" | "export")
            || !kinds.insert(r.kind.as_str())
            || r.version.is_empty()
            || r.version.len() > 120
            || r.process_cost != "included-in-full-feature-measurement"
            || r.resource_cost != "included-in-full-feature-measurement"
        {
            return Err(Rejected);
        }
        for paths in [&r.files, &r.license_paths] {
            if paths.is_empty() || paths.len() > 50_000 {
                return Err(Rejected);
            }
            let mut seen = HashSet::new();
            for path in paths {
                if !seen.insert(path) || deps.get(path.as_str()).is_none_or(|f| f.bytes == 0) {
                    return Err(Rejected);
                }
            }
        }
    }
    Ok(())
}
fn field<'a>(line: Option<&'a str>, prefix: &str) -> Result<&'a str, Rejected> {
    let v = line.ok_or(Rejected)?.strip_prefix(prefix).ok_or(Rejected)?;
    if v.is_empty() || v.trim() != v {
        return Err(Rejected);
    }
    Ok(v)
}
fn digest<'a>(
    lines: &mut impl Iterator<Item = &'a str>,
    prefix: &str,
    indent: &str,
) -> Result<String, Rejected> {
    let v = field(lines.next(), prefix)?;
    if v == ">-" {
        Ok(field(lines.next(), indent)?.to_owned())
    } else {
        Ok(v.to_owned())
    }
}
/// Consistency-only fixture review. It does not create feed or signer authority.
pub(super) fn review(
    current: &Identity,
    latest: &[u8],
    native: &[u8],
    release: &[u8],
) -> Result<Download, Rejected> {
    let (download, _) = inspect(latest, native, release)?;
    if download.candidate.numbers <= current.numbers { return Err(Rejected); }
    Ok(download)
}

pub(super) fn inspect(latest: &[u8], native: &[u8], release: &[u8]) -> Result<(Download, String), Rejected> {
    if latest.len() > 64 * 1024 || native.len() > 16 * 1024 * 1024 || release.len() > 128 * 1024 {
        return Err(Rejected);
    }
    let text = std::str::from_utf8(latest).map_err(|_| Rejected)?;
    if text.contains('\r') || !text.ends_with('\n') {
        return Err(Rejected);
    }
    let mut lines = text.lines();
    let version = field(lines.next(), "version: ")?;
    if lines.next() != Some("files:") {
        return Err(Rejected);
    }
    let installer = field(lines.next(), "  - url: ")?;
    let digest1 = digest(&mut lines, "    sha512: ", "      ")?;
    let size: u64 = field(lines.next(), "    size: ")?
        .parse()
        .map_err(|_| Rejected)?;
    let path = field(lines.next(), "path: ")?;
    let digest2 = digest(&mut lines, "sha512: ", "  ")?;
    // Original updater metadata may carry optional display fields. They are
    // hash-bound as raw bytes but never interpreted by this admission path.
    // Refuse block scalars or unknown fields rather than silently guessing YAML.
    let mut optional = std::collections::HashSet::new();
    for line in lines {
        let (key, value) = line.split_once(": ").ok_or(Rejected)?;
        if !matches!(key, "releaseDate" | "releaseName" | "releaseNotes")
            || !optional.insert(key)
            || value.is_empty()
            || value.len() > 16_000
            || matches!(value, "|" | "|-" | "|+" | ">" | ">-" | ">+")
            || value.bytes().any(|b| b < 32 || b == 127)
        {
            return Err(Rejected);
        }
    }
    if path != installer || digest1 != digest2 {
        return Err(Rejected);
    }
    let candidate = Identity::experimental(version)?;
    let root: Native = serde_json::from_slice(native).map_err(|_| Rejected)?;
    validate_inventory(&root)?;
    let n = &root.candidate;
    if root.schema_version != 1
        || root.purpose != "MuseBench native delivery"
        || !matches!(
            root.signing_policy.as_str(),
            "unsigned-declared" | "authenticode-required"
        )
        || n.version != version
        || n.platform != "win32"
        || n.arch != "x64"
        || n.channel != "experimental"
        || n.app_id != "local.musebench.native.experimental"
        || !hex(&n.commit, 40)
        || !hex(&n.source_fingerprint, 64)
        || !hex(&n.artifact_fingerprint, 64)
    {
        return Err(Rejected);
    }
    let r: Release = serde_json::from_slice(release).map_err(|_| Rejected)?;
    if r.version != version || r.commit != n.commit || r.targets.len() != 1 {
        return Err(Rejected);
    }
    let t = &r.targets[0];
    if t.version != r.version
        || t.commit != r.commit
        || t.platform != "win32"
        || t.arch != "x64"
        || t.files.len() != 3
    {
        return Err(Rejected);
    }
    let mut payload = None;
    let mut metadata = false;
    let mut native_ok = false;
    for row in &t.files {
        if !hex(&row.sha256, 64) {
            return Err(Rejected);
        }
        if row.name == installer {
            if payload.is_some() || row.size != size {
                return Err(Rejected);
            }
            payload = Some(row.sha256.as_str());
        } else if row.name == "latest.yml" {
            if metadata || row.size != latest.len() as u64 || row.sha256 != hash(latest) {
                return Err(Rejected);
            }
            metadata = true;
        } else if row.name == "native-manifest.json" {
            if native_ok || row.size != native.len() as u64 || row.sha256 != hash(native) {
                return Err(Rejected);
            }
            native_ok = true;
        } else {
            return Err(Rejected);
        }
    }
    if !metadata || !native_ok {
        return Err(Rejected);
    }
    let metadata = Download::metadata(
        &candidate,
        installer,
        size,
        payload.ok_or(Rejected)?,
        &digest1,
    )?;
    Ok((metadata, r.commit))
}
