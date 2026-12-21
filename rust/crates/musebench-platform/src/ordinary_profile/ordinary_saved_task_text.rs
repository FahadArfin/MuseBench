// Explicit, bounded reveal of a saved task's request, plan or criterion.
// No content reference is followed and no data is copied or dispatched.
const TASK_TEXT_PAGE: usize = 4096;

fn task_text_page(
    saved: &Value,
    field: &str,
    index: Option<usize>,
    offset: usize,
) -> Result<Value, ReadError> {
    let criteria = saved
        .get("criteria")
        .and_then(Value::as_array)
        .filter(|a| a.len() <= 20);
    let count = criteria.map(Vec::len);
    let (value, limit) = match (field, index) {
        ("request", None) => (saved.get("request"), 12_000),
        ("plan", None) => (saved.get("plan"), 16_000),
        ("criterion", Some(i)) if i < 20 => (criteria.and_then(|a| a.get(i)), 1_000),
        _ => return Err(ReadError::Compatibility),
    };
    let state = match value {
        None if field == "criterion"
            && saved
                .get("criteria")
                .is_some_and(|v| v.as_array().is_some_and(|a| a.len() > 20)) =>
        {
            "oversized"
        }
        None if field == "criterion"
            && saved
                .get("criteria")
                .is_some_and(|v| !v.is_null() && !v.is_array()) =>
        {
            "invalid"
        }
        None | Some(Value::Null) => "missing",
        Some(Value::String(s)) if s.contains('\0') => "invalid",
        Some(Value::String(s)) if s.encode_utf16().count() > limit => "oversized",
        Some(Value::String(_)) => "available",
        Some(v) if v.is_object() && v["kind"] == "contentRef" => "reference",
        _ => "invalid",
    };
    if state != "available" {
        if offset != 0 {
            return Err(ReadError::Stale);
        }
        return Ok(
            json!({"state":state,"criteriaCount":count,"offset":0,"text":null,"nextOffset":null,"totalBytes":null}),
        );
    }
    let text = value
        .and_then(Value::as_str)
        .ok_or(ReadError::Compatibility)?;
    if offset > text.len() || !text.is_char_boundary(offset) || offset == text.len() && offset != 0
    {
        return Err(ReadError::Stale);
    }
    let mut end = offset.saturating_add(TASK_TEXT_PAGE).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Ok(
        json!({"state":"available","criteriaCount":count,"offset":offset,"text":&text[offset..end],
        "nextOffset":(end < text.len()).then_some(end),"totalBytes":text.len()}),
    )
}

struct SavedTextRequest<'a> {
    project: &'a str,
    task: &'a str,
    updated: &'a str,
    field: &'a str,
    criterion_index: Option<usize>,
    offset: usize,
    expected: Option<&'a str>,
}

