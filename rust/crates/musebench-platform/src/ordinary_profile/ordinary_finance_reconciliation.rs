// Local transaction evidence only. No pairing, category correction, or
// deduplication is ever written to the authenticated ledger.
use musebench_core::finance::summary::calendar_day_number;
use std::collections::BTreeMap as ReviewMap;

const RELATED_PAGE: usize = 12;
const TRANSFER_DAYS: i64 = 3;
const REFUND_DAYS: i64 = 90;

#[derive(Clone, Copy, PartialEq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
enum TransferMatch {
    Unique,
    Ambiguous,
    Unmatched,
}

#[derive(Clone, Copy)]
struct TransferLeg {
    account: usize,
    currency: [u8; 3],
    amount: i64,
    day: i64,
}

#[derive(Default)]
struct TransferGroup {
    total: usize,
    accounts: ReviewMap<usize, Vec<usize>>,
}

// An index by currency, signed integer amount and posting day keeps the
// comparison bounded even for thousands of repeated same-day transfers.
#[derive(Default)]
struct TransferIndex {
    accounts: ReviewMap<Vec<u8>, usize>,
    legs: ReviewMap<usize, TransferLeg>,
    groups: ReviewMap<([u8; 3], i64, i64), TransferGroup>,
}

fn posting_day(row: &Row) -> Option<i64> {
    calendar_day_number(std::str::from_utf8(&row.date.0).ok()?).ok()
}

impl TransferIndex {
    fn add(&mut self, index: usize, row: &Row, raw: &str) -> Option<()> {
        if row.flow.0 != b"transfer" {
            return Some(());
        }
        let (amount, pending, _) = activity::amount(raw)?;
        if pending || amount == 0 {
            return Some(());
        }
        if row.account_id.0.is_empty() || row.account_id.0.len() > 501 * 3 {
            return None;
        }
        let next = self.accounts.len();
        let account = *self
            .accounts
            .entry(row.account_id.0.clone())
            .or_insert(next);
        if account >= 100 {
            return None;
        }
        let leg = TransferLeg {
            account,
            amount,
            day: posting_day(row)?,
            currency: row.currency.0.as_slice().try_into().ok()?,
        };
        self.legs.insert(index, leg);
        let group = self
            .groups
            .entry((leg.currency, leg.amount, leg.day))
            .or_default();
        group.total += 1;
        group.accounts.entry(account).or_default().push(index);
        Some(())
    }

    fn opposite(&self, leg: TransferLeg) -> impl Iterator<Item = &TransferGroup> {
        (-TRANSFER_DAYS..=TRANSFER_DAYS).filter_map(move |delta| {
            self.groups
                .get(&(leg.currency, -leg.amount, leg.day + delta))
        })
    }

    fn count(&self, leg: TransferLeg) -> (usize, Option<usize>) {
        let mut total = 0;
        let mut first = None;
        for group in self.opposite(leg) {
            total += group.total - group.accounts.get(&leg.account).map_or(0, Vec::len);
            if first.is_none() {
                first = group
                    .accounts
                    .iter()
                    .find(|(account, _)| **account != leg.account)
                    .and_then(|(_, slots)| slots.first().copied());
            }
        }
        (total, first)
    }

    fn status(&self, index: usize) -> Option<(TransferMatch, usize)> {
        let &leg = self.legs.get(&index)?;
        let (count, first) = self.count(leg);
        // A single candidate is ambiguous when the other side could match
        // another debit or credit. Both searches ignore the current filters.
        let status = match (count, first) {
            (0, _) => TransferMatch::Unmatched,
            (1, Some(other)) if self.count(*self.legs.get(&other)?) == (1, Some(index)) => {
                TransferMatch::Unique
            }
            _ => TransferMatch::Ambiguous,
        };
        Some((status, count))
    }

