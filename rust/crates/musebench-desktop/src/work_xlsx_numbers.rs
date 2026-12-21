//! A small, locale-independent subset of Excel number formats. Treat the
//! source format as input to a parser, never as XML for the new workbook.
use super::escape;
use std::fmt::Write;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Format {
    symbol: &'static str,
    grouped: bool,
    digits: usize,
    places: usize,
    percent: bool,
}

impl Format {
    pub(super) fn builtin(id: u32) -> Option<Self> {
        Self::custom(match id {
            1 => "0",
            2 => "0.00",
            3 => "#,##0",
            4 => "#,##0.00",
            9 => "0%",
            10 => "0.00%",
            _ => return None,
        })
    }

    pub(super) fn custom(code: &str) -> Option<Self> {
        // No conditions, locale selectors, scaling commas, arbitrary literal
        // text or multiple sections with different rules for negative values.
        let (symbol, code) = [("$", "\"$\""), ("£", "\"£\""), ("€", "\"€\"")]
            .into_iter()
            .find_map(|(symbol, quoted)| {
                code.strip_prefix(quoted)
                    .or_else(|| code.strip_prefix(symbol))
                    .map(|rest| (symbol, rest))
            })
            .unwrap_or(("", code));
        let grouped = code.starts_with("#,##");
        let code = code.strip_prefix("#,##").unwrap_or(code);
        let percent = code.ends_with('%');
        if percent && !symbol.is_empty() {
            return None;
        }
        let code = code.strip_suffix('%').unwrap_or(code);
        let (whole, fraction) = match code.split_once('.') {
            Some((_, "")) => return None,
            Some(pair) => pair,
            None => (code, ""),
        };
        if !(1..=15).contains(&whole.len())
            || fraction.len() > 6
            || !whole.bytes().chain(fraction.bytes()).all(|b| b == b'0')
            || whole.len() > 1 && (percent || grouped || !symbol.is_empty() || !fraction.is_empty())
        {
            return None;
        }
        Some(Self {
            symbol,
            grouped,
            digits: whole.len(),
            places: fraction.len(),
            percent,
        })
    }

    fn code(self) -> String {
        let mut code = String::new();
        if !self.symbol.is_empty() {
            write!(code, "\"{}\"", self.symbol).unwrap();
        }
        if self.grouped {
            code.push_str("#,##");
        }
        code.push_str(&"0".repeat(self.digits));
        if self.places > 0 {
            code.push('.');
            code.push_str(&"0".repeat(self.places));
        }
        if self.percent {
            code.push('%');
        }
        code
    }

    // Use decimal arithmetic on the validated source literal. If the visible
    // text would round away any digits, leave the exact value in the editor.
    pub(super) fn display(self, raw: &str) -> Option<String> {
        let unsigned = raw.strip_prefix('-').unwrap_or(raw);
        let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
            Some((m, e)) => (m, e.parse::<i32>().ok()?),
            None => (unsigned, 0),
        };
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let units = format!("{whole}{fraction}").parse::<u128>().ok()?;
        let shift = exponent
            .checked_sub(fraction.len() as i32)?
            .checked_add(self.places as i32 + if self.percent { 2 } else { 0 })?;
        let scale = 10u128.checked_pow(shift.unsigned_abs())?;
        let units = if shift >= 0 {
            units.checked_mul(scale)?
        } else if units % scale == 0 {
            units / scale
        } else {
            return None;
        };
        let radix = 10u128.pow(self.places as u32);
        let integer = format!("{:0width$}", units / radix, width = self.digits);
        let mut text = String::new();
        if raw.starts_with('-') && units != 0 {
            text.push('-');
        }
        text.push_str(self.symbol);
        for (i, digit) in integer.chars().enumerate() {
            if self.grouped && i > 0 && (integer.len() - i) % 3 == 0 {
                text.push(',');
            }
            text.push(digit);
        }
        if self.places > 0 {
            write!(text, ".{:0width$}", units % radix, width = self.places).unwrap();
        }
        if self.percent {
            text.push('%');
        }
        Some(text)
    }
}

// The first nine XFs and three custom format IDs belong to the base stylesheet.
// Allocate one body/heading pair per distinct format actually used in the file.
#[derive(Default)]
pub(super) struct Styles(Vec<Format>);

impl Styles {
    pub(super) fn index(&mut self, format: Format, heading: bool) -> usize {
        let index = self.0.iter().position(|f| *f == format).unwrap_or_else(|| {
            self.0.push(format);
            self.0.len() - 1
        });
        9 + 2 * index + usize::from(heading)
    }

    pub(super) fn records(&self) -> (usize, String, String) {
        let mut formats = String::new();
        let mut cells = String::new();
        for (index, format) in self.0.iter().enumerate() {
            let id = 167 + index;
            write!(
                formats,
                r#"<numFmt numFmtId="{id}" formatCode="{}"/>"#,
                escape(&format.code())
            )
            .unwrap();
            write!(cells, r#"<xf numFmtId="{id}" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>"#).unwrap();
            write!(cells, r#"<xf numFmtId="{id}" fontId="1" fillId="2" borderId="0" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1"/>"#).unwrap();
        }
        (self.0.len(), formats, cells)
    }
}
