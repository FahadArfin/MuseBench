// Owner/ledger tests-first. Synthetic inputs here are fixture facts, not native evidence.
use crate::continuation_measurement_contract::{
    MeasurementOperation, TrustedMeasurementBinding, ValidatedMeasurementPlan,
};
use crate::continuation_measurement_editor_proof::{EditorOpenFacts, EditorOpenProof};
use crate::continuation_measurement_ledger::{ActionReceipt, MeasurementLedger, ViewIdentity};
use crate::continuation_measurement_ledger::{
    Observation, PhaseAdmission, PhaseOwner, ReadyReceipt, StartReceipt,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

fn fixture() -> (MeasurementLedger, ActionReceipt, EditorOpenFacts) {
    let fixtures: Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/continuation_measurement_contract2.json"
    ))
    .unwrap();
    let plan = fixtures["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == "full120s-mixed-edit-personal120")
        .unwrap()["canonicalPlan"]
        .as_str()
        .unwrap();
    let hash = format!("{:x}", Sha256::digest(plan.as_bytes()));
    let binding = TrustedMeasurementBinding {
        session_id: "20261109-0000-4000-8000-000000000001".into(),
        target: "native".into(),
        source_sha256: "a".repeat(64),
        artifact_sha256: "b".repeat(64),
        corpus_sha256: "c".repeat(64),
        preparation_sha256: "d".repeat(64),
        plan_sha256: hash,
    };
    let plan = ValidatedMeasurementPlan::parse(plan.as_bytes(), &binding).unwrap();
    let action = plan.actions()[0].clone();
    assert_eq!(action.operation, MeasurementOperation::EditorOpen);
    let mut ledger = MeasurementLedger::new(
        plan,
        PhaseOwner {
            id: "owner".into(),
            generation: "generation".into(),
            phase_id: "phase".into(),
        },
        0,
    )
    .unwrap();
    let obs = |ledger: &MeasurementLedger, n| Observation {
        binding: ledger.binding(),
        observation_id: format!("observation-{n}"),
        sequence: n,
        unknown: false,
        receipt_sha256: "e".repeat(64),
    };
    let view = ViewIdentity {
        id: "editor-view".into(),
        epoch: 1,
    };
    ledger
        .admit_ready(
            1,
            ReadyReceipt {
                observation: obs(&ledger, 1),
                view: view.clone(),
                trusted: true,
                committed: true,
                visible: true,
                focused: true,
                editable: true,
            },
        )
        .unwrap();
    ledger
        .start_phase(
            2,
            StartReceipt {
                observation: obs(&ledger, 2),
                admission: PhaseAdmission::PreparedLocal,
            },
        )
        .unwrap();
    let receipt = ActionReceipt {
        observation: obs(&ledger, 3),
        action_id: action.id.clone(),
        operation: action.operation,
        owner: crate::continuation_measurement_contract::MeasurementOwner::Editor,
        view: view.clone(),
        source_id: "editor-source".into(),
        baseline_revision: 4,
        revision: 4,
        layout_epoch: 1,
    };
    let proof = EditorOpenFacts {
        phase: ledger.binding(),
        item_id: "editor-item".into(),
        view,
        source_id: "editor-source".into(),
        action_id: action.id,
        observer_serial: 1,
        paint_serial: 1,
        saved_revision: 4,
        edit_sequence: 0,
        saved_sequence: 0,
        title: "Original".into(),
        document_sha256: "a".repeat(64),
        content_sha256: "b".repeat(64),
        snapshot_source: "source-saved-document".into(),
        dirty: false,
        outcome_unknown: false,
        pending_mutations: 0,
        pending_transfers: 0,
        pending_drafts: 0,
        pending_asset_streams: 0,
        flush_state: "idle".into(),
    };
    (ledger, receipt, proof)
}

#[test]
fn mixed_editor_open_consumes_fresh_clean_owner_baseline_and_advances_once() {
    let (mut ledger, receipt, proof) = fixture();
    ledger
        .admit_editor_open(2, receipt, EditorOpenProof::mint(proof))
        .expect("clean actual-owner baseline must open");
    assert_eq!(ledger.snapshot().actions_completed, 1);
    assert_eq!(ledger.snapshot().event_count, 3); // ready, phase start, open
    assert_eq!(
        ledger.due_action(2002).unwrap().unwrap().operation,
        MeasurementOperation::EditorTitle("Measurement design 0".into())
    );
}

