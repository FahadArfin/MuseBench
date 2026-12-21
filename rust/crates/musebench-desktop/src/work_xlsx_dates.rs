//! Display supported workbook serials as locale-independent editable text.
//! Keep the exact original serial separately during export reconstruction.
use super::{Date, Deadline, INVALID, LIMIT, Parts, Report, Result, child, element, flag, xml};
use super::super::numbers;
use chrono::{DateTime, Datelike, Days, NaiveDate, NaiveDateTime};
use roxmltree::Node;
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
enum Kind { Date, Time, Stamp, Elapsed, Number(numbers::Format) }

fn builtin(id: u32) -> Option<Kind> {
    match id {
        14..=17 => Some(Kind::Date),
        18..=21 | 45 | 47 => Some(Kind::Time),
        22 => Some(Kind::Stamp),
        46 => Some(Kind::Elapsed),
        _ => numbers::Format::builtin(id).map(Kind::Number),
    }
}

// Only classify unambiguous calendar/time fields. Ignore quoted literals,
// spacing and locale tags. Conditions, elapsed times and unsupported format
// sections must not silently reinterpret an ordinary number as a date.
fn custom(code: &str) -> Option<Kind> {
    if code.len() > 1024 { return None; }
    if let Some(format) = numbers::Format::custom(code) { return Some(Kind::Number(format)); }
    let code = code.strip_suffix(";;;@").or_else(|| code.strip_suffix(";@")).unwrap_or(code);
    let lower = code.to_ascii_lowercase();
    let mut chars = lower.chars().peekable();
    let mut date = false;
    let mut time = false;
    while let Some(c) = chars.next() {
        match c {
            '"' => loop { if chars.next()? == '"' { break; } },
            '\\' | '_' | '*' => { chars.next()?; }
            '[' => {
                let mut token = String::new();
                loop {
                    let current = chars.next()?;
                    if current == ']' { break; }
                    token.push(current);
                }
                if matches!(token.as_str(), "h" | "hh" | "m" | "mm" | "s" | "ss") {
                    return Some(Kind::Elapsed);
                }
                if !token.starts_with("$-") && !matches!(token.as_str(),
                    "black" | "blue" | "cyan" | "green" | "magenta" | "red" | "white" | "yellow")
                {
                    return None;
                }
            }
            'd' | 'y' => date = true,
            'm' => {}
            'h' | 's' => time = true,
            'a' if time => {
                let suffix = if chars.peek() == Some(&'m') { "m/pm" } else { "/p" };
                for letter in suffix.chars() {
                    if chars.next()? != letter { return None; }
                }
            }
            '0' if time => {}
            ':' | '.' | '-' | '/' | ',' | ' ' | '(' | ')' => {}
            _ => return None,
        }
    }
    match (date, time) {
        (true, true) => Some(Kind::Stamp),
        (true, false) => Some(Kind::Date),
        (false, true) => Some(Kind::Time),
        _ => None,
    }
}

fn id(raw: Option<&str>) -> Result<u32> {
    raw.unwrap_or("0").parse().map_err(|_| INVALID)
}

pub(super) struct Styles {
    cells: Vec<Option<Kind>>,
    date1904: bool,
}
pub(super) struct Format {
    kind: Option<Kind>,
    date1904: bool,
}

impl Styles {
    pub(super) fn read(parts: &Parts, present: bool, date1904: bool, budget: &Deadline) -> Result<Self> {
        let mut styles = Self { cells: Vec::new(), date1904 };
        if !present { return Ok(styles); }
        let doc = xml(parts, "xl/styles.xml")?;
        let root = doc.root_element();
        if !element(root, "styleSheet") { return Err(INVALID); }
        let mut formats = BTreeMap::new();
        if let Some(list) = child(root, "numFmts")? {
            for n in list.children().filter(|n| element(*n, "numFmt")) {
                budget.check()?;
                if formats.len() >= 65_536 { return Err(LIMIT); }
                let key = id(n.attribute("numFmtId"))?;
                let kind = custom(n.attribute("formatCode").ok_or(INVALID)?);
                if formats.insert(key, kind).is_some() { return Err(INVALID); }
            }
        }
        let mut bases = Vec::new();
        if let Some(list) = child(root, "cellStyleXfs")? {
            for xf in list.children().filter(|n| element(*n, "xf")) {
                if bases.len() >= 65_536 { return Err(LIMIT); }
                bases.push(id(xf.attribute("numFmtId"))?);
            }
        }
        if let Some(list) = child(root, "cellXfs")? {
            for xf in list.children().filter(|n| element(*n, "xf")) {
                budget.check()?;
                if styles.cells.len() >= 65_536 { return Err(LIMIT); }
                let num = if xf.attribute("numFmtId").is_some() && flag(xf.attribute("applyNumberFormat"), true)? {
                    id(xf.attribute("numFmtId"))?
                } else {
                    bases.get(id(xf.attribute("xfId"))? as usize).copied().unwrap_or(0)
                };
                styles.cells.push(formats.get(&num).copied().unwrap_or_else(|| builtin(num)));
            }
        }
        Ok(styles)
    }

    pub(super) fn format(&self, cell: Node<'_, '_>, fallback: Option<&str>) -> Result<Format> {
        let index = id(cell.attribute("s").or(fallback))? as usize;
        Ok(Format { kind: self.cells.get(index).copied().flatten(), date1904: self.date1904 })
    }
}

