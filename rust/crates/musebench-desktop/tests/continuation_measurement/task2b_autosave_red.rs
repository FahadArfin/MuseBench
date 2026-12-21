// Actual inert source + synthetic GPUI engine input + real child paint.
// Owner facts only; no sequencer/ledger registration or external input proof.
use super::*;
use crate::continuation_measurement_code::{
    CodeArmStatus, CodeInputClock, CodeInputEvidence, CodeInputOwner,
};
use crate::continuation_measurement_contract::{
    digest, MeasurementAction, MeasurementError, MeasurementOperation, TrustedMeasurementBinding,
    ValidatedMeasurementPlan,
};
use crate::continuation_measurement_ledger::ViewIdentity;
use gpui_kit::EntityInputHandler;
use std::collections::BTreeMap;
type DraftResult<T> = std::result::Result<T, MeasurementError>;

type DraftAttachment = crate::continuation_measurement_code::CodeDraftAttachment;
type DraftFacts = crate::continuation_measurement_code::CodeDraftFacts;
pub(crate) struct RedDraft {
    // Diagnostics only: copies from actual owner admission/event paths.
    autosaves: Vec<(CodeTicket, CodeDraftSaveParams)>,
    reads: BTreeMap<String, (CodeTicket, Option<CodeSaveReadParent>)>,
    events: BTreeMap<String, std::result::Result<Box<CodeResponse>, CodeFailure>>,
}
impl CodeContextView {
    fn draft_red_attach(
        &mut self,
        attachment: DraftAttachment,
        cx: &mut Context<Self>,
    ) -> DraftResult<()> {
        self.measurement_attach_draft(attachment, cx)?;
        self.measurement_draft_red = Some(RedDraft {
            autosaves: vec![],
            reads: BTreeMap::new(),
            events: BTreeMap::new(),
        });
        Ok(())
    }
    fn draft_red_arm(
        &mut self,
        action: &MeasurementAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DraftResult<()> {
        self.measurement_arm_draft(action, window, cx).map(|_| ())
    }
    fn draft_red_take_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> DraftResult<Option<CodeInputEvidence>> {
        self.measurement_draft_input(window, cx)
    }
    fn draft_red_take(&mut self, cx: &App) -> DraftResult<Option<DraftFacts>> {
        self.measurement_take_draft_facts(cx)
    }
    pub(crate) fn draft_red_trace_autosave(&mut self, id: &str, request: CodeDraftSaveParams) {
        let ticket = self.service.pending_tickets().find(|t| t.id == id).cloned();
        if let (Some(m), Some(ticket)) = (&mut self.measurement_draft_red, ticket) {
            if m.autosaves.len() < 4 {
                m.autosaves.push((ticket, request));
            }
        }
    }
    pub(in crate::code_context) fn draft_red_trace_send(
        &mut self,
        ticket: &CodeTicket,
        meta: Option<&ReadMeta>,
    ) {
        if let (Some(m), Some(ReadMeta::Shelf(read))) = (&mut self.measurement_draft_red, meta) {
            if m.reads.len() < 16 {
                m.reads
                    .insert(ticket.id.clone(), (ticket.clone(), read.parent.clone()));
            }
        }
    }
    pub(crate) fn draft_red_trace_event(&mut self, event: &CodeEvent) {
        if let (Some(m), CodeEvent::Completed { ticket, result }) =
            (&mut self.measurement_draft_red, event)
        {
            if matches!(
                ticket.method,
                CodeMethod::CodeDraftSave | CodeMethod::CodePromptsRead
            ) && m.events.len() < 32
            {
                m.events.insert(ticket.id.clone(), result.clone());
            }
        }
    }
}

fn plan() -> ValidatedMeasurementPlan {
    let value: serde_json::Value = serde_json::from_str(include_str!("../fixtures/continuation_measurement_contract2.json"))
    .unwrap();
    let raw = value["runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == "full120s-code-active120")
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
fn prepare(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    bootstrap: &mut CodeServiceHandle,
    cycle: usize,
) -> [Target; 5] {
    let history = snapshot(bootstrap).active.unwrap();
    let mut targets = vec![history];
    for index in 0..4 {
        let before = snapshot(bootstrap);
        let response = send_wait(
            bootstrap,
            CodeOperation::CodeTaskCreate(CodeTaskCreateParams {
                target: before.active.clone(),
                expected: CodeProjectCreateParamsExpected {
                    selection: before.selection,
                },
                request: format!("Autosave prepared stream {index}"),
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
    let target = targets[cycle % 5].clone();
    let before = snapshot(bootstrap);
    let response = send_wait(
        bootstrap,
        CodeOperation::CodeTaskSelect(CodeProjectSelectParams {
            target: before.active.clone(),
            expected: CodeProjectCreateParamsExpected {
                selection: before.selection,
            },
            id: target.task_id.clone().unwrap(),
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
    refresh_source(cx, panel, bootstrap);
    targets.try_into().unwrap()
}
fn refresh_source(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    bootstrap: &mut CodeServiceHandle,
) {
    let source = snapshot(bootstrap);
    poll_view(cx, panel);
    cx.update(|_, cx| panel.update(cx, |p, _| p.refresh()));
    poll_view(cx, panel);
    panel.read_with(cx, |p, _| {
        assert_eq!(
            p.state.selection, source.selection,
            "actual prepared source token must be hydrated before arm"
        );
        assert!(same_target(&p.target(), &source.active));
    });
}
fn draw(cx: &mut VisualTestContext) {
    cx.update(|window, _| window.activate_window());
    cx.cx.run_until_parked();
    cx.update(|window, cx| {
        assert!(window.is_window_active());
        window.refresh();
        window.draw(cx).clear(cx);
    });
    cx.cx.run_until_parked();
}
fn attach_and_arm(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    targets: [Target; 5],
    cycle: usize,
    rich: bool,
) -> (CodeInputClock, MeasurementAction, u64) {
    let plan = plan();
    let action = plan.actions()[cycle * 4 + 2].clone();
    assert!(matches!(
        action.operation,
        MeasurementOperation::CodeDraft(_)
    ));
    let clock = CodeInputClock::from_origin(Instant::now());
    clock.advance_for_test(action.at_ms);
    cx.update(|window, cx| panel.update(cx, |p, cx| {
        if rich { p.composer().unwrap().update(cx, |c, _| {
            let mut draft = c.model.draft.clone(); draft.mode = CodeDraftSaveParamsMode::Plan;
            draft.files = serde_json::from_value(serde_json::json!([{"path":"fixture/café.rs","hash":"a".repeat(64)}])).unwrap();
            draft.annotations = serde_json::from_value(serde_json::json!([{"id":"autosave-note", "page":"https://fixture.example/path",
                "target":{"selector":"html > body > article", "tag":"article", "title":"café 漢字", "text":"bounded source evidence",
                    "rect":{"x":0.1,"y":0.2,"width":0.3,"height":0.4}, "styles":{"color":"red","fontSize":"14px"}},
                "note":"Full payload café 漢字", "styleChanges":{"opacity":"0.75","borderRadius":"2px"}}])).unwrap();
            c.model.edit_payload(draft).unwrap();
        }); }
        let owner = CodeInputOwner { id: "CodeDraft-fixture-owner".into(), generation: p.state.generation.clone(),
            view: ViewIdentity { id: "CodeDraft-fixture-composer".into(), epoch: p.state.selection_epoch },
            source_id: "CodeDraft-inert-fixture-source".into(), selection_epoch: p.state.selection_epoch };
        p.draft_red_attach(DraftAttachment { plan, owner, targets, clock: clock.clone(), origin_ms: 0 }, cx).unwrap();
        p.composer().unwrap().update(cx, |c, cx| c.input.update(cx, |i, cx| i.focus(window, cx)));
    }));
    draw(cx);
    let baseline = cx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            let baseline = p
                .composer()
                .unwrap()
                .read(cx)
                .model
                .draft
                .expected_draft_revision
                .0;
            assert!(p.composer().unwrap().read(cx).measurement_layout_epoch() > 0);
            p.draft_red_arm(&action, window, cx).unwrap();
            baseline
        })
    });
    draw(cx);
    cx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.composer().unwrap().update(cx, |c, cx| {
                assert_eq!(
                    c.measurement_arm_status(window, cx).unwrap(),
                    CodeArmStatus::Armed
                )
            })
        })
    });
    (clock, action, baseline)
}
fn engine_input(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    action: &MeasurementAction,
    round_trip: bool,
) -> CodeInputEvidence {
    cx.update(|window, cx| {
        panel.update(cx, |p, cx| {
            p.composer().unwrap().update(cx, |c, cx| {
                c.input.update(cx, |i, cx| {
                    if round_trip {
                        let len = i.value().encode_utf16().count();
                        i.replace_text_in_range(Some(0..len), "temporary edit", window, cx);
                    }
                    let len = i.value().encode_utf16().count();
                    i.replace_text_in_range(
                        Some(0..len),
                        action.operation.input_text().unwrap(),
                        window,
                        cx,
                    );
                });
            })
        })
    });
    draw(cx);
    cx.update(|window, cx| panel.update(cx, |p, cx| p.draft_red_take_input(window, cx).unwrap()
        .expect("actual canonical Task2A event/model/child-paint fact is required before durable assertions")))
}
fn take(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
) -> DraftResult<Option<DraftFacts>> {
    cx.update(|_, cx| panel.update(cx, |p, cx| p.draft_red_take(cx)))
}
fn wait_autosave(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
) -> (CodeTicket, CodeDraftSaveParams) {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        cx.update(|window, cx| panel.update(cx, |p, cx| p.poll(window, cx)));
        if let Some(value) = panel.read_with(cx, |p, _| {
            p.measurement_draft_red
                .as_ref()
                .unwrap()
                .autosaves
                .first()
                .cloned()
        }) {
            return value;
        }
        assert!(
            Instant::now() < until,
            "ordinary scheduled save_owner did not admit an autosave"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
struct Source {
    ticket: CodeTicket,
    request: CodeDraftSaveParams,
    applied: MutationReceipt<CodeDraftSaveEvidence>,
    shelf: CodeShelf,
    reads: BTreeMap<String, (CodeTicket, Option<CodeSaveReadParent>)>,
}
fn settle(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    ticket: CodeTicket,
    request: CodeDraftSaveParams,
) -> Source {
    poll_view(cx, panel);
    panel.read_with(cx, |p, cx| {
        assert!(
            p.state
                .receipts
                .iter()
                .any(|r| r.id == ticket.id && r.outcome == ReceiptOutcome::Applied),
            "ordinary actual save must receive Applied: status={:?}, receipts={:?}",
            p.status,
            p.state.receipts
        );
        let m = p.measurement_draft_red.as_ref().unwrap();
        let response = m
            .events
            .get(&ticket.id)
            .expect("actual source save event must be observed")
            .as_ref()
            .unwrap();
        let Some(CodeResult::CodeDraftSave(applied)) = &response.result else {
            panic!("actual typed save response required");
        };
        assert!(matches!(applied.outcome, CodeOutcome::Applied));
        Source {
            ticket,
            request,
            applied: applied.clone(),
            reads: m.reads.clone(),
            shelf: p.composer().unwrap().read(cx).model.shelf.clone().unwrap(),
        }
    })
}
fn payload(request: &CodeDraftSaveParams) -> serde_json::Value {
    let mut value = serde_json::to_value(request).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .remove("expectedDraftRevision");
    value
}
fn assert_durable(
    action: &MeasurementAction,
    input: &CodeInputEvidence,
    baseline: u64,
    source: &Source,
    facts: &DraftFacts,
) {
    assert_eq!(
        &facts.input, input,
        "durability may not rewrite original handler/update/layout facts"
    );
    assert_eq!(input.action_id, action.id);
    assert_eq!(input.baseline_revision, baseline);
    assert_eq!(
        input.text_sha256,
        digest(action.operation.input_text().unwrap().as_bytes())
    );
    assert!(
        input.handler_elapsed_ms >= action.at_ms
            && input.update_elapsed_ms >= input.handler_elapsed_ms
    );
    let p = &facts.persistence;
    let a = &p.admission;
    assert_eq!(a.action_id, action.id);
    assert_eq!(a.owner, input.owner);
    assert_eq!(a.baseline_revision, baseline);
    assert_eq!(a.deadline_ms, action.deadline_ms);
    assert_eq!(a.layout_floor, input.layout_epoch);
    assert_eq!(a.ticket.id, source.ticket.id);
    assert_eq!(a.ticket.method, CodeMethod::CodeDraftSave);
    assert_eq!(a.ticket.generation, source.ticket.generation);
    assert_eq!(a.ticket.selection_epoch, source.ticket.selection_epoch);
    assert!(same_target(&a.ticket.target, &source.ticket.target));
    assert_eq!(
        serde_json::to_value(&a.request).unwrap(),
        serde_json::to_value(&source.request).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&p.applied).unwrap(),
        serde_json::to_value(&source.applied).unwrap()
    );
    assert_eq!(p.applied.operation_id, source.ticket.id);
    assert_eq!(p.applied.method, CodeMethod::CodeDraftSave);
    assert_eq!(
        p.applied_typed_sha256,
        digest(&serde_json::to_vec(&source.applied).unwrap())
    );
    let Some(CodeData::Inline(applied)) = &p.applied.value else {
        panic!("fully hydrated Applied evidence required");
    };
    assert!(same_target(
        &Some(applied.owner.clone()),
        &source.ticket.target
    ));
    let shelf_request = full_draft_from_shelf(source.request.owner.clone(), &p.shelf).unwrap();
    assert_eq!(
        payload(&source.request),
        payload(&shelf_request),
        "all text/mode/file/image/annotation fields must match"
    );
    assert_eq!(
        serde_json::to_value(applied.draft.as_ref().unwrap()).unwrap(),
        serde_json::to_value(p.shelf.draft.as_ref().unwrap()).unwrap()
    );
    assert!(
        p.shelf.draft_revision.0 > baseline,
        "CodeDraft requires strict actual durable revision advance"
    );
    assert_eq!(
        serde_json::to_value(&p.shelf).unwrap(),
        serde_json::to_value(&source.shelf).unwrap()
    );
    assert_eq!(
        p.shelf_typed_sha256,
        digest(&serde_json::to_vec(&source.shelf).unwrap())
    );
    assert_ne!(p.read_ticket.id, source.ticket.id);
    assert_eq!(p.read_ticket.method, CodeMethod::CodePromptsRead);
    assert_eq!(p.read_ticket.generation, source.ticket.generation);
    assert_eq!(p.read_ticket.selection_epoch, source.ticket.selection_epoch);
    assert!(same_target(&p.read_ticket.target, &source.ticket.target));
    assert!(p.read_serial > 0);
    assert_eq!(p.read_parent_ticket_id, source.ticket.id);
    assert_eq!(p.read_parent_typed_sha256, p.applied_typed_sha256);
    let (actual_read, parent) = source
        .reads
        .get(&p.read_ticket.id)
        .expect("real owner child read admission required");
    assert_eq!(actual_read.id, p.read_ticket.id);
    let parent = parent
        .as_ref()
        .expect("generic owner read cannot be relabeled the autosave child");
    assert_eq!(parent.ticket_id, source.ticket.id);
    assert_eq!(parent.typed_sha256, p.applied_typed_sha256);
    assert!(
        p.layout_epoch > input.layout_epoch,
        "durable completion requires a later real child layout"
    );
}
fn exercise(cx: &mut TestAppContext, cycle: usize, old_read: bool) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare(cx, panel, bootstrap, cycle);
        let (_, action, baseline) = attach_and_arm(cx, panel, targets, cycle, true);
        let input = engine_input(cx, panel, &action, false);
        let before_source = take(cx, panel).unwrap();
        let old = if old_read {
            Some(cx.update(|_, cx| {
                panel.update(cx, |p, _| {
                    p.read_shelf(p.target().unwrap());
                    p.service
                        .pending_tickets()
                        .find(|t| t.method == CodeMethod::CodePromptsRead)
                        .unwrap()
                        .id
                        .clone()
                })
            }))
        } else {
            None
        };
        let (ticket, request) = wait_autosave(cx, panel);
        let source = settle(cx, panel, ticket, request);
        draw(cx);
        let facts = take(cx, panel).unwrap();
        let replay = take(cx, panel).unwrap();
        captured = Some((
            action,
            baseline,
            input,
            before_source,
            old,
            source,
            facts,
            replay,
        ));
    });
    let (action, baseline, input, early, old, source, facts, replay) = captured.unwrap();
    assert!(
        early.is_none(),
        "input handler/layout alone cannot be durable completion"
    );
    assert!(
        source.shelf.draft_revision.0 > baseline,
        "actual ordinary autosave must durably advance source"
    );
    let facts = facts.expect(
        "RED: canonical input and actual autosave lack a retained causal durable/later-paint join",
    );
    assert!(replay.is_none());
    if let Some(old) = old {
        assert_ne!(facts.persistence.read_ticket.id, old);
    }
    assert_durable(&action, &input, baseline, &source, &facts);
}
macro_rules! draft_case {
    ($name:ident, $cycle:expr) => {
        #[gpui_kit::test]
        fn $name(cx: &mut TestAppContext) {
            exercise(cx, $cycle, false);
        }
    };
}
draft_case!(
    task2b_autosave_cycle0_preserves_actual_input_and_strict_source_join,
    0
);
draft_case!(
    task2b_autosave_cycle1_preserves_actual_input_and_strict_source_join,
    1
);
draft_case!(
    task2b_autosave_cycle2_preserves_actual_input_and_strict_source_join,
    2
);
draft_case!(
    task2b_autosave_cycle3_preserves_actual_input_and_strict_source_join,
    3
);
draft_case!(
    task2b_autosave_cycle4_preserves_actual_input_and_strict_source_join,
    4
);
draft_case!(
    task2b_autosave_cycle5_preserves_actual_input_and_strict_source_join,
    5
);
#[gpui_kit::test]
fn task2b_autosave_prior_generic_read_cannot_supply_causal_completion(cx: &mut TestAppContext) {
    exercise(cx, 0, true);
}

