use rusqlite::types::ValueRef;

const CONTENT_ARCHIVE_BYTES: usize = 8 * 1024 * 1024;
const CONTENT_ARCHIVE_ROWS: usize = 10_000;

impl OrdinaryLocalSpaces {
    /// Archive only locally hosted rooms backed by a currently active owner credential.
    /// Return a deterministic content digest, safe review summary and human-readable JSON.
    pub fn archive_owned_content(
        &self,
        deadline: Instant,
    ) -> Result<(String, String, Vec<u8>), SpacesRequestError> {
        if self.fenced || self.pending_join.is_some() || Instant::now() >= deadline {
            return Err(SpacesRequestError::Rejected);
        }
        self.source.check().map_err(|_| SpacesRequestError::Rejected)?;
        let owner = self.source.owner.as_ref().ok_or(SpacesRequestError::Rejected)?;
        let captured = owner.with_connections(|_, plain| {
            let bad = ProfileError::InvalidRequest;
            let local = library::owned_memberships(plain).ok_or(bad)?;
            if local.is_empty() {
                return Ok(None);
            }
            let port = owner.configured_port()?.ok_or(bad)?;
            let origin = format!("http://127.0.0.1:{port}");
            let _config = owner.pin_hub_config(&origin)?.ok_or(bad)?;
            owner.with_hub_database(deadline, |db| {
                db.execute_batch("PRAGMA query_only=ON").map_err(|_| bad)?;
                let tx = db.transaction().map_err(|_| bad)?;
                let mut rooms = std::collections::BTreeSet::new();
                let mut qualified_memberships = 0usize;
                for membership in local.iter().filter(|row| row.origin == origin) {
                    let owned: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM members m JOIN spaces s ON s.id=m.space_id
                         WHERE m.space_id=?1 AND m.token_hash=?2 AND m.role='owner' AND m.revoked_at IS NULL)",
                        rusqlite::params![membership.space, membership.token_hash.as_str()],
                        |row| row.get(0),
                    ).map_err(|_| bad)?;
                    if owned {
                        qualified_memberships += 1;
                        rooms.insert(membership.space.as_str());
                    }
                }
                if rooms.is_empty() {
                    return Ok(None);
                }
                let mut totals = ArchiveBudget::default();
                let mut archived = Vec::new();
                for room in rooms {
                    let mut header = archive_rows(&tx, room,
                        "SELECT id AS id,name AS name,description AS description,created_at AS createdAt
                         FROM spaces WHERE id=?1", &mut totals, deadline)?;
                    if header.len() != 1 {
                        return Err(bad);
                    }
                    // Version 2 preserves insertion order. The native page
                    // list uses rowid to break equal updatedAt timestamps, and
                    // discussion order is itself defined by comment rowid.
                    let pages = archive_rows(&tx, room,
                        "SELECT p.id AS id,p.title AS title,p.type AS type,p.body AS body,
                         p.artifact AS artifact,p.revision AS revision,p.updated_at AS updatedAt,
                         m.name AS author FROM pages p LEFT JOIN members m ON m.id=p.updated_by AND m.space_id=p.space_id
                         WHERE p.space_id=?1 ORDER BY p.rowid", &mut totals, deadline)?;
                    let revisions = archive_rows(&tx, room,
                        "SELECT r.page_id AS pageId,r.revision AS revision,r.title AS title,r.type AS type,
                         r.body AS body,r.artifact AS artifact,r.at AS at,m.name AS author
                         FROM revisions r JOIN pages p ON p.id=r.page_id
                         LEFT JOIN members m ON m.id=r.by AND m.space_id=p.space_id
                         WHERE p.space_id=?1 ORDER BY r.page_id,r.revision", &mut totals, deadline)?;
                    let comments = archive_rows(&tx, room,
                        "SELECT c.id AS id,c.page_id AS pageId,c.text AS text,c.created_at AS createdAt,
                         c.resolved AS resolved,m.name AS author FROM comments c JOIN pages p ON p.id=c.page_id
                         LEFT JOIN members m ON m.id=c.by AND m.space_id=p.space_id
                         WHERE p.space_id=?1 ORDER BY c.rowid", &mut totals, deadline)?;
                    totals.pages += pages.len();
                    totals.revisions += revisions.len();
                    totals.comments += comments.len();
                    archived.push(json!({
                        "room": header.remove(0), "pages": pages,
                        "revisions": revisions, "comments": comments
                    }));
                }
                let summary = format!(
                    "{} locally owned rooms, {} pages, {} retained revisions, {} comments. {} saved local connections did not qualify for this host and active owner grant; {} additional qualifying connections referred to a room already counted. Rows rejected by archive validation stop the archive rather than being skipped. Includes saved page content, shared artifacts and historical author names. Remote rooms, member identifiers, connection credentials, invitations, provider jobs and sharing authority are excluded.",
                    archived.len(), totals.pages, totals.revisions, totals.comments,
                    qualification_counts(local.len(), qualified_memberships, archived.len()).0,
                    qualification_counts(local.len(), qualified_memberships, archived.len()).1
                );
                let mut output = ArchiveWriter::default();
                serde_json::to_writer_pretty(&mut output, &json!({
                    "format": "musebench-spaces-content-archive",
                    "version": 2,
                    "purpose": "Read-only archival copy of locally owned content. Establishes no membership or sharing authority.",
                    "rooms": archived
                })).map_err(|_| bad)?;
                let bytes = output.bytes;
                // Refuse an archive the native importer cannot restore. This
                // validates linkage without altering or repairing source rows.
                super::content_import::validate_export(&bytes, deadline).map_err(|_| bad)?;
                if Instant::now() >= deadline {
                    return Err(bad);
                }
                tx.commit().map_err(|_| bad)?;
                let digest = format!("{:x}", Sha256::digest(&bytes));
                Ok(Some((digest, summary, bytes)))
            })
        }).map_err(|_| SpacesRequestError::Rejected)?;
        self.source.check().map_err(|_| SpacesRequestError::Stale)?;
        if Instant::now() >= deadline {
            return Err(SpacesRequestError::Rejected);
        }
        captured.ok_or(SpacesRequestError::Rejected)
    }

    /// Re-capture reviewed content behind the owner lock, then write to the held
    /// new-file grant and verify the bytes. No source data is changed.
    pub fn write_owned_content_archive(
        &self,
        expected_digest: &str,
        expected_summary: &str,
        expected_bytes: usize,
        output: &mut File,
        current: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<usize, SpacesRequestError> {
        use std::io::{Read, Seek, SeekFrom, Write};
        let rejected = SpacesRequestError::Rejected;
        if !current() {
            return Err(SpacesRequestError::Stale);
        }
        let (digest, summary, bytes) = self.archive_owned_content(deadline)?;
        if digest != expected_digest || summary != expected_summary || bytes.len() != expected_bytes {
            return Err(SpacesRequestError::Stale);
        }
        let identity = file_identity(output).map_err(|_| SpacesRequestError::Rejected)?;
        check_regular(output, identity).map_err(|_| SpacesRequestError::Rejected)?;
        let path = normalized_path(output, 0).map_err(|_| SpacesRequestError::Rejected)?;
        if !std::path::Path::new(&path).extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            || output.metadata().map_err(|_| SpacesRequestError::Rejected)?.len() != 0
        {
            return Err(rejected);
        }
        output.seek(SeekFrom::Start(0)).map_err(|_| SpacesRequestError::Rejected)?;
        self.source.check().map_err(|_| SpacesRequestError::Stale)?;
        if !current() || Instant::now() >= deadline {
            return Err(SpacesRequestError::Stale);
        }
        output.write_all(&bytes).and_then(|_| output.sync_all())
            .map_err(|_| SpacesRequestError::UnknownOutcome)?;
        output.seek(SeekFrom::Start(0)).map_err(|_| SpacesRequestError::UnknownOutcome)?;
        let mut observed = Vec::with_capacity(bytes.len() + 1);
        (&mut *output).take(bytes.len() as u64 + 1).read_to_end(&mut observed)
            .map_err(|_| SpacesRequestError::UnknownOutcome)?;
        check_regular(output, identity).map_err(|_| SpacesRequestError::UnknownOutcome)?;
        if observed != bytes || !current() || self.source.check().is_err() || Instant::now() >= deadline {
            return Err(SpacesRequestError::UnknownOutcome);
        }
        Ok(bytes.len())
    }
}

#[derive(Default)]
struct ArchiveWriter {
    bytes: Vec<u8>,
}
impl std::io::Write for ArchiveWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if data.len() > CONTENT_ARCHIVE_BYTES.saturating_sub(self.bytes.len()) {
            return Err(std::io::Error::other("Spaces content archive size limit exceeded"));
        }
        self.bytes.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct ArchiveBudget {
    rows: usize,
    bytes: usize,
    pages: usize,
    revisions: usize,
    comments: usize,
}

// All projections above deliberately enumerate content columns. In particular,
// historical attribution uses display names only, with no member identifiers.
fn archive_rows(
    db: &rusqlite::Connection,
    room: &str,
    sql: &str,
    budget: &mut ArchiveBudget,
    deadline: Instant,
) -> Result<Vec<Value>, ProfileError> {
    let bad = ProfileError::InvalidRequest;
    let mut statement = db.prepare(sql).map_err(|_| bad)?;
    let names = statement.column_names().into_iter().map(str::to_owned).collect::<Vec<_>>();
    // Preflight the exact projection without ordering or materializing its payload.
    // Reject a large field or an aggregate over the remaining budget before a
    // sort can allocate rows or Rust can copy text out of SQLite.
    // Both the statements and their column aliases are fixed by this module.
    let unordered = sql.split_once(" ORDER BY ").map_or(sql, |(query, _)| query);
    let cell_sizes = names.iter().map(|name| format!(
        r#"coalesce(length(CAST("{name}" AS BLOB)),0)"#
    )).collect::<Vec<_>>();
    let row_size = cell_sizes.join("+");
    let largest_cell = format!("max({})", cell_sizes.join(","));
    let preflight = format!(
        "SELECT COUNT(*),coalesce(SUM({row_size}),0),coalesce(MAX({largest_cell}),0) FROM ({unordered})"
    );
    let (count, raw_bytes, largest): (i64, i64, i64) = db.query_row(
        &preflight, [room], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?))
    ).map_err(|_| bad)?;
    if count < 0 || raw_bytes < 0 || largest < 0
        || count as u64 > CONTENT_ARCHIVE_ROWS.saturating_sub(budget.rows) as u64
        || raw_bytes as u64 > CONTENT_ARCHIVE_BYTES.saturating_sub(budget.bytes) as u64
        || largest > 524288 || Instant::now() >= deadline
    {
        return Err(bad);
    }
    let mut cursor = statement.query([room]).map_err(|_| bad)?;
    let mut records = Vec::new();
    while let Some(row) = cursor.next().map_err(|_| bad)? {
        budget.rows += 1;
        if budget.rows > CONTENT_ARCHIVE_ROWS || Instant::now() >= deadline {
            return Err(bad);
        }
        let mut record = serde_json::Map::new();
        for (i, name) in names.iter().enumerate() {
            let value = match row.get_ref(i).map_err(|_| bad)? {
                ValueRef::Null if matches!(name.as_str(), "body" | "artifact") => Value::Null,
                ValueRef::Integer(n) if name == "resolved" && matches!(n, 0 | 1) => Value::Bool(n == 1),
                ValueRef::Integer(n) if name == "revision" && (1..=9_007_199_254_740_991).contains(&n) => json!(n),
                ValueRef::Text(raw) if raw.len() <= 524288 => {
                    let text = std::str::from_utf8(raw).map_err(|_| bad)?;
                    match name.as_str() {
                        "id" | "pageId" if !library::uuid(text) => return Err(bad),
                        "artifact" => {
                            let artifact = musebench_core::work::source_transfer::parse_unique_json(raw).ok_or(bad)?;
                            let normalized = listener::validated_artifact(&artifact)?;
                            if normalized != artifact { return Err(bad); }
                            record.insert(name.clone(), normalized);
                            continue;
                        }
                        "type" if !matches!(text, "note" | "artifact") => return Err(bad),
                        "body" if raw.len() > 400000 => return Err(bad),
                        "author" if text.encode_utf16().count() > 100 => return Err(bad),
                        "revision" | "resolved" => return Err(bad),
                        _ => {}
                    }
                    Value::String(text.to_owned())
                }
                _ => return Err(bad),
            };
            record.insert(name.clone(), value);
        }
        if let Some(kind) = record.get("type").and_then(Value::as_str) {
            match kind {
                "note" if record["artifact"].is_null() => {},
                "artifact" if record["body"].is_null() && record["artifact"].is_object() => {},
                _ => return Err(bad),
            }
        }
        let value = Value::Object(record);
        budget.bytes = budget.bytes.checked_add(serde_json::to_vec(&value).map_err(|_| bad)?.len()).ok_or(bad)?;
        if budget.bytes > CONTENT_ARCHIVE_BYTES {
            return Err(bad);
        }
        records.push(value);
    }
    Ok(records)
}

fn qualification_counts(connections: usize, qualified: usize, rooms: usize) -> (usize, usize) {
    (connections.saturating_sub(qualified), qualified.saturating_sub(rooms))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn archive_counts_distinguish_unqualified_connections_and_duplicate_rooms() {
    assert_eq!(qualification_counts(5, 3, 2), (2, 1));
    assert_eq!(qualification_counts(2, 2, 2), (0, 0));
}
