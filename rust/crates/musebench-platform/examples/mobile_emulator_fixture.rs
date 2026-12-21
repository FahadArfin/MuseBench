//! Windows-only Android interoperability fixture. Uses the ordinary Rust TLS host
//! and a fresh synthetic Code catalog. The action sink never starts Muse or GPUI.
#[cfg(windows)]
mod fixture {
    use musebench_platform::{
        ordinary_admission::{OrdinaryLaunchIntent, RuntimeOwnerScope, UnverifiedOwnerClaim},
        ordinary_profile::{MobileCodeRequest, MobilePairingHost, OrdinaryProfile},
    };
    use rusqlite::{Connection, params};
    use serde_json::{Value, json};
    use std::{
        fs,
        io::{self, Read, Write},
        os::windows::fs::MetadataExt,
        path::{Path, PathBuf},
        sync::{Arc, mpsc},
        time::{Duration, Instant},
    };

    const TASK: &str = "chat-one";
    const PROJECT: &str = "emulator-project";
    const UPDATED: &str = "2026-01-01T00:00:00.000Z";
    const ACTIVITY: &str = "isolated-native-emulator-fixture";
    const TEXT: &str = "Hello from emulator";

    fn directory(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_dir() || metadata.file_attributes() & 0x400 != 0 {
            return Err("Fixture directory is not a plain local directory".into());
        }
        Ok(())
    }

    fn fixture_root() -> Result<PathBuf, Box<dyn std::error::Error>> {
        // The executable accepts no profile, path, command or provider arguments.
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let checkout = manifest.ancestors().nth(3).ok_or("Missing checkout")?;
        if !checkout.join("rust/Cargo.toml").is_file() || !checkout.join("package.json").is_file() {
            return Err("Missing fixture checkout".into());
        }
        for ancestor in checkout.ancestors() {
            directory(ancestor)?;
        }
        let artifacts = checkout.join("artifacts");
        if !artifacts.exists() { fs::create_dir(&artifacts)?; }
        directory(&artifacts)?;
        let mut random = [0; 16];
        getrandom::fill(&mut random).map_err(|_| "Fixture entropy unavailable")?;
        let nonce: String = random.iter().map(|b| format!("{b:02x}")).collect();
        let root = artifacts.join(format!("native-mobile-emulator-{nonce}"));
        fs::create_dir(&root)?;
        directory(&root)?;
        Ok(root)
    }