#[test]
fn mixed_editor_open_rejects_foreign_view_without_advancing() {
    let (mut ledger, receipt, mut proof) = fixture();
    proof.view.epoch = 2;
    assert!(ledger
        .admit_editor_open(2, receipt, EditorOpenProof::mint(proof))
        .is_err());
    assert_eq!(ledger.snapshot().actions_completed, 0);
}

#[test]
fn mixed_editor_open_rejects_unclean_baseline_without_advancing() {
    let (mut ledger, receipt, mut proof) = fixture();
    proof.dirty = true;
    assert!(ledger
        .admit_editor_open(2, receipt, EditorOpenProof::mint(proof))
        .is_err());
    assert_eq!(ledger.snapshot().actions_completed, 0);
}

#[test]
fn mixed_editor_open_replay_cannot_advance_twice() {
    let (mut ledger, receipt, proof) = fixture();
    let (_, replay_receipt, replay_proof) = fixture();
    ledger
        .admit_editor_open(2, receipt, EditorOpenProof::mint(proof))
        .expect("initial owner baseline");
    assert!(ledger
        .admit_editor_open(2, replay_receipt, EditorOpenProof::mint(replay_proof))
        .is_err());
    assert_eq!(ledger.snapshot().actions_completed, 1);
}

#[test]
fn mixed_editor_open_rejects_paint_action_and_lifecycle_mismatch() {
    for case in 0..6 {
        let (mut ledger, receipt, mut proof) = fixture();
        match case {
            0 => proof.paint_serial = 0,
            1 => proof.action_id = "other-action".into(),
            2 => proof.snapshot_source = "host-retained-draft".into(),
            3 => proof.outcome_unknown = true,
            4 => proof.saved_sequence = 1,
            _ => proof.pending_mutations = 1,
        }
        assert!(
            ledger
                .admit_editor_open(2, receipt, EditorOpenProof::mint(proof))
                .is_err(),
            "case {case}"
        );
        assert_eq!(ledger.snapshot().actions_completed, 0);
    }
}

fn mutation_snapshot(
    ledger: &MeasurementLedger,
    action_id: &str,
    observer_serial: u64,
    saved_revision: u64,
    edit_sequence: u64,
    title: &str,
    content: &str,
    saved: bool,
    join: crate::continuation_measurement_editor_proof::EditorMutationJoin,
) -> crate::continuation_measurement_editor_proof::EditorMutationProof {
    use crate::continuation_measurement_editor_proof::{EditorMutationFacts, EditorMutationProof};
    let (_, _, mut snapshot) = fixture();
    snapshot.phase = ledger.binding();
    snapshot.action_id = action_id.into();
    snapshot.observer_serial = observer_serial;
    snapshot.paint_serial = match observer_serial {
        2 => 1,
        3 | 4 => 4,
        5 | 6 => 5,
        7 | 8 => 6,
        9 => 7,
        _ => 0,
    };
    snapshot.saved_revision = saved_revision;
    snapshot.edit_sequence = edit_sequence;
    snapshot.saved_sequence = if saved { edit_sequence } else { 0 };
    snapshot.title = title.into();
    snapshot.content_sha256 = content.repeat(64);
    snapshot.snapshot_source = if saved {
        "source-saved-document"
    } else {
        "host-retained-draft"
    }
    .into();
    snapshot.dirty = !saved;
    EditorMutationProof::test_mint(EditorMutationFacts {
        snapshot,
        join,
        retained_sequence: (!saved).then_some(edit_sequence),
        non_title_sha256: Some("9".repeat(64)),
    })
}
fn next_observation(ledger: &MeasurementLedger, n: u64) -> Observation {
    Observation {
        binding: ledger.binding(),
        observation_id: format!("observation-{n}"),
        sequence: n,
        unknown: false,
        receipt_sha256: "e".repeat(64),
    }
}
fn mutation_receipt(
    ledger: &MeasurementLedger,
    action: &crate::continuation_measurement_contract::MeasurementAction,
    n: u64,
    layout: u64,
    baseline: u64,
    revision: u64,
) -> ActionReceipt {
    ActionReceipt {
        observation: next_observation(ledger, n),
        action_id: action.id.clone(),
        operation: action.operation.clone(),
        owner: crate::continuation_measurement_contract::MeasurementOwner::Editor,
        view: ViewIdentity {
            id: "editor-view".into(),
            epoch: 1,
        },
        source_id: "editor-source".into(),
        baseline_revision: baseline,
        revision,
        layout_epoch: layout,
    }
}

