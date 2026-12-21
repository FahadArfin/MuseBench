//! Disposable full-schema SQLite coverage of archived removal transactions.
//! Snapshot and public review use only synthetic data in disposable test roots.
use super::*;

fn fixture() -> (Connection, TargetRow) {
    seed(
        Connection::open_in_memory().unwrap(),
        "C:/synthetic/project",
    )
}

fn seed(db: Connection, project_root: &str) -> (Connection, TargetRow) {
    for ddl in crate::storage::SUPPORTED_DDL {
        if *ddl != "CREATE TABLE sqlite_sequence(name,seq)" {
            db.execute_batch(ddl).unwrap();
        }
    }
    let at = "2026-12-19T12:01:00.000Z";
    let project = json!({"id":"project","name":"Synthetic","root":project_root});
    let message = json!({"id":"message-1","role":"user","text":"Synthetic saved text"});
    let task = json!({"id":"chat","projectId":"project","title":"Archived",
        "updatedAt":at,"archived":true,"archivedAt":at,"pinned":false,
        "mode":"manual","requestOrigin":"initial","messages":[message],
        "queuePaused":true,"queueHold":true,
        "promptQueue":[{"id":"queued-1","mode":"chat","text":"Unsent synthetic prompt",
          "files":[],"images":[],"annotations":[]}],
        "goal":{"status":"paused","objective":"Synthetic objective","driver":{"armed":false}}});
    let sibling = json!({"id":"sibling","projectId":"project","title":"Sibling",
        "updatedAt":at,"archived":false,"pinned":false,"mode":"manual",
        "requestOrigin":"initial","messages":[]});
    let draft = json!({"text":"Synthetic unsent draft","mode":"chat","files":[],"images":[],"annotations":[]});
    let other_draft = json!({"text":"Keep sibling draft","mode":"chat"});
    let app = json!({"projects":[project],"activeProject":null,"task":null,
        "tasks":[task,sibling],"drafts":{"project:chat":draft,"project:sibling":other_draft},
        "busy":false,"workActivity":[],"preview":{"status":"stopped"},
        "runtime":{"status":"idle","cleanup":"confirmed"}});
    db.execute("INSERT INTO app VALUES(1,?1)", [app.to_string()])
        .unwrap();
    db.execute(
        "INSERT INTO projects VALUES('project',?1)",
        [project.to_string()],
    )
    .unwrap();
    db.execute("INSERT INTO tasks VALUES('chat',?1)", [task.to_string()])
        .unwrap();
    db.execute(
        "INSERT INTO tasks VALUES('sibling',?1)",
        [sibling.to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO code_drafts VALUES('project:chat',?1)",
        [draft.to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO code_drafts VALUES('project:sibling',?1)",
        [other_draft.to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO history_coverage VALUES('chat','app-received')",
        [],
    )
    .unwrap();
    db.execute(
        "INSERT INTO history_coverage VALUES('sibling','app-received')",
        [],
    )
    .unwrap();
    db.execute("INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES('chat','message-1','user','Synthetic saved text',?1)",
        [json!({"id":"message-1","role":"user"}).to_string()]).unwrap();
    db.execute(
        "INSERT INTO history_terms VALUES('chat','synthetic','message-1')",
        [],
    )
    .unwrap();
    let target = TargetRow {
        archived: true,
        project: "project".into(),
        task: "chat".into(),
        name: "Synthetic".into(),
        title: "Archived".into(),
        updated: at.into(),
        owner: "project:chat".into(),
    };
    (db, target)
}
fn deadline() -> Instant {
    Instant::now() + Duration::from_secs(10)
}

#[::core::prelude::v1::test]
fn archived_removal_transaction_preserves_sibling_and_removes_paused_drafts() {
    let (db, target) = fixture();
    let before = snapshot(&db, &target, deadline()).unwrap();
    assert_eq!(before.drafts.unsent, 1);
    assert!(before.drafts.paused_goal);
    assert_eq!(before.rows["chat_history"], 1);
    assert_eq!(before.rows["code_drafts"], 1);
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    let post = remove(&db, &target, &before).unwrap();
    db.execute_batch("COMMIT").unwrap();
    verify_absent(&db, &target, &before.project_raw, &post).unwrap();
    let sibling: String = db
        .query_row("SELECT json FROM tasks WHERE id='sibling'", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(json_value(&sibling).unwrap()["title"], "Sibling");
    let state = json_value(&post).unwrap();
    assert_eq!(state["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(state["tasks"][0]["id"], "sibling");
    assert_eq!(
        state["drafts"]["project:sibling"]["text"],
        "Keep sibling draft"
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM code_drafts WHERE draft_key='project:sibling'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM history_terms WHERE task_id='chat'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        0
    );
}

#[::core::prelude::v1::test]
fn archived_review_detects_stale_draft_and_failed_removal_rolls_back() {
    let (db, target) = fixture();
    let before = snapshot(&db, &target, deadline()).unwrap();
    db.execute("UPDATE code_drafts SET json=json_set(json,'$.text','changed') WHERE draft_key='project:chat'",[]).unwrap();
    assert!(snapshot(&db, &target, deadline()).is_err()); // app draft no longer matches
    db.execute("UPDATE code_drafts SET json=json_set(json,'$.text','Synthetic unsent draft') WHERE draft_key='project:chat'",[]).unwrap();
    assert!(snapshot(&db, &target, deadline()).unwrap() == before);
    let original: String = db
        .query_row("SELECT json FROM app WHERE id=1", [], |r| r.get(0))
        .unwrap();
    db.execute_batch("BEGIN IMMEDIATE").unwrap();
    // Force a later count mismatch after history and coverage have been deleted.
    db.execute("DELETE FROM code_drafts WHERE draft_key='project:chat'", [])
        .unwrap();
    assert!(remove(&db, &target, &before).is_err());
    db.execute_batch("ROLLBACK").unwrap();
    assert!(snapshot(&db, &target, deadline()).unwrap() == before);
    assert_eq!(
        db.query_row("SELECT json FROM app WHERE id=1", [], |r| r
            .get::<_, String>(0))
            .unwrap(),
        original
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM history_terms WHERE task_id='chat'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
}

#[cfg(feature = "standalone-image")]
struct FilesystemFixture {
    _root: std::path::PathBuf,
    profile: Arc<OrdinaryProfile>,
    roots: OrdinarySourceRoots,
    database: std::path::PathBuf,
    project: String,
}

#[cfg(feature = "standalone-image")]
impl FilesystemFixture {
    fn new() -> Self {
        use std::{
            fs,
            path::PathBuf,
            time::{SystemTime, UNIX_EPOCH},
        };
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("src/ordinary_profile.rs")
            .canonicalize()
            .unwrap();
        let checkout = source
            .ancestors()
            .find(|p| {
                p.join("rust/Cargo.toml").is_file()
                    && p.join("package.json").is_file()
                    && p.join(".git").exists()
            })
            .unwrap();
        let artifacts = checkout.join("artifacts/p3-ordinary-profile-tests");
        fs::create_dir_all(&artifacts).unwrap();
        let artifacts = artifacts.canonicalize().unwrap();
        assert!(artifacts.starts_with(checkout.canonicalize().unwrap()));
        let artifacts = PathBuf::from(
            artifacts
                .to_string_lossy()
                .strip_prefix(r"\\?\")
                .unwrap_or(&artifacts.to_string_lossy())
                .to_owned(),
        );
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = artifacts.join(format!("archive-review-{}-{suffix}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let local = root.join("fake-local");
        let roaming = root.join("fake-roaming");
        fs::create_dir(&local).unwrap();
        fs::create_dir(&roaming).unwrap();
        let profile = Arc::new(
            crate::ordinary_profile::native::create_for_test(
                &root.join("profile"),
                &local,
                &roaming,
                Default::default(),
            )
            .unwrap(),
        );
        let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
        let (data, projects) = roots.work_rehome_paths().unwrap();
        let project = PathBuf::from(projects).join("synthetic-project");
        fs::create_dir(&project).unwrap();
        let project = project.to_str().unwrap().to_owned();
        let database = PathBuf::from(data).join("musebench.sqlite");
        let db = Connection::open(&database).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")
            .unwrap();
        let (db, _) = seed(db, &project);
        db.close().unwrap();
        Self {
            _root: root,
            profile,
            roots,
            database,
            project,
        }
    }

    fn review(&self) -> ArchivedChatRemovalReview {
        let held = self.roots.hold_project_workspace(&self.project).unwrap();
        let folder = held.held.last().unwrap().facts.identity;
        let (_, _, _, revision) = read_closed_db(&self.roots, deadline(), |db| {
            let source =
                ArchivedChatRemovalReview::catalog_source(&self.roots).ok_or(Unsupported)?;
            ArchivedChatRemovalReview::catalog_revision(
                db, &source, folder, "project", "chat", true,
            )
            .ok_or(Unsupported)
        })
        .unwrap();
        drop(held);
        ArchivedChatRemovalReview::prepare(
            self.profile.clone(),
            "project",
            "chat",
            "Synthetic",
            "Archived",
            "2026-12-19T12:01:00.000Z",
            &revision,
            deadline(),
        )
        .unwrap()
    }
}

#[cfg(feature = "standalone-image")]
#[::core::prelude::v1::test]
fn archived_filesystem_review_commit_preserves_sibling_and_advances_epoch() {
    let f = FilesystemFixture::new();
    let epoch = f.roots.controller_epoch().load(Ordering::Acquire);
    let review = f.review();
    assert!(review.summary().contains("1 unsent"));
    assert!(review.summary().contains("paused goal"));
    review.confirm_current(deadline(), || true).unwrap();
    assert!(f.roots.controller_epoch().load(Ordering::Acquire) > epoch);
    let db = Connection::open_with_flags(&f.database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    assert_eq!(
        db.query_row("SELECT count(*) FROM tasks WHERE id='chat'", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM tasks WHERE id='sibling'", [], |r| r
            .get::<_, i64>(
            0
        ))
        .unwrap(),
        1
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM code_drafts WHERE draft_key='project:sibling'",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    assert!(review.confirm_current(deadline(), || true).is_err());
}

#[cfg(feature = "standalone-image")]
#[::core::prelude::v1::test]
fn archived_filesystem_review_rejects_changed_database_without_deletion() {
    let f = FilesystemFixture::new();
    let epoch = f.roots.controller_epoch().load(Ordering::Acquire);
    let review = f.review();
    let db = Connection::open(&f.database).unwrap();
    db.execute(
        "UPDATE tasks SET json=json_set(json,'$.extraSynthetic',1) WHERE id='chat'",
        [],
    )
    .unwrap();
    db.close().unwrap();
    assert!(review.confirm_current(deadline(), || true).is_err());
    assert_eq!(f.roots.controller_epoch().load(Ordering::Acquire), epoch);
    let db = Connection::open_with_flags(&f.database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM tasks WHERE id IN ('chat','sibling')",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM code_drafts", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        2
    );
}
