use musebench_bridge::{encode_frame, FrameDecoder, PendingRequests};
use musebench_core::protocol::{Empty, HostRequest, Revision};
use serde_json::{json, Value};

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn shared_golden_split_frames_and_malformed_bytes() {
    let golden: Value = serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-host-golden.json"
    ))
    .unwrap();
    for entry in golden["accept"].as_array().unwrap() {
        let bytes = hex(entry["hex"].as_str().unwrap());
        for split in 0..=bytes.len() {
            let mut d = FrameDecoder::default();
            let mut values = d.push(&bytes[..split]).unwrap();
            values.extend(d.push(&bytes[split..]).unwrap());
            d.finish().unwrap();
            assert_eq!(values, vec![entry["value"].clone()]);
        }
    }
    for entry in golden["reject"].as_array().unwrap() {
        let mut d = FrameDecoder::default();
        let bad = d
            .push(&hex(entry["hex"].as_str().unwrap()))
            .and_then(|_| d.finish());
        assert!(bad.is_err(), "{}", entry["reason"]);
        assert!(d.push(b"x").is_err());
    }
    let mut d = FrameDecoder::default();
    assert!(d.push(&(1_048_577u32).to_le_bytes()).is_err());
    assert!(encode_frame(&json!({"text":"x".repeat(1_048_576)})).is_err());
}

#[test]
fn revisions_stay_exact_and_requests_are_strictly_typed() {
    for value in ["9007199254740993", "18446744073709551615"] {
        let revision: Revision = serde_json::from_value(json!(value)).unwrap();
        assert_eq!(serde_json::to_value(revision).unwrap(), json!(value));
    }
    for value in [
        json!(1),
        json!("01"),
        json!("-1"),
        json!("18446744073709551616"),
    ] {
        assert!(serde_json::from_value::<Revision>(value).is_err());
    }
    for value in [
        json!({"method":"dispatch","params":{}}),
        json!({"method":"snapshot.read","params":{"shell":"bad"}}),
    ] {
        assert!(serde_json::from_value::<HostRequest>(value).is_err());
    }
}

#[test]
fn pending_limit_queue_budget_generation_and_missing_receipts() {
    let mut pending = PendingRequests::new("generation-a".into()).unwrap();
    for _ in 0..32 {
        pending
            .enqueue(HostRequest::SnapshotRead(Empty {}))
            .unwrap();
    }
    assert!(pending
        .enqueue(HostRequest::SnapshotRead(Empty {}))
        .is_err());
    assert!(pending
        .accept(
            json!({"protocol":1,"generation":"old","kind":"response","requestId":"1","result":{}})
        )
        .is_err());
    let mut pending = PendingRequests::new("generation-a".into()).unwrap();
    let (id, _) = pending
        .enqueue(HostRequest::SnapshotRead(Empty {}))
        .unwrap();
    let errors = pending.disconnect();
    assert_eq!(errors[&id].code(), "disconnected");
    let mut pending = PendingRequests::new("generation-a".into()).unwrap();
    let (id, _) = pending
        .enqueue(HostRequest::DraftSave(
            musebench_core::protocol::DraftSave {
                project_id: "p".into(),
                task_id: Some("t".into()),
                text: "hello".into(),
                expected_draft_revision: "token".into(),
            },
        ))
        .unwrap();
    assert_eq!(pending.disconnect()[&id].code(), "unknown");
}

#[test]
fn queued_receipts_have_a_real_eight_mib_bound_without_dropping_them() {
    let mut pending = PendingRequests::new("generation-a".into()).unwrap();
    let mut ids = Vec::new();
    for _ in 0..10 {
        ids.push(
            pending
                .enqueue(HostRequest::SnapshotRead(Empty {}))
                .unwrap()
                .0,
        );
    }
    let draft = json!({"projectId":"p","taskId":null,"text":"a".repeat(16000),"mode":"chat","draftRevision":"token","hasAttachments":false});
    let snapshot = json!({"revision":"9007199254740993","projects":[],"tasks":[],"activeProjectId":null,"activeTaskId":null,"drafts":vec![draft;60]});
    for id in &ids[..8] {
        pending.accept(json!({"protocol":1,"generation":"generation-a","requestId":id,"kind":"response","result":snapshot})).unwrap();
    }
    assert!(pending.accept(json!({"protocol":1,"generation":"generation-a","requestId":ids[8],"kind":"response","result":snapshot})).is_err());
    for id in &ids[..8] {
        assert!(pending.take_response(id).unwrap().is_ok());
    }
    pending.accept(json!({"protocol":1,"generation":"generation-a","requestId":ids[8],"kind":"response","result":snapshot})).unwrap();
}

#[test]
fn actual_request_bytes_match_js_golden_envelope_order() {
    let mut pending = PendingRequests::new("golden-generation".into()).unwrap();
    let (_, bytes) = pending
        .enqueue(HostRequest::Hello(Default::default()))
        .unwrap();
    // Literal JS encoding with requestId 1, preserving property order and {} params.
    assert_eq!(&bytes[4..],br#"{"protocol":1,"generation":"golden-generation","requestId":"1","kind":"request","method":"hello","params":{}}"#);
}

#[test]
fn returned_history_and_text_cursors_match_the_next_request_contract() {
    for cursor in [
        json!(null),
        json!("valid-opaque-cursor"),
        json!(""),
        json!("x".repeat(4097)),
    ] {
        let accepted = cursor.is_null() || cursor == "valid-opaque-cursor";
        for text in [false, true] {
            let mut pending = PendingRequests::new("generation-a".into()).unwrap();
            let request = if text {
                HostRequest::MessageTextRead(musebench_core::protocol::MessageTextRead {
                    body_ref: "body-reference".into(),
                    cursor: None,
                })
            } else {
                HostRequest::HistoryRead(musebench_core::protocol::HistoryRead {
                    task_id: "task".into(),
                    cursor: None,
                    page_size: None,
                })
            };
            let (id, _) = pending.enqueue(request).unwrap();
            let result = if text {
                json!({"text":"bounded text","recordRevision":"a".repeat(64),"nextCursor":cursor,"captureTruncated":false,"coverage":"app-received"})
            } else {
                json!({"messages":[],"nextCursor":cursor,"coverage":"app-received","total":0})
            };
            let response = json!({"protocol":1,"generation":"generation-a","requestId":id,"kind":"response","result":result});
            assert_eq!(
                pending.accept(response).is_ok(),
                accepted,
                "text={text}, cursor={cursor}"
            );
        }
    }
}