#[::core::prelude::v1::test]
fn mixed_editor_mutations_accept_retained_sequence_and_autosaved_equal_revision_with_causal_proofs()
{
    use crate::continuation_measurement_editor_proof::{
        EditorCommandProof, EditorCompletionProof, EditorMutationJoin,
    };
    use crate::continuation_measurement_ledger::{InputReceipt, InputRequest};
    let (mut ledger, open, proof) = fixture();
    ledger
        .admit_editor_open(2, open, EditorOpenProof::mint(proof))
        .unwrap();
    let title = ledger.due_action(2002).unwrap().unwrap();
    let baseline = mutation_snapshot(
        &ledger,
        &title.id,
        2,
        4,
        0,
        "Original",
        "b",
        true,
        EditorMutationJoin::Baseline,
    );
    ledger
        .arm_editor(2002, &title.id, baseline)
        .expect("owner-bound title arm");
    let v = ViewIdentity {
        id: "editor-view".into(),
        epoch: 1,
    };
    ledger
        .arm_input(
            2002,
            InputRequest {
                action_id: title.id.clone(),
                view: v.clone(),
                source_id: "editor-source".into(),
                baseline_revision: 4,
                input_serial: 1,
                layout_epoch: 2,
            },
        )
        .unwrap();
    let input = InputReceipt {
        observation: next_observation(&ledger, 4),
        action_id: title.id.clone(),
        view: v,
        source_id: "editor-source".into(),
        revision: 4,
        input_serial: 1,
        content_sha256: format!("{:x}", Sha256::digest("Measurement design 0".as_bytes())),
        layout_epoch: 3,
        handler_observed: true,
        visible: true,
        focused: true,
        editable: true,
    };
    let permit = ledger
        .admit_editor_input(2002, input)
        .expect("retained edit may keep saved revision");
    let observed = mutation_snapshot(
        &ledger,
        &title.id,
        3,
        4,
        1,
        "Measurement design 0",
        "c",
        false,
        EditorMutationJoin::Input {
            input_serial: 1,
            observation_id: "observation-4".into(),
            observation_sequence: 4,
        },
    );
    let r = mutation_receipt(&ledger, &title, 5, 4, 4, 4);
    ledger
        .admit_editor(2002, r, EditorCompletionProof::test_input(observed, permit))
        .unwrap();
    for (
        at,
        expected,
        seq,
        title_text,
        content,
        saved_revision,
        saved,
        serial,
        callback,
        layout,
        obs,
    ) in [
        (
            4002,
            MeasurementOperation::EditorUndo,
            2,
            "Original",
            "b",
            4,
            false,
            5,
            1,
            5,
            6,
        ),
        (
            6002,
            MeasurementOperation::EditorRedo,
            3,
            "Measurement design 0",
            "c",
            5,
            true,
            7,
            2,
            6,
            7,
        ),
        (
            8002,
            MeasurementOperation::EditorSave,
            3,
            "Measurement design 0",
            "c",
            5,
            true,
            9,
            3,
            7,
            8,
        ),
    ] {
        let action = ledger.due_action(at).unwrap().unwrap();
        assert_eq!(action.operation, expected);
        let (prev_seq, prev_title, prev_content, prev_rev, prev_saved) = match &expected {
            MeasurementOperation::EditorUndo => (1, "Measurement design 0", "c", 4, false),
            MeasurementOperation::EditorRedo => (2, "Original", "b", 4, false),
            _ => (3, "Measurement design 0", "c", 5, true),
        };
        let baseline = mutation_snapshot(
            &ledger,
            &action.id,
            serial - 1,
            prev_rev,
            prev_seq,
            prev_title,
            prev_content,
            prev_saved,
            EditorMutationJoin::Baseline,
        );
        ledger.arm_editor(at, &action.id, baseline).unwrap();
        let final_proof = mutation_snapshot(
            &ledger,
            &action.id,
            serial,
            saved_revision,
            seq,
            title_text,
            content,
            saved,
            EditorMutationJoin::Command {
                operation: expected.clone(),
                callback_sequence: callback,
            },
        );
        let r = mutation_receipt(&ledger, &action, obs, layout, prev_rev, saved_revision);
        let command = EditorCommandProof::test_mint(action.id.clone(), callback);
        ledger
            .admit_editor(
                at,
                r,
                EditorCompletionProof::test_command(final_proof, command),
            )
            .unwrap();
    }
    assert_eq!(ledger.snapshot().actions_completed, 5);
}

