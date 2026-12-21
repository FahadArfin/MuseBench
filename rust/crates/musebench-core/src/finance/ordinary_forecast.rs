//! Offline scenarios derived from the complete, original recurring report.
//! No new detection criteria feed back into the ledger, summary or questions.
use super::{date::parse_date, ordinary_amount::OrdinaryCurrency, summary::merchant_key};
use chrono::{Datelike, Days, Months, NaiveDate};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

pub const PAGE_SIZE: usize = 8;
const MAX_RECORDS: usize = 25_000;
const MAX_AMOUNT: i64 = 100_000_000_000;

pub fn horizon(topic: &str) -> Option<u32> {
    match topic {
        "forecast-7" => Some(7),
        "forecast-30" => Some(30),
        "forecast-90" => Some(90),
        "forecast-review" => Some(0),
        _ => None,
    }
}

fn date(value: &str) -> Option<NaiveDate> {
    let d = parse_date(value).ok()?;
    NaiveDate::from_ymd_opt(d.year.into(), d.month.into(), d.day.into())
}

fn close_dates(day: NaiveDate, estimate: NaiveDate) -> bool {
    day.signed_duration_since(estimate).num_days().abs() <= 3
}

/// Keep the pending-entry drilldown on the same inclusive three-day window.
pub fn near_estimate(day: &str, estimate: &str) -> bool {
    date(day).zip(date(estimate)).is_some_and(|(day, first)| close_dates(day, first))
}

fn label<'a>(row: &'a Value, key: &str, units: usize) -> Option<&'a str> {
    row[key].as_str().filter(|s| {
        !s.is_empty() && s.encode_utf16().count() <= units && !s.chars().any(char::is_control)
    })
}

struct Pattern<'a> {
    source: &'a Value,
    weekly: bool,
    first: NaiveDate,
    amount: i64,
    previous: i64,
    observed: usize,
    last: Option<(NaiveDate, i64)>,
    pending: usize,
}

impl<'a> Pattern<'a> {
    fn new(source: &'a Value, code: &str) -> Option<Self> {
        let weekly = match source["cadence"].as_str()? {
            "Weekly" => true,
            "Monthly" => false,
            _ => return None,
        };
        let first = date(source["nextDate"].as_str()?)?;
        let amount = source["amountMinor"].as_i64()?;
        let previous = amount.checked_sub(source["change"].as_i64()?)?;
        if source["estimated"] != true || source["currency"] != code
            || !(1..=MAX_AMOUNT).contains(&amount) || !(1..=MAX_AMOUNT).contains(&previous)
        {
            return None;
        }
        Some(Self { source, weekly, first, amount, previous, observed: 0, last: None, pending: 0 })
    }

    fn issue(&self, today: NaiveDate) -> Option<&'static str> {
        if self.last.is_some_and(|(last, _)| last > today) {
            Some("future")
        } else if self.pending > 0 {
            Some("pending")
        } else if self.first < today {
            Some("past")
        } else {
            None
        }
    }

    fn occurrence(&self, number: u32) -> Option<NaiveDate> {
        if number == 0 {
            // Keep the detector's exact first estimate. Anchor later months
            // independently to the observed day, so February need not move
            // every subsequent charge from the 31st to the 28th.
            Some(self.first)
        } else if self.weekly {
            self.first.checked_add_days(Days::new(u64::from(number) * 7))
        } else {
            self.last?.0.checked_add_months(Months::new(number + 1))
        }
    }

    fn row(
        &self,
        day: NaiveDate,
        number: u32,
        today: NaiveDate,
        currency: OrdinaryCurrency,
    ) -> Option<Value> {
        let source = self.source;
        let amount = currency.format(self.amount, false, false)?;
        let previous = currency.format(self.previous, false, false)?;
        let change = self.amount - self.previous;
        Some(json!({
            "merchant":source["merchant"],"accountId":source["accountId"],"cadence":source["cadence"],
            "occurrences":self.observed,"estimated":true,"date":day.to_string(),"first":number == 0,
            "daysAway":day.signed_duration_since(today).num_days(),
            "latestDate":self.last?.0.to_string(),"amount":amount,"previous":previous,
            "change":change,"difference":currency.format(change.abs(), false, false)?,
            "issue":self.issue(today),"pendingMatches":self.pending
        }))
    }
}

#[derive(Default)]
struct Total {
    count: usize,
    minor: i64,
}
impl Total {
    fn add(&mut self, amount: i64) -> Option<()> {
        self.minor = self.minor.checked_add(amount)?;
        self.count += 1;
        Some(())
    }
    fn formatted(&self, currency: OrdinaryCurrency) -> Option<String> {
        // An empty projection is not evidence of zero future expenses.
        if self.count == 0 { return None; }
        currency.format(self.minor, false, false)
    }
}

