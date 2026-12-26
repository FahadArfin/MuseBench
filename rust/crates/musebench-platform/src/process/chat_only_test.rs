use super::*;
use serde_json::json;

// Offline 1.5.5-R11585.1 echo, replacing only identifiers and timestamps.
const ECHO: &str = include_str!("chat_only_echo.jsonl");

#[test]
fn chat_only_exact_probe_excludes_tools_and_requires_one_response() {
    assert!(verify_echo(ECHO.as_bytes()));
    for bad in [
        ECHO.replace("model.unknown.response", "tool.read_file"),
        ECHO.replace("task.lifecycle.completed", "task.lifecycle.unknown"),
        ECHO.replace("run.output.delta", "tool.result"),
        ECHO.replace("not_applicable", "approval_required"),
        ECHO.replace("MUSEBENCH_FORMAT_PROBE_ONLY", "OTHER"),
        ECHO.replace("\"calls\":1", "\"calls\":2"),
        ECHO.lines().take(12).collect::<Vec<_>>().join("\n"),
    ] {
        assert!(!verify_echo(bad.as_bytes()));
    }
}

#[test]
fn chat_only_accepts_only_the_owned_meta_response_lifecycle() {
    let mut frames = ECHO
        .replace("model.unknown.response", "model.meta.response")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    let mut scheduled = frames[6].clone();
    scheduled["payload_type"] = json!("task.lifecycle.scheduled");
    scheduled["payload"]["event"]["kind"] = json!("scheduled");
    frames.insert(7, scheduled);
    let mut model = frames[1].clone();
    model["payload_type"] = json!("run.model.configured");
    model["payload"]["kind"] = json!("run_model_configured");
    model["payload"]["provider_id"] = json!("meta");
    frames.insert(2, model);
    let accepts = |frames: &[Value]| {
        let mut guard = Response::meta(PROBE);
        frames
            .iter()
            .all(|row| guard.accept(row.to_string().as_bytes()).is_ok())
            && guard.finished()
    };
    let mut empty = Response::meta(PROBE);
    assert!(!empty.finished() && !empty.has_records());
    empty.accept(frames[0].to_string().as_bytes()).unwrap();
    assert!(!empty.finished() && empty.has_records());
    assert!(accepts(&frames));
    for (row, field, value) in [
        (2, "/payload/provider_id", "echo"),
        (3, "/payload/prompt", "unreviewed text"),
        (6, "/payload/event/task_kind", "tool.write_file"),
        (8, "/payload/event/kind", "output"),
        (9, "/payload/event/operation", "tool:read_file"),
        (10, "/payload/task_id", "another-task"),
        (11, "/payload_type", "tool.result"),
    ] {
        let mut bad = frames.clone();
        *bad[row].pointer_mut(field).unwrap() = json!(value);
        assert!(!accepts(&bad));
    }
    frames.insert(10, frames[9].clone());
    assert!(!accepts(&frames));
}

#[test]
fn chat_only_only_the_trusted_setup_diagnostic_is_eligible() {
    let path = Path::new(r"C:\runner.exe");
    let setup = "backend=windows_elevated\nstatus=setup_required\nreason=sandbox users are not ready\nrunner_path=C:\\runner.exe\nrunner_trusted=true\nrunner_version_matches=true\nsandbox_users_ready=false\ncapabilities_ready=false\nrestricted_network_required=true\nwfp_ready=false\ndiagnostic=sandbox_users_missing:required Windows sandbox users are missing or stale\n";
    assert!(valid_sandbox_result(1, setup, path));
    assert!(valid_sandbox_result(
        1,
        &setup.replace(r"C:\runner.exe", r"\\?\C:\runner.exe"),
        path
    ));
    assert!(!valid_sandbox_result(0, setup, path));
    assert!(!valid_sandbox_result(2, setup, path));
    assert!(!valid_sandbox_result(
        1,
        setup,
        Path::new(r"C:\different.exe")
    ));
    for bad in [
        setup.replace("runner_trusted=true", "runner_trusted=false"),
        setup.replace(
            "runner_version_matches=true",
            "runner_version_matches=false",
        ),
        setup.replace("restricted_network_required=true", ""),
        setup.replace("setup_required", "unavailable"),
        format!("{setup}status=setup_required"),
        format!("{setup}diagnostic=untrusted_runner"),
    ] {
        assert!(!valid_sandbox_result(1, &bad, path));
    }
}

#[test]
fn chat_only_probe_and_provider_share_the_same_limits() {
    let cwd = Path::new(r"C:\scratch space");
    let proof = arguments(cwd, false).unwrap();
    let provider = arguments(cwd, true).unwrap();
    assert_eq!(
        proof,
        format!(
            "{} \"--\" \"{PROBE}\"",
            provider.replace("\"meta\"", "\"echo\"")
        )
    );
    for required in [
        "\"--preset\" \"empty\"",
        "\"--permission-profile\" \":read-only\"",
        "--disable-shell",
        "--disable-write",
        "--disable-web-tools",
        "--no-session-log",
        "run.toolset=[]",
        "hooks={}",
        "managed_hooks_path=null",
        "\"--max-model-steps\" \"1\"",
    ] {
        assert!(provider.contains(required));
    }
    assert!(!provider.contains("--disable-sandbox"));
    assert!(!provider.contains("--trust-workspace"));
}

