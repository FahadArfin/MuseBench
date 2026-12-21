use super::{library, *};
use rusqlite::{params, Connection, OpenFlags, Row};
use serde_json::{json, Value};
use std::time::Instant;

pub(super) const TABLES: &[(&str, &str)] = &[
    (
        "spaces",
        "CREATE TABLE spaces(id TEXT PRIMARY KEY,name TEXT NOT NULL,description TEXT NOT NULL,created_at TEXT NOT NULL)",
    ),
    (
        "members",
        "CREATE TABLE members(id TEXT PRIMARY KEY,space_id TEXT NOT NULL REFERENCES spaces(id),name TEXT NOT NULL,role TEXT NOT NULL CHECK(role IN ('owner','editor','commenter','viewer')),token_hash TEXT NOT NULL UNIQUE,joined_at TEXT NOT NULL,revoked_at TEXT)",
    ),
    (
        "pages",
        "CREATE TABLE pages(id TEXT PRIMARY KEY,space_id TEXT NOT NULL REFERENCES spaces(id),title TEXT NOT NULL,type TEXT NOT NULL CHECK(type IN ('note','artifact')),body TEXT,artifact TEXT,revision INTEGER NOT NULL,updated_at TEXT NOT NULL,updated_by TEXT NOT NULL REFERENCES members(id))",
    ),
    (
        "invites",
        "CREATE TABLE invites(id TEXT PRIMARY KEY,space_id TEXT NOT NULL REFERENCES spaces(id),role TEXT NOT NULL CHECK(role IN ('editor','commenter','viewer')),secret_hash TEXT NOT NULL UNIQUE,expires_at TEXT NOT NULL,created_at TEXT NOT NULL,used_at TEXT,revoked_at TEXT)",
    ),
    (
        "revisions",
        "CREATE TABLE revisions(page_id TEXT NOT NULL REFERENCES pages(id),revision INTEGER NOT NULL,title TEXT NOT NULL,type TEXT NOT NULL,body TEXT,artifact TEXT,by TEXT NOT NULL REFERENCES members(id),at TEXT NOT NULL,PRIMARY KEY(page_id,revision))",
    ),
    (
        "comments",
        "CREATE TABLE comments(id TEXT PRIMARY KEY,page_id TEXT NOT NULL REFERENCES pages(id),text TEXT NOT NULL,by TEXT NOT NULL REFERENCES members(id),created_at TEXT NOT NULL,resolved INTEGER NOT NULL DEFAULT 0)",
    ),
];

fn text<'a>(row: &'a Row<'_>, column: usize, maximum: usize, empty: bool) -> Option<&'a str> {
    let s = row.get_ref(column).ok()?.as_str().ok()?;
    (s.len() <= maximum * 4
        && s.encode_utf16().count() <= maximum
        && (empty
            || !s
                .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
                .is_empty()))
    .then_some(s)
}
fn id<'a>(row: &'a Row<'_>, column: usize) -> Option<&'a str> {
    text(row, column, 36, false).filter(|s| library::uuid(s))
}
fn date<'a>(row: &'a Row<'_>, column: usize) -> &'a str {
    text(row, column, 39, true).unwrap_or("")
}
fn member(row: &Row<'_>) -> Option<Value> {
    let role = text(row, 2, 9, false)?;
    if !matches!(role, "owner" | "editor" | "commenter" | "viewer") {
        return None;
    }
    Some(json!({"id":id(row,0)?,"name":text(row,1,100,false)?,"role":role,"joinedAt":date(row,3)}))
}

