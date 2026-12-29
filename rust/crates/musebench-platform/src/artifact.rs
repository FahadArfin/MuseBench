//! Validation is read-only and starts no process or UI. An unsigned manifest
//! provides integrity/identity consistency, not publisher authenticity.
use crate::profile::{required_data_dir, required_fixture_root, PilotProfile};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs::{self, File},
    io::Read,
    path::{Component, Path, PathBuf},
};

const PURPOSE: &str = "MuseBench disposable Rust migration portable package";
const GENERATED_BY: &str = "scripts/package-rust-pilot.mjs";
const BUILD_RECEIPT: &str = "provenance/rust-build.json";
const MAX_MANIFEST: u64 = 16 * 1024 * 1024;
const MAX_BUILD_RECEIPT: u64 = 48 * 1024 * 1024;
const MAX_RECORDS: usize = 50_000;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
const EXECUTABLE: &str = "MuseBenchPilot.exe";
const RUNTIME: &str = "runtime/node.exe";
const HELPER: &str = "native/bin/MuseBenchJob.exe";
const HELPER_RECEIPT: &str = "native/bin/MuseBenchJob.build.json";
const SPEECH_HELPER: &str = "native/bin/MuseBenchSpeech.exe";
const SPEECH_RECEIPT: &str = "native/bin/MuseBenchSpeech.build.json";
const SPEECH_EXE_SHA: &str = "ac0df9d1b9279a5d1de368c982a9feb966a96614bdfd11dcb01a6131e84ec903";
const SPEECH_RECEIPT_SHA: &str = "3d881c576c512b00f3a3e93473997859039686d839afa59954e93870c0040eac";
const SPEECH_SOURCE_SHA: &str = "8194c07da59c2614dbf4cbdab603b6c13e8555f74b5eba41cc2ebf797074b8b9";
const SPEECH_COMPILER_SHA: &str = "eca02e6b15cde93009a59a3d129d5a77fb5008f2e1cf62cf573b6737c747ecc3";
const SPEECH_ASSEMBLY_SHA: &str = "a5824a64a0e976fe257503c9c603e2bb04db47e42f99c2ea4ad8f44e3daefe38";
const WORKER: &str = "src/compat/rust-host.mjs";
const INTER_NOTICE: &str = "licenses/work-artboards/Inter-OFL-1.1.txt";
const INTER_LICENSE: &[u8] = include_bytes!("../../musebench-desktop/src/work_artboard_fonts/LICENSE");
const INTER_SOURCE: &str = "rust/crates/musebench-desktop/src/work_artboard_fonts/";

fn check_artboard_font_notice<'a>(
    sources: impl Iterator<Item = &'a FileRecord>,
    files: &BTreeMap<&str, &FileRecord>,
) -> Result<(), ArtifactError> {
    let material: BTreeMap<_, _> = sources
        .filter_map(|record| {
            record
                .path
                .strip_prefix(INTER_SOURCE)
                .map(|name| (name, record))
        })
        .collect();
    if material.is_empty() {
        return Ok(());
    }
    let original_sha = sha(INTER_LICENSE);
    let expected = [
        (
            "inter-latin-wght-normal.woff2",
            48256,
            "3100e775e8616cd2611beecfa23a4263d7037586789b43f035236a2e6fbd4c62",
        ),
        (
            "inter-latin-wght-italic.woff2",
            51832,
            "7291b5970da2237441273c03b424a504b70b18f09791473fab99687dcc314720",
        ),
        (
            "LICENSE",
            4477,
            "3b0a5fca3d17942cde889069889dedbbbd075e9b599968c82a95f4d944e9b345",
        ),
    ];
    if material.len() != expected.len()
        || expected.iter().any(|(name, len, hash)| {
            material
                .get(name)
                .is_none_or(|r| r.bytes != *len || r.sha256 != *hash)
        })
        || files.get(INTER_NOTICE).is_none_or(|notice| {
            notice.bytes != INTER_LICENSE.len() as u64 || notice.sha256 != original_sha
        })
    {
        return Err(reject(
            "licenses",
            "Work artboard font files and original Inter license must match",
        ));
    }
    Ok(())
}
const VALIDATOR: &str = "scripts/rust-pilot-artifact.mjs";
const NODE_SHA: &str = "33b1bc1a8aca11fd5a4f2699e51019c63c0af30cf437701d07af69be7706771b";
const NODE_LICENSE_SHA: &str = "1474fea5eff88dc92763acca3ca1f54b51fa153be1529eae74ace35957aea9ce";
const HELPER_SHA: &str = "2b834909ca0b829cd54fa6106ecc15a2cf5a4e4195dba7d1e92bf1a834b3eb8b";
const OWNED_BROKER_SOURCE_SHA: &str = "f82722ac46e83d7d4b41742ff448bed1e173e3ed16208f31468d3f85738ad435";
const HELPER_SOURCE_SHA: &str = "c19f6bf8d79477ca1c6f01c87a21fb10636e466587277b7df88b90ad83377f11";

mod native_only;
pub use native_only::{validate_native_only_if_present,ValidatedNativeOnlyPackage};

#[cfg(windows)]
mod image_proof;
#[cfg(windows)]
pub(crate) use image_proof::HeldImageProof;
#[cfg(all(windows, test))]
use image_proof::{HeldFileId, HeldImageKind};

struct TrustedIdentity<'a> {
    node: &'a str,
    node_license: &'a str,
    helper: &'a str,
    helper_source: &'a str,
}
const PILOT_IDENTITY: TrustedIdentity<'static> = TrustedIdentity {
    node: NODE_SHA,
    node_license: NODE_LICENSE_SHA,
    helper: HELPER_SHA,
    helper_source: HELPER_SOURCE_SHA,
};

#[derive(Debug)]
pub struct ArtifactError {
    pub stage: &'static str,
    pub message: String,
}
impl std::fmt::Display for ArtifactError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.stage, self.message)
    }
}
impl std::error::Error for ArtifactError {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileRecord {
    pub path: String,
    pub bytes: u64,
    pub sha256: String,
}

// The full receipt is still read and authenticated as an inventory file. Its
// upstream shader sources are evidence, but no validator decision reads them.
// Project the top-level and compiled-resource fields used below. Retain their
// selected values exactly as Value does, including unknown fields inside the
// executable and generated records which participate in whole-value equality.
struct BuildReceipt(serde_json::Value);
struct CompiledResources(serde_json::Value);

impl<'de> Deserialize<'de> for BuildReceipt {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = BuildReceipt;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("a build receipt object") }
            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut result = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    let value = if key == "compiledResources" {
                        map.next_value::<CompiledResources>()?.0
                    } else if matches!(key.as_str(), "schemaVersion" | "executable" | "files" | "sourceInputsStable") {
                        map.next_value::<serde_json::Value>()?
                    } else {
                        map.next_value::<serde::de::IgnoredAny>()?;
                        continue;
                    };
                    result.insert(key, value);
                }
                Ok(BuildReceipt(serde_json::Value::Object(result)))
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

impl<'de> Deserialize<'de> for CompiledResources {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = CompiledResources;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("compiled resource evidence") }
            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut result = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if matches!(key.as_str(), "schemaVersion" | "scope" | "generated") {
                        result.insert(key, map.next_value::<serde_json::Value>()?);
                    } else { map.next_value::<serde::de::IgnoredAny>()?; }
                }
                Ok(CompiledResources(serde_json::Value::Object(result)))
            }
            fn visit_seq<S: serde::de::SeqAccess<'de>>(self, seq: S) -> Result<Self::Value, S::Error> {
                serde_json::Value::deserialize(serde::de::value::SeqAccessDeserializer::new(seq)).map(CompiledResources)
            }
            fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> { Ok(CompiledResources(v.into())) }
            fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> { Ok(CompiledResources(v.into())) }
            fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> { Ok(CompiledResources(v.into())) }
            fn visit_f64<E: serde::de::Error>(self, v: f64) -> Result<Self::Value, E> { Ok(CompiledResources(serde_json::json!(v))) }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> { Ok(CompiledResources(v.into())) }
            fn visit_string<E: serde::de::Error>(self, v: String) -> Result<Self::Value, E> { Ok(CompiledResources(v.into())) }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> { Ok(CompiledResources(serde_json::Value::Null)) }
        }
        deserializer.deserialize_any(Visitor)
    }
}

#[cfg(any(windows, test))]
fn verification_readers(files: usize, available: usize) -> usize {
    // Standalone packages have a large executable and several hundred
    // notices. Let a second reader verify those while the first hashes
    // the executable. Keep small inventories on the calling thread.
    let limit = match files {
        0..128 => 1,
        128..512 => 2,
        _ => 4,
    };
    available.clamp(1, limit)
}

#[cfg(any(windows, test))]
fn verification_work_order(files: &[FileRecord]) -> Vec<usize> {
    let mut order: Vec<_> = (0..files.len()).collect();
    // Start large payloads first; subsequent work is claimed by the next free
    // bounded worker, including when small files cost more metadata than bytes.
    order.sort_unstable_by(|a, b| files[*b].bytes.cmp(&files[*a].bytes).then(a.cmp(b)));
    order
}

#[cfg(any(windows, test))]
fn restore_verification_order<T>(expected: usize, mut values: Vec<(usize, T)>) -> Option<Vec<T>> {
    values.sort_unstable_by_key(|(index, _)| *index);
    if values.len() != expected || values.iter().enumerate().any(|(index, (actual, _))| index != *actual) {
        return None;
    }
    Some(values.into_iter().map(|(_, value)| value).collect())
}

/// The compiler creates this source after the pre-build inventory. Admit only
/// the fixed GPUI shader output bound to this build and its packaged executable.
fn recorded_shader_output(build: &serde_json::Value, file: &FileRecord) -> bool {
    let Some(id) = file.path.strip_prefix("rust/target/release/build/gpui-pre-windows/")
        .and_then(|tail| tail.strip_suffix("/out/shaders_bytes.rs")) else { return false };
    if id.len() != 16 || !id.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
        return false;
    }
    let proof = &build["compiledResources"];
    let generated = &proof["generated"];
    let output = &generated["output"];
    let record = &output["record"];
    proof["schemaVersion"] == 2 && proof["scope"] == "rust-includes-fixed-gpui-shaders"
        && generated["schemaVersion"] == 2 && generated["scope"] == "local-gpui-0.3.11-release-shaders-final-exe"
        && generated["executable"] == build["executable"]
        && record["path"].as_str() == Some(file.path.as_str())
        && record["sha256"].as_str() == Some(file.sha256.as_str())
        && record["bytes"].as_u64() == Some(file.bytes)
        && generated["records"].as_array().is_some_and(|records| records.iter().filter(|r| *r == record).count() == 1)
        && output["text"].as_str().is_some_and(|s| !s.is_empty() && s.len() <= 2 * 1024 * 1024
            && s.len() as u64 == file.bytes && sha(s.as_bytes()) == file.sha256)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatedPackage {
    schema_version: u32,
    directory: PathBuf,
    manifest_sha256: String,
    artifact_fingerprint: String,
    source_fingerprint: String,
    dependency_fingerprint: String,
    executable_sha256: String,
    source_build_matches: bool,
    status: String,
    /// Windows read/no-write/no-delete handles retain this proof across use.
    /// Callers must keep the proof alive until owned children have exited.
    #[serde(skip)]
    _read_guards: Vec<File>,
    #[serde(skip)]
    measurement_files: Vec<FileRecord>,
    #[serde(skip)]
    owned_measurement_broker: bool,
    #[serde(skip)]
    speech_helper: Option<PathBuf>,
    #[serde(skip)]
    helper_guard_index: Option<usize>,
    #[serde(skip)]
    node_guard_index: Option<usize>,
    #[serde(skip)]
    worker_guard_index: Option<usize>,
    #[serde(skip)]
    packaged_marker: Option<PackagedBranchMarker>,
}
#[derive(Debug)]
struct PackagedBranchMarker;
struct InventoryGuards {
    files: Vec<File>,
    helper_guard_index: Option<usize>,
    node_guard_index: Option<usize>,
    worker_guard_index: Option<usize>,
}
impl ValidatedPackage {
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn measurement_manifest_sha256(&self) -> &str { &self.manifest_sha256 }
    pub fn measurement_source_fingerprint(&self) -> &str { &self.source_fingerprint }
    pub fn measurement_artifact_fingerprint(&self) -> &str { &self.artifact_fingerprint }
    pub fn measurement_executable_sha256(&self) -> &str { &self.executable_sha256 }
    /// Compare the sealed candidate's complete package inventory to the actual
    /// inventory already validated and pinned by this package owner.
    pub fn measurement_matches_inventory(&self, candidate: &[(String, String)]) -> bool {
        use std::collections::BTreeMap;
        let mut expected = BTreeMap::new();
        for file in &self.measurement_files { if expected.insert(file.path.clone(), file.sha256.clone()).is_some() { return false; } }
        if expected.insert("manifest.json".into(), self.manifest_sha256.clone()).is_some() { return false; }
        let mut actual = BTreeMap::new();
        for (path, hash) in candidate {
            let Ok(canonical) = std::fs::canonicalize(path) else { return false; };
            let Ok(relative) = canonical.strip_prefix(&self.directory) else { return false; };
            let Some(relative) = relative.to_str() else { return false; };
            let normalized = relative.replace('\\', "/");
            if actual.insert(normalized, hash.clone()).is_some() { return false; }
        }
        actual == expected
    }
}

/// Held inventory prerequisite for the fixed ordinary Code worker. It does not
/// grant launch, project access, authentication, or ordinary profile access.
/// The original package proof and all its held inventory guards remain owned.
#[derive(Debug)]
pub struct ValidatedOrdinaryCodeInputs {
    package: ValidatedPackage,
    worker_sha256: String,
}
impl ValidatedOrdinaryCodeInputs {
    pub fn directory(&self) -> &Path { self.package.directory() }
    pub fn manifest_sha256(&self) -> &str { &self.package.manifest_sha256 }
    pub fn worker_sha256(&self) -> &str { &self.worker_sha256 }
    /// The private Work entry and its source owners must be inventoried in this held package.
    pub fn has_work_rehome_inputs(&self)->bool {
        ["src/compat/native-work-rehome-worker.mjs","src/migration/detached-work-batch.mjs","src/migration/detached-legacy-work.mjs","src/migration/detached-creative-work.mjs","src/compat/native-work-raster.mjs","src/compat/ordinary-work-reader.mjs","src/work/index.mjs","runtime/node.exe","native/bin/MuseBenchJob.exe"].iter().all(|name|self.package.measurement_files.iter().any(|r|r.path==*name && hex_sha(&r.sha256)))
    }
    /// Fixed helper only while the original verified package inventory remains held.
    pub fn speech_helper(&self) -> Option<&Path> { self.package.speech_helper.as_deref() }
    /// This proves only that the fixed retained media runtime is present in the
    /// held package. It does not qualify codecs or grant a render job.
    pub fn has_retained_media_runtime(&self) -> bool {
        const FIXED: &[(&str, &str)] = &[
            ("electronPath", "node_modules/electron/dist/electron.exe"),
            ("helperPath", "native/bin/MuseBenchJob.exe"),
            ("entryPath", "electron/work-render-fixture-main.mjs"),
            ("ffmpegPath", "runtime/media/ffmpeg.exe"),
            ("ffprobePath", "runtime/media/ffprobe.exe"),
        ];
        let records = &self.package.measurement_files;
        let Some(config_record) = records.iter().find(|r| r.path == "native-runtime.json") else { return false; };
        if config_record.bytes > 16 * 1024 { return false; }
        let Ok(bytes) = fs::read(self.directory().join("native-runtime.json")) else { return false; };
        if bytes.len() as u64 != config_record.bytes || format!("{:x}", Sha256::digest(&bytes)) != config_record.sha256 { return false; }
        let Ok(config) = serde_json::from_slice::<serde_json::Value>(&bytes) else { return false; };
        let Some(object) = config.as_object() else { return false; };
        if object.len() != 12 || config["schemaVersion"] != 1 || config["mode"] != "sealed"
            || config["appId"] != "local.musebench.rust-pilot" || config["fixtureOnly"] != true
            || config["nodePath"] != "runtime/node.exe" || config["editorBundle"] != "dist-editor" { return false; }
        let Some(hashes) = config["runtimeHashes"].as_object() else { return false; };
        if hashes.len() != FIXED.len() { return false; }
        for &(key, relative) in FIXED {
            let Some(record) = records.iter().find(|r| r.path == relative) else { return false; };
            if config[key] != relative || hashes.get(key).and_then(|v| v.as_str()) != Some(record.sha256.as_str()) || !hex_sha(&record.sha256) { return false; }
        }
        ["runtime/node.exe", "dist-editor/index.html"].iter().all(|name| records.iter().any(|r| r.path == *name && hex_sha(&r.sha256)))
    }
    /// Transfer an already validated package, including its held file guards.
    pub fn from_package(package: ValidatedPackage) -> Result<Self, ArtifactError> {
        ordinary_code_inputs(package)
    }
}

