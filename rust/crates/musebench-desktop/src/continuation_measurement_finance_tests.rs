//! Task5 tests-first source/typed-fact tests. No GUI, real source/protection or input proof.
use super::*;
use crate::continuation_measurement_contract::{MeasurementAction, MeasurementOperation};
use crate::continuation_measurement_ledger::{
    InputReceipt, Observation, PhaseOwner, ReceiptBinding, ViewIdentity,
};
use crate::finance_service::{channel, FinanceOperation, FinanceTicket};
use sha2::{Digest, Sha256};
fn binding() -> ReceiptBinding {
    ReceiptBinding {
        session_id: "synthetic-test-session".into(),
        target: "native".into(),
        plan_sha256: "a".repeat(64),
        owner: PhaseOwner {
            id: "root-owner".into(),
            generation: "g".into(),
            phase_id: "phase".into(),
        },
    }
}
fn view() -> ViewIdentity {
    ViewIdentity {
        id: "finance-view".into(),
        epoch: 1,
    }
}
fn scope(query: &str, revision: u64) -> FinanceScope {
    FinanceScope {
        generation: "g".into(),
        view: view(),
        source_id: "finance-source".into(),
        revision,
        summary_ticket: ticket(900),
        month: "2026-11".into(),
        currency: "USD".into(),
        query: query.into(),
        protected_storage: true,
        sample: false,
        unknown: false,
    }
}
fn summary_value(revision: u64, budget: Option<i64>) -> Value {
    json!({"revision":revision,"currencyDigits":2,"protectedStorage":true,"sample":false,"error":null,"budgets":budget.map(|v|json!({"USD:Measurement":v})).unwrap_or_else(||json!({})),"summary":{"month":"2026-11","currency":"USD","transactionCount":25000,"spending":3075000,"categories":[{"category":"Measurement","amountMinor":3075000,"budgetMinor":budget}],"omitted":{"categories":0,"recurring":0,"possibleDuplicates":0}}})
}
fn source() -> FinanceSourceBinding {
    FinanceSourceBinding {
        source_id: "finance-source".into(),
        preparation_sha256: "b".repeat(64),
        recipe_sha256: "c".repeat(64),
        baseline_revision: 1,
        summary: summary_value(1, None)["summary"].clone(),
        targets: [1u8, 3, 5, 7, 9, 11]
            .into_iter()
            .map(|cycle| FinanceTarget {
                cycle,
                query: format!("Synthetic transaction {cycle}"),
                logical_index: u16::from(cycle) * 1000,
                target_id: format!("row-target-{cycle}"),
                merchant: format!(
                    "Synthetic transaction {cycle} row {:05}",
                    u16::from(cycle) * 1000
                ),
                total: if cycle == 1 { 11000 } else { 1000 },
            })
            .collect(),
    }
}
fn action(cycle: u8, offset: u16, operation: MeasurementOperation) -> MeasurementAction {
    let index = ((u16::from(cycle) - 1) / 2) * 7 + 3 + offset;
    MeasurementAction {
        index,
        id: format!("work-finance-active120-{}", index + 1),
        cycle,
        at_ms: u64::from(cycle) * 10000 + [0, 3000, 6000, 8000][usize::from(offset)],
        deadline_ms: (u64::from(cycle) + 1) * 10000,
        operation,
    }
}
fn query_action(cycle: u8) -> MeasurementAction {
    action(
        cycle,
        0,
        MeasurementOperation::FinanceQuery(format!("Synthetic transaction {cycle}")),
    )
}
fn machine() -> FinanceMeasurement {
    FinanceMeasurement::new(binding(), source(), view()).expect("new Task5 consumer is unavailable")
}
fn ticket(id: u64) -> FinanceTicket {
    FinanceTicket {
        generation: "g".into(),
        id,
    }
}
fn observation(sequence: u64) -> Observation {
    Observation {
        binding: binding(),
        observation_id: format!("synthetic-observation-{sequence}"),
        sequence,
        unknown: false,
        receipt_sha256: "d".repeat(64),
    }
}
fn input_for(
    request: &crate::continuation_measurement_ledger::InputRequest,
    text: &str,
) -> InputReceipt {
    InputReceipt {
        observation: observation(1),
        action_id: request.action_id.clone(),
        view: request.view.clone(),
        source_id: request.source_id.clone(),
        revision: request.baseline_revision,
        input_serial: request.input_serial,
        content_sha256: format!("{:x}", Sha256::digest(text.as_bytes())),
        layout_epoch: request.layout_epoch + 1,
        handler_observed: true,
        visible: true,
        focused: true,
        editable: true,
    }
}
fn begin_query(m: &mut FinanceMeasurement, cycle: u8) -> MeasurementAction {
    let a = query_action(cycle);
    let FinanceEffect::Input(request) = m.begin(&a, scope("", 1), a.at_ms).unwrap() else {
        panic!("query must arm real input")
    };
    let input = input_for(&request, &format!("Synthetic transaction {cycle}"));
    assert!(matches!(
        m.input(input, scope("", 1), a.at_ms + 1).unwrap(),
        FinanceEffect::Scope { .. }
    ));
    m.issued(ticket(1), FinanceRequestKind::Summary).unwrap();
    assert!(matches!(
        m.summary(
            ticket(1),
            &summary_value(1, None),
            scope(&format!("Synthetic transaction {cycle}"), 1),
            a.at_ms + 2
        )
        .unwrap(),
        FinanceEffect::AwaitRows
    ));
    a
}
fn row(id: &str, merchant: &str) -> Value {
    json!({"id":id,"date":"2026-11-06","merchant":merchant,"amountMinor":123,"currency":"USD","category":"Measurement","flow":"expense","pending":false})
}
fn page(revision: u64, total: usize, rows: Vec<Value>, next: Option<&str>) -> Value {
    json!({"revision":revision,"rows":rows,"total":total,"nextCursor":next})
}
fn layout(
    a: &MeasurementAction,
    revision: u64,
    epoch: u64,
    pane: FinancePane,
    source_ticket: u64,
) -> FinanceLayout {
    FinanceLayout {
        view: view(),
        action_id: a.id.clone(),
        source_id: "finance-source".into(),
        revision,
        epoch,
        pane,
        query: if pane == FinancePane::Transactions {
            format!("Synthetic transaction {}", a.cycle)
        } else {
            String::new()
        },
        source_ticket: ticket(source_ticket),
        target_id: None,
        merchant: None,
        local_index: None,
        visible: true,
        clipped: false,
        focused: true,
        bounds: [0., 0., 800., 300.],
    }
}
fn query_page(m: &mut FinanceMeasurement, cycle: u8) -> MeasurementAction {
    let a = begin_query(m, cycle);
    m.issued(ticket(2), FinanceRequestKind::Rows).unwrap();
    assert!(matches!(
        m.rows(
            ticket(2),
            &page(
                1,
                if cycle == 1 { 11000 } else { 1000 },
                vec![row(
                    "row-0001",
                    &format!("Synthetic transaction {cycle} row 00001")
                )],
                Some("opaque-a")
            ),
            scope(&format!("Synthetic transaction {cycle}"), 1),
            a.at_ms + 3
        )
        .unwrap(),
        FinanceEffect::Pending
    ));
    assert!(matches!(
        m.layout(layout(&a, 1, 5, FinancePane::Transactions, 2), a.at_ms + 4)
            .unwrap(),
        FinanceEffect::Complete(_)
    ));
    a
}

