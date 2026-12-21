// Desktop-only transaction review. Legacy cursor tokens, monthly requests,
// and the capabilities offered to compatibility workers remain unchanged.
use musebench_core::finance::{
    date::finance_date, ordinary_amount::OrdinaryCurrency, summary::merchant_key,
};

const REVIEW_PAGE: usize = 50;
const CURRENCY_PAGE: usize = 8;
const PERIOD_PAGE: usize = 6;
include!("ordinary_finance_reconciliation.rs");

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewFilter {
    scope: Filter,
    start: String,
    end: String,
    #[serde(default)]
    minimum: String,
    #[serde(default)]
    maximum: String,
    status: Posting,
    sort: ReviewOrder,
    focus: Option<ReportFocus>,
    matching: Option<TransferMatch>,
    detail: Option<DetailRequest>,
    #[serde(default)]
    currency_offset: usize,
}
#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum Posting {
    All,
    Posted,
    Pending,
}
#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
enum ReviewOrder {
    Newest,
    Oldest,
    Largest,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum ReportFocus {
    MonthlyIncome {},
    MonthlySpending {},
    MonthlyCashFlow {},
    MonthlyPending {},
    Category {
        category: String,
    },
    Recurring {
        merchant: String,
        #[serde(default, rename = "periodOffset")]
        period_offset: usize,
    },
    PendingEstimate {
        merchant: String,
        date: String,
    },
    Duplicate {
        merchant: String,
        date: String,
        #[serde(rename = "amountMinor")]
        amount_minor: i64,
    },
}
impl ReviewFilter {
    fn validate(&self) -> Result<std::ops::RangeInclusive<i64>, FinancePublicationError> {
        self.scope.validate(true)?;
        if self.currency_offset >= LIMIT_ROWS
            || self.currency_offset % CURRENCY_PAGE != 0
            || (self.currency_offset != 0 && !self.scope.currency.is_empty())
        {
            return Err(Rejected);
        }
        for bound in [&self.start, &self.end] {
            if !bound.is_empty() {
                finance_date(&json!(bound)).map_err(|_| Rejected)?;
            }
        }
        if let Some(detail) = &self.detail {
            detail.validate()?;
        }
        if self.matching.is_some()
            && (self.scope.flow != "transfer"
                || self.status == Posting::Pending
                || self.focus.is_some())
        {
            return Err(Rejected);
        }
        if (!self.end.is_empty() && self.start > self.end)
            || (self.scope.currency.is_empty() && self.sort == ReviewOrder::Largest)
        {
            return Err(Rejected);
        }
        if let Some(focus) = &self.focus {
            if !self.minimum.is_empty() || !self.maximum.is_empty() {
                return Err(Rejected);
            }
            let posting = match focus {
                ReportFocus::PendingEstimate { .. } | ReportFocus::MonthlyPending {} => Posting::Pending,
                _ => Posting::Posted,
            };
            if self.scope.currency.is_empty() || self.status != posting {
                return Err(Rejected);
            }
            let account_expense = !self.scope.account_id.is_empty() && self.scope.flow == "expense";
            let valid = match focus {
                ReportFocus::MonthlyIncome {} | ReportFocus::MonthlySpending {}
                | ReportFocus::MonthlyCashFlow {} | ReportFocus::MonthlyPending {} => {
                    !self.scope.month.is_empty() && self.scope.flow.is_empty()
                        && self.scope.account_id.is_empty() && self.start.is_empty() && self.end.is_empty()
                }
                ReportFocus::Category { category } => {
                    !self.scope.month.is_empty() && category.len() <= 400
                }
                ReportFocus::Recurring {
                    merchant,
                    period_offset,
                } => {
                    account_expense
                        && *period_offset < LIMIT_ROWS
                        && *period_offset % PERIOD_PAGE == 0
                        && merchant.encode_utf16().count() <= 400
                        && self.scope.month.is_empty()
                }
                ReportFocus::PendingEstimate { merchant, date } => {
                    account_expense
                        && !merchant.is_empty()
                        && merchant.encode_utf16().count() <= 400
                        && self.scope.month.is_empty()
                        && finance_date(&json!(date)).is_ok()
                }
                ReportFocus::Duplicate {
                    merchant,
                    date,
                    amount_minor,
                } => {
                    account_expense
                        && merchant.encode_utf16().count() <= 400
                        && !self.scope.month.is_empty()
                        && date.starts_with(&self.scope.month)
                        && finance_date(&json!(date)).is_ok()
                        && amount_minor.unsigned_abs() <= 9_007_199_254_740_991
                }
            };
            if !valid {
                return Err(Rejected);
            }
        }
        musebench_core::finance::money::transaction_range(
            &self.scope.currency, &self.minimum, &self.maximum,
        ).map_err(|_| Rejected)
    }

