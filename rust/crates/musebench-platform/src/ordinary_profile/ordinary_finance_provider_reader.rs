use super::*;
use crate::protection::{open_ordinary_record, SecretProtector, SecretPurpose};
use musebench_core::finance::ordinary_amount::OrdinaryCurrency;
use serde_json::{json, Value};
use FinancePublicationError::{Rejected, Stale};

/// Retain hashes only. The vault and its transient public projection are
/// released after every request, before returning a bounded view to the UI.
pub(super) struct Basis {
    pub(super) cipher: [u8; 32],
    pub(super) semantic: [u8; 32],
    pub(super) read_only: bool,
}

pub(super) enum Read<'a> {
    Dashboard(&'a str, &'a str, &'a str, OrdinaryCurrency),
    Accounts(i64, usize),
    Budgets(&'a Value, &'a str, OrdinaryCurrency),
    Transactions(&'a Value, usize),
    ReviewTransactions(i64, &'a Value, usize),
    Report(&'a Value, &'a str),
    Page(&'a Value, &'a str, usize),
}

impl OrdinaryFinanceOwner {
    pub(super) fn read_provider(
        &mut self,
        basis: &mut Option<Basis>,
        read: Read<'_>,
    ) -> Result<Option<Value>, FinancePublicationError> {
        if !SecretProtector::windows().available(SecretPurpose::Finance) {
            return Err(Rejected);
        }
        let mut ciphertext = self.current_ciphertext()?.ok_or(Stale)?;
        let cipher = <[u8; 32]>::from(Sha256::digest(&*ciphertext));
        let plain =
            open_ordinary_record(&mut ciphertext, SecretPurpose::Finance).map_err(|_| Rejected)?;
        let semantic = match basis.as_ref().filter(|prior| prior.cipher == cipher) {
            Some(prior) => prior.semantic,
            None => {
                let raw = serde_json::from_slice(plain).map_err(|_| Rejected)?;
                let mut hash = Sha256::new();
                super::cold::semantic_value(raw, &mut hash, 0)?;
                let current = hash.finalize().into();
                if basis
                    .as_ref()
                    .is_some_and(|prior| prior.semantic != current)
                {
                    return Err(Stale);
                }
                current
            }
        };
        let (saved, read_only) = match super::saved_provider::project(plain) {
            Ok(saved) => (saved, false),
            Err(_) => match super::saved_provider::project_for_display(plain) {
                Ok(saved) => (saved, true),
                Err(_) => return Ok(None),
            },
        };
        if basis.as_ref().is_some_and(|prior| prior.read_only != read_only) {
            return Err(Stale);
        }
        let revision = saved.revision();
        let check = |value: &Value| {
            if value.as_i64() == Some(revision) {
                Ok(())
            } else {
                Err(Stale)
            }
        };
        let ledger = saved.calculation_ledger();
        let result = match read {
            Read::Dashboard(month, code, today, currency) => {
                let p = json!({"operation":"overview","revision":revision,"month":month,"currency":code});
                let mut summary =
                    super::summary::saved_public_report(ledger, &p, today, currency.digits, true)
                        .map_err(|_| Rejected)?;
                let mut state = saved.state();
                super::direct::dashboard_cues(
                    &mut state,
                    &summary,
                    ledger["budgets"].as_object().ok_or(Rejected)?.keys().map(|key| key.as_bytes()),
                );
                state["savedProvider"] = json!(!read_only);
                if read_only {
                    state["readOnly"] = json!(true);
                    // Only the display projection can admit records rejected by
                    // the strict provider reader. Writes still require it.
                    state["readOnlyReason"] = json!("legacyProviderProjection");
                }
                state["banks"] = saved.banks().ok_or(Rejected)?;
                let has_local=ledger["items"].as_array().ok_or(Rejected)?.iter().any(|i|i["source"]=="csv")||ledger["budgets"].as_object().is_some_and(|b|!b.is_empty());
                let has_banks=state["banks"].as_array().is_some_and(|b|!b.is_empty());
                state["hasLocalTransferData"]=json!(has_local);state["hasSavedBankStatements"]=json!(has_banks);
                // A review can be requested for historical sources. It reads
                // and validates the original fields independently before offering a copy.
                state["hasTransferData"]=json!(has_local||has_banks);
                state["settingsEditable"] = json!(!read_only && saved.can_configure());
                state["clearEligible"] = json!(
                    !read_only && saved.can_configure()
                        && super::provider_settings::clear_inventory(plain, revision).is_ok()
                );
                state["currencies"] = super::summary::dashboard_codes(ledger, &mut summary);
                let cards = summary.as_object_mut().and_then(|s| s.remove("spendingCards"));
                let overview = if summary.is_null() {
                    None
                } else {
                    super::direct::display_report(&p, summary, currency)?
                };
                Some(json!({"state":state,"overview":overview,"spendingCards":cards}))
            }
            Read::Accounts(expected, offset) => {
                if expected != revision {
                    return Err(Stale);
                }
                saved.account_page(offset)
            }
            Read::ReviewTransactions(expected, filter, offset) => {
                if revision != expected {
                    return Err(Stale);
                }
                let mut page = super::transactions::review_saved(&saved, filter, offset)?;
                if read_only {
                    if let Some(detail) = page.as_mut().and_then(|p| p["detail"].as_object_mut()) {
                        detail.remove("importedAccount");
                    }
                }
                page
            }
            Read::Transactions(p, offset) => {
                check(&p["revision"])?;
                let page = self.select_saved_monthly(&saved, p, offset)?;
                (!page.is_null()).then_some(page)
            }
            Read::Budgets(p, today, currency) => {
                check(&p["revision"])?;
                super::budget_inventory::from_normalized(ledger, p, today, currency.digits)
            }
            Read::Report(p, today) => {
                check(&p["revision"])?;
                if read_only && p["operation"] == "budgetReview" {
                    return Err(Rejected);
                }
                let currency = p["currency"]
                    .as_str()
                    .and_then(OrdinaryCurrency::for_code)
                    .ok_or(Rejected)?;
                let mut summary =
                    super::summary::saved_public_report(ledger, p, today, currency.digits, false)
                        .map_err(|_| Rejected)?;
                if p["operation"] == "budgetReview" && !summary.is_null() {
                    let key = format!(
                        "{}:{}",
                        p["currency"].as_str().ok_or(Rejected)?,
                        p["category"].as_str().ok_or(Rejected)?
                    );
                    summary["budgetMinor"] =
                        ledger["budgets"].get(key).cloned().unwrap_or(Value::Null);
                }
                if summary.is_null() {
                    None
                } else {
                    super::direct::display_report(p, summary, currency)?
                }
            }
            Read::Page(p, today, offset) => {
                check(&p["revision"])?;
                super::report_page::from_normalized(
                    ledger,
                    revision,
                    p["month"].as_str().ok_or(Rejected)?,
                    p["currency"].as_str().ok_or(Rejected)?,
                    today,
                    p["topic"].as_str().ok_or(Rejected)?,
                    offset,
                )
            }
        };
        self.revalidate().map_err(|_| Rejected)?;
        *basis = Some(Basis { cipher, semantic, read_only });
        Ok(result)
    }
}
