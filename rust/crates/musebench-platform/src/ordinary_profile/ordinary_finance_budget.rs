use super::*;
use crate::protection::{SecretPurpose, open_ordinary_record, seal_ordinary_record};
use FinancePublicationError::{Rejected, Stale, Unknown};
use serde_json::{Value, json, value::RawValue};
use std::collections::BTreeMap;
use std::ops::Range;
use zeroize::Zeroizing;

// Byte keys preserve escaped lone UTF-16 surrogates in opaque legacy fields.
// serde_json supplies WTF-8 for those keys and ordinary UTF-8 for valid text.
pub(super) type Members<'a> = BTreeMap<serde_bytes::ByteBuf, &'a RawValue>;

pub(super) fn field<'a>(
    members: &Members<'a>,
    name: &str,
) -> Result<&'a RawValue, FinancePublicationError> {
    members
        .get(serde_bytes::Bytes::new(name.as_bytes()))
        .copied()
        .ok_or(Rejected)
}

pub(super) fn local_rows(
    raw: &RawValue,
    name: &str,
    expected: &str,
    limit: usize,
) -> Result<(), FinancePublicationError> {
    let rows = super::saved_provider::bounded_rows(raw.get(), limit).ok_or(Rejected)?;
    for row in rows {
        let members: Members<'_> = serde_json::from_str(row.get()).map_err(|_| Rejected)?;
        let value: String =
            serde_json::from_str(field(&members, name)?.get()).map_err(|_| Rejected)?;
        if value != expected {
            return Err(Rejected);
        }
    }
    Ok(())
}

pub(super) fn uuid() -> Result<String, FinancePublicationError> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| Rejected)?;
    bytes[6] = (bytes[6] & 15) | 64;
    bytes[8] = (bytes[8] & 63) | 128;
    let hex = u128::from_be_bytes(bytes);
    let hex = format!("{hex:032x}");
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

// A borrowed RawValue points into the exact authenticated input. Splicing its
// range leaves every unrelated key, original number and escaped string intact.
pub(super) fn span(bytes: &[u8], value: &RawValue) -> Range<usize> {
    let text = value.get();
    let start = text.as_ptr() as usize - bytes.as_ptr() as usize;
    start..start + text.len()
}

pub(super) fn postimage(
    bytes: &[u8],
    params: &Value,
    amount: i64,
    provider: bool,
) -> Result<Zeroizing<Vec<u8>>, FinancePublicationError> {
    edit_budget_postimage(bytes, params, Some(amount), provider)
}

pub(super) fn remove_postimage(
    bytes: &[u8],
    params: &Value,
    provider: bool,
) -> Result<Zeroizing<Vec<u8>>, FinancePublicationError> {
    checked_removal(params)?;
    edit_budget_postimage(bytes, params, None, provider)
}

