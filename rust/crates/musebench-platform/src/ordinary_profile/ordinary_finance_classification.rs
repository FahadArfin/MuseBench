// Corrections keep the original statement occurrence ID. This lets the same
// input file deduplicate on a later import, even after changing its category.
use super::super::budget::{field, span, uuid, Members};
use super::*;
use crate::protection::open_ordinary_record;
use serde::Deserializer;
use serde_json::value::RawValue;
use std::{
    collections::BTreeSet,
    ops::Range,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, FinancePublicationError>;
const MAX_BATCH: usize = 50;
const MAX_REVISION: i64 = 9_007_199_254_740_991;

#[derive(Default)]
pub(super) struct Changes {
    pending: Option<Grant>,
    undo: Option<Grant>,
}

// Keep only bounded edits, never the full ledger, payer data or statement
// plaintext. The cipher digest fixes the exact original byte positions.
struct Grant {
    cipher: [u8; 32],
    revision: i64,
    edits: Vec<Edit>,
    public: Value,
    created: Instant,
}
struct Edit {
    range: Range<usize>,
    replacement: Zeroizing<Vec<u8>>,
    revision: bool,
}

// A duplicate field, including an escaped spelling, would make a byte-range
// update ambiguous. Unrelated values remain borrowed and are never decoded.
const MAX_OBJECT_FIELDS: usize = 65_536;

fn object(text: &str) -> Result<Members<'_>> {
    object_bounded(text, MAX_OBJECT_FIELDS)
}

fn object_bounded(text: &str, limit: usize) -> Result<Members<'_>> {
    struct Fields(usize);
    impl<'de> serde::de::Visitor<'de> for Fields {
        type Value = Members<'de>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a Finance record")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut out = Members::new();
            while let Some(name) = map.next_key::<serde_bytes::ByteBuf>()? {
                if out.len() >= self.0 {
                    return Err(serde::de::Error::custom("field limit exceeded"));
                }
                let raw = map.next_value::<&'de RawValue>()?;
                if out.insert(name, raw).is_some() {
                    return Err(serde::de::Error::custom("duplicate field"));
                }
            }
            Ok(out)
        }
    }
    let mut decoder = serde_json::Deserializer::from_str(text);
    let fields = decoder.deserialize_map(Fields(limit)).map_err(|_| Rejected)?;
    decoder.end().map_err(|_| Rejected)?;
    Ok(fields)
}

fn text(row: &Members<'_>, key: &str) -> Result<String> {
    serde_json::from_str(field(row, key)?.get()).map_err(|_| Rejected)
}

fn array<'a>(ledger: &Members<'a>, key: &str, limit: usize) -> Result<Vec<&'a RawValue>> {
    struct Bounded(usize);
    impl<'de> serde::de::Visitor<'de> for Bounded {
        type Value = Vec<&'de RawValue>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a bounded array")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            let mut rows = Vec::new();
            while rows.len() < self.0 {
                match seq.next_element()? {
                    Some(row) => rows.push(row),
                    None => return Ok(rows),
                }
            }
            if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                return Err(serde::de::Error::custom("array limit exceeded"));
            }
            Ok(rows)
        }
    }
    let mut decoder = serde_json::Deserializer::from_str(field(ledger, key)?.get());
    let rows = decoder.deserialize_seq(Bounded(limit)).map_err(|_| Rejected)?;
    decoder.end().map_err(|_| Rejected)?;
    Ok(rows)
}

fn record<'a>(ledger: &Members<'a>, key: &str, limit: usize, id: &str) -> Result<Members<'a>> {
    let mut found = None;
    for row in array(ledger, key, limit)? {
        let row = object(row.get())?;
        if text(&row, "id")? == id {
            if found.is_some() {
                return Err(Rejected);
            }
            found = Some(row);
        }
    }
    found.ok_or(Stale)
}

