use super::*;
use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};

pub(super) fn verify_identity(
    image: &VerifiedMuseExecutable,
    bytes: u64,
) -> Result<(), PlatformError> {
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    for f in [&image.file, &open_attributes(&image.path)?] {
        let facts = information(f)?;
        let meta = f.metadata().map_err(|_| PlatformError::Denied)?;
        if !meta.is_file()
            || meta.len() != bytes
            || facts.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
            || facts.nNumberOfLinks != 1
            || file_identity(&facts) != image.identity
        {
            return Err(PlatformError::Denied);
        }
    }
    Ok(())
}

fn frames(echo: bool) -> (String, String) {
    let captured = include_str!("../../../../../test/fixtures/native-mcp-startup.jsonl");
    let mut before = String::new();
    let mut after = String::new();
    let mut seen = false;
    let mut seq = [0u64; 2];
    for line in captured.lines() {
        let mut row: Value = serde_json::from_str(line).unwrap();
        let ty = row["payload_type"].as_str().unwrap().to_owned();
        if !matches!(
            ty.as_str(),
            "runtime.command.accepted"
                | "session.run.linked"
                | "run.model.configured"
                | "run.lifecycle.started"
                | "run.terminal.completed"
        ) && (echo
            || !matches!(
                ty.as_str(),
                "turn.input.user" | "run.output.delta" | "run.usage"
            ))
        {
            continue;
        }
        let kind = usize::from(row["stream"]["kind"] != "session");
        seq[kind] += 1;
        row["sequence"] = json!(seq[kind]);
        if ty == "run.model.configured" {
            row["payload"]["model_id"] = json!(if echo { "echo" } else { "fixture" });
            row["payload"]["provider_id"] = json!(if echo { "echo" } else { "meta" });
        }
        if ty == "turn.input.user" {
            row["payload"]["text"] = json!("Review this local note Ω.");
        }
        if matches!(ty.as_str(), "run.output.delta" | "run.terminal.completed") {
            row["payload"]["text"] = json!(if echo {
                "MUSEBENCH_FORMAT_PROBE_ONLY"
            } else {
                "Pinned inert answer Ω."
            });
        }
        let buffer = if seen { &mut after } else { &mut before };
        buffer.push_str(&row.to_string());
        buffer.push('\n');
        if ty == "turn.input.user" {
            seen = true;
        }
    }
    (before, after)
}

// The private chat window acknowledges both visible deltas before the
// terminal record. Preserve the original session, model and command IDs.
fn paced_chat_reply(answer: &str) -> [String; 3] {
    let mut parts: [String; 3] = Default::default();
    let mut index = 0;
    for line in answer.lines() {
        let mut row: Value = serde_json::from_str(line).unwrap();
        if row["payload_type"] == "run.output.delta" {
            let text = row["payload"]["text"].as_str().unwrap().to_owned();
            let (first, second) = text.split_at("Pinned inert".len());
            row["payload"]["text"] = json!(first);
            parts[0].push_str(&format!("{row}\n"));
            row["id"] = json!("native-chat-second-delta");
            row["payload"]["text"] = json!(second);
            index = 1;
        }
        if index != 0 && row["stream"]["kind"] == "session" {
            row["sequence"] = json!(row["sequence"].as_u64().unwrap() + 1);
        }
        parts[index].push_str(&format!("{row}\n"));
        if index == 1 {
            index = 2;
        }
    }
    parts
}

#[cfg(test)]
#[test]
fn paced_chat_reply_matches_restricted_parser() {
    use musebench_core::exec_events::{RestrictedMode, RestrictedTurnFold};
    let (start, answer) = frames(false);
    let [first, second, terminal] = paced_chat_reply(&answer);
    let mut fold = RestrictedTurnFold::new(RestrictedMode::ChatNoShell, None);
    for (frames, expected) in [
        (start, ""),
        (first, "Pinned inert"),
        (second, "Pinned inert answer Ω."),
        (terminal, "Pinned inert answer Ω."),
    ] {
        for line in frames.lines() {
            fold.accept(line.as_bytes()).unwrap();
        }
        assert_eq!(fold.received_text(), expected);
    }
    assert_eq!(fold.finish(0).unwrap()["terminal"], "completed");
}

