#[test]
fn native_usage_periods_and_rankings_match_the_original_analytics_store() {
    use crate::ordinary_profile::SavedUsageAnalytics;
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("usage-analytics").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let original = std::process::Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args(["test/fixtures/native-usage-analytics.mjs", &data, &projects, "large-period"])
        .output()
        .unwrap();
    assert!(
        original.status.success(),
        "{}",
        String::from_utf8_lossy(&original.stderr)
    );
    let oracle: serde_json::Value = serde_json::from_slice(&original.stdout).unwrap();
    let now = oracle["now"].as_i64().unwrap();
    let deadline = || Instant::now() + Duration::from_secs(8);
    for report in oracle["reports"].as_array().unwrap() {
        let result = SavedUsageAnalytics::read_at(
            profile.clone(),
            report["days"].as_u64().unwrap() as u8,
            report["offset"].as_u64().unwrap() as u8,
            now,
            deadline(),
        )
        .unwrap();
        assert_eq!(&serde_json::to_value(result).unwrap(), report);
    }
    assert!(SavedUsageAnalytics::read_at(profile.clone(), 30, 53, now, deadline()).is_err());
    assert!(SavedUsageAnalytics::read_at(profile, 14, 0, now, deadline()).is_err());
}
