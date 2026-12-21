use musebench_core::code_protocol::{CodeRequest, CodeResponse, CODE_METHODS};
use serde_json::Value;

#[test]
fn golden_js_rust_agreement() {
    let corpus: Value = serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-code-golden.json"
    ))
    .unwrap();
    assert_eq!(
        CODE_METHODS.len(),
        corpus["methods"].as_array().unwrap().len()
    );
    for value in corpus["valid"].as_array().unwrap() {
        let request: CodeRequest = serde_json::from_value(value.clone()).unwrap();
        request
            .validate_for_generation("fixture-generation")
            .unwrap();
        assert_eq!(serde_json::to_value(&request).unwrap(), *value);
    }
    for value in corpus["invalid"].as_array().unwrap() {
        assert!(
            serde_json::from_value::<CodeRequest>(value.clone())
                .map_err(|e| e.to_string())
                .and_then(|r| r.validate_for_generation("fixture-generation"))
                .is_err(),
            "{value}"
        );
    }
}

#[test]
fn code_request_has_no_arbitrary_method_payload_or_owner_escape() {
    let valid = serde_json::json!({"protocol":2,"generation":"fixture-generation","kind":"request","requestId":"strict","method":"code.instructions.set","params":{"target":{"projectId":"p","taskId":"t"},"expected":{"selection":"opaque"},"projectId":"p","text":"Owned instructions"}});
    assert!(serde_json::from_value::<CodeRequest>(valid.clone()).is_ok());
    for field in ["action", "payload", "path", "shell"] {
        let mut forged = valid.clone();
        forged["params"][field] = Value::from("forged");
        assert!(serde_json::from_value::<CodeRequest>(forged).is_err());
    }
    let mut wrong_owner = valid;
    wrong_owner["params"]["projectId"] = Value::from("other");
    assert!(serde_json::from_value::<CodeRequest>(wrong_owner).is_err());
}

#[test]
fn actual_controller_responses_use_closed_method_specific_dtos() {
    let cases: Vec<Value> = serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-code-responses.json"
    ))
    .unwrap();
    for case in cases {
        let method = case["request"]["method"].as_str().unwrap();
        let request: CodeRequest = serde_json::from_value(case["request"].clone())
            .unwrap_or_else(|error| panic!("{method} request: {error}"));
        let response: CodeResponse = serde_json::from_value(case["response"].clone())
            .unwrap_or_else(|error| panic!("{method} response: {error}"));
        assert_eq!(response.method, request.operation.method());
        let mut forged = case["response"].clone();
        forged["result"]["arbitraryExtra"] = Value::from(true);
        assert!(
            serde_json::from_value::<CodeResponse>(forged).is_err(),
            "{method} extra response field"
        );
    }
}

#[test]
fn response_pages_and_inline_content_are_bounded_before_typed_admission() {
    let response = serde_json::json!({"protocol":2,"generation":"fixture","kind":"response","requestId":"bounded","method":"code.tasks.page","result":{"items":[],"nextCursor":null}});
    let mut forged = response.clone();
    forged["result"]["items"] = Value::Array(
        (0..101)
            .map(|i| serde_json::json!({"id":format!("t{i}"),"projectId":"p","title":"owned"}))
            .collect(),
    );
    assert!(
        serde_json::from_value::<CodeResponse>(forged).is_err(),
        "more than100 inline rows"
    );
    let mut forged = response;
    forged["result"]["items"] =
        serde_json::json!([{"id":"t","projectId":"p","title":"x".repeat(16385)}]);
    assert!(
        serde_json::from_value::<CodeResponse>(forged).is_err(),
        "large inline text must use bound content reference"
    );
    let image = serde_json::json!({"protocol":2,"generation":"fixture","kind":"response","requestId":"chunk","method":"code.image.read","result":{"kind":"wrongChunk","imageId":"image","hash":"a".repeat(64),"mime":"image/png","offset":0,"totalBytes":1,"base64":"eA==","nextCursor":null}});
    assert!(
        serde_json::from_value::<CodeResponse>(image).is_err(),
        "closed chunk kind"
    );
}

#[test]
fn checkpoint_file_page_keeps_its_own_scope_without_widening_file_review() {
    let value = serde_json::json!({"protocol":2,"generation":"fixture-generation","kind":"request","requestId":"checkpoint-page","method":"code.review.filePage","params":{"taskId":"task-1","scope":"checkpoint","checkpointId":"checkpoint-1","path":"file.txt","revision":"revision-1"}});
    let request: CodeRequest = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(request).unwrap(), value);
    let mut file = value;
    file["method"] = serde_json::json!("code.review.file");
    file["params"] = serde_json::json!({"taskId":"task-1","scope":"checkpoint"});
    assert!(serde_json::from_value::<CodeRequest>(file).is_err());
}
