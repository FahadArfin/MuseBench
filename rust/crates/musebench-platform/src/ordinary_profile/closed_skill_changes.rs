use super::*;
use crate::process::skill_changes::{self, Operation};
use crate::windows_services::VerifiedMuseExecutable;
use std::sync::Mutex;

static CHANGING: Mutex<()> = Mutex::new(());
const IMPORTS: &str = "skill-imports.json";

pub(super) fn signature(item: &Value, id: &str) -> Option<[u8; 32]> {
    if !id_ok(id) || !matches!(item["scope"].as_str()?, "bundled" | "user" | "plugin")
        || !matches!(item["activation"].as_str()?, "on" | "off" | "user-only" | "user-invocable-only")
        || !item["diagnostics"].is_null() && !item["diagnostics"].as_array().is_some_and(Vec::is_empty)
        || id.split([':', '/']).any(|s| matches!(s, "" | "." | "..")
            || s.eq_ignore_ascii_case("codex") || s.eq_ignore_ascii_case("claude"))
    { return None; }
    for source in [&item["path"], &item["source"], &item["source"]["type"], &item["source"]["path"]] {
        if source.as_str().is_some_and(|value| value.split(['/', '\\']).any(|part| {
            matches!(part.to_ascii_lowercase().as_str(), ".codex" | ".claude" | "codex" | "claude")
        })) { return None; }
    }
    Some(Sha256::digest(serde_json::to_vec(item).ok()?).into())
}

impl SavedSkill {
    pub fn can_change_activation(&self) -> bool { self.change.is_some() }
}

fn inventory_item<'a>(inventory: &'a SavedSkills, id: &str) -> Result<&'a SavedSkill> {
    let mut matches = inventory.rows.iter().filter(|r| r.id == id);
    let item = matches.next().filter(|r| r.change.is_some()).ok_or(Stale)?;
    if matches.next().is_some() { return Err(Stale); }
    Ok(item)
}

fn next_until(until: Instant) -> Instant {
    until.min(Instant::now() + Duration::from_secs(20))
}

impl SavedCustomize {
    fn skill_action_current(&self, until: Instant) -> bool {
        !self.uncertain && Instant::now() < until && self.roots.revalidate().is_ok()
            && self.guidance.as_ref().is_none_or(|g| {
                g.roots.handles.code_write_epoch.load(Ordering::Acquire) == g.epoch
                    && g.workspace.as_ref().is_some_and(|w| g.roots.check_project_workspace(w).is_ok())
            })
    }
    fn require_skill_scope(&self, until: Instant) -> Result<()> {
        if !cfg!(feature = "standalone-image") || !self.skill_action_current(until)
            || self.guidance.is_some() && !self.skill_scope_current(until) {
            return Err(Stale);
        }
        Ok(())
    }

    /// Consume the reviewed inventory and compare against an independent list
    /// from the newly selected CLI before changing the user's skill preferences.
    pub fn change_skill_activation(&self, image: &VerifiedMuseExecutable, selection: &str,
        viewed: SavedSkills, id: &str, activation: &str, until: Instant) -> Result<SavedSkills>
    {
        let _only = CHANGING.try_lock().map_err(|_| Stale)?;
        self.require_skill_scope(until)?;
        if !Arc::ptr_eq(&viewed.owner, &self.skill_owner) { return Err(Stale); }
        let row = inventory_item(&viewed, id)?;
        if !matches!(activation, "on" | "off" | "user-only") || row.activation == activation { return Err(Unsupported); }
        let listed = self.skills(image, selection, next_until(until))?;
        let observed = inventory_item(&listed, id)?;
        if row.change != observed.change || row.activation != observed.activation || row.scope != observed.scope {
            return Err(Stale);
        }
        let workspace = self.guidance.as_ref().and_then(|g| g.workspace.as_ref().map(|w| w.cwd.as_path()));
        let profile = self.roots.unbilled_cli_environment()?;
        self.require_skill_scope(until)?;
        skill_changes::apply(image, selection, &profile,
            Operation::Activation {id, scope:&observed.scope, activation, workspace},
            next_until(until), || self.skill_action_current(until)).map_err(|_| Unknown)?;
        let after = self.skills(image, selection, next_until(until)).map_err(|_| Unknown)?;
        let confirmed = inventory_item(&after, id).map_err(|_| Unknown)?;
        if confirmed.scope != observed.scope || confirmed.activation != activation
            || self.require_skill_scope(until).is_err() { return Err(Unknown); }
        Ok(after)
    }

