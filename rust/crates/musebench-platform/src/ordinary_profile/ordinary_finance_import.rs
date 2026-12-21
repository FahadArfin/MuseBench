use super::budget::{field, span, Members};
use super::*;
use serde_json::{json, value::RawValue, Value};
use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};
use zeroize::Zeroizing;
use FinancePublicationError::{Rejected, Stale};

pub(super) const IMPORT_LIMIT: usize = 16 * 1024 * 1024;

pub(super) struct ImportReview {
    pub(super) scope: Value,
    pub(super) created: Instant,
    pub(super) payload: Option<Zeroizing<Vec<u8>>>,
    pub(super) impact: Option<super::csv_preview::ImportImpact>,
}

fn number(value: &Value, max: u64) -> Result<u64, FinancePublicationError> {
    value.as_u64().filter(|n| *n <= max).ok_or(Rejected)
}
fn text<'a>(row: &Members<'a>, key: &str) -> Result<String, FinancePublicationError> {
    serde_json::from_str(field(row, key)?.get()).map_err(|_| Rejected)
}
// Preserve the legacy row key and ID while making a newly published native
// transaction's empty category explicit. Raw slices preserve UTF-16 escapes.
pub(super) fn normalized_native_csv_row(raw: &str) -> Result<Zeroizing<String>, FinancePublicationError> {
    let row: Members = serde_json::from_str(raw).map_err(|_| Rejected)?;
    let category = field(&row, "category")?;
    if category.get() != "\"\"" { return Ok(Zeroizing::new(raw.to_owned())); }
    let range = span(raw.as_bytes(), category);
    let mut result = Zeroizing::new(String::with_capacity(raw.len() + 13));
    result.push_str(&raw[..range.start]);
    result.push_str("\"Uncategorized\"");
    result.push_str(&raw[range.end..]);
    Ok(result)
}
// Apply fixed row limits while parsing, before collecting an attacker-sized
// vector of raw-value references. Other arrays retain their existing limits.
fn parse_rows(raw: &str, limit: usize) -> Result<Vec<&RawValue>, FinancePublicationError> {
    use serde::de::{DeserializeSeed, Error, SeqAccess, Visitor};
    struct Seed(usize);
    impl<'de> DeserializeSeed<'de> for Seed {
        type Value = Vec<&'de RawValue>;
        fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
            struct Rows(usize);
            impl<'de> Visitor<'de> for Rows {
                type Value = Vec<&'de RawValue>;
                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    f.write_str("a bounded array of finance rows")
                }
                fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                    let mut rows = Vec::new();
                    while let Some(row) = seq.next_element::<&'de RawValue>()? {
                        if rows.len() == self.0 { return Err(A::Error::custom("too many finance rows")); }
                        rows.push(row);
                    }
                    Ok(rows)
                }
            }
            deserializer.deserialize_seq(Rows(self.0))
        }
    }
    let mut deserializer = serde_json::Deserializer::from_str(raw);
    let rows = Seed(limit).deserialize(&mut deserializer).map_err(|_| Rejected)?;
    deserializer.end().map_err(|_| Rejected)?;
    Ok(rows)
}
fn rows<'a>(record: &Members<'a>, key: &str) -> Result<Vec<&'a RawValue>, FinancePublicationError> {
    let limit = match key {
        "items" => 16,
        "accounts" => 100,
        "transactions" => 25000,
        "rows" => 10000,
        _ => return Err(Rejected),
    };
    parse_rows(field(record, key)?.get(), limit)
}
pub(super) fn csv_ids(label: &str, currency: &str) -> Result<(String, String), FinancePublicationError> {
    if label.is_empty() || label.encode_utf16().count() > 80
        || label.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
        || currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase())
    {
        return Err(Rejected);
    }
    let digest = format!("{:x}", Sha256::digest(format!("{label}\0{currency}")));
    let item = format!("csv-{}", &digest[..24]);
    let account = format!("{item}-account");
    Ok((item, account))
}

