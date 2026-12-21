use musebench_platform::services::*;
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

fn context() -> NativeActionContext {
    NativeActionContext {
        generation: 7,
        window_id: "window-1".into(),
        action_id: "action-1".into(),
    }
}
fn picker() -> PlatformRequest {
    PlatformRequest::PickOpen {
        purpose: FilePurpose::WorkImport,
        filters: vec![],
    }
}
fn store(now: Rc<Cell<u64>>) -> FileGrantStore {
    FileGrantStore::new(move || now.get(), |_, _| Ok(()))
}

#[test]
fn wire_contract_rejects_unknown_variants_fields_and_renderer_paths() {
    for value in [
        serde_json::json!({"kind":"invoke","method":"readFile"}),
        serde_json::json!({"kind":"pick-open","purpose":"work-import","filters":[],"path":"secret"}),
        serde_json::json!({"kind":"pick-open","purpose":"other","filters":[]}),
        serde_json::json!({"kind":"clipboard-read-text","path":"secret"}),
    ] {
        assert!(serde_json::from_value::<PlatformRequest>(value).is_err());
    }
    assert!(serde_json::from_value::<NativeActionContext>(
        serde_json::json!({"generation":7,"windowId":"w","actionId":"a","path":"secret"})
    )
    .is_err());
}

#[test]
fn grants_bind_owner_purpose_expiry_revocation_and_single_use() {
    let now = Rc::new(Cell::new(100));
    let mut grants = store(now.clone());
    let grant = grants
        .issue(
            "window-1",
            FilePurpose::WorkImport,
            OwnedFile::new(PathBuf::from("synthetic")),
            10,
        )
        .unwrap();
    assert_eq!(
        grants
            .consume("window-2", &grant.id, FilePurpose::WorkImport)
            .unwrap_err(),
        PlatformError::Denied
    );
    assert_eq!(
        grants
            .consume("window-1", &grant.id, FilePurpose::FinanceCsv)
            .unwrap_err(),
        PlatformError::Denied
    );
    assert_eq!(
        grants
            .consume("window-1", &grant.id, FilePurpose::WorkImport)
            .unwrap()
            .path(),
        std::path::Path::new("synthetic")
    );
    assert_eq!(
        grants
            .consume("window-1", &grant.id, FilePurpose::WorkImport)
            .unwrap_err(),
        PlatformError::Denied
    );
    let expired = grants
        .issue(
            "window-1",
            FilePurpose::WorkImport,
            OwnedFile::new("expired".into()),
            10,
        )
        .unwrap();
    now.set(110);
    assert_eq!(
        grants
            .consume("window-1", &expired.id, FilePurpose::WorkImport)
            .unwrap_err(),
        PlatformError::Denied
    );
    let revoked = grants
        .issue(
            "window-1",
            FilePurpose::WorkImport,
            OwnedFile::new("revoked".into()),
            10,
        )
        .unwrap();
    grants.revoke_owner("window-1");
    assert_eq!(
        grants
            .consume("window-1", &revoked.id, FilePurpose::WorkImport)
            .unwrap_err(),
        PlatformError::Denied
    );
}

#[test]
fn grant_validation_is_required_and_failure_burns_grant() {
    let checks = Rc::new(Cell::new(0));
    let counter = checks.clone();
    let mut grants = FileGrantStore::new(
        || 1,
        move |_, _| {
            counter.set(counter.get() + 1);
            Err(PlatformError::Denied)
        },
    );
    let grant = grants
        .issue(
            "w",
            FilePurpose::FinanceCsv,
            OwnedFile::new("symlink".into()),
            10,
        )
        .unwrap();
    assert_eq!(
        grants
            .consume("w", &grant.id, FilePurpose::FinanceCsv)
            .unwrap_err(),
        PlatformError::Denied
    );
    assert_eq!(
        grants
            .consume("w", &grant.id, FilePurpose::FinanceCsv)
            .unwrap_err(),
        PlatformError::Denied
    );
    assert_eq!(checks.get(), 1);
}