#[::core::prelude::v1::test]
fn ordinary_summary_already_issues_exactly_one_first_page_and_initial_budget_is_null() {
    let (h, e) = channel("g".into());
    let mut p = FinancePanel::new(h, "2026-11", || {});
    p.tab = FinanceTab::Transactions;
    p.refresh();
    let read = e.try_recv().unwrap();
    e.complete(read.ticket, Ok(summary_value(1, None))).unwrap();
    p.poll();
    let first = e
        .try_recv()
        .expect("ordinary Summary should issue first page");
    match first.operation {
        FinanceOperation::Request(FinanceRequest::Transactions(r)) => {
            assert_eq!(r.cursor, None);
            assert_eq!(r.page_size, Some(100));
            assert_eq!(r.revision, 1);
        }
        _ => panic!("wrong firstpage request"),
    };
    assert!(e.try_recv().is_none());
    assert!(p.snapshot["budgets"].as_object().unwrap().is_empty());
    assert!(p.snapshot["summary"]["categories"][0]["budgetMinor"].is_null());
}

#[::core::prelude::v1::test]
fn task5_query_uses_exact_input_then_waits_for_owned_summary_and_implicit_rows() {
    let mut m = machine();
    let a = begin_query(&mut m, 1);
    assert!(matches!(
        m.tick(a.at_ms + 3).unwrap(),
        FinanceEffect::Pending
    ));
    m.issued(ticket(2), FinanceRequestKind::Rows).unwrap();
    let f = m
        .rows(
            ticket(2),
            &page(
                1,
                11000,
                vec![row("row-0001", "Synthetic transaction 1 row 00001")],
                Some("opaque-a"),
            ),
            scope("Synthetic transaction 1", 1),
            a.at_ms + 4,
        )
        .unwrap();
    assert!(matches!(f, FinanceEffect::Pending));
    assert!(matches!(
        m.layout(layout(&a, 1, 5, FinancePane::Transactions, 2), a.at_ms + 5)
            .unwrap(),
        FinanceEffect::Complete(_)
    ));
}

#[::core::prelude::v1::test]
fn task5_scroll_walks_actual_opaque_cursor_to_target_local_index_not_logical_rank() {
    let mut m = machine();
    query_page(&mut m, 11);
    let a = action(11, 1, MeasurementOperation::FinanceScroll(11000));
    assert!(
        matches!(m.begin(&a,scope("Synthetic transaction 11",1),a.at_ms).unwrap(),FinanceEffect::NextPage{cursor,revision:1} if cursor=="opaque-a")
    );
    m.issued(ticket(3), FinanceRequestKind::Rows).unwrap();
    let rows = vec![
        row("row-1000", "Synthetic transaction 11 row 00002"),
        row("row-target-11", "Synthetic transaction 11 row 11000"),
    ];
    assert!(matches!(
        m.rows(
            ticket(3),
            &page(1, 1000, rows, Some("opaque-b")),
            scope("Synthetic transaction 11", 1),
            a.at_ms + 1
        )
        .unwrap(),
        FinanceEffect::Scroll { local_index: 1 }
    ));
    let mut l = layout(&a, 1, 6, FinancePane::Transactions, 3);
    l.target_id = Some("row-target-11".into());
    l.merchant = Some("Synthetic transaction 11 row 11000".into());
    l.local_index = Some(1);
    assert!(matches!(
        m.layout(l, a.at_ms + 2).unwrap(),
        FinanceEffect::Complete(_)
    ));
    assert!(m.retained_rows() <= 100);
}

#[::core::prelude::v1::test]
fn task5_query_totals_and_source_protection_are_exact() {
    for mode in ["total", "unprotected", "sample", "scope"] {
        let mut m = machine();
        let a = begin_query(&mut m, 1);
        m.issued(ticket(2), FinanceRequestKind::Rows).unwrap();
        let mut s = scope("Synthetic transaction 1", 1);
        if mode == "unprotected" {
            s.protected_storage = false;
        }
        if mode == "sample" {
            s.sample = true;
        }
        if mode == "scope" {
            s.currency = "JPY".into();
        }
        assert!(m
            .rows(
                ticket(2),
                &page(
                    1,
                    if mode == "total" { 1000 } else { 11000 },
                    vec![row("row-1", "Synthetic transaction 1 row 00001")],
                    Some("c")
                ),
                s,
                a.at_ms + 3
            )
            .is_err());
        assert!(m.tick(a.at_ms + 4).is_err());
    }
}

