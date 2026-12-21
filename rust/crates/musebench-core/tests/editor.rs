use musebench_core::editor::{EditorCapability, EditorPolicy, EditorSource, EDITOR_DOCUMENT_URL};
use serde_json::json;

fn capability() -> EditorCapability {
    EditorCapability {
        generation: "g1".into(),
        view_id: "editor-1".into(),
        navigation_epoch: 1,
        item_id: "item-1".into(),
        methods: vec![
            "work.document.read".into(),
            "work.document.commit".into(),
            "work.jobs.command".into(),
        ],
        commands: vec!["exportCapabilities".into()],
        token: "a".repeat(43),
    }
}
fn source() -> EditorSource {
    EditorSource {
        generation: "g1".into(),
        view_id: "editor-1".into(),
        navigation_epoch: 1,
        url: EDITOR_DOCUMENT_URL.into(),
        top_frame: true,
    }
}
fn request(id: &str) -> String {
    json!({"generation":"g1","viewId":"editor-1","navigationEpoch":1,"itemId":"item-1","token":"a".repeat(43),"requestId":id,"method":"work.document.read","params":{"itemId":"item-1"}}).to_string()
}
#[test]
fn source_claims_and_unknown_fields_are_denied() {
    let mut policy = EditorPolicy::new(capability()).unwrap();
    assert!(policy.authorize(&source(), &request("one")).is_ok());
    for field in ["origin", "mainFrame", "actual_source"] {
        let mut value: serde_json::Value = serde_json::from_str(&request("two")).unwrap();
        value[field] = json!(true);
        assert!(policy.authorize(&source(), &value.to_string()).is_err());
    }
    let mut iframe = source();
    iframe.top_frame = false;
    assert!(policy.authorize(&iframe, &request("three")).is_err());
    let mut remote = source();
    remote.url = "https://remote.test/".into();
    assert!(policy.authorize(&remote, &request("four")).is_err());
}
#[test]
fn generation_epoch_item_token_and_replay_are_bound() {
    let mut policy = EditorPolicy::new(capability()).unwrap();
    for (field, value) in [
        ("generation", json!("old")),
        ("viewId", json!("remote")),
        ("navigationEpoch", json!(2)),
        ("itemId", json!("foreign")),
        ("token", json!("b".repeat(43))),
    ] {
        let mut frame: serde_json::Value = serde_json::from_str(&request("one")).unwrap();
        frame[field] = value;
        assert!(policy.authorize(&source(), &frame.to_string()).is_err());
    }
    assert!(policy.authorize(&source(), &request("one")).is_ok());
    assert!(policy.authorize(&source(), &request("one")).is_err());
    policy.revoke();
    assert!(policy.authorize(&source(), &request("two")).is_err());
}
#[test]
fn foreign_items_global_methods_job_cancellation_and_frame_budget_are_denied() {
    let mut policy = EditorPolicy::new(capability()).unwrap();
    for (method, params) in [
        ("work.document.read", json!({"itemId":"foreign"})),
        ("work.library.read", json!({})),
        ("finance.summary.read", json!({})),
        ("workStudio", json!({})),
        (
            "work.jobs.command",
            json!({"type":"cancelJob","itemId":"item-1","jobId":"foreign"}),
        ),
    ] {
        let mut frame: serde_json::Value = serde_json::from_str(&request("one")).unwrap();
        frame["method"] = json!(method);
        frame["params"] = params;
        assert!(policy.authorize(&source(), &frame.to_string()).is_err());
    }
    assert!(policy
        .authorize(&source(), &" ".repeat(1024 * 1024 + 1))
        .is_err());
}
#[test]
fn native_grant_cannot_expand_to_global_methods_or_commands() {
    let mut cap = capability();
    cap.methods.push("settings.read".into());
    assert!(EditorPolicy::new(cap).is_err());
    let mut cap = capability();
    cap.commands.push("cancelJob".into());
    assert!(EditorPolicy::new(cap).is_err());
}

#[test]
fn pending_requests_are_bounded_and_completed_receipts_cannot_replay() {
    let mut policy = EditorPolicy::new(capability()).unwrap();
    for index in 0..32 {
        assert!(policy
            .authorize(&source(), &request(&format!("r{index}")))
            .is_ok());
    }
    assert!(policy.authorize(&source(), &request("overflow")).is_err());
    assert!(policy.finish("r0"));
    assert!(!policy.finish("r0"));
    assert!(policy.authorize(&source(), &request("r0")).is_err());
    assert!(policy
        .authorize(&source(), &request("after-finish"))
        .is_ok());
    policy.revoke();
    assert!(!policy.pending("r1"));
}

#[test]
fn work_identity_uses_source_unicode_and_utf16_limits_not_transport_identifiers() {
    for id in ["稿件 École: 作品. 1".to_string(), "𐐀".repeat(64)] {
        let mut cap = capability();
        cap.item_id = id.clone();
        let mut policy = EditorPolicy::new(cap).expect("valid source identity");
        let mut frame: serde_json::Value = serde_json::from_str(&request("unicode")).unwrap();
        frame["itemId"] = json!(id);
        frame["params"]["itemId"] = json!(id);
        assert!(policy.authorize(&source(), &frame.to_string()).is_ok());
    }
    for id in [
        "𐐀".repeat(65),
        " ".into(),
        "item/escape".into(),
        "bad😀".into(),
    ] {
        let mut cap = capability();
        cap.item_id = id;
        assert!(EditorPolicy::new(cap).is_err());
    }
    let mut cap = capability();
    cap.view_id = "view space".into();
    assert!(EditorPolicy::new(cap).is_err());
}

