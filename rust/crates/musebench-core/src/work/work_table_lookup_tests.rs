//! Numeric lookup preview behavior and local-only boundaries.
use super::*;

fn last() -> Cell {
    Cell { row: 4, column: 1 }
}

// Rows A1:B5. B3 is unresolved and B4 is active, so lookups that
// return before those cells also prove that unrelated cells stay untouched.
fn slots() -> [Slot; 10] {
    [
        Slot::Plain(Scalar::Text),
        Slot::Plain(Scalar::Text),
        Slot::Plain(Scalar::Number(4.)),
        Slot::Plain(Scalar::Number(40.)),
        Slot::Plain(Scalar::Blank),
        Slot::Waiting,
        Slot::Plain(Scalar::Number(4.)),
        Slot::Active,
        Slot::Plain(Scalar::Number(9.)),
        Slot::Plain(Scalar::Number(90.)),
    ]
}

fn evaluate(input: &str, values: &[Slot]) -> Result<f64> {
    let code = Parser::parse(input, last(), true)?;
    let mut budget = MAX_TOTAL_STEPS;
    match Frame::new(10, code, false).advance(values, &mut budget)? {
        Progress::Complete(value) => Ok(value),
        Progress::Need(_) => panic!("lookup read an unneeded pending cell"),
    }
}

#[test]
fn lookup_exact_numeric_first_match_and_nested_index_match() {
    let values = slots();
    assert_eq!(evaluate("MATCH(4,A1:A5,0)", &values), Ok(2.));
    assert_eq!(evaluate("VLOOKUP(4,A2:B5,2,0)", &values), Ok(40.));
    assert_eq!(evaluate("INDEX(A2:B5,1,2)", &values), Ok(40.));
    assert_eq!(evaluate("INDEX(A2:A5,1)", &values), Ok(4.));
    assert_eq!(evaluate("INDEX(B2:B5,MATCH(4,A2:A5,0))", &values), Ok(40.));
    assert_eq!(evaluate("HLOOKUP(40,A2:B5,4,0)", &values), Ok(90.));
    assert_eq!(evaluate("MATCH(7,A1:A5,0)", &values), Err(Error::NotFound));
    assert_eq!(evaluate("IFERROR(MATCH(7,A1:A5,0),17)", &values), Ok(17.));
    assert_eq!(evaluate("INDEX(A2:B5,5,1)", &values), Err(Error::Reference));
    assert_eq!(
        evaluate("VLOOKUP(4,A2:B5,3,0)", &values),
        Err(Error::Reference)
    );
    assert_eq!(
        evaluate("HLOOKUP(4,A2:B5,5,0)", &values),
        Err(Error::Reference)
    );
    for expression in [
        "INDEX(A2:B5,0,1)",
        "INDEX(A2:B5,1.5,1)",
        "VLOOKUP(4,A2:B5,1.5,0)",
        "HLOOKUP(4,A2:B5,0,0)",
    ] {
        assert!(evaluate(expression, &values).is_err(), "{expression}");
    }
}

#[test]
fn lookup_suspends_resumes_and_preserves_cycle_and_budget_errors() {
    let mut values = slots();
    let code = Parser::parse("VLOOKUP(9,A2:B5,2,0)", last(), true).unwrap();
    // Suspend during the scan and do not restart it after resolving A3.
    values[4] = Slot::Waiting;
    let mut frame = Frame::new(10, code, false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(
        frame.advance(&values, &mut budget),
        Ok(Progress::Need(4))
    ));
    let after = budget;
    values[4] = Slot::Done(Ok(8.));
    assert!(matches!(
        frame.advance(&values, &mut budget),
        Ok(Progress::Complete(90.))
    ));
    assert!(budget < after);
    values[5] = Slot::Plain(Scalar::Blank);
    assert_eq!(
        evaluate("IFERROR(MATCH(9,B2:B5,0),7)", &values),
        Err(Error::Cycle)
    );
    let mut frame = Frame::new(
        10,
        Parser::parse("IFERROR(MATCH(9,A2:A5,0),7)", last(), true).unwrap(),
        false,
    );
    let mut budget = 1;
    assert!(matches!(
        frame.advance(&values, &mut budget),
        Err(Error::Limit)
    ));
}

