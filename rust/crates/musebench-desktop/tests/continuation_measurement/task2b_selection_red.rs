// Tests-first CodeSelect owner slice. Real inert fixture/source/GPUI draw;
// no phase ledger admission, registered source authority or external input.
use super::*;
use crate::continuation_measurement_code::{CodeInputClock, CodeInputOwner};
use crate::continuation_measurement_contract::{
    digest, MeasurementAction, MeasurementError, MeasurementOperation, TrustedMeasurementBinding,
    ValidatedMeasurementPlan,
};
use crate::continuation_measurement_ledger::ViewIdentity;
use std::collections::{BTreeMap, BTreeSet};
type SelectResult<T> = std::result::Result<T, MeasurementError>;

type SelectAttachment = crate::continuation_measurement_code::CodeSelectAttachment;
type SelectPaintFacts = crate::continuation_measurement_code::CodeSelectPaintFacts;
type SelectFacts = crate::continuation_measurement_code::CodeSelectFacts;
pub(crate) struct RedSelection {
    trace: Vec<String>,
}

// Test helpers delegate to the private production owner. Only a bounded trace
// of actual source events remains test-only; it supplies no measurement facts.
impl CodeContextView {
    fn select_red_attach(&mut self, attachment: SelectAttachment) -> SelectResult<()> {
        self.measurement_attach_select(attachment)?;
        self.measurement_selection_red = Some(RedSelection { trace: vec![] });
        Ok(())
    }
    fn select_red_arm(&mut self, action: &MeasurementAction) -> SelectResult<bool> {
        if let Some(m) = &mut self.measurement_selection_red {
            if m.trace.len() < 8 {
                m.trace.push(format!(
                    "arm: current={:?}, expected_selection={:?}",
                    self.state.active, self.state.selection
                ));
            }
        }
        self.measurement_arm_select(action)
    }
    pub(crate) fn select_red_trace_event(&mut self, event: &CodeEvent) {
        let Some(m) = self.measurement_selection_red.as_mut() else {
            return;
        };
        if let CodeEvent::Completed { ticket, result } = event {
            if ticket.method == CodeMethod::CodeTaskSelect && m.trace.len() < 8 {
                m.trace.push(format!(
                    "actual event: ticket={ticket:?}, tracked={}, result={result:?}",
                    self.state.contains_pending(&ticket.id)
                ));
            }
        }
    }
    fn select_red_prior_paint(&self) -> Option<SelectPaintFacts> {
        self.measurement_select_prior_paint()
    }
    fn select_red_take(&mut self, _: &App) -> SelectResult<Option<SelectFacts>> {
        self.measurement_take_select_facts()
    }
}

