//! A private copy of the original fictional Finance model. This type has no
//! filesystem, provider or personal profile dependency.
use super::{
    ordinary_amount::OrdinaryCurrency, ordinary_insights::Report, sample::finance_sample,
    summary::finance_summary, CurrencyRuntime, FinanceContext, FinanceError,
};
use serde_json::{json, Value};

struct Usd;
impl CurrencyRuntime for Usd {
    fn digits(&self, code: &str) -> Result<u8, FinanceError> {
        if code == "USD" {
            Ok(2)
        } else {
            Err(FinanceError::new("The sample uses USD."))
        }
    }
    fn format_minor(&self, v: f64, code: &str) -> Result<String, FinanceError> {
        self.digits(code)?;
        if !v.is_finite() || v.fract() != 0.0 || v.abs() > 9_007_199_254_740_991.0 {
            return Err(FinanceError::new("Invalid example amount."));
        }
        OrdinaryCurrency::for_code(code)
            .and_then(|c| c.format(v as i64, v == 0.0 && v.is_sign_negative(), true))
            .ok_or_else(|| FinanceError::new("Invalid example amount."))
    }
}
pub struct FinanceExampleWorkspace {
    data: Value,
    today: String,
    month: String,
    summary: Value,
    overview: Value,
}
impl FinanceExampleWorkspace {
    pub fn new(today: &str) -> Result<Self, FinanceError> {
        let data = finance_sample(today)?;
        let month = today[..7].to_owned();
        let (summary, overview) = Self::calculate(&data, &month, today)?;
        Ok(Self {
            data,
            today: today.to_owned(),
            month,
            summary,
            overview,
        })
    }
    fn calculate(data: &Value, month: &str, today: &str) -> Result<(Value, Value), FinanceError> {
        super::date::finance_date(&json!(format!("{month}-01")))?;
        let scope = json!({"month":month,"currency":"USD","today":today});
        let mut s = finance_summary(
            data,
            Some(&scope),
            &FinanceContext {
                today,
                currency: &Usd,
            },
        )?;
        for (field, count) in [
            ("categories", "categoryCount"),
            ("recurring", "recurringCount"),
            ("possibleDuplicates", "duplicateCount"),
        ] {
            let len = s[field]
                .as_array()
                .ok_or_else(|| FinanceError::new("Invalid sample report."))?
                .len();
            s[count] = json!(len);
        }
        let p = json!({"operation":"overview","month":month,"currency":"USD","revision":0});
        let overview = Report::new(&p, s.clone(), 2)
            .and_then(|r| r.native_display(OrdinaryCurrency::for_code("USD")?))
            .ok_or_else(|| FinanceError::new("Invalid sample overview."))?;
        Ok((s, overview))
    }
    pub fn month(&self) -> &str {
        &self.month
    }
    pub fn overview(&self) -> &Value {
        &self.overview
    }
    pub fn spending_cards(&self) -> Option<Value> {
        super::ordinary_spending::dashboard(&self.data, &self.summary, &self.month, &self.today)
    }
    pub fn forecast(&self, topic: &str, offset: usize) -> Option<Value> {
        super::ordinary_forecast::page(&self.data, &self.summary, &self.today, topic, offset)
    }
    pub fn accounts(&self) -> &[Value] {
        self.data["accounts"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
    pub fn money(value: i64) -> String {
        OrdinaryCurrency::for_code("USD")
            .and_then(|c| c.format(value, false, false))
            .unwrap_or_default()
    }
    pub fn select_month(&mut self, month: &str) -> Result<(), FinanceError> {
        let (summary, overview) = Self::calculate(&self.data, month, &self.today)?;
        self.month = month.to_owned();
        self.summary = summary;
        self.overview = overview;
        Ok(())
    }
    pub fn transactions(&self, query: &str, account: &str) -> Vec<&Value> {
        let query = query.to_lowercase();
        let mut rows: Vec<_> = self.data["transactions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| {
                r["date"]
                    .as_str()
                    .is_some_and(|d| d.starts_with(&self.month))
                    && (account.is_empty() || r["accountId"] == account)
                    && format!(
                        "{} {}",
                        r["merchant"].as_str().unwrap_or(""),
                        r["category"].as_str().unwrap_or("")
                    )
                    .to_lowercase()
                    .contains(&query)
            })
            .collect();
        rows.sort_by(|a, b| b["date"].as_str().cmp(&a["date"].as_str()));
        rows
    }
    pub fn question(&self, topic: &str) -> Option<String> {
        let request = json!({"operation":"question","month":self.month,"currency":"USD","revision":0,"topic":topic});
        let v = Report::new(&request, self.summary.clone(), 2)?
            .native_display(OrdinaryCurrency::for_code("USD")?)?;
        v["answer"].as_str().map(str::to_owned)
    }
    pub fn budgets(&self) -> Vec<Value> {
        let mut list = Vec::new();
        if let Some(rows) = self.summary["categories"].as_array() {
            for row in rows {
                if let Some(category) = row["category"].as_str() {
                    list.push((category, row["amountMinor"].as_i64().unwrap_or(0)));
                }
            }
        }
        if let Some(budgets) = self.data["budgets"].as_object() {
            for key in budgets.keys().filter_map(|k| k.strip_prefix("USD:")) {
                if !list.iter().any(|(name, _)| *name == key) {
                    list.push((key, 0));
                }
            }
        }
        list.into_iter().map(|(name,spent)|{
            let limit=self.data["budgets"].get(format!("USD:{name}")).and_then(Value::as_i64);
            json!({"category":name,"spent":Self::money(spent),"target":limit.map(Self::money),"over":limit.filter(|&v|spent>v).map(|v|Self::money(spent-v))})
        }).collect()
    }
    pub fn set_budget(&mut self, category: &str, amount: &str) -> Result<(), FinanceError> {
        if category.is_empty()
            || category.trim() != category
            || category.encode_utf16().count() > 80
            || category.chars().any(|c| c <= '\u{001f}' || c == '\u{007f}')
        {
            return Err(FinanceError::new("Enter a category."));
        }
        let minor = crate::finance_protocol::parse_budget(amount, "USD", &Usd)?;
        if minor < 0 {
            return Err(FinanceError::new("Budget must be non-negative."));
        }
        let mut next = self.data.clone();
        next["budgets"][format!("USD:{category}")] = json!(minor);
        let (summary, overview) = Self::calculate(&next, &self.month, &self.today)?;
        self.data = next;
        self.summary = summary;
        self.overview = overview;
        Ok(())
    }
    pub fn portable_snapshot(&self) -> Value {
        let mut formatted = self.overview["formatted"].clone();
        let mut amounts = serde_json::Map::new();
        for key in ["income", "spending", "cashFlow", "netWorth"] {
            amounts.insert(key.to_owned(), formatted[key].take());
        }
        for key in ["assets", "debt"] {
            amounts.insert(
                key.to_owned(),
                json!(Self::money(self.summary[key].as_i64().unwrap_or(0))),
            );
        }
        let accounts:Vec<_>=self.accounts().iter().map(|a|json!({"name":a["name"],"type":a["type"],"currency":"USD","balance":Self::money(a["balanceMinor"].as_i64().unwrap_or(0))})).collect();
        let months:Vec<_>=self.overview["months"].as_array().into_iter().flatten().map(|r|json!({"month":r["month"],"income":r["formattedIncome"],"spending":r["formattedSpending"]})).collect();
        let categories: Vec<_> = self.overview["categories"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|r| json!({"category":r["category"],"amount":r["formattedAmount"]}))
            .collect();
        json!({"scope":"fictional-finance-example","month":self.month,"currency":"USD","transactionCount":self.summary["transactionCount"],"formatted":amounts,"accounts":accounts,"months":months,"categories":categories})
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::Path, process::Command};
    #[test]
    fn fictional_workspace_matches_original_views_and_its_budget_dies_on_exit() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let reference: Value = serde_json::from_slice(
            &std::fs::read(root.join("test/fixtures/finance-de210cc7.json")).unwrap(),
        ).unwrap();
        // Also verify the frozen result against the original reader when staged.
        if root.join("src/compat/ordinary-finance-example.mjs").exists() {
            let out=Command::new("node").current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).args(["--input-type=module","-e",r#"
          import {ordinaryFinanceExample} from './src/compat/ordinary-finance-example.mjs';
          import {financeSample,financeSummary,financeQuestion,formatMoney,moneyMinor} from './src/shared/finance-model.mjs';
          const today='2026-12-01',month='2026-11',data=financeSample(today),summary=financeSummary(data,{month,currency:'USD',today});
          const snapshot=ordinaryFinanceExample({operation:'finance-example'},today);
          const rows=data.transactions.filter(r=>r.date.startsWith(month)&&r.accountId==='sample-checking'&&(r.merchant+' '+r.category).toLowerCase().includes('market')).sort((a,b)=>b.date.localeCompare(a.date));
          const originalTarget=data.budgets['USD:Groceries'];
          data.budgets['USD:Groceries']=moneyMinor('1.00','USD');data.budgets['USD:New fiction']=moneyMinor('2.34','USD');
          const edited=financeSummary(data,{month,currency:'USD',today});
          const names=[...new Set([...edited.categories.map(c=>c.category),...Object.keys(data.budgets).filter(k=>k.startsWith('USD:')).map(k=>k.slice(4))])];
          const budgets=names.map(category=>{const spent=edited.categories.find(c=>c.category===category)?.amountMinor??0,target=data.budgets['USD:'+category];return{category,spent:formatMoney(spent,'USD'),target:target===undefined?null:formatMoney(target,'USD'),over:target!==undefined&&spent>target?formatMoney(spent-target,'USD'):null}});
          console.log(JSON.stringify({snapshot,rows,budgets,originalTarget,answers:['spending','recurring','duplicates','balances'].map(q=>financeQuestion(q,summary))}));
        "#]).output().unwrap();
            assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(serde_json::from_slice::<Value>(&out.stdout).unwrap(), reference);
        }
        let mut sample = FinanceExampleWorkspace::new("2026-12-01").unwrap();
        assert_eq!(sample.portable_snapshot(), reference["snapshot"]);
        sample.select_month("2026-11").unwrap();
        assert_eq!(
            json!(sample.transactions("market", "sample-checking")),
            reference["rows"]
        );
        for (i, topic) in ["spending", "recurring", "duplicates", "balances"]
            .iter()
            .enumerate()
        {
            assert_eq!(
                sample.question(topic).as_deref(),
                reference["answers"][i].as_str()
            );
        }
        assert!(sample.set_budget("Groceries", "-1").is_err());
        sample.set_budget("Groceries", "1.00").unwrap();
        sample.set_budget("New fiction", "2.34").unwrap();
        assert_eq!(json!(sample.budgets()), reference["budgets"]);
        drop(sample);
        let fresh = FinanceExampleWorkspace::new("2026-12-01").unwrap();
        assert_eq!(
            fresh.data["budgets"]["USD:Groceries"],
            reference["originalTarget"]
        );
        assert!(fresh.data["budgets"].get("USD:New fiction").is_none());
    }
}
