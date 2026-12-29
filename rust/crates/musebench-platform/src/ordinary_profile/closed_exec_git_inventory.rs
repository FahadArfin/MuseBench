// A compact immutable proof for a single reviewed Git edit. The index bytes
// themselves stay with Inventory's held snapshots, not in this stamp.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct EditStamp {
    location: String,
    branch: String,
    common: (u64,u64),
    admin: (u64,u64),
    head_id: (u64,u64),
    head: [u8;32],
    tip_id: (u64,u64),
    tip: [u8;32],
    index_id: (u64,u64),
    index: [u8;32],
    config_id: (u64,u64),
    config: [u8;32],
    tracked: std::sync::Arc<BTreeSet<String>>,
}
impl EditStamp {
    pub fn permits(&self, path:&str) -> bool { self.tracked.contains(path) }
    pub fn branch(&self) -> &str { &self.branch }
}

// Each occupied slot retains the index mode and object ID, never a working file.
type ConflictObjects = [Option<(u32, [u8; 20])>; 3];

// A native subset of ls-files --cached --others --exclude-standard. Tracking
// always wins. An untracked file requires a proven local ignore decision when
// the user's global exclusions are unknown. Never discover a parent checkout
// or execute Git, filters, hooks, configuration or a shell.
#[derive(Default)]
pub(super) struct Inventory {
    git: bool,
    managed: Option<managed_checkout::ManagedCheckout>,
    tracked: BTreeSet<String>,
    index_blobs: BTreeMap<String, (u32,[u8; 20])>,
    status_special_modes: bool,
    common: Option<File>,
    git_dir: Option<File>,
    location: Option<String>,
    edit_snapshots: Vec<(File,Vec<u8>)>,
    head: Option<String>,
    index_present: bool,
    index_fingerprint: Option<[u8;32]>,
    index_entry_count: usize,
    comparison_index_id: Option<(u64,u64)>,
    reviewed_change: Option<Vec<u8>>,
    stage_change: Option<Vec<u8>>,
    stage_blob: Option<StageBlob>,
    stage_verbatim: bool,
    stage_filter: bool,
    conflicts: BTreeMap<String, (String, u8)>,
    conflict_blobs: BTreeMap<String, ConflictObjects>,
    parents: BTreeSet<String>,
    rules: Vec<Rule>,
    ignore_snapshots: BTreeMap<String, (File, Option<(File, Vec<u8>)>)>,
    ignore_bytes: usize,
    insensitive: bool,
    no_global: bool,
    holds: Vec<File>,
    working_snapshots: Vec<(File,Vec<u8>)>,
    absent: Vec<(File, String, bool)>,
}
fn working_special_mask(entries: &BTreeMap<String, (u32,[u8;20])>, deadline: Instant) -> Result<ConflictMask> {
    ConflictMask::new(entries.iter()
        .filter(|entry| !matches!((entry.1).0, 0o100644 | 0o100755))
        .map(|(path,_)| path.as_str()), deadline)
}

fn working_status_result(count: usize, differs: bool, incomplete: bool) -> Result<(usize,bool)> {
    // A proven regular-file difference is sufficient for a positive result.
    // An incomplete scan can never assert that all paths match.
    if incomplete && !differs { Err(Unsupported) } else { Ok((count,differs)) }
}

mod ignore_rules {
    use super::{Inventory, Result, Unsupported};
    include!("closed_exec_git_ignore.rs");
}
use ignore_rules::Rule;

impl Inventory {
    fn optional(&mut self, parent: &File, name: &str, regular: bool) -> Result<Option<File>> {
        let file = optional_leaf(parent, name, regular)?;
        if file.is_none() {
            self.absent.push((
                parent.try_clone().map_err(|_| Stale)?,
                name.to_owned(),
                regular,
            ));
        }
        Ok(file)
    }
    fn read(
        &mut self,
        parent: &File,
        name: &str,
        required: bool,
        max: usize,
    ) -> Result<Option<Vec<u8>>> {
        let Some(file) = self.optional(parent, name, true)? else {
            return if required { Err(Unsupported) } else { Ok(None) };
        };
        let bytes = bounded_bytes(&file, max)?;
        self.holds.push(file);
        Ok(Some(bytes))
    }
    pub(super) fn open(roots: &OrdinarySourceRoots, location: &str, root: &File, deadline: Instant) -> Result<Self> {
        Self::open_mode(roots, location, root, deadline, false, false)
    }
    pub(super) fn open_status(roots: &OrdinarySourceRoots, location: &str, root: &File, deadline: Instant) -> Result<Self> {
        Self::open_mode(roots, location, root, deadline, true, true)
    }
    // Conflict-tolerant admission is limited to read-only comparison callers.
    // Retain and revalidate the exact full index, including every unmerged stage.
    pub(super) fn open_comparison(roots:&OrdinarySourceRoots, location:&str, root:&File, deadline:Instant) -> Result<Self> {
        use sha2::{Digest,Sha256};
        let mut state=Self::open_mode(roots,location,root,deadline,true,false)?;
        if !state.git || !state.index_present {return Err(Unsupported);}
        let admin=state.git_dir.as_ref().ok_or(Unsupported)?.try_clone().map_err(|_|Stale)?;
        let (id,bytes)=state.edit_snapshot(&admin,"index",2*1024*1024,deadline)?;
        if state.index_fingerprint!=Some(Sha256::digest(&bytes).into()) {return Err(Stale);}
        state.comparison_index_id=Some(id);
        state.verify_before(roots,deadline)?;
        Ok(state)
    }
    fn open_mode(roots: &OrdinarySourceRoots, location: &str, root: &File, deadline: Instant, allow_conflicts: bool, status_special_modes: bool) -> Result<Self> {
        let mut state = Self::default();
        state.status_special_modes = status_special_modes;
        let (common, git) = match state.optional(root, ".git", false) {
            Ok(None) => return Ok(state),
            Ok(Some(dir)) => (dir.try_clone().map_err(|_|Stale)?,dir),
            Err(_) => {
                let checkout = managed_checkout::ManagedCheckout::open(roots, location)?;
                let dirs=(checkout.common.try_clone().map_err(|_|Stale)?,checkout.admin.try_clone().map_err(|_|Stale)?);
                state.managed=Some(checkout);
                dirs
            }
        };
        state.git = true;
        if state.optional(&common, "commondir", true)?.is_some() || state.optional(&common,"config.worktree",true)?.is_some(){
            return Err(Unsupported);
        }
        for name in ["config.worktree", "index.lock"] {
            if state.optional(&git, name, true)?.is_some() {
                return Err(Unsupported);
            }
        }
        for name in ["objects", "refs"] {
            state
                .holds
                .push(optional_leaf(&common, name, false)?.ok_or(Unsupported)?);
        }
        let head = state.read(&git, "HEAD", true, 1024)?.ok_or(Unsupported)?;
        let head = std::str::from_utf8(&head)
            .map_err(|_| Unsupported)?
            .trim_end();
        if !(head.strip_prefix("ref: refs/heads/").is_some_and(|r| {
            !r.is_empty()
                && !r.contains("..")
                && r.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-./".contains(&b))
        }) || head.len() == 40 && head.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err(Unsupported);
        }
        state.head = Some(head.to_owned());
        let config = state
            .read(&common, "config", true, 65536)?
            .ok_or(Unsupported)?;
        state.config(&config)?;
        if let Some(index) = state.read(&git, "index", false, 2 * 1024 * 1024)? {
            state.index_mode(&index, allow_conflicts)?;
            state.index_present = true;
        }
        if let Some(info) = state.optional(&common, "info", false)? {
            if let Some(bytes) = state.read(&info, "exclude", false, 32768)? {
                state.rules(&bytes)?;
            }
            state.holds.push(info);
        }
        if let Some(bytes) = state.read(root, ".gitignore", false, 32768)? {
            state.rules(&bytes)?;
        }
        if Instant::now() >= deadline {
            return Err(Unsupported);
        }
        state.common = Some(common.try_clone().map_err(|_| Stale)?);
        state.git_dir = Some(git.try_clone().map_err(|_| Stale)?);
        state.location = Some(location.to_owned());
        state.holds.push(common);
        state.holds.push(git);
        Ok(state)
    }
    fn edit_snapshot(&mut self, parent:&File, name:&str, limit:usize, deadline:Instant) -> Result<((u64,u64),Vec<u8>)> {
        if Instant::now()>=deadline || self.holds.len()+self.absent.len()+self.edit_snapshots.len()>=STATUS_HANDLES {return Err(Unsupported);}
        let file=self.optional(parent,name,true)?.ok_or(Unsupported)?;
        let expected=format!("{}\\{}",normalized_path(parent,0)?.trim_end_matches('\\'),name);
        if normalized_path(&file,0)?!=expected {return Err(Unsupported);}
        let id=file_identity(&file)?;
        let bytes=bounded_bytes(&file,limit)?;
        if Instant::now()>=deadline {return Err(Unsupported);}
        self.edit_snapshots.push((file,bytes.clone()));
        Ok(((id.volume,id.file),bytes))
    }