#[::core::prelude::v1::test]
fn mixed_editor_title_generic_input_cannot_bypass_owner_causal_arm() {
    use crate::continuation_measurement_ledger::{InputReceipt, InputRequest};
    let (mut ledger, open, proof) = fixture();
    ledger
        .admit_editor_open(2, open, EditorOpenProof::mint(proof))
        .unwrap();
    let action = ledger.due_action(2002).unwrap().unwrap();
    let view = ViewIdentity {
        id: "editor-view".into(),
        epoch: 1,
    };
    let q = InputRequest {
        action_id: action.id.clone(),
        view: view.clone(),
        source_id: "editor-source".into(),
        baseline_revision: 4,
        input_serial: 1,
        layout_epoch: 2,
    };
    if ledger.arm_input(2002, q).is_ok() {
        let r = InputReceipt {
            observation: next_observation(&ledger, 4),
            action_id: action.id,
            view,
            source_id: "editor-source".into(),
            revision: 5,
            input_serial: 1,
            content_sha256: format!("{:x}", Sha256::digest("Measurement design 0".as_bytes())),
            layout_epoch: 3,
            handler_observed: true,
            visible: true,
            focused: true,
            editable: true,
        };
        assert!(
            ledger.admit_input(2002, r).is_err(),
            "generic input must not accept an editor title without an owner causal arm"
        );
    }
    assert_eq!(ledger.snapshot().actions_completed, 1);
}

// Isolate the actual current ledger admission for each later action. The test
// setup represents earlier completed actions; it is not source or owner proof.
fn isolated_mutation_arm(
    index: usize,
    expected: MeasurementOperation,
    saved_revision: u64,
    edit_sequence: u64,
    at: u64,
) {
    use crate::continuation_measurement_editor_proof::EditorMutationJoin;
    let (mut ledger, open, proof) = fixture();
    ledger
        .admit_editor_open(2, open, EditorOpenProof::mint(proof))
        .unwrap();
    ledger.test_seed_prior_editor_actions(index, saved_revision, edit_sequence);
    let action = ledger.due_action(at).unwrap().unwrap();
    assert_eq!(action.operation, expected);
    let (title, content, saved) = match action.operation {
        MeasurementOperation::EditorUndo => ("Measurement design 0", "c", false),
        MeasurementOperation::EditorRedo => ("Original", "b", false),
        MeasurementOperation::EditorSave => ("Measurement design 0", "c", true),
        _ => panic!("unexpected action"),
    };
    let baseline = mutation_snapshot(
        &ledger,
        &action.id,
        index as u64 + 2,
        saved_revision,
        edit_sequence,
        title,
        content,
        saved,
        EditorMutationJoin::Baseline,
    );
    ledger
        .arm_editor(at, &action.id, baseline)
        .expect("actual owner-bound editor action must arm");
    assert_eq!(ledger.snapshot().actions_completed, index);
}

#[::core::prelude::v1::test]
fn mixed_editor_undo_independent_owner_baseline_arm() {
    isolated_mutation_arm(2, MeasurementOperation::EditorUndo, 4, 1, 4002);
}
#[::core::prelude::v1::test]
fn mixed_editor_redo_independent_owner_baseline_arm() {
    isolated_mutation_arm(3, MeasurementOperation::EditorRedo, 4, 2, 6002);
}
#[::core::prelude::v1::test]
fn mixed_editor_save_independent_autosaved_owner_baseline_arm() {
    isolated_mutation_arm(4, MeasurementOperation::EditorSave, 5, 3, 8002);
}