fn valid_id(id: &str, digits: usize) -> bool {
    id.strip_prefix("csv-").is_some_and(|hex| {
        hex.len() == digits
            && hex
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}

fn valid_flow(flow: &str, amount: i64) -> bool {
    match flow {
        "expense" => amount >= 0,
        "income" | "refund" => amount <= 0,
        "transfer" => true,
        _ => false,
    }
}

// The button and the actual write both require a linked pair of original CSV
// source and imported account records. A bank's transaction ID is insufficient.
pub(in crate::ordinary_profile::native::ordinary_finance_owner) fn imported_account(
    ledger: &Members<'_>,
    selected: &Value,
) -> Result<String> {
    let account = selected["accountId"].as_str().ok_or(Rejected)?;
    let item = account.strip_suffix("-account").ok_or(Rejected)?;
    let currency = selected["currency"].as_str().ok_or(Rejected)?;
    let amount = selected["amountMinor"].as_i64().ok_or(Rejected)?;
    if selected["pending"] != false
        || !valid_id(item, 24)
        || !valid_id(selected["id"].as_str().ok_or(Rejected)?, 64)
        || !valid_flow(selected["flow"].as_str().ok_or(Rejected)?, amount)
        || amount.unsigned_abs() > 100_000_000_000
        || !selected["date"]
            .as_str()
            .is_some_and(source_inventory::date)
        || !selected["category"].as_str().is_some_and(category_ok)
    {
        return Err(Rejected);
    }
    let source = record(ledger, "items", 16, item)?;
    let row = record(ledger, "accounts", 100, account)?;
    let name = text(&row, "name")?;
    let digest = format!("{:x}", Sha256::digest(format!("{name}\0{currency}")));
    if item[4..] != digest[..24]
        || text(&source, "source")? != "csv"
        || text(&source, "status")? != "imported"
        || text(&row, "type")? != "imported"
        || text(&row, "itemId")? != item
        || text(&row, "currency")? != currency
        || !category_ok(&name)
    {
        return Err(Rejected);
    }
    Ok(name)
}

fn contribution(flow: &str, total: i64, currency: OrdinaryCurrency) -> Result<Value> {
    let (income, spending) = match flow {
        "expense" | "refund" => (0, total),
        "income" => (-total, 0),
        "transfer" => (0, 0),
        _ => return Err(Rejected),
    };
    Ok(json!({
        "income":currency.format(income, false, false).ok_or(Rejected)?,
        "spending":currency.format(spending, false, false).ok_or(Rejected)?,
        "cashFlow":currency.format(income - spending, false, false).ok_or(Rejected)?
    }))
}

// A pure recategorization leaves income and total spending unchanged, even
// though the two categories and their budget progress can move substantially.
fn category_effects(
    old: (&str, &str),
    new: (&str, &str),
    total: i64,
    currency: OrdinaryCurrency,
) -> Result<Vec<Value>> {
    let spent = |flow: &str| {
        if matches!(flow, "expense" | "refund") {
            total
        } else {
            0
        }
    };
    let mut effects = Vec::new();
    let mut add = |category: &str, delta: i64| -> Result<()> {
        if delta != 0 {
            effects.push(json!({
                "category":category, "increase":delta > 0,
                "amount":currency.format(delta.abs(), false, false).ok_or(Rejected)?
            }));
        }
        Ok(())
    };
    if old.0 == new.0 {
        add(old.0, spent(new.1) - spent(old.1))?;
    } else {
        add(old.0, -spent(old.1))?;
        add(new.0, spent(new.1))?;
    }
    Ok(effects)
}

fn plan(
    bytes: &[u8],
    cipher: [u8; 32],
    revision: i64,
    selected: &Value,
    category: &str,
    flow: &str,
    batch: bool,
    omitted: &BTreeSet<usize>,
) -> Result<Option<Grant>> {
    let ledger = object(std::str::from_utf8(bytes).map_err(|_| Rejected)?)?;
    let raw_revision = field(&ledger, "revision")?;
    // Reserve the next revision for the matching undo.
    if !(0..=MAX_REVISION - 2).contains(&revision)
        || raw_revision.get().parse::<i64>().ok() != Some(revision)
    {
        return Err(Stale);
    }
    let name = imported_account(&ledger, selected)?;
    let id = selected["id"].as_str().ok_or(Rejected)?;
    let account = selected["accountId"].as_str().ok_or(Rejected)?;
    let item = account.strip_suffix("-account").ok_or(Rejected)?;
    let code = selected["currency"].as_str().ok_or(Rejected)?;
    let currency = OrdinaryCurrency::for_code(code).ok_or(Rejected)?;
    let old_category = selected["category"].as_str().ok_or(Rejected)?;
    let old_flow = selected["flow"].as_str().ok_or(Rejected)?;
    let merchant = selected["merchant"].as_str().ok_or(Rejected)?;
    let amount = selected["amountMinor"].as_i64().ok_or(Rejected)?;
    let date = selected["date"].as_str().ok_or(Rejected)?;
    let month = date.get(..7).ok_or(Rejected)?;
    if omitted.len() >= MAX_BATCH
        || !batch && !omitted.is_empty()
        || !category_ok(category)
        || !valid_flow(flow, amount)
        || old_category == category && old_flow == flow
        || merchant.encode_utf16().count() > 180
        || merchant.chars().any(char::is_control)
        || batch && merchant.trim().is_empty()
    {
        return Err(Rejected);
    }
    let mut edits = vec![Edit {
        range: span(bytes, raw_revision),
        replacement: Zeroizing::new((revision + 1).to_string().into_bytes()),
        revision: true,
    }];
    let mut found = false;
    let mut rows = Vec::new();
    let mut omitted_rows = Vec::new();
    let mut remaining_matches = 0usize;
    let mut total = 0i64;
    let mut seen = BTreeSet::new();
    for (index, raw) in array(&ledger, "transactions", 25_000)?
        .into_iter()
        .enumerate()
    {
        let row = object(raw.get())?;
        let row_id = text(&row, "id")?;
        let selected_row = row_id == id;
        if !seen.insert(row_id.clone()) {
            return Err(Rejected);
        }
        if !selected_row && (!batch || text(&row, "accountId")? != account) {
            continue;
        }
        let posted = field(&row, "pending")?.get() == "false";
        let row_date = text(&row, "date")?;
        let value = field(&row, "amountMinor")?
            .get()
            .parse::<i64>()
            .map_err(|_| Rejected)?;
        let matches = posted
            && text(&row, "accountId")? == account
            && text(&row, "itemId")? == item
            && text(&row, "currency")? == code
            && text(&row, "category")? == old_category
            && text(&row, "flow")? == old_flow
            && row_date.starts_with(month)
            && text(&row, "merchant")? == merchant
            && value.signum() == amount.signum();
        if selected_row {
            if !matches || row_date != date || value != amount {
                return Err(Stale);
            }
            found = true;
        }
        if !matches {
            continue;
        }
        if !valid_id(&row_id, 64)
            || !source_inventory::date(&row_date)
            || value.unsigned_abs() > 100_000_000_000
            || !valid_flow(flow, value)
        {
            return Err(Rejected);
        }
        // Reserve a place for the selected row even when it appears last.
        // Additional matches require a new explicit review.
        let limit = if found { MAX_BATCH } else { MAX_BATCH - 1 };
        if !selected_row && rows.len() + omitted_rows.len() >= limit {
            remaining_matches += 1;
            continue;
        }
        let money = currency.format_transaction(value).ok_or(Rejected)?;
        let display = json!({"selected":selected_row, "position":index + 1,
            "date":row_date, "amount":money});
        // Positions are only exclusions within this exact revision and
        // merchant scope. They never authorize another transaction or account.
        if omitted.contains(&(index + 1)) {
            if selected_row {
                return Err(Rejected);
            }
            omitted_rows.push(display);
            continue;
        }
        total += value;
        rows.push(display);
        for (key, before, after) in [
            ("category", old_category, category),
            ("flow", old_flow, flow),
        ] {
            if before != after {
                edits.push(Edit {
                    range: span(bytes, field(&row, key)?),
                    replacement: Zeroizing::new(serde_json::to_vec(after).map_err(|_| Rejected)?),
                    revision: false,
                });
            }
        }
    }
    if !found || omitted_rows.len() != omitted.len() {
        return Err(Stale);
    }
    edits.sort_by_key(|edit| edit.range.start);
    let public = json!({
        "reviewId":uuid()?, "revision":revision, "batch":batch,
        "account":name, "merchant":merchant, "month":month, "currency":code, "rows":rows,
        "omittedRows":omitted_rows, "remainingMatches":remaining_matches,
        "oldCategory":old_category, "category":category, "oldFlow":old_flow, "flow":flow,
        "effects":category_effects((old_category, old_flow), (category, flow), total, currency)?,
        "before":contribution(old_flow, total, currency)?,
        "after":contribution(flow, total, currency)?
    });
    Ok(Some(Grant {
        cipher,
        revision,
        edits,
        public,
        created: Instant::now(),
    }))
}

fn splice(bytes: &[u8], grant: &Grant, undo: bool) -> Result<(Zeroizing<Vec<u8>>, Vec<Edit>)> {
    let mut cursor = 0;
    let mut reverse = Vec::new();
    // Preallocate once. Growing a Vec that already contains unrelated provider
    // fields would leave a stale plaintext allocation behind.
    let length = grant
        .edits
        .iter()
        .try_fold(bytes.len(), |n, edit| {
            n.checked_sub(edit.range.len())?
                .checked_add(edit.replacement.len())
        })
        .filter(|&n| n <= LIMIT as usize)
        .ok_or(Rejected)?;
    let mut next = Zeroizing::new(Vec::with_capacity(length));
    for edit in &grant.edits {
        next.extend_from_slice(bytes.get(cursor..edit.range.start).ok_or(Stale)?);
        let start = next.len();
        next.extend_from_slice(&edit.replacement);
        if !undo {
            // Restore exact escape sequences for the two labels. Revisions
            // always advance, including when undoing an earlier correction.
            let prior = if edit.revision {
                (grant.revision + 2).to_string().into_bytes()
            } else {
                bytes.get(edit.range.clone()).ok_or(Stale)?.to_vec()
            };
            reverse.push(Edit {
                range: start..next.len(),
                replacement: Zeroizing::new(prior),
                revision: edit.revision,
            });
        }
        cursor = edit.range.end;
    }
    next.extend_from_slice(bytes.get(cursor..).ok_or(Stale)?);
    Ok((next, reverse))
}

impl OrdinaryFinanceWorkspace {
    pub fn discard_classification(&mut self) {
        self.classification.pending = None;
    }

    pub fn forget_classification_undo(&mut self) {
        self.classification.undo = None;
    }

    fn with_classification_record<T>(
        &self,
        read: impl FnOnce(&[u8], [u8; 32]) -> Result<T>,
    ) -> Result<T> {
        let ReaderSource::Existing(owner) = &self.reader.source else {
            return Err(Stale);
        };
        if !SecretProtector::windows().available(SecretPurpose::Finance) {
            return Err(Rejected);
        }
        let cipher = match &self.reader.provider {
            Some(basis) if basis.read_only => return Err(Rejected),
            Some(basis) => basis.cipher,
            None => owner
                .cold_state
                .as_ref()
                .and_then(|s| s.cipher)
                .ok_or(Stale)?,
        };
        let mut data = owner.ciphertext(Some(cipher))?.ok_or(Stale)?;
        let plain =
            open_ordinary_record(&mut data, SecretPurpose::Finance).map_err(|_| Rejected)?;
        let result = read(plain, cipher)?;
        owner.revalidate().map_err(|_| Rejected)?;
        Ok(result)
    }

    pub fn review_classification(
        &mut self,
        revision: i64,
        selected: &Value,
        category: &str,
        flow: &str,
        batch: bool,
    ) -> Result<Option<Value>> {
        self.review_classification_excluding(
            revision,
            selected,
            category,
            flow,
            batch,
            &BTreeSet::new(),
        )
    }

    pub fn review_classification_excluding(
        &mut self,
        revision: i64,
        selected: &Value,
        category: &str,
        flow: &str,
        batch: bool,
        omitted: &BTreeSet<usize>,
    ) -> Result<Option<Value>> {
        self.discard_classification();
        let grant = self.with_classification_record(|plain, cipher| {
            plan(
                plain, cipher, revision, selected, category, flow, batch, omitted,
            )
        })?;
        let review = grant.as_ref().map(|g| g.public.clone());
        self.classification.pending = grant;
        Ok(review)
    }

    // A reverse edit is only available against the very next confirmed
    // ciphertext, in this workspace. The caller cannot supply arbitrary patches.
    pub fn apply_classification(&mut self, review: &Value, undo: bool) -> Result<Value> {
        let grant = if undo {
            self.classification.undo.take()
        } else {
            self.classification.pending.take()
        }
        .ok_or(Stale)?;
        if &grant.public != review || !undo && grant.created.elapsed() >= Duration::from_secs(600) {
            return Err(Stale);
        }
        let (next, reverse) = self.with_classification_record(|plain, cipher| {
            if grant.cipher != cipher {
                return Err(Stale);
            }
            splice(plain, &grant, undo)
        })?;
        let revision = grant.revision + 1;
        let ReaderSource::Existing(owner) = &mut self.reader.source else {
            return Err(Stale);
        };
        self.reviewed_budget = None;
        self.bank_review = None;
        self.reviewed_transfer = None;
        self.classification = Changes::default();
        owner.forget_import();
        owner.reviews = Default::default();
        let cipher = if let Some(basis) = &mut self.reader.provider {
            owner.publish_provider_edit(basis, grant.cipher, next, revision)?;
            basis.cipher
        } else {
            let digest: [u8; 32] = Sha256::digest(&*next).into();
            let (_, hash) = owner.publish_edit(Some(grant.cipher), |_| Ok((next, ())))?;
            let receipt = json!({"revision":revision, "sha256":hash});
            owner.confirm_direct_publication(&receipt, |plain, _| {
                (<[u8; 32]>::from(Sha256::digest(plain)) == digest).then_some(())
            })?;
            owner
                .cold_state
                .as_ref()
                .and_then(|state| state.cipher)
                .ok_or_else(|| {
                    owner.fence_unknown();
                    Unknown
                })?
        };
        let mut receipt = grant.public;
        // The undo receipt needs only the rows that actually changed.
        if let Some(record) = receipt.as_object_mut() {
            record.remove("omittedRows");
        }
        receipt["revision"] = json!(revision);
        if !undo {
            self.classification.undo = Some(Grant {
                cipher,
                revision,
                edits: reverse,
                public: receipt.clone(),
                created: Instant::now(),
            });
        }
        Ok(receipt)
    }
}

#[cfg(test)]
mod bounded_array_tests {
    use super::*;

    #[test]
    fn large_batch_reserves_selected_row_and_tracks_unreviewed_matches() {
        let account_name = "Test account";
        let digest = format!("{:x}", Sha256::digest(format!("{account_name}\0USD")));
        let item = format!("csv-{}", &digest[..24]);
        let account = format!("{item}-account");
        let rows: Vec<Value> = (0..52).map(|i| json!({
            "id":format!("csv-{i:064x}"), "itemId":item, "accountId":account,
            "currency":"USD", "amountMinor":100, "pending":false,
            "date":"2026-11-02", "category":"Old", "flow":"expense", "merchant":"Shop"
        })).collect();
        let bytes = serde_json::to_vec(&json!({"revision":1,
            "items":[{"id":item,"source":"csv","status":"imported"}],
            "accounts":[{"id":account,"itemId":item,"name":account_name,"type":"imported","currency":"USD"}],
            "transactions":rows})).unwrap();
        let selected = rows.last().unwrap();
        let grant = plan(&bytes,[1;32],1,selected,"New","expense",true,&BTreeSet::new()).unwrap().unwrap();
        assert_eq!(grant.public["rows"].as_array().unwrap().len(), 50);
        assert_eq!(grant.public["remainingMatches"], 2);
        assert!(grant.public["rows"].as_array().unwrap().iter().any(|r| r["selected"] == true));
        let (next, _) = splice(&bytes, &grant, false).unwrap();
        let updated: Value = serde_json::from_slice(&next).unwrap();
        assert_eq!(updated["revision"], 2);
        assert_eq!(updated["transactions"].as_array().unwrap().iter().filter(|r| r["category"] == "New").count(), 50);
        let remaining = &updated["transactions"][49];
        let next_grant = plan(&next,[2;32],2,remaining,"New","expense",true,&BTreeSet::new()).unwrap().unwrap();
        assert_eq!(next_grant.public["rows"].as_array().unwrap().len(), 2);
        assert_eq!(next_grant.public["remainingMatches"], 0);
        let omitted = BTreeSet::from([1]);
        let review = plan(&bytes,[1;32],1,selected,"New","expense",true,&omitted).unwrap().unwrap();
        assert_eq!(review.public["rows"].as_array().unwrap().len(), 49);
        assert_eq!(review.public["omittedRows"].as_array().unwrap().len(), 1);
        assert_eq!(review.public["remainingMatches"], 2);
    }

    #[test]
    fn rejects_rows_above_the_limit() {
        let ledger = object(r#"{"rows":[1,2,3]}"#).unwrap();
        assert!(array(&ledger, "rows", 2).is_err());
        assert_eq!(array(&ledger, "rows", 3).unwrap().len(), 3);
        assert!(array(&ledger, "rows", 0).is_err());
        let empty = object(r#"{"rows":[]}"#).unwrap();
        assert!(array(&empty, "rows", 0).unwrap().is_empty());
    }
}

#[cfg(test)]
#[test]
fn classification_objects_bound_fields_and_reject_escaped_duplicates() {
    assert!(object_bounded("{}", 0).is_ok());
    assert!(object_bounded(r#"{"a":1,"b":2}"#, 2).is_ok());
    assert!(object_bounded(r#"{"a":1,"b":2}"#, 1).is_err());
    assert!(object_bounded(r#"{"a":1,"\u0061":2}"#, 2).is_err());
    assert!(object_bounded(r#"{"a":[}"#, 2).is_err());
}
