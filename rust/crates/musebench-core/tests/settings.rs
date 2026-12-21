use musebench_core::settings::*;
use serde_json::json;

fn snapshot(account: u64, revision: u64) -> SettingsSnapshot {
    serde_json::from_value(json!({"scopeId":"project-a","generation":"host-1","accountGeneration":account,"revision":revision})).unwrap()
}
#[test]
fn changed_scope_fences_old_account_replies_and_commands() {
    let mut model = SettingsModel::new("host-1", "project-a", 0);
    assert!(model.apply(snapshot(0, 2)));
    let previous = model.context();
    model.switch_scope("project-b", 1);
    assert!(!model.apply(snapshot(0, 3)));
    assert!(!model.accepts(&previous));
    let mut next = snapshot(1, 4);
    next.scope_id = "project-b".into();
    assert!(model.apply(next));
    assert!(model.accepts(&model.context()));
}
#[test]
fn strict_commands_reject_invalid_preferences_and_secret_payloads() {
    for input in [
        json!({"type":"preference","key":"theme","value":"neon"}),
        json!({"type":"preference","key":"theme","value":"light","secret":"hidden"}),
        json!({"type":"credential","key":"hidden"}),
    ] {
        assert!(parse_command(input).is_err());
    }
    assert!(parse_command(json!({"type":"preference","key":"theme","value":"light"})).is_ok());
    assert!(
        serde_json::from_value::<SecureInputRequest>(json!({"kind":"apiKey","key":"hidden"}))
            .is_err()
    );
}
#[test]
fn model_catalog_and_review_commands_are_bound_to_source_snapshot() {
    let mut model = SettingsModel::new("host-1", "project-a", 0);
    let mut value = serde_json::to_value(snapshot(0, 2)).unwrap();
    value["modelOptions"] = json!({"status":"completed","models":[{"id":"fixture-provider-model","label":"Fixture","efforts":["high"],"isDefault":true}],"digest":"catalog-1"});
    assert!(model.apply(serde_json::from_value(value).unwrap()));
    assert!(model.allows(&SettingsCommand::Model {
        id: "fixture-provider-model".into(),
        catalog_digest: "catalog-1".into()
    }));
    assert!(!model.allows(&SettingsCommand::Model {
        id: "other".into(),
        catalog_digest: "catalog-1".into()
    }));
    assert!(!model.allows(&SettingsCommand::Model {
        id: "fixture-provider-model".into(),
        catalog_digest: "old".into()
    }));
    assert!(!model.allows(&SettingsCommand::ServerAction {
        name: "server".into(),
        action: ServerAction::Enable,
        revision: "old".into(),
        catalog_digest: "old".into(),
        reviewed: false
    }));
}
#[test]
fn snapshot_rejects_unbounded_rows_or_sensitive_diagnostic_fields() {
    let mut value = serde_json::to_value(snapshot(0, 2)).unwrap();
    value["diagnostics"] = json!({"status":"completed","token":"secret"});
    assert!(serde_json::from_value::<SettingsSnapshot>(value).is_err());
    let mut next = snapshot(0, 3);
    next.model_options.models = (0..201)
        .map(|_| ModelOption {
            id: "fixture".into(),
            label: "Fixture".into(),
            efforts: vec![],
            is_default: false,
        })
        .collect();
    let mut model = SettingsModel::new("host-1", "project-a", 0);
    assert!(!model.apply(next));
}
#[test]
fn model_control_requires_the_selected_reasoning_effort() {
    let mut model = SettingsModel::new("host-1", "project-a", 0);
    let mut next = snapshot(0, 2);
    next.model_options.status = SettingsStatus::Completed;
    next.model_options.digest = "catalog-1".into();
    next.model_options.options.reasoning = Some("high".into());
    next.model_options.models.push(ModelOption {
        id: "low-only".into(),
        label: "Low only".into(),
        efforts: vec!["low".into()],
        is_default: false,
    });
    assert!(model.apply(next));
    assert!(!model.allows(&SettingsCommand::Model {
        id: "low-only".into(),
        catalog_digest: "catalog-1".into()
    }));
}
#[test]
fn settings_snapshot_reply_keeps_source_wire_shape() {
    let reply: SettingsReply = serde_json::from_value(
        json!({"scopeId":"project-a","generation":"host-1","accountGeneration":0,"revision":2}),
    )
    .unwrap();
    let encoded = serde_json::to_value(reply).unwrap();
    assert_eq!(encoded["scopeId"], "project-a");
    assert_eq!(encoded["generation"], "host-1");
    assert_eq!(encoded["revision"], 2);
    assert!(encoded.get("Snapshot").is_none());
}
#[test]
fn server_grant_requires_a_reviewable_source_destination() {
    let mut model = SettingsModel::new("host-1", "project-a", 0);
    let mut next = snapshot(0, 2);
    next.tools.status = SettingsStatus::Completed;
    next.tools.digest = "review-1".into();
    next.tools.servers.push(Server {
        name: "docs".into(),
        revision: "rev-1".into(),
        reviewable: true,
        ..Default::default()
    });
    assert!(
        !model.apply(next),
        "a name plus revision without destination must not grant source access"
    );
}