/// Project the same authenticated "read" as the local hub and client. Opening
/// a different saved connection and snapshots with legacy schemas stay on the hub.
pub(super) fn snapshot(db: &Connection, space_id: &str, token_hash: &str) -> Option<Value> {
    for &(name, ddl) in TABLES {
        let sql: String = db
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name=?",
                [name],
                |r| r.get(0),
            )
            .ok()?;
        if sql != ddl {
            return None;
        }
    }
    let self_member=db.query_row("SELECT id,name,role,joined_at FROM members WHERE space_id=? AND token_hash=? AND revoked_at IS NULL",
        params![space_id,token_hash],|r|Ok(member(r))).ok()??;
    if self_member["role"] != "owner" {
        return None;
    }
    let space=db.query_row("SELECT id,name,description,created_at FROM spaces WHERE id=?",[space_id],|r| {
        Ok((||Some(json!({"id":id(r,0)?,"name":text(r,1,100,false)?,"description":text(r,2,2000,true)?,"createdAt":date(r,3)})))())
    }).ok()??;
    // The client validates every active member and invite before publishing the
    // smaller desktop projection, even though neither list is shown here.
    let mut members=db.prepare("SELECT id,name,role,joined_at FROM members WHERE space_id=? AND revoked_at IS NULL LIMIT 101").ok()?;
    let mut rows = members.query([space_id]).ok()?;
    let mut count = 0;
    while let Some(row) = rows.next().ok()? {
        count += 1;
        if count > 100 || member(row).is_none() {
            return None;
        }
    }
    let mut invites = db
        .prepare("SELECT id,role FROM invites WHERE space_id=? LIMIT 201")
        .ok()?;
    let mut rows = invites.query([space_id]).ok()?;
    let mut count = 0;
    while let Some(row) = rows.next().ok()? {
        count += 1;
        if count > 200
            || id(row, 0).is_none()
            || !matches!(text(row, 1, 9, false)?, "viewer" | "commenter" | "editor")
        {
            return None;
        }
    }
    let mut list=db.prepare("SELECT p.id,p.title,p.type,p.revision,p.updated_at,m.name FROM pages p JOIN members m ON m.id=p.updated_by WHERE p.space_id=? ORDER BY p.updated_at DESC,p.rowid DESC LIMIT 101").ok()?;
    let mut rows = list.query([space_id]).ok()?;
    let mut pages = Vec::new();
    while let Some(row) = rows.next().ok()? {
        let kind = text(row, 2, 8, false)?;
        let revision = row.get::<_, i64>(3).ok()?;
        if pages.len() >= 100
            || !matches!(kind, "note" | "artifact")
            || !(1..=9_007_199_254_740_991).contains(&revision)
        {
            return None;
        }
        pages.push(json!({"id":id(row,0)?,"title":text(row,1,160,false)?,"type":kind,"revision":revision,"updatedAt":date(row,4),"updatedBy":text(row,5,100,true)?}));
    }
    Some(json!({"space":space,"self":self_member,"pages":pages}))
}

pub(super) struct PinnedView {
    pub(super) digest: String,
    pub(super) state: Value,
    _config: File,
    _database: File,
}

