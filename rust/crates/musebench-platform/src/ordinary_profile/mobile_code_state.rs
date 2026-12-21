use std::collections::BTreeSet;

const MAX_CHATS: i64 = 500;
const MAX_PROJECTS: i64 = 500;
const MAX_RESPONSE_BYTES: usize = 512 * 1024;

impl OrdinaryProfile {
    /// Runs on the companion worker. Hold the admitted project folders until
    /// SQLite closes and verify them again before publishing their labels.
    pub fn mobile_code_inventory(
        profile: Arc<OrdinaryProfile>,
        deadline: Instant,
    ) -> Result<Value, ProfileError> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let mut held = Vec::new();
        let result = roots
            .with_bootstrap_db(deadline, |db| {
                read_inventory(db, deadline, |path| {
                    let folder = roots
                        .open_checked_project_child(path)
                        .map_err(|_| ReadError::Stale)?;
                    held.push(folder);
                    Ok(())
                })
            })?
            .ok_or(ProfileError::MissingEntry)?;
        for folder in &held {
            if Instant::now() >= deadline {
                return Err(ProfileError::IdentityChanged);
            }
            OrdinarySourceRoots::revalidate_project_child(folder)?;
        }
        roots.revalidate()?;
        Ok(result)
    }
}

/// For chat readers which already hold the requested project's lease. Resolve
/// list membership in the very same snapshot as the requested messages.
pub(in crate::ordinary_profile::native) fn inventory(
    db: &Connection,
    deadline: Instant,
) -> Result<Value, ReadError> {
    read_inventory(db, deadline, |_| Ok(()))
}

