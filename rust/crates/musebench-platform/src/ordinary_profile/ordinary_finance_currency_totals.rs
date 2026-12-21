use musebench_core::finance::ordinary_amount::OrdinaryCurrency;
use serde_json::{Value, json};

// Scope these totals to one three-letter currency. Even 25,000 archived
// entries at MAX_SAFE_INTEGER minor units fit in the wide signed accumulators.
// Only formatted strings and counts leave this module.
#[derive(Default)]
pub(super) struct Totals {
    accounts: usize,
    missing: usize,
    assets: i128,
    debt: i128,
    entries: usize,
    pending_count: usize,
    pending: i128,
    income: i128,
    spending: i128,
    sent: i128,
    received: i128,
    transfers: usize,
}

impl Totals {
    pub(super) fn balance(&mut self, kind: &str, amount: Option<i64>) {
        self.accounts += 1;
        match amount {
            None => self.missing += 1,
            Some(v) if matches!(kind, "loan" | "credit") => self.debt += i128::from(v),
            Some(v) => self.assets += i128::from(v),
        }
    }

    pub(super) fn entry(&mut self, flow: &[u8], amount: i64, pending: bool) -> Option<()> {
        let value = i128::from(amount);
        self.entries += 1;
        match flow {
            b"expense" | b"refund" | b"income" | b"transfer" if pending => {
                self.pending_count += 1;
                self.pending += value;
            }
            b"expense" | b"refund" => self.spending += value,
            b"income" => self.income -= value,
            b"transfer" => {
                self.transfers += 1;
                if value < 0 {
                    self.received -= value;
                } else {
                    self.sent += value;
                }
            }
            _ => return None,
        }
        Some(())
    }

    pub(super) fn display(&self, code: &str) -> Option<Value> {
        let currency = OrdinaryCurrency::for_code(code)?;
        let money = |n| currency.format_total(n);
        let balances = (self.accounts > self.missing).then(|| json!({
            "assets":money(self.assets), "debt":money(self.debt), "difference":money(self.assets - self.debt)
        }));
        Some(json!({
            "currency":code, "accountCount":self.accounts, "unknownBalances":self.missing,
            "balances":balances, "transactionCount":self.entries,
            "pendingCount":self.pending_count, "pending":money(self.pending),
            "income":money(self.income), "spending":money(self.spending),
            "cashFlow":money(self.income - self.spending),
            "transferCount":self.transfers, "sent":money(self.sent), "received":money(self.received),
            "transferDifference":money(self.received - self.sent)
        }))
    }
}
