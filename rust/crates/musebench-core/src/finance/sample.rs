//! Demonstration data with an explicit UTC date and no wall-clock access.
use super::{date::parse_date, summary::month_before, FinanceError};
use serde_json::{json, Value};

pub fn finance_sample(today: &str) -> Result<Value, FinanceError> {
    let date = parse_date(today)?;
    let items = json!([{"id":"sample-bank","source":"sample","institution":"Example Bank","status":"sample","lastSync":null,"error":null}]);
    let accounts = json!([
        {"id":"sample-checking","itemId":"sample-bank","name":"Everyday checking","mask":"0428","type":"depository","currency":"USD","balanceMinor":824350,"balanceAt":null},
        {"id":"sample-savings","itemId":"sample-bank","name":"Rainy day savings","mask":"1792","type":"depository","currency":"USD","balanceMinor":1650000,"balanceAt":null},
        {"id":"sample-credit","itemId":"sample-bank","name":"Everyday credit","mask":"7301","type":"credit","currency":"USD","balanceMinor":128940,"balanceAt":null}
    ]);
    let values = [
        ("Payroll", -520000, "Income", "income"),
        ("Rent", 165000, "Housing", "expense"),
        ("Fresh market", 8420, "Groceries", "expense"),
        ("Neighborhood cafe", 1860, "Dining", "expense"),
        ("Stream Studio", 1599, "Entertainment", "expense"),
        ("Cloud storage", 999, "Software", "expense"),
        ("Transit pass", 7500, "Transport", "expense"),
        ("Savings transfer", 50000, "Transfers", "transfer"),
    ];
    let mut transactions = Vec::new();
    let mut month = today[..7].to_owned();
    for i in 0..6 {
        for (j, (merchant, amount, category, flow)) in values.iter().enumerate() {
            transactions.push(json!({"id":format!("sample-{i}-{j}"),"itemId":"sample-bank","accountId":"sample-checking","date":format!("{month}-{:02}",(j+1).min(usize::from(date.day))),"merchant":merchant,"amountMinor":amount+if j==2 {i*320}else{0},"currency":"USD","category":category,"flow":flow,"pending":false}));
        }
        month = month_before(&month);
    }
    Ok(
        json!({"items":items,"accounts":accounts,"transactions":transactions,"budgets":{"USD:Groceries":45000,"USD:Dining":20000,"USD:Housing":180000}}),
    )
}
