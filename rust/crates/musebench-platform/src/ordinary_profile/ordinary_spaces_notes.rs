use super::*;
use rusqlite::{params, Connection, OpenFlags, TransactionBehavior};
use serde_json::Value;
use std::time::{Duration, Instant};

const REJECT: ProfileError = ProfileError::IdentityChanged;
const MAX_REVISION: u64 = 9_007_199_254_740_991;

fn invalid_sql(_: rusqlite::Error) -> ProfileError {
    REJECT
}
pub(super) fn text(value: &Value, max: usize, empty: bool) -> Result<&str, ProfileError> {
    let s = value.as_str().ok_or(REJECT)?;
    // Match ECMAScript trim and the hub's explicit C0 exclusions.
    let blank = |c: char| (c.is_whitespace() && c != '\u{0085}') || c == '\u{feff}';
    if !empty && s.trim_matches(blank).is_empty()
        || s.encode_utf16().count() > max
        || s.chars()
            .any(|c| matches!(c,'\0'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'))
    {
        return Err(REJECT);
    }
    Ok(s)
}
pub(super) fn id() -> Result<String, ProfileError> {
    let mut b = [0; 16];
    getrandom::fill(&mut b).map_err(|_| REJECT)?;
    b[6] = (b[6] & 15) | 64;
    b[8] = (b[8] & 63) | 128;
    let hex = format!("{:032x}", u128::from_be_bytes(b));
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}
fn shape(p: &Value, keys: &[&str]) -> bool {
    p.as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
include!("ordinary_spaces_revision.rs");

fn apply(db: &Connection, state: &Value, p: &Value, native_pages: bool) -> Result<(String, usize), ProfileError> {
    let member = state["snapshot"]["self"]["id"].as_str().ok_or(REJECT)?;
    let space = state["snapshot"]["space"]["id"].as_str().ok_or(REJECT)?;
    let selected = state["page"]["id"].as_str();
    let offset = state["discussion"]["offset"].as_u64().ok_or(REJECT)? as usize;
    let operation = p["operation"].as_str().ok_or(REJECT)?;
    let at: String = db
        .query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
            r.get(0)
        })
        .map_err(invalid_sql)?;
    if p["serial"] != state["serial"] || state["snapshot"]["self"]["role"] != "owner" {
        return Err(REJECT);
    }
    let existing = || {
        p["pageId"]
            .as_str()
            .filter(|s| Some(*s) == selected && (state["page"]["type"] == "note"
                || native_pages && state["page"]["type"] == "artifact" && operation != "savePage"))
            .ok_or(REJECT)
    };
    let revision = || {
        p["expectedRevision"]
            .as_u64()
            .filter(|&r| r > 0 && r < MAX_REVISION && state["page"]["revision"] == r)
            .ok_or(REJECT)
    };
    let page = match operation {
        "savePage"
            if shape(
                p,
                &[
                    "operation",
                    "serial",
                    "pageId",
                    "expectedRevision",
                    "title",
                    "body",
                ],
            ) =>
        {
            let title = text(&p["title"], 160, false)?;
            let body = text(&p["body"], 100000, true)?;
            if p["pageId"].is_null() && p["expectedRevision"].is_null() {
                if state["snapshot"]["pages"].as_array().ok_or(REJECT)?.len() >= 100 {
                    return Err(REJECT);
                }
                let page = id()?;
                db.execute("INSERT INTO pages(id,space_id,title,type,body,artifact,revision,updated_at,updated_by) VALUES(?,?,?,'note',?,NULL,1,?,?)",params![page,space,title,body,at,member]).map_err(invalid_sql)?;
                page
            } else {
                let page = existing()?;
                let count=db.execute("UPDATE pages SET title=?,body=?,artifact=NULL,revision=revision+1,updated_at=?,updated_by=? WHERE id=? AND space_id=? AND type='note' AND revision=?",params![title,body,at,member,page,space,revision()? as i64]).map_err(invalid_sql)?;
                if count != 1 {
                    return Err(REJECT);
                }
                page.to_owned()
            }
        }
        "restorePage"
            if shape(
                p,
                &[
                    "operation",
                    "serial",
                    "pageId",
                    "expectedRevision",
                    "revision",
                ],
            ) =>
        {
            let page = existing()?;
            let head = revision()?;
            let prior = p["revision"]
                .as_u64()
                .filter(|&n| n > 0 && n < head)
                .ok_or(REJECT)?;
            let content = revision_content(db, state, prior, false)?;
            if !native_pages && content["type"] != "note" {
                return Err(REJECT);
            }
            // Preserve the original bytes, including Work's JSON serialization.
            // A page can change from a note to an artifact and back.
            let count = db.execute(
                "UPDATE pages SET (title,type,body,artifact)=(
                    SELECT title,type,body,artifact FROM revisions WHERE page_id=?1 AND revision=?2
                ),revision=revision+1,updated_at=?3,updated_by=?4
                WHERE id=?1 AND space_id=?5 AND revision=?6",
                params![page, prior as i64, at, member, space, head as i64],
            ).map_err(invalid_sql)?;
            if count != 1 {
                return Err(REJECT);
            }
            page.to_owned()
        }
        "comment" if shape(p, &["operation", "serial", "pageId", "text"]) => {
            let page = existing()?;
            let count = state["discussion"]["total"]
                .as_u64()
                .filter(|n| *n < 200)
                .ok_or(REJECT)?;
            db.execute(
                "INSERT INTO comments(id,page_id,text,by,created_at,resolved) VALUES(?,?,?,?,?,0)",
                params![id()?, page, text(&p["text"], 4000, false)?, member, at],
            )
            .map_err(invalid_sql)?;
            return Ok((page.to_owned(), count as usize / 5 * 5));
        }
        "resolveComment"
            if shape(
                p,
                &["operation", "serial", "pageId", "commentId", "resolved"],
            ) =>
        {
            let page = existing()?;
            let comment = p["commentId"]
                .as_str()
                .filter(|s| library::uuid(s))
                .ok_or(REJECT)?;
            let resolved = p["resolved"].as_bool().ok_or(REJECT)?;
            if !state["discussion"]["items"]
                .as_array()
                .ok_or(REJECT)?
                .iter()
                .any(|row| {
                    row["id"] == comment
                        && row["canResolve"] == true
                        && row["resolved"] == !resolved
                })
            {
                return Err(REJECT);
            }
            let count = db
                .execute(
                    "UPDATE comments SET resolved=? WHERE id=? AND page_id=? AND resolved=?",
                    params![resolved, comment, page, !resolved],
                )
                .map_err(invalid_sql)?;
            if count != 1 {
                return Err(REJECT);
            }
            return Ok((page.to_owned(), offset));
        }
        _ => return Err(REJECT),
    };
    db.execute("INSERT INTO revisions(page_id,revision,title,type,body,artifact,by,at) SELECT id,revision,title,type,body,artifact,updated_by,updated_at FROM pages WHERE id=?",[&page]).map_err(invalid_sql)?;
    db.execute("DELETE FROM revisions WHERE page_id=?1 AND revision NOT IN (SELECT revision FROM revisions WHERE page_id=?1 ORDER BY revision DESC LIMIT 30)",[&page]).map_err(invalid_sql)?;
    let next_offset = if Some(page.as_str()) == selected {
        offset
    } else {
        0
    };
    Ok((page, next_offset))
}

