//! Retains two freshly allocated destinations. The original readers acknowledge
//! each closed image before this process may roll it back.
#[cfg(windows)]
fn read_checkpoint_line(reader: &mut impl std::io::BufRead) -> std::io::Result<String> {
    use std::io::{BufRead, Error, ErrorKind, Read};
    const MAX_CHECKPOINT_BYTES: u64 = 1024;
    let mut line = String::new();
    reader.take(MAX_CHECKPOINT_BYTES + 1).read_line(&mut line)?;
    if line.len() > MAX_CHECKPOINT_BYTES as usize || !line.ends_with('\n') {
        return Err(Error::new(ErrorKind::InvalidData, "invalid publisher checkpoint line"));
    }
    Ok(line)
}

#[cfg(all(test, windows))]
mod checkpoint_line_tests {
    use super::read_checkpoint_line;
    use std::io::Cursor;

    #[test]
    fn bounded_checkpoint_line_rejects_truncated_and_oversized_input() {
        assert_eq!(read_checkpoint_line(&mut Cursor::new(b"{}\n")).unwrap(), "{}\n");
        assert!(read_checkpoint_line(&mut Cursor::new(b"{}" )).is_err());
        let mut exact = vec![b'x'; 1023];
        exact.push(b'\n');
        assert_eq!(read_checkpoint_line(&mut Cursor::new(exact)).unwrap().len(), 1024);
        let mut oversized = vec![b'x'; 1024];
        oversized.push(b'\n');
        assert!(read_checkpoint_line(&mut Cursor::new(oversized)).is_err());
    }
}

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use musebench_platform::{
        ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
        ordinary_profile::create_empty_migration_destination_for_sources,
        storage::{
            prepare_local_migration_batch, prepare_local_rollback, review_local_migration_source,
        },
    };
    use serde_json::{json, Value};
    use std::os::windows::process::CommandExt;
    use std::{
        io::{self, BufReader, Write},
        path::PathBuf,
        process::{Child, Command, Stdio},
    };
    struct OwnedChild(Child);
    impl OwnedChild {
        fn wait_bounded(&mut self) -> io::Result<std::process::ExitStatus> {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            loop {
                if let Some(status) = self.0.try_wait()? { return Ok(status); }
                if std::time::Instant::now() >= deadline {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "publisher exit unconfirmed"));
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        fn stop_and_confirm(&mut self) -> io::Result<()> {
            if self.0.try_wait()?.is_some() { return Ok(()); }
            if let Err(error) = self.0.kill() {
                if self.0.try_wait()?.is_none() { return Err(error); }
            }
            self.wait_bounded().map(|_| ())
        }
    }
    impl Drop for OwnedChild {
        fn drop(&mut self) {
            // Emergency fallback for unwinding. Ordinary errors use the
            // explicit, bounded stop_and_confirm path below.
            let _ = self.stop_and_confirm();
        }
    }
    fn fresh(n: usize) -> Result<String, Box<dyn std::error::Error>> {
        let mut b = vec![0; n];
        getrandom::fill(&mut b).map_err(|_| "entropy unavailable")?;
        Ok(b.iter().map(|v| format!("{v:02x}")).collect())
    }
    fn announce(v: Value) -> io::Result<()> {
        println!("{v}");
        io::stdout().flush()
    }
    // Read on a dedicated thread so an abandoned proof controller cannot
    // hold the publisher open indefinitely. Only complete lines count.
    let (send, replies) = std::sync::mpsc::sync_channel(0);
    std::thread::Builder::new().name("migration-ack".into()).spawn(move || {
        let mut input = io::stdin().lock();
        while let Ok(line) = read_checkpoint_line(&mut input) {
            if send.send(line).is_err() { break; }
        }
    })?;
    let ack = |token: &str| {
        replies.recv_timeout(std::time::Duration::from_secs(120)).is_ok_and(|line| {
            let body = line.strip_suffix('\n').unwrap_or(&line);
            !token.is_empty() && body.strip_suffix('\r').unwrap_or(body) == token
        })
    };
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    let checkpoint = if args.last().is_some_and(|arg| arg.starts_with("--interrupt-after=")) {
        let option = args.pop().ok_or("missing checkpoint")?;
        Some(option.strip_prefix("--interrupt-after=").ok_or("invalid checkpoint")?
            .parse::<usize>().map_err(|_| "invalid checkpoint")?)
    } else { None };
    if !(7..=8).contains(&args.len()) {
        return Err("Expected mode, allocated parent and five or six reviewed fixture exports".into());
    }
    let path = PathBuf::from(&args[1]);
    if !path.is_absolute() || !path.is_dir() {
        return Err("Expected an absolute fixture directory".into());
    }
    let paths = args[2..].iter().map(PathBuf::from).collect::<Vec<_>>();
    let total = paths.len();
    if checkpoint.is_some() && args[0] != "--original-batch-fixture" {
        return Err("Checkpoint is only available for the original batch fixture".into());
    }
    let checkpoint = checkpoint.unwrap_or(total - 1);
    if !(1..=total).contains(&checkpoint) {
        return Err("Checkpoint must be between one and the source count".into());
    }
    let mut sources = Vec::new();
    for p in &paths {
        sources.push(review_local_migration_source(p)?);
    }
    // The rollback lock and independent verifier use these ordered stores.
    let expected = ["finance-local", "appearance-and-typing", "sites-local", "work:", "code-detached", "personal-pins"];
    for (index, source) in sources.iter().enumerate() {
        let choices = source.choices();
        if !choices.iter().any(|choice| if index == 3 { choice.id.starts_with(expected[index]) } else { choice.id == expected[index] }) {
            return Err("Expected Finance, Preferences, Sites, Work, Code, then optional Personal pins".into());
        }
    }
    if args[0] == "--publish-owned" {
        let owner = std::env::var("MUSEBENCH_BATCH_PROOF_OWNER")?;
        if !path
            .file_name()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s == format!("MuseBench-Native-{owner}"))
            || !ack(&owner)
        {
            return Err("Publisher allocation was not acknowledged".into());
        }
        let ready = prepare_local_migration_batch(sources, &path)?;
        let ids = ready
            .choices()
            .iter()
            .map(|c| c.id.clone())
            .collect::<Vec<_>>();
        ready.commit_with_progress(&ids, |n, total| {
            announce(json!({"member":n,"total":total})).is_ok() && ack(&owner)
        })?;
        return Ok(());
    }
    if args[0] != "--original-batch-fixture" || path.read_dir()?.next().is_some() {
        return Err("Expected an empty disposable proof parent".into());
    }
    let fixture_roots = sources
        .iter()
        .map(|s| {
            s.source_snapshot()
                .parent()
                .and_then(|p| p.parent())
                .ok_or("invalid stage")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let fixture_roots = fixture_roots
        .into_iter()
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    drop(sources);
    for interrupt in [false, true] {
        let nonce = fresh(16)?;
        let destination = path.join(format!("MuseBench-Native-{nonce}"));
        let args = [
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            destination.to_str().ok_or("path")?.to_owned(),
        ];
        let generation = fresh(16)?;
        let claim = zeroize::Zeroizing::new(fresh(32)?);
        let intent = OrdinaryLaunchIntent::parse(
            &args,
            UnverifiedOwnerClaim {
                generation: Some(&generation),
                capability: Some(&claim),
            },
        )?;
        let fixtures = fixture_roots
            .iter()
            .map(|p| p.as_path())
            .collect::<Vec<_>>();
        create_empty_migration_destination_for_sources(
            intent.profile_request(),
            intent.scope(),
            &fixtures,
        )?;
        let mut child = OwnedChild(Command::new(std::env::current_exe()?)
            .creation_flags(0x08000000)
            .arg("--publish-owned")
            .arg(&destination)
            .args(&paths)
            .env("MUSEBENCH_BATCH_PROOF_OWNER", &nonce)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?);
        let count = if interrupt { checkpoint } else { total };
        let exchange = (|| -> Result<(), Box<dyn std::error::Error>> {
            let mut input = child.0.stdin.take().ok_or("publisher stdin")?;
            let mut events = BufReader::new(child.0.stdout.take().ok_or("publisher stdout")?);
            // A silent publisher cannot block the supervising fixture indefinitely.
            let (send_event, receive_event) = std::sync::mpsc::sync_channel(1);
            std::thread::Builder::new().name("migration-events".into()).spawn(move || {
                loop {
                    let line = read_checkpoint_line(&mut events);
                    let failed = line.is_err();
                    if send_event.send(line).is_err() || failed { break; }
                }
            })?;
            writeln!(input, "{nonce}")?;
            input.flush()?;
            for i in 1..=count {
                let line = receive_event.recv_timeout(std::time::Duration::from_secs(120))
                    .map_err(|_| "publisher checkpoint timed out or disconnected")??;
                let event: Value = serde_json::from_str(&line)?;
                if event != json!({"member":i,"total":total}) {
                    return Err("publisher checkpoint mismatch".into());
                }
                if interrupt && i == count {
                    child.0.kill()?;
                } else {
                    writeln!(input, "{nonce}")?;
                    input.flush()?;
                }
            }
            drop(input);
            if child.wait_bounded()?.success() == interrupt {
                return Err("publisher exit mismatch".into());
            }
            Ok(())
        })();
        if let Err(error) = exchange {
            return match child.stop_and_confirm() {
                Ok(()) => Err(error),
                Err(cleanup) => Err(format!("{error}; publisher cleanup unconfirmed: {cleanup}").into()),
            };
        }
        announce(
            json!({"phase":"read","profile":destination,"interrupt":interrupt,"members":count,"token":nonce}),
        )?;
        if !ack(&nonce) {
            return Err("Original readback was not acknowledged".into());
        }
        let review = prepare_local_rollback(&destination)?;
        announce(
            json!({"phase":"edit","profile":destination,"interrupt":interrupt,"token":nonce,"remaining":review.remaining_files(),"complete":review.is_complete()}),
        )?;
        if !ack(&nonce) {
            return Err("Fixture edit was not acknowledged".into());
        }
        match review.commit() {
            Err(e) if e.0 == "CONFLICT" => {}
            _ => return Err("Stale rollback must preserve all stores".into()),
        }
        announce(
            json!({"phase":"stale","profile":destination,"interrupt":interrupt,"token":nonce}),
        )?;
        if !ack(&nonce) {
            return Err("Restored fixture was not acknowledged".into());
        }
        // Hold a published file without delete sharing to interrupt rollback.
        // At the first checkpoint only Finance has been published.
        use std::os::windows::fs::OpenOptionsExt;
        let review = prepare_local_rollback(&destination)?;
        let pinned = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(destination.join(if interrupt && checkpoint == 1 {
                "source-data/finance/finance.bin"
            } else {
                "source-data/settings-local-storage.json"
            }))?;
        match review.commit() {
            Err(e) if e.0 == "CONFLICT" => {}
            _ => return Err("The second reader must interrupt the owned rollback".into()),
        }
        drop(pinned);
        let resumed = prepare_local_rollback(&destination)?;
        announce(
            json!({"phase":"rollback-blocked","profile":destination,"interrupt":interrupt,"token":nonce,
                "remaining":resumed.remaining_files(),"folders":resumed.remaining_directories(),"complete":resumed.is_complete()}),
        )?;
        if !ack(&nonce) {
            return Err("Partial rollback was not independently acknowledged".into());
        }
        resumed.commit()?;
        let finished = prepare_local_rollback(&destination)?;
        if !finished.is_complete() || finished.remaining_files() != 0 || finished.remaining_directories() != 0 {
            return Err("Completed rollback reported live outputs".into());
        }
        finished.commit()?;
        announce(json!({"phase":"rolled-back","profile":destination,"interrupt":interrupt}))?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This original fixture requires Windows");
    std::process::exit(1);
}
