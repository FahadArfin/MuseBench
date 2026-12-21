use super::{content_import::ArchiveRoom, *};
use rusqlite::{params, Connection};
use std::{collections::BTreeMap, time::Instant};
use zeroize::Zeroizing;

const BAD: ProfileError = ProfileError::InvalidRequest;

// Historical authors satisfy the original schema's foreign keys. Placeholders
// are revoked at insertion and have no issued token or saved connection.
fn historical_author(
    db: &Connection,
    room: &str,
    now: &str,
    authors: &mut BTreeMap<String, String>,
    name: &str,
) -> Result<String, ProfileError> {
    if let Some(id) = authors.get(name) { return Ok(id.clone()); }
    let id = notes::id()?;
    let mut random = Zeroizing::new([0u8; 32]);
    getrandom::fill(random.as_mut()).map_err(|_| BAD)?;
    let hash = format!("{:x}", Sha256::digest(&*random));
    db.execute(
        "INSERT INTO members(id,space_id,name,role,token_hash,joined_at,revoked_at)
         VALUES(?,?,?,'viewer',?,?,?)",
        params![id, room, name, hash, now, now],
    ).map_err(|_| BAD)?;
    authors.insert(name.to_owned(), id.clone());
    Ok(id)
}

fn artifact_json(value: &Option<serde_json::Value>) -> Result<Option<String>, ProfileError> {
    value.as_ref().map(serde_json::to_string).transpose().map_err(|_| BAD)
}

/// Room, local owner and all archived content are inserted in one immediate
/// transaction, under the protected creation intent and destination review.
pub(super) fn insert_content(
    db: &Connection,
    room: &str,
    now: &str,
    content: &ArchiveRoom,
    deadline: Instant,
) -> Result<(), ProfileError> {
    let mut authors = BTreeMap::new();
    let mut pages = BTreeMap::new();
    for page in &content.pages {
        if Instant::now() >= deadline { return Err(BAD); }
        let id = notes::id()?;
        let author = historical_author(db, room, now, &mut authors, &page.author)?;
        let artifact = artifact_json(&page.artifact)?;
        let revision = i64::try_from(page.revision).map_err(|_| BAD)?;
        db.execute(
            "INSERT INTO pages(id,space_id,title,type,body,artifact,revision,updated_at,updated_by)
             VALUES(?,?,?,?,?,?,?,?,?)",
            params![id, room, page.title, page.kind, page.body, artifact, revision, page.updated_at, author],
        ).map_err(|_| BAD)?;
        if pages.insert(page.id.as_str(), id).is_some() { return Err(BAD); }
    }
    for rev in &content.revisions {
        if Instant::now() >= deadline { return Err(BAD); }
        let id = pages.get(rev.page_id.as_str()).ok_or(BAD)?;
        let author = historical_author(db, room, now, &mut authors, &rev.author)?;
        let artifact = artifact_json(&rev.artifact)?;
        let revision = i64::try_from(rev.revision).map_err(|_| BAD)?;
        db.execute(
            "INSERT INTO revisions(page_id,revision,title,type,body,artifact,by,at)
             VALUES(?,?,?,?,?,?,?,?)",
            params![id, revision, rev.title, rev.kind, rev.body, artifact, author, rev.at],
        ).map_err(|_| BAD)?;
    }
    // Version 2 arrays retain the source rowid ordering, including equal
    // timestamps and clock corrections. Version 1 archives sorted by random
    // IDs and cannot recover that order; keep their previous chronological
    // reconstruction for backward compatibility.
    let mut comments: Vec<_> = content.comments.iter().collect();
    if !content.preserve_order {
        comments.sort_by(|a,b| (&a.created_at,&a.id).cmp(&(&b.created_at,&b.id)));
    }
    for comment in comments {
        if Instant::now() >= deadline { return Err(BAD); }
        let page = pages.get(comment.page_id.as_str()).ok_or(BAD)?;
        let author = historical_author(db, room, now, &mut authors, &comment.author)?;
        db.execute(
            "INSERT INTO comments(id,page_id,text,by,created_at,resolved)
             VALUES(?,?,?,?,?,?)",
            params![notes::id()?, page, comment.text, author, comment.created_at, comment.resolved],
        ).map_err(|_| BAD)?;
    }
    Ok(())
}
