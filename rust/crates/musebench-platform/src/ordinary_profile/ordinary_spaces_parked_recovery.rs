// Explicit local-only recovery for parked Spaces notes and comments.
use super::*;
use crate::protection::{ProtectedBytes, SecretProtector, SecretPurpose};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{collections::{BTreeMap,BTreeSet},time::{Duration,Instant}};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T,&'static str>;
/// Only an authenticated, unchanged guest scope receives a specific outcome.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GuestCheckpoint {
    Saved,
    Conflict,
    Full,
}

const DOMAIN:&[u8]=b"MuseBench/SpacesParkedDrafts/v1\0";
const MAX_RECORDS:usize=32;
const MAX_PLAIN:usize=128*1024;
const MAX_SEALED:usize=262_144;
const BUSY:&str="Protected Spaces draft recovery is unavailable. Keep your unsent text open.";
const STALE:&str="The Spaces owner, page revision or protected copy changed. Review again.";
const INVALID:&str="The protected Spaces copy could not be verified. It has been left untouched.";
const FULL:&str="The protected Spaces copy exceeds its local recovery limit. Keep or copy your unsent text.";
const CONFLICT:&str="A different protected draft already exists for this exact page and field. Review it before discarding either copy.";
const UNCERTAIN:&str="The protected Spaces draft update could not be confirmed. Keep your unsent text open and review the protected copy before retrying.";

fn commit_error(error: RecoveryError) -> &'static str {
    match error {
        RecoveryError::Unknown => UNCERTAIN,
        RecoveryError::Conflict => STALE,
        RecoveryError::Invalid => INVALID,
        RecoveryError::Unavailable => BUSY,
    }
}


#[derive(Clone,PartialEq,Eq,PartialOrd,Ord,serde::Serialize,serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpacesDraftKey {
    pub membership:String,
    pub room:String,
    pub member:String,
    pub created_at:String,
    pub joined_at:String,
    pub role:String,
    // Never returned to the UI for guest records. It binds the protected
    // row to the exact saved guest grant without storing the credential.
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub guest_grant:Option<String>,
    pub page:Option<String>,
    pub revision:Option<u64>,
}

#[derive(Clone,PartialEq,Eq,serde::Serialize,serde::Deserialize)]
#[serde(tag="kind",rename_all="kebab-case",deny_unknown_fields)]
pub enum SpacesDraftContent {
    Note { title:String,body:String },
    Comment { text:String },
}

#[derive(Clone,PartialEq,Eq,serde::Serialize,serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpacesDraftRecord {
    pub key:SpacesDraftKey,
    pub content:SpacesDraftContent,
}

/// Metadata-only projection of one exact protected scope. It exposes no
/// draft title, body or comment text, even after the original grant is gone.
#[derive(Clone,PartialEq,Eq)]
pub struct SpacesDraftInventory {
    pub key:SpacesDraftKey,
    pub notes:usize,
    pub comments:usize,
}

fn inventory_rows(records:&[SpacesDraftRecord])->Vec<SpacesDraftInventory> {
    let mut scopes=BTreeMap::new();
    for record in records {
        let entry=scopes.entry(record.key.clone()).or_insert((0usize,0usize));
        if record.kind()==0 {entry.0+=1;} else {entry.1+=1;}
    }
    scopes.into_iter().map(|(key,(notes,comments))|SpacesDraftInventory{key,notes,comments}).collect()
}

fn same_earlier_page(older:&SpacesDraftKey,current:&SpacesDraftKey)->bool {
    if !older.valid() || !current.valid() || older.page.is_none()
        || !matches!((older.revision,current.revision),(Some(a),Some(b)) if a<b) {
        return false;
    }
    let mut binding=older.clone();
    binding.revision=current.revision;
    &binding==current
}