fn code_plan() -> ValidatedMeasurementPlan {
    let value: serde_json::Value = serde_json::from_str(include_str!("../fixtures/continuation_measurement_contract2.json"))
    .unwrap();
    let raw = value["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "full120s-code-active120")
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
    .unwrap()
}
fn prepared_targets(bootstrap: &mut CodeServiceHandle) -> [Target; 5] {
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
                request: format!("CodeSelect prepared stream {index}"),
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
    let response = send_wait(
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
        response.result,
        Some(CodeResult::CodeTaskSelect(MutationReceipt {
            outcome: CodeOutcome::Applied,
            ..
        }))
    ));
    targets.try_into().unwrap()
}
// Preparation runs through a separate real source client after the panel's
// initial snapshot. Hydrate its new opaque selection token before arm; a
// restored target alone does not restore the earlier source selection token.
fn hydrate_prepared_selection(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    bootstrap: &mut CodeServiceHandle,
) {
    let prepared = snapshot(bootstrap);
    poll_view(cx, panel);
    let fresh = cx.update(|_, cx| {
        panel.update(cx, |p, _| {
            assert_eq!(p.service.pending_count(), 0);
            p.refresh();
            let tickets: Vec<_> = p.service.pending_tickets().cloned().collect();
            assert_eq!(
                tickets.len(),
                1,
                "preparation requires one actual fresh owner snapshot"
            );
            let ticket = tickets.into_iter().next().unwrap();
            assert_eq!(ticket.method, CodeMethod::CodeSnapshot);
            assert!(p.state.contains_pending(&ticket.id));
            ticket
        })
    });
    poll_view(cx, panel);
    panel.read_with(cx, |p, _| {
        assert!(!p.state.contains_pending(&fresh.id));
        assert_eq!(
            p.state.selection, prepared.selection,
            "hydrate the actual source token after preparation before measured selection"
        );
        let hydrated = p
            .state
            .snapshot
            .as_ref()
            .expect("actual prepared snapshot must be delivered");
        assert_eq!(hydrated.selection, prepared.selection);
        assert!(same_target(&hydrated.active, &prepared.active));
        assert!(same_target(&p.target(), &prepared.active));
        assert!(hydrated.revision.0 >= prepared.revision.0);
    });
}
fn draw_selected(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.activate_window());
    cx.cx.run_until_parked();
    cx.update(|window, cx| {
        assert!(
            window.is_window_active(),
            "actual activation callback must precede paint"
        );
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.cx.run_until_parked();
}
fn attach_selection(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    targets: [Target; 5],
    cycle: usize,
) -> (CodeInputClock, MeasurementAction) {
    let plan = code_plan();
    let action = plan.actions()[cycle * 4].clone();
    assert_eq!(
        action.operation,
        MeasurementOperation::CodeSelect((cycle % 5) as u8)
    );
    let clock = CodeInputClock::from_origin(Instant::now());
    clock.advance_for_test(action.at_ms);
    cx.update(|_, cx| {
        panel.update(cx, |p, _| {
            p.select_red_attach(SelectAttachment {
                plan,
                targets,
                clock: clock.clone(),
                origin_ms: 0,
                owner: CodeInputOwner {
                    id: "CodeSelect-fixture-owner".into(),
                    generation: p.state.generation.clone(),
                    view: ViewIdentity {
                        id: "CodeSelect-fixture-history".into(),
                        epoch: p.state.selection_epoch,
                    },
                    source_id: "CodeSelect-inert-fixture-source".into(),
                    selection_epoch: p.state.selection_epoch,
                },
            })
            .unwrap();
        })
    });
    draw_selected(cx);
    assert!(
        panel.read_with(cx, |p, _| p.select_red_prior_paint().is_none()),
        "initial attachment has no prior qualified selection paint; None is not a zero receipt"
    );
    (clock, action)
}
fn arm_selection(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    action: &MeasurementAction,
) -> (CodeTicket, u64, u64) {
    cx.update(|_, cx| {
        panel.update(cx, |p, _| {
            let before: BTreeSet<_> = p.service.pending_tickets().map(|t| t.id.clone()).collect();
            let epoch = p.state.selection_epoch;
            let baseline = p.state.revision.0;
            let old_target = p.target();
            assert!(p.select_red_arm(action).unwrap(), "measured selection was not admitted");
            let actual: Vec<_> = p
                .service
                .pending_tickets()
                .filter(|t| !before.contains(&t.id))
                .cloned()
                .collect();
            assert_eq!(
                actual.len(),
                1,
                "one actual ordinary selection request must be admitted"
            );
            assert_eq!(actual[0].method, CodeMethod::CodeTaskSelect);
            assert!(p.state.contains_pending(&actual[0].id));
            assert_eq!(actual[0].selection_epoch, epoch);
            assert!(
                same_target(&actual[0].target, &old_target),
                "request preconditions retain the old selected target"
            );
            (actual[0].clone(), epoch, baseline)
        })
    })
}
struct SelectedSource {
    target: Target,
    epoch: u64,
    snapshot: CodeSnapshot,
    snapshots: BTreeMap<String, (CodeTicket, bool)>,
    applied: bool,
    diagnostic: String,
}
fn settle_selected(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    selection_id: &str,
) -> SelectedSource {
    let mut snapshots = BTreeMap::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let done = cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.poll(window, cx);
                let applied = p
                    .state
                    .receipts
                    .iter()
                    .any(|r| r.id == selection_id && r.outcome == ReceiptOutcome::Applied);
                for ticket in p
                    .service
                    .pending_tickets()
                    .filter(|t| t.method == CodeMethod::CodeSnapshot)
                {
                    snapshots
                        .entry(ticket.id.clone())
                        .or_insert((ticket.clone(), applied));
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
        assert!(
            Instant::now() < deadline,
            "actual selection/source/snapshot fixture did not settle"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    panel.read_with(cx, |p, _| SelectedSource {
        target: p.target().unwrap(),
        epoch: p.state.selection_epoch,
        snapshot: p.state.snapshot.clone().unwrap(),
        snapshots,
        applied: p
            .state
            .receipts
            .iter()
            .any(|r| r.id == selection_id && r.outcome == ReceiptOutcome::Applied),
        diagnostic: format!(
            "status={:?}; current_selection={:?}; receipts={:?}; trace={:?}",
            p.status,
            p.state.selection,
            p.state.receipts,
            p.measurement_selection_red.as_ref().map(|m| &m.trace)
        ),
    })
}
fn take_selected(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
) -> SelectResult<Option<SelectFacts>> {
    cx.update(|_, cx| panel.update(cx, |p, cx| p.select_red_take(cx)))
}
fn assert_visible(paint: &SelectPaintFacts) {
    assert!(paint.active && paint.visible && paint.history);
    assert!(paint.render_generation > 0 && paint.serial > 0);
    let mut left = f32::NEG_INFINITY;
    let mut top = f32::NEG_INFINITY;
    let mut right = f32::INFINITY;
    let mut bottom = f32::INFINITY;
    for bounds in [paint.child_bounds, paint.viewport_bounds, paint.mask_bounds] {
        assert!(bounds.iter().all(|v| v.is_finite()));
        left = left.max(bounds[0]);
        top = top.max(bounds[1]);
        right = right.min(bounds[0] + bounds[2]);
        bottom = bottom.min(bounds[1] + bounds[3]);
    }
    assert!(paint.child_bounds[2] >= 16. && paint.child_bounds[3] >= 16.);
    assert!(right > left && bottom > top && right.is_finite() && bottom.is_finite());
}
fn assert_selection(
    action: &MeasurementAction,
    expected: &Target,
    actual: &CodeTicket,
    baseline: u64,
    source: &SelectedSource,
    facts: &SelectFacts,
) {
    assert!(
        source.applied,
        "actual ordinary selection Applied receipt must settle first"
    );
    assert!(same_target(
        &Some(source.target.clone()),
        &Some(expected.clone())
    ));
    assert_eq!(facts.action_id, action.id);
    assert_eq!(facts.baseline_revision, baseline);
    assert_eq!(facts.deadline_ms, action.deadline_ms);
    assert_eq!(facts.owner.generation, actual.generation);
    assert_eq!(facts.owner.selection_epoch, actual.selection_epoch);
    assert_eq!(facts.owner.source_id, "CodeSelect-inert-fixture-source");
    assert_eq!(facts.selection_ticket.id, actual.id);
    assert_eq!(facts.selection_ticket.method, CodeMethod::CodeTaskSelect);
    assert_eq!(facts.selection_ticket.generation, actual.generation);
    assert_eq!(
        facts.selection_ticket.selection_epoch,
        actual.selection_epoch
    );
    assert!(same_target(&facts.selection_ticket.target, &actual.target));
    assert_eq!(facts.applied.operation_id, actual.id);
    assert_eq!(facts.applied.method, CodeMethod::CodeTaskSelect);
    assert!(matches!(facts.applied.outcome, CodeOutcome::Applied));
    assert!(same_target(&facts.applied.target, &actual.target));
    let Some(CodeData::Inline(value)) = &facts.applied.value else {
        panic!("fully hydrated selection evidence required");
    };
    assert_eq!(value.project_id, expected.project_id);
    assert_eq!(Some(value.task_id.clone()), expected.task_id);
    assert_eq!(
        facts.applied_typed_sha256,
        digest(&serde_json::to_vec(&facts.applied).unwrap())
    );
    assert_ne!(facts.snapshot_ticket.id, actual.id);
    assert_eq!(facts.snapshot_ticket.method, CodeMethod::CodeSnapshot);
    assert_eq!(facts.snapshot_ticket.generation, actual.generation);
    let (observed, after_applied) = source
        .snapshots
        .get(&facts.snapshot_ticket.id)
        .expect("completion must use a real newly admitted snapshot observed on the actual owner");
    assert!(
        *after_applied,
        "snapshot admission must follow actual selection receipt"
    );
    assert_eq!(
        facts.snapshot_ticket.selection_epoch,
        observed.selection_epoch
    );
    assert!(same_target(&facts.snapshot_ticket.target, &observed.target));
    assert_eq!(facts.snapshot_parent_ticket_id, actual.id);
    assert_eq!(
        facts.snapshot_parent_typed_sha256,
        facts.applied_typed_sha256
    );
    assert_eq!(
        facts.snapshot_typed_sha256,
        digest(&serde_json::to_vec(&facts.snapshot).unwrap())
    );
    assert_eq!(
        serde_json::to_value(&facts.snapshot).unwrap(),
        serde_json::to_value(&source.snapshot).unwrap()
    );
    assert!(facts.snapshot.revision.0 >= baseline);
    assert!(same_target(&facts.snapshot.active, &Some(expected.clone())));
    assert_eq!(facts.paint.selection_ticket_id, actual.id);
    assert_eq!(facts.paint.snapshot_ticket_id, facts.snapshot_ticket.id);
    assert_eq!(facts.paint.view, facts.owner.view);
    assert_eq!(facts.paint.selection_epoch, source.epoch);
    assert!(same_target(
        &Some(facts.paint.target.clone()),
        &Some(expected.clone())
    ));
    assert!(facts.applied_elapsed_ms >= action.at_ms);
    assert!(facts.snapshot_elapsed_ms >= facts.applied_elapsed_ms);
    assert!(
        facts.paint.elapsed_ms >= facts.snapshot_elapsed_ms
            && facts.paint.elapsed_ms <= facts.deadline_ms
    );
    assert_visible(&facts.paint);
}
fn exercise_mapping(cx: &mut TestAppContext, cycle: usize, old_snapshot: bool) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepared_targets(bootstrap);
        let expected = targets[cycle % 5].clone();
        hydrate_prepared_selection(cx, panel, bootstrap);
        let (_, action) = attach_selection(cx, panel, targets, cycle);
        let old = if old_snapshot {
            Some(cx.update(|_, cx| {
                panel.update(cx, |p, _| {
                    p.refresh();
                    p.service
                        .pending_tickets()
                        .find(|t| t.method == CodeMethod::CodeSnapshot)
                        .unwrap()
                        .id
                        .clone()
                })
            }))
        } else {
            None
        };
        let (actual, epoch, baseline) = arm_selection(cx, panel, &action);
        let source = settle_selected(cx, panel, &actual.id);
        draw_selected(cx);
        let facts = take_selected(cx, panel).unwrap();
        let replay = take_selected(cx, panel).unwrap();
        captured = Some((
            action, expected, actual, epoch, baseline, source, old, facts, replay,
        ));
    });
    let (action, expected, actual, old_epoch, baseline, source, old, facts, replay) =
        captured.unwrap();
    assert!(source.applied, "{}", source.diagnostic);
    assert!(same_target(
        &Some(source.target.clone()),
        &Some(expected.clone())
    ));
    if cycle % 5 == 0 {
        assert_eq!(
            source.epoch, old_epoch,
            "same selection retains its actual epoch"
        );
    } else {
        assert!(
            source.epoch > old_epoch,
            "ordinary snapshot selection must derive the changed epoch"
        );
    }
    let facts = facts.expect("RED: canonical selection has no retained actual Applied/fresh snapshot/container paint join");
    assert!(
        replay.is_none(),
        "selected facts must be consumed only once"
    );
    assert_eq!(facts.prior_paint_serial, None);
    if let Some(old) = old {
        assert_ne!(
            facts.snapshot_ticket.id, old,
            "older generic snapshot cannot be relabeled causal"
        );
    }
    assert_selection(&action, &expected, &actual, baseline, &source, &facts);
}
macro_rules! selection_case {
    ($name:ident, $cycle:expr) => {
        #[gpui_kit::test]
        fn $name(cx: &mut TestAppContext) {
            exercise_mapping(cx, $cycle, false);
        }
    };
}
selection_case!(
    task2b_select_mapping0_history_needs_fresh_request_snapshot_paint,
    0
);
selection_case!(
    task2b_select_mapping1_stream0_needs_fresh_request_snapshot_paint,
    1
);
selection_case!(
    task2b_select_mapping2_stream1_needs_fresh_request_snapshot_paint,
    2
);
selection_case!(
    task2b_select_mapping3_stream2_needs_fresh_request_snapshot_paint,
    3
);
selection_case!(
    task2b_select_mapping4_stream3_needs_fresh_request_snapshot_paint,
    4
);
selection_case!(
    task2b_select_cycle5_same_history_epoch_still_needs_new_request_snapshot_paint,
    5
);

