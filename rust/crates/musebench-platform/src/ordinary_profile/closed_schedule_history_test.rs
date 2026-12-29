#[test]
fn saved_schedule_original_history_opens_only_its_own_conversation() {
    use crate::ordinary_profile::OrdinarySavedSchedules;
    use std::{
        path::Path,
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("schedule-history").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let result = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args([
            "test/fixtures/native-schedule-history.mjs",
            &data,
            &projects,
        ])
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let seed: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let deadline = || Instant::now() + Duration::from_secs(6);
    let owner = OrdinarySavedSchedules::open(
        profile,
        seed["project"].as_str().unwrap(),
        seed["original"].as_str(),
        deadline(),
    )
    .unwrap();
    // Windows ICU can report Etc/UTC where Node's Intl reports UTC.
    fn canonical_zone(zone: Option<&str>) -> Option<&str> {
        match zone {
            Some("Etc/UTC") => Some("UTC"),
            other => other,
        }
    }
    assert_eq!(
        canonical_zone(owner.timezone.as_deref()),
        canonical_zone(seed["timezone"].as_str())
    );
    let history = owner.history(0, deadline()).unwrap();
    assert_eq!(history.outcomes.len(), 4);
    assert!(
        history.outcomes[..3]
            .iter()
            .all(|r| r.status == "skipped" && !r.has_chat)
    );
    assert!(!history.truncated);
    assert!(owner.chat(0, 0, None, deadline()).is_err());
    assert_eq!(history.outcomes[3].status, "completed");
    assert!(history.outcomes[3].has_chat);
    let chat = owner.chat(0, 3, None, deadline()).unwrap();
    assert!(
        chat["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["text"] == "Saved scheduled conversation result")
    );
    assert!(
        owner
            .chat(0, 3, Some("unknown-cursor"), deadline())
            .is_err()
    );
}