#[test]
fn lookup_requires_literal_exact_mode_and_is_not_workbook_exportable() {
    for expression in [
        "MATCH(4,A2:A5,0)",
        "INDEX(A2:B5,1,2)",
        "VLOOKUP(4,A2:B5,2,0)",
        "HLOOKUP(4,A2:B5,1,0)",
    ] {
        assert!(
            Parser::parse(expression, last(), true).is_ok(),
            "{expression}"
        );
        assert!(
            Parser::parse(expression, last(), false).is_err(),
            "{expression}"
        );
        assert!(
            Parser::scoped_mode(
                expression,
                Region {
                    base: 0,
                    last: last()
                },
                None,
                false,
                FormulaMode::EditedWorkbook
            )
            .is_err(),
            "{expression}"
        );
    }
    for expression in [
        "MATCH(4,A2:A5)",
        "MATCH(4,A2:A5,1)",
        "MATCH(4,A2:A5,0+0)",
        "VLOOKUP(4,A2:B5,2)",
        "VLOOKUP(4,A2:B5,2,1)",
        "HLOOKUP(4,A2:B5,1,0+0)",
    ] {
        assert!(
            Parser::parse(expression, last(), true).is_err(),
            "{expression}"
        );
    }
}

#[test]
fn lookup_fill_and_structure_track_key_and_range_references() {
    use super::super::{structure::Axis, Operation};
    let formula = SharedFormula::read(
        "INDEX($B2:B$5,MATCH(C2,$A2:A$5,0),1)",
        Cell { row: 1, column: 3 },
    )
    .unwrap();
    assert_eq!(
        formula.shifted(Cell { row: 2, column: 4 }).as_deref(),
        Some("INDEX($B3:C$5,MATCH(D3,$A3:B$5,0),1)")
    );
    let pos = Cell { row: 3, column: 0 };
    let insert = Axis::new(Operation::InsertRows, Selection::between(pos, pos)).unwrap();
    assert_eq!(
        formula.restructured(insert).as_deref(),
        Some("INDEX($B2:B$6,MATCH(C2,$A2:A$6,0),1)")
    );
}

#[test]
fn lookup_waits_for_selected_value_and_skips_later_cycles() {
    let mut values = slots();
    values[3] = Slot::Waiting;
    let code = Parser::parse("VLOOKUP(4,A2:B5,2,0)+1", last(), true).unwrap();
    let mut frame = Frame::new(10, code, false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(
        frame.advance(&values, &mut budget),
        Ok(Progress::Need(3))
    ));
    values[3] = Slot::Done(Ok(8.));
    assert!(matches!(
        frame.advance(&values, &mut budget),
        Ok(Progress::Complete(9.))
    ));
    assert_eq!(evaluate("MATCH(0,A1:A5,0)", &values), Err(Error::NotFound));
    assert_eq!(
        evaluate("IFERROR(MATCH(8,A2:A5,0),INDEX(A2:B5,4,2))", &values),
        Ok(90.)
    );
}

