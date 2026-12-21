//! Bounded display data for the private dashboard, never persisted or sent to providers.
use super::{ordinary_amount::OrdinaryCurrency, ordinary_forecast};
use chrono::{Days, NaiveDate};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn label(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(96)
        .collect()
}

fn group(merchant: &str, category: &str) -> usize {
    let key = format!("{merchant} {category}").to_lowercase();
    let matches = |terms: &[&str]| terms.iter().any(|term| key.contains(term));
    if matches(&[
        "subscription",
        "stream studio",
        "cloud storage",
        "netflix",
        "spotify",
        "disney+",
        "youtube premium",
        "apple music",
        "membership",
    ]) {
        1
    } else if matches(&[
        "housing",
        "mortgage",
        "utilities",
        "electricity",
        "internet",
        "insurance",
        "phone",
        "water bill",
        "loan payment",
        "rent payment",
    ]) || merchant.eq_ignore_ascii_case("rent")
    {
        0
    } else {
        2
    }
}

pub fn dashboard(data: &Value, summary: &Value, month: &str, today: &str) -> Option<Value> {
    let code = summary["currency"].as_str()?;
    let currency = OrdinaryCurrency::for_code(code)?;
    let records = data["transactions"].as_array()?;
    if records.len() > 25000 {
        return None;
    }
    let mut purchases = Vec::new();
    let mut categories = BTreeMap::new();
    for r in records {
        if r["currency"] != code || r["pending"] == true || r["flow"] != "expense" {
            continue;
        }
        let date = r["date"].as_str()?;
        let minor = r["amountMinor"].as_i64().or_else(|| {
            r["amountMinor"]
                .as_f64()
                .filter(|n| n.fract() == 0. && n.abs() <= 9_007_199_254_740_991.)
                .map(|n| n as i64)
        })?;
        if date > today || minor <= 0 {
            continue;
        }
        let key = (r["accountId"].as_str()?, r["merchant"].as_str()?);
        let last = categories.entry(key).or_insert(("", ""));
        if date > last.0 {
            *last = (date, r["category"].as_str()?);
        }
        if date.starts_with(month) {
            purchases.push((date, minor, r));
        }
    }
    purchases.sort_by(|a, b| b.0.cmp(a.0));
    let mut periods = Vec::new();
    if let Some(&(end, _, _)) = purchases.first() {
        let anchor = end.parse::<NaiveDate>().ok()?;
        let first = format!("{month}-01");
        let week = anchor
            .checked_sub_days(Days::new(6))?
            .to_string()
            .max(first.clone());
        for start in [end, &week, &first] {
            let mut groups = BTreeMap::new();
            let mut total = 0i128;
            let mut count = 0;
            for &(day, amount, r) in &purchases {
                if day < start {
                    break;
                }
                total += i128::from(amount);
                count += 1;
                let bucket = groups
                    .entry(r["category"].as_str()?)
                    .or_insert((0i128, Vec::new()));
                bucket.0 += i128::from(amount);
                bucket.1.push((day, amount, r));
            }
            let mut ranked: Vec<_> = groups.into_iter().collect();
            ranked.sort_by_key(|(_, (amount, _))| std::cmp::Reverse(*amount));
            if ranked.len() > 6 {
                let mut rest = (0i128, Vec::new());
                for (_, (amount, rows)) in ranked.drain(5..) {
                    rest.0 += amount;
                    rest.1.extend(rows);
                }
                rest.1.sort_by(|a, b| b.0.cmp(a.0));
                ranked.push(("Other categories", rest));
            }
            let slices=ranked.into_iter().map(|(name,(sum,rows))|{
                let recent=rows.iter().take(12).map(|(date,amount,r)|json!({
                    "merchant":label(&r["merchant"]),"date":date,"amount":currency.format_total(i128::from(*amount))
                })).collect::<Vec<_>>();
                json!({"name":label(&json!(name)),"share":sum as f64/total as f64,"amount":currency.format_total(sum),"count":rows.len(),"recent":recent})
            }).collect::<Vec<_>>();
            periods.push(json!({"start":start,"end":end,"total":currency.format_total(total),"count":count,"average":currency.format_total((total+count/2)/count),"slices":slices}));
        }
    }
    let forecast=ordinary_forecast::page(data,summary,today,"forecast-30",0).map(|page|{
        let mut cards=[Vec::new(),Vec::new(),Vec::new()];
        for r in page["rows"].as_array().into_iter().flatten(){
            let merchant=r["merchant"].as_str().unwrap_or_default();
            let category=categories.get(&(r["accountId"].as_str().unwrap_or_default(),merchant)).map_or("",|x|x.1);
            cards[group(merchant,category)].push(json!({"name":label(&r["merchant"]),"date":r["date"],"amount":r["amount"]}));
        }
        json!({"cards":cards,"total":page["total"],"amount":page["amount"],"through":page["through"]})
    });
    Some(json!({"periods":periods,"forecast":forecast,"month":month,"code":code}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sample_has_three_forecast_groups_and_inspectable_slices() {
        let demo =
            crate::finance::ordinary_example::FinanceExampleWorkspace::new("2026-12-21").unwrap();
        let view = demo.spending_cards().unwrap();
        let cards = &view["forecast"]["cards"];
        assert_eq!(cards[0][0]["name"], "Rent");
        assert_eq!(cards[1].as_array().unwrap().len(), 2);
        assert_eq!(cards[2].as_array().unwrap().len(), 3);
        assert_eq!(view["periods"][2]["total"], "$1,853.78");
        assert_eq!(
            view["periods"][0]["slices"][0]["recent"][0]["merchant"],
            "Transit pass"
        );
    }
    #[test]
    fn period_totals_exclude_non_purchases_and_other_currencies() {
        let row = json!({"date":"2026-12-20","flow":"expense","currency":"USD","amountMinor":125,"merchant":"Cafe","category":"Dining","accountId":"a"});
        let mut rows = vec![row.clone()];
        for (key, value) in [
            ("date", json!("2026-12-14")),
            ("date", json!("2026-12-13")),
            ("date", json!("2026-12-23")),
            ("currency", json!("CAD")),
            ("pending", json!(true)),
            ("flow", json!("refund")),
            ("flow", json!("transfer")),
        ] {
            let mut other = row.clone();
            other[key] = value;
            rows.push(other);
        }
        let view = dashboard(
            &json!({"transactions":rows}),
            &json!({"currency":"USD","recurring":[]}),
            "2026-12",
            "2026-12-21",
        )
        .unwrap();
        for (i, total) in ["$1.25", "$2.50", "$3.75"].into_iter().enumerate() {
            assert_eq!(view["periods"][i]["total"], total);
        }
    }
}
