// Read-only evidence for installed plugins and a single package selected
// for review. Neither tree fingerprint grants a capability.
use super::*;
use std::ffi::c_void;

const MAX_ENTRIES: usize = 22_000;
const MAX_BYTES: u64 = 128 * 1024 * 1024;
const INVENTORY: &str = "installed.json";
// Device, reparse point, offline, recall-on-open or recall-on-access.
const UNSUPPORTED_ATTRIBUTES: u32 = 0x0044_1440;

#[derive(Clone, PartialEq, Eq)]
pub struct Row {
    pub plugin_id: String,
    pub origin: &'static str,
    pub stable_id: String,
    pub kind: &'static str,
    pub capability_id: String,
    pub enabled: bool,
    pub definition_hash: Option<String>,
    pub record_hash: Option<String>,
    pub grant_present: bool,
    pub grant_matches: bool,
    pub grant_entry_hash: Option<String>,
    pub grant_record_hash: Option<String>,
    pub grant_path_matches: bool,
    pub installed: bool,
    pub plugin_enabled: bool,
    pub entry_hash: Option<String>,
    pub package_hash: Option<String>,
}

fn plugin_part(id: &str) -> bool {
    id.len() <= 200 && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._/-".contains(&b))
        && !id.contains("..")
}

fn capability(id: &str) -> Option<(&str, &'static str, &str)> {
    let mut parts = id.split(':');
    if parts.next()? != "plugin" { return None; }
    let plugin = parts.next()?;
    let kind = match parts.next()? {
        "mcp_server" => "mcp_server",
        "hook" => "hook",
        _ => return None,
    };
    let member = parts.next()?;
    (parts.next().is_none() && plugin_part(plugin) && plugin_part(member))
        .then_some((plugin, kind, member))
}

fn hex_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

// Object.fromEntries(Object.keys(...).sort()) followed by JSON.stringify.
// Array indices enumerate first. Other keys compare as UTF-16, not UTF-8.
fn key_index(key: &str) -> u32 {
    key.parse::<u32>().ok().filter(|n| n.to_string() == key).unwrap_or(u32::MAX)
}

fn canonical(value: &Value, hash: &mut Sha256, depth: usize) -> Result<()> {
    if depth > 72 { return Err(Unsupported); }
    match value {
        Value::Object(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by(|(a, _), (b, _)| key_index(a).cmp(&key_index(b))
                .then_with(|| a.encode_utf16().cmp(b.encode_utf16())));
            hash.update(b"{");
            for (i, (k, v)) in entries.into_iter().enumerate() {
                if i != 0 { hash.update(b","); }
                hash.update(serde_json::to_vec(k).map_err(|_| Unsupported)?);
                hash.update(b":");
                canonical(v, hash, depth + 1)?;
            }
            hash.update(b"}");
        }
        Value::Array(items) => {
            hash.update(b"[");
            for (i, v) in items.iter().enumerate() {
                if i != 0 { hash.update(b","); }
                canonical(v, hash, depth + 1)?;
            }
            hash.update(b"]");
        }
        _ => hash.update(musebench_core::work::json::js_stringify(value)
            .map_err(|_| Unsupported)?.as_bytes()),
    }
    Ok(())
}

pub(in crate::ordinary_profile::native) fn configuration_digest(value: &Value) -> Result<String> {
    let mut hash = Sha256::new();
    canonical(value, &mut hash, 0)?;
    Ok(format!("{:x}", hash.finalize()))
}

// treeDigest orders siblings by localeCompare. Use the system ICU's default
// collation and decline ambiguous ties or unavailable collation services.
type Open = unsafe extern "C" fn(*const std::ffi::c_char, *mut i32) -> *mut c_void;
type Close = unsafe extern "C" fn(*mut c_void);
type Key = unsafe extern "C" fn(*const c_void, *const u16, i32, *mut u8, i32) -> i32;
struct Collator {
    raw: std::ptr::NonNull<c_void>,
    close: Close,
    sort_key: Key,
}
impl Drop for Collator {
    fn drop(&mut self) {
        // SAFETY: open returned this uniquely owned non-null ICU collator.
        unsafe { (self.close)(self.raw.as_ptr()) }
    }
}
impl Collator {
    fn open() -> Result<Self> {
        let symbol = |name| crate::windows_icu::symbol(name).ok_or(Unsupported);
        // SAFETY: fixed ICU C signatures from the pinned Windows system DLL.
        let open: Open = unsafe { std::mem::transmute(symbol(c"ucol_open")?.as_ptr()) };
        let close: Close = unsafe { std::mem::transmute(symbol(c"ucol_close")?.as_ptr()) };
        let sort_key: Key = unsafe { std::mem::transmute(symbol(c"ucol_getSortKey")?.as_ptr()) };
        let mut status = 0;
        // A null locale selects ICU's default locale.
        let raw = unsafe { open(std::ptr::null(), &mut status) };
        let this = Self { raw: std::ptr::NonNull::new(raw).ok_or(Unsupported)?, close, sort_key };
        if status > 0 { return Err(Unsupported); }
        Ok(this)
    }