#[::core::prelude::v1::test]
fn task5_old_ticket_revision_and_empty_progress_do_not_complete() {
    for mode in ["ticket", "revision", "empty"] {
        let mut m = machine();
        let a = begin_query(&mut m, 3);
        m.issued(ticket(2), FinanceRequestKind::Rows).unwrap();
        let rows = if mode == "empty" {
            vec![]
        } else {
            vec![row("row-1", "Synthetic transaction 3 row 00001")]
        };
        assert!(m
            .rows(
                ticket(if mode == "ticket" { 99 } else { 2 }),
                &page(
                    if mode == "revision" { 2 } else { 1 },
                    1000,
                    rows,
                    Some("c")
                ),
                scope("Synthetic transaction 3", 1),
                a.at_ms + 3
            )
            .is_err());
    }
}

#[::core::prelude::v1::test]
fn task5_page_row_and_byte_limits_are_not_widened() {
    for too_big in [false, true] {
        let mut m = machine();
        let a = begin_query(&mut m, 3);
        m.issued(ticket(2), FinanceRequestKind::Rows).unwrap();
        let rows = if too_big {
            vec![row("row-1", &"x".repeat(128 * 1024))]
        } else {
            (0..101)
                .map(|i| row(&format!("row-{i:04}"), "Synthetic transaction 3 row 00001"))
                .collect()
        };
        assert!(m
            .rows(
                ticket(2),
                &page(1, 1000, rows, Some("c")),
                scope("Synthetic transaction 3", 1),
                a.at_ms + 3
            )
            .is_err());
    }
}

#[::core::prelude::v1::test]
fn task5_one_request_inflight_and_cursor_never_reused() {
    let mut m = machine();
    let a = begin_query(&mut m, 1);
    m.issued(ticket(2), FinanceRequestKind::Rows).unwrap();
    assert!(m.issued(ticket(3), FinanceRequestKind::Rows).is_err());
    assert!(m.tick(a.at_ms + 3).is_err());
    let mut m = machine();
    query_page(&mut m, 1);
    let a = action(1, 1, MeasurementOperation::FinanceScroll(1000));
    m.begin(&a, scope("Synthetic transaction 1", 1), a.at_ms)
        .unwrap();
    m.issued(ticket(3), FinanceRequestKind::Rows).unwrap();
    assert!(m
        .rows(
            ticket(3),
            &page(
                1,
                11000,
                vec![row("row-0002", "Synthetic transaction 1 row 00002")],
                Some("opaque-a")
            ),
            scope("Synthetic transaction 1", 1),
            a.at_ms + 1
        )
        .is_err());
}

#[::core::prelude::v1::test]
fn task5_date_desc_id_asc_order_is_checked_across_pages() {
    let mut m = machine();
    query_page(&mut m, 1);
    let a = action(1, 1, MeasurementOperation::FinanceScroll(1000));
    m.begin(&a, scope("Synthetic transaction 1", 1), a.at_ms)
        .unwrap();
    m.issued(ticket(3), FinanceRequestKind::Rows).unwrap();
    assert!(m
        .rows(
            ticket(3),
            &page(
                1,
                11000,
                vec![row("row-0000", "Synthetic transaction 1 row 00000")],
                Some("b")
            ),
            scope("Synthetic transaction 1", 1),
            a.at_ms + 1
        )
        .is_err());
}

#[::core::prelude::v1::test]
fn task5_missing_target_fails_at_actual_cursor_exhaustion() {
    let mut m = machine();
    query_page(&mut m, 3);
    let a = action(3, 1, MeasurementOperation::FinanceScroll(3000));
    m.begin(&a, scope("Synthetic transaction 3", 1), a.at_ms)
        .unwrap();
    m.issued(ticket(3), FinanceRequestKind::Rows).unwrap();
    assert!(m
        .rows(
            ticket(3),
            &page(
                1,
                1000,
                vec![row("row-0002", "Synthetic transaction 3 row 00002")],
                None
            ),
            scope("Synthetic transaction 3", 1),
            a.at_ms + 1
        )
        .is_err());
}

#[::core::prelude::v1::test]
fn task5_input_rejects_prior_serial_hydration_and_focus_loss() {
    for mode in [
        "serial", "action", "text", "hidden", "focus", "editable", "view", "handler",
    ] {
        let mut m = machine();
        let a = query_action(1);
        let FinanceEffect::Input(r) = m.begin(&a, scope("", 1), a.at_ms).unwrap() else {
            panic!()
        };
        let mut i = input_for(&r, "Synthetic transaction 1");
        match mode {
            "serial" => i.input_serial += 1,
            "action" => i.action_id = "prior".into(),
            "text" => i.content_sha256 = "e".repeat(64),
            "hidden" => i.visible = false,
            "focus" => i.focused = false,
            "editable" => i.editable = false,
            "view" => i.view.epoch += 1,
            _ => i.handler_observed = false,
        }
        assert!(m.input(i, scope("", 1), a.at_ms + 1).is_err());
    }
}

#[::core::prelude::v1::test]
fn task5_query_layout_cannot_use_hidden_overscan_old_ticket_or_old_epoch() {
    for mode in ["hidden", "clipped", "epoch", "ticket", "tab"] {
        let mut m = machine();
        let a = begin_query(&mut m, 1);
        m.issued(ticket(2), FinanceRequestKind::Rows).unwrap();
        m.rows(
            ticket(2),
            &page(
                1,
                11000,
                vec![row("row-0001", "Synthetic transaction 1 row 00001")],
                Some("c"),
            ),
            scope("Synthetic transaction 1", 1),
            a.at_ms + 3,
        )
        .unwrap();
        let mut l = layout(&a, 1, 5, FinancePane::Transactions, 2);
        match mode {
            "hidden" => l.visible = false,
            "clipped" => l.clipped = true,
            "epoch" => l.epoch = 0,
            "ticket" => l.source_ticket = ticket(99),
            _ => l.pane = FinancePane::Overview,
        }
        assert!(!matches!(
            m.layout(l, a.at_ms + 4),
            Ok(FinanceEffect::Complete(_))
        ));
    }
}

