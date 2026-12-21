// A committed original hub row precedes publication of its protected client
// credential. The encrypted intent makes a crash between the two recoverable.
use super::switching::{NewConnection, SwitchedSpace, membership_record};
use super::*;
use crate::protection::{SecretPurpose, open_ordinary_record, seal_ordinary_record};
use SpacesPublicationError::{Rejected, Unknown};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{io::Read, time::Instant};
use zeroize::Zeroizing;

const BAD: ProfileError = ProfileError::IdentityChanged;
const KIND: &str = "MuseBench local Spaces creation v1";
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Intent {
    purpose: String,
    marker: String,
    previous: String,
    membership: String,
    space: String,
    member: String,
    name: String,
    #[serde(default)]
    description: String,
    display: String,
    at: String,
    port: u16,
    sealed: String,
}
fn hash(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub(super) fn expected(value: &str) -> Result<Option<[u8; 32]>, ProfileError> {
    if value == "missing" {
        return Ok(None);
    }
    if value.len() != 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(BAD);
    }
    let mut out = [0; 32];
    for (i, x) in out.iter_mut().enumerate() {
        *x = u8::from_str_radix(&value[i * 2..i * 2 + 2], 16).map_err(|_| BAD)?;
    }
    Ok(Some(out))
}
fn origin(port: u16) -> String {
    format!("http://127.0.0.1:{port}")
}
pub(super) fn read_file(file: &File, limit: u64) -> Result<Vec<u8>, ProfileError> {
    check_regular(file, file_identity(file)?)?;
    let size = file.metadata().map_err(|_| BAD)?.len();
    if size == 0 || size > limit {
        return Err(BAD);
    }
    let capacity = usize::try_from(size).map_err(|_| BAD)?;
    let read_limit = size.checked_add(1).ok_or(BAD)?;
    let mut bytes = Vec::with_capacity(capacity);
    file.take(read_limit)
        .read_to_end(&mut bytes)
        .map_err(|_| BAD)?;
    if bytes.len() as u64 != size {
        return Err(BAD);
    }
    Ok(bytes)
}
impl OrdinarySpacesOwner {
    pub(super) fn configured_port(&self) -> Result<Option<u16>, ProfileError> {
        self.revalidate()?;
        let file =
            match nt_open_shared(Some(&self.directory.file), "hub.json", false, true, Some(1)) {
                Ok(f) => f,
                Err(ProfileError::MissingEntry) => return Ok(None),
                Err(e) => return Err(e),
            };
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Port {
            port: u16,
        }
        let p: Port = serde_json::from_slice(&read_file(&file, 1000)?).map_err(|_| BAD)?;
        (p.port != 0).then_some(Some(p.port)).ok_or(BAD)
    }
    pub(super) fn publish_port(
        &mut self,
        port: u16,
        deadline: Instant,
    ) -> Result<(), SpacesPublicationError> {
        if let Some(saved) = self.configured_port().map_err(|_| Rejected)? {
            return if saved == port { Ok(()) } else { Err(Rejected) };
        }
        let bytes = serde_json::to_vec(&json!({"port":port})).map_err(|_| Rejected)?;
        self.publish_bytes("port", "hub.json", ".hub-", None, &bytes, deadline)
    }
    fn journal(&self) -> Result<Option<(Intent, [u8; 32], Identity)>, ProfileError> {
        self.revalidate()?;
        let file = match nt_open_shared(
            Some(&self.directory.file),
            CREATION_JOURNAL,
            false,
            true,
            Some(1),
        ) {
            Ok(f) => f,
            Err(ProfileError::MissingEntry) => return Ok(None),
            Err(e) => return Err(e),
        };
        let identity = file_identity(&file)?;
        let mut bytes = Zeroizing::new(read_file(&file, LIMIT)?);
        let sha = Sha256::digest(&*bytes).into();
        let plain = open_ordinary_record(&mut bytes, SecretPurpose::Spaces).map_err(|_| BAD)?;
        let plan: Intent = serde_json::from_slice(plain).map_err(|_| BAD)?;
        if plan.purpose != KIND
            || plan.marker != hash(&self.marker_bytes)
            || plan.port == 0
            || ![&plan.space, &plan.member, &plan.membership]
                .into_iter()
                .all(|s| library::uuid(s))
        {
            return Err(BAD);
        }
        expected(&plan.previous)?;
        Ok(Some((plan, sha, identity)))
    }
    fn finish_journal(&self, sha: [u8; 32], identity: Identity) -> Result<(), ProfileError> {
        self.finish_spaces_journal(CREATION_JOURNAL,sha,identity)
    }
    pub(super) fn finish_spaces_journal(&self,leaf:&str,sha:[u8;32],identity:Identity)->Result<(),ProfileError>{
        if !matches!(leaf,CREATION_JOURNAL|JOIN_JOURNAL){return Err(BAD);}
        self.revalidate()?;
        let file = file_open(&self.directory.file, leaf, true).map_err(|_| BAD)?;
        check_regular(&file, identity)?;
        if digest(&file, None).map_err(|_| BAD)? != sha {
            return Err(BAD);
        }
        mark_delete_on_close(&file)?;
        drop(file);
        match open_relative(&self.directory.file, leaf, false, true) {
            Err(ProfileError::MissingEntry) => self.revalidate(),
            _ => Err(BAD),
        }
    }
    /// No active listener is required to repair a committed local Space.
    /// An original client can always read its prior selection before recovery.
    pub(super) fn recover_creation(&mut self, deadline: Instant) -> Result<(), ProfileError> {
        let Some((plan, sha, identity)) = self.journal()? else {
            return Ok(());
        };
        let _config = self.pin_hub_config(&origin(plan.port))?.ok_or(BAD)?;
        let sealed = STANDARD.decode(&plan.sealed).map_err(|_| BAD)?;
        if sealed.len() as u64 > LIMIT {
            return Err(BAD);
        }
        let next = hash(&sealed);
        let mut buffer = Zeroizing::new(sealed.clone());
        let plain = open_ordinary_record(&mut buffer, SecretPurpose::Spaces).map_err(|_| BAD)?;
        let (state, Some(auth)) = library::project_membership(plain, true).ok_or(BAD)? else {
            return Err(BAD);
        };
        if auth.space != plan.space
            || auth.origin != origin(plan.port)
            || state["activeId"] != plan.membership
            || !state["spaces"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|r| r["id"] == plan.membership && r["name"] == plan.name)
            })
        {
            return Err(BAD);
        }
        let current = self
            .with_connections(|v, _| Ok(Some(v.to_owned())))?
            .ok_or(BAD)?;
        if current != plan.previous && current != next {
            return Err(BAD);
        }
        let installed=self.with_hub_database(deadline,|db|{
            let found:Option<(String,String,String,String,String,String,String,Option<String>)>=db.query_row(
                "SELECT s.name,s.description,s.created_at,m.name,m.role,m.token_hash,m.joined_at,m.revoked_at FROM spaces s JOIN members m ON m.space_id=s.id WHERE s.id=? AND m.id=?",
                params![plan.space,plan.member],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?))).optional().map_err(|_|BAD)?;
            if let Some((name,description,at,display,role,secret,joined,revoked))=found {
                if name!=plan.name || description!=plan.description || at!=plan.at || display!=plan.display || role!="owner" || secret!=*auth.token_hash || joined!=plan.at || revoked.is_some(){return Err(BAD);}
                return Ok(true);
            }
            let partial:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM spaces WHERE id=?) OR EXISTS(SELECT 1 FROM members WHERE id=? OR token_hash=?)",
                params![plan.space,plan.member,auth.token_hash.as_str()],|r|r.get(0)).map_err(|_|BAD)?;
            if partial{return Err(BAD);}
            Ok(false)
        })?;
        if installed && current != next {
            self.publish_bytes(
                "connections",
                "connections.bin",
                ".connections-",
                expected(&plan.previous)?,
                &sealed,
                deadline,
            )
            .map_err(|_| BAD)?;
        } else if !installed && current != plan.previous {
            return Err(BAD);
        }
        self.finish_journal(sha, identity)
    }
    pub(super) fn create_local(
        &mut self,
        membership: &str,
        review: Option<(&str, &Value)>,
        name: &str,
        description: &str,
        display: &str,
        port: u16,
        serial: u64,
        deadline: Instant,
        imported: Option<&super::content_import::ArchiveRoom>,
        current: impl Fn() -> bool,
        #[cfg(test)] leave_pending: bool,
    ) -> Result<SwitchedSpace, SpacesPublicationError> {
        if !current() || Instant::now() >= deadline { return Err(Rejected); }
        if self.unknown {
            return Err(Unknown);
        }
        let _config = self
            .pin_hub_config(&origin(port))
            .map_err(|_| Rejected)?
            .ok_or(Rejected)?;
        if self.journal().map_err(|_| Rejected)?.is_some() {
            return Err(Unknown);
        }
        self.prepare_database().map_err(|_| Rejected)?;
        let membership_id = notes::id().map_err(|_| Rejected)?;
        let space = notes::id().map_err(|_| Rejected)?;
        let member = notes::id().map_err(|_| Rejected)?;
        let mut random = Zeroizing::new([0; 32]);
        getrandom::fill(random.as_mut()).map_err(|_| Rejected)?;
        let token = Zeroizing::new(URL_SAFE_NO_PAD.encode(*random));
        let secret = Zeroizing::new(hash(token.as_bytes()));
        let url = origin(port);
        let added = NewConnection {
            id: &membership_id,
            space_id: &space,
            url: &url,
            name,
            local: true,
            token: &token,
        };
        let sealed = self
            .with_connections(|old, plain| {
                if old != membership || library::project(plain).is_none() {
                    return Err(BAD);
                }
                let mut next =
                    membership_record(plain, &membership_id, review.map(|(_, s)| s), Some(&added))
                        .ok_or(BAD)?;
                if library::project(&next).is_none() {
                    return Err(BAD);
                }
                let cipher =
                    seal_ordinary_record(&mut next, SecretPurpose::Spaces).map_err(|_| BAD)?;
                Ok(Some(cipher))
            })
            .map_err(|_| Rejected)?
            .ok_or(Rejected)?;
        let at: String = self
            .checked_database(true, deadline, |db, _| {
                db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
                    r.get(0)
                })
                .map_err(|_| BAD)
            })
            .map_err(|_| Rejected)?;
        // Check the complete prior page while all grants are still read-only.
        if let Some((db, state)) = review {
            let offset = state["discussion"]["offset"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or(Rejected)?;
            let old_serial = state["serial"].as_u64().ok_or(Rejected)?;
            let actual = self
                .cold_view(
                    membership,
                    state["page"]["id"].as_str(),
                    offset,
                    old_serial,
                    deadline,
                )
                .map_err(|_| Rejected)?;
            if !actual.is_some_and(|(digest, v)| digest == db && v == *state) {
                return Err(Rejected);
            }
        }
        let plan = Intent {
            purpose: KIND.into(),
            marker: hash(&self.marker_bytes),
            previous: membership.into(),
            membership: membership_id,
            space,
            member,
            name: name.into(),
            description: description.into(),
            display: display.into(),
            at,
            port,
            sealed: STANDARD.encode(&sealed),
        };
        let mut plain = Zeroizing::new(serde_json::to_vec(&plan).map_err(|_| Rejected)?);
        let journal =
            seal_ordinary_record(&mut plain, SecretPurpose::Spaces).map_err(|_| Rejected)?;
        if journal.len() as u64 > LIMIT {
            return Err(Rejected);
        }
        self.publish_bytes(
            "creation",
            CREATION_JOURNAL,
            ".space-create-",
            None,
            &journal,
            deadline,
        )?;
        let mut dispatched = false;
        let write=self.checked_database(false,deadline,|db,file|{
            if imported.is_some() {
                // A large import must remain readable by the bounded recovery
                // path after commit. Prevent repeated dirty-page spills to WAL.
                db.execute_batch("PRAGMA cache_spill=OFF").map_err(|_|BAD)?;
            }
            let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(|_|BAD)?;
            self.with_connections(|value,_|if value==membership{Ok(Some(()))}else{Err(BAD)})?.ok_or(BAD)?;
            if let Some((expected,_))=review{
                match open_relative(&self.hub.file,"spaces.sqlite-wal",false,true) {
                    Ok(wal)=>{check_regular(&wal,file_identity(&wal)?)?;if wal.metadata().map_err(|_|BAD)?.len()>32{return Err(BAD);}},
                    Err(ProfileError::MissingEntry)=>(),Err(e)=>return Err(e),
                }
                if snapshot::database_digest(file,file.metadata().map_err(|_|BAD)?.len(),deadline)?.as_deref()!=Some(expected){return Err(BAD);}
            }
            tx.execute("INSERT INTO spaces(id,name,description,created_at) VALUES(?,?,?,?)",params![plan.space,plan.name,plan.description,plan.at]).map_err(|_|BAD)?;
            tx.execute("INSERT INTO members(id,space_id,name,role,token_hash,joined_at) VALUES(?,?,?,'owner',?,?)",params![plan.member,plan.space,plan.display,secret.as_str(),plan.at]).map_err(|_|BAD)?;
            if let Some(room) = imported {
                super::content_apply::insert_content(&tx, &plan.space, &plan.at, room, deadline)?;
                if snapshot::snapshot(&tx, &plan.space, secret.as_str()).is_none() { return Err(BAD); }
                // The native hub, cold reader and journal recovery all enforce
                // the same physical 64 MiB database/sidecar size ceiling. The
                // page count includes uncommitted allocations; with spill off,
                // a commit can write at most one WAL frame per logical page.
                let page_count = u64::try_from(tx.query_row("PRAGMA page_count", [], |r| r.get::<_, i64>(0)).map_err(|_| BAD)?).map_err(|_| BAD)?;
                let page_size = u64::try_from(tx.query_row("PRAGMA page_size", [], |r| r.get::<_, i64>(0)).map_err(|_| BAD)?).map_err(|_| BAD)?;
                let wal_bytes = match open_relative(&self.hub.file, "spaces.sqlite-wal", false, true) {
                    Ok(wal) => {
                        check_regular(&wal, file_identity(&wal)?)?;
                        wal.metadata().map_err(|_| BAD)?.len().max(32)
                    }
                    Err(ProfileError::MissingEntry) => 32,
                    Err(e) => return Err(e),
                };
                const HUB_LIMIT: u64 = 64 * 1024 * 1024;
                let database_bytes = page_count.checked_mul(page_size).ok_or(BAD)?;
                let commit_bytes = page_count.checked_mul(page_size.checked_add(24).ok_or(BAD)?).ok_or(BAD)?;
                if database_bytes > HUB_LIMIT
                    || wal_bytes.checked_add(commit_bytes).ok_or(BAD)? > HUB_LIMIT
                {
                    return Err(BAD);
                }
            }
            self.revalidate()?;
            if !current() || Instant::now()>=deadline{return Err(BAD);}
            dispatched=true;
            tx.commit().map_err(|_|BAD)
        });
        if write.is_err() {
            if !dispatched && self.recover_creation(deadline).is_ok() {
                return Err(Rejected);
            }
            return Err(Unknown);
        }
        #[cfg(test)]
        if leave_pending {
            return Err(Unknown);
        }
        self.recover_creation(deadline).map_err(|_| Unknown)?;
        let membership = hash(&sealed);
        let (database, state) = self
            .cold_view(&membership, None, 0, serial, deadline)
            .map_err(|_| Unknown)?
            .ok_or(Unknown)?;
        if state["activeId"] != plan.membership
            || state["snapshot"]["space"]["id"] != plan.space
            || state["snapshot"]["self"]["id"] != plan.member
        {
            return Err(Unknown);
        }
        Ok(SwitchedSpace {
            membership,
            database,
            state,
        })
    }
}