fn bounded(text:&str, units:usize) -> bool {
    text.len()<=units*4 && text.encode_utf16().count()<=units
        && !text.chars().any(|c|matches!(c,'\0'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'))
}

impl SpacesDraftKey {
    fn valid(&self) -> bool {
        [&self.membership,&self.room,&self.member].iter().all(|id|library::uuid(id))
            && match &self.guest_grant {
                None => self.role=="owner",
                Some(hash) => matches!(self.role.as_str(),"owner"|"editor"|"commenter")
                    && hash.len()==64 && hash.bytes().all(|b|b.is_ascii_digit()||(b'a'..=b'f').contains(&b)),
            }
            && [&self.created_at,&self.joined_at].iter().all(|value|
                !value.is_empty() && bounded(value,39) && !value.chars().any(char::is_control))
            && match (&self.page,self.revision) {
                (None,None)=>true,
                (Some(page),Some(revision))=>library::uuid(page) && (1..=9_007_199_254_740_991).contains(&revision),
                _=>false,
            }
    }
}

impl SpacesDraftRecord {
    fn kind(&self)->u8 {
        match &self.content { SpacesDraftContent::Note{..}=>0,SpacesDraftContent::Comment{..}=>1 }
    }
    fn valid(&self)->bool {
        self.key.valid() && match &self.content {
            SpacesDraftContent::Note{title,body}=>bounded(title,160)&&bounded(body,100_000),
            SpacesDraftContent::Comment{text}=>self.key.page.is_some()&&!text.is_empty()&&bounded(text,4000),
        }
    }
}

fn validate(records:&[SpacesDraftRecord])->Result<()> {
    if records.len()>MAX_RECORDS { return Err(FULL); }
    let mut keys=BTreeSet::new();
    let mut raw_text=0usize;
    for record in records {
        if !record.valid() || !keys.insert((&record.key,record.kind())) { return Err(INVALID); }
        let bytes=match &record.content {
            SpacesDraftContent::Note{title,body}=>title.len()+body.len(),
            SpacesDraftContent::Comment{text}=>text.len(),
        };
        raw_text=raw_text.checked_add(bytes).filter(|size|*size<=MAX_PLAIN).ok_or(FULL)?;
    }
    Ok(())
}

fn counts(records:&[SpacesDraftRecord])->(usize,usize) {
    let notes=records.iter().filter(|record|record.kind()==0).count();
    (notes,records.len()-notes)
}

fn guest_counts(records:&[SpacesDraftRecord])->(usize,usize) {
    let mut notes=0; let mut comments=0;
    for record in records.iter().filter(|r|r.key.guest_grant.is_some()) {
        if record.kind()==0 {notes+=1;} else {comments+=1;}
    }
    (notes,comments)
}

fn remove_reviewed_guests(records:&mut Vec<SpacesDraftRecord>, expected:(usize,usize))->Result<()> {
    if guest_counts(records)!=expected {return Err(STALE);}
    records.retain(|record|record.key.guest_grant.is_none());
    Ok(())
}

// Replace a conflicting reviewed kind and add any new kind from that same
// authenticated guest scope. Build the result separately so rejection never
// partially changes the protected inventory.
fn replace_guest_records(
    old: &mut Vec<SpacesDraftRecord>,
    proposed: &[SpacesDraftRecord],
) -> Result<()> {
    validate(old)?;
    validate(proposed)?;
    if proposed.is_empty()
        || proposed
            .iter()
            .any(|r| r.key.guest_grant.is_none() || r.key != proposed[0].key)
    {
        return Err(INVALID);
    }
    let mut next = old.clone();
    let mut replaced = false;
    for item in proposed {
        if let Some(prior) = next
            .iter_mut()
            .find(|r| r.key == item.key && r.kind() == item.kind())
        {
            if *prior != *item {
                *prior = item.clone();
                replaced = true;
            }
        } else {
            next.push(item.clone());
        }
    }
    // Adding only new kinds belongs to normal checkpoint, not replacement.
    if !replaced {
        return Err(STALE);
    }
    validate(&next)?;
    *old = next;
    Ok(())
}

fn digest(text:&str)->[u8;32] { Sha256::digest(text.as_bytes()).into() }

fn roots_and_identity(profile:&Arc<OrdinaryProfile>)->Result<(OrdinarySourceRoots,[u8;16])> {
    let roots=OrdinarySourceRoots::prepare(profile.clone()).map_err(|_|BUSY)?;
    roots.revalidate().map_err(|_|STALE)?;
    let fact=roots.handles.directories[0].facts.identity;
    let mut identity=[0u8;16];
    identity[..8].copy_from_slice(&fact.volume.to_le_bytes());
    identity[8..].copy_from_slice(&fact.file.to_le_bytes());
    Ok((roots,identity))
}

// Verify only the canonical current local owner. A recovery key is inert and
// cannot issue requests or authorize a change to a saved page. Guest and
// stale-revision drafts remain available to the caller's session memory.
fn verify_keys(profile:&Arc<OrdinaryProfile>, keys:impl IntoIterator<Item=SpacesDraftKey>)->Result<()> {
    verify_keys_with_history(profile,keys,None)
}

fn verify_keys_with_history(profile:&Arc<OrdinaryProfile>,keys:impl IntoIterator<Item=SpacesDraftKey>,
    older:Option<&SpacesDraftKey>,
)->Result<()> {
    let keys=keys.into_iter().collect::<BTreeSet<_>>();
    if keys.is_empty() { return Ok(()); }
    if keys.len()>MAX_RECORDS || keys.iter().any(|key|!key.valid() || key.guest_grant.is_some()) { return Err(INVALID); }
    let (roots,_)=roots_and_identity(profile)?;
    let owner=OrdinarySpacesOwner::open_scoped(roots,false).map_err(|_|STALE)?;
    let deadline=Instant::now()+Duration::from_secs(5);
    let found=owner.with_connections(|_,plain|{
        let bad=ProfileError::IdentityChanged;
        let (state,Some(auth))=library::project_membership(plain,true).ok_or(bad)? else{return Ok(None);};
        if keys.iter().any(|key|state["activeId"]!=key.membership || auth.space!=key.room) {
            return Ok(None);
        }
        let Some(_config)=owner.pin_hub_config(&auth.origin)? else{return Ok(None);};
        owner.with_hub_database(deadline,|db|{
            db.execute_batch("PRAGMA query_only=ON").map_err(|_|bad)?;
            let tx=db.transaction().map_err(|_|bad)?;
            for key in &keys {
                let member:bool=tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM members m JOIN spaces s ON s.id=m.space_id
                     WHERE m.space_id=?1 AND m.id=?2 AND m.token_hash=?3 AND m.role='owner'
                     AND m.revoked_at IS NULL AND s.created_at=?4 AND m.joined_at=?5)",
                    rusqlite::params![key.room,key.member,auth.token_hash.as_str(),key.created_at,key.joined_at],
                    |row|row.get(0)).map_err(|_|bad)?;
                if !member{return Ok(None);}
                if let (Some(page),Some(revision))=(&key.page,key.revision) {
                    let revision=i64::try_from(revision).map_err(|_|bad)?;
                    let page_current:bool=tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM pages WHERE space_id=?1 AND id=?2 AND revision=?3)",
                        rusqlite::params![key.room,page,revision],|row|row.get(0)).map_err(|_|bad)?;
                    if !page_current{return Ok(None);}
                }
            }
            if let Some(older)=older {
                let page=older.page.as_deref().ok_or(bad)?;
                let revision=i64::try_from(older.revision.ok_or(bad)?).map_err(|_|bad)?;
                let retained:bool=tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM revisions r JOIN pages p ON p.id=r.page_id
                     WHERE p.space_id=?1 AND r.page_id=?2 AND r.revision=?3)",
                    rusqlite::params![older.room,page,revision],|row|row.get(0)).map_err(|_|bad)?;
                if !retained{return Ok(None);}
            }
            tx.commit().map_err(|_|bad)?;
            Ok(Some(()))
        })
    }).map_err(|_|STALE)?;
    found.ok_or(STALE)
}