#[gpui_kit::test]
fn task2b_select_prior_generic_snapshot_is_not_the_new_selections_child(cx: &mut TestAppContext) {
    exercise_mapping(cx, 0, true);
}

#[gpui_kit::test]
fn task2b_select_inactive_post_snapshot_paint_cannot_complete_until_active(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepared_targets(bootstrap);
        let expected = targets[0].clone();
        hydrate_prepared_selection(cx, panel, bootstrap);
        let (_, action) = attach_selection(cx, panel, targets, 0);
        cx.deactivate_window();
        cx.cx.run_until_parked();
        cx.update(|window, _| assert!(!window.is_window_active()));
        let (actual, _, baseline) = arm_selection(cx, panel, &action);
        let source = settle_selected(cx, panel, &actual.id);
        cx.update(|window, cx| {
            assert!(!window.is_window_active());
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let inactive = take_selected(cx, panel).unwrap();
        draw_selected(cx);
        let active = take_selected(cx, panel).unwrap();
        captured = Some((action, expected, actual, baseline, source, inactive, active));
    });
    let (action, expected, actual, baseline, source, inactive, active) = captured.unwrap();
    assert!(source.applied, "{}", source.diagnostic);
    assert!(same_target(
        &Some(source.target.clone()),
        &Some(expected.clone())
    ));
    assert!(
        inactive.is_none(),
        "actual inactive selected-container paint is insufficient"
    );
    let active = active
        .expect("RED: matching actual active post-snapshot paint has no selection producer join");
    assert_selection(&action, &expected, &actual, baseline, &source, &active);
}

