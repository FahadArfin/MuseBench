//! Reusable hook templates in the ordinary app data directory. These records
//! never write project settings or grant a command permission to run.
use super::*;
use musebench_core::work::{document::js_whitespace, json::js_stringify};
use serde::{Deserialize, Serialize};

const SLOT: &str = "hook-presets.json";
const LOCK_FILE: &str = "hook-presets.json.lock";
const MAX_BYTES: usize = 1024 * 1024;
const MAX_PRESETS: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectHook {
    pub id: String,
    pub event: String,
    pub command: String,
    pub timeout: u32,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HookPreset {
    pub id: String,
    pub name: String,
    pub hooks: Vec<ProjectHook>,
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: u8,
    items: Vec<HookPreset>,
}

// Match src/shared/native-hooks.mjs, including disabled entries. Keep the
// original order and validate the untrimmed length in JavaScript code units.
pub fn validate_project_hooks(mut items: Vec<ProjectHook>) -> Result<Vec<ProjectHook>> {
    if items.len() > 6 {
        return Err(Unsupported);
    }
    let mut ids = BTreeSet::new();
    for item in &mut items {
        if item.id.len() > 80 || !item.id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
            || !item.id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            || !ids.insert(item.id.clone())
            || !matches!(item.event.as_str(), "UserPromptSubmit" | "Stop")
            || item.command.encode_utf16().count() > 1500
            || item.command.contains(['\0', '\r', '\n'])
            || !(1..=30).contains(&item.timeout)
        {
            return Err(Unsupported);
        }
        let command = item.command.trim_matches(js_whitespace);
        if command.is_empty() {
            return Err(Unsupported);
        }
        item.command = command.to_owned();
    }
    Ok(items)
}

fn valid_preset_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(i, ch)| {
        if matches!(i, 8 | 13 | 18 | 23) { ch == b'-' } else { ch.is_ascii_hexdigit() }
    })
}

fn uuid() -> Result<String> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|_| Unsupported)?;
    nonce[6] = (nonce[6] & 0x0f) | 0x40;
    nonce[8] = (nonce[8] & 0x3f) | 0x80;
    let raw = hex(&nonce);
    Ok(format!("{}-{}-{}-{}-{}", &raw[..8], &raw[8..12], &raw[12..16], &raw[16..20], &raw[20..]))
}

fn normalize(mut document: Document) -> Result<Document> {
    if document.version != 1 || document.items.len() > MAX_PRESETS {
        return Err(Unsupported);
    }
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    for preset in &mut document.items {
        let name = preset.name.trim_matches(js_whitespace);
        if !valid_preset_id(&preset.id) || !ids.insert(preset.id.clone())
            || name.is_empty() || preset.name.encode_utf16().count() > 80
            || preset.name.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
            || !names.insert(name.to_lowercase())
        {
            return Err(Unsupported);
        }
        preset.name = name.to_owned();
        preset.hooks = validate_project_hooks(std::mem::take(&mut preset.hooks))?;
    }
    Ok(document)
}

// The shared JS configuration digest sorts object keys, preserving array order.
fn revision(items: &[HookPreset]) -> Result<[u8; 32]> {
    let mut value = serde_json::to_value(items).map_err(|_| Unsupported)?;
    value.sort_all_objects();
    let canonical = js_stringify(&value).map_err(|_| Unsupported)?;
    Ok(Sha256::digest(canonical.as_bytes()).into())
}

pub struct SavedHookPresets {
    roots: OrdinarySourceRoots,
    source: Option<(Identity, [u8; 32])>,
    revision: [u8; 32],
    items: Vec<HookPreset>,
}

fn current(roots: &OrdinarySourceRoots, until: Instant) -> Result<()> {
    if Instant::now() >= until {
        return Err(Stale);
    }
    roots.revalidate()?;
    Ok(())
}

