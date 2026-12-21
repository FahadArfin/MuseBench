// Bounded, read-only status observations. Unsupported objects and
// unknown ignore decisions remain unknown without invoking Git or configuration.
// Tree modes are metadata only. Special entries are never opened as files.
fn status_leaf_mode(mode: &[u8], discovery: bool) -> Result<u32> {
    match mode {
        b"100644" => Ok(0o100644),
        b"100755" => Ok(0o100755),
        b"120000" if !discovery => Ok(0o120000),
        b"160000" if !discovery => Ok(0o160000),
        _ => Err(Unsupported),
    }
}
const STATUS_FILES: usize = 128;
const STATUS_HANDLES: usize = 512;
fn changed_files_index_budget(count: usize) -> std::result::Result<(), crate::ordinary_profile::ChangedFilesPageError> {
    if count > DISCOVERY_ENTRIES { Err(crate::ordinary_profile::ChangedFilesPageError::ScanLimit) } else { Ok(()) }
}
fn status_handle_capacity(held:usize, absent:usize, working:usize, additional:usize) -> bool {
    held.checked_add(absent).and_then(|v|v.checked_add(working))
        .and_then(|v|v.checked_add(additional)).is_some_and(|v|v < STATUS_HANDLES)
}
const DISCOVERY_ENTRIES: usize = 4096;
const STATUS_OBJECT_BYTES: usize = 8 * 1024 * 1024;

type StatusPackCache = Option<Vec<(musebench_core::git_pack_index::PackIndex,usize)>>;

type IndexEntries = BTreeMap<String,(u32,[u8;20])>;

fn status_oid(text: &str) -> Result<[u8;20]> {
    if text.len() != 40 || !text.bytes().all(|b| b.is_ascii_hexdigit()) { return Err(Unsupported); }
    let mut oid = [0;20];
    for (index,part) in text.as_bytes().chunks_exact(2).enumerate() {
        let value = std::str::from_utf8(part).map_err(|_| Unsupported)?;
        oid[index] = u8::from_str_radix(value,16).map_err(|_| Unsupported)?;
    }
    if oid == [0;20] { return Err(Unsupported); }
    Ok(oid)
}

fn comparison_commit_oid(text:&str) -> Result<[u8;20]> {
    if text.len()!=40 || !text.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return Err(Unsupported);
    }
    status_oid(text)
}

fn status_object_body<'a>(bytes: &'a [u8], kind: &str, oid: &[u8;20]) -> Result<&'a [u8]> {
    use ring::digest::{digest,SHA1_FOR_LEGACY_USE_ONLY};
    if digest(&SHA1_FOR_LEGACY_USE_ONLY,bytes).as_ref() != oid.as_slice() { return Err(Unsupported); }
    let end = bytes.iter().position(|byte| *byte == 0).ok_or(Unsupported)?;
    let header = std::str::from_utf8(&bytes[..end]).map_err(|_| Unsupported)?;
    let (actual,size) = header.split_once(' ').ok_or(Unsupported)?;
    let body = &bytes[end+1..];
    if actual != kind || size != body.len().to_string() { return Err(Unsupported); }
    Ok(body)
}

// A selected text preview has a stricter path policy than aggregate status.
fn comparison_component(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    index_status_component(name)
        && !["secret", "credential", "password", "passwd", "token", "private", "id_rsa", "id_ed25519"]
            .iter().any(|word| lower.contains(word))
        && ![".bak", ".backup", ".old", ".orig", "~"].iter().any(|suffix| lower.ends_with(suffix))
        && ![".pem.", ".key.", ".p12.", ".pfx.", ".keystore."].iter().any(|part| lower.contains(part))
}

// Windows aliases can collide even when core.ignorecase is false.
fn comparison_has_aliases<'a>(paths: impl Iterator<Item=&'a String>) -> bool {
    let mut prefixes = BTreeMap::<String,String>::new();
    for path in paths {
        for end in path.match_indices('/').map(|(i,_)| i).chain(std::iter::once(path.len())) {
            let part = &path[..end];
            let key = part.to_ascii_lowercase();
            if prefixes.get(&key).is_some_and(|prior| prior != part) { return true; }
            prefixes.entry(key).or_insert_with(|| part.to_owned());
        }
    }
    false
}

fn commit_changed_paths(trees: &[IndexEntries;2]) -> Result<BTreeSet<String>> {
    if trees.iter().any(|t| t.len()>STATUS_FILES || t.keys().any(|p|!p.split('/').all(comparison_component)))
        || comparison_has_aliases(trees[0].keys().chain(trees[1].keys()).collect::<BTreeSet<_>>().into_iter()) {return Err(Unsupported);}
    let mut paths=BTreeSet::new();
    for path in trees[0].keys().chain(trees[1].keys()) {if trees[0].get(path)!=trees[1].get(path) {paths.insert(path.clone());}}
    Ok(paths)
}

// Case-folded exact conflict paths support bounded ancestor and descendant
// checks without a quadratic candidate-by-conflict scan.
struct ConflictMask { paths:BTreeSet<String> }
impl ConflictMask {
    fn new<'a>(paths:impl Iterator<Item=&'a str>,deadline:Instant)->Result<Self> {
        let mut result=BTreeSet::new();
        for path in paths {
            if Instant::now()>=deadline {return Err(Unsupported);}
            result.insert(path.to_ascii_lowercase());
        }
        Ok(Self {paths:result})
    }
    fn blocks(&self,path:&str)->bool {
        let key=path.to_ascii_lowercase();
        if self.paths.contains(&key) || key.match_indices('/').any(|(end,_)|self.paths.contains(&key[..end])) {return true;}
        let prefix=format!("{key}/");
        self.paths.range(prefix.clone()..).next().is_some_and(|candidate|candidate.starts_with(&prefix))
    }
}

const CONFLICT_PAGE_SIZE: usize = 8;

fn conflict_page_rows(
    conflicts: &BTreeMap<String, (String, u8)>,
    start: usize,
    fingerprint: String,
    deadline: Instant,
) -> Result<crate::ordinary_profile::GitConflictPage> {
    let mut page = crate::ordinary_profile::GitConflictPage {
        start,
        paths: Vec::with_capacity(CONFLICT_PAGE_SIZE),
        more: false,
        excluded: false,
        fingerprint,
    };
    let mut ordinal = 0;
    for (path, mask) in conflicts.values() {
        if Instant::now() >= deadline {
            return Err(Unsupported);
        }
        if !path.split('/').all(comparison_component) {
            page.excluded = true;
            continue;
        }
        if ordinal >= start {
            if page.paths.len() < CONFLICT_PAGE_SIZE {
                page.paths.push((path.clone(), *mask));
            } else {
                page.more = true;
            }
        }
        ordinal += 1;
    }
    if start > 0 && start >= ordinal {
        return Err(Stale);
    }
    Ok(page)
}

// A HEAD-only path is a staged deletion even while an unrelated path is
// unmerged. Conflicted paths and their ancestors/descendants remain excluded.
fn comparison_admitted(conflicts:&ConflictMask,path:&str,in_head:bool,in_index:bool)->bool {
    !conflicts.blocks(path) && (in_head || in_index)
}

fn comparison_file_changed(before: Option<(u32,[u8;20])>, indexed: Option<(u32,[u8;20])>, working: Option<&str>) -> Result<bool> {
    let unstaged = match (indexed,working) {
        (Some((_,oid)),Some(text))=>indexed_blob_differs(text.as_bytes(),&oid),
        (Some(_),None)=>true,
        (None,None)=>false,
        (None,Some(_))=>return Err(Unsupported),
    };
    Ok(before != indexed || unstaged)
}

// Keep the production pagination token testable against disposable parsed indexes.
fn comparison_page_fingerprint(head:[u8;20], index_fingerprint:[u8;32], index_id:(u64,u64), index:&IndexEntries, deadline:Instant)->Result<String> {
    use sha2::{Digest,Sha256};
    let mut fingerprint=Sha256::new();
    fingerprint.update(head);
    fingerprint.update(index_fingerprint);
    fingerprint.update(index_id.0.to_le_bytes()); fingerprint.update(index_id.1.to_le_bytes());
    for (path,(mode,oid)) in index {
        if Instant::now() >= deadline { return Err(Unsupported); }
        fingerprint.update((path.len() as u64).to_le_bytes()); fingerprint.update(path.as_bytes());
        fingerprint.update(mode.to_le_bytes()); fingerprint.update(oid);
    }
    Ok(format!("{:x}",fingerprint.finalize()))
}
fn require_comparison_fingerprint(expected:Option<&str>,actual:&str)->Result<()> {
    if expected.is_some_and(|prior|prior!=actual) { Err(Stale) } else { Ok(()) }
}

// 0 = skip earlier candidate, 1 = inspect, 2 = later window.
fn comparison_candidate_window(start:usize, ordinal:usize) -> u8 {
    if ordinal < start { 0 } else if ordinal - start < 32 { 1 } else { 2 }
}