#[::core::prelude::v1::test]
fn mixed_editor_bucket_then_action_deadline_is_inclusive_and_plus_one_fails() {
    use crate::continuation_measurement_editor_proof::EditorMutationJoin;
    use crate::continuation_measurement_ledger::ActivityReceipt;
    let make = || {
        let (mut ledger, open, proof) = fixture();
        ledger
            .admit_editor_open(2, open, EditorOpenProof::mint(proof))
            .unwrap();
        let activity = ActivityReceipt {
            observation: next_observation(&ledger, 4),
            owner: crate::continuation_measurement_contract::MeasurementOwner::Editor,
            view: ViewIdentity {
                id: "activity-editor".into(),
                epoch: 1,
            },
            bucket_index: 0,
            progress: 1,
            layout_epoch: 1,
        };
        ledger.admit_activity(3, activity).unwrap();
        let activity = ActivityReceipt {
            observation: next_observation(&ledger, 5),
            owner: crate::continuation_measurement_contract::MeasurementOwner::Personal,
            view: ViewIdentity {
                id: "activity-personal".into(),
                epoch: 1,
            },
            bucket_index: 1,
            progress: 2,
            layout_epoch: 1,
        };
        ledger.admit_activity(10002, activity).unwrap();
        ledger
    };
    let bucket_two = |ledger: &mut MeasurementLedger| {
        let activity = ActivityReceipt {
            observation: next_observation(ledger, 6),
            owner: crate::continuation_measurement_contract::MeasurementOwner::Editor,
            view: ViewIdentity {
                id: "activity-editor".into(),
                epoch: 1,
            },
            bucket_index: 2,
            progress: 3,
            layout_epoch: 2,
        };
        ledger.admit_activity(20002, activity).unwrap();
    };
    let mut exact = make();
    bucket_two(&mut exact); // observe actual bucket before the action at the shared timestamp
    let action = exact.due_action(20002).unwrap().unwrap();
    let proof = mutation_snapshot(
        &exact,
        &action.id,
        2,
        4,
        0,
        "Original",
        "b",
        true,
        EditorMutationJoin::Baseline,
    );
    assert!(
        exact.arm_editor(20002, &action.id, proof).is_ok(),
        "the original deadline is inclusive"
    );
    let mut late = make();
    bucket_two(&mut late);
    let proof = mutation_snapshot(
        &late,
        "mixed-edit-personal120-2",
        2,
        4,
        0,
        "Original",
        "b",
        true,
        EditorMutationJoin::Baseline,
    );
    assert!(late
        .arm_editor(20003, "mixed-edit-personal120-2", proof)
        .is_err());
}

fn arm_isolated_title() -> (
    MeasurementLedger,
    crate::continuation_measurement_contract::MeasurementAction,
) {
    use crate::continuation_measurement_editor_proof::EditorMutationJoin;
    let (mut ledger, open, proof) = fixture();
    ledger
        .admit_editor_open(2, open, EditorOpenProof::mint(proof))
        .unwrap();
    let action = ledger.due_action(2002).unwrap().unwrap();
    let baseline = mutation_snapshot(
        &ledger,
        &action.id,
        2,
        4,
        0,
        "Original",
        "b",
        true,
        EditorMutationJoin::Baseline,
    );
    ledger
        .arm_editor(2002, &action.id, baseline)
        .expect("title owner arm prerequisite");
    (ledger, action)
}
fn title_arm(
    action: &crate::continuation_measurement_contract::MeasurementAction,
    view: ViewIdentity,
) -> crate::continuation_measurement_ledger::InputRequest {
    crate::continuation_measurement_ledger::InputRequest {
        action_id: action.id.clone(),
        view,
        source_id: "editor-source".into(),
        baseline_revision: 4,
        input_serial: 1,
        layout_epoch: 2,
    }
}
fn title_input(
    ledger: &MeasurementLedger,
    action: &crate::continuation_measurement_contract::MeasurementAction,
    layout: u64,
) -> crate::continuation_measurement_ledger::InputReceipt {
    crate::continuation_measurement_ledger::InputReceipt {
        observation: next_observation(ledger, 4),
        action_id: action.id.clone(),
        view: ViewIdentity {
            id: "editor-view".into(),
            epoch: 1,
        },
        source_id: "editor-source".into(),
        revision: 4,
        input_serial: 1,
        content_sha256: format!("{:x}", Sha256::digest("Measurement design 0".as_bytes())),
        layout_epoch: layout,
        handler_observed: true,
        visible: true,
        focused: true,
        editable: true,
    }
}
#[::core::prelude::v1::test]
fn mixed_editor_title_rejects_arm_for_foreign_view() {
    let (mut ledger, action) = arm_isolated_title();
    let foreign = ViewIdentity {
        id: "different-view".into(),
        epoch: 1,
    };
    assert!(ledger.arm_input(2002, title_arm(&action, foreign)).is_err());
}
#[::core::prelude::v1::test]
fn mixed_editor_title_requires_input_layout_after_arm_layout() {
    let (mut ledger, action) = arm_isolated_title();
    ledger
        .arm_input(
            2002,
            title_arm(
                &action,
                ViewIdentity {
                    id: "editor-view".into(),
                    epoch: 1,
                },
            ),
        )
        .unwrap();
    let input = title_input(&ledger, &action, 2);
    assert!(
        ledger.admit_editor_input(2002, input).is_err(),
        "L1 cannot reuse L0"
    );
}
#[::core::prelude::v1::test]
fn mixed_editor_title_requires_completion_layout_after_input_layout() {
    use crate::continuation_measurement_editor_proof::{EditorCompletionProof, EditorMutationJoin};
    let (mut ledger, action) = arm_isolated_title();
    ledger
        .arm_input(
            2002,
            title_arm(
                &action,
                ViewIdentity {
                    id: "editor-view".into(),
                    epoch: 1,
                },
            ),
        )
        .unwrap();
    let input = title_input(&ledger, &action, 3);
    let permit = ledger.admit_editor_input(2002, input).unwrap();
    let mut observed = mutation_snapshot(
        &ledger,
        &action.id,
        3,
        4,
        1,
        "Measurement design 0",
        "c",
        false,
        EditorMutationJoin::Input {
            input_serial: 1,
            observation_id: "observation-4".into(),
            observation_sequence: 4,
        },
    );
    observed.facts.snapshot.paint_serial = 3;
    let r = mutation_receipt(&ledger, &action, 5, 3, 4, 4);
    assert!(
        ledger
            .admit_editor(2002, r, EditorCompletionProof::test_input(observed, permit))
            .is_err(),
        "L2 cannot reuse L1"
    );
}

