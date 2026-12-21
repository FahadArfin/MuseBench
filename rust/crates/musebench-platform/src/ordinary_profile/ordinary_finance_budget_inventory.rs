use super::budget::{Members, field};
use musebench_core::finance::ordinary_amount::OrdinaryCurrency;
use serde::de::{Deserialize, Deserializer, MapAccess, Visitor};
use serde_json::{Value, json, value::RawValue};
use std::{collections::HashMap, fmt};

pub(super) const CHOICES: usize = 8;

// Unlike a sorted JSON map, this retains JavaScript Object.keys insertion order.
struct OrderedBudgets<'a>(Vec<(serde_bytes::ByteBuf, &'a RawValue)>);
impl<'de> Deserialize<'de> for OrderedBudgets<'de> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Ordered;
        impl<'de> Visitor<'de> for Ordered {
            type Value = OrderedBudgets<'de>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a budget object")
            }
            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut entries: Vec<(serde_bytes::ByteBuf, &'de RawValue)> = Vec::new();
                let mut indexes: HashMap<serde_bytes::ByteBuf, usize> = HashMap::new();
                while let Some((key, value)) =
                    map.next_entry::<serde_bytes::ByteBuf, &'de RawValue>()?
                {
                    // JSON.parse keeps the first position and the last value for duplicate keys.
                    if let Some(&index) = indexes.get(&key) {
                        entries[index].1 = value;
                    } else {
                        indexes.insert(key.clone(), entries.len());
                        entries.push((key, value));
                    }
                }
                Ok(OrderedBudgets(entries))
            }
        }
        deserializer.deserialize_map(Ordered)
    }
}

/// Projects only display data from the authenticated ledger. The caller must use
/// the existing owner read path to enforce the protected record and revision.
pub(super) fn project(
    plain: Option<&[u8]>,
    params: &Value,
    today: &str,
    digits: u8,
) -> Option<Value> {
    let code = params["currency"].as_str()?;
    let month = params["month"].as_str()?;
    let empty = br#"{"version":1,"revision":0,"config":null,"link":null,"items":[],"accounts":[],"transactions":[],"budgets":{}}"#;
    let plain = plain.unwrap_or(empty);
    let top: Members = serde_json::from_slice(plain).ok()?;
    let budgets: OrderedBudgets = serde_json::from_str(field(&top, "budgets").ok()?.get()).ok()?;
    // Reuse the owner's summary projection and checked calculation, with an
    // uncapped private category mode. Saved targets are read separately below.
    let summary = super::summary::budget_categories(plain, params, today, digits).ok()?;
    if summary.is_null() {
        return None;
    }
    merge(&summary, budgets, params, code, month)
}

pub(super) fn from_normalized(
    ledger: &Value,
    params: &Value,
    today: &str,
    digits: u8,
) -> Option<Value> {
    let code = params["currency"].as_str()?;
    let month = params["month"].as_str()?;
    let raw = serde_json::to_string(ledger.get("budgets")?).ok()?;
    let budgets: OrderedBudgets = serde_json::from_str(&raw).ok()?;
    let summary = super::summary::public_budget_categories(ledger, params, today, digits).ok()?;
    if summary.is_null() {
        return None;
    }
    merge(&summary, budgets, params, code, month)
}

