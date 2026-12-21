use super::ordinary_question;
use serde_json::{Value, json};
use std::collections::BTreeSet;

pub struct Report {
    params: Value,
    summary: Value,
    digits: u8,
    amounts: BTreeSet<String>,
}

fn key(value: &Value, negative_zero: bool) -> Option<String> {
    let n = value.as_i64()?;
    Some(if n == 0 && negative_zero {
        "-0".into()
    } else {
        n.to_string()
    })
}
fn valid_month(v: &Value) -> bool {
    let Some(s) = v.as_str() else {
        return false;
    };
    let b = s.as_bytes();
    b.len() == 7
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && matches!(
            &b[5..],
            b"01"
                | b"02"
                | b"03"
                | b"04"
                | b"05"
                | b"06"
                | b"07"
                | b"08"
                | b"09"
                | b"10"
                | b"11"
                | b"12"
        )
}

fn overview(
    p: &Value,
    s: &Value,
    mut money: impl FnMut(&Value, bool) -> Option<Value>,
) -> Option<Value> {
    let mut formatted = serde_json::Map::new();
    for field in [
        "income",
        "spending",
        "cashFlow",
        "previousSpending",
        "pending",
        "netWorth",
    ] {
        let negative =
            field == "income" || (field == "cashFlow" && s["spending"] == 0 && s["income"] == 0);
        formatted.insert(
            field.into(),
            if s[field].is_null() {
                Value::Null
            } else {
                money(&s[field], negative)?
            },
        );
    }
    let mut categories = Vec::new();
    for r in s["categories"].as_array()? {
        categories.push(json!({"category":r["category"],"amountMinor":r["amountMinor"],"formattedAmount":money(&r["amountMinor"],false)?}));
    }
    let history = s["months"].as_array()?;
    let months = if history.len() == 6 && history.iter().all(|r| valid_month(&r["month"])) {
        let mut rows = Vec::new();
        for r in history {
            rows.push(json!({"month":r["month"],"income":r["income"],"spending":r["spending"],"formattedIncome":money(&r["income"],true)?,"formattedSpending":money(&r["spending"],false)?}));
        }
        json!(rows)
    } else {
        Value::Null
    };
    let mut recurring = s["recurring"].as_array()?.clone();
    for r in &mut recurring {
        r["formattedAmount"] = money(&r["amountMinor"], false)?;
        r["formattedChange"] = money(&r["change"], false)?;
    }
    let omitted_categories = s["categoryCount"]
        .as_u64()?
        .checked_sub(categories.len() as u64)?;
    let omitted_recurring = s["recurringCount"]
        .as_u64()?
        .checked_sub(recurring.len() as u64)?;
    Some(
        json!({"revision":p["revision"],"month":p["month"],"currency":p["currency"],"income":s["income"],"spending":s["spending"],"cashFlow":s["cashFlow"],
        "previousSpending":s["previousSpending"],"pending":s["pending"],"transactionCount":s["transactionCount"],"accountCount":s["accountCount"],
        "unknownBalances":s["unknownBalances"],"netWorth":s["netWorth"],"formatted":formatted,"categories":categories,"omittedCategories":omitted_categories,
        "months":months,"recurring":recurring,"omittedRecurring":omitted_recurring}),
    )
}

impl Report {
    pub fn new(params: &Value, summary: Value, digits: u8) -> Option<Self> {
        let mut amounts = BTreeSet::new();
        if params["operation"] == "overview" {
            overview(params, &summary, |value, negative| {
                amounts.insert(key(value, negative)?);
                Some(Value::Null)
            })?;
        } else {
            let mut add = |v: &Value, negative| {
                amounts.insert(key(v, negative)?);
                Some(())
            };
            match params["topic"].as_str()? {
                "recurring" | "duplicates" => {
                    let property = if params["topic"] == "recurring" {
                        "recurring"
                    } else {
                        "possibleDuplicates"
                    };
                    for r in summary[property].as_array()? {
                        add(&r["amountMinor"], false)?;
                    }
                }
                "balances" => {
                    if !summary["netWorth"].is_null() {
                        for field in ["assets", "debt", "netWorth"] {
                            add(&summary[field], false)?;
                        }
                    }
                }
                "spending" => {
                    for field in ["spending", "income", "cashFlow", "previousSpending"] {
                        add(
                            &summary[field],
                            field == "income"
                                || field == "cashFlow"
                                    && summary["income"] == 0
                                    && summary["spending"] == 0,
                        )?;
                    }
                    for r in summary["categories"].as_array()?.iter().take(5) {
                        add(&r["amountMinor"], false)?;
                    }
                }
                _ => return None,
            }
        }
        if amounts.len() > 100 {
            return None;
        }
        Some(Self {
            params: params.clone(),
            summary,
            digits,
            amounts,
        })
    }

    pub fn native_display(
        self,
        currency: super::ordinary_amount::OrdinaryCurrency,
    ) -> Option<Value> {
        let question = self.params["operation"] == "question";
        let mut formatted = serde_json::Map::new();
        for key in &self.amounts {
            let value = currency.format(key.parse().ok()?, key == "-0", question)?;
            formatted.insert(key.clone(), Value::String(value));
        }
        self.display(&Value::Object(formatted))
    }

    pub fn plan(&self) -> Value {
        json!({"amounts":self.amounts})
    }

    pub fn display(self, formatted: &Value) -> Option<Value> {
        let table = formatted.as_object()?;
        if self.amounts.len() != table.len()
            || self.amounts.iter().any(|k| {
                table.get(k).and_then(Value::as_str).is_none_or(|s| {
                    s.is_empty() || s.len() > 128 || s.chars().any(char::is_control)
                })
            })
        {
            return None;
        }
        let p = &self.params;
        if p["operation"] == "overview" {
            return overview(p, &self.summary, |v, negative| {
                table.get(&key(v, negative)?).cloned()
            });
        }
        let answer =
            ordinary_question::compose(self.summary, p["topic"].as_str()?, self.digits, formatted)?;
        Some(
            json!({"revision":p["revision"],"currency":p["currency"],"month":p["month"],"topic":p["topic"],"answer":answer["answer"],"omitted":answer["omitted"]}),
        )
    }
}