fn discovery_tree_budget(index_entries: usize) -> Result<usize> {
    DISCOVERY_ENTRIES.checked_sub(index_entries).ok_or(Unsupported)
}

// Validate Windows path structure independently of the content secrecy policy.
// This lets an unrelated protected filename coexist without admitting its bytes.
fn comparison_neighbor_component(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let stem = lower.split('.').next().unwrap_or("");
    !name.is_empty() && name.len() <= 200 && !name.ends_with(['.', ' '])
        && !matches!(lower.as_str(), "." | ".." | ".git") && !lower.starts_with("git~")
        && !matches!(stem,"con" | "prn" | "aux" | "nul" | "conin$" | "conout$")
        && !(stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.as_bytes()[3].is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b" _.-()".contains(&b))
}

// Inspect every sibling for case aliases while retaining only the selected entry.
// The tree object's byte and deadline budgets bound the scan independently of
// the number of siblings; unrelated object contents are never opened.
fn comparison_tree_entry(mut body: &[u8], selected: &str, deadline: Instant) -> Result<Option<(u32,[u8;20])>> {
    let mut names = BTreeSet::new();
    let mut found = None;
    while !body.is_empty() {
        if Instant::now() >= deadline { return Err(Unsupported); }
        let space = body.iter().position(|b| *b == b' ').ok_or(Unsupported)?;
        let mode = &body[..space];
        let rest = &body[space+1..];
        let end = rest.iter().position(|b| *b == 0).ok_or(Unsupported)?;
        let name = std::str::from_utf8(&rest[..end]).map_err(|_| Unsupported)?;
        // Sibling names need only be structurally safe: an unrelated sensitive
        // filename must not prevent comparing the selected tracked text file.
        if !comparison_neighbor_component(name) || !names.insert(name.to_ascii_lowercase()) { return Err(Unsupported); }
        let oid: [u8;20] = rest.get(end+1..end+21).ok_or(Unsupported)?.try_into().map_err(|_| Unsupported)?;
        if oid == [0;20] { return Err(Unsupported); }
        if name.eq_ignore_ascii_case(selected) {
            if name != selected { return Err(Unsupported); }
            let mode = match mode { b"40000" => 0o40000, b"100644" => 0o100644, b"100755" => 0o100755, _ => return Err(Unsupported) };
            found = Some((mode,oid));
        }
        body = &rest[end+21..];
    }
    Ok(found)
}

// Keep the observed bytes until the owner and repository are revalidated.
// This also detects in-place changes made through an already-existing mapping.
fn verify_working_snapshot(file: &File, bytes: &[u8]) -> Result<()> {
    if bounded_bytes(file,128*1024).map_err(|_|Stale)? != bytes { return Err(Stale); }
    Ok(())
}

fn comparison_text(bytes: &[u8]) -> Result<String> {
    let text = std::str::from_utf8(bytes).map_err(|_|Unsupported)?;
    if text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t')) { return Err(Unsupported); }
    Ok(text.to_owned())
}

impl Inventory {
    fn status_head(&mut self, common: &File) -> Result<[u8;20]> {
        if let Some(checkout) = &self.managed { return status_oid(&checkout.head); }
        let head = self.head.clone().ok_or(Unsupported)?;
        let Some(branch) = head.strip_prefix("ref: refs/heads/") else { return status_oid(&head); };
        if !branch.split('/').all(index_status_component) { return Err(Unsupported); }
        let mut parent = self.optional(common,"refs",false)?.ok_or(Unsupported)?;
        let heads = self.optional(&parent,"heads",false)?;
        self.holds.push(parent);
        if let Some(heads) = heads {
            parent = heads;
            let mut components = branch.split('/').peekable();
            while let Some(part) = components.next() {
                let last = components.peek().is_none();
                let Some(file) = self.optional(&parent,part,last)? else { break; };
                let actual = normalized_path(&file,0)?;
                let expected = format!("{}\\{}",normalized_path(&parent,0)?.trim_end_matches('\\'),part);
                if actual != expected { return Err(Unsupported); }
                if last {
                    let raw = bounded_bytes(&file,128)?;
                    let text = std::str::from_utf8(&raw).map_err(|_| Unsupported)?.trim_end_matches(['\r','\n']);
                    let oid = status_oid(text)?;
                    self.holds.push(file);
                    self.holds.push(parent);
                    return Ok(oid);
                }
                self.holds.push(parent);
                parent = file;
            }
            self.holds.push(parent);
        }
        let raw = self.read(common,"packed-refs",true,2*1024*1024)?.ok_or(Unsupported)?;
        let text = std::str::from_utf8(&raw).map_err(|_| Unsupported)?;
        let wanted = format!("refs/heads/{branch}");
        let mut hits = text.lines().filter_map(|line|line.split_once(' ')).filter(|(_,name)|*name == wanted);
        let oid = status_oid(hits.next().ok_or(Unsupported)?.0)?;
        if hits.next().is_some() { return Err(Unsupported); }
        Ok(oid)
    }

    fn loose_status_object(&mut self, objects: &File, oid: &[u8;20], total: &mut usize, deadline: Instant, snapshots: &mut Vec<(File,Vec<u8>)>, listings: &mut Vec<(File,BTreeMap<String,bool>)>, cache: &mut StatusPackCache) -> Result<Vec<u8>> {
        if Instant::now() >= deadline || !status_handle_capacity(self.holds.len(),self.absent.len(),self.working_snapshots.len(),2) { return Err(Unsupported); }
        let hex = oid.iter().map(|b|format!("{b:02x}")).collect::<String>();
        let dir = self.object_shard(objects, &hex[..2])?;
        let compressed = if let Some(dir) = dir {
            let bytes = self.read(&dir,&hex[2..],false,2*1024*1024)?;
            self.holds.push(dir);
            bytes
        } else { None };
        let Some(compressed) = compressed else {
            return self.packed_status_object(objects,oid,total,deadline,snapshots,listings,cache,false);
        };
        let remaining = STATUS_OBJECT_BYTES.checked_sub(*total).ok_or(Unsupported)?.min(2*1024*1024);
        let decoded = musebench_core::bounded_compression::decode_zlib(&compressed,remaining).ok_or(Unsupported)?;
        if Instant::now() >= deadline { return Err(Unsupported); }
        *total += decoded.len();
        Ok(decoded)
    }