#[test]
#[ignore = "requires installed signed Meta CLI 1.5.5-R11585.1, offline echo only"]
fn chat_only_installed_offline_echo() {
    use super::super::{
        run_probe, saved_chat_readiness_with_progress, ExecProbe, Probe, SavedChatReadiness,
    };
    use crate::ordinary_profile::{
        disposable_migration_profile, ExecConfig, NativeBillingMode, OrdinarySourceRoots,
    };
    use crate::windows_services::RetainedFiles;
    use std::{
        fs,
        path::PathBuf,
        sync::Arc,
        time::{Duration, Instant, SystemTime, UNIX_EPOCH},
    };
    let files = RetainedFiles::new();
    let mut grants = files.grant_store(|| 1);
    let image = files
        .consume_installed_chat_cli(&mut grants, "offline-echo", "draft-1".into(), || true)
        .unwrap();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    // Windows TEMP can have ACLs that make it an invalid sandbox ancestor.
    // Use a fresh native test profile under a trusted writable parent instead.
    let parent = std::env::var_os("MUSEBENCH_DISPOSABLE_PARENT")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    assert!(parent.is_absolute());
    let name = format!("musebench-chat-only-{}-{nonce}", std::process::id());
    let root = parent.join(&name);
    let expected_root = fs::canonicalize(&parent).unwrap().join(name);
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("fake-local")).unwrap();
    fs::create_dir(root.join("fake-roaming")).unwrap();
    let roots =
        OrdinarySourceRoots::prepare(Arc::new(disposable_migration_profile(&root))).unwrap();
    let cwd = roots.projects_dir().join("empty project");
    fs::create_dir(&cwd).unwrap();
    let workspace = roots.model_workspace(cwd.to_str().unwrap()).unwrap();
    let config = ExecConfig::acquire_saved_chat(&roots, workspace).unwrap();
    let cwd = config.cwd();
    let profile = config.cli();
    assert_eq!(profile.billing_mode(), NativeBillingMode::Cli);
    assert!(profile.provider_api_key().is_none());
    assert!(profile.home().join(".local/share/muse").is_dir());
    let current = || config.revalidate().is_ok() && image.is_current_for("draft-1");
    let deadline = || Instant::now() + Duration::from_secs(25);
    let readiness = |chat_only| {
        let mut stages = Vec::new();
        let result = saved_chat_readiness_with_progress(
            &image,
            "draft-1",
            profile,
            cwd,
            deadline(),
            current,
            chat_only,
            |stage| stages.push(stage),
        );
        (result, stages)
    };
    // Exercise the same version, read-only sandbox check and policy gates as
    // a saved chat. Only the trusted setup error can enable the second path.
    let expected = [
        "Checking the selected Muse CLI version…",
        "Checking Windows sandbox readiness…",
        "Checking managed Muse settings…",
        "Checking restricted command execution…",
    ];
    let (normal, stages) = readiness(false);
    match normal.unwrap_or_else(|_| panic!("normal readiness failed at {:?}", stages.last())) {
        SavedChatReadiness::SetupRequired => {
            assert_eq!(stages, expected[..3]);
            let (explicit, stages) = readiness(true);
            assert!(
                matches!(explicit, Ok(SavedChatReadiness::Ready)),
                "chat-only readiness failed at {:?}",
                stages.last()
            );
            assert_eq!(stages, expected);
        }
        SavedChatReadiness::Ready => {
            // A machine that already has its sandbox must reject this fallback.
            assert_eq!(stages, expected);
            let (explicit, stages) = readiness(true);
            assert!(matches!(explicit, Err(ProcessError::Rejected)));
            assert_eq!(stages, expected[..2]);
            // Still verify the strict offline echo on those machines.
            let (_, out) = run_probe(
                &image,
                image.checked_chat_or_version_path("draft-1").unwrap(),
                profile,
                cwd,
                deadline(),
                current,
                Probe::Exec(ExecProbe::ChatOnlyEcho),
                |_| Ok(()),
            )
            .unwrap();
            assert!(verify_echo(&out));
        }
    }
    // Exercise sessionless model discovery and the non-refreshing sign-in
    // check on an empty, unbilled home. Never log in or submit a prompt.
    if std::env::var("MUSEBENCH_TEST_SIGNED_CATALOG").as_deref() == Ok("1") {
        let ((mut handshake, catalog), _) = run_probe(
            &image,
            image.checked_chat_or_version_path("draft-1").unwrap(),
            profile,
            cwd,
            deadline(),
            current,
            Probe::Catalog,
            |io| io.read_model_catalog(),
        )
        .expect("sessionless model discovery");
        handshake.eof().unwrap();
        handshake.finish(true).unwrap();
        // An empty catalog is valid. The provider can choose the model.
        assert!(catalog.code_projection().unwrap()["models"].is_array());
        let receipt =
            super::super::read_account(&image, "draft-1", profile, false, deadline(), current)
                .expect("sessionless sign-in check");
        assert_eq!(
            receipt.state,
            crate::process::NativeAccountState::NotLoggedIn
        );
    }
    assert!(config.revalidate().is_ok());
    drop(config);
    drop(roots);
    assert_eq!(root.parent(), Some(parent.as_path()));
    assert_eq!(fs::canonicalize(&root).unwrap(), expected_root);
    fs::remove_dir_all(root).unwrap();
}
