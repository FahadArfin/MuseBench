#[test]
fn copied_pins_process_exit_preserves_publication_boundary() {
    use crate::ordinary_profile::{PersonalPinsPublication, PortableMetaChatPins, SavedMetaChatPins};
    use crate::windows_services::PersonalPinsExportFolder;
    use std::io::Write;
    use std::process::{Command, Stdio};
    const CHILD: &str = "MUSEBENCH_PINS_EXIT_FIXTURE";
    let bytes = br#"{"version":1,"accounts":{}}"#;
    if let Ok(stage) = std::env::var(CHILD) {
        let stage: u8 = stage.parse().unwrap();
        assert!(matches!(stage, 1 | 2));
        let fixture = Fixture::new();
        let profile = Arc::new(fixture.create("pins-exit-profile").unwrap());
        let source = fixture.root.join("selected-copy.json");
        fs::write(&source, bytes).unwrap();
        let reviewed = PortableMetaChatPins::review_selected_copy(std::fs::File::open(&source).unwrap()).unwrap();
        let parent = fixture.root.join("pins-output");
        fs::create_dir(&parent).unwrap();
        let folder = PersonalPinsExportFolder::for_fixture(&parent).unwrap();
        let saved = SavedMetaChatPins::open(profile).unwrap();
        println!("PINS_EXIT_FIXTURE={}", fixture.root.display());
        std::io::stdout().flush().unwrap();
        super::super::ordinary_pins_transfer::pins_publication_exit_for_child_fixture(stage);
        let _ = saved.export_portable(&reviewed, &folder, &PersonalPinsPublication::new(), || true);
        panic!("publication fault did not exit");
    }
    for stage in [1u8, 2] {
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", std::thread::current().name().unwrap(), "--nocapture", "--test-threads=1"])
            .env(CHILD, stage.to_string()).stdin(Stdio::null()).output().unwrap();
        assert_eq!(child.status.code(), Some(86 + stage as i32));
        let stdout = String::from_utf8(child.stdout).unwrap();
        let raw = stdout.lines().find_map(|line| line.split_once("PINS_EXIT_FIXTURE=").map(|(_, p)| p))
            .expect("child fixture path");
        let fixture = PathBuf::from(raw).canonicalize().unwrap();
        let artifacts = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../artifacts/p3-ordinary-profile-tests").canonicalize().unwrap();
        assert!(fixture.starts_with(artifacts));
        assert_eq!(fs::read(fixture.join("selected-copy.json")).unwrap(), bytes);
        assert!(!fixture.join("pins-exit-profile/source-data/meta-chat-pins.json").exists());
        let mut entries = fs::read_dir(fixture.join("pins-output")).unwrap();
        let root = entries.next().unwrap().unwrap().path();
        assert!(entries.next().is_none());
        let name = root.file_name().unwrap().to_str().unwrap();
        let id = name.strip_prefix("MuseBench-Personal-Pins-").unwrap();
        let payload = root.join("stages").join(id).join("data/meta-chat-pins.json");
        if stage == 1 {
            assert!(!payload.exists());
            assert!(crate::storage::review_local_migration_source(&root).is_err());
        } else {
            assert_eq!(fs::read(payload).unwrap(), bytes);
            let review = crate::storage::review_local_migration_source(&root).unwrap();
            assert_eq!(review.choices().len(), 1);
            assert_eq!(review.choices()[0].id, "personal-pins");
        }
    }
}

