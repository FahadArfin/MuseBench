use musebench_core::finance::{
    call,
    currency::{currency_digits, MetadataCurrencyRuntime},
    envelope, FinanceContext,
};
use serde_json::{json, Value};

// Golden strings are deterministic test data, never a production formatter.
struct FormatterFixture(MetadataCurrencyRuntime, Value);
impl musebench_core::finance::CurrencyRuntime for FormatterFixture {
    fn digits(&self, currency: &str) -> Result<u8, musebench_core::finance::FinanceError> {
        self.0.digits(currency)
    }
    fn format_minor(
        &self,
        value: f64,
        currency: &str,
    ) -> Result<String, musebench_core::finance::FinanceError> {
        for case in self.1["cases"].as_array().unwrap() {
            if case["export"] == "formatMoney"
                && case["args"][0]
                    .as_f64()
                    .is_some_and(|n| n.to_bits() == value.to_bits())
                && case["args"].get(1).and_then(Value::as_str).unwrap_or("USD") == currency
            {
                return if case["expected"]["ok"] == true {
                    Ok(case["expected"]["value"].as_str().unwrap().into())
                } else {
                    Err(serde_json::from_value(case["expected"]["error"].clone()).unwrap())
                };
            }
        }
        Err(musebench_core::finance::FinanceError::unavailable_format())
    }
}

// Expectations invoke the unchanged JavaScript source, never a Rust-derived algorithm.
fn compare_cases(prefix: &str) {
    let document: Value = serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-migration/finance-domain/cases.json"
    ))
    .unwrap();
    let runtime = FormatterFixture(
        MetadataCurrencyRuntime::from_value(&metadata()).unwrap(),
        document.clone(),
    );
    let context = FinanceContext {
        today: "2026-11-06",
        currency: &runtime,
    };
    let mut count = 0;
    for case in document["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|case| case["id"].as_str().unwrap().starts_with(prefix))
    {
        count += 1;
        assert_eq!(
            envelope(call(
                case["export"].as_str().unwrap(),
                case["args"].as_array().unwrap(),
                &context
            )),
            case["expected"],
            "{} args {}",
            case["id"],
            case["args"]
        );
    }
    assert!(count > 0, "missing oracle cases for {prefix}");
}

#[test]
fn formatter_preserves_intl_symbols_spaces_and_signs() {
    compare_cases("formatter-");
    let runtime = MetadataCurrencyRuntime::from_value(&metadata()).unwrap();
    let context = FinanceContext {
        today: "2026-11-06",
        currency: &runtime,
    };
    let error = call("formatMoney", &[json!(1723.5), json!("KWD")], &context).unwrap_err();
    assert_eq!(error.code.as_deref(), Some("CURRENCY_FORMAT_UNAVAILABLE"));
}

#[test]
fn question_regex_precedence_and_exact_text() {
    compare_cases("question-");
}

#[test]
fn question_count_json_encoding_and_unsafe_boundary() {
    let document: Value = serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-migration/finance-domain/cases.json"
    ))
    .unwrap();
    let runtime = FormatterFixture(
        MetadataCurrencyRuntime::from_value(&metadata()).unwrap(),
        document,
    );
    let context = FinanceContext {
        today: "2026-11-06",
        currency: &runtime,
    };
    let mut summary = json!({"currency":"USD","possibleDuplicates":[{"count":1.0,"merchant":"Shop","amountMinor":12345,"date":"2026-11-06"}]});
    assert_eq!(
        call(
            "financeQuestion",
            &[json!("unusual"), summary.clone()],
            &context
        )
        .unwrap(),
        json!(
            "1 matching Shop charges of $123.45 on 2026-11-06. These may be legitimate; compare with your statement."
        )
    );
    summary["possibleDuplicates"][0]["count"] = json!(9_007_199_254_740_993_u64);
    assert_eq!(
        call("financeQuestion", &[json!("unusual"), summary], &context)
            .unwrap_err()
            .code
            .as_deref(),
        Some("UNSUPPORTED_FINANCE_QUESTION")
    );
}

#[test]
fn money_boundaries_and_fractional_zeros() {
    compare_cases("money-boundary");
}