#[gpui_kit::test]
fn task2b_autosave_original_deadline_survives_late_real_source_success(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare(cx, panel, bootstrap, 0);
        let (clock, action, baseline) = attach_and_arm(cx, panel, targets, 0, true);
        let input = engine_input(cx, panel, &action, false);
        let (ticket, request) = wait_autosave(cx, panel);
        clock.advance_for_test(action.deadline_ms - action.at_ms + 1);
        let first = take(cx, panel).err().map(|e| e.0);
        let source = settle(cx, panel, ticket, request);
        draw(cx);
        let late = take(cx, panel).err().map(|e| e.0);
        captured = Some((input, baseline, source, first, late));
    });
    let (_, baseline, source, first, late) = captured.unwrap();
    assert!(source.shelf.draft_revision.0 > baseline);
    let first =
        first.expect("RED: admitted autosave must keep the original terminal action deadline");
    assert_eq!(
        late,
        Some(first),
        "late ordinary success cannot revive expired durability measurement"
    );
}

#[gpui_kit::test]
fn task2b_autosave_inactive_read_requires_later_actual_active_paint(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare(cx, panel, bootstrap, 0);
        let (_, action, baseline) = attach_and_arm(cx, panel, targets, 0, true);
        let input = engine_input(cx, panel, &action, false);
        cx.deactivate_window();
        cx.cx.run_until_parked();
        cx.update(|window, _| assert!(!window.is_window_active()));
        let (ticket, request) = wait_autosave(cx, panel);
        let source = settle(cx, panel, ticket, request);
        cx.update(|window, cx| {
            assert!(!window.is_window_active());
            window.refresh();
            window.draw(cx).clear(cx);
        });
        let inactive = take(cx, panel).unwrap();
        draw(cx);
        let active = take(cx, panel).unwrap();
        captured = Some((action, baseline, input, source, inactive, active));
    });
    let (action, baseline, input, source, inactive, active) = captured.unwrap();
    assert!(
        inactive.is_none(),
        "actual inactive durable read/paint cannot complete"
    );
    let active = active.expect("RED: actual later active child paint has no autosave durable join");
    assert_durable(&action, &input, baseline, &source, &active);
}