#[test]
fn portable_pins_export_preserves_bytes_and_cancellation_removes_payload() {
    use std::cell::Cell;
    use crate::ordinary_profile::{PersonalPinsPublication, SavedMetaChatPins};
    use crate::windows_services::PersonalPinsExportFolder;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("pin-export-profile").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let saved = SavedMetaChatPins::open(profile).unwrap();
    assert!(matches!(saved.preview_portable(), Err("missing")));
    fs::write(roots.data_dir().join("meta-chat-pins.json"), b"not json").unwrap();
    assert!(matches!(saved.preview_portable(), Err("invalid")));
    let bytes = format!(r#"{{"version":1,"accounts":{{"meta:{}":[{{"title":"Test","label":"Test chat","path":"/c/example"}}]}}}}"#, "a".repeat(64)).into_bytes();
    fs::write(roots.data_dir().join("meta-chat-pins.json"), &bytes).unwrap();
    let reviewed = saved.prepare_portable().unwrap();
    assert_eq!(reviewed.bytes, bytes);
    assert_eq!((reviewed.account_count, reviewed.pin_count), (1, 1));
    let parent = fixture.root.join("pin-export-output");
    fs::create_dir(&parent).unwrap();
    let folder = PersonalPinsExportFolder::for_fixture(&parent).unwrap();
    for stop in [2, 3, 4] {
        let calls = Cell::new(0);
        let outcome = saved.export_portable(&reviewed, &folder, &PersonalPinsPublication::new(), || {
            calls.set(calls.get() + 1);
            calls.get() < stop
        });
        assert_eq!(calls.get(), stop, "export exited before cancellation: {outcome:?}");
        assert!(outcome.is_err());
        for entry in fs::read_dir(&parent).unwrap() {
            let root = entry.unwrap().path();
            assert!(!root.join("migration-fixture.json").exists());
            let stages = root.join("stages");
            if stages.exists() {
                for stage in fs::read_dir(stages).unwrap() {
                    assert!(!stage.unwrap().path().join("data/meta-chat-pins.json").exists());
                }
            }
        }
    }
    // Cancel exactly at the final current check. The gate must reject the
    // subsequent publication claim and the delete-pending payload must vanish.
    let gate = PersonalPinsPublication::new();
    let calls = Cell::new(0);
    assert!(saved.export_portable(&reviewed, &folder, &gate, || {
        calls.set(calls.get() + 1);
        if calls.get() == 4 { assert!(gate.cancel()); }
        true
    }).is_err());
    assert_eq!(calls.get(), 4);
    for entry in fs::read_dir(&parent).unwrap() {
        let root = entry.unwrap().path();
        assert!(!root.join("migration-fixture.json").exists());
        let stages = root.join("stages");
        if stages.exists() {
            for stage in fs::read_dir(stages).unwrap() {
                assert!(!stage.unwrap().path().join("data/meta-chat-pins.json").exists());
            }
        }
    }
    let name = saved.export_portable(&reviewed, &folder, &PersonalPinsPublication::new(), || true).unwrap();
    let id = name.strip_prefix("MuseBench-Personal-Pins-").unwrap();
    let root = parent.join(&name);
    assert_eq!(fs::read(root.join("stages").join(id).join("data/meta-chat-pins.json")).unwrap(), bytes);
    assert_eq!(fs::read(root.join("migration-fixture.json")).unwrap(), br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#);
}

#[test]
fn pin_publication_and_cancellation_have_one_winner() {
    use crate::ordinary_profile::PersonalPinsPublication;
    let cancelled = PersonalPinsPublication::new();
    assert!(cancelled.cancel());
    assert!(!cancelled.begin_publication());
    let publishing = PersonalPinsPublication::new();
    assert!(publishing.begin_publication());
    assert!(!publishing.cancel());
}

#[test]
fn copied_pins_stage_exact_snapshot_without_changing_the_active_store() {
    use crate::ordinary_profile::{PersonalPinsPublication, PortableMetaChatPins, SavedMetaChatPins};
    use crate::windows_services::PersonalPinsExportFolder;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("copied-pin-profile").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let live = roots.data_dir().join("meta-chat-pins.json");
    let active = br#"{"version":1,"accounts":{}}"#;
    fs::write(&live, active).unwrap();
    let saved = SavedMetaChatPins::open(profile).unwrap();
    let bytes = format!(r#"{{"version":1,"accounts":{{"meta:{}":[{{"title":"Test","label":"Test chat","path":"/c/example"}}]}}}}"#, "a".repeat(64)).into_bytes();
    let copy = fixture.root.join("external-copy.json");
    fs::write(&copy, &bytes).unwrap();
    let reviewed = PortableMetaChatPins::review_selected_copy(std::fs::File::open(&copy).unwrap()).unwrap();
    assert!(reviewed.is_selected_copy());
    assert_eq!((reviewed.account_count, reviewed.pin_count), (1, 1));
    // Selecting a replacement after review cannot alter the admitted snapshot.
    fs::write(&copy, active).unwrap();
    let parent = fixture.root.join("pin-transfer-output");
    fs::create_dir(&parent).unwrap();
    let folder = PersonalPinsExportFolder::for_fixture(&parent).unwrap();
    let name = saved.export_portable(&reviewed, &folder, &PersonalPinsPublication::new(), || true).unwrap();
    let id = name.strip_prefix("MuseBench-Personal-Pins-").unwrap();
    let path = parent.join(&name).join("stages").join(id).join("data/meta-chat-pins.json");
    assert_eq!(fs::read(path).unwrap(), bytes);
    assert_eq!(fs::read(live).unwrap(), active);
    assert_eq!(fs::read(copy).unwrap(), active);
}

#[test]
fn pin_write_distinguishes_stale_basis_and_failure_after_replacement() {
    use crate::ordinary_profile::SavedMetaChatPins;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("checked-pins").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let account = format!("meta:{}", "a".repeat(64));
    let original = format!(r#"{{"version":1,"accounts":{{"{account}":[{{"title":"Test","label":"Test chat","path":"/c/example"}}]}}}}"#);
    fs::write(roots.data_dir().join("meta-chat-pins.json"), original.as_bytes()).unwrap();
    let pins = SavedMetaChatPins::open(profile).unwrap();
    let reviewed = pins.read(&account).unwrap();
    let row = &reviewed["rows"][0];
    let wire = serde_json::json!({"titleUtf16":row["title"].as_str().unwrap().encode_utf16().collect::<Vec<_>>(),
        "labelUtf16":row["label"].as_str().unwrap().encode_utf16().collect::<Vec<_>>(),"path":row["path"]});
    let id = row["id"].as_str().unwrap();
    assert_eq!(pins.set_reviewed_checked(&account, "stale", &wire, id, false), Err(false));
    assert_eq!(fs::read(roots.data_dir().join("meta-chat-pins.json")).unwrap(), original.as_bytes());
    super::super::personal_pins::fail_after_pin_replace_for_fixture();
    assert_eq!(pins.set_reviewed_checked(&account, reviewed["basis"].as_str().unwrap(), &wire, id, false), Err(true));
    // The acknowledgement failed after publication; read the store before any retry.
    assert!(pins.read(&account).unwrap()["rows"].as_array().unwrap().is_empty());
}