fn regression_arm_revision_must_not_regress(
    index: usize,
    baseline_revision: u64,
    final_revision: u64,
    prior_sequence: u64,
    at: u64,
    title: &str,
    content: &str,
) {
    use crate::continuation_measurement_editor_proof::{
        EditorCommandProof, EditorCompletionProof, EditorMutationJoin,
    };
    let (mut ledger, open, proof) = fixture();
    ledger
        .admit_editor_open(2, open, EditorOpenProof::mint(proof))
        .unwrap();
    ledger.test_seed_prior_editor_actions(index, 4, prior_sequence);
    let action = ledger.due_action(at).unwrap().unwrap();
    let (before_title, before_content) = match &action.operation {
        MeasurementOperation::EditorUndo => ("Measurement design 0", "c"),
        MeasurementOperation::EditorRedo => ("Original", "b"),
        MeasurementOperation::EditorSave => ("Measurement design 0", "c"),
        _ => panic!("unexpected command"),
    };
    let baseline = mutation_snapshot(
        &ledger,
        &action.id,
        index as u64 + 2,
        baseline_revision,
        prior_sequence,
        before_title,
        before_content,
        true,
        EditorMutationJoin::Baseline,
    );
    ledger
        .arm_editor(at, &action.id, baseline)
        .expect("advanced autosaved baseline must be admitted");
    let saved = action.operation == MeasurementOperation::EditorSave;
    let sequence = prior_sequence + u64::from(!saved);
    let final_serial = index as u64 + 3;
    let mut observed = mutation_snapshot(
        &ledger,
        &action.id,
        final_serial,
        final_revision,
        sequence,
        title,
        content,
        saved,
        EditorMutationJoin::Command {
            operation: action.operation.clone(),
            callback_sequence: 1,
        },
    );
    observed.facts.snapshot.paint_serial = 5;
    let r = mutation_receipt(&ledger, &action, 4, 5, baseline_revision, final_revision);
    let completion = EditorCompletionProof::test_command(
        observed,
        EditorCommandProof::test_mint(action.id.clone(), 1),
    );
    assert!(
        ledger.admit_editor(at, r, completion).is_err(),
        "final source revision must not regress below exact arm baseline"
    );
}
#[::core::prelude::v1::test]
fn mixed_editor_undo_rejects_final_revision_older_than_autosaved_arm() {
    regression_arm_revision_must_not_regress(2, 5, 4, 1, 4002, "Original", "b");
}
#[::core::prelude::v1::test]
fn mixed_editor_redo_rejects_final_revision_older_than_autosaved_arm() {
    regression_arm_revision_must_not_regress(3, 5, 4, 2, 6002, "Measurement design 0", "c");
}
#[::core::prelude::v1::test]
fn mixed_editor_save_rejects_final_revision_older_than_autosaved_arm() {
    regression_arm_revision_must_not_regress(4, 6, 5, 3, 8002, "Measurement design 0", "c");
}

