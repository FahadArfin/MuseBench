use super::*;
use crate::protection::{SecretPurpose, open_ordinary_record};
use FinancePublicationError::{Rejected, Stale, Unknown};
use serde_json::{Value, json};

const SELECTION: &str = "all-local-csv-finance";
const COUNTS: [&str; 4] = [
    "sourceCount",
    "accountCount",
    "transactionCount",
    "budgetCount",
];
#[derive(Default)]
pub(super) struct Reviews {
    pub(super) sources: Option<Value>,
    clear: Option<Value>,
}
impl Reviews {
    pub(super) fn clear_selection(&mut self) {
        self.clear = None;
    }
    pub(super) fn has_sources(&self) -> bool {
        self.sources.is_some()
    }
}
fn exact(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|v| v.len() == keys.len() && keys.iter().all(|k| v.contains_key(*k)))
}
fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit() && !c.is_ascii_uppercase()
            }
        })
}
impl OrdinaryFinanceOwner {
    // Bind future reads to the exact newly published ciphertext. If the file
    // cannot be confirmed after rename, fence all later writes on this owner.
    pub(super) fn confirm_direct_publication<T>(
        &mut self,
        receipt: &Value,
        check: impl FnOnce(&[u8], &Value) -> Option<T>,
    ) -> Result<T, FinancePublicationError> {
        let verified = (|| {
            self.cold_state = None;
            let current = self.cold_state(None).ok()?;
            let digest = self.cold_state.as_ref()?.cipher?;
            let mut bytes = self.ciphertext(Some(digest)).ok()??;
            if current["revision"] != receipt["revision"]
                || format!("{:x}", Sha256::digest(&*bytes)) != receipt["sha256"].as_str()?
            {
                return None;
            }
            let plain = open_ordinary_record(&mut bytes, SecretPurpose::Finance).ok()?;
            let confirmed = check(plain, &current)?;
            self.revalidate().ok()?;
            Some(confirmed)
        })();
        verified.ok_or_else(|| {
            self.fence_unknown();
            Unknown
        })
    }
    pub(super) fn direct_sources(
        &mut self,
        p: &Value,
    ) -> Result<Option<Value>, FinancePublicationError> {
        self.sources_with_basis(p, None)
    }