#[test]
fn money_json_coercion_and_utf16_trim() {
    compare_cases("money-coercion");
    compare_cases("money-default");
    compare_cases("money-null");
}

#[test]
fn dates_round_trip_like_js() {
    compare_cases("dates");
}

fn metadata() -> Value {
    serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-migration/finance-domain/currency-metadata.json"
    ))
    .unwrap()
}

#[test]
fn all_currency_codes_match_reference() {
    let metadata = metadata();
    let runtime = MetadataCurrencyRuntime::from_value(&metadata).unwrap();
    let currencies = metadata["currencies"].as_object().unwrap();
    assert_eq!(currencies.len(), 26_usize.pow(3));
    let context = FinanceContext {
        today: "2026-11-06",
        currency: &runtime,
    };
    for a in b'A'..=b'Z' {
        for b in b'A'..=b'Z' {
            for c in b'A'..=b'Z' {
                let code = String::from_utf8(vec![a, b, c]).unwrap();
                assert_eq!(
                    envelope(call("currencyDigits", &[json!(code)], &context)),
                    currencies[&code],
                    "{code}"
                );
            }
        }
    }
    assert_eq!(currency_digits("JPY", &runtime).unwrap(), 0);
    assert_eq!(currency_digits("KWD", &runtime).unwrap(), 3);
}

#[test]
fn invalid_currency_errors_match() {
    let runtime = MetadataCurrencyRuntime::from_value(&metadata()).unwrap();
    let context = FinanceContext {
        today: "2026-11-06",
        currency: &runtime,
    };
    for currency in [
        json!("usd"),
        json!("US"),
        json!("USDD"),
        json!(" USD"),
        json!("USD "),
        json!(""),
        json!("UＳD"),
        Value::Null,
        json!(123),
        json!(true),
        json!([]),
        json!({}),
    ] {
        assert_eq!(
            envelope(call("currencyDigits", &[currency], &context)),
            json!({"ok":false,"error":{"name":"Error","message":"Use a three-letter currency such as USD."}})
        );
    }
}

#[test]
fn default_and_null_are_distinct() {
    // Argument arrays preserve absence and null; identical currencyDigits errors do not erase either representation.
    let document: Value = serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-migration/finance-domain/cases.json"
    ))
    .unwrap();
    let cases = document["cases"].as_array().unwrap();
    let absent = cases
        .iter()
        .find(|c| c["id"] == "currency-missing")
        .unwrap();
    let null = cases.iter().find(|c| c["id"] == "currency-null").unwrap();
    assert!(absent["args"].as_array().unwrap().is_empty());
    assert_eq!(null["args"], json!([null]));
    let runtime = MetadataCurrencyRuntime::from_value(&metadata()).unwrap();
    let context = FinanceContext {
        today: "2026-11-06",
        currency: &runtime,
    };
    for case in [absent, null] {
        assert_eq!(
            envelope(call(
                "currencyDigits",
                case["args"].as_array().unwrap(),
                &context
            )),
            case["expected"]
        );
    }
    // Integer-valued Number must be read numerically. JSON null never becomes zero/empty text.
    assert_eq!(json!(123).as_f64(), Some(123.0));
    assert_eq!(Value::Null.as_f64(), None);
}

#[test]
fn unknown_export_is_rejected() {
    let runtime = MetadataCurrencyRuntime::from_value(&metadata()).unwrap();
    let context = FinanceContext {
        today: "2026-11-06",
        currency: &runtime,
    };
    assert_eq!(
        envelope(call("toString", &[], &context)),
        json!({"ok":false,"error":{"name":"UnsupportedExport","message":"Unsupported Finance export: toString","code":"UNSUPPORTED_EXPORT"}})
    );
}

#[test]
fn unknown_runtime_and_incomplete_metadata_fail_closed() {
    let mut wrong = metadata();
    wrong["runtime"]["icu"] = json!("unsupported");
    assert_eq!(
        MetadataCurrencyRuntime::from_value(&wrong)
            .err()
            .unwrap()
            .code
            .as_deref(),
        Some("UNSUPPORTED_CURRENCY_RUNTIME")
    );
    let mut stale = metadata();
    stale["sourceSha256"] = json!("0".repeat(64));
    assert!(MetadataCurrencyRuntime::from_value(&stale).is_err());
    let mut missing = metadata();
    missing["currencies"].as_object_mut().unwrap().remove("AAA");
    assert!(MetadataCurrencyRuntime::from_value(&missing).is_err());
}

