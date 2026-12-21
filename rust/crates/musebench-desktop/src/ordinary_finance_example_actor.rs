//! The portable fictional view runs on the existing serialized lane without opening a profile.
use super::*;
#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FinanceExample {
    pub scope: String,
    pub month: String,
    pub currency: String,
    pub transaction_count: usize,
    pub formatted: ExampleAmounts,
    pub accounts: Vec<ExampleAccount>,
    pub months: Vec<ExampleMonth>,
    pub categories: Vec<ExampleCategory>,
}
#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExampleAmounts {
    pub income: String,
    pub spending: String,
    pub cash_flow: String,
    pub assets: String,
    pub debt: String,
    pub net_worth: String,
}
#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExampleAccount {
    pub name: String,
    pub r#type: String,
    pub currency: String,
    pub balance: String,
}
#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExampleMonth {
    pub month: String,
    pub income: String,
    pub spending: String,
}
#[derive(Clone, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExampleCategory {
    pub category: String,
    pub amount: String,
}
fn text(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && !value.chars().any(char::is_control)
}
fn month(value: &str) -> Option<u32> {
    let bytes = value.as_bytes();
    if bytes.len() != 7
        || bytes[4] != b'-'
        || !bytes[..4].iter().chain(&bytes[5..]).all(u8::is_ascii_digit)
    {
        return None;
    }
    let y = value[..4].parse::<u32>().ok()?;
    let m = value[5..].parse::<u32>().ok()?;
    if !(1..=12).contains(&m) {
        return None;
    }
    y.checked_mul(12)?.checked_add(m - 1)
}
impl FinanceExample {
    fn valid(&self) -> bool {
        let Some(last) = month(&self.month) else {
            return false;
        };
        let Some(first) = last.checked_sub(5) else {
            return false;
        };
        self.scope == "fictional-finance-example"
            && self.currency == "USD"
            && self.transaction_count == 8
            && self.accounts.len() == 3
            && self.months.len() == 6
            && self.categories.len() <= 10
            && [
                &self.formatted.income,
                &self.formatted.spending,
                &self.formatted.cash_flow,
                &self.formatted.assets,
                &self.formatted.debt,
                &self.formatted.net_worth,
            ]
            .iter()
            .all(|v| text(v))
            && self.accounts.iter().all(|a| {
                text(&a.name)
                    && text(&a.balance)
                    && a.currency == "USD"
                    && matches!(a.r#type.as_str(), "depository" | "credit")
            })
            && self.months.iter().enumerate().all(|(i, r)| {
                month(&r.month) == Some(first + i as u32) && text(&r.income) && text(&r.spending)
            })
            && self.months.last().is_some_and(|r| {
                r.income == self.formatted.income && r.spending == self.formatted.spending
            })
            && self
                .categories
                .iter()
                .all(|r| text(&r.category) && text(&r.amount))
    }
}
pub struct FinanceExampleTicket(Receiver<Result<Option<FinanceExample>, HostError>>);
impl FinanceExampleTicket {
    pub fn poll(&self) -> Option<Result<Option<FinanceExample>, HostError>> {
        match self.0.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}
impl OrdinaryCodeActor {
    pub fn finance_example(&self) -> Result<FinanceExampleTicket, HostError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::FinanceExample(tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(FinanceExampleTicket(rx))
    }
}
impl Lane {
    pub(super) fn finance_example(
        &mut self,
        deadline: Instant,
    ) -> Result<Option<FinanceExample>, HostError> {
        if self.late_work.is_some() || Instant::now() >= deadline {
            return Ok(None);
        }
        let today = chrono::Utc::now().date_naive().to_string();
        let example =
            musebench_core::finance::ordinary_example::FinanceExampleWorkspace::new(&today)
                .map_err(|_| HostError::Rejected)?;
        let value = serde_json::from_value::<FinanceExample>(example.portable_snapshot())
            .map_err(|_| HostError::Rejected)?;
        Ok(value.valid().then_some(value))
    }
}