impl Format {
    pub(super) fn number(&self) -> Option<numbers::Format> {
        match self.kind {
            Some(Kind::Number(format)) => Some(format),
            _ => None,
        }
    }

    pub(super) fn display(&self, raw: &str, report: &mut Report) -> Option<Date> {
        let kind = self.kind?;
        if raw.is_empty() || matches!(kind, Kind::Number(_)) { return None; }
        let Some((text, style, leap)) = display(raw, kind, self.date1904) else {
            report.raw_dates += 1;
            // Preserve the original serial and supported date/time style even
            // when the editor must show the raw numeric text without rounding.
            let style = match kind { Kind::Date => 3, Kind::Time => 4, Kind::Stamp => 5, _ => return None };
            return Some(Date { text: raw.to_owned(), style, serial: Some(raw.to_owned()) });
        };
        report.dates += 1;
        report.leap |= leap;
        Some(Date { text, style, serial: Some(raw.to_owned()) })
    }
}

/// Only an explicit SpreadsheetML date cell can supply an ISO date type.
/// Ordinary strings which happen to look like dates always remain strings.
pub(super) fn iso(raw: &str) -> Option<Date> {
    if !(10..=40).contains(&raw.len())
        || !raw.bytes().all(|b| matches!(b, b'0'..=b'9' | b'-' | b'+' | b'.' | b':' | b'T' | b'Z'))
        || raw.as_bytes()[4] != b'-' || raw.as_bytes()[7] != b'-'
    {
        return None;
    }
    let day = NaiveDate::parse_from_str(&raw[..10], "%Y-%m-%d").ok()?;
    if !(1..=9999).contains(&day.year()) { return None; }
    let style = if raw.len() == 10 {
        3
    } else if raw.as_bytes()[10] == b'T'
        && (NaiveDateTime::parse_from_str(raw, "%Y-%m-%dT%H:%M:%S%.f").is_ok()
            || DateTime::parse_from_rfc3339(raw).is_ok())
    {
        5
    } else { return None; };
    Some(Date { text: raw.to_owned(), serial: None, style })
}

fn display(raw: &str, kind: Kind, date1904: bool) -> Option<(String, usize, bool)> {
    const DAY: u64 = 86_400_000;
    // Preserve precision-sensitive source literals as numeric text.
    if raw.len() > 64 || matches!(kind, Kind::Elapsed) || !super::super::numeric(raw) { return None; }
    let value = raw.parse::<f64>().ok()?;
    if !(0.0..2_958_466.0).contains(&value) || value.is_subnormal() { return None; }
    let mut days = value.floor() as u64;
    let mut ms = (value.fract() * DAY as f64).round() as u64;
    if ms == DAY { days += 1; ms = 0; }
    // The displayed text has millisecond precision; never show a rounded
    // instant or roll over a day when the source carries finer precision.
    if days as f64 + ms as f64 / DAY as f64 != value { return None; }
    let clock = || {
        let mut text = format!("{:02}:{:02}:{:02}", ms / 3_600_000, ms / 60_000 % 60, ms / 1_000 % 60);
        if ms % 1000 != 0 { text.push_str(&format!(".{:03}", ms % 1000)); }
        text
    };
    if matches!(kind, Kind::Time) {
        return (days == 0).then(|| (clock(), 4, false));
    }
    // Serial zero in the 1900 system represents the non-calendar day Jan 0.
    if days == 0 && !date1904 { return None; }
    let leap = !date1904 && days == 60;
    let mut date = if leap {
        // Preserve Excel's historical fictitious leap day without asking a
        // Gregorian calendar parser to normalize it to a different date.
        "1900-02-29".to_owned()
    } else {
        let start = if date1904 {
            NaiveDate::from_ymd_opt(1904, 1, 1)?
        } else {
            if days > 60 { days -= 1; }
            NaiveDate::from_ymd_opt(1899, 12, 31)?
        };
        let d = start.checked_add_days(Days::new(days))?;
        if d.year() > 9999 { return None; }
        format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day())
    };
    if ms != 0 || matches!(kind, Kind::Stamp) {
        date.push('T');
        date.push_str(&clock());
        Some((date, 5, leap))
    } else {
        Some((date, 3, leap))
    }
}

#[cfg(test)]
mod serial_precision_tests {
    use super::*;

    #[test]
    fn date_preview_falls_back_for_precision_it_cannot_display() {
        assert!(display("45000.5", Kind::Stamp, false).is_some());
        assert!(display("60", Kind::Date, false).is_some());
        assert!(display("1.000000000001", Kind::Stamp, false).is_none());
        assert!(display("1.0000000000000001", Kind::Stamp, false).is_none());
        assert!(display("1.999999999999", Kind::Stamp, false).is_none());
        assert!(display("0.5", Kind::Time, false).is_some());
        assert!(display("0.500000000001", Kind::Time, false).is_none());
        let mut report = Report::default();
        let format = Format { kind: Some(Kind::Stamp), date1904: false };
        let retained = format.display("1.000000000001", &mut report).unwrap();
        assert_eq!(retained.text, "1.000000000001");
        assert_eq!(retained.serial.as_deref(), Some("1.000000000001"));
        assert_eq!(retained.style, 5);
        assert_eq!(report.raw_dates, 1);
    }
}
