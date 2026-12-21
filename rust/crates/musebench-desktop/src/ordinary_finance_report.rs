#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct CashFlowMonth {
    month: String,
    income: i64,
    spending: i64,
    formatted_income: String,
    formatted_spending: String,
}

fn cash_flow_display_money(value: &str) -> &str {
    let Some(unsigned) = value.strip_prefix('-').or_else(|| value.strip_prefix('−')) else { return value; };
    let mut digits = unsigned.chars().filter(char::is_ascii_digit).peekable();
    if digits.peek().is_some() && digits.all(|digit| digit == '0') { unsigned } else { value }
}
fn month_ordinal(month: &str) -> Option<u32> {
    if !scope_valid(month, "USD") { return None; }
    let year = month[..4].parse::<u32>().ok()?;
    let month = month[5..].parse::<u32>().ok()?;
    year.checked_mul(12)?.checked_add(month - 1)
}
fn cash_flow_history(value: &Value, month: &str) -> Option<Vec<CashFlowMonth>> {
    let start = month_ordinal(month)?.checked_sub(5)?;
    let rows: Vec<CashFlowMonth> = serde_json::from_value(value.get("months")?.clone()).ok()?;
    if rows.len() != 6 || rows.iter().enumerate().any(|(index,row)| {
        month_ordinal(&row.month) != Some(start + index as u32)
            || row.income.unsigned_abs() > 9_007_199_254_740_991
            || row.spending.unsigned_abs() > 9_007_199_254_740_991
            || row.formatted_income.is_empty() || row.formatted_income.len() > 128
            || row.formatted_spending.is_empty() || row.formatted_spending.len() > 128
    }) || value["income"].as_i64() != rows.last().map(|row|row.income)
        || value["spending"].as_i64() != rows.last().map(|row|row.spending) { return None; }
    Some(rows)
}

#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RecurringCharge {
    merchant: String,
    account_id: String,
    amount_minor: i64,
    currency: String,
    cadence: String,
    next_date: String,
    estimated: bool,
    occurrences: u64,
    change: i64,
    formatted_amount: String,
    formatted_change: String,
}
struct RecurringPatterns {
    rows: Vec<RecurringCharge>,
    omitted: u64,
}
fn recurring_date_valid(date: &str) -> bool {
    if date.len()!=10 || !date.is_ascii() || date.as_bytes()[7]!=b'-' || month_ordinal(&date[..7]).is_none() { return false; }
    let Ok(year)=date[..4].parse::<u32>() else { return false; };
    let Ok(month)=date[5..7].parse::<u32>() else { return false; };
    let Ok(day)=date[8..].parse::<u32>() else { return false; };
    let days=match month { 2 if year%4==0 && (year%100!=0 || year%400==0)=>29,2=>28,4|6|9|11=>30,_=>31 };
    (1..=days).contains(&day)
}
fn recurring_patterns(value: &Value, currency: &str) -> Option<RecurringPatterns> {
    let rows: Vec<RecurringCharge>=serde_json::from_value(value.get("recurring")?.clone()).ok()?;
    let omitted=value["omittedRecurring"].as_u64()?;
    let valid_text=|s: &str,max|!s.is_empty() && s.len()<=max && !s.chars().any(char::is_control);
    if rows.len()>30 || omitted>25000 || (omitted>0 && rows.len()!=30) || rows.iter().any(|r| {
        !valid_text(&r.merchant,1600) || !valid_text(&r.account_id,1000) || r.currency!=currency
            || !matches!(r.cadence.as_str(),"Weekly"|"Monthly") || !r.estimated || !(3..=25000).contains(&r.occurrences)
            || r.amount_minor<=0 || r.amount_minor.unsigned_abs()>9_007_199_254_740_991 || r.change.unsigned_abs()>9_007_199_254_740_991
            || !valid_text(&r.formatted_amount,128) || !valid_text(&r.formatted_change,128) || !recurring_date_valid(&r.next_date)
    }) { return None; }
    Some(RecurringPatterns{rows,omitted})
}
fn report_details(v:&Value,months:Option<&[CashFlowMonth]>,patterns:Option<&RecurringPatterns>)->Div{
    div().flex().flex_col().gap_2()
        .child(history_panel(v, months, None))
        .child(recurring_panel(patterns))
}