    fn key(&self, name: &str) -> Result<Vec<u8>> {
        let units: Vec<_> = name.encode_utf16().collect();
        let length = i32::try_from(units.len()).map_err(|_| Unsupported)?;
        let mut key = [0u8; 2048];
        // SAFETY: UTF-16 input and output buffers remain valid for the whole call;
        // their lengths fit the ICU signed length parameters.
        let n = unsafe { (self.sort_key)(self.raw.as_ptr(), units.as_ptr(), length,
            key.as_mut_ptr(), key.len() as i32) };
        let bytes = key.get(..usize::try_from(n).map_err(|_| Unsupported)?).ok_or(Unsupported)?;
        if bytes.last() != Some(&0) { return Err(Unsupported); }
        Ok(bytes.to_owned())
    }
}

fn timely(until: Instant) -> Result<()> {
    if Instant::now() < until { Ok(()) } else { Err(Stale) }
}

type Listing = BTreeMap<String, bool>;

fn no_device_alias(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default();
    !stem.ends_with(' ') && !matches!(stem.to_ascii_uppercase().as_str(),
        "CONIN$" | "CONOUT$" | "CLOCK$" | "COM0" | "LPT0" |
        "COM¹" | "COM²" | "COM³" | "LPT¹" | "LPT²" | "LPT³")
}

fn part(name: &str) -> bool {
    ordinary_discovery_packages::safe_part(name) && no_device_alias(name)
}

fn stamp(file: &File) -> Result<[u32; 13]> {
    let mut info = file_information(file)?;
    if info[0] & UNSUPPORTED_ATTRIBUTES != 0 { return Err(Unsupported); }
    // Opening the tree can update last-access time. Keep all other fields,
    // including creation/write times, attributes, link count and file ID.
    info[3] = 0;
    info[4] = 0;
    Ok(info)
}

fn listing(dir: &DirectoryLease, limit: usize, until: Instant, skill: bool) -> Result<Listing> {
    dir.revalidate()?;
    let mut names = Listing::new();
    // A folder selection must not import hidden or system files. Reject
    // the entire package rather than hiding entries the CLI would copy.
    let rejected = UNSUPPORTED_ATTRIBUTES | if skill { 0x02 | 0x04 } else { 0 };
    let mut spellings = BTreeSet::new();
    for entry in std::fs::read_dir(&dir.facts.guid_path).map_err(|_| Stale)? {
        timely(until)?;
        let entry = entry.map_err(|_| Stale)?;
        let name = entry.file_name().into_string().map_err(|_| Unsupported)?;
        let kind = entry.file_type().map_err(|_| Stale)?;
        if names.len() >= limit || !part(&name)
            || entry.metadata().map_err(|_| Stale)?.file_attributes() & rejected != 0
            || (skill && !spellings.insert(name.to_lowercase()))
            || !(kind.is_dir() || kind.is_file()) || names.insert(name, kind.is_dir()).is_some()
        {
            return Err(Unsupported);
        }
    }
    Ok(names)
}

struct Package {
    record: Value,
    labels: std::sync::OnceLock<Labels>,
    contents: std::sync::OnceLock<Vec<String>>,
    folder: String,
    tree: String,
    entry: String,
    files: BTreeMap<String, usize>,
}

struct Labels {
    title: Option<String>,
    description: Option<String>,
    version: Option<String>,
    withheld: bool,
}

// These are publisher-supplied labels from the held inventory. Never use
// them as identifiers, commands, permission evidence or paths.
pub struct PackageSummary<'a> {
    pub title: Option<&'a str>,
    pub description: Option<&'a str>,
    pub version: Option<&'a str>,
    pub family: &'static str,
    pub files: usize,
    pub tree: &'a str,
    pub record_matches: bool,
    pub manifest_present: bool,
    pub withheld: bool,
    pub contents: Option<&'a [String]>,
}

include!("closed_plugin_contents.rs");