fn seal(identity:&[u8;16], records:&[SpacesDraftRecord])->Result<String> {
    validate(records)?;
    let encoded=Zeroizing::new(serde_json::to_vec(records).map_err(|_|INVALID)?);
    if encoded.len()>MAX_PLAIN{return Err(FULL);}
    let mut plain=Zeroizing::new(Vec::with_capacity(DOMAIN.len()+16+encoded.len()));
    plain.extend_from_slice(DOMAIN);
    plain.extend_from_slice(identity);
    plain.extend_from_slice(&encoded);
    let envelope=SecretProtector::windows().protect(SecretPurpose::LocalProfile,&plain).map_err(|_|BUSY)?;
    let sealed=STANDARD.encode(envelope.envelope());
    if sealed.len()>MAX_SEALED{return Err(FULL);}
    Ok(sealed)
}

fn open(identity:&[u8;16], sealed:Option<&str>)->Result<Vec<SpacesDraftRecord>> {
    let Some(sealed)=sealed else{return Ok(Vec::new());};
    if sealed.is_empty()||sealed.len()>MAX_SEALED{return Err(INVALID);}
    let envelope=STANDARD.decode(sealed).map_err(|_|INVALID)?;
    let secret=SecretProtector::windows().unprotect(SecretPurpose::LocalProfile,
        &ProtectedBytes::from_envelope(envelope)).map_err(|_|INVALID)?;
    let content=secret.expose().strip_prefix(DOMAIN)
        .and_then(|data|data.strip_prefix(identity.as_slice())).ok_or(INVALID)?;
    if content.len()>MAX_PLAIN{return Err(INVALID);}
    let records:Vec<SpacesDraftRecord>=serde_json::from_slice(content).map_err(|_|INVALID)?;
    validate(&records)?;
    if records.is_empty(){return Err(INVALID);}
    Ok(records)
}

struct GuestEarlierReview {
    token: String,
    current: SpacesDraftKey,
    earlier: SpacesDraftKey,
    records_hash: [u8; 32],
    slot: Option<[u8; 32]>,
}

// This projection stays inside the protected store. It never returns keys,
// grant fingerprints or draft text to the inventory caller.
fn guest_earlier_scopes(records: &[SpacesDraftRecord], current: &SpacesDraftKey)
    -> Vec<(SpacesDraftKey, usize, usize)> {
    if !current.valid() || current.guest_grant.is_none() { return Vec::new(); }
    let mut grouped = BTreeMap::<SpacesDraftKey, (usize, usize)>::new();
    for record in records {
        if !same_earlier_page(&record.key, current) { continue; }
        let counts = grouped.entry(record.key.clone()).or_default();
        if record.kind() == 0 { counts.0 += 1; } else { counts.1 += 1; }
    }
    grouped.into_iter().map(|(key, (notes, comments))| (key, notes, comments)).collect()
}

fn guest_earlier_record_hash(records: &[SpacesDraftRecord]) -> Result<[u8; 32]> {
    let bytes = Zeroizing::new(serde_json::to_vec(records).map_err(|_| INVALID)?);
    Ok(Sha256::digest(&*bytes).into())
}

struct GuestReplacementReview {
    token: String,
    records: Vec<SpacesDraftRecord>,
    revision: Option<[u8; 32]>,
}

/// Review of one protected profile-local slot. It exposes counts and exact
/// scoped text only, owns no collaboration grant and cannot publish content.
type GuestCleanupReview = ((usize, usize), Option<[u8; 32]>);
type GuestEarlierPage = (Vec<(u64, usize, usize, String)>, usize);

pub struct SpacesDraftRecovery {
    identity:[u8;16],
    expected:Option<[u8;32]>,
    counts:(usize,usize),
    reviewed_scope:Option<SpacesDraftKey>,
    reviewed_inventory:Vec<SpacesDraftInventory>,
    reviewed_guest_cleanup:Option<GuestCleanupReview>,
    reviewed_guest_replace: Option<GuestReplacementReview>,
    reviewed_guest_earlier: Vec<GuestEarlierReview>,
}