    fn seed(profile: &OrdinaryProfile) -> Result<(), Box<dyn std::error::Error>> {
        profile.revalidate()?;
        let source = profile.app_control_profile_path()?.join("source-data");
        let project = profile.app_control_profile_path()?.join("projects").join("emulator-project");
        directory(&source)?;
        directory(project.parent().ok_or("Missing project parent")?)?;
        fs::create_dir(&project)?;
        let project = json!({"id": PROJECT, "name": "Emulator project", "root": project.to_str().ok_or("Invalid project path")?});
        let task = json!({"id": TASK, "projectId": PROJECT, "title": "Emulator chat", "updatedAt": UPDATED, "mode": "muse"});
        let app = json!({"activeProject": project, "task": task, "projects": [project], "tasks": [task]});
        let file = source.join("musebench.sqlite");
        // Exclusive creation rejects an existing file, reparse leaf or stale catalog.
        drop(fs::OpenOptions::new().write(true).create_new(true).open(&file)?);
        let db = Connection::open_with_flags(file, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.execute_batch("CREATE TABLE app(id INTEGER PRIMARY KEY CHECK(id=1),json TEXT NOT NULL);
CREATE TABLE projects(id TEXT PRIMARY KEY,json TEXT NOT NULL);
CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL);
CREATE TABLE chat_history(seq INTEGER PRIMARY KEY AUTOINCREMENT,task_id TEXT NOT NULL,message_id TEXT NOT NULL,role TEXT NOT NULL,text TEXT NOT NULL,metadata TEXT NOT NULL,UNIQUE(task_id,message_id));")?;
        db.execute("INSERT INTO app VALUES(1,?1)", [app.to_string()])?;
        db.execute("INSERT INTO projects VALUES(?1,?2)", params![PROJECT, project.to_string()])?;
        db.execute("INSERT INTO tasks VALUES(?1,?2)", params![TASK, task.to_string()])?;
        let metadata = json!({"id":"fixture-message", "role":"assistant", "at":UPDATED});
        db.execute("INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?1,?2,?3,?4,?5)",
            params![TASK, "fixture-message", "assistant", "Isolated native history", metadata.to_string()])?;
        db.close().map_err(|_| "Fixture catalog close failed")?;
        profile.revalidate()?;
        Ok(())
    }

    pub fn run() -> Result<(), Box<dyn std::error::Error>> {
        if std::env::args_os().len() != 1 { return Err("No arguments supported".into()); }
        let root = fixture_root()?;
        let profile_path = root.join("profile");
        let path = profile_path.to_str().ok_or("Invalid fixture profile path")?.replace('/', "\\");
        let intent = OrdinaryLaunchIntent::parse(&["--ordinary-code".into(), "--new-native-data-dir".into(), path],
            UnverifiedOwnerClaim { generation: Some("native-mobile-emulator-fixture"), capability: Some("0000000000000000000000000000000000000000000000000000000000000000") })?;
        let profile = Arc::new(OrdinaryProfile::create(intent.profile_request(), RuntimeOwnerScope::OrdinaryCodeCliOwned)?);
        // The real listener creates/retains the source roots. No invitation is
        // available and sharing is disabled until the synthetic catalog is ready.
        let host = MobilePairingHost::start(profile.clone()).map_err(|_| "Could not start native pairing listener")?;
        seed(&profile)?;
        let inventory = OrdinaryProfile::mobile_code_inventory(profile.clone(), Instant::now() + Duration::from_secs(5))?;
        if inventory["selectedTaskId"] != TASK { return Err("Fixture catalog was not readable".into()); }
        host.set_code_sharing(true);
        let invitation = host.invite().map_err(|_| "Could not issue fixture invitation")?;
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "{}", json!({"kind":"native-mobile-fixture-ready", "pairLink":invitation.link()}))?;
        stdout.flush()?;
        drop(stdout);
        drop(invitation);
        // EOF on the adapter-owned pipe or the hard deadline ends this fixture.
        let (stop, stopped) = mpsc::channel();
        std::thread::spawn(move || { let _ = io::stdin().read(&mut [0u8; 1]); let _ = stop.send(()); });
        let deadline = Instant::now() + Duration::from_secs(900);
        let mut count = 0u32;
        let mut normal_shutdown = false;
        while Instant::now() < deadline && host.is_running() {
            if stopped.try_recv().is_ok() { normal_shutdown = true; break; }
            // Drain a bounded batch so the pipe and hard deadline always get checked.
            for _ in 0..16 {
                let Some(request) = host.next_code_request() else { break; };
                match request {
                    MobileCodeRequest::State { mut inventory, reply } => {
                        for row in inventory["chats"].as_array_mut().ok_or("Fixture inventory changed")? {
                            row["busy"] = Value::Bool(false);
                            row["status"] = json!("idle");
                        }
                        inventory["busy"] = json!(false);
                        inventory["needsAttention"] = json!(false);
                        inventory["notice"] = Value::Null;
                        inventory["testCommandCount"] = json!(count);
                        reply.reply_with_activity(inventory, Some(ACTIVITY.into()));
                    }
                    MobileCodeRequest::Chat { page, reply } => reply.reply(page),
                    MobileCodeRequest::Command { kind, task, project, updated, text, receipt } => {
                        if kind == "send" && task == TASK && project == PROJECT && updated == UPDATED
                            && text.as_deref() == Some(TEXT) && receipt.owns_profile(&profile)
                            && receipt.permits(&kind, &project, &task, text.as_deref())
                            && receipt.snapshot_matches(ACTIVITY) && receipt.authorized() {
                            count += 1;
                            receipt.completed();
                        } else {
                            receipt.failed("Fixture rejected this action.");
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if host.stop_and_check_delivery() || !normal_shutdown || count != 1 { return Err("Fixture command count or receipt delivery failed".into()); }
        Ok(())
    }
}

fn main() {
    #[cfg(windows)]
    if fixture::run().is_err() {
        // Never disclose an invitation, token, or raw local profile record.
        eprintln!("Native mobile emulator fixture failed.");
        std::process::exit(1);
    }
    #[cfg(not(windows))]
    {
        eprintln!("The native mobile fixture requires Windows.");
        std::process::exit(1);
    }
}
