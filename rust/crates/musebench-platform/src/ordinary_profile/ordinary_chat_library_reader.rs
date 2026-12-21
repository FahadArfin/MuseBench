// Read-only saved chat inspection. Deliberately separate from valid_member:
// an archived row must never qualify for reply, fork, preview or session tools.
use super::*;

#[derive(serde::Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Relation {
    kind: String,
    context: String,
    parent_task_id: String,
    parent_title: String,
    message_id: Option<String>,
    created_at: String,
}

struct Node {
    id: String,
    title: String,
    updated: String,
    archived: bool,
    pinned: bool,
    link: Option<Relation>,
    broken: bool,
}

fn label(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && !text.contains('\0') && text.encode_utf16().count() <= max
}

fn parse_relation(raw: Option<&str>, id: &str, valid_date: bool) -> Option<Relation> {
    let link: Relation = serde_json::from_str(raw?).ok()?;
    (valid_date && label(&link.created_at, 80) && label(&link.parent_task_id, 200)
        && link.parent_task_id != id && label(&link.parent_title, 100)
        && link.message_id.as_deref().is_none_or(|s| label(s, 200))
        && matches!((link.kind.as_str(), link.context.as_str()),
            ("side", "fresh") | ("fork", "native" | "retained"))).then_some(link)
}

impl Node {
    fn row(&self, project: &str, name: &str) -> Value {
        json!({"id":self.id,"projectId":project,"projectName":name,"title":self.title,
            "updatedAt":self.updated,"pinned":self.pinned,"archived":self.archived,"snippet":""})
    }
}

fn members(
    db: &Connection, project: &str, deadline: Instant,
) -> Result<BTreeMap<String, Node>, ReadError> {
    // Validate each projected link against both the app index and the task.
    // Do not follow a title, cross-project reference, or unregistered task.
    let mut statement = db.prepare(
        "SELECT t.id, json_extract(t.json,'$.title'),json_extract(t.json,'$.updatedAt'),
            coalesce(json_extract(t.json,'$.archived'),0),coalesce(json_extract(t.json,'$.pinned'),0),
            CASE WHEN json_type(t.json,'$.chatRelation')='object'
                 AND length(CAST(json_extract(t.json,'$.chatRelation') AS BLOB))<=8192
                 THEN json_extract(t.json,'$.chatRelation') END,
            julianday(json_extract(t.json,'$.chatRelation.createdAt')) IS NOT NULL,
            json_type(t.json,'$.chatRelation') IS NOT NULL AND json_type(t.json,'$.chatRelation')!='null',
            json_extract(t.json,'$.chatRelation') IS json_extract(s.value,'$.chatRelation')
         FROM app a,json_each(a.json,'$.tasks') s JOIN tasks t ON t.id=json_extract(s.value,'$.id')
         WHERE a.id=1 AND length(CAST(a.json AS BLOB))<=16777216 AND length(CAST(t.json AS BLOB))<=16777216
           AND t.id=json_extract(t.json,'$.id') AND json_extract(t.json,'$.projectId')=?1
           AND json_extract(s.value,'$.projectId')=?1
           AND json_extract(t.json,'$.title')=json_extract(s.value,'$.title')
           AND json_extract(t.json,'$.updatedAt')=json_extract(s.value,'$.updatedAt')
           AND coalesce(json_extract(t.json,'$.archived'),0)=coalesce(json_extract(s.value,'$.archived'),0)
           AND coalesce(json_extract(t.json,'$.pinned'),0)=coalesce(json_extract(s.value,'$.pinned'),0)
         LIMIT 25001")?;
    let mut rows = statement.query([project])?;
    let mut nodes = BTreeMap::new();
    let mut budget = SearchBudget { rows: 25_000, bytes: 24 * 1024 * 1024, output: 0, deadline };
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let title: String = row.get(1)?;
        let updated: String = row.get(2)?;
        let raw: Option<String> = row.get(5)?;
        budget.consume(id.len() + title.len() + updated.len() + raw.as_ref().map_or(0, String::len))?;
        if !label(&id, 200) || title.len() > 4096 || title.contains('\0') || !label(&updated, 128) {
            return Err(ReadError::Compatibility);
        }
        let link = parse_relation(raw.as_deref(), &id, row.get::<_, bool>(6)? && row.get::<_, bool>(8)?);
        let broken = row.get::<_, bool>(7)? && link.is_none();
        let node = Node { id: id.clone(), title, updated, archived: row.get(3)?, pinned: row.get(4)?, link, broken };
        if nodes.insert(id, node).is_some() { return Err(ReadError::Stale); }
    }
    Ok(nodes)
}

