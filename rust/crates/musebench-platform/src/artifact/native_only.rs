use super::*;
use std::io::{Seek, SeekFrom};

const NATIVE_PURPOSE: &str = "MuseBench native-only local Windows portable";
const NATIVE_BUILD: &str = "provenance/native-build.json";
const INDEX: &str = "notices/index.json";
const NOTICE_POLICY: &str = include_str!("native_only_notices.json");
const TARGET: &str = "x86_64-pc-windows-msvc";
const COMMIT: Option<&str> = option_env!("MUSEBENCH_NATIVE_SOURCE_COMMIT");
const SOURCES: Option<&str> = option_env!("MUSEBENCH_NATIVE_SOURCE_FINGERPRINT");
const RESOURCES: Option<&str> = option_env!("MUSEBENCH_NATIVE_RESOURCE_FINGERPRINT");
const METADATA: Option<&str> = option_env!("MUSEBENCH_NATIVE_CARGO_METADATA");
const COMPILER: Option<&str> = option_env!("MUSEBENCH_NATIVE_COMPILER_SHA256");

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidatedNativeOnlyPackage {
    executable_flavor: &'static str,
    directory: PathBuf,
    source_commit: String,
    manifest_sha256: String,
    executable_sha256: String,
    source_fingerprint: String,
    payload_files: usize,
    payload_bytes: u64,
    #[serde(skip)]
    _read_guards: Vec<File>,
}
impl ValidatedNativeOnlyPackage {
    pub fn directory(&self) -> &Path {
        &self.directory
    }
    pub fn manifest_sha256(&self) -> &str {
        &self.manifest_sha256
    }
    pub fn executable_sha256(&self) -> &str {
        &self.executable_sha256
    }
    pub fn source_commit(&self) -> &str {
        &self.source_commit
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct NativeManifest {
    schema_version: u32,
    executable_flavor: String,
    purpose: String,
    generated_by: String,
    target: String,
    source_commit: String,
    source_fingerprint: String,
    build_receipt_sha256: String,
    original_receipt_sha256: String,
    notice_index_sha256: String,
    artifact_fingerprint: String,
    files: Vec<FileRecord>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct NativeBuild {
    kind: String,
    executable_flavor: String,
    original_receipt_sha256: String,
    schema_version: u32,
    source_commit: String,
    source_inputs_stable: bool,
    source_fingerprint: String,
    executable: FileRecord,
    files: Vec<FileRecord>,
    compiled_resources: NativeResources,
    cargo_resolution: CargoResolution,
    build: CompilerBuild,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct NativeResources {
    schema_version: u32,
    scope: String,
    files: Vec<FileRecord>,
    generated: GeneratedShaders,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct GeneratedShaders {
    schema_version: u32,
    scope: String,
    executable: FileRecord,
    linkage: ShaderLinkage,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShaderLinkage {
    scope: String,
    ranges: Vec<LinkedShader>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkedShader {
    name: String,
    bytes: u64,
    sha256: String,
    offset: u64,
    section: usize,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CargoResolution {
    schema_version: u32,
    scope: String,
    lock_sha256: String,
    metadata_sha256: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct CompilerBuild {
    exit_code: i32,
    metadata_exit_code: i32,
    effective_compiler: EffectiveCompiler,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct EffectiveCompiler {
    sha256: String,
    wrappers_disabled: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NoticeIndex {
    cargo_lock_sha256: String,
    target: String,
    packages: Vec<Attribution>,
    sdk: Vec<Attribution>,
}
#[derive(Deserialize)]
struct Attribution {
    notices: Vec<TextNotice>,
}
#[derive(Deserialize)]
struct TextNotice {
    bytes: u64,
    sha256: String,
}

fn invalid(message: &str) -> ArtifactError {
    reject("native-only", message)
}

fn check_notice_membership(
    index: &[u8],
    files: &BTreeMap<&str, &FileRecord>,
    lock: &str,
) -> Result<(), ArtifactError> {
    let index: NoticeIndex =
        serde_json::from_slice(index).map_err(|_| invalid("invalid Windows notice index"))?;
    if index.target != TARGET
        || index.cargo_lock_sha256 != lock
        || index.packages.is_empty()
        || index.sdk.is_empty()
    {
        return Err(invalid("native notice closure mismatch"));
    }
    let mut allowed: HashSet<String> = [EXECUTABLE, NATIVE_BUILD, INDEX]
        .into_iter()
        .map(String::from)
        .collect();
    if let Some(notice) = files.get(INTER_NOTICE) {
        if notice.bytes!=INTER_LICENSE.len() as u64 || notice.sha256!=sha(INTER_LICENSE) {
            return Err(invalid("incorrect Work artboard font license"));
        }
        allowed.insert(INTER_NOTICE.to_owned());
    }
    for package in index.packages.into_iter().chain(index.sdk) {
        if package.notices.is_empty() {
            return Err(invalid("missing native package notice"));
        }
        for notice in package.notices {
            let path = format!("notices/text/{}.txt", notice.sha256);
            if !hex_sha(&notice.sha256)
                || files.get(path.as_str()).is_none_or(|f| {
                    f.sha256 != notice.sha256 || f.bytes != notice.bytes || f.bytes == 0
                })
            {
                return Err(invalid("notice does not match its original text"));
            }
            allowed.insert(path);
        }
    }
    if allowed.len() != files.len() {
        return Err(invalid("unexpected native-only payload"));
    }
    Ok(())
}

// Validate the claimed section against the actual PE32+ image, including its
// initialized-data flags. A byte range elsewhere in the file is insufficient.
fn image_sections(
    handle: &mut File,
    image_size: u64,
) -> Result<Vec<Option<(u64, u64)>>, ArtifactError> {
    let mut read = |offset: u64, bytes: &mut [u8]| {
        handle
            .seek(SeekFrom::Start(offset))
            .and_then(|_| handle.read_exact(bytes))
            .map_err(|e| io("native-image", e))
    };
    let mut dos = [0; 64];
    read(0, &mut dos)?;
    let pe = u32::from_le_bytes(dos[60..64].try_into().unwrap()) as u64;
    let mut coff = [0; 26];
    read(pe, &mut coff)?;
    let count = u16::from_le_bytes([coff[6], coff[7]]) as usize;
    let optional = u16::from_le_bytes([coff[20], coff[21]]) as u64;
    let table = pe + 24 + optional;
    let end = table + 40 * count as u64;
    if &dos[0..2] != b"MZ"
        || &coff[0..4] != b"PE\0\0"
        || coff[4..6] != [0x64, 0x86]
        || coff[24..26] != [0x0b, 0x02]
        || !(1..=96).contains(&count)
        || optional < 112
        || end > image_size
    {
        return Err(invalid("invalid x64 executable section table"));
    }
    let mut result = Vec::with_capacity(count);
    for index in 0..count {
        let mut header = [0; 40];
        read(table + 40 * index as u64, &mut header)?;
        let field = |at: usize| u32::from_le_bytes(header[at..at + 4].try_into().unwrap());
        let (size, start, flags) = (field(16) as u64, field(20) as u64, field(36));
        if start + size > image_size || (size > 0 && start < end) {
            return Err(invalid("invalid executable section bounds"));
        }
        result.push(
            (flags & 0x40000040 == 0x40000040 && flags & 0x22000000 == 0)
                .then_some((start, start + size)),
        );
    }
    Ok(result)
}

fn check_shaders(
    root: &Path,
    generated: &GeneratedShaders,
    exe: &FileRecord,
    pinned_ranges: &str,
) -> Result<(), ArtifactError> {
    let claimed = &generated.executable;
    if generated.schema_version != 2
        || generated.scope != "local-gpui-0.3.11-release-shaders-final-exe"
        || claimed.sha256 != exe.sha256
        || claimed.bytes != exe.bytes
        || claimed.path != "rust/target/release/MuseBenchPilot.exe"
    {
        return Err(invalid("unbound compiled shader proof"));
    }
    let ranges = &generated.linkage.ranges;
    #[derive(Serialize)]
    struct ShaderRange<'a> {
        name: &'a str,
        bytes: u64,
        sha256: &'a str,
    }
    let named = ranges
        .iter()
        .map(|r| ShaderRange {
            name: &r.name,
            bytes: r.bytes,
            sha256: &r.sha256,
        })
        .collect::<Vec<_>>();
    if ranges.len() != 18
        || generated.linkage.scope != "exact-dxbc-buffers-in-final-pe-initialized-data"
        || sha(&serde_json::to_vec(&named).map_err(|_| invalid("invalid shader records"))?)
            != pinned_ranges
    {
        return Err(invalid(
            "compiled shader set differs from the pinned implementation",
        ));
    }
    let mut handle = read_guard(&root.join(EXECUTABLE), false)?;
    let sections = image_sections(&mut handle, exe.bytes)?;
    for range in ranges {
        let (offset, size) = (range.offset, range.bytes);
        let Some(Some((start, end))) = sections.get(range.section) else {
            return Err(invalid("shader section is not initialized readable data"));
        };
        if size == 0
            || size > 2 * 1024 * 1024
            || offset < *start
            || offset.checked_add(size).is_none_or(|x| x > *end)
        {
            return Err(invalid("shader outside executable section"));
        }
        let mut buf = vec![0; size as usize];
        handle
            .seek(SeekFrom::Start(offset))
            .and_then(|_| handle.read_exact(&mut buf))
            .map_err(|e| io("native-shaders", e))?;
        if range.sha256 != sha(&buf) {
            return Err(invalid("compiled shader bytes differ"));
        }
    }
    Ok(())
}

/// The hybrid manifest is validated by its existing entrypoint. Unknown or malformed
/// manifests fail here and cannot be retried as an unsealed development checkout.
pub fn validate_native_only_if_present(
    executable: &Path,
    expected_manifest_sha256: Option<&str>,
) -> Result<Option<ValidatedNativeOnlyPackage>, ArtifactError> {
    let directory = executable
        .parent()
        .ok_or_else(|| invalid("executable parent required"))?;
    let manifest_path = directory.join("manifest.json");
    match fs::symlink_metadata(&manifest_path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io("manifest", e)),
        Ok(_) => {}
    }
    checked_path(directory)?;
    let mut guards = ancestor_guards(directory)?;
    let root = fs::canonicalize(directory).map_err(|e| io("path", e))?;
    guards.push(read_guard(&manifest_path, false)?);
    let bytes = read_bounded(&manifest_path, MAX_MANIFEST)?;
    #[derive(Deserialize)]
    struct Format {
        purpose: String,
    }
    let format: Format =
        serde_json::from_slice(&bytes).map_err(|_| invalid("unrecognized package manifest"))?;
    if format.purpose == PURPOSE {
        return Ok(None);
    }
    if format.purpose != NATIVE_PURPOSE {
        return Err(invalid("unknown portable package kind"));
    }
    if executable.file_name().and_then(|s| s.to_str()) != Some(EXECUTABLE) {
        return Err(invalid("unexpected native executable name"));
    }
    let manifest_sha256 = sha(&bytes);
    if expected_manifest_sha256.is_some_and(|x| x != manifest_sha256) {
        return Err(invalid("manifest hash mismatch"));
    }
    let m: NativeManifest =
        serde_json::from_slice(&bytes).map_err(|_| invalid("invalid native manifest"))?;
    if m.schema_version != 2
        || !cfg!(feature = "standalone-image")
        || m.executable_flavor != "standalone-workspace"
        || m.purpose != NATIVE_PURPOSE
        || m.generated_by != "scripts/package-rust-native-only.mjs"
        || m.target != TARGET
        || m.source_commit.len() != 40
        || !m
            .source_commit
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || Some(m.source_commit.as_str()) != COMMIT
        || !hex_sha(&m.source_fingerprint)
        || Some(m.source_fingerprint.as_str()) != SOURCES
    {
        return Err(invalid(
            "native manifest does not match the compiled source identity",
        ));
    }
    records(&m.files, true)?;
    if m.files.len() > 2048 || inventory_fingerprint(&m.files) != m.artifact_fingerprint {
        return Err(invalid("payload fingerprint mismatch"));
    }
    let mut total = 0u64;
    for file in &m.files {
        let limit = match file.path.as_str() {
            EXECUTABLE => 256 * 1024 * 1024,
            NATIVE_BUILD => 8 * 1024 * 1024,
            INDEX => 4 * 1024 * 1024,
            INTER_NOTICE => INTER_LICENSE.len() as u64,
            _ if file.path == format!("notices/text/{}.txt", file.sha256) => 4 * 1024 * 1024,
            _ => return Err(invalid("unrecognized native artifact path")),
        };
        if file.bytes == 0 || file.bytes > limit {
            return Err(invalid("native artifact size out of bounds"));
        }
        total += file.bytes;
    }
    if total > 512 * 1024 * 1024 {
        return Err(invalid("native distribution exceeds its payload budget"));
    }
    let files: BTreeMap<_, _> = m.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let policy: serde_json::Value = serde_json::from_str(NOTICE_POLICY)
        .map_err(|_| invalid("invalid compiled notice policy"))?;
    let lock = policy["cargoLockSha256"]
        .as_str()
        .ok_or_else(|| invalid("missing native Cargo lock pin"))?;
    let index = files
        .get(INDEX)
        .ok_or_else(|| invalid("notice index missing"))?;
    let receipt = files
        .get(NATIVE_BUILD)
        .ok_or_else(|| invalid("native build receipt missing"))?;
    let exe = files
        .get(EXECUTABLE)
        .ok_or_else(|| invalid("native executable missing"))?;
    if m.notice_index_sha256 != index.sha256
        || policy["indexSha256"] != index.sha256
        || m.build_receipt_sha256 != receipt.sha256
        || receipt.bytes > 32 * 1024 * 1024
        || index.bytes > 4 * 1024 * 1024
    {
        return Err(invalid("native proof hash or length mismatch"));
    }
    let verified = verify_inventory_impl(&root, &m.files, true)?;
    guards.extend(verified.files);
    #[cfg(windows)]
    for file in &guards {
        if file.metadata().map_err(|e| io("lease", e))?.is_file()
            && image_proof::file_link_count(file).ok() != Some(1)
        {
            return Err(invalid("native payload has a file alias"));
        }
    }
    check_notice_membership(&read_bounded(&root.join(INDEX), index.bytes)?, &files, lock)?;
    let b: NativeBuild =
        serde_json::from_slice(&read_bounded(&root.join(NATIVE_BUILD), receipt.bytes)?)
            .map_err(|_| invalid("invalid captured Rust build"))?;
    records(&b.files, false)?;
    records(&b.compiled_resources.files, false)?;
    check_artboard_font_notice(b.compiled_resources.files.iter(), &files)?;
    let resource_fingerprint = inventory_fingerprint(&b.compiled_resources.files);
    if b.kind != "windows-native-compiled-inputs"
        || b.executable_flavor != m.executable_flavor
        || !hex_sha(&m.original_receipt_sha256)
        || b.original_receipt_sha256 != m.original_receipt_sha256
        || b.schema_version != 1
        || !b.source_inputs_stable
        || b.source_commit != m.source_commit
        || b.source_fingerprint != m.source_fingerprint
        || inventory_fingerprint(&b.files) != b.source_fingerprint
        || b.executable.path != "rust/target/release/MuseBenchPilot.exe"
        || b.executable.sha256 != exe.sha256
        || b.executable.bytes != exe.bytes
        || b.compiled_resources.schema_version != 2
        || b.compiled_resources.scope != "rust-includes-fixed-gpui-shaders"
        || Some(resource_fingerprint.as_str()) != RESOURCES
        || !b
            .files
            .iter()
            .any(|r| r.path == "Cargo.lock" && r.sha256 == lock)
        || b.cargo_resolution.schema_version != 1
        || b.cargo_resolution.scope != "cargo-metadata-locked-all-targets"
        || b.cargo_resolution.lock_sha256 != lock
        || METADATA.is_none_or(|v| !hex_sha(v) || b.cargo_resolution.metadata_sha256 != v)
        || b.build.metadata_exit_code != 0
        || b.build.exit_code != 0
        || !b.build.effective_compiler.wrappers_disabled
        || COMPILER.is_none_or(|v| !hex_sha(v) || b.build.effective_compiler.sha256 != v)
    {
        return Err(invalid(
            "native build evidence does not match the compiled application",
        ));
    }
    check_shaders(
        &root,
        &b.compiled_resources.generated,
        exe,
        policy["shaderRangesSha256"]
            .as_str()
            .ok_or_else(|| invalid("missing shader policy"))?,
    )?;
    Ok(Some(ValidatedNativeOnlyPackage {
        executable_flavor: "standalone-workspace",
        directory: root,
        source_commit: m.source_commit,
        manifest_sha256,
        executable_sha256: exe.sha256.clone(),
        source_fingerprint: m.source_fingerprint,
        payload_files: m.files.len(),
        payload_bytes: total,
        _read_guards: guards,
    }))
}

#[cfg(test)]
mod native_only_tests {
    use super::*;
    fn file(path: &str, bytes: u64, sha256: &str) -> FileRecord {
        FileRecord {
            path: path.into(),
            bytes,
            sha256: sha256.into(),
        }
    }
    #[test]
    fn work_artboard_font_notice_is_required_for_the_exact_compiled_assets() {
        let normal = file(
            &format!("{INTER_SOURCE}inter-latin-wght-normal.woff2"),
            48256,
            "3100e775e8616cd2611beecfa23a4263d7037586789b43f035236a2e6fbd4c62",
        );
        let italic = file(
            &format!("{INTER_SOURCE}inter-latin-wght-italic.woff2"),
            51832,
            "7291b5970da2237441273c03b424a504b70b18f09791473fab99687dcc314720",
        );
        let notice = file(
            INTER_NOTICE,
            INTER_LICENSE.len() as u64,
            &sha(INTER_LICENSE),
        );
        let source = file(
            &format!("{INTER_SOURCE}LICENSE"),
            notice.bytes,
            &notice.sha256,
        );
        let materials = [&normal, &italic, &source];
        let payload = BTreeMap::from([(INTER_NOTICE, &notice)]);
        check_artboard_font_notice(materials.into_iter(), &payload).unwrap();
        assert!(check_artboard_font_notice(materials.into_iter(), &BTreeMap::new()).is_err());
        assert!(check_artboard_font_notice([&normal, &italic].into_iter(), &payload).is_err());
        let altered = file(INTER_NOTICE, notice.bytes, &sha(b"unrelated license"));
        assert!(
            check_artboard_font_notice(
                materials.into_iter(),
                &BTreeMap::from([(INTER_NOTICE, &altered)])
            )
            .is_err()
        );
    }

    #[test]
    fn native_index_requires_complete_notice_set_and_denies_unrelated_files() {
        let hash = sha(b"authentic notice");
        let lock = sha(b"Cargo.lock");
        let notice = file(&format!("notices/text/{hash}.txt"), 16, &hash);
        let exe = file(EXECUTABLE, 99, &sha(b"compiled"));
        let receipt = file(NATIVE_BUILD, 2, &sha(b"{}"));
        let index = file(INDEX, 2, &sha(b"[]"));
        let refs: Vec<_> = [&exe, &receipt, &index, &notice].into_iter().collect();
        let mut map: BTreeMap<_, _> = refs.iter().map(|r| (r.path.as_str(), *r)).collect();
        let entry = serde_json::json!({"notices":[{"bytes":16,"sha256":hash}]});
        let bytes=serde_json::to_vec(&serde_json::json!({"target":TARGET,"cargoLockSha256":lock,"packages":[entry],"sdk":[entry]})).unwrap();
        check_notice_membership(&bytes, &map, &lock).unwrap();
        let extra = file("runtime/node.exe", 7, &sha(b"unknown"));
        map.insert(&extra.path, &extra);
        assert!(check_notice_membership(&bytes, &map, &lock).is_err());
        map.remove(extra.path.as_str());
        map.remove(notice.path.as_str());
        assert!(check_notice_membership(&bytes, &map, &lock).is_err());
    }
}