fn edit_budget_postimage(
    bytes: &[u8],
    params: &Value,
    amount: Option<i64>,
    provider: bool,
) -> Result<Zeroizing<Vec<u8>>, FinancePublicationError> {
    let ledger: Members<'_> = serde_json::from_slice(bytes).map_err(|_| Rejected)?;
    if provider {
        super::saved_provider::project(bytes).map_err(|_| Rejected)?;
    } else {
        let version: f64 =
            serde_json::from_str(field(&ledger, "version")?.get()).map_err(|_| Rejected)?;
        if version != 1.0
            || field(&ledger, "config")?.get() != "null"
            || field(&ledger, "link")?.get() != "null"
        {
            return Err(Rejected);
        }
        local_rows(field(&ledger, "items")?, "source", "csv", 16)?;
        local_rows(field(&ledger, "accounts")?, "type", "imported", 100)?;
        super::saved_provider::bounded_rows(field(&ledger, "transactions")?.get(), 25_000)
            .ok_or(Rejected)?;
    }
    let revision = params["revision"]
        .as_u64()
        .filter(|n| *n < 9_007_199_254_740_991)
        .ok_or(Rejected)?;
    let raw_revision = field(&ledger, "revision")?;
    if serde_json::from_str::<f64>(raw_revision.get()).map_err(|_| Rejected)? != revision as f64 {
        return Err(Stale);
    }
    let raw_budgets = field(&ledger, "budgets")?;
    let budgets: Members<'_> = serde_json::from_str(raw_budgets.get()).map_err(|_| Rejected)?;
    let key = format!(
        "{}:{}",
        params["currency"].as_str().ok_or(Rejected)?,
        params["category"].as_str().ok_or(Rejected)?
    );
    let existing = budgets.get(serde_bytes::Bytes::new(key.as_bytes()));
    let previous = match existing {
        Some(v) => serde_json::from_str::<Option<f64>>(v.get()).map_err(|_| Rejected)?,
        None => None,
    };
    if params
        .get("expectedMinor")
        .is_none_or(|v| !(v.is_null() || v.as_i64().is_some()))
        || previous != params["expectedMinor"].as_f64()
    {
        return Err(Stale);
    }
    let (budget_range, budget_text) = match (amount, existing) {
        (Some(amount), Some(value)) => (span(bytes, value), amount.to_string()),
        (Some(amount), None) => {
            if budgets.len() >= 100 {
                return Err(Rejected);
            }
            let end = span(bytes, raw_budgets).end - 1;
            let comma = if budgets.is_empty() { "" } else { "," };
            let name = serde_json::to_string(&key).map_err(|_| Rejected)?;
            (end..end, format!("{comma}{name}:{amount}"))
        }
        (None, Some(value)) => (
            removal_span(bytes, raw_budgets, &budgets, value, &key)?,
            String::new(),
        ),
        (None, None) => return Err(Stale),
    };
    let mut edits = [
        (span(bytes, raw_revision), (revision + 1).to_string()),
        (budget_range, budget_text),
    ];
    edits.sort_by_key(|e| e.0.start);
    let mut output = Zeroizing::new(Vec::with_capacity(bytes.len() + 128));
    let mut offset = 0;
    for (range, replacement) in edits {
        output.extend_from_slice(&bytes[offset..range.start]);
        output.extend_from_slice(replacement.as_bytes());
        offset = range.end;
    }
    output.extend_from_slice(&bytes[offset..]);
    if amount.is_none() {
        let next: Members<'_> = serde_json::from_slice(&output).map_err(|_| Rejected)?;
        let next_budgets: Members<'_> =
            serde_json::from_str(field(&next, "budgets")?.get()).map_err(|_| Rejected)?;
        if next_budgets.contains_key(serde_bytes::Bytes::new(key.as_bytes()))
            || next_budgets.len().checked_add(1) != Some(budgets.len())
            || next_budgets.iter().any(|(name, value)|
                budgets.get(name).is_none_or(|old| old.get() != value.get()))
        {
            return Err(Rejected);
        }
    }
    Ok(output)
}

/// Remove the exact selected property and its separating comma without
/// reserializing other members, including opaque legacy UTF-16 keys.
fn removal_span(
    bytes: &[u8], object: &RawValue, members: &Members<'_>, value: &RawValue, key: &str,
) -> Result<Range<usize>, FinancePublicationError> {
    let object = span(bytes, object);
    let target = span(bytes, value);
    let previous = members.values().map(|value| span(bytes, value))
        .filter(|range| range.end <= target.start).max_by_key(|range| range.end);
    let start = previous.as_ref().map_or(object.start + 1, |range| range.end);
    let prefix = bytes.get(start..target.start).ok_or(Rejected)?.trim_ascii();
    let prefix = if previous.is_some() {
        prefix.strip_prefix(b",").ok_or(Rejected)?.trim_ascii()
    } else { prefix };
    let raw_key = prefix.strip_suffix(b":").ok_or(Rejected)?.trim_ascii();
    if serde_json::from_slice::<String>(raw_key).map_err(|_| Rejected)? != key {
        return Err(Rejected);
    }
    if previous.is_some() {
        return Ok(start..target.end);
    }
    let tail = bytes.get(target.end..object.end).ok_or(Rejected)?;
    let separator = tail.iter().position(|byte| !byte.is_ascii_whitespace()).ok_or(Rejected)?;
    match tail[separator] {
        b',' => Ok(start..target.end + separator + 1),
        b'}' => Ok(start..target.end),
        _ => Err(Rejected),
    }
}

