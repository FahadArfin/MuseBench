//! C0 pure contract tests. No worker, profile, runtime or provider is constructed.
//! Root must register the new core module before running this target.
use musebench_core::code_protocol::CodeRequest as FixtureCodeRequest;
use musebench_core::ordinary_code_protocol::{
    validate_for_scope, OrdinaryCodeOperation, OrdinaryCodeRequest, OrdinaryCodeResponse,
    ORDINARY_CODE_METHODS, ORDINARY_CODE_SCOPE,
};
use serde_json::{json, Value};

fn corpus() -> Value {
    serde_json::from_str(include_str!(
        "../../../../test/fixtures/native-ordinary-code-golden.json"
    ))
    .unwrap()
}

#[test]
fn ordinary_request_golden_covers_every_closed_method() {
    let corpus = corpus();
    let generation = corpus["generation"].as_str().unwrap();
    assert_eq!(ORDINARY_CODE_METHODS.len(), 125);
    assert_eq!(corpus["methods"].as_array().unwrap().len(), 125);
    assert_eq!(corpus["valid"].as_array().unwrap().len(), 125);
    for value in corpus["valid"].as_array().unwrap() {
        let request: OrdinaryCodeRequest = serde_json::from_value(value.clone()).unwrap();
        request
            .validate_for_scope(generation, ORDINARY_CODE_SCOPE)
            .unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), *value);
    }
    for value in corpus["invalid"].as_array().unwrap() {
        assert!(
            serde_json::from_value::<OrdinaryCodeRequest>(value.clone()).is_err(),
            "{value}"
        );
    }
}

#[test]
fn ordinary_response_golden_has_a_distinct_scope_and_closed_results() {
    let corpus = corpus();
    let generation = corpus["generation"].as_str().unwrap();
    assert_eq!(corpus["validResponses"].as_array().unwrap().len(), 112);
    let successful: Vec<_> = corpus["validResponses"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|value| value.get("result").is_some())
        .collect();
    for method in [
        "code.history.find",
        "code.chats.search",
        "code.prompts.park",
        "code.prompts.restore",
        "code.prompts.remove",
        "code.queue.send",
        "code.queue.move",
        "code.queue.edit",
        "code.queue.remove",
        "code.queue.pause",
        "code.plan.update",
        "code.plan.approve",
        "code.queue.add",
        "code.queue.enabled",
        "code.review.run",
        "code.review.file",
        "code.review.feedback",
        "code.review.mark",
        "code.import.remove",
        "code.import.read",
        "code.import.search",
        "code.import.prepare",
        "code.import.confirm",
        "code.import.discard",
        "code.image.import",
        "code.image.read",
        "code.message.send",
        "code.discovery.inspect",
        "code.work.stop",
        "code.checkpoint.restore",
        "code.chat.side",
        "code.queue.side",
        "code.project.open",
        "code.sidebar.move",
        "code.workflow.save",
        "code.workflow.delete",
        "code.workflow.queue",
        "code.refresh",
        "code.validation.save",
        "code.review.checkpoint",
        "code.lesson.propose",
        "code.lesson.decide",
        "code.task.delete",
        "code.activity.read",
        "code.activity.mark",
        "code.error.clear",
        "code.context.recent.prepare",
        "code.context.recent.stage",
        "code.context.recent.remove",
        "code.context.recent.preference",
        "code.draft.transfer",
        "code.context.handoff",
        "code.review.diff",
        "code.review.filePage",
        "code.context.inspect",
        "code.source.navigate",
        "code.output.read",
        "code.actions.read",
        "code.actions.save",
        "code.actions.run",
        "code.runtime.options",
        "code.goal.set",
        "code.goal.pause",
        "code.worktree.create",
        "code.worktree.archive",
        "code.worktree.recover",
        "code.worktree.setup",
        "code.validation.run",
        "code.check.run",
        "code.check.cancel",
        "code.preview.start",
        "code.preview.stop",
        "code.preview.inspect",
        "code.review.accept",
        "code.reviewer.integrate",
        "code.chat.fork",
        "code.session.recover",
        "code.project.create",
    ] {
        assert!(
            successful.iter().any(|value| value["method"] == method),
            "Missing admitted success golden: {method}"
        );
        if method.starts_with("code.prompts.") {
            let receipt = successful
                .iter()
                .find(|value| value["method"] == method)
                .unwrap();
            assert_eq!(receipt["result"]["outcome"], "applied");
            assert_eq!(receipt["result"]["method"], method);
            assert_eq!(
                receipt["result"]["target"],
                json!({"projectId":"p","taskId":"t"})
            );
            assert!(receipt["result"]["value"]["entries"].is_array());
            assert!(receipt["result"]["value"]["draftRevision"].is_string());
        }
    }
    assert!(successful.iter().any(|value| {
        value["method"] == "code.history.find" && value["result"]["hit"].is_null()
    }));
    assert!(successful.iter().any(|value| {
        value["method"] == "code.history.find" && value["result"]["hit"].is_object()
    }));
    assert!(successful.iter().any(|value| {
        value["method"] == "code.chats.search"
            && !value["result"]["items"].as_array().unwrap().is_empty()
            && value["result"]["nextCursor"].is_string()
    }));
    for id in [
        "r20-find-hit-offset-type",
        "r20-find-hit-extra",
        "r20-find-empty-wrapped-type",
        "r20-search-row-id-type",
        "r20-search-cursor-type",
        "r20-park-revision-overflow",
        "r20-restore-target-shape",
        "r20-remove-draft-text-type",
    ] {
        assert!(
            corpus["invalidResponses"]
                .as_array()
                .unwrap()
                .iter()
                .any(|value| value["requestId"] == id),
            "Missing malformed response golden: {id}"
        );
    }
    for value in corpus["validResponses"].as_array().unwrap() {
        let response: OrdinaryCodeResponse = serde_json::from_value(value.clone())
            .unwrap_or_else(|error| panic!("{}: {error}", value["method"]));
        response
            .validate_for_scope(generation, ORDINARY_CODE_SCOPE)
            .unwrap();
        // Existing optional DTO fields may serialize missing Option fields as null.
        OrdinaryCodeResponse::from_value(serde_json::to_value(response).unwrap()).unwrap();
    }
    for value in corpus["invalidResponses"].as_array().unwrap() {
        assert!(
            serde_json::from_value::<OrdinaryCodeResponse>(value.clone()).is_err(),
            "{value}"
        );
    }
}

