// Owner-only persistence tests: real inert fixture/source and actual GPUI paint.
// No root ledger sequence, runtime authority, external input or live provider.
use super::*;
use crate::continuation_measurement_code::{
    CodeInputClock, CodeInputOwner, CodeSaveAdmissionFacts as SaveAdmissionFacts,
    CodeSaveAttachment as Attachment, CodeSavePersistenceFacts as SavePersistenceFacts,
};
use crate::continuation_measurement_contract::{
    MeasurementAction, MeasurementError, TrustedMeasurementBinding, ValidatedMeasurementPlan,
    digest,
};
use crate::continuation_measurement_ledger::ViewIdentity;
use std::collections::BTreeSet;
type MeasureResult<T> = std::result::Result<T, MeasurementError>;

// Test spellings delegate only to private production owner APIs. No result,
// ticket, receipt, clock value or paint callback can be supplied here.
impl CodeContextView {
    fn task2b_attach(&mut self, attachment: Attachment, cx: &App) -> MeasureResult<()> {
        self.measurement_attach_save(attachment, cx)
    }
    fn task2b_arm_save(
        &mut self,
        action: &MeasurementAction,
        baseline: u64,
        floor: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> MeasureResult<bool> {
        self.measurement_arm_save(action, baseline, floor, window, cx)
    }
    fn task2b_save_admission(&self) -> Option<SaveAdmissionFacts> {
        self.measurement_save_admission()
    }
    fn task2b_take_persistence(&mut self, cx: &App) -> MeasureResult<Option<SavePersistenceFacts>> {
        self.measurement_take_save_facts(cx)
    }
}

fn canonical_plan() -> ValidatedMeasurementPlan {
    let vectors: serde_json::Value = serde_json::from_str(include_str!("../fixtures/continuation_measurement_contract2.json"))
    .unwrap();
    let raw = vectors["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|run| run["id"] == "full120s-code-active120")
        .unwrap()["canonicalPlan"]
        .as_str()
        .unwrap();
    ValidatedMeasurementPlan::parse(
        raw.as_bytes(),
        &TrustedMeasurementBinding {
            session_id: "20261109-0000-4000-8000-000000000001".into(),
            target: "native".into(),
            source_sha256: "a".repeat(64),
            artifact_sha256: "b".repeat(64),
            corpus_sha256: "c".repeat(64),
            preparation_sha256: "d".repeat(64),
            plan_sha256: digest(raw.as_bytes()),
        },
    )
    .expect("real canonical parser")
}
fn prepare_targets(bootstrap: &mut CodeServiceHandle) -> [Target; 5] {
    let history = snapshot(bootstrap).active.unwrap();
    let mut targets = vec![history.clone()];
    for index in 0..4 {
        let before = snapshot(bootstrap);
        let response = send_wait(
            bootstrap,
            CodeOperation::CodeTaskCreate(CodeTaskCreateParams {
                target: before.active.clone(),
                expected: CodeProjectCreateParamsExpected {
                    selection: before.selection,
                },
                request: format!("Task2B prepared stream {index}"),
                mode: CodeTaskCreateParamsMode::Manual,
                run_options: None,
            }),
            before.active,
        );
        assert!(matches!(
            response.result,
            Some(CodeResult::CodeTaskCreate(MutationReceipt {
                outcome: CodeOutcome::Applied,
                ..
            }))
        ));
        targets.push(snapshot(bootstrap).active.unwrap());
    }
    let before = snapshot(bootstrap);
    let result = send_wait(
        bootstrap,
        CodeOperation::CodeTaskSelect(CodeProjectSelectParams {
            target: before.active.clone(),
            expected: CodeProjectCreateParamsExpected {
                selection: before.selection,
            },
            id: history.task_id.clone().unwrap(),
        }),
        before.active,
    );
    assert!(matches!(
        result.result,
        Some(CodeResult::CodeTaskSelect(MutationReceipt {
            outcome: CodeOutcome::Applied,
            ..
        }))
    ));
    targets.try_into().unwrap()
}
fn draw_owner(cx: &mut VisualTestContext) {
    // TestPlatform queues activation on its foreground executor. Process that
    // actual callback after releasing this window update, as Task2A does.
    cx.update(|window, _| window.activate_window());
    cx.cx.run_until_parked();
    cx.update(|window, cx| {
        assert!(
            window.is_window_active(),
            "actual test-platform activation must precede qualifying paint"
        );
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.cx.run_until_parked();
}
fn edit_canonical_text(cx: &mut VisualTestContext, panel: &Entity<CodeContextView>) {
    cx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.composer().unwrap().update(cx, |c, cx| {
                c.input.update(cx, |input, cx| {
                    input.set_value("Measurement Code 0 café 漢字", window, cx)
                });
                assert!(c.capture(window, cx));
            });
        })
    });
}
fn attach_owner(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    targets: [Target; 5],
) -> (CodeInputClock, MeasurementAction, u64, u64) {
    let plan = canonical_plan();
    let action = plan.actions()[3].clone();
    assert_eq!(action.id, "code-active120-4");
    assert_eq!(action.at_ms, 12000);
    assert_eq!(action.deadline_ms, 18000);
    let clock = CodeInputClock::from_origin(Instant::now());
    clock.advance_for_test(12000);
    cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            let owner = CodeInputOwner {
                id: "Task2B-fixture-Code-owner".into(),
                generation: p.state.generation.clone(),
                view: ViewIdentity {
                    id: "Task2B-fixture-Code-history".into(),
                    epoch: 1,
                },
                source_id: "Task2B-inert-fixture-source".into(),
                selection_epoch: p.state.selection_epoch,
            };
            p.composer().unwrap().update(cx, |c, _| {
                c.measurement_attach(plan.clone(), owner.clone(), clock.clone())
                    .unwrap();
            });
            p.task2b_attach(
                Attachment {
                    plan,
                    owner,
                    targets,
                    clock: clock.clone(),
                    origin_ms: 0,
                },
                cx,
            )
            .unwrap();
        })
    });
    draw_owner(cx);
    let (baseline, floor) = panel.read_with(cx, |p, cx| {
        let composer = p.composer().unwrap();
        let c = composer.read(cx);
        (
            c.model.draft.expected_draft_revision.0,
            c.measurement_layout_epoch(),
        )
    });
    assert!(
        floor > 0,
        "actual composer paint must supply the initial layout floor"
    );
    (clock, action, baseline, floor)
}
fn arm_and_inventory(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    action: &MeasurementAction,
    baseline: u64,
    floor: u64,
) -> (CodeTicket, CodeDraftSaveParams, Option<SaveAdmissionFacts>) {
    cx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            let before: BTreeSet<_> = p.service.pending_tickets().map(|t| t.id.clone()).collect();
            assert!(p.task2b_arm_save(action, baseline, floor, window, cx)
                .unwrap(), "measured save was not admitted");
            let actual: Vec<_> = p
                .service
                .pending_tickets()
                .filter(|ticket| !before.contains(&ticket.id))
                .cloned()
                .collect();
            assert_eq!(
                actual.len(),
                1,
                "arm must route one ordinary save to the actual mailbox"
            );
            assert_eq!(actual[0].method, CodeMethod::CodeDraftSave);
            assert!(p.state.contains_pending(&actual[0].id));
            assert!(same_target(&actual[0].target, &p.target()));
            let draft = p.composer().unwrap().read(cx).model.draft.clone();
            (actual[0].clone(), draft, p.task2b_save_admission())
        })
    })
}
fn assert_admission(actual: &CodeTicket, request: &CodeDraftSaveParams, facts: SaveAdmissionFacts) {
    assert_eq!(facts.ticket.id, actual.id);
    assert_eq!(facts.ticket.generation, actual.generation);
    assert_eq!(facts.ticket.selection_epoch, actual.selection_epoch);
    assert_eq!(facts.ticket.method, CodeMethod::CodeDraftSave);
    assert!(same_target(&facts.ticket.target, &actual.target));
    assert_eq!(facts.owner.generation, actual.generation);
    assert_eq!(facts.owner.selection_epoch, actual.selection_epoch);
    assert_eq!(facts.action_id, "code-active120-4");
    assert_eq!(facts.deadline_ms, 18000);
    assert_eq!(facts.baseline_revision, request.expected_draft_revision.0);
    assert!(facts.layout_floor > 0);
    assert_eq!(
        serde_json::to_value(facts.request).unwrap(),
        serde_json::to_value(request).unwrap()
    );
}

