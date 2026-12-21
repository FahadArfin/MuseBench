//! Task4 tests-first: supplied-rule, real mailbox and headless GPUI layout checks.
//! No actual prepared Work store, OS input or displayed-frame evidence.
// Pure supplied-source rules and real mailbox/headless layout mechanics only.
// No actual Work store, source preparation, native window, Sky or runtime proof.
pub(crate) mod work_task4_tests {
    use crate::continuation_measurement_contract::*;
    use crate::continuation_measurement_ledger::ViewIdentity;
    use crate::continuation_measurement_work::*;
    use crate::{work::WorkPanel, work_service};
    use musebench_core::{work_library::WorkLibraryModel, work_protocol::*};
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    fn digest(bytes: impl AsRef<[u8]>) -> String {
        format!("{:x}", Sha256::digest(bytes.as_ref()))
    }
    pub(crate) fn plan() -> ValidatedMeasurementPlan {
        let v: Value = serde_json::from_str(include_str!(
            "../fixtures/continuation_measurement_contract2.json"
        ))
        .unwrap();
        let bytes = v["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "full120s-work-finance-active120")
            .unwrap()["canonicalPlan"]
            .as_str()
            .unwrap();
        let b = TrustedMeasurementBinding {
            session_id: "20261109-0000-4000-8000-000000000001".into(),
            target: "native".into(),
            source_sha256: "a".repeat(64),
            artifact_sha256: "b".repeat(64),
            corpus_sha256: "c".repeat(64),
            preparation_sha256: "d".repeat(64),
            plan_sha256: digest(bytes),
        };
        ValidatedMeasurementPlan::parse(bytes.as_bytes(), &b)
            .expect("actual reviewed Task1 parser prerequisite, not its unavailable facade")
    }
    pub(crate) fn view() -> ViewIdentity {
        ViewIdentity {
            id: "native-work-library-g".into(),
            epoch: 7,
        }
    }
    pub(crate) fn id(i: usize) -> String {
        format!("20261106-0000-4000-8000-{i:012}")
    }
    pub(crate) fn row(i: usize) -> WorkSummary {
        WorkSummary {
            id: id(i),
            title: format!("Synthetic library {i:04}"),
            kind: ["design", "image", "slides", "document", "video", "motion"][i % 6].into(),
            document_version: 2,
            document_revision: 0,
        }
    }
    pub(crate) fn projection(rows: &[WorkSummary]) -> Vec<Value> {
        rows.iter().map(|r|json!({"id":r.id,"title":r.title,"kind":r.kind,"documentVersion":r.document_version,"documentRevision":r.document_revision})).collect()
    }
    pub(crate) fn preparation(p: &ValidatedMeasurementPlan) -> WorkPreparationEvidence {
        WorkPreparationEvidence {
            plan_sha256: p.plan_sha256().into(),
            preparation_sha256: "d".repeat(64),
            source_sha256: "a".repeat(64),
            summary_sha256: digest(
                serde_json::to_vec(&projection(&(0..1000).map(row).collect::<Vec<_>>())).unwrap(),
            ),
            count: 1000,
            reopened_owner_id: "contract-fixture-reopened-work-only-not-runtime-authority".into(),
            source_id: "native-work-library".into(),
            source_generation: "g".into(),
        }
    }
    pub(crate) fn ticket(n: u64) -> work_service::WorkTicket {
        work_service::WorkTicket {
            generation: "g".into(),
            id: n,
        }
    }
    pub(crate) fn page(
        n: u64,
        scope: u64,
        query: &str,
        rows: Vec<WorkSummary>,
        next: Option<String>,
    ) -> WorkPageEvidence {
        WorkPageEvidence {
            ticket: ticket(n),
            query_scope: scope,
            revision: 2,
            query: query.into(),
            items: rows,
            next_cursor: next,
        }
    }
    fn fresh() -> WorkMeasurementState {
        let p = plan();
        WorkMeasurementState::new(&p, preparation(&p), view())
            .expect("new Work consumer capability unavailable in baseline")
    }
    pub(crate) fn ready_for_view(v: ViewIdentity) -> WorkMeasurementState {
        let p = plan();
        let mut s = WorkMeasurementState::new(&p, preparation(&p), v).unwrap();
        for n in 0..10 {
            s.observe_inventory_page(page(
                n + 1,
                1,
                "",
                (n as usize * 100..(n as usize + 1) * 100)
                    .map(row)
                    .collect(),
                (n < 9).then(|| format!("cursor-{n}")),
            ))
            .unwrap();
        }
        assert!(s.inventory_ready());
        s
    }
    fn ready() -> WorkMeasurementState {
        ready_for_view(view())
    }
    pub(crate) fn action(cycle: u8, which: u8) -> MeasurementAction {
        plan()
            .actions()
            .iter()
            .filter(|a| a.cycle == cycle && a.operation.owner() == MeasurementOwner::WorkLibrary)
            .nth(which as usize)
            .unwrap()
            .clone()
    }
    pub(crate) fn query(cycle: u8) -> String {
        match action(cycle, 0).operation {
            MeasurementOperation::LibraryQuery(s) => s,
            _ => unreachable!(),
        }
    }
    pub(crate) fn target(cycle: u8) -> usize {
        match action(cycle, 1).operation {
            MeasurementOperation::LibraryScroll(i) => i as usize,
            _ => unreachable!(),
        }
    }
    pub(crate) fn input(cycle: u8, scope: u64) -> WorkInputEvidence {
        WorkInputEvidence {
            action_id: action(cycle, 0).id,
            view: view(),
            source_id: "native-work-library".into(),
            revision: 2,
            query_scope: scope,
            input_serial: u64::from(cycle) + 1,
            text: query(cycle),
            handler_observed: true,
            focused: true,
            visible: true,
            editable: true,
        }
    }
    pub(crate) fn layout(
        a: &MeasurementAction,
        scope: u64,
        item: usize,
        epoch: u64,
    ) -> WorkRowLayoutEvidence {
        WorkRowLayoutEvidence {
            action_id: a.id.clone(),
            view: view(),
            source_id: "native-work-library".into(),
            revision: 2,
            query_scope: scope,
            item_id: id(item),
            layout_epoch: epoch,
            pass: WorkLayoutPass::RowPrepaint,
            row_bounds: [0., 64., 640., 64.],
            clip_bounds: [0., 0., 640., 640.],
            viewport_bounds: [0., 0., 1200., 850.],
            window_active: true,
            window_visible: true,
        }
    }
    pub(crate) fn complete(s: &WorkMeasurementState) -> WorkActionEvidence {
        match s.poll_evidence().unwrap() {
            WorkObservation::Complete(v) => v,
            _ => panic!("actual matched evidence still pending"),
        }
    }
    fn query_done(s: &mut WorkMeasurementState, cycle: u8, scope: u64, epoch: u64) {
        let a = action(cycle, 0);
        assert_eq!(
            s.begin_action(&a, 2, scope - 1, epoch - 1).unwrap(),
            WorkDirective::ObserveQueryInput
        );
        let req = s.input_request().expect("actual query arm binding");
        assert_eq!(req.view, view());
        assert_eq!(req.baseline_revision, 2);
        let mut event = input(cycle, scope);
        event.input_serial = req.input_serial;
        s.observe_input(event).unwrap();
        let start = target(cycle) / 100 * 100;
        let rows = (start..start + 100).rev().map(row).collect();
        s.observe_applied_page(page(
            100 + u64::from(cycle),
            scope,
            &query(cycle),
            rows,
            None,
        ))
        .unwrap();
        assert_eq!(s.poll_evidence().unwrap(), WorkObservation::Pending);
        s.observe_row_prepaint(layout(&a, scope, start + 99, epoch))
            .unwrap();
        assert_eq!(complete(s).action_id, a.id);
    }
    #[test]
    fn fixed_work_actions_use_actual_task1_definitions_and_six_recipe_targets() {
        let p = plan();
        let values = p
            .actions()
            .iter()
            .filter_map(|a| {
                if let MeasurementOperation::LibraryScroll(i) = &a.operation {
                    Some(*i)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(values, [0, 160, 320, 480, 640, 999]);
        assert_eq!(p.phase_source(), PhaseSource::PreparedLocal);
    }
    #[test]
    fn complete_inventory_requires_real_page_facts_not_preparation_count_alone() {
        let mut s = fresh();
        assert!(!s.inventory_ready());
        s.observe_inventory_page(page(1, 1, "", (0..100).map(row).collect(), None))
            .unwrap();
        assert!(!s.inventory_ready());
    }
    #[test]
    fn inventory_accepts_exact1000_summary_projection_with_no_duplicate_document_cache() {
        assert!(ready().inventory_ready());
    }
    #[test]
    fn inventory_caps100_pages_and_rejects_empty_or_repeated_cursor() {
        let mut s = fresh();
        for n in 0..100 {
            s.observe_inventory_page(page(
                n + 1,
                1,
                "",
                vec![row(n as usize)],
                Some(format!("c-{n}")),
            ))
            .unwrap();
        }
        assert!(s
            .observe_inventory_page(page(101, 1, "", vec![row(100)], Some("c-101".into())))
            .is_err());
        let mut s = fresh();
        assert!(s
            .observe_inventory_page(page(1, 1, "", vec![], Some("c".into())))
            .is_err());
        let mut s = fresh();
        s.observe_inventory_page(page(1, 1, "", vec![row(0)], Some("c".into())))
            .unwrap();
        assert!(s
            .observe_inventory_page(page(2, 1, "", vec![row(1)], Some("c".into())))
            .is_err());
    }
    #[test]
    fn wrong_preparation_plan_or_corpus_count_refuses_before_consumer_admission() {
        let p = plan();
        let mut b = preparation(&p);
        b.plan_sha256 = "f".repeat(64);
        assert!(WorkMeasurementState::new(&p, b, view()).is_err());
        let mut b = preparation(&p);
        b.count = 999;
        assert!(WorkMeasurementState::new(&p, b, view()).is_err());
    }
    #[test]
    fn activity_requires_a_later_visible_paint_of_the_same_completed_target() {
        let mut s = ready();
        query_done(&mut s, 0, 11, 2);
        let completed = complete(&s);
        assert!(s.activity_paint(&view(), "native-work-library").is_none());
        let mut later = layout(&action(0, 0), 11, 99, completed.layout_epoch + 1);
        later.window_visible = false;
        s.observe_row_prepaint(later.clone()).unwrap();
        assert!(s.activity_paint(&view(), "native-work-library").is_none());
        later.window_visible = true;
        later.item_id = id(98);
        s.observe_row_prepaint(later.clone()).unwrap();
        assert!(s.activity_paint(&view(), "native-work-library").is_none());
        later.item_id = id(99);
        s.observe_row_prepaint(later.clone()).unwrap();
        assert_eq!(s.activity_paint(&view(), "native-work-library"), Some(later.layout_epoch));
        assert!(s.activity_paint(&view(), "another-source").is_none());
        s.deactivate();
        assert!(s.activity_paint(&view(), "native-work-library").is_none());
    }
    #[test]
    fn query_needs_new_handler_exact_text_and_later_current_layout() {
        let mut s = ready();
        query_done(&mut s, 0, 11, 2);
        let e = complete(&s);
        assert_eq!(e.view, view());
        assert_eq!(e.revision, 2);
        assert_eq!(e.content_sha256, Some(digest(query(0))));
    }
    #[test]
    fn hydration_focus_loss_and_old_view_cannot_count_as_query_input() {
        for mode in 0..4 {
            let mut s = ready();
            s.begin_action(&action(0, 0), 2, 10, 1).unwrap();
            let mut e = input(0, 11);
            e.input_serial = s.input_request().unwrap().input_serial;
            match mode {
                0 => e.handler_observed = false,
                1 => e.focused = false,
                2 => e.view.epoch += 1,
                _ => e.text = "prior query".into(),
            };
            assert!(s.observe_input(e).is_err());
        }
    }
    #[test]
    fn measurement_only_row0_and_clipped_layout_never_complete_query() {
        for pass in [WorkLayoutPass::MeasureOnly, WorkLayoutPass::RowPrepaint] {
            let mut s = ready();
            let a = action(0, 0);
            s.begin_action(&a, 2, 10, 1).unwrap();
            let mut e = input(0, 11);
            e.input_serial = s.input_request().unwrap().input_serial;
            s.observe_input(e).unwrap();
            s.observe_applied_page(page(100, 11, &query(0), (0..100).map(row).collect(), None))
                .unwrap();
            let mut l = layout(&a, 11, 0, 2);
            l.pass = pass;
            if pass == WorkLayoutPass::RowPrepaint {
                l.clip_bounds = [900., 900., 10., 10.];
            }
            s.observe_row_prepaint(l).unwrap();
            assert_eq!(s.poll_evidence().unwrap(), WorkObservation::Pending);
        }
    }
    #[test]
    fn scroll_uses_actual_returned_index_instead_of_logical_index() {
        let mut s = ready();
        query_done(&mut s, 0, 11, 2);
        assert_eq!(
            s.begin_action(&action(0, 1), 2, 11, 2).unwrap(),
            WorkDirective::ScrollToCurrentIndex(99)
        );
        assert_eq!(s.poll_evidence().unwrap(), WorkObservation::Pending);
        s.observe_row_prepaint(layout(&action(0, 1), 11, 0, 3))
            .unwrap();
        assert_eq!(complete(&s).target_id, Some(id(0)));
    }
    #[test]
    fn stale_query_scope_source_revision_and_hidden_row_cannot_complete_scroll() {
        for mode in 0..4 {
            let mut s = ready();
            query_done(&mut s, 0, 11, 2);
            s.begin_action(&action(0, 1), 2, 11, 2).unwrap();
            let mut l = layout(&action(0, 1), 11, 0, 3);
            match mode {
                0 => l.query_scope = 10,
                1 => l.revision = 1,
                2 => l.window_visible = false,
                _ => l.row_bounds[2] = f32::NAN,
            };
            let _ = s.observe_row_prepaint(l);
            assert!(
                s.poll_evidence().is_err()
                    || s.poll_evidence().unwrap() == WorkObservation::Pending
            );
        }
    }
    #[test]
    fn select_needs_exact_mutation_ticket_and_post_receipt_layout() {
        let mut s = ready();
        query_done(&mut s, 0, 11, 2);
        s.begin_action(&action(0, 1), 2, 11, 2).unwrap();
        s.observe_row_prepaint(layout(&action(0, 1), 11, 0, 3))
            .unwrap();
        let a = action(0, 2);
        assert_eq!(
            s.begin_action(&a, 2, 11, 3).unwrap(),
            WorkDirective::SelectCurrentId(id(0))
        );
        s.track_selection_ticket(ticket(900)).unwrap();
        assert_eq!(s.poll_evidence().unwrap(), WorkObservation::Pending);
        s.observe_selection(WorkSelectionEvidence {
            ticket: ticket(900),
            action_id: a.id.clone(),
            view: view(),
            source_id: "native-work-library".into(),
            query_scope: 11,
            selected_item_id: id(0),
        })
        .unwrap();
        assert_eq!(s.poll_evidence().unwrap(), WorkObservation::Pending);
        s.observe_applied_page(page(
            901,
            12,
            &query(0),
            (0..100).rev().map(row).collect(),
            None,
        ))
        .unwrap();
        s.observe_row_prepaint(layout(&a, 12, 0, 4)).unwrap();
        assert_eq!(complete(&s).selected_item_id, Some(id(0)));
    }
    #[test]
    fn old_completed_action_and_deactivated_view_do_not_restart_a_cycle() {
        let mut s = ready();
        query_done(&mut s, 0, 11, 2);
        assert!(s.begin_action(&action(0, 0), 2, 11, 2).is_err());
        let mut s = ready();
        s.deactivate();
        assert!(s.begin_action(&action(0, 0), 2, 11, 2).is_err());
    }
    #[test]
    fn all_six_recurring_work_cycles_keep_the_same_view_and_follow_canonical_ids() {
        let mut s = ready();
        for cycle in [0u8, 2, 4, 6, 8, 10] {
            let scope = 11 + u64::from(cycle) * 2;
            let epoch = 2 + u64::from(cycle) * 3;
            query_done(&mut s, cycle, scope, epoch);
            let scroll = action(cycle, 1);
            let index = (target(cycle) / 100 * 100 + 99) - target(cycle);
            assert_eq!(
                s.begin_action(&scroll, 2, scope, epoch).unwrap(),
                WorkDirective::ScrollToCurrentIndex(index)
            );
            s.observe_row_prepaint(layout(&scroll, scope, target(cycle), epoch + 1))
                .unwrap();
            assert_eq!(complete(&s).action_id, scroll.id);
            let select = action(cycle, 2);
            assert_eq!(
                s.begin_action(&select, 2, scope, epoch + 1).unwrap(),
                WorkDirective::SelectCurrentId(id(target(cycle)))
            );
            assert_eq!(s.selection_reveal_index(scope, 2, Some(&id(target(cycle)))), None);
            let t = ticket(900 + u64::from(cycle));
            s.track_selection_ticket(t.clone()).unwrap();
            s.observe_selection(WorkSelectionEvidence {
                ticket: t,
                action_id: select.id.clone(),
                view: view(),
                source_id: "native-work-library".into(),
                query_scope: scope,
                selected_item_id: id(target(cycle)),
            })
            .unwrap();
            assert_eq!(s.poll_evidence().unwrap(), WorkObservation::Pending);
            assert_eq!(s.selection_reveal_index(scope, 2, Some(&id(target(cycle)))), None);
            let start = target(cycle) / 100 * 100;
            s.observe_applied_page(page(
                1000 + u64::from(cycle),
                scope + 1,
                &query(cycle),
                (start..start + 100).map(row).collect(),
                None,
            ))
            .unwrap();
            assert_eq!(s.selection_reveal_index(scope + 1, 2, Some(&id(target(cycle)))), Some(target(cycle) - start));
            assert_eq!(s.selection_reveal_index(scope, 2, Some(&id(target(cycle)))), None);
            assert_eq!(s.selection_reveal_index(scope + 1, 3, Some(&id(target(cycle)))), None);
            assert_eq!(s.selection_reveal_index(scope + 1, 2, None), None);
            assert_eq!(s.poll_evidence().unwrap(), WorkObservation::Pending, "revealing an index is not a visible row receipt");
            s.observe_row_prepaint(layout(&select, scope + 1, target(cycle), epoch + 2))
                .unwrap();
            assert_eq!(s.selection_reveal_index(scope + 1, 2, Some(&id(target(cycle)))), None);
            let done = complete(&s);
            assert_eq!(done.action_id, select.id);
            assert_eq!(done.view, view());
            assert_eq!(done.selected_item_id, Some(id(target(cycle))));
        }
    }
    #[test]
    fn retained_consumer_reveals_only_after_completed_selection_and_keeps_next_action() {
        let mut s = ready();
        let mut current = view();
        let mut last_input = 0;
        let mut old_layout: Option<WorkRowLayoutEvidence> = None;
        let mut old_page: Option<WorkPageEvidence> = None;
        for cycle in [0u8, 2, 4, 6, 8, 10] {
            let scope = 11 + u64::from(cycle) * 2;
            let epoch = 2 + u64::from(cycle) * 3;
            let a = action(cycle, 0);
            if cycle > 0 {
                assert!(
                    s.begin_action(&a, 1, scope - 1, epoch - 1).is_err(),
                    "source revision floor survives reveal"
                );
            }
            s.begin_action(&a, 2, scope - 1, epoch - 1).unwrap();
            let req = s.input_request().unwrap();
            if cycle > 0 {
                s.observe_row_prepaint(old_layout.clone().unwrap()).unwrap();
                assert!(s.observe_applied_page(old_page.clone().unwrap()).is_err());
                assert_eq!(s.poll_evidence().unwrap(), WorkObservation::Pending);
                let mut stale = input(cycle, scope);
                stale.view.epoch = current.epoch - 2;
                stale.input_serial = req.input_serial;
                assert!(s.observe_input(stale).is_err());
                assert_eq!(s.poll_evidence().unwrap(), WorkObservation::Pending);
            }
            assert_eq!(req.view, current);
            assert!(req.input_serial > last_input);
            last_input = req.input_serial;
            let mut event = input(cycle, scope);
            event.view = current.clone();
            event.input_serial = req.input_serial;
            s.observe_input(event).unwrap();
            let start = target(cycle) / 100 * 100;
            s.observe_applied_page(page(
                100 + u64::from(cycle),
                scope,
                &query(cycle),
                (start..start + 100).rev().map(row).collect(),
                None,
            ))
            .unwrap();
            let mut l = layout(&a, scope, start + 99, epoch);
            l.view = current.clone();
            s.observe_row_prepaint(l).unwrap();
            assert_eq!(complete(&s).action_id, a.id);
            let scroll = action(cycle, 1);
            assert_eq!(
                s.begin_action(&scroll, 2, scope, epoch).unwrap(),
                WorkDirective::ScrollToCurrentIndex(start + 99 - target(cycle))
            );
            let mut l = layout(&scroll, scope, target(cycle), epoch + 1);
            l.view = current.clone();
            s.observe_row_prepaint(l).unwrap();
            assert_eq!(complete(&s).action_id, scroll.id);
            let select = action(cycle, 2);
            assert_eq!(
                s.begin_action(&select, 2, scope, epoch + 1).unwrap(),
                WorkDirective::SelectCurrentId(id(target(cycle)))
            );
            let t = ticket(900 + u64::from(cycle));
            s.track_selection_ticket(t.clone()).unwrap();
            s.observe_selection(WorkSelectionEvidence {
                ticket: t,
                action_id: select.id.clone(),
                view: current.clone(),
                source_id: "native-work-library".into(),
                query_scope: scope,
                selected_item_id: id(target(cycle)),
            })
            .unwrap();
            let selected_page = page(
                1000 + u64::from(cycle),
                scope + 1,
                &query(cycle),
                (start..start + 100).rev().map(row).collect(),
                None,
            );
            s.observe_applied_page(selected_page.clone()).unwrap();
            old_page = Some(selected_page);
            let mut l = layout(&select, scope + 1, target(cycle), epoch + 2);
            l.view = current.clone();
            s.observe_row_prepaint(l.clone()).unwrap();
            old_layout = Some(l);
            let done = complete(&s);
            assert_eq!(done.action_id, select.id);
            assert_eq!(done.view, current);
            assert_eq!(done.selected_item_id, Some(id(target(cycle))));
            {
                s.deactivate();
                current.epoch += 2;
                s.reveal(current.clone(), 2)
                    .expect("same completed retained consumer must reveal");
                assert!(s.inventory_ready());
                assert_eq!(s.poll_evidence().unwrap(), WorkObservation::Pending);
                assert!(s.begin_action(&select, 2, scope + 1, epoch + 2).is_err());
            }
        }
    }
    #[test]
    fn reveal_refuses_identity_epoch_error_and_pending_actions() {
        for mode in 0..4 {
            let mut s = ready();
            let mut v = view();
            match mode {
                0 => {}
                1 => {
                    s.deactivate();
                }
                2 => {
                    s.deactivate();
                    v.epoch -= 1;
                }
                _ => {
                    s.deactivate();
                    v.id = "other".into();
                    v.epoch += 1;
                }
            }
            assert!(s.reveal(v, 2).is_err());
        }
        let mut s = ready();
        s.fail("prior unknown");
        s.deactivate();
        let mut v = view();
        v.epoch += 1;
        assert!(s.reveal(v, 2).is_err());
        for pending in 0..3 {
            let mut s = ready();
            if pending == 0 {
                s.begin_action(&action(0, 0), 2, 10, 1).unwrap();
            } else {
                query_done(&mut s, 0, 11, 2);
                s.begin_action(&action(0, 1), 2, 11, 2).unwrap();
                if pending == 2 {
                    s.observe_row_prepaint(layout(&action(0, 1), 11, 0, 3))
                        .unwrap();
                    s.begin_action(&action(0, 2), 2, 11, 3).unwrap();
                    s.track_selection_ticket(ticket(900)).unwrap();
                }
            }
            s.deactivate();
            let mut v = view();
            v.epoch += 1;
            assert!(s.reveal(v, 2).is_err());
        }
    }
    #[test]
    fn selection_cannot_use_a_foreign_ticket_or_optimistic_wrong_item() {
        for wrong_ticket in [true, false] {
            let mut s = ready();
            query_done(&mut s, 0, 11, 2);
            let scroll = action(0, 1);
            s.begin_action(&scroll, 2, 11, 2).unwrap();
            s.observe_row_prepaint(layout(&scroll, 11, 0, 3)).unwrap();
            let a = action(0, 2);
            s.begin_action(&a, 2, 11, 3).unwrap();
            s.track_selection_ticket(ticket(900)).unwrap();
            let result = s.observe_selection(WorkSelectionEvidence {
                ticket: ticket(if wrong_ticket { 899 } else { 900 }),
                action_id: a.id,
                view: view(),
                source_id: "native-work-library".into(),
                query_scope: 11,
                selected_item_id: id(if wrong_ticket { 0 } else { 1 }),
            });
            assert!(result.is_err());
            assert!(
                s.poll_evidence().is_err()
                    || s.poll_evidence().unwrap() == WorkObservation::Pending
            );
        }
    }
    #[test]
    fn inventory_rejects_duplicate_identity_revision_drift_and_wrong_summary_digest() {
        let mut s = fresh();
        s.observe_inventory_page(page(1, 1, "", vec![row(0)], Some("c1".into())))
            .unwrap();
        assert!(s
            .observe_inventory_page(page(2, 1, "", vec![row(0)], None))
            .is_err());
        let mut s = fresh();
        s.observe_inventory_page(page(1, 1, "", vec![row(0)], Some("c1".into())))
            .unwrap();
        let mut next = page(2, 1, "", vec![row(1)], None);
        next.revision = 3;
        assert!(s.observe_inventory_page(next).is_err());
        let mut s = fresh();
        for n in 0..9 {
            s.observe_inventory_page(page(
                n + 1,
                1,
                "",
                (n as usize * 100..(n as usize + 1) * 100)
                    .map(row)
                    .collect(),
                Some(format!("c{n}")),
            ))
            .unwrap();
        }
        let mut last = (900..1000).map(row).collect::<Vec<_>>();
        last[0].title = "wrong actual summary".into();
        assert!(s
            .observe_inventory_page(page(10, 1, "", last, None))
            .is_err());
    }
    #[test]
    fn stale_page_or_old_source_layout_cannot_complete_the_current_query() {
        for wrong_scope in [true, false] {
            let mut s = ready();
            let a = action(0, 0);
            s.begin_action(&a, 2, 10, 1).unwrap();
            let mut i = input(0, 11);
            i.input_serial = s.input_request().unwrap().input_serial;
            s.observe_input(i).unwrap();
            let current_query = query(0);
            let p = page(
                100,
                if wrong_scope { 10 } else { 11 },
                if wrong_scope {
                    &current_query
                } else {
                    "previous query"
                },
                (0..100).map(row).collect(),
                None,
            );
            assert!(s.observe_applied_page(p).is_err());
            assert!(
                s.poll_evidence().is_err()
                    || s.poll_evidence().unwrap() == WorkObservation::Pending
            );
        }
        let mut s = ready();
        query_done(&mut s, 0, 11, 2);
        let a = action(0, 1);
        s.begin_action(&a, 2, 11, 2).unwrap();
        let mut l = layout(&a, 11, 0, 3);
        l.source_id = "different-work-source".into();
        let _ = s.observe_row_prepaint(l);
        assert!(
            s.poll_evidence().is_err() || s.poll_evidence().unwrap() == WorkObservation::Pending
        );
    }
    #[test]
    fn existing_model_selection_is_optimistic_and_mailbox_receipt_is_separate() {
        let mut m = WorkLibraryModel::new("g");
        let t = m.refresh("", None, WorkSort::Title);
        m.accept_page(
            &t,
            serde_json::from_value(
                json!({"revision":"2","items":projection(&[row(0)]),"nextCursor":null}),
            )
            .unwrap(),
        )
        .unwrap();
        let request = m.select(&id(0)).unwrap();
        assert_eq!(m.selected, Some(id(0)));
        let (h, e) = work_service::channel("g".into());
        let admitted = h.try_request(request).unwrap();
        let command = e.try_recv().unwrap();
        assert_eq!(command.ticket, admitted);
        assert!(h.poll().is_empty());
        e.complete(admitted, Ok(json!({"selectedItemId":id(0)})))
            .unwrap();
        assert_eq!(h.poll().len(), 1);
    }
    #[test]
    fn existing_model_current_ticket_rejects_a_prior_page_after_refresh() {
        let mut m = WorkLibraryModel::new("g");
        let old = m.refresh("", None, WorkSort::Title);
        let current = m.refresh("", None, WorkSort::Title);
        assert!(m
            .accept_page(
                &old,
                serde_json::from_value(
                    json!({"revision":"2","items":projection(&[row(0)]),"nextCursor":null})
                )
                .unwrap()
            )
            .is_err());
        assert!(m.items.is_empty());
        m.accept_page(
            &current,
            serde_json::from_value(
                json!({"revision":"3","items":projection(&[row(1)]),"nextCursor":null}),
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(m.items[0].id, id(1));
        assert_eq!(serde_json::to_value(m.revision).unwrap(), json!("3"));
    }
    #[test]
    fn existing_panel_select_only_dispatch_never_calls_editor_navigation() {
        let (h, e) = work_service::channel("g".into());
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let c = calls.clone();
        let mut p = WorkPanel::new(h, move |_| c.set(c.get() + 1));
        let t = p.model.refresh("", None, WorkSort::Title);
        p.model
            .accept_page(
                &t,
                serde_json::from_value(
                    json!({"revision":"2","items":projection(&[row(0)]),"nextCursor":null}),
                )
                .unwrap(),
            )
            .unwrap();
        p.select(&id(0));
        let command = e.try_recv().unwrap();
        assert!(matches!(
            command.request,
            WorkRequest::ItemCommand(WorkItemCommand::Select { .. })
        ));
        assert_eq!(calls.get(), 0);
        e.complete(command.ticket, Ok(json!({"selectedItemId":id(0)})))
            .unwrap();
        p.poll();
        assert_eq!(calls.get(), 0);
    }
    #[test]
    fn panel_consumer_attach_and_fixed_query_wait_without_new_owner_or_navigation() {
        let p = plan();
        let (h, e) = work_service::channel("g".into());
        let mut panel = WorkPanel::new(h, |_| panic!("Task4 must not navigate/open editor"));
        panel
            .measurement_attach(&p, preparation(&p), view())
            .expect("Work panel measurement capability missing");
        assert!(
            e.try_recv().is_some(),
            "actual bounded inventory read must be submitted"
        );
        assert_eq!(
            panel.measurement_action(&action(0, 0)).unwrap(),
            WorkObservation::Pending
        );
    }
    #[gpui_kit::test]
    fn actual_row_prepaint_excludes_uniform_list_measurement_row0(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{prelude::*, *};
        use std::{cell::RefCell, rc::Rc};
        struct Harness {
            scroll: UniformListScrollHandle,
            probe: Rc<RefCell<Vec<String>>>,
        }
        impl Render for Harness {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                let probe = self.probe.clone();
                uniform_list("task4.layout", 1000, move |range, _, _| {
                    range
                        .map(|i| WorkPanel::measurement_test_row(id(i), probe.clone()))
                        .collect()
                })
                .track_scroll(&self.scroll)
                .h(px(128.))
                .w(px(640.))
            }
        }
        cx.update(gpui_kit::init);
        let probe = Rc::new(RefCell::new(vec![]));
        let p = probe.clone();
        let scroll = UniformListScrollHandle::new();
        scroll.scroll_to_item(999, ScrollStrategy::Top);
        let (_root, cx) = cx.add_window_view(move |window, cx| {
            let harness = cx.new(|_| Harness { scroll, probe: p });
            gpui_kit::component::Root::new(harness, window, cx)
        });
        cx.refresh().unwrap();
        cx.run_until_parked();
        let rows = probe.borrow();
        assert!(
            rows.contains(&id(999)),
            "actual target row must produce prepaint evidence"
        );
        assert!(
            !rows.contains(&id(0)),
            "measurement-only item0 must never be visibility evidence"
        );
    }
}