// Both preview and the digest-fenced commit use this same admitted basis. The
// transaction IDs survive classification edits, so validate their ownership
// without recomputing IDs from mutable merchant/category/flow data.
pub(super) struct CsvBasis {
    known: HashSet<String>,
    target_known: HashSet<String>,
    sources: usize,
    accounts: usize,
    new_item: bool,
}
impl CsvBasis {
    pub(super) fn empty() -> Self {
        Self { known: HashSet::new(), target_known: HashSet::new(), sources: 0, accounts: 0, new_item: true }
    }
    pub(super) fn duplicate(&self, id: &str) -> Result<bool, FinancePublicationError> {
        let duplicate = self.known.contains(id);
        if duplicate && !self.target_known.contains(id) { return Err(Rejected); }
        Ok(duplicate)
    }
    pub(super) fn check_capacity(&self, added: usize) -> Result<(), FinancePublicationError> {
        if self.known.len().checked_add(added).is_none_or(|count| count > 25000)
            || self.new_item && (self.sources >= 16 || self.accounts >= 100)
        { return Err(Rejected); }
        Ok(())
    }
}

fn local_basis(items: &[&RawValue], accounts: &[&RawValue], transactions: &[&RawValue], item: &str, account: &str, currency: &str) -> Result<CsvBasis, FinancePublicationError> {
    if items.len() > 16 || accounts.len() > 100 || transactions.len() > 25000 { return Err(Rejected); }
    let mut sources = HashSet::new();
    for raw in items {
        let row: Members = serde_json::from_str(raw.get()).map_err(|_| Rejected)?;
        let id = text(&row, "id")?;
        if id.is_empty() || text(&row, "source")? != "csv" || !sources.insert(id) { return Err(Rejected); }
    }
    let mut by_account = HashMap::new();
    let mut covered = HashSet::new();
    for raw in accounts {
        let row: Members = serde_json::from_str(raw.get()).map_err(|_| Rejected)?;
        let id = text(&row, "id")?;
        let source = text(&row, "itemId")?;
        let code = text(&row, "currency")?;
        if id.is_empty() || text(&row, "type")? != "imported" || !sources.contains(&source)
            || code.len() != 3 || !code.bytes().all(|b| b.is_ascii_uppercase())
        { return Err(Rejected); }
        covered.insert(source.clone());
        if by_account.insert(id, (source, code)).is_some() { return Err(Rejected); }
    }
    if covered.len() != sources.len() { return Err(Rejected); }
    let new_item = !sources.contains(item);
    let account_matches = by_account.get(account).is_some_and(|(source, code)| source == item && code == currency);
    if (new_item && by_account.contains_key(account)) || (!new_item && !account_matches)
        || by_account.values().filter(|(source, _)| source == item).count() != usize::from(!new_item)
    { return Err(Rejected); }
    let mut known = HashSet::new();
    let mut target_known = HashSet::new();
    for raw in transactions {
        let row: Members = serde_json::from_str(raw.get()).map_err(|_| Rejected)?;
        let id = text(&row, "id")?;
        let account_id = text(&row, "accountId")?;
        let source = text(&row, "itemId")?;
        let code = text(&row, "currency")?;
        if id.is_empty() || by_account.get(&account_id) != Some(&(source, code)) || !known.insert(id.clone()) {
            return Err(Rejected);
        }
        if account_id == account { target_known.insert(id); }
    }
    Ok(CsvBasis { known, target_known, sources: items.len(), accounts: accounts.len(), new_item })
}

pub(super) fn local_import_basis(record: &Members<'_>, item: &str, account: &str, currency: &str) -> Result<CsvBasis, FinancePublicationError> {
    local_basis(&rows(record, "items")?, &rows(record, "accounts")?, &rows(record, "transactions")?, item, account, currency)
}