fn read_saved_task_text_db(
    db: &Connection,
    request: SavedTextRequest<'_>,
    deadline: Instant,
) -> Result<Value, ReadError> {
    let SavedTextRequest {
        project,
        task,
        updated,
        field,
        criterion_index,
        offset,
        expected,
    } = request;
    check_table(
        db,
        "tasks",
        "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)",
    )?;
    let mut stmt = db.prepare(
        "SELECT t.json,s.value,json_extract(p.json,'$.root')
         FROM app a JOIN projects p ON p.id=?1 JOIN tasks t ON t.id=?2, json_each(a.json,'$.tasks') s
         WHERE a.id=1 AND length(CAST(a.json AS BLOB))<=16777216
           AND length(CAST(t.json AS BLOB))<=16777216 AND length(CAST(p.json AS BLOB))<=524288
           AND json_extract(p.json,'$.id')=p.id AND json_extract(t.json,'$.id')=t.id
           AND json_extract(t.json,'$.projectId')=p.id AND json_extract(t.json,'$.updatedAt')=?3
           AND json_extract(s.value,'$.id')=t.id AND json_extract(s.value,'$.projectId')=p.id
           AND json_extract(s.value,'$.updatedAt')=?3
           AND json_extract(s.value,'$.title') IS json_extract(t.json,'$.title')
           AND coalesce(json_extract(s.value,'$.pinned'),0)=coalesce(json_extract(t.json,'$.pinned'),0)
           AND coalesce(json_extract(s.value,'$.archived'),0)=coalesce(json_extract(t.json,'$.archived'),0)
         LIMIT 2")?;
    let mut cursor = stmt.query(params![project, task, updated])?;
    let row = cursor.next()?.ok_or(ReadError::Stale)?;
    let raw: String = row.get(0)?;
    let summary: String = row.get(1)?;
    let root: String = row.get(2)?;
    if cursor.next()?.is_some() || Instant::now() >= deadline {
        return Err(ReadError::Stale);
    }
    let saved = musebench_core::work::source_transfer::parse_unique_json(raw.as_bytes())
        .ok_or(ReadError::Compatibility)?;
    let row = musebench_core::work::source_transfer::parse_unique_json(summary.as_bytes())
        .ok_or(ReadError::Compatibility)?;
    if [&saved, &row]
        .iter()
        .any(|v| v["id"] != task || v["projectId"] != project || v["updatedAt"] != updated)
    {
        return Err(ReadError::Stale);
    }
    let mut digest = Sha256::new();
    for part in [
        "saved-task-text-v1",
        project,
        task,
        updated,
        &root,
        &raw,
        &summary,
        field,
    ] {
        fingerprint(&mut digest, part);
    }
    fingerprint(
        &mut digest,
        &criterion_index.map(|n| n.to_string()).unwrap_or_default(),
    );
    let revision = format!("{:x}", digest.finalize());
    if expected.is_some_and(|r| r != revision) || Instant::now() >= deadline {
        return Err(ReadError::Stale);
    }
    let mut page = task_text_page(&saved, field, criterion_index, offset)?;
    let result = page.as_object_mut().ok_or(ReadError::Compatibility)?;
    result.insert("project".into(), project.into());
    result.insert("task".into(), task.into());
    result.insert("updated".into(), updated.into());
    result.insert("field".into(), field.into());
    result.insert("criterionIndex".into(), json!(criterion_index));
    result.insert("revision".into(), revision.into());
    Ok(page)
}

impl OrdinarySourceRoots {
    pub(crate) fn read_saved_task_text(
        &self,
        project: &str,
        task: &str,
        updated: &str,
        field: &str,
        criterion_index: Option<usize>,
        offset: usize,
        expected: Option<&str>,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        if [project, task, updated]
            .iter()
            .any(|s| s.is_empty() || s.len() > 800 || s.contains('\0'))
            || updated.len() > 128
            || offset > 64_000
            || offset > 0 && expected.is_none()
            || !matches!(
                (field, criterion_index),
                ("request" | "plan", None) | ("criterion", Some(0..=19))
            )
            || expected.is_some_and(|s| {
                s.len() != 64
                    || !s
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            })
        {
            return Err(ProfileError::InvalidRequest);
        }
        self.read_bootstrap_project_db(project, deadline, |db| {
            read_saved_task_text_db(
                db,
                SavedTextRequest {
                    project,
                    task,
                    updated,
                    field,
                    criterion_index,
                    offset,
                    expected,
                },
                deadline,
            )
        })
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_task_text_pages_boundaries_and_unavailable_values() {
    let text = format!("{}🧭tail", "a".repeat(TASK_TEXT_PAGE - 1));
    let saved = json!({"request":text,"plan":{"kind":"contentRef","secret":"do not load"},"criteria":["yes",null]});
    let first = task_text_page(&saved, "request", None, 0).unwrap();
    assert_eq!(first["nextOffset"], TASK_TEXT_PAGE - 1);
    let second = task_text_page(&saved, "request", None, TASK_TEXT_PAGE - 1).unwrap();
    assert_eq!(
        format!(
            "{}{}",
            first["text"].as_str().unwrap(),
            second["text"].as_str().unwrap()
        ),
        text
    );
    assert!(task_text_page(&saved, "request", None, TASK_TEXT_PAGE).is_err());
    assert_eq!(
        task_text_page(&saved, "plan", None, 0).unwrap()["state"],
        "reference"
    );
    assert_eq!(
        task_text_page(&saved, "criterion", Some(1), 0).unwrap()["state"],
        "missing"
    );
    assert_eq!(
        task_text_page(&saved, "criterion", Some(0), 0).unwrap()["criteriaCount"],
        2
    );
    assert_eq!(
        task_text_page(&json!({"plan":"x".repeat(16_001)}), "plan", None, 0).unwrap()["state"],
        "oversized"
    );
    assert!(task_text_page(&saved, "criterion", Some(20), 0).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_task_text_db_rejects_changed_body_ownership_and_ambiguous_rows() {
    use std::time::Duration;
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(
        "CREATE TABLE app(id INTEGER PRIMARY KEY,json TEXT NOT NULL);\
        CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL);\
        CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)",
    )
    .unwrap();
    let text = "a".repeat(4200);
    let saved = json!({"id":"task","projectId":"project","updatedAt":"stamp","title":"Title",
        "pinned":false,"archived":false,"request":text});
    let summary = json!({"id":"task","projectId":"project","updatedAt":"stamp","title":"Title",
        "pinned":false,"archived":false});
    db.execute(
        "INSERT INTO projects VALUES('project',?1)",
        [json!({"id":"project","root":"fixture"}).to_string()],
    )
    .unwrap();
    db.execute("INSERT INTO tasks VALUES('task',?1)", [saved.to_string()])
        .unwrap();
    db.execute(
        "INSERT INTO app VALUES(1,?1)",
        [json!({"tasks":[summary]}).to_string()],
    )
    .unwrap();
    let deadline = || Instant::now() + Duration::from_secs(10);
    let read = |project: &str, task: &str, offset: usize, expected: Option<&str>| {
        read_saved_task_text_db(
            &db,
            SavedTextRequest {
                project,
                task,
                updated: "stamp",
                field: "request",
                criterion_index: None,
                offset,
                expected,
            },
            deadline(),
        )
    };
    let first = read("project", "task", 0, None).unwrap();
    assert_eq!(first["state"], "available");
    assert_eq!(first["text"].as_str().unwrap().len(), TASK_TEXT_PAGE);
    let revision = first["revision"].as_str().unwrap().to_owned();
    assert_eq!(
        read("project", "task", TASK_TEXT_PAGE, Some(&revision)).unwrap()["text"],
        "a".repeat(104)
    );
    assert!(read("other", "task", 0, None).is_err());
    assert!(read("project", "other", 0, None).is_err());
    // Same timestamp and same byte length must not retain page authority.
    db.execute(
        "UPDATE tasks SET json=json_set(json,'$.request',?1) WHERE id='task'",
        ["b".repeat(4200)],
    )
    .unwrap();
    assert!(read("project", "task", TASK_TEXT_PAGE, Some(&revision)).is_err());
    assert_ne!(
        read("project", "task", 0, None).unwrap()["revision"],
        revision
    );
    db.execute(
        "UPDATE tasks SET json=?1 WHERE id='task'",
        [saved.to_string()],
    )
    .unwrap();
    for flag in ["pinned", "archived"] {
        let path = format!("$.tasks[0].{flag}");
        db.execute("UPDATE app SET json=json_set(json,?1,1) WHERE id=1", [path])
            .unwrap();
        assert!(read("project", "task", 0, None).is_err());
        db.execute(
            "UPDATE app SET json=?1 WHERE id=1",
            [json!({"tasks":[summary]}).to_string()],
        )
        .unwrap();
    }
    // Duplicate index entries do not identify one authorized saved row.
    db.execute(
        "UPDATE app SET json=?1 WHERE id=1",
        [json!({"tasks":[summary,summary]}).to_string()],
    )
    .unwrap();
    assert!(read("project", "task", 0, None).is_err());
    db.execute(
        "UPDATE app SET json=?1 WHERE id=1",
        [json!({"tasks":[summary]}).to_string()],
    )
    .unwrap();
    // Duplicate JSON keys must not be accepted even if SQLite extracts one.
    let duplicate = r#"{"id":"task","projectId":"project","updatedAt":"stamp","title":"Title","request":"one","request":"two"}"#;
    db.execute("UPDATE tasks SET json=?1 WHERE id='task'", [duplicate])
        .unwrap();
    assert!(read("project", "task", 0, None).is_err());
    db.execute(
        "UPDATE tasks SET json=?1 WHERE id='task'",
        [saved.to_string()],
    )
    .unwrap();
    assert_eq!(
        read("project", "task", 0, Some(&revision)).unwrap()["state"],
        "available"
    );
}