#[gpui_kit::test]
fn task2b_autosave_explicit_equal_revision_save_cannot_substitute_for_draft(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare(cx, panel, bootstrap, 0);
        let action = plan().actions()[2].clone();
        let mut seeded = panel.read_with(cx, |p, cx| {
            p.composer().unwrap().read(cx).model.draft.clone()
        });
        seeded.text = action.operation.input_text().unwrap().into();
        let response = send_wait(
            bootstrap,
            CodeOperation::CodeDraftSave(seeded.clone()),
            Some(seeded.owner),
        );
        assert!(matches!(
            response.result,
            Some(CodeResult::CodeDraftSave(MutationReceipt {
                outcome: CodeOutcome::Applied,
                ..
            }))
        ));
        refresh_source(cx, panel, bootstrap);
        let (clock, action, baseline) = attach_and_arm(cx, panel, targets, 0, false);
        let input = engine_input(cx, panel, &action, true);
        let (ticket, request) = cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                let request = p.composer().unwrap().read(cx).model.draft.clone();
                p.save(window, cx);
                let ticket = p
                    .service
                    .pending_tickets()
                    .find(|t| t.method == CodeMethod::CodeDraftSave)
                    .unwrap()
                    .clone();
                (ticket, request)
            })
        });
        let source = settle(cx, panel, ticket, request);
        draw(cx);
        let immediate = take(cx, panel).unwrap();
        let autosaves = panel.read_with(cx, |p, _| {
            p.measurement_draft_red.as_ref().unwrap().autosaves.len()
        });
        clock.advance_for_test(action.deadline_ms - action.at_ms + 1);
        let terminal = take(cx, panel).err().map(|e| e.0);
        captured = Some((input, baseline, source, autosaves, immediate, terminal));
    });
    let (_, baseline, source, autosaves, immediate, terminal) = captured.unwrap();
    assert_eq!(
        source.shelf.draft_revision.0, baseline,
        "real explicit same-payload save must retain equal source revision"
    );
    assert_eq!(
        autosaves, 0,
        "explicit save is not the scheduled autosave path"
    );
    assert!(immediate.is_none());
    terminal.expect(
        "RED: equal revision explicit save cannot complete or revive a strict CodeDraft arm",
    );
}

