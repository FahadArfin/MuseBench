use super::budget::{field, Members};
use super::*;
use serde_json::{json, value::RawValue, Value};
use std::collections::BTreeSet;
use zeroize::Zeroizing;
use FinancePublicationError::{Rejected, Stale, Unknown};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ExportScope {
    Local,
    SavedBanks,
    PreviousArchive,
}

#[derive(Clone, PartialEq, Eq)]
pub struct FinanceTransferReview {
    nonce: String,
    revision: i64,
    scope: ExportScope,
    ledger: [u8; 32],
    archive: Option<[u8; 32]>,
    summary: String,
}
impl FinanceTransferReview {
    pub fn summary(&self) -> &str {
        &self.summary
    }
    pub(super) fn check_source(
        &self,
        owner: &OrdinaryFinanceOwner,
        provider: Option<[u8; 32]>,
        archive: Option<[u8; 32]>,
    ) -> Result<(), FinancePublicationError> {
        // The original exporter compares the ciphertext digest held by the
        // open reader even when a replacement has the same revision number.
        let expected = provider
            .map(Some)
            .or_else(|| owner.cold_state.as_ref().map(|b| b.cipher));
        if expected.is_some_and(|digest| digest != Some(self.ledger))
            || self.archive.zip(archive).is_some_and(|(a, b)| a != b)
        {
            return Err(Stale);
        }
        Ok(())
    }
}
struct Projection {
    ledger: Value,
    statements: Option<Value>,
    counts: Value,
    archive_counts: Option<Value>,
    source_hash: [u8; 32],
    archive_hash: Option<[u8; 32]>,
}
fn fail<T>(_: T) -> FinancePublicationError {
    Rejected
}
fn rows<'a>(
    src: &Members<'a>,
    name: &str,
    limit: usize,
) -> Result<Vec<&'a RawValue>, FinancePublicationError> {
    super::saved_provider::bounded_rows(field(src, name)?.get(), limit).ok_or(Rejected)
}
fn value<T: serde::de::DeserializeOwned>(
    row: &Members<'_>,
    key: &str,
) -> Result<T, FinancePublicationError> {
    serde_json::from_str(field(row, key)?.get()).map_err(fail)
}
fn selected(
    row: &Members<'_>,
    fields: &[&str],
    exact: bool,
) -> Result<Value, FinancePublicationError> {
    if exact && !super::remove::exact_record(row, fields) {
        return Err(Rejected);
    }
    let mut out = serde_json::Map::new();
    for key in fields {
        let v = value::<Value>(row, key)?;
        // Match the original localFinanceSelection text requirements. The
        // archive permits blank labels, but CSV labels must be present.
        if v.is_array()
            || v.is_object()
            || (exact
                && matches!(*key, "institution" | "name" | "merchant" | "category")
                && v.as_str().is_none_or(str::is_empty))
        {
            return Err(Rejected);
        }
        out.insert((*key).into(), v);
    }
    Ok(Value::Object(out))
}
fn push(into: &mut Value, key: &str, row: Value) -> Result<(), FinancePublicationError> {
    into[key].as_array_mut().ok_or(Rejected)?.push(row);
    Ok(())
}