#[test]
fn parser_scope_is_explicit_and_fixture_hello_bytes_remain_fixture_only() {
    let ordinary = json!({"protocol":2,"generation":"g","kind":"request","requestId":"r","method":"hello","params":{"capabilities":["code.ordinary.exec.v1"]}});
    let fixture = json!({"protocol":2,"generation":"g","kind":"request","requestId":"r","method":"hello","params":{"capabilities":["code.fixture.v1"]}});
    let request: OrdinaryCodeRequest = serde_json::from_value(ordinary.clone()).unwrap();
    request
        .validate_for_scope("g", ORDINARY_CODE_SCOPE)
        .unwrap();
    assert!(request
        .validate_for_scope("stale", ORDINARY_CODE_SCOPE)
        .is_err());
    assert!(request.validate_for_scope("g", "code.fixture.v1").is_err());
    assert!(validate_for_scope("").is_err());
    assert!(serde_json::from_value::<OrdinaryCodeRequest>(fixture.clone()).is_err());
    assert!(serde_json::from_value::<FixtureCodeRequest>(ordinary).is_err());
    serde_json::from_value::<FixtureCodeRequest>(fixture).unwrap();
}

#[test]
fn exec_request_builder_keeps_the_same_narrow_schema_as_wire_admission() {
    let params = json!({"target":{"projectId":"p","taskId":"t"},"expected":{"selection":"selected"},"transport":"exec","fullAccess":false,"workspaceTools":false});
    let operation: OrdinaryCodeOperation =
        serde_json::from_value(json!({"method":"code.runtime.connect","params":params})).unwrap();
    let request = OrdinaryCodeRequest::new("g".into(), "r".into(), operation).unwrap();
    let valid = serde_json::to_value(request).unwrap();
    for (key, value) in [
        ("transport", json!("msp")),
        ("workspaceTools", json!(true)),
        ("workspaceToolset", json!("analysis-v1")),
        ("env", json!({})),
        ("browserTaskId", json!("forged")),
    ] {
        let mut forged = valid.clone();
        forged["params"][key] = value;
        assert!(
            serde_json::from_value::<OrdinaryCodeRequest>(forged).is_err(),
            "{key}"
        );
    }
}

#[test]
fn ordinary_runtime_cannot_accept_fixture_or_interactive_claims() {
    let corpus = corpus();
    let valid = corpus["validResponses"]
        .as_array()
        .unwrap()
        .iter()
        .find(|value| value["method"] == "code.task.read")
        .unwrap()
        .clone();
    for (key, value) in [
        ("simulation", json!(true)),
        ("modelsSupported", json!(true)),
        ("workspaceTools", json!(true)),
        ("interactiveAvailable", json!(true)),
        ("transport", json!("msp")),
        ("modelCatalog", json!({"models":[]})),
    ] {
        let mut forged = valid.clone();
        forged["result"]["items"][0][key] = value;
        assert!(
            serde_json::from_value::<OrdinaryCodeResponse>(forged).is_err(),
            "{key}"
        );
    }
    let mut wrong_section = valid;
    wrong_section["result"]["section"] = json!("summary");
    assert!(serde_json::from_value::<OrdinaryCodeResponse>(wrong_section).is_err());
}

#[test]
fn inherited_page_bounds_and_unavailable_result_guards_stay_closed() {
    let page = json!({"protocol":2,"generation":"g","kind":"response","requestId":"r","method":"code.tasks.page","result":{"items":[],"nextCursor":null}});
    serde_json::from_value::<OrdinaryCodeResponse>(page.clone()).unwrap();
    let mut too_many = page.clone();
    too_many["result"]["items"] = json!((0..101)
        .map(|i| json!({"id":format!("t{i}"),"projectId":"p","title":"Owned"}))
        .collect::<Vec<_>>());
    assert!(serde_json::from_value::<OrdinaryCodeResponse>(too_many).is_err());
    let mut unavailable_success = page;
    unavailable_success["method"] = json!("code.runtime.approval");
    assert!(serde_json::from_value::<OrdinaryCodeResponse>(unavailable_success).is_err());
    let error = json!({"protocol":2,"generation":"g","kind":"response","requestId":"r","method":"code.snapshot","error":{"code":"unknown","message":"é".repeat(8192)}});
    serde_json::from_value::<OrdinaryCodeResponse>(error.clone()).unwrap();
    for message in ["x".repeat(16385), "é".repeat(8193), "\0".into()] {
        let mut forged = error.clone();
        forged["error"]["message"] = json!(message);
        assert!(serde_json::from_value::<OrdinaryCodeResponse>(forged).is_err());
    }
}

#[test]
fn ordinary_checkpoint_file_page_scope_retains_the_checkpoint_id() {
    let value = json!({"protocol":2,"generation":"g","kind":"request","requestId":"checkpoint-page","method":"code.review.filePage","params":{"taskId":"t","scope":"checkpoint","checkpointId":"checkpoint","path":"file.txt","revision":"r"}});
    let request: OrdinaryCodeRequest = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(request).unwrap(), value);
}
