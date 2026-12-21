use super::budget::{Members, field, uuid};
use super::csv_import::{csv_ids, local_import_basis, CsvBasis, IMPORT_LIMIT, ImportReview};
use super::*;
use crate::protection::{SecretPurpose, open_ordinary_record};
use FinancePublicationError::{Rejected, Stale};
use musebench_core::finance::csv::{OrdinaryCsvRow, parse_ordinary_csv};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::time::Instant;
use zeroize::Zeroizing;

fn json_string(s: &str) -> String {
    serde_json::to_string(s).expect("string JSON")
}
fn string_with_tail(s: &Value, high: Option<u16>) -> Result<String, FinancePublicationError> {
    let text = s.as_str().ok_or(Rejected)?;
    if let Some(high) = high {
        let prefix = text.strip_suffix('\u{fffd}').ok_or(Rejected)?;
        let mut quoted = json_string(prefix);
        quoted.pop();
        use std::fmt::Write;
        write!(quoted, "\\u{high:04x}\"").map_err(|_| Rejected)?;
        Ok(quoted)
    } else {
        Ok(json_string(text))
    }
}

// The key is JSON.stringify of parseFinanceCsv's object, including its original
// property order and UTF-16 slice. Changing either changes historical row IDs.
fn row_key(parsed: &OrdinaryCsvRow) -> Result<Zeroizing<String>, FinancePublicationError> {
    let r = &parsed.value;
    Ok(Zeroizing::new(format!(
        r#"{{"date":{},"merchant":{},"amountMinor":{},"currency":{},"category":{},"flow":{},"pending":false}}"#,
        r["date"],
        string_with_tail(&r["merchant"], parsed.merchant_tail)?,
        r["amountMinor"],
        r["currency"],
        string_with_tail(&r["category"], parsed.category_tail)?,
        r["flow"]
    )))
}

fn ledger_basis(bytes: &[u8], revision: u64, item: &str, account: &str, currency: &str) -> Result<CsvBasis, FinancePublicationError> {
    let record: Members = serde_json::from_slice(bytes).map_err(|_| Rejected)?;
    if serde_json::from_str::<f64>(field(&record, "version")?.get()).map_err(|_| Rejected)? != 1.0
        || field(&record, "config")?.get() != "null"
        || field(&record, "link")?.get() != "null"
    { return Err(Rejected); }
    if serde_json::from_str::<f64>(field(&record, "revision")?.get()).map_err(|_| Rejected)? != revision as f64 {
        return Err(Stale);
    }
    local_import_basis(&record, item, account, currency)
}

const SAMPLE_ROWS: usize = 6;
const REVIEW_MONTHS: usize = 12;
const REVIEW_ROWS: usize = 20;

// The parser has already produced these bounded, display-safe text fields.
// Preserve original record order and the owner's exact duplicate decision.
struct ReviewedRow {
    date: Zeroizing<String>,
    merchant: Zeroizing<String>,
    category: Zeroizing<String>,
    flow: Zeroizing<String>,
    amount: i64,
    duplicate: bool,
    repeated: bool,
}

// Desktop-only projection accumulated at the exact point where the owner
// decides whether a row will be added. Keep it outside the import proof,
// encrypted payload and compatibility worker handoff.
#[derive(Default)]
pub(super) struct ImportImpact {
    totals: super::currency_totals::Totals,
    months: BTreeMap<String, super::currency_totals::Totals>,
    first: Option<String>,
    last: Option<String>,
    rows: Vec<ReviewedRow>,
    sample_duplicates: Vec<bool>,
    sample_repeated: Vec<bool>,
    uncategorized: usize,
}