#[gpui_kit::test]
fn task2b_select_original_deadline_is_terminal_despite_late_real_source_success(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepared_targets(bootstrap);
        hydrate_prepared_selection(cx, panel, bootstrap);
        let (clock, action) = attach_selection(cx, panel, targets, 0);
        let (actual, _, _) = arm_selection(cx, panel, &action);
        clock.advance_for_test(action.deadline_ms + 1);
        let first = take_selected(cx, panel).err().map(|e| e.0);
        let source = settle_selected(cx, panel, &actual.id);
        draw_selected(cx);
        let late = take_selected(cx, panel).err().map(|e| e.0);
        captured = Some((source, first, late));
    });
    let (source, first, late) = captured.unwrap();
    assert!(
        source.applied,
        "actual ordinary selection still settles after measurement expires: {}",
        source.diagnostic
    );
    let first = first.expect("RED: admitted selection must retain its original terminal deadline");
    assert_eq!(
        late,
        Some(first),
        "late real snapshot/paint cannot revive an expired arm"
    );
}

#[gpui_kit::test]
fn task2b_select_retained_prior_paint_is_distinct_from_initial_absence_and_new_arm(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepared_targets(bootstrap);
        let second_target = targets[1].clone();
        hydrate_prepared_selection(cx, panel, bootstrap);
        let (clock, first_action) = attach_selection(cx, panel, targets, 0);
        let (first_ticket, _, _) = arm_selection(cx, panel, &first_action);
        let first_source = settle_selected(cx, panel, &first_ticket.id);
        draw_selected(cx);
        let first = take_selected(cx, panel).unwrap();
        let retained = panel.read_with(cx, |p, _| p.select_red_prior_paint());
        let mut second = None;
        if first.is_some() {
            // Preimplementation RED stops at the first genuine missing fact.
            // GREEN must actually execute this second owner/source request;
            // no prior callback/receipt is fabricated to unlock the branch.
            let action = code_plan().actions()[4].clone();
            clock.advance_for_test(20000);
            let (actual, _, baseline) = arm_selection(cx, panel, &action);
            let source = settle_selected(cx, panel, &actual.id);
            draw_selected(cx);
            second = Some((
                action,
                actual,
                baseline,
                source,
                take_selected(cx, panel).unwrap(),
            ));
        }
        captured = Some((
            first_ticket,
            first_source,
            first,
            retained,
            second_target,
            second,
        ));
    });
    let (first_ticket, first_source, first, retained, expected, second) = captured.unwrap();
    assert!(first_source.applied, "{}", first_source.diagnostic);
    assert!(same_target(
        &Some(first_source.target),
        &first_ticket.target
    ));
    let first = first.expect("RED: no first actual selection paint is available to retain");
    let retained =
        retained.expect("taking completion must retain the prior qualified container observation");
    assert_eq!(retained.serial, first.paint.serial);
    assert_eq!(retained.selection_ticket_id, first.selection_ticket.id);
    let (action, actual, baseline, source, second) =
        second.expect("second canonical source request must execute");
    let second = second.expect("new arm needs its own actual snapshot and container paint");
    assert_eq!(second.prior_paint_serial, Some(retained.serial));
    assert!(second.paint.serial > retained.serial);
    assert_ne!(
        second.paint.selection_ticket_id,
        retained.selection_ticket_id
    );
    assert_ne!(second.paint.snapshot_ticket_id, retained.snapshot_ticket_id);
    assert_selection(&action, &expected, &actual, baseline, &source, &second);
}