// Keep a no-write/no-delete handle when checking the old slot during a save.
// A missing document and an explicitly saved empty list are distinct sources.
fn snapshot(roots: &OrdinarySourceRoots, until: Instant) -> Result<(SavedHookPresets, Option<File>)> {
    current(roots, until)?;
    let parent = &roots.handles.directories[0].file;
    let (source, items, held) = match ordinary_discovery_packages::regular(parent, SLOT, MAX_BYTES) {
        Ok((file, bytes)) => {
            let identity = file_identity(&file)?;
            let document = normalize(serde_json::from_slice(&bytes).map_err(|_| Unsupported)?)?;
            check_regular(&file, identity)?;
            (Some((identity, Sha256::digest(&bytes).into())), document.items, Some(file))
        }
        Err(ProfileError::MissingEntry) => (None, Vec::new(), None),
        Err(_) => return Err(Unsupported),
    };
    let revision = revision(&items)?;
    current(roots, until)?;
    Ok((SavedHookPresets { roots: roots.clone(), source, revision, items }, held))
}

impl SavedHookPresets {
    pub fn read(profile: Arc<OrdinaryProfile>, until: Instant) -> Result<Self> {
        if Instant::now() >= until { return Err(Stale); }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        Ok(snapshot(&roots, until)?.0)
    }

    pub fn items(&self) -> &[HookPreset] {
        &self.items
    }

    pub fn save(self, id: Option<&str>, name: &str, hooks: Vec<ProjectHook>, until: Instant) -> Result<Self> {
        let mut next = self.items.clone();
        let name = name.to_owned();
        match id {
            Some(id) => {
                let preset = next.iter_mut().find(|p| p.id == id).ok_or(Stale)?;
                preset.name = name;
                preset.hooks = hooks;
            }
            None => next.push(HookPreset { id: uuid()?, name, hooks }),
        }
        self.commit(next, until)
    }

    pub fn remove(self, id: &str, until: Instant) -> Result<Self> {
        let mut next = self.items.clone();
        let index = next.iter().position(|preset| preset.id == id).ok_or(Stale)?;
        next.remove(index);
        self.commit(next, until)
    }

    fn commit(self, items: Vec<HookPreset>, until: Instant) -> Result<Self> {
        let document = normalize(Document { version: 1, items })?;
        let mut output = serde_json::to_vec_pretty(&document).map_err(|_| Unsupported)?;
        output.push(b'\n');
        if output.len() > MAX_BYTES { return Err(Unsupported); }
        current(&self.roots, until)?;
        let parent = &self.roots.handles.directories[0].file;
        // FILE_CREATE, not OPEN_ALWAYS. Never take over an existing lock or
        // remove a stale file by name. The exclusive handle owns its deletion.
        let lock = ordinary_appearance_store::open_fixed(parent, LOCK_FILE, true).map_err(|_| Stale)?;
        mark_delete_on_close(&lock).map_err(|_| Unknown)?;
        let (before, held) = snapshot(&self.roots, until)?;
        if before.source != self.source || before.revision != self.revision {
            return Err(Stale);
        }
        let temp = format!("{SLOT}.{}.tmp", uuid()?);
        let mut stage = ordinary_appearance_store::open_fixed(parent, &temp, true)?;
        let staged = (|| -> Result<(Identity, String)> {
            let id = file_identity(&stage)?;
            check_regular(&stage, id)?;
            let path = normalized_path(&stage, 0)?;
            stage.write_all(&output).and_then(|_| stage.sync_all()).map_err(|_| Unsupported)?;
            check_regular(&stage, id)?;
            if let (Some(source), Some((old, _))) = (&held, self.source) {
                check_regular(source, old)?;
            }
            current(&self.roots, until)?;
            Ok((id, path))
        })();
        let (expected, stage_path) = match staged {
            Ok(data) => data,
            Err(error) => {
                mark_delete_on_close(&stage).map_err(|_| Unknown)?;
                return Err(error);
            }
        };
        // Release the old file only for its atomic sibling replacement. On
        // first creation, a slot appearing after review must not be clobbered.
        drop(held);
        if ordinary_appearance_store::publish_hook_presets(&stage, self.source.is_some()).is_err() {
            if normalized_path(&stage, 0).is_ok_and(|path| path == stage_path) {
                mark_delete_on_close(&stage).map_err(|_| Unknown)?;
                return Err(Stale);
            }
            return Err(Unknown);
        }
        drop(stage);
        let (after, _published) = snapshot(&self.roots, until).map_err(|_| Unknown)?;
        if after.source != Some((expected, Sha256::digest(&output).into())) || after.items != document.items {
            return Err(Unknown);
        }
        drop(lock);
        Ok(after)
    }
}