impl ImportImpact {
    #[cfg(test)]
    pub(super) fn record(&mut self, row: &Value, duplicate: bool) -> Option<()> {
        self.record_with_repeated(row, duplicate, false)
    }
    pub(super) fn record_with_repeated(&mut self, row: &Value, duplicate: bool, repeated: bool) -> Option<()> {
        let date = row["date"].as_str()?;
        let merchant = row["merchant"].as_str()?;
        let category = row["category"].as_str()?;
        let flow = row["flow"].as_str()?;
        let amount = row["amountMinor"].as_i64()?;
        // The CSV parser already bounds these fields; retain the same explicit
        // limits at the memory boundary for the paginated projection.
        if self.rows.len() >= 10000 || date.len() != 10 || merchant.is_empty()
            || merchant.encode_utf16().count() > 180 || category.encode_utf16().count() > 80
            || !matches!(flow, "expense" | "income" | "refund" | "transfer")
            || amount.unsigned_abs() > 9_007_199_254_740_991
        { return None; }
        self.rows.push(ReviewedRow {
            date: Zeroizing::new(date.to_owned()),
            merchant: Zeroizing::new(merchant.to_owned()),
            category: Zeroizing::new(category.to_owned()),
            flow: Zeroizing::new(flow.to_owned()),
            amount,
            duplicate,
            repeated,
        });
        if self.sample_duplicates.len() < SAMPLE_ROWS {
            self.sample_duplicates.push(duplicate);
            self.sample_repeated.push(repeated);
        }
        if duplicate {
            return Some(());
        }
        if self.first.as_deref().is_none_or(|first| date < first) {
            self.first = Some(date.to_owned());
        }
        if self.last.as_deref().is_none_or(|last| date > last) {
            self.last = Some(date.to_owned());
        }
        if category == "Uncategorized" {
            self.uncategorized += 1;
        }
        self.totals.entry(flow.as_bytes(), amount, false)?;
        self.months.entry(date.get(..7)?.to_owned()).or_default().entry(flow.as_bytes(), amount, false)
    }

    pub(super) fn matches_counts(&self, proof: &Value) -> bool {
        let duplicates = self.rows.iter().filter(|row| row.duplicate).count();
        proof["rows"] == self.rows.len() && proof["duplicates"] == duplicates
            && proof["added"] == self.rows.len() - duplicates
    }
    pub(super) fn row_page(&self, code: &str, filter: &str, offset: usize) -> Option<Value> {
        if !matches!(filter, "all" | "new" | "duplicates" | "repeated") || offset % REVIEW_ROWS != 0 { return None; }
        let currency = musebench_core::finance::ordinary_amount::OrdinaryCurrency::for_code(code)?;
        let matches = |row: &&ReviewedRow| match filter {
            "new" => !row.duplicate,
            "duplicates" => row.duplicate,
            "repeated" => row.repeated,
            _ => true,
        };
        let total = self.rows.iter().filter(|row| matches(row)).count();
        if offset != 0 && offset >= total { return None; }
        let rows = self.rows.iter().enumerate().filter(|(_, row)| matches(row))
            .skip(offset).take(REVIEW_ROWS).map(|(index, row)| {
                Some(json!({"record":index + 2,"date":row.date.as_str(),"merchant":row.merchant.as_str(),
                    "category":row.category.as_str(),"flow":row.flow.as_str(),"duplicate":row.duplicate,"repeated":row.repeated,
                    "amount":currency.format_transaction(row.amount)?}))
            }).collect::<Option<Vec<_>>>()?;
        let end = offset + rows.len();
        Some(json!({"filter":filter,"currency":code,"offset":offset,"total":total,"rows":rows,
            "nextOffset":(end < total).then_some(end),
            "previousOffset":(offset > 0).then_some(offset.saturating_sub(REVIEW_ROWS))}))
    }
    pub(super) fn month_page(&self, code: &str, offset: usize) -> Option<Value> {
        if offset % REVIEW_MONTHS != 0 || (offset != 0 && offset >= self.months.len()) {
            return None;
        }
        let totals = self.totals.display(code)?;
        let mut visible_months = Vec::new();
        let mut shown_rows = 0u64;
        // At most 10,000 distinct months can occur in a validated CSV. Keep
        // exact buckets for accounting, serialize one page of twelve.
        for (month, bucket) in self.months.iter().rev().skip(offset).take(REVIEW_MONTHS) {
            let subtotal = bucket.display(code)?;
            shown_rows = shown_rows.checked_add(subtotal["transactionCount"].as_u64()?)?;
            visible_months.push(json!({"month":month,"totals":subtotal}));
        }
        visible_months.reverse();
        let omitted_rows = totals["transactionCount"].as_u64()?.checked_sub(shown_rows)?;
        Some(json!({"rows":visible_months,"monthCount":self.months.len(),"omittedRows":omitted_rows,"offset":offset}))
    }

