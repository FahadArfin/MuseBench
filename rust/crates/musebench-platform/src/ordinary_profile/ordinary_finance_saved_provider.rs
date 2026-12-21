use super::budget::{field, Members};
use serde_json::{json, value::RawValue, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SavedProviderFailure {
    Unsupported,
}

// This value must remain in the authenticated owner process. It contains only
// validated display/calculation fields; it is never a wire response itself.
pub(super) struct SavedProvider {
    ledger: Value,
    bank_failures: BTreeMap<String, &'static str>,
    has_linked_item: bool,
    environment: String,
    link: Option<SavedLinkStatus>,
}
#[derive(serde::Serialize)]
#[serde(rename_all="camelCase")]
struct SavedLinkStatus {
    expires_at: Option<String>,
    reconnect: bool,
    uncertain: bool,
    completed_exchanges: usize,
}
impl SavedProvider {
    pub(super) fn environment(&self) -> &str { &self.environment }
    pub(super) fn link_uncertain(&self) -> bool { self.link.as_ref().is_some_and(|l|l.uncertain) }
    pub(super) fn revision(&self) -> i64 {
        self.ledger["revision"].as_i64().unwrap()
    }
    pub(super) fn state(&self) -> Value {
        let accounts = self.ledger["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| json!({"id":a["id"],"name":a["name"],"currency":a["currency"]}))
            .collect::<Vec<_>>();
        // Only the validated environment crosses into the dashboard. A legacy
        // read-only record may have no configuration at all.
        let environment = match self.environment() {
            value @ ("sandbox" | "production") => Some(value),
            _ => None,
        };
        json!({"environment":environment,"revision":self.ledger["revision"],"accounts":accounts,"transactionCount":self.transactions().len(),"preparingCount":self.ledger["items"].as_array().unwrap().iter().filter(|i| i["status"] == "preparing").count(),"linkPending":self.link.is_some(),"linkUncertain":self.link_uncertain(),"link":self.link})
    }
    pub(super) fn can_configure(&self) -> bool {
        !self.has_linked_item && self.link.is_none()
    }
    pub(super) fn link_pending(&self) -> bool {
        self.link.is_some()
    }
    pub(super) fn calculation_ledger(&self) -> &Value {
        &self.ledger
    }
    pub(super) fn banks(&self) -> Option<Value> {
        let mut banks = Vec::new();
        for item in self.ledger["items"].as_array()? {
            if item["source"] != "plaid" {
                continue;
            }
            let mut bank = json!({
                "id":item["id"], "institution":item["institution"],
                "status":item["status"], "lastSync":item["lastSync"]
            });
            if let Some(reason) = self.bank_failures.get(item["id"].as_str()?) {
                bank["failureReason"] = json!(reason);
            }
            banks.push(bank);
        }
        Some(Value::Array(banks))
    }
    pub(super) fn transactions(&self) -> &[Value] {
        self.ledger["transactions"].as_array().unwrap()
    }
    pub(super) fn account_page(&self, offset: usize) -> Option<Value> {
        let mut rows = Vec::new();
        for source in self.ledger["items"].as_array()? {
            let mut found = false;
            for account in self.ledger["accounts"]
                .as_array()?
                .iter()
                .filter(|a| a["itemId"] == source["id"])
            {
                found = true;
                rows.push(json!({"source":source,"account":{"id":account["id"],"name":account["name"],"mask":account["mask"],"type":account["type"],"currency":account["currency"],"balanceMinor":account["balanceMinor"],"balanceAt":account["balanceAt"]}}));
            }
            if !found {
                rows.push(json!({"source":source,"account":null}));
            }
        }
        if offset > rows.len() {
            return None;
        }
        let end = offset.saturating_add(20).min(rows.len());
        Some(
            json!({"revision":self.ledger["revision"],"offset":offset,"total":rows.len(),"nextOffset":if end < rows.len() {Some(end)} else {None},"rows":&rows[offset..end]}),
        )
    }
}
fn text(row: &Members<'_>, name: &str, limit: usize, nonempty: bool) -> Option<String> {
    let raw = field(row, name).ok()?.get();
    // Every UTF-16 unit can occupy at most six bytes in a JSON string
    // (a \uXXXX escape); reject oversized tokens before allocating.
    if raw.len() > limit.saturating_mul(6).saturating_add(2) {
        return None;
    }
    let s: String = serde_json::from_str(raw).ok()?;
    if (nonempty && s.is_empty())
        || s.encode_utf16().count() > limit
        || s.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
    {
        return None;
    }
    Some(s)
}
// The original snapshot can contain unnamed historical accounts. Keep the
// public label separate from the original fields required for an export.
fn display_label(
    row: &Members<'_>,
    field_name: &str,
    fallback: &str,
    display_only: bool,
) -> Option<String> {
    if display_only && field(row, field_name).ok().is_none_or(|raw| raw.get() == "null") {
        return Some(fallback.to_owned());
    }
    let label = text(row, field_name, 180, false)?;
    if display_only && label.trim().is_empty() {
        Some(fallback.to_owned())
    } else {
        Some(label)
    }
}
fn raw_rows<'a>(row: &Members<'a>, name: &str, max: usize) -> Option<Vec<&'a RawValue>> {
    bounded_rows(field(row, name).ok()?.get(), max)
}
pub(super) fn bounded_rows(raw: &str, max: usize) -> Option<Vec<&RawValue>> {
    use serde::de::{DeserializeSeed, Error, SeqAccess, Visitor};
    struct Bounded(usize);
    impl<'de> DeserializeSeed<'de> for Bounded {
        type Value = Vec<&'de RawValue>;
        fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
            struct Rows(usize);
            impl<'de> Visitor<'de> for Rows {
                type Value = Vec<&'de RawValue>;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("a bounded array")
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                    let mut rows = Vec::new();
                    while let Some(raw) = seq.next_element::<&'de RawValue>()? {
                        if rows.len() == self.0 { return Err(A::Error::custom("too many rows")); }
                        rows.push(raw);
                    }
                    Ok(rows)
                }
            }
            deserializer.deserialize_seq(Rows(self.0))
        }
    }
    let mut decoder = serde_json::Deserializer::from_str(raw);
    let rows = Bounded(max).deserialize(&mut decoder).ok()?;
    decoder.end().ok()?;
    Some(rows)
}
// Preserve source key order while bounding both the token and entry count
// before materializing an object. Values remain borrowed until validation.
fn budget_rows(raw: &str) -> Option<Vec<(String, &RawValue)>> {
    use serde::de::{Error, MapAccess, Visitor};
    const MAX_BYTES: usize = 128 * 1024;
    const MAX_ENTRIES: usize = 100;
    if raw.len() > MAX_BYTES { return None; }
    struct Budgets;
    impl<'de> Visitor<'de> for Budgets {
        type Value = Vec<(String, &'de RawValue)>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a bounded budget object")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut rows: Vec<(String, &'de RawValue)> = Vec::new();
            let mut count = 0;
            while let Some(key) = map.next_key::<String>()? {
                if count == MAX_ENTRIES { return Err(A::Error::custom("too many budgets")); }
                count += 1;
                let value = map.next_value::<&'de RawValue>()?;
                // Match JSON object semantics: the last value wins without
                // changing the first occurrence's position.
                if let Some((_, previous)) = rows.iter_mut().find(|(k, _)| *k == key) {
                    *previous = value;
                } else {
                    rows.push((key, value));
                }
            }
            Ok(rows)
        }
    }
    let mut decoder = serde_json::Deserializer::from_str(raw);
    let rows = serde::de::Deserializer::deserialize_map(&mut decoder, Budgets).ok()?;
    decoder.end().ok()?;
    Some(rows)
}
pub(super) fn integer(raw: &RawValue) -> Option<i64> {
    let (n, negative_zero) = super::transactions::activity::exact_minor(raw, 9_007_199_254_740_991)?;
    (!negative_zero).then_some(n)
}
fn currency(s: &str) -> bool {
    s.len() == 3 && s.bytes().all(|c| c.is_ascii_uppercase())
}
fn time(row: &Members<'_>, name: &str, display_only: bool) -> Option<Value> {
    let Ok(raw) = field(row, name) else { return display_only.then_some(Value::Null) };
    if raw.get() == "null" {
        return Some(Value::Null);
    }
    if raw.get().len() > 24 * 6 + 2 {
        return None;
    }
    let s: String = serde_json::from_str(raw.get()).ok()?;
    let b = s.as_bytes();
    if b.len() != 24
        || !b.is_ascii()
        || musebench_core::finance::date::finance_date(&json!(&s[..10])).is_err()
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
        || b[19] != b'.'
        || b[23] != b'Z'
        || ![11, 12, 14, 15, 17, 18, 20, 21, 22]
            .iter()
            .all(|i| b[*i].is_ascii_digit())
        || &s[11..13] > "23"
        || &s[14..16] > "59"
        || &s[17..19] > "59"
    {
        return None;
    }
    Some(Value::String(s))
}
fn nullable_integer(row: &Members<'_>, name: &str, display_only: bool) -> Option<Value> {
    let Ok(raw) = field(row, name) else { return display_only.then_some(Value::Null) };
    if raw.get() == "null" {
        Some(Value::Null)
    } else {
        let n = integer(raw)?;
        (display_only || n.unsigned_abs() <= 100_000_000_000).then_some(json!(n))
    }
}
fn build(top: &Members<'_>, link: Option<SavedLinkStatus>, display_only: bool) -> Option<SavedProvider> {
    if field(top, "version").ok()?.get().parse::<f64>().ok()? != 1.0 {
        return None;
    }
    let revision = integer(field(top, "revision").ok()?)?;
    if revision < 0 {
        return None;
    }
    let mut items = Vec::new();
    let mut bank_failures = BTreeMap::new();
    let mut ids = BTreeMap::new();
    let mut has_provider = false;
    let raw_items = raw_rows(top, "items", 16)?;
    // Reserve all real names first, including later sources. A generated
    // display label must remain distinguishable from an existing name.
    let normalize_label = |label: &str| label.trim().to_lowercase();
    let mut reserved_labels = BTreeSet::new();
    if display_only {
        for raw in &raw_items {
            let row: Members = serde_json::from_str(raw.get()).ok()?;
            if let Ok(value) = field(&row, "institution") {
                if value.get() != "null" {
                    let label = text(&row, "institution", 180, false)?;
                    if !label.trim().is_empty() {
                        reserved_labels.insert(normalize_label(&label));
                    }
                }
            }
        }
    }
    for raw in raw_items {
        let row: Members = serde_json::from_str(raw.get()).ok()?;
        let id = text(&row, "id", 250, true)?;
        let source = text(&row, "source", 5, true)?;
        let mut ordinal = items.len() + 1;
        let fallback = loop {
            let label = format!("Unnamed source {ordinal}");
            if !display_only || !reserved_labels.contains(&normalize_label(&label)) {
                break label;
            }
            ordinal += 1;
        };
        let institution = display_label(&row, "institution", &fallback, display_only)?;
        if display_only {
            reserved_labels.insert(normalize_label(&institution));
        }
        let status = text(&row, "status", 30, true)?;
        if !matches!(
            (source.as_str(), status.as_str()),
            ("csv", "imported")
                | (
                    "plaid",
                    "syncing" | "connected" | "preparing" | "reconnect" | "error"
                )
        ) || ids.insert(id.clone(), source.clone()).is_some()
        {
            return None;
        }
        has_provider |= source == "plaid";
        if status == "error" {
            let message = field(&row, "error").ok()
                // At most 250 UTF-16 units, including fully escaped JSON.
                .filter(|raw| raw.get().len() <= 250 * 6 + 2)
                .and_then(|raw| serde_json::from_str::<String>(raw.get()).ok());
            let reason = super::plaid_sync::saved_failure_reason(message.as_deref().unwrap_or(""));
            bank_failures.insert(id.clone(), reason);
        } else if status == "reconnect" {
            bank_failures.insert(id.clone(), "login");
        }
        items.push(json!({"id":id,"source":source,"institution":institution,"status":status,"lastSync":time(&row,"lastSync",display_only)?}));
    }
    // Validate the shape without reading or copying any credential material.
    let config = field(top, "config").ok().map(|v| v.get());
    let environment = if matches!(config, None | Some("null")) {
        // The original reader allows omitted config/link. Never use this
        // projection to open a client, reconstruct credentials or edit CSVs.
        if !display_only || link.is_some()
            || (!has_provider && config.is_some() && field(top, "link").is_ok())
        {
            return None;
        }
        String::new()
    } else {
        let raw = config.filter(|s| s.starts_with('{'))?;
        let config: Members = serde_json::from_str(raw).ok()?;
        for key in ["clientId", "secret"] {
            let value = field(&config, key).ok()?;
            if !value.get().starts_with('"') {
                return None;
            }
        }
        let environment: String =
            serde_json::from_str(field(&config, "environment").ok()?.get()).ok()?;
        if !matches!(environment.as_str(), "sandbox" | "production") {
            return None;
        }
        environment
    };

    let mut accounts = Vec::new();
    let mut account_owners = BTreeMap::new();
    for raw in raw_rows(top, "accounts", 100)? {
        let row: Members = serde_json::from_str(raw.get()).ok()?;
        let id = text(&row, "id", 501, true)?;
        let owner = text(&row, "itemId", 250, true)?;
        let source = ids.get(&owner)?;
        let name = display_label(&row, "name", "Unnamed account", display_only)?;
        let mask = if display_only && field(&row, "mask").ok().is_none_or(|v| v.get() == "null") {
            String::new()
        } else {
            text(&row, "mask", 4, false)?
        };
        let kind = text(&row, "type", 30, false)?;
        let code = text(&row, "currency", 3, true)?;
        if !currency(&code)
            || !mask.bytes().all(|c| c.is_ascii_digit())
            || (source == "csv" && kind != "imported")
            || account_owners.insert(id.clone(), owner.clone()).is_some()
        {
            return None;
        }
        accounts.push(json!({"id":id,"itemId":owner,"name":name,"mask":mask,"type":kind,"currency":code,"balanceMinor":nullable_integer(&row,"balanceMinor",display_only)?,"balanceAt":time(&row,"balanceAt",display_only)?}));
    }
    let mut transactions = Vec::new();
    let mut transaction_ids = BTreeSet::new();
    for raw in raw_rows(top, "transactions", 25000)? {
        let row: Members = serde_json::from_str(raw.get()).ok()?;
        let id = text(&row, "id", 501, true)?;
        let owner = text(&row, "itemId", 250, true)?;
        let account = text(&row, "accountId", 501, true)?;
        if account_owners.get(&account)? != &owner || !transaction_ids.insert(id.clone()) {
            return None;
        }
        let date = text(&row, "date", 10, true)?;
        if musebench_core::finance::date::finance_date(&json!(&date)).is_err() {
            return None;
        }
        let merchant = text(&row, "merchant", if display_only { 400 } else { 180 }, false)?;
        let category = text(&row, "category", 80, false)?;
        let code = text(&row, "currency", 3, true)?;
        let flow = text(&row, "flow", 8, true)?;
        let pending: bool = if display_only && field(&row, "pending").ok().is_none_or(|v| v.get() == "null") {
            false
        } else {
            serde_json::from_str(field(&row, "pending").ok()?.get()).ok()?
        };
        if !currency(&code)
            || !matches!(flow.as_str(), "expense" | "income" | "transfer" | "refund")
        {
            return None;
        }
        let amount = integer(field(&row, "amountMinor").ok()?)?;
        if !display_only && amount.unsigned_abs() > 100_000_000_000 {
            return None;
        }
        transactions.push(json!({"id":id,"itemId":owner,"accountId":account,"date":date,"merchant":merchant,"amountMinor":amount,"currency":code,"category":category,"flow":flow,"pending":pending}));
    }
    // serde_json's preserve_order feature retains the original JS object key
    // order. Currency-prefixed budget keys cannot be JS array-index keys.
    let raw_budgets = budget_rows(field(top, "budgets").ok()?.get())?;
    let mut budgets = Map::new();
    for (key, raw) in raw_budgets {
        let (code, category) = key.split_once(':')?;
        let n = integer(raw)?;
        if n < 0
            || n > 1_000_000_000_000
            || !currency(code)
            || !super::direct::category_ok(category)
        {
            return None;
        }
        budgets.insert(key, json!(n));
    }
    Some(SavedProvider {
        bank_failures,
        ledger: json!({"version":1,"revision":revision,"items":items,"accounts":accounts,"transactions":transactions,"budgets":budgets}),
        has_linked_item: has_provider,
        environment,
        link,
    })
}
pub(super) fn project(plain: &[u8]) -> Result<SavedProvider, SavedProviderFailure> {
    parse(plain, false)
}

