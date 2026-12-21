use super::budget::{field, local_rows, Members};
use super::*;
use crate::protection::{open_ordinary_record, SecretProtector, SecretPurpose};
use serde_json::{json, value::RawValue, Value};
use FinancePublicationError::{Rejected, Stale};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ordinary_finance_semantic_basis_preserves_js_numbers_and_utf16() {
        let basis = |s: &str| {
            let mut digest = Sha256::new();
            semantic_value(serde_json::from_str(s).unwrap(), &mut digest, 0).unwrap();
            digest.finalize()
        };
        assert_eq!(
            basis(r#"{"n":1e0,"x":"\ud800","list":[1,2]}"#),
            basis(r#"{ "list": [1.0,2], "x":"\uD800", "n":1 }"#)
        );
        assert_ne!(basis(r#"{"n":-0}"#), basis(r#"{"n":0}"#));
        assert_ne!(basis(r#"{"x":"\ud800"}"#), basis(r#"{"x":"�"}"#));
    }
}

pub(super) struct ColdState {
    pub(super) cipher: Option<[u8; 32]>,
    semantic: Option<[u8; 32]>,
    public: Value,
}

// A re-encryption or reordering of object properties leaves the JS ledger
// equal. Preserve array order, UTF-16 lone surrogates, numeric value and -0,
// including opaque fields that are never projected into account state.
pub(super) fn semantic_value(
    value: &RawValue,
    h: &mut Sha256,
    depth: usize,
) -> Result<(), FinancePublicationError> {
    if depth > 256 {
        return Err(Rejected);
    }
    let raw = value.get();
    match raw.as_bytes().first().copied() {
        Some(b'{') => {
            let fields: Members = serde_json::from_str(raw).map_err(|_| Rejected)?;
            h.update(b"{");
            h.update((fields.len() as u64).to_le_bytes());
            for (key, v) in fields {
                h.update((key.len() as u64).to_le_bytes());
                h.update(&key);
                semantic_value(v, h, depth + 1)?;
            }
        }
        Some(b'[') => {
            let rows: Vec<&RawValue> = serde_json::from_str(raw).map_err(|_| Rejected)?;
            h.update(b"[");
            h.update((rows.len() as u64).to_le_bytes());
            for row in rows {
                semantic_value(row, h, depth + 1)?;
            }
        }
        Some(b'"') => {
            let s: serde_bytes::ByteBuf = serde_json::from_str(raw).map_err(|_| Rejected)?;
            h.update(b"s");
            h.update((s.len() as u64).to_le_bytes());
            h.update(&s);
        }
        Some(b'n' | b't' | b'f') => h.update(&raw.as_bytes()[..1]),
        _ => {
            let n = raw.parse::<f64>().map_err(|_| Rejected)?;
            h.update(b"#");
            h.update(n.to_bits().to_le_bytes());
        }
    }
    Ok(())
}

fn project(plain: &[u8]) -> Result<Value, FinancePublicationError> {
    let ledger: Members = serde_json::from_slice(plain).map_err(|_| Rejected)?;
    if serde_json::from_str::<f64>(field(&ledger, "version")?.get()).map_err(|_| Rejected)? != 1.0
        || field(&ledger, "config")?.get() != "null"
        || field(&ledger, "link")?.get() != "null"
    {
        return Err(Rejected);
    }
    // The original service opens only a truthy budget table and a safe revision.
    let budgets = field(&ledger, "budgets")?.get();
    if matches!(budgets, "null" | "false" | "\"\"")
        || budgets.parse::<f64>().is_ok_and(|n| n == 0.0)
    {
        return Err(Rejected);
    }
    let revision = field(&ledger, "revision")?
        .get()
        .parse::<f64>()
        .map_err(|_| Rejected)?;
    if revision.fract() != 0.0 || revision.abs() > 9_007_199_254_740_991.0 {
        return Err(Rejected);
    }
    local_rows(field(&ledger, "items")?, "source", "csv", 16)?;
    local_rows(field(&ledger, "accounts")?, "type", "imported", 100)?;
    let rows: Vec<serde::de::IgnoredAny> =
        serde_json::from_str(field(&ledger, "transactions")?.get()).map_err(|_| Rejected)?;
    if rows.len() > 25000 {
        return Err(Rejected);
    }
    let accounts: Vec<&RawValue> =
        serde_json::from_str(field(&ledger, "accounts")?.get()).map_err(|_| Rejected)?;
    let mut result = Vec::with_capacity(accounts.len());
    for account in accounts {
        let account: Members = serde_json::from_str(account.get()).map_err(|_| Rejected)?;
        let mut entry = serde_json::Map::new();
        for (key, limit) in [("id", 250), ("name", 800), ("currency", 3)] {
            let Some(raw) = account.get(serde_bytes::Bytes::new(key.as_bytes())) else {
                return Ok(Value::Null);
            };
            let Ok(value) = serde_json::from_str::<String>(raw.get()) else {
                return Ok(Value::Null);
            };
            if value.len() > limit || (key == "currency" && value.len() != 3) {
                return Ok(Value::Null);
            }
            entry.insert(key.into(), Value::String(value));
        }
        result.push(entry);
    }
    Ok(json!({"revision":revision as i64,"accounts":result,"transactionCount":rows.len()}))
}

enum Read<'a> {
    State,
    Dashboard(
        &'a str,
        &'a str,
        &'a str,
        musebench_core::finance::ordinary_amount::OrdinaryCurrency,
    ),
    Inventory(bool),
    AccountPage(i64, usize),
    BudgetPage(&'a Value, &'a str, u8),
    MonthlyTransactions(&'a Value, usize),
    ReviewTransactions(i64, &'a Value, usize),
    ReportPage(&'a Value, &'a str, usize),
    Activity(&'a Value),
    NativeActivity(&'a Value, &'a super::native_locale::Locale),
    Insights {
        params: &'a Value,
        today: &'a str,
        digits: u8,
        desktop: bool,
    },
}
impl OrdinaryFinanceOwner {
    pub(super) fn dashboard(
        &mut self,
        month: &str,
        code: &str,
        today: &str,
        currency: musebench_core::finance::ordinary_amount::OrdinaryCurrency,
    ) -> Result<Value, FinancePublicationError> {
        self.read_local(None, Read::Dashboard(month, code, today, currency))
    }
    // expected=None means this is the cold owner. A warm original store always
    // supplies an explicit (possibly absent-file) digest for the same record.
    pub(crate) fn cold_state(
        &mut self,
        expected: Option<Option<[u8; 32]>>,
    ) -> Result<Value, FinancePublicationError> {
        self.read_local(expected, Read::State)
    }
    pub(super) fn report_page(
        &mut self,
        p: &Value,
        today: &str,
        offset: usize,
    ) -> Result<Value, FinancePublicationError> {
        self.read_local(None, Read::ReportPage(p, today, offset))
    }
    pub(super) fn account_page(
        &mut self,
        revision: i64,
        offset: usize,
    ) -> Result<Value, FinancePublicationError> {
        self.read_local(None, Read::AccountPage(revision, offset))
    }
    pub(super) fn budget_page(
        &mut self,
        params: &Value,
        today: &str,
        digits: u8,
    ) -> Result<Value, FinancePublicationError> {
        self.read_local(None, Read::BudgetPage(params, today, digits))
    }
    pub(super) fn review_transactions(
        &mut self,
        revision: i64,
        filter: &Value,
        offset: usize,
    ) -> Result<Value, FinancePublicationError> {
        self.read_local(None, Read::ReviewTransactions(revision, filter, offset))
    }
    pub(super) fn monthly_transactions(
        &mut self,
        params: &Value,
        offset: usize,
    ) -> Result<Value, FinancePublicationError> {
        self.read_local(None, Read::MonthlyTransactions(params, offset))
    }
    pub(super) fn source_inventory(
        &mut self,
        clear: bool,
    ) -> Result<Value, FinancePublicationError> {
        self.read_local(None, Read::Inventory(clear))
    }
    pub(crate) fn cold_activity(
        &mut self,
        params: &Value,
        expected: Option<Option<[u8; 32]>>,
        native_order: bool,
    ) -> Result<Value, FinancePublicationError> {
        if !native_order {
            return Ok(Value::Null);
        }
        self.read_local(expected, Read::Activity(params))
    }
    pub(super) fn native_activity(
        &mut self,
        params: &Value,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let Some(locale) = super::native_locale::Locale::open() else {
            return Ok(None);
        };
        let page = self.read_local(None, Read::NativeActivity(params, &locale))?;
        Ok((!page.is_null()).then_some(page))
    }
    pub(crate) fn cold_insights(
        &mut self,
        params: &Value,
        expected: Option<Option<[u8; 32]>>,
        today: &str,
        digits: u8,
    ) -> Result<Value, FinancePublicationError> {
        self.read_local(
            expected,
            Read::Insights {
                params,
                today,
                digits,
                desktop: false,
            },
        )
    }
    pub(super) fn desktop_insights(
        &mut self, params: &Value, today: &str, digits: u8,
    ) -> Result<Value, FinancePublicationError> {
        self.read_local(None, Read::Insights { params, today, digits, desktop: true })
    }
    fn read_local(
        &mut self,
        expected: Option<Option<[u8; 32]>>,
        read: Read<'_>,
    ) -> Result<Value, FinancePublicationError> {
        if !SecretProtector::windows().available(SecretPurpose::Finance) {
            return Err(Rejected);
        }
        let mut record = self.current_ciphertext()?;
        let cipher = record
            .as_ref()
            .map(|bytes| <[u8; 32]>::from(Sha256::digest(&**bytes)));
        if expected.is_some_and(|digest| digest != cipher) {
            return Err(Stale);
        }
        let cached = self.cold_state.as_ref().filter(|s| s.cipher == cipher);
        if let (Some(basis), Read::State) = (cached, &read) {
            self.revalidate().map_err(|_| Rejected)?;
            return Ok(basis.public.clone());
        }
        let plain = match record.as_mut() {
            Some(bytes) => {
                Some(open_ordinary_record(bytes, SecretPurpose::Finance).map_err(|_| Rejected)?)
            }
            None => None,
        };
        let (public, semantic) = if let Some(basis) = cached {
            (basis.public.clone(), basis.semantic)
        } else {
            match plain {
                None => (
                    json!({"revision":0,"accounts":[],"transactionCount":0}),
                    None,
                ),
                Some(plain) => {
                    let public = project(plain)?;
                    if public.is_null() {
                        if self.cold_state.is_some() {
                            return Err(Stale);
                        }
                        self.revalidate().map_err(|_| Rejected)?;
                        return Ok(Value::Null);
                    }
                    let semantic = if expected.is_none() || self.cold_state.is_some() {
                        let raw: &RawValue = serde_json::from_slice(plain).map_err(|_| Rejected)?;
                        let mut hash = Sha256::new();
                        if semantic_value(raw, &mut hash, 0).is_err() {
                            if self.cold_state.is_some() {
                                return Err(Stale);
                            }
                            self.revalidate().map_err(|_| Rejected)?;
                            return Ok(Value::Null);
                        }
                        Some(hash.finalize().into())
                    } else {
                        None
                    };
                    (public, semantic)
                }
            }
        };
        if self
            .cold_state
            .as_ref()
            .is_some_and(|basis| basis.semantic != semantic)
        {
            return Err(Stale);
        }
        let result = match read {
            Read::Activity(params) => self.select_activity(params, plain)?,
            Read::NativeActivity(params, locale) => {
                self.select_native_activity(params, plain, locale)?
            }
            Read::State => public.clone(),
            Read::Dashboard(month, code, today, currency) => {
                super::direct::build_dashboard(plain, &public, month, code, today, currency)?
            }
            Read::AccountPage(revision, offset) => {
                if public["revision"] != revision {
                    return Err(Stale);
                }
                super::account_page::project(plain, revision, offset).unwrap_or(Value::Null)
            }
            Read::ReportPage(p, today, offset) => {
                if p["revision"] != public["revision"] {
                    return Err(Stale);
                }
                super::report_page::from_plain(
                    plain,
                    p["revision"].as_i64().ok_or(Rejected)?,
                    p["month"].as_str().ok_or(Rejected)?,
                    p["currency"].as_str().ok_or(Rejected)?,
                    today,
                    p["topic"].as_str().ok_or(Rejected)?,
                    offset,
                )
                .unwrap_or(Value::Null)
            }
            Read::ReviewTransactions(revision, filter, offset) => {
                if public["revision"] != revision {
                    return Err(Stale);
                }
                super::transactions::review_local(plain, revision, filter, offset)?
                    .unwrap_or(Value::Null)
            }
            Read::MonthlyTransactions(params, offset) => {
                if public["revision"] != params["revision"] {
                    return Err(Stale);
                }
                self.select_monthly(params, plain, offset)?
            }
            Read::BudgetPage(params, today, digits) => {
                if public["revision"] != params["revision"] {
                    return Err(Stale);
                }
                super::budget_inventory::project(plain, params, today, digits)
                    .unwrap_or(Value::Null)
            }
            Read::Inventory(clear) => match super::source_inventory::project(plain, clear) {
                Some(mut inventory) => {
                    inventory["revision"] = public["revision"].clone();
                    inventory
                }
                None => Value::Null,
            },
            Read::Insights {
                params,
                today,
                digits,
                desktop,
            } => {
                if params["revision"] != public["revision"] {
                    return Err(Stale);
                }
                let mut summary = if desktop {
                    super::summary::desktop_report(plain, params, today, digits)
                } else {
                    super::summary::project_plain(plain, params, today, digits)
                }.map_err(|_| Rejected)?;
                if params["operation"] == "budgetReview" && !summary.is_null() {
                    match super::direct::prior_budget(plain, params) {
                        Some(previous) => summary["budgetMinor"] = previous,
                        None => return Ok(Value::Null),
                    }
                }
                summary
            }
        };
        self.revalidate().map_err(|_| Rejected)?;
        if expected.is_none() && !result.is_null() {
            self.cold_state = Some(ColdState {
                cipher,
                semantic,
                public: public.clone(),
            });
        }
        Ok(result)
    }

    pub(crate) fn take_cold_basis(
        &mut self,
        expected: Option<[u8; 32]>,
    ) -> Result<(), FinancePublicationError> {
        if self.cold_state.is_none() {
            return Err(Stale);
        }
        self.cold_state(Some(expected))?;
        self.cold_state = None;
        Ok(())
    }
}
