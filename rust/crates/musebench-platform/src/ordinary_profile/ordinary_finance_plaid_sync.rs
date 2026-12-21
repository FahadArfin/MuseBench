// Original per-item sync semantics over the explicitly admitted runtime owner.
// No networking, credentials or storage authority is created in this module.
use super::plaid_runtime::{PlaidEndpoint, PlaidError, ProviderSession};
use musebench_core::finance::{
    money::money_minor, ordinary_amount::OrdinaryCurrency, CurrencyRuntime, FinanceError,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

struct Currency<'a> {
    code: &'a str,
    digits: u8,
}
impl CurrencyRuntime for Currency<'_> {
    fn digits(&self, code: &str) -> Result<u8, FinanceError> {
        if code == self.code {
            Ok(self.digits)
        } else {
            Err(FinanceError::unavailable_format())
        }
    }
    fn format_minor(&self, _: f64, _: &str) -> Result<String, FinanceError> {
        Err(FinanceError::unavailable_format())
    }
}
fn text(value: &Value) -> Result<&str, PlaidError> {
    value.as_str().ok_or_else(PlaidError::invalid)
}
fn id(value: &Value) -> Result<&str, PlaidError> {
    let s = text(value)?;
    if s.is_empty() || s.encode_utf16().count() > 250 || s.chars().any(|c| c <= '\u{1f}') {
        return Err(PlaidError::local("Invalid finance identity."));
    }
    Ok(s)
}
fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
fn default_field<'a>(row: &'a Value, key: &str, default: &'a str) -> Result<&'a str, PlaidError> {
    match row.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) if !truthy(v) => Ok(default),
        Some(v) => text(v),
    }
}
fn js_space(c: char) -> bool {
    matches!(c,'\u{0009}'..='\u{000d}'|'\u{0020}'|'\u{00a0}'|'\u{1680}'|'\u{2000}'..='\u{200a}'|'\u{2028}'|'\u{2029}'|'\u{202f}'|'\u{205f}'|'\u{3000}'|'\u{feff}')
}
fn clean(s: &str, max: usize) -> Result<String, PlaidError> {
    let replaced: String = s
        .chars()
        .map(|c| {
            if c <= '\u{1f}' || c == '\u{7f}' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let trimmed = replaced.trim_matches(js_space);
    let mut end = trimmed.len();
    let mut units = 0;
    for (i, c) in trimmed.char_indices() {
        let next = units + c.len_utf16();
        if next > max {
            if units < max {
                return Err(PlaidError::invalid());
            }
            end = i;
            break;
        }
        units = next;
    }
    Ok(trimmed[..end].to_owned())
}
fn amount(value: &Value, code: &str) -> Result<i64, PlaidError> {
    let currency = OrdinaryCurrency::for_code(code)
        .ok_or_else(|| PlaidError::local("Use a three-letter currency such as USD."))?;
    money_minor(
        value,
        code,
        &Currency {
            code,
            digits: currency.digits,
        },
    )
    .map_err(|error| match error.message.as_str() {
        "Enter a plain decimal amount without thousands separators." => {
            PlaidError::local("Enter a plain decimal amount without thousands separators.")
        }
        "Amount has too many decimal places for its currency." => {
            PlaidError::local("Amount has too many decimal places for its currency.")
        }
        "Amount is outside the supported range." => {
            PlaidError::local("Amount is outside the supported range.")
        }
        "Use a three-letter currency such as USD." => {
            PlaidError::local("Use a three-letter currency such as USD.")
        }
        _ => PlaidError::invalid(),
    })
}
fn account(value: &Value, item: &str, at: &str) -> Result<Value, PlaidError> {
    let code = value["balances"]["iso_currency_code"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| PlaidError::local("An account has no supported ISO currency."))?;
    let balance = match value["balances"].get("current") {
        None | Some(Value::Null) => Value::Null,
        Some(n) => json!(amount(n, code)?),
    };
    // Original validates the code even when the balance is missing.
    OrdinaryCurrency::for_code(code)
        .ok_or_else(|| PlaidError::local("Use a three-letter currency such as USD."))?;
    let name = clean(default_field(value, "name", "Account")?, 180)?;
    let mask = match value.get("mask").and_then(Value::as_str) {
        Some(s) if (1..=4).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit()) => s,
        _ => "",
    };
    let kind = match value.get("type") {
        None | Some(Value::Null) => "",
        Some(v) => text(v)?,
    };
    Ok(
        json!({"id":format!("{item}:{}",id(&value["account_id"])?),"itemId":item,"name":name,"mask":mask,"type":clean(kind,30)?,"currency":code,"balanceMinor":balance,"balanceAt":at}),
    )
}
fn category(raw: &str) -> Result<String, PlaidError> {
    let normalized =
        clean(if raw.is_empty() { "Uncategorized" } else { raw }, 80)?.replace('_', " ");
    let normalized = musebench_core::history_find::js_lowercase(&normalized);
    let mut out = String::new();
    let mut prior_word = false;
    for c in normalized.chars() {
        let word = c.is_ascii_alphanumeric() || c == '_';
        if word && !prior_word {
            out.push(c.to_ascii_uppercase());
        } else {
            out.push(c);
        }
        prior_word = word;
    }
    Ok(out)
}
fn transaction(value: &Value, item: &str) -> Result<Value, PlaidError> {
    let code = value["iso_currency_code"]
        .as_str()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| PlaidError::local("A transaction has no supported ISO currency."))?;
    let value_amount = amount(&value["amount"], code)?;
    let primary = match value["personal_finance_category"].get("primary") {
        None | Some(Value::Null) => "",
        Some(v) => text(v)?,
    };
    let detail = match value["personal_finance_category"].get("detailed") {
        None | Some(Value::Null) => "",
        Some(v) => text(v)?,
    };
    let flow = if matches!(primary, "TRANSFER_IN" | "TRANSFER_OUT")
        || detail.contains("CREDIT_CARD_PAYMENT")
    {
        "transfer"
    } else if primary == "INCOME" {
        "income"
    } else if value_amount < 0 {
        "refund"
    } else {
        "expense"
    };
    if flow == "income" && value_amount > 0 {
        return Err(PlaidError::local(
            "A transaction has an inconsistent income sign.",
        ));
    }
    let merchant = if value.get("merchant_name").is_some_and(truthy) {
        text(&value["merchant_name"])?
    } else {
        default_field(value, "name", "Transaction")?
    };
    let category_value = if primary.is_empty() {
        match value.get("category") {
            None | Some(Value::Null) => "",
            Some(Value::Array(a)) => match a.first() {
                None | Some(Value::Null) => "",
                Some(v) if !truthy(v) => "",
                Some(v) => text(v)?,
            },
            _ => return Err(PlaidError::invalid()),
        }
    } else {
        primary
    };
    let category = category(category_value)?;
    let date = musebench_core::finance::date::finance_date(&value["date"])
        .map_err(|_| PlaidError::local("Dates must be valid YYYY-MM-DD dates."))?;
    Ok(
        json!({"id":format!("{item}:{}",id(&value["transaction_id"])?),"itemId":item,"accountId":format!("{item}:{}",id(&value["account_id"])?),"date":date,"merchant":clean(merchant,180)?,"amountMinor":value_amount,"currency":code,"category":category,"flow":flow,"pending":value["pending"]==true}),
    )
}
struct Changes {
    cursor: String,
    added: Vec<Value>,
    modified: Vec<Value>,
    removed: Vec<Value>,
}
fn pages(session: &ProviderSession<'_>, item: &Value) -> Result<Changes, PlaidError> {
    let initial = default_field(item, "cursor", "")?;
    let access = text(&item["accessToken"])?;
    for attempt in 0..3 {
        let mut cursor = initial.to_owned();
        let mut seen = HashSet::from([cursor.clone()]);
        let (mut added, mut modified, mut removed) = (Vec::new(), Vec::new(), Vec::new());
        let mut retry = false;
        for _ in 0..100 {
            let mut params = json!({"access_token":access,"count":500});
            if !cursor.is_empty() {
                params["cursor"] = json!(cursor);
            }
            let page = match session.call(PlaidEndpoint::TransactionsSync, params) {
                Ok(v) => v,
                Err(e)
                    if !e.integrity()
                        && e.code == "TRANSACTIONS_SYNC_MUTATION_DURING_PAGINATION"
                        && attempt < 2 =>
                {
                    retry = true;
                    break;
                }
                Err(e) => return Err(e),
            };
            let a = page["added"]
                .as_array()
                .ok_or_else(|| PlaidError::local("Plaid returned invalid pagination data."))?;
            let m = page["modified"]
                .as_array()
                .ok_or_else(|| PlaidError::local("Plaid returned invalid pagination data."))?;
            let r = page["removed"]
                .as_array()
                .ok_or_else(|| PlaidError::local("Plaid returned invalid pagination data."))?;
            let more = page["has_more"]
                .as_bool()
                .ok_or_else(|| PlaidError::local("Plaid returned invalid pagination data."))?;
            let next = page["next_cursor"]
                .as_str()
                .ok_or_else(|| PlaidError::local("Plaid returned invalid pagination data."))?;
            if next.encode_utf16().count() > 1000 {
                return Err(PlaidError::local("Plaid returned invalid pagination data."));
            }
            if added.len() + modified.len() + removed.len() + a.len() + m.len() + r.len() > 50000 {
                return Err(PlaidError::local(
                    "Too many transaction updates in one sync.",
                ));
            }
            added.extend(a.iter().cloned());
            modified.extend(m.iter().cloned());
            removed.extend(r.iter().cloned());
            if next.is_empty()
                && (more
                    || !cursor.is_empty()
                    || !added.is_empty()
                    || !modified.is_empty()
                    || !removed.is_empty())
            {
                return Err(PlaidError::local("Plaid returned invalid pagination data."));
            }
            cursor = next.to_owned();
            if !more {
                return Ok(Changes {
                    cursor,
                    added,
                    modified,
                    removed,
                });
            }
            if !seen.insert(cursor.clone()) {
                return Err(PlaidError::local("Plaid repeated a pagination cursor."));
            }
        }
        if !retry {
            return Err(PlaidError::local(
                "Plaid pagination exceeded the supported limit.",
            ));
        }
    }
    Err(PlaidError::local(
        "Transactions changed during sync. Try again.",
    ))
}
fn perform(
    session: &mut ProviderSession<'_>,
    ledger: &Value,
    item: &Value,
    item_id: &str,
) -> Result<Value, PlaidError> {
    let response = session.call(
        PlaidEndpoint::AccountsGet,
        json!({"access_token":text(&item["accessToken"])?}),
    )?;
    let rows = response["accounts"]
        .as_array()
        .ok_or_else(|| PlaidError::local("Plaid account data is unavailable."))?;
    let changes = pages(session, item)?;
    let now = session.now();
    let accounts = rows
        .iter()
        .map(|v| account(v, item_id, &now))
        .collect::<Result<Vec<_>, _>>()?;
    let account_ids: HashSet<String> = accounts
        .iter()
        .map(|v| v["id"].as_str().unwrap().to_owned())
        .collect();
    let mut ordered: Vec<Option<Value>> = Vec::new();
    let mut indexes = HashMap::<String, usize>::new();
    for row in ledger["transactions"]
        .as_array()
        .ok_or_else(PlaidError::invalid)?
    {
        if row["itemId"] == item_id && !account_ids.contains(text(&row["accountId"])?) {
            continue;
        }
        let key = text(&row["id"])?.to_owned();
        if let Some(&i) = indexes.get(&key) {
            ordered[i] = Some(row.clone());
        } else {
            indexes.insert(key, ordered.len());
            ordered.push(Some(row.clone()));
        }
    }
    let remove = |key: &str, rows: &mut Vec<Option<Value>>, index: &mut HashMap<String, usize>| {
        if let Some(i) = index.remove(key) {
            rows[i] = None;
        }
    };
    for row in &changes.removed {
        remove(
            &format!("{item_id}:{}", id(&row["transaction_id"])?),
            &mut ordered,
            &mut indexes,
        );
    }
    for row in changes.added.iter().chain(&changes.modified) {
        let next = transaction(row, item_id)?;
        if !account_ids.contains(text(&next["accountId"])?) {
            return Err(PlaidError::local(
                "Transaction refers to an unavailable account.",
            ));
        }
        if row.get("pending_transaction_id").is_some_and(truthy) {
            remove(
                &format!("{item_id}:{}", id(&row["pending_transaction_id"])?),
                &mut ordered,
                &mut indexes,
            );
        }
        let key = text(&next["id"])?.to_owned();
        if let Some(&i) = indexes.get(&key) {
            ordered[i] = Some(next);
        } else {
            indexes.insert(key, ordered.len());
            ordered.push(Some(next));
        }
    }
    let mut next = ledger.clone();
    next["transactions"] = json!(ordered.into_iter().flatten().collect::<Vec<_>>());
    let mut retained: Vec<_> = ledger["accounts"]
        .as_array()
        .ok_or_else(PlaidError::invalid)?
        .iter()
        .filter(|a| a["itemId"] != item_id)
        .cloned()
        .collect();
    retained.extend(accounts);
    next["accounts"] = json!(retained);
    let target = next["items"]
        .as_array_mut()
        .ok_or_else(PlaidError::invalid)?
        .iter_mut()
        .find(|v| v["id"] == item_id)
        .ok_or_else(PlaidError::invalid)?;
    target["status"] = json!(if changes.cursor.is_empty() {
        "preparing"
    } else {
        "connected"
    });
    target["cursor"] = json!(changes.cursor);
    target["lastSync"] = json!(now);
    target["error"] = Value::Null;
    Ok(next)
}
// Electron and native records store a message, not a reason code. Treat the
// entire string as untrusted. Only fixed categories leave the vault reader.
pub(super) fn saved_failure_reason(message: &str) -> &'static str {
    for (code, reason) in [
        ("ITEM_LOGIN_REQUIRED", "login"),
        ("ITEM_NOT_FOUND", "missing"),
        ("INVALID_CREDENTIALS", "credentials"),
        ("INVALID_LINK_TOKEN", "expiredLink"),
        ("PRODUCT_NOT_READY", "preparing"),
        ("RATE_LIMIT_EXCEEDED", "rateLimit"),
        ("INSTITUTION_DOWN", "unavailable"),
    ] {
        if message == PlaidError::provider(code).message() {
            return reason;
        }
    }
    if message == PlaidError::response_limit().message() {
        return "responseLimit";
    }
    match message {
        "Plaid connection is unavailable." | "Plaid request timed out." => "connection",
        "Transactions changed during sync. Try again." => "changed",
        "Too many transaction updates in one sync."
        | "Plaid pagination exceeded the supported limit." => "limit",
        "An account has no supported ISO currency."
        | "A transaction has no supported ISO currency."
        | "Use a three-letter currency such as USD." => "currency",
        "Enter a plain decimal amount without thousands separators."
        | "Amount has too many decimal places for its currency."
        | "Amount is outside the supported range." => "amount",
        "Plaid returned invalid pagination data."
        | "Plaid repeated a pagination cursor."
        | "Plaid account data is unavailable."
        | "Transaction refers to an unavailable account." => "incomplete",
        _ => "unknown",
    }
}