#[gpui_kit::test]
fn task2b_select_completed_action_replay_cannot_send_another_request(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepared_targets(bootstrap);
        hydrate_prepared_selection(cx, panel, bootstrap);
        let (_, action) = attach_selection(cx, panel, targets, 0);
        let (actual, _, _) = arm_selection(cx, panel, &action);
        let source = settle_selected(cx, panel, &actual.id);
        draw_selected(cx);
        let first = take_selected(cx, panel).unwrap();
        let rejected = if first.is_some() {
            Some(cx.update(|_, cx| {
                panel.update(cx, |p, _| {
                    let before: BTreeSet<_> =
                        p.service.pending_tickets().map(|t| t.id.clone()).collect();
                    let rejected = p.select_red_arm(&action).is_err();
                    let after: BTreeSet<_> =
                        p.service.pending_tickets().map(|t| t.id.clone()).collect();
                    (rejected, before == after)
                })
            }))
        } else {
            None
        };
        captured = Some((source, first, rejected));
    });
    let (source, first, rejected) = captured.unwrap();
    assert!(source.applied, "{}", source.diagnostic);
    first.expect("first actual completed source/snapshot/container-paint join required");
    assert_eq!(
        rejected,
        Some((true, true)),
        "completed canonical action must be rejected before another source send"
    );
}

