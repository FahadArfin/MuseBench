// Private-copy and tracked checkout text editing. A protected preimage is written before
// the exact existing-file write is admitted. Unsettled copies are read-only.
use crate::protection::{ProtectedBytes, SecretProtector, SecretPurpose};
use crate::ordinary_profile::DictationRecoveryStore;
use base64::{Engine, engine::general_purpose::STANDARD};
use zeroize::Zeroizing;

const TEXT_LIMIT: usize = 64 * 1024;
const SEALED_LIMIT: usize = 262_144;
const DOMAIN: &[u8] = b"MuseBench/ProjectTextReview/v1\0";

fn text_digest(bytes: &[u8]) -> String { format!("{:x}",Sha256::digest(bytes)) }

#[derive(Clone,Copy)]
struct Encoding { bom: bool, crlf: bool, normalized: bool }
impl Encoding {
    fn decode(bytes: &[u8]) -> Result<(Self,String)> {
        if bytes.len() > TEXT_LIMIT { return Err(Unsupported); }
        let (bom,raw) = bytes.strip_prefix(b"\xef\xbb\xbf").map_or((false,bytes),|s|(true,s));
        let text = std::str::from_utf8(raw).map_err(|_| Unsupported)?;
        if text.chars().any(|c| c.is_control() && !matches!(c,'\n'|'\r'|'\t')) { return Err(Unsupported); }
        let has_crlf = text.contains("\r\n");
        let without_pairs = text.replace("\r\n", "\n");
        let lone_cr = without_pairs.contains('\r');
        let lone_lf = raw.iter().enumerate().any(|(i,b)|*b==b'\n' && (i==0 || raw[i-1]!=b'\r'));
        let normalized = lone_cr || has_crlf && lone_lf;
        let crlf = has_crlf && !normalized;
        Ok((Self{bom,crlf,normalized},without_pairs.replace('\r',"\n")))
    }
    fn encode(self,text:&str) -> Result<Vec<u8>> {
        if text.len() > TEXT_LIMIT || text.chars().any(|c|c.is_control() && !matches!(c,'\n'|'\t')) { return Err(Unsupported); }
        let mut bytes = if self.bom { b"\xef\xbb\xbf".to_vec() } else { Vec::new() };
        if self.crlf { bytes.extend_from_slice(text.replace('\n',"\r\n").as_bytes()); }
        else { bytes.extend_from_slice(text.as_bytes()); }
        if bytes.len()>TEXT_LIMIT { return Err(Unsupported); }
        Ok(bytes)
    }
}

// Preserve a separator only when its preceding line can be matched to the
// original without guessing. A changed document matches only lines unique in
// both versions; moved unique lines retain their own separator.
fn preserve_line_endings(
    raw: &[u8],
    proposed: &str,
    crlf: bool,
) -> Result<(Vec<u8>, usize, usize)> {
    use std::collections::BTreeMap;
    let (encoding, _) = Encoding::decode(raw)?;
    if proposed.len() > TEXT_LIMIT
        || proposed
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
    {
        return Err(Unsupported);
    }
    let data = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    let original = std::str::from_utf8(data).map_err(|_| Unsupported)?;
    let bytes = original.as_bytes();
    let mut old = Vec::<(&str, &[u8])>::new();
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        if matches!(bytes[at], b'\r' | b'\n') {
            let end = at;
            at += 1;
            if bytes[end] == b'\r' && bytes.get(at) == Some(&b'\n') {
                at += 1;
            }
            old.push((&original[start..end], &bytes[end..at]));
            start = at;
        } else {
            at += 1;
        }
    }
    old.push((&original[start..], &[]));
    let new: Vec<&str> = proposed.split('\n').collect();
    let mut mapping = vec![None; new.len()];
    if old.len() == new.len() && old.iter().zip(&new).all(|((line, _), next)| *line == *next) {
        for (index, slot) in mapping.iter_mut().enumerate() {
            *slot = Some(index);
        }
    } else {
        let mut old_unique: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
        for (i, (line, _)) in old.iter().enumerate() {
            let row = old_unique.entry(*line).or_insert((0, i));
            row.0 += 1;
        }
        let mut new_count: BTreeMap<&str, usize> = BTreeMap::new();
        for line in &new {
            *new_count.entry(*line).or_default() += 1;
        }
        for (i, line) in new.iter().enumerate() {
            if let Some((1, index)) = old_unique.get(*line) {
                if new_count.get(*line) == Some(&1) {
                    mapping[i] = Some(*index);
                }
            }
        }
    }
    let chosen: &[u8] = if crlf { b"\r\n" } else { b"\n" };
    let mut separators: Vec<(&[u8], bool)> = (0..new.len().saturating_sub(1))
        .map(|i| {
            mapping[i]
                .and_then(|j| (!old[j].1.is_empty()).then_some((old[j].1, true)))
                .unwrap_or((chosen, false))
        })
        .collect();
    // A retained lone CR immediately followed by an empty line's LF would
    // decode as one CRLF. Reassign the preceding boundary to the chosen style.
    for i in (0..separators.len().saturating_sub(1)).rev() {
        if separators[i].0 == b"\r" && new[i + 1].is_empty() && separators[i + 1].0 == b"\n" {
            separators[i] = (chosen, false);
        }
    }
    let mut out = Vec::with_capacity(raw.len().max(proposed.len()));
    if encoding.bom {
        out.extend_from_slice(b"\xef\xbb\xbf");
    }
    let (mut kept, mut assigned) = (0, 0);
    for (i, line) in new.iter().enumerate() {
        out.extend_from_slice(line.as_bytes());
        if let Some((separator, preserved)) = separators.get(i) {
            out.extend_from_slice(separator);
            if *preserved {
                kept += 1;
            } else {
                assigned += 1;
            }
        }
        if out.len() > TEXT_LIMIT {
            return Err(Unsupported);
        }
    }
    if Encoding::decode(&out)?.1 != proposed {
        return Err(Unsupported);
    }
    Ok((out, kept, assigned))
}

