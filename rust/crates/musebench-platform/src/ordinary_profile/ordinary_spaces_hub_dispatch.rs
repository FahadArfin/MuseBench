use super::{HubError, HubResult, INPUT, STORE, artifact};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rusqlite::{Connection, OptionalExtension, Params, TransactionBehavior, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::ops::RangeInclusive;
const DENIED: HubError = HubError(403, "FORBIDDEN", "Your role does not permit this action.");
const UNAUTHORIZED: HubError = HubError(
    401,
    "UNAUTHORIZED",
    "Membership is invalid or has been removed.",
);
const NOT_FOUND: HubError = HubError(404, "NOT_FOUND", "The record is not present in this space.");
const CONFLICT: HubError = HubError(
    409,
    "CONFLICT",
    "This page changed. Reload before saving, or keep your draft as a new page.",
);
const LIMIT: HubError = HubError(
    409,
    "LIMIT_REACHED",
    "The space has reached its record limit.",
);
pub(super) fn secret(v: &str, len: RangeInclusive<usize>) -> bool {
    len.contains(&v.len())
        && v.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}
fn cred() -> HubResult<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| STORE)?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}
fn id() -> HubResult<String> {
    super::super::notes::id().map_err(|_| STORE)
}
fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
fn text(v: &Value, max: usize, empty: bool) -> HubResult<&str> {
    let s = v.as_str().ok_or(INPUT)?;
    if s.encode_utf16().count() > max
        || !empty
            && s.trim_matches(|c: char| c.is_whitespace() && c != '\u{85}' || c == '\u{feff}')
                .is_empty()
        || s.chars()
            .any(|c| matches!(c,'\0'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'))
    {
        return Err(INPUT);
    }
    Ok(s)
}
fn key(v: &Value) -> HubResult<&str> {
    v.as_str().filter(|v| secret(v, 1..=100)).ok_or(INPUT)
}
fn json_rows(db: &Connection, sql: &str, params: impl Params, max: usize) -> HubResult<Vec<Value>> {
    let mut stmt = db.prepare(sql)?;
    let mut rows = stmt.query(params)?;
    let mut out = vec![];
    let mut size = 0;
    while let Some(row) = rows.next()? {
        let v = row.get_ref(0)?.as_str().map_err(|_| STORE)?;
        size += v.len();
        if out.len() == max || size > super::RESPONSE {
            return Err(HubError(
                413,
                "RESPONSE_TOO_LARGE",
                "Space data exceeds the response limit.",
            ));
        }
        out.push(serde_json::from_str(v).map_err(|_| STORE)?);
    }
    Ok(out)
}
fn json_one(db: &Connection, sql: &str, params: impl Params) -> HubResult<Value> {
    json_rows(db, sql, params, 1)?.pop().ok_or(NOT_FOUND)
}
fn count_limit(db: &Connection, sql: &str, p: &str, max: i64) -> HubResult<()> {
    if db.query_row(sql, [p], |r| r.get::<_, i64>(0))? >= max {
        return Err(LIMIT);
    }
    Ok(())
}
fn page_revision(
    db: &Connection,
    space: &str,
    page: &str,
    expected: Option<&Value>,
) -> HubResult<()> {
    let n: i64 = db
        .query_row(
            "SELECT revision FROM pages WHERE space_id=? AND id=?",
            params![space, page],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(NOT_FOUND)?;
    // Revisions cross the JavaScript boundary, where integers above 2^53-1
    // cannot be compared exactly. Never accept a rounded stale revision.
    if expected.is_some_and(|v| {
        !(1..=9_007_199_254_740_991).contains(&n)
            || v.as_f64() != Some(n as f64)
    }) {
        return Err(CONFLICT);
    }
    Ok(())
}
// Incrementing the largest JavaScript-safe revision would make the next
// revision impossible for clients to represent exactly.
fn writable_page_revision(db: &Connection, space: &str, page: &str, expected: Option<&Value>) -> HubResult<()> {
    page_revision(db, space, page, expected)?;
    let revision: i64 = db.query_row(
        "SELECT revision FROM pages WHERE space_id=? AND id=?",
        params![space, page], |r| r.get(0),
    )?;
    if revision >= 9_007_199_254_740_991 { return Err(CONFLICT); }
    Ok(())
}
#[cfg(test)]
#[test]
fn page_revision_rejects_rounded_or_non_integer_versions() {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE pages(space_id TEXT, id TEXT, revision INTEGER); INSERT INTO pages VALUES ('s','p',9007199254740992);").unwrap();
    assert!(page_revision(&db, "s", "p", Some(&json!(9007199254740992_u64))).is_err());
    db.execute("UPDATE pages SET revision=7", []).unwrap();
    assert!(page_revision(&db, "s", "p", Some(&json!(7))).is_ok());
    assert!(page_revision(&db, "s", "p", Some(&json!(7.0))).is_ok());
    assert!(page_revision(&db, "s", "p", Some(&json!(7.5))).is_err());
    assert!(page_revision(&db, "s", "p", Some(&json!(6))).is_err());
    db.execute("UPDATE pages SET revision=9007199254740991", []).unwrap();
    assert!(page_revision(&db, "s", "p", Some(&json!(9007199254740991_u64))).is_ok());
    assert!(writable_page_revision(&db, "s", "p", Some(&json!(9007199254740991_u64))).is_err());
    db.execute("UPDATE pages SET revision=9007199254740990", []).unwrap();
    assert!(writable_page_revision(&db, "s", "p", Some(&json!(9007199254740990_u64))).is_ok());
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn rejected_comment_keeps_existing_rows_and_allows_retry() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE members(id TEXT, space_id TEXT, name TEXT, role TEXT, token_hash TEXT, joined_at TEXT, revoked_at TEXT);
        CREATE TABLE pages(id TEXT, space_id TEXT, revision INTEGER);
        CREATE TABLE comments(id TEXT, page_id TEXT, text TEXT, by TEXT, created_at TEXT);
        INSERT INTO pages VALUES ('page','space',1);
        INSERT INTO comments VALUES ('existing','page','Keep me','member','2026-01-01');
        CREATE TRIGGER reject_new_comment AFTER INSERT ON comments BEGIN SELECT RAISE(ABORT, 'injected failure'); END;").unwrap();
    db.execute("INSERT INTO members VALUES (?1,?2,?3,?4,?5,?6,NULL)",
        params!["member", "space", "Editor", "editor", hash("token"), "2026-01-01"]).unwrap();
    let request = json!({"op":"comment", "spaceId":"space", "pageId":"page", "text":"New comment"});
    assert!(run(&mut db, &request, Some("token")).is_err());
    let rows: Vec<String> = db.prepare("SELECT text FROM comments ORDER BY rowid").unwrap()
        .query_map([], |row| row.get(0)).unwrap().map(|row| row.unwrap()).collect();
    assert_eq!(rows, ["Keep me"]);
    db.execute_batch("DROP TRIGGER reject_new_comment;").unwrap();
    assert!(run(&mut db, &request, Some("token")).is_ok());
    let count: i64 = db.query_row("SELECT count(*) FROM comments", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 2);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn read_revision_distinguishes_missing_from_invalid_stored_content() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE members(id TEXT, space_id TEXT, name TEXT, role TEXT, token_hash TEXT, joined_at TEXT, revoked_at TEXT);
        CREATE TABLE pages(id TEXT, space_id TEXT, revision INTEGER);
        CREATE TABLE revisions(page_id TEXT, revision INTEGER, title TEXT, type TEXT, body TEXT, artifact TEXT, by TEXT, at TEXT);
        INSERT INTO pages VALUES ('page','space',2);").unwrap();
    db.execute("INSERT INTO members VALUES (?1,?2,?3,?4,?5,?6,NULL)",
        params!["member", "space", "Editor", "editor", hash("token"), "2026-01-01"]).unwrap();
    let request = json!({"op":"readRevision", "spaceId":"space", "pageId":"page", "expectedRevision":2, "revision":1});
    assert_eq!(run(&mut db, &request, Some("token")).unwrap_err().0, 404);
    db.execute("INSERT INTO revisions VALUES ('page',1,'','note','body',NULL,'member','2026-01-01')", []).unwrap();
    assert_eq!(run(&mut db, &request, Some("token")).unwrap_err().0, 503);
    db.execute("UPDATE revisions SET title='Retained'", []).unwrap();
    assert!(run(&mut db, &request, Some("token")).is_ok());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn failed_revision_record_rolls_back_page_update_and_allows_retry() {
    let mut db = Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE members(id TEXT, space_id TEXT, name TEXT, role TEXT, token_hash TEXT, joined_at TEXT, revoked_at TEXT);
        CREATE TABLE pages(id TEXT, space_id TEXT, title TEXT, type TEXT, body TEXT, artifact TEXT, revision INTEGER, updated_at TEXT, updated_by TEXT);
        CREATE TABLE revisions(page_id TEXT, revision INTEGER, title TEXT, type TEXT, body TEXT, artifact TEXT, by TEXT, at TEXT);
        INSERT INTO pages VALUES ('page','space','Original','note','Original body',NULL,1,'2026-01-01','member');
        INSERT INTO revisions VALUES ('page',1,'Original','note','Original body',NULL,'member','2026-01-01');
        CREATE TRIGGER reject_revision AFTER INSERT ON revisions BEGIN SELECT RAISE(ABORT, 'injected failure'); END;").unwrap();
    db.execute("INSERT INTO members VALUES (?1,?2,?3,?4,?5,?6,NULL)",
        params!["member", "space", "Editor", "editor", hash("token"), "2026-01-01"]).unwrap();
    let request = json!({"op":"savePage", "spaceId":"space", "pageId":"page", "expectedRevision":1,
        "title":"Changed", "type":"note", "body":"Changed body"});
    assert_eq!(run(&mut db, &request, Some("token")).unwrap_err().0, 503);
    let page: (String, String, String, Option<String>, i64, String, String) = db.query_row(
        "SELECT title,type,body,artifact,revision,updated_at,updated_by FROM pages WHERE id='page'", [],
        |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?,row.get(6)?))).unwrap();
    assert_eq!(page, ("Original".into(), "note".into(), "Original body".into(), None, 1, "2026-01-01".into(), "member".into()));
    let count: i64 = db.query_row("SELECT count(*) FROM revisions WHERE page_id='page'", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 1);
    db.execute_batch("DROP TRIGGER reject_revision;").unwrap();
    assert!(run(&mut db, &request, Some("token")).is_ok());
    let page: (String, String, i64) = db.query_row("SELECT title,body,revision FROM pages WHERE id='page'", [],
        |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))).unwrap();
    assert_eq!(page, ("Changed".into(), "Changed body".into(), 2));
    let count: i64 = db.query_row("SELECT count(*) FROM revisions WHERE page_id='page'", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 2);
    // A replay after the confirmed save must not write another revision.
    assert_eq!(run(&mut db, &request, Some("token")).unwrap_err().0, 409);
    let count: i64 = db.query_row("SELECT count(*) FROM revisions WHERE page_id='page'", [], |row| row.get(0)).unwrap();
    assert_eq!(count, 2);
}