#[test]
fn xlookup_exact_numeric_is_bounded_lazy_and_local_only() {
    let mut values = slots();
    assert_eq!(evaluate("XLOOKUP(4,A2:A5,B2:B5)", &values), Ok(40.));
    assert_eq!(evaluate("XLOOKUP(9,A2:A5,B2:B5)", &values), Ok(90.));
    assert_eq!(evaluate("XLOOKUP(7,A2:A5,B2:B5)", &values), Err(Error::NotFound));
    assert_eq!(evaluate("IFERROR(XLOOKUP(7,A2:A5,B2:B5),17)", &values), Ok(17.));
    assert_eq!(evaluate("XLOOKUP(40,A2:B2,A5:B5)", &values), Ok(90.));
    assert_eq!(evaluate("XLOOKUP(4,A2:A5,A2:B3)", &values), Err(Error::Value));
    assert_eq!(evaluate("XLOOKUP(4,A2:A5,B2:B4)", &values), Err(Error::Value));
    for expression in ["XLOOKUP(4,A2:A5,B2:B5,0,1)", "XLOOKUP(4,A2:A5,B2:B5,,0,2)"] {
        assert!(Parser::parse(expression, last(), true).is_err());
    }
    for mode in [FormulaMode::Workbook, FormulaMode::EditedWorkbook] {
        assert!(Parser::scoped_mode("XLOOKUP(4,A2:A5,B2:B5)", Region { base: 0, last: last() },
            None, false, mode).is_err());
    }
    values[4] = Slot::Waiting;
    values[9] = Slot::Waiting;
    let mut frame = Frame::new(10, Parser::parse("XLOOKUP(9,A2:A5,B2:B5)", last(), true).unwrap(), false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&values, &mut budget), Ok(Progress::Need(4))));
    values[4] = Slot::Done(Ok(8.));
    assert!(matches!(frame.advance(&values, &mut budget), Ok(Progress::Need(9))));
    values[9] = Slot::Done(Ok(90.));
    assert!(matches!(frame.advance(&values, &mut budget), Ok(Progress::Complete(90.))));
    values[6] = Slot::Active;
    assert_eq!(evaluate("IFERROR(XLOOKUP(9,A2:A5,B2:B5),17)", &values), Err(Error::Cycle));
    let mut frame = Frame::new(10, Parser::parse("IFERROR(XLOOKUP(9,A2:A5,B2:B5),17)", last(), true).unwrap(), false);
    let mut budget = 1;
    assert!(matches!(frame.advance(&values, &mut budget), Err(Error::Limit)));
}

#[test]
fn xlookup_fallback_is_lazy_and_reverse_search_is_bounded() {
    let mut values = slots();
    // The fallback is an active cycle, but a successful first match skips it.
    assert_eq!(evaluate("XLOOKUP(4,A2:A5,B2:B5,B4)", &values), Ok(40.));
    assert_eq!(evaluate("XLOOKUP(7,A2:A5,B2:B5,17)", &values), Ok(17.));
    assert_eq!(evaluate("XLOOKUP(7,A2:A5,B2:B5,,0,-1)", &values), Err(Error::NotFound));
    values[7] = Slot::Plain(Scalar::Number(80.));
    assert_eq!(evaluate("XLOOKUP(4,A2:A5,B2:B5,17,0,-1)", &values), Ok(80.));
    assert_eq!(evaluate("XLOOKUP(4,A2:A5,B2:B5,,0,1)", &values), Ok(40.));
    // Fallback waits only after a full search, then resumes without rescanning.
    let mut frame = Frame::new(10, Parser::parse("XLOOKUP(7,A2:A5,B2:B5,B3)", last(), true).unwrap(), false);
    let mut budget = MAX_TOTAL_STEPS;
    assert!(matches!(frame.advance(&values, &mut budget), Ok(Progress::Need(5))));
    values[5] = Slot::Done(Ok(13.));
    assert!(matches!(frame.advance(&values, &mut budget), Ok(Progress::Complete(13.))));
    values[6] = Slot::Active;
    assert_eq!(evaluate("IFERROR(XLOOKUP(7,A2:A5,B2:B5,17),19)", &values), Err(Error::Cycle));
    for expression in ["XLOOKUP(4,A2:A5,B2:B5,0,1)",
        "XLOOKUP(4,A2:A5,B2:B5,0,0,2)", "XLOOKUP(4,A2:A5,B2:B5,0,0,-2)"] {
        assert!(Parser::parse(expression, last(), true).is_err());
    }
    let mut frame = Frame::new(10, Parser::parse("IFERROR(XLOOKUP(7,A2:A5,B2:B5,17),19)", last(), true).unwrap(), false);
    let mut budget = 1;
    assert!(matches!(frame.advance(&values, &mut budget), Err(Error::Limit)));
}