impl OrdinarySpacesOwner {
    pub(super) fn pin_hub_config(&self, origin: &str) -> Result<Option<File>, ProfileError> {
        let config =
            match nt_open_shared(Some(&self.directory.file), "hub.json", false, true, Some(1)) {
                Ok(file) => file,
                Err(ProfileError::MissingEntry) => return Ok(None),
                Err(e) => return Err(e),
            };
        check_regular(&config, file_identity(&config)?)?;
        let bytes = bounded_bytes(&config)?;
        if bytes.len() > 1000 {
            return Ok(None);
        }
        #[derive(serde::Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Config {
            port: u16,
        }
        let Ok(config_value) = serde_json::from_slice::<Config>(&bytes) else {
            return Ok(None);
        };
        if config_value.port == 0 || origin != format!("http://127.0.0.1:{}", config_value.port) {
            return Ok(None);
        }
        Ok(Some(config))
    }
    #[cfg(test)]
    pub(crate) fn cold_snapshot(
        &self,
        expected: &str,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        Ok(self
            .cold_view(expected, None, 0, 1, deadline)?
            .map(|(_, state)| state))
    }
    pub(crate) fn cold_view(
        &self,
        expected: &str,
        page: Option<&str>,
        offset: usize,
        serial: u64,
        deadline: Instant,
    ) -> Result<Option<(String, Value)>, ProfileError> {
        if offset % 5 != 0
            || offset >= 200
            || page.is_some_and(|id| !library::uuid(id))
            || page.is_none() && offset != 0
        {
            return Ok(None);
        }
        self.with_connections(|digest, plain| {
            if expected != digest {
                return Ok(None);
            }
            let Some((state, Some(auth))) = library::project_membership(plain, true) else {
                return Ok(None);
            };
            Ok(self.pin_view(state, &auth, page, offset, serial, deadline)?
                .map(|held| (held.digest, held.state)))
        })
    }
    pub(super) fn pin_view(
        &self, state: Value, auth: &library::LocalMembership, page: Option<&str>,
        offset: usize, serial: u64, deadline: Instant,
    ) -> Result<Option<PinnedView>, ProfileError> {
        let Some(config) = self.pin_hub_config(&auth.origin)? else {
            return Ok(None);
        };

        let file =
            match nt_open_shared(Some(&self.hub.file), "spaces.sqlite", false, true, Some(1)) {
                Ok(file) => file,
                Err(ProfileError::MissingEntry) => return Ok(None),
                Err(_) => return Ok(None),
            };
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        let size = file
            .metadata()
            .map_err(|_| ProfileError::IdentityChanged)?
            .len();
        if size > 64 * 1024 * 1024 {
            return Ok(None);
        }
        // Only a closed, checkpointed database may be read as immutable.
        // The retained read handle denies writers and replacement throughout.
        let checkpointed = || -> Result<bool, ProfileError> {
            for leaf in [
                "spaces.sqlite-wal",
                "spaces.sqlite-shm",
                "spaces.sqlite-journal",
            ] {
                match open_relative(&self.hub.file, leaf, false, true) {
                    Err(ProfileError::MissingEntry) => (),
                    Ok(_) => return Ok(false),
                    Err(e) => return Err(e),
                }
            }
            Ok(true)
        };
        if !checkpointed()? {
            return Ok(None);
        }
        let path = normalized_path(&file, 0)?;
        let mut uri =
            url::Url::from_file_path(path).map_err(|_| ProfileError::IdentityChanged)?;
        uri.set_query(Some("immutable=1&mode=ro"));
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI;
        let Ok(mut db) = Connection::open_with_flags(uri.as_str(), flags) else {
            return Ok(None);
        };
        if db.progress_handler(2000, Some(move || Instant::now() >= deadline)).is_err() {
            return Ok(None);
        }
        if db
            .execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; BEGIN")
            .is_err()
        {
            return Ok(None);
        }
        let result = project_view(&db, state, auth, page, offset, serial);
        db.close().map_err(|_| ProfileError::IdentityChanged)?;
        check_regular(
            &open_relative(&self.hub.file, "spaces.sqlite", false, true)?,
            identity,
        )?;
        if !checkpointed()? {
            return Ok(None);
        }
        let Some(state) = result else {
            return Ok(None);
        };
        // Bind even unprojected historical bodies, comments and authority to
        // the reviewed file. The main handle still denies writes/replacement.
        let Some(digest) = database_digest(&file, size, deadline)? else {
            return Ok(None);
        };
        if !checkpointed()? {
            return Ok(None);
        }
        Ok(Some(PinnedView { digest, state, _config: config, _database: file }))
    }
}