#[gpui_kit::test]
fn task2b_armed_explicit_save_retains_exact_new_ticket_before_poll(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare_targets(bootstrap);
        poll_view(cx, panel);
        edit_canonical_text(cx, panel);
        let (_, action, baseline, floor) = attach_owner(cx, panel, targets);
        captured = Some(arm_and_inventory(cx, panel, &action, baseline, floor));
        poll_view(cx, panel);
    });
    // Expected RED is asserted after normal fixture shutdown.
    let (actual, request, facts) = captured.unwrap();
    assert_admission(
        &actual,
        &request,
        facts.expect("RED: armed owner lost its actual admitted save ticket before poll"),
    );
}

#[gpui_kit::test]
fn task2b_armed_save_of_actual_autosaved_payload_retains_equal_revision_join(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare_targets(bootstrap);
        poll_view(cx, panel);
        edit_canonical_text(cx, panel);
        // Real ordinary autosave producer, deliberately unmeasured. This is
        // fixture setup, never a fabricated preceding CodeDraft observation.
        cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                let key = owner_key(&p.target().unwrap());
                assert!(!p.save_owner(&key, window, cx));
            })
        });
        poll_view(cx, panel);
        let (_, action, baseline, floor) = attach_owner(cx, panel, targets);
        assert!(baseline > 0);
        let (actual, request, _) = arm_and_inventory(cx, panel, &action, baseline, floor);
        poll_view(cx, panel);
        draw_owner(cx);
        let (shelf, facts, replay) = cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                let shelf = p.composer().unwrap().read(cx).model.shelf.clone().unwrap();
                (
                    shelf,
                    p.task2b_take_persistence(cx).unwrap(),
                    p.task2b_take_persistence(cx).unwrap(),
                )
            })
        });
        assert_eq!(
            shelf.draft_revision.0, baseline,
            "inert source preserves revision for equal payload; fixture prerequisite"
        );
        captured = Some((actual, request, shelf, facts, replay));
    });
    let (actual, request, shelf, facts, replay) = captured.unwrap();
    let facts =
        facts.expect("RED: equal-revision explicit save lacks its Applied/causal readback join");
    assert!(
        replay.is_none(),
        "completed persistence facts must be consumed once"
    );
    assert_eq!(
        facts.shelf.draft_revision.0,
        request.expected_draft_revision.0
    );
    assert_persistence(&actual, &request, &shelf, facts);
}