fn anchor_revision(
    db: &Connection, task: &str, message: &str,
) -> Result<Option<String>, ReadError> {
    let mut stmt = db.prepare(&format!(
        "SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=?1 AND message_id=?2 AND role!='system'"
    ))?;
    let mut rows = stmt.query(params![task, message])?;
    let Some(row) = rows.next()? else { return Ok(None); };
    let mut capacity = 5 * 1024 * 1024;
    Ok(stored_message_for_history(row, &mut capacity, false).ok().map(|m| m.revision))
}

fn links(
    db: &Connection, project: &str, name: &str, current: &Node, nodes: &BTreeMap<String, Node>,
    deadline: Instant,
) -> Result<(Vec<Value>, bool, bool), ReadError> {
    let mut output = Vec::new();
    let mut incomplete = false;
    let mut broken = current.broken;
    if let Some(relation) = &current.link {
        if let Some(parent) = nodes.get(&relation.parent_task_id) {
            let mut row = parent.row(project, name);
            let mut missing = false;
            let label = if relation.kind == "fork" {
                if let Some(id) = &relation.message_id {
                    if let Some(revision) = anchor_revision(db, &parent.id, id)? {
                        row["messageId"] = json!(id);
                        row["messageRevision"] = json!(revision);
                    } else { missing = true; }
                }
                if relation.context == "native" { "Native fork of" } else { "Saved fork of" }
            } else {
                // A nested side chain returns to its independent main chat.
                let mut seen = BTreeSet::from([current.id.as_str()]);
                let mut main = parent;
                loop {
                    if Instant::now() >= deadline { return Err(ReadError::Compatibility); }
                    if !seen.insert(main.id.as_str()) || main.broken { broken = true; break; }
                    let Some(next) = main.link.as_ref().filter(|l| l.kind == "side") else { break; };
                    let Some(next) = nodes.get(&next.parent_task_id) else { broken = true; break; };
                    main = next;
                }
                if !broken && main.id != parent.id {
                    output.push(json!({"label":"Main chat","target":main.row(project,name)}));
                }
                if main.id == parent.id { "Main chat" } else { "Side chat parent" }
            };
            if !broken {
                output.push(json!({"label":label,"target":row,"missingCut":missing}));
            }
        } else { broken = true; }
    }
    let mut children: Vec<_> = nodes.values().filter_map(|node| {
        let link = node.link.as_ref().filter(|link| link.parent_task_id == current.id)?;
        Some((node, link))
    }).collect();
    children.sort_by(|(a,_), (b,_)| b.updated.cmp(&a.updated).then(a.id.cmp(&b.id)));
    let mut remaining = 320 * 1024usize;
    for (child, relation) in children {
        if Instant::now() >= deadline { return Err(ReadError::Compatibility); }
        let label = match relation.context.as_str() {
            "native" => "Native fork",
            "retained" => "Saved fork",
            _ => "Side chat",
        };
        let mut entry = json!({"label":label,"target":child.row(project,name)});
        if relation.kind == "fork" { entry["cut"] = json!(relation.message_id); }
        let Some(rest) = remaining.checked_sub(entry.to_string().len()) else {
            incomplete = true;
            break;
        };
        remaining = rest;
        output.push(entry);
    }
    Ok((output, broken, incomplete))
}

// The read-only pager can represent an oversized row without loading its
// payload. The cursor binds the exact member, row sequence and identity,
// role and size; it is a navigation token, never a complete message revision.
const PAGE_COLUMNS: &str = "seq,
    CASE WHEN length(CAST(message_id AS BLOB))<=800 THEN message_id END,
    CASE WHEN length(CAST(role AS BLOB))<=16 THEN role END,
    CASE WHEN length(CAST(text AS BLOB))<=4194304 THEN text END,
    CASE WHEN length(CAST(metadata AS BLOB))<=1048576 THEN metadata END,
    length(CAST(text AS BLOB)),length(CAST(metadata AS BLOB)),
    typeof(text)='text',typeof(metadata)='text'";

