use super::budget::{Members, field, span, uuid};
use super::*;
use FinancePublicationError::{Rejected, Stale};
use serde_json::{Value, json, value::RawValue};
use zeroize::Zeroizing;

pub(super) const LEDGER: &[&str] = &[
    "version",
    "revision",
    "clientUserId",
    "config",
    "items",
    "accounts",
    "transactions",
    "budgets",
    "link",
];
pub(super) const ITEMS: &[&str] = &["id", "source", "institution", "status", "lastSync", "error"];
pub(super) const ACCOUNTS: &[&str] = &[
    "id",
    "itemId",
    "name",
    "mask",
    "type",
    "currency",
    "balanceMinor",
    "balanceAt",
];
pub(super) const TRANSACTIONS: &[&str] = &[
    "date",
    "merchant",
    "amountMinor",
    "category",
    "flow",
    "pending",
    "id",
    "itemId",
    "accountId",
    "currency",
];
pub(super) fn exact_record(record: &Members<'_>, fields: &[&str]) -> bool {
    record.len() == fields.len() && fields.iter().all(|name| field(record, name).is_ok())
}
pub(super) fn postimage(
    bytes: &[u8],
    p: &Value,
    provider:Option<&super::saved_provider::SavedProvider>,
) -> Result<(Zeroizing<Vec<u8>>, Value), FinancePublicationError> {
    let clear = p["operation"] == "clearLocal";
    let fields: &[&str] = if clear {
        &[
            "operation",
            "reviewId",
            "revision",
            "selection",
            "sourceCount",
            "accountCount",
            "transactionCount",
            "budgetCount",
        ]
    } else {
        &[
            "operation",
            "revision",
            "itemId",
            "accountCount",
            "transactionCount",
        ]
    };
    if !p
        .as_object()
        .is_some_and(|m| m.len() == fields.len() && fields.iter().all(|f| m.contains_key(*f)))
    {
        return Err(Rejected);
    }
    let selected = if clear {
        let review = p["reviewId"].as_str().ok_or(Rejected)?;
        if p["selection"] != "all-local-csv-finance"
            || review.len() != 36
            || !review.bytes().enumerate().all(|(i, c)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    c == b'-'
                } else {
                    c.is_ascii_hexdigit() && !c.is_ascii_uppercase()
                }
            })
        {
            return Err(Rejected);
        }
        None
    } else {
        let id = p["itemId"].as_str().ok_or(Rejected)?;
        if p["operation"] != "removeSource"
            || id.is_empty()
            || id.encode_utf16().count() > 250
            || id.bytes().any(|c| c < 32 || c == 127)
        {
            return Err(Rejected);
        }
        Some(id.as_bytes())
    };
    let revision = p["revision"]
        .as_u64()
        .filter(|r| *r < 9_007_199_254_740_991)
        .ok_or(Rejected)?;
    let record: Members = serde_json::from_slice(bytes).map_err(|_| Rejected)?;
    if serde_json::from_str::<f64>(field(&record, "version")?.get()).map_err(|_| Rejected)? != 1.0
        || provider.is_none() && (field(&record, "config")?.get() != "null" || field(&record, "link")?.get() != "null")
    {
        return Err(Rejected);
    }
    if let Some(saved)=provider{
        if clear || saved.revision()!=revision as i64{return Err(Rejected);}
        if !saved.calculation_ledger()["items"].as_array().ok_or(Rejected)?.iter().any(|row|row["id"]==p["itemId"]&&row["source"]=="csv"){return Err(Rejected);}
    }
    let raw_revision = field(&record, "revision")?;
    if serde_json::from_str::<f64>(raw_revision.get()).map_err(|_| Rejected)? != revision as f64 {
        return Err(Stale);
    }
    if clear {
        let budgets: Members =
            serde_json::from_str(field(&record, "budgets")?.get()).map_err(|_| Rejected)?;
        if !exact_record(&record, LEDGER) || budgets.len() > 100 {
            return Err(Rejected);
        }
        if p["budgetCount"].as_u64() != Some(budgets.len() as u64) {
            return Err(Stale);
        }
    }
    let mut edits = vec![(span(bytes, raw_revision), Zeroizing::new((revision + 1).to_string()))];
    let mut receipt = json!({"revision":revision+1});
    for (section, identity, count_name, limit, allowed) in [
        ("items", "id", "sourceCount", 16, ITEMS),
        ("accounts", "itemId", "accountCount", 100, ACCOUNTS),
        (
            "transactions",
            "itemId",
            "transactionCount",
            25000,
            TRANSACTIONS,
        ),
    ] {
        let array = field(&record, section)?;
        let rows: Vec<&RawValue> = serde_json::from_str(array.get()).map_err(|_| Rejected)?;
        if rows.len() > limit {
            return Err(Rejected);
        }
        let mut retained = Vec::new();
        for row in &rows {
            let member: Members = serde_json::from_str(row.get()).map_err(|_| Rejected)?;
            if clear && !exact_record(&member, allowed) {
                return Err(Rejected);
            }
            if provider.is_none() && (section == "items" || section == "accounts") {
                let (name, expected) = if section == "items" {
                    ("source", "csv")
                } else {
                    ("type", "imported")
                };
                if serde_json::from_str::<String>(field(&member, name)?.get())
                    .map_err(|_| Rejected)?
                    != expected
                {
                    return Err(Rejected);
                }
            }
            let id: serde_bytes::ByteBuf =
                serde_json::from_str(field(&member, identity)?.get()).map_err(|_| Rejected)?;
            if selected.is_some_and(|v| v != id.as_slice()) {
                retained.push(row.get());
            }
        }
        let removed = (rows.len() - retained.len()) as u64;
        let reviewed = if !clear && section == "items" {
            Some(1)
        } else {
            p[count_name].as_u64()
        };
        if reviewed != Some(removed) {
            return Err(Stale);
        }
        receipt[count_name] = json!(retained.len());
        if !clear && removed > 0 {
            let mut replacement=Zeroizing::new(String::from("["));
            for (i,row) in retained.iter().enumerate(){if i>0{replacement.push(',');}replacement.push_str(row);}
            replacement.push(']');
            edits.push((span(bytes, array),replacement));
        }
    }
    if clear {
        let post = json!({"version":1,"revision":revision+1,"clientUserId":uuid()?,"config":null,"items":[],"accounts":[],"transactions":[],"budgets":{},"link":null});
        return Ok((
            Zeroizing::new(serde_json::to_vec(&post).map_err(|_| Rejected)?),
            receipt,
        ));
    }
    edits.sort_by_key(|(span, _)| span.start);
    let mut next = Zeroizing::new(Vec::with_capacity(bytes.len()));
    let mut offset = 0;
    for (range, replacement) in edits {
        next.extend_from_slice(&bytes[offset..range.start]);
        next.extend_from_slice(replacement.as_bytes());
        offset = range.end;
    }
    next.extend_from_slice(&bytes[offset..]);
    Ok((next, receipt))
}

impl OrdinaryFinanceOwner {
    pub(crate) fn remove_local(
        &mut self,
        params: &Value,
        expected: Option<[u8; 32]>,
    ) -> Result<Value, FinancePublicationError> {
        if params["operation"] == "removeSource" && expected.is_none() {
            return Err(Stale);
        }
        let (mut receipt, digest) =
            self.publish_edit(expected, |bytes| postimage(bytes, params,None))?;
        receipt["sha256"] = json!(digest);
        Ok(receipt)
    }
}
