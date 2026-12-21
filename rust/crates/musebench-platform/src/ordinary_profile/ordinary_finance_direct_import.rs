use super::*;
use budget::{field, Members};
use musebench_core::finance::ordinary_amount::OrdinaryCurrency;
use serde_json::{json, value::RawValue, Value};
use FinancePublicationError::{Rejected, Stale};

fn columns(p: &Value) -> bool {
    let Some(v) = p.get("columns") else {
        return true;
    };
    let fields = ["date", "description", "amount", "category", "type"];
    v.as_object().is_some_and(|o| {
        o.len() == 5
            && fields.iter().enumerate().all(|(i, k)| {
                o.get(*k).and_then(Value::as_str).is_some_and(|s| {
                    s.encode_utf16().count() <= 200
                        && !s.bytes().any(|c| c.is_ascii_control())
                        && (i >= 3 || !s.trim_matches(js_space).is_empty())
                })
            })
    })
}
fn js_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{0085}' && c.is_whitespace())
}
fn shape(p: &Value, fields: &[&str]) -> bool {
    p.as_object().is_some_and(|v| {
        v.len() == fields.len() + usize::from(v.contains_key("columns")) + usize::from(v.contains_key("format"))
            && v.get("format").is_none_or(|value| matches!(value.as_str(), Some("standard" | "comma-decimal" | "grouped-period" | "grouped-comma")))
            && fields.iter().all(|k| v.contains_key(*k))
    }) && columns(p)
}
fn short_name(input: &str) -> String {
    String::from_utf16_lossy(
        &input
            .trim_matches(js_space)
            .encode_utf16()
            .take(180)
            .collect::<Vec<_>>(),
    )
}
// The imported rows are appended verbatim in JavaScript's original property
// order. Hash exact RawValue spans so historical unpaired UTF-16 tails survive.
fn appended_digest(rows: &[&RawValue]) -> String {
    let mut h = Sha256::new();
    h.update(b"[");
    for (i, r) in rows.iter().enumerate() {
        if i > 0 {
            h.update(b",");
        }
        h.update(r.get().as_bytes());
    }
    h.update(b"]");
    format!("{:x}", h.finalize())
}
const ARRAYS: [&str; 3] = ["items", "accounts", "transactions"];
fn rows<'a>(ledger: &Members<'a>) -> Option<[Vec<&'a RawValue>; 3]> {
    let read = |k: &str| serde_json::from_str::<Vec<&RawValue>>(field(ledger, k).ok()?.get()).ok();
    Some([read(ARRAYS[0])?, read(ARRAYS[1])?, read(ARRAYS[2])?])
}
fn hash_frame(h: &mut Sha256, bytes: &[u8]) {
    h.update((bytes.len() as u64).to_be_bytes());
    h.update(bytes);
}
// Include each original key and raw value, including unknown legacy metadata
// and unpaired UTF-16. Only the revision and reviewed suffixes may change.
fn preserved(ledger: &Members, rows: &[Vec<&RawValue>; 3], count: [usize; 3]) -> Option<[u8; 32]> {
    let mut h = Sha256::new();
    for (k, v) in ledger {
        if k.as_slice() == b"revision" || ARRAYS.iter().any(|name| k.as_slice() == name.as_bytes())
        {
            continue;
        }
        hash_frame(&mut h, k.as_slice());
        hash_frame(&mut h, v.get().as_bytes());
    }
    for (i, section) in rows.iter().enumerate() {
        hash_frame(&mut h, ARRAYS[i].as_bytes());
        h.update((count[i] as u64).to_be_bytes());
        for row in section.get(..count[i])? {
            hash_frame(&mut h, row.get().as_bytes());
        }
    }
    Some(h.finalize().into())
}
struct ImportBasis {
    count: [usize; 3],
    prior: [u8; 32],
    new_item: bool,
}
impl ImportBasis {
    fn capture(bytes: &[u8], item: &Value) -> Option<Self> {
        let ledger: Members = serde_json::from_slice(bytes).ok()?;
        let original = rows(&ledger)?;
        let count = original.each_ref().map(Vec::len);
        let mut new_item = true;
        for raw in &original[0] {
            let entry: Members = serde_json::from_str(raw.get()).ok()?;
            let id: String = serde_json::from_str(field(&entry, "id").ok()?.get()).ok()?;
            if id == item.as_str()? {
                new_item = false;
                break;
            }
        }
        Some(Self {
            count,
            prior: preserved(&ledger, &original, count)?,
            new_item,
        })
    }
    fn confirms(&self, bytes: &[u8], confirmation: &Value, added: usize, at: &str) -> Option<()> {
        let ledger: Members = serde_json::from_slice(bytes).ok()?;
        let after = rows(&ledger)?;
        let new = usize::from(self.new_item);
        if after.each_ref().map(Vec::len)
            != [
                self.count[0].checked_add(new)?,
                self.count[1].checked_add(new)?,
                self.count[2].checked_add(added)?,
            ]
            || preserved(&ledger, &after, self.count)? != self.prior
            || appended_digest(&after[2][self.count[2]..])
                != confirmation["additionsSha256"].as_str()?
        {
            return None;
        }
        if self.new_item {
            let item: Value = serde_json::from_str(after[0].last()?.get()).ok()?;
            let account: Value = serde_json::from_str(after[1].last()?.get()).ok()?;
            if item
                != json!({"id":confirmation["itemId"],"source":"csv","institution":confirmation["label"],"status":"imported","lastSync":at,"error":null})
                || account
                    != json!({"id":confirmation["accountId"],"itemId":confirmation["itemId"],"name":confirmation["label"],"mask":"","type":"imported","currency":confirmation["currency"],"balanceMinor":null,"balanceAt":null})
            {
                return None;
            }
        }
        Some(())
    }
    fn confirms_receipt(&self, bytes: &[u8], prepared: &Value, receipt: &Value, at: &str) -> Option<()> {
        let proof = &prepared["proof"];
        let added = usize::try_from(receipt["added"].as_u64()?).ok()?;
        if receipt["added"] != proof["added"] || receipt["duplicates"] != proof["duplicates"]
            || receipt["transactionCount"].as_u64()? != u64::try_from(self.count[2].checked_add(added)?).ok()?
            || receipt["revision"].as_u64()? != proof["revision"].as_u64()?.checked_add(1)?
        { return None; }
        self.confirms(bytes, &prepared["confirmation"], added, at)
    }
}
impl OrdinaryFinanceOwner {
    pub(crate) fn direct_csv(
        &mut self,
        p: &Value,
        file: Option<&str>,
        at: &str,
    ) -> Result<Option<Value>, FinancePublicationError> {
        self.csv_with_basis(p, file, at, None, false)
    }
    pub(super) fn csv_with_basis(
        &mut self,
        p: &Value,
        file: Option<&str>,
        at: &str,
        provider: Option<&mut super::provider_reader::Basis>,
        include_impact: bool,
    ) -> Result<Option<Value>, FinancePublicationError> {
        if self.unknown {
            return Err(FinancePublicationError::Unknown);
        }
        let op = p["operation"].as_str().ok_or(Rejected)?;
        if op == "commit" {
            self.reviews.clear_selection();
            return self.direct_import_commit(p, at,provider);
        }
        if !matches!(op, "preview" | "filePreview") {
            return Ok(None);
        }
        self.forget_import();
        if op == "preview" {
            self.reviews.clear_selection();
        }
        let name;
        let text = if op == "filePreview" {
            let raw = file.ok_or(Rejected)?;
            if !shape(
                p,
                &[
                    "operation",
                    "revision",
                    "accountName",
                    "bytes",
                    "currency",
                    "name",
                    "positive",
                    "sha256",
                ],
            ) || raw.is_empty()
                || raw.len() > 2 * 1024 * 1024
                || p["bytes"] != raw.len()
                || p["sha256"] != format!("{:x}", Sha256::digest(raw.as_bytes()))
            {
                return Err(Rejected);
            }
            name = p["name"].as_str().ok_or(Rejected)?;
            if name.is_empty()
                || name.len() > 240
                || !name.to_ascii_lowercase().ends_with(".csv")
                || name
                    .chars()
                    .any(|c| c.is_ascii_control() || r#"/\:*?"<>|"#.contains(c))
            {
                return Err(Rejected);
            }
            // Original TextDecoder suppresses the first BOM; the parser itself
            // then accepts a leading BOM too, including on pasted input.
            raw.strip_prefix('\u{feff}').unwrap_or(raw)
        } else {
            if !shape(
                p,
                &["operation", "text", "currency", "positive", "accountName"],
            ) {
                return Err(Rejected);
            }
            let text = p["text"]
                .as_str()
                .filter(|s| s.len() <= 65536)
                .ok_or(Rejected)?;
            name = "Pasted transactions.csv";
            text
        };
        let code = p["currency"]
            .as_str()
            .filter(|s| s.len() == 3 && s.bytes().all(|c| c.is_ascii_uppercase()))
            .ok_or(Rejected)?;
        if !p["accountName"]
            .as_str()
            .is_some_and(super::direct::category_ok)
            || !matches!(p["positive"].as_str(), Some("income" | "expense"))
        {
            return Err(Rejected);
        }
        let Some(currency) = OrdinaryCurrency::for_code(code) else {
            return Ok(None);
        };
        let mut impact = include_impact.then(super::csv_preview::ImportImpact::default);
        let (revision,prepared)=if let Some(basis)=provider.as_deref(){
            let (plain,_)=self.read_admitted(basis)?;
            let saved=super::saved_provider::project(&plain).map_err(|_|Rejected)?;
            let revision=u64::try_from(saved.revision()).map_err(|_|Rejected)?;
            if op=="filePreview" && p["revision"]!=revision{return Err(Stale);}
            let (item, account) = super::csv_import::csv_ids(p["accountName"].as_str().ok_or(Rejected)?, code)?;
            let basis = super::csv_import::provider_import_basis(&saved, &item, &account, code)?;
            (revision,self.prepare_known_import(text,p,revision,currency.digits,&basis,impact.as_mut())?)
        }else{
            let state=self.cold_state(None)?;
            if state.is_null(){return Ok(None);}
            let revision=state["revision"].as_u64().ok_or(Rejected)?;
            if op=="filePreview" && p["revision"]!=revision{return Err(Stale);}
            let digest=self.cold_state.as_ref().ok_or(Stale)?.cipher;
            (revision,self.preview_local_import(text,p,revision,digest,currency.digits,impact.as_mut())?)
        };
        let result = (|| {
            let proof = &prepared["proof"];
            let mut sample = prepared["sample"].as_array()?.clone();
            let negative = prepared["negativeZero"].as_array()?;
            for (i, row) in sample.iter_mut().enumerate() {
                row["formattedAmount"] = json!(currency.format(
                    row["amountMinor"].as_i64()?,
                    negative
                        .iter()
                        .any(|index| index.as_u64() == Some(i as u64)),
                    false
                )?);
            }
            let mut preview = json!({"id":proof["id"],"name":short_name(name),"rows":proof["rows"],"added":proof["added"],"duplicates":proof["duplicates"],"sample":sample});
            if let Some(impact) = impact.as_ref() {
                let summary = impact.display(code)?;
                if !impact.matches_counts(proof) || summary["totals"]["transactionCount"] != proof["added"] {
                    return None;
                }
                preview["impact"] = summary;
            }
            Some(json!({"revision":revision,"preview":preview}))
        })();
        let Some(result) = result else {
            self.forget_import();
            return Err(Rejected);
        };
        let current=match provider{
            Some(basis)=>self.read_admitted(basis).map(|_|()),
            None=>self.cold_state(None).map(|_|()),
        };
        if let Err(e) = current {
            self.forget_import();
            return Err(e);
        }
        self.import_review.as_mut().ok_or(Stale)?.impact = impact;
        // Keep this native-only choice outside the shared legacy handoff.
        // The payload is already parsed. A changed format requires fresh review.
        let mut prepared = prepared;
        prepared["csvFormat"] = p["format"].clone();
        self.direct_import = Some(prepared);
        Ok(Some(result))
    }
    fn reviewed_csv_impact(&mut self, id: &str, revision: i64) -> Result<(&super::csv_preview::ImportImpact, &str), FinancePublicationError> {
        if self.unknown { return Err(FinancePublicationError::Unknown); }
        self.expire_import();
        self.revalidate().map_err(|_| Stale)?;
        self.expire_import();
        let review = self.import_review.as_ref().ok_or(Stale)?;
        let prepared = self.direct_import.as_ref().ok_or(Stale)?;
        if review.scope["id"] != id || review.scope["revision"] != revision
            || prepared["proof"] != review.scope || review.payload.is_none()
        {
            return Err(Stale);
        }
        let code = prepared["confirmation"]["currency"].as_str().ok_or(Rejected)?;
        let impact = review.impact.as_ref().filter(|impact| impact.matches_counts(&review.scope)).ok_or(Stale)?;
        Ok((impact, code))
    }
    pub(super) fn reviewed_csv_months(&mut self, id: &str, revision: i64, offset: usize) -> Result<Value, FinancePublicationError> {
        let (impact, code) = self.reviewed_csv_impact(id, revision)?;
        let months = impact.month_page(code, offset).ok_or(Rejected)?;
        Ok(json!({"previewId":id,"revision":revision,"months":months}))
    }
    pub(super) fn reviewed_csv_rows(&mut self, id: &str, revision: i64, filter: &str, offset: usize) -> Result<Value, FinancePublicationError> {
        let (impact, code) = self.reviewed_csv_impact(id, revision)?;
        let rows = impact.row_page(code, filter, offset).ok_or(Rejected)?;
        Ok(json!({"previewId":id,"revision":revision,"rows":rows}))
    }
    pub(crate) fn direct_import_handoff(&mut self) -> Option<Value> {
        self.expire_import();
        let value = self.direct_import.as_ref()?;
        let elapsed = self.import_review.as_ref()?.created.elapsed().as_millis();
        let remaining = 600_000u128.checked_sub(elapsed)?;
        if remaining == 0 {
            return None;
        }
        Some(json!({"prepared":value,"remainingMs":remaining as u64}))
    }
    fn direct_import_commit(
        &mut self,
        p: &Value,
        at: &str,
        provider:Option<&mut super::provider_reader::Basis>,
    ) -> Result<Option<Value>, FinancePublicationError> {
        if !shape(p, &["operation", "revision", "previewId"]) {
            self.forget_import();
            return Err(Rejected);
        }
        self.expire_import();
        let prepared = self.direct_import.as_ref().ok_or(Rejected)?;
        let proof = &prepared["proof"];
        if p["columns"] != proof["columns"] || p["format"] != prepared["csvFormat"] {
            self.forget_import();
            return Err(Rejected);
        }
        if p["previewId"] != proof["id"] || p["revision"] != proof["revision"] {
            return Err(Rejected);
        }
        if let Some(basis)=provider{
            let (plain,cipher)=self.read_admitted(basis)?;
            let saved=super::saved_provider::project(&plain).map_err(|_|Rejected)?;
            if p["revision"]!=saved.revision(){return Err(Stale);}
            let prepared=self.direct_import.take().ok_or(Stale)?;
            let review=self.take_import_review(p)?;
            let payload=Self::checked_import_payload(&review,&[])?;
            let confirmed=ImportBasis::capture(&plain,&prepared["confirmation"]["itemId"]).ok_or(Rejected)?;
            let (next,receipt)=super::csv_import::import(&plain,payload,&review.scope,at,Some(&saved))?;
            let added=usize::try_from(receipt["added"].as_u64().ok_or(Rejected)?).map_err(|_|Rejected)?;
            let total=saved.transactions().len().checked_add(added).ok_or(Rejected)?;
            if receipt["added"]!=review.scope["added"]||receipt["duplicates"]!=review.scope["duplicates"]||receipt["transactionCount"]!=total{return Err(Stale);}
            confirmed.confirms(&next,&prepared["confirmation"],added,at).ok_or(Rejected)?;
            self.publish_provider_edit(basis,cipher,next,receipt["revision"].as_i64().ok_or(Rejected)?)?;
            self.pages.clear();
            self.reviews=Default::default();
            return Ok(Some(receipt));
        }
        let state = self.cold_state(None)?;
        if state["revision"] != p["revision"] {
            return Err(Stale);
        }
        let prior = usize::try_from(state["transactionCount"].as_u64().ok_or(Rejected)?).map_err(|_|Rejected)?;
        let digest = self.cold_state.as_ref().ok_or(Stale)?.cipher;
        let prepared = self.direct_import.take().ok_or(Rejected)?;
        let (receipt, basis) = self.commit_import_checked(p, digest, &[], at, |plain| {
            let basis =
                ImportBasis::capture(plain, &prepared["confirmation"]["itemId"]).ok_or(Rejected)?;
            if basis.count[2] != prior {
                return Err(Stale);
            }
            Ok(basis)
        }, |next, receipt, basis| {
            basis.confirms_receipt(next, &prepared, receipt, at).ok_or(Rejected)
        })?;
        let result=self.confirm_direct_publication(&receipt,|plain,current|{
            if receipt["transactionCount"] != current["transactionCount"] { return None; }
            basis.confirms_receipt(plain, &prepared, &receipt, at)?;
            Some(json!({"revision":receipt["revision"],"transactionCount":receipt["transactionCount"],"added":receipt["added"],"duplicates":receipt["duplicates"]}))
        })?;
        self.pages.clear();
        self.reviews = Default::default();
        Ok(Some(result))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn import_confirmation_rejects_count_overflow() {
        let basis = ImportBasis { count: [usize::MAX, 0, 0], prior: [0; 32], new_item: true };
        let bytes = br#"{"items":[],"accounts":[],"transactions":[]}"#;
        assert!(basis.confirms(bytes, &json!({}), 0, "").is_none());
    }

    #[test]
    fn csv_local_postimage_requires_exact_reviewed_addition_before_publication() {
        let before = json!({"revision":7,"items":[{"id":"item"}],"accounts":[{"id":"account"}],
            "transactions":[{"id":"old"}],"opaque":"preserve"});
        let before_bytes = serde_json::to_vec(&before).unwrap();
        let basis = ImportBasis::capture(&before_bytes, &json!("item")).unwrap();
        let mut after = before;
        after["revision"] = json!(8);
        after["transactions"].as_array_mut().unwrap().push(json!({"id":"new","amountMinor":125}));
        let after_bytes = serde_json::to_vec(&after).unwrap();
        let raw: Members = serde_json::from_slice(&after_bytes).unwrap();
        let sections = rows(&raw).unwrap();
        let digest = appended_digest(&sections[2][1..]);
        let mut prepared = json!({"proof":{"revision":7,"added":1,"duplicates":0},
            "confirmation":{"itemId":"item","additionsSha256":digest}});
        let receipt = json!({"revision":8,"added":1,"duplicates":0,"transactionCount":2});
        assert!(basis.confirms_receipt(&after_bytes, &prepared, &receipt, "2026-12-19T00:00:00.000Z").is_some());
        prepared["confirmation"]["additionsSha256"] = json!("wrong digest");
        assert!(basis.confirms_receipt(&after_bytes, &prepared, &receipt, "2026-12-19T00:00:00.000Z").is_none());
    }
}