fn oversized_page(
    row: &rusqlite::Row<'_>, project: &str, owner: &Node,
) -> Result<Option<Value>, ReadError> {
    let text_bytes: i64 = row.get(5)?;
    let metadata_bytes: i64 = row.get(6)?;
    if !row.get::<_, bool>(7)? || !row.get::<_, bool>(8)? || text_bytes < 0 || metadata_bytes < 0 {
        return Err(ReadError::Compatibility);
    }
    let oversized = text_bytes > 4 * 1024 * 1024 || metadata_bytes > 1024 * 1024
        || row.get_ref(3)?.as_str().is_ok_and(|text| text.encode_utf16().count() > 1_048_576);
    if !oversized { return Ok(None); }
    // Do not turn malformed or unowned identity fields into a navigation
    // cursor. The body and metadata of this row are deliberately omitted.
    let sequence: i64 = row.get(0)?;
    let id = row.get_ref(1)?.as_str().map_err(|_| ReadError::Compatibility)?;
    let role = row.get_ref(2)?.as_str().map_err(|_| ReadError::Compatibility)?;
    if sequence <= 0 || !label(id, 200) || !matches!(role, "user" | "assistant" | "system") {
        return Err(ReadError::Compatibility);
    }
    let mut hash = Sha256::new();
    hash.update(b"MuseBench read-only omitted history row v1");
    for field in [project, owner.id.as_str(), owner.updated.as_str(), id, role] {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field.as_bytes());
    }
    hash.update([u8::from(owner.archived)]);
    hash.update(sequence.to_le_bytes());
    hash.update(text_bytes.to_le_bytes());
    hash.update(metadata_bytes.to_le_bytes());
    let revision = format!("{:x}", hash.finalize());
    Ok(Some(json!({
        "id":id,"role":role,"text":"","at":null,"revision":revision,
        "truncated":false,"attachments":[],"unverified":false,
        "omittedSize":{"textBytes":text_bytes,"metadataBytes":metadata_bytes},
    })))
}
impl crate::ordinary_profile::OrdinarySavedRelations {
    pub fn read_linked_history(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str,
        expected: Option<(&str, bool)>, anchor: Option<(&str, &str)>, deadline: Instant,
    ) -> Result<Value, ProfileError> {
        Self::read_linked_history_inner(profile, project, task, expected, anchor, None, deadline)
    }

    /// Search within the reviewed read-only chat, without selecting it.
    /// The chat and exact current message are revalidated in the same read transaction.
    pub fn find_linked_history(profile: Arc<OrdinaryProfile>, project: &str, task: &str,
        expected: (&str, bool), anchor: (&str, &str, u64), query: &str, forward: bool,
        deadline: Instant) -> Result<Value, ProfileError> {
        use musebench_core::ordinary_code_protocol::{OrdinaryCodeHistoryFindParams as Find,
            OrdinaryCodeHistoryFindParamsCursor as Cursor, OrdinaryCodeHistoryFindParamsDirection as Direction};
        if !label(project, 200) || !label(task, 200) || !label(anchor.0, 200)
            || anchor.1.len() != 64 || !anchor.1.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
            return Err(ProfileError::InvalidRequest);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        crate::storage::verify_migration_profile_ready(&roots).map_err(|_| ProfileError::IdentityChanged)?;
        roots.read_bootstrap_task_db(task, deadline, |db| {
            check_table(db, "tasks", "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            check_table(db, "chat_history", HISTORY_DDL)?;
            check_table(db, "history_coverage", "CREATE TABLE history_coverage(task_id TEXT PRIMARY KEY,coverage TEXT NOT NULL)")?;
            let nodes = members(db, project, deadline)?;
            let owner = nodes.get(task).ok_or(ReadError::Stale)?;
            if owner.updated != expected.0 || owner.archived != expected.1 { return Err(ReadError::Stale); }
            let mut stmt = db.prepare(&format!("SELECT {PAGE_COLUMNS} FROM chat_history WHERE task_id=?1 AND message_id=?2"))?;
            let mut rows = stmt.query(params![task, anchor.0])?;
            let row = rows.next()?.ok_or(ReadError::Stale)?;
            let mut capacity = 5 * 1024 * 1024;
            if let Some(omitted) = oversized_page(row, project, owner)? {
                if omitted["revision"] != anchor.1 { return Err(ReadError::Stale); }
            } else if stored_message_for_history(row, &mut capacity, false)?.revision != anchor.1 {
                return Err(ReadError::Stale);
            }
            let params = Find { project_id:project.into(), task_id:task.into(), query:query.into(),
                cursor:Some(Cursor { message_id:anchor.0.into(), offset:anchor.2 }),
                direction:if forward { Direction::V0 } else { Direction::V1 } };
            super::super::find_saved_history(db, &params, deadline)
                .map_err(|_| ReadError::Compatibility)
        })?.ok_or(ProfileError::InvalidRequest)
    }

    /// Independent, read-only history for a chat that may be too large to
    /// materialize in the linked chat viewer or unavailable for selection.
    /// Direction 0 opens the exact anchor or the latest message, -1/+1 read
    /// its immediate neighbor. Every noninitial page must prove the anchor.
    pub fn read_linked_history_page(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str,
        expected: (&str, bool), anchor: Option<(&str, &str)>,
        direction: i8, deadline: Instant,
    ) -> Result<Value, ProfileError> {
        if !(-1..=1).contains(&direction) || direction != 0 && anchor.is_none()
            || anchor.is_some_and(|(id, revision)| !label(id, 200) || revision.len() != 64
                || !revision.bytes().all(|ch| ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch)))
        {
            return Err(ProfileError::InvalidRequest);
        }
        Self::read_linked_history_inner(profile, project, task, Some(expected), anchor, Some(direction), deadline)
    }