fn history_panel(v:&Value, months:Option<&[CashFlowMonth]>, mut action: Option<&mut dyn FnMut(usize, &str) -> Div>) -> Div {
    let mut history = div().id("ordinary.finance.cash-flow").role(Role::Group)
        .aria_label("Six month cash flow").flex().flex_col().gap_2()
        .child(div().flex().items_center().flex_wrap().gap_3()
            .child(div().id("ordinary.finance.cash-flow.heading").accessibility_id("ordinary.finance.cash-flow.heading")
                .role(Role::Heading).aria_label("Money in, money out").flex_1()
                .font_weight(FontWeight::SEMIBOLD).child("Cash flow"))
            .child(div().flex().items_center().gap_1().text_sm()
                .child(div().size(px(9.)).rounded_full().bg(rgb(0x35be93))).child("Income"))
            .child(div().flex().items_center().gap_1().text_sm()
                .child(div().size(px(9.)).rounded_full().bg(rgb(0xfa856e))).child("Spending")));
    if let Some(months)=months {
        let amounts=||months.iter().flat_map(|row|[row.income,row.spending]);
        let high=amounts().max().unwrap_or(0).max(0) as f64;
        let low=amounts().min().unwrap_or(0).min(0).unsigned_abs() as f64;
        let scale=100. / (high+low).max(1.);
        let empty=high+low==0.;
        if empty {
            history=history.child(div().id("ordinary.finance.cash-flow.empty").role(Role::Status)
                .text_size(px(13.)).child("No posted income or spending in these months."));
        }
        let mut list=div().id("ordinary.finance.cash-flow.months").accessibility_id("ordinary.finance.cash-flow.months")
            .role(Role::List).aria_label("Six months of income and spending").flex().flex_wrap().gap_1();
        for (index,row) in months.iter().enumerate() {
            let income=cash_flow_display_money(&row.formatted_income);
            let spending=cash_flow_display_money(&row.formatted_spending);
            let label=format!("{} {}: income {income}, spending {spending}.", row.month,v["currency"].as_str().unwrap_or(""));
            let mut item=div().id(SharedString::from(format!("ordinary.finance.cash-flow.month.{index}")))
                .accessibility_id(format!("ordinary.finance.cash-flow.month.{index}"))
                .role(Role::ListItem).aria_label(label)
                .min_w(px(95.)).flex_1().flex().flex_col().items_center().gap_1().text_size(px(13.));
            if !empty {
                // Shared scale and zero line keep net refunds below zero.
                let bar=|amount:i64,color:u32|div().w(px(19.)).h(px(100.)).flex().flex_col()
                    .child(div().h(px((high*scale) as f32)).flex().flex_col().justify_end()
                        .child(div().rounded(px(4.)).w_full().h(px((amount.max(0) as f64*scale) as f32)).bg(rgb(color))))
                    .child(div().h(px((low*scale) as f32))
                        .child(div().rounded(px(4.)).w_full().h(px((amount.min(0).unsigned_abs() as f64*scale) as f32)).bg(rgb(color))));
                item=item.child(div().flex().items_end().gap_1()
                    .child(bar(row.income,0x35be93)).child(bar(row.spending,0xfa856e)))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(income.to_owned()))
                    .child(spending.to_owned());
            }
            let month=chrono::NaiveDate::parse_from_str(&format!("{}-01",row.month),"%Y-%m-%d")
                .map(|date|date.format("%b %y").to_string()).unwrap_or_else(|_|row.month.clone());
            let selected=v["month"].as_str()==Some(row.month.as_str());
            item=item.child(div().font_weight(if selected {FontWeight::BOLD}else{FontWeight::NORMAL}).child(month));
            if let Some(action)=action.as_deref_mut() {item=item.child(action(index,&row.month));}
            list=list.child(item);
        }
        history=history.child(list);
    } else {
        history=history.child(div().id("ordinary.finance.cash-flow.unavailable")
            .accessibility_id("ordinary.finance.cash-flow.unavailable").role(Role::Status)
            .aria_label("Six-month history is unavailable; no monthly amounts were inferred.")
            .child("Six-month history unavailable."));
    }
    let coverage="Only available posted records · Transfers excluded · Refunds included";
    div().child(history.child(div().id("ordinary.finance.cash-flow.coverage").role(Role::Label)
        .aria_value(coverage).text_size(px(12.)).child(coverage)))
}