#[::core::prelude::v1::test]
fn task5_deadline_and_unknown_are_sticky_and_cannot_replay() {
    let mut m = machine();
    let a = begin_query(&mut m, 1);
    assert!(m.tick(a.deadline_ms + 1).is_err());
    assert!(m.begin(&a, scope("", 1), a.at_ms).is_err());
    let mut m = machine();
    begin_query(&mut m, 1);
    m.fail("source invalidated");
    assert!(m.tick(10003).is_err());
}

#[::core::prelude::v1::test]
fn task5_budget_needs_actual_newer_mutation_ticket_then_matching_summary() {
    let mut m = machine();
    let a = action(1, 2, MeasurementOperation::FinanceBudget(250000));
    assert!(matches!(
        m.begin(&a, scope("", 1), a.at_ms).unwrap(),
        FinanceEffect::Budget {
            revision: 1,
            amount_minor: 250000
        }
    ));
    m.issued(ticket(7), FinanceRequestKind::Budget).unwrap();
    let result = json!({"revision":2,"protectedStorage":true,"error":null,"budgets":{"USD:Measurement":250000}});
    assert!(matches!(
        m.mutation(ticket(7), &result, scope("", 1), a.at_ms + 1)
            .unwrap(),
        FinanceEffect::AwaitSummary
    ));
    m.issued(ticket(8), FinanceRequestKind::Summary).unwrap();
    assert!(matches!(
        m.summary(
            ticket(8),
            &summary_value(2, Some(250000)),
            scope("", 2),
            a.at_ms + 2
        )
        .unwrap(),
        FinanceEffect::Pending
    ));
    assert!(matches!(
        m.layout(layout(&a, 2, 4, FinancePane::Budgets, 8), a.at_ms + 3)
            .unwrap(),
        FinanceEffect::Complete(_)
    ));
}

#[::core::prelude::v1::test]
fn task5_equal_revision_or_prior_budget_receipt_cannot_pass() {
    for mode in ["revision", "ticket", "amount", "protected"] {
        let mut m = machine();
        let a = action(1, 2, MeasurementOperation::FinanceBudget(250000));
        m.begin(&a, scope("", 1), a.at_ms).unwrap();
        m.issued(ticket(7), FinanceRequestKind::Budget).unwrap();
        let v = json!({"revision":if mode=="revision"{1}else{2},"protectedStorage":mode!="protected","error":null,"budgets":{"USD:Measurement":if mode=="amount"{260000}else{250000}}});
        assert!(m
            .mutation(
                ticket(if mode == "ticket" { 6 } else { 7 }),
                &v,
                scope("", 1),
                a.at_ms + 1
            )
            .is_err());
    }
}

#[::core::prelude::v1::test]
fn task5_summary_needs_actual_source_scope_and_later_overview_layout() {
    let mut m = machine();
    let a = action(1, 3, MeasurementOperation::FinanceSummary);
    assert!(matches!(
        m.begin(&a, scope("", 1), a.at_ms).unwrap(),
        FinanceEffect::Overview
    ));
    assert!(!matches!(
        m.tick(a.at_ms + 1),
        Ok(FinanceEffect::Complete(_))
    ));
}

#[::core::prelude::v1::test]
fn task5_panel_budget_keeps_real_mutation_ticket_and_does_not_duplicate_refresh() {
    let (h, e) = channel("g".into());
    let mut p = FinancePanel::new(h, "2026-11", || {});
    p.accept(Purpose::Summary, summary_value(1, None));
    p.measurement_v3_attach(binding(), source(), view())
        .unwrap();
    let a = action(1, 2, MeasurementOperation::FinanceBudget(250000));
    p.measurement_v3_start(&a, a.at_ms).unwrap();
    let mutation = e.try_recv().expect("actual budget request absent");
    match &mutation.operation {
        FinanceOperation::Request(FinanceRequest::Command(CommandRequest {
            revision: 1,
            command:
                FinanceCommand::Budget {
                    currency,
                    category,
                    amount_minor: 250000,
                },
        })) => {
            assert_eq!(currency, "USD");
            assert_eq!(category, "Measurement");
        }
        _ => panic!("wrong actual budget"),
    };
    assert!(e.try_recv().is_none());
    e.complete(mutation.ticket,Ok(json!({"revision":2,"protectedStorage":true,"error":null,"budgets":{"USD:Measurement":250000}}))).unwrap();
    p.measurement_v3_advance(a.at_ms + 1).unwrap();
    let refresh = e.try_recv().expect("ordinary mutation refresh absent");
    assert!(matches!(
        refresh.operation,
        FinanceOperation::Request(FinanceRequest::Summary(_))
    ));
    assert!(e.try_recv().is_none());
}