    pub fn install_prepared_skill(&self, image: &VerifiedMuseExecutable, selection: &str,
        prepared: PreparedSkill, until: Instant) -> Result<SavedSkills>
    {
        let _only = CHANGING.try_lock().map_err(|_| Stale)?;
        self.require_skill_scope(until)?;
        if !prepared.for_owner(self) || !prepared.current() { return Err(Stale); }
        let profile = self.roots.unbilled_cli_environment()?;
        let current = || self.skill_action_current(until) && prepared.current();
        let initial = self.skills(image, selection, next_until(until))?;
        if initial.omitted != 0 || initial.rows.iter().any(|row| row.scope == "user"
            && (row.name.eq_ignore_ascii_case(prepared.name()) || row.id.eq_ignore_ascii_case(prepared.name())
                || row.id.rsplit(':').next().is_some_and(|s| s.eq_ignore_ascii_case(prepared.name()))))
        { return Err(Stale); }
        let receipt = if prepared.records_import() { Some(ImportLog::read(self)?) } else { None };
        skill_changes::apply(image, selection, &profile, Operation::Validate(prepared.folder()),
            next_until(until), current).map_err(|_| Unsupported)?;
        self.require_skill_scope(until)?;
        if !current() { return Err(Stale); }
        skill_changes::apply(image, selection, &profile, Operation::Install(prepared.folder()),
            next_until(until), current).map_err(|_| Unknown)?;
        let after = self.skills(image, selection, next_until(until)).map_err(|_| Unknown)?;
        let mut installed = after.rows.iter().filter(|r| r.scope == "user"
            && (r.name == prepared.name() || r.id.rsplit(':').next() == Some(prepared.name())));
        if !current() || installed.next().is_none_or(|r| r.diagnostics != 0)
            || installed.next().is_some() || after.omitted != 0 || self.require_skill_scope(until).is_err()
        { return Err(Unknown); }
        if let Some(receipt) = receipt {
            receipt.append(self, &prepared, until).map_err(|_| Unknown)?;
        }
        Ok(after)
    }
}

struct ImportLog {
    previous: Option<(Identity, [u8;32])>,
    entries: Vec<Box<RawValue>>,
}
impl ImportLog {
    fn read(owner: &SavedCustomize) -> Result<Self> {
        let parent = &owner.roots.handles.directories[0].file;
        let Some((file, bytes)) = document(parent, IMPORTS, LIMIT)? else {
            return Ok(Self { previous:None, entries:Vec::new() });
        };
        let entries = serde_json::from_slice(&bytes).map_err(|_| Unsupported)?;
        Ok(Self { previous: Some((file_identity(&file)?, Sha256::digest(&bytes).into())), entries })
    }
    fn append(mut self, owner: &SavedCustomize, prepared: &PreparedSkill, until: Instant) -> Result<()> {
        let parent = &owner.roots.handles.directories[0].file;
        let path = prepared.folder().to_str().ok_or(Unsupported)?;
        let path = path.strip_prefix(r"\\?\").unwrap_or(path);
        let at: String = Connection::open_in_memory()?.query_row(
            "SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| r.get(0))?;
        self.entries.drain(..self.entries.len().saturating_sub(99));
        self.entries.push(serde_json::value::to_raw_value(&json!({
            "title":prepared.name(),"folder":path,"fingerprint":prepared.tree_hash(),"at":at
        })).map_err(|_| Unsupported)?);
        let mut bytes = serde_json::to_vec(&self.entries).map_err(|_| Unsupported)?;
        bytes.push(b'\n');
        if bytes.len() > LIMIT { return Err(Unsupported); }
        let mut nonce = [0u8;16];
        getrandom::fill(&mut nonce).map_err(|_| Unsupported)?;
        let mut stage = ordinary_appearance_store::open_fixed(parent,
            &format!(".skill-imports-{:032x}.tmp",u128::from_be_bytes(nonce)), true)?;
        let before = (|| {
            let identity = file_identity(&stage)?;
            check_regular(&stage,identity)?;
            stage.write_all(&bytes).and_then(|_| stage.sync_all()).map_err(|_| Unsupported)?;
            if !prepared.current() || !owner.skill_action_current(until)
                || Self::read(owner)?.previous != self.previous { return Err(Stale); }
            Ok(identity)
        })();
        let id = before.inspect_err(|_| { let _ = mark_delete_on_close(&stage); })?;
        ordinary_appearance_store::publish_skill_imports(&stage, self.previous.is_some()).map_err(|_| Unknown)?;
        drop(stage);
        if Self::read(owner)?.previous != Some((id, Sha256::digest(&bytes).into())) { return Err(Unknown); }
        Ok(())
    }
}
