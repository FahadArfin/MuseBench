use super::*;
use musebench_core::work::document::js_whitespace;
use std::sync::Weak;

const DRAFTS: &str = "skill-drafts";
const DOCUMENT: &str = "SKILL.md";
const REVIEW_LIFETIME: Duration = Duration::from_secs(600);

/// A user selection stays read-only. Authored and bundled skills use fresh
/// profile-owned drafts instead of taking a caller-supplied destination.
pub enum SkillDraftSource {
    Custom {
        name: String,
        description: String,
        instructions: String,
    },
    Pack(String),
    Folder(PathBuf),
}

include!("closed_customize_skill_import.rs");

enum Origin {
    Draft { named: bool },
    Selected { held: SelectedSkill, path: PathBuf, digest: String },
}

impl SkillDraftSource {
    fn render(self, owner: &SavedCustomize, until: Instant) -> Result<(String, String, Origin)> {
        match self {
            Self::Folder(path) => read_selected_skill(owner, path, until),
            Self::Custom { name, description, instructions } => {
                if name.len() > 64
                    || !name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                    || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                    || description.encode_utf16().take(501).count() > 500
                    || instructions.encode_utf16().take(20_001).count() > 20_000
                    || instructions.contains('\0')
                {
                    return Err(Unsupported);
                }
                let description = description.trim_matches(js_whitespace);
                let instructions = instructions.trim_matches(js_whitespace);
                if description.is_empty() || instructions.is_empty() {
                    return Err(Unsupported);
                }
                let quoted = serde_json::to_string(description).map_err(|_| Unsupported)?;
                let text = format!("---\nname: {name}\ndescription: {quoted}\n---\n\n{instructions}\n");
                Ok((name, text, Origin::Draft { named: false }))
            }
            Self::Pack(id) => {
                let text = match id.as_str() {
                    "musebench-ui-parity" => include_str!(
                        "../../../../../templates/musebench-skills/musebench-ui-parity/SKILL.md"
                    ),
                    "musebench-runtime-check" => include_str!(
                        "../../../../../templates/musebench-skills/musebench-runtime-check/SKILL.md"
                    ),
                    "musebench-release-check" => include_str!(
                        "../../../../../templates/musebench-skills/musebench-release-check/SKILL.md"
                    ),
                    _ => return Err(Unsupported),
                };
                let mut lines = text.lines();
                if lines.next() != Some("---")
                    || lines.next().and_then(|line| line.strip_prefix("name: ")) != Some(id.as_str())
                    || text.contains('\0') || text.encode_utf16().count() > 30_000
                {
                    return Err(Unsupported);
                }
                Ok((id, text.to_owned(), Origin::Draft { named: true }))
            }
        }
    }
}

// Authored and bundled drafts always contain just SKILL.md.
fn digests(bytes: &[u8]) -> (String, String) {
    let content = format!("{:x}", Sha256::digest(bytes));
    let row = format!("[\"file\",\"/SKILL.md\",{},\"{content}\"]\n", bytes.len());
    (content, format!("{:x}", Sha256::digest(row.as_bytes())))
}