fn save_revision(db: &Connection, page: &str) -> HubResult<()> {
    db.execute("INSERT INTO revisions(page_id,revision,title,type,body,artifact,by,at) SELECT id,revision,title,type,body,artifact,updated_by,updated_at FROM pages WHERE id=?",[page])?;
    db.execute("DELETE FROM revisions WHERE page_id=? AND revision NOT IN (SELECT revision FROM revisions WHERE page_id=? ORDER BY revision DESC LIMIT 30)",[page,page])?;
    Ok(())
}
const MEMBERS: &str = "SELECT json_object('id',id,'name',name,'role',role,'joinedAt',joined_at) FROM members WHERE space_id=? AND revoked_at IS NULL ORDER BY rowid";
const PAGES: &str = "SELECT json_object('id',p.id,'title',p.title,'type',p.type,'revision',p.revision,'updatedAt',p.updated_at,'updatedBy',m.name) FROM pages p JOIN members m ON m.id=p.updated_by WHERE p.space_id=? ORDER BY p.updated_at DESC,p.rowid DESC";
const INVITES: &str = "SELECT json_object('id',id,'role',role,'expiresAt',expires_at,'used',json(iif(used_at IS NULL,'false','true')),'revoked',json(iif(revoked_at IS NULL,'false','true'))) FROM invites WHERE space_id=? ORDER BY rowid DESC";
pub(super) fn run(db: &mut Connection, p: &Value, bearer: Option<&str>) -> HubResult<Value> {
    let op = p["op"].as_str().unwrap_or("");
    if op == "createSpace" {
        return Err(UNAUTHORIZED);
    } // No administrative network credential in the ordinary desktop.
    let space = key(&p["spaceId"])?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let at: String = tx.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
        r.get(0)
    })?;
    let result = if matches!(op, "join" | "claimOwner") {
        let claiming = op == "claimOwner";
        let bad = if claiming {
            HubError(
                401,
                "INVALID_SETUP",
                "Owner setup is invalid, expired, or already used.",
            )
        } else {
            HubError(
                401,
                "INVALID_INVITE",
                "Invitation is invalid, expired, revoked, or already used.",
            )
        };
        let name = text(&p["displayName"], 100, false)?;
        let digest = hash(
            p["secret"]
                .as_str()
                .filter(|v| secret(v, 43..=43))
                .ok_or(bad)?,
        );
        let token = match p.get("clientRecoveryNonce") {
            None=>cred()?,
            Some(v)=>super::super::guest_transport::derive_join_token(space,claiming,p["secret"].as_str().ok_or(bad)?,v.as_str().filter(|v|secret(v,43..=43)).ok_or(INPUT)?),
        };
        if claiming {
            let member:String=tx.query_row("SELECT s.member_id FROM owner_setups s JOIN members m ON m.id=s.member_id WHERE s.space_id=? AND m.space_id=s.space_id AND s.secret_hash=? AND s.used_at IS NULL AND s.expires_at>? AND m.role='owner' AND m.revoked_at IS NULL",params![space,digest,at],|r|r.get(0)).optional()?.ok_or(bad)?;
            tx.execute(
                "UPDATE members SET name=?,token_hash=? WHERE id=?",
                params![name, hash(&token), member],
            )?;
            tx.execute(
                "UPDATE owner_setups SET used_at=? WHERE space_id=?",
                params![at, space],
            )?;
        } else {
            let (invite,role):(String,String)=tx.query_row("SELECT id,role FROM invites WHERE space_id=? AND secret_hash=? AND used_at IS NULL AND revoked_at IS NULL AND expires_at>?",params![space,digest,at],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(bad)?;
            count_limit(
                &tx,
                "SELECT count(*) FROM members WHERE space_id=? AND revoked_at IS NULL",
                space,
                100,
            )?;
            tx.execute("INSERT INTO members(id,space_id,name,role,token_hash,joined_at) VALUES(?,?,?,?,?,?)",params![id()?,space,name,role,hash(&token),at])?;
            tx.execute(
                "UPDATE invites SET used_at=? WHERE id=?",
                params![at, invite],
            )?;
        }
        json!({"spaceId":space,"token":token})
    } else {
        let credential = bearer.ok_or(UNAUTHORIZED)?;
        authenticated(&tx, p, space, &hash(credential), &at)?
    };
    tx.commit()?;
    Ok(result)
}
pub(super) fn authenticated(db:&Connection,p:&Value,space:&str,digest:&str,at:&str)->HubResult<Value>{
    let member=json_one(db,"SELECT json_object('id',id,'name',name,'role',role,'joinedAt',joined_at) FROM members WHERE space_id=? AND token_hash=? AND revoked_at IS NULL",params![space,digest]).map_err(|e|if e.0==404{UNAUTHORIZED}else{e})?;
    member_action(db,p,space,p["op"].as_str().unwrap_or(""),at,&member)
}
fn member_action(
    db: &Connection,
    p: &Value,
    space: &str,
    op: &str,
    at: &str,
    member: &Value,
) -> HubResult<Value> {
    let own = member["id"].as_str().ok_or(STORE)?;
    let role = member["role"].as_str().ok_or(STORE)?;
    let owner = role == "owner";
    let edit = matches!(role, "owner" | "editor");
    match op {
        "read" => {
            let snapshot = json_one(
                db,
                "SELECT json_object('id',id,'name',name,'description',description,'createdAt',created_at) FROM spaces WHERE id=?",
                [space],
            )?;
            Ok(
                json!({"space":snapshot,"self":member,"members":json_rows(db,MEMBERS,[space],100)?,"pages":json_rows(db,PAGES,[space],100)?,
                "invites":if owner{json_rows(db,INVITES,[space],200)?}else{vec![]},
                "limits":{"pages":100,"members":100,"invites":200,"commentsPerPage":200,"history":30,"noteCharacters":100000,"artifactBytes":524288}}),
            )
        }
        "page" => {
            let page = key(&p["pageId"])?;
            let record = json_one(
                db,
                "SELECT iif(p.type='artifact',json_set(s,'$.artifact',json(p.artifact)),json_set(s,'$.body',p.body)) FROM (SELECT p.*,json_object('id',p.id,'title',p.title,'type',p.type,'revision',p.revision,'updatedAt',p.updated_at,'updatedBy',m.name) AS s FROM pages p JOIN members m ON m.id=p.updated_by WHERE p.space_id=? AND p.id=?) AS p",
                [space, page],
            )?;
            let comments = json_rows(
                db,
                "SELECT json_object('id',c.id,'text',c.text,'by',m.name,'createdAt',c.created_at,'resolved',json(iif(c.resolved,'true','false')),'canResolve',json(iif(c.by=? OR ?,'true','false'))) FROM comments c JOIN members m ON m.id=c.by WHERE c.page_id=? ORDER BY c.rowid",
                params![own, edit, page],
                200,
            )?;
            let history = json_rows(
                db,
                "SELECT json_object('revision',r.revision,'title',r.title,'by',m.name,'at',r.at) FROM revisions r JOIN members m ON m.id=r.by WHERE r.page_id=? ORDER BY r.revision DESC",
                [page],
                30,
            )?;
            let mut result = json!({"page":record,"comments":comments,"history":history,"historyLimit":30});
            if edit { result["canReadRevision"] = Value::Bool(true); }
            Ok(result)
        }
        "readRevision" => {
            if !edit { return Err(DENIED); }
            if p.as_object().is_none_or(|fields| fields.len() != 5) { return Err(INPUT); }
            let page = key(&p["pageId"])?;
            let head = p["expectedRevision"].as_u64().ok_or(INPUT)?;
            let prior = p["revision"].as_u64().ok_or(INPUT)?;
            if head > 9_007_199_254_740_991 || prior == 0 || prior >= head || head - prior >= 30 {
                return Err(INPUT);
            }
            page_revision(db, space, page, Some(&p["expectedRevision"]))?;
            // Distinguish a pruned revision from a present but unreadable or
            // invalid record, so the latter is not reported as normal absence.
            let exists: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM revisions WHERE page_id=? AND revision=?)",
                params![page, prior as i64], |row| row.get(0),
            )?;
            if !exists { return Err(NOT_FOUND); }
            super::super::notes::retained_revision(db, space, member, page, head, prior)
                .map_err(|_| STORE)
        }
        "savePage" => {
            if !edit {
                return Err(DENIED);
            }
            let title = text(&p["title"], 160, false)?;
            let kind = p["type"].as_str().ok_or(INPUT)?;
            let (body, artifact) = match kind {
                "note" => (
                    Some(
                        p.get("body")
                            .map(|v| text(v, 100000, true))
                            .transpose()?
                            .unwrap_or(""),
                    ),
                    None,
                ),
                "artifact" => (None, Some(artifact::normalize(&p["artifact"])?)),
                _ => return Err(INPUT),
            };
            let page = if let Some(existing) = p.get("pageId") {
                let pg = key(existing)?;
                writable_page_revision(db, space, pg, Some(&p["expectedRevision"]))?;
                db.execute("UPDATE pages SET title=?,type=?,body=?,artifact=?,revision=revision+1,updated_at=?,updated_by=? WHERE id=?",params![title,kind,body,artifact,at,own,pg])?;
                pg.to_string()
            } else {
                if p.get("expectedRevision").is_some() {
                    return Err(INPUT);
                }
                count_limit(
                    db,
                    "SELECT count(*) FROM pages WHERE space_id=?",
                    space,
                    100,
                )?;
                let pg = id()?;
                db.execute("INSERT INTO pages(id,space_id,title,type,body,artifact,revision,updated_at,updated_by) VALUES(?,?,?,?,?,?,1,?,?)",params![pg,space,title,kind,body,artifact,at,own])?;
                pg
            };
            save_revision(db, &page)?;
            Ok(json!({"pageId":page}))
        }
        "restorePage" => {
            if !edit {
                return Err(DENIED);
            }
            let page = key(&p["pageId"])?;
            writable_page_revision(db, space, page, Some(&p["expectedRevision"]))?;
            let prior = p["revision"]
                .as_f64()
                .filter(|v| v.fract() == 0.0 && *v >= 1.0 && *v <= 9007199254740991.0)
                .ok_or(INPUT)? as i64;
            let changed=db.execute("UPDATE pages SET (title,type,body,artifact)=(SELECT title,type,body,artifact FROM revisions WHERE page_id=?1 AND revision=?2),revision=revision+1,updated_at=?3,updated_by=?4 WHERE id=?1 AND EXISTS(SELECT 1 FROM revisions WHERE page_id=?1 AND revision=?2)",params![page,prior,at,own])?;
            if changed == 0 {
                return Err(NOT_FOUND);
            }
            save_revision(db, page)?;
            Ok(json!({"pageId":page}))
        }
        "comment" => {
            if !edit && role != "commenter" {
                return Err(DENIED);
            }
            let page = key(&p["pageId"])?;
            page_revision(db, space, page, None)?;
            let content = text(&p["text"], 4000, false)?;
            count_limit(
                db,
                "SELECT count(*) FROM comments WHERE page_id=?",
                page,
                200,
            )?;
            let comment = id()?;
            db.execute(
                "INSERT INTO comments(id,page_id,text,by,created_at) VALUES(?,?,?,?,?)",
                params![comment, page, content, own, at],
            )?;
            Ok(json!({"commentId":comment}))
        }
        "resolveComment" => {
            let page = key(&p["pageId"])?;
            page_revision(db, space, page, None)?;
            let comment = key(&p["commentId"])?;
            let resolved = p["resolved"].as_bool().ok_or(INPUT)?;
            let by: String = db
                .query_row(
                    "SELECT by FROM comments WHERE page_id=? AND id=?",
                    [page, comment],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or(NOT_FOUND)?;
            if by != own && !edit {
                return Err(DENIED);
            }
            db.execute(
                "UPDATE comments SET resolved=? WHERE id=?",
                params![resolved, comment],
            )?;
            Ok(json!({"ok":true}))
        }
        "invite" => {
            if !owner {
                return Err(DENIED);
            }
            let role = p["role"]
                .as_str()
                .filter(|v| matches!(*v, "viewer" | "editor" | "commenter"))
                .ok_or(INPUT)?;
            count_limit(
                db,
                "SELECT count(*) FROM invites WHERE space_id=?",
                space,
                200,
            )?;
            let invite = id()?;
            let secret = cred()?;
            let expiry: String = db.query_row(
                "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?,'+48 hours')",
                [at],
                |r| r.get(0),
            )?;
            db.execute("INSERT INTO invites(id,space_id,role,secret_hash,expires_at,created_at) VALUES(?,?,?,?,?,?)",params![invite,space,role,hash(&secret),expiry,at])?;
            Ok(json!({"id":invite,"secret":secret,"expiresAt":expiry}))
        }
        "revokeInvite" | "removeMember" => {
            if !owner {
                return Err(DENIED);
            }
            let n = if op == "revokeInvite" {
                db.execute("UPDATE invites SET revoked_at=COALESCE(revoked_at,?) WHERE space_id=? AND id=?",params![at,space,key(&p["inviteId"])?])?
            } else {
                let who = key(&p["memberId"])?;
                if who == own {
                    return Err(HubError(
                        400,
                        "OWNER_REQUIRED",
                        "The owner cannot remove their own membership.",
                    ));
                }
                db.execute("UPDATE members SET revoked_at=COALESCE(revoked_at,?) WHERE space_id=? AND id=?",params![at,space,who])?
            };
            if n == 0 {
                return Err(NOT_FOUND);
            }
            Ok(json!({"ok":true}))
        }
        _ => Err(HubError(
            400,
            "UNKNOWN_OPERATION",
            "Unknown Spaces operation.",
        )),
    }
}