    fn packed_status_object(&mut self, objects: &File, oid: &[u8;20], total: &mut usize, deadline: Instant,
        snapshots: &mut Vec<(File,Vec<u8>)>, listings: &mut Vec<(File,BTreeMap<String,bool>)>, cache: &mut StatusPackCache, want_blob: bool) -> Result<Vec<u8>> {
        use ring::digest::{digest,SHA1_FOR_LEGACY_USE_ONLY};
        let hash = |bytes: &[u8]| -> [u8;20] { digest(&SHA1_FOR_LEGACY_USE_ONLY,bytes).as_ref().try_into().unwrap() };
        if cache.is_none() {
            let dir = self.optional(objects,"pack",false)?.ok_or(Unsupported)?;
            let entries = names(&dir,false,deadline)?;
            let indexes: Vec<_> = entries.iter().filter(|(name,is_dir)| !**is_dir && name.ends_with(".idx")).collect();
            let pack_count = entries.iter().filter(|(name,is_dir)| !**is_dir && name.ends_with(".pack")).count();
            if pack_count != indexes.len() || indexes.is_empty() || indexes.len() > 8 || !status_handle_capacity(self.holds.len(),self.absent.len(),self.working_snapshots.len(),snapshots.len()+2*indexes.len()+1) { return Err(Unsupported); }
            let mut packs = Vec::new();
            for (name,_) in indexes {
                if Instant::now() >= deadline { return Err(Unsupported); }
                let stem = name.strip_suffix(".idx").ok_or(Unsupported)?;
                if stem.len()!=45 || !stem.starts_with("pack-") || !stem[5..].bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) { return Err(Unsupported); }
                let pack_name = format!("{stem}.pack");
                if entries.get(&pack_name) != Some(&false) { return Err(Unsupported); }
                let idx = self.optional(&dir,name,true)?.ok_or(Stale)?;
                let pack = self.optional(&dir,&pack_name,true)?.ok_or(Stale)?;
                for (file,child) in [(&idx,name.as_str()),(&pack,pack_name.as_str())] {
                    let expected = format!("{}\\{}",normalized_path(&dir,0)?.trim_end_matches('\\'),child);
                    if normalized_path(file,0)? != expected { return Err(Unsupported); }
                }
                let index_bytes = bounded_bytes(&idx,STATUS_OBJECT_BYTES.checked_sub(*total).ok_or(Unsupported)?)?;
                *total = total.checked_add(index_bytes.len()).ok_or(Unsupported)?;
                let pack_bytes = bounded_bytes(&pack,STATUS_OBJECT_BYTES.checked_sub(*total).ok_or(Unsupported)?)?;
                *total = total.checked_add(pack_bytes.len()).ok_or(Unsupported)?;
                if pack_bytes.len() < 20 { return Err(Unsupported); }
                let checksum = pack_bytes[pack_bytes.len()-20..].iter().map(|b|format!("{b:02x}")).collect::<String>();
                if &stem[5..] != checksum { return Err(Unsupported); }
                let index = musebench_core::git_pack_index::PackIndex::parse(&index_bytes,&pack_bytes,hash).ok_or(Unsupported)?;
                if Instant::now() >= deadline { return Err(Unsupported); }
                snapshots.push((idx,index_bytes));
                let pack_slot = snapshots.len();
                snapshots.push((pack,pack_bytes));
                packs.push((index,pack_slot));
            }
            listings.push((dir,entries));
            *cache = Some(packs);
        }
        let packs = cache.as_ref().ok_or(Unsupported)?;
        let (index,pack_slot) = packs.iter().find(|(index,_)| index.offset(oid).is_some()).ok_or(Unsupported)?;
        let pack_bytes = &snapshots[*pack_slot].1;
        let limit = STATUS_OBJECT_BYTES.checked_sub(*total).ok_or(Unsupported)?.min(2*1024*1024);
        let (kind,body) = if want_blob {
            let body = musebench_core::git_pack_decode::decode_blob_checked(pack_bytes,index,oid,limit.min(128*1024),hash,||Instant::now()<deadline).ok_or(Unsupported)?;
            ("blob".to_owned(), body)
        } else {
            musebench_core::git_pack_decode::decode(pack_bytes,index,oid,limit,hash).ok_or(Unsupported)?
        };
        if Instant::now() >= deadline || (!want_blob && !matches!(kind.as_str(),"commit" | "tree")) { return Err(Unsupported); }
        *total = total.checked_add(body.len()).ok_or(Unsupported)?;
        let mut result = format!("{} {}\0",kind,body.len()).into_bytes();
        result.extend_from_slice(&body);
        Ok(result)
    }

    fn status_tree(&mut self, objects: &File, oid: &[u8;20], prefix: &str, depth: usize,
        entries: &mut IndexEntries, entry_limit: usize, discovery: bool, total: &mut usize, objects_read: &mut usize, deadline: Instant, snapshots: &mut Vec<(File,Vec<u8>)>, listings: &mut Vec<(File,BTreeMap<String,bool>)>, cache: &mut StatusPackCache) -> Result<()> {
        if depth > 16 || *objects_read >= STATUS_FILES { return Err(Unsupported); }
        *objects_read += 1;
        let bytes = self.loose_status_object(objects,oid,total,deadline,snapshots,listings,cache)?;
        let mut body = status_object_body(&bytes,"tree",oid)?;
        let mut names = BTreeSet::new();
        while !body.is_empty() {
            if Instant::now() >= deadline { return Err(Unsupported); }
            let space = body.iter().position(|b|*b==b' ').ok_or(Unsupported)?;
            let mode = &body[..space];
            let rest = &body[space+1..];
            let end = rest.iter().position(|b|*b==0).ok_or(Unsupported)?;
            let name = std::str::from_utf8(&rest[..end]).map_err(|_| Unsupported)?;
            let safe_name = if discovery { comparison_neighbor_component(name) } else { index_status_component(name) };
            if !safe_name || !names.insert(self.key(name)) { return Err(Unsupported); }
            let id: [u8;20] = rest.get(end+1..end+21).ok_or(Unsupported)?.try_into().map_err(|_| Unsupported)?;
            if id == [0;20] { return Err(Unsupported); }
            body = &rest[end+21..];
            let path = format!("{prefix}{name}");
            if path.len() > 1024 { return Err(Unsupported); }
            match mode {
                b"40000" => self.status_tree(objects,&id,&format!("{path}/"),depth+1,entries,entry_limit,discovery,total,objects_read,deadline,snapshots,listings,cache)?,
                _ => {
                    let mode = status_leaf_mode(mode, discovery)?;
                    if entries.len() >= entry_limit || entries.insert(path,(mode,id)).is_some() { return Err(Unsupported); }
                }
            }
        }
        Ok(())
    }

    fn comparison_tree_path(&mut self, objects: &File, mut oid: [u8;20], path: &str,
        total: &mut usize, deadline: Instant, snapshots: &mut Vec<(File,Vec<u8>)>,
        listings: &mut Vec<(File,BTreeMap<String,bool>)>, cache: &mut StatusPackCache) -> Result<Option<(u32,[u8;20])>> {
        let mut parts = path.split('/').peekable();
        let mut depth = 0;
        while let Some(part) = parts.next() {
            if depth > 16 { return Err(Unsupported); }
            depth += 1;
            let bytes = self.loose_status_object(objects,&oid,total,deadline,snapshots,listings,cache)?;
            let body = status_object_body(&bytes,"tree",&oid)?;
            let Some((mode,id)) = comparison_tree_entry(body,part,deadline)? else { return Ok(None); };
            if parts.peek().is_none() {
                return if matches!(mode, 0o100644 | 0o100755) { Ok(Some((mode,id))) } else { Err(Unsupported) };
            }
            if mode != 0o40000 { return Err(Unsupported); }
            oid = id;
        }
        Err(Unsupported)
    }

    pub(super) fn has_special_index_modes(&self) -> bool {
        self.index_blobs.values().any(|(mode,_)| matches!(mode, 0o120000 | 0o160000))
    }

    pub(super) fn staged_status(&mut self, roots: &OrdinarySourceRoots, deadline: Instant) -> Result<bool> {
        if !self.index_present || self.index_blobs.len() > STATUS_FILES || self.index_blobs.keys().any(|path| !path.split('/').all(comparison_component)) { return Err(Unsupported); }
        let common = self.common.as_ref().ok_or(Unsupported)?.try_clone().map_err(|_| Stale)?;
        let head = self.status_head(&common)?;
        let objects = self.optional(&common,"objects",false)?.ok_or(Unsupported)?;
        let mut total = 0;
        let mut snapshots = Vec::new();
        let mut listings = Vec::new();
        let mut cache = None;
        let commit = self.loose_status_object(&objects,&head,&mut total,deadline,&mut snapshots,&mut listings,&mut cache)?;
        let commit = status_object_body(&commit,"commit",&head)?;
        let line = commit.split(|b|*b==b'\n').next().ok_or(Unsupported)?;
        let tree = status_oid(std::str::from_utf8(line.strip_prefix(b"tree ").ok_or(Unsupported)?).map_err(|_| Unsupported)?)?;
        let mut entries = BTreeMap::new();
        let mut objects_read = 0;
        self.status_tree(&objects,&tree,"",0,&mut entries,STATUS_FILES,false,&mut total,&mut objects_read,deadline,&mut snapshots,&mut listings,&mut cache)?;
        for (file,bytes) in &snapshots {
            if Instant::now() >= deadline || bounded_bytes(file,bytes.len())? != *bytes { return Err(Stale); }
        }
        for (dir,entries) in &listings {
            if names(dir,false,deadline)? != *entries { return Err(Stale); }
        }
        self.holds.extend(snapshots.into_iter().map(|(file,_)|file));
        self.holds.extend(listings.into_iter().map(|(dir,_)|dir));
        self.holds.push(objects);
        self.verify_before(roots,deadline)?;
        Ok(entries != self.index_blobs)
    }

    // Comparison remains independent of the status summary: each request
    // reacquires the held index, HEAD tree, object store and selected path.
    fn comparison_blob(&mut self, objects:&File, oid:&[u8;20], total:&mut usize, deadline:Instant,
        snapshots:&mut Vec<(File,Vec<u8>)>, listings:&mut Vec<(File,BTreeMap<String,bool>)>, cache:&mut StatusPackCache) -> Result<(Option<String>,bool)> {
        if *oid == [0;20] || Instant::now() >= deadline { return Err(Unsupported); }
        let hex = oid.iter().map(|b|format!("{b:02x}")).collect::<String>();
        let dir = self.object_shard(objects, &hex[..2])?;
        let compressed = if let Some(dir) = dir {
            let data = self.read(&dir,&hex[2..],false,2*1024*1024)?;
            self.holds.push(dir); data
        } else { None };
        let encoded = if let Some(data) = compressed {
            let remaining = STATUS_OBJECT_BYTES.checked_sub(*total).ok_or(Unsupported)?.min(128*1024 + 64);
            let decoded = musebench_core::bounded_compression::decode_zlib(&data,remaining).ok_or(Unsupported)?;
            *total = total.checked_add(decoded.len()).ok_or(Unsupported)?;
            decoded
        } else {
            self.packed_status_object(objects,oid,total,deadline,snapshots,listings,cache,true)?
        };
        let body = status_object_body(&encoded,"blob",oid)?;
        if body.len() > 128*1024 || Instant::now() >= deadline { return Err(Unsupported); }
        Ok(match comparison_text(body) { Ok(text) => (Some(text),false), Err(Unsupported) => (None,true), Err(error) => return Err(error) })
    }
    fn comparison_working_file(&mut self, root:&File, path:&str, deadline:Instant, read_content:bool, skip_nontext:bool) -> Result<(Option<String>,bool)> {
        let mut parent = root.try_clone().map_err(|_|Stale)?;
        let mut components = path.split('/').peekable();
        let mut prefix = String::new();
        while let Some(name) = components.next() {
            self.check_directory(&parent,&prefix,deadline)?;
            if Instant::now() >= deadline || !status_handle_capacity(self.holds.len(),self.absent.len(),self.working_snapshots.len(),2) { return Err(Unsupported); }
            let last = components.peek().is_none();
            let Some(file) = self.optional(&parent,name,last)? else { self.holds.push(parent); return Ok((None,false)); };
            let expected = format!("{}\\{}",normalized_path(&parent,0)?.trim_end_matches('\\'),name);
            // Reject aliases even where the checkout is configured case-insensitive.
            if normalized_path(&file,0)? != expected { return Err(Unsupported); }
            if last {
                // A staged deletion can leave an untracked replacement. Its
                // existence blocks comparison, without reading its contents.
                if !read_content { return Err(Unsupported); }
                let bytes = bounded_bytes(&file,128*1024)?;
                let text = comparison_text(&bytes);
                self.working_snapshots.push((file,bytes)); self.holds.push(parent);
                return match text {
                    Ok(text) => Ok((Some(text),false)),
                    Err(Unsupported) if skip_nontext => Ok((None,true)),
                    Err(error) => Err(error),
                };
            }
            self.holds.push(parent); parent = file;
            if !prefix.is_empty() { prefix.push('/'); }
            prefix.push_str(name);
        }
        Err(Unsupported)
    }
    pub(super) fn compare_file(&mut self, roots:&OrdinarySourceRoots, root:&File, path:&str, new_file:bool, deadline:Instant)
        -> Result<GitComparisonData> {
        if !self.git || !self.index_present || self.comparison_index_id.is_none()
            || path.is_empty() || path.len()>1024 || !path.is_ascii() || !path.split('/').all(comparison_component)
            || self.index_blobs.keys().any(|p| !p.split('/').all(comparison_neighbor_component)) { return Err(Unsupported); }
        let conflicts=ConflictMask::new(self.conflicts.values().map(|(path,_)|path.as_str()),deadline)?;
        if conflicts.blocks(path) {return Err(Unsupported);}
        let common = self.common.as_ref().ok_or(Unsupported)?.try_clone().map_err(|_|Stale)?;
        let head = self.status_head(&common)?;
        let objects = self.optional(&common,"objects",false)?.ok_or(Unsupported)?;
        let mut total=0; let mut snapshots=Vec::new(); let mut listings=Vec::new(); let mut cache=None;
        let commit=self.loose_status_object(&objects,&head,&mut total,deadline,&mut snapshots,&mut listings,&mut cache)?;
        let commit=status_object_body(&commit,"commit",&head)?;
        let line=commit.split(|b|*b==b'\n').next().ok_or(Unsupported)?;
        let tree=status_oid(std::str::from_utf8(line.strip_prefix(b"tree ").ok_or(Unsupported)?).map_err(|_|Unsupported)?)?;
        let before=self.comparison_tree_path(&objects,tree,path,&mut total,deadline,&mut snapshots,&mut listings,&mut cache)?;
        // Index aliases, including ancestor aliases, cannot select a different file.
        let requested=path.to_owned();
        if comparison_has_aliases(self.index_blobs.keys().filter(|p|!conflicts.blocks(p)).chain(std::iter::once(&requested))) || Instant::now() >= deadline {
            return Err(Unsupported);
        }
        let indexed=self.index_blobs.get(path).copied();
        if new_file {
            if before.is_some() || indexed.is_some() { return Err(Unsupported); }
            self.admit_new_file(root, path, deadline)?;
        } else if !comparison_admitted(&conflicts,path,before.is_some(),indexed.is_some()) {
            return Err(Unsupported);
        }
        let (head_text,head_nontext)=match before { Some((_,oid))=>self.comparison_blob(&objects,&oid,&mut total,deadline,&mut snapshots,&mut listings,&mut cache)?, None=>(None,false) };
        let (index_text,index_nontext)=match indexed { Some((_,oid))=>self.comparison_blob(&objects,&oid,&mut total,deadline,&mut snapshots,&mut listings,&mut cache)?, None=>(None,false) };
        let (worktree,worktree_nontext)=self.comparison_working_file(root,path,deadline,new_file || indexed.is_some(),true)?;
        if new_file && (worktree_nontext || worktree.is_none()) { return Err(Unsupported); }
        for (file,bytes) in &snapshots { if Instant::now()>=deadline || bounded_bytes(file,bytes.len())? != *bytes { return Err(Stale); } }
        for (dir,entries) in &listings { if names(dir,false,deadline)? != *entries { return Err(Stale); } }
        self.holds.extend(snapshots.into_iter().map(|(file,_)|file));
        self.holds.extend(listings.into_iter().map(|(dir,_)|dir));
        self.holds.push(objects); self.verify_before(roots,deadline)?;
        if Instant::now()>=deadline { return Err(Unsupported); }
        // Retain the replacement only for the lifetime of this inventory.
        // A subsequent explicit unstage must reconstruct it from a fresh read.
        self.reviewed_change = None;
        let mut unstage_token = None;
        let mut stage_token = None;
        self.stage_change = None;
        self.stage_blob = None;
        let stage_allowed = self.managed.is_some() && self.conflicts.is_empty()
            && (new_file || indexed.is_some()) && !worktree_nontext && !index_nontext
            && (new_file || worktree.is_none() || self.check_stage_attributes(root, path).is_ok());
        if !head_nontext && !index_nontext && self.conflicts.is_empty() && self.managed.is_some() {
            for (file, bytes) in &self.edit_snapshots {
                let id = file_identity(file)?;
                if Some((id.volume, id.file)) != self.comparison_index_id { continue; }
                if stage_allowed {
                    let mode = indexed.map_or(0o100644, |(mode, _)| mode);
                    let blob = worktree.as_deref().map(|text| StageBlob::new(text.as_bytes())).transpose()?;
                    let target = blob.as_ref().map(|blob| (mode, blob.oid));
                    if let Ok(plan) = plan_reviewed_index_change(bytes, path, indexed, target) {
                        use sha2::{Digest, Sha256};
                        let mut hash = Sha256::new();
                        hash.update(b"managed-stage-v1");
                        hash.update(id.volume.to_le_bytes());
                        hash.update(id.file.to_le_bytes());
                        hash.update(head);
                        hash.update(Sha256::digest(bytes));
                        hash.update(Sha256::digest(&plan));
                        if let Some(blob) = &blob { hash.update(Sha256::digest(&blob.raw)); }
                        hash.update(path.as_bytes());
                        stage_token = Some(hash.finalize().into());
                        self.stage_change = Some(plan);
                        self.stage_blob = blob;
                    }
                }
                if let Ok(plan) = plan_reviewed_index_change(bytes, path, indexed, before) {
                    use sha2::{Digest, Sha256};
                    let mut hash = Sha256::new();
                    hash.update(b"managed-unstage-v1");
                    hash.update(id.volume.to_le_bytes());
                    hash.update(id.file.to_le_bytes());
                    hash.update(head);
                    hash.update(Sha256::digest(bytes));
                    hash.update(Sha256::digest(&plan));
                    hash.update(path.as_bytes());
                    unstage_token = Some(hash.finalize().into());
                    self.reviewed_change = Some(plan);
                }
                break;
            }
        }
        if Instant::now() >= deadline { return Err(Unsupported); }
        if new_file && stage_token.is_none() { return Err(Unsupported); }
        Ok(GitComparisonData { unstage_preview: unstage_token.is_some(), unstage_token, stage_token, head:head_text, index:index_text, worktree, head_mode:before.map(|v|v.0), index_mode:indexed.map(|v|v.0), head_nontext, index_nontext, worktree_nontext })
    }
    fn conflict_fingerprint(&mut self, deadline:Instant) -> Result<String> {
        if !self.git || !self.index_present || self.comparison_index_id.is_none() {return Err(Unsupported);}
        let common=self.common.as_ref().ok_or(Unsupported)?.try_clone().map_err(|_|Stale)?;
        let head=self.status_head(&common)?;
        comparison_page_fingerprint(head,self.index_fingerprint.ok_or(Unsupported)?,
            self.comparison_index_id.ok_or(Unsupported)?,&self.index_blobs,deadline)
    }
    pub(super) fn conflict_page(&mut self, roots:&OrdinarySourceRoots, start:usize, expected:Option<&str>, deadline:Instant)
        -> Result<crate::ordinary_profile::GitConflictPage> {
        if start>=DISCOVERY_ENTRIES || !start.is_multiple_of(CONFLICT_PAGE_SIZE) || (start>0 && expected.is_none()) {return Err(Unsupported);}
        let fingerprint=self.conflict_fingerprint(deadline)?;
        require_comparison_fingerprint(expected,&fingerprint)?;
        let page = conflict_page_rows(&self.conflicts, start, fingerprint, deadline)?;
        self.verify_before(roots, deadline)?;
        Ok(page)
    }

    // Read only the three authenticated unmerged index objects. The caller
    // supplies the exact path and stage-presence mask from the reviewed picker.
    pub(super) fn inspect_conflict(&mut self, roots:&OrdinarySourceRoots, path:&str, reviewed:u8, expected:Option<&str>, deadline:Instant)
        -> Result<crate::ordinary_profile::GitConflictStages> {
        if !self.git || !self.index_present || self.comparison_index_id.is_none()
            || path.is_empty() || path.len()>1024 || !path.is_ascii()
            || !path.split('/').all(comparison_component) || Instant::now()>=deadline {
            return Err(Unsupported);
        }
        if let Some(expected)=expected {
            let actual=self.conflict_fingerprint(deadline)?;
            require_comparison_fingerprint(Some(expected),&actual)?;
        }
        let (name,mask)=self.conflicts.get(&self.key(path)).ok_or(Stale)?;
        if name != path || *mask != reviewed { return Err(Stale); }
        let others=ConflictMask::new(self.conflicts.values().filter(|(name,_)|name != path)
            .map(|(name,_)|name.as_str()),deadline)?;
        let tracked=ConflictMask::new(self.index_blobs.keys().map(String::as_str),deadline)?;
        if others.blocks(path) || tracked.blocks(path) || comparison_has_aliases(self.index_blobs.keys()
            .chain(self.conflicts.values().map(|(name,_)|name))) { return Err(Unsupported); }
        let stages=*self.conflict_blobs.get(path).ok_or(Stale)?;
        let common=self.common.as_ref().ok_or(Unsupported)?.try_clone().map_err(|_|Stale)?;
        let _head=self.status_head(&common)?;
        let objects=self.optional(&common,"objects",false)?.ok_or(Unsupported)?;
        let mut total=0; let mut snapshots=Vec::new(); let mut listings=Vec::new(); let mut cache=None;
        let mut result: crate::ordinary_profile::GitConflictStages = [None, None, None];
        for (index, stage) in stages.into_iter().enumerate() {
            if let Some((mode,oid))=stage {
                let (text,_nontext)=self.comparison_blob(&objects,&oid,&mut total,deadline,
                    &mut snapshots,&mut listings,&mut cache)?;
                result[index]=Some((mode,text));
            }
        }
        for (file,bytes) in &snapshots {
            if Instant::now()>=deadline || bounded_bytes(file,bytes.len())? != *bytes {return Err(Stale);}
        }
        for (dir,entries) in &listings { if names(dir,false,deadline)? != *entries {return Err(Stale);} }
        self.holds.extend(snapshots.into_iter().map(|(file,_)|file));
        self.holds.extend(listings.into_iter().map(|(dir,_)|dir));
        self.holds.push(objects);
        self.verify_before(roots,deadline)?;
        if Instant::now()>=deadline {return Err(Unsupported);}
        Ok(result)
    }

    // Return a complete bounded set; any unsupported tree or exhausted budget fails closed.
    pub(super) fn discover_commit_changes(&mut self, roots:&OrdinarySourceRoots, base:&str, tip:&str, deadline:Instant) -> Result<Vec<String>> {
        if !self.git || !self.index_present || self.comparison_index_id.is_none() || Instant::now()>=deadline { return Err(Unsupported); }
        let before=comparison_commit_oid(base)?; let after=comparison_commit_oid(tip)?;
        if before==after { return Err(Unsupported); }
        let common=self.common.as_ref().ok_or(Unsupported)?.try_clone().map_err(|_|Stale)?;
        let _head=self.status_head(&common)?;
        let objects=self.optional(&common,"objects",false)?.ok_or(Unsupported)?;
        let mut total=0; let mut count=0; let mut snapshots=Vec::new(); let mut listings=Vec::new(); let mut cache=None;
        let mut trees=[IndexEntries::new(),IndexEntries::new()];
        for (slot,oid) in [before,after].into_iter().enumerate() {
            let commit=self.loose_status_object(&objects,&oid,&mut total,deadline,&mut snapshots,&mut listings,&mut cache)?;
            let body=status_object_body(&commit,"commit",&oid)?;
            let line=body.split(|b|*b==b'\n').next().ok_or(Unsupported)?;
            let tree=status_oid(std::str::from_utf8(line.strip_prefix(b"tree ").ok_or(Unsupported)?).map_err(|_|Unsupported)?)?;
            self.status_tree(&objects,&tree,"",0,&mut trees[slot],STATUS_FILES,true,&mut total,&mut count,deadline,&mut snapshots,&mut listings,&mut cache)?;
        }
        let paths=commit_changed_paths(&trees)?;
        let conflicts=ConflictMask::new(self.conflicts.values().map(|(name,_)|name.as_str()),deadline)?;
        if paths.iter().any(|p|conflicts.blocks(p)) || self.index_blobs.keys().any(|p|!p.split('/').all(comparison_neighbor_component)) {return Err(Unsupported);}
        let combined:BTreeSet<&String>=self.index_blobs.keys().filter(|p|!conflicts.blocks(p)).chain(paths.iter()).collect();
        if comparison_has_aliases(combined.into_iter()) {return Err(Unsupported);}
        for (file,bytes) in &snapshots { if Instant::now()>=deadline || bounded_bytes(file,bytes.len())? != *bytes {return Err(Stale);} }
        for (dir,entries) in &listings {if names(dir,false,deadline)? != *entries {return Err(Stale);}}
        self.holds.extend(snapshots.into_iter().map(|(file,_)|file));
        self.holds.extend(listings.into_iter().map(|(dir,_)|dir)); self.holds.push(objects);
        self.verify_before(roots,deadline)?;
        if Instant::now()>=deadline {return Err(Unsupported);} Ok(paths.into_iter().collect())
    }

    /// Compare one selected path between two explicit, immutable commit IDs.
    /// Both commits, their trees and blobs are authenticated and budgeted
    /// together; no ref, index entry or working file is used as file content.
    pub(super) fn compare_commits(&mut self, roots:&OrdinarySourceRoots, path:&str,
        base:&str, tip:&str, deadline:Instant) -> Result<crate::ordinary_profile::GitCommitComparison> {
        if !self.git || !self.index_present || self.comparison_index_id.is_none()
            || path.is_empty() || path.len()>1024 || !path.is_ascii()
            || !path.split('/').all(comparison_component) || Instant::now()>=deadline
            || self.index_blobs.keys().any(|p|!p.split('/').all(comparison_neighbor_component)) {
            return Err(Unsupported);
        }
        let before_oid=comparison_commit_oid(base)?;
        let after_oid=comparison_commit_oid(tip)?;
        if before_oid==after_oid {return Err(Unsupported);}
        let conflicts=ConflictMask::new(self.conflicts.values().map(|(name,_)|name.as_str()),deadline)?;
        if conflicts.blocks(path) {return Err(Unsupported);}
        let requested=path.to_owned();
        if comparison_has_aliases(self.index_blobs.keys().filter(|p|!conflicts.blocks(p))
            .chain(std::iter::once(&requested))) {return Err(Unsupported);}
        let common=self.common.as_ref().ok_or(Unsupported)?.try_clone().map_err(|_|Stale)?;
        let _head=self.status_head(&common)?;
        let objects=self.optional(&common,"objects",false)?.ok_or(Unsupported)?;
        let mut total=0; let mut snapshots=Vec::new(); let mut listings=Vec::new(); let mut cache=None;
        let mut entries=[None,None];
        for (slot,oid) in [before_oid,after_oid].into_iter().enumerate() {
            let commit=self.loose_status_object(&objects,&oid,&mut total,deadline,
                &mut snapshots,&mut listings,&mut cache)?;
            let commit=status_object_body(&commit,"commit",&oid)?;
            let line=commit.split(|b|*b==b'\n').next().ok_or(Unsupported)?;
            let tree=status_oid(std::str::from_utf8(line.strip_prefix(b"tree ").ok_or(Unsupported)?)
                .map_err(|_|Unsupported)?)?;
            entries[slot]=self.comparison_tree_path(&objects,tree,path,&mut total,deadline,
                &mut snapshots,&mut listings,&mut cache)?;
        }
        if entries.iter().all(Option::is_none) {return Err(Unsupported);}
        let mut content:[(Option<String>,bool);2]=[(None,false),(None,false)];
        for (slot,entry) in entries.iter().enumerate() {
            if let Some((_,oid))=entry {
                content[slot]=self.comparison_blob(&objects,oid,&mut total,deadline,
                    &mut snapshots,&mut listings,&mut cache)?;
            }
        }
        for (file,bytes) in &snapshots {
            if Instant::now()>=deadline || bounded_bytes(file,bytes.len())? != *bytes {return Err(Stale);}
        }
        for (dir,entries) in &listings {if names(dir,false,deadline)? != *entries {return Err(Stale);}}
        self.holds.extend(snapshots.into_iter().map(|(file,_)|file));
        self.holds.extend(listings.into_iter().map(|(dir,_)|dir));
        self.holds.push(objects);
        self.verify_before(roots,deadline)?;
        if Instant::now()>=deadline {return Err(Unsupported);}
        let [(before,before_nontext),(after,after_nontext)]=content;
        Ok(crate::ordinary_profile::GitCommitComparison {path:path.to_owned(),base:base.to_owned(),tip:tip.to_owned(),
            before,after,before_mode:entries[0].map(|entry|entry.0),after_mode:entries[1].map(|entry|entry.0),
            before_nontext,after_nontext})
    }

    // This intentionally covers a bounded prefix of tracked HEAD/index paths.
    // It does not enumerate untracked files or infer unresolved/binary status.
    pub(super) fn changed_files(&mut self, roots:&OrdinarySourceRoots, root:&File, deadline:Instant) -> Result<(Vec<String>,bool)> {
        let (paths,more,excluded,_) = self.changed_files_page(roots,root,0,None,deadline).map_err(ColdComposerError::from)?;
        Ok((paths,more || excluded))
    }
    pub(super) fn changed_files_page(&mut self, roots:&OrdinarySourceRoots, root:&File, start:usize, expected:Option<&str>, deadline:Instant)
        -> std::result::Result<(Vec<String>,bool,bool,String), crate::ordinary_profile::ChangedFilesPageError> {
        const CANDIDATES: usize = 32;
        if start >= DISCOVERY_ENTRIES || start % CANDIDATES != 0 || (start>0 && expected.is_none()) { return Err(Unsupported.into()); }
        if !self.git || !self.index_present || self.comparison_index_id.is_none()
            || self.index_blobs.keys().any(|p| !p.split('/').all(comparison_neighbor_component)) { return Err(Unsupported.into()); }
        changed_files_index_budget(self.index_entry_count)?;
        let conflicts=ConflictMask::new(self.conflicts.values().map(|(path,_)|path.as_str()),deadline)?;
        let common=self.common.as_ref().ok_or(Unsupported)?.try_clone().map_err(|_|Stale)?;
        let head=self.status_head(&common)?;
        let objects=self.optional(&common,"objects",false)?.ok_or(Unsupported)?;
        let mut total=0; let mut snapshots=Vec::new(); let mut listings=Vec::new(); let mut cache=None;
        let commit=self.loose_status_object(&objects,&head,&mut total,deadline,&mut snapshots,&mut listings,&mut cache)?;
        let commit=status_object_body(&commit,"commit",&head)?;
        let line=commit.split(|b|*b==b'\n').next().ok_or(Unsupported)?;
        let tree=status_oid(std::str::from_utf8(line.strip_prefix(b"tree ").ok_or(Unsupported)?).map_err(|_|Unsupported)?)?;
        let mut entries=BTreeMap::new(); let mut seen=0;
        let tree_limit = discovery_tree_budget(self.index_entry_count)?;
        self.status_tree(&objects,&tree,"",0,&mut entries,tree_limit,true,&mut total,&mut seen,deadline,&mut snapshots,&mut listings,&mut cache)?;
        if comparison_has_aliases(entries.keys().chain(self.index_blobs.keys()).filter(|p|!conflicts.blocks(p))) { return Err(Unsupported.into()); }
        let fingerprint=comparison_page_fingerprint(head,self.index_fingerprint.ok_or(Unsupported)?,
            self.comparison_index_id.ok_or(Unsupported)?,&self.index_blobs,deadline)?;
        require_comparison_fingerprint(expected,&fingerprint)?;
        let all:BTreeSet<String>=entries.keys().chain(self.index_blobs.keys()).cloned().collect();
        if Instant::now() >= deadline { return Err(crate::ordinary_profile::ChangedFilesPageError::ScanLimit); }
        let mut result=Vec::new(); let mut eligible=0usize; let mut more=false; let mut excluded=!self.conflicts.is_empty(); let mut working_bytes=0usize;
        for path in all {
            if Instant::now()>=deadline { return Err(crate::ordinary_profile::ChangedFilesPageError::ScanLimit); }
            if !comparison_admitted(&conflicts,&path,entries.contains_key(&path),self.index_blobs.contains_key(&path))
                || !path.split('/').all(comparison_component) { excluded=true; continue; }
            let ordinal=eligible; eligible+=1;
            match comparison_candidate_window(start,ordinal) {
                0 => continue,
                2 => { more=true; continue; },
                _ => (),
            }
            let before=entries.get(&path).copied(); let indexed=self.index_blobs.get(&path).copied();
            let (working,nontext)=self.comparison_working_file(root,&path,deadline,indexed.is_some(),true)?;
            if nontext {
                // A non-text working side cannot establish an unstaged diff,
                // but the authenticated HEAD and index still prove a staged
                // change. The selected comparison reports that side unavailable.
                excluded=true;
                if before != indexed { result.push(path); }
                continue;
            }
            if let Some(text)=&working {
                working_bytes=working_bytes.checked_add(text.len()).filter(|n|*n<=8*1024*1024).ok_or(crate::ordinary_profile::ChangedFilesPageError::ScanLimit)?;
            }
            if comparison_file_changed(before,indexed,working.as_deref())? { result.push(path); }
        }
        for (file,bytes) in &snapshots { if Instant::now()>=deadline { return Err(crate::ordinary_profile::ChangedFilesPageError::ScanLimit); } if bounded_bytes(file,bytes.len())? != *bytes { return Err(Stale.into()); } }
        for (dir,entries) in &listings { if names(dir,false,deadline)? != *entries { return Err(Stale.into()); } }
        self.holds.extend(snapshots.into_iter().map(|(file,_)|file));
        self.holds.extend(listings.into_iter().map(|(dir,_)|dir));
        self.holds.push(objects); self.verify_before(roots,deadline)?;
        if Instant::now()>=deadline { return Err(crate::ordinary_profile::ChangedFilesPageError::ScanLimit); }
        Ok((result,more,excluded,fingerprint))
    }
    fn scan_untracked(&mut self, dir: File, prefix: &str, depth: usize, entries_seen: &mut usize,
        count: &mut usize, listings: &mut Vec<(File,BTreeMap<String,bool>)>, deadline: Instant) -> Result<()> {
        if depth > 16 || !status_handle_capacity(self.holds.len(),self.absent.len(),self.working_snapshots.len(),listings.len()) || Instant::now() >= deadline { return Err(Unsupported); }
        self.check_directory(&dir,prefix,deadline)?;
        let entries = names(&dir,false,deadline)?;
        for (name,is_dir) in &entries {
            *entries_seen += 1;
            if *entries_seen > STATUS_HANDLES || Instant::now() >= deadline
                || !status_handle_capacity(self.holds.len(),self.absent.len(),self.working_snapshots.len(),listings.len()+2) { return Err(Unsupported); }
            let path = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
            if !self.include(&path,*is_dir)? { continue; }
            if !index_status_component(name) || path.len() > 1024 { return Err(Unsupported); }
            let file = self.optional(&dir,name,!is_dir)?.ok_or(Stale)?;
            let observed = normalized_path(&file,0)?;
            let expected = format!("{}\\{}",normalized_path(&dir,0)?.trim_end_matches('\\'),name);
            if observed != expected { return Err(Unsupported); }
            if *is_dir {
                self.scan_untracked(file,&path,depth+1,entries_seen,count,listings,deadline)?;
            } else {
                if !self.tracked.contains(&self.key(&path)) { *count += 1; }
                self.holds.push(file);
            }
        }
        listings.push((dir,entries));
        Ok(())
    }

    pub(super) fn untracked_status(&mut self, roots: &OrdinarySourceRoots, root: &File, deadline: Instant) -> Result<usize> {
        if !self.git || !self.index_present { return Err(Unsupported); }
        let mut listings = Vec::new();
        let mut entries_seen = 0;
        let mut count = 0;
        self.scan_untracked(root.try_clone().map_err(|_| Stale)?,"",0,&mut entries_seen,&mut count,&mut listings,deadline)?;
        for (dir,entries) in &listings {
            if names(dir,false,deadline)? != *entries { return Err(Stale); }
        }
        self.verify_before(roots,deadline)?;
        self.holds.extend(listings.into_iter().map(|(dir,_)|dir));
        Ok(count)
    }
}
#[cfg(test)]
mod git_status_observation_tests {
    #[::core::prelude::v1::test]
    fn changed_files_budget_distinguishes_limit_from_invalid_data() {
        use crate::ordinary_profile::ChangedFilesPageError as E;
        assert_eq!(changed_files_index_budget(DISCOVERY_ENTRIES), Ok(()));
        assert_eq!(changed_files_index_budget(DISCOVERY_ENTRIES + 1), Err(E::ScanLimit));
        let expired = Instant::now() - std::time::Duration::from_secs(1);
        assert_eq!(E::Unsupported.with_deadline(expired), E::ScanLimit);
        assert_eq!(E::Stale.with_deadline(expired), E::Stale);
        assert_eq!(E::Unknown.with_deadline(expired), E::Unknown);
    }

