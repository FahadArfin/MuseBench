use super::*;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Amount<'a> {
    #[serde(borrow)]
    amount_minor: &'a RawValue,
    pending: Option<bool>,
}

// serde_json yields WTF-8 for escaped lone UTF-16 surrogates. JS replaces an
// entire surrogate with one U+FFFD at display time, independent of UTF-8 width.
fn display_text<const MAX: usize>(text: Text<MAX>, max: usize) -> Option<String> {
    let bytes = text.0;
    if bytes.len() > max {
        return None;
    }
    match String::from_utf8(bytes) {
        Ok(s) => Some(s),
        Err(e) => {
            let bytes = e.into_bytes();
            let mut data = bytes.as_slice();
            let mut out = String::with_capacity(data.len());
            while !data.is_empty() {
                match std::str::from_utf8(data) {
                    Ok(t) => {
                        out.push_str(t);
                        break;
                    }
                    Err(e) => {
                        let (valid, tail) = data.split_at(e.valid_up_to());
                        out.push_str(std::str::from_utf8(valid).ok()?);
                        if !matches!(tail, [0xed, 0xa0..=0xbf, 0x80..=0xbf, ..]) {
                            return None;
                        }
                        out.push('\u{fffd}');
                        data = &tail[3..];
                    }
                }
            }
            Some(out)
        }
    }
}
pub(super) fn amount(data: &str) -> Option<(i64, bool, bool)> {
    amount_for(data, true)
}
// RawValue supplies the original JSON token. A float conversion before the
// integer check can round a fractional minor unit into a valid transaction.
pub(in super::super) fn exact_minor(raw: &RawValue, max: i64) -> Option<(i64, bool)> {
    let token = raw.get();
    let negative = token.starts_with('-');
    let unsigned = token.strip_prefix('-').unwrap_or(token);
    if !unsigned.as_bytes().first()?.is_ascii_digit() {
        return None;
    }
    let (significand, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
    let (whole, fraction) = significand.split_once('.').unwrap_or((significand, ""));
    let digits = whole.bytes().chain(fraction.bytes());
    let zeros = digits.clone().rev().take_while(|&d| d == b'0').count();
    let significant = (whole.len() + fraction.len()).checked_sub(zeros)?;
    if significant == 0 {
        return Some((0, negative));
    }
    // Only integral results survive. Strip trailing zeroes before scaling,
    // so 1200e-2 and 12.000 have the same value without rounding.
    let scale = exponent.parse::<i64>().ok()?
        .checked_sub(i64::try_from(fraction.len()).ok()?)?
        .checked_add(i64::try_from(zeros).ok()?)?;
    let power = u32::try_from(scale).ok()?;
    let coefficient = digits.take(significant).try_fold(0i64, |n, d| {
        n.checked_mul(10)?.checked_add(i64::from(d - b'0'))
    })?;
    let value = coefficient.checked_mul(10i64.checked_pow(power)?)?;
    (value <= max).then_some((if negative { -value } else { value }, false))
}

fn amount_for(data: &str, review: bool) -> Option<(i64, bool, bool)> {
    let money: Amount = serde_json::from_str(data).ok()?;
    // Keep the original cursor limit. Desktop review also handles migrated
    // safe integers. Its sums use i128 and never cross a JSON number boundary.
    let max = if review { 9_007_199_254_740_991 } else { 100_000_000_000 };
    let (value, negative_zero) = exact_minor(money.amount_minor, max)?;
    let pending = if review { money.pending.unwrap_or(false) } else { money.pending? };
    Some((value, pending, negative_zero))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn exact_minor_units_reject_fractional_rounding_and_preserve_negative_zero() {
    let read = |n: &str, review| amount_for(&format!(r#"{{"amountMinor":{n},"pending":true}}"#), review);
    for n in ["1.0000000000000001", "9007199254740990.9", "1e-400", "-1e-400",
              "9007199254740992", "1e99999999", "null", r#""12""#] {
        assert_eq!(read(n, true), None, "{n}");
    }
    for n in ["12", "12.000", "1200e-2", "0.00120E+4"] {
        assert_eq!(read(n, false), Some((12, true, false)), "{n}");
    }
    assert_eq!(read("-0.00e-2", true), Some((0, true, true)));
    assert_eq!(read("-9007199254740991", true), Some((-9_007_199_254_740_991, true, false)));
    assert_eq!(read("1e11", false), Some((100_000_000_000, true, false)));
    assert_eq!(read("100000000001", false), None);
}

pub(super) fn rows(
    raw: &[&RawValue],
    indices: &[usize],
    id_bytes: usize,
) -> Option<(Vec<Value>, Vec<usize>)> {
    project(raw, indices, id_bytes, false)
}

pub(super) fn review_rows(
    raw: &[&RawValue],
    indices: &[usize],
) -> Option<(Vec<Value>, Vec<usize>)> {
    project(raw, indices, 501 * 3, true)
}

fn project(
    raw: &[&RawValue],
    indices: &[usize],
    id_bytes: usize,
    review: bool,
) -> Option<(Vec<Value>, Vec<usize>)> {
    let mut out = Vec::with_capacity(indices.len());
    let mut negative_zero = Vec::new();
    for &slot in indices {
        let data = raw[slot].get();
        let r: Row = serde_json::from_str(data).ok()?;
        let (amount, pending, signed_zero) = amount_for(data, review)?;
        let currency = display_text(r.currency, 3)?;
        let flow = display_text(r.flow, 8)?;
        if currency.len() != 3
            || !currency.bytes().all(|b| b.is_ascii_uppercase())
            || !matches!(flow.as_str(), "income" | "expense" | "transfer" | "refund")
        {
            return None;
        }
        if signed_zero {
            negative_zero.push(out.len());
        }
        let merchant = display_text(r.merchant, if review { 400 * 3 } else { 800 })?;
        if review && merchant.len() > 800 && merchant.encode_utf16().count() > 400 {
            return None;
        }
        out.push(json!({"id":display_text(r.id,id_bytes)?,"accountId":display_text(r.account_id,id_bytes)?,"date":display_text(r.date,32)?,"merchant":merchant,
            "amountMinor":amount,"currency":currency,"category":display_text(r.category,400)?,"flow":flow,"pending":pending}));
    }
    Some((out, negative_zero))
}
