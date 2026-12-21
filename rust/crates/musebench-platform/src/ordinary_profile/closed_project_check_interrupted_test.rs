#[test]
fn ordinary_project_check_owner_exit_preserves_the_running_original_output() {
    use super::super::closed_code_composer::SavedProjectChecks;
    use crate::windows_services::VerifiedGoalNode;
    use rusqlite::{Connection, OpenFlags, OptionalExtension};
    use serde_json::Value;
    use std::sync::atomic::AtomicBool;
    use std::{
        ffi::c_void,
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let until = || Instant::now() + Duration::from_secs(12);
    let caps = "interrupted-project-check";
    const CONTROL: &str = "MUSEBENCH_ISOLATED_PROJECT_CHECK_PROCESS";
    if let Some(source) = std::env::var_os(CONTROL) {
        let marker = PathBuf::from(source);
        assert_eq!(marker.file_name().unwrap(), "child-check.json");
        let parent = marker.parent().unwrap();
        assert!(parent
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("a2-"));
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        assert_eq!(
            parent.parent().unwrap().canonicalize().unwrap(),
            checkout
                .join("artifacts/p3-ordinary-profile-tests")
                .canonicalize()
                .unwrap()
        );
        let seed: Value = serde_json::from_slice(&fs::read(&marker).unwrap()).unwrap();
        let profile = Arc::new(
            reopen_inner(
                &parent.join("db"),
                PolicySource::Test(parent.join("fake-local"), parent.join("fake-roaming")),
            )
            .unwrap(),
        );
        let checks = SavedProjectChecks::inspect(
            profile,
            seed["project"].as_str().unwrap(),
            seed["task"].as_str(),
            until(),
        )
        .unwrap();
        let node = Arc::new(
            VerifiedGoalNode::pinned_fixture(Path::new("C:/Program Files/nodejs/node.exe"), caps)
                .unwrap(),
        );
        let _ = checks
            .review_script("waiting", node, caps, until())
            .unwrap()
            .run(&AtomicBool::new(false), Duration::from_secs(60));
        panic!("the controlled host should be interrupted before the waiting check settles");
    }
    let f = Fixture::new();
    let profile = Arc::new(f.create("db").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, new_projects) = roots.work_rehome_paths().unwrap();
    let projects = f.root.join("db/projects");
    let original = |mode: &str, args: &[&str]| -> Value {
        let out = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-project-checks.mjs",
                mode,
                &data,
                projects.to_str().unwrap(),
                &new_projects,
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{mode}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let seed = original("seed", &[]);
    let task = seed["task"].as_str().unwrap();
    let project = seed["project"].as_str().unwrap();
    let marker = f.root.join("child-check.json");
    fs::write(&marker, serde_json::to_vec(&seed).unwrap()).unwrap();
    drop(roots);
    drop(profile);
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            std::thread::current().name().unwrap(),
            "--nocapture",
            "--test-threads=1",
        ])
        .env(CONTROL, &marker)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let end = until();
    let (id, node_pid) = loop {
        if let Some(exit) = child.try_wait().unwrap() {
            panic!("controlled host quit before saving output: {exit}");
        }
        let uri = format!(
            "file:{}?immutable=1&mode=ro",
            Path::new(&data)
                .join("musebench.sqlite")
                .to_str()
                .unwrap()
                .replace('\\', "/")
        );
        let row=Connection::open_with_flags(uri,OpenFlags::SQLITE_OPEN_READ_ONLY|OpenFlags::SQLITE_OPEN_URI)
            .ok().and_then(|db|db.query_row("SELECT id,body FROM captured_outputs WHERE task_id=? AND status='running' AND body LIKE 'waiting check PID %'",[task],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional().ok().flatten());
        if let Some((id, body)) = row {
            break (
                id,
                body.trim()
                    .strip_prefix("waiting check PID ")
                    .unwrap()
                    .parse::<u32>()
                    .unwrap(),
            );
        }
        if Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            panic!("no durable original output from the owned live check");
        }
        std::thread::sleep(Duration::from_millis(35));
    };
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(h: *mut c_void, ms: u32) -> u32;
    }
    let node = unsafe { OpenProcess(0x00100000, 0, node_pid) };
    assert!(!node.is_null());
    let node = unsafe { OwnedHandle::from_raw_handle(node) };
    assert_eq!(unsafe { WaitForSingleObject(node.as_raw_handle(), 0) }, 258);
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(
        unsafe { WaitForSingleObject(node.as_raw_handle(), 3000) },
        0,
        "managed check process must leave with its owning host"
    );
    let profile = Arc::new(
        reopen_inner(
            &f.root.join("db"),
            PolicySource::Test(f.local.clone(), f.roaming.clone()),
        )
        .unwrap(),
    );
    // A separately committed original draft shares the WAL with an unfinished
    // transaction. Its live connection must prevent any maintenance write.
    let mut writer = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args([
            "test/fixtures/native-cold-project-checks.mjs",
            "hold-wal",
            &data,
            projects.to_str().unwrap(),
            &new_projects,
            task,
            project,
            &id,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let ready = f.root.join("original-wal-ready.json");
    let end = until();
    while !ready.is_file() {
        if let Some(exit) = writer.try_wait().unwrap() {
            panic!("original WAL writer exited early: {exit}");
        }
        if Instant::now() >= end {
            let _ = writer.kill();
            let _ = writer.wait();
            panic!("original WAL writer did not commit");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(
        matches!(
            crate::process::OrdinaryWorker::open_bootstrap_sidebar(profile.clone(), until()),
            Err(_) | Ok(None)
        ),
        "a live original SQLite owner blocks native recovery"
    );
    writer.kill().unwrap();
    writer.wait().unwrap();
    let wal = Path::new(&data).join("musebench.sqlite-wal");
    assert!(fs::metadata(&wal).unwrap().len() > 32);
    // Damage a committed frame's rolling checksum only in this disposable image.
    // The original main and the unreconciled journal must survive refusal intact.
    let main_before = fs::read(Path::new(&data).join("musebench.sqlite")).unwrap();
    let valid_wal = fs::read(&wal).unwrap();
    let mut damaged = valid_wal.clone();
    damaged[32 + 16] ^= 0x40;
    fs::write(&wal, &damaged).unwrap();
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    assert!(SavedProjectChecks::recover_selected(&roots, project, task, until()).is_err());
    assert_eq!(fs::read(&wal).unwrap(), damaged);
    assert_eq!(
        fs::read(Path::new(&data).join("musebench.sqlite")).unwrap(),
        main_before
    );
    fs::write(&wal, valid_wal).unwrap();
    let sidebar = crate::process::OrdinaryWorker::open_bootstrap_sidebar(profile.clone(), until())
        .expect("normal initial sidebar recovers only the exited native check")
        .unwrap();
    assert_eq!(sidebar["active"]["taskId"], task);
    let uri = url::Url::from_file_path(Path::new(&data).join("musebench.sqlite")).unwrap();
    let db = Connection::open_with_flags(
        format!("{uri}?immutable=1&mode=ro"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .unwrap();
    assert_eq!(
        db.query_row(
            "SELECT status FROM captured_outputs WHERE task_id=?1 AND id=?2",
            rusqlite::params![task, id],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "interrupted"
    );
    assert_eq!(
        db.query_row(
            "SELECT json_extract(json,'$.error') FROM app WHERE id=1",
            [],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "Committed before the other writer exited."
    );
    assert_eq!(
        db.query_row(
            "SELECT json_extract(json,'$.text') FROM code_drafts WHERE draft_key=?",
            [format!("{project}:{task}")],
            |r| r.get::<_, String>(0)
        )
        .unwrap(),
        "Committed separately in the original WAL."
    );
    assert!(!wal.exists());
    assert!(!Path::new(&data).join("musebench.sqlite-shm").exists());
    drop(db);
    assert_eq!(original("interrupted", &[task, project, &id])["check"], id);
    let check = SavedProjectChecks::inspect(profile, project, Some(task), until())
        .expect("subsequent named check review remains available");
    let node = Arc::new(
        VerifiedGoalNode::pinned_fixture(Path::new("C:/Program Files/nodejs/node.exe"), caps)
            .unwrap(),
    );
    assert_eq!(
        check
            .review_script("one", node, caps, until())
            .unwrap()
            .run(&AtomicBool::new(false), Duration::from_secs(10))
            .unwrap()
            .status,
        "passed"
    );
}

#[test]
fn ordinary_project_check_stop_defers_changed_source_until_refresh() {
    use crate::ordinary_profile::{
        SavedCodeRefresh, SavedProjectChecks, SavedReportContent, SavedReportView,
    };
    use crate::windows_services::VerifiedGoalNode;
    use serde_json::Value;
    use std::{
        process::Command,
        sync::atomic::{AtomicBool, Ordering},
        time::{Duration, Instant},
    };

    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).unwrap();
    let root = std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join(format!("check-stop-{:032x}", u128::from_le_bytes(nonce)));
    fs::create_dir(&root).unwrap();
    let f = Fixture {
        local: root.join("fake-local"),
        roaming: root.join("fake-roaming"),
        root,
    };
    fs::create_dir(&f.local).unwrap();
    fs::create_dir(&f.roaming).unwrap();
    let profile = Arc::new(f.create("db").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let original = |phase: &str, args: &[&str]| -> Value {
        let output = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["test/fixtures/native-cold-project-checks.mjs", phase, &data])
            .arg(f.root.join("db/projects"))
            .arg(&projects)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{phase}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    };
    let seed = original("seed-stop-change", &[]);
    let project = seed["project"].as_str().unwrap();
    let task = seed["task"].as_str().unwrap();
    let guide = Path::new(seed["root"].as_str().unwrap()).join("guide.txt");
    let until = || Instant::now() + Duration::from_secs(15);
    let selection = "project-check-stop-change";
    let node = Arc::new(
        VerifiedGoalNode::pinned_fixture(Path::new("C:/Program Files/nodejs/node.exe"), selection)
            .unwrap(),
    );
    let check = SavedProjectChecks::inspect(profile.clone(), project, Some(task), until())
        .unwrap()
        .review_script("waiting", node, selection, until())
        .unwrap();
    let checked_revision = check.revision().to_owned();
    let stop = AtomicBool::new(false);
    let stopped = std::thread::scope(|s| {
        let waiter = s.spawn(|| {
            let limit = until();
            while fs::read_to_string(&guide).as_deref().ok() != Some("changed before stop\n") {
                assert!(Instant::now() < limit, "check did not edit the sample file");
                std::thread::sleep(Duration::from_millis(25));
            }
            stop.store(true, Ordering::Release);
        });
        let result = check.run(&stop, Duration::from_secs(20)).unwrap();
        waiter.join().unwrap();
        result
    });
    assert_eq!(stopped.status, "cancelled");
    let refreshed = SavedCodeRefresh::review(profile, project, Some(task), until())
        .unwrap()
        .apply(until())
        .unwrap();
    assert!(refreshed.check_stale);
    assert_ne!(refreshed.revision, checked_revision);
    assert_eq!(refreshed.changes.len(), 1);
    assert_eq!(refreshed.changes[0].path, "guide.txt");
    let SavedReportContent::Comparison { before, after } = refreshed
        .read_change(0, SavedReportView::Changes, 0, until())
        .unwrap()
    else {
        panic!("missing changed file comparison")
    };
    drop(refreshed);
    drop(roots);
    let confirmed = original("verify-stop-change", &[task, project, &stopped.check_id]);
    assert_eq!(confirmed["checkedRevision"], checked_revision);
    assert_eq!(confirmed["comparison"]["before"], before);
    assert_eq!(confirmed["comparison"]["after"], after);
    fs::write(
        f.root.join("original-stop-change.json"),
        confirmed.to_string(),
    )
    .unwrap();
    eprintln!(
        "Read back a stopped check and both file versions in {}",
        f.root.display()
    );
}

#[test]
fn managed_terminal_input_reviewed_node_echo_eof_cleanup_and_validation_fence() {
    use crate::ordinary_profile::SavedProjectChecks;
    use crate::process::ManagedTerminalInput;
    use crate::windows_services::VerifiedGoalNode;
    use rusqlite::{Connection, OpenFlags};
    use serde_json::Value;
    use std::{
        process::Command,
        sync::atomic::{AtomicBool, Ordering},
        time::{Duration, Instant},
    };

    let f = short_git_fixture();
    let profile = Arc::new(f.create("db").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let image = Path::new("C:/Program Files/nodejs/node.exe");
    let selection = "interactive-terminal-test";
    let node = Arc::new(VerifiedGoalNode::pinned_fixture(image, selection).unwrap());
    let seed = Command::new(image)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-project-checks.mjs", "seed", &data])
        .arg(f.root.join("db/projects"))
        .arg(&projects)
        .output()
        .unwrap();
    assert!(seed.status.success(), "isolated project seed failed");
    let project: Value = serde_json::from_slice(&seed.stdout).unwrap();
    let project_id = project["project"].as_str().unwrap();
    let task = project["task"].as_str().unwrap();
    let path = Path::new(project["root"].as_str().unwrap()).join("one.mjs");
    // Echo before EOF, then emit a separate completion marker. The synthetic
    // reply is absent from the script and source snapshot.
    fs::write(path, r#"
        process.stdin.setEncoding('utf8');
        let reply = '';
        process.stdout.write('ready\n');
        for await (const chunk of process.stdin) {
            reply += chunk;
            process.stdout.write(chunk);
        }
        process.stdout.write('EOF\n');
        if (!reply.endsWith('\n') || reply.split('\n').length !== 2) process.exitCode = 7;
    "#).unwrap();

    let until = || Instant::now() + Duration::from_secs(20);
    let inspect = || SavedProjectChecks::inspect(
        profile.clone(), project_id, Some(task), until(),
    ).unwrap();
    let review = |name: &str| inspect().review_script(name, node.clone(), selection, until()).unwrap();
    inspect().save_validation(&["one".into()], until()).unwrap();
    let validation = inspect().review_validation(node.clone(), selection, until()).unwrap();
    assert!(!validation.supports_terminal_input());
    drop(validation);

    const LINE: &str = "fixture-interactive-line-🧭";
    let approved = review("one");
    assert!(approved.supports_terminal_input());
    let input = ManagedTerminalInput::default();
    let stop = AtomicBool::new(false);
    let prompt = AtomicBool::new(false);
    let echoed = AtomicBool::new(false);
    let finished = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        let sender = scope.spawn(|| {
            let deadline = until();
            while !(input.ready() && prompt.load(Ordering::Acquire)) {
                if input.closed() || Instant::now() >= deadline {
                    stop.store(true, Ordering::Release);
                    panic!("the owned Node job did not accept input");
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            assert!(input.send_line(LINE));
            // Require a live reply before releasing stdin. A buffered transcript
            // delivered only after exit must not satisfy this assertion.
            while !echoed.load(Ordering::Acquire) {
                if input.closed() || Instant::now() >= deadline {
                    stop.store(true, Ordering::Release);
                    panic!("the child did not echo the line before EOF");
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            input.request_eof();
        });
        let result = approved.run_interactive(
            &stop, Duration::from_secs(25), &input,
            |_, text, final_update| {
                if !final_update && text.contains("ready\n") {
                    prompt.store(true, Ordering::Release);
                }
                if !final_update && text.contains(LINE) {
                    echoed.store(true, Ordering::Release);
                }
                if final_update && text.ends_with("EOF\n") && text.matches(LINE).count() == 1 {
                    finished.store(true, Ordering::Release);
                }
            },
        ).expect("interactive check must settle");
        sender.join().unwrap();
        result
    });
    assert!(finished.load(Ordering::Acquire));
    assert!(input.closed() && !input.send_line("late"));
    assert!(!result.log.contains(LINE));
    assert!(result.log.contains("not saved"));
    assert_eq!(inspect().profile_result(0), Some(("stale", true)));

    // Read back the real closed profile from disk. Assert against both saved
    // copies, the receipt and captured_outputs, not just the returned log.
    let uri = url::Url::from_file_path(Path::new(&data).join("musebench.sqlite")).unwrap();
    let db = Connection::open_with_flags(
        format!("{uri}?immutable=1&mode=ro"),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    ).unwrap();
    let (app, stored, body): (String, String, String) = db.query_row(
        "SELECT a.json,t.json,o.body FROM app a JOIN tasks t ON t.id=?1
         JOIN captured_outputs o ON o.task_id=t.id AND o.id=?2 WHERE a.id=1",
        rusqlite::params![task, result.check_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    ).unwrap();
    drop(db);
    assert!([&app, &stored, &body].iter().all(|s| !s.contains(LINE)));
    assert_eq!(body, result.log);
    let saved: Value = serde_json::from_str(&stored).unwrap();
    let state: Value = serde_json::from_str(&app).unwrap();
    let check = &saved["check"];
    assert_eq!(check["id"], result.check_id);
    assert_eq!(check["exitCode"], 0);
    assert_eq!(check["cleanupConfirmed"], true);
    assert!(check.get("nativeCheckOwner").is_none());
    assert_eq!(check["status"], "stale");
    assert_eq!(check["log"], result.log);
    assert_eq!(saved["checkReceipts"].as_array().unwrap().last(), Some(check));
    assert_eq!(SavedProjectChecks::missing_validation(
        &saved, &state["activeProject"], check["revision"].as_str().unwrap(),
    ).unwrap(), vec!["one".to_owned()]);

    // A new approved command cannot reuse the previous mailbox. An independent
    // Job can still be cancelled while its private writer remains open.
    assert!(review("waiting").run_interactive(
        &stop, Duration::from_secs(5), &input, |_, _, _| {},
    ).is_err());
    let waiting = ManagedTerminalInput::default();
    let cancelled = review("waiting").run_interactive(
        &stop, Duration::from_secs(12), &waiting,
        |_, text, final_update| {
            if !final_update && text.contains("waiting check PID") {
                stop.store(true, Ordering::Release);
            }
        },
    ).unwrap();
    assert_eq!(cancelled.status, "cancelled");
    assert!(waiting.closed() && !waiting.send_line("late"));
    assert!(!cancelled.log.contains("waiting check PID"));
    let resumed = review("two").run(&AtomicBool::new(false), Duration::from_secs(12)).unwrap();
    assert_eq!(resumed.status, "passed");
    assert!(resumed.log.contains("second step"));
}