    fn candidates(&self, index: usize) -> Vec<(usize, i64)> {
        let Some(&leg) = self.legs.get(&index) else {
            return Vec::new();
        };
        let mut candidates = Vec::new();
        for group in self.opposite(leg) {
            for (&account, slots) in &group.accounts {
                if account != leg.account {
                    for &other in slots {
                        candidates.push((other, self.legs[&other].day - leg.day));
                    }
                }
            }
        }
        candidates.sort_unstable_by_key(|&(slot, days)| (days.abs(), days, slot));
        candidates
    }
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum RelatedKind {
    Transfers,
    History,
    Refunds,
    Duplicates,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DetailRequest {
    slot: usize,
    id: String,
    kind: RelatedKind,
    offset: usize,
    #[serde(default)]
    direct: bool,
    #[serde(default)]
    compare: Option<CompareRequest>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CompareRequest {
    slot: usize,
    fingerprint: String,
}

fn evidence_fingerprint(raw: &RawValue) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(raw.get().as_bytes()))
}

fn decorate_activity(
    row: &mut Value,
    index: usize,
    transfers: &TransferIndex,
) -> Result<(), FinancePublicationError> {
    let amount = row["amountMinor"].as_i64().ok_or(Rejected)?;
    let money = row["currency"]
        .as_str()
        .and_then(OrdinaryCurrency::for_code)
        .and_then(|c| c.format_transaction(amount))
        .ok_or(Rejected)?;
    row["formattedAmount"] = json!(money);
    if let Some((status, count)) = transfers.status(index) {
        row["transferMatch"] = json!(status);
        row["candidateCount"] = json!(count);
    }
    Ok(())
}

impl DetailRequest {
    fn validate(&self) -> Result<(), FinancePublicationError> {
        if self.slot >= REVIEW_PAGE
            || self.id.is_empty()
            || self.id.len() > 501 * 3
            || self.offset >= LIMIT_ROWS
            || self.offset % RELATED_PAGE != 0
            || self.compare.as_ref().is_some_and(|c| {
                c.slot >= RELATED_PAGE || c.fingerprint.len() != 64
                    || !c.fingerprint.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    || !matches!(self.kind, RelatedKind::Transfers | RelatedKind::Refunds | RelatedKind::Duplicates)
            })
        {
            return Err(Rejected);
        }
        Ok(())
    }

