#[test]
fn sites_generation_history_roundtrip() {
    use super::super::generation_history::SitesGenerationOwner;
    use std::time::{Duration, Instant};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("sites-generation").unwrap());
    let deadline = || Instant::now() + Duration::from_secs(30);
    let site = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let mut owner = SitesGenerationOwner::open(profile.clone()).unwrap();

    let first = owner.begin(site, "Fixture site", "Improve the layout", "Managed workspace prompt: Improve the layout", deadline()).unwrap();
    assert!(SitesGenerationOwner::open(profile.clone()).is_err());
    assert!(owner.begin(site, "Fixture site", "Duplicate", "Managed workspace prompt: Duplicate", deadline()).is_err());
    assert!(owner.finish(site, "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb", "completed", Some("Wrong turn"), deadline()).is_err());
    owner.finish(site, &first, "completed", Some("Layout updated"), deadline()).unwrap();
    assert!(owner.finish(site, &first, "completed", Some("Repeated completion"), deadline()).is_err());
    drop(owner);

    let mut owner = SitesGenerationOwner::open(profile.clone()).unwrap();
    let (_, manifest) = owner.read_manifest().unwrap();
    let association = manifest.record(site).unwrap().clone();
    let task = owner.read_transcript(&manifest, site, deadline()).unwrap().unwrap();
    assert_eq!(task["id"], association.task_id);
    assert!(task["messages"].as_array().unwrap().iter().any(|message| message["id"] == first && message["text"] == "Improve the layout"));
    assert!(task["messages"].as_array().unwrap().iter().any(|message| message["text"] == "Layout updated"));

    let failed = owner.begin(site, "Fixture site", "Change the type", "Managed workspace prompt: Change the type", deadline()).unwrap();
    owner.finish(site, &failed, "failed", Some("The edit failed"), deadline()).unwrap();
    let cancelled = owner.begin(site, "Fixture site", "Add a section", "Managed workspace prompt: Add a section", deadline()).unwrap();
    owner.finish(site, &cancelled, "cancelled", None, deadline()).unwrap();
    let current = owner.begin(site, "Fixture site", "Refresh the colours", "Managed workspace prompt: Refresh the colours", deadline()).unwrap();
    assert!(owner.finish(site, &cancelled, "completed", Some("Late result"), deadline()).is_err());
    owner.finish(site, &current, "completed", Some("Colours updated"), deadline()).unwrap();
    let interrupted = owner.begin(site, "Fixture site", "Update the footer", "Managed workspace prompt: Update the footer", deadline()).unwrap();
    drop(owner);

    let mut owner = SitesGenerationOwner::open(profile).unwrap();
    let (_, manifest) = owner.read_manifest().unwrap();
    let task = owner.read_transcript(&manifest, site, deadline()).unwrap().unwrap();
    assert!(task["runs"].as_array().unwrap().iter().any(|run| run["id"] == interrupted && run["status"] == "interrupted"));
    assert!(owner.finish(site, &interrupted, "completed", Some("Late result"), deadline()).is_err());
    let (_, manifest) = owner.read_manifest().unwrap();
    assert_eq!(manifest.record(site).unwrap().project_id, association.project_id);
    assert_eq!(manifest.record(site).unwrap().task_id, association.task_id);
    let task = owner.read_transcript(&manifest, site, deadline()).unwrap().unwrap();
    let runs = task["runs"].as_array().unwrap();
    for (id, status, display) in [
        (&first, "completed", "Improve the layout"),
        (&failed, "failed", "Change the type"),
        (&cancelled, "cancelled", "Add a section"),
        (&interrupted, "interrupted", "Update the footer"),
        (&current, "completed", "Refresh the colours"),
    ] {
        let run = runs.iter().find(|run| run["id"] == id.as_str()).unwrap();
        assert_eq!(run["status"], status);
        assert_eq!(run["prompt"], display);
    }
    assert!(!task["messages"].as_array().unwrap().iter().any(|message| message["text"] == "Late result"));
    assert!(owner.begin(site, "Fixture site", "Try again", "Managed workspace prompt: Try again", deadline()).is_err());
}

#[test]
fn sites_generation_original_reader_preserves_display_and_completed_run() {
    use super::super::generation_history::SitesGenerationOwner;
    use std::{process::Command, time::{Duration, Instant}};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("sites-generation-original-reader").unwrap());
    let deadline = || Instant::now() + Duration::from_secs(30);
    let site = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
    let mut owner = SitesGenerationOwner::open(profile.clone()).unwrap();
    let prompt = owner.begin(
        site, "Offline fixture",
        "Make the fixture layout responsive.",
        "Managed workspace instructions. User request: Make the fixture layout responsive.",
        deadline(),
    ).unwrap();
    owner.finish(site, &prompt, "completed", Some("Responsive layout saved locally."), deadline()).unwrap();
    let (_, manifest) = owner.read_manifest().unwrap();
    let task = manifest.record(site).unwrap().task_id.clone();
    drop(owner);

    // The original reader opens only this newly created test profile. The
    // real account/runtime remains disconnected and all request methods throw.
    let output = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-sites-generation-readback.mjs")
        .arg(profile.data_dir())
        .args([site, task.as_str(), prompt.as_str()])
        .output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let observed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(observed["taskId"], task);
    assert_eq!(observed["promptId"], prompt);
    assert_eq!(observed["user"], "Make the fixture layout responsive.");
    assert_eq!(observed["answer"], "Responsive layout saved locally.");
    assert_eq!(observed["status"], "completed");
}