fn family(record: &Value) -> &'static str {
    match record["manifest_family"].as_str() {
        Some("muse" | "native") => "Native Muse plugin",
        Some("claude" | "claude-compatible") => "Claude-compatible plugin",
        Some("codex" | "codex-compatible") => "Codex-compatible plugin",
        _ => "Installed plugin of unspecified format",
    }
}

fn label(value: &Value, max: usize) -> Option<&str> {
    let text = value.as_str()?.trim();
    if text.is_empty() || text.encode_utf16().count() > max || sensitive(text)
        || text.contains("://") || text.contains("..") || text.contains("::")
        || !text.chars().all(|c| c.is_alphanumeric() || " .,;:!()[]&_-+’'–—".contains(c))
    { return None; }
    Some(text)
}

fn version(value: &Value) -> Option<&str> {
    let text = value.as_str()?;
    let digits = text.strip_prefix('v').unwrap_or(text);
    (text.len() <= 60 && !sensitive(text)
        && digits.as_bytes().first().is_some_and(u8::is_ascii_digit)
        && digits.bytes().all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b)))
        .then_some(text)
}

pub(super) fn metadata_lines(record: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(name) = label(&record["display_name"], 200) {
        lines.push(format!("Display name · {name}"));
    }
    if let Some(release) = version(&record["version"]) {
        lines.push(format!("Version · {release}"));
    }
    if let Some(description) = label(&record["description"], 800) {
        lines.push(format!("Description · {description}"));
    }
    lines
}

