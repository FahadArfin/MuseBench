//! Checked minor-unit summaries. Raw values outside the documented typed boundary
//! remain the retained JavaScript model's responsibility, not invented model errors.
use super::{
    currency,
    date::{days_in_month, parse_date, CalendarDate},
    money::js_whitespace,
    FinanceContext, FinanceError,
};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const MAX_SAFE: i64 = 9_007_199_254_740_991;

fn boundary(reason: &str) -> FinanceError {
    FinanceError {
        name: "UnsupportedFinanceData".into(),
        message: format!("Finance data requires retained JavaScript: {reason}."),
        code: Some("UNSUPPORTED_FINANCE_DATA".into()),
    }
}

fn total_boundary() -> FinanceError {
    FinanceError {
        name: "UnsupportedFinanceTotal".into(),
        message: "Finance totals outside safe integer arithmetic require retained JavaScript."
            .into(),
        code: Some("UNSUPPORTED_FINANCE_TOTAL".into()),
    }
}

fn integer(value: &Value) -> Result<i64, FinanceError> {
    // JSON may encode an integer as 1.0. Conversion is bounded before the cast;
    // aggregation below uses i64 exclusively.
    value
        .as_i64()
        .filter(|v| v.unsigned_abs() <= MAX_SAFE as u64)
        .or_else(|| {
            value
                .as_f64()
                .filter(|v| v.fract() == 0.0 && v.abs() <= MAX_SAFE as f64)
                .map(|v| v as i64)
        })
        .ok_or_else(|| boundary("amounts, balances and budgets must be safe integers"))
}

fn add(a: i64, b: i64) -> Result<i64, FinanceError> {
    a.checked_add(b)
        .filter(|v| v.unsigned_abs() <= MAX_SAFE as u64)
        .ok_or_else(total_boundary)
}

fn string<'a>(value: &'a Value, key: &str) -> Result<&'a str, FinanceError> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| boundary("consumed record fields must have string types"))
}

struct Transaction<'a> {
    account: &'a str,
    date: &'a str,
    calendar: CalendarDate,
    merchant: &'a str,
    amount: i64,
    currency: &'a str,
    category: &'a str,
    flow: &'a str,
    pending: bool,
}

impl<'a> Transaction<'a> {
    fn parse(value: &'a Value) -> Result<Self, FinanceError> {
        let date = string(value, "date")?;
        Ok(Self {
            account: string(value, "accountId")?,
            date,
            calendar: parse_date(date)
                .map_err(|_| boundary("transaction dates must be valid YYYY-MM-DD"))?,
            merchant: string(value, "merchant")?,
            amount: integer(&value["amountMinor"])?,
            currency: string(value, "currency")?,
            category: string(value, "category")?,
            flow: string(value, "flow")?,
            pending: match value.get("pending") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(v)) => *v,
                _ => return Err(boundary("pending must be boolean, null or omitted")),
            },
        })
    }
    fn expense(&self) -> bool {
        matches!(self.flow, "expense" | "refund")
    }
}

// Source monthBefore returns ISO.slice(0,7), including its surprising year-zero
// behavior: '-000001' reparses as January of year -1, so the next result is -2.
pub(crate) fn month_before(month: &str) -> String {
    if month.starts_with('-') {
        let year: i32 = month.parse().expect("internally produced extended year");
        return format!("-{:06}", 1 - year);
    }
    let mut year: i32 = month[..4].parse().expect("validated month year");
    let mut number: u8 = month[5..].parse().expect("validated month number");
    if number == 1 {
        year -= 1;
        number = 12;
    } else {
        number -= 1;
    }
    if year < 0 {
        format!("-{:06}", -year)
    } else {
        format!("{year:04}-{number:02}")
    }
}

fn day_number(date: CalendarDate) -> i64 {
    let year = i64::from(date.year);
    let before = 365 * year + (year + 3) / 4 - (year + 99) / 100 + (year + 399) / 400;
    before
        + (1..date.month)
            .map(|month| i64::from(days_in_month(date.year, month)))
            .sum::<i64>()
        + i64::from(date.day)
        - 1
}

/// Elapsed calendar days for native ledger comparisons across months and
/// leap years. Financial posting dates carry no time zone or time of day.
pub fn calendar_day_number(date: &str) -> Result<i64, FinanceError> {
    parse_date(date).map(day_number)
}

fn next_date(mut date: CalendarDate, monthly: bool) -> CalendarDate {
    if monthly {
        if date.month == 12 {
            date.year += 1;
            date.month = 1;
        } else {
            date.month += 1;
        }
        // Date.UTC(year,month+1,0) maps years 0..99 to 1900..1999.
        let clamp_year = if date.year < 100 {
            date.year + 1900
        } else {
            date.year
        };
        date.day = date.day.min(days_in_month(clamp_year, date.month));
    } else {
        for _ in 0..7 {
            date.day += 1;
            if date.day > days_in_month(date.year, date.month) {
                date.day = 1;
                if date.month == 12 {
                    date.year += 1;
                    date.month = 1;
                } else {
                    date.month += 1;
                }
            }
        }
    }
    date
}

