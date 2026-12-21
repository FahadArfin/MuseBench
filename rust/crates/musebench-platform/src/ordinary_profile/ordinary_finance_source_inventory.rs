use super::budget::{Members, field};
use super::remove::{ACCOUNTS, ITEMS, LEDGER, TRANSACTIONS, exact_record};
use serde::Serialize;
use serde_json::{Value, json, value::RawValue};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Source {
    id: String,
    institution: String,
    currencies: BTreeSet<String>,
    account_count: usize,
    transaction_count: usize,
}
fn string(row: &Members<'_>, name: &str) -> Option<String> {
    serde_json::from_str(field(row, name).ok()?.get()).ok()
}
fn bounded(v: &str, max: usize) -> bool {
    v.encode_utf16().count() <= max && !v.bytes().any(|c| c.is_ascii_control())
}
fn identity(v: &str) -> bool {
    !v.is_empty() && bounded(v, 250)
}
fn currency(v: &str) -> bool {
    v.len() == 3 && v.bytes().all(|c| c.is_ascii_uppercase())
}
fn nil(row: &Members<'_>, name: &str) -> bool {
    field(row, name).is_ok_and(|v| v.get() == "null")
}
fn safe(raw: &RawValue) -> Option<i64> {
    let n = raw.get().parse::<f64>().ok()?;
    (n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0).then_some(n as i64)
}
// Migration must not accept a fractional stored amount merely because
// floating-point conversion rounds it to an integer. Integer-valued legacy
// decimal and exponent spellings remain accepted without rewriting bytes.
fn safe_money(raw: &RawValue) -> Option<i64> {
    super::transactions::activity::exact_minor(raw, 9_007_199_254_740_991).map(|(value, _)| value)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn finance_migration_money_rejects_fractional_rounding_but_keeps_integral_legacy_forms() {
    let parse = |value: &str| safe_money(&RawValue::from_string(value.to_owned()).unwrap());
    for token in ["12", "12.000", "1200e-2", "0.00120E+4"] {
        assert_eq!(parse(token), Some(12), "{token}");
    }
    for token in ["1.0000000000000001", "9007199254740990.9", "1e-400", "9007199254740992"] {
        assert_eq!(parse(token), None, "{token}");
    }
    assert_eq!(parse("-0.00"), Some(0));
    assert_eq!(parse("-9007199254740991"), Some(-9_007_199_254_740_991));
}

pub(super) fn date(date: &str) -> bool {
    musebench_core::finance::date::finance_date(&Value::String(date.to_owned())).is_ok()
}
// CSV writers use Date.toISOString(). Historical Date.parse input goes to the
// original reader for confirmation when it falls outside this canonical form.
pub(super) fn timestamp(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() == 24
        && b.is_ascii()
        && date(&v[..10])
        && b[10] == b'T'
        && b[13] == b':'
        && b[16] == b':'
        && b[19] == b'.'
        && b[23] == b'Z'
        && [11, 12, 14, 15, 17, 18, 20, 21, 22]
            .iter()
            .all(|i| b[*i].is_ascii_digit())
        && &v[11..13] <= "23"
        && &v[14..16] <= "59"
        && &v[17..19] <= "59"
}
fn array<'a>(ledger: &Members<'a>, name: &str, limit: usize) -> Option<Vec<&'a RawValue>> {
    let rows: Vec<&RawValue> = serde_json::from_str(field(ledger, name).ok()?.get()).ok()?;
    (rows.len() <= limit).then_some(rows)
}
fn safe_budgets(raw: &RawValue) -> Option<usize> {
    let budgets: Members = serde_json::from_str(raw.get()).ok()?;
    if budgets.len() > 100 {
        return None;
    }
    for (key, v) in &budgets {
        let key = std::str::from_utf8(key).ok()?;
        let (code, category) = key.split_once(':')?;
        if !currency(code)
            || !super::direct::category_ok(category)
            || !(0..=1_000_000_000_000).contains(&safe_money(v)?)
        {
            return None;
        }
    }
    Some(budgets.len())
}