pub(super) fn checked_removal(params: &Value) -> Result<(), FinancePublicationError> {
    let fields = ["operation", "revision", "month", "currency", "category", "expectedMinor"];
    if !params.as_object().is_some_and(|object|
        object.len() == fields.len() && fields.iter().all(|field| object.contains_key(*field)))
        || params["operation"] != "budgetRemove"
        || !(params["expectedMinor"].is_null()
            || params["expectedMinor"].as_i64().is_some_and(|n| (0..=9_007_199_254_740_991).contains(&n)))
    {
        return Err(Rejected);
    }
    let code = params["currency"].as_str().ok_or(Rejected)?;
    if code.len() != 3 || !code.bytes().all(|byte| byte.is_ascii_uppercase()) { return Err(Rejected); }
    let month = params["month"].as_str().ok_or(Rejected)?;
    musebench_core::finance::date::finance_date(&json!(format!("{month}-01"))).map_err(|_| Rejected)?;
    let category = params["category"].as_str().ok_or(Rejected)?;
    let js_space = |c: char| c == '\u{feff}' || (c != '\u{0085}' && c.is_whitespace());
    if category.is_empty() || category.trim_matches(js_space) != category
        || category.encode_utf16().count() > 80
        || category.chars().any(|c| c <= '\u{001f}' || c == '\u{007f}')
    {
        return Err(Rejected);
    }
    Ok(())
}

pub(super) fn checked_amount(params: &Value, digits: u8) -> Result<i64, FinancePublicationError> {
    let fields = [
        "operation",
        "revision",
        "month",
        "currency",
        "category",
        "amount",
        "expectedMinor",
    ];
    if !params
        .as_object()
        .is_some_and(|o| o.len() == fields.len() && fields.iter().all(|f| o.contains_key(*f)))
        || params["operation"] != "budgetSet"
        || digits > 20
    {
        return Err(Rejected);
    }
    let code = params["currency"].as_str().ok_or(Rejected)?;
    let month = params["month"].as_str().ok_or(Rejected)?;
    musebench_core::finance::date::finance_date(&json!(format!("{month}-01")))
        .map_err(|_| Rejected)?;
    let category = params["category"].as_str().ok_or(Rejected)?;
    let js_space = |c: char| c == '\u{feff}' || (c != '\u{0085}' && c.is_whitespace());
    if category.is_empty()
        || category.trim_matches(js_space) != category
        || category.encode_utf16().count() > 80
        || category.chars().any(|c| c <= '\u{001f}' || c == '\u{007f}')
        || !params["amount"]
            .as_str()
            .is_some_and(|s| s.encode_utf16().count() <= 80)
    {
        return Err(Rejected);
    }
    let amount = musebench_core::finance::money::money_minor(
        &params["amount"],
        code,
        &summary::Currency { code, digits },
    )
    .map_err(|_| Rejected)?;
    if amount < 0 {
        return Err(Rejected);
    }
    Ok(amount)
}

impl OrdinaryFinanceOwner {
    pub(crate) fn set_budget(
        &mut self,
        params: &Value,
        expected: Option<[u8; 32]>,
        digits: u8,
    ) -> Result<Value, FinancePublicationError> {
        let amount = checked_amount(params, digits)?;
        let (_, hash) = self.publish_edit(expected, |plain| {
            Ok((postimage(plain, params, amount, false)?, ()))
        })?;
        Ok(
            json!({"revision":params["revision"].as_u64().ok_or(Unknown)?+1,"amountMinor":amount,"sha256":hash}),
        )
    }

