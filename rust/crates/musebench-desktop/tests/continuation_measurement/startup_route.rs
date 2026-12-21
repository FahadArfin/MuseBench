// Tests-first for the real CodeContext -> retained composer startup path.
// Synthetic GPUI edits: these are not proof of physical/Sky input.
use super::*;
use crate::continuation_measurement_code::{CodeArmStatus, CodeInputClock, STARTUP_INPUT};
use crate::continuation_measurement_contract::{digest, TrustedMeasurementBinding, ValidatedMeasurementPlan};
use gpui_kit::EntityInputHandler;

fn startup_plan() -> ValidatedMeasurementPlan {
    let value: serde_json::Value = serde_json::from_str(include_str!("../fixtures/continuation_measurement_contract2.json")).unwrap();
    let raw = value["runs"].as_array().unwrap().iter().find(|v| v["id"] == "full120s-mixed-edit-personal120").unwrap()["canonicalPlan"].as_str().unwrap();
    ValidatedMeasurementPlan::parse(raw.as_bytes(), &TrustedMeasurementBinding {
        session_id: "20261109-0000-4000-8000-000000000001".into(), target: "native".into(),
        source_sha256: "a".repeat(64), artifact_sha256: "b".repeat(64), corpus_sha256: "c".repeat(64),
        preparation_sha256: "d".repeat(64), plan_sha256: digest(raw.as_bytes()),
    }).unwrap()
}
fn startup_draw(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.activate_window());
    cx.cx.run_until_parked();
    cx.update(|window, cx| { window.refresh(); window.draw(cx).clear(cx); });
    cx.cx.run_until_parked();
}
fn startup_attach(cx: &mut VisualTestContext, panel: &Entity<CodeContextView>) {
    cx.update(|window, cx| panel.update(cx, |p, cx| {
        p.measurement_attach_startup(startup_plan(), CodeInputClock::from_origin(Instant::now()), cx).unwrap();
        p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| i.focus(window, cx)));
    }));
    startup_draw(cx);
}
#[gpui_kit::test]
fn startup_focus_guidance_reports_actual_unfocused_editable_composer_only(cx: &mut TestAppContext) {
    native_fixture(cx, |cx, panel, _, _| {
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| {
            let composer = p.composer().unwrap();
            let elsewhere = cx.focus_handle(); window.focus(&elsewhere, cx);
            let guidance = p.measurement_startup_focus_target(window, cx).expect("unfocused actual composer guidance");
            assert_eq!(guidance["kind"], "startup-focus");
            assert_eq!(guidance["accessibilityId"], "code.chat.composer");
            assert_eq!(guidance["viewId"], format!("code-composer-{}", composer.entity_id()));
            assert!(guidance.get("text").is_none());
            composer.update(cx, |c, cx| c.input.update(cx, |i, cx| i.focus(window, cx)));
            assert!(p.measurement_startup_focus_target(window, cx).is_none());
        }));
    });
}
#[gpui_kit::test]
fn startup_preflight_waits_for_real_focus_and_attached_paint(cx: &mut TestAppContext) {
    native_fixture(cx, |cx, panel, _, _| {
        cx.update(|window, cx| panel.update(cx, |p, cx| {
            let composer = p.composer().unwrap();
            composer.update(cx, |c, cx| c.input.update(cx, |i, cx| i.set_disabled(true, cx)));
            assert!(!p.measurement_startup_attachable(window, cx));
            composer.update(cx, |c, cx| c.input.update(cx, |i, cx| { i.set_disabled(false, cx); i.focus(window, cx); }));
        }));
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| {
            assert!(p.measurement_startup_attachable(window, cx));
            p.measurement_attach_startup(startup_plan(), CodeInputClock::from_origin(Instant::now()), cx).unwrap();
            assert!(!p.measurement_startup_attachable(window, cx));
            assert!(!p.measurement_startup_armable(window, cx).unwrap());
        }));
        startup_draw(cx);
        assert!(cx.update(|window, cx| panel.update(cx, |p, cx| p.measurement_startup_armable(window, cx).unwrap())));
    });
}
#[gpui_kit::test]
fn startup_route_arms_retained_composer_and_requires_matching_handler_and_later_paint(cx: &mut TestAppContext) {
    native_fixture(cx, |cx, panel, _, _| {
        startup_attach(cx, panel);
        let (request, initial_status) = cx.update(|window, cx| panel.update(cx, |p, cx| {
            let request = p.measurement_arm_startup(window, cx).unwrap();
            let status = p.measurement_startup_status(window, cx).unwrap();
            (request, status)
        }));
        assert_eq!(request.action_id, "startup");
        let composer_id = panel.read_with(cx, |p, _| p.composer().unwrap().entity_id());
        assert_eq!(request.view.id, format!("code-composer-{}", composer_id));
        assert_eq!(request.source_id, format!("code-input-{}", composer_id));
        assert!(request.layout_epoch > 0);
        assert_eq!(initial_status, CodeArmStatus::Pending);
        startup_draw(cx);
        assert_eq!(cx.update(|window, cx| panel.update(cx, |p, cx| p.measurement_startup_status(window, cx).unwrap())), CodeArmStatus::Armed);
        assert!(cx.update(|window, cx| panel.update(cx, |p, cx| p.measurement_take_startup_input(window, cx).unwrap())).is_none());
        cx.update(|window, cx| panel.update(cx, |p, cx| {
            p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| {
                let len = i.value().encode_utf16().count(); i.replace_text_in_range(Some(0..len), STARTUP_INPUT, window, cx);
            }));
            assert!(p.measurement_take_startup_input(window, cx).unwrap().is_none());
        }));
        startup_draw(cx);
        let proof = cx.update(|window, cx| panel.update(cx, |p, cx| p.measurement_take_startup_input(window, cx).unwrap())).unwrap();
        let evidence = proof.evidence();
        assert_eq!(evidence.owner.id, format!("code-context-{}", panel.entity_id()));
        assert_eq!(evidence.action_id, request.action_id); assert_eq!(evidence.owner.view, request.view);
        assert_eq!(evidence.owner.source_id, request.source_id); assert_eq!(evidence.input_serial, request.input_serial);
        assert_eq!(evidence.text_sha256, digest(STARTUP_INPUT.as_bytes())); assert!(evidence.layout_epoch > request.layout_epoch);
        // Fixture-only canonical record and real ledger transition; no runtime authority.
        use crate::continuation_measurement_ledger::{MeasurementLedger, OwnerRecord, PhaseOwner, ReadyReceipt};
        let mut ledger = MeasurementLedger::new(startup_plan(), PhaseOwner { id: "phase-owner".into(), generation: "phase-generation".into(), phase_id: "mixed-phase".into() }, 0).unwrap();
        let prepared = ledger.prepare_owner_record(OwnerRecord::Startup(&proof)).unwrap();
        let observation = prepared.observation();
        ledger.admit_ready(evidence.update_elapsed_ms, ReadyReceipt { observation, view: evidence.owner.view.clone(), trusted: true, committed: true, visible: true, focused: true, editable: true }).unwrap();
        ledger.commit_owner_record(prepared).unwrap();
        let bytes = ledger.latest_owned_receipt_bytes_fixture().unwrap();
        let record: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(record["kind"], "startup-ready");
        assert_eq!(record["actionId"], "startup"); assert_eq!(record["contentSha256"], digest(STARTUP_INPUT.as_bytes()));
        assert_eq!(record["inputOwnerId"], evidence.owner.id); assert_eq!(record["viewId"], evidence.owner.view.id);
        assert_eq!(record["sourceId"], evidence.owner.source_id); assert_eq!(record["sequence"], 1);
        assert_eq!(serde_json::to_vec(&record).unwrap(), bytes);
        assert!(cx.update(|window, cx| panel.update(cx, |p, cx| p.measurement_take_startup_input(window, cx).unwrap())).is_none());
    });
}
#[gpui_kit::test]
fn startup_route_rejects_changed_input_after_matching_paint(cx: &mut TestAppContext) {
    native_fixture(cx, |cx, panel, _, _| {
        startup_attach(cx, panel);
        cx.update(|window, cx| panel.update(cx, |p, cx| { p.measurement_arm_startup(window, cx).unwrap(); }));
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| {
            let len = i.value().encode_utf16().count(); i.replace_text_in_range(Some(0..len), STARTUP_INPUT, window, cx);
        }))));
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| {
            let len = i.value().encode_utf16().count(); i.replace_text_in_range(Some(0..len), "changed", window, cx);
        }))));
        assert!(cx.update(|window, cx| panel.update(cx, |p, cx| p.measurement_take_startup_input(window, cx))).is_err());
    });
}
#[gpui_kit::test]
fn startup_route_rejects_changed_then_restored_input_after_paint(cx: &mut TestAppContext) {
    native_fixture(cx, |cx, panel, _, _| {
        startup_attach(cx, panel);
        cx.update(|window, cx| panel.update(cx, |p, cx| { p.measurement_arm_startup(window, cx).unwrap(); }));
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| {
            let len = i.value().encode_utf16().count(); i.replace_text_in_range(Some(0..len), STARTUP_INPUT, window, cx);
        }))));
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| {
            let len = i.value().encode_utf16().count(); i.replace_text_in_range(Some(0..len), "changed", window, cx);
            let len = i.value().encode_utf16().count(); i.replace_text_in_range(Some(0..len), STARTUP_INPUT, window, cx);
        }))));
        assert!(cx.update(|window, cx| panel.update(cx, |p, cx| p.measurement_take_startup_input(window, cx))).is_err());
    });
}
#[gpui_kit::test]
fn startup_route_rejects_disabling_after_matching_paint(cx: &mut TestAppContext) {
    native_fixture(cx, |cx, panel, _, _| {
        startup_attach(cx, panel);
        cx.update(|window, cx| panel.update(cx, |p, cx| { p.measurement_arm_startup(window, cx).unwrap(); }));
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| {
            let len = i.value().encode_utf16().count(); i.replace_text_in_range(Some(0..len), STARTUP_INPUT, window, cx);
        }))));
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| {
            p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| i.set_disabled(true, cx)));
            assert!(!p.composer().unwrap().read(cx).input.read(cx).is_editable());
            assert!(p.measurement_take_startup_input(window, cx).is_err());
        }));
    });
}
#[gpui_kit::test]
fn startup_focus_guidance_never_reoffers_after_armed_blur(cx: &mut TestAppContext) {
    native_fixture(cx, |cx, panel, _, _| {
        startup_attach(cx, panel);
        cx.update(|window, cx| panel.update(cx, |p, cx| { p.measurement_arm_startup(window, cx).unwrap(); }));
        startup_draw(cx);
        assert_eq!(cx.update(|window, cx| panel.update(cx, |p, cx| p.measurement_startup_status(window, cx).unwrap())), CodeArmStatus::Armed);
        cx.update(|window, cx| { let elsewhere = cx.focus_handle(); window.focus(&elsewhere, cx); });
        cx.cx.run_until_parked();
        cx.update(|window, cx| panel.update(cx, |p, cx| {
            assert!(p.measurement_startup_focus_target(window, cx).is_none());
            assert!(p.measurement_startup_status(window, cx).is_err());
        }));
    });
}
#[gpui_kit::test]
fn startup_route_rejects_blur_then_refocus_after_matching_paint(cx: &mut TestAppContext) {
    native_fixture(cx, |cx, panel, _, _| {
        startup_attach(cx, panel);
        cx.update(|window, cx| panel.update(cx, |p, cx| { p.measurement_arm_startup(window, cx).unwrap(); }));
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| {
            let len = i.value().encode_utf16().count(); i.replace_text_in_range(Some(0..len), STARTUP_INPUT, window, cx);
        }))));
        startup_draw(cx);
        cx.update(|window, cx| { let elsewhere = cx.focus_handle(); window.focus(&elsewhere, cx); });
        cx.cx.run_until_parked();
        cx.update(|window, cx| panel.update(cx, |p, cx| p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| i.focus(window, cx)))));
        assert!(cx.update(|window, cx| panel.update(cx, |p, cx| p.measurement_take_startup_input(window, cx))).is_err());
    });
}
#[gpui_kit::test]
fn startup_route_fences_changed_selection_before_handoff(cx: &mut TestAppContext) {
    native_fixture(cx, |cx, panel, _, _| {
        startup_attach(cx, panel);
        cx.update(|window, cx| panel.update(cx, |p, cx| { p.measurement_arm_startup(window, cx).unwrap(); }));
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| {
            p.state.selection_epoch += 1;
            assert!(p.measurement_startup_status(window, cx).is_err());
            assert!(p.measurement_take_startup_input(window, cx).is_err());
        }));
    });
}

