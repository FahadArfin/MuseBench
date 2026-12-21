use super::*;
use serde_json::value::RawValue;
use std::collections::BTreeMap;

const REVIEW: &str = "extension-reviews.json";
const LIMIT: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct ProjectDeclaration {
    pub origin: String,
    pub name: String,
    pub transport: String,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledPlugin {
    pub id: String,
    pub enabled: bool,
    pub manifest: bool,
    pub capabilities: Vec<(String, usize)>,
}
pub struct ConfiguredServer {pub name:String,pub transport:&'static str,pub enabled:bool,pub origin:Option<String>}
pub struct SavedCustomize {
    pub(super) skill_owner: Arc<()>,
    guidance: Option<OrdinarySavedGuidance>,
    roots:OrdinarySourceRoots,
    pub declarations: Vec<ProjectDeclaration>,
    pub declarations_available: bool,
    pub withheld: usize,
    pub plugins: Option<Vec<InstalledPlugin>>,
    pub configured_servers:Option<Vec<ConfiguredServer>>,
    pub project_record: bool,
    pub mcp_record: bool,
    slot: Option<[u8; 32]>,
    slot_identity: Option<Identity>,
    hooks_reviewed: std::sync::atomic::AtomicBool,
    uncertain: bool,
}

fn document(parent: &File, name: &str, limit: usize) -> Result<Option<(File, Vec<u8>)>> {
    match ordinary_discovery_packages::regular(parent, name, limit) {
        Ok(entry) => Ok(Some(entry)),
        Err(ProfileError::MissingEntry) => Ok(None),
        Err(_) => Err(Unsupported),
    }
}
fn optional_dir(parent: &File, name: &str) -> Result<Option<File>> {
    match open_render_directory(parent, name, false) {
        Ok(f) => Ok(Some(f)),
        Err(ProfileError::MissingEntry) => Ok(None),
        Err(_) => Err(Unsupported),
    }
}
fn public_name(s: &str) -> bool {
    let b = s.as_bytes();
    if b.is_empty()
        || b.len() > 80
        || !b[0].is_ascii_alphabetic()
        || !b
            .iter()
            .all(|v| v.is_ascii_alphanumeric() || b"_. -".contains(v))
    {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    if [
        "sk-",
        "ghp_",
        "github_pat_",
        "xoxb-",
        "xoxa-",
        "xoxp-",
        "xoxr-",
        "xoxs-",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
    {
        return false;
    }
    if [
        "token",
        "secret",
        "password",
        "apikey",
        "api_key",
        "api-key",
        "api.key",
        "api key",
        "bearer",
        "credential",
    ]
    .iter()
    .any(|w| lower.contains(w))
    {
        return false;
    }
    !b.split(|v| !v.is_ascii_alphanumeric())
        .any(|s| s.len() >= 25)
}
fn declarations(root: &File) -> Result<(Vec<ProjectDeclaration>, usize)> {
    let overlay = document(root, ".mcp.json", LIMIT)?;
    let muse = optional_dir(root, ".muse")?;
    let settings = match &muse {
        Some(f) => document(f, "settings.json", LIMIT)?,
        None => None,
    };
    let mut rows = Vec::new();
    let mut withheld = 0;
    for (origin, data, config) in [
        ("Project MCP file", &overlay, false),
        ("Project Muse settings", &settings, true),
    ] {
        let Some((_, bytes)) = data else {
            continue;
        };
        let doc: Value =
            serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(bytes))
                .map_err(|_| Unsupported)?;
        let keys = doc.as_object().ok_or(Unsupported)?;
        let key = if config {
            if keys.contains_key("mcpServers") && keys.contains_key("mcp_servers") {
                return Err(Unsupported);
            }
            if keys.contains_key("mcpServers") {
                "mcpServers"
            } else {
                "mcp_servers"
            }
        } else {
            "mcpServers"
        };
        let Some(map) = keys.get(key) else {
            if config {
                continue;
            }
            return Err(Unsupported);
        };
        let map = map
            .as_object()
            .filter(|v| v.len() <= 250)
            .ok_or(Unsupported)?;
        for (name, entry) in map {
            if !public_name(name) || !entry.is_object() {
                withheld += 1;
                continue;
            }
            let command = entry["command"].as_str().filter(|v| !v.is_empty());
            let url = entry["url"].as_str().filter(|v| !v.is_empty());
            let transport = entry
                .get("type")
                .filter(|v| !v.is_null())
                .or_else(|| entry.get("transport").filter(|v| !v.is_null()))
                .map(|v| v.as_str().unwrap_or("unknown"))
                .unwrap_or(if command.is_some() {
                    "stdio"
                } else {
                    "streamable-http"
                });
            let none = |v: &Value| {
                v.is_null() || v == false || v.as_str() == Some("") || v.as_f64() == Some(0.)
            };
            let kind = if transport == "stdio" && command.is_some() && none(&entry["url"]) {
                "stdio"
            } else if (transport == "streamable-http"
                || (entry["type"].is_null() && transport == "streamable_http"))
                && url.is_some()
                && none(&entry["command"])
            {
                "streamable-http"
            } else {
                "unknown"
            };
            rows.push(ProjectDeclaration {
                origin: origin.into(),
                name: name.clone(),
                transport: kind.into(),
            });
        }
    }
    rows.sort_by_cached_key(|v| {
        (
            v.origin.clone(),
            v.name.to_ascii_lowercase(),
            v.name.clone(),
        )
    });
    withheld += rows.len().saturating_sub(50);
    rows.truncate(50);
    Ok((rows, withheld))
}

fn configured_servers(roots:&OrdinarySourceRoots)->Result<Vec<ConfiguredServer>>{
    let Some(config)=optional_dir(&roots.handles.directories[3].file,".config")?else{return Ok(vec![]);};
    let Some(muse)=optional_dir(&config,"muse")?else{return Ok(vec![]);};
    let Some((_file,bytes))=document(&muse,"settings.json",LIMIT)?else{return Ok(vec![]);};
    let doc:Value=serde_json::from_slice(bytes.strip_prefix(&[239,187,191]).unwrap_or(&bytes)).map_err(|_|Unsupported)?;
    let fields=doc.as_object().ok_or(Unsupported)?;
    if fields.contains_key("mcpServers")&&fields.contains_key("mcp_servers"){return Err(Unsupported);}
    let Some(value)=fields.get("mcpServers").or_else(||fields.get("mcp_servers"))else{return Ok(vec![]);};
    let servers=value.as_object().filter(|v|v.len()<=250).ok_or(Unsupported)?;
    let mut rows=Vec::new();
    for (name,entry) in servers{
        if !public_name(name)||!entry.is_object(){return Err(Unsupported);}
        let transport=entry.get("type").filter(|v|!v.is_null()).or_else(||entry.get("transport").filter(|v|!v.is_null()))
            .map(|v|v.as_str().unwrap_or("unknown")).unwrap_or(if entry["command"].as_str().is_some_and(|s|!s.is_empty()){"stdio"}else{"streamable-http"});
        let kind=if transport=="stdio"{"stdio"}else if matches!(transport,"streamable_http"|"streamable-http"){"streamable-http"}else{"unknown"};
        // URL paths, launch arguments, environment values and authorization headers remain private.
        let origin=entry["url"].as_str().and_then(|s|url::Url::parse(s).ok()).filter(|v|matches!(v.scheme(),"http"|"https")&&v.has_host()).map(|v|v.origin().ascii_serialization());
        rows.push(ConfiguredServer{name:name.clone(),transport:kind,enabled:entry["enabled"]!=false,origin});
    }
    roots.revalidate()?;Ok(rows)
}
fn installed(roots: &OrdinarySourceRoots, until: Instant) -> Result<Vec<InstalledPlugin>> {
    let mut path = roots.handles.directories[3]
        .file
        .try_clone()
        .map_err(|_| Unsupported)?;
    for name in [".local", "share", "muse", "plugins"] {
        let Some(next) = optional_dir(&path, name)? else {
            return Ok(vec![]);
        };
        path = next;
    }
    let Some((_inventory, bytes)) = document(&path, "installed.json", 256 * 1024)? else {
        return Ok(vec![]);
    };
    let doc: Value = serde_json::from_slice(&bytes).map_err(|_| Unsupported)?;
    let plugins = doc["plugins"]
        .as_object()
        .filter(|v| v.len() <= 250)
        .ok_or(Unsupported)?;
    if plugins.is_empty() {
        return Ok(vec![]);
    }
    let cache = optional_dir(&path, "cache")?.ok_or(Unsupported)?;
    let mut rows = Vec::new();
    for (id, r) in plugins {
        if Instant::now() >= until {
            return Err(Unsupported);
        }
        if (r.get("id").is_some() && r["id"] != *id) || !cli_skills::id_ok(id) {
            return Err(Unsupported);
        }
        let p = r["cache_path"].as_str().ok_or(Unsupported)?;
        let spelling = p.replace('/', "\\");
        let requested = spelling.strip_prefix(r"\\?\").unwrap_or(&spelling);
        let parts: Vec<_> = requested.split('\\').collect();
        let remaining = if parts.starts_with(&["plugins", "cache"]) {
            &parts[2..]
        } else {
            let actual = normalized_path(&cache, 0)?;
            let canonical = actual.strip_prefix(r"\\?\").ok_or(Unsupported)?;
            let prefix: Vec<_> = canonical.split('\\').collect();
            if parts.len() <= prefix.len()
                || !prefix.iter().zip(&parts).all(|(a, b)| same_path(a, b))
            {
                return Err(Unsupported);
            }
            &parts[prefix.len()..]
        };
        if remaining.is_empty()
            || remaining.len() > 14
            || p.len() > 4096
            || !remaining
                .iter()
                .all(|s| ordinary_discovery_packages::safe_part(s))
        {
            return Err(Unsupported);
        }
        let mut dir = cache.try_clone().map_err(|_| Unsupported)?;
        for part in remaining {
            dir = optional_dir(&dir, part)?.ok_or(Unsupported)?;
        }
        // Inspect static package declarations only. The official CLI separately validates packages.
        let mut manifest = None;
        for folder in [".muse-plugin", ".claude-plugin", ".codex-plugin"] {
            if let Some(child) = optional_dir(&dir, folder)? {
                if let Some(doc) = document(&child, "plugin.json", 128 * 1024)? {
                    manifest = Some(doc);
                    break;
                }
            }
        }
        if manifest.is_none() {
            manifest = document(&dir, "plugin.json", 128 * 1024)?;
        }
        let mut capabilities = Vec::new();
        if let Some((_, body)) = &manifest {
            let value: Value = serde_json::from_slice(body).map_err(|_| Unsupported)?;
            if !value.is_object() {
                return Err(Unsupported);
            }
            if let Some(caps) = value["capabilities"].as_object() {
                for (kind, entries) in caps {
                    if public_name(kind) {
                        if let Some(a) = entries.as_array().filter(|v| !v.is_empty()) {
                            capabilities.push((kind.clone(), a.len()));
                        }
                    }
                }
            }
        }
        rows.push(InstalledPlugin {
            id: id.clone(),
            enabled: r["enabled"] == true,
            manifest: manifest.is_some(),
            capabilities,
        });
    }
    roots.revalidate()?;
    Ok(rows)
}

type Members<'a> = BTreeMap<String, &'a RawValue>;
fn map<'a>(text: &'a str) -> Result<Members<'a>> {
    use serde::de::{Error, MapAccess, Visitor};
    use serde::Deserializer;
    struct Unique;
    impl<'de> Visitor<'de> for Unique {
        type Value = Members<'de>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a unique review record")
        }
        fn visit_map<A: MapAccess<'de>>(
            self,
            mut access: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut fields = Members::new();
            while let Some((key, value)) = access.next_entry::<String, &'de RawValue>()? {
                if fields.insert(key, value).is_some() {
                    return Err(A::Error::custom("duplicate review key"));
                }
            }
            Ok(fields)
        }
    }
    let mut parser = serde_json::Deserializer::from_str(text);
    let fields = parser.deserialize_map(Unique).map_err(|_| Unsupported)?;
    parser.end().map_err(|_| Unsupported)?;
    Ok(fields)
}
fn project_key(g: &OrdinarySavedGuidance) -> Result<&str> {
    let path = g.workspace.as_ref().ok_or(Stale)?.cwd.to_str().ok_or(Unsupported)?;
    Ok(path.strip_prefix(r"\\?\").unwrap_or(path))
}
fn reviews(bytes: &[u8], project: &str) -> Result<(bool, bool, Vec<u8>)> {
    let text = std::str::from_utf8(bytes).map_err(|_| Unsupported)?;
    let top = map(text)?;
    if top
        .get("version")
        .and_then(|v| serde_json::from_str::<f64>(v.get()).ok())
        != Some(1.0)
        || !top.get("mcp").is_some_and(|v| map(v.get()).is_ok())
    {
        return Err(Unsupported);
    }
    let mut result = bytes.to_owned();
    let mut marks = [false; 2];
    let mut changes = Vec::new();
    for (i, key) in ["projects", "projectMcp"].into_iter().enumerate() {
        let Some(raw) = top.get(key) else {
            continue;
        };
        let mut member = map(raw.get())?;
        if member.remove(project).is_some() {
            marks[i] = true;
            let start = raw.get().as_ptr() as usize - text.as_ptr() as usize;
            changes.push((
                start,
                start + raw.get().len(),
                serde_json::to_vec(&member).map_err(|_| Unsupported)?,
            ));
        }
    }
    changes.sort_by_key(|p| std::cmp::Reverse(p.0));
    for (a, b, v) in changes {
        result.splice(a..b, v);
    }
    Ok((marks[0], marks[1], result))
}
impl SavedCustomize {
    pub fn profile_only(profile:Arc<OrdinaryProfile>,until:Instant)->Result<Self>{
        let roots=OrdinarySourceRoots::prepare(profile)?;
        let plugins=installed(&roots,until).ok();let configured_servers=configured_servers(&roots).ok();
        roots.revalidate()?;if Instant::now()>=until{return Err(Unsupported);}
        Ok(Self{roots,skill_owner:Arc::new(()),guidance:None,declarations:vec![],declarations_available:false,withheld:0,plugins,configured_servers,
            project_record:false,mcp_record:false,slot:None,slot_identity:None,
            hooks_reviewed:Default::default(),uncertain:false})
    }
    pub fn open(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        until: Instant,
    ) -> Result<Self> {
        let guidance = OrdinarySavedGuidance::open(
            profile,
            project,
            task,
            SavedGuidanceField::Project,
            until,
        )?;
        let workspace=guidance.workspace.as_ref().ok_or(Stale)?;
        let root = if let Some(last) = workspace.held.last() {
            &last.file
        } else {
            let mut selected = None;
            for dir in &guidance.roots.handles.directories[1..=2] {
                if normalized_path(&dir.file, 0)?
                    == workspace.cwd.to_str().ok_or(Unsupported)?
                {
                    selected = Some(&dir.file);
                    break;
                }
            }
            selected.ok_or(Unsupported)?
        };
        let projection = declarations(root);
        let declarations_available = projection.is_ok();
        let (declarations, withheld) = projection.unwrap_or_default();
        let plugins = installed(&guidance.roots, until).ok();
        let configured_servers=configured_servers(&guidance.roots).ok();
        let original = document(&guidance.roots.handles.directories[0].file, REVIEW, LIMIT)?;
        let slot = original.as_ref().map(|(_, b)| Sha256::digest(b).into());
        let slot_identity = original.as_ref().map(|(file, _)| file_identity(file)).transpose()?;
        let (project_record, mcp_record) = match &original {
            Some((_, b)) => {
                let (a, b, _) = reviews(b, project_key(&guidance)?)?;
                (a, b)
            }
            None => (false, false),
        };
        let (_, _, _, basis) = read_closed_db(&guidance.roots, until, |db| {
            review(db, project, task, SavedGuidanceField::Project)
        })?;
        if basis != guidance.basis {
            return Err(Stale);
        }
        Ok(Self {
            skill_owner: Arc::new(()),
            roots:guidance.roots.clone(),guidance:Some(guidance),
            declarations,
            declarations_available,
            withheld,
            plugins,
            configured_servers,
            project_record,
            mcp_record,
            slot,
            slot_identity,
            hooks_reviewed: Default::default(),
            uncertain: false,
        })
    }
    pub fn revoke(&mut self, until: Instant) -> Result<()> {
        if self.uncertain || !(self.project_record || self.mcp_record) {
            return Err(Stale);
        }
        self.hooks_reviewed.store(false, Ordering::Release);
        let g = self.guidance.as_ref().ok_or(Stale)?;
        let _exclusive = exec_turn::offline_slot(&g.roots)?;
        let workspace=g.workspace.as_ref().ok_or(Stale)?;
        g.roots.check_project_workspace(workspace)?;
        let slot = self.slot.ok_or(Stale)?;
        let project = project_key(g)?;
        let mut changed = false;
        let result = read_closed_db(&g.roots, until, |db| {
            if review(db, g.project.as_deref().ok_or(Stale)?, g.task.as_deref(), g.field)? != g.basis {
                return Err(Stale);
            }
            let parent = &g.roots.handles.directories[0].file;
            let (old, bytes) = document(parent, REVIEW, LIMIT)?.ok_or(Stale)?;
            if Some(file_identity(&old)?) != self.slot_identity || <[u8; 32]>::from(Sha256::digest(&bytes)) != slot {
                return Err(Stale);
            }
            let (a, b, output) = reviews(&bytes, project)?;
            if (a, b) != (self.project_record, self.mcp_record) {
                return Err(Stale);
            }
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).map_err(|_| Unsupported)?;
            let mut stage = ordinary_appearance_store::open_fixed(
                parent,
                &format!(".project-reviews-{:032x}.tmp", u128::from_be_bytes(nonce)),
                true,
            )?;
            let expected = file_identity(&stage)?;
            check_regular(&stage, expected)?;
            if stage
                .write_all(&output)
                .and_then(|_| stage.sync_all())
                .is_err()
                || g.roots.check_project_workspace(workspace).is_err()
                || Instant::now() >= until
            {
                let _ = mark_delete_on_close(&stage);
                return Err(Stale);
            }
            // The profile and selected SQLite image remain pinned. Hold the existing
            // no-write/no-delete source until the immediately following atomic rename.
            drop(old);
            changed = true;
            ordinary_appearance_store::replace_extension_reviews(&stage).map_err(|_| Unknown)?;
            drop(stage);
            let (verify, after) = document(parent, REVIEW, LIMIT)?.ok_or(Unknown)?;
            check_regular(&verify, expected)?;
            if after != output {
                return Err(Unknown);
            }
            Ok(())
        });
        match result {
            Ok(_) => {
                self.project_record = false;
                self.mcp_record = false;
                self.slot = None;
                self.slot_identity = None;
                Ok(())
            }
            Err(_) if changed => {
                self.uncertain = true;
                Err(Unknown)
            }
            Err(e) => Err(e),
        }
    }
}

mod project_hooks { include!("closed_customize_hooks.rs"); }
mod profile_servers { include!("closed_customize_servers.rs"); }
mod plugin_inspect { include!("closed_plugin_inspect.rs"); }
pub use plugin_inspect::CliPluginInspection;
pub use profile_servers::{ServerAction, ServerDraft, ServerReview, ServerRow};
pub use profile_servers::ProjectInstructionReview;
pub use profile_servers::ProjectMcpReview;
pub use profile_servers::{DiscoveryCatalog, DiscoveryRow, DiscoverySignIn, DiscoveryLogin, DiscoveryGrant};
pub(in crate::ordinary_profile::native) use profile_servers::ProjectMcp;
pub use profile_servers::{PluginCapabilityAction, PluginCapabilityReview, PluginCapabilityRow};
pub use profile_servers::{PluginChange, PreparedPlugin};
pub(in crate::ordinary_profile::native) use profile_servers::{ApprovedServer, PluginInventory, SessionDecisions};

mod cli_skills {
    include!("closed_customize_skills.rs");
    mod changes { include!("closed_skill_changes.rs"); }
}
pub use cli_skills::SavedSkills;
pub use cli_skills::{PreparedSkill, SkillDraftSource};