fn iso_slice(date: CalendarDate) -> String {
    if date.year > 9999 {
        format!("+{:06}-{:02}", date.year, date.month)
    } else {
        format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
    }
}

/// Native recurring-charge review must group the same name variants as the report.
pub fn merchant_key(value: &str) -> String {
    crate::history_find::js_lowercase(value)
        .split(js_whitespace)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

// Only the last four posted charges determine cadence. Keep the count
// separately and insert after ties, matching the source's stable date sort.
struct ChargeHistory<'a> {
    recent: [&'a Transaction<'a>; 4],
    count: usize,
}

impl<'a> ChargeHistory<'a> {
    fn push(&mut self, row: &'a Transaction<'a>) {
        let used = self.count.min(4);
        self.count += 1;
        let index = self.recent[..used].partition_point(|prior| prior.date <= row.date);
        if used < 4 {
            self.recent.copy_within(index..used, index + 1);
            self.recent[index] = row;
        } else if index > 0 {
            self.recent.copy_within(1..index, 0);
            self.recent[index - 1] = row;
        }
    }
}

fn recurring(groups: &[ChargeHistory<'_>], today: CalendarDate) -> Result<Vec<Value>, FinanceError> {
    let mut result = Vec::new();
    for group in groups {
        if group.count < 3 {
            continue;
        }
        let tail = &group.recent[..group.count.min(4)];
        let gaps: Vec<_> = tail
            .windows(2)
            .map(|pair| day_number(pair[1].calendar) - day_number(pair[0].calendar))
            .collect();
        let monthly = gaps.iter().all(|gap| (26..=35).contains(gap));
        if !monthly && !gaps.iter().all(|gap| (6..=8).contains(gap)) {
            continue;
        }
        let last = tail[tail.len() - 1];
        // Integer inequality is equivalent to abs(delta) > max(100,last*.25).
        // All positive safe-integer amounts make the multiplication safe in i64.
        if tail
            .iter()
            .any(|row| (row.amount - last.amount).abs() * 4 > 400.max(last.amount))
        {
            continue;
        }
        let next = next_date(last.calendar, monthly);
        if day_number(today) - day_number(next) > 35 {
            continue;
        }
        result.push(json!({"merchant":last.merchant,"accountId":last.account,"amountMinor":last.amount,"currency":last.currency,"cadence":if monthly {"Monthly"}else{"Weekly"},"nextDate":iso_slice(next),"estimated":true,"occurrences":group.count,"change":add(last.amount,-tail[tail.len()-2].amount)?}));
    }
    result.sort_by(|a, b| a["nextDate"].as_str().cmp(&b["nextDate"].as_str()));
    Ok(result)
}

struct MonthTotals {
    month: String,
    income: i64,
    spending: i64,
}

pub fn finance_summary(
    data: &Value,
    options: Option<&Value>,
    context: &FinanceContext<'_>,
) -> Result<Value, FinanceError> {
    calculate_summary(data, options, context, false)
}

/// Used only for local report pages. Keep account IDs out of the public
/// summary, question prompts and compatibility protocol.
pub fn ordinary_duplicate_report(
    data: &Value,
    options: Option<&Value>,
    context: &FinanceContext<'_>,
) -> Result<Value, FinanceError> {
    calculate_summary(data, options, context, true)
}

fn calculate_summary(
    data: &Value,
    options: Option<&Value>,
    context: &FinanceContext<'_>,
    include_duplicate_accounts: bool,
) -> Result<Value, FinanceError> {
    if options.is_some_and(Value::is_null) {
        return Err(FinanceError {
            name: "TypeError".into(),
            message: "Cannot read properties of null (reading 'month')".into(),
            code: None,
        });
    }
    let default_month = context.today.get(..7).unwrap_or("");
    let month = match options.and_then(|o| o.get("month")) {
        None => default_month,
        Some(v) => v.as_str().unwrap_or(""),
    };
    if month.len() != 7
        || month.as_bytes()[4] != b'-'
        || !month[..4].bytes().all(|c| c.is_ascii_digit())
        || !matches!(
            &month[5..],
            "01" | "02" | "03" | "04" | "05" | "06" | "07" | "08" | "09" | "10" | "11" | "12"
        )
    {
        return Err(FinanceError::new("Choose a valid month."));
    }
    let currency = match options.and_then(|o| o.get("currency")) {
        None => "USD",
        Some(v) => v.as_str().ok_or_else(currency::invalid_currency)?,
    };
    currency::currency_digits(currency, context.currency)?;
    let today = match options.and_then(|o| o.get("today")) {
        None => context.today,
        Some(v) => v.as_str().ok_or_else(super::date::invalid_date)?,
    };
    let today = parse_date(today)?;
    let transactions = data
        .get("transactions")
        .and_then(Value::as_array)
        .ok_or_else(|| boundary("transactions must be an array"))?
        .iter()
        .map(Transaction::parse)
        .collect::<Result<Vec<_>, _>>()?;
    let accounts = data
        .get("accounts")
        .and_then(Value::as_array)
        .ok_or_else(|| boundary("accounts must be an array"))?;
    let mut currencies = HashSet::new();
    let (mut assets, mut debt, mut account_count, mut available) = (0, 0, 0, 0);
    for account in accounts {
        let code = string(account, "currency")?;
        currencies.insert(code);
        let kind = string(account, "type")?;
        let balance = account
            .get("balanceMinor")
            .ok_or_else(|| boundary("balanceMinor must be null or a safe integer"))?;
        let balance = if balance.is_null() {
            None
        } else {
            Some(integer(balance)?)
        };
        if code != currency {
            continue;
        }
        account_count += 1;
        if let Some(balance) = balance {
            available += 1;
            if matches!(kind, "credit" | "loan") {
                debt = add(debt, balance)?;
            } else {
                assets = add(assets, balance)?;
            }
        }
    }
    let budgets = match data.get("budgets") {
        None | Some(Value::Null) => None,
        Some(Value::Object(values)) => {
            for value in values.values().filter(|v| !v.is_null()) {
                integer(value)?;
            }
            Some(values)
        }
        _ => return Err(boundary("budgets must be an object, null or omitted")),
    };
    let mut m = month.to_owned();
    let mut months: [MonthTotals; 6] = std::array::from_fn(|_| {
        let previous = month_before(&m);
        MonthTotals { month: std::mem::replace(&mut m, previous), income: 0, spending: 0 }
    });
    let mut pending = 0;
    let mut transaction_count = 0;
    let mut category_indexes = HashMap::new();
    let mut categories: Vec<(&str, i64)> = Vec::new();
    let mut duplicate_indexes = HashMap::new();
    let mut duplicates: Vec<(&Transaction<'_>, usize)> = Vec::new();
    let mut recurring_indexes = HashMap::new();
    let mut histories = Vec::new();

    // Validate the full ledger first, then aggregate once in source order.
    // Recurring estimates use all dates, including dates outside the chart.
    for row in &transactions {
        currencies.insert(row.currency);
        if row.currency != currency {
            continue;
        }
        let period = &row.date[..7]; // validated YYYY-MM-DD
        if row.pending {
            if period == month {
                pending = add(pending, row.amount)?;
            }
            continue;
        }
        if row.flow == "expense" && row.amount > 0 {
            let key = format!("{}\0{}", row.account, merchant_key(row.merchant));
            let index = *recurring_indexes.entry(key).or_insert_with(|| {
                histories.push(ChargeHistory { recent: [row; 4], count: 0 });
                histories.len() - 1
            });
            histories[index].push(row);
        }
        let Some(bucket) = months.iter_mut().find(|bucket| bucket.month == period) else {
            continue;
        };
        if row.flow == "income" {
            bucket.income = add(bucket.income, row.amount)?;
        } else if row.expense() {
            bucket.spending = add(bucket.spending, row.amount)?;
        }
        if period != month {
            continue;
        }
        transaction_count += 1;
        if row.expense() {
            let index = *category_indexes.entry(row.category).or_insert_with(|| {
                categories.push((row.category, 0));
                categories.len() - 1
            });
            categories[index].1 = add(categories[index].1, row.amount)?;
        }
        if row.flow == "expense" {
            let key = (row.account, row.date, row.merchant, row.amount);
            let index = *duplicate_indexes.entry(key).or_insert_with(|| {
                duplicates.push((row, 0));
                duplicates.len() - 1
            });
            duplicates[index].1 += 1;
        }
    }
    let mut currencies: Vec<_> = currencies.into_iter().collect();
    currencies.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let income = -months[0].income;
    let spending = months[0].spending;
    let previous_spending = months[1].spending;
    categories.sort_by_key(|entry| std::cmp::Reverse(entry.1));
    let categories: Vec<_> = categories
        .into_iter()
        .map(|(category, amount)| {
            let budget = budgets
                .and_then(|b| b.get(&format!("{currency}:{category}")))
                .filter(|v| !v.is_null())
                .map(integer)
                .transpose()?;
            Ok(json!({"category":category,"amountMinor":amount,"budgetMinor":budget}))
        })
        .collect::<Result<_, FinanceError>>()?;
    let months: Vec<_> = months.into_iter().rev().map(|bucket| {
        json!({"month":bucket.month,"income":-bucket.income,"spending":bucket.spending})
    }).collect();
    let duplicates: Vec<_> = duplicates
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(row, count)| {
            let mut group = json!({
                "merchant":row.merchant,"date":row.date,"amountMinor":row.amount,"count":count
            });
            if include_duplicate_accounts {
                group["accountId"] = json!(row.account);
            }
            group
        })
        .collect();
    Ok(json!({
        "month":month,"currency":currency,"income":income,"spending":spending,
        "cashFlow":add(income,-spending)?,"assets":assets,"debt":debt,
        "netWorth":if available>0 {Some(add(assets,-debt)?)}else{None},
        "unknownBalances":account_count-available,"accountCount":account_count,
        "pending":pending,"transactionCount":transaction_count,
        "previousSpending":previous_spending,
        "categories":categories,"months":months,"recurring":recurring(&histories,today)?,
        "possibleDuplicates":duplicates,"currencies":currencies
    }))
}