#[test]
fn csv_quotes_bom_and_line_endings() {
    compare_cases("csv-quotes");
}

#[test]
fn csv_sign_flow_column_and_error_order() {
    for prefix in ["csv-columns", "csv-options", "csv-flow", "csv-sanitize"] {
        compare_cases(prefix);
    }
}

#[test]
fn csv_errors_never_return_partial_rows() {
    compare_cases("csv-errors");
}

#[test]
fn csv_limits_are_js_code_units() {
    let document: Value = serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-migration/finance-domain/cases.json"
    ))
    .unwrap();
    let runtime = MetadataCurrencyRuntime::from_value(&metadata()).unwrap();
    let context = FinanceContext {
        today: "2026-11-06",
        currency: &runtime,
    };
    for case in document["generatedCsvCases"].as_array().unwrap() {
        let count = case["count"].as_u64().unwrap() as usize;
        let header = "Date,Description,Amount\n";
        let text = match case["kind"].as_str().unwrap() {
            "rows" => format!("{header}{}", "2026-11-06,Shop,1\n".repeat(count)),
            "unquoted" => format!(
                "{header}2026-11-06,{}{},1",
                "😀".repeat(count / 2),
                if count % 2 == 1 { "a" } else { "" }
            ),
            "quoted" => format!("{header}2026-11-06,\"{}\",1", "x".repeat(count)),
            "total" => {
                let prefix = format!("{header}2026-11-06,\"");
                let remaining = count - prefix.len() - 3;
                format!(
                    "{prefix}{}{}\",1",
                    "😀".repeat(remaining / 2),
                    if remaining % 2 == 1 { "a" } else { "" }
                )
            }
            _ => panic!("unknown generated case"),
        };
        let actual = envelope(call("parseFinanceCsv", &[json!(text)], &context));
        let summary = if actual["ok"] == true {
            let rows = actual["value"]["rows"].as_array().unwrap();
            json!({"ok":true,"value":{"headers":actual["value"]["headers"],"rowCount":rows.len(),"first":rows.first(),"last":rows.last()}})
        } else {
            actual
        };
        assert_eq!(
            summary, case["expected"],
            "generated {} {count}",
            case["kind"]
        );
    }
}

#[test]
fn csv_surrogate_truncation_stays_at_javascript_boundary() {
    let runtime = MetadataCurrencyRuntime::from_value(&metadata()).unwrap();
    let context = FinanceContext {
        today: "2026-11-06",
        currency: &runtime,
    };
    for (merchant, category) in [
        (format!("{}😀", "a".repeat(179)), "Food".into()),
        ("Shop".into(), format!("{}😀", "a".repeat(79))),
    ] {
        let text = format!("Date,Description,Amount,Category\n2026-11-06,{merchant},1,{category}");
        let error = call("parseFinanceCsv", &[json!(text)], &context).unwrap_err();
        assert_eq!(error.code.as_deref(), Some("UTF16_SURROGATE_BOUNDARY"));
    }
}

#[test]
fn summary_all_fields_and_missing_balances() {
    for prefix in ["summary-fields", "summary-duplicates", "summary-options"] {
        compare_cases(prefix);
    }
}

#[test]
fn summary_recurring_calendar_and_stable_ties() {
    compare_cases("summary-recurring");
}

#[test]
fn sample_is_clock_injected_and_exact() {
    compare_cases("sample-");
}