/// Bind the ordinary source entry and its finite protocol/controller entry
/// closure to an independently pinned, fully inventoried existing payload.
/// This is not a launch proof; a real ordinary worker entry, package policy,
/// original Job/root identity and held profile/roots are separate requirements.
pub fn validate_ordinary_code_inputs(
    directory: &Path,
    expected_manifest_sha256: &str,
) -> Result<ValidatedOrdinaryCodeInputs, ArtifactError> {
    if !hex_sha(expected_manifest_sha256) {
        return Err(reject("identity", "ordinary input manifest hash required"));
    }
    let package = validate_package(directory, Some(expected_manifest_sha256))?;
    ordinary_code_inputs(package)
}

fn ordinary_code_inputs(package: ValidatedPackage) -> Result<ValidatedOrdinaryCodeInputs, ArtifactError> {
    if package.status != "candidate" || !package.source_build_matches {
        return Err(reject("build", "ordinary input requires source-matched candidate"));
    }
    const ORDINARY_INPUTS: &[&str] = &[
        "src/compat/native-code-host.mjs",
        "src/compat/native-ordinary-code-adapter.mjs",
        "src/compat/native-ordinary-code-channel.mjs",
        "src/compat/native-ordinary-code-worker.mjs",
        "src/compat/ordinary-draft-image-upload.mjs",
        "src/compat/native-file-transfer.mjs",
        "src/shared/native-ordinary-code-protocol.mjs",
        "src/controller/native-code-boundary.mjs",
        "src/controller/index.mjs",
        "src/compat/rust-code-projection.mjs",
        "src/compat/rust-host-adapter.mjs",
    ];
    let mut worker_sha256 = None;
    for &path in ORDINARY_INPUTS {
        let record = package.measurement_files.iter().find(|record| record.path == path)
            .ok_or_else(|| reject("inventory", format!("ordinary input missing: {path}")))?;
        if !hex_sha(&record.sha256) { return Err(reject("inventory", "invalid ordinary input hash")); }
        if path == "src/compat/native-ordinary-code-worker.mjs" { worker_sha256 = Some(record.sha256.clone()); }
    }
    Ok(ValidatedOrdinaryCodeInputs {
        package,
        worker_sha256: worker_sha256.ok_or_else(|| reject("inventory", "ordinary worker missing"))?,
    })
}

#[derive(Debug)]
pub enum LaunchValidation {
    Packaged(ValidatedPackage),
    ValidationOnly(ValidatedPackage),
    Development(PilotProfile),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Manifest {
    schema_version: u32,
    purpose: String,
    generated_by: String,
    status: String,
    entrypoints: Entrypoints,
    runtime: Runtime,
    source: Source,
    dependencies: Inventory,
    build_identity: BuildIdentity,
    #[serde(default)]
    owned_measurement_broker: Option<OwnedMeasurementBroker>,
    #[serde(default)]
    owned_speech_helper: Option<OwnedSpeechHelper>,
    artifact_fingerprint: String,
    files: Vec<FileRecord>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OwnedMeasurementBroker {
    kind: String,
    source_sha256: String,
    exe_sha256: String,
    receipt_sha256: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct OwnedSpeechHelper { kind:String, source_sha256:String, exe_sha256:String, receipt_sha256:String, compiler_sha256:String, assembly_sha256:String }
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entrypoints {
    executable: String,
    runtime: String,
    worker: String,
    job_helper: String,
    validator: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Runtime {
    version: String,
    source: String,
    archive_sha256: String,
    sha256: String,
    license_sha256: String,
    license_path: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    fingerprint: String,
    files: Vec<FileRecord>,
    rust_build_matches: bool,
    build_receipt: String,
}
#[derive(Deserialize)]
struct Inventory {
    fingerprint: String,
    files: Vec<FileRecord>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BuildIdentity {
    receipt_path: String,
    receipt_sha256: String,
}

fn reject(stage: &'static str, message: impl Into<String>) -> ArtifactError {
    ArtifactError {
        stage,
        message: message.into(),
    }
}
fn io(stage: &'static str, error: std::io::Error) -> ArtifactError {
    reject(stage, error.to_string())
}
fn hex_sha(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}
fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn js_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

fn safe_relative(name: &str) -> Result<(), ArtifactError> {
    if name.is_empty()
        || name.encode_utf16().count() > 2048
        || name.starts_with('/')
        || name
            .chars()
            .any(|c| c <= '\u{1f}' || c == '\u{7f}' || "\\:<>\"|?*".contains(c))
    {
        return Err(reject("path", "unsafe package path"));
    }
    for part in name.split('/') {
        let base = part
            .split('.')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let device = ["con", "prn", "aux", "nul"].contains(&base.as_str())
            || (base.len() == 4
                && (base.starts_with("com") || base.starts_with("lpt"))
                && matches!(base.as_bytes()[3], b'1'..=b'9'));
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with('.')
            || part.ends_with(' ')
            || device
        {
            return Err(reject("path", "unsafe Windows package component"));
        }
    }
    Ok(())
}

fn checked_path(path: &Path) -> Result<(), ArtifactError> {
    if !path.is_absolute() {
        return Err(reject("path", "absolute package path required"));
    }
    let mut current = PathBuf::new();
    for part in path.components() {
        if matches!(part, Component::ParentDir | Component::CurDir) {
            return Err(reject("path", "relative package traversal forbidden"));
        }
        current.push(part);
        if matches!(part, Component::Prefix(_)) {
            continue;
        }
        #[cfg(all(test, windows))]
        tests::ANCESTRY_METADATA_VISITS.with(|visits| visits.set(visits.get() + 1));
        let metadata = fs::symlink_metadata(&current).map_err(|e| io("path", e))?;
        #[cfg(windows)]
        let linked = {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let linked = metadata.file_type().is_symlink();
        if linked {
            return Err(reject(
                "path",
                "package links and reparse points are forbidden",
            ));
        }
    }
    Ok(())
}

fn read_guard(path: &Path, directory: bool) -> Result<File, ArtifactError> {
    checked_path(path)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // OPEN_REPARSE_POINT refuses final-link traversal even across the open.
        // Read sharing only denies write/delete while this proof is retained.
        options
            .share_mode(1)
            .custom_flags(0x0020_0000 | if directory { 0x0200_0000 } else { 0 });
    }
    let guard = options.open(path).map_err(|e| io("lease", e))?;
    let metadata = guard.metadata().map_err(|e| io("lease", e))?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(reject("lease", "linked package input"));
        }
    }
    if metadata.is_dir() != directory || (!directory && !metadata.is_file()) {
        return Err(reject("lease", "package input kind changed"));
    }
    checked_path(path)?;
    Ok(guard)
}

fn ancestor_guards(path: &Path) -> Result<Vec<File>, ArtifactError> {
    let mut current = PathBuf::new();
    let mut guards = vec![];
    for part in path.components() {
        current.push(part);
        if !matches!(part, Component::Prefix(_)) {
            guards.push(read_guard(&current, true)?);
        }
    }
    Ok(guards)
}

/// Authority to open descendants comes only from retained, checked ancestors.
/// A directory is registered only after its own immutable lease is acquired.
#[cfg(windows)]
struct RetainedInventory {
    root: PathBuf,
    directories: BTreeSet<String>,
    guards: Vec<File>,
    helper_guard_index: Option<usize>,
    node_guard_index: Option<usize>,
    worker_guard_index: Option<usize>,
}

#[cfg(windows)]
impl RetainedInventory {
    fn new(directory: &Path) -> Result<Self, ArtifactError> {
        checked_path(directory)?;
        let guards = ancestor_guards(directory)?;
        let root = fs::canonicalize(directory).map_err(|error| io("path", error))?;
        Ok(Self {
            root,
            directories: BTreeSet::from([String::new()]),
            guards,
            helper_guard_index: None,
            node_guard_index: None,
            worker_guard_index: None,
        })
    }

    fn open_child(&self, relative: &str, directory: bool) -> Result<(File, fs::Metadata), ArtifactError> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        safe_relative(relative)?;
        let parent = relative.rsplit_once('/').map_or("", |(parent, _)| parent);
        if !self.directories.contains(parent) {
            return Err(reject("lease", "package parent directory is not leased"));
        }
        // Every preceding component is already checked and held against
        // replacement. OPEN_REPARSE_POINT checks this final child across open;
        // share READ keeps the exact opened object immutable through its use.
        let guard = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .custom_flags(0x0020_0000 | if directory { 0x0200_0000 } else { 0 })
            .open(self.root.join(relative))
            .map_err(|error| io("lease", error))?;
        let metadata = guard.metadata().map_err(|error| io("lease", error))?;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(reject("lease", "linked package input"));
        }
        if metadata.is_dir() != directory || (!directory && !metadata.is_file()) {
            return Err(reject("lease", "package input kind changed"));
        }
        Ok((guard, metadata))
    }

    fn retain_directory(&mut self, relative: &str) -> Result<(), ArtifactError> {
        let (guard, _) = self.open_child(relative, true)?;
        self.guards.push(guard);
        self.directories.insert(relative.into());
        Ok(())
    }

    fn open_record(&self, relative: &str, expected_size: Option<u64>, buf: &mut [u8; 65_536]) -> Result<(FileRecord, File), ArtifactError> {
        let (input, metadata) = self.open_child(relative, false)?;
        Self::hash_held(relative, input, metadata, expected_size, buf)
    }

    fn hash_held(relative: &str, mut input: File, metadata: fs::Metadata, expected_size: Option<u64>, buf: &mut [u8]) -> Result<(FileRecord, File), ArtifactError> {
        let bytes = metadata.len();
        if bytes > MAX_SAFE_INTEGER || expected_size.is_some_and(|size| size != bytes) {
            return Err(reject("payload", format!("unexpected package file size: {relative}")));
        }
        let mut hash = Sha256::new();
        // The Windows handle denies concurrent writes and replacement. Read the
        // exact held length without an extra EOF syscall for each small file.
        let mut remaining = bytes;
        while remaining > 0 {
            let chunk = remaining.min(buf.len() as u64) as usize;
            let length = input.read(&mut buf[..chunk]).map_err(|error| io("payload", error))?;
            if length == 0 {
                return Err(reject("payload", "payload ended during hash"));
            }
            hash.update(&buf[..length]);
            remaining -= length as u64;
        }
        if input.metadata().map_err(|error| io("payload", error))?.len() != bytes {
            return Err(reject("payload", "payload changed during hash"));
        }
        Ok((FileRecord {
            path: relative.into(),
            bytes,
            sha256: format!("{:x}", hash.finalize()),
        }, input))
    }

    fn retain_file(&mut self, relative: &str, input: File) {
        if relative == HELPER {
            self.helper_guard_index = Some(self.guards.len());
        } else if relative == RUNTIME {
            self.node_guard_index = Some(self.guards.len());
        } else if relative == WORKER {
            self.worker_guard_index = Some(self.guards.len());
        }
        self.guards.push(input);
    }

    #[cfg(test)]
    fn file_record(&mut self, relative: &str) -> Result<FileRecord, ArtifactError> {
        let (record, file) = self.open_record(relative, None, &mut [0; 65_536])?;
        self.retain_file(relative, file);
        Ok(record)
    }

    fn verify_file(&self, record: &FileRecord, buf: &mut [u8; 65_536]) -> Result<File, ArtifactError> {
        let (actual, handle) = self.open_record(&record.path, Some(record.bytes), buf)?;
        if actual.bytes != record.bytes || actual.sha256 != record.sha256 {
            return Err(reject("payload", format!("package size/hash mismatch: {}", record.path)));
        }
        Ok(handle)
    }
    fn verify_files(&self, expected: &[FileRecord]) -> Result<Vec<File>, ArtifactError> {
        let mut buf = [0; 65_536];
        expected.iter().map(|record| self.verify_file(record, &mut buf)).collect()
    }

    fn retain_verified_files(&mut self, files: &[FileRecord]) -> Result<(), ArtifactError> {
        let threads = verification_readers(
            files.len(),
            std::thread::available_parallelism().map_or(1, usize::from),
        );
        let verified = if threads == 1 {
            self.verify_files(files)?
        } else {
            use std::sync::atomic::{AtomicUsize, Ordering};
            // Each parent directory is already held against replacement. Keep the
            // exact opened files alive across verification and adoption on this thread.
            let inventory: &Self = self;
            let order = verification_work_order(files);
            let next = AtomicUsize::new(0);
            std::thread::scope(|scope| -> Result<Vec<File>, ArtifactError> {
                let mut readers = Vec::with_capacity(threads);
                let mut failure = None;
                for _ in 0..threads {
                    let order = &order;
                    let next = &next;
                    match std::thread::Builder::new().spawn_scoped(scope, move || {
                        let mut handles = Vec::new();
                        let mut buf = [0; 65_536];
                        while let Some(&index) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                            handles.push((index, inventory.verify_file(&files[index], &mut buf)?));
                        }
                        Ok::<_, ArtifactError>(handles)
                    }) {
                        Ok(reader) => readers.push(reader),
                        Err(error) => { failure = Some(io("payload", error)); break; }
                    }
                }
                let mut handles = Vec::with_capacity(files.len());
                for reader in readers {
                    // Join every started reader even after an earlier failure or
                    // panic. No detached validation or partial authority escapes.
                    match reader.join() {
                        Ok(Ok(verified)) => handles.extend(verified),
                        Ok(Err(error)) => { failure.get_or_insert(error); }
                        Err(_) => { failure.get_or_insert_with(|| reject("payload", "package reader stopped")); }
                    }
                }
                if let Some(error) = failure { return Err(error); }
                restore_verification_order(files.len(), handles)
                    .ok_or_else(|| reject("payload", "package verification coverage mismatch"))
            })?
        };
        for (expected, file) in files.iter().zip(verified) {
            self.retain_file(&expected.path, file);
        }
        Ok(())
    }
    fn visit(
        &mut self,
        directory: &str,
        allowed: &BTreeSet<String>,
        actual: &mut Vec<String>,
        depth: usize,
    ) -> Result<(), ArtifactError> {
        if depth > 64 {
            return Err(reject("inventory", "package directory depth exceeds bound"));
        }
        if !self.directories.contains(directory) {
            return Err(reject("lease", "package parent directory is not leased"));
        }
        for entry in fs::read_dir(self.root.join(directory)).map_err(|e| io("inventory", e))? {
            let entry = entry.map_err(|e| io("inventory", e))?;
            let path = entry.path();
            let relative = path
                .strip_prefix(&self.root)
                .map_err(|_| reject("inventory", "escaped package root"))?
                .to_str()
                .ok_or_else(|| reject("path", "UTF-8 package name required"))?
                .replace('\\', "/");
            safe_relative(&relative)?;
            // Windows directory enumeration supplies the entry attributes. A
            // later checked, retained handle establishes each payload identity.
            let metadata = entry.metadata().map_err(|e| io("inventory", e))?;
            if metadata.is_dir() {
                if !allowed.contains(&relative) {
                    return Err(reject("inventory", "unexpected package directory"));
                }
                self.retain_directory(&relative)?;
                self.visit(&relative, allowed, actual, depth + 1)?;
            } else if metadata.is_file() {
                if relative != "manifest.json" {
                    actual.push(relative);
                }
                if actual.len() > MAX_RECORDS {
                    return Err(reject("inventory", "too many package entries"));
                }
            } else {
                return Err(reject("inventory", "unsupported filesystem entry"));
            }
        }
        Ok(())
    }