#[gpui_kit::test]
fn task2b_select_foreign_project_slot_rejected_before_ticket_or_source_change(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let mut targets = prepared_targets(bootstrap);
        let original = targets[0].clone();
        // A real second project and real task, not caller-fabricated IDs.
        let before = snapshot(bootstrap);
        let created = send_wait(
            bootstrap,
            CodeOperation::CodeProjectCreate(CodeProjectCreateParams {
                target: before.active.clone(),
                expected: CodeProjectCreateParamsExpected {
                    selection: before.selection,
                },
                name: "Foreign CodeSelect fixture project".into(),
                goals: "Local fixture".into(),
                context: String::new(),
            }),
            before.active,
        );
        assert!(matches!(
            created.result,
            Some(CodeResult::CodeProjectCreate(MutationReceipt {
                outcome: CodeOutcome::Applied,
                ..
            }))
        ));
        let before = snapshot(bootstrap);
        let created = send_wait(
            bootstrap,
            CodeOperation::CodeTaskCreate(CodeTaskCreateParams {
                target: before.active.clone(),
                expected: CodeProjectCreateParamsExpected {
                    selection: before.selection,
                },
                request: "Foreign CodeSelect fixture task".into(),
                mode: CodeTaskCreateParamsMode::Manual,
                run_options: None,
            }),
            before.active,
        );
        assert!(matches!(
            created.result,
            Some(CodeResult::CodeTaskCreate(MutationReceipt {
                outcome: CodeOutcome::Applied,
                ..
            }))
        ));
        let foreign = snapshot(bootstrap).active.unwrap();
        assert_ne!(foreign.project_id, original.project_id);
        let before = snapshot(bootstrap);
        let restored = send_wait(
            bootstrap,
            CodeOperation::CodeProjectSelect(CodeProjectSelectParams {
                target: before.active.clone(),
                expected: CodeProjectCreateParamsExpected {
                    selection: before.selection,
                },
                id: original.project_id.clone(),
            }),
            before.active,
        );
        assert!(matches!(
            restored.result,
            Some(CodeResult::CodeProjectSelect(MutationReceipt {
                outcome: CodeOutcome::Applied,
                ..
            }))
        ));
        let before = snapshot(bootstrap);
        let restored = send_wait(
            bootstrap,
            CodeOperation::CodeTaskSelect(CodeProjectSelectParams {
                target: before.active.clone(),
                expected: CodeProjectCreateParamsExpected {
                    selection: before.selection,
                },
                id: original.task_id.clone().unwrap(),
            }),
            before.active,
        );
        assert!(matches!(
            restored.result,
            Some(CodeResult::CodeTaskSelect(MutationReceipt {
                outcome: CodeOutcome::Applied,
                ..
            }))
        ));
        targets[1] = foreign;
        hydrate_prepared_selection(cx, panel, bootstrap);
        let before_source = snapshot(bootstrap);
        assert!(same_target(&before_source.active, &Some(original)));
        let plan = code_plan();
        let action = plan.actions()[4].clone();
        assert_eq!(action.operation, MeasurementOperation::CodeSelect(1));
        let clock = CodeInputClock::from_origin(Instant::now());
        clock.advance_for_test(action.at_ms);
        let (rejected, added) = cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                let before: BTreeSet<_> =
                    p.service.pending_tickets().map(|t| t.id.clone()).collect();
                let attachment = SelectAttachment {
                    plan,
                    targets,
                    clock,
                    origin_ms: 0,
                    owner: CodeInputOwner {
                        id: "CodeSelect-fixture-owner".into(),
                        generation: p.state.generation.clone(),
                        view: ViewIdentity {
                            id: "CodeSelect-fixture-history".into(),
                            epoch: p.state.selection_epoch,
                        },
                        source_id: "CodeSelect-inert-fixture-source".into(),
                        selection_epoch: p.state.selection_epoch,
                    },
                };
                // Either attachment or arm may reject, but it must happen before
                // the ordinary current-project TaskSelect can admit any request.
                let rejected = match p.select_red_attach(attachment) {
                    Err(_) => true,
                    Ok(()) => p.select_red_arm(&action).is_err(),
                };
                let added: Vec<_> = p
                    .service
                    .pending_tickets()
                    .filter(|t| !before.contains(&t.id))
                    .map(|t| (t.id.clone(), t.method))
                    .collect();
                (rejected, added)
            })
        });
        poll_view(cx, panel);
        let after_source = snapshot(bootstrap);
        captured = Some((rejected, added, before_source, after_source));
    });
    let (rejected, added, before, after) = captured.unwrap();
    assert!(
        added.is_empty(),
        "RED: unsupported foreign-project slot admitted a real service request: {added:?}"
    );
    assert!(
        rejected,
        "unsupported foreign-project mapping must be rejected before send"
    );
    assert!(
        same_target(&before.active, &after.active),
        "source selection changed for rejected mapping"
    );
    assert_eq!(
        before.selection, after.selection,
        "source selection token changed for rejected mapping"
    );
}