    pub(super) fn edit_stamp(&mut self, project:&Value, roots:&OrdinarySourceRoots, deadline:Instant) -> Result<EditStamp> {
        use sha2::{Digest,Sha256};
        if !self.git || !self.index_present || !self.conflicts.is_empty() || Instant::now()>=deadline {return Err(Unsupported);}
        let location=self.location.clone().ok_or(Unsupported)?;
        if project["root"].as_str()!=Some(location.as_str()) {return Err(Stale);}
        if let Some(checkout)=&self.managed {
            if checkout.record()["status"]!="ready" || !managed_checkout::registered_project(project,checkout.record()) {return Err(Unsupported);}
        } else if !project["worktree"].is_null() {return Err(Unsupported);}
        let common=self.common.as_ref().ok_or(Unsupported)?.try_clone().map_err(|_|Stale)?;
        let admin=self.git_dir.as_ref().ok_or(Unsupported)?.try_clone().map_err(|_|Stale)?;
        let common_id=file_identity(&common)?; let admin_id=file_identity(&admin)?;
        // Any in-progress operation or pending publication invalidates edit authority.
        for parent in [&admin,&common] {
            for name in ["index.lock","HEAD.lock","MERGE_HEAD","CHERRY_PICK_HEAD","REVERT_HEAD","REBASE_HEAD","BISECT_LOG","packed-refs.lock"] {
                if self.optional(parent,name,true)?.is_some() {return Err(Unsupported);}
            }
            for name in ["rebase-merge","rebase-apply","sequencer"] {
                if self.optional(parent,name,false)?.is_some() {return Err(Unsupported);}
            }
        }
        let (head_id,head)=self.edit_snapshot(&admin,"HEAD",1024,deadline)?;
        let line=std::str::from_utf8(&head).map_err(|_|Unsupported)?.trim_end_matches(['\r','\n']);
        if self.head.as_deref()!=Some(line) {return Err(Stale);}
        let branch=line.strip_prefix("ref: refs/heads/").ok_or(Unsupported)?;
        if branch.is_empty() || branch.len()>200 || branch.starts_with('-') || branch.contains("..")
            || !branch.split('/').all(|p| !p.is_empty() && !p.starts_with('.') && !p.ends_with('.') && !p.ends_with(".lock")
                && p.bytes().all(|b|b.is_ascii_alphanumeric() || b"_.-".contains(&b))) {return Err(Unsupported);}
        if let Some(checkout)=&self.managed {
            if checkout.record()["branch"].as_str()!=Some(branch) {return Err(Stale);}
        }
        let (config_id,config)=self.edit_snapshot(&common,"config",65536,deadline)?;
        let mut parsed=Inventory::default(); parsed.config(&config)?;
        if parsed.insensitive!=self.insensitive || parsed.no_global!=self.no_global {return Err(Stale);}
        let (index_id,index)=self.edit_snapshot(&admin,"index",2*1024*1024,deadline)?;
        parsed.index_mode(&index,false)?;
        if parsed.index_blobs!=self.index_blobs || parsed.tracked!=self.tracked || !parsed.conflicts.is_empty()
            || parsed.index_blobs.values().any(|(_,oid)|*oid==[0;20])
            || comparison_has_aliases(parsed.index_blobs.keys()) {return Err(Unsupported);}
        // Loose branch refs only: do not infer authority from packed or symbolic refs.
        let refs=self.optional(&common,"refs",false)?.ok_or(Unsupported)?;
        let expected_refs=format!("{}\\refs",normalized_path(&common,0)?.trim_end_matches('\\'));
        if normalized_path(&refs,0)?!=expected_refs {return Err(Unsupported);}
        let heads=self.optional(&refs,"heads",false)?.ok_or(Unsupported)?;
        let expected_heads=format!("{}\\heads",normalized_path(&refs,0)?.trim_end_matches('\\'));
        if normalized_path(&heads,0)?!=expected_heads {return Err(Unsupported);}
        self.holds.push(refs);
        let mut parent=heads;
        let mut components=branch.split('/').peekable();
        let (tip_id,tip)=loop {
            if Instant::now()>=deadline || self.holds.len()+self.absent.len()+self.edit_snapshots.len()>=STATUS_HANDLES {return Err(Unsupported);}
            let part=components.next().ok_or(Unsupported)?;
            if components.peek().is_none() {
                if self.optional(&parent,&format!("{part}.lock"),true)?.is_some() {return Err(Unsupported);}
                let value=self.edit_snapshot(&parent,part,128,deadline)?;
                self.holds.push(parent); break value;
            }
            let child=self.optional(&parent,part,false)?.ok_or(Unsupported)?;
            let expected=format!("{}\\{}",normalized_path(&parent,0)?.trim_end_matches('\\'),part);
            if normalized_path(&child,0)?!=expected {return Err(Unsupported);}
            self.holds.push(parent); parent=child;
        };
        let tip_text=std::str::from_utf8(&tip).map_err(|_|Unsupported)?.trim_end_matches(['\r','\n']);
        if tip_text.len()!=40 || !tip_text.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b))
            || status_oid(tip_text).is_err() {return Err(Unsupported);}
        if self.managed.as_ref().is_some_and(|checkout|checkout.head!=tip_text) {return Err(Stale);}
        let tracked=parsed.index_blobs.keys().filter(|path|path.split('/').all(comparison_component)).cloned().collect();
        self.verify_before(roots,deadline)?;
        Ok(EditStamp {location,branch:branch.into(),common:(common_id.volume,common_id.file),admin:(admin_id.volume,admin_id.file),
            head_id,head:Sha256::digest(&head).into(),tip_id,tip:Sha256::digest(&tip).into(),index_id,index:Sha256::digest(&index).into(),
            config_id,config:Sha256::digest(&config).into(),tracked:std::sync::Arc::new(tracked)})
    }

    pub(super) fn publish_reviewed_change(
        mut self, roots: &OrdinarySourceRoots, stamp: EditStamp, staging: bool, deadline: Instant,
        confirm: impl Fn() -> bool,
    ) -> Result<()> {
        use crate::ordinary_profile::native::git_index_publish::{self, Failure};
        if self.managed.is_none() || Some(stamp.index_id) != self.comparison_index_id {
            return Err(Stale);
        }
        let admin = self.git_dir.take().ok_or(Unsupported)?;
        let replacement = if staging {
            self.stage_change.take()
        } else {
            self.reviewed_change.take()
        }.ok_or(Unsupported)?;
        let original = self.edit_snapshots.iter().find_map(|(file, bytes)| {
            let id = file_identity(file).ok()?;
            ((id.volume, id.file) == stamp.index_id).then(|| bytes.clone())
        }).ok_or(Stale)?;
        self.verify_before(roots, deadline)?;
        // Only this exact directory's index.lock will be ours. Leave all
        // other absence checks (including the common checkout lock) intact.
        let mut kept = Vec::new();
        for (parent, name, regular) in self.absent.drain(..) {
            if name == "index.lock" {
                let id = file_identity(&parent)?;
                if (id.volume, id.file) == stamp.admin { continue; }
            }
            kept.push((parent, name, regular));
        }
        self.absent = kept;
        git_index_publish::publish(&admin, stamp.index_id, &original, &replacement, || {
            if !git_index_publish::confirm_staged(&confirm, || {
                if self.verify_before(roots, deadline).is_err() { return false; }
                if let Some(blob) = self.stage_blob.take().filter(|_| staging) {
                    let Some(common) = self.common.as_ref() else { return false; };
                    let Ok(held) = blob.publish(common) else { return false; };
                    self.holds.extend(held);
                }
                Instant::now() < deadline
            }) { return false; }
            // Preserve every other lease until the index rename completes.
            let other = |file: &File| file_identity(file)
                .map_or(true, |id| (id.volume, id.file) != stamp.index_id);
            if self.holds.iter().any(|file| file_identity(file).is_err())
                || self.edit_snapshots.iter().any(|(file, _)| file_identity(file).is_err())
            { return false; }
            self.holds.retain(other);
            self.edit_snapshots.retain(|(file, _)| other(file));
            // Check the owner once more after releasing duplicate index handles.
            Instant::now() < deadline && confirm()
        }).map_err(|failure| match failure {
            Failure::Rejected => Stale,
            Failure::Unknown => Unknown,
        })
    }

    fn config(&mut self, bytes: &[u8]) -> Result<()> {
        let text = std::str::from_utf8(bytes).map_err(|_| Unsupported)?;
        let mut section = String::new();
        let mut format = false;
        let mut bare = false;
        let mut casing = None;
        for raw in text.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with(['#', ';']) {
                continue;
            }
            if line.ends_with('\\') {
                return Err(Unsupported);
            }
            if line.starts_with('[') {
                let header = line
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .ok_or(Unsupported)?;
                section = header
                    .split_ascii_whitespace()
                    .next()
                    .ok_or(Unsupported)?
                    .to_ascii_lowercase();
                if section == "filter" { self.stage_filter = true; }
                if section == "core" && !header.eq_ignore_ascii_case("core") {
                    return Err(Unsupported);
                }
                if ![
                    "core",
                    "remote",
                    "branch",
                    "user",
                    "init",
                    "pack",
                    "gc",
                    "fetch",
                    "pull",
                    "push",
                    "filter",
                    "credential",
                ]
                .contains(&section.as_str())
                {
                    return Err(Unsupported);
                }
                continue;
            }
            let (key, value) = line.split_once('=').ok_or(Unsupported)?;
            if section != "core" {
                continue;
            }
            match key.trim().to_ascii_lowercase().as_str() {
                "repositoryformatversion" if value.trim() == "0" => format = true,
                "bare" if value.trim().eq_ignore_ascii_case("false") => bare = true,
                "ignorecase" => {
                    let v = value.trim();
                    casing = Some(if v.eq_ignore_ascii_case("true") {
                        true
                    } else if v.eq_ignore_ascii_case("false") {
                        false
                    } else {
                        return Err(Unsupported);
                    });
                }
                "excludesfile" if value.trim().eq_ignore_ascii_case("nul") => self.no_global = true,
                "autocrlf" => self.stage_verbatim = value.trim().eq_ignore_ascii_case("false"),
                "filemode" | "logallrefupdates" | "symlinks" | "longpaths"
                | "precomposeunicode" | "safecrlf" | "hookspath" => (),
                _ => return Err(Unsupported),
            }
        }
        if !format || !bare {
            return Err(Unsupported);
        }
        // A missing local setting can be supplied by an external Git config.
        // Require a local value when a decision could depend on case.
        self.insensitive = casing.ok_or(Unsupported)?;
        Ok(())
    }
    #[cfg(test)]
    fn index(&mut self, bytes: &[u8]) -> Result<()> { self.index_mode(bytes, false) }
    fn index_mode(&mut self, bytes: &[u8], allow_conflicts: bool) -> Result<()> {
        use ring::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};
        let size = bytes
            .len()
            .checked_sub(20)
            .filter(|n| *n >= 12)
            .ok_or(Unsupported)?;
        if bytes.get(..4) != Some(b"DIRC")
            || digest(&SHA1_FOR_LEGACY_USE_ONLY, &bytes[..size]).as_ref() != &bytes[size..]
        {
            return Err(Unsupported);
        }
        let number = |s: &[u8]| u32::from_be_bytes(s.try_into().unwrap());
        let version = number(&bytes[4..8]);
        if !matches!(version, 2 | 3 | 4) {
            return Err(Unsupported);
        }
        let count = number(&bytes[8..12]);
        if count > 4096 {
            return Err(Unsupported);
        }
        let mut at = 12usize;
        let mut previous = String::new();
        for _ in 0..count {
            let body = bytes.get(at..size).ok_or(Unsupported)?;
            if body.len() < 63 {
                return Err(Unsupported);
            }
            let mode = number(&body[24..28]);
            let flags = u16::from_be_bytes([body[60], body[61]]);
            let stage = ((flags >> 12) & 3) as u8;
            if !(matches!(mode, 0o100644 | 0o100755) || self.status_special_modes && matches!(mode, 0o120000 | 0o160000)) || (stage != 0 && !allow_conflicts) {
                return Err(Unsupported);
            }
            // Sparse and intent-to-add entries cannot use ordinary status semantics.
            let header = if flags & 0x4000 != 0 {
                if version == 2 || body.get(62..64) != Some(&[0, 0][..]) { return Err(Unsupported); }
                64usize
            } else { 62usize };
            let (name, consumed) = if version == 4 {
                let mut pos = header;
                let mut byte = *body.get(pos).ok_or(Unsupported)?;
                pos += 1;
                let mut remove = usize::from(byte & 127);
                while byte & 128 != 0 {
                    byte = *body.get(pos).ok_or(Unsupported)?;
                    pos += 1;
                    remove = remove.checked_add(1).and_then(|n| n.checked_mul(128))
                        .and_then(|n| n.checked_add(usize::from(byte & 127))).ok_or(Unsupported)?;
                }
                let prefix = previous.len().checked_sub(remove).ok_or(Unsupported)?;
                let suffix = body.get(pos..).ok_or(Unsupported)?;
                let suffix_len = suffix.iter().position(|b| *b == 0).ok_or(Unsupported)?;
                if prefix.checked_add(suffix_len).ok_or(Unsupported)? > 1024 { return Err(Unsupported); }
                let suffix = std::str::from_utf8(&suffix[..suffix_len]).map_err(|_| Unsupported)?;
                let name = format!("{}{suffix}", previous.get(..prefix).ok_or(Unsupported)?);
                (name, pos.checked_add(suffix_len + 1).ok_or(Unsupported)?)
            } else {
                let len = body.get(header..).ok_or(Unsupported)?.iter().position(|b| *b == 0).ok_or(Unsupported)?;
                if len > 1024 { return Err(Unsupported); }
                let consumed = (header + 1 + len).next_multiple_of(8);
                if consumed > body.len() || body[header + len..consumed].iter().any(|b| *b != 0) { return Err(Unsupported); }
                (std::str::from_utf8(&body[header..header + len]).map_err(|_| Unsupported)?.to_owned(), consumed)
            };
            if name.len() != usize::from(flags & 0xfff) { return Err(Unsupported); }
            if !name.is_ascii()
                || name.contains(['\\', ':'])
                || name
                    .split('/')
                    .any(|p| p.is_empty() || p == "." || p == "..")
            {
                return Err(Unsupported);
            }
            let key = self.key(&name);
            let oid: [u8;20] = body[40..60].try_into().map_err(|_| Unsupported)?;
            if stage != 0 {
                if oid == [0;20] { return Err(Unsupported); }
                if self.tracked.contains(&key) { return Err(Unsupported); }
                let row = self.conflicts.entry(key).or_insert_with(|| (name.clone(), 0));
                let bit = 1u8 << stage;
                if row.0 != name || row.1 & bit != 0 { return Err(Unsupported); }
                row.1 |= bit;
                let stages = self.conflict_blobs.entry(name.clone()).or_insert([None;3]);
                stages[usize::from(stage - 1)] = Some((mode,oid));
                previous = name;
                at = at.checked_add(consumed).ok_or(Unsupported)?;
                continue;
            }
            if self.conflicts.contains_key(&key) || !self.tracked.insert(key.clone()) || self.index_blobs.insert(name.to_owned(),(mode,oid)).is_some() {
                return Err(Unsupported);
            }
            for (end, _) in key.match_indices('/') {
                self.parents.insert(key[..end].to_owned());
            }
            previous = name;
            at = at.checked_add(consumed).ok_or(Unsupported)?;
        }
        while at < size {
            let header = bytes
                .get(at..at + 8)
                .filter(|_| at + 8 <= size)
                .ok_or(Unsupported)?;
            if !matches!(
                &header[..4],
                b"TREE" | b"UNTR" | b"FSMN" | b"EOIE" | b"IEOT" | b"REUC"
            ) {
                return Err(Unsupported);
            }
            at = at
                .checked_add(8 + number(&header[4..]) as usize)
                .filter(|n| *n <= size)
                .ok_or(Unsupported)?;
        }
        self.index_entry_count=count as usize;
        self.index_fingerprint=Some(<sha2::Sha256 as sha2::Digest>::digest(bytes).into());
        Ok(())
    }
    // Compare only eligible tracked file bytes with the held index. It does
    // not evaluate staged HEAD changes, filters, line endings or untracked files.
    pub(super) fn indexed_working_bytes(&mut self, roots: &OrdinarySourceRoots, root: &File, deadline: Instant) -> Result<(usize,bool)> {
        const MAX_FILES: usize = 128;
        const MAX_HANDLES: usize = 512;
        const MAX_BYTES: usize = 8 * 1024 * 1024;
        if !self.git || !self.index_present || self.index_blobs.len() > MAX_FILES { return Err(Unsupported); }
        let entries = self.index_blobs.clone();
        let count = entries.len();
        // A gitlink can contain an entire checkout. Never traverse it, a
        // symlink, or a case-folded ancestor/descendant alias of either.
        let special = working_special_mask(&entries, deadline)?;
        let incomplete = !special.paths.is_empty();
        let mut total = 0usize;
        let mut differs = false;
        for (path,(_,oid)) in entries {
            if special.blocks(&path) { continue; }
            if !path.split('/').all(index_status_component) || oid == [0;20] { return Err(Unsupported); }
            let mut parent = root.try_clone().map_err(|_| Stale)?;
            let mut components = path.split('/').peekable();
            while let Some(name) = components.next() {
                if Instant::now() >= deadline || self.holds.len() + self.absent.len() >= MAX_HANDLES {
                    return Err(Unsupported);
                }
                let last = components.peek().is_none();
                let Some(item) = self.optional(&parent,name,last)? else {
                    differs = true;
                    break;
                };
                let actual = normalized_path(&item,0)?;
                let expected = format!("{}\\{}",normalized_path(&parent,0)?.trim_end_matches('\\'),name);
                let same_path = if self.insensitive { actual.eq_ignore_ascii_case(&expected) } else { actual == expected };
                if !same_path { return Err(Unsupported); }
                if last {
                    let bytes = bounded_bytes(&item,(MAX_BYTES-total).min(2 * 1024 * 1024))?;
                    total += bytes.len();
                    differs |= indexed_blob_differs(&bytes,&oid);
                    self.holds.push(item);
                } else {
                    self.holds.push(parent);
                    parent = item;
                }
            }
            if self.holds.len() + self.absent.len() >= MAX_HANDLES { return Err(Unsupported); }
            self.holds.push(parent);
        }
        self.verify(roots)?;
        if Instant::now() >= deadline { return Err(Unsupported); }
        working_status_result(count, differs, incomplete)
    }

    fn key(&self, name: &str) -> String {
        if self.insensitive {
            name.to_ascii_lowercase()
        } else {
            name.to_owned()
        }
    }
    // Recovery can restore untracked bytes without admitting them as input
    // to a session. This scope is only for the initial navigation snapshot.
    pub(super) fn tracked_for_recovery(&self, path: &str, dir: bool) -> Result<bool> {
        if self.managed.is_none() || !self.index_present || !self.conflicts.is_empty() {
            return Err(Unsupported);
        }
        let key = self.key(path);
        Ok(if dir { self.parents.contains(&key) } else { self.tracked.contains(&key) })
    }
    pub(super) fn include(&self, path: &str, dir: bool) -> Result<bool> {
        self.inclusion(path, dir)?.ok_or(Unsupported)
    }
    // None is narrowly reserved for an untracked file whose exclude rules
    // are unknown. Invalid metadata, type changes and unsupported paths are
    // still errors, even for the read-only run report.
    pub(super) fn inclusion(&self, path: &str, dir: bool) -> Result<Option<bool>> {
        if !self.git {
            return Ok(Some(true));
        }
        if !path.is_ascii() {
            return Err(Unsupported);
        }
        let key = self.key(path);
        if self.tracked.contains(&key) {
            return if dir { Err(Unsupported) } else { Ok(Some(true)) };
        }
        if self.parents.contains(&key) {
            return if dir { Ok(Some(true)) } else { Err(Unsupported) };
        }
        let mut uncertain = false;
        for (end, _) in key.match_indices('/') {
            match self.decision(&key[..end], true) {
                Some(false) => return Ok(Some(false)),
                None => uncertain = true,
                _ => (),
            }
        }
        match self.decision(&key, dir) {
            Some(false) => Ok(Some(false)),
            _ if dir => Ok(Some(true)), // walk to discover proven ignored descendants
            Some(true) if !uncertain => Ok(Some(true)),
            _ => Ok(None),
        }
    }
    pub(super) fn conflict_preview(&self) -> Option<(usize, Vec<(String,u8)>)> {
        self.index_present.then(|| (self.conflicts.len(), self.conflicts.values().filter(|(path,_)| path.split('/').all(index_status_component)).take(8).map(|(path,stages)| (path.clone(), *stages)).collect()))
    }
    pub(super) fn check_directory(&mut self, dir: &File, prefix: &str, deadline: Instant) -> Result<()> {
        if self.git && !prefix.is_empty() {
            if Instant::now() >= deadline { return Err(Unsupported); }
            let key = self.key(prefix);
            if let Some((parent, snapshot)) = self.ignore_snapshots.get(&key) {
                if file_identity(parent)? != file_identity(dir)? || optional_leaf(dir, ".git", false)?.is_some() { return Err(Stale); }
                Self::verify_ignore(parent, snapshot)?;
                if Instant::now() >= deadline { return Err(Unsupported); }
                return Ok(());
            }
            if self.ignore_snapshots.len() >= 1024 || self.optional(dir, ".git", false)?.is_some() { return Err(Unsupported); }
            let snapshot = if let Some(file) = self.optional(dir, ".gitignore", true)? {
                if self.ignore_snapshots.values().filter(|(_, s)| s.is_some()).count() >= 64 { return Err(Unsupported); }
                let expected = format!("{}\\.gitignore", normalized_path(dir, 0)?.trim_end_matches('\\'));
                if normalized_path(&file, 0)? != expected { return Err(Unsupported); }
                let bytes = bounded_bytes(&file, 32768)?;
                self.ignore_bytes = self.ignore_bytes.checked_add(bytes.len()).ok_or(Unsupported)?;
                if self.ignore_bytes > 131072 || Instant::now() >= deadline { return Err(Unsupported); }
                self.scoped_rules(&bytes, prefix)?;
                Some((file, bytes))
            } else { None };
            self.ignore_snapshots.insert(key, (dir.try_clone().map_err(|_| Stale)?, snapshot));
        }
        Ok(())
    }
    fn verify_ignore(parent: &File, snapshot: &Option<(File, Vec<u8>)>) -> Result<()> {
        let current = optional_leaf(parent, ".gitignore", true)?;
        match (snapshot, current) {
            (None, None) => Ok(()),
            (Some((file, bytes)), Some(current)) if file_identity(&current)? == file_identity(file)? && bounded_bytes(file, bytes.len())? == *bytes => Ok(()),
            _ => Err(Stale),
        }
    }
    pub(super) fn verify(&self, roots:&OrdinarySourceRoots) -> Result<()> {
        self.verify_until(roots, None)
    }
    pub(super) fn verify_before(&self, roots:&OrdinarySourceRoots, deadline:Instant) -> Result<()> {
        self.verify_until(roots, Some(deadline))
    }
    fn verify_until(&self, roots:&OrdinarySourceRoots, deadline:Option<Instant>) -> Result<()> {
        let current = || verify_deadline(deadline);
        current()?;
        if let Some(managed)=&self.managed {managed.verify(roots)?;}
        for (parent, snapshot) in self.ignore_snapshots.values() { current()?; Self::verify_ignore(parent, snapshot)?; }
        for (file, bytes) in &self.working_snapshots { current()?; verify_working_snapshot(file,bytes)?; }
        for (file, bytes) in &self.edit_snapshots {
            current()?;
            if bounded_bytes(file,bytes.len()).map_err(|_|Stale)? != *bytes {return Err(Stale);}
        }
        for (parent, name, regular) in &self.absent {
            current()?;
            if optional_leaf(parent, name, *regular)?.is_some() {
                return Err(Stale);
            }
        }
        current()
    }
}
fn verify_deadline(deadline:Option<Instant>) -> Result<()> {
    if deadline.is_some_and(|d| Instant::now() >= d) { Err(Unsupported) } else { Ok(()) }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn inventory_verification_rejects_expired_deadline() {
    assert!(verify_deadline(None).is_ok());
    assert!(verify_deadline(Some(Instant::now())).is_err());
}
fn indexed_blob_differs(bytes: &[u8],oid: &[u8;20]) -> bool {
    use ring::digest::{Context,SHA1_FOR_LEGACY_USE_ONLY};
    let mut hash = Context::new(&SHA1_FOR_LEGACY_USE_ONLY);
    hash.update(format!("blob {}\0",bytes.len()).as_bytes());
    hash.update(bytes);
    hash.finish().as_ref() != oid.as_slice()
}

fn index_status_component(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or("");
    !name.is_empty() && name.len() <= 200 && !name.ends_with(['.', ' '])
        && !excluded(name) && !matches!(lower.as_str(), "." | ".." | ".muse" | ".codex" | ".config" | "auth.json" | ".mcp.json")
        && !lower.starts_with("git~")
        && !matches!(stem,"con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        && !(stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.as_bytes()[3].is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b" _.-()".contains(&b))
}

#[cfg(test)]
mod index_status_tests {
    use super::*;
    use ring::digest::{digest,SHA1_FOR_LEGACY_USE_ONLY};

    #[::core::prelude::v1::test]
    fn review_sibling_checks_only_listed_names_and_never_selects_extra_files() {
        let mut git = Inventory::default();
        git.git = true;
        git.parents.insert("src".into());
        git.tracked.insert("src/main.rs".into());
        git.tracked.insert("src/other.rs".into());
        git.rules(b"!/src/\n!/src/permitted.txt\n*.private\n").unwrap();
        let selected = BTreeSet::from(["src/main.rs"]);
        let scope = CaptureScope::Report(&selected);
        let mut blocked = false;
        assert!(scope.visit(&git, "src", true, &mut blocked));
        assert!(!scope.visit(&git, "other", true, &mut blocked));
        for name in ["src/other.rs", "src/permitted.txt", "src/key.private"] {
            assert!(!scope.visit(&git, name, false, &mut blocked));
            assert!(!blocked);
        }
        for name in ["scratch.txt", "src/unknown.rs", "src/α.rs"] {
            blocked = false;
            assert!(!scope.visit(&git, name, false, &mut blocked));
            assert!(blocked);
            assert!(git.include(name, false).is_err());
            assert!(scope.visit(&git, "src/main.rs", false, &mut blocked));
            assert!(blocked);
        }
    }

    #[::core::prelude::v1::test]
    fn nested_ignore_revisit_checks_snapshot_without_duplicate_rules() {
        use std::os::windows::fs::OpenOptionsExt;
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).unwrap();
        let path = std::env::temp_dir().join(format!("muse-ignore-{:032x}", u128::from_be_bytes(nonce)));
        std::fs::create_dir(&path).unwrap();
        let ignore = path.join(".gitignore");
        std::fs::write(&ignore, b"*.log\n").unwrap();
        let dir = std::fs::OpenOptions::new().read(true).custom_flags(0x02000000).open(&path).unwrap();
        let mut inventory = Inventory::default();
        inventory.git = true;
        inventory.no_global = true;
        let deadline = Instant::now() + std::time::Duration::from_secs(30);
        inventory.check_directory(&dir, "child", deadline).unwrap();
        let rules = inventory.rules.len();
        let bytes = inventory.ignore_bytes;
        inventory.check_directory(&dir, "child", deadline).unwrap();
        assert_eq!(inventory.rules.len(), rules);
        assert_eq!(inventory.ignore_bytes, bytes);
        assert!(!inventory.include("child/a.log", false).unwrap());
        match std::fs::write(&ignore, b"*.txt\n") {
            Ok(()) => assert!(inventory.check_directory(&dir, "child", deadline).is_err()),
            Err(error) => {
                assert_eq!(error.raw_os_error(), Some(32));
                inventory.check_directory(&dir, "child", deadline).unwrap();
            }
        }
        drop(inventory);
        drop(dir);
        std::fs::remove_file(ignore).unwrap();
        std::fs::remove_dir(path).unwrap();
    }

    #[::core::prelude::v1::test]
    fn version_four_prefix_index_and_invalid_removal() {
        fn fixture(entries: &[(u8, &str, usize)]) -> Vec<u8> {
            let mut bytes = b"DIRC".to_vec();
            bytes.extend_from_slice(&4u32.to_be_bytes());
            bytes.extend_from_slice(&(entries.len() as u32).to_be_bytes());
            for (remove, suffix, full_len) in entries {
                let mut header = [0u8; 62];
                header[24..28].copy_from_slice(&0o100644u32.to_be_bytes());
                header[40] = 1;
                header[60..62].copy_from_slice(&(*full_len as u16).to_be_bytes());
                bytes.extend_from_slice(&header);
                bytes.push(*remove);
                bytes.extend_from_slice(suffix.as_bytes());
                bytes.push(0);
            }
            let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &bytes);
            bytes.extend_from_slice(checksum.as_ref());
            bytes
        }
        let mut inventory = Inventory::default();
        inventory.index(&fixture(&[(0, "src/a.rs", 8), (4, "b.rs", 8), (8, "other", 5)])).unwrap();
        assert!(inventory.index_blobs.contains_key("src/a.rs"));
        assert!(inventory.index_blobs.contains_key("src/b.rs"));
        assert!(inventory.index_blobs.contains_key("other"));
        assert!(Inventory::default().index(&fixture(&[(1, "x", 1)])).is_err());
        assert!(Inventory::default().index(&fixture(&[(0, "x", 2)])).is_err());
        assert!(Inventory::default().index(&fixture(&[(0, "x", 1), (0, "", 1)])).is_err());
        let mut bad = fixture(&[(0, "x", 1)]);
        bad[20] ^= 1;
        assert!(Inventory::default().index(&bad).is_err());
    }

    include!("closed_exec_git_v4_test.rs");

    #[::core::prelude::v1::test]
    fn version_three_accepts_unextended_entries_only() {
        fn version_three(flags: u16) -> Vec<u8> {
            let mut bytes = index_fixture(&[("src/a.txt", flags, [1u8; 20])]);
            bytes[4..8].copy_from_slice(&3u32.to_be_bytes());
            let end = bytes.len() - 20;
            let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &bytes[..end]);
            bytes[end..].copy_from_slice(checksum.as_ref());
            bytes
        }
        let mut inventory = Inventory::default();
        inventory.index(&version_three(0)).unwrap();
        assert!(inventory.index_blobs.contains_key("src/a.txt"));
        assert!(Inventory::default().index(&version_three(0x4000)).is_err());
        assert!(Inventory::default().index(&version_three(0x1000)).is_err());
    }

    #[::core::prelude::v1::test]
    fn extended_index_flags_only_accept_empty_word() {
        fn fixture(version: u32, word: u16, stage: u16) -> Vec<u8> {
            let mut bytes = b"DIRC".to_vec();
            bytes.extend_from_slice(&version.to_be_bytes());
            bytes.extend_from_slice(&1u32.to_be_bytes());
            let mut entry = vec![0u8; 64];
            entry[24..28].copy_from_slice(&0o100644u32.to_be_bytes());
            entry[40] = 1;
            entry[60..62].copy_from_slice(&(0x4000u16 | stage | 5).to_be_bytes());
            entry[62..64].copy_from_slice(&word.to_be_bytes());
            if version == 4 { entry.push(0); }
            entry.extend_from_slice(b"a.txt\0");
            if version != 4 { entry.resize(entry.len().next_multiple_of(8), 0); }
            bytes.extend_from_slice(&entry);
            let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &bytes);
            bytes.extend_from_slice(checksum.as_ref());
            bytes
        }
        for version in [3, 4] {
            assert!(Inventory::default().index(&fixture(version, 0, 0)).is_ok());
            for word in [0x2000, 0x4000, 0x8000, 1] {
                assert!(Inventory::default().index(&fixture(version, word, 0)).is_err());
            }
            for stage in [0x1000, 0x2000, 0x3000] {
                assert!(Inventory::default().index(&fixture(version, 0, stage)).is_err());
            }
        }
        assert!(Inventory::default().index(&fixture(2, 0, 0)).is_err());
    }

    #[::core::prelude::v1::test]
    fn conflict_preview_counts_paths_without_admitting_unmerged_files() {
        let entries = [("src/conflict.rs", 0x1000, [1;20]), ("src/conflict.rs", 0x2000, [2;20]),
            ("src/conflict.rs", 0x3000, [3;20]), ("auth.json", 0x2000, [4;20])];
        let bytes = index_fixture(&entries);
        assert!(Inventory::default().index(&bytes).is_err());
        let mut inventory = Inventory::default();
        inventory.index_mode(&bytes, true).unwrap();
        inventory.index_present = true;
        let (count, paths) = inventory.conflict_preview().unwrap();
        assert_eq!(count, 2);
        assert_eq!(paths, vec![("src/conflict.rs".to_owned(), 0b1110)]);
        assert!(!inventory.tracked.contains("src/conflict.rs"));
        let mut deleted_side = Inventory::default();
        deleted_side.index_mode(&index_fixture(&[("src/deleted.rs",0x1000,[1;20]),("src/deleted.rs",0x3000,[2;20])]), true).unwrap();
        deleted_side.index_present = true;
        assert_eq!(deleted_side.conflict_preview().unwrap().1, vec![("src/deleted.rs".to_owned(), 0b1010)]);

        assert!(Inventory::default().index_mode(&index_fixture(&[("x",0x1000,[1;20]),("x",0x1000,[1;20])]), true).is_err());
        assert!(Inventory::default().index_mode(&index_fixture(&[("x",0,[1;20]),("x",0x1000,[1;20])]), true).is_err());
    }

    fn index_fixture(entries: &[(&str,u16,[u8;20])]) -> Vec<u8> {
        let mut index = b"DIRC".to_vec();
        index.extend_from_slice(&2u32.to_be_bytes());
        index.extend_from_slice(&(entries.len() as u32).to_be_bytes());
        for (name,flags,oid) in entries {
            let mut entry = vec![0u8; (63+name.len()).next_multiple_of(8)];
            entry[24..28].copy_from_slice(&0o100644u32.to_be_bytes());
            entry[40..60].copy_from_slice(oid);
            entry[60..62].copy_from_slice(&(*flags | name.len() as u16).to_be_bytes());
            entry[62..62+name.len()].copy_from_slice(name.as_bytes());
            index.extend_from_slice(&entry);
        }
        let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY,&index);
        index.extend_from_slice(checksum.as_ref());
        index
    }

    #[::core::prelude::v1::test]
    fn regular_working_status_excludes_special_subtrees_and_never_claims_complete_match() {
        let entries = BTreeMap::from([
            ("src/regular.rs".to_owned(), (0o100644, [1;20])),
            ("src/link".to_owned(), (0o120000, [2;20])),
            ("vendor/module".to_owned(), (0o160000, [3;20])),
        ]);
        let mask = working_special_mask(&entries, Instant::now()+std::time::Duration::from_secs(5)).unwrap();
        for path in ["src/link", "SRC/LINK/child", "src", "vendor/module/file", "VENDOR/MODULE"] {
            assert!(mask.blocks(path), "{path}");
        }
        assert!(!mask.blocks("src/regular.rs"));
        assert!(!mask.blocks("vendor/other"));
        assert!(working_status_result(3, false, true).is_err());
        assert_eq!(working_status_result(3, true, true).unwrap(), (3,true));
        assert_eq!(working_status_result(1, false, false).unwrap(), (1,false));
    }

    #[::core::prelude::v1::test]
    fn special_index_modes_are_metadata_only_and_readonly_status_scoped() {
        use ring::digest::{digest, SHA1_FOR_LEGACY_USE_ONLY};
        for mode in [0o120000u32, 0o160000] {
            let mut bytes = index_fixture(&[("src/link", 0, [7;20])]);
            let end = bytes.len() - 20;
            bytes.truncate(end);
            bytes[12+24..12+28].copy_from_slice(&mode.to_be_bytes());
            let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &bytes);
            bytes.extend_from_slice(checksum.as_ref());
            assert!(Inventory::default().index_mode(&bytes, true).is_err());
            let mut status = Inventory { status_special_modes: true, ..Inventory::default() };
            status.index_mode(&bytes, true).unwrap();
            assert!(status.has_special_index_modes());
            assert_eq!(status.index_blobs["src/link"], (mode, [7;20]));
            let mut invalid = bytes.clone();
            invalid.truncate(end);
            invalid[12+24..12+28].copy_from_slice(&0o100600u32.to_be_bytes());
            let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &invalid);
            invalid.extend_from_slice(checksum.as_ref());
            assert!(Inventory { status_special_modes: true, ..Inventory::default() }.index_mode(&invalid, true).is_err());
        }
    }

    // Pure synthetic index/HEAD fixture; never opens a checkout or invokes Git.
    #[::core::prelude::v1::test]
    fn comparison_conflict_deletion_pagination_and_private_paths() {
        let deadline=Instant::now()+std::time::Duration::from_secs(5);
        let oid=[7u8;20];
        let mut names:Vec<(String,u16,[u8;20])>=(0..70).map(|n|(format!("src/file-{n:03}.txt"),0,oid)).collect();
        names.push(("src/conflict.txt".into(),0x1000,[8;20]));
        names.push(("src/conflict.txt".into(),0x2000,[9;20]));
        names.push(("src/credentials.json".into(),0,[4;20]));
        let rows:Vec<(&str,u16,[u8;20])>=names.iter().map(|(n,f,id)|(n.as_str(),*f,*id)).collect();
        let mut index=Inventory::default();
        index.index_mode(&index_fixture(&rows),true).unwrap();
        let mask=ConflictMask::new(index.conflicts.values().map(|(path,_)|path.as_str()),deadline).unwrap();
        let mut head=index.index_blobs.clone();
        head.insert("src/deleted.txt".into(),(0o100644,oid));
        head.insert("src/conflict.txt".into(),(0o100644,oid));
        let paths:BTreeSet<_>=head.keys().chain(index.index_blobs.keys()).cloned().collect();
        let eligible:Vec<_>=paths.into_iter().filter(|p|p.split('/').all(comparison_component)
            && comparison_admitted(&mask,p,head.contains_key(p),index.index_blobs.contains_key(p))).collect();
        assert!(eligible.iter().any(|p|p=="src/deleted.txt"));
        assert!(!eligible.iter().any(|p|p=="src/conflict.txt" || p=="src/credentials.json"));
        assert!(mask.blocks("SRC/CONFLICT.TXT"));
        assert!(comparison_file_changed(head.get("src/deleted.txt").copied(),None,None).unwrap());
        assert!(comparison_file_changed(head.get("src/deleted.txt").copied(),None,Some("untracked replacement")).is_err());
        let old=comparison_page_fingerprint([1;20],index.index_fingerprint.unwrap(),(2,3),&index.index_blobs,deadline).unwrap();
        assert!(require_comparison_fingerprint(Some(&old),&old).is_ok());
        let mut changed=names.clone();
        changed[0].2=[5;20];
        let rows:Vec<(&str,u16,[u8;20])>=changed.iter().map(|(n,f,id)|(n.as_str(),*f,*id)).collect();
        let mut newer=Inventory::default();
        newer.index_mode(&index_fixture(&rows),true).unwrap();
        let fresh=comparison_page_fingerprint([1;20],newer.index_fingerprint.unwrap(),(2,3),&newer.index_blobs,deadline).unwrap();
        assert!(require_comparison_fingerprint(Some(&old),&fresh).is_err());
        assert_eq!(comparison_candidate_window(32,31),0);
        assert_eq!(comparison_candidate_window(32,32),1);
    }

    #[::core::prelude::v1::test]
    fn comparison_index_fingerprint_binds_all_unmerged_stages() {
        let first=index_fixture(&[("a.txt",0,[1;20]),("conflict.txt",0x1000,[2;20]),("conflict.txt",0x2000,[3;20])]);
        let second=index_fixture(&[("a.txt",0,[1;20]),("conflict.txt",0x1000,[4;20]),("conflict.txt",0x2000,[3;20])]);
        let mut a=Inventory::default(); let mut b=Inventory::default();
        a.index_mode(&first,true).unwrap(); b.index_mode(&second,true).unwrap();
        assert_eq!(a.index_blobs,b.index_blobs);
        assert_eq!(a.conflicts,b.conflicts);
        assert_eq!(a.index_entry_count,3);
        let mask=ConflictMask::new(a.conflicts.values().map(|(path,_)|path.as_str()),Instant::now()+std::time::Duration::from_secs(5)).unwrap();
        assert!(!mask.blocks("a.txt"));
        assert!(mask.blocks("CONFLICT.TXT"));
        assert_ne!(a.index_fingerprint,b.index_fingerprint);
        assert!(Inventory::default().index_mode(&first,false).is_err());
    }

    #[::core::prelude::v1::test]
    fn tracked_index_status_preserves_blob_bytes_and_rejects_unmerged_entries() {
        let oid: [u8;20] = digest(&SHA1_FOR_LEGACY_USE_ONLY,b"blob 5\0hello").as_ref().try_into().unwrap();
        let mut inventory = Inventory::default();
        inventory.index(&index_fixture(&[("src/a.txt",0,oid)])).unwrap();
        assert_eq!(inventory.index_blobs["src/a.txt"],(0o100644,oid));
        assert!(!indexed_blob_differs(b"hello",&oid));
        assert!(indexed_blob_differs(b"hello\n",&oid));
        assert!(Inventory::default().index(&index_fixture(&[("src/a.txt",0x1000,oid)])).is_err());
        let mut empty = Inventory::default();
        empty.index(&index_fixture(&[])).unwrap();
        assert!(empty.index_blobs.is_empty());
        assert!(!index_status_component(".env"));
        assert!(!index_status_component("CON.txt"));
        assert!(!index_status_component("file. "));
        assert!(index_status_component("source.rs"));
    }
}
include!("closed_exec_git_index_plan.rs");
include!("closed_exec_git_stage.rs");
include!("closed_exec_git_commit.rs");
include!("closed_exec_git_status.rs");
include!("closed_exec_git_history.rs");