// Controlled witness data exercises owner/ledger boundaries only. Real source
// readiness is checked separately by the actual shell and Personal owners.
fn controlled_start_witness(preparation: &str) -> crate::continuation_measurement_ledger::MixedStartWitness {
    use crate::continuation_measurement_ledger::{MixedStartWitness, PersonalReadyDocument, PersonalReadyWitness, ViewIdentity};
    use crate::continuation_measurement_editor_proof::{PreparedEditorFacts, PreparedEditorWitness};
    let doc = |destination: &str, view: &str, origin: &str| PersonalReadyDocument {
        destination: destination.into(), view_id: view.into(), generation: "fixture-generation".into(),
        account_generation: 1, navigation_epoch: 1, origin: origin.into(), source_sha256: "a".repeat(64),
        source_action_id: "fixture-source-check".into(), callback_serial: 1,
    };
    let plan = startup_plan_bound_to(preparation);
    let action_id = plan.actions()[0].id.clone();
    let phase = crate::continuation_measurement_ledger::MeasurementLedger::new(plan,
        crate::continuation_measurement_ledger::PhaseOwner { id: "fixture-owner".into(), generation: "fixture-phase-generation".into(), phase_id: "mixed-phase".into() }, 0).unwrap().binding();
    MixedStartWitness { editor: PreparedEditorWitness::mint(PreparedEditorFacts {
        phase, action_id, item_id: "20261106-0000-4000-8000-000000000000".into(), kind: "design".into(), saved_revision: 0,
        document_sha256: "a".repeat(64), generation: "editor-generation".into(),
        view: ViewIdentity { id: "editor-view".into(), epoch: 1 }, paint_serial: 1, observer_serial: 1,
    }), personal: PersonalReadyWitness { partition_sha256: "b".repeat(64), documents: [
        doc("bot", "bot-view", "https://muse.ai"), doc("chat", "chat-view", "https://www.meta.ai"),
        doc("ideas", "ideas-view", "https://muse.ai") ] } }
}
fn startup_plan_bound_to(preparation: &str) -> ValidatedMeasurementPlan {
    let value: serde_json::Value = serde_json::from_str(include_str!("../fixtures/continuation_measurement_contract2.json")).unwrap();
    let raw = value["runs"].as_array().unwrap().iter().find(|v| v["id"] == "full120s-mixed-edit-personal120").unwrap()["canonicalPlan"].as_str().unwrap();
    assert_eq!(raw.matches(&"d".repeat(64)).count(), 1);
    let text = raw.replace(&"d".repeat(64), preparation);
    ValidatedMeasurementPlan::parse(text.as_bytes(), &TrustedMeasurementBinding {
        session_id: "20261109-0000-4000-8000-000000000001".into(), target: "native".into(),
        source_sha256: "a".repeat(64), artifact_sha256: "b".repeat(64), corpus_sha256: "c".repeat(64),
        preparation_sha256: preparation.into(), plan_sha256: digest(text.as_bytes()),
    }).unwrap()
}
#[gpui_kit::test]
fn startup_owner_joins_actual_code_proof_and_only_one_local_origin(cx: &mut TestAppContext) {
    native_fixture(cx, |cx, panel, _, fixture| {
        let origin = Instant::now();
        let profile_path = fixture.join("profiles/mixed-start-check");
        std::fs::create_dir_all(&profile_path).unwrap();
        let profile = std::sync::Arc::new(musebench_platform::profile::PilotProfile::open(fixture, &profile_path).unwrap());
        std::fs::create_dir(profile_path.join("work")).unwrap();
        let store = b"actual-fixture-store";
        std::fs::write(profile_path.join("work/manifest.json"), store).unwrap();
        let receipt = serde_json::json!({"schemaVersion":1,"scope":"source-backed-prelaunch-not-runtime-evidence","profile":profile.data_dir.to_string_lossy(),"closed":true,
            "ownerReceipts":[{"name":"work","status":"closed"},{"name":"controller","status":"closed"}],
            "observed":{"library":{"count":200},"editorTarget":{"itemId":"20261106-0000-4000-8000-000000000000","kind":"design","revision":0,"documentSha256":"a".repeat(64)}},
            "files":[{"relative":"work/manifest.json","bytes":store.len(),"sha256":digest(store)}]});
        let bytes = serde_json::to_vec(&receipt).unwrap();
        std::fs::write(profile_path.join("continuation-preparation.json"), &bytes).unwrap();
        let preparation = digest(&bytes);
        let make_owner = || {
            let ledger = crate::continuation_measurement_ledger::MeasurementLedger::new(startup_plan_bound_to(&preparation),
                crate::continuation_measurement_ledger::PhaseOwner { id: "fixture-owner".into(), generation: "fixture-phase-generation".into(), phase_id: "mixed-phase".into() }, 0).unwrap();
            crate::continuation_measurement_runtime::MeasurementRunOwner::new_prepared_local_verified(profile.clone(), ledger, origin).unwrap()
        };
        let mut owner = make_owner();
        cx.update(|window, cx| panel.update(cx, |p, cx| {
            p.measurement_attach_startup(startup_plan_bound_to(&preparation), CodeInputClock::from_origin(origin), cx).unwrap();
            p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| i.focus(window, cx)));
        }));
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| { p.measurement_arm_startup(window, cx).unwrap(); }));
        startup_draw(cx);
        cx.update(|window, cx| panel.update(cx, |p, cx| p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| {
            let len = i.value().encode_utf16().count(); i.replace_text_in_range(Some(0..len), STARTUP_INPUT, window, cx);
        }))));
        startup_draw(cx);
        let proof = cx.update(|window, cx| panel.update(cx, |p, cx| p.measurement_take_startup_input(window, cx).unwrap())).unwrap();
        assert_eq!(proof.origin(), origin);
        assert!(cx.update(|_, cx| panel.read(cx).measurement_startup_proof_current(&proof, cx).unwrap()).is_some());
        let wrong_ledger = crate::continuation_measurement_ledger::MeasurementLedger::new(startup_plan_bound_to(&preparation),
            crate::continuation_measurement_ledger::PhaseOwner { id: "fixture-owner".into(), generation: "fixture-phase-generation".into(), phase_id: "mixed-phase".into() }, 0).unwrap();
        let mut wrong_clock = crate::continuation_measurement_runtime::MeasurementRunOwner::new_prepared_local_verified(profile.clone(), wrong_ledger, origin + std::time::Duration::from_nanos(1)).unwrap();
        let continuity = cx.update(|_, cx| panel.read(cx).measurement_startup_proof_current(&proof, cx).unwrap()).unwrap();
        assert!(wrong_clock.measurement_mixed_start(Instant::now(), &proof, || Ok(Some((controlled_start_witness(&preparation), continuity)))).is_err());
        assert!(!owner.measurement_mixed_start(Instant::now(), &proof, || Ok(None)).unwrap());
        assert_eq!(owner.ledger_snapshot_fixture().event_count, 0);
        let mut invalid = controlled_start_witness(&preparation); invalid.personal.documents[1].account_generation += 1;
        let mut denied = make_owner();
        let continuity = cx.update(|_, cx| panel.read(cx).measurement_startup_proof_current(&proof, cx).unwrap()).unwrap();
        assert!(denied.measurement_mixed_start(Instant::now(), &proof, || Ok(Some((invalid, continuity)))).is_err());
        assert_eq!(denied.outcome_fixture(), "unknown");
        for alter in ["phase", "action", "document"] {
            let crate::continuation_measurement_ledger::MixedStartWitness { editor, personal } = controlled_start_witness(&preparation);
            let mut facts = editor.into_facts();
            match alter {
                "phase" => facts.phase.owner.phase_id = "wrong-phase".into(),
                "action" => facts.action_id = "wrong-action".into(),
                _ => facts.document_sha256 = "c".repeat(64),
            }
            let witness = crate::continuation_measurement_ledger::MixedStartWitness {
                editor: crate::continuation_measurement_editor_proof::PreparedEditorWitness::mint(facts), personal,
            };
            let continuity = cx.update(|_, cx| panel.read(cx).measurement_startup_proof_current(&proof, cx).unwrap()).unwrap();
            let mut mismatch = make_owner();
            assert!(mismatch.measurement_mixed_start(Instant::now(), &proof, || Ok(Some((witness, continuity)))).is_err(), "mismatch {alter} must fence");
            assert!(mismatch.ledger_snapshot_fixture().phase_origin_ms.is_none());
        }
        let continuity = cx.update(|_, cx| panel.read(cx).measurement_startup_proof_current(&proof, cx).unwrap()).unwrap();
        assert!(owner.measurement_mixed_start(Instant::now(), &proof, || Ok(Some((controlled_start_witness(&preparation), continuity)))).unwrap());
        let snapshot = owner.ledger_snapshot_fixture();
        assert_eq!(snapshot.event_count, 2);
        assert!(snapshot.phase_origin_ms.is_some());
        let continuity = cx.update(|_, cx| panel.read(cx).measurement_startup_proof_current(&proof, cx).unwrap()).unwrap();
        assert!(owner.measurement_mixed_start(Instant::now(), &proof, || Ok(Some((controlled_start_witness(&preparation), continuity)))).is_err());
        let mut late = make_owner();
        let continuity = cx.update(|_, cx| panel.read(cx).measurement_startup_proof_current(&proof, cx).unwrap()).unwrap();
        assert!(late.measurement_mixed_start(origin + std::time::Duration::from_millis(60_001), &proof, || Ok(Some((controlled_start_witness(&preparation), continuity)))).is_err());
        assert_eq!(late.ledger_snapshot_fixture().event_count, 1); // failure event, never ready/start
        assert!(late.ledger_snapshot_fixture().phase_origin_ms.is_none());
        cx.update(|window, cx| panel.update(cx, |p, cx| p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| {
            let len = i.value().encode_utf16().count(); i.replace_text_in_range(Some(0..len), "changed", window, cx);
            let len = i.value().encode_utf16().count(); i.replace_text_in_range(Some(0..len), STARTUP_INPUT, window, cx);
        }))));
        assert!(cx.update(|_, cx| panel.read(cx).measurement_startup_proof_current(&proof, cx).unwrap()).is_none());
    });
}