/// Both inputs must come from one authenticated snapshot. The summary must
/// include every canonical recurring row, never a capped dashboard preview.
pub fn page(
    data: &Value,
    summary: &Value,
    today: &str,
    topic: &str,
    offset: usize,
) -> Option<Value> {
    let days = horizon(topic)?;
    let today = date(today)?;
    let through = today.checked_add_days(Days::new(u64::from(days.saturating_sub(1))))?;
    if through.year() > 9999 || offset % PAGE_SIZE != 0 { return None; }
    let code = summary["currency"].as_str()?;
    let currency = OrdinaryCurrency::for_code(code)?;
    let recurring = summary["recurring"].as_array()?;
    let records = data["transactions"].as_array()?;
    if records.len() > MAX_RECORDS || recurring.len() > records.len() / 3
        || summary.get("recurringCount").is_some_and(|n| n.as_u64() != Some(recurring.len() as u64))
    {
        return None;
    }
    let mut patterns = Vec::with_capacity(recurring.len());
    let mut positions = HashMap::with_capacity(recurring.len());
    for source in recurring {
        let account = label(source, "accountId", 501)?;
        let normalized = merchant_key(label(source, "merchant", 400)?);
        if normalized.is_empty() || positions.insert((account, normalized), patterns.len()).is_some() {
            return None;
        }
        patterns.push(Pattern::new(source, code)?);
    }
    let mut first_posted: Option<NaiveDate> = None;
    let mut last_posted: Option<NaiveDate> = None;
    let mut posted = 0usize;
    for row in records {
        if row["currency"] != code { continue; }
        let pending = match row.get("pending") {
            Some(Value::Bool(value)) => *value,
            None | Some(Value::Null) => false,
            _ => return None,
        };
        let day = date(row["date"].as_str()?)?;
        if !pending && day <= today {
            posted += 1;
            first_posted = Some(first_posted.map_or(day, |d| d.min(day)));
            last_posted = Some(last_posted.map_or(day, |d| d.max(day)));
        }
        if row["flow"] != "expense" || patterns.is_empty() { continue; }
        let key = (row["accountId"].as_str()?, merchant_key(row["merchant"].as_str()?));
        let Some(&index) = positions.get(&key) else { continue; };
        let amount = row["amountMinor"].as_i64().or_else(|| {
            row["amountMinor"].as_f64()
                .filter(|n| n.fract() == 0.0 && n.abs() <= MAX_AMOUNT as f64)
                .map(|n| n as i64)
        })?;
        if amount <= 0 { continue; }
        if amount > MAX_AMOUNT { return None; }
        let pattern = &mut patterns[index];
        if pending {
            // Avoid combining a likely authorization and an estimated charge.
            // Amounts may change at posting, so matching is deliberately broad.
            if close_dates(day, pattern.first) {
                pattern.pending += 1;
            }
        } else {
            pattern.observed += 1;
            if pattern.last.is_none_or(|(prior, _)| day >= prior) {
                pattern.last = Some((day, amount));
            }
        }
    }
    let mut dates = Vec::new();
    let mut monthly: BTreeMap<String, Total> = BTreeMap::new();
    let mut total = Total::default();
    let mut included = 0usize;
    let mut outside = 0usize;
    let mut review = 0usize;
    for (index, pattern) in patterns.iter().enumerate() {
        let (last, amount) = pattern.last?;
        if pattern.observed < 3 || pattern.source["occurrences"].as_u64()? != pattern.observed as u64
            || amount != pattern.amount || pattern.first <= last
        {
            return None;
        }
        if pattern.issue(today).is_some() {
            review += 1;
            if days == 0 { dates.push((pattern.first, index, 0)); }
            continue;
        }
        if days == 0 { continue; }
        if pattern.first > through {
            outside += 1;
            continue;
        }
        included += 1;
        // At most 13 weekly occurrences fit an inclusive 90-day window.
        for number in 0..13 {
            let day = pattern.occurrence(number)?;
            if day > through { break; }
            if day < today || number > 0 && day <= pattern.first { return None; }
            total.add(pattern.amount)?;
            monthly.entry(day.format("%Y-%m").to_string()).or_default().add(pattern.amount)?;
            dates.push((day, index, number));
        }
    }
    dates.sort_unstable();
    if offset > 0 && offset >= dates.len() { return None; }
    let rows = dates.iter().skip(offset).take(PAGE_SIZE)
        .map(|&(day, index, number)| patterns[index].row(day, number, today, currency))
        .collect::<Option<Vec<_>>>()?;
    let months = monthly.into_iter().map(|(month, value)| json!({
        "month":month, "count":value.count, "amount":value.formatted(currency)
    })).collect::<Vec<_>>();
    Some(json!({
        "currency":code,"topic":topic,"today":today.to_string(),"through":through.to_string(),
        "posted":posted,"oldest":first_posted.map(|day| day.to_string()),
        "latest":last_posted.map(|day| day.to_string()),"days":days,
        "patterns":patterns.len(),"included":included,"outside":outside,"review":review,
        "amount":total.formatted(currency),"months":months,
        "rows":rows,"offset":offset,"total":dates.len()
    }))
}