pub(super) fn database_digest(
    file: &File,
    size: u64,
    deadline: Instant,
) -> Result<Option<String>, ProfileError> {
    if size == 0 || size > 64 * 1024 * 1024 {
        return Ok(None);
    }
    let mut hash = Sha256::new();
    let mut start = 0u64;
    let mut block = zeroize::Zeroizing::new(vec![0u8; 64 * 1024]);
    while start < size {
        if Instant::now() >= deadline {
            return Ok(None);
        }
        let amount = (size - start).min(block.len() as u64) as usize;
        let count = file
            .seek_read(&mut block[..amount], start)
            .map_err(|_| ProfileError::IdentityChanged)?;
        if count == 0 {
            return Err(ProfileError::IdentityChanged);
        }
        hash.update(&block[..count]);
        start += count as u64;
    }
    Ok(Some(format!("{:x}", hash.finalize())))
}

pub(super) fn project_view(
    db: &Connection,
    mut state: Value,
    auth: &library::LocalMembership,
    page: Option<&str>,
    offset: usize,
    serial: u64,
) -> Option<Value> {
    let index = snapshot(db, &auth.space, &auth.token_hash)?;
    if let Some(id) = page {
        fill_page(db, &mut state, &index, id, offset)?;
    }
    let active = state["activeId"].clone();
    if let Some(entry) = state["spaces"]
        .as_array_mut()?
        .iter_mut()
        .find(|v| v["id"] == active)
    {
        entry["name"] = index["space"]["name"].clone();
    }
    state["snapshot"] = index;
    state["serial"] = json!(serial);
    Some(state)
}

fn fill_page(
    db: &Connection,
    state: &mut Value,
    index: &Value,
    page_id: &str,
    offset: usize,
) -> Option<()> {
    let mut page = index["pages"]
        .as_array()?
        .iter()
        .find(|p| p["id"] == page_id)?
        .clone();
    let space = index["space"]["id"].as_str()?;
    // Work content is only returned by the separately reviewed readArtifact
    // request. The current page still owns its conversation and revision list.
    if page["type"] == "note" {
        let body = db
            .query_row(
                "SELECT coalesce(body,'') FROM pages WHERE id=? AND space_id=? AND type='note'",
                params![page_id, space],
                |row| Ok(text(row, 0, 100_000, true).map(str::to_owned)),
            )
            .ok()??;
        page["body"] = json!(body);
    }
    let mut history = Vec::new();
    let mut statement=db.prepare("SELECT r.revision,r.title,r.at,m.name FROM revisions r JOIN members m ON m.id=r.by WHERE r.page_id=? ORDER BY r.revision DESC LIMIT 31").ok()?;
    let mut rows = statement.query([page_id]).ok()?;
    while let Some(row) = rows.next().ok()? {
        let revision = row.get::<_, i64>(0).ok()?;
        if history.len() >= 30 || !(1..=9_007_199_254_740_991).contains(&revision) {
            return None;
        }
        history.push(json!({"revision":revision,"title":text(row,1,160,false)?,"at":date(row,2),"by":text(row,3,100,false)?}));
    }
    let mut total = 0usize;
    let mut items = Vec::new();
    let mut statement=db.prepare("SELECT c.id,c.text,m.name,c.created_at,c.resolved FROM comments c JOIN members m ON m.id=c.by WHERE c.page_id=? ORDER BY c.rowid LIMIT 201").ok()?;
    let mut rows = statement.query([page_id]).ok()?;
    while let Some(row) = rows.next().ok()? {
        if total >= 200 {
            return None;
        }
        let comment_id = id(row, 0)?;
        let value = text(row, 1, 4000, false)?;
        let by = text(row, 2, 100, false)?;
        let resolved = row.get::<_, i64>(4).ok()? != 0;
        if (offset..offset + 5).contains(&total) {
            items.push(json!({"id":comment_id,"text":value,"by":by,"createdAt":date(row,3),"resolved":resolved,"canResolve":true}));
        }
        total += 1;
    }
    if offset > 0 && offset >= total {
        return None;
    }
    state["page"] = page;
    state["history"] = json!(history);
    state["discussion"] = json!({"total":total,"offset":offset,"items":items});
    Some(())
}