// Describe only fields already approved by the transfer's migration validators.
// Dates, pending counts and currencies help distinguish two similar exports
// without exposing merchant details or provider identifiers in the receipt.
fn coverage(data: &Value) -> Result<String, FinancePublicationError> {
    let rows = data["transactions"].as_array().ok_or(Rejected)?;
    if rows.is_empty() {
        return Ok(String::new());
    }
    let mut first = rows[0]["date"].as_str().ok_or(Rejected)?;
    let mut last = first;
    let mut pending = 0usize;
    let mut codes = BTreeSet::new();
    for row in rows {
        let day = row["date"].as_str().ok_or(Rejected)?;
        first = first.min(day);
        last = last.max(day);
        pending += usize::from(row["pending"].as_bool().ok_or(Rejected)?);
        codes.insert(row["currency"].as_str().ok_or(Rejected)?);
    }
    let codes = if codes.len() <= 5 {
        codes.into_iter().collect::<Vec<_>>().join(", ")
    } else {
        format!("{} currencies", codes.len())
    };
    let dates = if first == last {
        first.to_owned()
    } else {
        format!("{first} through {last}")
    };
    Ok(format!(" {dates} · {codes} · {pending} pending."))
}
impl OrdinaryFinanceOwner {
    fn transfer_projection(
        &self,
        revision: i64,
        scope: ExportScope,
        client: &str,
    ) -> Result<Projection, FinancePublicationError> {
        let mut cipher = self.current_ciphertext()?.ok_or(Rejected)?;
        let source_hash = Sha256::digest(&*cipher).into();
        let plain = crate::protection::open_ordinary_record(
            &mut cipher,
            crate::protection::SecretPurpose::Finance,
        )
        .map_err(fail)?;
        let top: Members = serde_json::from_slice(plain).map_err(fail)?;
        if super::saved_provider::integer(field(&top, "revision")?) != Some(revision) {
            return Err(Stale);
        }
        if revision < 0 || super::saved_provider::integer(field(&top, "version")?) != Some(1) {
            return Err(Rejected);
        }
        let mut ledger = json!({"version":1,"revision":revision,"clientUserId":client,"config":null,"link":null,"budgets":value::<Value>(&top,"budgets")?,"items":[],"accounts":[],"transactions":[]});
        let mut statements = json!({"format":"musebench-disconnected-statements-v1","items":[],"accounts":[],"transactions":[]});
        let mut local = BTreeSet::new();
        let mut banks = BTreeSet::new();
        for raw in rows(&top, "items", 16)? {
            let row: Members = serde_json::from_str(raw.get()).map_err(fail)?;
            let id = value::<String>(&row, "id")?;
            match value::<String>(&row, "source")?.as_str() {
                "csv" if local.insert(id.clone()) && !banks.contains(&id) => push(
                    &mut ledger,
                    "items",
                    selected(&row, super::remove::ITEMS, true)?,
                )?,
                "plaid" if banks.insert(id.clone()) && !local.contains(&id) => {
                    if scope == ExportScope::SavedBanks {
                        push(
                            &mut statements,
                            "items",
                            selected(&row, &["id", "institution", "lastSync"], false)?,
                        )?;
                    }
                }
                _ => return Err(Rejected),
            }
        }
        for (name, fields, limit) in [
            ("accounts", super::remove::ACCOUNTS, 100),
            ("transactions", super::remove::TRANSACTIONS, 25000),
        ] {
            for raw in rows(&top, name, limit)? {
                let row: Members = serde_json::from_str(raw.get()).map_err(fail)?;
                let owner = value::<String>(&row, "itemId")?;
                if local.contains(&owner) {
                    push(&mut ledger, name, selected(&row, fields, true)?)?;
                } else if !banks.contains(&owner) {
                    return Err(Rejected);
                } else if scope == ExportScope::SavedBanks {
                    push(&mut statements, name, selected(&row, fields, false)?)?;
                }
            }
        }
        let counts =
            Self::migration_counts(&serde_json::to_vec(&ledger).map_err(fail)?).ok_or(Rejected)?;
        let mut archive_hash = None;
        let statements = match scope {
            ExportScope::Local => {
                if counts["sourceCount"] == 0 && counts["budgetCount"] == 0 {
                    return Err(Rejected);
                }
                None
            }
            ExportScope::SavedBanks => Some(statements),
            ExportScope::PreviousArchive => {
                let mut archive = self
                    .read_ciphertext_leaf("disconnected-statements.mbfe")?
                    .ok_or(Rejected)?;
                archive_hash = Some(Sha256::digest(&*archive).into());
                let plain = crate::protection::open_ordinary_record(
                    &mut archive,
                    crate::protection::SecretPurpose::Finance,
                )
                .map_err(fail)?;
                if Self::migration_statement_counts(plain).is_none() {
                    return Err(Rejected);
                }
                Some(serde_json::from_slice(plain).map_err(fail)?)
            }
        };
        let archive_counts = statements
            .as_ref()
            .map(|s| {
                Self::migration_statement_counts(&serde_json::to_vec(s).map_err(fail)?)
                    .ok_or(Rejected)
            })
            .transpose()?;
        self.revalidate().map_err(fail)?;
        Ok(Projection {
            ledger,
            statements,
            counts,
            archive_counts,
            source_hash,
            archive_hash,
        })
    }
    pub(super) fn review_transfer_source(
        &self,
        revision: i64,
        scope: ExportScope,
    ) -> Result<FinanceTransferReview, FinancePublicationError> {
        let p = self.transfer_projection(revision, scope, &super::budget::uuid()?)?;
        let c = p.counts;
        let counted = |value: &Value, singular: &str| {
            let plural = if value.as_u64() == Some(1) { "" } else { "s" };
            format!("{value} {singular}{plural}")
        };
        let mut summary = format!(
            "Export {}, {} and {} for this Windows account.",
            counted(&c["accountCount"], "imported account"),
            counted(&c["transactionCount"], "CSV transaction"),
            counted(&c["budgetCount"], "budget")
        );
        summary.push_str(&coverage(&p.ledger)?);
        if let Some(a) = p.archive_counts {
            summary.push_str(&format!(
                " Include disconnected statements from {} with {} and {}. These include names, masked numbers and saved balances.",
                counted(&a["sourceCount"], "saved institution"),
                counted(&a["accountCount"], "account"),
                counted(&a["transactionCount"], "transaction")
            ));
            summary.push_str(&coverage(p.statements.as_ref().ok_or(Rejected)?)?);
        }
        summary.push_str(
            " This encrypted copy excludes credentials and bank connections. The destination requires a new sign-in for live bank access.",
        );
        Ok(FinanceTransferReview {
            nonce: super::budget::uuid()?,
            revision,
            scope,
            ledger: p.source_hash,
            archive: p.archive_hash,
            summary,
        })
    }
    pub(super) fn write_transfer(
        &self,
        review: &FinanceTransferReview,
        folder: &crate::windows_services::FinanceExportFolder,
        current: impl Fn() -> bool,
    ) -> Result<String, FinancePublicationError> {
        let check = || {
            if !current() {
                return Err(Stale);
            }
            let (parent, _) = folder.checked_parent().map_err(fail)?;
            let canonical = normalized_path(parent, 1).map_err(fail)?.to_lowercase();
            let source_root = self
                .roots
                .profile
                .chain
                .last()
                .facts
                .guid_path
                .to_lowercase();
            if Path::new(&canonical).starts_with(Path::new(&source_root)) {
                return Err(Rejected);
            }
            let _ = self.ciphertext(Some(review.ledger))?.ok_or(Stale)?;
            if let Some(expected) = review.archive {
                let now = self
                    .read_ciphertext_leaf("disconnected-statements.mbfe")?
                    .ok_or(Stale)?;
                if <[u8; 32]>::from(Sha256::digest(&*now)) != expected {
                    return Err(Stale);
                }
            }
            Ok(())
        };
        check()?;
        let p = self.transfer_projection(review.revision, review.scope, &super::budget::uuid()?)?;
        if p.source_hash != review.ledger || p.archive_hash != review.archive {
            return Err(Stale);
        }
        let (parent, path) = folder.checked_parent().map_err(fail)?;
        let id = super::budget::uuid()?.replace('-', "");
        let name = format!("MuseBench-Finance-{id}");
        let stage_path = path.join(&name).join("stages").join(&id);
        let record = match p.statements {
            Some(statements) => {
                json!({"format":"musebench-local-finance-transfer-v2","stageId":id,"ledger":p.ledger,"statements":statements})
            }
            None => {
                json!({"format":"musebench-local-finance-transfer-v1","stageId":id,"ledger":p.ledger})
            }
        };
        let mut plain = Zeroizing::new(serde_json::to_vec(&record).map_err(fail)?);
        let cipher = crate::protection::seal_ordinary_record(
            &mut plain,
            crate::protection::SecretPurpose::Finance,
        )
        .map_err(fail)?;
        if cipher.len() > 16 * 1024 * 1024 {
            return Err(Rejected);
        }
        let manifest =
            crate::storage::portable_finance_manifest(&id, &stage_path, &cipher).map_err(fail)?;
        let directory =
            |parent: &File, name: &str| open_relative(parent, name, true, false).map_err(fail);
        let write =
            |parent: &File, name: &str, bytes: &[u8]| -> Result<File, FinancePublicationError> {
                let mut file = open_relative(parent, name, true, true).map_err(fail)?;
                file.write_all(bytes)
                    .and_then(|_| file.sync_all())
                    .map_err(|_| Unknown)?;
                if file.metadata().map_err(|_| Unknown)?.len() != bytes.len() as u64
                    || (!bytes.is_empty()
                        && digest(&file, Some(bytes.len() as u64))?
                            != <[u8; 32]>::from(Sha256::digest(bytes)))
                {
                    return Err(Unknown);
                }
                Ok(file)
            };
        check()?;
        let root = directory(parent, &name)?;
        let stages = directory(&root, "stages")?;
        let stage = directory(&stages, &id)?;
        let data = directory(&stage, "data")?;
        let _file = write(&data, "finance-local.mbfe", &cipher)?;
        let _lock = write(&root, ".storage-owner.lock", &[])?;
        let _manifest = write(&stage, "snapshot-manifest.json", &manifest)?;
        check()?;
        let _published = write(
            &root,
            "migration-fixture.json",
            br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
        ).map_err(|_| Unknown)?;
        // Once the marker may exist, a revoked selection or changed source is
        // an uncertain publication, not a clean rejection or success.
        check().map_err(|_| Unknown)?;
        Ok(name)
    }
}

#[cfg(test)]
mod transfer_row_limit_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn transfer_rows_enforce_limit_and_json_shape() {
        let parse = |text: &str| -> bool {
            let top: Members<'_> = serde_json::from_str(text).unwrap();
            rows(&top, "rows", 2).is_ok()
        };
        assert!(parse(r#"{"rows":[]}"#));
        assert!(parse(r#"{"rows":[{},{}]}"#));
        assert!(!parse(r#"{"rows":[{},{},{}]}"#));
        assert!(!parse(r#"{"rows":{}}"#));
    }
}