// This second admission path is confined to the desktop reader. Writes and
// model paths still require strict projection. Transfers independently select
// exact original fields and require both migration validators when applicable.
pub(super) fn project_for_display(plain: &[u8]) -> Result<SavedProvider, SavedProviderFailure> {
    parse(plain, true)
}

fn parse(plain: &[u8], display_only: bool) -> Result<SavedProvider, SavedProviderFailure> {
    let top: Members =
        serde_json::from_slice(plain).map_err(|_| SavedProviderFailure::Unsupported)?;
    let Ok(link) = field(&top, "link") else {
        if display_only {
            return build(&top, None, true).ok_or(SavedProviderFailure::Unsupported);
        }
        return Err(SavedProviderFailure::Unsupported);
    };
    if link.get() != "null" {
        let link: Members =
            serde_json::from_str(link.get()).map_err(|_| SavedProviderFailure::Unsupported)?;
        let valid_string = |key| field(&link, key).is_ok_and(|v| v.get().starts_with('"'));
        let item = field(&link, "itemId")
            .map_err(|_| SavedProviderFailure::Unsupported)?
            .get();
        let done = field(&link, "done").map_err(|_| SavedProviderFailure::Unsupported)?;
        let done: Vec<&RawValue> =
            serde_json::from_str(done.get()).map_err(|_| SavedProviderFailure::Unsupported)?;
        if !valid_string("token")
            || !valid_string("url")
            || !valid_string("expiresAt")
            || !(item == "null" || item.starts_with('"'))
            || !done.iter().all(|v| v.get().starts_with('"'))
            || !matches!(
                field(&link, "exchanging")
                    .map_err(|_| SavedProviderFailure::Unsupported)?
                    .get(),
                "true" | "false"
            )
        {
            return Err(SavedProviderFailure::Unsupported);
        }
        // An unfinished exchange can still have previously saved snapshots.
        // The sealed token, URL, completed IDs and cursor stay inside the vault.
        let uncertain = field(&link, "exchanging")
            .map_err(|_| SavedProviderFailure::Unsupported)?
            .get()
            == "true";
        let expires_at = field(&link,"expiresAt").ok().filter(|v|v.get().len()<=64)
            .and_then(|v|serde_json::from_str::<Value>(v.get()).ok())
            .filter(super::plaid_runtime::usable_expiration)
            .and_then(|v|v.as_str().map(str::to_owned));
        let status=SavedLinkStatus {expires_at,reconnect:item!="null",uncertain,completed_exchanges:done.len()};
        return build(&top, Some(status), display_only).ok_or(SavedProviderFailure::Unsupported);
    }
    build(&top, None, display_only).ok_or(SavedProviderFailure::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Value {
        json!({"version":1,"revision":4,"clientUserId":"synthetic-client","config":{"clientId":"synthetic-id","secret":"synthetic-secret","environment":"sandbox"},"link":null,
       "items":[{"id":"bank","source":"plaid","institution":"Bank","status":"preparing","lastSync":"2026-11-01T12:00:00.000Z","error":"synthetic-error","accessToken":"synthetic-token","cursor":"synthetic-cursor"},{"id":"csv","source":"csv","institution":"Import","status":"imported","lastSync":null,"error":null}],
       "accounts":[{"id":"bank:1","itemId":"bank","name":"Checking","mask":"0428","type":"depository","currency":"USD","balanceMinor":12345,"balanceAt":"2026-11-01T12:00:00.000Z"}],
       "transactions":[{"id":"bank:t","itemId":"bank","accountId":"bank:1","date":"2026-11-01","merchant":"Shop","amountMinor":500,"currency":"USD","category":"Food","flow":"expense","pending":false}],"budgets":{"USD:Food":2000}})
    }
    #[test]
    fn provider_rows_reject_excess_and_non_array_without_losing_boundaries() {
        let top: Members = serde_json::from_str(r#"{"rows":[1,{"x":2}]}"#).unwrap();
        assert_eq!(raw_rows(&top, "rows", 2).unwrap().len(), 2);
        assert!(raw_rows(&top, "rows", 1).is_none());
        assert!(raw_rows(&top, "rows", 0).is_none());
        let empty: Members = serde_json::from_str(r#"{"rows":[]}"#).unwrap();
        assert!(raw_rows(&empty, "rows", 0).unwrap().is_empty());
        let wrong: Members = serde_json::from_str(r#"{"rows":{}}"#).unwrap();
        assert!(raw_rows(&wrong, "rows", 2).is_none());
    }
    #[test]
    fn saved_money_rejects_fractional_raw_tokens_before_rounding() {
        let original = sample().to_string();
        for (field, replacement) in [
            ("\"balanceMinor\":12345", "\"balanceMinor\":12345.0000000000000001"),
            ("\"amountMinor\":500", "\"amountMinor\":500.00000000000000001"),
            ("\"USD:Food\":2000", "\"USD:Food\":2000.0000000000000001"),
        ] {
            let mutated = original.replace(field, replacement);
            assert_ne!(mutated, original);
            assert!(project(mutated.as_bytes()).is_err(), "{field}");
        }
        assert!(project(original.as_bytes()).is_ok());
        for field in ["\"balanceMinor\":12345", "\"amountMinor\":500", "\"USD:Food\":2000"] {
            let negative_zero = original.replace(field, &format!("{}:-0.0", field.rsplit_once(':').unwrap().0));
            assert_ne!(negative_zero, original);
            assert!(project(negative_zero.as_bytes()).is_err(), "{field}");
        }
        let exact = original.replace("\"amountMinor\":500", "\"amountMinor\":500.000e0");
        assert!(project(exact.as_bytes()).is_ok());
    }
    #[test]
    fn finance_settings_project_only_the_validated_environment() {
        for environment in ["sandbox", "production"] {
            let mut value = sample();
            value["config"]["environment"] = json!(environment);
            let saved = project(&serde_json::to_vec(&value).unwrap()).unwrap();
            let state = saved.state();
            assert_eq!(state["environment"], environment);
            assert!(!state.to_string().contains("synthetic"));
            assert!(!saved.can_configure(), "a linked bank still prevents editing");
        }
    }

    #[test]
    fn projection_is_bounded_and_drops_private_metadata() {
        let value = sample();
        let bytes = serde_json::to_vec(&value).unwrap();
        let p = project(&bytes).ok().unwrap();
        assert_eq!(p.state()["transactionCount"], 1);
        let page = p.account_page(0).unwrap();
        assert_eq!(page["rows"][0]["account"]["balanceMinor"], 12345);
        assert_eq!(page["rows"][0]["source"]["status"], "preparing");
        assert!(page["rows"][1]["account"].is_null());
        assert!(!p.calculation_ledger().to_string().contains("synthetic"));
        assert!(!page.to_string().contains("synthetic"));
    }
    #[test]
    fn bank_sync_warning_projects_each_failure_without_private_text() {
        let mut value = sample();
        let message = super::super::plaid_runtime::PlaidError::provider("INSTITUTION_DOWN").message();
        value["items"][0]["status"] = json!("error");
        value["items"][0]["error"] = json!(message);
        let items = value["items"].as_array_mut().unwrap();
        for (id, status) in [("second","connected"),("third","error"),("fourth","reconnect")] {
            items.push(json!({"id":id,"source":"plaid","institution":"Bank","status":status,
                "lastSync":null,"error":format!("{message} synthetic-private"),"accessToken":"synthetic-token"}));
        }
        let saved = project(&serde_json::to_vec(&value).unwrap()).unwrap();
        let banks = saved.banks().unwrap();
        assert_eq!(banks.as_array().unwrap().len(), 4);
        assert_eq!(banks[0]["failureReason"], "unavailable");
        assert_eq!(banks[0]["lastSync"], "2026-11-01T12:00:00.000Z");
        assert!(banks[1].get("failureReason").is_none());
        assert_eq!(banks[2]["failureReason"], "unknown");
        assert_eq!(banks[3]["failureReason"], "login");
        assert!(!banks.to_string().contains("synthetic"));
        assert!(!banks.to_string().contains(message));
        assert!(!saved.calculation_ledger().to_string().contains("failureReason"));
    }
    #[test]
    fn budget_object_limits_precede_materialization() {
        let entries = (0..101).map(|n| format!(r#""USD:C{n}":1"#)).collect::<Vec<_>>();
        let allowed = format!("{{{}}}", entries[..100].join(","));
        let excess = format!("{{{}}}", entries.join(","));
        assert_eq!(budget_rows(&allowed).unwrap().len(), 100);
        assert!(budget_rows(&excess).is_none());
        assert!(budget_rows(&format!("{{\"USD:Food\":{}}}", "1".repeat(128 * 1024))).is_none());
        assert!(budget_rows("[]").is_none());
        assert!(budget_rows(r#"{"USD:Food":1} trailing"#).is_none());
        let mut value = sample();
        value["budgets"] = serde_json::from_str(&excess).unwrap();
        assert!(project(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    #[test]
    fn budget_only_categories_keep_original_order() {
        let mut v = sample();
        v["budgets"] = json!({"USD:Zulu":5,"USD:Alpha":7,"USD:Middle":9});
        let p = project(&serde_json::to_vec(&v).unwrap()).ok().unwrap();
        let keys: Vec<_> = p.calculation_ledger()["budgets"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, vec!["USD:Zulu", "USD:Alpha", "USD:Middle"]);
    }
    #[test]
    fn field_tokens_are_bounded_before_decoding() {
        let mut value = sample();
        value["items"][0]["institution"] = json!("x".repeat(181));
        assert!(project(&serde_json::to_vec(&value).unwrap()).is_err());
        value["items"][0]["institution"] = json!("x".repeat(180));
        assert!(project(&serde_json::to_vec(&value).unwrap()).is_ok());
        let plain = serde_json::to_string(&value).unwrap();
        let escaped = plain.replace(&format!("\"{}\"", "x".repeat(180)),
            &format!("\"{}\"", "\\u0078".repeat(180)));
        assert_ne!(escaped, plain);
        assert!(project(escaped.as_bytes()).is_ok());
        value["items"][0]["lastSync"] = json!("x".repeat(147));
        assert!(project(&serde_json::to_vec(&value).unwrap()).is_err());
    }
    #[test]
    fn legacy_unnamed_sources_have_distinct_display_labels() {
        let mut v = sample();
        v["items"][0]["institution"] = Value::Null;
        v["items"][1]["institution"] = json!("  ");
        let projected = project_for_display(&serde_json::to_vec(&v).unwrap()).unwrap();
        let page = projected.account_page(0).unwrap();
        assert_eq!(page["rows"][0]["source"]["institution"], "Unnamed source 1");
        assert_eq!(page["rows"][1]["source"]["institution"], "Unnamed source 2");
        assert!(project(&serde_json::to_vec(&v).unwrap()).is_err());
    }
    #[test]
    fn unnamed_source_labels_avoid_existing_names_and_preserve_source_identity() {
        let mut v = sample();
        v["items"][0]["institution"] = Value::Null;
        v["items"][1]["institution"] = json!("  unnamed SOURCE 1  ");
        let items = v["items"].as_array_mut().unwrap();
        items.push(json!({"id":"csv2","source":"csv","institution":"  ","status":"imported","lastSync":null}));
        items.push(json!({"id":"csv3","source":"csv","institution":"Unnamed source 3","status":"imported","lastSync":null}));
        let bytes = serde_json::to_vec(&v).unwrap();
        let projected = project_for_display(&bytes).unwrap();
        let page = projected.account_page(0).unwrap();
        let rows = page["rows"].as_array().unwrap();
        assert_eq!(rows.len(), 4);
        for (row, (id, label)) in rows.iter().zip([
            ("bank", "Unnamed source 2"), ("csv", "  unnamed SOURCE 1  "),
            ("csv2", "Unnamed source 4"), ("csv3", "Unnamed source 3")
        ]) {
            assert_eq!(row["source"]["id"], id);
            assert_eq!(row["source"]["institution"], label);
        }
        assert!(project(&bytes).is_err(), "strict admission still rejects null names");
        assert_eq!(v["items"][0]["institution"], Value::Null);
    }
    #[test]
    fn csv_only_unconfigured_does_not_gain_a_fallback() {
        let mut v = sample();
        v["config"] = Value::Null;
        v["items"] = json!([]);
        v["accounts"] = json!([]);
        v["transactions"] = json!([]);
        assert!(matches!(
            project(&serde_json::to_vec(&v).unwrap()),
            Err(SavedProviderFailure::Unsupported)
        ));
    }
    #[test]
    fn incomplete_and_malformed_are_distinct() {
        let mut v = sample();
        v["link"] = json!({"token":"synthetic","url":"synthetic","expiresAt":"2026-11-01T12:00:00.000Z","itemId":null,"done":[],"exchanging":false});
        let pending = project(&serde_json::to_vec(&v).unwrap()).unwrap();
        assert_eq!(pending.state()["linkPending"], true);
        assert_eq!(pending.state()["linkUncertain"], false);
        assert!(!pending.state().to_string().contains("synthetic"));
        v["link"]["exchanging"] = json!(true);
        assert_eq!(
            project(&serde_json::to_vec(&v).unwrap()).unwrap().state()["linkUncertain"],
            true
        );
        v["link"] = Value::Null;
        v["transactions"][0]["accountId"] = "missing".into();
        assert!(matches!(
            project(&serde_json::to_vec(&v).unwrap()),
            Err(SavedProviderFailure::Unsupported)
        ));
    }
}
