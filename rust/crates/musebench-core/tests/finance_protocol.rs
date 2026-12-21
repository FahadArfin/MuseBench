use musebench_core::finance_protocol::*;
use serde_json::json;
#[test]
fn closed_wire_rejects_secret_and_consent_issuance() {
    for value in [
        json!({"method":"finance.question.consent","params":{}}),
        json!({"method":"finance.command","params":{"revision":0,"command":{"type":"configure","secret":"no"}}}),
        json!({"method":"finance.summary.read","params":{"month":"2026-11","currency":"USD","secret":"no"}}),
    ] {
        assert!(serde_json::from_value::<FinanceRequest>(value).is_err());
    }
}
#[test]
fn exact_integer_money_and_bounded_pages() {
    let r = FinanceRequest::Command(CommandRequest {
        revision: 0,
        command: FinanceCommand::Budget {
            currency: "KWD".into(),
            category: "Food".into(),
            amount_minor: 1234,
        },
    });
    assert!(r.validate().is_ok());
    assert_eq!(
        serde_json::to_value(r).unwrap()["params"]["command"]["amountMinor"],
        1234
    );
    for size in [0, 101] {
        let r = FinanceRequest::Transactions(TransactionsRequest {
            revision: 0,
            month: "2026-11".into(),
            currency: "USD".into(),
            account_id: None,
            query: None,
            cursor: None,
            page_size: Some(size),
            sample: None,
        });
        assert!(r.validate().is_err());
    }
}
#[test]
fn malformed_unicode_month_never_panics() {
    let r = FinanceRequest::Summary(SummaryRequest {
        month: "💰-01".into(),
        currency: "USD".into(),
        sample: None,
    });
    assert!(r.validate().is_err());
}
#[test]
fn native_question_requires_bounded_valid_scope() {
    let mut q = QuestionRequest {
        revision: 0,
        month: "2026-11".into(),
        currency: "USD".into(),
        question: "What did I spend?".into(),
        mode: QuestionMode::Muse,
        consent_id: None,
    };
    assert!(FinanceRequest::Question(q.clone()).validate().is_ok());
    q.revision = u64::MAX;
    assert!(FinanceRequest::Question(q).validate().is_err());
}

struct Currency;
impl musebench_core::finance::CurrencyRuntime for Currency {
    fn digits(&self, c: &str) -> Result<u8, musebench_core::finance::FinanceError> {
        Ok(match c {
            "JPY" => 0,
            "KWD" => 3,
            _ => 2,
        })
    }
    fn format_minor(
        &self,
        _: f64,
        _: &str,
    ) -> Result<String, musebench_core::finance::FinanceError> {
        unreachable!()
    }
}
#[test]
fn native_budget_uses_existing_exact_domain_parser() {
    assert_eq!(parse_budget("123", "JPY", &Currency).unwrap(), 123);
    assert_eq!(parse_budget("1.23", "USD", &Currency).unwrap(), 123);
    assert_eq!(parse_budget("1.234", "KWD", &Currency).unwrap(), 1234);
    assert!(parse_budget("1.234", "USD", &Currency).is_err());
    assert!(parse_budget("9007199254740992", "JPY", &Currency).is_err());
}