impl VerifiedMuseExecutable {
    #[cfg(all(debug_assertions, feature="private-window-tests"))]
    #[doc(hidden)]
    pub fn with_private_window_saved_turn<T>(exercise:impl FnOnce(Arc<Self>,&str,&std::path::Path)->T)->T {
        let cwd=std::fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
        let base=std::fs::canonicalize(std::path::PathBuf::from(std::env::var_os("CARGO_TARGET_DIR").unwrap()).join("private-window-proofs")).unwrap();
        assert_eq!(cwd.parent().and_then(std::path::Path::parent),Some(base.as_path()));
        assert_eq!(cwd.file_name(),Some(std::ffi::OsStr::new("run")));
        Self::with_inert_saved_turn(|image,selection|{
            let folder=image.path.parent().unwrap().to_owned();
            exercise(image,selection,&folder)
        })
    }
    #[cfg(test)]
    pub(crate) fn expire_fixture_admission(&self) {
        assert!(self.inert_fixture_bytes.is_some());
        self.fixture_admission_expired.store(true, std::sync::atomic::Ordering::Release);
    }

    /// Compile only the bundled inert CLI and pin the freshly linked output.
    /// No caller-supplied executable, path, script or arguments are accepted.
    pub(crate) fn with_inert_saved_turn<T>(exercise: impl FnOnce(Arc<Self>, &str) -> T) -> T {
        let test_binary = std::env::current_exe().unwrap();
        let mut nonce = [0; 12];
        getrandom::fill(&mut nonce).unwrap();
        let parent = test_binary.parent().unwrap().parent().unwrap();
        let dir = parent.join(format!(
            "inert-saved-turn-{}-{:x}",
            std::process::id(),
            u128::from_le_bytes({
                let mut n = [0; 16];
                n[..12].copy_from_slice(&nonce);
                n
            })
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("inert-saved-turn.exe");
        let (echo, _) = frames(true);
        let (accepted, answer) = frames(false);
        let chat_reply = paced_chat_reply(&answer);
        let source = format!(
            "const ACCOUNT_FINGERPRINT:&str={:?};\nconst ECHO:&str={echo:?};\nconst ACCEPTED:&str={accepted:?};\nconst ANSWER:&str={answer:?};\nconst CHAT_REPLY:[&str;3]={chat_reply:?};\n{}",
            musebench_core::msp_handshake::FINGERPRINT,
            include_str!("../../../../../test/fixtures/native-inert-saved-turn.rs")
        );
        let compiler = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let mut child = Command::new(compiler)
            .args([
                "--crate-name",
                "musebench_inert_saved_turn",
                "--edition",
                "2024",
                "-C",
                "debuginfo=0",
                "-C",
                "strip=debuginfo",
                "-",
                "-o",
            ])
            .arg(&path)
            .current_dir(&dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(source.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let linked = std::fs::read(&path).unwrap();
        let digest = Sha256::digest(&linked);
        let parents = pin_parents(&path).unwrap();
        let mut file = open_file(&path, false, false).unwrap();
        let mut held = Vec::new();
        file.read_to_end(&mut held).unwrap();
        assert_eq!(Sha256::digest(&held), digest);
        let bytes = held.len() as u64;
        assert!(bytes > 0 && bytes < 10 * 1024 * 1024);
        const SELECTION: &str = "disposable-compiled-saved-turn-peer";
        let image = Self {
            release: &LEGACY,
            identity: file_identity(&information(&file).unwrap()),
            file,
            path: path.clone(),
            parents,
            selection: SELECTION.into(),
            epoch_current: Box::new(|| true),
            expires: Instant::now() + Duration::from_secs(180),
            inert_fixture_bytes: Some(bytes),
            fixture_admission_expired: false.into(),
        };
        image.checked_application_path(SELECTION).unwrap();
        eprintln!("Fixed inert saved-turn CLI SHA256 {digest:x}, {bytes} bytes");
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            exercise(Arc::new(image), SELECTION)
        }));
        // Remove only text/compiler outputs in this just-created private test directory.
        for entry in std::fs::read_dir(&dir).unwrap() {
            let entry = entry.unwrap();
            assert!(entry.file_type().unwrap().is_file());
            std::fs::remove_file(entry.path()).unwrap();
        }
        std::fs::remove_dir(&dir).unwrap();
        match result {
            Ok(v) => v,
            Err(err) => std::panic::resume_unwind(err),
        }
    }
}