#[gpui_kit::test]
fn task2b_armed_changed_save_cannot_adopt_preexisting_shelf_read(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare_targets(bootstrap);
        poll_view(cx, panel);
        edit_canonical_text(cx, panel);
        let (_, action, baseline, floor) = attach_owner(cx, panel, targets);
        let old = cx.update(|_, cx| {
            panel.update(cx, |p, _cx| {
                p.read_shelf(p.target().unwrap());
                p.service
                    .pending_tickets()
                    .find(|t| t.method == CodeMethod::CodePromptsRead)
                    .unwrap()
                    .id
                    .clone()
            })
        });
        let (actual, request, _) = arm_and_inventory(cx, panel, &action, baseline, floor);
        poll_view(cx, panel);
        draw_owner(cx);
        let (shelf, facts) = cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                let shelf = p.composer().unwrap().read(cx).model.shelf.clone().unwrap();
                (shelf, p.task2b_take_persistence(cx).unwrap())
            })
        });
        assert!(
            shelf.draft_revision.0 > baseline,
            "actual changed payload must advance source revision"
        );
        captured = Some((old, actual, request, shelf, facts));
    });
    let (old, actual, request, shelf, facts) = captured.unwrap();
    let facts = facts.expect("RED: actual save has no retained newly caused shelf identity");
    assert_ne!(
        facts.read_ticket.id, old,
        "older generic read is never the save's child"
    );
    assert_persistence(&actual, &request, &shelf, facts);
}

