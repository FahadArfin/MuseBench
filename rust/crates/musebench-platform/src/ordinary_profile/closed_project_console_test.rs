// Disposable project fixture; the direct Node check runs only when this test is invoked.
#[::core::prelude::v1::test]
fn reviewed_console_provides_tty_input_and_cleans_up() {
    use crate::ordinary_profile::SavedProjectChecks;
    use crate::process::ManagedTerminalInput;
    use crate::windows_services::VerifiedGoalNode;
    use serde_json::Value;
    use std::{process::Command, sync::atomic::{AtomicBool, Ordering}, time::{Duration, Instant}};

    let f = short_git_fixture();
    let profile = Arc::new(f.create("db").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let image = Path::new("C:/Program Files/nodejs/node.exe");
    let selection = "reviewed-console-tty-fixture";
    let node = Arc::new(VerifiedGoalNode::pinned_fixture(image, selection).unwrap());
    let seed = Command::new(image)
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-cold-project-checks.mjs", "seed", &data])
        .arg(f.root.join("db/projects")).arg(&projects).output().unwrap();
    assert!(seed.status.success(), "isolated seed failed: {}", String::from_utf8_lossy(&seed.stderr));
    let project: Value = serde_json::from_slice(&seed.stdout).unwrap();
    let project_id = project["project"].as_str().unwrap();
    let task = project["task"].as_str().unwrap();
    fs::write(Path::new(project["root"].as_str().unwrap()).join("one.mjs"), r#"
        import { createInterface } from 'node:readline';
        if (!process.stdin.isTTY || !process.stdout.isTTY) process.exit(8);
        process.exitCode = 9;
        process.stdout.write('console initialising\nTTY=' + String(process.stdin.isTTY) + '\nREADY-CONSOLE\n');
        const rl = createInterface({ input: process.stdin, terminal: false });
        process.stdin.resume();
        rl.once('line', line => {
            process.stdout.write('ANSWER=' + line + '\n');
            rl.close();
            process.exitCode = process.stdin.isTTY && line === 'console-fixture-answer' ? 0 : 7;
        });
    "#).unwrap();
    let until = || Instant::now() + Duration::from_secs(20);
    let review = |name: &str| SavedProjectChecks::inspect(profile.clone(), project_id, Some(task), until())
        .unwrap().review_script(name, node.clone(), selection, until()).unwrap();
    let approved = review("one");
    assert!(approved.supports_terminal_input());
    let input = ManagedTerminalInput::reviewed_console();
    let stop = AtomicBool::new(false);
    let ready = AtomicBool::new(false);
    let observed = AtomicBool::new(false);
    let tty = AtomicBool::new(false);
    let result = std::thread::scope(|scope| {
        let sender = scope.spawn(|| {
            let deadline = until();
            while !(input.ready() && ready.load(Ordering::Acquire)) {
                if input.closed() || Instant::now() >= deadline {
                    stop.store(true, Ordering::Release);
                    return false;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            if !input.send_line("console-fixture-answer") {
                stop.store(true, Ordering::Release);
                return false;
            }
            true
        });
        let outcome = approved.run_interactive(&stop, Duration::from_secs(25), &input,
            |_, text, _| {
                if text.contains("TTY=true") { tty.store(true, Ordering::Release); }
                if text.contains("READY-CONSOLE") { ready.store(true, Ordering::Release); }
                if text.contains("ANSWER=console-fixture-answer") { observed.store(true, Ordering::Release); }
            });
        let sent=sender.join().unwrap();
        let result=outcome.expect("reviewed console check must finish");
        assert!(sent,"console not ready, status {}, tty {}, prompt {}",result.status,tty.load(Ordering::Acquire),ready.load(Ordering::Acquire));
        result
    });
    assert!(tty.load(Ordering::Acquire), "Node stdin must be a TTY");
    assert!(observed.load(Ordering::Acquire), "Node must receive the line");
    assert!(input.closed() && !input.send_line("late"));
    assert!(!result.log.contains("console-fixture-answer"));
    let uri = url::Url::from_file_path(Path::new(&data).join("musebench.sqlite")).unwrap();
    let db = rusqlite::Connection::open_with_flags(
        format!("{uri}?immutable=1&mode=ro"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    ).unwrap();
    let saved: String = db.query_row("SELECT json FROM tasks WHERE id=?1", [task], |r| r.get(0)).unwrap();
    let saved: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(saved["check"]["id"], result.check_id);
    assert_eq!(saved["check"]["exitCode"], 0);
    assert_eq!(saved["check"]["cleanupConfirmed"], true);
    drop(db);

    let waiting = ManagedTerminalInput::reviewed_console();
    let stop = AtomicBool::new(false);
    let cancelled = review("waiting").run_interactive(&stop, Duration::from_secs(15), &waiting,
        |_, text, final_update| {
            if !final_update && text.contains("waiting check PID") { stop.store(true, Ordering::Release); }
        }).unwrap();
    assert_eq!(cancelled.status, "cancelled");
    assert!(waiting.closed() && !waiting.send_line("late"));
}
