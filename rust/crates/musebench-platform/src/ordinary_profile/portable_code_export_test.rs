#[test]
fn portable_code_export_roundtrips_saved_chat_and_unsubmitted_draft() {
    use crate::storage::{
        prepare_local_migration_from_review, review_local_migration_source, SUPPORTED_DDL,
    };
    use crate::ordinary_profile::{
        open_existing_migration_profile, OrdinarySavedComposer, OrdinarySavedNavigation,
    };
    use rusqlite::{params, Connection, OpenFlags};
    use serde_json::{json, Value};
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let source = Arc::new(fixture.create("code-export-source").unwrap());
    let roots = OrdinarySourceRoots::prepare(source.clone()).unwrap();
    let (data, _) = roots.work_rehome_paths().unwrap();
    let source_file = Path::new(&data).join("musebench.sqlite");
    let db = Connection::open(&source_file).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;").unwrap();
    for ddl in SUPPORTED_DDL {
        if *ddl != "CREATE TABLE sqlite_sequence(name,seq)" {
            db.execute_batch(ddl).unwrap();
        }
    }

    // The recorded project path deliberately does not exist. It is descriptive
    // import metadata, never an input workspace or a filesystem grant.
    let original_root = fixture.root.join("absent-original-project");
    let original = original_root.to_str().unwrap().replace('\\', "/");
    let project = json!({
        "id":"project", "name":"Synthetic Code export", "root":original,
        "scripts":{}, "instructions":"Keep the saved text.",
        "createdAt":"2026-12-19T12:00:00.000Z","updatedAt":"2026-12-19T12:02:00.000Z"
    });
    let message = json!({
        "id":"message-1", "role":"user", "text":"Saved conversation 猫 🧭",
        "at":"2026-12-19T12:00:00.000Z"
    });
    let task = json!({
        "id":"chat", "projectId":"project", "title":"Synthetic saved chat",
        "mode":"manual", "requestOrigin":"initial",
        "createdAt":"2026-12-19T12:00:00.000Z","updatedAt":"2026-12-19T12:01:00.000Z",
        "messages":[message], "promptQueue":[], "revision":"old-revision",
        "nativeSession":{"id":"synthetic-session","token":"SYNTHETIC_TOKEN_EXCLUDED_FROM_EXPORT","status":"ready"},
        "planApproved":true
    });
    // Keep another chat selected when migrating so reopening the recovered
    // chat exercises a genuine saved navigation commit rather than a no-op.
    let other = json!({
        "id":"other", "projectId":"project", "title":"Second local chat",
        "mode":"manual", "requestOrigin":"initial",
        "createdAt":"2026-12-19T12:02:00.000Z","updatedAt":"2026-12-19T12:02:00.000Z",
        "messages":[], "promptQueue":[]
    });
    let draft = json!({
        "text":"Unsent draft remains local 🧭", "mode":"plan",
        "files":[], "images":[], "annotations":[]
    });
    let app = json!({
        "projects":[project], "activeProject":project, "task":other, "tasks":[other,task],
        "drafts":{"project:chat":draft}
    });
    db.execute("INSERT INTO app VALUES(1,?)", [app.to_string()]).unwrap();
    db.execute("INSERT INTO projects VALUES('project',?)", [project.to_string()]).unwrap();
    db.execute("INSERT INTO tasks VALUES('chat',?)", [task.to_string()]).unwrap();
    db.execute("INSERT INTO tasks VALUES('other',?)", [other.to_string()]).unwrap();
    db.execute("INSERT INTO code_drafts VALUES('project:chat',?)", [draft.to_string()]).unwrap();
    db.execute("INSERT INTO history_coverage VALUES('chat','app-received')", []).unwrap();
    db.execute(
        "INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?,?,?,?,?)",
        params!["chat","message-1","user","Saved conversation 猫 🧭",
            json!({"id":"message-1","role":"user","at":"2026-12-19T12:00:00.000Z"}).to_string()],
    ).unwrap();
    db.close().unwrap();
    let before = fs::read(&source_file).unwrap();
    let parent = fixture.root.join("native-code-export-output");
    fs::create_dir(&parent).unwrap();
    let grant = crate::windows_services::CodeExportFolder::for_fixture(&parent).unwrap();
    let relative = crate::ordinary_profile::export_portable_code(
        source.clone(), &grant, || true, Instant::now()+Duration::from_secs(30),
    ).unwrap();
    let stage = parent.join(relative);
    assert!(stage.starts_with(&parent));
    assert!(!original_root.exists());
    assert_eq!(fs::read(&source_file).unwrap(), before);

    let detached = fs::read(stage.join("data/musebench.sqlite")).unwrap();
    let excluded = b"SYNTHETIC_TOKEN_EXCLUDED_FROM_EXPORT";
    assert!(!detached.windows(excluded.len()).any(|window| window == excluded));
    let review = review_local_migration_source(&stage).unwrap();
    assert!(review.choices().iter().any(|choice| choice.id == "code-detached"));
    assert!(!review.choices().iter().any(|choice| choice.id == "code-schedule-templates"));

    let destination = fixture.root.join("code-export-destination");
    drop(fixture.create("code-export-destination").unwrap());
    let receipt = prepare_local_migration_from_review(review, &destination)
        .unwrap().commit(&["code-detached".into()]).unwrap();
    assert_eq!(receipt.profile_path, destination);
    let restored = Connection::open_with_flags(
        destination.join("source-data/musebench.sqlite"), OpenFlags::SQLITE_OPEN_READ_ONLY,
    ).unwrap();
    let read = |sql: &str| -> Value {
        let raw: String = restored.query_row(sql, [], |row| row.get(0)).unwrap();
        serde_json::from_str(&raw).unwrap()
    };
    let stored_task = read("SELECT json FROM tasks WHERE id='chat'");
    let stored_draft = read("SELECT json FROM code_drafts WHERE draft_key='project:chat'");
    let stored_project = read("SELECT json FROM projects WHERE id='project'");
    assert_eq!(stored_task["title"], "Synthetic saved chat");
    assert!(stored_task["nativeSession"].is_null());
    let baseline: String = restored.query_row(
        "SELECT b.revision FROM tasks t JOIN baselines b ON b.task_id=t.id WHERE t.id='chat'",
        [], |row| row.get(0),
    ).unwrap();
    assert_eq!(baseline.len(), 64);
    assert_eq!(stored_task["baselineRevision"], baseline);
    assert_eq!(stored_task["revision"], baseline);
    assert_eq!(stored_task["changes"], json!([]));
    assert_eq!(stored_draft["text"], "Unsent draft remains local 🧭");
    assert_eq!(stored_draft["mode"], "plan");
    assert_ne!(stored_project["root"], project["root"]);
    assert_eq!(
        restored.query_row("SELECT text FROM chat_history WHERE task_id='chat' AND message_id='message-1'",
            [], |row| row.get::<_, String>(0)).unwrap(),
        "Saved conversation 猫 🧭"
    );
    // Release the direct SQL observer before entering the native cold owner.
    restored.close().unwrap();
    let migrated = open_existing_migration_profile(&destination).unwrap();
    let deadline = || Instant::now() + Duration::from_secs(15);
    let selected = OrdinarySavedNavigation::select(
        migrated.profile.clone(), Some("project"), Some("other"),
        "project", Some("chat"), deadline(),
    ).unwrap();
    assert_eq!(selected.as_deref(), Some("chat"));
    let sidebar = migrated.read_bootstrap_sidebar(deadline()).unwrap().unwrap();
    assert_eq!(sidebar["active"]["projectId"], "project");
    assert_eq!(sidebar["active"]["taskId"], "chat");
    let history = migrated.read_bootstrap_history("chat", None, deadline()).unwrap().unwrap();
    assert!(history["messages"].as_array().unwrap().iter().any(|row|
        row["id"] == "message-1" && row["text"] == "Saved conversation 猫 🧭"));
    let composer = OrdinarySavedComposer::open(
        migrated.profile.clone(), "project", "chat", deadline(),
    ).unwrap();
    assert_eq!(composer.view().text, "Unsent draft remains local 🧭");
    assert_eq!(composer.view().mode, "plan");
    assert_eq!(fs::read(&source_file).unwrap(), before);
    assert!(!original_root.exists());
}
