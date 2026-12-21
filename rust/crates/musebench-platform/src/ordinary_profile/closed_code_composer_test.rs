#[test]
fn cold_composer_preserves_original_attachments_selection_and_journal_history() {
    use super::super::closed_code_composer::{ColdComposerError, OrdinarySavedComposer};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-composer").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let node = |action: &str, project: &str, task: &str| {
        let output = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-composer.mjs",
                action,
                &data,
                &projects,
                project,
                task,
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let ids: serde_json::Value = serde_json::from_slice(&node("seed", "", "")).unwrap();
    let project = ids["projectId"].as_str().unwrap();
    let task = ids["taskId"].as_str().unwrap();
    let other = ids["other"].as_str().unwrap();
    let deadline = || Instant::now() + Duration::from_secs(4);
    let open = |id| OrdinarySavedComposer::open(profile.clone(), project, id, deadline());
    let db_path = Path::new(&data).join("musebench.sqlite");
    let active = rusqlite::Connection::open(&db_path).unwrap();
    active.execute_batch("BEGIN IMMEDIATE").unwrap();
    assert!(
        open(task).is_err(),
        "a live SQLite writer retains its lease"
    );
    active.execute_batch("ROLLBACK").unwrap();
    active.close().unwrap();
    node("empty-index", project, task);
    let wal = Path::new(&data).join("musebench.sqlite-wal");
    let shm = Path::new(&data).join("musebench.sqlite-shm");
    let original = std::fs::read(&db_path).unwrap();
    assert_eq!(std::fs::metadata(&wal).unwrap().len(), 0);
    let index = std::fs::read(&shm).unwrap();
    assert_eq!(index.len(), 32768);
    std::fs::write(&wal, [0x55]).unwrap();
    assert!(
        open(task).is_err(),
        "a non-empty WAL never enters the empty-index route"
    );
    assert_eq!(std::fs::read(&wal).unwrap(), [0x55]);
    std::fs::write(&wal, []).unwrap();
    let mut malformed = index.clone();
    malformed[16] = 1;
    std::fs::write(&shm, &malformed).unwrap();
    assert!(
        open(task).is_err(),
        "unrecognized WAL index bytes stay untouched"
    );
    assert_eq!(std::fs::read(&shm).unwrap(), malformed);
    std::fs::write(&shm, index).unwrap();
    let mut attached = open(task).expect("open original draft after read-only SQLite closed");
    assert!(!wal.exists() && !shm.exists());
    assert_eq!(std::fs::read(&db_path).unwrap(), original);
    let mut competing = open(task).unwrap();
    assert!(attached.view().attachments);
    assert!(!attached.view().journal_available);
    assert_eq!(
        attached.append_journal(deadline()),
        Err(ColdComposerError::Unsupported)
    );
    attached
        .save_text("Saved natively 🌙", "plan", deadline())
        .unwrap();
    assert!(attached.view().attachments);
    assert_eq!(
        competing.save_text("overwritten", "chat", deadline()),
        Err(ColdComposerError::Stale)
    );
    drop(attached);
    drop(competing);
    let mut browsed = open(other).unwrap();
    let mut initial = open(other).unwrap();
    assert_eq!(browsed.view().text, "");
    browsed.save_text("Temporary", "chat", deadline()).unwrap();
    browsed.save_text("", "chat", deadline()).unwrap();
    assert_eq!(
        initial.save_text("Outdated empty draft", "chat", deadline()),
        Err(ColdComposerError::Stale)
    );
    browsed
        .save_text("Unselected original draft", "chat", deadline())
        .unwrap();
    assert!(!browsed.view().journal_available);
    drop(browsed);
    node("change", project, task);
    let mut send = open(task).unwrap();
    assert!(
        send.view().journal_available,
        "saved text-only draft on the active local task"
    );
    let mut pre_submit = open(task).unwrap();
    let typed = "Journal Σ MONTH_2 İCAFÉ 月 ٣ 🌙 punctuation's";
    send.submit_journal(typed, deadline()).unwrap();
    assert_eq!(pre_submit.submit_journal(typed, deadline()), Err(ColdComposerError::Stale));
    assert_eq!(send.view().text, "");
    assert_eq!(
        send.append_journal(deadline()),
        Err(ColdComposerError::Unsupported)
    );
    drop(send);
    node("verify", project, task);
    let mut empty = open(task).unwrap();
    assert!(empty.view().journal_supported);
    assert!(!empty.view().journal_available);
    empty.submit_journal("Typed from an empty draft", deadline()).unwrap();
    drop(empty);
    node("verify-empty-submit", project, task);
    let expected: String = serde_json::from_slice(&node("prediction", project, task)).unwrap();
    assert_eq!(open(task).unwrap().view().prediction.as_ref().map(|(_, text)| *text), Some(expected.as_str()));
    assert!(open(other).unwrap().view().prediction.is_none());
    let write_task = |record: &str| {
        let mut db = rusqlite::Connection::open(&db_path).unwrap();
        let transaction = db.transaction().unwrap();
        transaction.execute("UPDATE tasks SET json=?1 WHERE id=?2", [record, task]).unwrap();
        transaction.execute("UPDATE app SET json=json_set(json,'$.task',json(?1)) WHERE id=1", [record]).unwrap();
        transaction.commit().unwrap();
    };
    let record: String = rusqlite::Connection::open(&db_path).unwrap()
        .query_row("SELECT json FROM tasks WHERE id=?1", [task], |row| row.get(0)).unwrap();
    let mut staged: serde_json::Value = serde_json::from_str(&record).unwrap();
    assert!(open(task).unwrap().review_prediction(deadline()).unwrap().is_none());
    staged["mode"] = "muse".into();
    staged["runOptions"]["model"] = serde_json::Value::Null;
    let history = staged["messages"].as_array_mut().unwrap();
    history.splice(0..0, (0..160).map(|i| serde_json::json!({"role":"user","id":format!("older-{i}"),"text":"Earlier question"})));
    write_task(&staged.to_string());
    let prediction = open(task).unwrap().review_prediction(deadline()).unwrap().unwrap();
    assert_eq!(prediction.reply_id(), "completed-local-reply");
    let unchanged = std::fs::read(&db_path).unwrap();
    crate::windows_services::VerifiedMuseExecutable::with_inert_saved_turn(|image, selection| {
        let cancelled = std::sync::atomic::AtomicBool::new(false);
        let text = crate::process::OrdinaryWorker::run_composer_prediction(
            &prediction, &image, selection, &cancelled).unwrap().unwrap();
        assert_eq!(text, "Please implement the reviewed plan.");
        assert_eq!(crate::process::OrdinaryWorker::composer_prediction(
            &prediction, &image, selection, &cancelled,
            || cancelled.store(true, std::sync::atomic::Ordering::Release)),
            Err(crate::process::SavedTurnError::Stale));
        assert!(cancelled.load(std::sync::atomic::Ordering::Acquire));
        assert!(crate::process::OrdinaryWorker::run_composer_prediction(
            &prediction, &image, selection, &cancelled).is_err());
    });
    assert_eq!(std::fs::read(&db_path).unwrap(), unchanged);
    staged["request"] = "Changed context after review".into();
    write_task(&staged.to_string());
    assert!(!prediction.is_current(deadline()));
    staged["recentContext"]["stagedDigest"] = "a".repeat(64).into();
    write_task(&staged.to_string());
    assert!(open(task).unwrap().view().prediction.is_none());
    write_task(&record);
    assert!(open(task).unwrap().view().prediction.is_some());
    let expected: serde_json::Value = serde_json::from_slice(&node("seed-file-review",project,task)).unwrap();
    let mut picked = open(task).unwrap();
    let page = picked.file_page("file",0,deadline()).unwrap();
    assert_eq!(page.rows().len(),1);
    assert_eq!(page.rows()[0].path,expected[0]["path"].as_str().unwrap());
    assert_eq!(page.rows()[0].hash,expected[0]["hash"].as_str().unwrap());
    let root=Path::new(&projects).join("atelier 月");
    let source=root.join("included-file.md");
    let bytes=std::fs::read(&source).unwrap();
    std::fs::write(&source,b"changed after review").unwrap();
    assert!(picked.attach_reviewed_file(&page,0,deadline()).is_err());
    std::fs::write(&source,bytes).unwrap();
    let page = picked.file_page("file",0,deadline()).unwrap();
    picked.attach_reviewed_file(&page,0,deadline()).unwrap();
    assert!(picked.attach_reviewed_file(&page,0,deadline()).is_err());
    drop(picked);
    node("verify-attached",project,task);
    let mut picked=open(task).unwrap();
    let rows=picked.saved_file_rows().unwrap();
    picked.remove_saved_file(0,&rows[0],deadline()).unwrap();
    drop(picked);
    node("verify-detached",project,task);
    {
        let mut draft = open(task).unwrap();
        let prior = draft.view().text.clone();
        let text = "界".repeat(11_000);
        let pasted = root.join("pasted-text-42.txt");
        assert!(draft.attach_paste(42, &"a".repeat(24_000), deadline()).is_err());
        assert!(!pasted.exists());
        draft.attach_paste(42, &text, deadline()).unwrap();
        assert_eq!(std::fs::read_to_string(&pasted).unwrap(), text);
        let rows = draft.saved_file_rows().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "pasted-text-42.txt");
        draft.remove_saved_file(0, &rows[0], deadline()).unwrap();
        assert!(draft.saved_file_rows().unwrap().is_empty());
        assert_eq!(draft.view().text, prior);
        assert!(draft.attach_paste(42, "collision", deadline()).is_err());
        assert_eq!(std::fs::read_to_string(&pasted).unwrap(), text);
        std::fs::remove_file(&pasted).unwrap();
    }
    node("seed-control-text",project,task);
    {
        use super::super::ordinary_control_relay::{OrdinaryControlRelay,OrdinaryControlScope};
        let status=serde_json::json!({"selectedProjectId":project,"selectedTaskId":task});
        let relay=OrdinaryControlRelay::enable_scoped(profile.clone(),
            OrdinaryControlScope::SelectedChat{project:project.into(),task:task.into()},
            Arc::new(move |_,_|Some(status.clone()))).unwrap();
        node("compare-control-text",project,task);
        drop(relay);
    }
    node("future", project, task);
    assert!(matches!(open(task), Err(ColdComposerError::Unsupported)));
}
