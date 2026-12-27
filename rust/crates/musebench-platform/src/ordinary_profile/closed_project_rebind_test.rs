// Keep the profile checkout-bound. When the checkout is under a protected
// ancestor such as .codex, the caller can select a separate disposable base
// for the synthetic picker source. Normal import validation still applies.
#[cfg(feature = "standalone-image")]
fn project_import_source(fixture: &Fixture, name: &str) -> PathBuf {
    let source = match std::env::var_os("MUSEBENCH_PROJECT_IMPORT_FIXTURE_BASE") {
        Some(base) => {
            let base = PathBuf::from(base);
            assert!(base.is_absolute() && base.is_dir());
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).unwrap();
            base.join(format!("{name}-{:032x}", u128::from_le_bytes(nonce)))
        }
        None => fixture.root.join(name),
    };
    fs::create_dir(&source).unwrap();
    source
}

#[cfg(feature = "standalone-image")]
#[test]
fn detached_code_project_rebind_preserves_task_draft_and_rejects_passed_check() {
    use crate::ordinary_profile::SavedProjectImport;
    use crate::windows_services::ProjectDirectory;
    use rusqlite::{Connection, params};
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("detached-rebind").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    roots.initialize_new_controller().unwrap();
    let projects = roots.migration_projects_path().unwrap();
    let project_id = "recovered-project";
    let task_id = "recovered-task";
    let previous_root = projects.join("musebench-native-workspaces")
        .join(format!("recovered-{:x}", Sha256::digest(project_id.as_bytes())));
    fs::create_dir_all(&previous_root).unwrap();
    fs::write(previous_root.join("draft.txt"), b"Recovered draft file").unwrap();
    let selected_root = project_import_source(&fixture, "import-source");
    fs::write(selected_root.join("app.txt"), b"Reviewed fresh file").unwrap();

    let project = json!({
        "id": project_id, "name": "Recovered project", "root": previous_root,
        "demo": false, "scripts": {}, "localMigration": {
            "mode": "detached-code-conversations-and-drafts-v1", "workspaceRestored": false
        }
    });
    let task = json!({
        "id": task_id, "projectId": project_id, "mode": "manual",
        "requestOrigin": "initial", "archived": false, "messages": [],
        "promptQueue": [], "title": "Recovered conversation"
    });
    let other_id = "other-recovered-task";
    let other_task = json!({
        "id": other_id, "projectId": project_id, "mode": "manual",
        "requestOrigin": "initial", "archived": false, "messages": []
    });
    let draft_id = format!("{project_id}:{task_id}");
    let draft = json!({"text":"Keep this saved prompt", "files":[{
        "path":"draft.txt", "hash":format!("{:x}",Sha256::digest(b"Recovered draft file"))
    }]});
    let (data, _) = roots.work_rehome_paths().unwrap();
    let db_path = Path::new(&data).join("musebench.sqlite");
    {
        let db = Connection::open(&db_path).unwrap();
        let mut app: Value = serde_json::from_str(&db.query_row::<String,_,_>(
            "SELECT json FROM app WHERE id=1", [], |row| row.get(0),
        ).unwrap()).unwrap();
        app["projects"] = json!([project.clone()]);
        app["activeProject"] = project.clone();
        app["task"] = task.clone();
        app["tasks"] = json!([task.clone(), other_task.clone()]);
        let mut drafts = serde_json::Map::new();
        drafts.insert(draft_id.clone(), draft.clone());
        app["drafts"] = Value::Object(drafts);
        db.execute("INSERT INTO projects VALUES(?1,?2)", params![project_id,project.to_string()]).unwrap();
        db.execute("INSERT INTO tasks VALUES(?1,?2)", params![task_id,task.to_string()]).unwrap();
        db.execute("INSERT INTO tasks VALUES(?1,?2)", params![other_id,other_task.to_string()]).unwrap();
        db.execute("INSERT INTO code_drafts VALUES(?1,?2)", params![draft_id,draft.to_string()]).unwrap();
        db.execute("UPDATE app SET json=?1 WHERE id=1", [app.to_string()]).unwrap();
    }

    let deadline = || Instant::now() + Duration::from_secs(15);
    let eligible = || SavedProjectImport::rebind_eligible(profile.clone(),project_id,Some(task_id),deadline()).unwrap();
    let review = || SavedProjectImport::review_rebind(
        profile.clone(),project_id,Some(task_id),
        ProjectDirectory::for_checkpoint_fixture(&selected_root).unwrap(),||true,deadline(),
    );
    assert!(eligible());
    let stale = review().unwrap();
    assert_eq!(stale.rebind_project_id(), Some(project_id));

    // A passed check on another task of this same project must invalidate
    // the pending review even though the visible conversation did not change.
    {
        let mut checked = other_task.clone();
        checked["checkReceipts"] = json!([{"status":"passed"}]);
        let db = Connection::open(&db_path).unwrap();
        db.execute("UPDATE tasks SET json=?1 WHERE id=?2",params![checked.to_string(),other_id]).unwrap();
    }
    assert!(!eligible());
    assert!(review().is_err());
    assert!(stale.create(Some(project_id),Some(task_id),deadline()).is_err());
    {
        let db = Connection::open(&db_path).unwrap();
        db.execute("UPDATE tasks SET json=?1 WHERE id=?2",params![other_task.to_string(),other_id]).unwrap();
    }

    assert!(eligible());
    review().unwrap().create(Some(project_id),Some(task_id),deadline()).unwrap();
    let db = Connection::open(&db_path).unwrap();
    let read = |sql: &str, key: &str| -> Value {
        serde_json::from_str(&db.query_row::<String,_,_>(sql,[key],|row|row.get(0)).unwrap()).unwrap()
    };
    let rebound = read("SELECT json FROM projects WHERE id=?1",project_id);
    let app = read("SELECT json FROM app WHERE id=CAST(?1 AS INTEGER)","1");
    let current_root = PathBuf::from(rebound["root"].as_str().unwrap());
    assert_eq!(rebound["id"],project_id);
    assert_ne!(current_root,previous_root);
    assert_eq!(current_root.parent(),Some(projects.as_path()));
    assert_eq!(rebound["localMigration"]["privateCopyRebound"],true);
    assert_eq!(rebound["localMigration"]["previousPrivateRoot"],project["root"]);
    assert_eq!(app["activeProject"],rebound);
    assert_eq!(app["projects"],json!([rebound]));
    assert_eq!(app["task"],task);
    assert_eq!(read("SELECT json FROM tasks WHERE id=?1",task_id),task);
    assert_eq!(read("SELECT json FROM tasks WHERE id=?1",other_id),other_task);
    assert_eq!(read("SELECT json FROM code_drafts WHERE draft_key=?1",&draft_id),draft);
    assert_eq!(app["drafts"][draft_id.as_str()],draft);
    assert_eq!(fs::read(current_root.join("draft.txt")).unwrap(),b"Recovered draft file");
    assert_eq!(fs::read(current_root.join("app.txt")).unwrap(),b"Reviewed fresh file");
    assert_eq!(fs::read(previous_root.join("draft.txt")).unwrap(),b"Recovered draft file");
    assert_eq!(fs::read(selected_root.join("app.txt")).unwrap(),b"Reviewed fresh file");
    drop(db);
    assert!(!eligible());
}