    fn check_listing(&mut self, files: &[FileRecord]) -> Result<(), ArtifactError> {
        let mut allowed = BTreeSet::new();
        for file in files {
            let mut parent = file.path.as_str();
            while let Some((next, _)) = parent.rsplit_once('/') {
                allowed.insert(next.to_owned());
                parent = next;
            }
        }
        let mut actual = Vec::new();
        self.visit("", &allowed, &mut actual, 0)?;
        actual.sort_by(|a, b| js_cmp(a, b));
        if actual.len() != files.len()
            || actual
                .iter()
                .zip(files)
                .any(|(name, file)| name != &file.path)
        {
            return Err(reject("inventory", "missing or unexpected payload"));
        }
        Ok(())
    }

    fn verify(mut self, files: &[FileRecord]) -> Result<InventoryGuards, ArtifactError> {
        // A root-level image needs no descendant directory leases. Start its
        // long read immediately, while this thread leases and verifies notices.
        // Both branches must finish before any authority can escape.
        if let Some((image, rest)) = files.split_first().filter(|(first, _)|
            first.path == EXECUTABLE && first.bytes >= 8 * 1024 * 1024
            && (128..512).contains(&files.len())
            && std::thread::available_parallelism().is_ok_and(|n| n.get() > 1))
        {
            let (input, metadata) = self.open_child(EXECUTABLE, false)?;
            std::thread::scope(|scope| -> Result<(), ArtifactError> {
                let reader = std::thread::Builder::new().spawn_scoped(scope, move || {
                    Self::hash_held(EXECUTABLE, input, metadata, Some(image.bytes), &mut vec![0; 512 * 1024])
                }).map_err(|e| io("payload", e))?;
                let others = self.check_listing(files).and_then(|_| self.verify_files(rest));
                let (actual, held) = reader.join()
                    .map_err(|_| reject("payload", "image reader stopped"))??;
                if actual.bytes != image.bytes || actual.sha256 != image.sha256 {
                    return Err(reject("payload", "package size/hash mismatch: MuseBenchPilot.exe"));
                }
                self.retain_file(EXECUTABLE, held);
                for (record, handle) in rest.iter().zip(others?) {
                    self.retain_file(&record.path, handle);
                }
                Ok(())
            })?;
        } else {
            self.check_listing(files)?;
            self.retain_verified_files(files)?;
        }
        Ok(InventoryGuards {
            files: self.guards,
            helper_guard_index: self.helper_guard_index,
            node_guard_index: self.node_guard_index,
            worker_guard_index: self.worker_guard_index,
        })
    }
}

fn records(files: &[FileRecord], artifact: bool) -> Result<(), ArtifactError> {
    if files.is_empty() || files.len() > MAX_RECORDS {
        return Err(reject("manifest", "invalid inventory length"));
    }
    let mut previous: Option<&str> = None;
    let mut seen = HashSet::new();
    for file in files {
        safe_relative(&file.path)?;
        if (artifact && file.path == "manifest.json")
            || file.bytes > MAX_SAFE_INTEGER
            || !hex_sha(&file.sha256)
            || previous
                .is_some_and(|previous| js_cmp(previous, &file.path) != std::cmp::Ordering::Less)
            || !seen.insert(file.path.to_lowercase())
        {
            return Err(reject(
                "manifest",
                "invalid inventory ordering, duplicate, size or hash",
            ));
        }
        previous = Some(&file.path);
    }
    Ok(())
}

pub fn inventory_fingerprint(files: &[FileRecord]) -> String {
    let mut hash = Sha256::new();
    for (index, file) in files.iter().enumerate() {
        if index > 0 { hash.update(b"\n"); }
        hash.update(file.path.as_bytes());
        hash.update(b"\0");
        hash.update(file.bytes.to_string().as_bytes());
        hash.update(b"\0");
        hash.update(file.sha256.as_bytes());
    }
    format!("{:x}", hash.finalize())
}

fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, ArtifactError> {
    checked_path(path)?;
    let mut input = File::open(path).map_err(|e| io("read", e))?;
    let metadata = input.metadata().map_err(|e| io("read", e))?;
    if !metadata.is_file() || metadata.len() > limit {
        return Err(reject("read", "bounded regular file required"));
    }
    let mut bytes = Vec::new();
    input
        .by_ref()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io("read", e))?;
    if bytes.len() as u64 > limit {
        return Err(reject("read", "file exceeds bound"));
    }
    checked_path(path)?;
    Ok(bytes)
}

fn file_record(path: &Path, relative: &str) -> Result<FileRecord, ArtifactError> {
    checked_path(path)?;
    let mut input = File::open(path).map_err(|e| io("payload", e))?;
    let metadata = input.metadata().map_err(|e| io("payload", e))?;
    if !metadata.is_file() || metadata.len() > MAX_SAFE_INTEGER {
        return Err(reject("payload", "regular payload required"));
    }
    let mut hash = Sha256::new();
    let mut buf = [0u8; 65_536];
    let mut bytes = 0u64;
    loop {
        let length = input.read(&mut buf).map_err(|e| io("payload", e))?;
        if length == 0 {
            break;
        }
        bytes += length as u64;
        hash.update(&buf[..length]);
    }
    checked_path(path)?;
    if bytes != metadata.len() {
        return Err(reject("payload", "payload changed during hash"));
    }
    Ok(FileRecord {
        path: relative.into(),
        bytes,
        sha256: format!("{:x}", hash.finalize()),
    })
}

/// Verify the complete filesystem inventory. This alone does not authorize
/// startup; validate_package also enforces manifest/runtime/build identities.
pub fn verify_inventory(directory: &Path, files: &[FileRecord]) -> Result<(), ArtifactError> {
    records(files, true)?;
    verify_inventory_impl(directory, files, false).map(|_| ())
}

fn verify_inventory_impl(
    directory: &Path,
    files: &[FileRecord],
    retain: bool,
) -> Result<InventoryGuards, ArtifactError> {
    checked_path(directory)?;
    if !directory.is_dir() {
        return Err(reject("inventory", "package directory required"));
    }
    #[cfg(windows)]
    if retain {
        return RetainedInventory::new(directory)?.verify(files);
    }
    let mut allowed_dirs = BTreeSet::new();
    for file in files {
        let mut parent = file.path.as_str();
        while let Some((next, _)) = parent.rsplit_once('/') {
            allowed_dirs.insert(next.to_owned());
            parent = next;
        }
    }
    let mut actual = Vec::new();
    let mut guards = Vec::new();
    fn visit(
        root: &Path,
        dir: &Path,
        allowed: &BTreeSet<String>,
        actual: &mut Vec<String>,
        depth: usize,
        guards: &mut Vec<File>,
        retain: bool,
    ) -> Result<(), ArtifactError> {
        if depth > 64 {
            return Err(reject("inventory", "package directory depth exceeds bound"));
        }
        for entry in fs::read_dir(dir).map_err(|e| io("inventory", e))? {
            let path = entry.map_err(|e| io("inventory", e))?.path();
            checked_path(&path)?;
            let relative = path
                .strip_prefix(root)
                .map_err(|_| reject("inventory", "escaped package root"))?
                .to_str()
                .ok_or_else(|| reject("path", "UTF-8 package name required"))?
                .replace('\\', "/");
            safe_relative(&relative)?;
            let metadata = fs::symlink_metadata(&path).map_err(|e| io("inventory", e))?;
            if metadata.is_dir() {
                if !allowed.contains(&relative) {
                    return Err(reject("inventory", "unexpected package directory"));
                }
                if retain {
                    guards.push(read_guard(&path, true)?);
                }
                visit(root, &path, allowed, actual, depth + 1, guards, retain)?;
            } else if metadata.is_file() {
                if relative != "manifest.json" {
                    actual.push(relative);
                }
                if actual.len() > MAX_RECORDS {
                    return Err(reject("inventory", "too many package entries"));
                }
            } else {
                return Err(reject("inventory", "unsupported filesystem entry"));
            }
        }
        Ok(())
    }
    visit(
        directory,
        directory,
        &allowed_dirs,
        &mut actual,
        0,
        &mut guards,
        retain,
    )?;
    actual.sort_by(|a, b| js_cmp(a, b));
    if actual.len() != files.len()
        || actual
            .iter()
            .zip(files)
            .any(|(name, file)| name != &file.path)
    {
        return Err(reject("inventory", "missing or unexpected payload"));
    }
    for expected in files {
        if retain {
            guards.push(read_guard(&directory.join(&expected.path), false)?);
        }
        let actual = file_record(&directory.join(&expected.path), &expected.path)?;
        if actual.bytes != expected.bytes || actual.sha256 != expected.sha256 {
            return Err(reject(
                "payload",
                format!("package size/hash mismatch: {}", expected.path),
            ));
        }
    }
    Ok(InventoryGuards {
        files: guards,
        helper_guard_index: None,
        node_guard_index: None,
        worker_guard_index: None,
    })
}

pub fn validate_package(
    directory: &Path,
    expected_manifest_sha256: Option<&str>,
) -> Result<ValidatedPackage, ArtifactError> {
    validate_package_identity(directory, expected_manifest_sha256, &PILOT_IDENTITY)
}

// The inventory must have been verified against the on-disk payload before
// comparing a receipt to these records. Receipt metadata alone grants no trust.
fn pinned_helper_matches(
    identity: &TrustedIdentity<'_>,
    binary_sha: &str,
    source_sha: Option<&str>,
    receipt: &serde_json::Value,
) -> bool {
    binary_sha == identity.helper
        && receipt["schemaVersion"] == 1
        && receipt["source"] == "native/windows-job.cs"
        && receipt["sourceSha256"] == identity.helper_source
        && receipt["exeSha256"] == identity.helper
        && source_sha == Some(identity.helper_source)
}

