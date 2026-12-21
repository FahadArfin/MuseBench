use super::*;
use crate::ordinary_profile::{ProjectHook, validate_project_hooks};

const EMPTY: &[u8] = b"{\n  \"version\": 1,\n  \"mcp\": {},\n  \"plugins\": null\n}\n";

// Use the existing duplicate-key rejecting RawValue reader. Replace only the
// selected JSON value, preserving every unrelated member and its spelling.
fn set_member(bytes: &[u8], object: &str, key: &str, value: &[u8]) -> Result<Vec<u8>> {
    let members = map(object)?;
    let offset = |s: &str| (s.as_ptr() as usize).checked_sub(bytes.as_ptr() as usize).ok_or(Unsupported);
    let (start, end, patch) = if let Some(entry) = members.get(key) {
        let before = entry.get();
        let start = offset(before)?;
        (start, start.checked_add(before.len()).ok_or(Unsupported)?, value.to_owned())
    } else {
        let before = object.trim_end().strip_suffix('}').ok_or(Unsupported)?.trim_end();
        let start = offset(object)?.checked_add(before.len()).ok_or(Unsupported)?;
        let mut patch = Vec::new();
        if !members.is_empty() { patch.push(b','); }
        patch.extend(serde_json::to_vec(key).map_err(|_| Unsupported)?);
        patch.push(b':');
        patch.extend_from_slice(value);
        (start, start, patch)
    };
    if start > end || end > bytes.len() || bytes.len() - (end - start) + patch.len() > LIMIT {
        return Err(Unsupported);
    }
    let mut output = bytes.to_owned();
    output.splice(start..end, patch);
    Ok(output)
}

fn updated(bytes: &[u8], root: &str, items: &[ProjectHook]) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(bytes).map_err(|_| Unsupported)?;
    let fields = map(text)?;
    if let Some(hooks) = fields.get("hooks").filter(|raw| raw.get() != "null") {
        let value = serde_json::to_vec(items).map_err(|_| Unsupported)?;
        set_member(bytes, hooks.get(), root, &value)
    } else {
        let entries = BTreeMap::from([(root, items)]);
        let value = serde_json::to_vec(&entries).map_err(|_| Unsupported)?;
        set_member(bytes, text, "hooks", &value)
    }
}

fn decode(raw: &RawValue) -> Result<ProjectHook> {
    // JSON.parse treats 1.0 and 1e0 as integer seconds. Requiring an object
    // also prevents serde's positional structure representation here.
    let fields = map(raw.get())?;
    if fields.len() != 5 { return Err(Unsupported); }
    let timeout: f64 = serde_json::from_str(fields.get("timeout").ok_or(Unsupported)?.get())
        .map_err(|_| Unsupported)?;
    if timeout.fract() != 0.0 || !(1.0..=30.0).contains(&timeout) { return Err(Unsupported); }
    let mut value: Value = serde_json::from_str(raw.get()).map_err(|_| Unsupported)?;
    value["timeout"] = json!(timeout as u32);
    serde_json::from_value(value).map_err(|_| Unsupported)
}