#[gpui_kit::test]
fn task2b_admitted_save_keeps_original_deadline_and_rejects_late_source_success(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare_targets(bootstrap);
        poll_view(cx, panel);
        edit_canonical_text(cx, panel);
        let (clock, action, baseline, floor) = attach_owner(cx, panel, targets);
        let (actual, _, _) = arm_and_inventory(cx, panel, &action, baseline, floor);
        // Advance the SAME clone-shared origin. The absolute arm deadline stays
        // 18000; no caller can pass a new time/deadline in a source callback.
        clock.advance_for_test(6001);
        let first_error = cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                p.task2b_take_persistence(cx).err().map(|error| error.0)
            })
        });
        poll_view(cx, panel); // Actual source success remains ordinary behavior.
        draw_owner(cx);
        let (late_error, source_applied) = cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                (
                    p.task2b_take_persistence(cx).err().map(|error| error.0),
                    p.state.receipts.iter().any(|receipt| {
                        receipt.id == actual.id && receipt.outcome == ReceiptOutcome::Applied
                    }),
                )
            })
        });
        assert!(
            source_applied,
            "ordinary actual save receipt must settle despite measurement expiry"
        );
        captured = Some((first_error, late_error));
    });
    let (first_error, late_error) = captured.unwrap();
    let first =
        first_error.expect("RED: an armed owner must make original deadline expiry terminal");
    assert_eq!(
        late_error,
        Some(first),
        "late Applied/readback cannot repair terminal measurement expiry"
    );
}

fn assert_persistence(
    actual: &CodeTicket,
    request: &CodeDraftSaveParams,
    shelf: &CodeShelf,
    facts: SavePersistenceFacts,
) {
    assert_eq!(facts.applied.operation_id, actual.id);
    assert_eq!(facts.applied.method, CodeMethod::CodeDraftSave);
    assert!(matches!(facts.applied.outcome, CodeOutcome::Applied));
    assert!(same_target(&facts.applied.target, &actual.target));
    let Some(CodeData::Inline(applied)) = &facts.applied.value else {
        panic!("only the fully hydrated Applied evidence can complete");
    };
    assert!(same_target(&Some(applied.owner.clone()), &actual.target));
    assert_eq!(
        text(&applied.draft.as_ref().unwrap().text),
        "Measurement Code 0 café 漢字"
    );
    assert_eq!(
        serde_json::to_value(&applied.draft).unwrap(),
        serde_json::to_value(&facts.shelf.draft).unwrap(),
        "retained fully hydrated Applied content must equal its own authoritative shelf"
    );
    assert_eq!(
        facts.applied_typed_sha256,
        digest(&serde_json::to_vec(&facts.applied).unwrap())
    );
    assert_eq!(facts.read_parent_ticket_id, actual.id);
    assert_eq!(facts.read_parent_typed_sha256, facts.applied_typed_sha256);
    assert_ne!(facts.read_ticket.id, actual.id);
    assert_eq!(facts.read_ticket.method, CodeMethod::CodePromptsRead);
    assert_eq!(facts.read_ticket.generation, actual.generation);
    assert_eq!(facts.read_ticket.selection_epoch, actual.selection_epoch);
    assert!(same_target(&facts.read_ticket.target, &actual.target));
    assert!(facts.read_serial > 0);
    assert_eq!(
        facts.shelf_typed_sha256,
        digest(&serde_json::to_vec(&facts.shelf).unwrap())
    );
    assert_eq!(
        serde_json::to_value(&facts.shelf).unwrap(),
        serde_json::to_value(shelf).unwrap()
    );
    assert_eq!(
        text(&facts.shelf.draft.as_ref().unwrap().text),
        "Measurement Code 0 café 漢字"
    );
    assert!(
        facts.layout_epoch > facts.admission.layout_floor,
        "real later application layout must precede completed facts"
    );
    assert_admission(actual, request, facts.admission);
}

#[gpui_kit::test]
fn task2b_prior_untracked_service_ticket_cannot_replace_actual_save_ticket(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare_targets(bootstrap);
        poll_view(cx, panel);
        edit_canonical_text(cx, panel);
        let (_, action, baseline, floor) = attach_owner(cx, panel, targets);
        let prior = cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.service
                    .send(CodeCommand {
                        selection_epoch: p.state.selection_epoch,
                        target: p.target(),
                        operation: CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
                    })
                    .unwrap();
                p.service
                    .pending_tickets()
                    .find(|t| t.method == CodeMethod::CodeSnapshot)
                    .unwrap()
                    .id
                    .clone()
            })
        });
        let (actual, request, facts) = arm_and_inventory(cx, panel, &action, baseline, floor);
        poll_view(cx, panel);
        captured = Some((prior, actual, request, facts));
    });
    let (prior, actual, request, facts) = captured.unwrap();
    assert_ne!(actual.id, prior);
    assert_admission(
        &actual,
        &request,
        facts.expect("the newly admitted save must be retained despite an older untracked ticket"),
    );
}

