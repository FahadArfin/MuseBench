#[test]
fn original_run_notification_policy_and_saved_ledger_use_inert_delivery() {
    use crate::ordinary_profile::SavedRunNotifications;
    use musebench_core::run_notifications::*;
    use serde_json::{json, Value};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-run-notices").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let original = |action: &str| {
        let out = std::process::Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-run-notices.mjs",
                action,
                &data,
                &projects,
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    };
    let ids: Value = serde_json::from_slice(&original("seed")).unwrap();
    let keys = vec![(
        ids["project"].as_str().unwrap().to_owned(),
        ids["task"].as_str().unwrap().to_owned(),
    )];
    let until = || std::time::Instant::now() + std::time::Duration::from_secs(4);
    let mut read = SavedRunNotifications::observe(profile.clone(), &keys, until()).unwrap();
    assert_eq!(read.len(), 1);
    let mut row = read.pop().unwrap();
    assert_eq!(row.id.run, ids["run"]);
    assert_eq!(row.status, "queued");
    let mut notifier = RunNotifier::default();
    let prefs = RunPreferences {
        completion: true,
        attention: true,
        sound: false,
    };
    let mut got = Vec::new();
    let record = |d: NoticeDelivery, rows: &mut Vec<Value>| {
        SavedRunNotifications::record(profile.clone(), &row.id, d, &[], until()).unwrap();
        rows.push(json!(["delivery", row.id.run, d.as_str()]));
    };
    for (state, input, focus) in [
        ("queued", false, false),
        ("working", false, false),
        ("waiting", true, false),
        ("waiting", true, false),
        ("working", false, false),
        ("completed", false, true),
        ("working", false, false),
        ("failed", false, false),
        ("failed", false, false),
    ] {
        row.status = state.into();
        row.input_pending = input;
        match notifier.observe(&row, prefs, focus) {
            Some(RunAlert::Suppress) => record(NoticeDelivery::Suppressed, &mut got),
            Some(RunAlert::Send { notice, silent }) => {
                record(NoticeDelivery::Submitted, &mut got);
                got.push(json!([
                    "notice",
                    "MuseBench",
                    notice.body(),
                    silent,
                    row.id.task
                ]));
                record(NoticeDelivery::Shown, &mut got);
            }
            None => {}
        }
    }
    assert_eq!(json!(got), ids["events"]);
    original("verify");
    crate::windows_run_notifications::check_inert_notification_callback(row.id.clone());
    original("complete");
    row = SavedRunNotifications::observe(profile.clone(), &keys, until())
        .unwrap()
        .pop()
        .unwrap();
    assert_eq!(row.status, "completed");
    let mut cold = RunNotifier::default();
    assert!(cold.observe(&row, prefs, false).is_none());
    row.status = "working".into();
    cold.observe(&row, RunPreferences::default(), false);
    row.status = "completed".into();
    assert_eq!(
        cold.observe(&row, RunPreferences::default(), false),
        Some(RunAlert::Suppress)
    );
}