#[test]
fn sites_interruption_acknowledgement_preserves_unknown_and_runtime_latch() {
    use super::super::generation_history::SitesGenerationOwner;
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("sites-interrupted-review").unwrap());
    let deadline = || Instant::now() + Duration::from_secs(30);
    let site = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let mut owner = SitesGenerationOwner::open(profile.clone()).unwrap();
    let id = owner.begin(site, "Fixture site", "Review this prompt", "Managed prompt", deadline()).unwrap();
    drop(owner);
    let mut owner = SitesGenerationOwner::open(profile.clone()).unwrap();
    let mut review = owner.review_interrupted(site, deadline()).unwrap().unwrap();
    assert_eq!(review.prompt_id, id);
    assert_eq!(review.display_prompt, "Review this prompt");
    assert_eq!(review.status, "interrupted");
    assert_eq!(review.token().len(), 64);
    assert!(owner.begin(site, "Fixture site", "Premature", "Premature", deadline()).is_err());
    drop(owner);
    let mut owner = SitesGenerationOwner::open(profile.clone()).unwrap();
    // A modified review cannot acknowledge the saved prompt.
    review.display_prompt = "Modified prompt".into();
    assert!(owner.acknowledge_interrupted(&review, deadline()).is_err());
    let review = owner.review_interrupted(site, deadline()).unwrap().unwrap();
    owner.acknowledge_interrupted(&review, deadline()).unwrap();
    assert!(owner.acknowledge_interrupted(&review, deadline()).is_err());
    let (_, manifest) = owner.read_manifest().unwrap();
    let (task, blocker) = owner.read_transcript_with_blocker(&manifest, site, deadline()).unwrap();
    assert!(blocker.is_none());
    assert!(task.unwrap()["runs"].as_array().unwrap().iter()
        .any(|run| run["id"] == id && run["status"] == "interrupted"));
    let next = owner.begin(site, "Fixture site", "New request", "New request", deadline()).unwrap();
    assert_ne!(id, next);
    owner.finish(site, &next, "unknown", None, deadline()).unwrap();

    let review = owner.review_interrupted(site, deadline()).unwrap().unwrap();
    *profile.sites_generation_unconfirmed.lock().unwrap() = true;
    owner.acknowledge_interrupted(&review, deadline()).unwrap();
    assert!(*profile.sites_generation_unconfirmed.lock().unwrap());
    assert!(owner.review_interrupted(site, deadline()).unwrap().is_none());
    let (_, manifest) = owner.read_manifest().unwrap();
    let (task, blocker) = owner.read_transcript_with_blocker(&manifest, site, deadline()).unwrap();
    assert!(blocker.is_some());
    assert!(task.unwrap()["runs"].as_array().unwrap().iter()
        .any(|run| run["id"] == next && run["status"] == "interrupted"));
    assert!(owner.begin(site, "Fixture site", "Blocked", "Blocked", deadline()).is_err());
}