fn validate_package_identity(
    directory: &Path,
    expected_manifest_sha256: Option<&str>,
    identity: &TrustedIdentity<'_>,
) -> Result<ValidatedPackage, ArtifactError> {
    checked_path(directory)?;
    let mut read_guards = ancestor_guards(directory)?;
    let root = fs::canonicalize(directory).map_err(|e| io("path", e))?;
    read_guards.push(read_guard(&root.join("manifest.json"), false)?);
    let manifest_bytes = read_bounded(&root.join("manifest.json"), MAX_MANIFEST)?;
    let manifest_sha256 = sha(&manifest_bytes);
    if expected_manifest_sha256
        .is_some_and(|expected| !hex_sha(expected) || expected != manifest_sha256)
    {
        return Err(reject("identity", "manifest hash identity mismatch"));
    }
    let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|_| reject("manifest", "invalid package manifest"))?;
    if manifest.schema_version != 1
        || manifest.purpose != PURPOSE
        || manifest.generated_by != GENERATED_BY
        || !["preliminary", "candidate"].contains(&manifest.status.as_str())
    {
        return Err(reject("manifest", "not an owned generated pilot package"));
    }
    let entries = &manifest.entrypoints;
    if entries.executable != EXECUTABLE
        || entries.runtime != RUNTIME
        || entries.worker != WORKER
        || entries.job_helper != HELPER
        || entries.validator != VALIDATOR
    {
        return Err(reject("identity", "package entrypoint mismatch"));
    }
    let runtime = &manifest.runtime;
    if runtime.version != "22.14.0"
        || runtime.source != "https://nodejs.org/dist/v22.14.0/"
        || runtime.archive_sha256
            != "55b639295920b219bb2acbcfa00f90393a2789095b7323f79475c9f34795f217"
        || runtime.sha256 != identity.node
        || runtime.license_sha256 != identity.node_license
        || runtime.license_path != "runtime/LICENSE"
    {
        return Err(reject("identity", "exact Node runtime metadata mismatch"));
    }
    records(&manifest.files, true)?;
    records(&manifest.source.files, false)?;
    records(&manifest.dependencies.files, false)?;
    if inventory_fingerprint(&manifest.files) != manifest.artifact_fingerprint
        || inventory_fingerprint(&manifest.source.files) != manifest.source.fingerprint
        || inventory_fingerprint(&manifest.dependencies.files) != manifest.dependencies.fingerprint
    {
        return Err(reject("identity", "inventory fingerprint mismatch"));
    }
    if manifest.status == "candidate" && !manifest.source.rust_build_matches {
        return Err(reject("build", "candidate Rust build mismatch"));
    }
    let inventory = verify_inventory_impl(&root, &manifest.files, true)?;
    let helper_guard_index = inventory
        .helper_guard_index
        .map(|index| read_guards.len() + index);
    let node_guard_index = inventory
        .node_guard_index
        .map(|index| read_guards.len() + index);
    let worker_guard_index = inventory
        .worker_guard_index
        .map(|index| read_guards.len() + index);
    read_guards.extend(inventory.files);
    let files: BTreeMap<_, _> = manifest
        .files
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    let sources: BTreeMap<_, _> = manifest
        .source
        .files
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    let dependencies: BTreeMap<_, _> = manifest
        .dependencies
        .files
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect();
    check_artboard_font_notice(sources.values().copied(), &files)?;
    // Provenance claims for a path cannot disagree with the actual payload or
    // with another inventory's claim for the same built input.
    for record in manifest
        .source
        .files
        .iter()
        .chain(&manifest.dependencies.files)
    {
        if files
            .get(record.path.as_str())
            .is_some_and(|payload| payload.bytes != record.bytes || payload.sha256 != record.sha256)
        {
            return Err(reject(
                "build",
                "source/dependency record disagrees with payload",
            ));
        }
    }
    for (name, dependency) in &dependencies {
        if sources.get(name).is_some_and(|source| {
            source.bytes != dependency.bytes || source.sha256 != dependency.sha256
        }) {
            return Err(reject("build", "source/dependency identity mismatch"));
        }
    }
    for name in [
        EXECUTABLE,
        RUNTIME,
        WORKER,
        HELPER,
        HELPER_RECEIPT,
        VALIDATOR,
        "runtime/LICENSE",
        "LICENSE",
        "LICENSE-SCOPE.md",
        "package.json",
        BUILD_RECEIPT,
    ] {
        if !files.contains_key(name) {
            return Err(reject(
                "inventory",
                format!("missing required asset: {name}"),
            ));
        }
    }
    if !files
        .keys()
        .any(|name| name.starts_with("templates/tea-store/"))
    {
        return Err(reject("inventory", "missing required templates"));
    }
    for name in [
        "rust/Cargo.lock",
        "rust/Cargo.toml",
        "rust/rust-toolchain.toml",
        "package-lock.json",
    ] {
        if !dependencies.contains_key(name) {
            return Err(reject("build", "missing dependency identity"));
        }
    }
    if files[RUNTIME].sha256 != identity.node || files["runtime/LICENSE"].sha256 != identity.node_license {
        return Err(reject("identity", "pinned runtime or license hash mismatch"));
    }
    let helper_bytes = read_bounded(&root.join(HELPER_RECEIPT), 64 * 1024)?;
    let helper: serde_json::Value = serde_json::from_slice(&helper_bytes)
        .map_err(|_| reject("build", "invalid helper receipt"))?;
    let owned_measurement_broker = if let Some(marker) = &manifest.owned_measurement_broker {
        let compiler = helper["compiler"]["path"].as_str().unwrap_or("").replace('\\', "/").to_ascii_lowercase();
        if marker.kind != "owned-measurement-broker-v1"
            || marker.source_sha256 != OWNED_BROKER_SOURCE_SHA
            || !hex_sha(&marker.exe_sha256) || !hex_sha(&marker.receipt_sha256)
            || marker.exe_sha256 != files[HELPER].sha256
            || marker.receipt_sha256 != files[HELPER_RECEIPT].sha256
            || marker.receipt_sha256 != sha(&helper_bytes)
            || helper["schemaVersion"] != 1 || helper["purpose"] != "current-owned-broker-fixture"
            || helper["source"] != "native/windows-job.cs"
            || helper["sourceSha256"] != marker.source_sha256 || helper["exeSha256"] != marker.exe_sha256
            || !compiler.ends_with("/microsoft.net/framework64/v4.0.30319/csc.exe")
            || !helper["compiler"]["sha256"].as_str().is_some_and(hex_sha)
            || sources.get("native/windows-job-owned-broker.cs").is_none_or(|v| v.sha256 != marker.source_sha256)
        { return Err(reject("build", "owned measurement broker proof mismatch")); }
        true
    } else {
        if !pinned_helper_matches(
            identity,
            &files[HELPER].sha256,
            sources.get("native/windows-job.cs").map(|v| v.sha256.as_str()),
            &helper,
        ) {
            return Err(reject("build", "pinned native helper build identity mismatch"));
        }
        false
    };
    if manifest.build_identity.receipt_path != BUILD_RECEIPT
        || manifest.build_identity.receipt_sha256 != files[BUILD_RECEIPT].sha256
    {
        return Err(reject("build", "Rust build receipt identity mismatch"));
    }
    safe_relative(&manifest.source.build_receipt)?;
    if sources
        .get(manifest.source.build_receipt.as_str())
        .is_none_or(|file| {
            file.sha256 != files[BUILD_RECEIPT].sha256 || file.bytes != files[BUILD_RECEIPT].bytes
        })
    {
        return Err(reject("build", "source build receipt identity mismatch"));
    }
    let BuildReceipt(build) =
        serde_json::from_slice(&read_bounded(&root.join(BUILD_RECEIPT), MAX_BUILD_RECEIPT)?)
            .map_err(|_| reject("build", "invalid Rust build receipt"))?;
    if build["schemaVersion"] != 1
        || build["executable"]["path"] != "rust/target/release/MuseBenchPilot.exe"
    {
        return Err(reject(
            "build",
            "invalid Rust build receipt schema or executable path",
        ));
    }
    if manifest.source.rust_build_matches
        && (build["executable"]["sha256"] != files[EXECUTABLE].sha256
            || build["executable"]["bytes"].as_u64() != Some(files[EXECUTABLE].bytes)
            || build["sourceInputsStable"] != true)
    {
        return Err(reject("build", "Rust executable/build receipt mismatch"));
    }
    let build_files = build["files"]
        .as_array()
        .filter(|files| !files.is_empty() && files.len() <= MAX_RECORDS)
        .ok_or_else(|| reject("build", "missing bounded Rust source inventory"))?;
    let mut seen = HashSet::new();
    let mut build_inputs = BTreeMap::new();
    for record in build_files {
        let name = record["path"]
            .as_str()
            .ok_or_else(|| reject("build", "invalid Rust source input"))?;
        safe_relative(name)?;
        let hash = record["sha256"]
            .as_str()
            .filter(|hash| hex_sha(hash))
            .ok_or_else(|| reject("build", "invalid Rust source hash"))?;
        let bytes = match record.get("bytes") {
            None => None,
            Some(value) => Some(
                value
                    .as_u64()
                    .filter(|bytes| *bytes <= MAX_SAFE_INTEGER)
                    .ok_or_else(|| reject("build", "invalid Rust source byte count"))?,
            ),
        };
        if !seen.insert(name.to_lowercase())
            || (manifest.source.rust_build_matches
                && sources
                    .get(format!("rust/{name}").as_str())
                    .is_none_or(|file| {
                        file.sha256 != hash || bytes.is_some_and(|bytes| file.bytes != bytes)
                    }))
        {
            return Err(reject("build", "Rust source/build receipt mismatch"));
        }
        build_inputs.insert(name, (hash, bytes));
    }
    if manifest.source.rust_build_matches {
        // Dependency membership alone is not build evidence. All claimed Rust
        // dependency inputs (including the three mandatory root inputs above)
        // must occur in both the source set and the exact build receipt.
        // package-lock.json remains a separate JavaScript dependency input.
        for (name, dependency) in &dependencies {
            if let Some(input) = name.strip_prefix("rust/") {
                let source = sources.get(name).ok_or_else(|| {
                    reject("build", "Rust dependency missing from source inventory")
                })?;
                let (hash, bytes) = build_inputs
                    .get(input)
                    .ok_or_else(|| reject("build", "Rust dependency missing from build receipt"))?;
                if source.sha256 != dependency.sha256
                    || source.bytes != dependency.bytes
                    || *hash != source.sha256
                    || bytes.is_some_and(|bytes| source.bytes != bytes)
                {
                    return Err(reject(
                        "build",
                        "Rust dependency/source/build identity mismatch",
                    ));
                }
            }
        }
    }
    if manifest.source.rust_build_matches
        && sources.values().any(|file| {
            file.path.strip_prefix("rust/").is_some_and(|name|
                (name.ends_with(".rs") || name.ends_with(".toml") || name == "Cargo.lock")
                    && !seen.contains(&name.to_lowercase()) && !recorded_shader_output(&build, file))
        })
    {
        return Err(reject("build", "unrecorded matched Rust source"));
    }
    // Inventory has already been hashed and its exact files held on Windows.
    let speech_helper = if let Some(marker) = &manifest.owned_speech_helper {
        let speech = files.get(SPEECH_HELPER).ok_or_else(|| reject("speech", "fixed helper missing"))?;
        let record = files.get(SPEECH_RECEIPT).ok_or_else(|| reject("speech", "fixed receipt missing"))?;
        if marker.kind != "owned-speech-helper-v1" || marker.source_sha256 != SPEECH_SOURCE_SHA
            || marker.compiler_sha256 != SPEECH_COMPILER_SHA || marker.assembly_sha256 != SPEECH_ASSEMBLY_SHA
            || marker.exe_sha256 != SPEECH_EXE_SHA || marker.receipt_sha256 != SPEECH_RECEIPT_SHA
            || speech.sha256 != marker.exe_sha256 || record.sha256 != marker.receipt_sha256
            || sources.get("native/windows-speech.cs").is_none_or(|v| v.sha256 != SPEECH_SOURCE_SHA) {
            return Err(reject("speech", "fixed speech inventory mismatch"));
        }
        let bytes=read_bounded(&root.join(SPEECH_RECEIPT), 65536)?;
        if sha(&bytes) != marker.receipt_sha256 { return Err(reject("speech", "speech receipt hash mismatch")); }
        let value:serde_json::Value=serde_json::from_slice(&bytes).map_err(|_| reject("speech", "invalid speech receipt"))?;
        if value["schemaVersion"] != 1 || value["purpose"] != "current-owned-speech-fixture"
            || value["source"] != "native/windows-speech.cs" || value["sourceSha256"] != marker.source_sha256
            || value["exeSha256"] != marker.exe_sha256 || value["compiler"]["sha256"] != SPEECH_COMPILER_SHA
            || value["assembly"]["sha256"] != SPEECH_ASSEMBLY_SHA {
            return Err(reject("speech", "speech receipt mismatch"));
        }
        if cfg!(windows) { Some(root.join(SPEECH_HELPER)) } else { None }
    } else { None };
    Ok(ValidatedPackage {
        schema_version: 1,
        directory: root,
        manifest_sha256,
        artifact_fingerprint: manifest.artifact_fingerprint,
        source_fingerprint: manifest.source.fingerprint,
        dependency_fingerprint: manifest.dependencies.fingerprint,
        executable_sha256: files[EXECUTABLE].sha256.clone(),
        source_build_matches: manifest.source.rust_build_matches,
        status: manifest.status,
        measurement_files: manifest.files.clone(),
        owned_measurement_broker,
        speech_helper,
        _read_guards: read_guards,
        helper_guard_index,
        node_guard_index,
        worker_guard_index,
        packaged_marker: None,
    })
}

pub fn validate_launch(
    executable: &Path,
    args: &[String],
) -> Result<LaunchValidation, ArtifactError> {
    validate_launch_identity(executable, args, &PILOT_IDENTITY)
}

fn validate_launch_identity(
    executable: &Path,
    args: &[String],
    identity: &TrustedIdentity<'_>,
) -> Result<LaunchValidation, ArtifactError> {
    checked_path(executable)?;
    if !executable.is_file()
        || executable.file_name().and_then(|name| name.to_str()) != Some(EXECUTABLE)
    {
        return Err(reject("startup", "pilot executable identity required"));
    }
    let development = args
        .iter()
        .filter(|arg| arg.as_str() == "--allow-fixture-development")
        .count();
    let inspect = args
        .iter()
        .filter(|arg| arg.as_str() == "--validate-package")
        .count();
    let hash_positions: Vec<_> = args
        .iter()
        .enumerate()
        .filter(|(_, arg)| arg.as_str() == "--expected-manifest-sha256")
        .map(|(i, _)| i)
        .collect();
    if development > 1 || inspect > 1 || hash_positions.len() > 1 {
        return Err(reject("startup", "duplicate startup validation flag"));
    }
    let expected = hash_positions
        .first()
        .map(|index| {
            args.get(index + 1)
                .filter(|hash| hex_sha(hash))
                .map(String::as_str)
                .ok_or_else(|| reject("startup", "expected manifest SHA256 requires lowercase hex"))
        })
        .transpose()?;
    let directory = executable
        .parent()
        .ok_or_else(|| reject("startup", "executable parent required"))?;
    let manifest_exists = match fs::symlink_metadata(directory.join("manifest.json")) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(io("startup", error)),
    };
    if development == 1 {
        if manifest_exists || inspect == 1 || expected.is_some() {
            return Err(reject(
                "startup",
                "package validation cannot downgrade to development",
            ));
        }
        let root =
            required_fixture_root(args).map_err(|error| reject("fixture", error.to_string()))?;
        let data = required_data_dir(args).map_err(|error| reject("fixture", error.to_string()))?;
        return PilotProfile::open(&root, &data)
            .map(LaunchValidation::Development)
            .map_err(|error| reject("fixture", error.to_string()));
    }
    let mut package = validate_package_identity(directory, expected, identity)?;
    let canonical_exe = fs::canonicalize(executable).map_err(|error| io("startup", error))?;
    if canonical_exe != package.directory.join(EXECUTABLE) {
        return Err(reject(
            "startup",
            "startup executable escaped validated package",
        ));
    }
    if inspect == 1 {
        return Ok(LaunchValidation::ValidationOnly(package));
    }
    if package.status != "candidate" {
        return Err(reject(
            "startup",
            "preliminary package may be inspected but cannot launch",
        ));
    }
    package.packaged_marker = Some(PackagedBranchMarker);
    Ok(LaunchValidation::Packaged(package))
}

