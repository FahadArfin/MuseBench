use super::*;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub(super) enum Page {
    Sources,
    Accounts,
    Transactions,
    Currencies,
    InCurrency([u8; 3]),
}

const LEAF: &str = "disconnected-statements.mbfe";
const MAX_SAFE: i64 = 9_007_199_254_740_991;

fn nullable<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
    Option::deserialize(d)
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Institution {
    id: String,
    institution: String,
    #[serde(deserialize_with = "nullable")]
    last_sync: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Account {
    id: String,
    item_id: String,
    name: String,
    mask: String,
    #[serde(rename = "type")]
    kind: String,
    currency: String,
    #[serde(deserialize_with = "nullable")]
    balance_minor: Option<i64>,
    #[serde(deserialize_with = "nullable")]
    balance_at: Option<String>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Entry {
    id: String,
    item_id: String,
    account_id: String,
    date: String,
    merchant: String,
    amount_minor: i64,
    currency: String,
    category: String,
    flow: String,
    pending: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Statements {
    format: String,
    items: Vec<Institution>,
    accounts: Vec<Account>,
    transactions: Vec<Entry>,
}
fn text(value: &str, max: usize) -> bool {
    value.encode_utf16().count() <= max && !value.bytes().any(|b| b.is_ascii_control())
}
fn identity(value: &str, max: usize) -> bool {
    !value.is_empty() && text(value, max)
}
fn currency(value: &str) -> bool {
    value.len() == 3 && value.bytes().all(|b| b.is_ascii_uppercase())
}

impl Statements {
    fn parse(plain: &[u8]) -> Option<Self> {
        let s: Self = serde_json::from_slice(plain).ok()?;
        if s.format != "musebench-disconnected-statements-v1"
            || s.items.is_empty()
            || s.items.len() > 16
            || s.accounts.len() > 100
            || s.transactions.len() > 25000
        {
            return None;
        }
        let mut sources = BTreeSet::new();
        let mut accounts = BTreeMap::new();
        let mut transactions = BTreeSet::new();
        for row in &s.items {
            if !identity(&row.id, 250)
                || !sources.insert(&row.id)
                || !text(&row.institution, 180)
                || !row
                    .last_sync
                    .as_deref()
                    .is_none_or(source_inventory::timestamp)
            {
                return None;
            }
        }
        for a in &s.accounts {
            if !sources.contains(&a.item_id)
                || !identity(&a.id, 501)
                || accounts.insert(&a.id, &a.item_id).is_some()
                || !text(&a.name, 180)
                || a.mask.len() > 4
                || !a.mask.bytes().all(|b| b.is_ascii_digit())
                || !text(&a.kind, 30)
                || !currency(&a.currency)
                || a.balance_minor
                    .is_some_and(|n| !(-MAX_SAFE..=MAX_SAFE).contains(&n))
                || !a
                    .balance_at
                    .as_deref()
                    .is_none_or(source_inventory::timestamp)
            {
                return None;
            }
        }
        for t in &s.transactions {
            if !identity(&t.id, 501)
                || !transactions.insert(&t.id)
                || accounts.get(&t.account_id) != Some(&&t.item_id)
                || !source_inventory::date(&t.date)
                || !text(&t.merchant, 180)
                || !text(&t.category, 80)
                || !(-MAX_SAFE..=MAX_SAFE).contains(&t.amount_minor)
                || !currency(&t.currency)
                || !matches!(
                    t.flow.as_str(),
                    "expense" | "refund" | "income" | "transfer"
                )
            {
                return None;
            }
        }
        Some(s)
    }
    fn counts(&self) -> Value {
        json!({"sourceCount":self.items.len(),"accountCount":self.accounts.len(),"transactionCount":self.transactions.len()})
    }
    fn currencies(&self, offset: usize) -> Option<Value> {
        let mut groups = BTreeMap::<&str, super::currency_totals::Totals>::new();
        for account in &self.accounts {
            groups
                .entry(&account.currency)
                .or_default()
                .balance(&account.kind, account.balance_minor);
        }
        for entry in &self.transactions {
            groups.entry(&entry.currency).or_default().entry(
                entry.flow.as_bytes(),
                entry.amount_minor,
                entry.pending,
            )?;
        }
        let total = groups.len();
        if offset > total {
            return None;
        }
        let rows = groups
            .into_iter()
            .skip(offset)
            .take(20)
            .map(|(code, totals)| totals.display(code))
            .collect::<Option<Vec<_>>>()?;
        let end = offset + rows.len();
        Some(
            json!({"offset":offset, "total":total, "nextOffset":(end < total).then_some(end),
            "rows":rows, "counts":self.counts()}),
        )
    }
    fn page(&self, kind: Page, offset: usize) -> Option<Value> {
        let mut entries: Vec<&Entry> = Vec::new();
        let total = match kind {
            Page::Sources => self.items.len(),
            Page::Accounts => self.accounts.len(),
            Page::Transactions => self.transactions.len(),
            Page::Currencies => return self.currencies(offset),
            Page::InCurrency(code) => {
                if !code.iter().all(u8::is_ascii_uppercase) {
                    return None;
                }
                entries.extend(
                    self.transactions
                        .iter()
                        .filter(|t| t.currency.as_bytes() == code),
                );
                entries.sort_by(|a, b| b.date.cmp(&a.date));
                entries.len()
            }
        };
        if offset > total {
            return None;
        }
        let end = total.min(offset.saturating_add(20));
        let sources: BTreeMap<_, _> = self.items.iter().map(|s| (&s.id, s)).collect();
        let rows:Vec<Value>=match kind{
            Page::Sources=>self.items[offset..end].iter().map(|s|json!({"source":s,"accountCount":self.accounts.iter().filter(|a|a.item_id==s.id).count(),
                "transactionCount":self.transactions.iter().filter(|t|t.item_id==s.id).count()})).collect(),
            Page::Accounts=>self.accounts[offset..end].iter().map(|a|json!({"source":sources[&a.item_id],"account":a})).collect(),
            Page::Transactions | Page::InCurrency(_)=>{
                let accounts:BTreeMap<_,_>=self.accounts.iter().map(|a|(&a.id,a)).collect();
                let project = |t: &Entry| json!({"source":sources[&t.item_id],"account":accounts[&t.account_id],"transaction":t});
                if matches!(kind, Page::Transactions) {
                    self.transactions[offset..end].iter().map(project).collect()
                } else {
                    entries[offset..end].iter().copied().map(project).collect()
                }
            }
            Page::Currencies => return None,
        };
        Some(
            json!({"offset":offset,"total":total,"nextOffset":(end<total).then_some(end),"rows":rows,"counts":self.counts()}),
        )
    }
}
impl OrdinaryFinanceOwner {
    pub(crate) fn migration_statement_counts(plain: &[u8]) -> Option<Value> {
        Some(Statements::parse(plain)?.counts())
    }
    pub(super) fn has_statement_archive(&self) -> Result<bool, FinancePublicationError> {
        self.revalidate()
            .map_err(|_| FinancePublicationError::Stale)?;
        match nt_open_shared(Some(&self.directory.file), LEAF, false, true, Some(1)) {
            Ok(file) => {
                let id = file_identity(&file).map_err(|_| FinancePublicationError::Rejected)?;
                check_regular(&file, id).map_err(|_| FinancePublicationError::Rejected)?;
                Ok(true)
            }
            Err(ProfileError::MissingEntry) => Ok(false),
            Err(_) => Err(FinancePublicationError::Rejected),
        }
    }
    fn read_statements(
        &self,
    ) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, FinancePublicationError> {
        self.read_ciphertext_leaf(LEAF)
    }
    pub(super) fn statement_page(
        &self,
        kind: Page,
        offset: usize,
        basis: &mut Option<[u8; 32]>,
    ) -> Result<Option<Value>, FinancePublicationError> {
        self.with_statements(basis, |statements, _| {
            statements
                .page(kind, offset)
                .ok_or(FinancePublicationError::Rejected)
        })
    }

    pub(super) fn review_statement_transactions(
        &self,
        filter: &Value,
        offset: usize,
        basis: &mut Option<[u8; 32]>,
    ) -> Result<Option<Value>, FinancePublicationError> {
        use FinancePublicationError::{Rejected, Stale};
        if basis.is_none() {
            return Err(Stale);
        }
        self.with_statements(basis, |statements, plain| {
            // Borrow only the validated transaction rows for the common
            // filtering, reconciliation, paging and merchant detail reader.
            #[derive(Deserialize)]
            struct Rows<'a> {
                #[serde(borrow)]
                transactions: Vec<&'a serde_json::value::RawValue>,
            }
            let raw: Rows<'_> = serde_json::from_slice(plain).map_err(|_| Rejected)?;
            let mut page =
                super::transactions::review_page(&raw.transactions, None, filter, offset)?
                    .ok_or(Rejected)?;
            let sources: BTreeMap<_, _> = statements
                .items
                .iter()
                .map(|s| (&s.id, &s.institution))
                .collect();
            let accounts = statements
                .accounts
                .iter()
                .map(|account| {
                    let mask = if account.mask.is_empty() {
                        String::new()
                    } else {
                        format!(" ··{}", account.mask)
                    };
                    json!({
                        "id":account.id, "currency":account.currency,
                        "name":format!("{} · {}{mask}", sources[&account.item_id], account.name)
                    })
                })
                .collect::<Vec<_>>();
            page["archiveAccounts"] = Value::Array(accounts);
            Ok(page)
        })
    }

    fn with_statements(
        &self,
        basis: &mut Option<[u8; 32]>,
        read: impl FnOnce(&Statements, &[u8]) -> Result<Value, FinancePublicationError>,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let Some(mut cipher) = self.read_statements()? else {
            if basis.is_some() {
                return Err(FinancePublicationError::Stale);
            }
            return Ok(None);
        };
        let digest = <[u8; 32]>::from(Sha256::digest(&*cipher));
        if basis.as_ref().is_some_and(|previous| *previous != digest) {
            return Err(FinancePublicationError::Stale);
        }
        let plain = crate::protection::open_ordinary_record(
            &mut cipher,
            crate::protection::SecretPurpose::Finance,
        )
        .map_err(|_| FinancePublicationError::Rejected)?;
        let statements = Statements::parse(plain).ok_or(FinancePublicationError::Rejected)?;
        let page = read(&statements, plain)?;
        self.revalidate()
            .map_err(|_| FinancePublicationError::Stale)?;
        *basis = Some(digest);
        Ok(Some(page))
    }
    pub(crate) fn verify_migration_statements(
        roots: &OrdinarySourceRoots,
        expected: &[u8; 32],
    ) -> Result<(), ProfileError> {
        let owner = Self::open_scoped(roots.clone(), false)?;
        let mut cipher = owner
            .read_statements()
            .map_err(|_| ProfileError::IdentityChanged)?
            .ok_or(ProfileError::MissingEntry)?;
        let plain = crate::protection::open_ordinary_record(
            &mut cipher,
            crate::protection::SecretPurpose::Finance,
        )
        .map_err(|_| ProfileError::IdentityChanged)?;
        if <[u8; 32]>::from(Sha256::digest(plain)) != *expected
            || Statements::parse(plain).is_none()
        {
            return Err(ProfileError::IdentityChanged);
        }
        owner.revalidate()
    }
}