    fn includes(&self, row: &Row, pending: bool, amount: i64, recurring: Option<&str>) -> bool {
        if (self.status == Posting::Posted && pending)
            || (self.status == Posting::Pending && !pending)
            || (!self.start.is_empty() && row.date.0.as_slice() < self.start.as_bytes())
            || (!self.end.is_empty() && row.date.0.as_slice() > self.end.as_bytes())
        {
            return false;
        }
        match &self.focus {
            None => true,
            // Use the same flow sets as finance_summary. The pending figure
            // is the signed sum of all pending entries, including transfers.
            Some(ReportFocus::MonthlyIncome {}) => row.flow.0.as_slice() == b"income",
            Some(ReportFocus::MonthlySpending {}) => matches!(row.flow.0.as_slice(), b"expense" | b"refund"),
            Some(ReportFocus::MonthlyCashFlow {}) => matches!(row.flow.0.as_slice(), b"income" | b"expense" | b"refund"),
            Some(ReportFocus::MonthlyPending {}) => pending,
            Some(ReportFocus::Category { category }) => {
                matches!(row.flow.0.as_slice(), b"expense" | b"refund")
                    && row.category.0 == category.as_bytes()
            }
            Some(ReportFocus::Recurring { .. }) => {
                amount > 0
                    && std::str::from_utf8(&row.merchant.0)
                        .is_ok_and(|name| Some(merchant_key(name).as_str()) == recurring)
            }
            Some(ReportFocus::PendingEstimate { date, .. }) => {
                amount > 0
                    && pending
                    && std::str::from_utf8(&row.merchant.0)
                        .is_ok_and(|name| Some(merchant_key(name).as_str()) == recurring)
                    && std::str::from_utf8(&row.date.0).is_ok_and(|day| {
                        musebench_core::finance::ordinary_forecast::near_estimate(day, date)
                    })
            }
            Some(ReportFocus::Duplicate {
                merchant,
                date,
                amount_minor,
            }) => {
                amount == *amount_minor
                    && row.date.0 == date.as_bytes()
                    && row.merchant.0 == merchant.as_bytes()
            }
        }
    }
}

// Compute historical costs from every matching charge, independently of
// transaction sort order and pagination. Never project the estimates here.
fn recurring_history<'a>(
    charges: impl Iterator<Item = (&'a [u8], i64)>,
    code: &str,
    offset: usize,
) -> Result<Value, FinancePublicationError> {
    let currency = OrdinaryCurrency::for_code(code).ok_or(Rejected)?;
    let mut history = charges.collect::<Vec<_>>();
    history.sort_by_key(|&(day, _)| day);
    let mut months = ReviewMap::<&str, (usize, i128)>::new();
    let mut total = 0i128;
    let mut previous = None;
    let mut shortest = i64::MAX;
    let mut longest = 0;
    for &(date, amount) in &history {
        let date = std::str::from_utf8(date).map_err(|_| Rejected)?;
        let day = calendar_day_number(date).map_err(|_| Rejected)?;
        if let Some(prior) = previous {
            let gap = day - prior;
            shortest = shortest.min(gap);
            longest = longest.max(gap);
        }
        previous = Some(day);
        let bucket = months.entry(date.get(..7).ok_or(Rejected)?).or_default();
        bucket.0 += 1;
        bucket.1 += i128::from(amount);
        total += i128::from(amount);
    }
    if offset != 0 && offset >= months.len() {
        return Err(Stale);
    }
    let Some(&(last, amount)) = history.last() else {
        return Ok(Value::Null);
    };
    let count = history.len() as i128;
    let rows: Vec<_> = months
        .iter()
        .rev()
        .skip(offset)
        .take(PERIOD_PAGE)
        .map(|(month, (n, sum))| {
            json!({
                "month":month, "count":n, "cost":currency.format_total(*sum)
            })
        })
        .collect();
    let end = offset + rows.len();
    Ok(json!({
        "total":currency.format_total(total),
        "average":currency.format_total((total + count / 2) / count),
        "lastDate":std::str::from_utf8(last).map_err(|_| Rejected)?,
        "lastAmount":currency.format_total(i128::from(amount)),
        "shortestGap":(count > 1).then_some(shortest),
        "longestGap":(count > 1).then_some(longest),
        "rows":rows, "monthCount":months.len(), "offset":offset,
        "previousOffset":offset.checked_sub(PERIOD_PAGE),
        "nextOffset":(end < months.len()).then_some(end)
    }))
}

// Called only after the authenticated owner checks its current semantic basis.
// Borrow the transaction array so opaque stored fields never enter the page.
pub(super) fn review_local(
    plain: Option<&[u8]>,
    revision: i64,
    filter: &Value,
    offset: usize,
) -> Result<Option<Value>, FinancePublicationError> {
    let ledger: Members = serde_json::from_slice(plain.unwrap_or(EMPTY)).map_err(|_| Rejected)?;
    let stored = field(&ledger, "revision")?
        .get()
        .parse::<f64>()
        .map_err(|_| Rejected)?;
    if stored != revision as f64 {
        return Err(Stale);
    }
    let raw: Vec<&RawValue> =
        serde_json::from_str(field(&ledger, "transactions")?.get()).map_err(|_| Rejected)?;
    let mut page = review_page(&raw, Some(revision), filter, offset)?;
    if let Some(detail) = page.as_mut().and_then(|v| v["detail"].as_object_mut()) {
        let account = detail
            .get("selected")
            .and_then(|row| super::direct::imported_account(&ledger, row).ok());
        detail.insert("importedAccount".to_owned(), json!(account));
    }
    Ok(page)
}

pub(super) fn review_saved(
    saved: &super::saved_provider::SavedProvider,
    filter: &Value,
    offset: usize,
) -> Result<Option<Value>, FinancePublicationError> {
    // Use the sanitized account and source projection for the same CSV
    // eligibility check as local-only records. Never serialize provider secrets.
    let bytes = zeroize::Zeroizing::new(
        serde_json::to_vec(saved.calculation_ledger()).map_err(|_| Rejected)?,
    );
    review_local(Some(&bytes), saved.revision(), filter, offset)
}

// An archive has no live ledger revision. The statement reader binds its
// pages to the original ciphertext and never attaches CSV write eligibility.
pub(super) fn review_page(
    raw: &[&RawValue],
    revision: Option<i64>,
    filter: &Value,
    offset: usize,
) -> Result<Option<Value>, FinancePublicationError> {
    if raw.len() > LIMIT_ROWS
        || offset % REVIEW_PAGE != 0
        || offset >= LIMIT_ROWS
        || revision.is_some_and(|n| n.unsigned_abs() > 9_007_199_254_740_991)
    {
        return Err(Rejected);
    }
    let f: ReviewFilter = serde_json::from_value(filter.clone()).map_err(|_| Rejected)?;
    let display_amounts = f.validate()?;
    // An archived statement row can open its own detail without reconstructing
    // a search page. Keep the full archive for related-entry comparisons.
    let direct = f.detail.as_ref().filter(|d| d.direct);
    if direct.is_some_and(|d| {
        revision.is_some()
            || offset != 0
            || d.slot != 0
            || f.scope.account_id.is_empty()
            || f.scope.currency.is_empty()
    }) {
        return Err(Rejected);
    }
    let query = (!f.scope.query.is_empty()).then(|| js_lowercase(&f.scope.query));
    let recurring = match &f.focus {
        Some(
            ReportFocus::Recurring { merchant, .. } | ReportFocus::PendingEstimate { merchant, .. },
        ) => Some(merchant_key(merchant)),
        _ => None,
    };
    struct Hit {
        slot: usize,
        day: Vec<u8>,
        amount: i64,
        currency: [u8; 3],
        flow: Vec<u8>,
        pending: bool,
    }
    let mut hits = Vec::new();
    let mut transfers = TransferIndex::default();
    for (index, data) in raw.iter().enumerate() {
        let Ok(row) = serde_json::from_str::<Row>(data.get()) else {
            return Ok(None);
        };
        if !row.canonical_date() || transfers.add(index, &row, data.get()).is_none() {
            return Ok(None);
        }
        if direct.is_some_and(|d| row.id.0 != d.id.as_bytes())
            || !row.matches(&f.scope, query.as_deref())
        {
            continue;
        }
        let Some((amount, pending, _)) = activity::amount(data.get()) else {
            return Ok(None);
        };
        // Ledger outflows are positive. Keep the original sign for totals and matching.
        if !display_amounts.contains(&(-amount))
            || !f.includes(&row, pending, amount, recurring.as_deref())
            || f.matching.is_some() && (pending || amount == 0)
        {
            continue;
        }
        let Ok(currency) = <[u8; 3]>::try_from(row.currency.0.as_slice()) else {
            return Ok(None);
        };
        if !currency.iter().all(u8::is_ascii_uppercase) || row.flow.0.len() > 8 {
            return Ok(None);
        }
        hits.push(Hit {
            slot: index,
            day: row.date.0,
            amount,
            currency,
            flow: row.flow.0,
            pending,
        });
    }
    let mut counts = [0usize; 3];
    if f.scope.flow == "transfer" && f.status != Posting::Pending {
        // Count entries rather than pairs. A visible entry may have its
        // counterpart outside the selected date, source, or text filters.
        hits.retain(|hit| {
            let Some((status, _)) = transfers.status(hit.slot) else {
                return f.matching.is_none();
            };
            let kind = match status {
                TransferMatch::Unique => 0,
                TransferMatch::Ambiguous => 1,
                TransferMatch::Unmatched => 2,
            };
            counts[kind] += 1;
            f.matching.is_none_or(|wanted| status == wanted)
        });
    }
    let history = match &f.focus {
        Some(ReportFocus::Recurring { period_offset, .. }) if f.detail.is_none() => {
            recurring_history(
                hits.iter().map(|h| (h.day.as_slice(), h.amount)),
                &f.scope.currency,
                *period_offset,
            )?
        }
        _ => Value::Null,
    };
    // Stable ties follow the original ledger order, as in WorkFinance.
    hits.sort_by(|a, b| match f.sort {
        ReviewOrder::Newest => b.day.cmp(&a.day),
        ReviewOrder::Oldest => a.day.cmp(&b.day),
        ReviewOrder::Largest => b
            .amount
            .unsigned_abs()
            .cmp(&a.amount.unsigned_abs())
            .then_with(|| b.day.cmp(&a.day)),
    });
    if offset != 0 && offset >= hits.len() {
        return Err(Stale);
    }
    let indices: Vec<_> = hits
        .iter()
        .skip(offset)
        .take(REVIEW_PAGE)
        .map(|h| h.slot)
        .collect();
    let Some((mut rows, _)) = activity::review_rows(raw, &indices) else {
        return Ok(None);
    };
    for (row, &slot) in rows.iter_mut().zip(&indices) {
        decorate_activity(row, slot, &transfers)?;
    }
    let detail = f
        .detail
        .as_ref()
        .map(|request| request.project(raw, &indices, &rows, &transfers))
        .transpose()?;
    // Sum after transfer matching and before pagination. The balance currency
    // of an account need not match the currency of any particular charge.
    let mut grouped = ReviewMap::<[u8; 3], super::currency_totals::Totals>::new();
    let mut pending_count = 0usize;
    for hit in &hits {
        if hit.pending {
            pending_count += 1;
        }
        if grouped
            .entry(hit.currency)
            .or_default()
            .entry(&hit.flow, hit.amount, hit.pending)
            .is_none()
        {
            return Ok(None);
        }
    }
    let mut currency_totals = Vec::new();
    let totals = if f.scope.currency.is_empty() {
        if f.currency_offset != 0 && f.currency_offset >= grouped.len() {
            return Err(Stale);
        }
        for (code, group) in grouped.iter().skip(f.currency_offset).take(CURRENCY_PAGE) {
            let code = std::str::from_utf8(code).map_err(|_| Rejected)?;
            currency_totals.push(group.display(code).ok_or(Rejected)?);
        }
        None
    } else {
        let code = <[u8; 3]>::try_from(f.scope.currency.as_bytes()).map_err(|_| Rejected)?;
        let group = grouped.get(&code);
        let empty = super::currency_totals::Totals::default();
        group.unwrap_or(&empty).display(&f.scope.currency)
    };
    let omitted = if totals.is_none() {
        grouped.len() - currency_totals.len()
    } else {
        0
    };
    let currency_end = f.currency_offset + currency_totals.len();
    let transfer_totals = totals
        .as_ref()
        .filter(|_| f.scope.flow == "transfer" && f.status != Posting::Pending)
        .map(|group| {
            json!({
                "sent":group["sent"], "received":group["received"],
                "difference":group["transferDifference"]
            })
        });
    let end = offset + rows.len();
    let mut page = json!({
        "revision":revision, "archived":revision.is_none(), "filter":filter, "rows":rows, "offset":offset,
        "detail":detail, "transferTotals":transfer_totals,
        "matching":{"unique":counts[0],"ambiguous":counts[1],"unmatched":counts[2]},
        "total":hits.len(), "pendingCount":pending_count, "totals":totals,
        "currencyTotals":currency_totals, "omittedCurrencies":omitted,
        "currencyCount":grouped.len(), "currencyOffset":f.currency_offset,
        "previousCurrencyOffset":f.currency_offset.checked_sub(CURRENCY_PAGE),
        "nextCurrencyOffset":(totals.is_none() && currency_end < grouped.len()).then_some(currency_end),
        "previousOffset":offset.checked_sub(REVIEW_PAGE),
        "nextOffset":(end < hits.len()).then_some(end),
        "lastOffset":hits.len().saturating_sub(1) / REVIEW_PAGE * REVIEW_PAGE
    });
    if history.is_object() {
        page["recurringHistory"] = history;
    }
    Ok(Some(page))
}

#[cfg(test)]
#[test]
fn signed_activity_amounts_filter_before_paging_and_totals() {
    let data: Vec<_> = (0..54).map(|i| {
        let (flow, amount) = match i {
            0 => ("refund", -125),
            1 => ("income", -126),
            2 => ("expense", 126),
            _ => ("expense", 125),
        };
        RawValue::from_string(json!({
            "id":format!("entry-{i}"),"accountId":"a","merchant":"shop",
            "date":"2026-11-15","category":"sample","currency":"USD",
            "flow":flow,"amountMinor":amount,"pending":false
        }).to_string()).unwrap()
    }).collect();
    let raw: Vec<&RawValue> = data.iter().map(|row| row.as_ref()).collect();
    let mut filter = json!({
        "scope":{"currency":"USD","accountId":"","query":"","month":"","flow":""},
        "start":"","end":"","status":"all","sort":"newest",
        "minimum":"-1.25","maximum":"-1.25"
    });
    let page = review_page(&raw, Some(1), &filter, REVIEW_PAGE).unwrap().unwrap();
    assert_eq!(page["total"], 51);
    assert_eq!(page["rows"].as_array().unwrap().len(), 1);
    assert_eq!(page["rows"][0]["amountMinor"], 125);
    assert_eq!(page["totals"]["spending"], "$63.75");
    filter["minimum"] = json!("+1.25");
    filter["maximum"] = json!("1.25");
    let page = review_page(&raw, None, &filter, 0).unwrap().unwrap();
    assert_eq!(page["total"], 1);
    assert_eq!(page["rows"][0]["flow"], "refund");
    filter["scope"]["currency"] = json!("");
    assert!(review_page(&raw, None, &filter, 0).is_err());
}

#[cfg(test)]
#[test]
fn monthly_entry_scopes_include_refunds_and_pending_transfers_only_in_their_totals() {
    let filter = |kind: &str, status: &str| json!({
        "scope":{"currency":"USD","accountId":"","query":"","month":"2026-11","flow":""},
        "start":"","end":"","status":status,"sort":"newest","focus":{"kind":kind}
    });
    let cases = [
        ("monthlyIncome", "posted", vec!["income"]),
        ("monthlySpending", "posted", vec!["expense", "refund"]),
        ("monthlyCashFlow", "posted", vec!["income", "expense", "refund"]),
        ("monthlyPending", "pending", vec!["income", "expense", "refund", "transfer"]),
    ];
    for (kind, status, expected) in cases {
        let parsed: ReviewFilter = serde_json::from_value(filter(kind, status)).unwrap();
        assert!(parsed.validate().is_ok());
        for flow in ["income", "expense", "refund", "transfer"] {
            let row = Row {
                id: Text(b"test".to_vec()), account_id: Text(b"a".to_vec()),
                date: Text(b"2026-11-15".to_vec()), merchant: Text(b"shop".to_vec()),
                category: Text(b"examples".to_vec()), flow: Text(flow.as_bytes().to_vec()),
                currency: Text(b"USD".to_vec()),
            };
            for pending in [false, true] {
                assert_eq!(parsed.includes(&row, pending, 100, None),
                    (status == "pending") == pending && expected.contains(&flow));
            }
        }
        let mut invalid = filter(kind, status);
        invalid["scope"]["month"] = json!("");
        assert!(serde_json::from_value::<ReviewFilter>(invalid).unwrap().validate().is_err());
    }
}