fn merge(
    summary: &Value,
    budgets: OrderedBudgets<'_>,
    params: &Value,
    code: &str,
    month: &str,
) -> Option<Value> {
    let mut rows = Vec::new();
    let mut indexes = HashMap::new();
    for category in summary["categories"].as_array()? {
        let name = category["category"].as_str()?.to_owned();
        indexes.insert(name.clone(), rows.len());
        rows.push((name, category["amountMinor"].as_i64()?, None, false));
    }
    let prefix = format!("{code}:");
    for (key, value) in budgets.0 {
        let Some(suffix) = key.strip_prefix(prefix.as_bytes()) else {
            continue;
        };
        let name = std::str::from_utf8(suffix).ok()?;
        // Preserve the original target. WorkFinance displays a present null
        // target as zero, while an absent key means no target at all.
        let target = if value.get() == "null" {
            None
        } else {
            // Validate the original token before any floating-point conversion.
            Some(super::transactions::activity::exact_minor(value, 9_007_199_254_740_991)?.0)
        };
        if let Some(&index) = indexes.get(name) {
            rows[index].2 = target;
            rows[index].3 = true;
        } else {
            indexes.insert(name.to_owned(), rows.len());
            rows.push((name.to_owned(), 0, target, true));
        }
    }
    // A malformed offset must never silently reopen the first page.
    let offset = match params.get("offset") {
        None => 0,
        Some(value) => usize::try_from(value.as_u64()?).ok()?,
    };
    if let Some(choice) = params.get("choice") {
        use musebench_core::history_find::js_lowercase;
        let query = js_lowercase(choice["query"].as_str()?.trim());
        let mode = choice["mode"].as_str()?;
        // Keep category identities case-sensitive for saving, including two
        // categories differing only by case. Fold only the search text.
        rows.retain(|(name, spent, target, present)| {
            super::direct::category_ok(name)
                && (query.is_empty() || js_lowercase(name).contains(query.as_str()))
                && match mode {
                    "all" => true,
                    "targeted" => *present,
                    "over" => *present && *spent > target.unwrap_or(0),
                    "untargeted" => !*present,
                    _ => false,
                }
        });
        let total = rows.len();
        if offset > 0 && offset >= total {
            return None;
        }
        let rows: Vec<_> = rows.into_iter().skip(offset).take(CHOICES)
            .map(|(category, spent, target, present)| json!({
                "category":category, "spentMinor":spent,
                "targetMinor":present.then_some(target.unwrap_or(0))
            })).collect();
        let end = offset + rows.len();
        return Some(json!({
            "revision":params["revision"], "month":month, "currency":code, "choice":choice,
            "offset":offset, "rows":rows, "total":total, "previousOffset":offset.checked_sub(CHOICES),
            "nextOffset":(end < total).then_some(end)
        }));
    }
    let all_categories = rows.len();
    // Sum all categories before paging, including saved targets without a
    // charge. Unused money in one category must not hide excesses in another.
    let currency = OrdinaryCurrency::for_code(code)?;
    let mut target_count = 0usize;
    let mut over_count = 0usize;
    let mut limits = 0i128;
    let mut targeted = 0i128;
    let mut untargeted = 0i128;
    let mut over = 0i128;
    let mut remaining = 0i128;
    for (_, spent, target, present) in &rows {
        let spent = i128::from(*spent);
        if !*present {
            untargeted += spent;
            continue;
        }
        let limit = i128::from(target.unwrap_or(0));
        target_count += 1;
        limits += limit;
        targeted += spent;
        if spent > limit {
            over_count += 1;
            over += spent - limit;
        } else {
            remaining += limit - spent;
        }
    }
    let summary = json!({
        "targets":target_count, "overCount":over_count,
        "limits":currency.format_total(limits), "targeted":currency.format_total(targeted),
        "untargeted":currency.format_total(untargeted), "over":currency.format_total(over),
        "remaining":currency.format_total(remaining)
    });
    // Preserve the full monthly summary. Only the list and its pagination
    // follow the filter, including saved targets with no charges this month.
    if let Some(mode) = params.get("budgetFilter") {
        match mode.as_str()? {
            "all" => {}
            "over" => rows.retain(|(_, spent, target, present)| *present && *spent > target.unwrap_or(0)),
            "within" => rows.retain(|(_, spent, target, present)| *present && *spent <= target.unwrap_or(0)),
            "untargeted" => rows.retain(|(_, _, _, present)| !*present),
            _ => return None,
        }
    }
    // Apply the same stale-page fence to the unfiltered list.
    if offset != 0 && offset >= rows.len() {
        return None;
    }
    let total = rows.len();
    let mut result = Vec::new();
    for (category, spent, target, present) in rows.into_iter().skip(offset).take(50) {
        let effective_target = if present {
            Some(target.unwrap_or(0))
        } else {
            None
        };
        let overage = match effective_target {
            Some(n) if spent > n => Some(
                spent
                    .checked_sub(n)
                    .filter(|v| *v <= 9_007_199_254_740_991)?,
            ),
            _ => None,
        };
        result.push(json!({"category":category,"spentMinor":spent,"targetMinor":target,"targetPresent":present,"overageMinor":overage}));
    }
    let mut result = json!({"revision":params["revision"],"month":month,"currency":code,"total":total,"rows":result,"summary":summary});
    if let Some(mode) = params.get("budgetFilter") {
        result["budgetFilter"] = mode.clone();
        result["allCategories"] = json!(all_categories);
    }
    (serde_json::to_vec(&result).ok()?.len() <= 512 * 1024).then_some(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choice_target_filter_pages_only_matching_case_distinct_categories() {
        let categories: Vec<_> = (0..18).map(|i| json!({
            "category": format!("Food {i:02}"), "amountMinor": 20
        })).chain([json!({"category":"food 00","amountMinor":20})]).collect();
        let summary = json!({"categories": categories});
        let raw = format!("{{{}}}", (0..18)
            .map(|i| format!("\"USD:Food {i:02}\":10"))
            .collect::<Vec<_>>().join(","));
        let page = |offset| {
            let budgets = serde_json::from_str(&raw).unwrap();
            let params = json!({"revision":4,"offset":offset,
                "choice":{"query":"FOOD","mode":"targeted"}});
            merge(&summary, budgets, &params, "USD", "2026-11").unwrap()
        };
        let first = page(0);
        let last = page(16);
        assert_eq!(first["total"], 18);
        assert_eq!(first["rows"].as_array().unwrap().len(), 8);
        assert_eq!(last["rows"].as_array().unwrap().len(), 2);
        assert_eq!(last["rows"][1]["category"], "Food 17");
        assert!(last["nextOffset"].is_null());
        assert_eq!(first["choice"], last["choice"]);
    }

    #[test]
    fn choice_search_pages_preserve_category_identity_and_filters() {
        let categories: Vec<_> = (0..19).map(|i| json!({
            "category": format!("Food {i:02}"), "amountMinor": i
        })).collect();
        let summary = json!({"categories": categories});
        let page = |offset| {
            let budgets = serde_json::from_str(r#"{"USD:Food 09":5}"#).unwrap();
            let params = json!({"revision":4,"offset":offset,
                "choice":{"query":"food","mode":"all"}});
            merge(&summary, budgets, &params, "USD", "2026-11").unwrap()
        };
        let first = page(0);
        let second = page(8);
        let last = page(16);
        assert_eq!(first["nextOffset"], 8);
        assert_eq!(second["previousOffset"], 0);
        assert_eq!(second["rows"][1]["category"], "Food 09");
        assert_eq!(second["rows"][1]["targetMinor"], 5);
        assert_eq!(last["rows"].as_array().unwrap().len(), 3);
        assert!(last["nextOffset"].is_null());
        assert_eq!(first["choice"], last["choice"]);
        assert_eq!(first["total"], last["total"]);
    }

    #[test]
    fn legacy_budget_targets_validate_original_numeric_tokens() {
        let summary = json!({"categories":[]});
        let params = json!({"revision":4,"offset":0});
        for raw in [r#"{"USD:Food":500.00000000000000001}"#, r#"{"USD:Food":9007199254740991.1}"#] {
            let budgets = serde_json::from_str(raw).unwrap();
            assert!(merge(&summary, budgets, &params, "USD", "2026-11").is_none());
        }
        for raw in [r#"{"USD:Food":500.000e0}"#, r#"{"USD:Food":-0.0}"#, r#"{"USD:Food":null}"#] {
            let budgets = serde_json::from_str(raw).unwrap();
            assert!(merge(&summary, budgets, &params, "USD", "2026-11").is_some());
        }
    }
    #[test]
    fn budget_status_filters_keep_month_summary_and_page_all_matches() {
        let mut categories = vec![
            json!({"category":"Over","amountMinor":101}),
            json!({"category":"Exact","amountMinor":100}),
            json!({"category":"Refund","amountMinor":-50}),
        ];
        for index in 0..51 {
            categories.push(json!({"category":format!("Other {index}"),"amountMinor":25}));
        }
        let summary = json!({"categories":categories});
        let read = |mode: &str, offset: usize| {
            let budgets = serde_json::from_str(
                r#"{"USD:Over":100,"USD:Exact":100,"USD:Refund":0,"USD:Unused":null}"#
            ).unwrap();
            let params = json!({"revision":4,"offset":offset,"budgetFilter":mode});
            merge(&summary, budgets, &params, "USD", "2026-11")
        };
        let all = read("all", 0).unwrap();
        assert_eq!(all["total"], 55);
        assert_eq!(all["summary"]["targets"], 4);
        assert_eq!(all["summary"]["overCount"], 1);
        let over = read("over", 0).unwrap();
        assert_eq!(over["total"], 1);
        assert_eq!(over["rows"][0]["category"], "Over");
        let within = read("within", 0).unwrap();
        assert_eq!(within["total"], 3);
        assert_eq!(within["rows"][0]["category"], "Exact");
        assert_eq!(within["rows"][1]["category"], "Refund");
        assert_eq!(within["rows"][2]["category"], "Unused");
        let last = read("untargeted", 50).unwrap();
        assert_eq!(last["total"], 51);
        assert_eq!(last["rows"][0]["category"], "Other 50");
        for page in [over, within, last] {
            assert_eq!(page["allCategories"], 55);
            assert_eq!(page["summary"], all["summary"]);
        }
        assert!(read("over", 50).is_none());
        assert!(read("unknown", 0).is_none());
    }

    #[test]
    fn categories_then_saved_keys_keep_order_and_zero_targets() {
        let raw = br#"{"version":1,"revision":4,"config":null,"link":null,"items":[{"source":"csv"}],"accounts":[],"transactions":[{"accountId":"a","date":"2026-11-03","merchant":"X","amountMinor":125,"currency":"USD","category":"Food","flow":"expense","pending":false}],"budgets":{"EUR:Other":10,"USD:Zulu":0,"USD:Food":100,"USD:Alpha":null},"opaque":"\ud800"}"#;
        let params = json!({"revision":4,"currency":"USD","month":"2026-11"});
        let result = project(Some(raw), &params, "2026-11-30", 2).unwrap();
        assert_eq!(
            result["rows"],
            json!([
                {"category":"Food","spentMinor":125,"targetMinor":100,"targetPresent":true,"overageMinor":25},
                {"category":"Zulu","spentMinor":0,"targetMinor":0,"targetPresent":true,"overageMinor":null},
                {"category":"Alpha","spentMinor":0,"targetMinor":null,"targetPresent":true,"overageMinor":null}
            ])
        );
        assert!(
            project(
                Some(raw),
                &json!({"revision":5,"currency":"USD","month":"2026-11"}),
                "2026-11-30",
                2
            )
            .is_none()
        );
    }
    #[test]
    fn pages_preserve_saved_insertion_order_and_duplicate_last_value() {
        let mut budgets = String::from(r#""USD:000":1,"USD:000":7"#);
        for index in 1..=55 {
            budgets.push_str(&format!(r#","USD:{index:03}":{index}"#));
        }
        budgets.push_str(r#","EUR:\ud800":9"#);
        let raw = format!(
            r#"{{"version":1,"revision":4,"config":null,"link":null,"items":[],"accounts":[],"transactions":[],"budgets":{{{budgets}}}}}"#
        );
        let first = project(
            Some(raw.as_bytes()),
            &json!({"revision":4,"currency":"USD","month":"2026-11","offset":0}),
            "2026-11-30",
            2,
        )
        .unwrap();
        let second = project(
            Some(raw.as_bytes()),
            &json!({"revision":4,"currency":"USD","month":"2026-11","offset":50}),
            "2026-11-30",
            2,
        )
        .unwrap();
        assert_eq!(first["total"], 56);
        assert_eq!(first["rows"].as_array().unwrap().len(), 50);
        assert_eq!(first["rows"][0]["category"], "000");
        assert_eq!(first["rows"][0]["targetMinor"], 7);
        assert_eq!(second["rows"].as_array().unwrap().len(), 6);
        assert_eq!(second["rows"][0]["category"], "050");
        let bad = raw.replace(r#"EUR:\ud800"#, r#"USD:\ud800"#);
        assert!(
            project(
                Some(bad.as_bytes()),
                &json!({"revision":4,"currency":"USD","month":"2026-11"}),
                "2026-11-30",
                2
            )
            .is_none()
        );
    }
    #[test]
    fn normalized_provider_retains_budget_insertion_order() {
        let ledger: Value = serde_json::from_str(r#"{"version":1,"revision":1,"items":[{"source":"plaid"}],"accounts":[{"type":"depository","currency":"USD","balanceMinor":0}],"transactions":[],"budgets":{"USD:Zulu":0,"USD:Alpha":100}}"#).unwrap();
        let params = json!({"revision":1,"currency":"USD","month":"2026-11","offset":0});
        let result = from_normalized(&ledger, &params, "2026-11-30", 2).unwrap();
        assert_eq!(result["rows"][0]["category"], "Zulu");
        assert_eq!(result["rows"][1]["category"], "Alpha");
        let mut stale = params.clone();
        stale["revision"] = json!(2);
        assert!(from_normalized(&ledger, &stale, "2026-11-30", 2).is_none());
    }
    #[test]
    fn budget_pages_reject_invalid_and_stale_offsets() {
        let summary = json!({"categories":[{"category":"Food","amountMinor":20}]});
        let read = |offset: Value| {
            merge(&summary, serde_json::from_str("{}").unwrap(),
                &json!({"revision":4,"offset":offset}), "USD", "2026-11")
        };
        assert!(read(json!(0)).is_some());
        for offset in [json!(-1), json!("0"), json!(1.5), json!(1), json!(50)] {
            assert!(read(offset).is_none());
        }
    }

}
