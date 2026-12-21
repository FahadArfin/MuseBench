#[test]
fn cold_history_tools_match_original_search_and_export_old_bodies() {
    use super::super::closed_code_composer::{
        ColdComposerError, OrdinarySavedTranscript as Transcript, SavedTranscriptSource as Source,
    };
    use base64::{engine::general_purpose::STANDARD, Engine};
    use musebench_core::ordinary_code_protocol::OrdinaryCodeHistoryFindParams as Find;
    use serde_json::{json, Value};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-history-tools").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let out = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .args([
            "test/fixtures/native-cold-history-tools.mjs",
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
    let source: Value = serde_json::from_slice(&out.stdout).unwrap();
    let p = source["project"].as_str().unwrap();
    let t = source["taskId"].as_str().unwrap();
    let deadline = || Instant::now() + Duration::from_secs(6);
    let path = Path::new(&projects).join("accepted.md");
    for (scope, expected) in [
        (Source::VisibleChat, "visible"),
        (Source::RetainedHistory, "retained"),
    ] {
        let captured = Transcript::capture(profile.clone(), p, t, scope, deadline()).unwrap();
        let mut f = File::create(&path).unwrap();
        let n = captured.write(&mut f, || true).unwrap();
        drop(f);
        let actual = std::fs::read(&path).unwrap();
        assert_eq!(n, actual.len());
        assert_eq!(
            actual,
            STANDARD.decode(source[expected].as_str().unwrap()).unwrap()
        );
    }
    let find = |query: &str, cursor: Value| {
        let mut params = json!({"projectId":p,"taskId":t,"query":query,"direction":"next"});
        if !cursor.is_null() {
            params["cursor"] = cursor;
        }
        let q: Find = serde_json::from_value(params).unwrap();
        Transcript::find(profile.clone(), &q, deadline())
    };
    let first = find("İstanbul", Value::Null).unwrap();
    let mut hit = first["hit"].clone();
    hit.as_object_mut().unwrap().remove("excerpt");
    assert_eq!(hit, source["hit"]);
    assert!(!first["wrapped"].as_bool().unwrap());
    assert_eq!(hit["excerptUnits"][0], 0xdf19);
    let wrapped = find(
        "İstanbul",
        json!({"messageId":hit["messageId"],"offset":hit["offset"]}),
    )
    .unwrap();
    assert_eq!(wrapped["wrapped"], true);
    assert_eq!(
        find("older before", Value::Null).unwrap()["hit"],
        Value::Null
    );
    assert_eq!(
        find("heading", Value::Null).unwrap()["hit"]["messageId"],
        "legacy-history-message"
    );
    assert!(matches!(
        Transcript::capture(
            profile.clone(),
            p,
            "other",
            Source::RetainedHistory,
            deadline()
        ),
        Err(ColdComposerError::Stale)
    ));
    let cap = Transcript::capture(profile, p, t, Source::VisibleChat, deadline()).unwrap();
    std::fs::write(&path, b"keep existing").unwrap();
    let mut f = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
    assert_eq!(cap.write(&mut f, || false), Err(ColdComposerError::Stale));
    drop(f);
    assert_eq!(std::fs::read(path).unwrap(), b"keep existing");
}
