use super::budget::{field, Members};
use serde_json::{json, value::RawValue, Value};

fn string(row: &Members<'_>, key: &str) -> Option<String> {
    serde_json::from_str(field(row, key).ok()?.get()).ok()
}
fn bounded(s: &str, max: usize) -> bool {
    s.encode_utf16().count() <= max && !s.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
}
fn timestamp(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 24
        && b.is_ascii()
        && musebench_core::finance::date::finance_date(&Value::String(value[..10].into())).is_ok()
        && b[10] == b'T'
        && b[13] == b':'
        && b[16] == b':'
        && b[19] == b'.'
        && b[23] == b'Z'
        && [11, 12, 14, 15, 17, 18, 20, 21, 22]
            .iter()
            .all(|i| b[*i].is_ascii_digit())
        && &value[11..13] <= "23"
        && &value[14..16] <= "59"
        && &value[17..19] <= "59"
}
fn optional_time(row: &Members<'_>, key: &str) -> Option<Value> {
    let Ok(raw) = field(row, key) else { return Some(Value::Null) };
    if raw.get() == "null" {
        return Some(Value::Null);
    }
    let value: String = serde_json::from_str(raw.get()).ok()?;
    timestamp(&value).then_some(Value::String(value))
}
fn balance(row: &Members<'_>) -> Option<Value> {
    let Ok(raw) = field(row, "balanceMinor") else { return Some(Value::Null) };
    if raw.get() == "null" {
        return Some(Value::Null);
    }
    // Check the raw JSON token before conversion: a fractional amount near
    // the f64 precision boundary can otherwise round into an integer.
    let (n, negative_zero) = super::transactions::activity::exact_minor(raw, 9_007_199_254_740_991)?;
    if negative_zero { return None; }
    Some(json!(n))
}
fn array<'a>(ledger: &Members<'a>, key: &str) -> Option<Vec<&'a RawValue>> {
    serde_json::from_str(field(ledger, key).ok()?.get()).ok()
}