    fn project(
        &self,
        raw: &[&RawValue],
        indices: &[usize],
        page: &[Value],
        transfers: &TransferIndex,
    ) -> Result<Value, FinancePublicationError> {
        let selected = page
            .get(self.slot)
            .filter(|r| r["id"] == self.id)
            .ok_or(Stale)?;
        let index = *indices.get(self.slot).ok_or(Stale)?;
        let target: Row = serde_json::from_str(raw.get(index).ok_or(Stale)?.get()).map_err(|_| Rejected)?;
        let day = posting_day(&target).ok_or(Rejected)?;
        let amount = selected["amountMinor"].as_i64().ok_or(Rejected)?;
        let posted = selected["pending"] == false;
        let flow = selected["flow"].as_str().ok_or(Rejected)?;
        let key = std::str::from_utf8(&target.merchant.0)
            .ok()
            .map(merchant_key)
            .filter(|name| !name.is_empty());
        let mut history = Vec::new();
        let mut refunds = Vec::new();
        let mut duplicates = Vec::new();
        let mut totals = super::currency_totals::Totals::default();
        // Related entries are scoped to this account and currency across all
        // saved dates. The transfer comparison alone crosses account boundaries.
        for (other, data) in raw.iter().enumerate() {
            let row: Row = serde_json::from_str(data.get()).map_err(|_| Rejected)?;
            if row.account_id != target.account_id || row.currency != target.currency {
                continue;
            }
            let exact_name = row.merchant == target.merchant;
            let same_merchant = exact_name
                || key.as_ref().is_some_and(|wanted| {
                    std::str::from_utf8(&row.merchant.0).is_ok_and(|s| merchant_key(s) == *wanted)
                });
            if !same_merchant {
                continue;
            }
            let (value, is_pending, _) = activity::amount(data.get()).ok_or(Rejected)?;
            totals
                .entry(&row.flow.0, value, is_pending)
                .ok_or(Rejected)?;
            if other == index {
                continue;
            }
            let delta = posting_day(&row).ok_or(Rejected)? - day;
            history.push((other, delta));
            if !posted || is_pending {
                continue;
            }
            if flow == "expense"
                && row.flow.0 == b"expense"
                && delta == 0
                && exact_name
                && amount == value
            {
                duplicates.push((other, delta));
            }
            let reversal = match (flow, row.flow.0.as_slice()) {
                ("expense", b"refund") => amount > 0 && (0..=REFUND_DAYS).contains(&delta),
                ("refund", b"expense") => amount < 0 && (-REFUND_DAYS..=0).contains(&delta),
                _ => false,
            };
            if reversal && value == -amount && key.is_some() {
                refunds.push((other, delta));
            }
        }
        history.sort_by_key(|&(_, delta)| std::cmp::Reverse(delta));
        refunds.sort_by_key(|&(_, delta)| delta.abs());
        let candidates = transfers.candidates(index);
        let related = match self.kind {
            RelatedKind::History => &history,
            RelatedKind::Transfers if transfers.legs.contains_key(&index) => &candidates,
            RelatedKind::Refunds if posted && matches!(flow, "expense" | "refund") => &refunds,
            RelatedKind::Duplicates if posted && flow == "expense" => &duplicates,
            _ => return Err(Rejected),
        };
        if self.offset > 0 && self.offset >= related.len() {
            return Err(Stale);
        }
        let end = (self.offset + RELATED_PAGE).min(related.len());
        let range = &related[self.offset..end];
        let slots = range.iter().map(|p| p.0).collect::<Vec<_>>();
        let (mut rows, _) = activity::review_rows(raw, &slots).ok_or(Rejected)?;
        let mut comparison = None;
        for (position, (row, &(slot, delta))) in rows.iter_mut().zip(range).enumerate() {
            decorate_activity(row, slot, transfers)?;
            row["daysFromSelected"] = json!(delta);
            // The list is evidence only. No record identifiers are required
            // for opening or changing a second source.
            row.as_object_mut().ok_or(Rejected)?.remove("id");
            if matches!(self.kind, RelatedKind::Transfers | RelatedKind::Refunds | RelatedKind::Duplicates) {
                let fingerprint = evidence_fingerprint(raw.get(slot).ok_or(Stale)?);
                if let Some(request) = &self.compare {
                    if request.slot == position {
                        if request.fingerprint != fingerprint {
                            return Err(Stale);
                        }
                        comparison = Some(row.clone());
                    }
                }
                row["reviewFingerprint"] = json!(fingerprint);
            }
        }
        if self.compare.is_some() && comparison.is_none() {
            return Err(Stale);
        }
        let totals = totals
            .display(selected["currency"].as_str().ok_or(Rejected)?)
            .ok_or(Rejected)?;
        Ok(json!({
            "selected":selected, "rows":rows, "comparison":comparison, "offset":self.offset, "total":related.len(),
            "nextOffset":(end < related.len()).then_some(end),
            "previousOffset":self.offset.checked_sub(RELATED_PAGE),
            "history":history.len(), "transfers":candidates.len(),
            "refunds":refunds.len(), "duplicates":duplicates.len(),
            "pending":totals["pendingCount"], "spending":totals["spending"],
            "income":totals["income"], "cashFlow":totals["cashFlow"],
            "merchantTotals":totals
        }))
    }
}

#[cfg(test)]
mod stale_detail_tests {
    use super::*;

    #[test]
    fn missing_detail_source_index_is_stale() {
        let request = DetailRequest { slot: 0, id: "row".into(), kind: RelatedKind::History, offset: 0, direct: false, compare: None };
        let page = [json!({"id":"row"})];
        let raw: &[&RawValue] = &[];
        assert!(matches!(request.project(raw, &[0], &page, &TransferIndex::default()), Err(Stale)));
    }
}

#[cfg(test)]
mod reconciliation_projection_tests {
    use super::*;

    fn transaction(id: &str, account: &str, amount: i64, flow: &str) -> Value {
        json!({
            "id": id, "accountId": account, "date": "2026-11-03",
            "merchant": "Fixture", "category": "Other", "currency": "USD",
            "amountMinor": amount, "pending": false, "flow": flow
        })
    }

    fn index(raw: &[&RawValue]) -> TransferIndex {
        let mut index = TransferIndex::default();
        for (slot, value) in raw.iter().enumerate() {
            let row: Row = serde_json::from_str(value.get()).unwrap();
            index.add(slot, &row, value.get()).unwrap();
        }
        index
    }