pub(in crate::ordinary_profile::native) struct PluginInventory {
    roots: OrdinarySourceRoots,
    tree: TreeLease,
    absent: Option<(usize, &'static str)>,
    packages: BTreeMap<String, Package>,
    revision: String,
}

// The installed inventory shares one budget across all cached packages.
// A user-selected folder has its own lease and no installed-plugin records.
struct TreeLease {
    dirs: Vec<DirectoryLease>,
    files: Vec<(File, Identity, [u32; 13])>,
    listings: Vec<(usize, [u32; 13], Listing)>,
    entries_left: usize,
    bytes_left: u64,
    skill: Option<SkillInspection>,
}

struct SkillInspection {
    member_allowed: fn(&str) -> bool,
    // Index matches TreeLease::files. Bind every review read to the exact
    // content hashed for the package, including the initial SKILL.md read.
    digests: Vec<[u8; 32]>,
}

/// A single folder-picker result. Keep the entire lease through validation,
/// consent and installation. Paths returned by a plugin are never inputs.
pub(super) struct PluginFolder {
    roots: OrdinarySourceRoots,
    source: HeldPath,
    path: PathBuf,
    tree: TreeLease,
    digest: String,
    files: Vec<String>,
}

impl PluginFolder {
    pub(super) fn read(
        roots: &OrdinarySourceRoots, selected: &Path, until: Instant,
    ) -> Result<Self> {
        timely(until)?;
        if roots.work_controller.is_some() { return Err(Unsupported); }
        roots.revalidate()?;
        // Resolve only drive-qualified local NTFS components. Stop before
        // descending into any managed profile child, even via another drive.
        let (drive, parts) = validated_parts(selected).map_err(|_| Unsupported)?;
        let control = Control::default();
        let mut source = root_lease(&drive, &control)?;
        let profile = &roots.profile.chain;
        for name in parts {
            timely(until)?;
            if !no_device_alias(&name) { return Err(Unsupported); }
            source.descend(&name, &control)?;
            let child = source.last();
            if child.facts.identity == profile.last().facts.identity
                || child.facts.guid_path.rsplit('\\').next() != Some(name.as_str())
            {
                return Err(Unsupported);
            }
            stamp(&child.file)?;
        }
        if profile.directories.iter().any(|dir| dir.facts.identity == source.last().facts.identity) {
            return Err(Unsupported);
        }
        source.revalidate()?;
        let canonical = normalized_path(&source.last().file, 0)?;
        let plain = canonical.strip_prefix(r"\\?\").ok_or(Unsupported)?;
        if selected.to_str() != Some(plain) { return Err(Unsupported); }
        let mut tree = TreeLease::new(source.last().file.try_clone().map_err(|_| Stale)?)?;
        let mut hash = Sha256::new();
        let mut entries = BTreeMap::new();
        tree.walk(0, "", &mut hash, &mut entries, &Collator::open()?, 0, until)?;
        // Preserve traversal order in the review. The index is assigned when
        // each file is hashed, while the map orders its keys lexically.
        let mut entries: Vec<_> = entries.into_iter().collect();
        entries.sort_unstable_by_key(|(_, index)| *index);
        let this = Self {
            roots: roots.clone(),
            source,
            path: PathBuf::from(plain),
            tree,
            digest: format!("{:x}", hash.finalize()),
            files: entries.into_iter().map(|(name, _)| name).collect(),
        };
        this.verify(until)?;
        Ok(this)
    }

    fn verify(&self, until: Instant) -> Result<()> {
        timely(until)?;
        self.roots.revalidate()?;
        self.source.revalidate()?;
        for dir in &self.source.directories {
            timely(until)?;
            stamp(&dir.file)?;
        }
        self.tree.verify(until)?;
        let path = normalized_path(&self.source.last().file, 0)?;
        if path.strip_prefix(r"\\?\") != self.path.to_str()
            || self.source.last().facts.identity != self.tree.dirs[0].facts.identity
        {
            return Err(Stale);
        }
        self.source.revalidate()?;
        timely(until)
    }

    pub(super) fn current(&self, until: Instant) -> bool { self.verify(until).is_ok() }
    pub(super) fn path(&self) -> &Path { &self.path }
    pub(super) fn digest(&self) -> &str { &self.digest }
    pub(super) fn files(&self) -> &[String] { &self.files }
}

impl PluginInventory {
    pub(in crate::ordinary_profile::native) fn skill_component(name: &str) -> bool {
        part(name)
    }

    // Skills use the same Windows leases and Electron-compatible treeDigest
    // order as plugins. The caller already owns the exact selected directory.
    pub(in crate::ordinary_profile::native) fn inspect_skill_tree(
        root: &File, until: Instant, member_allowed: fn(&str) -> bool,
        review: &mut dyn FnMut(String, &File, [u8; 32]) -> Result<()>,
    ) -> Result<(String, impl Fn(Instant) -> bool + Send + Sync + 'static)> {
        let mut tree = TreeLease::new(root.try_clone().map_err(|_| Stale)?)?;
        tree.entries_left = 400; // including directories
        tree.skill = Some(SkillInspection { member_allowed, digests: Vec::new() });
        let mut hash = Sha256::new();
        let mut entries = BTreeMap::new();
        tree.walk(0, "", &mut hash, &mut entries, &Collator::open()?, 0, until)?;
        tree.verify(until)?;
        let inspection = tree.skill.as_ref().ok_or(Stale)?;
        for (name, index) in entries {
            timely(until)?;
            let file = &tree.files.get(index).ok_or(Stale)?.0;
            review(name, file, *inspection.digests.get(index).ok_or(Stale)?)?;
        }
        tree.verify(until)?;
        Ok((format!("{:x}", hash.finalize()), move |deadline| tree.verify(deadline).is_ok()))
    }

    pub(super) fn summary(&self, id: &str, enabled: bool) -> Option<PackageSummary<'_>> {
        let package = self.packages.get(id)?;
        let record = &package.record;
        // Screen once per held snapshot. Typing and scrolling should not
        // rescan all publisher-supplied strings on each frame.
        let labels = package.labels.get_or_init(|| {
            let title = label(&record["display_name"], 200);
            let description = label(&record["description"], 800);
            let version = version(&record["version"]);
            let withheld = [("display_name", title), ("description", description), ("version", version)]
                .into_iter().any(|(field, text)| {
                    text.is_none() && !record[field].is_null() && record[field] != ""
                });
            Labels {
                title: title.map(str::to_owned), description: description.map(str::to_owned),
                version: version.map(str::to_owned), withheld,
            }
        });
        let has = |name: &str| package.files.contains_key(name);
        let manifest_present = match record["manifest_family"].as_str() {
            Some("muse" | "native") => has(".muse-plugin/plugin.json"),
            Some("claude" | "claude-compatible") => has(".claude-plugin/plugin.json"),
            Some("codex" | "codex-compatible") => has(".codex-plugin/plugin.json"),
            _ => has("plugin.json") || has(".muse-plugin/plugin.json")
                || has(".claude-plugin/plugin.json") || has(".codex-plugin/plugin.json"),
        };
        Some(PackageSummary {
            title: labels.title.as_deref(), description: labels.description.as_deref(),
            version: labels.version.as_deref(), family: family(record), files: package.files.len(),
            tree: &package.tree, manifest_present, withheld: labels.withheld,
            contents: package.contents.get().map(Vec::as_slice),
            record_matches: record["enabled"].as_bool() == Some(enabled),
        })
    }

    pub(super) fn packages(&self) -> Result<BTreeMap<String, (String, String, bool)>> {
        self.packages.iter().map(|(id, package)| {
            let enabled = package.record["enabled"].as_bool().ok_or(Unsupported)?;
            Ok((id.clone(), (package.entry.clone(), package.tree.clone(), enabled)))
        }).collect()
    }

    pub(in crate::ordinary_profile::native) fn session_descriptions(&self) -> Result<Vec<String>> {
        let mut descriptions = vec![format!("Inventory SHA-256 {}", self.revision())];
        for (id, package) in &self.packages {
            if !Self::display_part(id) || !package.record["enabled"].is_boolean() {
                return Err(Unsupported);
            }
            let enabled = if package.record["enabled"] == true { "enabled" } else { "disabled" };
            descriptions.push(format!("{id} · {enabled}\nPackage tree SHA-256 {}", package.tree));
        }
        Ok(descriptions)
    }

    // Recognize explicit native rejections only. An enabled, unrecognized or
    // ambiguous decision needs its own verified executable grant.
    pub(in crate::ordinary_profile::native) fn rejections_only(value: &Value) -> bool {
        let Some(entries) = value.as_object().filter(|m| m.len() <= 500) else { return false; };
        entries.iter().all(|(id, decision)| {
            capability(id).is_some() && decision.as_object().is_some_and(|m| m.len() == 2)
                && decision["enabled"] == false && decision["trusted_definition_hash"].as_str()
                    .and_then(|s| s.strip_prefix("sha256:")).is_some_and(hex_digest)
        })
    }

    pub(in crate::ordinary_profile::native) fn read(
        roots: &OrdinarySourceRoots, until: Instant,
    ) -> Result<Self> {
        timely(until)?;
        roots.revalidate()?;
        let home = roots.handles.directories[3].file.try_clone().map_err(|_| Stale)?;
        let mut this = Self {
            roots: roots.clone(),
            tree: TreeLease::new(home)?,
            absent: None,
            packages: BTreeMap::new(),
            revision: "absent".into(),
        };
        this.capture(until)?;
        if !this.current(until) { return Err(Stale); }
        Ok(this)
    }
}

impl TreeLease {
    fn new(root: File) -> Result<Self> {
        stamp(&root)?;
        Ok(Self {
            dirs: vec![DirectoryLease::from_file(root)?],
            files: Vec::new(),
            listings: Vec::new(),
            entries_left: MAX_ENTRIES,
            bytes_left: MAX_BYTES,
            skill: None,
        })
    }