fn wire_id(id: &str) -> bool {
    (1..=100).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn label(text: &str) -> String {
    // The companion counts UTF-16 code units. Keep complete Unicode scalars.
    let mut remaining = 300;
    text.chars()
        .filter(|&c| c >= ' ' || matches!(c, '\t' | '\n' | '\r'))
        .take_while(|c| {
            if c.len_utf16() > remaining {
                return false;
            }
            remaining -= c.len_utf16();
            true
        })
        .collect()
}

fn read_inventory(
    db: &Connection,
    deadline: Instant,
    mut hold_project: impl FnMut(&str) -> Result<(), ReadError>,
) -> Result<Value, ReadError> {
    check_table(
        db,
        "app",
        "CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL)",
    )?;
    check_table(
        db,
        "projects",
        "CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL)",
    )?;
    check_table(
        db,
        "tasks",
        "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)",
    )?;
    let (active_project, active_task): (Option<String>, Option<String>) = db.query_row(
        "SELECT json->>'$.activeProject.id',
                CASE WHEN json->>'$.task.mode'='muse'
                     AND json->>'$.task.projectId'=json->>'$.activeProject.id'
                     AND coalesce(json_type(json,'$.task.archived'),'false') IN ('false','null')
                     THEN json->>'$.task.id' END
         FROM app WHERE id=1 AND octet_length(json)<=16777216
            AND json_type(json,'$.projects')='array' AND json_array_length(json,'$.projects')<=25000
            AND json_type(json,'$.tasks')='array' AND json_array_length(json,'$.tasks')<=25000",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;

    // The summary owns membership and ordering. Confirm mode, archival state,
    // ownership and display metadata against the saved chat before sharing it.
    let mut query = db.prepare(
        "WITH members AS MATERIALIZED (
            SELECT s.value->>'$.id' id, s.value->>'$.projectId' owner,
                   s.value->>'$.updatedAt' stamp,
                   CASE WHEN json_type(s.value,'$.title')='text' THEN s.value->>'$.title' END title,
                   s.value->>'$.mode' mode, coalesce(json_type(s.value,'$.archived'),'false') archived,
                   count(*) OVER (PARTITION BY s.value->>'$.id') copies, s.key ordinal
            FROM app a,json_each(a.json,'$.tasks') s WHERE a.id=1
         ), visible AS MATERIALIZED (
            SELECT * FROM members WHERE mode='muse' AND archived IN ('false','null')
            ORDER BY stamp DESC,ordinal LIMIT ?1
         )
         SELECT v.id,v.owner,v.stamp,v.title,
                v.copies=1 AND t.json->>'$.id'=v.id AND t.json->>'$.projectId'=v.owner
                AND t.json->>'$.mode'='muse'
                AND coalesce(json_type(t.json,'$.archived'),'false') IN ('false','null')
                AND t.json->>'$.updatedAt'=v.stamp
                AND json_type(t.json,'$.title')='text' AND t.json->>'$.title'=v.title
         FROM visible v LEFT JOIN tasks t ON t.id=v.id AND octet_length(t.json)<=16777216
         ORDER BY v.stamp DESC,v.ordinal",
    )?;
    let mut rows = query.query([MAX_CHATS])?;
    let mut owners = BTreeSet::new();
    let mut chats = Vec::new();
    let mut selected = None;
    while let Some(row) = rows.next()? {
        if Instant::now() >= deadline || !row.get::<_, bool>(4)? {
            return Err(ReadError::Stale);
        }
        let id: String = row.get(0)?;
        let project: String = row.get(1)?;
        let stamp: String = row.get(2)?;
        let title: String = row.get(3)?;
        if !wire_id(&id)
            || !wire_id(&project)
            || !sortable_chat_timestamp(&stamp)
            || title.len() > 4096
        {
            return Err(ReadError::Compatibility);
        }
        if active_task.as_ref() == Some(&id) && active_project.as_ref() == Some(&project) {
            selected = Some(id.clone());
        }
        owners.insert(project.clone());
        chats.push(
            json!({"id": id, "projectId": project, "title": label(&title), "updatedAt": stamp}),
        );
    }

    // Preserve the project list order. On large profiles, reserve a place for
    // every chat's owner before filling the remaining slots from that list.
    let mut projects = Vec::new();
    let mut query = db.prepare(
        "WITH registered AS MATERIALIZED (
            SELECT j.value->>'$.id' id,j.value->>'$.root' root,j.key ordinal,
                   count(*) OVER (PARTITION BY j.value->>'$.id') copies
            FROM app a,json_each(a.json,'$.projects') j WHERE a.id=1
         ), visible AS MATERIALIZED (
            SELECT * FROM registered ORDER BY id IN (SELECT value FROM json_each(?1)) DESC,ordinal LIMIT ?2
         )
         SELECT v.id,CASE WHEN json_type(p.json,'$.name')='text' THEN p.json->>'$.name' END,v.root,
                v.copies=1 AND p.json->>'$.id'=v.id AND p.json->>'$.root'=v.root
         FROM visible v LEFT JOIN projects p ON p.id=v.id AND octet_length(p.json)<=524288
         ORDER BY v.ordinal",
    )?;
    let mut rows = query.query(params![json!(owners).to_string(), MAX_PROJECTS])?;
    while let Some(row) = rows.next()? {
        if Instant::now() >= deadline || !row.get::<_, bool>(3)? {
            return Err(ReadError::Stale);
        }
        let id: String = row.get(0)?;
        let name: String = row.get(1)?;
        let root: String = row.get(2)?;
        if !wire_id(&id) || name.len() > 4096 || root.encode_utf16().count() > MAX_PATH_UNITS {
            return Err(ReadError::Compatibility);
        }
        hold_project(&root)?;
        owners.remove(&id);
        projects.push(json!({"id": id, "name": label(&name)}));
    }
    if !owners.is_empty() {
        return Err(ReadError::Stale);
    }
    let output = json!({"selectedTaskId": selected, "projects": projects, "chats": chats});
    if output.to_string().len() > MAX_RESPONSE_BYTES {
        return Err(ReadError::Compatibility);
    }
    Ok(output)
}