#[derive(serde::Serialize,serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    identity: [u64; 2],
    committed: bool,
    bom: bool,
    crlf: bool,
    before: String,
    after: String,
    // Older records are still readable through the original project owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    source: Option<BackupSource>,
}
impl Drop for Record {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.before.zeroize();
        self.after.zeroize();
    }
}

include!("closed_project_text_backups.rs");
impl Record {
    fn bytes(&self)->Result<(Vec<u8>,Vec<u8>)> {
        let before = STANDARD.decode(&self.before).map_err(|_|Unsupported)?;
        let after = STANDARD.decode(&self.after).map_err(|_|Unsupported)?;
        if before.len()>TEXT_LIMIT || after.len()>TEXT_LIMIT { return Err(Unsupported); }
        Ok((before,after))
    }
    fn review_text(&self)->Result<(Zeroizing<String>,Zeroizing<String>)> {
        let (before,after)=self.bytes()?;
        let (_,prior)=Encoding::decode(&before)?;
        let (_,proposed)=Encoding::decode(&after)?;
        Ok((Zeroizing::new(prior), Zeroizing::new(proposed)))
    }
    fn report(&self)->Result<String> {
        let (prior,proposed)=self.review_text()?;
        Ok(format!("Protected historical project file recovery. A write may have been interrupted. Text display normalizes line endings; the protected record retains the original bytes.\n\nOriginal text:\n{}\n\nReviewed replacement:\n{}",prior.as_str(),proposed.as_str()))
    }
}

/// A review ticket never grants permission to recreate or change the source.
pub struct ProjectTextRecovery {
    checkout: Option<Arc<exec_turn::EditStamp>>,
    tag: [u8;32],
    task: String,
    path: String,
    digest: String,
    original: Zeroizing<String>,
    replacement: Zeroizing<String>,
    committed: bool,
}
impl ProjectTextRecovery {
    pub fn path(&self) -> &str { &self.path }
    pub fn original(&self) -> &str { &self.original }
    pub fn replacement(&self) -> &str { &self.replacement }
    pub fn committed(&self) -> bool { self.committed }
    pub fn report(&self) -> String {
        let status = if self.committed { "Saved undo record" } else { "Unconfirmed write" };
        format!("{status}. Current file contents have not been checked. Text display normalizes line endings; the protected record retains the original bytes.\n\nOriginal text:\n{}\n\nReviewed replacement:\n{}",self.original(),self.replacement())
    }
    pub fn digest(&self) -> &str { &self.digest }
}