/// Each bank commits independently, matching the original save/error sequence.
pub(super) fn sync(session: &mut ProviderSession<'_>, ids: &[String]) -> Result<(), PlaidError> {
    let mut failure = None;
    for item_id in ids {
        let data = session.snapshot()?;
        let item = data["items"]
            .as_array()
            .ok_or_else(PlaidError::invalid)?
            .iter()
            .find(|v| v["id"] == *item_id && v["source"] == "plaid")
            .cloned()
            .ok_or_else(|| PlaidError::local("Choose a linked bank."))?;
        match perform(session, &data, &item, item_id).and_then(|next| session.save(next)) {
            Ok(()) => (),
            Err(error) => {
                if error.integrity() {
                    return Err(error);
                }
                let mut current = session.snapshot()?;
                let target = current["items"]
                    .as_array_mut()
                    .ok_or_else(PlaidError::invalid)?
                    .iter_mut()
                    .find(|v| v["id"] == *item_id && v["source"] == "plaid")
                    .ok_or_else(PlaidError::invalid)?;
                target["status"] = json!(if error.code == "ITEM_LOGIN_REQUIRED" {
                    "reconnect"
                } else {
                    "error"
                });
                target["error"] = json!(clean(error.message(), 250)?);
                session.save(current)?;
                failure = Some(error);
            }
        }
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_account_and_pending_transaction_normalization() {
        let a = json!({"account_id":"checking","name":"  Everyday ","mask":"0042","type":"depository","balances":{"iso_currency_code":"BHD","current":12.345}});
        assert_eq!(
            account(&a, "bank", "2026-11-30T12:00:00.000Z").unwrap(),
            json!({"id":"bank:checking","itemId":"bank","name":"Everyday","mask":"0042","type":"depository","currency":"BHD","balanceMinor":12345,"balanceAt":"2026-11-30T12:00:00.000Z"})
        );
        let t = json!({"transaction_id":"one","account_id":"checking","date":"2026-11-02","merchant_name":" Café\u{0001}Shop ","amount":-1.25,"iso_currency_code":"USD","personal_finance_category":{"primary":"FOOD_AND_DRINK","detailed":"OTHER"},"pending":true});
        assert_eq!(
            transaction(&t, "bank").unwrap(),
            json!({"id":"bank:one","itemId":"bank","accountId":"bank:checking","date":"2026-11-02","merchant":"Café Shop","amountMinor":-125,"currency":"USD","category":"Food And Drink","flow":"refund","pending":true})
        );
    }
    #[test]
    fn truncated_surrogate_boundary_declines_without_mutating() {
        let value = format!("{}🧪", "x".repeat(179));
        assert!(clean(&value, 180).is_err());
        assert_eq!(
            clean(&format!("{}🧪", "x".repeat(178)), 180)
                .unwrap()
                .encode_utf16()
                .count(),
            180
        );
    }
}

#[cfg(test)]
mod response_limit_projection_tests {
    use super::*;

    #[test]
    fn response_limit_is_a_fixed_saved_reason() {
        let message = PlaidError::response_limit().message();
        assert_eq!(saved_failure_reason(message), "responseLimit");
        assert_eq!(saved_failure_reason(&format!("{message} private")), "unknown");
    }
}
