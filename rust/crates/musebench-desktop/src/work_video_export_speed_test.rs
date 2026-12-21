//! Original saved owner -> normal MP4 export -> independent original decoder. No output device.
use musebench_core::work::{artboard_settings::Options, document_print::source::Format};
use musebench_platform::{
    artifact::validate_ordinary_code_inputs,
    ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
    ordinary_profile::{OrdinaryProfile, OrdinaryWorkLibrary, WorkPackage, WorkSaveError},
    process::OrdinaryWorker,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

#[test]
#[ignore = "Requires an explicitly pinned original media package; never opens an audio output device."]
fn saved_speed_export_preserves_pitch_effects_range_and_original_revision() {
    let package = PathBuf::from(std::env::var_os("MUSEBENCH_WORK_PRINT_PACKAGE").unwrap());
    let digest = std::env::var("MUSEBENCH_WORK_PRINT_MANIFEST").unwrap();
    let authority = WorkPackage::Full(Arc::new(
        validate_ordinary_code_inputs(&package, &digest).unwrap(),
    ));
    let target = fs::canonicalize(std::env::var_os("CARGO_TARGET_DIR").unwrap()).unwrap();
    let target = target.to_str().unwrap();
    let target = Path::new(target.strip_prefix(r"\\?\").unwrap_or(target));
    let mut token = [0; 16];
    getrandom::fill(&mut token).unwrap();
    let root = target.join(format!(
        "work-audio-{}",
        token.iter().map(|n| format!("{n:02x}")).collect::<String>()
    ));
    fs::create_dir(&root).unwrap();
    let path = root.join("profile");
    let intent = OrdinaryLaunchIntent::parse(
        &[
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            path.to_str().unwrap().into(),
        ],
        UnverifiedOwnerClaim {
            generation: Some("audio-export-offline"),
            capability: Some(&"a".repeat(64)),
        },
    )
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    OrdinaryWorker::initialize_new_workspace(profile.clone()).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-preview-audio.mjs");
    let original = |mode| {
        let out = Command::new("node")
            .arg(&script)
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let oracle = original("export-seed");
    let id = oracle["exportId"].as_str().unwrap();
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    library.list("", None, None).unwrap();
    library.document(id, 0, 0, 0).unwrap();
    let mut options = Options::default();
    options.width = Some(720);
    options.height = Some(720);
    options.motion_fps = Some(24);
    options.video.start_tick = Some(3750);
    options.video.end_tick = Some(41250);
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(root.join("native-speed.mp4"))
        .unwrap();
    assert!(library
        .export_with_settings(
            &authority,
            id,
            1,
            Format::VideoMp4,
            &options,
            "",
            Some(&mut file),
            || true,
            |_| panic!("Stale revision rendered")
        )
        .is_err());
    library
        .export_with_settings(
            &authority,
            id,
            0,
            Format::VideoMp4,
            &options,
            "",
            Some(&mut file),
            || true,
            |saved| {
                assert_eq!(saved.document["data"]["tracks"][0]["clips"][0]["speed"], 4);
                assert!(super::video::render(saved, &options, &|| false).is_err());
                super::video::render(saved, &options, &|| true).map_err(|e| {
                    eprintln!("Native speed export: {e}");
                    WorkSaveError::Compatibility
                })
            },
        )
        .unwrap();
    drop(file);
    drop(library);
    let proof = original("export-verify");
    fs::write(
        root.join("export-speed-proof.json"),
        serde_json::to_vec_pretty(&proof).unwrap(),
    )
    .unwrap();
    println!("Original/native export speed proof: {}", root.display());
}