impl SpacesDraftRecovery {
    pub fn review(profile:Arc<OrdinaryProfile>)->Result<Self> {
        let (_,identity)=roots_and_identity(&profile)?;
        let store=DictationRecoveryStore::open(profile.clone()).map_err(|_|BUSY)?;
        let observed=store.read_spaces_parked().map_err(|_|BUSY)?;
        let records=open(&identity,observed.text())?;
        if !store.matches_read(&observed).map_err(|_|BUSY)?
            || roots_and_identity(&profile)?.1!=identity {return Err(STALE);}
        Ok(Self{identity,expected:observed.text().map(digest),counts:counts(&records),reviewed_scope:None,reviewed_inventory:Vec::new(),reviewed_guest_cleanup:None,reviewed_guest_replace:None,reviewed_guest_earlier:Vec::new()})
    }

    pub fn occupied(&self)->bool {self.expected.is_some()}
    pub fn counts(&self)->(usize,usize) {self.counts}

    fn check_profile(&self,profile:&Arc<OrdinaryProfile>)->Result<()> {
        if roots_and_identity(profile)?.1!=self.identity{return Err(STALE);}
        Ok(())
    }

    pub fn restore(&mut self,profile:&Arc<OrdinaryProfile>,key:&SpacesDraftKey)->Result<Vec<SpacesDraftRecord>> {
        self.reviewed_guest_cleanup=None;
        self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear();
        self.reviewed_scope=None;
        self.reviewed_inventory.clear();
        self.check_profile(profile)?;
        verify_keys(profile,[key.clone()])?;
        let store=DictationRecoveryStore::open(profile.clone()).map_err(|_|BUSY)?;
        let observed=store.read_spaces_parked().map_err(|_|BUSY)?;
        if observed.text().map(digest)!=self.expected{return Err(STALE);}
        let records:Vec<_>=open(&self.identity,observed.text())?.into_iter()
            .filter(|record|&record.key==key).collect();
        if !store.matches_read(&observed).map_err(|_|BUSY)?{return Err(STALE);}
        self.check_profile(profile)?;
        verify_keys(profile,[key.clone()])?;
        if !records.is_empty(){self.reviewed_scope=Some(key.clone());}
        Ok(records)
    }

    pub fn checkpoint(&mut self,profile:&Arc<OrdinaryProfile>,records:&[SpacesDraftRecord])->Result<()> {
        self.reviewed_guest_cleanup=None;
        self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear();
        self.reviewed_scope=None;
        self.reviewed_inventory.clear();
        validate(records)?;
        self.check_profile(profile)?;
        verify_keys(profile,records.iter().map(|r|r.key.clone()))?;
        self.change(profile,|old|{
            for record in records {
                match old.iter().find(|prior|prior.key==record.key && prior.kind()==record.kind()) {
                    Some(prior) if prior!=record=>return Err(CONFLICT),
                    Some(_)=>(),
                    None=>old.push(record.clone()),
                }
            }
            Ok(())
        })?;
        // A changed owner after a local commit leaves the old exact protected
        // record intact and prevents the caller from treating it as current.
        verify_keys(profile,records.iter().map(|r|r.key.clone()))
    }

    pub fn discard_scope(&mut self,profile:&Arc<OrdinaryProfile>,key:&SpacesDraftKey)->Result<()> {
        if self.reviewed_scope.as_ref()!=Some(key){return Err(STALE);}
        self.reviewed_guest_cleanup=None;
        self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear();
        self.reviewed_scope=None;
        self.reviewed_inventory.clear();
        self.check_profile(profile)?;
        verify_keys(profile,[key.clone()])?;
        self.change(profile,|records|{records.retain(|record|&record.key!=key);Ok(())})
    }

    /// Review aggregate guest-only totals without exposing identifiers or text.
    pub fn review_guest_cleanup(&mut self,profile:&Arc<OrdinaryProfile>)->Result<(usize,usize)> {
        self.reviewed_guest_cleanup=None;
        self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear();
        self.reviewed_scope=None; self.reviewed_inventory.clear();
        self.check_profile(profile)?;
        let store=DictationRecoveryStore::open(profile.clone()).map_err(|_|BUSY)?;
        let observed=store.read_spaces_parked().map_err(|_|BUSY)?;
        let observed_digest=observed.text().map(digest);
        if observed_digest!=self.expected{return Err(STALE);}
        let records=open(&self.identity,observed.text())?;
        let totals=guest_counts(&records);
        if !store.matches_read(&observed).map_err(|_|BUSY)? {return Err(STALE);}
        self.check_profile(profile)?;
        self.reviewed_guest_cleanup=Some((totals,observed_digest));
        Ok(totals)
    }

    /// Explicitly remove all guest-only records after aggregate review.
    /// Local records are retained; the slot is compared again at commit.
    pub fn discard_reviewed_guest_drafts(&mut self,profile:&Arc<OrdinaryProfile>,
        expected:(usize,usize))->Result<()> {
        if self.reviewed_guest_cleanup.take()!=Some((expected,self.expected)) {return Err(STALE);}
        self.reviewed_guest_cleanup=None; self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear(); self.reviewed_scope=None; self.reviewed_inventory.clear();
        self.change(profile,|records|remove_reviewed_guests(records,expected))
    }