pub(super) fn provider_import_basis(saved: &super::saved_provider::SavedProvider, item: &str, account: &str, currency: &str) -> Result<CsvBasis, FinancePublicationError> {
    let ledger = saved.calculation_ledger();
    let items = ledger["items"].as_array().ok_or(Rejected)?;
    let accounts = ledger["accounts"].as_array().ok_or(Rejected)?;
    let source = items.iter().find(|row| row["id"] == item);
    let selected = accounts.iter().find(|row| row["id"] == account);
    let new_item = source.is_none();
    if source.is_some_and(|row| row["source"] != "csv")
        || (new_item && selected.is_some())
        || (!new_item && !selected.is_some_and(|row| row["itemId"] == item && row["type"] == "imported" && row["currency"] == currency))
    { return Err(Rejected); }
    let mut known = HashSet::new();
    let mut target_known = HashSet::new();
    for row in saved.transactions() {
        let id = row["id"].as_str().filter(|id| !id.is_empty()).ok_or(Rejected)?;
        if !known.insert(id.to_owned()) { return Err(Rejected); }
        if row["accountId"] == account { target_known.insert(id.to_owned()); }
    }
    Ok(CsvBasis { known, target_known, sources: items.len(), accounts: accounts.len(), new_item })
}

fn timestamp(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 24
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            10 => *c == b'T',
            13 | 16 => *c == b':',
            19 => *c == b'.',
            23 => *c == b'Z',
            _ => c.is_ascii_digit(),
        })
        && &b[11..13] <= b"23".as_slice()
        && &b[14..16] <= b"59".as_slice()
        && &b[17..19] <= b"59".as_slice()
        && musebench_core::finance::date::finance_date(&json!(&value[..10])).is_ok()
}