pub struct ProjectTextEdit {
    review_owner: Arc<()>,
    checkout: Option<Arc<exec_turn::EditStamp>>,
    tag:[u8;32], task:String, generation:u64, index:usize, path:String, identity:Identity,
    encoding:Encoding, text:String, raw:Vec<u8>, digest:String,
    undo:Option<String>, undo_raw:Option<Vec<u8>>, recovery:Option<String>, recovery_digest:Option<String>, blocked:bool,
}
pub struct ProjectTextSaveReview { owner: Arc<()>, tag:[u8;32], source:String, text:String, digest:String, bytes:Vec<u8>, restoring:bool, line_endings:Option<(usize,usize,bool)> }
impl ProjectTextSaveReview {
    pub fn text(&self)->&str { &self.text }
    pub fn digest(&self)->&str { &self.digest }
    pub fn bytes(&self)->usize { self.bytes.len() }
    pub fn restores_original_bytes(&self)->bool { self.restoring }
    /// Preserved boundaries, assigned boundaries, and assigned style (true = CRLF).
    pub fn line_endings(&self)->Option<(usize,usize,bool)> { self.line_endings }
}
impl ProjectTextEdit {
    pub fn checkout_branch(&self) -> Option<&str> {
        self.checkout.as_ref().map(|stamp| stamp.branch())
    }
    pub fn path(&self)->&str { &self.path }
    pub fn text(&self)->&str { &self.text }
    pub fn source_digest(&self)->&str { &self.digest }
    pub fn undo_text(&self)->Option<&str> { self.undo.as_deref() }
    pub fn normalizes_line_endings(&self)->bool { self.encoding.normalized }
    pub fn is_blocked(&self)->bool { self.blocked }
    pub fn recovery_text(&self)->Option<&str> { self.recovery.as_deref() }
    pub fn review(&self,proposed:&str)->Result<ProjectTextSaveReview> {
        if self.blocked { return Err(Stale); }
        let bytes=self.encoding.encode(proposed)?;
        if Encoding::decode(&bytes)?.1 != proposed || bytes==self.raw { return Err(Unsupported); }
        Ok(ProjectTextSaveReview{owner:self.review_owner.clone(),tag:self.tag,source:self.digest.clone(),text:proposed.into(),digest:text_digest(&bytes),bytes,restoring:false,line_endings:None})
    }
    pub fn review_preserving_line_endings(&self,proposed:&str,crlf:bool)->Result<ProjectTextSaveReview> {
        if self.blocked { return Err(Stale); }
        let (bytes,preserved,assigned)=preserve_line_endings(&self.raw,proposed,crlf)?;
        if bytes==self.raw {return Err(Unsupported);}
        Ok(ProjectTextSaveReview{owner:self.review_owner.clone(),tag:self.tag,source:self.digest.clone(),text:proposed.into(),
            digest:text_digest(&bytes),bytes,restoring:false,line_endings:Some((preserved,assigned,crlf))})
    }
    pub fn review_undo(&self)->Result<ProjectTextSaveReview> {
        if self.blocked {return Err(Stale);}
        let text=self.undo.as_ref().ok_or(Stale)?;
        let bytes=self.undo_raw.as_ref().ok_or(Stale)?.clone();
        if bytes==self.raw || Encoding::decode(&bytes)?.1 != *text {return Err(Stale);}
        Ok(ProjectTextSaveReview{owner:self.review_owner.clone(),tag:self.tag,source:self.digest.clone(),text:text.clone(),digest:text_digest(&bytes),bytes,restoring:true,line_endings:None})
    }
}