#[::core::prelude::v1::test]
fn task5_panel_query_observes_one_final_value_implicit_firstpage() {
    let (h, e) = channel("g".into());
    let mut p = FinancePanel::new(h, "2026-11", || {});
    p.accept(Purpose::Summary, summary_value(1, None));
    p.measurement_v3_attach(binding(), source(), view())
        .unwrap();
    let a = query_action(1);
    let FinanceEffect::Input(r) = p.measurement_v3_start(&a, a.at_ms).unwrap() else {
        panic!()
    };
    p.measurement_v3_input(input_for(&r, "Synthetic transaction 1"), a.at_ms + 1)
        .unwrap();
    let summary = e.try_recv().expect("actual scope summary absent");
    assert!(e.try_recv().is_none());
    e.complete(summary.ticket, Ok(summary_value(1, None)))
        .unwrap();
    p.measurement_v3_advance(a.at_ms + 2).unwrap();
    let rows = e.try_recv().expect("implicit actual rows absent");
    match rows.operation {
        FinanceOperation::Request(FinanceRequest::Transactions(r)) => {
            assert_eq!(r.query.as_deref(), Some("Synthetic transaction 1"));
            assert_eq!(r.cursor, None);
            assert_eq!(r.page_size, Some(100));
        }
        _ => panic!(),
    };
    assert!(e.try_recv().is_none());
    assert!(p.tab == FinanceTab::Transactions);
}
#[::core::prelude::v1::test]
fn task5_query_three_stops_after_ten_pages_even_if_source_keeps_issuing_cursors() {
    let mut m = machine();
    query_page(&mut m, 3);
    let a = action(3, 1, MeasurementOperation::FinanceScroll(3000));
    m.begin(&a, scope("Synthetic transaction 3", 1), a.at_ms)
        .unwrap();
    for index in 2..=10 {
        let t = ticket(index + 1);
        m.issued(t.clone(), FinanceRequestKind::Rows).unwrap();
        let f = m.rows(
            t,
            &page(
                1,
                1000,
                vec![row(
                    &format!("row-{index:04}"),
                    "Synthetic transaction 3 row 00001",
                )],
                Some(&format!("cursor-{index}")),
            ),
            scope("Synthetic transaction 3", 1),
            a.at_ms + index,
        );
        if index == 10 {
            assert!(f.is_err());
        } else {
            assert!(matches!(f.unwrap(), FinanceEffect::NextPage { .. }));
        }
    }
    assert!(m.tick(a.at_ms + 12).is_err());
}

#[::core::prelude::v1::test]
fn task5_all_six_budget_actions_require_distinct_ticket_new_revision_and_exact_amount() {
    let mut m = machine();
    let mut revision = 1;
    for cycle in [1u8, 3, 5, 7, 9, 11] {
        let amount = if cycle % 4 == 1 { 250000 } else { 260000 };
        let a = action(cycle, 2, MeasurementOperation::FinanceBudget(amount));
        assert!(
            matches!(m.begin(&a,scope("",revision),a.at_ms).unwrap(),FinanceEffect::Budget{revision:r,amount_minor:v} if r==revision&&v==amount)
        );
        let mutation = ticket(100 + u64::from(cycle) * 2);
        m.issued(mutation.clone(), FinanceRequestKind::Budget)
            .unwrap();
        let value = json!({"revision":revision+1,"protectedStorage":true,"error":null,"budgets":{"USD:Measurement":amount}});
        m.mutation(mutation, &value, scope("", revision), a.at_ms + 1)
            .unwrap();
        revision += 1;
        let summary = ticket(101 + u64::from(cycle) * 2);
        m.issued(summary.clone(), FinanceRequestKind::Summary)
            .unwrap();
        m.summary(
            summary.clone(),
            &summary_value(revision, Some(amount)),
            scope("", revision),
            a.at_ms + 2,
        )
        .unwrap();
        let mut l = layout(
            &a,
            revision,
            10 + u64::from(cycle),
            FinancePane::Budgets,
            summary.id,
        );
        l.query.clear();
        let FinanceEffect::Complete(receipt) = m.layout(l, a.at_ms + 3).unwrap() else {
            panic!("budget layout not complete")
        };
        assert_eq!(receipt.action_id, a.id);
        assert_eq!(receipt.revision, revision);
        assert_eq!(receipt.baseline_revision, revision - 1);
    }
}

#[::core::prelude::v1::test]
fn task5_summary_uses_current_prepared_totals_and_a_later_actual_overview_layout() {
    let mut m = machine();
    let a = action(1, 3, MeasurementOperation::FinanceSummary);
    m.begin(&a, scope("", 1), a.at_ms).unwrap();
    let l = layout(&a, 1, 2, FinancePane::Overview, 900);
    assert!(matches!(
        m.layout(l, a.at_ms + 1).unwrap(),
        FinanceEffect::Complete(_)
    ));
}