#[cfg(test)]
mod publication_checkout_tests {
    use super::*;
    use crate::ordinary_profile::native::git_index_publish::{self, Failure};
    use std::{cell::Cell, fs::OpenOptions, os::windows::fs::OpenOptionsExt};

    #[test]
    fn locked_publication_preserves_checkout_on_replacement_and_cancellation() {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).unwrap();
        let dir = std::env::temp_dir().join(format!("muse-checkout-lock-{:032x}", u128::from_be_bytes(nonce)));
        std::fs::create_dir(&dir).unwrap();
        let admin = OpenOptions::new().read(true).custom_flags(0x0200_0000).open(&dir).unwrap();
        let mut original = vec![0u8; 32];
        original[..4].copy_from_slice(b"DIRC");
        let mut replacement = original.clone();
        replacement[8] = 1;
        std::fs::write(dir.join("index"), &original).unwrap();
        std::fs::write(dir.join("work.txt"), b"reviewed").unwrap();
        std::fs::write(dir.join("replacement.txt"), b"unreviewed").unwrap();
        let index = optional_leaf(&admin, "index", true).unwrap().unwrap();
        let id = file_identity(&index).unwrap();
        drop(index);
        let working = optional_leaf(&admin, "work.txt", true).unwrap().unwrap();
        let snapshot = bounded_bytes(&working, 128).unwrap();
        let cancelled = Cell::new(false);
        let result = git_index_publish::publish(&admin, (id.volume, id.file), &original, &replacement, || {
            git_index_publish::confirm_staged(
                || !cancelled.get() && verify_working_snapshot(&working, &snapshot).is_ok(),
                || {
                    assert!(dir.join("index.lock").exists());
                    // The actual checkout lease denies replacement while the lock is held.
                    assert!(std::fs::rename(dir.join("replacement.txt"), dir.join("work.txt")).is_err());
                    cancelled.set(true);
                    true
                },
            )
        });
        assert!(matches!(result, Err(Failure::Rejected)));
        assert_eq!(std::fs::read(dir.join("index")).unwrap(), original);
        assert_eq!(std::fs::read(dir.join("work.txt")).unwrap(), snapshot);
        assert!(!dir.join("index.lock").exists());
        drop(working);
        std::fs::rename(dir.join("replacement.txt"), dir.join("work.txt")).unwrap();
        let current = optional_leaf(&admin, "work.txt", true).unwrap().unwrap();
        assert!(verify_working_snapshot(&current, &snapshot).is_err());
        drop(current);
        drop(admin);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