    #[::core::prelude::v1::test]
    fn staged_tree_special_modes_compare_without_opening_objects() {
        for (raw, mode) in [(b"120000".as_slice(), 0o120000), (b"160000".as_slice(), 0o160000)] {
            assert_eq!(status_leaf_mode(raw, false).unwrap(), mode);
            assert!(status_leaf_mode(raw, true).is_err());
            let head = BTreeMap::from([("entry".to_owned(), (mode, [1;20]))]);
            assert_eq!(head, head.clone());
            let mut index = head.clone();
            index.insert("entry".into(), (0o100644, [1;20]));
            assert_ne!(head, index);
            index.remove("entry");
            assert_ne!(head, index);
        }
        assert!(status_leaf_mode(b"100600", false).is_err());
    }

    #[::core::prelude::v1::test]
    fn selected_symlink_and_submodule_tree_entries_fail_closed() {
        for mode in ["120000", "160000"] {
            let mut body = format!("{mode} selected\0").into_bytes();
            body.extend_from_slice(&[1; 20]);
            assert!(comparison_tree_entry(&body, "selected", Instant::now() + std::time::Duration::from_secs(1)).is_err());
        }
    }

    #[::core::prelude::v1::test]
    fn commit_discovery_is_complete_sorted_and_rejects_unsafe_input() {
        let entry=(0o100644,[1;20]); let changed=(0o100644,[2;20]);
        let mut trees=[IndexEntries::new(),IndexEntries::new()];
        trees[0].insert("z.txt".into(),entry); trees[0].insert("same.txt".into(),entry);
        trees[1].insert("a.txt".into(),entry); trees[1].insert("z.txt".into(),changed); trees[1].insert("same.txt".into(),entry);
        assert_eq!(commit_changed_paths(&trees).unwrap().into_iter().collect::<Vec<_>>(),vec!["a.txt".to_owned(),"z.txt".to_owned()]);
        trees[1].insert(".env".into(),entry); assert!(commit_changed_paths(&trees).is_err()); trees[1].remove(".env");
        trees[1].insert("Z.txt".into(),entry); assert!(commit_changed_paths(&trees).is_err()); trees[1].remove("Z.txt");
        for i in 0..=STATUS_FILES {trees[1].insert(format!("file-{i:03}.txt"),entry);}
        assert!(commit_changed_paths(&trees).is_err());
    }