#[test]
fn summary_recurring_tracks_all_dates_with_unsorted_input() {
    // Original financeSummary with a historical chart month and newer charges.
    let runtime = MetadataCurrencyRuntime::from_value(&metadata()).unwrap();
    let context = FinanceContext { today: "2026-11-30", currency: &runtime };
    let dates = [
        "2026-08-31", "2026-11-30", "2026-10-31", "2026-06-30",
        "2026-09-30", "2026-07-31", "2025-01-01",
    ];
    let rows: Vec<_> = dates.iter().enumerate().map(|(i, date)| json!({
        "accountId":"a","date":date,"merchant":"Shop","amountMinor":1000+i,
        "category":"Food","currency":"KWD","flow":"expense"
    })).collect();
    let result = call("financeSummary", &[
        json!({"accounts":[],"transactions":rows}),
        json!({"currency":"KWD","month":"2026-07"}),
    ], &context).unwrap();
    assert_eq!(result["spending"], 1005);
    assert_eq!(result["previousSpending"], 1003);
    assert_eq!(result["transactionCount"], 1);
    assert_eq!(result["recurring"], json!([{
        "merchant":"Shop","accountId":"a","amountMinor":1001,"currency":"KWD",
        "cadence":"Monthly","nextDate":"2026-12-30","estimated":true,"occurrences":7,"change":-1
    }]));
}

#[test]
fn summary_safe_service_maxima() {
    let document: Value = serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-migration/finance-domain/cases.json"
    ))
    .unwrap();
    let runtime = MetadataCurrencyRuntime::from_value(&metadata()).unwrap();
    let context = FinanceContext {
        today: "2026-11-06",
        currency: &runtime,
    };
    for case in document["generatedSummaryCases"].as_array().unwrap() {
        let sign = if case["kind"] == "negative" {
            -1_i64
        } else {
            1
        };
        let accounts:Vec<_> = (0..100).map(|i|json!({"id":format!("a{i}"),"type":if i%2==1 {"credit"}else{"depository"},"currency":"USD","balanceMinor":sign*100_000_000_000})).collect();
        let transactions:Vec<_> = (0..25000).map(|i|json!({"accountId":format!("a{}",i%100),"date":"2026-11-06","merchant":format!("Shop{i}"),"amountMinor":sign*100_000_000_000,"currency":"USD","category":"Food","flow":if sign<0 {"income"}else{"expense"},"pending":false})).collect();
        let data = json!({"accounts":accounts,"transactions":transactions,"budgets":{"USD:Food":1_000_000_000_000_i64}});
        assert_eq!(
            envelope(call("financeSummary", &[data], &context)),
            case["expected"]
        );
    }
}

#[test]
fn summary_malformed_raw_data_is_explicit_retained_js_boundary() {
    let runtime = MetadataCurrencyRuntime::from_value(&metadata()).unwrap();
    let context = FinanceContext {
        today: "2026-11-06",
        currency: &runtime,
    };
    for data in [
        json!(null),
        json!({}),
        json!({"accounts":[],"transactions":[{}]}),
        json!({"accounts":[{"currency":"USD","type":"credit"}],"transactions":[]}),
        json!({"accounts":[],"transactions":[{"currency":"USD","date":"garbage","merchant":"Shop","accountId":"a","amountMinor":1,"category":"Food","flow":"expense","pending":false}]}),
    ] {
        let error = call("financeSummary", &[data], &context).unwrap_err();
        assert_eq!(error.code.as_deref(), Some("UNSUPPORTED_FINANCE_DATA"));
        assert!(error.message.contains("retained JavaScript"));
    }
}

#[test]
fn summary_unsafe_total_is_explicit_and_clock_is_injected() {
    let runtime = MetadataCurrencyRuntime::from_value(&metadata()).unwrap();
    let context = FinanceContext {
        today: "2024-03-31",
        currency: &runtime,
    };
    let empty = json!({"accounts":[],"transactions":[]});
    assert_eq!(
        call("financeSummary", &[empty], &context).unwrap()["month"],
        "2024-03"
    );
    assert_eq!(
        call("financeSample", &[], &context).unwrap()["transactions"][0]["date"],
        "2024-03-01"
    );
    let accounts = json!({"accounts":[{"currency":"USD","type":"depository","balanceMinor":9_007_199_254_740_991_i64},{"currency":"USD","type":"depository","balanceMinor":1}],"transactions":[]});
    assert_eq!(
        call("financeSummary", &[accounts], &context)
            .unwrap_err()
            .code
            .as_deref(),
        Some("UNSUPPORTED_FINANCE_TOTAL")
    );
}
