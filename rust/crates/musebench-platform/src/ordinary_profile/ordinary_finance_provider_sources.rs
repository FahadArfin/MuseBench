use super::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use FinancePublicationError::{Rejected, Stale};

fn csv_listing(saved: &super::saved_provider::SavedProvider) -> Option<Value> {
    let ledger = saved.calculation_ledger();
    let accounts = ledger["accounts"].as_array()?;
    let records = saved.transactions();
    let mut sources = Vec::new();
    for item in ledger["items"]
        .as_array()?
        .iter()
        .filter(|item| item["source"] == "csv")
    {
        let id = &item["id"];
        let associated: Vec<_> = accounts.iter().filter(|a| a["itemId"] == *id).collect();
        let currencies: BTreeSet<_> = associated
            .iter()
            .filter_map(|a| a["currency"].as_str())
            .collect();
        let count = records.iter().filter(|r| r["itemId"] == *id).count();
        sources.push(json!({"id":id,"institution":item["institution"],"currencies":currencies,"accountCount":associated.len(),"transactionCount":count}));
    }
    Some(json!({"revision":saved.revision(),"sources":sources}))
}

impl OrdinaryFinanceOwner {
    pub(super) fn provider_sources(
        &mut self,
        basis: &mut super::provider_reader::Basis,
        p: &Value,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let op = p["operation"].as_str().ok_or(Rejected)?;
        if !matches!(op, "sources" | "removeSource") {
            return Err(Rejected);
        }
        let (plain, cipher) = self.read_admitted(basis)?;
        let saved = super::saved_provider::project(&plain).map_err(|_| Rejected)?;
        let listing = csv_listing(&saved).ok_or(Rejected)?;
        if op == "sources" {
            if p != &json!({"operation":"sources"}) {
                return Err(Rejected);
            }
            self.reviews.sources = Some(listing.clone());
            return Ok(Some(listing));
        }
        if saved.link_pending() {
            self.reviews.sources = None;
            return Err(Rejected);
        }
        if self.reviews.sources.take().as_ref() != Some(&listing)
            || listing["revision"] != p["revision"]
        {
            return Err(Stale);
        }
        let selected = listing["sources"]
            .as_array()
            .ok_or(Rejected)?
            .iter()
            .find(|r| r["id"] == p["itemId"])
            .ok_or(Rejected)?;
        if selected["accountCount"] != p["accountCount"]
            || selected["transactionCount"] != p["transactionCount"]
        {
            return Err(Stale);
        }
        let removed = selected.clone();
        let (next, receipt) = super::remove::postimage(&plain, p, Some(&saved))?;
        let expected_revision = saved.revision().checked_add(1).ok_or(Rejected)?;
        self.forget_import();
        self.pages.clear();
        self.publish_provider_edit(basis, cipher, next, expected_revision)?;
        Ok(Some(
            json!({"revision":receipt["revision"],"removed":removed,"sourceCount":receipt["sourceCount"],"accountCount":receipt["accountCount"],"transactionCount":receipt["transactionCount"]}),
        ))
    }
}