impl OrdinarySpacesOwner {
    // Read and write the same authenticated, checkpointed local hub. The
    // process owner keeps the profile lease and never resubmits an uncertain write.
    pub(crate) fn edit_cold_note(
        &self,
        membership: &str,
        database: &str,
        reviewed: &Value,
        params: &Value,
        deadline: Instant,
    ) -> Result<(String, Value), SpacesPublicationError> {
        self.edit_cold_page(membership, database, reviewed, params, deadline, false)
    }

    pub(super) fn edit_cold_page(
        &self,
        membership: &str,
        database: &str,
        reviewed: &Value,
        params: &Value,
        deadline: Instant,
        native_pages: bool,
    ) -> Result<(String, Value), SpacesPublicationError> {
        let mut attempted_commit = false;
        let result=self.with_connections(|digest,plain|{
            if digest!=membership{return Err(REJECT);}
            let (base,Some(auth))=library::project_membership(plain,true).ok_or(REJECT)? else{return Err(REJECT);};
            let _config=self.pin_hub_config(&auth.origin)?.ok_or(REJECT)?;
            let file=nt_open_shared(Some(&self.hub.file),"spaces.sqlite",false,true,Some(3))?;
            let identity=file_identity(&file)?;check_regular(&file,identity)?;
            for leaf in ["spaces.sqlite-wal","spaces.sqlite-shm","spaces.sqlite-journal"] {
                match open_relative(&self.hub.file,leaf,false,true){Err(ProfileError::MissingEntry)=>(),_=>return Err(REJECT)}
            }
            let mut db=Connection::open_with_flags(normalized_path(&file,0)?,OpenFlags::SQLITE_OPEN_READ_WRITE|OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(invalid_sql)?;
            db.progress_handler(1000,Some(move|| Instant::now()>=deadline)).map_err(invalid_sql)?;
            db.busy_timeout(deadline.saturating_duration_since(Instant::now()).min(Duration::from_secs(2))).map_err(invalid_sql)?;
            db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA foreign_keys=ON; PRAGMA synchronous=FULL").map_err(invalid_sql)?;
            let mode:String=db.query_row("PRAGMA journal_mode",[],|r|r.get(0)).map_err(invalid_sql)?;
            if mode!="wal"{return Err(REJECT);}
            let tx=db.transaction_with_behavior(TransactionBehavior::Immediate).map_err(invalid_sql)?;
            // The write reservation prevents another commit between the main-file
            // digest and our transaction. Any intervening WAL frames invalidate it.
            match open_relative(&self.hub.file,"spaces.sqlite-wal",false,true) {
                Ok(wal)=>{check_regular(&wal,file_identity(&wal)?)?;if wal.metadata().map_err(|_|REJECT)?.len()>32{return Err(REJECT);}},
                Err(ProfileError::MissingEntry)=>(),Err(e)=>return Err(e),
            }
            let size=file.metadata().map_err(|_|REJECT)?.len();
            if snapshot::database_digest(&file,size,deadline)?.as_deref()!=Some(database){return Err(REJECT);}
            let unexpected:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type IN ('trigger','view') OR (type='table' AND name NOT IN ('spaces','members','invites','pages','revisions','comments','owner_setups')))",[],|r|r.get(0)).map_err(invalid_sql)?;
            if unexpected{return Err(REJECT);}
            // This is the only table not read by the library projection. Its foreign
            // keys must not attach side effects to page history or comments.
            let setup:String=tx.query_row("SELECT sql FROM sqlite_schema WHERE type='table' AND name='owner_setups'",[],|r|r.get(0)).map_err(invalid_sql)?;
            if setup!="CREATE TABLE owner_setups(space_id TEXT PRIMARY KEY REFERENCES spaces(id),member_id TEXT NOT NULL UNIQUE REFERENCES members(id),secret_hash TEXT NOT NULL UNIQUE,expires_at TEXT NOT NULL,used_at TEXT)" {return Err(REJECT);}
            let serial=reviewed["serial"].as_u64().filter(|n|*n<MAX_REVISION).ok_or(REJECT)?;
            let offset=reviewed["discussion"]["offset"].as_u64().filter(|n|*n<200).ok_or(REJECT)? as usize;
            if snapshot::project_view(&tx,base.clone(),&auth,reviewed["page"]["id"].as_str(),offset,serial).as_ref()!=Some(reviewed){return Err(REJECT);}
            let (id,offset)=apply(&tx,reviewed,params,native_pages)?;
            let after=snapshot::project_view(&tx,base,&auth,Some(&id),offset,serial+1).ok_or(REJECT)?;
            if serde_json::to_vec(&after).map_err(|_|REJECT)?.len()>800000 || Instant::now()>=deadline{return Err(REJECT);}
            self.revalidate()?;check_regular(&open_relative(&self.hub.file,"spaces.sqlite",false,true)?,identity)?;
            attempted_commit=true;
            tx.commit().map_err(invalid_sql)?;
            db.close().map_err(|_|REJECT)?;
            Ok(Some((id,offset,serial+1,after)))
        });
        let Some((page, offset, serial, after)) = result.map_err(|_| {
            if attempted_commit {
                SpacesPublicationError::Unknown
            } else {
                SpacesPublicationError::Rejected
            }
        })?
        else {
            return Err(SpacesPublicationError::Rejected);
        };
        let (hash, actual) = self
            .cold_view(membership, Some(&page), offset, serial, deadline)
            .map_err(|_| SpacesPublicationError::Unknown)?
            .ok_or(SpacesPublicationError::Unknown)?;
        if actual != after {
            return Err(SpacesPublicationError::Unknown);
        }
        Ok((hash, actual))
    }
}