// Private Windows branch authority. Owning it retains the original validation
// guards; it does not itself authenticate a launched image or enable a route.
#[cfg(windows)]
pub(crate) struct PackagedAuthority {
    package: std::sync::Arc<ValidatedPackage>,
}
#[cfg(windows)]
impl PackagedAuthority {
    pub(crate) fn package(&self) -> &std::sync::Arc<ValidatedPackage> {
        &self.package
    }
    pub(crate) fn held_node_handle(&self) -> Option<usize> {
        use std::os::windows::io::AsRawHandle;
        Some(
            self.package
                ._read_guards
                .get(self.package.node_guard_index?)?
                .as_raw_handle() as usize,
        )
    }
    pub(crate) fn held_worker_handle(&self) -> Option<usize> {
        use std::os::windows::io::AsRawHandle;
        Some(
            self.package
                ._read_guards
                .get(self.package.worker_guard_index?)?
                .as_raw_handle() as usize,
        )
    }
    pub(crate) fn held_helper_identity(&self) -> Option<(u32, u64)> {
        use std::{ffi::c_void, os::windows::io::AsRawHandle};
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFileInformationByHandle(handle: *mut c_void, info: *mut u32) -> i32;
        }
        let file = self
            .package
            ._read_guards
            .get(self.package.helper_guard_index?)?;
        let mut info = [0u32; 13];
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
            return None;
        }
        Some((info[7], ((info[11] as u64) << 32) | info[12] as u64))
    }
    pub(crate) fn held_helper_handle(&self) -> Option<usize> {
        use std::os::windows::io::AsRawHandle;
        Some(
            self.package
                ._read_guards
                .get(self.package.helper_guard_index?)?
                .as_raw_handle() as usize,
        )
    }
}
#[cfg(windows)]
pub(crate) fn mint_packaged_authority(value: LaunchValidation) -> Result<PackagedAuthority, ()> {
    let mut package = match value {
        LaunchValidation::Packaged(package) => package,
        _ => return Err(()),
    };
    if package.packaged_marker.take().is_none()
        || package
            .helper_guard_index
            .and_then(|index| package._read_guards.get(index))
            .is_none()
        || package
            .node_guard_index
            .and_then(|index| package._read_guards.get(index))
            .is_none()
        || package
            .worker_guard_index
            .and_then(|index| package._read_guards.get(index))
            .is_none()
    {
        return Err(());
    }
    Ok(PackagedAuthority {
        package: std::sync::Arc::new(package),
    })
}
#[cfg(windows)]
pub(crate) fn mint_packaged_measurement_authority(value: LaunchValidation) -> Result<PackagedAuthority, ()> {
    if !matches!(&value, LaunchValidation::Packaged(package) if package.owned_measurement_broker) { return Err(()); }
    mint_packaged_authority(value)
}
#[cfg(all(test, windows))]
pub(crate) fn test_mark_measurement_fixture(value: &mut LaunchValidation) {
    if let LaunchValidation::Packaged(package) = value { package.owned_measurement_broker = true; }
}
#[cfg(all(test, windows))]
pub(crate) type TestPackagedAuthority = PackagedAuthority;
#[cfg(all(test, windows))]
pub(crate) fn test_mint_packaged_authority(
    value: LaunchValidation,
) -> Result<TestPackagedAuthority, ()> {
    mint_packaged_authority(value)
}
#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn validation_queue_starts_giants_first_and_covers_every_original_record() {
        let mut files:Vec<_>=(0..512).map(|i|FileRecord {path:format!("file-{i}"),bytes:1,sha256:String::new()}).collect();
        for (index,bytes) in [(508,250_000_000),(509,222_000_000),(510,222_000_000),(511,83_000_000)] {files[index].bytes=bytes;}
        let order=verification_work_order(&files);
        assert_eq!(&order[..4],&[508,509,510,511]);
        let mut covered=order.clone();covered.sort_unstable();assert_eq!(covered,(0..files.len()).collect::<Vec<_>>());
        let old_max=files.chunks(files.len().div_ceil(4)).map(|chunk|chunk.iter().map(|file|file.bytes).sum::<u64>()).max().unwrap();
        // Byte-cost scheduling model only; this does not claim measured I/O time.
        let mut lanes=[0u64;4];for index in order {let lane=(0..4).min_by_key(|lane|lanes[*lane]).unwrap();lanes[lane]+=files[index].bytes;}
        assert!(*lanes.iter().max().unwrap()<old_max/2);
        files[0].bytes=u64::MAX;assert_eq!(verification_work_order(&files)[0],0);
        for file in &mut files {file.bytes=0;}
        assert_eq!(verification_work_order(&files),(0..files.len()).collect::<Vec<_>>());
        assert!(verification_work_order(&[]).is_empty());
    }
    #[test]
    fn standalone_inventory_overlaps_executable_and_notice_verification() {
        assert_eq!(verification_readers(127, 8), 1);
        assert_eq!(verification_readers(128, 8), 2);
        assert_eq!(verification_readers(399, 1), 1);
        assert_eq!(verification_readers(399, 8), 2);
        assert_eq!(verification_readers(512, 8), 4);
    }
    #[test]
    fn validation_results_restore_original_owned_values_and_reject_gaps_or_duplicates() {
        let a=Box::new(10);let b=Box::new(20);let c=Box::new(30);
        let identities=[&*a as *const i32,&*b as *const i32,&*c as *const i32];
        let restored=restore_verification_order(3,vec![(2,c),(0,a),(1,b)]).unwrap();
        assert_eq!(restored.iter().map(|value|&**value as *const i32).collect::<Vec<_>>(),identities);
        assert!(restore_verification_order(3,vec![(0,10),(1,20)]).is_none());
        assert!(restore_verification_order(3,vec![(0,10),(0,20),(2,30)]).is_none());
        assert!(restore_verification_order(3,vec![(0,10),(1,20),(3,30)]).is_none());
        assert_eq!(restore_verification_order::<i32>(0,vec![]),Some(vec![]));
    }
    #[test]
    #[cfg(windows)]
    fn retained_startup_image_requires_exact_bytes_and_complete_listing() {
        let package = Package::new();
        let root = package.root.join("standalone");
        let write = |name: &str, bytes: &[u8]| {
            let mut record = package.write(&format!("standalone/{name}"), bytes);
            record.path = name.to_owned();
            record
        };
        let mut files = vec![write(EXECUTABLE, &vec![42; 8 * 1024 * 1024])];
        for n in 0..128 {
            files.push(write(&format!("notices/case-{n}"), b"notice"));
        }
        files.sort_by(|a, b| js_cmp(&a.path, &b.path));
        assert_eq!(files[0].path, EXECUTABLE);
        let verify = || RetainedInventory::new(&root).unwrap().verify(&files);
        let held = verify().unwrap();
        assert!(fs::OpenOptions::new().write(true).open(root.join(EXECUTABLE)).is_err());
        drop(held);
        let extra = root.join("unexpected");
        fs::write(&extra, b"extra").unwrap();
        assert_eq!(verify().err().unwrap().stage, "inventory");
        fs::remove_file(extra).unwrap();
        fs::write(root.join(EXECUTABLE), vec![43; 8 * 1024 * 1024]).unwrap();
        assert_eq!(verify().err().unwrap().stage, "payload");
    }
    #[test]
    #[cfg(windows)]
    fn retained_parallel_inventory_preserves_handle_order_and_rejects_changed_payload() {
        use std::io::{Seek, SeekFrom};
        let package=Package::new();
        let mut files:Vec<FileRecord>=serde_json::from_value(package.manifest["files"].clone()).unwrap();
        for index in 0..512 {
            let bytes=vec![index as u8;if index==511 {1024*1024} else {index}];
            files.push(package.write(&format!("fixtures/parallel/item-{index:03}"),&bytes));
        }
        files.sort_by(|a,b|js_cmp(&a.path,&b.path));
        let proof=RetainedInventory::new(&package.root).unwrap().verify(&files).unwrap();
        let offset=proof.files.len()-files.len();
        for (expected,handle) in files.iter().zip(&proof.files[offset..]) {
            let mut input=handle.try_clone().unwrap();input.seek(SeekFrom::Start(0)).unwrap();
            let mut bytes=Vec::new();input.read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes.len() as u64,expected.bytes);assert_eq!(sha(&bytes),expected.sha256);
        }
        assert!(fs::OpenOptions::new().write(true).open(package.root.join("fixtures/parallel/item-000")).is_err());
        drop(proof);
        fs::write(package.root.join("fixtures/parallel/item-000"),b"changed").unwrap();
        let error=RetainedInventory::new(&package.root).unwrap().verify(&files).err().expect("changed payload must fail");
        assert_eq!(error.stage,"payload");
        fs::write(package.root.join("fixtures/parallel/item-000"),b"").unwrap();
        fs::write(package.root.join("fixtures/parallel/item-001"),[42]).unwrap();
        let error=RetainedInventory::new(&package.root).unwrap().verify(&files).err().expect("equal-length changed payload must fail");
        assert_eq!(error.stage,"payload");
    }

    #[test]
    fn forged_measurement_marker_with_normal_helper_is_rejected() {
        let mut package = Package::new();
        package.manifest["ownedMeasurementBroker"] = json!({
            "kind":"owned-measurement-broker-v1", "sourceSha256":OWNED_BROKER_SOURCE_SHA,
            "exeSha256":package.helper, "receiptSha256":"0".repeat(64)
        });
        assert!(package.validate().is_err());
    }
    #[test]
    #[cfg(windows)]
    fn owned_broker_receipt_is_independent_of_optional_speech_helper() {
        let mut package = Package::new();
        let receipt = json!({"schemaVersion":1,"purpose":"current-owned-broker-fixture",
            "source":"native/windows-job.cs","sourceSha256":OWNED_BROKER_SOURCE_SHA,
            "exeSha256":sha(b"synthetic owned broker"),
            "compiler":{"path":"C:/Windows/Microsoft.NET/Framework64/v4.0.30319/csc.exe","sha256":"a".repeat(64)}});
        package.replace_helper(b"synthetic owned broker", b"synthetic broker source", &receipt);
        let sources = package.manifest["source"]["files"].as_array_mut().unwrap();
        sources.push(json!({"path":"native/windows-job-owned-broker.cs","bytes":22,"sha256":OWNED_BROKER_SOURCE_SHA}));
        sources.sort_by(|a,b|js_cmp(a["path"].as_str().unwrap(),b["path"].as_str().unwrap()));
        package.refingerprint("source");
        package.manifest["ownedMeasurementBroker"] = json!({"kind":"owned-measurement-broker-v1",
            "sourceSha256":OWNED_BROKER_SOURCE_SHA,"exeSha256":sha(b"synthetic owned broker"),
            "receiptSha256":sha(&serde_json::to_vec(&receipt).unwrap())});
        let validated = package.validate().unwrap();
        assert!(validated.owned_measurement_broker);
        assert!(validated.speech_helper.is_none());
    }
    #[test]
    #[cfg(windows)]
    fn ordinary_packaged_helper_cannot_mint_measurement_authority() {
        let package = Package::new();
        let mut validated = package.validate().unwrap();
        validated.packaged_marker = Some(PackagedBranchMarker);
        assert!(mint_packaged_measurement_authority(LaunchValidation::Packaged(validated)).is_err());
    }
    #[cfg(windows)]
    mod image_proof_tests;
    use serde_json::{json, Value};

    #[test]
    fn admits_only_the_generated_shader_bound_to_this_executable() {
        let file = FileRecord {
            path: "rust/target/release/build/gpui-pre-windows/0123456789abcdef/out/shaders_bytes.rs".into(),
            bytes: 6,
            sha256: sha(b"shader"),
        };
        let exe = json!({"path":"rust/target/release/MuseBenchPilot.exe","bytes":10,"sha256":"0".repeat(64)});
        let mut build = json!({"executable":exe,"compiledResources":{
            "scope":"rust-includes-fixed-gpui-shaders","schemaVersion":2,"generated":{
                "scope":"local-gpui-0.3.11-release-shaders-final-exe","schemaVersion":2,
                "executable":exe,"output":{"record":file,"text":"shader"},"records":[file]
            }
        }});
        assert!(recorded_shader_output(&build, &file));
        let other = FileRecord { path: "rust/target/debug/shaders_bytes.rs".into(), ..file.clone() };
        assert!(!recorded_shader_output(&build, &other));
        build["compiledResources"]["generated"]["executable"]["bytes"] = json!(11);
        assert!(!recorded_shader_output(&build, &file));
    }

    #[test]
    fn build_receipt_projection_preserves_shader_checks_and_rejects_bad_json() {
        let file = FileRecord {
            path: "rust/target/release/build/gpui-pre-windows/0123456789abcdef/out/shaders_bytes.rs".into(),
            bytes: 6, sha256: sha(b"shader"),
        };
        let exe = json!({"path":"rust/target/release/MuseBenchPilot.exe","bytes":10,"sha256":"0".repeat(64),"extra":"bound"});
        let mut receipt = json!({"schemaVersion":1,"executable":exe,"files":[],"sourceInputsStable":true,
            "unused":{"large":"upstream"},"compiledResources":{
                "scope":"rust-includes-fixed-gpui-shaders","schemaVersion":2,
                "sources":[{"text":"large upstream shader"}],"generated":{
                    "scope":"local-gpui-0.3.11-release-shaders-final-exe","schemaVersion":2,
                    "executable":exe,"output":{"record":file,"text":"shader"},"records":[file]
                }
            }});
        let project = |value: &Value| -> Value {
            let BuildReceipt(projected) = serde_json::from_slice(&serde_json::to_vec(value).unwrap()).unwrap();
            projected
        };
        let projected = project(&receipt);
        assert!(projected.get("unused").is_none());
        assert!(projected["compiledResources"].get("sources").is_none());
        assert!(recorded_shader_output(&projected, &file));
        receipt["compiledResources"]["generated"]["executable"]["extra"] = json!("changed");
        assert!(!recorded_shader_output(&project(&receipt), &file));
        receipt["compiledResources"]["generated"]["executable"] = exe;
        receipt["compiledResources"]["generated"]["output"]["text"] = json!("changed");
        assert!(!recorded_shader_output(&project(&receipt), &file));
        assert!(serde_json::from_str::<BuildReceipt>(r#"{"compiledResources":{"sources":[1,]}}"#).is_err());
        for value in [json!(null), json!(false), json!(5), json!("legacy"), json!([])] {
            receipt["compiledResources"] = value.clone();
            assert_eq!(project(&receipt)["compiledResources"], value);
        }
    }

    #[cfg(windows)]
    thread_local! {
        pub(super) static ANCESTRY_METADATA_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    struct Package {
        root: PathBuf,
        manifest: Value,
        node: String,
        license: String,
        helper: String,
        helper_source: String,
    }
    impl Package {
        fn new() -> Self {
            static NEXT_FIXTURE: std::sync::atomic::AtomicU64 =
                std::sync::atomic::AtomicU64::new(0);
            let root = std::env::temp_dir().join(format!(
                "musebench-native-package-{}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT_FIXTURE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            fs::create_dir(&root).unwrap();
            let root = fs::canonicalize(root).unwrap();
            let node = sha(b"fixture Node - must never run");
            let license = sha(b"fixture Node license");
            let helper = sha(b"fixture helper - must never run");
            let helper_source = sha(b"fixture C# helper source");
            let mut this = Self {
                root,
                manifest: Value::Null,
                node,
                license,
                helper,
                helper_source,
            };
            let mut files = vec![];
            for (name, bytes) in [
                (EXECUTABLE, b"fixture pilot - must never run".as_slice()),
                (RUNTIME, b"fixture Node - must never run"),
                ("runtime/LICENSE", b"fixture Node license"),
                (HELPER, b"fixture helper - must never run"),
                (WORKER, b"fixture worker"),
                (VALIDATOR, b"fixture validator"),
                ("LICENSE", b"MIT"),
                ("LICENSE-SCOPE.md", b"fixture scope"),
                ("package.json", b"{}"),
                ("templates/tea-store/index.html", b"fixture template"),
            ] {
                files.push(this.write(name, bytes));
            }
            let helper_receipt = json!({"schemaVersion":1,"source":"native/windows-job.cs","sourceSha256":this.helper_source,"exeSha256":this.helper});
            files.push(this.write(
                HELPER_RECEIPT,
                &serde_json::to_vec(&helper_receipt).unwrap(),
            ));
            let rust_inputs = vec![
                FileRecord {
                    path: "Cargo.lock".into(),
                    bytes: 4,
                    sha256: sha(b"lock"),
                },
                FileRecord {
                    path: "Cargo.toml".into(),
                    bytes: 8,
                    sha256: sha(b"manifest"),
                },
                FileRecord {
                    path: "rust-toolchain.toml".into(),
                    bytes: 4,
                    sha256: sha(b"rust"),
                },
            ];
            let exe = files.iter().find(|file| file.path == EXECUTABLE).unwrap();
            let build = json!({"schemaVersion":1,"sourceInputsStable":true,"executable":{"path":"rust/target/release/MuseBenchPilot.exe","sha256":exe.sha256,"bytes":exe.bytes},"files":rust_inputs.iter().map(|file|json!({"path":file.path,"sha256":file.sha256})).collect::<Vec<_>>()});
            let build_record = this.write(BUILD_RECEIPT, &serde_json::to_vec(&build).unwrap());
            files.push(build_record.clone());
            let mut source: Vec<_> = rust_inputs
                .iter()
                .map(|file| FileRecord {
                    path: format!("rust/{}", file.path),
                    bytes: file.bytes,
                    sha256: file.sha256.clone(),
                })
                .collect();
            source.push(FileRecord {
                path: "native/windows-job.cs".into(),
                bytes: 25,
                sha256: this.helper_source.clone(),
            });
            source.push(FileRecord {
                path: "artifacts/pilot-build.json".into(),
                bytes: build_record.bytes,
                sha256: build_record.sha256.clone(),
            });
            let mut dependencies: Vec<_> = rust_inputs
                .into_iter()
                .map(|file| FileRecord {
                    path: format!("rust/{}", file.path),
                    ..file
                })
                .collect();
            dependencies.push(FileRecord {
                path: "package-lock.json".into(),
                bytes: 4,
                sha256: sha(b"lock"),
            });
            files.sort_by(|a, b| js_cmp(&a.path, &b.path));
            source.sort_by(|a, b| js_cmp(&a.path, &b.path));
            dependencies.sort_by(|a, b| js_cmp(&a.path, &b.path));
            this.manifest = json!({"schemaVersion":1,"purpose":PURPOSE,"generatedBy":GENERATED_BY,"status":"candidate",
                "entrypoints":{"executable":EXECUTABLE,"runtime":RUNTIME,"worker":WORKER,"jobHelper":HELPER,"validator":VALIDATOR},
                "runtime":{"version":"22.14.0","source":"https://nodejs.org/dist/v22.14.0/","archiveSha256":"55b639295920b219bb2acbcfa00f90393a2789095b7323f79475c9f34795f217","sha256":this.node,"licenseSha256":this.license,"licensePath":"runtime/LICENSE"},
                "source":{"rustBuildMatches":true,"buildReceipt":"artifacts/pilot-build.json","fingerprint":inventory_fingerprint(&source),"files":source},
                "dependencies":{"fingerprint":inventory_fingerprint(&dependencies),"files":dependencies},
                "buildIdentity":{"receiptPath":BUILD_RECEIPT,"receiptSha256":build_record.sha256},"artifactFingerprint":inventory_fingerprint(&files),"files":files});
            this.save();
            this
        }
        fn write(&self, name: &str, bytes: &[u8]) -> FileRecord {
            let path = self.root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
            FileRecord {
                path: name.into(),
                bytes: bytes.len() as u64,
                sha256: sha(bytes),
            }
        }
        fn save(&self) {
            fs::write(
                self.root.join("manifest.json"),
                serde_json::to_vec(&self.manifest).unwrap(),
            )
            .unwrap();
        }
        fn trusted(&self) -> TrustedIdentity<'_> {
            TrustedIdentity {
                node: &self.node,
                node_license: &self.license,
                helper: &self.helper,
                helper_source: &self.helper_source,
            }
        }
        fn validate(&self) -> Result<ValidatedPackage, ArtifactError> {
            self.save();
            validate_package_identity(&self.root, None, &self.trusted())
        }
        fn refingerprint(&mut self, field: &str) {
            let records: Vec<FileRecord> =
                serde_json::from_value(self.manifest[field]["files"].clone()).unwrap();
            self.manifest[field]["fingerprint"] = inventory_fingerprint(&records).into();
        }
        #[cfg(windows)]
        fn replace_helper(&mut self, binary: &[u8], source: &[u8], receipt: &Value) {
            for record in [
                self.write(HELPER, binary),
                self.write(HELPER_RECEIPT, &serde_json::to_vec(receipt).unwrap()),
            ] {
                for file in self.manifest["files"].as_array_mut().unwrap() {
                    if file["path"] == record.path {
                        *file = serde_json::to_value(&record).unwrap();
                    }
                }
            }
            let files: Vec<FileRecord> =
                serde_json::from_value(self.manifest["files"].clone()).unwrap();
            self.manifest["artifactFingerprint"] = inventory_fingerprint(&files).into();
            for file in self.manifest["source"]["files"].as_array_mut().unwrap() {
                if file["path"] == "native/windows-job.cs" {
                    file["sha256"] = sha(source).into();
                    file["bytes"] = (source.len() as u64).into();
                }
            }
            self.refingerprint("source");
        }
        #[cfg(windows)]
        fn validate_helper(&self, pin: &str) -> Result<ValidatedPackage, ArtifactError> {
            self.save();
            // Keep Node synthetic. The caller supplies an independent helper
            // pin, never a value derived from the package being validated.
            let identity = TrustedIdentity {
                node: &self.node,
                node_license: &self.license,
                helper: pin,
                helper_source: HELPER_SOURCE_SHA,
            };
            validate_package_identity(&self.root, None, &identity)
        }
        #[cfg(windows)]
        fn validate_production_helper(&self) -> Result<ValidatedPackage, ArtifactError> {
            self.validate_helper(HELPER_SHA)
        }
        fn replace_build(&mut self, build: Value) {
            let record = self.write(BUILD_RECEIPT, &serde_json::to_vec(&build).unwrap());
            for file in self.manifest["files"].as_array_mut().unwrap() {
                if file["path"] == BUILD_RECEIPT {
                    *file = serde_json::to_value(&record).unwrap();
                }
            }
            let all: Vec<FileRecord> =
                serde_json::from_value(self.manifest["files"].clone()).unwrap();
            self.manifest["artifactFingerprint"] = inventory_fingerprint(&all).into();
            self.manifest["buildIdentity"]["receiptSha256"] = record.sha256.clone().into();
            for file in self.manifest["source"]["files"].as_array_mut().unwrap() {
                if file["path"] == "artifacts/pilot-build.json" {
                    file["sha256"] = record.sha256.clone().into();
                    file["bytes"] = record.bytes.into();
                }
            }
            self.refingerprint("source");
        }
        fn omit_build_source(&mut self, name: &str) {
            self.manifest["source"]["files"]
                .as_array_mut()
                .unwrap()
                .retain(|file| file["path"] != format!("rust/{name}"));
            let mut build: Value =
                serde_json::from_slice(&fs::read(self.root.join(BUILD_RECEIPT)).unwrap()).unwrap();
            build["files"]
                .as_array_mut()
                .unwrap()
                .retain(|file| file["path"] != name);
            self.replace_build(build);
            for file in self.manifest["dependencies"]["files"]
                .as_array_mut()
                .unwrap()
            {
                if file["path"] == format!("rust/{name}") {
                    file["sha256"] = "0".repeat(64).into();
                }
            }
            self.refingerprint("dependencies");
        }
    }
    impl Drop for Package {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    // Roslyn deterministic rebuild of the exact historical source. This
    // independent test pin is never accepted by validate_production_helper.
    #[cfg(windows)]
    const REBUILT_TEST_HELPER_SHA: &str = "3d7cebaf9dacbccf287f069adef5858e8db13b795070d105ad14cb8a274cc803";

    #[cfg(windows)]
    fn repository_helper_build() -> (Vec<u8>, Vec<u8>, Value) {
        read_helper_build(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
    }

    #[cfg(windows)]
    fn read_helper_build(repository: &Path) -> (Vec<u8>, Vec<u8>, Value) {
        let binary = fs::read(repository.join(HELPER))
            .expect("build the Windows Job helper before running repository package checks");
        let source = fs::read(repository.join("native/windows-job.cs")).unwrap();
        let receipt: Value =
            serde_json::from_slice(&fs::read(repository.join(HELPER_RECEIPT)).unwrap()).unwrap();
        assert_eq!(receipt["schemaVersion"], 1);
        assert_eq!(receipt["source"], "native/windows-job.cs");
        assert_eq!(receipt["sourceSha256"], sha(&source));
        assert_eq!(receipt["exeSha256"], sha(&binary));
        (binary, source, receipt)
    }

    #[cfg(windows)]
    fn pinned_fixture_helper() -> (Vec<u8>, Vec<u8>, Value, &'static str) {
        let (files, pin) = match std::env::var_os("MUSEBENCH_REBUILT_HELPER_FIXTURE") {
            Some(root) => (read_helper_build(Path::new(&root)), REBUILT_TEST_HELPER_SHA),
            None => (repository_helper_build(), HELPER_SHA),
        };
        let (binary, source, receipt) = files;
        assert_eq!(sha(&source), HELPER_SOURCE_SHA);
        assert_eq!(sha(&binary), pin);
        (binary, source, receipt, pin)
    }

    // Private fixture runs the exact validate_launch control flow with the real
    // pinned Node/helper but a synthetic license pin. It cannot mint a real
    // production marker; all paths are fresh disposable and deliberately kept.
    #[cfg(windows)]
    pub(crate) fn owner_launch_fixture(
        mode: &str,
        node: &Path,
        worker: &[u8],
    ) -> (LaunchValidation, PathBuf) {
        let (binary, source, receipt, pin) = pinned_fixture_helper();
        owner_fixture_with_helper(
            mode,
            node,
            worker,
            binary,
            source,
            receipt,
            pin,
            HELPER_SOURCE_SHA,
            None,
        )
    }
    // Test-only candidate provenance; these pins can never mint production identity.
    #[cfg(windows)]
    pub(crate) fn owner_broker_hello_fixture(
        node: &Path,
        worker: &[u8],
    ) -> (LaunchValidation, PathBuf) {
        let binary =
            fs::read(std::env::var_os("MUSEBENCH_LG_HELLO_BINARY").expect("candidate helper path"))
                .unwrap();
        let source =
            fs::read(std::env::var_os("MUSEBENCH_LG_HELLO_SOURCE").expect("candidate source path"))
                .unwrap();
        let receipt: Value = serde_json::from_slice(
            &fs::read(
                std::env::var_os("MUSEBENCH_LG_HELLO_RECEIPT").expect("candidate receipt path"),
            )
            .unwrap(),
        )
        .unwrap();
        let binary_hash = sha(&binary);
        let source_hash = sha(&source);
        // Historical hello probe or the tracked owned broker in LF form.
        assert!(matches!(source_hash.as_str(),
            "a0b7cdf8ed34d97f7117529acbd0a4bf564a3dc64a32ce323edf5b8e88b33063" |
            "67f59b34e0928e163dba3b1066dfb4d2e073384d868d0dc56744ad42efdfaffe"));
        assert_eq!(
            binary_hash,
            std::env::var("MUSEBENCH_LG_HELLO_SHA256").expect("candidate executable digest")
        );
        assert_eq!(receipt["schemaVersion"], 1);
        assert_eq!(receipt["source"], "native/windows-job.cs");
        assert_eq!(receipt["sourceSha256"], source_hash);
        assert_eq!(receipt["exeSha256"], binary_hash);
        owner_fixture_with_helper(
            "packaged",
            node,
            worker,
            binary,
            source,
            receipt,
            &binary_hash,
            &source_hash,
            None,
        )
    }
    #[cfg(windows)]
    pub(crate) fn owner_broker_entry_fixture(
        node: &Path,
        worker: &[u8],
    ) -> (LaunchValidation, PathBuf) {
        owner_broker_entry_fixture_with_snapshot(node, worker, None)
    }
    #[cfg(windows)]
    fn owner_broker_entry_fixture_with_snapshot(
        node: &Path,
        worker: &[u8],
        snapshot: Option<&Path>,
    ) -> (LaunchValidation, PathBuf) {
        let binary =
            fs::read(std::env::var_os("MUSEBENCH_LG_ENTRY_BINARY").expect("candidate helper path"))
                .unwrap();
        let source =
            fs::read(std::env::var_os("MUSEBENCH_LG_ENTRY_SOURCE").expect("candidate source path"))
                .unwrap();
        let receipt: Value = serde_json::from_slice(
            &fs::read(
                std::env::var_os("MUSEBENCH_LG_ENTRY_RECEIPT").expect("candidate receipt path"),
            )
            .unwrap(),
        )
        .unwrap();
        let binary_hash = sha(&binary);
        let source_hash = sha(&source);
        assert!(matches!(source_hash.as_str(),
            // Test-only gated ENTRY probe from build-launch-guard-probes.py.
            "5cca9a1c1729730c44a5e0f3e8698e6ec1115e673e00e3308d933c389d363d43" |
            "d59a1de52110dc5128cfc91d3608dec44e3b05f31ec0ef066867e225a9a59f08" |
            "fe5c2cac4d34e931ed897dc51fc31d7e97d50594dc6761ce91d2d7a28a547f3e" |
            "ffc40b5b7bea266fdfc4783a05463fa2fcee7c577f144a2bc4c71ade5c61a568" |
            "bff0a87c50367be9cfc6e5ae39f5a9566b7fc8a6b95e4f2bbc31e31f93281bc2" |
            "4cf8897b6554200c4574a36de9edf477b127e4ce85a02c6cb545ae3331dd038c" |
            "90111d02b8e8cebb33aec0802adf78179b985fd94a24c8dcaf6789a3b1f0ee9b"));
        assert_eq!(
            binary_hash,
            std::env::var("MUSEBENCH_LG_ENTRY_SHA256").expect("candidate executable digest")
        );
        assert_eq!(receipt["schemaVersion"], 1);
        assert_eq!(receipt["source"], "native/windows-job.cs");
        assert_eq!(receipt["sourceSha256"], source_hash);
        assert_eq!(receipt["exeSha256"], binary_hash);
        owner_fixture_with_helper(
            "packaged",
            node,
            worker,
            binary,
            source,
            receipt,
            &binary_hash,
            &source_hash,
            snapshot,
        )
    }
    #[cfg(windows)]
    fn owner_measurement_source_fixture(node: &Path, snapshot: &Path) -> (LaunchValidation, PathBuf) {
        let worker = fs::read(snapshot.join(WORKER)).expect("real source entry required");
        owner_broker_entry_fixture_with_snapshot(node, &worker, Some(snapshot))
    }

    #[test]
    #[cfg(windows)]
    fn measurement_fixture_seals_exact_real_host_dependency_closure() {
        let receipt_path = std::env::var_os("MUSEBENCH_MEASUREMENT_SOURCE_RECEIPT")
            .expect("verified retained source fixture receipt");
        let receipt: Value = serde_json::from_slice(&fs::read(&receipt_path).unwrap()).unwrap();
        assert_eq!(receipt["purpose"], "measurement-source-fixture");
        let snapshot = PathBuf::from(receipt["directory"].as_str().unwrap());
        assert_eq!(PathBuf::from(&receipt_path), snapshot.join("source-fixture.json"));
        let records: Vec<FileRecord> = serde_json::from_value(receipt["files"].clone()).unwrap();
        assert!(records.iter().any(|v| v.path == WORKER));
        assert!(records.iter().any(|v| v.path == "src/shared/project-git.mjs"));
        let node = PathBuf::from(std::env::var_os("MUSEBENCH_LG_NODE").expect("pinned Node"));
        let dependency = "src/shared/project-git.mjs";
        // Positive control: the unguarded snapshot file can be opened for writing;
        // no bytes are written. The validated package copy must be guarded.
        drop(fs::OpenOptions::new().write(true).open(snapshot.join(dependency)).expect("writable source control"));
        let (validation, package) = owner_measurement_source_fixture(&node, &snapshot);
        eprintln!("retained real-source sealed package: {}", package.display());
        let manifest_bytes = fs::read(package.join("manifest.json")).unwrap();
        let validated = match &validation { LaunchValidation::Packaged(v) => v, _ => panic!("packaged validation required") };
        assert_eq!(sha(&manifest_bytes), validated.manifest_sha256, "manifest is the one actually validated");
        let manifest: Manifest = serde_json::from_slice(&manifest_bytes).unwrap();
        for record in &records {
            // The fixed-mode helper is the sole explicit substitution: retain
            // the independently verified original graph record and seal the
            // separately pinned candidate helper at its required fixed path.
            if record.path == HELPER {
                let original = fs::read(snapshot.join(HELPER)).unwrap();
                assert_eq!(original.len() as u64, record.bytes);
                assert_eq!(sha(&original), record.sha256);
                let candidate = fs::read(std::env::var_os("MUSEBENCH_LG_ENTRY_BINARY").unwrap()).unwrap();
                let sealed = manifest.files.iter().find(|f| f.path == HELPER).unwrap();
                assert_eq!(sealed.bytes, candidate.len() as u64);
                assert_eq!(sealed.sha256, sha(&candidate));
                assert_eq!(fs::read(package.join(HELPER)).unwrap(), candidate);
                continue;
            }
            let sealed = manifest.files.iter().find(|f| f.path == record.path).unwrap_or_else(|| panic!("dependency absent from validated manifest: {}", record.path));
            assert_eq!(sealed.bytes, record.bytes);
            assert_eq!(sealed.sha256, record.sha256);
            safe_relative(&record.path).unwrap();
            let actual = fs::read(package.join(&record.path)).unwrap_or_else(|_| panic!("sealed dependency missing: {}", record.path));
            let expected = fs::read(snapshot.join(&record.path)).unwrap();
            assert_eq!(actual, expected, "sealed dependency differs: {}", record.path);
            assert_eq!(actual.len() as u64, record.bytes);
            assert_eq!(sha(&actual), record.sha256);
        }
        assert!(fs::OpenOptions::new().write(true).open(package.join(dependency)).is_err(), "retained validator guard denies writes to actual dependency");
        let authority = test_mint_packaged_authority(validation).expect("exact test package validation branch");
        assert!(authority.held_node_handle().is_some());
        assert!(authority.held_worker_handle().is_some());
        assert!(authority.held_helper_handle().is_some());
        // A fixture package association is not image/Job/application authority.
    }

    #[cfg(windows)]
    #[allow(
        clippy::too_many_arguments,
        reason = "Test fixture keeps separately pinned helper source, executable and receipt explicit"
    )]
    fn owner_fixture_with_helper(
        mode: &str,
        node: &Path,
        worker: &[u8],
        binary: Vec<u8>,
        source: Vec<u8>,
        receipt: Value,
        helper_sha: &str,
        source_sha: &str,
        snapshot: Option<&Path>,
    ) -> (LaunchValidation, PathBuf) {
        let mut package = std::mem::ManuallyDrop::new(Package::new());
        let node_bytes = fs::read(node).unwrap();
        assert_eq!(sha(&node_bytes), NODE_SHA);
        package.node = NODE_SHA.into();
        let node_record = package.write(RUNTIME, &node_bytes);
        let worker_record = package.write(WORKER, worker);
        for record in [node_record, worker_record] {
            for file in package.manifest["files"].as_array_mut().unwrap() {
                if file["path"] == record.path {
                    *file = serde_json::to_value(&record).unwrap();
                }
            }
        }
        package.manifest["runtime"]["sha256"] = NODE_SHA.into();
        if let Some(snapshot) = snapshot {
            let metadata = fs::read(snapshot.join("source-fixture.json")).expect("source fixture receipt");
            let value: Value = serde_json::from_slice(&metadata).unwrap();
            assert_eq!(value["purpose"], "measurement-source-fixture");
            assert_eq!(Path::new(value["directory"].as_str().unwrap()), snapshot);
            let records: Vec<FileRecord> = serde_json::from_value(value["files"].clone()).unwrap();
            assert!(!records.is_empty() && records.len() <= MAX_RECORDS);
            let mut all: Vec<FileRecord> = serde_json::from_value(package.manifest["files"].clone()).unwrap();
            for record in records {
                safe_relative(&record.path).unwrap();
                let input = snapshot.join(&record.path);
                let info = fs::symlink_metadata(&input).unwrap();
                assert!(info.is_file() && !info.file_type().is_symlink());
                let bytes = fs::read(input).unwrap();
                assert_eq!(bytes.len() as u64, record.bytes);
                assert_eq!(sha(&bytes), record.sha256);
                if record.path == HELPER { continue; }
                let copied = package.write(&record.path, &bytes);
                // The synthetic base fixture has a placeholder lock record.
                // Bind its existing dependency claim to the actual graph lock.
                if copied.path == "package-lock.json" {
                    let dependency = package.manifest["dependencies"]["files"].as_array_mut().unwrap()
                        .iter_mut().find(|v| v["path"] == "package-lock.json").expect("fixed dependency lock record");
                    *dependency = serde_json::to_value(&copied).unwrap();
                }
                if let Some(existing) = all.iter_mut().find(|v| v.path == copied.path) { *existing = copied; }
                else { assert!(!all.iter().any(|v| v.path.eq_ignore_ascii_case(&copied.path))); all.push(copied); }
            }
            all.sort_by(|a, b| js_cmp(&a.path, &b.path));
            package.manifest["files"] = serde_json::to_value(&all).unwrap();
            package.refingerprint("dependencies");
        }
        let files: Vec<FileRecord> =
            serde_json::from_value(package.manifest["files"].clone()).unwrap();
        package.manifest["artifactFingerprint"] = inventory_fingerprint(&files).into();
        package.replace_helper(&binary, &source, &receipt);
        package.save();
        let identity = TrustedIdentity {
            node: NODE_SHA,
            node_license: &package.license,
            helper: helper_sha,
            helper_source: source_sha,
        };
        let root = package.root.clone();
        if mode == "packaged-lock-control" {
            // Existing exact files must permit write-open before validation;
            // no bytes are modified by this positive control.
            drop(
                fs::OpenOptions::new()
                    .write(true)
                    .open(root.join(RUNTIME))
                    .expect("Node writable control before validation"),
            );
            drop(
                fs::OpenOptions::new()
                    .write(true)
                    .open(root.join(WORKER))
                    .expect("worker writable control before validation"),
            );
        }
        eprintln!("packaged owner fixture preserved: {}", root.display());
        let value = match mode {
            "packaged" | "packaged-lock-control" => {
                validate_launch_identity(&root.join(EXECUTABLE), &[], &identity).unwrap()
            }
            "inspect" | "inspect-rewrapped" => {
                let value = validate_launch_identity(
                    &root.join(EXECUTABLE),
                    &["--validate-package".into()],
                    &identity,
                )
                .unwrap();
                if mode == "inspect-rewrapped" {
                    match value {
                        LaunchValidation::ValidationOnly(p) => LaunchValidation::Packaged(p),
                        _ => panic!("expected inspection variant"),
                    }
                } else {
                    value
                }
            }
            "direct-rewrapped" => LaunchValidation::Packaged(
                validate_package_identity(&root, None, &identity).unwrap(),
            ),
            _ => panic!("unknown fixed package fixture"),
        };
        (value, root)
    }
    #[test]
    fn production_helper_pins_match_historical_inventory_and_receipt() {
        // Fixed identities from 72caf591. Standalone builds do not ship the
        // old pilot executable. This tests its metadata contract separately
        // from the byte-level package check below.
        let exe = "2b834909ca0b829cd54fa6106ecc15a2cf5a4e4195dba7d1e92bf1a834b3eb8b";
        let src = "c19f6bf8d79477ca1c6f01c87a21fb10636e466587277b7df88b90ad83377f11";
        let receipt = json!({
            "schemaVersion": 1, "source": "native/windows-job.cs",
            "exeSha256": exe, "sourceSha256": src
        });
        let matches = |binary, source, receipt: &Value| {
            pinned_helper_matches(&PILOT_IDENTITY, binary, source, receipt)
        };
        assert!(matches(exe, Some(src), &receipt));
        assert!(!matches(src, Some(src), &receipt));
        assert!(!matches(exe, None, &receipt));
        assert!(!matches(exe, Some(exe), &receipt));
        for field in ["schemaVersion", "source", "exeSha256", "sourceSha256"] {
            let mut changed = receipt.clone();
            changed[field] = Value::Null;
            assert!(!matches(exe, Some(src), &changed), "{field}");
        }
    }

    #[test]
    #[cfg(windows)]
    fn production_helper_pins_distinguish_original_and_rebuilt_packages() {
        let (binary, source, receipt, pin) = pinned_fixture_helper();
        let mut package = Package::new();
        package.replace_helper(&binary, &source, &receipt);
        let proof = if pin == HELPER_SHA {
            package.validate_production_helper().unwrap()
        } else {
            let rejection = package.validate_production_helper().unwrap_err();
            assert_eq!(rejection.stage, "build");
            assert_eq!(rejection.message, "pinned native helper build identity mismatch");
            package.validate_helper(REBUILT_TEST_HELPER_SHA).unwrap()
        };
        assert_eq!(proof.status, "candidate");
        assert!(proof.source_build_matches);
    }

    #[test]
    #[cfg(windows)]
    fn production_helper_pins_reject_self_consistent_tampering() {
        let (binary, source, receipt, pin) = pinned_fixture_helper();
        for change_binary in [true, false] {
            let mut package = Package::new();
            package.replace_helper(&binary, &source, &receipt);
            drop(package.validate_helper(pin).unwrap());
            if pin != HELPER_SHA {
                assert_eq!(package.validate_production_helper().unwrap_err().message,
                    "pinned native helper build identity mismatch");
            }
            let mut binary = binary.clone();
            let mut source = source.clone();
            let mut receipt = receipt.clone();
            if change_binary {
                binary.push(0);
                receipt["exeSha256"] = sha(&binary).into();
            } else {
                source.extend_from_slice(b"\n// unreviewed source change\n");
                receipt["sourceSha256"] = sha(&source).into();
            }
            // Even a fully refreshed receipt and both inventory fingerprints
            // cannot authorize new helper bytes or helper source.
            package.replace_helper(&binary, &source, &receipt);
            assert_eq!(package.validate_helper(pin).unwrap_err().message,
                "pinned native helper build identity mismatch");
            let rejection = package.validate_production_helper().unwrap_err();
            assert_eq!(rejection.stage, "build");
            assert_eq!(
                rejection.message,
                "pinned native helper build identity mismatch"
            );
        }
    }

    #[test]
    #[cfg(windows)]
    fn retained_inventory_avoids_per_payload_ancestor_rescans() {
        let mut package = Package::new();
        ANCESTRY_METADATA_VISITS.with(|visits| visits.set(0));
        drop(package.validate().unwrap());
        let baseline = ANCESTRY_METADATA_VISITS.with(|visits| visits.get());
        for index in 0..40 {
            let record = package.write(
                &format!("fixtures/deep/nested/package/files/item-{index:02}"),
                b"fully hashed payload",
            );
            package.manifest["files"]
                .as_array_mut()
                .unwrap()
                .push(serde_json::to_value(record).unwrap());
        }
        let mut files: Vec<FileRecord> =
            serde_json::from_value(package.manifest["files"].clone()).unwrap();
        files.sort_by(|a, b| js_cmp(&a.path, &b.path));
        package.manifest["artifactFingerprint"] = inventory_fingerprint(&files).into();
        package.manifest["files"] = serde_json::to_value(files).unwrap();
        ANCESTRY_METADATA_VISITS.with(|visits| visits.set(0));
        drop(package.validate().unwrap());
        let expanded = ANCESTRY_METADATA_VISITS.with(|visits| visits.get());
        assert!(
            expanded <= baseline,
            "adding guarded descendants must not rescan their ancestors: baseline={baseline}, expanded={expanded}"
        );
    }

    #[test]
    #[cfg(windows)]
    fn retained_inventory_leases_block_concurrent_write_delete_and_rename() {
        let package = Package::new();
        let proof = package.validate().unwrap();
        let root = package.root.clone();
        let attempts = std::thread::spawn(move || {
            [
                fs::OpenOptions::new()
                    .write(true)
                    .open(root.join(WORKER))
                    .is_err(),
                fs::remove_file(root.join(WORKER)).is_err(),
                fs::rename(root.join("src/compat"), root.join("src/replaced")).is_err(),
                fs::rename(&root, root.with_extension("replaced")).is_err(),
            ]
        })
        .join()
        .unwrap();
        assert_eq!(attempts, [true; 4]);
        drop(proof);
        fs::OpenOptions::new()
            .write(true)
            .open(package.root.join(WORKER))
            .unwrap();
        fs::rename(
            package.root.join("src/compat"),
            package.root.join("src/replaced"),
        )
        .unwrap();
        fs::rename(
            package.root.join("src/replaced"),
            package.root.join("src/compat"),
        )
        .unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn retained_inventory_rejects_preexisting_writers() {
        let package = Package::new();
        let writer = fs::OpenOptions::new()
            .write(true)
            .open(package.root.join(WORKER))
            .unwrap();
        assert_eq!(package.validate().unwrap_err().stage, "lease");
        drop(writer);
        drop(package.validate().unwrap());
    }

    #[test]
    #[cfg(windows)]
    fn retained_inventory_requires_real_parent_leases_before_descendant_access() {
        let package = Package::new();
        let mut inventory = RetainedInventory::new(&package.root).unwrap();
        assert_eq!(inventory.file_record(WORKER).unwrap_err().stage, "lease");
        assert_eq!(
            inventory.retain_directory("src/compat").unwrap_err().stage,
            "lease"
        );
        // A failed child acquisition must not grant authority to its parent.
        inventory.retain_directory("src").unwrap();
        assert_eq!(inventory.file_record(WORKER).unwrap_err().stage, "lease");
        inventory.retain_directory("src/compat").unwrap();
        let record = inventory.file_record(WORKER).unwrap();
        assert_eq!(record.sha256, sha(b"fixture worker"));
        assert!(fs::OpenOptions::new()
            .write(true)
            .open(package.root.join(WORKER))
            .is_err());
        drop(inventory);
        fs::OpenOptions::new()
            .write(true)
            .open(package.root.join(WORKER))
            .unwrap();
    }

    #[test]
    #[cfg(windows)]
    fn retained_inventory_rejects_late_final_reparse_insertion() {
        let package = Package::new();
        let outside = Package::new();
        let sentinel = outside.root.join("sentinel");
        fs::write(&sentinel, b"outside must remain unchanged").unwrap();
        let mut inventory = RetainedInventory::new(&package.root).unwrap();
        inventory.retain_directory("src").unwrap();
        inventory.retain_directory("src/compat").unwrap();
        inventory.retain_directory("templates").unwrap();
        fs::remove_file(package.root.join(WORKER)).unwrap();
        std::os::windows::fs::symlink_file(&sentinel, package.root.join(WORKER)).unwrap();
        assert!(inventory.file_record(WORKER).is_err());
        fs::rename(
            package.root.join("templates/tea-store"),
            outside.root.join("tea-store"),
        )
        .unwrap();
        std::os::windows::fs::symlink_dir(
            outside.root.join("tea-store"),
            package.root.join("templates/tea-store"),
        )
        .unwrap();
        assert!(inventory.retain_directory("templates/tea-store").is_err());
        assert_eq!(
            inventory
                .file_record("templates/tea-store/index.html")
                .unwrap_err()
                .stage,
            "lease"
        );
        assert_eq!(
            fs::read(sentinel).unwrap(),
            b"outside must remain unchanged"
        );
    }

    #[test]
    #[cfg(windows)]
    fn retained_inventory_rejects_file_directory_and_ancestor_reparse_points() {
        let outside = Package::new();
        let sentinel = outside.root.join("sentinel");
        fs::write(&sentinel, b"outside must remain unchanged").unwrap();
        let package = Package::new();
        fs::remove_file(package.root.join(WORKER)).unwrap();
        std::os::windows::fs::symlink_file(&sentinel, package.root.join(WORKER)).unwrap();
        assert!(package.validate().is_err());
        let package = Package::new();
        fs::rename(
            package.root.join("templates/tea-store"),
            outside.root.join("tea-store"),
        )
        .unwrap();
        std::os::windows::fs::symlink_dir(
            outside.root.join("tea-store"),
            package.root.join("templates/tea-store"),
        )
        .unwrap();
        assert!(package.validate().is_err());
        let package = Package::new();
        let linked = outside.root.join("linked-root");
        std::os::windows::fs::symlink_dir(&package.root, &linked).unwrap();
        assert!(validate_package_identity(&linked, None, &package.trusted()).is_err());
        fs::remove_dir(linked).unwrap();
        assert_eq!(
            fs::read(sentinel).unwrap(),
            b"outside must remain unchanged"
        );
    }

    #[test]
    #[cfg(windows)]
    fn retained_inventory_rejects_extra_missing_and_tampered_entries() {
        for mutation in ["file", "directory", "missing", "tamper"] {
            let package = Package::new();
            match mutation {
                "file" => fs::write(package.root.join("unlisted"), b"extra").unwrap(),
                "directory" => fs::create_dir(package.root.join("unlisted")).unwrap(),
                "missing" => fs::remove_file(package.root.join(WORKER)).unwrap(),
                "tamper" => fs::write(package.root.join(WORKER), b"tampered worker").unwrap(),
                _ => unreachable!(),
            }
            assert_eq!(
                package.validate().unwrap_err().stage,
                if mutation == "tamper" {
                    "payload"
                } else {
                    "inventory"
                },
                "mutation={mutation}"
            );
        }
    }

    #[test]
    fn whole_validator_accepts_closed_fixture_and_binds_external_manifest_identity() {
        let package = Package::new();
        let proof = package.validate().unwrap();
        assert_eq!(proof.status, "candidate");
        assert!(proof.source_build_matches);
        drop(proof);
        let expected = sha(&fs::read(package.root.join("manifest.json")).unwrap());
        validate_package_identity(&package.root, Some(&expected), &package.trusted()).unwrap();
        let mut modified = fs::read(package.root.join("manifest.json")).unwrap();
        modified.push(b' ');
        fs::write(package.root.join("manifest.json"), modified).unwrap();
        assert_eq!(
            validate_package_identity(&package.root, Some(&expected), &package.trusted())
                .unwrap_err()
                .stage,
            "identity"
        );
        // Synthetic runtime bytes are allowed only by private unit-test identity;
        // the public production entry point always requires the real official pin.
        assert_eq!(
            validate_package(&package.root, None).unwrap_err().stage,
            "identity"
        );
    }

    // Runs only when the explicitly supervised mapping parent supplies a path.
    #[test]
    #[cfg(windows)]
    fn mapping_probe_child() {
        use std::{
            ffi::c_void,
            os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
            time::Instant,
        };
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateFileMappingW(
                file: *mut c_void,
                attrs: *mut c_void,
                protect: u32,
                high: u32,
                low: u32,
                name: *const u16,
            ) -> *mut c_void;
            fn MapViewOfFile(
                mapping: *mut c_void,
                access: u32,
                high: u32,
                low: u32,
                bytes: usize,
            ) -> *mut c_void;
            fn FlushViewOfFile(view: *const c_void, bytes: usize) -> i32;
            fn UnmapViewOfFile(view: *const c_void) -> i32;
            fn CloseHandle(handle: *mut c_void) -> i32;
            fn GetFileInformationByHandle(file: *mut c_void, info: *mut u32) -> i32;
        }
        let Some(root) = std::env::var_os("MUSEBENCH_MAPPING_OWNER") else {
            return;
        };
        let root = PathBuf::from(root);
        let signals =
            PathBuf::from(std::env::var_os("MUSEBENCH_MAPPING_SIGNALS").expect("isolated signals"));
        let temp = fs::canonicalize(std::env::temp_dir()).unwrap();
        assert_eq!(fs::canonicalize(&root).unwrap(), root);
        assert_eq!(root.parent(), Some(temp.as_path()));
        assert!(root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("musebench-native-package-"));
        assert_eq!(signals, root.with_extension("signals"));
        assert_eq!(fs::canonicalize(&signals).unwrap(), signals);
        assert_eq!(
            fs::read(root.join(HELPER)).unwrap(),
            b"fixture helper - must never run"
        );
        let file = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(7)
            .open(root.join(HELPER))
            .unwrap();
        let mut info = [0u32; 13];
        assert_ne!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) },
            0
        );
        let mapping = unsafe {
            CreateFileMappingW(
                file.as_raw_handle(),
                std::ptr::null_mut(),
                4,
                0,
                0,
                std::ptr::null(),
            )
        };
        assert!(!mapping.is_null());
        let view = unsafe { MapViewOfFile(mapping, 2, 0, 0, 1) } as *mut u8;
        assert!(!view.is_null());
        drop(file); // retain only the same writable section and view
        let original = unsafe { *view };
        unsafe {
            *view = original ^ 0x20;
        }
        assert_ne!(unsafe { FlushViewOfFile(view.cast(), 1) }, 0);
        assert_eq!(fs::read(root.join(HELPER)).unwrap()[0], original ^ 0x20);
        unsafe {
            *view = original;
        }
        assert_ne!(unsafe { FlushViewOfFile(view.cast(), 1) }, 0);
        assert_eq!(fs::read(root.join(HELPER)).unwrap()[0], original);
        fs::write(
            signals.join("ready-tmp"),
            format!("{}:{}:{}", info[7], info[11], info[12]),
        )
        .unwrap();
        fs::rename(signals.join("ready-tmp"), signals.join("mapping-ready")).unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(20);
        while !signals.join("mapping-release").exists() && !signals.join("mapping-write").exists() {
            assert!(Instant::now() < deadline, "mapping command timed out");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if signals.join("mapping-write").exists() {
            unsafe {
                *view = original ^ 0x20;
            }
            let flushed = unsafe { FlushViewOfFile(view.cast(), 1) };
            fs::write(signals.join("result-tmp"), flushed.to_string()).unwrap();
            fs::rename(
                signals.join("result-tmp"),
                signals.join("mapping-write-result"),
            )
            .unwrap();
        }
        assert_ne!(unsafe { UnmapViewOfFile(view.cast()) }, 0);
        assert_ne!(unsafe { CloseHandle(mapping) }, 0);
    }

    #[test]
    #[cfg(windows)]
    fn preexisting_writable_mapping_cannot_mutate_a_validated_helper() {
        use std::{
            ffi::c_void,
            os::windows::{io::AsRawHandle, process::CommandExt},
            time::{Duration, Instant},
        };
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetFileInformationByHandle(file: *mut c_void, info: *mut u32) -> i32;
        }
        struct ChildGuard(std::process::Child);
        impl Drop for ChildGuard {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
        // Deliberately preserve this fixture even on panic; the external Job
        // supervisor must first prove all processes gone before cleanup.
        let package = std::mem::ManuallyDrop::new(Package::new());
        let signals = package.root.with_extension("signals");
        fs::create_dir(&signals).unwrap();
        eprintln!(
            "mapping fixture preserved: {}; signals: {}",
            package.root.display(),
            signals.display()
        );
        let helper = fs::File::open(package.root.join(HELPER)).unwrap();
        let mut info = [0u32; 13];
        assert_ne!(
            unsafe { GetFileInformationByHandle(helper.as_raw_handle(), info.as_mut_ptr()) },
            0
        );
        let baseline = fs::read(package.root.join(HELPER)).unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "artifact::tests::mapping_probe_child",
                "--nocapture",
            ])
            .env("MUSEBENCH_MAPPING_OWNER", &package.root)
            .env("MUSEBENCH_MAPPING_SIGNALS", &signals)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(0x08000000)
            .spawn()
            .unwrap();
        let mut child = ChildGuard(child);
        let wait_marker = |child: &mut ChildGuard, name: &str| {
            let end = Instant::now() + Duration::from_secs(12);
            while !signals.join(name).exists() {
                assert!(
                    child.0.try_wait().unwrap().is_none(),
                    "mapping child exited before marker: {name}"
                );
                assert!(Instant::now() < end, "mapping setup timed out: {name}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait_marker(&mut child, "mapping-ready");
        assert_eq!(
            fs::read_to_string(signals.join("mapping-ready")).unwrap(),
            format!("{}:{}:{}", info[7], info[11], info[12])
        );
        assert_eq!(
            fs::read(package.root.join(HELPER)).unwrap(),
            baseline,
            "positive control restored exact bytes"
        );
        let proof = package.validate();
        if let Err(error) = &proof {
            assert_eq!(
                error.stage, "lease",
                "refusal must arise from the retained handle"
            );
            fs::write(signals.join("mapping-release"), b"release").unwrap();
        } else {
            fs::write(signals.join("mapping-write"), b"write").unwrap();
            wait_marker(&mut child, "mapping-write-result");
            let mut after = [0u32; 13];
            assert_ne!(
                unsafe { GetFileInformationByHandle(helper.as_raw_handle(), after.as_mut_ptr()) },
                0
            );
            assert_eq!(
                (after[7], after[11], after[12]),
                (info[7], info[11], info[12])
            );
            assert_eq!(
                fs::read(package.root.join(HELPER)).unwrap(),
                baseline,
                "a retained writable mapping changed a validated helper"
            );
            assert_eq!(
                fs::read_to_string(signals.join("mapping-write-result")).unwrap(),
                "1"
            );
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        let status = loop {
            if let Some(status) = child.0.try_wait().unwrap() {
                break status;
            }
            assert!(Instant::now() < deadline, "mapping child failed to exit");
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(status.success(), "mapping child failed or crashed");
        if proof.is_err() {
            assert!(
                package.validate().is_ok(),
                "fresh control after mapping release"
            );
        }
    }
    #[test]
    #[cfg(windows)]
    fn package_refuses_preexisting_writable_helper_handle() {
        use std::os::windows::fs::OpenOptionsExt;
        let package = Package::new();
        let writer = fs::OpenOptions::new()
            .write(true)
            .share_mode(7)
            .open(package.root.join(HELPER))
            .unwrap();
        let error = package.validate().unwrap_err();
        assert_eq!(error.stage, "lease");
        drop(writer);
        assert!(package.validate().is_ok(), "fresh control must validate");
    }

    #[test]
    #[cfg(windows)]
    fn held_helper_and_ancestors_reject_mutation_after_validation() {
        use std::os::windows::fs::OpenOptionsExt;
        let package = Package::new();
        let proof = package.validate().unwrap();
        assert!(fs::OpenOptions::new()
            .write(true)
            .share_mode(7)
            .open(package.root.join(HELPER))
            .is_err());
        assert!(fs::rename(
            package.root.join("native/bin"),
            package.root.join("native/bin-moved")
        )
        .is_err());
        assert!(fs::rename(
            package.root.join(HELPER),
            package.root.join("native/bin/replaced.exe")
        )
        .is_err());
        drop(proof);
        assert!(fs::OpenOptions::new()
            .write(true)
            .share_mode(7)
            .open(package.root.join(HELPER))
            .is_ok());
    }
    #[test]
    #[cfg(windows)]
    fn validated_package_pins_payload_and_directory_until_guard_drops() {
        let package = Package::new();
        let proof = package.validate().unwrap();
        assert!(
            fs::OpenOptions::new()
                .write(true)
                .open(package.root.join(WORKER))
                .is_err(),
            "validated worker must not be writable before spawn"
        );
        assert!(
            fs::rename(&package.root, package.root.with_extension("replaced")).is_err(),
            "validated package must not be replaceable before spawn"
        );
        drop(proof);
        fs::OpenOptions::new()
            .write(true)
            .open(package.root.join(WORKER))
            .unwrap();
    }

    #[test]
    fn runtime_metadata_and_helper_hash_are_independently_pinned() {
        let mut package = Package::new();
        package.manifest["runtime"]["version"] = "22.14.1".into();
        assert_eq!(package.validate().unwrap_err().stage, "identity");
        package.manifest["runtime"]["version"] = "22.14.0".into();
        let changed = package.write(HELPER, b"changed helper");
        for file in package.manifest["files"].as_array_mut().unwrap() {
            if file["path"] == HELPER {
                *file = serde_json::to_value(&changed).unwrap();
            }
        }
        let files: Vec<FileRecord> =
            serde_json::from_value(package.manifest["files"].clone()).unwrap();
        package.manifest["artifactFingerprint"] = inventory_fingerprint(&files).into();
        let rejection = package.validate().unwrap_err();
        assert_eq!(rejection.stage, "build");
        assert_eq!(
            rejection.message,
            "pinned native helper build identity mismatch"
        );
    }

    #[test]
    fn build_receipt_and_source_identity_cannot_disagree_despite_new_inventory_hashes() {
        let mut package = Package::new();
        let mut build: Value =
            serde_json::from_slice(&fs::read(package.root.join(BUILD_RECEIPT)).unwrap()).unwrap();
        build["executable"]["sha256"] = "0".repeat(64).into();
        package.replace_build(build);
        assert_eq!(package.validate().unwrap_err().stage, "build");
        let mut package = Package::new();
        for file in package.manifest["source"]["files"].as_array_mut().unwrap() {
            if file["path"] == "rust/Cargo.lock" {
                file["sha256"] = "0".repeat(64).into();
            }
        }
        package.refingerprint("source");
        assert_eq!(package.validate().unwrap_err().stage, "build");
    }

    #[test]
    fn candidate_unrecorded_sources_and_unsorted_inventories_are_rejected() {
        let mut package = Package::new();
        let mut source: Vec<FileRecord> =
            serde_json::from_value(package.manifest["source"]["files"].clone()).unwrap();
        source.push(FileRecord {
            path: "rust/new.rs".into(),
            bytes: 3,
            sha256: sha(b"new"),
        });
        source.sort_by(|a, b| js_cmp(&a.path, &b.path));
        package.manifest["source"]["files"] = serde_json::to_value(source).unwrap();
        package.refingerprint("source");
        assert_eq!(package.validate().unwrap_err().stage, "build");
        let mut package = Package::new();
        package.manifest["files"].as_array_mut().unwrap().swap(0, 1);
        assert_eq!(package.validate().unwrap_err().stage, "manifest");
    }

    #[test]
    fn dependency_identity_must_match_the_built_rust_inputs() {
        let mut package = Package::new();
        for file in package.manifest["dependencies"]["files"]
            .as_array_mut()
            .unwrap()
        {
            if file["path"] == "rust/Cargo.lock" {
                file["sha256"] = "0".repeat(64).into();
            }
        }
        package.refingerprint("dependencies");
        assert_eq!(package.validate().unwrap_err().stage, "build");
    }

    #[test]
    fn cargo_lock_omission_cannot_preserve_a_matched_build_claim() {
        let mut package = Package::new();
        package.omit_build_source("Cargo.lock");
        assert_eq!(package.validate().unwrap_err().stage, "build");
    }
    #[test]
    fn workspace_manifest_omission_cannot_preserve_a_matched_build_claim() {
        let mut package = Package::new();
        package.omit_build_source("Cargo.toml");
        assert_eq!(package.validate().unwrap_err().stage, "build");
    }
    #[test]
    fn toolchain_omission_cannot_preserve_a_matched_build_claim() {
        let mut package = Package::new();
        package.omit_build_source("rust-toolchain.toml");
        assert_eq!(package.validate().unwrap_err().stage, "build");
    }
    #[test]
    fn preliminary_matched_build_claim_also_requires_complete_inputs() {
        let mut package = Package::new();
        package.manifest["status"] = "preliminary".into();
        package.omit_build_source("Cargo.lock");
        assert_eq!(package.validate().unwrap_err().stage, "build");
        let mut package = Package::new();
        package.manifest["status"] = "preliminary".into();
        let mut sources: Vec<FileRecord> =
            serde_json::from_value(package.manifest["source"]["files"].clone()).unwrap();
        sources.push(FileRecord {
            path: "rust/unrecorded.rs".into(),
            bytes: 3,
            sha256: sha(b"new"),
        });
        sources.sort_by(|a, b| js_cmp(&a.path, &b.path));
        package.manifest["source"]["files"] = serde_json::to_value(sources).unwrap();
        package.refingerprint("source");
        assert_eq!(package.validate().unwrap_err().stage, "build");
    }
    #[test]
    fn all_claimed_rust_dependency_inputs_need_source_and_build_binding() {
        let mut package = Package::new();
        let mut dependencies: Vec<FileRecord> =
            serde_json::from_value(package.manifest["dependencies"]["files"].clone()).unwrap();
        dependencies.push(FileRecord {
            path: "rust/crates/extra/Cargo.toml".into(),
            bytes: 8,
            sha256: sha(b"manifest"),
        });
        dependencies.sort_by(|a, b| js_cmp(&a.path, &b.path));
        package.manifest["dependencies"]["files"] = serde_json::to_value(dependencies).unwrap();
        package.refingerprint("dependencies");
        assert_eq!(package.validate().unwrap_err().stage, "build");
    }
    #[test]
    fn empty_build_proof_is_rejected_even_with_refingerprinted_receipt() {
        let mut package = Package::new();
        let mut build: Value =
            serde_json::from_slice(&fs::read(package.root.join(BUILD_RECEIPT)).unwrap()).unwrap();
        build["files"] = json!([]);
        package.replace_build(build);
        assert_eq!(package.validate().unwrap_err().stage, "build");
    }
    #[test]
    fn provided_build_input_size_metadata_must_match_source() {
        let mut package = Package::new();
        let mut build: Value =
            serde_json::from_slice(&fs::read(package.root.join(BUILD_RECEIPT)).unwrap()).unwrap();
        build["files"][0]["bytes"] = 0.into();
        package.replace_build(build);
        assert_eq!(package.validate().unwrap_err().stage, "build");
    }

    #[test]
    fn preliminary_inspection_reports_stale_build_without_claiming_source_match() {
        let mut package = Package::new();
        package.manifest["status"] = "preliminary".into();
        package.manifest["source"]["rustBuildMatches"] = false.into();
        let mut build: Value =
            serde_json::from_slice(&fs::read(package.root.join(BUILD_RECEIPT)).unwrap()).unwrap();
        build["sourceInputsStable"] = false.into();
        build["executable"]["sha256"] = "0".repeat(64).into();
        package.replace_build(build);
        let proof = package.validate().unwrap();
        assert_eq!(proof.status, "preliminary");
        assert!(!proof.source_build_matches);
    }
}