#[test]
fn consumption_passes_stored_purpose_to_host_validation() {
    let observed = Rc::new(RefCell::new(Vec::new()));
    let calls = observed.clone();
    let mut grants = FileGrantStore::new(
        || 1,
        move |file, purpose| {
            calls.borrow_mut().push((file.path().to_owned(), purpose));
            Ok(())
        },
    );
    let expected = [
        FilePurpose::WorkImport,
        FilePurpose::WorkExport,
        FilePurpose::FinanceCsv,
        FilePurpose::ProjectOpen,
        FilePurpose::DownloadSave,
    ];
    for purpose in expected {
        let grant = grants
            .issue("w", purpose, OwnedFile::new("same-fixture".into()), 10)
            .unwrap();
        assert_eq!(
            grants
                .consume("w", &grant.id, FilePurpose::WorkImport)
                .is_ok(),
            purpose == FilePurpose::WorkImport
        );
        if purpose != FilePurpose::WorkImport {
            grants.consume("w", &grant.id, purpose).unwrap();
        }
        assert_eq!(
            grants.consume("w", &grant.id, purpose).unwrap_err(),
            PlatformError::Denied
        );
    }
    assert_eq!(
        observed
            .borrow()
            .iter()
            .map(|(_, purpose)| *purpose)
            .collect::<Vec<_>>(),
        expected
    );
    assert!(observed
        .borrow()
        .iter()
        .all(|(path, _)| path == std::path::Path::new("same-fixture")));
}

struct Host {
    calls: usize,
    outcome: Option<PlatformOutcome<NativeReply>>,
}
impl NativeCapabilities for Host {
    fn request(
        &mut self,
        _: &NativeActionContext,
        _: &PlatformRequest,
    ) -> PlatformOutcome<NativeReply> {
        self.calls += 1;
        self.outcome.take().unwrap_or(PlatformOutcome::Unavailable(
            UnavailableReason::CapabilityMissing,
        ))
    }
}
#[test]
fn injected_picker_issues_only_safe_grant_and_no_replay() {
    let host = Host {
        calls: 0,
        outcome: Some(PlatformOutcome::Completed(NativeReply::Picked(
            OwnedFile::new("secret-path".into()),
        ))),
    };
    let mut service = PlatformService::new(7, host, store(Rc::new(Cell::new(1))));
    let reply = service.request(context(), picker());
    let json = serde_json::to_string(&reply).unwrap();
    assert!(!json.contains("path") && !json.contains("secret"));
    if let PlatformOutcome::Completed(PlatformReply::FileGrant { grant_id, purpose }) = reply {
        assert!(service
            .grants_mut()
            .consume("window-1", &grant_id, purpose)
            .is_ok());
    } else {
        panic!("expected grant");
    }
    assert_eq!(
        service.request(context(), picker()),
        PlatformOutcome::Denied
    );
}

#[test]
fn stale_context_cancel_unavailable_and_unknown_are_distinct() {
    for outcome in [
        PlatformOutcome::Cancelled,
        PlatformOutcome::Denied,
        PlatformOutcome::Unavailable(UnavailableReason::CapabilityMissing),
        PlatformOutcome::Unknown("operation-1".into()),
    ] {
        let expected_status = match &outcome {
            PlatformOutcome::Cancelled => "cancelled",
            PlatformOutcome::Denied => "denied",
            PlatformOutcome::Unavailable(_) => "unavailable",
            PlatformOutcome::Unknown(_) => "unknown",
            PlatformOutcome::Completed(_) => unreachable!(),
        };
        let host = Host {
            calls: 0,
            outcome: Some(outcome),
        };
        let mut service = PlatformService::new(7, host, store(Rc::new(Cell::new(1))));
        let mut stale = context();
        stale.generation = 6;
        assert_eq!(service.request(stale, picker()), PlatformOutcome::Denied);
        let result = service.request(context(), picker());
        let wire = serde_json::to_value(&result).unwrap();
        assert_eq!(wire["status"], expected_status);
        if expected_status == "unknown" {
            assert_ne!(wire["operationId"], "operation-1");
        }
        assert_eq!(
            service.request(context(), picker()),
            PlatformOutcome::Denied
        );
    }
}