#[gpui_kit::test]
fn task2b_actual_source_conflict_is_terminal_and_never_produces_save_facts(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare_targets(bootstrap);
        poll_view(cx, panel);
        edit_canonical_text(cx, panel);
        let (_, action, baseline, floor) = attach_owner(cx, panel, targets);
        let mut external = panel.read_with(cx, |p, cx| {
            p.composer().unwrap().read(cx).model.draft.clone()
        });
        external.text = "Actual independent fixture writer".into();
        let result = send_wait(
            bootstrap,
            CodeOperation::CodeDraftSave(external.clone()),
            Some(external.owner),
        );
        assert!(matches!(
            result.result,
            Some(CodeResult::CodeDraftSave(MutationReceipt {
                outcome: CodeOutcome::Applied,
                ..
            }))
        ));
        let (actual, _, _) = arm_and_inventory(cx, panel, &action, baseline, floor);
        drain_view(cx, panel);
        draw_owner(cx);
        captured = Some(cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                let error = p.task2b_take_persistence(cx).err().map(|error| error.0);
                let again = p.task2b_take_persistence(cx).err().map(|error| error.0);
                let rejected = p
                    .state
                    .receipts
                    .iter()
                    .any(|r| r.id == actual.id && r.outcome == ReceiptOutcome::Rejected);
                (error, again, rejected, p.service.pending_count())
            })
        }));
    });
    let (error, again, rejected, pending) = captured.unwrap();
    assert!(
        rejected,
        "the actual source conflict receipt must reach ordinary state"
    );
    assert!(
        error.is_some(),
        "source conflict cannot become completed measurement facts"
    );
    assert_eq!(again, error);
    assert_eq!(
        pending, 0,
        "terminal conflict must not enqueue a replacement"
    );
}

#[gpui_kit::test]
fn task2b_actual_buffer_change_fences_pending_save_without_discarding_edits(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare_targets(bootstrap);
        poll_view(cx, panel);
        edit_canonical_text(cx, panel);
        let (_, action, baseline, floor) = attach_owner(cx, panel, targets);
        arm_and_inventory(cx, panel, &action, baseline, floor);
        cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.composer().unwrap().update(cx, |c, cx| {
                    c.input.update(cx, |input, cx| {
                        input.set_value("Retained later local edit", window, cx)
                    });
                    assert!(c.capture(window, cx));
                });
            })
        });
        drain_view(cx, panel);
        draw_owner(cx);
        captured = Some(cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                let error = p.task2b_take_persistence(cx).err().map(|error| error.0);
                let composer = p.composer().unwrap();
                let c = composer.read(cx);
                (
                    error,
                    c.model.draft.text.clone(),
                    c.input.read(cx).value().to_string(),
                )
            })
        }));
    });
    let (error, model, buffer) = captured.unwrap();
    assert!(
        error.is_some(),
        "later source success must not complete a changed current payload"
    );
    assert_eq!(model, "Retained later local edit");
    assert_eq!(buffer, "Retained later local edit");
}