fn draft_id() -> Result<String> {
    let mut nonce = [0; 16];
    getrandom::fill(&mut nonce).map_err(|_| Unsupported)?;
    nonce[6] = (nonce[6] & 0x0f) | 0x40;
    nonce[8] = (nonce[8] & 0x3f) | 0x80;
    let h = hex(&nonce);
    Ok(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

fn child(parent: &DirectoryLease, name: &str, existing: Option<File>) -> Result<DirectoryLease> {
    // open_relative requests read sharing only for directories, with
    // OBJ_DONT_REPARSE and FILE_CREATE for each new component.
    let file = match existing {
        Some(file) => file,
        None => open_relative(&parent.file, name, true, false)?,
    };
    let held = DirectoryLease::from_file(file)?;
    check_parent(&parent.facts, &held.facts)?;
    if held.facts.guid_path.rsplit('\\').next() != Some(name) {
        return Err(Stale);
    }
    Ok(held)
}

fn write_document(parent: &DirectoryLease, bytes: &[u8]) -> Result<(File, Identity)> {
    let mut writer = nt_open_shared_inner(Some(&parent.file), DOCUMENT, true, true, Some(1), true)?;
    let write = (|| {
        let id = file_identity(&writer)?;
        check_regular(&writer, id)?;
        writer.write_all(bytes).and_then(|_| writer.sync_all()).map_err(|_| Stale)?;
        check_regular(&writer, id)?;
        if bounded_bytes(&writer, bytes.len())? != bytes {
            return Err(Stale);
        }
        Ok(id)
    })();
    if write.is_err() {
        let _ = mark_delete_on_close(&writer);
    }
    let id = write?;
    // A read-only, deny-write reopen cannot coexist with our writer. Verify
    // identity and exact bytes across that transition before issuing a review.
    drop(writer);
    let (file, actual) = ordinary_discovery_packages::regular(&parent.file, DOCUMENT, bytes.len())?;
    check_regular(&file, id)?;
    if actual != bytes {
        return Err(Stale);
    }
    Ok((file, id))
}

fn modified(dir: &DirectoryLease) -> Result<u64> {
    Ok(dir.file.metadata().map_err(|_| Stale)?.last_write_time())
}

// Pinning a directory prevents replacement but does not prohibit new siblings.
// Check the complete, bounded listing of the retained NTFS directory as well.
fn only_child(dir: &DirectoryLease, name: &str, directory: bool) -> Result<()> {
    let mut entries = std::fs::read_dir(&dir.facts.guid_path).map_err(|_| Stale)?;
    let entry = entries.next().ok_or(Stale)?.map_err(|_| Stale)?;
    let kind = entry.file_type().map_err(|_| Stale)?;
    let expected = if directory { kind.is_dir() } else { kind.is_file() };
    if entry.file_name() != name || entries.next().is_some() || !expected {
        return Err(Stale);
    }
    Ok(())
}

/// Retains the reviewed files and every parent until the consuming CLI action
/// finishes. Only the platform can obtain its path.
pub struct PreparedSkill {
    owner: Weak<()>,
    roots: OrdinarySourceRoots,
    epoch: u64,
    expires: Instant,
    name: String,
    text: String,
    hashes: (String, String),
    folder: PathBuf,
    lease: SkillLease,
}

enum SkillLease {
    Draft(DraftLease),
    Selected(SelectedSkill),
}

struct DraftLease {
    drafts: DirectoryLease,
    batch: DirectoryLease,
    package: Option<DirectoryLease>,
    modified: u64,
    file: File,
    identity: Identity,
}

impl PreparedSkill {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn sha256(&self) -> &str {
        &self.hashes.0
    }

    pub fn tree_hash(&self) -> &str {
        &self.hashes.1
    }

    pub(crate) fn records_import(&self) -> bool {
        match &self.lease {
            SkillLease::Draft(draft) => draft.package.is_some(),
            SkillLease::Selected(_) => true,
        }
    }

    pub fn imported_files(&self) -> Option<&[(String, u64)]> {
        match &self.lease {
            SkillLease::Draft(_) => None,
            SkillLease::Selected(held) => Some(&held.files),
        }
    }

    pub(crate) fn folder(&self) -> &std::path::Path {
        &self.folder
    }

    pub(crate) fn for_owner(&self, owner: &SavedCustomize) -> bool {
        if owner.uncertain || !self.live()
            || !Weak::ptr_eq(&self.owner, &Arc::downgrade(&owner.skill_owner))
        {
            return false;
        }
        let Some(g) = &owner.guidance else { return true };
        let Some(workspace) = &g.workspace else { return false };
        !g.uncertain && g.epoch == self.epoch
            && g.roots.check_project_workspace(workspace).is_ok()
            && database_file(&g.roots, 1).is_ok_and(|db| {
                check_regular(&db, g.file).is_ok() && database_stamp(&db).is_ok_and(|s| s == g.stamp)
            })
    }

    fn live(&self) -> bool {
        Instant::now() < self.expires
            && self.owner.strong_count() > 0
            && self.roots.controller_epoch().load(Ordering::Acquire) == self.epoch
    }

    pub(crate) fn current(&self) -> bool {
        self.live() && self.verify().is_ok() && self.live()
    }

    fn verify(&self) -> Result<()> {
        self.roots.revalidate()?;
        let draft = match &self.lease {
            SkillLease::Selected(held) => return held.verify(&self.folder, self.expires),
            SkillLease::Draft(draft) => draft,
        };
        draft.drafts.revalidate()?;
        draft.batch.revalidate()?;
        let dir = if let Some(package) = &draft.package {
            package.revalidate()?;
            only_child(&draft.batch, &self.name, true)?;
            package
        } else {
            &draft.batch
        };
        if normalized_path(&dir.file, 0)? != self.folder.to_str().ok_or(Stale)?
            || modified(dir)? != draft.modified
        {
            return Err(Stale);
        }
        only_child(dir, DOCUMENT, false)?;
        check_regular(&draft.file, draft.identity)?;
        let (named, bytes) =
            ordinary_discovery_packages::regular(&dir.file, DOCUMENT, self.text.len())?;
        check_regular(&named, draft.identity)?;
        if bytes != self.text.as_bytes() || digests(&bytes) != self.hashes
            || modified(dir)? != draft.modified
        {
            return Err(Stale);
        }
        Ok(())
    }
}

impl SavedCustomize {
    pub fn prepare_skill(&self, source: SkillDraftSource, until: Instant) -> Result<PreparedSkill> {
        if self.uncertain || self.roots.work_controller.is_some() || Instant::now() >= until {
            return Err(Stale);
        }
        let epoch = self.roots.controller_epoch().load(Ordering::Acquire);
        self.roots.revalidate()?;
        if self.guidance.is_some() && !self.skill_scope_current(until) {
            return Err(Stale);
        }
        let (name, text, origin) = source.render(self, until)?;
        if Instant::now() >= until || self.roots.controller_epoch().load(Ordering::Acquire) != epoch {
            return Err(Stale);
        }
        let (lease, folder, hashes) = match origin {
            Origin::Selected { held, path, digest } => {
                let content = format!("{:x}", Sha256::digest(text.as_bytes()));
                (SkillLease::Selected(held), path, (content, digest))
            }
            Origin::Draft { named } => {
                let data = &self.roots.handles.directories[0];
                let drafts = child(data, DRAFTS, optional_leaf(&data.file, DRAFTS, false)?)?;
                let batch = child(&drafts, &draft_id()?, None)?;
                let package = named.then(|| child(&batch, &name, None)).transpose()?;
                let dir = package.as_ref().unwrap_or(&batch);
                let folder = PathBuf::from(normalized_path(&dir.file, 0)?);
                if Instant::now() >= until || self.roots.controller_epoch().load(Ordering::Acquire) != epoch {
                    return Err(Stale);
                }
                let (file, identity) = write_document(dir, text.as_bytes())?;
                let modified = modified(dir)?;
                let draft = DraftLease { drafts, batch, package, modified, file, identity };
                (SkillLease::Draft(draft), folder, digests(text.as_bytes()))
            }
        };
        let prepared = PreparedSkill {
            owner: Arc::downgrade(&self.skill_owner),
            roots: self.roots.clone(),
            epoch,
            expires: Instant::now() + REVIEW_LIFETIME,
            name,
            hashes,
            text,
            lease,
            folder,
        };
        if !prepared.for_owner(self) || !prepared.current() || Instant::now() >= until {
            return Err(Stale);
        }
        Ok(prepared)
    }
}