    pub(super) fn remove_budget(
        &mut self, params: &Value, expected: [u8;32],
    ) -> Result<Value, FinancePublicationError> {
        let (_, hash) = self.publish_edit(Some(expected), |plain| {
            Ok((remove_postimage(plain,params,false)?, ()))
        })?;
        Ok(json!({"revision":params["revision"].as_u64().ok_or(Unknown)?+1,"amountMinor":null,"sha256":hash}))
    }

    pub(super) fn publish_edit<T>(
        &mut self,
        expected: Option<[u8; 32]>,
        edit: impl FnOnce(&[u8]) -> Result<(Zeroizing<Vec<u8>>, T), FinancePublicationError>,
    ) -> Result<(T, String), FinancePublicationError> {
        let (mut next, result) = match self.ciphertext(expected)? {
            Some(mut bytes) => {
                let plain = open_ordinary_record(&mut bytes, SecretPurpose::Finance)
                    .map_err(|_| Rejected)?;
                edit(plain)?
            }
            None => {
                let initial = json!({"version":1,"revision":0,"clientUserId":uuid()?,"config":null,"items":[],"accounts":[],"transactions":[],"budgets":{},"link":null});
                edit(&serde_json::to_vec(&initial).map_err(|_| Rejected)?)?
            }
        };
        let cipher =
            seal_ordinary_record(&mut next, SecretPurpose::Finance).map_err(|_| Rejected)?;
        self.revalidate().map_err(|_| Rejected)?;
        let temp = format!(".finance-{}.tmp", uuid()?);
        let identity = write_private_stage(&self.directory.file, &temp, &cipher, || true)
            .map_err(|error| match error {
                ProfileError::CleanupUnknownAfterCreationFailed | ProfileError::CleanupUnknownAfterInvalidRequest => {
                    self.unknown = true;
                    Unknown
                }
                _ => Rejected,
            })?;
        let hash = Sha256::digest(&cipher);
        if let Err(error) = self.publish(&temp, cipher.len() as u64, expected, hash.into()) {
            // Remove only our own still-named ciphertext, never a replacement.
            if let Ok(file) = file_open(&self.directory.file, &temp, true) {
                if check_regular(&file, identity).is_ok() {
                    let _ = mark_delete_on_close(&file);
                }
            }
            return Err(error);
        }
        // publish checked the named file's content and identity after rename.
        self.revalidate().map_err(|_| {
            self.unknown = true;
            Unknown
        })?;
        Ok((result, format!("{hash:x}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_finance_budget_remove_preserves_other_members_in_source_order() {
        let prefix = r#"{"version":1,"revision":5,"config":null,"link":null,"items":[],"accounts":[],"transactions":[{"note":"\ud800"}],"budgets":"#;
        let suffix = r#","opaque":{"amount":1.6000}}"#;
        let params = json!({"operation":"budgetRemove","revision":5,"month":"2026-12","currency":"USD","category":"Food","expectedMinor":0});
        for (budgets, expected) in [
            (r#"{"USD:Food":0}"#, "{}"),
            (r#"{"USD:Food":0, "USD:\udfff":1.200e2}"#, r#"{ "USD:\udfff":1.200e2}"#),
            (r#"{"USD:\udfff":1.200e2, "USD:Food":0, "USD:Travel":50}"#, r#"{"USD:\udfff":1.200e2, "USD:Travel":50}"#),
            (r#"{"USD:\udfff":1.200e2, "USD:Food":0}"#, r#"{"USD:\udfff":1.200e2}"#),
        ] {
            let raw = format!("{prefix}{budgets}{suffix}");
            let actual = remove_postimage(raw.as_bytes(), &params, false).unwrap();
            let expected = format!("{prefix}{expected}{suffix}").replace("\"revision\":5", "\"revision\":6");
            assert_eq!(&*actual, expected.as_bytes());
        }
        for budgets in [r#"{"USD:Food":1}"#, r#"{}"#, r#"{"USD:Food":0,"USD:Food":0}"#] {
            let raw = format!("{prefix}{budgets}{suffix}");
            assert!(remove_postimage(raw.as_bytes(), &params, false).is_err());
        }
        let raw = format!("{prefix}{{\"USD:Food\":0}}{suffix}");
        let mut stale = params.clone();
        stale["revision"] = json!(4);
        assert!(matches!(remove_postimage(raw.as_bytes(), &stale, false), Err(Stale)));
    }

    #[test]
    fn ordinary_finance_budget_remove_legacy_null_requires_exact_present_property() {
        let raw = br#"{"version":1,"revision":5,"config":null,"link":null,"items":[],"accounts":[],"transactions":[],"budgets":{"USD:Food":null,"USD:Travel":0}}"#;
        let params = json!({"operation":"budgetRemove","revision":5,"month":"2026-12","currency":"USD","category":"Food","expectedMinor":null});
        let actual = remove_postimage(raw,&params,false).unwrap();
        let expected = std::str::from_utf8(raw).unwrap()
            .replace("\"revision\":5","\"revision\":6").replace("\"USD:Food\":null,","");
        assert_eq!(&*actual,expected.as_bytes());
        let mut missing = params.clone();
        missing["category"] = json!("Missing");
        assert!(matches!(remove_postimage(raw,&missing,false),Err(Stale)));
        let mut zero = params;
        zero["category"] = json!("Travel");
        assert!(matches!(remove_postimage(raw,&zero,false),Err(Stale)));
    }

    #[test]
    fn budget_postimage_enforces_local_collection_limits_without_changing_source() {
        let params = json!({"revision":5,"currency":"USD","category":"Food","expectedMinor":null});
        let make = |items: &str, transactions: &str| format!(
            r#"{{"version":1,"revision":5,"config":null,"link":null,"items":[{items}],"accounts":[],"transactions":[{transactions}],"budgets":{{}},"opaque":1.6000}}"#
        );
        let accepted = make("", &vec!["{}"; 25_000].join(","));
        let output = postimage(accepted.as_bytes(), &params, 321, false).unwrap();
        assert!(std::str::from_utf8(&output).unwrap().contains(r#""opaque":1.6000"#));
        let too_many = make("", &vec!["{}"; 25_001].join(","));
        assert!(postimage(too_many.as_bytes(), &params, 321, false).is_err());
        let items = vec![r#"{"source":"csv"}"#; 17].join(",");
        assert!(postimage(make(&items, "").as_bytes(), &params, 321, false).is_err());
        let limit_items = vec![r#"{"source":"csv"}"#; 16].join(",");
        assert!(postimage(make(&limit_items, "").as_bytes(), &params, 321, false).is_ok());
        assert!(postimage(make(r#"{"source":"plaid"}"#, "").as_bytes(), &params, 321, false).is_err());
        assert!(postimage(make("", r#"{"note":"\ud800"}"#).as_bytes(), &params, 321, false).is_ok());
    }

    #[test]
    fn ordinary_finance_budget_only_replaces_selected_raw_json_spans() {
        let raw=br#"{"version":1,"revision":5,"config":null,"link":null,"items":[],"accounts":[],"transactions":[{"note":"\ud800"}],"\ud800":{"amount":1.6000},"budgets":{"USD:\udfff":2,"USD:Food":1.200e2}}"#;
        let params = json!({"revision":5,"currency":"USD","category":"Food","expectedMinor":120});
        let actual = postimage(raw, &params, 321, false).unwrap();
        let expected = std::str::from_utf8(raw)
            .unwrap()
            .replace("\"revision\":5", "\"revision\":6")
            .replace("1.200e2", "321");
        assert_eq!(&*actual, expected.as_bytes());
    }
}