    use super::*;
    #[::core::prelude::v1::test]
    fn handle_budget_counts_retained_working_files_and_overflow() {
        assert!(status_handle_capacity(480, 0, 29, 2));
        assert!(!status_handle_capacity(480, 0, 30, 2));
        assert!(!status_handle_capacity(usize::MAX, 1, 0, 0));
    }
    use ring::digest::{digest,SHA1_FOR_LEGACY_USE_ONLY};

    #[::core::prelude::v1::test]
    fn packed_empty_tree_uses_the_git_object_id() {
        use musebench_core::{git_pack_decode, git_pack_index::PackIndex};
        let hash = |bytes: &[u8]| -> [u8;20] {
            digest(&SHA1_FOR_LEGACY_USE_ONLY, bytes).as_ref().try_into().unwrap()
        };
        let oid = status_oid("4b825dc642cb6eb9a060e54bf8d69288fbee4904").unwrap();
        let mut pack = b"PACK\0\0\0\x02\0\0\0\x01".to_vec();
        pack.extend([32,120,156,3,0,0,0,0,1]); // tree, zero bytes, zlib
        let checksum = hash(&pack);
        pack.extend(checksum);
        let mut idx = b"\xfftOc\0\0\0\x02".to_vec();
        for i in 0..=255u8 {
            idx.extend(u32::from(i >= oid[0]).to_be_bytes());
        }
        idx.extend(oid);
        idx.extend(0xc2b64258u32.to_be_bytes());
        idx.extend(12u32.to_be_bytes());
        idx.extend(checksum);
        let trailer = hash(&idx);
        idx.extend(trailer);
        let index = PackIndex::parse(&idx, &pack, hash).unwrap();
        assert_eq!(git_pack_decode::decode(&pack, &index, &oid, 1, hash), Some(("tree".to_owned(), Vec::new())));
    }

