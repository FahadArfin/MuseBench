#[test]
fn selected_last_run_usage_and_skill_loads_match_original_exec_and_cold_controller() {
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("history-run-reports").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let read = std::process::Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args([
            "test/fixtures/native-saved-run-report.mjs",
            &data,
            &projects,
        ])
        .output()
        .unwrap();
    assert!(
        read.status.success(),
        "{}",
        String::from_utf8_lossy(&read.stderr)
    );
    let original: serde_json::Value = serde_json::from_slice(&read.stdout).unwrap();
    let until = || Instant::now() + Duration::from_secs(8);
    let project = original["project"].as_str().unwrap();
    let report = roots
        .saved_run_report(project, original["task"].as_str().unwrap(), until())
        .unwrap()
        .unwrap();
    assert_eq!(report, original["report"]);
    assert!(!report.to_string().contains("Private skill body"));
    use sha2::{Digest, Sha256};
    let chat = original["task"].as_str().unwrap();
    let open = roots
        .saved_command_result(project, chat, 0, 0, None, until())
        .unwrap()
        .unwrap();
    let revision = open["revision"].as_str().unwrap();
    assert_eq!(open["count"], 2);
    for (index, expected) in original["commands"].as_array().unwrap().iter().enumerate() {
        let mut digest = Sha256::new();
        let mut display = String::new();
        for page in 0..16 {
            let result = roots
                .saved_command_result(project, chat, index, page, Some(revision), until())
                .unwrap()
                .unwrap();
            let row = &result["row"];
            assert_eq!(row["run"], expected["runId"]);
            assert_eq!(row["call"], expected["callId"]);
            assert_eq!(row["status"], expected["terminalStatus"]);
            assert_eq!(row["command"], expected["command"]);
            assert_eq!(row["outcome"], expected["outcome"]);
            assert_eq!(row["truncated"], expected["truncated"]);
            assert_eq!(row["length"], expected["units"]);
            assert_eq!(row["exit"], expected["exitCode"]);
            assert_eq!(row["reason"], expected["terminalReason"]);
            display.push_str(row["output"].as_str().unwrap());
            let units = if let Some(list) = row["outputUnits"].as_array() {
                list.iter().map(|u| u.as_u64().unwrap() as u16).collect()
            } else {
                row["output"]
                    .as_str()
                    .unwrap()
                    .encode_utf16()
                    .collect::<Vec<_>>()
            };
            for u in units {
                digest.update(u.to_le_bytes());
            }
            if row["next"] != true {
                break;
            }
        }
        assert_eq!(format!("{:x}", digest.finalize()), expected["digest"]);
        if index == 0 {
            assert_eq!(
                display,
                format!("{}😀\nRecorded shell output Ω.", "x".repeat(4095))
            );
        }
    }
    assert!(roots
        .saved_command_result(project, chat, 0, 1, Some(&"9".repeat(64)), until())
        .is_err());
    assert!(roots
        .saved_command_result(
            project,
            original["sibling"].as_str().unwrap(),
            0,
            0,
            None,
            until()
        )
        .is_err());
    assert!(roots
        .saved_run_report(project, original["sibling"].as_str().unwrap(), until())
        .is_err());
}