// Called only within the protected cold reader after version, config, owner,
// semantic basis and revision checks. Inventory validates source/account links
// and limits while ignoring opaque fields; this projection reads public fields
// explicitly and never deserializes private ledger contents into a Value.
pub(super) fn project(plain: Option<&[u8]>, revision: i64, offset: usize) -> Option<Value> {
    const PAGE: usize = 20;
    super::source_inventory::project(plain, false)?;
    let mut rows = Vec::new();
    if let Some(plain) = plain {
        let ledger: Members<'_> = serde_json::from_slice(plain).ok()?;
        let raw_revision = field(&ledger, "revision").ok()?;
        let (stored, negative_zero) = super::transactions::activity::exact_minor(raw_revision, 9_007_199_254_740_991)?;
        if negative_zero || stored != revision {
            return None;
        }
        let items = array(&ledger, "items")?;
        let accounts = array(&ledger, "accounts")?;
        for raw in items {
            let item: Members<'_> = serde_json::from_str(raw.get()).ok()?;
            let id = string(&item, "id")?;
            let institution = string(&item, "institution")?;
            let source_kind = string(&item, "source")?;
            let status = string(&item, "status")?;
            if !bounded(&institution, 180) || source_kind != "csv" || status != "imported" {
                return None;
            }
            let source = json!({"id":id,"institution":institution,"source":source_kind,"status":status,"lastSync":optional_time(&item,"lastSync")?});
            let mut found = false;
            for raw_account in &accounts {
                let account: Members<'_> = serde_json::from_str(raw_account.get()).ok()?;
                if string(&account, "itemId")? != id {
                    continue;
                }
                let name = string(&account, "name")?;
                let mask = match field(&account, "mask") {
                    Ok(raw) if raw.get() != "null" => string(&account, "mask")?,
                    _ => String::new(),
                };
                let kind = string(&account, "type")?;
                if !bounded(&name, 180)
                    || kind != "imported"
                    || mask.len() > 4
                    || !mask.bytes().all(|b| b.is_ascii_digit())
                {
                    return None;
                }
                found = true;
                rows.push(json!({"source":source,"account":{
                    "id":string(&account,"id")?,"name":name,"mask":mask,"type":kind,
                    "currency":string(&account,"currency")?,"balanceMinor":balance(&account)?,
                    "balanceAt":optional_time(&account,"balanceAt")?
                }}));
            }
            if !found {
                rows.push(json!({"source":source,"account":null}));
            }
        }
    } else if revision != 0 {
        return None;
    }
    let total = rows.len();
    if offset > total {
        return None;
    }
    let end = offset.saturating_add(PAGE).min(total);
    Some(json!({"revision":revision,"offset":offset,"total":total,
        "nextOffset":if end < total { Some(end) } else { None },"rows":&rows[offset..end]}))
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn ledger() -> Value {
        json!({"version":1,"revision":7,"clientUserId":"client","config":null,"link":null,
            "items":[{"id":"one","source":"csv","institution":"First","status":"imported","lastSync":"2026-11-01T10:30:00.000Z","error":null},
                     {"id":"empty","source":"csv","institution":"Empty","status":"imported","lastSync":null,"error":null}],
            "accounts":[],"transactions":[],"budgets":{}})
    }
    fn account(id: usize) -> Value {
        json!({"id":format!("a{id}"),"itemId":"one","name":format!("Account {id}"),"mask":"","type":"imported","currency":"USD","balanceMinor":null,"balanceAt":null})
    }
    #[test]
    fn account_balances_check_raw_minor_units_without_rounding() {
        let read = |token: &str| {
            let text = format!(r#"{{"balanceMinor":{token}}}"#);
            let record: Members<'_> = serde_json::from_str(&text).unwrap();
            balance(&record)
        };
        for token in ["12", "12.000", "1200e-2"] {
            assert_eq!(read(token), Some(json!(12)), "{token}");
        }
        assert_eq!(read("9007199254740991"), Some(json!(9007199254740991_i64)));
        assert_eq!(read("null"), Some(Value::Null));
        for token in ["1.0000000000000001", "9007199254740990.9", "1e-400",
            "9007199254740992", "-0.0", "1.5"] {
            assert_eq!(read(token), None, "{token}");
        }
    }

    #[test]
    fn pages_preserve_order_balances_and_empty_sources_without_private_fields() {
        let mut input = ledger();
        input["accounts"] = (0..21).map(account).collect();
        input["accounts"][0]["mask"] = "0428".into();
        input["accounts"][0]["balanceMinor"] = 12345.into();
        input["accounts"][0]["balanceAt"] = "2026-11-01T10:30:00.000Z".into();
        input["items"][0]["accessToken"] = "secret".into();
        input["accounts"][0]["opaque"] = "hidden".into();
        let bytes = serde_json::to_vec(&input).unwrap();
        let a = project(Some(&bytes), 7, 0).unwrap();
        assert_eq!(a["total"], 22);
        assert_eq!(a["nextOffset"], 20);
        assert_eq!(a["rows"][0]["account"]["name"], "Account 0");
        assert_eq!(a["rows"][0]["account"]["mask"], "0428");
        assert_eq!(a["rows"][0]["account"]["balanceMinor"], 12345);
        assert_eq!(
            a["rows"][0]["account"]["balanceAt"],
            "2026-11-01T10:30:00.000Z"
        );
        assert!(a["rows"][1]["account"]["balanceMinor"].is_null());
        assert!(!a.to_string().contains("secret") && !a.to_string().contains("hidden"));
        let b = project(Some(&bytes), 7, 20).unwrap();
        assert_eq!(b["rows"][0]["account"]["name"], "Account 20");
        assert_eq!(b["rows"][1]["source"]["institution"], "Empty");
        assert!(b["rows"][1]["account"].is_null());
        assert!(b["nextOffset"].is_null());
        assert!(project(Some(&bytes), 7, 23).is_none());
        assert!(project(Some(&bytes), 8, 0).is_none());
    }
    #[test]
    fn account_pages_can_be_revisited_without_losing_source_context() {
        let mut input = ledger();
        input["accounts"] = (0..41).map(account).collect();
        let bytes = serde_json::to_vec(&input).unwrap();
        let first = project(Some(&bytes), 7, 0).unwrap();
        let second_offset = first["nextOffset"].as_u64().unwrap() as usize;
        let second = project(Some(&bytes), 7, second_offset).unwrap();
        let third_offset = second["nextOffset"].as_u64().unwrap() as usize;
        let third = project(Some(&bytes), 7, third_offset).unwrap();
        assert_eq!((second_offset, third_offset), (20, 40));
        assert_eq!(third["rows"][0]["account"]["id"], "a40");
        assert_eq!(third["rows"][1]["source"]["id"], "empty");
        assert!(third["rows"][1]["account"].is_null());
        assert!(third["nextOffset"].is_null());
        assert_eq!(project(Some(&bytes), 7, third_offset - 20).unwrap(), second);
        assert_eq!(project(Some(&bytes), 7, second_offset - 20).unwrap(), first);
    }

    #[test]
    fn malformed_or_unrecognized_public_fields_fail_closed() {
        let mut input = ledger();
        input["accounts"] = vec![account(0)].into();
        input["accounts"][0]["itemId"] = "missing".into();
        assert!(project(Some(&serde_json::to_vec(&input).unwrap()), 7, 0).is_none());
        input["accounts"][0]["itemId"] = "one".into();
        input["accounts"][0]["balanceMinor"] = 1.5.into();
        assert!(project(Some(&serde_json::to_vec(&input).unwrap()), 7, 0).is_none());
        input["accounts"][0]["balanceMinor"] = Value::Null;
        input["accounts"][0]["mask"] = "secret".into();
        assert!(project(Some(&serde_json::to_vec(&input).unwrap()), 7, 0).is_none());
        assert_eq!(project(None, 0, 0).unwrap()["total"], 0);
        assert!(project(None, 1, 0).is_none());
    }
}

#[cfg(test)]
#[test]
fn account_revision_never_rounds_fractional_tokens() {
    let input = ledger_for_revision_test();
    let text = input.replace(r#""revision":7"#, r#""revision":7.0000000000000001"#);
    assert!(project(Some(text.as_bytes()), 7, 0).is_none());
    assert!(project(Some(input.as_bytes()), 7, 0).is_some());
}

#[cfg(test)]
fn ledger_for_revision_test() -> String {
    serde_json::to_string(&tests::ledger()).unwrap()
}