#[gpui_kit::test]
fn task2b_rejected_frozen_request_never_enqueues_or_changes_source_but_ordinary_save_works(
    cx: &mut TestAppContext,
) {
    fn source_shelf(bootstrap: &mut CodeServiceHandle, owner: &Target) -> CodeShelf {
        let response = send_wait(
            bootstrap,
            CodeOperation::CodePromptsRead(owner.clone()),
            Some(owner.clone()),
        );
        match response.result {
            Some(CodeResult::CodePromptsRead(CodeData::Inline(shelf))) => shelf,
            _ => panic!("small fixture shelf must be an actual inline source result"),
        }
    }
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare_targets(bootstrap);
        poll_view(cx, panel);
        let target = panel.read_with(cx, |p, _| p.target().unwrap());
        let before_source = source_shelf(bootstrap, &target);
        cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.composer().unwrap().update(cx, |c, cx| {
                    c.input.update(cx, |input, cx| {
                        input.set_value("Noncanonical measured draft café 漢字", window, cx)
                    });
                    assert!(c.capture(window, cx));
                });
            })
        });
        let (_, action, baseline, floor) = attach_owner(cx, panel, targets);
        let (admitted, error, again) = cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                let before: BTreeSet<_> =
                    p.service.pending_tickets().map(|t| t.id.clone()).collect();
                let error = p
                    .task2b_arm_save(&action, baseline, floor, window, cx)
                    .err()
                    .map(|e| e.0);
                let admitted: Vec<_> = p
                    .service
                    .pending_tickets()
                    .filter(|t| !before.contains(&t.id))
                    .map(|t| t.id.clone())
                    .collect();
                let again = p.task2b_take_persistence(cx).err().map(|e| e.0);
                (admitted, error, again)
            })
        });
        // If the defect admitted work, wait for its REAL source receipt before
        // the independent read. No source reply or mutation is manufactured.
        // On the fixed path avoid polling UI timers before the no-write read.
        if !admitted.is_empty() {
            drain_view(cx, panel);
        }
        let after_source = source_shelf(bootstrap, &target);
        // A separate explicit ordinary save gesture remains supported after
        // measurement rejection. This is not an automatic measured retry.
        let ordinary = cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                let before: BTreeSet<_> =
                    p.service.pending_tickets().map(|t| t.id.clone()).collect();
                p.save(window, cx);
                p.service
                    .pending_tickets()
                    .filter(|t| !before.contains(&t.id))
                    .map(|t| t.id.clone())
                    .collect::<Vec<_>>()
            })
        });
        drain_view(cx, panel);
        let ordinary_applied = panel.read_with(cx, |p, _| {
            ordinary.iter().all(|id| {
                p.state
                    .receipts
                    .iter()
                    .any(|receipt| &receipt.id == id && receipt.outcome == ReceiptOutcome::Applied)
            })
        });
        let ordinary_source = source_shelf(bootstrap, &target);
        captured = Some((
            admitted,
            error,
            again,
            before_source,
            after_source,
            ordinary,
            ordinary_applied,
            ordinary_source,
        ));
    });
    let (
        admitted,
        error,
        again,
        before_source,
        after_source,
        ordinary,
        ordinary_applied,
        ordinary_source,
    ) = captured.unwrap();
    assert!(
        error.is_some(),
        "noncanonical frozen request must reject measurement admission"
    );
    assert_eq!(
        again, error,
        "pre-enqueue freeze failure must stay terminal"
    );
    assert!(
        admitted.is_empty(),
        "RED: rejected frozen request still enqueued an actual source save ticket"
    );
    assert_eq!(
        serde_json::to_value(after_source).unwrap(),
        serde_json::to_value(before_source).unwrap(),
        "rejected measured request must not mutate the durable source shelf"
    );
    assert_eq!(
        ordinary.len(),
        1,
        "a separate unmeasured save must still admit one actual ticket"
    );
    assert!(
        ordinary_applied,
        "ordinary unmeasured save must retain its real Applied receipt"
    );
    assert_eq!(
        text(&ordinary_source.draft.unwrap().text),
        "Noncanonical measured draft café 漢字"
    );
}

