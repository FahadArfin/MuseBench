use super::budget::{field, local_rows, uuid, Members};
use super::*;
use crate::protection::{open_ordinary_record, SecretPurpose};
use base64::{engine::general_purpose::STANDARD, Engine};
use musebench_core::history_find::js_lowercase;
use serde::{de::Visitor, Deserialize};
use serde_json::{json, value::RawValue, Value};
use FinancePublicationError::{Rejected, Stale};

const LIMIT_ROWS: usize = 25_000;
const PAGE: usize = 25;
pub(super) mod activity {
    include!("ordinary_finance_activity.rs");
}
include!("ordinary_finance_transaction_review.rs");
const EMPTY: &[u8] = br#"{"version":1,"revision":0,"config":null,"link":null,"items":[],"accounts":[],"transactions":[]}"#;

#[derive(Default, Deserialize, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Filter {
    query: String,
    account_id: String,
    currency: String,
    flow: String,
    month: String,
}

impl Filter {
    fn validate(&self, monthly: bool) -> Result<(), FinancePublicationError> {
        let m = self.month.as_bytes();
        if (!monthly && self.query.encode_utf16().count() > 200)
            || self.account_id.encode_utf16().count() > if monthly { 501 } else { 250 }
            || !(self.currency.is_empty()
                || (self.currency.len() == 3
                    && self.currency.bytes().all(|b| b.is_ascii_uppercase())))
            || !matches!(
                self.flow.as_str(),
                "" | "expense" | "income" | "transfer" | "refund"
            )
            || !(m.is_empty()
                || (m.len() == 7
                    && m[4] == b'-'
                    && m[..4].iter().all(u8::is_ascii_digit)
                    && matches!(
                        &m[5..],
                        b"01"
                            | b"02"
                            | b"03"
                            | b"04"
                            | b"05"
                            | b"06"
                            | b"07"
                            | b"08"
                            | b"09"
                            | b"10"
                            | b"11"
                            | b"12"
                    )))
        {
            return Err(Rejected);
        }
        Ok(())
    }
}

pub(super) struct PageCursor {
    token: String,
    revision: u64,
    filter: Filter,
    offset: usize,
}