    #[::core::prelude::v1::test]
    fn selected_tree_lookup_handles_many_siblings_and_rejects_aliases() {
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        let mut body = Vec::new();
        for i in 0..200 {
            body.extend_from_slice(format!("100644 file-{i:03}.txt\0").as_bytes());
            body.extend_from_slice(&[1;20]);
        }
        body.extend_from_slice(b"120000 unrelated-link\0");
        body.extend_from_slice(&[2;20]);
        assert_eq!(comparison_tree_entry(&body,"file-150.txt",deadline).unwrap(),Some((0o100644,[1;20])));
        assert!(comparison_tree_entry(&body,"missing.txt",deadline).unwrap().is_none());
        assert!(comparison_tree_entry(&body,"unrelated-link",deadline).is_err());
        assert!(comparison_neighbor_component(".env.local"));
        assert!(!comparison_neighbor_component("file-150.txt."));
        assert!(!comparison_neighbor_component("GIT~1"));
        body.extend_from_slice(b"100644 FILE-150.TXT\0");
        body.extend_from_slice(&[3;20]);
        assert!(comparison_tree_entry(&body,"file-150.txt",deadline).is_err());
        assert!(comparison_tree_entry(&body[..body.len()-1],"file-150.txt",deadline).is_err());
    }

    #[::core::prelude::v1::test]
    fn working_snapshot_detects_same_length_edits_and_truncation() {
        use std::os::windows::fs::FileExt;
        use std::io::Write;
        let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let path=std::env::temp_dir().join(format!("muse-git-observation-{}-{nonce}",std::process::id()));
        let mut file=std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).unwrap();
        file.write_all(b"before").unwrap();
        assert!(verify_working_snapshot(&file,b"before").is_ok());
        assert_eq!(file.seek_write(b"after!",0).unwrap(),6);
        assert!(verify_working_snapshot(&file,b"before").is_err());
        file.set_len(2).unwrap();
        assert!(verify_working_snapshot(&file,b"after!").is_err());
        drop(file);
        std::fs::remove_file(path).unwrap();
    }

    #[::core::prelude::v1::test]
    fn commit_comparison_requires_full_lowercase_nonzero_object_id() {
        assert!(comparison_commit_oid("0123456789abcdef0123456789abcdef01234567").is_ok());
        for invalid in ["0123456", "0123456789ABCDEF0123456789abcdef01234567",
            "0000000000000000000000000000000000000000", "g123456789abcdef0123456789abcdef01234567"] {
            assert!(comparison_commit_oid(invalid).is_err(),"{invalid}");
        }
    }

    #[::core::prelude::v1::test]
    fn comparison_refuses_binary_and_sensitive_paths() {
        assert_eq!(comparison_text(b"a\r\nb\n").unwrap(), "a\r\nb\n");
        assert!(comparison_text(&[0xff]).is_err());
        assert!(comparison_text(b"secret\0bytes").is_err());
        for name in [".env.local", "secret.txt", "credentials.json", "config.json.bak", "id_rsa.bak", "cert.pem.old"] {
            assert!(!comparison_component(name), "{name}");
        }
        assert!(!index_status_component(".env"));
        assert!(!index_status_component("auth.json"));
        assert!(!index_status_component("CON.txt"));
        assert!(index_status_component("source.rs"));
    }

    #[::core::prelude::v1::test]
    fn conflict_pages_reach_later_paths_and_disclose_exclusions() {
        let mut conflicts=BTreeMap::new();
        for i in 0..17 {
            let name=format!("src/file-{i:02}.rs");
            conflicts.insert(name.clone(),(name,0b1110));
        }
        conflicts.insert("src/secret.txt".into(),("src/secret.txt".into(),0b0110));
        let deadline=Instant::now()+std::time::Duration::from_secs(5);
        let read = |start| conflict_page_rows(&conflicts, start, "review".into(), deadline);
        for start in [0, 8] {
            let page = read(start).unwrap();
            assert_eq!(page.paths.len(), 8);
            assert!(page.more && page.excluded);
        }
        let last = read(16).unwrap();
        assert_eq!(last.paths, vec![("src/file-16.rs".into(), 0b1110)]);
        assert!(!last.more);
        assert!(read(24).is_err());
        assert!(require_comparison_fingerprint(Some("old"),"new").is_err());
    }

    #[::core::prelude::v1::test]
    fn unmerged_paths_and_case_aliases_are_excluded_without_blocking_siblings() {
        let mask=ConflictMask::new(["src/file.rs"].into_iter(),Instant::now()+std::time::Duration::from_secs(5)).unwrap();
        for path in ["src/file.rs","SRC/File.rs","src","SRC/file.rs/child"] {
            assert!(mask.blocks(path),"{path}");
        }
        for path in ["src/other.rs","src/file.rs2","src2"] {
            assert!(!mask.blocks(path),"{path}");
        }
    }

    #[::core::prelude::v1::test]
    fn unrelated_conflict_allows_head_only_deletion_but_not_conflict_aliases() {
        let mask=ConflictMask::new(["src/conflict.rs"].into_iter(),Instant::now()+std::time::Duration::from_secs(5)).unwrap();
        assert!(comparison_admitted(&mask,"src/deleted.rs",true,false));
        assert!(comparison_file_changed(Some((0o100644,[1;20])),None,None).unwrap());
        // A staged deletion with an extant untracked replacement is not read.
        assert!(comparison_file_changed(Some((0o100644,[1;20])),None,Some("replacement")).is_err());
        assert!(!comparison_admitted(&mask,"src/conflict.rs",true,false));
        assert!(!comparison_admitted(&mask,"SRC/CONFLICT.RS",true,false));
        assert!(!comparison_admitted(&mask,"src",true,false));
        assert!(!comparison_admitted(&mask,"src/conflict.rs/child",true,false));
        assert!(!comparison_admitted(&mask,"src/untracked.rs",false,false));
    }

    #[::core::prelude::v1::test]
    fn comparison_detects_ancestor_and_file_case_aliases() {
        for names in [["src/a.rs", "SRC/b.rs"], ["src/a.rs", "src/A.rs"]] {
            let paths: Vec<String> = names.into_iter().map(str::to_owned).collect();
            assert!(comparison_has_aliases(paths.iter()));
        }
        let paths: Vec<String> = ["src/a.rs", "src/b.rs"].into_iter().map(str::to_owned).collect();
        assert!(!comparison_has_aliases(paths.iter()));
    }

    #[::core::prelude::v1::test]
    fn tracked_change_inventory_checks_each_side() {
        let oid: [u8;20] = digest(&SHA1_FOR_LEGACY_USE_ONLY,b"blob 3\0abc").as_ref().try_into().unwrap();
        let entry=Some((0o100644,oid));
        assert!(!comparison_file_changed(entry,entry,Some("abc")).unwrap());
        assert!(comparison_file_changed(entry,entry,Some("changed")).unwrap());
        assert!(comparison_file_changed(entry,entry,None).unwrap());
        assert!(comparison_file_changed(None,entry,Some("abc")).unwrap());
        assert!(comparison_file_changed(entry,None,None).unwrap());
        assert!(comparison_file_changed(entry,None,Some("untracked")).is_err());
        assert!(comparison_file_changed(entry,Some((0o100755,oid)),Some("abc")).unwrap());
    }

    #[::core::prelude::v1::test]
    fn candidate_windows_are_bounded_and_nonoverlapping() {
        assert_eq!(comparison_candidate_window(32,31),0);
        assert_eq!(comparison_candidate_window(32,32),1);
        assert_eq!(comparison_candidate_window(32,63),1);
        assert_eq!(comparison_candidate_window(32,64),2);
        assert_eq!(comparison_candidate_window(128,127),0);
        assert_eq!(comparison_candidate_window(128,128),1);
        assert_eq!(comparison_candidate_window(128,160),2);
        assert_eq!(discovery_tree_budget(160).unwrap(),3936);
        assert_eq!(discovery_tree_budget(4096).unwrap(),0);
        assert!(discovery_tree_budget(4097).is_err());
    }

    #[::core::prelude::v1::test]
    fn discovery_overlap_windows_preserve_changes_and_protected_filter() {
        let oid: [u8;20] = digest(&SHA1_FOR_LEGACY_USE_ONLY,b"blob 3\0abc").as_ref().try_into().unwrap();
        let mut head = IndexEntries::new();
        let mut index = IndexEntries::new();
        for n in 0..160 {
            let name = format!("file-{n:03}.txt");
            head.insert(name.clone(),(0o100644,oid));
            index.insert(name,(0o100644,oid));
        }
        head.insert(".env.local".into(),(0o100644,oid));
        index.insert(".env.local".into(),(0o100644,oid));
        index.remove("file-130.txt");
        index.insert("file-159.txt".into(),(0o100755,oid));
        assert!(head.len() <= discovery_tree_budget(index.len()).unwrap());
        assert!(!comparison_has_aliases(head.keys().chain(index.keys())));
        let all: BTreeSet<_> = head.keys().chain(index.keys()).cloned().collect();
        let eligible: Vec<_> = all.iter().filter(|p| p.split('/').all(comparison_component)).collect();
        assert_eq!(eligible.len(),160);
        let late: Vec<_> = eligible.into_iter().enumerate().filter(|(i,_)| comparison_candidate_window(128,*i)==1).map(|(_,p)|p).collect();
        assert_eq!(late.len(),32);
        assert!(late.iter().any(|p| p.as_str()=="file-130.txt"));
        assert!(comparison_file_changed(head.get("file-130.txt").copied(),None,None).unwrap());
        assert!(comparison_file_changed(head.get("file-159.txt").copied(),index.get("file-159.txt").copied(),Some("abc")).unwrap());
        assert!(!comparison_file_changed(head.get("file-128.txt").copied(),index.get("file-128.txt").copied(),Some("abc")).unwrap());
    }

    #[::core::prelude::v1::test]
    fn staged_status_requires_exact_loose_object_identity_and_type() {
        let bytes = b"tree 0\0";
        let oid: [u8;20] = digest(&SHA1_FOR_LEGACY_USE_ONLY,bytes).as_ref().try_into().unwrap();
        assert_eq!(status_object_body(bytes,"tree",&oid).unwrap(),b"");
        assert!(status_object_body(bytes,"commit",&oid).is_err());
        assert!(status_object_body(b"tree 1\0x","tree",&oid).is_err());
        assert!(status_oid("0000000000000000000000000000000000000000").is_err());
    }

    #[::core::prelude::v1::test]
    fn untracked_status_requires_proven_local_ignore_decision() {
        let mut inventory = Inventory { git:true, ..Inventory::default() };
        assert!(inventory.include("new.txt",false).is_err());
        inventory.rules(b"ignored.txt\n").unwrap();
        assert!(!inventory.include("ignored.txt",false).unwrap());
        inventory.no_global = true;
        assert!(inventory.include("new.txt",false).unwrap());
    }
}

