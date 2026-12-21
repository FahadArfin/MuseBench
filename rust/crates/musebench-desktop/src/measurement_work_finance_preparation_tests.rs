//! Synthetic chain checks only: no store, original process or runtime proof.
use super::*;
const SESSION: &str = "11111111-1111-4111-8111-111111111111";
fn put(files: &mut BTreeMap<String, Vec<u8>>, name: &str, value: Value) {
    files.insert(name.into(), serde_json::to_vec(&value).unwrap());
}
fn fixture() -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    // This small exact batch table is checked against the source recipe by the Node test.
    let batches: Value =
        serde_json::from_str(include_str!("measurement_work_finance_batches.json")).unwrap();
    put(
        &mut files,
        "continuation-preparation-v3-plan.json",
        json!({"schemaVersion":3,"scope":"continuation-source-preparation-v3","sessionId":SESSION,"target":"native","sourceSha256":"a".repeat(64),"recipeSha256":RECIPE,"profile":"C:/synthetic-only","profileId":"work-finance-active120","providers":false,"batches":batches}),
    );
    let binding = json!({"sessionId":SESSION,"target":"native","sourceSha256":"a".repeat(64),"recipeSha256":RECIPE,"planSha256":digest(&files["continuation-preparation-v3-plan.json"])});
    put(
        &mut files,
        "continuation-v3-attempt.json",
        json!({"schemaVersion":3,"scope":"continuation-v3-exclusive-attempt","attemptId":SESSION,"binding":binding}),
    );
    let mut prior = Value::Null;
    for (index, phase) in PHASES.iter().enumerate() {
        let nonce = format!("synthetic-{phase}");
        let permit = json!({"schemaVersion":3,"scope":"continuation-v3-parent-phase-permit","phase":phase,"nonce":nonce,"attemptId":SESSION,"attemptSha256":digest(&files["continuation-v3-attempt.json"]),"binding":binding,"previousClosedSha256":prior});
        let owner =
            json!({"pid":123,"nonce":nonce,"phase":phase,"attemptId":SESSION,"startedAt":1});
        put(&mut files, &named(phase, "permit"), permit);
        let permit_hash = digest(&files[&named(phase, "permit")]);
        put(
            &mut files,
            &named(phase, "entered"),
            json!({"schemaVersion":3,"owner":owner,"binding":binding,"permitSha256":permit_hash}),
        );
        put(
            &mut files,
            OUTPUTS[index],
            json!({"schemaVersion":3,"scope":"continuation-v3-source-file-observation","binding":binding,"attemptId":SESSION,"phase":phase,"owner":owner,"observed":{"synthetic":true}}),
        );
        let kind = ["work-writer", "work-reopened", "finance-reopened"][index];
        let receipt = json!({"schemaVersion":3,"scope":"continuation-v3-file-receipt","binding":binding,"attemptId":SESSION,"phase":phase,"nonce":nonce,"kind":kind,"identity":{},"bytes":files[OUTPUTS[index]].len(),"sha256":digest(&files[OUTPUTS[index]])});
        put(
            &mut files,
            &named(phase, "closed"),
            json!({"schemaVersion":3,"scope":"continuation-v3-local-close-only","binding":binding,"attemptId":SESSION,"owner":owner,"receipt":receipt,"inventory":[{"relative":"work/manifest.json","bytes":1,"sha256":"b".repeat(64),"identity":{}}],"runtimeAuthority":false}),
        );
        prior = Value::String(digest(&files[&named(phase, "closed")]));
        put(
            &mut files,
            &named(phase, "confirmed"),
            json!({"schemaVersion":3,"scope":"continuation-v3-parent-confirmed-local-phase","attemptId":SESSION,"binding":binding,"closedSha256":prior,"runtimeAuthority":false}),
        );
    }
    files
}
fn accept_synthetic(_: usize, value: &Value) -> Result<(), String> {
    need(
        value == &json!({"synthetic":true}),
        "test observation differs",
    )
}
fn inspect(files: &BTreeMap<String, Vec<u8>>, pin: &str) -> Result<Checked, String> {
    check_chain(files, SESSION, &"a".repeat(64), pin, accept_synthetic)
}
fn pin(files: &BTreeMap<String, Vec<u8>>) -> String {
    digest(&files["continuation-v3-finance-confirmed.json"])
}
fn alter(files: &mut BTreeMap<String, Vec<u8>>, name: &str, field: &str, value: Value) {
    let mut v: Value = serde_json::from_slice(&files[name]).unwrap();
    v[field] = value;
    put(files, name, v);
}
#[test]
fn existing_three_phase_chain_is_consistent_but_synthetic_is_not_source() {
    let files = fixture();
    let checked = inspect(&files, &pin(&files)).unwrap();
    assert_eq!(checked.reader_nonce, "synthetic-reader");
    assert_eq!(checked.inventory.len(), 1);
    assert!(check(&files, SESSION, &"a".repeat(64), &pin(&files)).is_err());
}
#[test]
fn final_pin_cannot_be_replaced_by_locally_consistent_json() {
    let mut files = fixture();
    let original = pin(&files);
    alter(
        &mut files,
        "continuation-v3-finance-confirmed.json",
        "attemptId",
        json!("replacement"),
    );
    assert!(inspect(&files, &original)
        .err()
        .unwrap()
        .contains("final confirmation"));
}
#[test]
fn each_chain_edge_and_owner_are_checked() {
    for (name, field, value) in [
        (
            "continuation-v3-reader-permit.json",
            "previousClosedSha256",
            json!("0".repeat(64)),
        ),
        (
            "continuation-v3-writer-entered.json",
            "permitSha256",
            json!("0".repeat(64)),
        ),
        (
            "continuation-v3-reader-confirmed.json",
            "closedSha256",
            json!("0".repeat(64)),
        ),
        (
            "continuation-v3-work-observation.json",
            "owner",
            json!({"pid":456}),
        ),
        (
            "continuation-v3-finance-closed.json",
            "runtimeAuthority",
            json!(true),
        ),
    ] {
        let mut files = fixture();
        alter(&mut files, name, field, value);
        assert!(inspect(&files, &pin(&files)).is_err(), "{name}");
    }
}
#[test]
fn missing_or_extra_control_and_invalid_utf8_fail_closed() {
    let mut files = fixture();
    let original = pin(&files);
    files.remove("continuation-v3-writer-confirmed.json");
    assert!(inspect(&files, &original).is_err());
    let mut files = fixture();
    files.insert("continuation-v3-reader-failed.json".into(), b"{}".to_vec());
    assert!(inspect(&files, &pin(&files)).is_err());
    let mut files = fixture();
    files.insert("continuation-v3-work-observation.json".into(), vec![0xff]);
    assert!(inspect(&files, &pin(&files)).is_err());
}
#[test]
fn corpus_counts_alone_and_injected_protection_never_admit() {
    for index in 0..3 {
        assert!(check_observation(index,&json!({"factoryOrigin":"existing-source","sourceAuthenticated":false,"protectedStoreVerified":false,"runtimeAcceptance":false,"declared":1000,"imported":1000,"reopened":1000,"libraryPages":10,"rows":[],"items":[],"revision":3,"budgets":{}})).is_err());
    }
    assert!(check_observation(2, &json!({"factoryOrigin":"injected"})).is_err());
}

#[test]
fn nested_recipe_hash_is_independent_of_serde_insertion_order() {
    let first: Value = serde_json::from_str(r#"{"z":[{"b":2,"a":1}],"a":0}"#).unwrap();
    let second: Value = serde_json::from_str(r#"{"a":0,"z":[{"a":1,"b":2}]}"#).unwrap();
    assert_eq!(hash(&first), hash(&second));
    assert_eq!(hash(&first), digest(br#"{"a":0,"z":[{"a":1,"b":2}]}"#));
}

#[test]
fn actual_source_summary_roundtrips_to_original_canonical_digest() {
    let summary: Value =
        serde_json::from_str(include_str!("measurement_work_finance_summary.json")).unwrap();
    assert_eq!(hash(&summary), SUMMARY);
    assert_eq!(summary["transactionCount"], 25000);
    assert_eq!(summary["spending"], 3075000);
}