#[gpui_kit::test]
fn task2b_autosave_coalesced_later_text_cannot_use_prior_canonical_input(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture(cx, |cx, panel, bootstrap, _| {
        let targets = prepare(cx, panel, bootstrap, 0);
        let (_, action, baseline) = attach_and_arm(cx, panel, targets, 0, true);
        let input = engine_input(cx, panel, &action, false);
        cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.composer().unwrap().update(cx, |c, cx| {
                    c.input.update(cx, |i, cx| {
                        i.replace_text_in_range(None, " extra", window, cx)
                    });
                })
            })
        });
        cx.cx.run_until_parked();
        let (ticket, request) = wait_autosave(cx, panel);
        let source = settle(cx, panel, ticket, request);
        draw(cx);
        let rejected = take(cx, panel).err().map(|e| e.0);
        let again = take(cx, panel).err().map(|e| e.0);
        captured = Some((input, baseline, source, rejected, again));
    });
    let (input, baseline, source, rejected, again) = captured.unwrap();
    assert!(source.shelf.draft_revision.0 > baseline);
    assert_ne!(
        digest(source.request.text.as_bytes()),
        input.text_sha256,
        "actual coalesced autosave must differ from the earlier canonical input fact"
    );
    let rejected = rejected.expect(
        "RED: coalesced later text must terminally invalidate the earlier canonical durability arm",
    );
    assert_eq!(again, Some(rejected));
}

pub(in crate::code_context) mod task2b_closure {
    include!("task2b_closure.rs");
}