#[cfg(test)]
mod full_index_preview_cost_tests {
    use super::*;
    use ring::digest::{digest, SHA1_FOR_LEGACY_USE_ONLY};

    fn full_index() -> Vec<u8> {
        let mut bytes = b"DIRC\0\0\0\x02".to_vec();
        bytes.extend_from_slice(&4096u32.to_be_bytes());
        for n in 0..4096 {
            let path = format!("src/group-{:02}/file-{n:04}.txt", n / 64);
            let start = bytes.len();
            bytes.extend_from_slice(&[0; 24]);
            bytes.extend_from_slice(&0o100644u32.to_be_bytes());
            bytes.extend_from_slice(&[0; 12]);
            bytes.extend_from_slice(&[1; 20]);
            bytes.extend_from_slice(&(path.len() as u16).to_be_bytes());
            bytes.extend_from_slice(path.as_bytes());
            bytes.push(0);
            while (bytes.len() - start) % 8 != 0 { bytes.push(0); }
        }
        let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &bytes);
        bytes.extend_from_slice(checksum.as_ref());
        bytes
    }

    #[::core::prelude::v1::test]
    #[ignore = "Run explicitly with --ignored --nocapture to measure full-index preview cost"]
    fn full_index_preview_cost_and_owned_path_storage() {
        use std::{hint::black_box, time::Instant};
        let index = full_index();
        let path = "src/group-32/file-2080.txt";
        let old = Some((0o100644, [1; 20]));
        let new = Some((0o100644, [2; 20]));
        let start = Instant::now();
        let mut inventory = Inventory::default();
        inventory.index_mode(black_box(&index), false).unwrap();
        let parse_time = start.elapsed();
        assert_eq!(inventory.index_blobs.len(), 4096);
        // String capacities measure retained path allocations. Collection nodes,
        // allocator overhead and the planner's transient allocations are excluded.
        let path_bytes: usize = inventory.index_blobs.keys().map(String::capacity).sum::<usize>()
            + inventory.tracked.iter().map(String::capacity).sum::<usize>()
            + inventory.parents.iter().map(String::capacity).sum::<usize>();
        let start = Instant::now();
        let output = plan_reviewed_index_change(black_box(&index), path, old, new).unwrap();
        let plan_time = start.elapsed();
        let mut verified = Inventory::default();
        verified.index_mode(&output, false).unwrap();
        assert_eq!(verified.index_blobs.get(path).copied(), new);
        assert_eq!(verified.index_blobs.len(), inventory.index_blobs.len());
        eprintln!("index_bytes={} parse={parse_time:?} preview={plan_time:?} retained_path_capacity_bytes={path_bytes} output_bytes={}",
            index.len(), output.len());
    }
}