pub(super) fn import(
    bytes: &[u8],
    payload: &[u8],
    proof: &Value,
    at: &str,
    provider:Option<&super::saved_provider::SavedProvider>,
) -> Result<(Zeroizing<Vec<u8>>, Value), FinancePublicationError> {
    let record: Members = serde_json::from_slice(bytes).map_err(|_| Rejected)?;
    if serde_json::from_str::<f64>(field(&record, "version")?.get()).map_err(|_| Rejected)? != 1.0
        || provider.is_none() && (field(&record, "config")?.get() != "null"
        || field(&record, "link")?.get() != "null")
    {
        return Err(Rejected);
    }
    let revision = number(&proof["revision"], 9_007_199_254_740_990)?;
    let raw_revision = field(&record, "revision")?;
    if serde_json::from_str::<f64>(raw_revision.get()).map_err(|_| Rejected)? != revision as f64 {
        return Err(Stale);
    }
    if let Some(saved) = provider {
        if saved.revision() != revision as i64 { return Err(Stale); }
    }
    let items = rows(&record, "items")?;
    let accounts = rows(&record, "accounts")?;
    let transactions = rows(&record, "transactions")?;
    if transactions.len() > 25000 {
        return Err(Rejected);
    }
    let capture: Members = serde_json::from_slice(payload).map_err(|_| Rejected)?;
    let normalize_category = capture.len() == 6
        && field(&capture, "normalizeCategory").is_ok_and(|v| v.get() == "true");
    if capture.len() != 5 && !normalize_category {
        return Err(Rejected);
    }
    let label = text(&capture, "label")?;
    let currency = text(&capture, "currency")?;
    if !timestamp(at) { return Err(Rejected); }
    let (item_id, account_id) = csv_ids(&label, &currency)?;
    if text(&capture, "itemId")? != item_id || text(&capture, "accountId")? != account_id {
        return Err(Rejected);
    }
    let incoming = rows(&capture, "rows")?;
    if incoming.len() as u64 != number(&proof["rows"], 10000)? || incoming.is_empty() {
        return Err(Rejected);
    }
    let basis = match provider {
        Some(saved) => provider_import_basis(saved, &item_id, &account_id, &currency)?,
        None => local_basis(&items, &accounts, &transactions, &item_id, &account_id, &currency)?,
    };
    let mut occurrences = HashMap::new();
    let mut append = Vec::new();
    let keys = [
        "date",
        "merchant",
        "amountMinor",
        "currency",
        "category",
        "flow",
        "pending",
    ];
    for raw in &incoming {
        let row: Members = serde_json::from_str(raw.get()).map_err(|_| Rejected)?;
        if row.len() != 10
            || text(&row, "itemId")? != item_id
            || text(&row, "accountId")? != account_id
            || text(&row, "currency")? != currency
        {
            return Err(Rejected);
        }
        // Assemble the original JSON.stringify row key in the parser's declared
        // property order. RawValue retains exact escape spellings and UTF-16 tails.
        let mut canonical = Zeroizing::new(String::from("{"));
        for (i, key) in keys.iter().enumerate() {
            if i > 0 {
                canonical.push(',');
            }
            canonical.push('"');
            canonical.push_str(key);
            canonical.push_str("\":");
            canonical.push_str(field(&row, key)?.get());
        }
        canonical.push('}');
        let row_key: [u8; 32] = Sha256::digest(canonical.as_bytes()).into();
        let occurrence = occurrences.entry(row_key).or_insert(0usize);
        let mut hash = Sha256::new();
        hash.update(account_id.as_bytes());
        hash.update([0]);
        hash.update(canonical.as_bytes());
        hash.update([0]);
        hash.update(occurrence.to_string().as_bytes());
        *occurrence += 1;
        let id = format!("csv-{:x}", hash.finalize());
        if text(&row, "id")? != id {
            return Err(Rejected);
        }
        if !basis.duplicate(&id)? {
            append.push(if normalize_category {
                normalized_native_csv_row(raw.get())?
            } else {
                Zeroizing::new(raw.get().to_owned())
            });
        }
    }
    let added = append.len();
    let duplicates = incoming.len() - added;
    if proof["added"] != added || proof["duplicates"] != duplicates {
        return Err(Stale);
    }
    basis.check_capacity(added)?;
    let new_item = basis.new_item;
    let mut edits = vec![(
        span(bytes, raw_revision),
        Zeroizing::new((revision + 1).to_string()),
    )];
    let mut append_to =
        |section: &str, empty: bool, values: &[&str]| -> Result<(), FinancePublicationError> {
            if values.is_empty() {
                return Ok(());
            }
            let end = span(bytes, field(&record, section)?).end - 1;
            let mut replacement = Zeroizing::new(String::new());
            for (i, value) in values.iter().enumerate() {
                if i != 0 || !empty {
                    replacement.push(',');
                }
                replacement.push_str(value);
            }
            edits.push((end..end, replacement));
            Ok(())
        };
    if new_item {
        append_to("items",items.is_empty(),&[&json!({"id":item_id,"source":"csv","institution":label,"status":"imported","lastSync":at,"error":null}).to_string()])?;
        append_to("accounts",accounts.is_empty(),&[&json!({"id":account_id,"itemId":item_id,"name":label,"mask":"","type":"imported","currency":currency,"balanceMinor":null,"balanceAt":null}).to_string()])?;
    }
    let append_refs: Vec<&str> = append.iter().map(|s| s.as_str()).collect();
    append_to("transactions", transactions.is_empty(), &append_refs)?;
    edits.sort_by_key(|e| e.0.start);
    let mut next = Zeroizing::new(Vec::with_capacity(bytes.len()));
    let mut offset = 0;
    for (span, text) in edits {
        next.extend_from_slice(&bytes[offset..span.start]);
        next.extend_from_slice(text.as_bytes());
        offset = span.end;
    }
    next.extend_from_slice(&bytes[offset..]);
    Ok((
        next,
        json!({"revision":revision+1,"transactionCount":transactions.len()+added,"added":added,"duplicates":duplicates}),
    ))
}
impl OrdinaryFinanceOwner {
    pub(crate) fn remember_import(&mut self, proof: Value) -> Result<(), FinancePublicationError> {
        if let Some(review) = self.import_review.as_ref().filter(|r| r.payload.is_some()) {
            return if review.scope == proof && review.created.elapsed() <= Duration::from_secs(600)
            {
                Ok(())
            } else {
                self.forget_import();
                Err(Stale)
            };
        }
        self.import_review = None;
        let fields = [
            "id",
            "revision",
            "columns",
            "rows",
            "added",
            "duplicates",
            "bytes",
            "sha256",
        ];
        if !proof
            .as_object()
            .is_some_and(|o| o.len() == fields.len() && fields.iter().all(|k| o.contains_key(*k)))
            || !proof["id"].as_str().is_some_and(|s| s.len() == 36)
            || !proof["sha256"].as_str().is_some_and(|s| {
                s.len() == 64
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
            || number(&proof["bytes"], IMPORT_LIMIT as u64)? == 0
            || number(&proof["rows"], 10000)? == 0
            || number(&proof["added"], 10000)? + number(&proof["duplicates"], 10000)?
                != proof["rows"].as_u64().unwrap_or(0)
        {
            return Err(Rejected);
        }
        number(&proof["revision"], 9_007_199_254_740_990)?;
        self.import_review = Some(ImportReview {
            scope: proof,
            created: Instant::now(),
            payload: None,
            impact: None,
        });
        Ok(())
    }
    pub(crate) fn forget_import(&mut self) {
        self.direct_import = None;
        self.import_review = None;
    }
    pub(crate) fn expire_import(&mut self) {
        if self
            .import_review
            .as_ref()
            .is_some_and(|r| r.created.elapsed() > Duration::from_secs(600))
        {
            self.forget_import();
        }
    }
    pub(crate) fn commit_import(
        &mut self,
        p: &Value,
        expected: Option<[u8; 32]>,
        payload: &[u8],
        at: &str,
    ) -> Result<Value, FinancePublicationError> {
        self.commit_import_checked(p, expected, payload, at, |_| Ok(()), |_, _, _| Ok(()))
            .map(|(receipt, ())| receipt)
    }

    pub(super) fn commit_import_checked<T>(
        &mut self,
        p: &Value,
        expected: Option<[u8; 32]>,
        payload: &[u8],
        at: &str,
        check_basis: impl FnOnce(&[u8]) -> Result<T, FinancePublicationError>,
        verify_postimage: impl FnOnce(&[u8], &Value, &T) -> Result<(), FinancePublicationError>,
    ) -> Result<(Value, T), FinancePublicationError> {
        let review=self.take_import_review(p)?;
        let proof=&review.scope;
        let payload=Self::checked_import_payload(&review,payload)?;
        let ((mut receipt, basis), hash) = self.publish_edit(expected, |bytes| {
            let basis = check_basis(bytes)?;
            let (next, receipt) = import(bytes, payload, proof, at,None)?;
            verify_postimage(&next, &receipt, &basis)?;
            Ok((next, (receipt, basis)))
        })?;
        receipt["sha256"] = json!(hash);
        Ok((receipt, basis))
    }
    pub(super) fn take_import_review(&mut self,p:&Value)->Result<ImportReview,FinancePublicationError>{
        self.expire_import();
        let review = self.import_review.as_ref().ok_or(Stale)?;
        let proof = &review.scope;
        if p["operation"] != "commit"
            || p["previewId"] != proof["id"]
            || p["revision"] != proof["revision"]
            || p["columns"] != proof["columns"]
        {
            return Err(Stale);
        }
        self.import_review.take().ok_or(Stale)
    }
    pub(super) fn checked_import_payload<'a>(review:&'a ImportReview,payload:&'a [u8])->Result<&'a [u8],FinancePublicationError>{
        let proof=&review.scope;
        let payload = match &review.payload {
            Some(retained) if payload.is_empty() => retained.as_slice(),
            Some(_) => return Err(Rejected),
            None => payload,
        };
        if payload.len() > IMPORT_LIMIT
            || proof["bytes"] != payload.len()
            || proof["sha256"] != format!("{:x}", Sha256::digest(payload))
        {
            return Err(Rejected);
        }
        Ok(payload)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(item: &str, account: &str) -> Value {
        json!({
            "items":[{"id":item,"source":"csv","opaque":"preserved"},{"id":"legacy-source","source":"csv"}],
            "accounts":[{"id":account,"itemId":item,"currency":"USD","type":"imported"},
                {"id":"legacy-account","itemId":"legacy-source","currency":"CAD","type":"imported"}],
            "transactions":[{"id":"target-row","itemId":item,"accountId":account,"currency":"USD","category":"edited category"},
                {"id":"legacy-row","itemId":"legacy-source","accountId":"legacy-account","currency":"CAD"}]
        })
    }
    fn basis(value: &Value, item: &str, account: &str) -> Result<CsvBasis, FinancePublicationError> {
        let raw = value.to_string();
        let record: Members = serde_json::from_str(&raw).unwrap();
        local_import_basis(&record, item, account, "USD")
    }

    #[test]
    fn finance_rows_stop_at_limit_and_reject_malformed_input() {
        assert_eq!(parse_rows("[]", 0).unwrap().len(), 0);
        assert_eq!(parse_rows("[{},{}]", 2).unwrap().len(), 2);
        assert!(parse_rows("[{}, {}, {}]", 2).is_err());
        assert!(parse_rows("[{},]", 2).is_err());
        assert!(parse_rows("[] trailing", 2).is_err());
    }

    #[test]
    fn finance_import_bounds_source_and_account_arrays_before_collection() {
        let exact = json!({"items": vec![json!({}); 16], "accounts": vec![json!({}); 100]});
        let raw = exact.to_string();
        let record: Members = serde_json::from_str(&raw).unwrap();
        assert_eq!(rows(&record, "items").unwrap().len(), 16);
        assert_eq!(rows(&record, "accounts").unwrap().len(), 100);
        let too_many = json!({"items": vec![json!({}); 17], "accounts": vec![json!({}); 101]});
        let raw = too_many.to_string();
        let record: Members = serde_json::from_str(&raw).unwrap();
        assert!(rows(&record, "items").is_err());
        assert!(rows(&record, "accounts").is_err());
        assert!(rows(&record, "unknown").is_err());
    }

    #[test]
    fn local_csv_basis_rejects_orphans_duplicate_ids_and_cross_account_collisions() {
        let (item, account) = csv_ids("Demo CSV", "USD").unwrap();
        let valid = fixture(&item, &account);
        let admitted = basis(&valid, &item, &account).unwrap();
        assert!(!admitted.new_item);
        assert!(admitted.duplicate("target-row").unwrap());
        assert!(!admitted.duplicate("new-row").unwrap());
        assert!(admitted.duplicate("legacy-row").is_err());
        let mut absent_account = valid.clone();
        absent_account["accounts"].as_array_mut().unwrap().remove(0);
        assert!(basis(&absent_account, &item, &account).is_err());
        let mut absent_item = valid.clone();
        absent_item["items"].as_array_mut().unwrap().remove(0);
        assert!(basis(&absent_item, &item, &account).is_err());
        for key in ["items", "accounts", "transactions"] {
            let mut duplicate = valid.clone();
            let row = duplicate[key][0].clone();
            duplicate[key].as_array_mut().unwrap().push(row);
            assert!(basis(&duplicate, &item, &account).is_err());
        }
        let mut wrong_currency = valid.clone();
        wrong_currency["transactions"][0]["currency"] = json!("CAD");
        assert!(basis(&wrong_currency, &item, &account).is_err());
        let mut wrong_source = valid.clone();
        wrong_source["transactions"][0]["itemId"] = json!("legacy-source");
        assert!(basis(&wrong_source, &item, &account).is_err());
        // Reviewed source deletion removes the source, account and transactions
        // together. The same named account can then be imported afresh.
        let mut deleted = valid.clone();
        for key in ["items", "accounts", "transactions"] {
            deleted[key].as_array_mut().unwrap().remove(0);
        }
        let fresh = basis(&deleted, &item, &account).unwrap();
        assert!(fresh.new_item);
        assert!(!fresh.duplicate("target-row").unwrap());
        assert!(fresh.duplicate("legacy-row").is_err());
        let (new_item, new_account) = csv_ids("Another account", "USD").unwrap();
        assert!(basis(&valid, &new_item, &new_account).unwrap().new_item);
    }

    #[test]
    fn csv_capacity_applies_to_reviewed_additions_and_only_new_account_limits() {
        let mut full = CsvBasis::empty();
        full.known = (0..25000).map(|n| format!("row-{n}")).collect();
        full.sources = 16;
        full.accounts = 100;
        assert!(full.check_capacity(0).is_err());
        full.new_item = false;
        assert!(full.check_capacity(0).is_ok());
        assert!(full.check_capacity(1).is_err());
        full.known.remove("row-0");
        assert!(full.check_capacity(1).is_ok());
        assert!(full.check_capacity(2).is_err());
    }
}