#[test]
fn grant_capacity_ttl_and_expiry_cleanup_are_bounded() {
    let now = Rc::new(Cell::new(1));
    let mut grants = store(now.clone());
    for ttl in [0, 60_001] {
        assert_eq!(
            grants
                .issue(
                    "w",
                    FilePurpose::WorkImport,
                    OwnedFile::new("fixture".into()),
                    ttl
                )
                .unwrap_err(),
            PlatformError::Denied
        );
    }
    for _ in 0..256 {
        grants
            .issue(
                "w",
                FilePurpose::WorkImport,
                OwnedFile::new("fixture".into()),
                1,
            )
            .unwrap();
    }
    assert_eq!(
        grants
            .issue(
                "w",
                FilePurpose::WorkImport,
                OwnedFile::new("fixture".into()),
                1
            )
            .unwrap_err(),
        PlatformError::Unavailable
    );
    now.set(2);
    assert!(grants
        .issue(
            "w",
            FilePurpose::WorkImport,
            OwnedFile::new("fixture".into()),
            1
        )
        .is_ok());
}

#[test]
fn every_unprovided_capability_is_explicitly_unavailable() {
    let mut service = PlatformService::new(7, NoCapabilities, store(Rc::new(Cell::new(1))));
    for (i, wire) in [
        serde_json::json!({"kind":"pick-open","purpose":"work-import","filters":[]}),
        serde_json::json!({"kind":"pick-save","purpose":"work-export","suggestedName":"fixture.json","filters":[]}),
        serde_json::json!({"kind":"clipboard-read-text"}),
        serde_json::json!({"kind":"clipboard-write-text","text":""}),
        serde_json::json!({"kind":"external-open","destination":"https://example.com/test"}),
        serde_json::json!({"kind":"download-cancel","downloadId":"download-1"}),
        serde_json::json!({"kind":"dictation","command":"stop"}),
        serde_json::json!({"kind":"notifications","preferences":{"enabled":false}}),
    ].into_iter().enumerate() {
        let mut ctx = context(); ctx.action_id = format!("action-{i}");
        let request = serde_json::from_value(wire).unwrap();
        assert_eq!(service.request(ctx, request), PlatformOutcome::Unavailable(UnavailableReason::CapabilityMissing));
    }
}

#[test]
fn validates_bounded_native_requests_before_host_dispatch() {
    let host = Host {
        calls: 0,
        outcome: None,
    };
    let mut service = PlatformService::new(7, host, store(Rc::new(Cell::new(1))));
    for request in [
        PlatformRequest::ExternalOpen {
            destination: "file:///secret".into(),
        },
        PlatformRequest::ClipboardWriteText {
            text: "x".repeat(1_048_577),
        },
        PlatformRequest::PickSave {
            purpose: FilePurpose::WorkExport,
            suggested_name: "../escape".into(),
            filters: vec![],
        },
    ] {
        assert_eq!(service.request(context(), request), PlatformOutcome::Denied);
    }
}

#[test]
fn outcome_wire_shape_is_closed_and_matches_js_boundary() {
    assert_eq!(
        serde_json::to_value(PlatformOutcome::Completed(PlatformReply::Acknowledged)).unwrap(),
        serde_json::json!({"status":"completed","value":{"kind":"acknowledged"}})
    );
    assert_eq!(
        serde_json::to_value(PlatformOutcome::<PlatformReply>::Cancelled).unwrap(),
        serde_json::json!({"status":"cancelled"})
    );
    assert_eq!(
        serde_json::to_value(PlatformOutcome::<PlatformReply>::Unavailable(
            UnavailableReason::CapabilityMissing
        ))
        .unwrap(),
        serde_json::json!({"status":"unavailable","reason":"capability-missing"})
    );
    assert_eq!(
        serde_json::to_value(PlatformOutcome::<PlatformReply>::Unknown(
            "opaque-id".into()
        ))
        .unwrap(),
        serde_json::json!({"status":"unknown","operationId":"opaque-id"})
    );
    assert!(serde_json::from_value::<NativeActionContext>(serde_json::json!({"generation":7,"viewId":"remote","navigationEpoch":1,"origin":"https://example.com","userGesture":true})).is_err());
}

#[test]
fn host_reply_mismatch_and_oversized_clipboard_are_unknown() {
    for reply in [
        NativeReply::Acknowledged,
        NativeReply::Text("x".repeat(1_048_577)),
    ] {
        let host = Host {
            calls: 0,
            outcome: Some(PlatformOutcome::Completed(reply)),
        };
        let mut service = PlatformService::new(7, host, store(Rc::new(Cell::new(1))));
        assert!(matches!(
            service.request(context(), PlatformRequest::ClipboardReadText {}),
            PlatformOutcome::Unknown(_)
        ));
    }
}
