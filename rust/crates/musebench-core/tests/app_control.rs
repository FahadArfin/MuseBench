use musebench_core::app_control::{CaptureChunk, CaptureDescriptor, SemanticRequest};
use serde_json::json;

#[test]
fn semantic_request_is_closed_and_bounded() {
    let valid = json!({"requestId":"req-1","windowGeneration":"window-1","expectedRevision":7,"deadlineMs":1000,"operation":"navigate","args":{"target":"settings","section":"general"}});
    assert!(serde_json::from_value::<SemanticRequest>(valid.clone()).is_ok());
    for patch in [
        json!({"operation":"exec"}),
        json!({"args":{"target":"code","section":"general"}}),
        json!({"args":{"target":"settings","script":"secret"}}),
        json!({"requestId":""}),
        json!({"expectedRevision":9007199254740992u64}),
        json!({"deadlineMs":0}),
        json!({"token":"secret"}),
    ] {
        let mut value = valid.clone();
        value
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        assert!(
            serde_json::from_value::<SemanticRequest>(value.clone()).is_err(),
            "accepted {value}"
        );
    }
    for op in ["inspect_ui", "diagnostics", "screenshot"] {
        let mut value = valid.clone();
        value["operation"] = json!(op);
        value["args"] = json!({});
        assert!(serde_json::from_value::<SemanticRequest>(value.clone()).is_ok());
        value["args"] = json!({"selector":"password"});
        assert!(serde_json::from_value::<SemanticRequest>(value).is_err());
    }
}

#[test]
fn capture_dtos_bound_frames_and_public_base64_envelope() {
    let descriptor = json!({"handle":"capture-1","mimeType":"image/png","byteLength":100000});
    assert!(serde_json::from_value::<CaptureDescriptor>(descriptor.clone()).is_ok());
    let mut too_big = descriptor;
    too_big["byteLength"] = json!(3200000);
    assert!(serde_json::from_value::<CaptureDescriptor>(too_big).is_err());
    let chunk = json!({"requestId":"req-1","windowGeneration":"window-1","handle":"capture-1","offset":0,"data":"AAAA","done":true});
    assert!(serde_json::from_value::<CaptureChunk>(chunk.clone()).is_ok());
    for data in ["!".to_owned(), "A".repeat(87388), "AB==".to_owned()] {
        let mut invalid = chunk.clone();
        invalid["data"] = json!(data);
        assert!(serde_json::from_value::<CaptureChunk>(invalid).is_err());
    }
}

#[test]
fn dispatch_rechecks_live_generation_revision_and_deadline() {
    let request:SemanticRequest=serde_json::from_value(json!({"requestId":"req-1","windowGeneration":"window-1","expectedRevision":7,"deadlineMs":1000,"operation":"inspect_ui","args":{}})).unwrap();
    assert!(request.admit("window-1", 7, 999).is_ok());
    for (generation, revision, now) in [
        ("window-2", 7, 999),
        ("window-1", 8, 999),
        ("window-1", 7, 1000),
    ] {
        assert!(request.admit(generation, revision, now).is_err());
    }
}
#[test]
fn private_capture_namespace_never_accepts_generic_execution_or_oversized_chunks() {
    use musebench_core::app_control::AppControlRequest;
    for value in [
        json!({"method":"exec","params":{}}),
        json!({"method":"appControl.capture.readChunk","params":{"requestId":"req-1","windowGeneration":"window-1","handle":"capture-1","offset":0,"maxBytes":65537}}),
        json!({"method":"appControl.capture.release","params":{"requestId":"req-1","windowGeneration":"window-1","handle":"capture-1","path":"secret"}}),
    ] {
        assert!(serde_json::from_value::<AppControlRequest>(value).is_err());
    }
    assert!(serde_json::from_value::<AppControlRequest>(json!({"method":"appControl.capture.readChunk","params":{"requestId":"req-1","windowGeneration":"window-1","handle":"capture-1","offset":0,"maxBytes":65536}})).is_ok());
}