    pub(super) fn sources_with_basis(
        &mut self,
        p: &Value,
        basis: Option<&mut super::provider_reader::Basis>,
    ) -> Result<Option<Value>, FinancePublicationError> {
        let op = p["operation"].as_str().ok_or(Rejected)?;
        let expected: &[&str] = match op {
            "sources" => &["operation"],
            "clearReview" => &["operation", "revision"],
            "clearCancel" => &["operation", "revision", "reviewId"],
            "clearLocal" => &[
                "operation",
                "revision",
                "reviewId",
                "selection",
                "sourceCount",
                "accountCount",
                "transactionCount",
                "budgetCount",
            ],
            "removeSource" => &[
                "operation",
                "revision",
                "itemId",
                "accountCount",
                "transactionCount",
            ],
            _ => return Ok(None),
        };
        let reviewed_clear = self.reviews.clear.take();
        if !exact(p, expected) {
            return Err(Rejected);
        }
        let revision = if op == "sources" {
            None
        } else {
            Some(
                p["revision"]
                    .as_u64()
                    .filter(|n| *n < 9_007_199_254_740_991)
                    .ok_or(Rejected)?,
            )
        };
        if matches!(op, "clearLocal" | "clearCancel")
            && !p["reviewId"].as_str().is_some_and(valid_id)
        {
            return Err(Rejected);
        }
        if op == "removeSource"
            && (!p["itemId"].as_str().is_some_and(|v| {
                !v.is_empty()
                    && v.encode_utf16().count() <= 250
                    && !v.bytes().any(|v| v.is_ascii_control())
            }) || p["accountCount"].as_u64().is_none_or(|v| v > 100)
                || p["transactionCount"].as_u64().is_none_or(|v| v > 25000))
        {
            return Err(Rejected);
        }
        if matches!(op, "sources" | "removeSource") {
            if let Some(basis) = basis {
                return self.provider_sources(basis, p);
            }
        }
        if op == "clearCancel" {
            let state = match basis {
                Some(basis) => {
                    let (plain, _) = self.read_admitted(basis)?;
                    let saved = super::saved_provider::project(&plain).map_err(|_| Rejected)?;
                    json!({"revision":saved.revision()})
                }
                None => self.cold_state(None)?,
            };
            let review = reviewed_clear.ok_or(Stale)?;
            if state["revision"] != p["revision"]
                || review["reviewId"] != p["reviewId"]
                || review["revision"] != p["revision"]
            {
                return Err(Stale);
            }
            return Ok(Some(
                json!({"reviewId":p["reviewId"],"revision":p["revision"],"cancelled":true}),
            ));
        }
        let clear = matches!(op, "clearReview" | "clearLocal");
        let ledger = if let Some(basis) = basis.as_deref() {
            let (plain, _) = self.read_admitted(basis)?;
            let revision = p["revision"].as_i64().ok_or(Rejected)?;
            let mut ledger = super::provider_settings::clear_inventory(&plain, revision)?;
            ledger["revision"] = p["revision"].clone();
            ledger
        } else {
            self.source_inventory(clear)?
        };
        if ledger.is_null() {
            return if matches!(op, "sources" | "clearReview") {
                Ok(None)
            } else {
                Err(Stale)
            };
        }
        if revision.is_some() && p["revision"] != ledger["revision"] {
            return Err(Stale);
        }
        let counts = &ledger["counts"];
        if matches!(op, "sources" | "clearReview") {
            // Recheck the full ledger immediately before issuing a review. The
            // mutation independently repeats the same check before rename.
            match basis.as_deref() {
                Some(basis) => { self.read_admitted(basis)?; }
                None => { self.cold_state(None)?; }
            }
        }
        if op == "sources" {
            let listing = json!({"revision":ledger["revision"],"sources":ledger["sources"]});
            self.reviews.sources = Some(listing.clone());
            return Ok(Some(listing));
        }
        if op == "clearReview" {
            let mut review = counts.clone();
            review["reviewId"] = json!(budget::uuid()?);
            review["selection"] = json!(SELECTION);
            review["revision"] = p["revision"].clone();
            self.reviews.clear = Some(review.clone());
            return Ok(Some(review));
        }
        let digest = self.cold_state.as_ref().and_then(|v| v.cipher);
        let selected = if op == "removeSource" {
            let reviewed = self.reviews.sources.as_ref().ok_or(Stale)?;
            let selected = ledger["sources"]
                .as_array()
                .ok_or(Stale)?
                .iter()
                .find(|row| row["id"] == p["itemId"])
                .ok_or(Stale)?;
            if reviewed["revision"] != p["revision"]
                || !reviewed["sources"]
                    .as_array()
                    .is_some_and(|rows| rows.contains(selected))
                || p["accountCount"] != selected["accountCount"]
                || p["transactionCount"] != selected["transactionCount"]
            {
                return Err(Stale);
            }
            Some(selected.clone())
        } else {
            let reviewed = reviewed_clear.ok_or(Stale)?;
            if p["reviewId"] != reviewed["reviewId"]
                || p["selection"] != SELECTION
                || reviewed["revision"] != p["revision"]
                || COUNTS
                    .into_iter()
                    .any(|k| counts[k] != p[k] || reviewed[k] != p[k])
            {
                return Err(Stale);
            }
            None
        };
        self.reviews = Default::default();
        self.forget_import();
        self.pages.clear();
        if let Some(basis) = basis {
            return self.clear_provider(basis, p).map(Some);
        }
        if self.cold_state.is_none() { return Err(Stale); }
        let receipt = self.remove_local(p, digest)?;
        self.confirm_direct_publication(&receipt,|plain,_|{
            let actual=super::source_inventory::project(Some(plain),clear)?;
            if ["sourceCount","accountCount","transactionCount"].into_iter().any(|k|actual["counts"][k]!=receipt[k]){return None;}
            if let Some(selected)=selected{
                let mut expected=ledger["sources"].as_array()?.clone();
                expected.retain(|row|row["id"]!=selected["id"]);
                if json!(expected)!=actual["sources"]{return None;}
                Some(json!({"revision":receipt["revision"],"removed":selected,"sourceCount":receipt["sourceCount"],"accountCount":receipt["accountCount"],"transactionCount":receipt["transactionCount"]}))
            }else{
                if actual["client"]==ledger["client"] || !actual["client"].as_str().is_some_and(valid_id) || COUNTS.into_iter().any(|k|actual["counts"][k]!=0){return None;}
                Some(json!({"revision":receipt["revision"],"selection":SELECTION,"reviewId":p["reviewId"],"cleared":counts,"sourceCount":0,"accountCount":0,"transactionCount":0,"budgetCount":0}))
            }
        }).map(Some)
    }
}