    /// Review only metadata in the exact protected profile slot. Revoked and
    /// superseded grants remain visible as identifiers/counts for cleanup.
    pub fn inventory(&mut self,profile:&Arc<OrdinaryProfile>)->Result<Vec<SpacesDraftInventory>> {
        self.reviewed_guest_cleanup=None;
        self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear();
        self.reviewed_scope=None;
        self.reviewed_inventory.clear();
        self.check_profile(profile)?;
        let store=DictationRecoveryStore::open(profile.clone()).map_err(|_|BUSY)?;
        let observed=store.read_spaces_parked().map_err(|_|BUSY)?;
        if observed.text().map(digest)!=self.expected{return Err(STALE);}
        let records=open(&self.identity,observed.text())?;
        // Guest grant fingerprints never leave the protected platform store.
        let inventory=inventory_rows(&records.into_iter().filter(|r|r.key.guest_grant.is_none()).collect::<Vec<_>>());
        if !store.matches_read(&observed).map_err(|_|BUSY)? {return Err(STALE);}
        self.check_profile(profile)?;
        self.reviewed_inventory=inventory.clone();
        Ok(inventory)
    }

    /// Explicit cleanup of one previously reviewed metadata scope. This can
    /// remove obsolete local records after revocation without granting access
    /// to their text. Changes to the sealed slot invalidate the review.
    pub fn discard_inventory_scope(&mut self,profile:&Arc<OrdinaryProfile>,
        selected:&SpacesDraftInventory,
    )->Result<()> {
        if !self.reviewed_inventory.contains(selected){return Err(STALE);}
        self.reviewed_guest_cleanup=None;
        self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear();
        self.reviewed_scope=None;
        self.reviewed_inventory.clear();
        self.change(profile,|records|{
            if !inventory_rows(records).contains(selected){return Err(STALE);}
            records.retain(|record|record.key!=selected.key);
            Ok(())
        })
    }

    /// Copy-only rescue of a retained older revision under the exact current
    /// verified local grant. It never admits restore or deletion of that row.
    pub fn copy_earlier(&mut self,profile:&Arc<OrdinaryProfile>,
        selected:&SpacesDraftInventory,current:&SpacesDraftKey,
    )->Result<Vec<SpacesDraftRecord>> {
        self.reviewed_scope=None;
        if !self.reviewed_inventory.contains(selected) || !same_earlier_page(&selected.key,current) {
            return Err(STALE);
        }
        self.check_profile(profile)?;
        verify_keys_with_history(profile,[current.clone()],Some(&selected.key))?;
        let store=DictationRecoveryStore::open(profile.clone()).map_err(|_|BUSY)?;
        let observed=store.read_spaces_parked().map_err(|_|BUSY)?;
        if observed.text().map(digest)!=self.expected{return Err(STALE);}
        let records=open(&self.identity,observed.text())?;
        if !inventory_rows(&records).contains(selected){return Err(STALE);}
        let records=records.into_iter().filter(|record|record.key==selected.key).collect();
        if !store.matches_read(&observed).map_err(|_|BUSY)?{return Err(STALE);}
        self.check_profile(profile)?;
        verify_keys_with_history(profile,[current.clone()],Some(&selected.key))?;
        Ok(records)
    }

