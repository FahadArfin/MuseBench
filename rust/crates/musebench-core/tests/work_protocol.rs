use musebench_core::work_protocol::{
    WorkOwnerGrant, WorkReadChunk, WorkRequest, WorkRole, WORK_METHODS,
};
use serde_json::json;

#[test]
fn closed_requests_and_commands_reject_unknown_fields_and_variants() {
    for value in [
        json!({"method":"work.document.read","params":{"itemId":"one","path":"C:/secret"}}),
        json!({"method":"work.item.command","params":{"type":"execute","script":"bad"}}),
        json!({"method":"work.jobs.command","params":{"type":"export","itemId":"one","revision":1,"format":"executable"}}),
        json!({"method":"work.document.commit","params":{"itemId":"one","expectedRevision":0,"operations":[{"type":"rename","title":"Hi","path":"bad"}]}}),
    ] {
        assert!(serde_json::from_value::<WorkRequest>(value).is_err());
    }
    let read:WorkRequest=serde_json::from_value(json!({"method":"work.document.read","params":{"itemId":"one","revision":3,"inlineBudget":65536}})).unwrap();
    assert!(read.validate().is_ok());
    assert!(WORK_METHODS.contains(&"work.document.readChunk"));
}

#[test]
fn bounded_transport_checks_byte_counts_pages_revisions_and_hashes() {
    for value in [
        json!({"method":"work.library.read","params":{"pageSize":101}}),
        json!({"method":"work.document.transfer.begin","params":{"itemId":"one","expectedRevision":0,"totalBytes":16777217,"sha256":"a".repeat(64)}}),
        json!({"method":"work.document.transfer.begin","params":{"itemId":"one","expectedRevision":0,"totalBytes":100,"sha256":"bad"}}),
        json!({"method":"work.document.transfer.chunk","params":{"handle":"one","cursor":0,"text":"🧭".repeat(16385)}}),
        json!({"method":"work.document.read","params":{"itemId":"one","revision":9007199254740992u64}}),
    ] {
        let request: WorkRequest = serde_json::from_value(value).unwrap();
        assert!(request.validate().is_err());
    }
    let good:WorkRequest=serde_json::from_value(json!({"method":"work.document.transfer.chunk","params":{"handle":"one","cursor":0,"text":"🧭".repeat(16384)}})).unwrap();
    assert!(good.validate().is_ok());
    let chunk = WorkReadChunk {
        text: "🧭".repeat(16385),
        next_cursor: None,
        revision: Some(0),
    };
    assert!(chunk.validate().is_err());
}

#[test]
fn source_version_export_presenter_variants_round_trip_without_generic_forwarding() {
    for params in [
        json!({"type":"versions","itemId":"one"}),
        json!({"type":"checkpoint","itemId":"one","name":"Approved","revision":2}),
        json!({"type":"restore","itemId":"one","revision":1,"expectedRevision":2}),
        json!({"type":"sources","itemId":"one"}),
        json!({"type":"mediaDerivative","itemId":"one","assetId":"asset","kind":"waveform"}),
    ] {
        let value = json!({"method":"work.item.command","params":params});
        let request: WorkRequest = serde_json::from_value(value.clone()).unwrap();
        assert!(request.validate().is_ok());
        assert_eq!(serde_json::to_value(request).unwrap(), value);
    }
    for params in [
        json!({"type":"exportCapabilities","itemId":"one"}),
        json!({"type":"present","itemId":"one","slideIndex":1}),
        json!({"type":"closePresenter","itemId":"one"}),
    ] {
        let request: WorkRequest =
            serde_json::from_value(json!({"method":"work.jobs.command","params":params})).unwrap();
        assert!(request.validate().is_ok());
    }
}

#[test]
fn editor_and_worker_grants_never_acquire_library_or_global_command_authority() {
    let mut grant = WorkOwnerGrant {
        owner_id: "editor".into(),
        role: WorkRole::Editor,
        item_id: Some("one".into()),
        revision: None,
        methods: vec!["work.document.read".into()],
        commands: vec![],
    };
    assert!(grant.validate().is_ok());
    grant.methods.push("work.library.read".into());
    assert!(grant.validate().is_err());
    grant.methods.pop();
    grant.commands.push("packageImport".into());
    assert!(grant.validate().is_err());
    grant.role = WorkRole::Worker;
    grant.commands.clear();
    assert!(grant.validate().is_err());
    grant.revision = Some(0);
    assert!(grant.validate().is_ok());
    grant.methods.push("work.document.commit".into());
    assert!(grant.validate().is_err());
}