#[::core::prelude::v1::test]
fn task5_panel_deactivation_fences_pending_measurement_without_replaying_source() {
    let (h, e) = channel("g".into());
    let mut p = FinancePanel::new(h, "2026-11", || {});
    p.accept(Purpose::Summary, summary_value(1, None));
    p.measurement_v3_attach(binding(), source(), view())
        .unwrap();
    let a = action(1, 2, MeasurementOperation::FinanceBudget(250000));
    p.measurement_v3_start(&a, a.at_ms).unwrap();
    let first = e.try_recv().unwrap();
    p.deactivate();
    assert!(p.measurement_v3_start(&a, a.at_ms + 1).is_err());
    e.complete(first.ticket, Err(FinanceServiceError::Unknown))
        .unwrap();
    assert!(p.measurement_v3_advance(a.at_ms + 2).is_err());
    assert!(e.try_recv().is_none());
}
#[::core::prelude::v1::test]
fn task5_external_scope_change_drops_old_summary_without_relabeling_measurement() {
    let (h, e) = channel("g".into());
    let mut p = FinancePanel::new(h, "2026-11", || {});
    p.accept(Purpose::Summary, summary_value(1, None));
    p.measurement_v3_attach(binding(), source(), view())
        .unwrap();
    let a = query_action(1);
    let FinanceEffect::Input(r) = p.measurement_v3_start(&a, a.at_ms).unwrap() else {
        panic!()
    };
    p.measurement_v3_input(input_for(&r, "Synthetic transaction 1"), a.at_ms + 1)
        .unwrap();
    let old = e.try_recv().unwrap();
    p.set_scope("2026-11".into(), "USD".into(), "foreign-query".into(), None);
    let current = e.try_recv().unwrap();
    e.complete(old.ticket, Ok(summary_value(1, None))).unwrap();
    e.complete(current.ticket, Ok(summary_value(1, None)))
        .unwrap();
    p.poll();
    assert!(p.measurement_v3_advance(a.at_ms + 2).is_err());
    let rows = e
        .try_recv()
        .expect("ordinary current scope may load its firstpage");
    match rows.operation {
        FinanceOperation::Request(FinanceRequest::Transactions(r)) => {
            assert_eq!(r.query.as_deref(), Some("foreign-query"))
        }
        _ => panic!(),
    };
    assert!(e.try_recv().is_none());
    assert_eq!(p.query, "foreign-query");
}
// Additional integration guards discovered during final source review. The
// original root-run RED22 above is unchanged; these await root's first execution.
#[::core::prelude::v1::test]
fn task5_panel_ordinary_summary_rejection_cannot_qualify_measurement() {
    let (h, e) = channel("g".into());
    let mut p = FinancePanel::new(h, "2026-11", || {});
    p.accept(Purpose::Summary, summary_value(1, None));
    p.measurement_v3_attach(binding(), source(), view())
        .unwrap();
    let a = query_action(1);
    let FinanceEffect::Input(r) = p.measurement_v3_start(&a, a.at_ms).unwrap() else {
        panic!()
    };
    p.measurement_v3_input(input_for(&r, "Synthetic transaction 1"), a.at_ms + 1)
        .unwrap();
    let request = e.try_recv().unwrap();
    let mut invalid = summary_value(1, None);
    invalid["currencyDigits"] = json!(7);
    e.complete(request.ticket, Ok(invalid)).unwrap();
    assert!(p.measurement_v3_advance(a.at_ms + 2).is_err());
    assert!(p.revision.is_none());
    assert!(p.snapshot.is_null());
    assert!(e.try_recv().is_none());
    assert!(p.measurement.as_ref().unwrap().failed());
}
#[::core::prelude::v1::test]
fn task5_panel_ordinary_rows_revision_rejection_cannot_qualify_measurement() {
    let (h, e) = channel("g".into());
    let mut p = FinancePanel::new(h, "2026-11", || {});
    p.accept(Purpose::Summary, summary_value(1, None));
    p.measurement_v3_attach(binding(), source(), view())
        .unwrap();
    let a = query_action(1);
    let FinanceEffect::Input(r) = p.measurement_v3_start(&a, a.at_ms).unwrap() else {
        panic!()
    };
    p.measurement_v3_input(input_for(&r, "Synthetic transaction 1"), a.at_ms + 1)
        .unwrap();
    let request = e.try_recv().unwrap();
    e.complete(request.ticket, Ok(summary_value(1, None)))
        .unwrap();
    p.measurement_v3_advance(a.at_ms + 2).unwrap();
    let rows = e.try_recv().unwrap();
    e.complete(
        rows.ticket,
        Ok(page(
            2,
            11000,
            vec![row("row-0001", "Synthetic transaction 1 row 00001")],
            Some("opaque-a"),
        )),
    )
    .unwrap();
    assert!(p.measurement_v3_advance(a.at_ms + 3).is_err());
    assert!(p.rows.is_empty());
    assert_eq!(p.revision, Some(1));
    assert!(p.measurement.as_ref().unwrap().failed());
    assert!(e.try_recv().is_none());
}
#[::core::prelude::v1::test]
fn task5_actual_row_filter_waits_for_layout_stage_and_only_the_scroll_target() {
    let mut m = machine();
    assert!(!m.wants_layout());
    query_page(&mut m, 11);
    let a = action(11, 1, MeasurementOperation::FinanceScroll(11000));
    m.begin(&a, scope("Synthetic transaction 11", 1), a.at_ms)
        .unwrap();
    assert!(!m.wants_layout());
    m.issued(ticket(3), FinanceRequestKind::Rows).unwrap();
    m.rows(
        ticket(3),
        &page(
            1,
            1000,
            vec![
                row("row-1000", "Synthetic transaction 11 row 00002"),
                row("row-target-11", "Synthetic transaction 11 row 11000"),
            ],
            Some("opaque-b"),
        ),
        scope("Synthetic transaction 11", 1),
        a.at_ms + 1,
    )
    .unwrap();
    assert!(m.wants_layout());
    assert!(!m.admits_row_layout(0, "row-1000", "Synthetic transaction 11 row 00002"));
    assert!(m.admits_row_layout(1, "row-target-11", "Synthetic transaction 11 row 11000"));
}