    fn directory(&mut self, parent: usize, name: &str) -> Result<usize> {
        if !part(name) { return Err(Unsupported); }
        let dir = &self.dirs[parent];
        let child = DirectoryLease::from_file(open_relative(&dir.file, name, false, false)?)?;
        stamp(&child.file)?;
        check_parent(&dir.facts, &child.facts)?;
        if child.facts.guid_path.rsplit('\\').next() != Some(name) { return Err(Stale); }
        self.dirs.push(child);
        Ok(self.dirs.len() - 1)
    }

    fn retain(&mut self, file: File, before: [u32; 13]) -> Result<()> {
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        if stamp(&file)? != before { return Err(Stale); }
        self.files.push((file, identity, before));
        Ok(())
    }
}

impl PluginInventory {
    fn capture(&mut self, until: Instant) -> Result<()> {
        let mut parent = 0;
        for name in [".local", "share", "muse", "plugins"] {
            match open_relative(&self.tree.dirs[parent].file, name, false, false) {
                Err(ProfileError::MissingEntry) => {
                    self.absent = Some((parent, name));
                    return Ok(());
                }
                Ok(file) => {
                    let dir = DirectoryLease::from_file(file)?;
                    check_parent(&self.tree.dirs[parent].facts, &dir.facts)?;
                    self.tree.dirs.push(dir);
                    parent = self.tree.dirs.len() - 1;
                }
                Err(e) => return Err(e.into()),
            }
        }
        let Some((file, bytes)) = document(&self.tree.dirs[parent].file, INVENTORY, LIMIT)? else {
            self.absent = Some((parent, INVENTORY));
            return Ok(());
        };
        let before = stamp(&file)?;
        self.tree.retain(file, before)?;
        let doc: Value = serde_json::from_str(checked(&bytes)?).map_err(|_| Unsupported)?;
        let records = doc["plugins"].as_object().filter(|p| p.len() <= 250).ok_or(Unsupported)?;
        let mut trees = BTreeMap::new();
        if !records.is_empty() {
            let cache = self.tree.directory(parent, "cache")?;
            let collator = Collator::open()?;
            for (id, record) in records {
                timely(until)?;
                if !plugin_part(id) || record.get("id").is_some_and(|v| v.as_str() != Some(id.as_str())) {
                    return Err(Unsupported);
                }
                let root = self.cache_child(cache, record["cache_path"].as_str().ok_or(Unsupported)?)?;
                let canonical = normalized_path(&self.tree.dirs[root].file, 0)?;
                let folder = canonical.strip_prefix(r"\\?\").ok_or(Unsupported)?.to_owned();
                let mut hash = Sha256::new();
                let mut files = BTreeMap::new();
                self.tree.walk(root, "", &mut hash, &mut files, &collator, 0, until)?;
                let tree = format!("{:x}", hash.finalize());
                let entry = configuration_digest(&json!({"record":record,"package":tree}))?;
                trees.insert(id.clone(), tree.clone());
                self.packages.insert(id.clone(), Package {
                    record: record.clone(), labels: Default::default(), contents: Default::default(),
                    folder, tree, entry, files,
                });
            }
        }
        self.revision = configuration_digest(&json!({"inventory":doc,"packages":trees}))?;
        Ok(())
    }

    fn cache_child(&mut self, cache: usize, path: &str) -> Result<usize> {
        if path.len() > 4096 { return Err(Unsupported); }
        let spelling = path.replace('/', "\\");
        let relative = match spelling.strip_prefix("plugins\\cache\\") {
            Some(relative) => relative,
            None => {
                let path = spelling.strip_prefix(r"\\?\").unwrap_or(&spelling);
                let canonical = normalized_path(&self.tree.dirs[cache].file, 0)?;
                let base = canonical.strip_prefix(r"\\?\").ok_or(Unsupported)?;
                path.strip_prefix(base).and_then(|p| p.strip_prefix('\\')).ok_or(Unsupported)?
            }
        };
        let mut parent = cache;
        for (index, name) in relative.split('\\').enumerate() {
            if index >= 14 { return Err(Unsupported); }
            parent = self.tree.directory(parent, name)?;
        }
        Ok(parent)
    }
}

impl TreeLease {
    fn walk(&mut self, dir: usize, prefix: &str, hash: &mut Sha256,
        files: &mut BTreeMap<String, usize>, locale: &Collator,
        depth: usize, until: Instant) -> Result<()> {
        timely(until)?;
        if depth > 64 { return Err(Unsupported); }
        let before = stamp(&self.dirs[dir].file)?;
        let names = listing(&self.dirs[dir], self.entries_left, until, self.skill.is_some())?;
        self.entries_left -= names.len();
        let mut sorted = Vec::with_capacity(names.len());
        for (name, &directory) in &names {
            timely(until)?;
            sorted.push((locale.key(name)?, name, directory));
        }
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        if sorted.windows(2).any(|rows| rows[0].0 == rows[1].0) { return Err(Unsupported); }
        for (_, name, directory) in sorted {
            timely(until)?;
            let key = format!("{prefix}/{name}");
            if key.len() > 4096 { return Err(Unsupported); }
            if let Some(skill) = &self.skill {
                // Check directories before descending, even if empty. A rejected
                // entry must never be opened just to calculate a fingerprint.
                if !(skill.member_allowed)(&key[1..]) || (!directory && self.files.len() >= 200) {
                    return Err(Unsupported);
                }
            }
            if directory {
                hash.update(serde_json::to_vec(&("directory", &key)).map_err(|_| Unsupported)?);
                hash.update(b"\n");
                let child = self.directory(dir, name)?;
                self.walk(child, &key, hash, files, locale, depth + 1, until)?;
            } else {
                let file = nt_open_shared(Some(&self.dirs[dir].file), name, false, true, Some(1))?;
                let original = stamp(&file)?;
                let observed = observe_root(&file)?;
                check_regular(&file, observed.identity)?;
                check_parent(&self.dirs[dir].facts, &observed)?;
                if observed.guid_path.rsplit('\\').next() != Some(name.as_str()) { return Err(Stale); }
                let size = file.metadata().map_err(|_| Stale)?.len();
                self.bytes_left = self.bytes_left.checked_sub(size).ok_or(Unsupported)?;
                let mut digest = Sha256::new();
                let mut block = Zeroizing::new(vec![0u8; size.min(128 * 1024) as usize]);
                let mut offset = 0;
                while offset < size {
                    timely(until)?;
                    let limit = (size - offset).min(block.len() as u64) as usize;
                    let count = file.seek_read(&mut block[..limit], offset).map_err(|_| Stale)?;
                    if count == 0 { return Err(Stale); }
                    digest.update(&block[..count]);
                    offset += count as u64;
                }
                if files.insert(key[1..].to_owned(), self.files.len()).is_some() {
                    return Err(Unsupported);
                }
                self.retain(file, original)?;
                let digest = digest.finalize();
                let content = format!("{digest:x}");
                if let Some(skill) = &mut self.skill { skill.digests.push(digest.into()); }
                hash.update(serde_json::to_vec(&("file", &key, size, content)).map_err(|_| Unsupported)?);
                hash.update(b"\n");
            }
        }
        self.listings.push((dir, before, names));
        Ok(())
    }

    fn verify(&self, until: Instant) -> Result<()> {
        timely(until)?;
        for dir in &self.dirs {
            timely(until)?;
            dir.revalidate()?;
        }
        for (file, id, original) in &self.files {
            timely(until)?;
            check_regular(file, *id)?;
            if stamp(file)? != *original { return Err(Stale); }
        }
        for (dir, original, names) in &self.listings {
            timely(until)?;
            let directory = &self.dirs[*dir];
            if listing(directory, names.len(), until, self.skill.is_some())? != *names
                || stamp(&directory.file)? != *original
            {
                return Err(Stale);
            }
        }
        timely(until)
    }
}

impl PluginInventory {
    pub(in crate::ordinary_profile::native) fn current(&self, until: Instant) -> bool {
        self.verify(until).is_ok()
    }

    fn verify(&self, until: Instant) -> Result<()> {
        timely(until)?;
        self.roots.revalidate()?;
        if let Some((parent, name)) = self.absent {
            if !matches!(open_relative(&self.tree.dirs[parent].file, name, false, name == INVENTORY),
                Err(ProfileError::MissingEntry))
            {
                return Err(Stale);
            }
        }
        self.tree.verify(until)
    }

    pub(in crate::ordinary_profile::native) fn revision(&self) -> &str {
        &self.revision
    }

    pub(in crate::ordinary_profile::native) fn len(&self) -> usize {
        self.packages.len()
    }

    pub(in crate::ordinary_profile::native) fn record(&self, id: &str) -> Option<(&Value, &str)> {
        let package = self.packages.get(id)?;
        Some((&package.record, &package.folder))
    }

    // Command/source strings from CLI output are strictly lookup keys in
    // the already hashed package. Never open a path supplied by a plugin.
    fn source(&self, id: &str, relative: &str) -> Result<&File> {
        let package = self.packages.get(id).ok_or(Stale)?;
        let index = package.files.get(relative).ok_or(Unsupported)?;
        let (file, identity, original) = self.tree.files.get(*index).ok_or(Stale)?;
        check_regular(file, *identity)?;
        if stamp(file)? != *original { return Err(Stale); }
        Ok(file)
    }

    pub(super) fn has_source(&self, id: &str, relative: &str) -> bool {
        self.packages.get(id).is_some_and(|p| p.files.contains_key(relative))
    }

    pub(in crate::ordinary_profile::native) fn source_json(
        &self, id: &str, relative: &str,
    ) -> Result<Value> {
        let file = self.source(id, relative)?;
        let bytes = Zeroizing::new(bounded_bytes(file, 131_072)?);
        serde_json::from_str(checked(&bytes)?).map_err(|_| Unsupported)
    }

    pub(in crate::ordinary_profile::native) fn source_matches(
        &self, id: &str, relative: &str, absolute: &str,
    ) -> bool {
        let Ok(file) = self.source(id, relative) else { return false };
        let path = absolute.replace('/', "\\");
        let expected = path.strip_prefix(r"\\?\").unwrap_or(&path);
        normalized_path(file, 0).is_ok_and(|actual| actual.strip_prefix(r"\\?\") == Some(expected))
    }

    pub(in crate::ordinary_profile::native) fn display_part(part: &str) -> bool {
        plugin_part(part) && !sensitive(part)
            && part.split('/').all(|s| !s.is_empty() && s != ".")
    }

    // A Windows package member may have spaces even though IDs cannot.
    // Screen the whole spelling as well as individual components to avoid
    // turning a credential or an ambiguous filename into review text.
    pub(in crate::ordinary_profile::native) fn executable_member(member: &str) -> bool {
        if Self::display_part(member) { return true; }
        member.len() <= 200 && !sensitive(member)
            && member.split('/').all(|part| {
                ordinary_discovery_packages::safe_part(part)
                    && part.split(' ').all(plugin_part)
            })
    }

    pub(in crate::ordinary_profile::native) fn plain_status(text: &str) -> bool {
        text.len() <= 1000 && !sensitive(text) && text.bytes().all(|b|
            b.is_ascii_alphanumeric() || b" .,_-!()".contains(&b))
    }

    pub(super) fn rows(
        &self, settings: &[u8], reviews: Option<&[u8]>, settings_path: &str,
    ) -> Result<(Vec<Row>, usize)> {
        let config: Value = serde_json::from_str(checked(settings)?).map_err(|_| Unsupported)?;
        let reviews: Value = match reviews {
            Some(bytes) => serde_json::from_str(checked(bytes)?).map_err(|_| Unsupported)?,
            None => json!({"version":1,"mcp":{},"plugins":null}),
        };
        if reviews["version"].as_f64() != Some(1.0) || !reviews["mcp"].is_object() {
            return Err(Unsupported);
        }
        let mut ids = BTreeSet::new();
        for records in [&config["runtime_capabilities"], &reviews["pluginMcp"], &reviews["pluginHooks"]] {
            if records.is_null() { continue; }
            let entries = records.as_object().filter(|m| m.len() <= 500).ok_or(Unsupported)?;
            ids.extend(entries.keys().map(String::as_str));
        }
        let mut rows = Vec::new();
        let mut withheld = 0;
        for id in ids {
            let Some((plugin, kind, member)) = capability(id) else {
                withheld += 1;
                continue;
            };
            let (key, other) = if kind == "hook" {
                ("pluginHooks", "pluginMcp")
            } else {
                ("pluginMcp", "pluginHooks")
            };
            if !Self::display_part(plugin) || !Self::display_part(member) || reviews[other].get(id).is_some() {
                withheld += 1;
                continue;
            }
            let decision = config["runtime_capabilities"].get(id);
            let grant = reviews[key].get(id);
            let mut row = Row {
                plugin_id: plugin.to_owned(),
                origin: "No installed plugin record",
                stable_id: id.to_owned(),
                kind,
                capability_id: member.to_owned(),
                enabled: false,
                definition_hash: None,
                record_hash: None,
                grant_present: grant.is_some(),
                grant_matches: false,
                grant_entry_hash: None,
                grant_record_hash: None,
                grant_path_matches: false,
                installed: self.packages.contains_key(plugin),
                plugin_enabled: false,
                entry_hash: None,
                package_hash: None,
            };
            if let Some(package) = self.packages.get(plugin) {
                row.origin = family(&package.record);
                row.plugin_enabled = package.record["enabled"] == true;
                row.entry_hash = Some(package.entry.clone());
                row.package_hash = Some(package.tree.clone());
            }
            if let Some(decision) = decision {
                let valid = decision.as_object().is_some_and(|m| m.len() == 2)
                    && decision["enabled"].is_boolean()
                    && decision["trusted_definition_hash"].as_str()
                        .and_then(|s| s.strip_prefix("sha256:")).is_some_and(hex_digest);
                if !valid {
                    withheld += 1;
                    continue;
                }
                row.enabled = decision["enabled"] == true;
                row.definition_hash = decision["trusted_definition_hash"].as_str().map(str::to_owned);
                row.record_hash = Some(configuration_digest(decision)?);
            }
            if let Some(grant) = grant {
                let entry = grant["entry"].as_str().filter(|s| hex_digest(s));
                let record = grant["record"].as_str().filter(|s| hex_digest(s));
                let path = grant["settingsPath"].as_str();
                if !grant.as_object().is_some_and(|m| m.len() == 3)
                    || entry.is_none() || record.is_none() || path.is_none()
                {
                    withheld += 1;
                    continue;
                }
                row.grant_entry_hash = entry.map(str::to_owned);
                row.grant_record_hash = record.map(str::to_owned);
                row.grant_path_matches = !settings_path.is_empty() && path == Some(settings_path);
                row.grant_matches = row.enabled && row.installed && row.grant_path_matches
                    && reviews["plugins"].as_str() == Some(self.revision())
                    && row.grant_entry_hash == row.entry_hash && row.grant_record_hash == row.record_hash;
            }
            rows.push(row);
        }
        Ok((rows, withheld))
    }
}