#[test]
fn sites_controller_recovery_review_commits_exact_wal_and_preserves_unknown_receipt() {
    use super::super::generation_history::SitesGenerationOwner;
    use rusqlite::{config::DbConfig, Connection};
    use std::{fs, time::{Duration, Instant}};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("sites-controller-wal-recovery").unwrap());
    let deadline = || Instant::now() + Duration::from_secs(60);
    let site = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let mut owner = SitesGenerationOwner::open(profile.clone()).unwrap();
    let completed = owner.begin(site,"Recovery fixture","First request","Managed first request",deadline()).unwrap();
    owner.finish(site,&completed,"completed",Some("Saved answer"),deadline()).unwrap();
    let pending = owner.begin(site,"Recovery fixture","Interrupted request","Managed next request",deadline()).unwrap();
    drop(owner);

    // The synthetic database is already initialized by the actual native
    // owner. Leave a real committed WAL without closing it through checkpoint.
    // This exercises file capture and SQLite recovery without a CLI process.
    let generation = profile.data_dir().join("source-data").join("sites").join("generation");
    let controller = generation.join("controller");
    let main = controller.join("musebench.sqlite");
    let wal = controller.join("musebench.sqlite-wal");
    let shm = controller.join("musebench.sqlite-shm");
    let db = Connection::open(&main).unwrap();
    db.set_db_config(DbConfig::SQLITE_DBCONFIG_NO_CKPT_ON_CLOSE,true).unwrap();
    db.execute_batch("PRAGMA wal_autocheckpoint=0;PRAGMA synchronous=FULL").unwrap();
    assert_eq!(db.execute("UPDATE app SET json=json_set(json,'$.error','Fixture WAL marker') WHERE id=1",[]).unwrap(),1);
    db.close().unwrap();
    let original_main = fs::read(&main).unwrap();
    let original_wal = fs::read(&wal).unwrap();
    let original_shm = fs::read(&shm).ok();
    assert!(original_wal.len() > 32);

    let recovery_archives = || fs::read_dir(&generation).unwrap().map(|entry|entry.unwrap().path())
        .filter(|path|path.file_name().and_then(|name|name.to_str()).is_some_and(|name|name.starts_with("recovery-")))
        .collect::<Vec<_>>();
    assert!(recovery_archives().is_empty());

    let mut owner = SitesGenerationOwner::open(profile.clone()).unwrap();
    let cancelled = owner.review_controller_recovery(deadline()).unwrap().unwrap();
    let cancelled_token = cancelled.token().to_owned();
    assert_eq!(cancelled_token.len(),64);
    assert_eq!(recovery_archives().len(),1);
    assert_eq!(fs::read(&main).unwrap(),original_main);
    assert_eq!(fs::read(&wal).unwrap(),original_wal);
    assert_eq!(fs::read(&shm).ok(),original_shm);
    // Match the actor's cancellation order: the review drops while history
    // ownership is still retained, then the actor releases its owner.
    drop(cancelled);
    assert!(recovery_archives().is_empty());
    assert!(!generation.join("controller-recovery-pending.json").exists());
    assert_eq!(fs::read(&main).unwrap(),original_main);
    assert_eq!(fs::read(&wal).unwrap(),original_wal);
    assert_eq!(fs::read(&shm).ok(),original_shm);
    drop(owner);

    let mut owner = SitesGenerationOwner::open(profile.clone()).unwrap();
    let review = owner.review_controller_recovery(deadline()).unwrap().unwrap();
    assert_eq!(review.token().len(),64);
    assert_ne!(review.token(),cancelled_token);
    assert_eq!(recovery_archives().len(),1);
    assert_eq!(fs::read(&main).unwrap(),original_main);
    assert_eq!(fs::read(&wal).unwrap(),original_wal);
    assert_eq!(fs::read(&shm).ok(),original_shm);
    assert!(owner.begin(site,"Recovery fixture","Forbidden repeat","Forbidden repeat",deadline()).is_err());
    owner.commit_controller_recovery(review,deadline()).unwrap();
    assert!(!wal.exists() && !shm.exists());
    assert!(!generation.join("controller-recovery-pending.json").exists());
    let dos = profile.app_control_profile_path().unwrap().join("source-data")
        .join("sites").join("generation").join("controller").join("musebench.sqlite");
    let mut uri = url::Url::from_file_path(dos).unwrap();
    uri.set_query(Some("mode=ro&immutable=1"));
    let db = Connection::open_with_flags(uri.as_str(),rusqlite::OpenFlags::SQLITE_OPEN_URI |
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let marker: String = db.query_row("SELECT json_extract(json,'$.error') FROM app WHERE id=1",[],|row|row.get(0)).unwrap();
    assert_eq!(marker,"Fixture WAL marker");
    db.close().unwrap();

    let archives = recovery_archives();
    assert_eq!(archives.len(),1);
    let archive = archives[0].join("original");
    assert_eq!(fs::read(archive.join("musebench.sqlite")).unwrap(),original_main);
    assert_eq!(fs::read(archive.join("musebench.sqlite-wal")).unwrap(),original_wal);
    assert_eq!(fs::read(archive.join("musebench.sqlite-shm")).ok(),original_shm);
    assert!(archives[0].join("publication-complete.json").exists());

    let (_,manifest) = owner.read_manifest().unwrap();
    let (task,blocker) = owner.read_transcript_with_blocker(&manifest,site,deadline()).unwrap();
    let task = task.unwrap();
    assert!(blocker.is_some());
    assert!(task["runs"].as_array().unwrap().iter().any(|run|run["id"]==completed && run["status"]=="completed"));
    assert!(task["runs"].as_array().unwrap().iter().any(|run|run["id"]==pending && run["status"]=="interrupted"));
    assert_eq!(owner.review_interrupted(site,deadline()).unwrap().unwrap().prompt_id,pending);
    assert!(owner.review_controller_recovery(deadline()).unwrap().is_none());
    assert!(owner.begin(site,"Recovery fixture","Forbidden repeat","Forbidden repeat",deadline()).is_err());
}