// Reviewer F1: actual FinanceServiceEndpoint invalidation/completion events.
// These are headless actual Panel/service tests; synthetic Summary/layout facts
// below do not constitute native GUI or protected-store proof.
fn invalidation_budget_panel() -> (
    FinancePanel,
    crate::finance_service::FinanceServiceEndpoint,
    MeasurementAction,
    FinanceTicket,
) {
    let (h, e) = channel("g".into());
    let mut p = FinancePanel::new(h, "2026-11", || {});
    p.accept(Purpose::Summary, summary_value(1, None));
    p.measurement_v3_attach(binding(), source(), view())
        .unwrap();
    let a = action(1, 2, MeasurementOperation::FinanceBudget(250000));
    p.measurement_v3_start(&a, a.at_ms).unwrap();
    let request = e.try_recv().unwrap();
    assert!(e.try_recv().is_none());
    (p, e, a, request.ticket)
}
fn budget_result() -> Value {
    json!({"revision":2,"protectedStorage":true,"error":null,"budgets":{"USD:Measurement":250000}})
}
fn finish_panel_budget(
    p: &mut FinancePanel,
    e: &crate::finance_service::FinanceServiceEndpoint,
    a: &MeasurementAction,
) {
    let refresh = e.try_recv().expect("one ordinary Summary refresh");
    assert!(matches!(
        refresh.operation,
        FinanceOperation::Request(FinanceRequest::Summary(_))
    ));
    assert!(e.try_recv().is_none());
    let summary_ticket = refresh.ticket.clone();
    e.complete(refresh.ticket, Ok(summary_value(2, Some(250000))))
        .unwrap();
    assert!(matches!(
        p.measurement_v3_advance(a.at_ms + 3).unwrap(),
        FinanceEffect::Pending
    ));
    assert_eq!(p.revision, Some(2));
    assert_eq!(p.snapshot["budgets"]["USD:Measurement"], 250000);
    assert!(!matches!(
        p.measurement_effect,
        Some(FinanceEffect::Complete(_))
    ));
    p.measurement_painted(
        FinanceMeasureKind::Summary,
        p.measurement.as_ref().unwrap().current_view(),
        Some(a.id.clone()),
        2,
        String::new(),
        Some(summary_ticket),
        [0., 0., 800., 300.],
        true,
        true,
    );
    assert!(matches!(
        p.measurement_v3_advance(a.at_ms + 4).unwrap(),
        FinanceEffect::Complete(_)
    ));
    assert!(e.try_recv().is_none());
}
#[::core::prelude::v1::test]
fn task5_invalidation_completion_then_same_batch_revision_uses_one_refresh() {
    let (mut p, e, a, t) = invalidation_budget_panel();
    e.complete(t, Ok(budget_result())).unwrap();
    e.invalidate("2".into());
    p.measurement_v3_advance(a.at_ms + 1)
        .expect("owned successful Budget invalidation must not fail");
    finish_panel_budget(&mut p, &e, &a);
}
#[::core::prelude::v1::test]
fn task5_invalidation_before_completion_same_poll_uses_one_refresh() {
    let (mut p, e, a, t) = invalidation_budget_panel();
    e.invalidate("2".into());
    e.complete(t, Ok(budget_result())).unwrap();
    p.measurement_v3_advance(a.at_ms + 1)
        .expect("poll batches completion before invalidation");
    finish_panel_budget(&mut p, &e, &a);
}
#[::core::prelude::v1::test]
fn task5_invalidation_earlier_poll_waits_for_exact_owned_result_without_duplicate_refresh() {
    let (mut p, e, a, t) = invalidation_budget_panel();
    e.invalidate("2".into());
    assert!(matches!(
        p.measurement_v3_advance(a.at_ms + 1)
            .expect("one provisional newer revision waits for owned completion"),
        FinanceEffect::Pending
    ));
    assert!(e.try_recv().is_none());
    e.complete(t, Ok(budget_result())).unwrap();
    p.measurement_v3_advance(a.at_ms + 2).unwrap();
    finish_panel_budget(&mut p, &e, &a);
}
#[::core::prelude::v1::test]
fn task5_invalidation_later_poll_consumed_once_without_second_refresh() {
    let (mut p, e, a, t) = invalidation_budget_panel();
    e.complete(t, Ok(budget_result())).unwrap();
    p.measurement_v3_advance(a.at_ms + 1).unwrap();
    e.invalidate("2".into());
    p.measurement_v3_advance(a.at_ms + 2)
        .expect("exact owned revision acknowledgement");
    finish_panel_budget(&mut p, &e, &a);
}
#[::core::prelude::v1::test]
fn task5_invalidation_unrelated_intervening_revision_is_sticky_and_refreshes() {
    let (mut p, e, a, t) = invalidation_budget_panel();
    e.invalidate("3".into());
    p.measurement_v3_advance(a.at_ms + 1)
        .expect("provisional invalidation cannot qualify before completion");
    assert!(e.try_recv().is_none());
    e.complete(t, Ok(budget_result())).unwrap();
    assert!(p.measurement_v3_advance(a.at_ms + 2).is_err());
    assert!(p.measurement.as_ref().unwrap().failed());
    assert!(e.try_recv().is_some());
}
#[::core::prelude::v1::test]
fn task5_invalidation_duplicate_acknowledgement_is_external_and_sticky() {
    let (mut p, e, a, t) = invalidation_budget_panel();
    e.complete(t, Ok(budget_result())).unwrap();
    e.invalidate("2".into());
    p.measurement_v3_advance(a.at_ms + 1).unwrap();
    let first = e.try_recv().unwrap();
    assert!(e.try_recv().is_none());
    e.invalidate("2".into());
    assert!(p.measurement_v3_advance(a.at_ms + 2).is_err());
    assert!(p.measurement.as_ref().unwrap().failed());
    let second = e
        .try_recv()
        .expect("duplicate keeps ordinary stale-state refresh");
    assert!(second.ticket.id > first.ticket.id);
}
#[::core::prelude::v1::test]
fn task5_invalidation_held_revision_timeout_restores_ordinary_stale_refresh() {
    let (mut p, e, a, _) = invalidation_budget_panel();
    e.invalidate("2".into());
    p.measurement_v3_advance(a.at_ms + 1).unwrap();
    assert!(e.try_recv().is_none());
    assert!(p.measurement_v3_advance(a.deadline_ms + 1).is_err());
    assert!(p.measurement.as_ref().unwrap().failed());
    assert!(e.try_recv().is_some());
}
#[::core::prelude::v1::test]
fn task5_invalidation_held_revision_unknown_result_restores_ordinary_stale_refresh() {
    let (mut p, e, a, t) = invalidation_budget_panel();
    e.invalidate("2".into());
    p.measurement_v3_advance(a.at_ms + 1).unwrap();
    assert!(e.try_recv().is_none());
    e.complete(t, Err(FinanceServiceError::Unknown)).unwrap();
    assert!(p.measurement_v3_advance(a.at_ms + 2).is_err());
    assert!(p.measurement.as_ref().unwrap().failed());
    assert!(e.try_recv().is_some());
}
#[::core::prelude::v1::test]
fn task5_panel_completed_action_hide_reveal_refresh_rebinds_view_and_rejects_prior_view_input() {
    for stale in [false, true] {
        let (mut p, e, a, t) = invalidation_budget_panel();
        e.complete(t, Ok(budget_result())).unwrap();
        p.measurement_v3_advance(a.at_ms + 1).unwrap();
        finish_panel_budget(&mut p, &e, &a);
        let old_view = p.measurement.as_ref().unwrap().current_view();
        p.deactivate();
        // Exact ordinary visibility(true) callback body, headless: no native UI claim.
        p.measurement_visible = true;
        p.refresh();
        let refresh = e.try_recv().unwrap();
        e.complete(refresh.ticket, Ok(summary_value(2, Some(250000))))
            .unwrap();
        p.poll();
        let current = p.measurement.as_ref().unwrap().current_view();
        assert_eq!(current.id, old_view.id);
        assert!(current.epoch > old_view.epoch);
        assert!(!p.measurement.as_ref().unwrap().failed());
        let next = query_action(3);
        let FinanceEffect::Input(request) = p.measurement_v3_start(&next, next.at_ms).unwrap()
        else {
            panic!()
        };
        assert_eq!(request.view, current);
        let mut input = input_for(&request, "Synthetic transaction 3");
        if stale {
            input.view = old_view;
        }
        let result = p.measurement_v3_input(input, next.at_ms + 1);
        if stale {
            assert!(result.is_err());
            assert!(p.measurement.as_ref().unwrap().failed());
            assert!(e.try_recv().is_none());
        } else {
            assert!(matches!(result.unwrap(), FinanceEffect::Scope { .. }));
            assert!(e.try_recv().is_some());
            assert!(e.try_recv().is_none());
        }
    }
}