// Called only after cold-state authentication, full semantic comparison,
// version/config/link validation, and source/account/transaction limits.
pub(super) fn project(plain: Option<&[u8]>, clear: bool) -> Option<Value> {
    let Some(plain) = plain else {
        return Some(
            json!({"sources":[],"client":null,"counts":{"sourceCount":0,"accountCount":0,"transactionCount":0,"budgetCount":0}}),
        );
    };
    let ledger: Members = serde_json::from_slice(plain).ok()?;
    if safe(field(&ledger, "revision").ok()?)? < 0 {
        return None;
    }
    let mut slots = BTreeMap::new();
    let mut sources = Vec::new();
    for item in array(&ledger, "items", 16)? {
        let row: Members = serde_json::from_str(item.get()).ok()?;
        let id = string(&row, "id")?;
        let institution = string(&row, "institution")?;
        if !identity(&id)
            || !bounded(&institution, 180)
            || slots.insert(id.clone(), sources.len()).is_some()
            || string(&row, "source")? != "csv"
        {
            return None;
        }
        if clear
            && (!exact_record(&row, ITEMS)
                || string(&row, "status")? != "imported"
                || !nil(&row, "error")
                || !timestamp(&string(&row, "lastSync")?))
        {
            return None;
        }
        sources.push(Source {
            id,
            institution,
            currencies: Default::default(),
            account_count: 0,
            transaction_count: 0,
        });
    }
    let mut accounts = BTreeMap::new();
    for account in array(&ledger, "accounts", 100)? {
        let row: Members = serde_json::from_str(account.get()).ok()?;
        let id = string(&row, "id")?;
        let source = *slots.get(&string(&row, "itemId")?)?;
        let code = string(&row, "currency")?;
        if !identity(&id)
            || !currency(&code)
            || accounts.insert(id, (source, code.clone())).is_some()
        {
            return None;
        }
        if clear
            && (!exact_record(&row, ACCOUNTS)
                || string(&row, "type")? != "imported"
                || !bounded(&string(&row, "name")?, 180)
                || !string(&row, "mask")?.is_empty()
                || !nil(&row, "balanceMinor")
                || !nil(&row, "balanceAt"))
        {
            return None;
        }
        sources[source].account_count += 1;
        sources[source].currencies.insert(code);
    }
    let records = array(&ledger, "transactions", 25000)?;
    let mut identifiers = BTreeSet::new();
    for record in &records {
        let row: Members = serde_json::from_str(record.get()).ok()?;
        let source = *slots.get(&string(&row, "itemId")?)?;
        let (owner, code) = accounts.get(&string(&row, "accountId")?)?;
        if *owner != source {
            return None;
        }
        if clear {
            let id = string(&row, "id")?;
            if !exact_record(&row, TRANSACTIONS)
                || !identity(&id)
                || !identifiers.insert(id)
                || !date(&string(&row, "date")?)
                || !bounded(&string(&row, "merchant")?, 400)
                || !bounded(&string(&row, "category")?, 80)
                || safe_money(field(&row, "amountMinor").ok()?).is_none()
                || string(&row, "currency")? != *code
                || !matches!(
                    string(&row, "flow")?.as_str(),
                    "expense" | "income" | "refund" | "transfer"
                )
                || !matches!(field(&row, "pending").ok()?.get(), "true" | "false")
            {
                return None;
            }
        }
        sources[source].transaction_count += 1;
    }
    let (client, budgets) = if clear {
        let id = string(&ledger, "clientUserId")?;
        if !exact_record(&ledger, LEDGER) || !identity(&id) {
            return None;
        }
        (
            Some(id),
            Some(safe_budgets(field(&ledger, "budgets").ok()?)?),
        )
    } else {
        (None, None)
    };
    Some(
        json!({"counts":{"sourceCount":sources.len(),"accountCount":accounts.len(),"transactionCount":records.len(),"budgetCount":budgets},"sources":sources,"client":client}),
    )
}