    pub(super) fn guest_review_replacement(
        &mut self,
        profile: &Arc<OrdinaryProfile>,
        records: &[SpacesDraftRecord],
        mut verify: impl FnMut() -> Result<()>,
    ) -> Result<String> {
        self.reviewed_guest_replace = None; self.reviewed_guest_earlier.clear();
        self.reviewed_guest_cleanup = None;
        self.reviewed_scope = None;
        self.reviewed_inventory.clear();
        self.check_profile(profile)?;
        verify()?;
        let store = DictationRecoveryStore::open(profile.clone()).map_err(|_| BUSY)?;
        let observed = store.read_spaces_parked().map_err(|_| BUSY)?;
        if observed.text().map(digest) != self.expected {
            return Err(STALE);
        }
        let mut existing = open(&self.identity, observed.text())?;
        replace_guest_records(&mut existing, records)?;
        if !store.matches_read(&observed).map_err(|_| BUSY)? {
            return Err(STALE);
        }
        self.check_profile(profile)?;
        verify()?;
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| BUSY)?;
        let token = hex(&random);
        self.reviewed_guest_replace = Some(GuestReplacementReview {
            token: token.clone(),
            records: records.to_vec(),
            revision: self.expected,
        });
        Ok(token)
    }
    pub(super) fn guest_replace_reviewed(
        &mut self,
        profile: &Arc<OrdinaryProfile>,
        token: &str,
        records: &[SpacesDraftRecord],
        mut verify: impl FnMut() -> Result<()>,
    ) -> Result<()> {
        let review = self.reviewed_guest_replace.take().ok_or(STALE)?;
        if review.token != token || review.records != records || review.revision != self.expected {
            return Err(STALE);
        }
        self.check_profile(profile)?;
        verify()?;
        self.change(profile, |old| {
            verify()?;
            replace_guest_records(old, records)
        })?;
        verify().map_err(|_| "Protected guest replacement outcome is uncertain.")
    }

    /// Metadata-only review of older drafts for the exact guest grant and page.
    /// The actor must independently prove the current grant and each retained
    /// historical revision; callback failure reveals no inventory.
    pub(super) fn guest_review_earlier(&mut self, profile:&Arc<OrdinaryProfile>, current:&SpacesDraftKey, offset:usize,
        mut verify:impl FnMut(u64)->Result<()>, mut verify_current:impl FnMut()->Result<()>) -> Result<GuestEarlierPage> {
        self.reviewed_guest_earlier.clear(); self.reviewed_guest_cleanup=None;
        self.reviewed_guest_replace=None; self.reviewed_scope=None; self.reviewed_inventory.clear();
        if !current.valid() || current.guest_grant.is_none() || current.page.is_none() { return Err(INVALID); }
        self.check_profile(profile)?;
        let store=DictationRecoveryStore::open(profile.clone()).map_err(|_|BUSY)?;
        let observed=store.read_spaces_parked().map_err(|_|BUSY)?;
        if observed.text().map(digest)!=self.expected { return Err(STALE); }
        let records=open(&self.identity,observed.text())?;
        let scopes=guest_earlier_scopes(&records,current);
        let total=scopes.len();
        if offset>total || offset%2!=0 {return Err(STALE);}
        let mut reviewed=Vec::new();
        let mut output=Vec::new();
        for (key,notes,comments) in scopes.into_iter().skip(offset).take(2) {
            let revision=key.revision.ok_or(INVALID)?;
            verify(revision)?;
            let selected:Vec<_>=records.iter().filter(|r|r.key==key).cloned().collect();
            let records_hash=guest_earlier_record_hash(&selected)?;
            let mut random=[0u8;16]; getrandom::fill(&mut random).map_err(|_|BUSY)?;
            let token=hex(&random);
            output.push((revision,notes,comments,token.clone()));
            reviewed.push(GuestEarlierReview { token,current:current.clone(),earlier:key,records_hash,slot:self.expected });
        }
        if !store.matches_read(&observed).map_err(|_|BUSY)? { return Err(STALE); }
        self.check_profile(profile)?;
        // The selected historical revision is checked again on both sides of
        // copy. Recheck the current grant and page here without repeating all
        // historical network reads for every inventory row.
        verify_current()?;
        self.reviewed_guest_earlier=reviewed;
        Ok((output,total))
    }

    /// Copy-only read of a reviewed older scope. The selected token is
    /// consumed; no restore or deletion authority is created.
    pub(super) fn guest_copy_earlier(&mut self, profile:&Arc<OrdinaryProfile>, current:&SpacesDraftKey,
        revision:u64, token:&str, mut verify:impl FnMut(u64)->Result<()>) -> Result<Vec<SpacesDraftRecord>> {
        let position=self.reviewed_guest_earlier.iter().position(|r|r.token==token).ok_or(STALE)?;
        let review=self.reviewed_guest_earlier.swap_remove(position);
        self.reviewed_guest_earlier.clear();
        if review.current!=*current || review.earlier.revision!=Some(revision) || review.slot!=self.expected
            || !same_earlier_page(&review.earlier,current) { return Err(STALE); }
        self.check_profile(profile)?; verify(revision)?;
        let store=DictationRecoveryStore::open(profile.clone()).map_err(|_|BUSY)?;
        let observed=store.read_spaces_parked().map_err(|_|BUSY)?;
        if observed.text().map(digest)!=self.expected { return Err(STALE); }
        let records:Vec<_>=open(&self.identity,observed.text())?.into_iter()
            .filter(|record|record.key==review.earlier).collect();
        if records.is_empty() || guest_earlier_record_hash(&records)?!=review.records_hash
            || !store.matches_read(&observed).map_err(|_|BUSY)? { return Err(STALE); }
        self.check_profile(profile)?; verify(revision)?;
        Ok(records)
    }

    // Caller is the authenticated guest actor. The callback rechecks the
    // exact original grant and current room before and after protected I/O.
    pub(super) fn guest_checkpoint(&mut self, profile:&Arc<OrdinaryProfile>, records:&[SpacesDraftRecord],
        mut verify:impl FnMut()->Result<()>) -> Result<GuestCheckpoint> {
        self.reviewed_guest_cleanup=None; self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear(); self.reviewed_scope=None; self.reviewed_inventory.clear();
        validate(records)?;
        if records.is_empty() || records.iter().any(|r|r.key.guest_grant.is_none()) {return Err(INVALID);}
        self.check_profile(profile)?; verify()?;
        let update = self.change(profile,|old|{
            verify()?;
            for record in records {
                match old.iter().find(|prior|prior.key==record.key && prior.kind()==record.kind()) {
                    Some(prior) if prior!=record=>return Err(CONFLICT),
                    Some(_)=>(), None=>old.push(record.clone()),
                }
            }
            Ok(())
        });
        let outcome = match update {
            Ok(()) => GuestCheckpoint::Saved,
            Err(CONFLICT) => GuestCheckpoint::Conflict,
            Err(FULL) => GuestCheckpoint::Full,
            Err(error) => return Err(error),
        };
        verify()?;
        Ok(outcome)
    }
    pub(super) fn guest_restore(&mut self, profile:&Arc<OrdinaryProfile>, key:&SpacesDraftKey,
        mut verify:impl FnMut()->Result<()>) -> Result<Vec<SpacesDraftRecord>> {
        self.reviewed_guest_cleanup=None; self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear(); self.reviewed_scope=None; self.reviewed_inventory.clear();
        if !key.valid() || key.guest_grant.is_none() {return Err(INVALID);}
        self.check_profile(profile)?; verify()?;
        let store=DictationRecoveryStore::open(profile.clone()).map_err(|_|BUSY)?;
        let observed=store.read_spaces_parked().map_err(|_|BUSY)?;
        if observed.text().map(digest)!=self.expected{return Err(STALE);}
        let records:Vec<_>=open(&self.identity,observed.text())?.into_iter().filter(|r|&r.key==key).collect();
        if !store.matches_read(&observed).map_err(|_|BUSY)? {return Err(STALE);}
        self.check_profile(profile)?; verify()?;
        if !records.is_empty(){self.reviewed_scope=Some(key.clone());}
        Ok(records)
    }
    pub(super) fn guest_discard(&mut self, profile:&Arc<OrdinaryProfile>, key:&SpacesDraftKey,
        mut verify:impl FnMut()->Result<()>) -> Result<()> {
        if !key.valid() || key.guest_grant.is_none() || self.reviewed_scope.as_ref()!=Some(key) {return Err(STALE);}
        self.reviewed_guest_cleanup=None; self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear(); self.reviewed_scope=None; self.reviewed_inventory.clear();
        self.check_profile(profile)?; verify()?;
        self.change(profile,|records|{verify()?; records.retain(|r|&r.key!=key); Ok(())})?;
        verify()
    }

    // The caller must prove a definite authenticated denial for this exact
    // grant; connectivity failures never authorize deletion.
    pub(super) fn guest_clear_revoked(&mut self, profile:&Arc<OrdinaryProfile>, membership:&str,
        fingerprint:&str, mut verify:impl FnMut()->Result<()>) -> Result<bool> {
        self.reviewed_guest_cleanup=None; self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear(); self.reviewed_scope=None; self.reviewed_inventory.clear();
        self.check_profile(profile)?; verify()?;
        let mut removed=false;
        self.change(profile,|records|{
            verify()?;
            let before=records.len();
            records.retain(|r|r.key.membership!=membership || r.key.guest_grant.as_deref()!=Some(fingerprint));
            removed=records.len()!=before; Ok(())
        })?;
        Ok(removed)
    }

    fn change(&mut self,profile:&Arc<OrdinaryProfile>,
        edit:impl FnOnce(&mut Vec<SpacesDraftRecord>)->Result<()>,
    )->Result<()> {
        self.reviewed_guest_cleanup=None;
        self.reviewed_guest_replace=None; self.reviewed_guest_earlier.clear();
        self.check_profile(profile)?;
        let mut store=DictationRecoveryStore::open(profile.clone()).map_err(|_|BUSY)?;
        let observed=store.read_spaces_parked().map_err(|_|BUSY)?;
        if observed.text().map(digest)!=self.expected{return Err(STALE);}
        let mut records=open(&self.identity,observed.text())?;
        let prior=records.clone();
        edit(&mut records)?;
        validate(&records)?;
        self.check_profile(profile)?;
        if prior==records {
            if !store.matches_read(&observed).map_err(|_|BUSY)?{return Err(STALE);}
            return Ok(());
        }
        let next=if records.is_empty(){None}else{Some(seal(&self.identity,&records)?)};
        store.commit_target(&observed,next.as_deref()).map_err(commit_error)?;
        self.expected=next.as_deref().map(digest);
        self.counts=counts(&records);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protected_commit_reports_uncertain_publication() {
        assert_eq!(commit_error(RecoveryError::Unknown), UNCERTAIN);
        assert_eq!(commit_error(RecoveryError::Conflict), STALE);
        assert_eq!(commit_error(RecoveryError::Unavailable), BUSY);
        assert_eq!(commit_error(RecoveryError::Invalid), INVALID);
    }

    fn record()->SpacesDraftRecord {
        SpacesDraftRecord {
            key:SpacesDraftKey {
                membership:"11111111-1111-4111-8111-111111111111".into(),
                room:"22222222-2222-4222-8222-222222222222".into(),
                member:"33333333-3333-4333-8333-333333333333".into(),
                created_at:"2026-12-19T00:00:00.000Z".into(),
                joined_at:"2026-12-19T00:00:00.000Z".into(),
                role:"owner".into(),
                guest_grant:None,
                page:Some("44444444-4444-4444-8444-444444444444".into()),
                revision:Some(4),
            },
            content:SpacesDraftContent::Note{title:"Draft".into(),body:"Synthetic unsent text 🧭".into()},
        }
    }

    #[test]
    fn guest_earlier_inventory_requires_same_grant_page_and_prior_revision() {
        let mut earlier=record();
        earlier.key.role="editor".into(); earlier.key.guest_grant=Some("a".repeat(64));
        let mut comment=earlier.clone(); comment.content=SpacesDraftContent::Comment{text:"private".into()};
        let mut current=earlier.key.clone(); current.revision=Some(6);
        let mut changed_grant=earlier.clone(); changed_grant.key.guest_grant=Some("b".repeat(64));
        let mut other_page=earlier.clone(); other_page.key.page=Some("55555555-5555-4555-8555-555555555555".into());
        let mut future=earlier.clone(); future.key.revision=Some(7);
        let local=record();
        let rows=vec![earlier.clone(),comment,changed_grant,other_page,future,local];
        let scopes=guest_earlier_scopes(&rows,&current);
        assert_eq!(scopes.len(),1);
        assert!(scopes[0].0 == earlier.key);
        assert_eq!((scopes[0].1,scopes[0].2),(1,1));
        let old_hash=guest_earlier_record_hash(&rows[..2]).unwrap();
        let mut changed=rows[..2].to_vec();
        changed[0].content=SpacesDraftContent::Note{title:"Draft".into(),body:"Changed".into()};
        assert_ne!(old_hash,guest_earlier_record_hash(&changed).unwrap());
        let mut local_current=current.clone(); local_current.guest_grant=None; local_current.role="owner".into();
        assert!(guest_earlier_scopes(&rows,&local_current).is_empty());
    }

    #[test]
    fn guest_replacement_requires_exact_scope_and_preserves_other_rows() {
        let local = record();
        let mut original = local.clone();
        original.key.role = "editor".into();
        original.key.guest_grant = Some("a".repeat(64));
        let mut replacement = original.clone();
        replacement.content = SpacesDraftContent::Note {
            title: "Later".into(),
            body: "New".into(),
        };
        let mut rows = vec![local.clone(), original.clone()];
        assert!(replace_guest_records(&mut rows, &[replacement.clone()]).is_ok());
        assert!(rows[0] == local && rows[1] == replacement);
        let mut wrong = replacement.clone();
        wrong.key.guest_grant = Some("b".repeat(64));
        let before = rows.clone();
        assert!(replace_guest_records(&mut rows, &[wrong]).is_err());
        assert!(rows == before);
        assert!(replace_guest_records(&mut rows, &[replacement]).is_err());
    }

    #[test]
    fn guest_replacement_merges_new_kind_without_touching_other_scopes() {
        let local = record();
        let mut note = local.clone();
        note.key.role = "editor".into();
        note.key.guest_grant = Some("a".repeat(64));
        let mut revised_note = note.clone();
        revised_note.content = SpacesDraftContent::Note {
            title: "New".into(),
            body: "Changed".into(),
        };
        let mut comment = note.clone();
        comment.content = SpacesDraftContent::Comment {
            text: "New comment".into(),
        };
        let mut rows = vec![local.clone(), note.clone()];
        assert!(replace_guest_records(&mut rows, &[comment.clone(), revised_note.clone()]).is_ok());
        assert!(rows == vec![local.clone(), revised_note.clone(), comment.clone()]);

        let mut old_comment = comment.clone();
        old_comment.content = SpacesDraftContent::Comment {
            text: "Earlier comment".into(),
        };
        let mut rows = vec![local.clone(), old_comment];
        assert!(replace_guest_records(&mut rows, &[note.clone(), comment.clone()]).is_ok());
        assert!(rows == vec![local.clone(), comment.clone(), note.clone()]);

        let before = rows.clone();
        let mut foreign = revised_note.clone();
        foreign.key.guest_grant = Some("b".repeat(64));
        assert!(replace_guest_records(&mut rows, &[comment.clone(), foreign]).is_err());
        assert!(rows == before);
        assert!(replace_guest_records(&mut rows, &[comment.clone(), comment]).is_err());
        assert!(rows == before);
        let mut only_new = note.clone();
        only_new.key.page = Some("55555555-5555-4555-8555-555555555555".into());
        assert!(replace_guest_records(&mut rows, &[only_new]).is_err());
        assert!(rows == before);
    }

    #[test]
    fn guest_cleanup_rechecks_totals_and_preserves_local_rows() {
        let local=record();
        let mut guest=local.clone(); guest.key.role="editor".into(); guest.key.guest_grant=Some("a".repeat(64));
        let mut comment=guest.clone(); comment.content=SpacesDraftContent::Comment{text:"Synthetic comment".into()};
        let mut rows=vec![local.clone(),guest,comment];
        assert_eq!(guest_counts(&rows),(1,1));
        assert!(remove_reviewed_guests(&mut rows,(1,0)).is_err());
        assert_eq!(rows.len(),3);
        remove_reviewed_guests(&mut rows,(1,1)).unwrap();
        assert!(rows==vec![local]);
    }

    #[test]
    fn guest_protected_scope_is_distinct_and_keeps_exact_grant() {
        let local=record();
        let mut guest=local.clone();
        guest.key.role="editor".into();
        guest.key.guest_grant=Some("a".repeat(64));
        assert!(guest.valid());
        assert!(guest.key!=local.key);
        let identity=[9u8;16];
        let sealed=seal(&identity,&[local.clone(),guest.clone()]).unwrap();
        let restored=open(&identity,Some(&sealed)).unwrap();
        assert!(restored.contains(&local)); assert!(restored.contains(&guest));
        let mut different=guest.clone(); different.key.guest_grant=Some("b".repeat(64));
        assert!(different.key!=guest.key);
        guest.key.guest_grant=Some("bad".into()); assert!(!guest.valid());
    }

    #[test]
    fn spaces_parked_recovery_envelope_binds_profile_and_exact_record() {
        let note=record();
        let mut comment=note.clone();
        comment.content=SpacesDraftContent::Comment{text:"Synthetic discussion draft".into()};
        let rows=[note.clone(),comment.clone()];
        let identity=[3u8;16];
        let sealed=seal(&identity,&rows).unwrap();
        assert!(!sealed.contains("Synthetic"));
        assert!(open(&[9u8;16],Some(&sealed)).is_err());
        let recovered=open(&identity,Some(&sealed)).unwrap();
        assert!(recovered.as_slice()==rows.as_slice());
        assert_eq!(counts(&recovered),(1,1));
        let mut changed=note.key.clone();
        changed.revision=Some(5);
        assert!(!recovered.iter().any(|record|record.key==changed));
        assert!(validate(&[note.clone(),note.clone()]).is_err());
        let mut other=note.clone();
        other.key.role="editor".into();
        assert!(validate(&[other]).is_err());
        let mut no_version=comment;
        no_version.key.revision=None;
        assert!(validate(&[no_version]).is_err());
    }
}