#[::core::prelude::v1::test]
fn mixed_editor_title_rejects_unrelated_data_or_assets_change() {
    use crate::continuation_measurement_editor_proof::{EditorCompletionProof, EditorMutationJoin};
    let (mut ledger, action) = arm_isolated_title();
    ledger
        .arm_input(
            2002,
            title_arm(
                &action,
                ViewIdentity {
                    id: "editor-view".into(),
                    epoch: 1,
                },
            ),
        )
        .unwrap();
    let input = title_input(&ledger, &action, 3);
    let permit = ledger.admit_editor_input(2002, input).unwrap();
    // A distinct source-derived non-title-content hash represents changed data/assets.
    let mut observed = mutation_snapshot(
        &ledger,
        &action.id,
        3,
        4,
        1,
        "Measurement design 0",
        "d",
        false,
        EditorMutationJoin::Input {
            input_serial: 1,
            observation_id: "observation-4".into(),
            observation_sequence: 4,
        },
    );
    observed.facts.snapshot.paint_serial = 4;
    observed.facts.non_title_sha256 = Some("8".repeat(64));
    let r = mutation_receipt(&ledger, &action, 5, 4, 4, 4);
    assert!(
        ledger
            .admit_editor(2002, r, EditorCompletionProof::test_input(observed, permit))
            .is_err(),
        "title input cannot authorize unrelated data/assets mutation"
    );
}

// Controlled ledger provenance only: this fixture does not establish native paint.
#[::core::prelude::v1::test]
fn mixed_activity_candidate_joins_only_a_completed_action_in_the_current_bucket() {
    use crate::continuation_measurement_contract::MeasurementOwner;
    let (mut ledger, receipt, proof) = fixture();
    assert!(ledger.measurement_activity_candidate(2).is_none());
    let action_id = receipt.action_id.clone();
    let open_observation = receipt.observation.clone();
    let open_view = receipt.view.clone();
    let open_source = receipt.source_id.clone();
    ledger.admit_editor_open(2, receipt, EditorOpenProof::mint(proof)).unwrap();
    let (bucket, progress, owner, action, view, source, observed) = ledger.measurement_activity_candidate(2)
        .expect("the accepted EditorOpen must supply bucket-zero progress");
    assert_eq!((bucket, progress, owner, action), (0, 1, MeasurementOwner::Editor, action_id));
    assert_eq!(view, open_view);
    assert_eq!(source, open_source);
    assert_eq!(observed.observation_id, open_observation.observation_id);
    assert_eq!(observed.sequence, open_observation.sequence);
    assert_eq!(observed.receipt_sha256, open_observation.receipt_sha256);
    assert!(ledger.measurement_activity_candidate(10_002).is_none(), "the old action cannot justify a later bucket");
}

#[::core::prelude::v1::test]
fn mixed_activity_candidate_is_consumed_by_real_ledger_admission() {
    use crate::continuation_measurement_ledger::ActivityReceipt;
    let (mut ledger, receipt, proof) = fixture();
    ledger.admit_editor_open(2, receipt, EditorOpenProof::mint(proof)).unwrap();
    let (bucket_index, progress, owner, _, _, _, _) = ledger.measurement_activity_candidate(2).expect("open progress");
    let observation = Observation { binding: ledger.binding(), observation_id: "activity-fixture".into(), sequence: 4, unknown: false, receipt_sha256: "f".repeat(64) };
    ledger.admit_activity(2, ActivityReceipt { observation, bucket_index, progress, owner, view: ViewIdentity { id: "editor-view".into(), epoch: 1 }, layout_epoch: 2 }).unwrap();
    assert!(ledger.measurement_activity_candidate(2).is_none(), "admitted progress cannot be reused");
}