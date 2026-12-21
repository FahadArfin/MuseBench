// Local owner path. Read inside the same authenticated, digest-checked
// transaction as the reviewed page.
pub(super) fn revision_content(
    db: &Connection,
    state: &Value,
    revision: u64,
    current: bool,
) -> Result<Value, ProfileError> {
    let page = &state["page"];
    let space = state["snapshot"]["space"]["id"].as_str().ok_or(REJECT)?;
    let id = page["id"].as_str().ok_or(REJECT)?;
    let head = page["revision"].as_u64().ok_or(REJECT)?;
    if !matches!(state["snapshot"]["self"]["role"].as_str(), Some("owner"))
        || !(1..=MAX_REVISION).contains(&head)
        || revision == 0
        || revision > head
        || current != (revision == head)
    {
        return Err(REJECT);
    }
    let entry = state["history"].as_array().ok_or(REJECT)?.iter()
        .find(|row| row["revision"] == revision).ok_or(REJECT)?;
    let value = stored_version(db, space, id, revision, current)?;
    if entry["title"] != value["title"] || current && (page["type"] != value["type"]
        || page["title"] != value["title"] || page["body"] != value["body"])
    {
        return Err(REJECT);
    }
    Ok(value)
}

// The caller authenticates the member and checks the head in this transaction.
// Reading an earlier body requires the same role as restoring that revision.
pub(super) fn retained_revision(
    db: &Connection, space: &str, member: &Value, id: &str, head: u64, revision: u64,
) -> Result<Value, ProfileError> {
    if !matches!(member["role"].as_str(), Some("owner" | "editor"))
        || revision == 0 || revision >= head || head > MAX_REVISION || head - revision >= 30
    {
        return Err(REJECT);
    }
    let (by, at): (String, String) = db.query_row(
        "SELECT m.name, r.at FROM revisions r
         JOIN pages p ON p.id=r.page_id
         JOIN members m ON m.id=r.by AND m.space_id=p.space_id
         WHERE p.id=?1 AND p.space_id=?2 AND r.revision=?3 AND p.revision=?4
         AND length(CAST(m.name AS BLOB))<=400 AND length(CAST(r.at AS BLOB))<=64",
        params![id, space, revision as i64, head as i64], |row| Ok((row.get(0)?, row.get(1)?))
    ).map_err(invalid_sql)?;
    let prior = stored_version(db, space, id, revision, false)?;
    Ok(serde_json::json!({
        "spaceId": space, "self": member, "expectedRevision": head,
        "summary": {"revision":revision,"title":prior["title"],"by":by,"at":at},
        "prior": prior,
    }))
}

fn stored_version(
    db: &Connection, space: &str, id: &str, revision: u64, current: bool,
) -> Result<Value, ProfileError> {
    // Bound blobs in SQLite before copying them. Compare with the current
    // page itself, not a second copy of the history entry for its head.
    let query = if current {
        "SELECT title,type,body,artifact FROM pages
         WHERE id=?1 AND space_id=?2 AND revision=?3
         AND length(CAST(title AS BLOB))<=640 AND length(type)<=8
         AND coalesce(length(CAST(body AS BLOB)),0)<=400000
         AND coalesce(length(CAST(artifact AS BLOB)),0)<=524288"
    } else {
        "SELECT r.title,r.type,r.body,r.artifact FROM revisions r JOIN pages p ON p.id=r.page_id
         WHERE p.id=?1 AND p.space_id=?2 AND r.revision=?3
         AND length(CAST(r.title AS BLOB))<=640 AND length(r.type)<=8
         AND coalesce(length(CAST(r.body AS BLOB)),0)<=400000
         AND coalesce(length(CAST(r.artifact AS BLOB)),0)<=524288"
    };
    let (title, kind, body, artifact): (String, String, Option<String>, Option<String>) = db
        .query_row(query, params![id, space, revision as i64], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(invalid_sql)?;
    let mut value = serde_json::json!({
        "pageId": id, "revision": revision, "title": title, "type": kind,
    });
    text(&value["title"], 160, false)?;
    match (kind.as_str(), body, artifact) {
        ("note", body, None) => {
            value["body"] = Value::String(body.unwrap_or_default());
            text(&value["body"], 100_000, true)?;
        }
        ("artifact", None, Some(raw)) => {
            let artifact: Value = serde_json::from_str(&raw).map_err(|_| REJECT)?;
            value["artifact"] = listener::validated_artifact(&artifact)?;
        }
        _ => return Err(REJECT),
    }
    Ok(value)
}