    fn read_linked_history_inner(
        profile: Arc<OrdinaryProfile>, project: &str, task: &str,
        expected: Option<(&str, bool)>, anchor: Option<(&str, &str)>,
        page: Option<i8>, deadline: Instant,
    ) -> Result<Value, ProfileError> {
        if !label(project, 200) || !label(task, 200) { return Err(ProfileError::InvalidRequest); }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        crate::storage::verify_migration_profile_ready(&roots)
            .map_err(|_|ProfileError::IdentityChanged)?;
        roots.read_bootstrap_task_db(task, deadline, |db| {
            check_table(db, "tasks", "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            check_table(db, "chat_history", HISTORY_DDL)?;
            check_table(db, "history_coverage", "CREATE TABLE history_coverage(task_id TEXT PRIMARY KEY,coverage TEXT NOT NULL)")?;
            let nodes = members(db, project, deadline)?;
            let owner = nodes.get(task).ok_or(ReadError::Stale)?;
            if expected.is_some_and(|(at, archived)| owner.updated != at || owner.archived != archived) {
                return Err(ReadError::Stale);
            }
            let name: String = db.query_row(
                "SELECT json_extract(json,'$.name') FROM projects WHERE id=?1 AND length(CAST(json AS BLOB))<=524288",
                [project], |row| row.get(0))?;
            if name.len() > 4096 || name.contains('\0') { return Err(ReadError::Compatibility); }
            let coverage: Option<String> = db.query_row(
                "SELECT coverage FROM history_coverage WHERE task_id=?1 AND coverage IN ('app-received','retained-legacy')",
                [task], |row| row.get(0)).optional()?;
            let (links, broken, limited) = if page.is_some() {
                (Vec::new(), false, false)
            } else {
                links(db, project, &name, owner, &nodes, deadline)?
            };
            let retained = task_messages(db, task)?;
            let bound = if page.is_some() {
                if let Some((id, revision)) = anchor {
                    let mut stmt = db.prepare(&format!(
                        "SELECT {PAGE_COLUMNS} FROM chat_history WHERE task_id=?1 AND message_id=?2"
                    ))?;
                    let mut rows = stmt.query(params![task,id])?;
                    let row = rows.next()?.ok_or(ReadError::Stale)?;
                    let mut capacity = 5 * 1024 * 1024;
                    if let Some(omitted) = oversized_page(row, project, owner)? {
                        if omitted["id"] != id || omitted["revision"] != revision { return Err(ReadError::Stale); }
                    } else {
                        let message = stored_message_for_history(row, &mut capacity, false)?;
                        if message.id != id || message.revision != revision { return Err(ReadError::Stale); }
                    }
                    row.get::<_, i64>(0)?
                } else { i64::MAX }
            } else { 0 };
            let order = match (page, anchor.is_some()) {
                (None, _) => "ORDER BY seq LIMIT 25001",
                (Some(0), true) => "AND seq=?2 LIMIT 1",
                (Some(1), true) => "AND seq>?2 ORDER BY seq LIMIT 1",
                (Some(-1), true) => "AND seq<?2 ORDER BY seq DESC LIMIT 1",
                (Some(0), false) => "ORDER BY seq DESC LIMIT 1",
                _ => return Err(ReadError::Compatibility),
            };
            let columns = if page.is_some() { PAGE_COLUMNS } else { MESSAGE_COLUMNS };
            let mut stmt = db.prepare(&format!(
                "SELECT {columns} FROM chat_history WHERE task_id=?1 {order}"
            ))?;
            let mut rows = if page.is_some() && anchor.is_some() {
                stmt.query(params![task,bound])?
            } else { stmt.query([task])? };
            let mut messages = Vec::new();
            let mut page_seq = None;
            let mut capacity = if page.is_some() { 5 * 1024 * 1024 } else { 24 * 1024 * 1024 };
            let mut labels = 2 * 1024 * 1024usize;
            let mut index = None;
            while let Some(row) = rows.next()? {
                if Instant::now() >= deadline || messages.len() >= 25_000 { return Err(ReadError::Compatibility); }
                if page.is_some() {
                    page_seq = Some(row.get::<_,i64>(0)?);
                    if let Some(omitted) = oversized_page(row, project, owner)? {
                        if let Some((_, revision)) = anchor.filter(|(id, _)| omitted["id"] == *id) {
                            if omitted["revision"] != revision { return Err(ReadError::Stale); }
                            index = Some(messages.len());
                        }
                        messages.push(omitted);
                        continue;
                    }
                }
                let m = stored_message_for_history(row, &mut capacity, false)?;
                if !label(m.id, 200) { return Err(ReadError::Compatibility); }
                if let Some((_, revision)) = anchor.filter(|(id, _)| *id == m.id) {
                    if m.revision != revision || page.is_none() && m.role == "system" { return Err(ReadError::Stale); }
                    index = Some(messages.len());
                }
                let body = matching_body(&m, retained.get(m.id).and_then(Option::as_ref));
                let (files, incomplete) = attachment_entries(&m.info, body);
                // Never project document links, external URLs, source paths as
                // targets, original bitmaps, or session controls into a preview.
                let descriptions: Vec<String> = files.iter().map(|file| {
                    let kind = file["kind"].as_str().unwrap_or("attachment");
                    let name = file["name"].as_str().unwrap_or("");
                    let note = file["note"].as_str().unwrap_or("");
                    if note.is_empty() { format!("{kind} · {name}") }
                    else { format!("{kind} · {name} · {note}") }
                }).collect();
                for value in &descriptions {
                    labels = labels.checked_sub(value.len()).ok_or(ReadError::Compatibility)?;
                }
                messages.push(json!({"id":m.id,"role":m.role,"text":m.text,"at":m.info["at"],
                    "revision":m.revision,"truncated":m.info["captureTruncated"]==true,
                    "attachments":descriptions,"unverified":incomplete}));
            }
            if anchor.is_some() && (page.is_none() || page == Some(0)) && index.is_none() {
                return Err(ReadError::Stale);
            }
            if page.is_some_and(|direction| direction != 0) && messages.is_empty() {
                return Err(ReadError::Stale);
            }
            let (older, newer) = if let Some(seq) = page_seq {
                db.query_row("SELECT EXISTS(SELECT 1 FROM chat_history WHERE task_id=?1 AND seq<?2), EXISTS(SELECT 1 FROM chat_history WHERE task_id=?1 AND seq>?2)",
                    params![task,seq], |row| Ok((row.get::<_,bool>(0)?, row.get::<_,bool>(1)?)))?
            } else { (false,false) };
            if Instant::now() >= deadline { return Err(ReadError::Compatibility); }
            let mut result = json!({"owner":owner.row(project,&name),"coverage":coverage,
                "index":index,"parentUnavailable":broken,"linksLimited":limited});
            if page.is_some() {
                result["older"] = json!(older);
                result["newer"] = json!(newer);
            }
            result["links"] = Value::Array(links);
            result["messages"] = Value::Array(messages);
            Ok(result)
        })?.ok_or(ProfileError::MissingEntry)
    }
}