fn recurring_panel(patterns: Option<&RecurringPatterns>) -> Div {
    let panel = div().flex().flex_col().gap_2();
    let estimate_note = "Estimates from at least three similar posted charges on the same account. Upcoming dates and amounts can change.";
    let mut recurring=div().id("ordinary.finance.recurring").accessibility_id("ordinary.finance.recurring").role(Role::Group).aria_label("Recurring patterns").flex().flex_col().gap_2()
        .child(div().id("ordinary.finance.recurring.heading").accessibility_id("ordinary.finance.recurring.heading").role(Role::Heading).aria_label("Recurring patterns").font_weight(FontWeight::SEMIBOLD).child("Recurring patterns"))
        .child(div().id("ordinary.finance.recurring.qualification").accessibility_id("ordinary.finance.recurring.qualification").role(Role::Label).aria_label(estimate_note).aria_value(estimate_note).text_sm().child(estimate_note));
    if let Some(patterns)=patterns {
        recurring=recurring.child(div().id("ordinary.finance.recurring.list").accessibility_id("ordinary.finance.recurring.list").role(Role::List).aria_label("Observed recurring charge estimates").children(patterns.rows.iter().enumerate().map(|(index,row)| {
            let increase=if row.change>0 { format!(" Up {} from last charge.",row.formatted_change) } else { String::new() };
            let label=format!("{} · {} · {} observed charges · {} {} · Estimated {}.{}",row.merchant,row.cadence,row.occurrences,row.currency,row.formatted_amount,row.next_date,increase);
            div().id(SharedString::from(format!("ordinary.finance.recurring.row.{index}"))).accessibility_id(format!("ordinary.finance.recurring.row.{index}")).role(Role::ListItem).aria_label(label)
                .flex().flex_wrap().items_center().gap_3().py_3()
                .child(div().flex_1().min_w(px(144.)).flex().flex_col().gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(row.merchant.clone()))
                    .child(div().text_sm().child(format!("{} · {} charges", row.cadence, row.occurrences))))
                .child(div().text_sm().child(format!("Estimated {}",row.next_date)))
                .child(div().flex().flex_col().items_end().gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("{} {}",row.currency,row.formatted_amount)))
                    .children((row.change>0).then(||div().text_sm().child(format!("↑ {} since last charge",row.formatted_change)))))
        })));
        if patterns.rows.is_empty() { recurring=recurring.child(div().id("ordinary.finance.recurring.empty").accessibility_id("ordinary.finance.recurring.empty").role(Role::Status).aria_label("No recurring patterns found. At least three similar posted charges on the same account are needed for an estimate. Open Transactions to review available charges.").child("No recurring patterns found. At least three similar posted charges on the same account are needed for an estimate. Open Transactions to review available charges.")); }
        if patterns.omitted>0 { let label=format!("{} more recurring estimates not shown.",patterns.omitted);recurring=recurring.child(div().id("ordinary.finance.recurring.omitted").accessibility_id("ordinary.finance.recurring.omitted").role(Role::Status).aria_label(label.clone()).child(label)); }
    } else { recurring=recurring.child(div().id("ordinary.finance.recurring.unavailable").accessibility_id("ordinary.finance.recurring.unavailable").role(Role::Status).aria_label("Recurring estimates are unavailable; no patterns were inferred.").child("Recurring estimates are unavailable; no patterns were inferred.")); }
    panel.child(recurring)
}
// The ordinary workspace puts cash flow on Overview and charge estimates
// in their own section. Only validated history rows receive navigation.
pub(crate) fn saved_report_details(v:&Value, month_action: Option<&mut dyn FnMut(usize, &str) -> Div>) -> Div {
    if let Some(action) = month_action {
        let history = v["month"].as_str().and_then(|month| cash_flow_history(v, month));
        history_panel(v, history.as_deref(), Some(action))
    } else {
        let recurring = v["currency"].as_str().and_then(|currency| recurring_patterns(v, currency));
        recurring_panel(recurring.as_ref())
    }
}

fn scope_valid(month: &str, currency: &str) -> bool {
    let bytes = month.as_bytes();
    bytes.len() == 7
        && bytes[4] == b'-'
        && bytes[..4]
            .iter()
            .chain(bytes[5..].iter())
            .all(u8::is_ascii_digit)
        && matches!(
            &month[5..],
            "01" | "02" | "03" | "04" | "05" | "06" | "07" | "08" | "09" | "10" | "11" | "12"
        )
        && currency.len() == 3
        && currency.bytes().all(|b| b.is_ascii_uppercase())
}