    pub(super) fn display(&self, code: &str) -> Option<Value> {
        Some(json!({
            "totals":self.totals.display(code)?, "first":self.first, "last":self.last,
            "sampleDuplicates":self.sample_duplicates, "sampleRepeated":self.sample_repeated,
            "repeatedRows":self.rows.iter().filter(|row|row.repeated).count(), "uncategorized":self.uncategorized,
            "months":self.month_page(code, 0)?
        }))
    }
}

impl OrdinaryFinanceOwner {
    pub(crate) fn preview_import(
        &mut self,
        text: &str,
        options: &Value,
        revision: u64,
        expected: Option<[u8; 32]>,
        digits: u8,
    ) -> Result<Value, FinancePublicationError> {
        self.preview_local_import(text, options, revision, expected, digits, None)
    }

    pub(super) fn preview_local_import(
        &mut self,
        text: &str,
        options: &Value,
        revision: u64,
        expected: Option<[u8; 32]>,
        digits: u8,
        impact: Option<&mut ImportImpact>,
    ) -> Result<Value, FinancePublicationError> {
        self.forget_import();
        let label = options["accountName"].as_str().ok_or(Rejected)?;
        let currency = options["currency"].as_str().ok_or(Rejected)?;
        let (item, account) = csv_ids(label, currency)?;
        let basis = match self.ciphertext(expected)? {
            Some(mut bytes) => ledger_basis(
                open_ordinary_record(&mut bytes, SecretPurpose::Finance).map_err(|_| Rejected)?,
                revision, &item, &account, currency,
            )?,
            None if revision == 0 => CsvBasis::empty(),
            None => return Err(Stale),
        };
        self.prepare_known_import(text, options, revision, digits, &basis, impact)
    }
    pub(super) fn prepare_known_import(
        &mut self,
        text: &str,
        options: &Value,
        revision: u64,
        digits: u8,
        basis: &CsvBasis,
        mut impact: Option<&mut ImportImpact>,
    ) -> Result<Value, FinancePublicationError> {
        let currency = options["currency"].as_str().ok_or(Rejected)?;
        let label = options["accountName"]
            .as_str()
            .filter(|v| {
                !v.is_empty()
                    && v.encode_utf16().count() <= 80
                    && !v.chars().any(|c| c < ' ' || c == '\u{7f}')
            })
            .ok_or(Rejected)?;
        if digits > 20
            || text.len() > 2 * 1024 * 1024
            || revision >= 9_007_199_254_740_991
            || !matches!(options["positive"].as_str(), Some("income" | "expense"))
        {
            return Err(Rejected);
        }

        let (_, parsed) = parse_ordinary_csv(
            text,
            Some(options),
            &summary::Currency {
                code: currency,
                digits,
            },
        )
        .map_err(|_| Rejected)?;
        let (item_id, account_id) = csv_ids(label, currency)?;
        let mut payload = Zeroizing::new(Vec::from(br#"{"rows":["#));
        let mut additions = Sha256::new();
        additions.update(b"[");
        let mut occurrences = HashMap::new();
        let mut sample = Vec::new();
        let mut negative_zero = Vec::new();
        let mut added = 0;
        let mut normalize_category = false;
        let count = parsed.len();
        for (i, mut row) in parsed.into_iter().enumerate() {
            let mut canonical = row_key(&row)?;
            let occurrence = occurrences
                .entry(<[u8; 32]>::from(Sha256::digest(canonical.as_bytes())))
                .or_insert(0usize);
            let repeated = *occurrence > 0;
            let mut hash = Sha256::new();
            hash.update(account_id.as_bytes());
            hash.update([0]);
            hash.update(canonical.as_bytes());
            hash.update([0]);
            hash.update(occurrence.to_string().as_bytes());
            *occurrence += 1;
            let id = format!("csv-{:x}", hash.finalize());
            canonical.pop();
            canonical.push_str(&format!(
                r#","id":"{id}","itemId":"{item_id}","accountId":"{account_id}"}}"#
            ));
            if i != 0 {
                payload.push(b',');
            }
            payload.extend_from_slice(canonical.as_bytes());
            if payload.len() > IMPORT_LIMIT {
                return Err(Rejected);
            }
            let duplicate = basis.duplicate(&id)?;
            if row.value["category"] == "" {
                normalize_category = true;
                row.value["category"] = json!("Uncategorized");
            }
            if let Some(impact) = impact.as_deref_mut() {
                impact.record_with_repeated(&row.value, duplicate, repeated).ok_or(Rejected)?;
            }
            if !duplicate {
                if added != 0 {
                    additions.update(b",");
                }
                let normalized = super::csv_import::normalized_native_csv_row(&canonical)?;
                additions.update(normalized.as_bytes());
                added += 1;
            }
            if i < SAMPLE_ROWS {
                let mut shown = row.value;
                shown["id"] = json!(id);
                shown["itemId"] = json!(item_id);
                shown["accountId"] = json!(account_id);
                if row.negative_zero {
                    negative_zero.push(i);
                }
                sample.push(shown);
            }
        }
        basis.check_capacity(added)?;
        additions.update(b"]");
        let marker = if normalize_category { r#","normalizeCategory":true"# } else { "" };
        payload.extend_from_slice(format!(r#"],"label":{},"itemId":"{item_id}","accountId":"{account_id}","currency":"{currency}"{marker}}}"#,json_string(label)).as_bytes());
        if payload.len() > IMPORT_LIMIT {
            return Err(Rejected);
        }
        self.revalidate().map_err(|_| Rejected)?;
        let proof = json!({"id":uuid()?,"revision":revision,"columns":options["columns"],"rows":count,"added":added,"duplicates":count-added,"bytes":payload.len(),"sha256":format!("{:x}",Sha256::digest(&*payload))});
        let confirmation = json!({"additionsSha256":format!("{:x}",additions.finalize()),"label":label,"itemId":item_id,"accountId":account_id,"currency":currency});
        self.import_review = Some(ImportReview {
            scope: proof.clone(),
            created: Instant::now(),
            payload: Some(payload),
            impact: None,
        });
        Ok(
            json!({"proof":proof,"confirmation":confirmation,"sample":sample,"negativeZero":negative_zero}),
        )
    }
}

#[cfg(test)]
mod repeated_review_tests {
 use super::*;
 #[test]
 fn review_reaches_every_month_across_three_pages() {
  let mut impact = ImportImpact::default();
  for year in 2024..=2026 {
   for month in 1..=(if year == 2026 { 1 } else { 12 }) {
    let row = json!({"date":format!("{year}-{month:02}-01"),"merchant":"Example",
     "category":"Food","flow":"expense","amountMinor":100});
    impact.record_with_repeated(&row, false, false).unwrap();
   }
  }
  // A row already present in the saved ledger must not inflate any month.
  let duplicate = json!({"date":"2026-01-01","merchant":"Example",
   "category":"Food","flow":"expense","amountMinor":100});
  impact.record_with_repeated(&duplicate, true, false).unwrap();
  let mut seen = std::collections::BTreeSet::new();
  for (offset, count, omitted) in [(0, 12, 13), (12, 12, 13), (24, 1, 24)] {
   let page = impact.month_page("USD", offset).unwrap();
   assert_eq!(page["monthCount"], 25);
   assert_eq!(page["omittedRows"], omitted);
   let rows = page["rows"].as_array().unwrap();
   assert_eq!(rows.len(), count);
   for row in rows {
    assert!(seen.insert(row["month"].as_str().unwrap().to_owned()));
    assert_eq!(row["totals"]["transactionCount"], 1);
   }
  }
  assert_eq!(seen.len(), 25);
  assert!(seen.contains("2024-01") && seen.contains("2026-01"));
  assert!(impact.month_page("USD", 36).is_none());
  assert!(impact.month_page("USD", 1).is_none());
 }
 #[test]
 fn repeated_rows_are_independent_of_saved_duplicate_status() {
  let row=json!({"date":"2026-01-01","merchant":"Example","category":"Food","flow":"expense","amountMinor":100});
  let mut impact=ImportImpact::default();
  impact.record_with_repeated(&row,false,false).unwrap();
  impact.record_with_repeated(&row,false,true).unwrap();
  impact.record_with_repeated(&row,true,true).unwrap();
  let display=impact.display("USD").unwrap();assert_eq!(display["repeatedRows"],2);
  let page=impact.row_page("USD","repeated",0).unwrap();assert_eq!(page["total"],2);
  assert_eq!(page["rows"][0]["record"],3);assert_eq!(page["rows"][0]["duplicate"],false);
  assert_eq!(page["rows"][1]["record"],4);assert_eq!(page["rows"][1]["duplicate"],true);
  assert_eq!(display["totals"]["transactionCount"],2);
 }
}