// Exercises the production owner and service enqueue path. The first attempt
// sees a real same-target save; the second admits selection with an old read.
#[gpui_kit::test]
fn task2b_select_waits_before_arm_for_owned_save_but_allows_background_read(cx: &mut TestAppContext) {
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets=prepared_targets(bootstrap);
        hydrate_prepared_selection(cx,panel,bootstrap);
        let (_,action)=attach_selection(cx,panel,targets.clone(),0);
        cx.update(|window,cx| panel.update(cx,|p,cx| {
            let composer=p.composer().unwrap();
            composer.update(cx,|c,cx|c.input.update(cx,|input,cx|input.set_value("Existing startup autosave",window,cx)));
            p.save(window,cx);
            let save=p.service.pending_tickets().find(|ticket|ticket.method==CodeMethod::CodeDraftSave).expect("real same-owner save admitted").id.clone();
            assert!(p.state.contains_pending(&save));
            let before=p.service.pending_tickets().map(|t|t.id.clone()).collect::<BTreeSet<_>>();
            assert!(!p.select_red_arm(&action).expect("known busy is not unknown"));
            assert!(p.measurement_select.is_none(),"unarmed attachment must be discarded");
            assert_eq!(p.service.pending_tickets().map(|t|t.id.clone()).collect::<BTreeSet<_>>(),before,"no selection was sent");
        }));
        poll_view(cx,panel);
        let (_,action)=attach_selection(cx,panel,targets,0);
        cx.update(|_,cx|panel.update(cx,|p,_|{
            p.refresh();
            assert!(p.service.pending_tickets().any(|t|t.method==CodeMethod::CodeSnapshot),"actual background read remains pending");
        }));
        let (selection,_,_)=arm_selection(cx,panel,&action);
        assert!(settle_selected(cx,panel,&selection.id).applied);
    });
}
