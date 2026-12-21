#[test]
#[ignore = "requires installed Windows offline English synthesis and desktop recognition"]
fn windows_speech_recognizes_original_synthetic_wave_without_opening_a_microphone() {
    use crate::windows_speech::{
        capture::{capture_wave, capture_window, SpeechCaptureError},
        installed_speech,
    };
    use std::{process::Command, sync::atomic::AtomicBool};
    let root = Fixture::new();
    let path = root.root.join("synthetic.wav");
    let admitted = std::thread::spawn(installed_speech)
        .join()
        .unwrap()
        .unwrap();
    assert!(admitted.recognizers > 0 && admitted.languages.iter().any(|s| s == "en-US"));
    let cancel = AtomicBool::new(false);
    assert_eq!(
        capture_window(0, &cancel, &AtomicBool::new(false), |_| panic!(
            "ineligible window"
        )),
        Err(SpeechCaptureError::Foreground)
    );
    let original = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-speech-synthetic.mjs")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        original.status.success(),
        "{}",
        String::from_utf8_lossy(&original.stderr)
    );
    let oracle: serde_json::Value = serde_json::from_slice(&original.stdout).unwrap();
    let mut chunks = Vec::new();
    capture_wave(&path, &cancel, |words| {
        chunks.push(words.to_owned());
        true
    })
    .unwrap();
    assert_eq!(chunks.join(" "), oracle["words"].as_str().unwrap());
    assert_eq!(
        chunks.join(" ").to_ascii_lowercase(),
        "the red folder is on the table"
    );
    println!(
        "Offline {} recognizer matched the original Windows engine on synthetic WAV text.",
        oracle["language"]
    );
}

#[test]
fn saved_speech_uses_original_recovery_keys_and_preserves_overflow_and_other_chats() {
    use crate::ordinary_profile::{
        ColdComposerError, OrdinarySavedComposer,
        SpeechRecoverySource::{Native, Renderer},
    };
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("speech-recovery").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let original = |script: &str, op: &str, project: &str, task: &str| {
        let result = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([script, op, &data, &projects, project, task])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        result.stdout
    };
    let seed: serde_json::Value = serde_json::from_slice(&original(
        "test/fixtures/native-cold-composer.mjs",
        "seed",
        "",
        "",
    ))
    .unwrap();
    let project = seed["projectId"].as_str().unwrap();
    let task = seed["taskId"].as_str().unwrap();
    let speech = |op| original("test/fixtures/native-saved-speech.mjs", op, project, task);
    speech("seed");
    let deadline = || Instant::now() + Duration::from_secs(8);
    let open = || OrdinarySavedComposer::open(profile.clone(), project, task, deadline()).unwrap();
    let mut composer = open();
    let mut native = composer.review_speech(Native, deadline()).unwrap();
    assert_eq!(native.text(), Some("Saved native speech"));
    let other = OrdinarySavedComposer::open(
        profile.clone(),
        project,
        seed["other"].as_str().unwrap(),
        deadline(),
    )
    .unwrap();
    assert!(matches!(
        native.discard(&other, deadline()),
        Err(ColdComposerError::Stale)
    ));
    native
        .insert(&mut composer, "Original text", "chat", deadline())
        .unwrap();
    assert_eq!(composer.view().text, "Original text Saved native speech");
    assert_eq!(native.text(), Some("Saved native speech"));
    assert!(native
        .insert(&mut composer, "Original text", "chat", deadline())
        .is_err());
    native.retire_inserted(&composer, deadline()).unwrap();
    assert_eq!(native.text(), None);
    native
        .retain_text(&composer, "Typed transcript", deadline())
        .unwrap();
    drop(native);
    drop(composer);
    let mut composer = open();
    let mut native = composer.review_speech(Native, deadline()).unwrap();
    assert_eq!(native.text(), Some("Typed transcript"));
    native.discard(&composer, deadline()).unwrap();
    drop(native);
    let mut legacy = composer.review_speech(Renderer, deadline()).unwrap();
    assert_eq!(legacy.text(), Some("A🧭 final"));
    speech("race");
    assert!(matches!(
        legacy.discard(&composer, deadline()),
        Err(ColdComposerError::Stale)
    ));
    let mut legacy = composer.review_speech(Renderer, deadline()).unwrap();
    legacy
        .insert(&mut composer, &"x".repeat(15997), "plan", deadline())
        .unwrap();
    assert!(legacy.inserted());
    assert_eq!(legacy.remaining_units(), 8);
    legacy.retire_inserted(&composer, deadline()).unwrap();
    assert_eq!(legacy.text(), Some("🧭 final"));
    drop(legacy);
    drop(composer);
    speech("verify");
}
