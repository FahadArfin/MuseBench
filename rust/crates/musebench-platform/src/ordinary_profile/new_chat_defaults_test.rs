#[test]
fn voice_call_preferences_round_trip_without_enabling_dictation() {
    use crate::ordinary_profile::SavedAppearance;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("voice-call").unwrap());
    let review = SavedAppearance::read(profile.clone()).unwrap();
    let mut next = review.value.clone();
    assert!(!next.voice_call.headphones && !next.voice_call.retain);
    next.voice_call.output = "Test headset".into();
    next.voice_call.headphones = true;
    next.voice_call.language = 2;
    next.voice_call.duration = 1;
    next.voice_call.rain = true;
    review.save(&next).unwrap();
    let saved = SavedAppearance::read(profile).unwrap();
    assert_eq!(saved.value, next);
    assert!(!saved.value.windows_dictation);
}

#[test]
fn native_alert_tone_and_windows_dictation_are_opt_in() {
    use crate::ordinary_profile::SavedAppearance;
    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("alert-tone").unwrap());
    let review=SavedAppearance::read(profile.clone()).unwrap();
    assert!(!review.value.windows_dictation);
    assert_eq!(review.value.notification_tone,"system");
    let mut next=review.value.clone();
    next.notification_tone="ripple".into();
    next.notification_intensity="soft".into();
    next.windows_dictation=true;
    review.save(&next).unwrap();
    let saved=SavedAppearance::read(profile).unwrap();
    assert_eq!(saved.value,next);
    next.notification_tone="arbitrary.wav".into();
    assert!(saved.save(&next).is_err());
}

#[test]
fn saved_new_chat_defaults_round_trip_through_original_settings_and_controller() {
    use crate::ordinary_profile::{OrdinarySavedNavigation, SavedAppearance};
    use std::{
        path::Path,
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("new-chat-defaults").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let run = |action: &str, args: &[&str]| {
        let output = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-new-chat-defaults.mjs",
                action,
                &data,
                &projects,
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let seeded = run("seed", &[]);
    let project = seeded["project"].as_str().unwrap();
    let original = seeded["original"].as_str().unwrap();
    let review = SavedAppearance::read(profile.clone()).unwrap();
    assert_eq!(
        (
            &*review.value.chat_defaults.reasoning,
            &*review.value.chat_defaults.approval
        ),
        ("xhigh", "auto")
    );
    let mut next = review.value.clone();
    assert!(!review.value.notify_completion && !review.value.notify_attention && review.value.notification_sound);
    assert!(review.value.auto_preview_files);
    assert!(!review.value.muse_predictions);
    next.auto_preview_files = false;
    next.muse_predictions = true;
    next.notify_completion = true;
    next.notify_attention = true;
    next.notification_sound = false;
    next.chat_defaults.reasoning = "minimal".into();
    next.chat_defaults.approval = "ask".into();
    let saved = review.save(&next).unwrap();
    assert!(!SavedAppearance::read(profile.clone()).unwrap().value.auto_preview_files);
    assert!(review.save(&next).is_err());
    let deadline = || Instant::now() + Duration::from_secs(6);
    let manual = OrdinarySavedNavigation::create_with_defaults(
        profile.clone(),
        project,
        Some(original),
        "Local follow-up",
        false,
        &saved.value.chat_defaults,
        deadline(),
    )
    .unwrap();
    let muse = OrdinarySavedNavigation::create_with_defaults(
        profile,
        project,
        Some(&manual),
        "Disconnected follow-up",
        true,
        &saved.value.chat_defaults,
        deadline(),
    )
    .unwrap();
    assert_eq!(run("verify", &[original, &manual, &muse]), true);
}