// Byte strings retain the original JS text, including lone UTF-16 surrogates
// introduced when an import truncates a description at its UTF-16 length cap.
#[derive(PartialEq)]
struct Text<const MAX: usize>(Vec<u8>);
impl<'de, const MAX: usize> Deserialize<'de> for Text<MAX> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct TextVisitor<const MAX: usize>;
        impl<const MAX: usize> Visitor<'_> for TextVisitor<MAX> {
            type Value = Text<MAX>;
            fn expecting(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                fmt.write_str("a JSON string")
            }
            fn visit_bytes<E: serde::de::Error>(self, bytes: &[u8]) -> Result<Text<MAX>, E> {
                // UTF-8 or a retained lone surrogate uses at most three bytes per UTF-16 unit.
                if bytes.len() > MAX * 3 { return Err(E::custom("Finance field exceeds its byte limit")); }
                Ok(Text(bytes.to_vec()))
            }
        }
        d.deserialize_bytes(TextVisitor::<MAX>)
    }
}
#[cfg(test)]
#[test]
fn finance_text_rejects_oversized_fields_before_copy() {
    assert!(serde_json::from_str::<Text<2>>(r#""abcdef""#).is_ok());
    assert!(serde_json::from_str::<Text<2>>(r#""abcdefg""#).is_err());
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    id: Text<501>,
    account_id: Text<501>,
    date: Text<10>,
    merchant: Text<400>,
    category: Text<80>,
    flow: Text<8>,
    currency: Text<3>,
}
impl Row {
    fn canonical_date(&self) -> bool {
        let date = &self.date.0;
        date.len() == 10
            && date.iter().enumerate().all(|(i, b)| {
                if matches!(i, 4 | 7) {
                    *b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
    }
    fn canonical_order(&self) -> bool {
        self.canonical_date()
            && self.id.0.strip_prefix(b"csv-").is_some_and(|s| {
                s.len() == 64
                    && s.iter()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
            })
    }
    fn matches(&self, f: &Filter, query: Option<&str>) -> bool {
        (f.currency.is_empty() || self.currency.0 == f.currency.as_bytes())
            && (f.month.is_empty() || self.date.0.starts_with(f.month.as_bytes()))
            && (f.account_id.is_empty() || self.account_id.0 == f.account_id.as_bytes())
            && (f.flow.is_empty() || self.flow.0 == f.flow.as_bytes())
            && query.is_none_or(|query| {
                let mut label =
                    Vec::with_capacity(self.merchant.0.len() + 1 + self.category.0.len());
                label.extend_from_slice(&self.merchant.0);
                label.push(b' ');
                label.extend_from_slice(&self.category.0);
                // An unpaired surrogate breaks Unicode case context and cannot
                // occur in a scalar-valued native query. Preserve that boundary.
                label
                    .utf8_chunks()
                    .any(|part| js_lowercase(part.valid()).contains(query))
            })
    }
}

// Bound the transient serialization before allocating its backing buffer.
fn serialize_saved_rows(rows: &[Value]) -> Result<zeroize::Zeroizing<Vec<u8>>, FinancePublicationError> {
    if rows.len() > LIMIT_ROWS { return Err(Rejected); }
    Ok(zeroize::Zeroizing::new(serde_json::to_vec(rows).map_err(|_| Rejected)?))
}

#[cfg(test)]
#[test]
fn saved_row_serialization_checks_limit_before_encoding() {
    let rows = vec![Value::Null; LIMIT_ROWS + 1];
    assert!(serialize_saved_rows(&rows).is_err());
    assert!(serialize_saved_rows(&rows[..LIMIT_ROWS]).is_ok());
}

fn ordering(encoded: &str, count: usize) -> Result<Vec<usize>, FinancePublicationError> {
    if encoded.len() != (count * 2).div_ceil(3) * 4 {
        return Err(Rejected);
    }
    let bytes = STANDARD.decode(encoded).map_err(|_| Rejected)?;
    if bytes.len() != count * 2 {
        return Err(Rejected);
    }
    let mut seen = vec![false; count];
    bytes
        .chunks_exact(2)
        .map(|b| {
            let slot = u16::from_le_bytes([b[0], b[1]]) as usize;
            if std::mem::replace(seen.get_mut(slot).ok_or(Rejected)?, true) {
                return Err(Rejected);
            }
            Ok(slot)
        })
        .collect()
}

fn request_scope(params: &Value, monthly: bool) -> Result<(u64, Filter), FinancePublicationError> {
    if params["operation"] != "transactions"
        || !params.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "operation" | "revision" | "cursor" | "filter"))
        })
    {
        return Err(Rejected);
    }
    let revision = params["revision"]
        .as_u64()
        .filter(|v| *v <= 9_007_199_254_740_991)
        .ok_or(Stale)?;
    let filter: Filter = match params.get("filter") {
        Some(value) => serde_json::from_value(value.clone()).map_err(|_| Rejected)?,
        None => Filter::default(),
    };
    filter.validate(monthly)?;
    Ok((revision, filter))
}
fn monthly_scope(params: &Value) -> Result<(u64, Filter), FinancePublicationError> {
    if !params.as_object().is_some_and(|o| {
        o.len() == 3
            && ["operation", "revision", "filter"]
                .iter()
                .all(|k| o.contains_key(*k))
    }) {
        return Err(Rejected);
    }
    let (revision, filter) = request_scope(params, true)?;
    if filter.month.is_empty() || filter.currency.is_empty() || !filter.flow.is_empty() {
        return Err(Rejected);
    }
    Ok((revision, filter))
}
pub(super) fn empty_monthly(params: &Value) -> Result<Value, FinancePublicationError> {
    let (revision, filter) = monthly_scope(params)?;
    if revision != 0 {
        return Err(Stale);
    }
    Ok(json!({"revision":revision,"filter":filter,"rows":[],"total":0,"nextOffset":null}))
}
pub(super) fn empty_activity(params: &Value) -> Result<Value, FinancePublicationError> {
    let (revision, filter) = request_scope(params, false)?;
    if revision != 0 || params.get("cursor").is_some() {
        return Err(Stale);
    }
    Ok(json!({"revision":0,"filter":filter,"rows":[],"total":0,"nextCursor":null}))
}
#[derive(Clone, Copy)]
enum Display<'a> {
    Indices,
    Paged,
    Native(&'a super::native_locale::Locale),
    Monthly(
        usize,
        musebench_core::finance::ordinary_amount::OrdinaryCurrency,
    ),
}
impl OrdinaryFinanceOwner {
    pub(crate) fn transaction_page(
        &mut self,
        params: &Value,
        expected: Option<[u8; 32]>,
        order: Option<&str>,
    ) -> Result<Value, FinancePublicationError> {
        let mut ciphertext = self.ciphertext(expected)?;
        let plain = match ciphertext.as_mut() {
            Some(b) => open_ordinary_record(b, SecretPurpose::Finance).map_err(|_| Rejected)?,
            None => EMPTY,
        };
        self.select_page(params, plain, order, Display::Indices)
    }
    pub(super) fn select_activity(
        &mut self,
        params: &Value,
        plain: Option<&[u8]>,
    ) -> Result<Value, FinancePublicationError> {
        self.select_page(params, plain.unwrap_or(EMPTY), None, Display::Paged)
    }
    pub(super) fn select_native_activity(
        &mut self,
        params: &Value,
        plain: Option<&[u8]>,
        locale: &super::native_locale::Locale,
    ) -> Result<Value, FinancePublicationError> {
        self.select_page(
            params,
            plain.unwrap_or(EMPTY),
            None,
            Display::Native(locale),
        )
    }
    pub(super) fn select_monthly(
        &mut self,
        params: &Value,
        plain: Option<&[u8]>,
        offset: usize,
    ) -> Result<Value, FinancePublicationError> {
        let (_, filter) = monthly_scope(params)?;
        let currency =
            musebench_core::finance::ordinary_amount::OrdinaryCurrency::for_code(&filter.currency)
                .ok_or(Rejected)?;
        self.select_page(
            params,
            plain.unwrap_or(EMPTY),
            None,
            Display::Monthly(offset, currency),
        )
    }
    fn select_page(
        &mut self,
        params: &Value,
        plain: &[u8],
        order: Option<&str>,
        display: Display<'_>,
    ) -> Result<Value, FinancePublicationError> {
        let (revision, filter) = if matches!(display, Display::Monthly(..)) {
            monthly_scope(params)?
        } else {
            request_scope(params, false)?
        };
        let ledger: Members<'_> = serde_json::from_slice(plain).map_err(|_| Rejected)?;
        if serde_json::from_str::<f64>(field(&ledger, "version")?.get()).map_err(|_| Rejected)?
            != 1.0
            || field(&ledger, "config")?.get() != "null"
            || field(&ledger, "link")?.get() != "null"
        {
            return Err(Rejected);
        }
        if serde_json::from_str::<f64>(field(&ledger, "revision")?.get()).map_err(|_| Rejected)?
            != revision as f64
        {
            return Err(Stale);
        }
        local_rows(field(&ledger, "items")?, "source", "csv", 16)?;
        local_rows(field(&ledger, "accounts")?, "type", "imported", 100)?;
        let raw = super::saved_provider::bounded_rows(
            field(&ledger, "transactions")?.get(), LIMIT_ROWS,
        ).ok_or(Rejected)?;
        self.select_rows(params, revision, filter, &raw, order, display)
    }

    // The caller has authenticated and validated this transient projection.
    // Only public transactions are serialized; the temporary buffer is wiped.
    pub(super) fn select_saved_monthly(
        &mut self,
        saved: &super::saved_provider::SavedProvider,
        params: &Value,
        offset: usize,
    ) -> Result<Value, FinancePublicationError> {
        let (revision, filter) = monthly_scope(params)?;
        if revision != saved.revision() as u64 {
            return Err(Stale);
        }
        let currency =
            musebench_core::finance::ordinary_amount::OrdinaryCurrency::for_code(&filter.currency)
                .ok_or(Rejected)?;
        let serialized = serialize_saved_rows(saved.transactions())?;
        let raw: Vec<&RawValue> = serde_json::from_slice(&serialized).map_err(|_| Rejected)?;
        if raw.len() > LIMIT_ROWS {
            return Err(Rejected);
        }
        self.select_rows(
            params,
            revision,
            filter,
            &raw,
            None,
            Display::Monthly(offset, currency),
        )
    }

    fn select_rows(
        &mut self,
        params: &Value,
        revision: u64,
        filter: Filter,
        raw: &[&RawValue],
        order: Option<&str>,
        display: Display<'_>,
    ) -> Result<Value, FinancePublicationError> {
        let custom = order.map(|s| ordering(s, raw.len())).transpose()?;
        let query = (!filter.query.is_empty()).then(|| js_lowercase(&filter.query));
        let mut matched = Vec::new();
        // Old hand-authored ledgers can contain non-string values whose
        // template-string coercion and locale comparison belong to JS.
        for i in 0..raw.len() {
            let slot = custom.as_ref().map_or(i, |slots| slots[i]);
            let Ok(row) = serde_json::from_str::<Row>(raw[slot].get()) else {
                self.revalidate().map_err(|_| Rejected)?;
                return Ok(Value::Null);
            };
            let canonical = if matches!(display, Display::Monthly(..)) {
                row.canonical_date()
            } else {
                row.canonical_order()
            };
            if custom.is_none() && !canonical {
                self.revalidate().map_err(|_| Rejected)?;
                return Ok(Value::Null);
            }
            if row.matches(&filter, query.as_deref()) {
                let (date_key, id_key) = if let Display::Native(locale) = display {
                    let (Some(date), Some(id)) =
                        (locale.sort_key(&row.date.0), locale.sort_key(&row.id.0))
                    else {
                        return Ok(Value::Null);
                    };
                    (date, id)
                } else {
                    (row.date.0, row.id.0)
                };
                matched.push((slot, date_key, id_key));
            }
        }
        if custom.is_none() {
            if matches!(display, Display::Monthly(..)) {
                // Stable date sort keeps the original ledger order for ties.
                matched.sort_by(|a, b| b.1.cmp(&a.1));
            } else {
                matched.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.2.cmp(&b.2)));
            }
        }
        self.revalidate().map_err(|_| Rejected)?;
        let previous = match params.get("cursor") {
            Some(v) => Some(
                self.pages
                    .iter()
                    .position(|c| {
                        v.as_str() == Some(&c.token) && c.revision == revision && c.filter == filter
                    })
                    .ok_or(Stale)?,
            ),
            None => None,
        };
        let offset = match display {
            Display::Monthly(offset, _) => offset,
            _ => previous.map_or(0, |index| self.pages[index].offset),
        };
        let page_size = if matches!(display, Display::Monthly(..)) {
            50
        } else {
            PAGE
        };
        let indices: Vec<_> = matched
            .iter()
            .skip(offset)
            .take(page_size)
            .map(|r| r.0)
            .collect();
        let end = offset + indices.len();
        let mut page = if !matches!(display, Display::Indices) {
            let id_bytes = if matches!(display, Display::Monthly(..)) {
                501 * 3
            } else {
                250
            };
            let Some((mut rows, negative_zero)) = activity::rows(raw, &indices, id_bytes) else {
                return Ok(Value::Null);
            };
            if let Display::Monthly(_, currency) = display {
                for row in &mut rows {
                    let amount = row["amountMinor"].as_i64().ok_or(Rejected)?;
                    let Some(value) = currency.format(amount.abs(), false, true) else {
                        return Ok(Value::Null);
                    };
                    row["formattedAmount"] =
                        json!(format!("{}{value}", if amount < 0 { "+" } else { "−" }));
                }
                json!({"revision":revision,"filter":filter,"rows":rows})
            } else if let Display::Native(locale) = display {
                for (i, row) in rows.iter_mut().enumerate() {
                    let amount = row["amountMinor"].as_i64().ok_or(Rejected)?;
                    let code = row["currency"].as_str().ok_or(Rejected)?;
                    let Some(value) = locale.money(amount, negative_zero.contains(&i), code) else {
                        return Ok(Value::Null);
                    };
                    row["formattedAmount"] = json!(value);
                }
                json!({"revision":revision,"filter":filter,"rows":rows})
            } else {
                json!({"revision":revision,"filter":filter,"rows":rows,"negativeZero":negative_zero})
            }
        } else {
            json!({"indices":indices})
        };
        if matches!(display, Display::Monthly(..)) {
            page["total"] = json!(matched.len());
            page["nextOffset"] = if end < matched.len() {
                json!(end)
            } else {
                Value::Null
            };
            return Ok(page);
        }
        let next = if end < matched.len() {
            Some(uuid()?)
        } else {
            None
        };
        if let Some(index) = previous {
            self.pages.remove(index);
        }
        if let Some(token) = &next {
            if self.pages.len() >= 8 {
                self.pages.pop_front();
            }
            self.pages.push_back(PageCursor {
                token: token.clone(),
                revision,
                filter,
                offset: end,
            });
        }
        page["total"] = json!(matched.len());
        page["nextCursor"] = json!(next);
        Ok(page)
    }
}