#[::core::prelude::v1::test]
fn prepared_consumer_activity_requires_later_same_source_paint() {
    let mut model=machine();
    let action=query_page(&mut model,1);
    let fresh=layout(&action,1,6,FinancePane::Transactions,2);
    assert!(model.admits_activity_layout(&fresh));
    for change in 0..10 {
        let mut candidate=fresh.clone();
        match change {
            0=>candidate.epoch=5,
            1=>candidate.view.epoch+=1,
            2=>candidate.action_id="other-action".into(),
            3=>candidate.source_id="other-source".into(),
            4=>candidate.source_ticket=ticket(99),
            5=>candidate.query="other query".into(),
            6=>candidate.revision+=1,
            7=>candidate.visible=false,
            8=>candidate.pane=FinancePane::Budgets,
            _=>candidate.bounds[2]=0.,
        }
        assert!(!model.admits_activity_layout(&candidate),"change {change}");
    }
    model.fail("fixture owner retired");
    assert!(!model.admits_activity_layout(&fresh));
}

#[::core::prelude::v1::test]
fn prepared_consumer_input_layout_cannot_rewrite_an_armed_request() {
    let mut model=machine();
    model.input_ready_layout(&view(),7);
    let request=match model.begin(&query_action(1),scope("",1),10000).unwrap() {
        FinanceEffect::Input(request)=>request,
        other=>panic!("expected real query arm, got {other:?}"),
    };
    assert_eq!(request.layout_epoch,7);
    model.input_ready_layout(&view(),90);
    assert_eq!(model.current_view(),view());
    // The already-issued request remains fixed; only a later input proof can
    // progress its layout. This fixture does not claim native input occurred.
    assert_eq!(request.layout_epoch,7);
}

#[::core::prelude::v1::test]
fn prepared_finance_retries_only_a_read_refused_before_dispatch() {
    use crate::shared_budget::{SharedBudget, MAX_RETAINED_BYTES};
    let budget = SharedBudget::new();
    let (handle, endpoint) = crate::finance_service::channel_with_budget("g".into(), budget.clone());
    let mut panel = FinancePanel::new(handle, "2026-11", || {});
    let held = budget.try_reserve(MAX_RETAINED_BYTES).unwrap();
    panel.refresh();
    assert!(endpoint.try_recv().is_none());
    let retry = panel.measurement_busy_read.as_mut().expect("pre-dispatch read refusal");
    retry.2 -= Duration::from_secs(1);
    drop(held);
    assert!(panel.measurement_prepare_first_page("g").unwrap());
    let summary = endpoint.try_recv().unwrap();
    assert!(matches!(summary.operation, FinanceOperation::Request(FinanceRequest::Summary(_))));
    endpoint.complete(summary.ticket, Err(FinanceServiceError::Unknown)).unwrap();
    panel.poll();
    assert!(!panel.measurement_prepare_first_page("g").unwrap());
    assert!(endpoint.try_recv().is_none());
}

#[::core::prelude::v1::test]
fn prepared_preflight_waits_for_summary_then_dispatches_one_ordinary_first_page() {
    let (handle,endpoint)=channel("g".into());
    let mut panel=FinancePanel::new(handle,"2026-11",||{});
    panel.measurement_prepare_first_page("g").unwrap();
    assert!(endpoint.try_recv().is_none());
    assert!(!panel.measurement_prepared_can_attach("g"));
    panel.refresh();
    let summary=endpoint.try_recv().unwrap();
    panel.measurement_prepare_first_page("g").unwrap();
    assert!(endpoint.try_recv().is_none());
    endpoint.complete(summary.ticket,Ok(summary_value(1,None))).unwrap();
    panel.poll();
    assert!(endpoint.try_recv().is_none(),"Overview does not implicitly load rows");
    panel.measurement_prepare_first_page("g").unwrap();
    let first=endpoint.try_recv().expect("ordinary Transactions read");
    assert!(panel.tab==FinanceTab::Transactions);
    match &first.operation {
        FinanceOperation::Request(FinanceRequest::Transactions(request))=> {
            assert_eq!(request.cursor,None);
            assert_eq!(request.page_size,Some(100));
            assert_eq!(request.revision,1);
        }
        _=>panic!("preflight must only read rows"),
    }
    panel.measurement_prepare_first_page("g").unwrap();
    assert!(endpoint.try_recv().is_none());
    endpoint.complete(first.ticket,Ok(page(1,25000,vec![row("row-0001","Synthetic transaction 0 row 00001")],None))).unwrap();
    panel.poll();
    panel.measurement_prepare_first_page("g").unwrap();
    assert!(endpoint.try_recv().is_none(),"repeated polling must not read again");
    // Native input initialization and visible paint were not supplied by this
    // headless source test, so it cannot manufacture attach readiness.
    assert!(!panel.measurement_prepared_can_attach("g"));
    assert!(panel.measurement_prepare_first_page("wrong-host").is_err());
}
