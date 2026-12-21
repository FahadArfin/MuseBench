#[test]
fn original_profile_activity_matches_saved_projects_and_all_calendar_periods() {
    use musebench_platform::{
        ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
        ordinary_profile::OrdinaryProfile,
        process::OrdinaryWorker,
    };
    use std::{
        fs,
        path::Path,
        process::Command,
        sync::Arc,
        time::{Duration, Instant},
    };
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let artifacts = std::env::var_os("CARGO_TARGET_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| repo.join("artifacts"));
    let root = fs::canonicalize(&artifacts).unwrap();
    let dos = root.to_str().unwrap();
    let directory = Path::new(dos.strip_prefix(r"\\?\").unwrap_or(dos)).join(format!(
        "native-profile-activity-{}-{}",
        std::process::id(),
        chrono::Utc::now().timestamp_micros()
    ));
    let intent = OrdinaryLaunchIntent::parse(
        &[
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            directory.to_str().unwrap().into(),
        ],
        UnverifiedOwnerClaim {
            generation: Some("profile-activity"),
            capability: Some(&"9".repeat(64)),
        },
    )
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    OrdinaryWorker::initialize_new_workspace(profile.clone()).unwrap();
    for script in [
        "native-profile-activity.mjs",
        "native-profile-activity-expanded.mjs",
    ] {
        let seed = Command::new("node")
            .current_dir(&repo)
            .arg(format!("test/fixtures/{script}"))
            .arg(directory.join("source-data"))
            .arg(directory.join("projects"))
            .output()
            .unwrap();
        assert!(
            seed.status.success(),
            "{}",
            String::from_utf8_lossy(&seed.stderr)
        );
        let expected: serde_json::Value = serde_json::from_slice(&seed.stdout).unwrap();
        let raw = OrdinaryWorker::read_profile_activity(
            profile.clone(),
            Instant::now() + Duration::from_secs(20),
        )
        .unwrap()
        .unwrap();
        let source = serde_json::from_value(raw).unwrap();
        let now = super::model::timestamp(expected["now"].as_str().unwrap()).unwrap();
        let review = super::model::Review::from_source(source, now).unwrap();
        assert_eq!(
            serde_json::to_value(review.stats).unwrap(),
            expected["stats"]
        );
        let ranked = review
            .ranked
            .iter()
            .map(|p| serde_json::json!({"id":p.id,"name":p.name,"chats":p.chats}))
            .collect::<Vec<_>>();
        assert_eq!(
            review.project_count,
            expected["projectCount"]
                .as_u64()
                .map(|n| n as usize)
                .unwrap_or(ranked.len())
        );
        assert_eq!(serde_json::json!(ranked), expected["ranked"]);
        assert_eq!(serde_json::json!(review.pinned), expected["pinned"]);
        assert_eq!(serde_json::json!(review.archived), expected["archived"]);
    }
}