fn selection(g: &OrdinarySavedGuidance, until: Instant) -> Result<()> {
    if g.uncertain || g.roots.work_controller.is_some() || Instant::now() >= until { return Err(Stale); }
    let workspace = g.workspace.as_ref().ok_or(Stale)?;
    g.roots.check_project_workspace(workspace)?;
    let directory = navigation::project_document_root(&g.roots, workspace)?;
    let name = normalized_path(&directory, 0)?;
    if name.strip_prefix(r"\\?\") != Some(project_key(g)?) { return Err(Stale); }
    let pinned = database_file(&g.roots, 1)?;
    check_regular(&pinned, g.file)?;
    if database_stamp(&pinned)? != g.stamp || g.roots.controller_epoch().load(Ordering::Acquire) != g.epoch {
        return Err(Stale);
    }
    Ok(())
}

impl SavedCustomize {
    /// Reader shared with the separately authorized runtime review. Keys use
    /// the exact canonical drive spelling returned by the held workspace.
    pub(in crate::ordinary_profile::native) fn parse_project_hooks(
        bytes: &[u8], root: &str,
    ) -> Result<Vec<ProjectHook>> {
        if bytes.len() > LIMIT || root.is_empty() || root.contains('\0') { return Err(Unsupported); }
        reviews(bytes, root)?;
        let fields = map(std::str::from_utf8(bytes).map_err(|_| Unsupported)?)?;
        let Some(hooks) = fields.get("hooks").filter(|raw| raw.get() != "null") else {
            return Ok(Vec::new());
        };
        let projects = map(hooks.get())?;
        let Some(raw) = projects.get(root).filter(|raw| raw.get() != "null") else {
            return Ok(Vec::new());
        };
        let rows: Vec<&RawValue> = serde_json::from_str(raw.get()).map_err(|_| Unsupported)?;
        if rows.len() > 6 { return Err(Unsupported); }
        let items = rows.into_iter().map(decode).collect::<Result<Vec<_>>>()?;
        validate_project_hooks(items)
    }

    fn with_hook_slot<T>(
        &self, until: Instant,
        use_slot: impl FnOnce(&OrdinarySavedGuidance, &str, Option<File>, &[u8], Vec<ProjectHook>) -> Result<T>,
    ) -> Result<T> {
        if self.uncertain { return Err(Unknown); }
        let g = self.guidance.as_ref().ok_or(Unsupported)?;
        let project = g.project.as_deref().ok_or(Stale)?;
        let root = project_key(g)?;
        let (file, stamp, epoch, result) = read_closed_db(&g.roots, until, |db| {
            selection(g, until)?;
            if review(db, project, g.task.as_deref(), g.field)? != g.basis { return Err(Stale); }
            let previous = document(&g.roots.handles.directories[0].file, REVIEW, LIMIT)?;
            let (held, bytes) = match previous {
                Some((file, bytes)) => {
                    if self.slot_identity != Some(file_identity(&file)?)
                        || self.slot != Some(Sha256::digest(&bytes).into())
                    {
                        return Err(Stale);
                    }
                    (Some(file), bytes)
                }
                None if self.slot.is_none() && self.slot_identity.is_none() => (None, EMPTY.to_owned()),
                None => return Err(Stale),
            };
            let items = Self::parse_project_hooks(&bytes, root)?;
            selection(g, until)?;
            use_slot(g, root, held, &bytes, items)
        })?;
        if file != g.file || stamp != g.stamp || epoch != g.epoch { return Err(Stale); }
        Ok(result)
    }

    pub fn project_hooks(&self, until: Instant) -> Result<(String, Vec<ProjectHook>)> {
        self.hooks_reviewed.store(false, Ordering::Release);
        let value = self.with_hook_slot(until, |_, root, _, _, items| Ok((root.to_owned(), items)))?;
        self.hooks_reviewed.store(true, Ordering::Release);
        Ok(value)
    }

    pub fn save_project_hooks(&mut self, reviewed: Vec<ProjectHook>, until: Instant) -> Result<()> {
        if self.uncertain { return Err(Unknown); }
        let checked = validate_project_hooks(reviewed)?;
        if !self.hooks_reviewed.swap(false, Ordering::AcqRel) { return Err(Stale); }
        let _exclusive = exec_turn::offline_slot(&self.roots)?;
        let mut publishing = false;
        let result = self.with_hook_slot(until, |g, root, held, bytes, _| {
            let output = updated(bytes, root, &checked)?;
            if Self::parse_project_hooks(&output, root)? != checked { return Err(Unsupported); }
            let parent = &g.roots.handles.directories[0].file;
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).map_err(|_| Unsupported)?;
            let name = format!(".project-hooks-{:032x}.tmp", u128::from_be_bytes(nonce));
            let mut stage = ordinary_appearance_store::open_fixed(parent, &name, true)?;
            let prepare = (|| -> Result<Identity> {
                let identity = file_identity(&stage)?;
                check_regular(&stage, identity)?;
                stage.write_all(&output).and_then(|_| stage.sync_all()).map_err(|_| Stale)?;
                if bounded_bytes(&stage, LIMIT)? != output { return Err(Stale); }
                navigation::no_pending_session_open(&g.roots)?;
                selection(g, until)?;
                if held.is_none() && document(parent, REVIEW, LIMIT)?.is_some() { return Err(Stale); }
                if Instant::now() >= until { return Err(Stale); }
                Ok(identity)
            })();
            let expected = match prepare {
                Ok(id) => id,
                Err(error) => {
                    let _ = mark_delete_on_close(&stage);
                    return Err(error);
                }
            };
            // Hold the original no-write/no-delete handle until the atomic
            // rename. When initially absent, never replace a competing file.
            let replace = held.is_some();
            drop(held);
            publishing = true;
            if ordinary_appearance_store::publish_extension_reviews(&stage, replace).is_err() {
                // An uncertain rename must never delete the published file.
                if normalized_path(&stage, 1).is_ok_and(|path| path.rsplit('\\').next() == Some(name.as_str())) {
                    let _ = mark_delete_on_close(&stage);
                }
                return Err(Unknown);
            }
            drop(stage);
            let (stored, after) = document(parent, REVIEW, LIMIT)?.ok_or(Unknown)?;
            check_regular(&stored, expected)?;
            if after != output || Self::parse_project_hooks(&after, root)? != checked {
                return Err(Unknown);
            }
            selection(g, until)?;
            Ok((expected, <[u8; 32]>::from(Sha256::digest(&after))))
        });
        match result {
            Ok((identity, digest)) => {
                self.slot_identity = Some(identity);
                self.slot = Some(digest);
                Ok(())
            }
            Err(_) if publishing => {
                self.uncertain = true;
                Err(Unknown)
            }
            Err(e) => Err(e),
        }
    }
}