#[gpui_kit::test]
fn task2b_ordinary_long_draft_hydration_retains_original_read_before_measured_save(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare_targets(bootstrap);
        poll_view(cx, panel);
        let ordinary_save = cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.composer().unwrap().update(cx, |c, cx| {
                    c.input.update(cx, |input, cx| {
                        input.set_value("漢".repeat(9000), window, cx)
                    });
                    assert!(c.capture(window, cx));
                });
                p.save(window, cx); // Separate ordinary setup; no measurement attached.
                p.service
                    .pending_tickets()
                    .find(|t| t.method == CodeMethod::CodeDraftSave)
                    .unwrap()
                    .id
                    .clone()
            })
        });
        let mut originals = BTreeSet::new();
        let mut chunks = BTreeSet::new();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let done = cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.poll(window, cx);
                    for ticket in p
                        .service
                        .pending_tickets()
                        .filter(|t| t.method == CodeMethod::MessageTextRead)
                    {
                        chunks.insert(ticket.id.clone());
                    }
                    for meta in p.meta.values() {
                        if let ReadMeta::Content(content) = meta {
                            originals.insert((
                                content.ticket.method.as_str().to_owned(),
                                content.ticket.id.clone(),
                            ));
                        }
                    }
                    p.service.pending_count() == 0
                        && !p.refresh_needed
                        && p.composer().is_some_and(|c| {
                            let c = c.read(cx);
                            c.model.shelf.is_some() && !c.model.is_pending() && !c.model.is_dirty()
                        })
                })
            });
            if done {
                break;
            }
            if Instant::now() >= deadline {
                panel.read_with(cx, |p, cx| {
                    eprintln!(
                        "Task2B ordinary hydration timeout: {}",
                        p.task2b_diagnostic(cx)
                    )
                });
                panic!("valid ordinary long-draft hydration did not settle");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let ordinary_text = panel.read_with(cx, |p, cx| {
            text(
                &p.composer()
                    .unwrap()
                    .read(cx)
                    .model
                    .shelf
                    .as_ref()
                    .unwrap()
                    .draft
                    .as_ref()
                    .unwrap()
                    .text,
            )
        });
        assert_eq!(
            ordinary_text,
            "漢".repeat(9000),
            "actual ordinary large source read must finish first"
        );
        edit_canonical_text(cx, panel);
        let (_, action, baseline, floor) = attach_owner(cx, panel, targets);
        let (actual, request, _) = arm_and_inventory(cx, panel, &action, baseline, floor);
        poll_view(cx, panel);
        draw_owner(cx);
        let (shelf, facts) = cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                let shelf = p.composer().unwrap().read(cx).model.shelf.clone().unwrap();
                (shelf, p.task2b_take_persistence(cx).unwrap())
            })
        });
        captured = Some((
            ordinary_save,
            originals,
            chunks,
            actual,
            request,
            shelf,
            facts,
        ));
    });
    let (ordinary_save, originals, chunks, actual, request, shelf, facts) = captured.unwrap();
    assert!(
        originals.contains(&("code.draft.save".into(), ordinary_save.clone())),
        "ordinary Applied hydration must retain its actual original save ticket"
    );
    let old_reads: BTreeSet<_> = originals
        .iter()
        .filter(|(method, _)| method == "code.prompts.read")
        .map(|(_, id)| id.clone())
        .collect();
    assert!(
        !old_reads.is_empty(),
        "actual ordinary shelf hydration must retain original read tickets"
    );
    assert!(
        chunks.len() >= 2,
        "real source chunk tickets must be observed"
    );
    assert!(!chunks.contains(&ordinary_save));
    assert!(old_reads.iter().all(|id| !chunks.contains(id)));
    let facts = facts
        .expect("canonical measured save needs a NEW causal read after prior ordinary hydration");
    assert!(
        !old_reads.contains(&facts.read_ticket.id),
        "old hydrated ordinary read cannot satisfy measured save"
    );
    assert_ne!(facts.admission.ticket.id, ordinary_save);
    assert_persistence(&actual, &request, &shelf, facts);
}

#[gpui_kit::test]
fn task2b_actual_inactive_window_paint_cannot_complete_until_active_paint(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare_targets(bootstrap);
        poll_view(cx, panel);
        edit_canonical_text(cx, panel);
        let (_, action, baseline, _) = attach_owner(cx, panel, targets);
        // Deactivate through GPUI's public platform test API and process its
        // actual callback BEFORE submitting/polling this save. No earlier
        // active post-read paint can have completed this arm.
        cx.deactivate_window();
        cx.cx.run_until_parked();
        cx.update(|window, _| assert!(!window.is_window_active()));
        // The actual activation-status callback refreshes the window, so its
        // executor drain can paint a newer child epoch. Capture that real
        // current floor after deactivation; no save has changed the baseline.
        let floor = panel.read_with(cx, |p, cx| {
            let composer = p.composer().unwrap();
            let c = composer.read(cx);
            assert_eq!(c.model.draft.expected_draft_revision.0, baseline);
            c.measurement_layout_epoch()
        });
        let (actual, request, _) = arm_and_inventory(cx, panel, &action, baseline, floor);
        poll_view(cx, panel);
        cx.update(|window, cx| {
            assert!(!window.is_window_active());
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let inactive =
            cx.update(|_, cx| panel.update(cx, |p, cx| p.task2b_take_persistence(cx).unwrap()));
        draw_owner(cx); // Actual activation callback, then a later real paint.
        let (shelf, active) = cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                let shelf = p.composer().unwrap().read(cx).model.shelf.clone().unwrap();
                (shelf, p.task2b_take_persistence(cx).unwrap())
            })
        });
        captured = Some((actual, request, shelf, inactive, active));
    });
    let (actual, request, shelf, inactive, active) = captured.unwrap();
    assert!(
        inactive.is_none(),
        "real inactive application paint must not complete the save"
    );
    let active =
        active.expect("matching active application paint after the source join must complete");
    assert_persistence(&actual, &request, &shelf, active);
}