fn recovery_error(error: crate::ordinary_profile::OrdinaryRecoveryError)->ColdComposerError {
    use crate::ordinary_profile::OrdinaryRecoveryError;
    match error { OrdinaryRecoveryError::Unknown=>Unknown, OrdinaryRecoveryError::Conflict=>Stale, _=>Unsupported }
}
fn sealed_record(tag:&[u8;32], record:&Record)->Result<String> {
    let mut bytes=Zeroizing::new(DOMAIN.to_vec());
    bytes.extend_from_slice(tag);
    serde_json::to_writer(&mut *bytes, record).map_err(|_| Unsupported)?;
    let sealed=STANDARD.encode(SecretProtector::windows().protect(SecretPurpose::LocalProfile,&bytes).map_err(|_|Unsupported)?.envelope());
    if sealed.len()>SEALED_LIMIT { return Err(Unsupported); }
    Ok(sealed)
}
fn open_record(tag:&[u8;32], sealed:&str)->Result<Record> {
    if sealed.len()>SEALED_LIMIT { return Err(Unsupported); }
    let data=STANDARD.decode(sealed).map_err(|_|Unsupported)?;
    let secret=SecretProtector::windows().unprotect(SecretPurpose::LocalProfile,&ProtectedBytes::from_envelope(data)).map_err(|_|Unsupported)?;
    let bytes=secret.expose().strip_prefix(DOMAIN).and_then(|v|v.strip_prefix(tag.as_slice())).ok_or(Stale)?;
    let record:Record=serde_json::from_slice(bytes).map_err(|_|Unsupported)?;
    record.validate_payload()?;
    Ok(record)
}
fn uuid_leaf(name:&str)->bool {
    let Some(id)=name.strip_prefix("import-") else {return false;};
    id.len()==36 && id.bytes().enumerate().all(|(i,b)|if matches!(i,8|13|18|23) {b==b'-'} else {b.is_ascii_digit()||(b'a'..=b'f').contains(&b)})
}
pub(super) fn private_root(roots:&OrdinarySourceRoots,location:&str)->Result<bool> {
    let path=normalized_path(&roots.handles.directories[1].file,0)?;
    let path=path.strip_prefix(r"\\?\").ok_or(Unsupported)?;
    Ok(location.strip_prefix(path).and_then(|s|s.strip_prefix('\\')).is_some_and(uuid_leaf))
}
pub(super) fn editable_name(name:&str)->bool {
    let ext=name.rsplit_once('.').map(|(_,ext)|ext.to_ascii_lowercase());
    let lower=name.to_ascii_lowercase();
    eligible_name(name) && !navigation::source_excluded(name) && !lower.contains(".config.") && !lower.contains(".conf.")
        && !matches!(lower.as_str(),"auth.json"|"tokens.json"|"credentials.json")
        && ext.as_deref().is_some_and(|ext|matches!(ext,"txt"|"md"|"markdown"|"rs"|"js"|"jsx"|"ts"|"tsx"|"css"|"scss"|"py"|"java"|"kt"|"c"|"h"|"cpp"|"hpp"|"cs"|"go"|"rb"|"sql"|"xml"))
}
fn sensitive_checkout_path(path: &str) -> bool {
    path.split('/').any(|component| {
        let lower = component.to_ascii_lowercase();
        lower.split(['.', '-', '_']).any(|word| matches!(word,
            "credential" | "credentials" | "token" | "tokens" | "secret" | "secrets"
            | "password" | "passwords" | "passwd" | "auth" | "apikey" | "key" | "keys"
            | "config" | "configuration" | "settings" | "env" | "hooks"))
    })
}

impl OrdinaryProjectDocuments {
    pub(super) fn inspect_checkout(&self, deadline: Instant) -> Result<exec_turn::EditStamp> {
        let (id, _, _, stamp) = read_closed_db(&self.roots, deadline, |db| {
            let project = self.active_edit_project(db)?;
            if project["demo"] != false || private_root(&self.roots, &self.location)? {
                return Err(Unsupported);
            }
            let lease = exec_turn::EditLease::open(&self.roots, &self.location,
                &self.ancestry[0].file, &project, deadline)?;
            Ok(lease.stamp)
        })?;
        if id != self.db_id { return Err(Stale); }
        Ok(stamp)
    }

    fn active_edit_project(&self, db: &Connection) -> Result<Value> {
        let (raw,app)=navigation::navigation_owner(db,Some(&self.project),Some(&self.task),true,&[])?;
        let exact:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM projects WHERE id=?1 AND json(json)=json_extract(?2,'$.activeProject'))",params![self.project,raw],|row|row.get(0))?;
        if !exact {return Err(Stale);}
        if !navigation::ledger_idle(db)? || app["activeProject"]["root"]!=self.location {return Err(Stale);}
        navigation::no_pending_session_open(&self.roots)?;
        Ok(app["activeProject"].clone())
    }

    fn edit_owner(&self, db: &Connection, deadline: Instant) -> Result<Option<exec_turn::EditLease>> {
        let project = self.active_edit_project(db)?;
        if let Some(expected) = &self.checkout {
            if project["demo"] != false || self.private_copy { return Err(Unsupported); }
            let lease = exec_turn::EditLease::open(&self.roots, &self.location,
                &self.ancestry[0].file, &project, deadline)?;
            if lease.stamp != **expected { return Err(Stale); }
            return Ok(Some(lease));
        }
        let imported=project["name"].as_str().is_some_and(|name|name.ends_with(" · imported copy"));
        let rebound=project["localMigration"]["privateCopyRebound"]==true;
        if !private_root(&self.roots,&self.location)? || !(imported||rebound) || !project["worktree"].is_null()
            || !project["branch"].is_null() || !project["repositoryUrl"].is_null() || project["demo"]!=false
            || optional_leaf(&self.ancestry[0].file,".git",false)?.is_some()
            || optional_leaf(&self.ancestry[0].file,".git",true)?.is_some() {return Err(Unsupported);}
        Ok(None)
    }
    pub(super) fn edit_directory_allowed(&self)->bool {
        self.linked.is_none() && self.session_file.is_none() &&
            self.ancestry.iter().skip(1).all(|folder|
                eligible_name(&folder.name) && !navigation::source_excluded(&folder.name)
                && !matches!(folder.name.to_ascii_lowercase().as_str(),"config"|"configs"|"credentials"|"secrets"))
    }
    pub(super) fn edit_path(&self,name:&str)->Result<String> {
        if !self.edit_directory_allowed() || !editable_name(name) { return Err(Unsupported); }
        let mut parts=self.ancestry.iter().skip(1).map(|folder|folder.name.as_str()).collect::<Vec<_>>();
        parts.push(name);
        let path = parts.join("/");
        if let Some(stamp) = &self.checkout {
            if !stamp.permits(&path) || sensitive_checkout_path(&path) {
                return Err(Unsupported);
            }
        }
        Ok(path)
    }
    fn edit_tag(&self,path:&str)->Result<[u8;32]> {
        let profile=self.roots.handles.directories[0].facts.identity;
        let directory=file_identity(&self.ancestry[0].file)?;
        backup_tag(profile, [directory.volume, directory.file], path,
            self.checkout.as_ref().map(|stamp| stamp.branch()))
    }
    // The protected slot belongs to the held directory and exact leaf. A
    // missing, truncated or unreadable source must not strand its preimage.
    pub fn review_protected_text(&self, name: &str, deadline: Instant) -> Result<ProjectTextRecovery> {
        if name.is_empty() || name.len() > 1024 || name.contains(['\\','/',':','\0']) {
            return Err(Unsupported);
        }
        let _slot = exec_turn::offline_slot(&self.roots)?;
        self.verify(deadline)?;
        read_closed_db(&self.roots, deadline, |db| self.edit_owner(db, deadline))?;
        let path = self.edit_path(name)?;
        let tag = self.edit_tag(&path)?;
        let store = DictationRecoveryStore::open(self.roots.profile.clone()).map_err(recovery_error)?;
        let observed = store.read_project_text(&tag).map_err(recovery_error)?;
        let sealed = observed.text().ok_or(Stale)?;
        let record = open_record(&tag, sealed)?;
        let (original,replacement) = record.review_text()?;
        let digest = text_digest(sealed.as_bytes());
        self.verify(deadline)?;
        read_closed_db(&self.roots, deadline, |db| self.edit_owner(db, deadline))?;
        if store.read_project_text(&tag).map_err(recovery_error)?.text() != Some(sealed) {
            return Err(Stale);
        }
        Ok(ProjectTextRecovery { checkout:self.checkout.clone(), tag, task: self.task.clone(), path, digest, original, replacement, committed:record.committed })
    }

    pub fn discard_protected_text(&self, review: &ProjectTextRecovery, deadline: Instant) -> Result<()> {
        let _slot = exec_turn::offline_slot(&self.roots)?;
        self.verify(deadline)?;
        let name = review.path.rsplit('/').next().ok_or(Stale)?;
        if self.checkout != review.checkout || self.task != review.task || self.edit_path(name)? != review.path
            || self.edit_tag(&review.path)? != review.tag {
            return Err(Stale);
        }
        let mut store = DictationRecoveryStore::open(self.roots.profile.clone()).map_err(recovery_error)?;
        let observed = store.read_project_text(&review.tag).map_err(recovery_error)?;
        if text_digest(observed.text().ok_or(Stale)?.as_bytes()) != review.digest {
            return Err(Stale);
        }
        read_closed_db(&self.roots, deadline, |db| {
            let _lease = self.edit_owner(db, deadline)?;
            store.commit_target(&observed, None).map_err(recovery_error)?;
            Ok(())
        })?;
        Ok(())
    }

    fn verify_edit_file(&self,edit:&ProjectTextEdit,deadline:Instant)->Result<(String,File)> {
        let (name,file)=self.entry(edit.generation,edit.index,false,deadline)?;
        if self.checkout != edit.checkout || self.task!=edit.task || self.edit_path(&name)?!=edit.path || self.edit_tag(&edit.path)?!=edit.tag || file_identity(&file)?!=edit.identity
            || bounded_bytes(&file,TEXT_LIMIT)?!=edit.raw { return Err(Stale); }
        Ok((name,file))
    }
    pub fn begin_text_edit(&self,generation:u64,index:usize,expected_sha:&str,deadline:Instant)->Result<ProjectTextEdit> {
        let _slot=exec_turn::offline_slot(&self.roots)?;
        read_closed_db(&self.roots,deadline,|db|self.edit_owner(db, deadline))?;
        let (name,file)=self.entry(generation,index,false,deadline)?;
        let path=self.edit_path(&name)?;
        let tag=self.edit_tag(&path)?;
        let raw=bounded_bytes(&file,TEXT_LIMIT)?;
        let digest=text_digest(&raw);
        if digest!=expected_sha {return Err(Stale);}
        let identity=file_identity(&file)?;
        let store=DictationRecoveryStore::open(self.roots.profile.clone()).map_err(recovery_error)?;
        let observed=store.read_project_text(&tag).map_err(recovery_error)?;
        let recovery_digest=observed.text().map(|s|text_digest(s.as_bytes()));
        let mut undo=None;let mut undo_raw=None;let mut recovery=None;let mut blocked=false;
        if let Some(sealed)=observed.text() {
            let record=open_record(&tag,sealed)?;
            let (before,after)=record.bytes()?;
            if record.identity==[identity.volume,identity.file] && record.committed && after==raw {
                let (original_encoding,before_text)=Encoding::decode(&before)?;
                Encoding::decode(&after)?;
                if original_encoding.bom!=record.bom || original_encoding.crlf!=record.crlf {return Err(Unsupported);}
                undo=Some(before_text); undo_raw=Some(before);
            } else {
                recovery=Some(record.report()?);blocked=true;
            }
        }
        let (encoding,text)=match Encoding::decode(&raw) {
            Ok(decoded)=>decoded,
            Err(_) if blocked=>(Encoding{bom:false,crlf:false,normalized:false},String::new()),
            Err(error)=>return Err(error),
        };
        self.verify(deadline)?;
        Ok(ProjectTextEdit{review_owner:Arc::new(()),checkout:self.checkout.clone(),tag,task:self.task.clone(),generation,index,path,identity,encoding,text,raw,digest,undo,undo_raw,recovery,recovery_digest,blocked})
    }
    pub fn open_text_edit_preview(&self,edit:&ProjectTextEdit,deadline:Instant)->Result<File> {
        self.verify_edit_file(edit,deadline).map(|(_,file)|file)
    }
    pub fn discard_text_recovery(&self,edit:&mut ProjectTextEdit,deadline:Instant)->Result<()> {
        let _slot=exec_turn::offline_slot(&self.roots)?;
        self.verify_edit_file(edit,deadline)?;
        let mut store=DictationRecoveryStore::open(self.roots.profile.clone()).map_err(recovery_error)?;
        let observed=store.read_project_text(&edit.tag).map_err(recovery_error)?;
        if observed.text().map(|s|text_digest(s.as_bytes()))!=edit.recovery_digest || observed.text().is_none() {return Err(Stale);}
        read_closed_db(&self.roots,deadline,|db| {
            let _lease = self.edit_owner(db, deadline)?;
            store.commit_target(&observed,None).map_err(recovery_error)?;
            Ok(())
        })?;
        edit.recovery=None;edit.recovery_digest=None;edit.undo=None;edit.undo_raw=None;
        edit.blocked=Encoding::decode(&edit.raw).is_err();
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn fixture_interrupt_text_after_admission(&self) {
        text_publish::fixture_interrupt_after_admission();
    }
    pub fn save_text_edit(&mut self,edit:&mut ProjectTextEdit,review:ProjectTextSaveReview,deadline:Instant)->Result<()> {
        let valid_bytes=if review.restoring {
            edit.undo_raw.as_ref()==Some(&review.bytes) && edit.undo.as_deref()==Some(review.text.as_str())
                && Encoding::decode(&review.bytes).is_ok_and(|(_,text)|text==review.text)
        } else if let Some((preserved,assigned,crlf))=review.line_endings {
            preserve_line_endings(&edit.raw,&review.text,crlf).is_ok_and(|(bytes,p,a)|bytes==review.bytes && p==preserved && a==assigned)
        } else {edit.encoding.encode(&review.text).is_ok_and(|bytes|bytes==review.bytes)};
        if edit.blocked || !Arc::ptr_eq(&review.owner,&edit.review_owner) || review.tag!=edit.tag || review.source!=edit.digest || text_digest(&review.bytes)!=review.digest
            || !valid_bytes || !Encoding::decode(&review.bytes).is_ok_and(|(_,text)|text==review.text)
            || review.bytes==edit.raw {return Err(Stale);}
        let _slot=exec_turn::offline_slot(&self.roots)?;
        let (name,file)=self.verify_edit_file(edit,deadline)?;
        drop(file);
        let mut store=DictationRecoveryStore::open(self.roots.profile.clone()).map_err(recovery_error)?;
        let observed=store.read_project_text(&edit.tag).map_err(recovery_error)?;
        if observed.text().map(|s|text_digest(s.as_bytes()))!=edit.recovery_digest {return Err(Stale);}
        let directory = file_identity(&self.ancestry[0].file)?;
        let source = BackupSource {
            directory: [directory.volume, directory.file],
            project: self.project.clone(),
            path: edit.path.clone(),
            branch: edit.checkout_branch().map(str::to_owned),
        };
        source.verify(&self.roots, &edit.tag)?;
        let mut record=Record{source:Some(source),identity:[edit.identity.volume,edit.identity.file],committed:false,bom:edit.encoding.bom,crlf:edit.encoding.crlf,before:STANDARD.encode(&edit.raw),after:STANDARD.encode(&review.bytes)};
        let pending=sealed_record(&edit.tag,&record)?;
        let parent=&self.ancestry.last().ok_or(Stale)?.file;
        let mut admitted=false;
        let result=read_closed_db(&self.roots,deadline,|db| {
            let lease = self.edit_owner(db, deadline)?;
            // Verify and retain exclusive access before changing the protected
            // record, so a stale or locked file leaves the prior undo intact.
            let target = text_publish::prepare(parent,&name,edit.identity,&edit.raw,&review.bytes,deadline)?;
            if let Some(lease) = &lease { lease.verify(&self.roots, deadline)?; }
            store.commit_target(&observed,Some(&pending)).map_err(recovery_error)?;
            admitted=true;
            if let Some(lease) = &lease { lease.verify(&self.roots, deadline)?; }
            let id = target.publish()?;
            if let Some(lease) = &lease { lease.verify(&self.roots, deadline)?; }
            Ok(id)
        });
        let identity=match result {
            Ok((_,_,_,identity))=>identity,
            Err(error)=>{
                if admitted || error==Unknown {edit.blocked=true;edit.recovery=Some(record.report()?);}
                return Err(if admitted {Unknown}else{error});
            }
        };
        edit.blocked=true;
        edit.recovery=Some(record.report()?);
        record.committed=true;record.identity=[identity.volume,identity.file];
        let committed=sealed_record(&edit.tag,&record).map_err(|_|Unknown)?;
        let saved=store.read_project_text(&edit.tag).map_err(|_|Unknown)?;
        if saved.text()!=Some(pending.as_str()) {return Err(Unknown);}
        store.commit_target(&saved,Some(&committed)).map_err(|_|Unknown)?;
        let held=open_child(parent,&name,false).map_err(|_|Unknown)?;
        if file_identity(&held).map_err(|_|Unknown)?!=identity || bounded_bytes(&held,TEXT_LIMIT).map_err(|_|Unknown)?!=review.bytes {return Err(Unknown);}
        self.entries.get_mut(self.offset+edit.index).ok_or(Unknown)?.stamp=Fingerprint::read(&held).map_err(|_|Unknown)?;
        let (encoding,_)=Encoding::decode(&review.bytes).map_err(|_|Unknown)?;
        edit.review_owner = Arc::new(());
        edit.undo=Some(std::mem::replace(&mut edit.text,review.text));
        edit.undo_raw=Some(std::mem::replace(&mut edit.raw,review.bytes));
        edit.encoding=encoding;edit.digest=review.digest;edit.identity=identity;
        edit.recovery_digest=Some(text_digest(committed.as_bytes()));edit.recovery=None;edit.blocked=false;
        Ok(())
    }
}
#[cfg(test)]
mod project_text_edit_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn mixed_line_review_retains_proven_separators_and_assigns_changes() {
        let raw=b"\xef\xbb\xbfa\r\nb\nc\rd";
        let (bytes,kept,assigned)=preserve_line_endings(raw,"a\nchanged\nc\nd",false).unwrap();
        assert_eq!(bytes,b"\xef\xbb\xbfa\r\nchanged\nc\rd");
        assert_eq!((kept,assigned),(2,1));
        let (bytes,kept,assigned)=preserve_line_endings(raw,"a\nchanged\nc\nd",true).unwrap();
        assert_eq!(bytes,b"\xef\xbb\xbfa\r\nchanged\r\nc\rd");
        assert_eq!((kept,assigned),(2,1));
        assert_eq!(preserve_line_endings(raw,"a\nb\nc\nd",false).unwrap().0,raw);
        let (bytes,kept,assigned)=preserve_line_endings(b"a\r\nb\n","new\na\nb\n",false).unwrap();
        assert_eq!(bytes,b"new\na\r\nb\n"); assert_eq!((kept,assigned),(2,1));
        let (bytes,kept,assigned)=preserve_line_endings(b"a\r\nx\nx\r\nz","a\nq\nx\nz",false).unwrap();
        assert_eq!(bytes,b"a\r\nq\nx\nz"); assert_eq!((kept,assigned),(1,2));
        let (bytes,kept,assigned)=preserve_line_endings(b"a\rb\nc","a\n\nb\nc",false).unwrap();
        assert_eq!(bytes,b"a\n\nb\nc"); assert_eq!((kept,assigned),(1,2));
        assert_eq!(Encoding::decode(&bytes).unwrap().1,"a\n\nb\nc");
        let (bytes,kept,assigned)=preserve_line_endings(b"a\rb\nc","a\n\nb\nc",true).unwrap();
        assert_eq!(bytes,b"a\r\r\nb\nc"); assert_eq!((kept,assigned),(2,1));
        assert_eq!(Encoding::decode(&bytes).unwrap().1,"a\n\nb\nc");
        let (bytes,kept,assigned)=preserve_line_endings(b"x\r\nx\n","x\n",false).unwrap();
        assert_eq!(bytes,b"x\n"); assert_eq!((kept,assigned),(0,1));
        let (bytes,kept,assigned)=preserve_line_endings(b"x\r\n","x\nx\n",true).unwrap();
        assert_eq!(bytes,b"x\r\nx\r\n"); assert_eq!((kept,assigned),(0,2));
        assert!(preserve_line_endings(raw,"bad\0",false).is_err());
        assert!(preserve_line_endings(raw,&"x".repeat(TEXT_LIMIT+1),false).is_err());
    }

    #[::core::prelude::v1::test]
    fn private_project_text_encoding_preserves_bom_and_crlf() {
        let raw=b"\xef\xbb\xbfhello\r\nworld\r\n";
        let (encoding,text)=Encoding::decode(raw).unwrap();
        assert_eq!(text,"hello\nworld\n");
        assert_eq!(encoding.encode(&text).unwrap(),raw);
        assert_eq!(encoding.encode("new\n").unwrap(),b"\xef\xbb\xbfnew\r\n");
        let (mixed,text)=Encoding::decode(b"\xef\xbb\xbfa\r\nb\nc\rd").unwrap();
        assert!(mixed.normalized); assert!(!mixed.crlf); assert!(mixed.bom);
        assert_eq!(text,"a\nb\nc\nd");
        assert_eq!(mixed.encode(&text).unwrap(),b"\xef\xbb\xbfa\nb\nc\nd");
        let (lone,text)=Encoding::decode(b"a\rb").unwrap();
        assert!(lone.normalized); assert_eq!(text,"a\nb");
        assert!(Encoding::decode(b"\xff\xfea\0").is_err());
        assert!(encoding.encode("bad\0").is_err());
        assert!(editable_name("source.rs"));
        assert!(!editable_name(".env"));
        assert!(!editable_name("build.ps1"));
        assert!(!editable_name("vite.config.js"));
    }
}