#[test]
fn lifecycle_methods_are_closed_bounded_and_use_existing_scope_receipts() {
    let mut cap = capability();
    cap.methods.extend(
        [
            "editor.dirty.changed",
            "editor.selection.changed",
            "editor.flush.completed",
        ]
        .map(String::from),
    );
    let mut policy = EditorPolicy::new(cap).expect("closed lifecycle grant");
    for (index, (method, params, valid)) in [
        (
            "editor.dirty.changed",
            json!({"editSequence":1,"dirty":true}),
            true,
        ),
        (
            "editor.selection.changed",
            json!({"editSequence":1,"surfaceId":"画板 1","nodeIds":["Node: 1"]}),
            true,
        ),
        (
            "editor.selection.changed",
            json!({"editSequence":1,"surfaceId":null,"nodeIds":[]}),
            true,
        ),
        (
            "editor.flush.completed",
            json!({"flushId":"opaque-id","editSequence":1,"revision":2}),
            true,
        ),
        (
            "editor.dirty.changed",
            json!({"editSequence":-1,"dirty":true}),
            false,
        ),
        (
            "editor.dirty.changed",
            json!({"editSequence":9007199254740992_u64,"dirty":true}),
            false,
        ),
        (
            "editor.dirty.changed",
            json!({"editSequence":1,"dirty":true,"path":"bad"}),
            false,
        ),
        (
            "editor.selection.changed",
            json!({"editSequence":1,"surfaceId":null,"nodeIds":["x"]}),
            false,
        ),
        (
            "editor.selection.changed",
            json!({"editSequence":1,"nodeIds":[]}),
            false,
        ),
        (
            "editor.selection.changed",
            json!({"editSequence":1,"surfaceId":"b","nodeIds":["x","x"]}),
            false,
        ),
        (
            "editor.selection.changed",
            json!({"editSequence":1,"surfaceId":"b","nodeIds":(0..2001).map(|i|format!("n{i}")).collect::<Vec<_>>()}),
            false,
        ),
        (
            "editor.flush.completed",
            json!({"flushId":"bad id","editSequence":1,"revision":2}),
            false,
        ),
        (
            "editor.flush.completed",
            json!({"flushId":"id","editSequence":1,"revision":2.5}),
            false,
        ),
    ].into_iter().enumerate() {
        let mut frame: serde_json::Value =
            serde_json::from_str(&request(&format!("life{index}"))).unwrap();
        frame["method"] = json!(method);
        frame["params"] = params;
        assert_eq!(
            policy.authorize(&source(), &frame.to_string()).is_ok(),
            valid,
            "{frame}"
        );
        if valid {
            assert!(policy.authorize(&source(), &frame.to_string()).is_err());
        }
    }
}

#[test]
fn retained_draft_protocol_is_closed_utf8_bounded_and_epoch_scoped() {
    let mut cap = capability();
    cap.methods.extend(
        [
            "editor.draft.begin",
            "editor.draft.chunk",
            "editor.draft.finish",
            "editor.draft.cancel",
            "editor.draft.list",
            "editor.draft.readChunk",
        ]
        .map(String::from),
    );
    let mut policy = EditorPolicy::new(cap).expect("closed host-retained draft grant");
    for (index, (method, params, valid)) in [
        ("editor.draft.begin", json!({"kind":"design","baseRevision":0,"editSequence":1,"totalBytes":123,"sha256":"a".repeat(64)}), true),
        ("editor.draft.begin", json!({"kind":"design","baseRevision":0,"editSequence":0,"totalBytes":123,"sha256":"a".repeat(64)}), false),
        ("editor.draft.begin", json!({"kind":"design","baseRevision":0,"editSequence":1,"totalBytes":8*1024*1024+1,"sha256":"a".repeat(64)}), false),
        ("editor.draft.begin", json!({"kind":"unknown","baseRevision":0,"editSequence":1,"totalBytes":123,"sha256":"a".repeat(64)}), false),
        ("editor.draft.begin", json!({"kind":"design","baseRevision":0,"editSequence":1,"totalBytes":123,"sha256":"a".repeat(64),"path":"draft.json"}), false),
        ("editor.draft.chunk", json!({"handle":"host-allocated","cursor":0,"text":"界".repeat(21845)}), true),
        ("editor.draft.chunk", json!({"handle":"host-allocated","cursor":0,"text":"界".repeat(21846)}), false),
        ("editor.draft.chunk", json!({"handle":"host-allocated","cursor":-1,"text":"x"}), false),
        ("editor.draft.chunk", json!({"handle":"host-allocated","cursor":0,"text":""}), false),
        ("editor.draft.finish", json!({"handle":"host-allocated"}), true),
        ("editor.draft.cancel", json!({"handle":"host-allocated","owner":"page-chosen"}), false),
        ("editor.draft.list", json!({"kind":"motion"}), true),
        ("editor.draft.list", json!({"kind":"design","itemId":"foreign"}), false),
        ("editor.draft.readChunk", json!({"draftId":"host-draft","cursor":0}), true),
        ("editor.draft.readChunk", json!({"draftId":"host-draft","cursor":9007199254740992_u64}), false),
    ].into_iter().enumerate() {
        let mut frame: serde_json::Value = serde_json::from_str(&request(&format!("draft{index}"))).unwrap();
        frame["method"] = json!(method); frame["params"] = params;
        assert_eq!(policy.authorize(&source(), &frame.to_string()).is_ok(), valid, "{method} case {index}");
        if valid { assert!(policy.authorize(&source(), &frame.to_string()).is_err()); }
        frame["requestId"]=json!(format!("wrong-epoch-{index}"));frame["navigationEpoch"]=json!(2);
        assert!(policy.authorize(&source(), &frame.to_string()).is_err());
    }
}