    #[test]
    fn transfer_projection_is_reciprocal_and_never_exposes_related_ids() {
        let mut records = vec![
            transaction("selected", "checking", -1250, "transfer"),
            transaction("private-credit", "savings", 1250, "transfer"),
        ];
        for ambiguous in [false, true] {
            if ambiguous {
                records.push(transaction("private-credit-2", "savings", 1250, "transfer"));
            }
            let owned = records.iter().map(serde_json::value::to_raw_value)
                .collect::<Result<Vec<_>, _>>().unwrap();
            let raw = owned.iter().map(Box::as_ref).collect::<Vec<_>>();
            let before = raw.iter().map(|r| r.get().to_owned()).collect::<Vec<_>>();
            let transfers = index(&raw);
            let (status, count) = transfers.status(0).unwrap();
            assert!(status == if ambiguous { TransferMatch::Ambiguous } else { TransferMatch::Unique });
            assert_eq!(count, if ambiguous { 2 } else { 1 });
            let indices = [0];
            let (page, _) = activity::review_rows(&raw, &indices).unwrap();
            let request = DetailRequest {
                slot: 0, id: "selected".into(), kind: RelatedKind::Transfers,
                offset: 0, direct: false, compare: None,
            };
            let result = request.project(&raw, &indices, &page, &transfers).unwrap();
            assert_eq!(result["total"], json!(count));
            for row in result["rows"].as_array().unwrap() {
                assert!(row.get("id").is_none());
                assert_eq!(row["daysFromSelected"], 0);
            }
            assert_eq!(raw.iter().map(|r| r.get().to_owned()).collect::<Vec<_>>(), before);
        }
    }

    #[test]
    fn duplicate_projection_pages_without_changing_source_or_accepting_stale_selection() {
        let records = (0..15).map(|n| transaction(&format!("row-{n}"), "checking", 450, "expense"))
            .collect::<Vec<_>>();
        let owned = records.iter().map(serde_json::value::to_raw_value)
            .collect::<Result<Vec<_>, _>>().unwrap();
        let raw = owned.iter().map(Box::as_ref).collect::<Vec<_>>();
        let transfers = index(&raw);
        let indices = [0];
        let (page, _) = activity::review_rows(&raw, &indices).unwrap();
        let mut request = DetailRequest {
            slot: 0, id: "row-0".into(), kind: RelatedKind::Duplicates,
            offset: 0, direct: false, compare: None,
        };
        let first = request.project(&raw, &indices, &page, &transfers).unwrap();
        assert_eq!(first["total"], 14);
        assert_eq!(first["rows"].as_array().unwrap().len(), RELATED_PAGE);
        assert_eq!(first["nextOffset"], RELATED_PAGE);
        request.offset = RELATED_PAGE;
        let last = request.project(&raw, &indices, &page, &transfers).unwrap();
        assert_eq!(last["rows"].as_array().unwrap().len(), 2);
        assert!(last["nextOffset"].is_null());
        assert!(last["rows"].as_array().unwrap().iter().all(|row| row.get("id").is_none()));
        request.id = "different-selection".into();
        assert!(matches!(request.project(&raw, &indices, &page, &transfers), Err(Stale)));
        assert_eq!(serde_json::from_str::<Value>(raw[0].get()).unwrap(), records[0]);
    }
    #[test]
    fn reviewed_comparison_rejects_changed_or_wrong_related_evidence() {
        let records = [
            transaction("selected", "checking", -1250, "transfer"),
            transaction("private-credit", "savings", 1250, "transfer"),
        ];
        let owned = records.iter().map(serde_json::value::to_raw_value)
            .collect::<Result<Vec<_>, _>>().unwrap();
        let raw = owned.iter().map(Box::as_ref).collect::<Vec<_>>();
        let transfers = index(&raw);
        let indices = [0];
        let (page, _) = activity::review_rows(&raw, &indices).unwrap();
        let mut request = DetailRequest {
            slot: 0, id: "selected".into(), kind: RelatedKind::Transfers,
            offset: 0, direct: false, compare: None,
        };
        let detail = request.project(&raw, &indices, &page, &transfers).unwrap();
        let fingerprint = detail["rows"][0]["reviewFingerprint"].as_str().unwrap().to_owned();
        request.compare = Some(CompareRequest { slot: 0, fingerprint });
        let compared = request.project(&raw, &indices, &page, &transfers).unwrap();
        assert_eq!(compared["comparison"]["amountMinor"], 1250);
        assert!(compared["comparison"].get("id").is_none());
        request.compare.as_mut().unwrap().fingerprint = "0".repeat(64);
        assert!(matches!(request.project(&raw, &indices, &page, &transfers), Err(Stale)));
        request.compare.as_mut().unwrap().slot = 1;
        assert!(matches!(request.project(&raw, &indices, &page, &transfers), Err(Stale)));
    }

}