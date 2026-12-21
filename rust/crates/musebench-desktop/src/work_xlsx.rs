//! Export the saved document's tables. The package is generated from scratch.
//! No original Office parts, external relationships or scripts are copied.
use crate::work_docx::archive::Archive;
use musebench_core::work::{
    creative_edit::controls::document::fields::table::{Cell, Selection, formula::Preview, workbook},
    document_print::{escape, source::Saved},
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::{BTreeMap, BTreeSet}, fmt::Write};

#[path = "ordinary_startup_work_xlsx_import.rs"]
pub(crate) mod input;
#[path = "work_xlsx_numbers.rs"]
mod numbers;
use input::CellKind;

type Result<T> = std::result::Result<T, &'static str>;
const LIMIT: &str = "Excel export supports up to 64 tables and 100,000 cells within the Office file limits.";
const INVALID: &str = "This saved document contains an invalid table.";
const CANCELLED: &str = "Excel export cancelled.";
const HEADER: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const MIME: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";

fn styles(registry: &numbers::Styles) -> String {
    let (count, formats, cells) = registry.records();
    let num_formats = 3 + count;
    let num_cells = 9 + 2 * count;
    format!(r#"<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<numFmts count="{num_formats}"><numFmt numFmtId="164" formatCode="yyyy-mm-dd"/><numFmt numFmtId="165" formatCode="hh:mm:ss.000"/><numFmt numFmtId="166" formatCode="yyyy-mm-dd&quot;T&quot;hh:mm:ss.000"/>{formats}</numFmts>
<fonts count="2"><font><sz val="11"/><name val="Calibri"/></font><font><b/><sz val="11"/><color rgb="FFFFFFFF"/><name val="Calibri"/></font></fonts>
<fills count="3"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill><fill><patternFill patternType="solid"><fgColor rgb="FF225482"/><bgColor indexed="64"/></patternFill></fill></fills>
<borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>
<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
<cellXfs count="{num_cells}">
<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
<xf numFmtId="0" fontId="1" fillId="2" borderId="0" xfId="0" applyFont="1" applyFill="1" applyAlignment="1"><alignment vertical="center" wrapText="1"/></xf>
<xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0" applyAlignment="1"><alignment vertical="top" wrapText="1"/></xf>
<xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
<xf numFmtId="165" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
<xf numFmtId="166" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>
<xf numFmtId="164" fontId="1" fillId="2" borderId="0" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1"/>
<xf numFmtId="165" fontId="1" fillId="2" borderId="0" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1"/>
<xf numFmtId="166" fontId="1" fillId="2" borderId="0" xfId="0" applyNumberFormat="1" applyFont="1" applyFill="1"/>
{cells}</cellXfs>
<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles>
</styleSheet>"#)
}

fn spreadsheet_text(text: &str) -> String {
    let mut out = String::new();
    for (i, c) in text.char_indices() {
        let rest = &text[i..];
        if c == '_' && rest.starts_with("_x") && rest.as_bytes().get(6) == Some(&b'_')
            && rest.get(2..6).is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            out.push_str("_x005F_");
        } else if (c < ' ' && !matches!(c, '\t' | '\n')) || matches!(c, '\u{fffe}' | '\u{ffff}') {
            write!(out, "_x{:04X}_", c as u32).unwrap();
        } else {
            out.push(c);
        }
    }
    escape(&out)
}

fn heading_text(heading: Option<&Value>) -> String {
    heading.and_then(|v| v["runs"].as_array()).into_iter().flatten()
        .filter_map(|r| r["text"].as_str()).collect()
}

fn sheet_name(text: &str, index: usize, names: &mut BTreeSet<String>) -> String {
    let cleaned = text.chars().map(|c| {
        if c.is_control() || "/\\:*?[]".contains(c) { ' ' } else { c }
    }).collect::<String>();
    let base = cleaned.trim_matches(|c: char| c == '\'' || c.is_whitespace());
    let fallback = format!("Table {index}");
    let base = if base.is_empty() || base.eq_ignore_ascii_case("History") {
        fallback.as_str()
    } else { base };
    for n in 1.. {
        let suffix = if n == 1 { String::new() } else { format!(" ({n})") };
        let mut units = suffix.len();
        let prefix = base.chars().take_while(|c| {
            units += c.len_utf16();
            units <= 31
        }).collect::<String>();
        let name = format!("{}{suffix}", prefix.trim_end_matches([' ', '\'']));
        if names.insert(name.to_lowercase()) { return name; }
    }
    unreachable!()
}

// Preserve identifiers, explicit plus signs, surrounding whitespace and
// precision-sensitive strings as text. Never pass free-form text to <v>.
fn numeric(raw: &str) -> bool {
    let number = raw.strip_prefix('-').unwrap_or(raw);
    let mantissa = number.split(['e', 'E']).next().unwrap_or("");
    let integer = mantissa.split('.').next().unwrap_or("");
    !integer.is_empty()
        && integer.bytes().all(|b| b.is_ascii_digit())
        && !(integer.len() > 1 && integer.starts_with('0'))
        && mantissa.bytes().filter(u8::is_ascii_digit).count() <= 15
        && raw.parse::<f64>().is_ok_and(|n| n.is_finite() && !n.is_subnormal()
            && (n != 0.0 || !mantissa.bytes().any(|b| matches!(b, b'1'..=b'9'))))
}

// A formula literal is not an identifier or cell text. Leading fractional
// zeroes do not consume Excel's significant-digit precision. Keep the
// exception limited to ordinary, finite, normal fractions with at most 15
// significant digits; the evaluator still validates the full expression.
fn formula_number(raw: &str) -> bool {
    if numeric(raw) { return true; }
    if raw.len() > 64 { return false; }
    let mantissa = raw.split(['e', 'E']).next().unwrap_or("");
    let Some(fraction) = mantissa.strip_prefix("0.") else { return false; };
    if fraction.is_empty() || !fraction.bytes().all(|b| b.is_ascii_digit()) { return false; }
    let significant = fraction.trim_start_matches('0');
    significant.len() <= 15 && raw.parse::<f64>().is_ok_and(|n| {
        n.is_finite() && !n.is_subnormal() && (n != 0. || significant.is_empty())
    })
}

// A workbook formula may contain a verified Unicode worksheet qualifier.
// The complete bounded preview still validates its grammar and references;
// this check only ensures the expression can be written as XML text.
fn formula_xml_text(expr: &str) -> bool {
    expr.chars().all(|ch| !ch.is_control() && !matches!(ch, '\u{fffe}' | '\u{ffff}'))
}

// Excel limits entered numeric precision. Apply the same conservative check
// used for numeric cells to literals inside formulas as well, otherwise the
// cached value can differ after Excel parses a long literal. References and
// quoted worksheet names are skipped; the evaluator validates the grammar.
fn formula_literals_compatible(expr: &str) -> bool {
    let bytes = expr.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\'' {
                    i += 1;
                    if i < bytes.len() && bytes[i] == b'\'' { i += 1; } else { break; }
                } else { i += 1; }
            }
        } else if bytes[i].is_ascii_alphabetic() || matches!(bytes[i], b'$' | b'_') || bytes[i] >= 128 {
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'$' | b'_') || bytes[i] >= 128) { i += 1; }
        } else if bytes[i].is_ascii_digit() || bytes[i] == b'.' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') { i += 1; }
            if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
                i += 1;
                if i < bytes.len() && matches!(bytes[i], b'+' | b'-') { i += 1; }
                while i < bytes.len() && bytes[i].is_ascii_digit() { i += 1; }
            }
            let literal = &expr[start..i];
            // Excel and the reviewed evaluator both accept a leading decimal
            // point. Normalize only for the precision check; emit original text.
            let normalized;
            let checked = if literal.starts_with('.') {
                normalized = format!("0{literal}");
                normalized.as_str()
            } else { literal };
            if !formula_number(checked) { return false; }
        } else { i += 1; }
    }
    true
}

// Local table calculation supports more functions than this XLSX writer has
// verified against Excel. Keep the export allowlist independent of the local
// evaluator, including for formulas referenced by another exported formula.
fn formula_excel_supported(expr: &str, mode: Formulas) -> bool {
    let bytes = expr.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'\'' | b'"') {
            let quote = bytes[i]; i += 1;
            let mut closed = false;
            while i < bytes.len() {
                if bytes[i] == quote {
                    i += 1;
                    if i < bytes.len() && bytes[i] == quote { i += 1; }
                    else { closed = true; break; }
                } else { i += 1; }
            }
            if !closed { return false; }
        } else if bytes[i].is_ascii_alphabetic() || matches!(bytes[i], b'_' | b'$') || bytes[i] >= 128 {
            let start = i; i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || matches!(bytes[i], b'_' | b'.' | b'$') || bytes[i] >= 128) { i += 1; }
            let mut after = i;
            while after < bytes.len() && bytes[after].is_ascii_whitespace() { after += 1; }
            if after < bytes.len() && bytes[after] == b'(' {
                let name = &expr[start..i];
                let common = ["SUM", "AVERAGE", "COUNT", "MIN", "MAX", "PRODUCT", "ABS",
                    "INT", "SIGN", "SQRT", "MOD", "ROUND"];
                let reviewed = ["EVEN", "ODD", "TRUNC", "QUOTIENT", "ROUNDDOWN"];
                let matches = |allowed: &&str| name.eq_ignore_ascii_case(allowed);
                if !(common.iter().any(matches)
                    || mode == Formulas::EditedSameSheet && reviewed.iter().any(matches))
                {
                    return false;
                }
            }
        } else { i += 1; }
    }
    true
}

#[cfg(test)]
fn compatible(raw: &str) -> bool {
    compatible_for(raw, Formulas::Original)
}

fn compatible_for(raw: &str, mode: Formulas) -> bool {
    if let Some(expr) = raw.strip_prefix('=') {
        // Excel differs on chained powers and the precedence of unary minus.
        // Leave potentially ambiguous expressions and their dependents inert.
        return formula_xml_text(expr) && formula_literals_compatible(expr) && formula_excel_supported(expr, mode)
            && !(expr.contains('^') && (expr.contains('-') || expr.matches('^').count() > 1));
    }
    if raw.trim().is_empty() { return raw.is_empty(); }
    !raw.trim().parse::<f64>().is_ok_and(f64::is_finite) || numeric(raw)
}

struct Original {
    id: String,
    digest: String,
    book: input::Workbook,
}

impl Original {
    fn open(saved: &Saved, current: &impl Fn() -> bool) -> Result<Option<Self>> {
        let mut found = saved.assets.iter().filter(|(_, a)| a.media_type == workbook::MIME);
        let Some((key, asset)) = found.next() else { return Ok(None) };
        if found.next().is_some() || asset.bytes.len() > workbook::MAX_BYTES { return Err(INVALID); }
        if !current() { return Err(CANCELLED); }
        let digest = format!("{:x}", Sha256::digest(&asset.bytes));
        let assets = saved.document["assets"].as_array().ok_or(INVALID)?;
        let source = assets.iter()
            .find(|a| a["id"].as_str() == Some(key.as_str())).ok_or(INVALID)?;
        if source["mediaType"] != workbook::MIME || source["origin"] != "import"
            || source["hash"].as_str() != Some(digest.as_str())
            || source["bytes"].as_u64() != Some(asset.bytes.len() as u64)
        {
            return Err("The workbook source no longer matches the saved document.");
        }
        if assets.iter().filter(|a| a["mediaType"] == workbook::MIME).count() != 1 {
            return Ok(None);
        }
        let id = saved.document["id"].as_str().ok_or(INVALID)?.to_owned();
        let book = input::retained(&asset.bytes, current)?;
        Ok(Some(Self { id, digest, book }))
    }

    fn mapping(&self, table: &Value) -> Option<Mapping<'_>> {
        let n = workbook::bound_sheet(table["id"].as_str()?, &self.id, &self.digest)?;
        let sheet = self.book.sheets.get(n - 1)?;
        if table["columns"].as_array()?.len() != sheet.width
            || table["rows"].as_array()?.len() + 1 != sheet.height
        {
            return None;
        }
        let original = self.book.data["blocks"].as_array()?.iter()
            .filter(|b| b["type"] == "table").nth(n - 1)?;
        Some(Mapping { sheet, original })
    }
}

struct Mapping<'a> {
    sheet: &'a input::Sheet,
    original: &'a Value,
}

fn value_at(table: &Value, cell: Cell) -> Option<&str> {
    if cell.row == 0 {
        table["columns"].get(cell.column)?.as_str()
    } else {
        table["rows"].get(cell.row - 1)?.get(cell.column)?.as_str()
    }
}

impl Mapping<'_> {
    fn kind(&self, cell: Cell, text: &str) -> Option<CellKind> {
        if value_at(self.original, cell) != Some(text) { return None; }
        self.sheet.kinds.get(&(cell.row, cell.column)).copied()
    }

    fn edited(&self, cell: Cell, text: &str) -> bool {
        value_at(self.original, cell).is_some_and(|original| original != text)
    }

    fn date(&self, cell: Cell, text: &str) -> Option<&input::Date> {
        self.sheet.dates.get(&(cell.row, cell.column)).filter(|d| d.text == text)
    }

    fn number(&self, cell: Cell, text: &str) -> Option<&input::Number> {
        if value_at(self.original, cell) != Some(text) { return None; }
        self.sheet.numbers.get(&(cell.row, cell.column))
    }

    fn can_merge(&self, area: Selection, table: &Value) -> bool {
        // Never move values or let a merge hide text entered after import.
        let first = area.start;
        if value_at(table, first) != value_at(self.original, first) { return false; }
        for row in first.row..=area.end.row {
            for column in first.column..=area.end.column {
                let at = Cell { row, column };
                if at != first && value_at(table, at) != Some("") { return false; }
            }
        }
        true
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Formulas {
    Disabled,
    Local,
    Original,
    EditedSameSheet,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FormulaExport {
    Text,
    Existing,
    EditedSameSheet,
}

impl Formulas {
    fn allows(self, kind: Option<CellKind>, edited: bool) -> bool {
        match self {
            Self::Disabled => false,
            Self::Local => true,
            Self::Original => kind == Some(CellKind::Formula),
            // An unchanged imported text cell beginning with '=' must never
            // acquire a formula type. Require an actual change to the exact
            // original cell when the retained formula kind is absent.
            Self::EditedSameSheet => edited || kind == Some(CellKind::Formula),
        }
    }

    fn compatible(self, mapped: Option<&Mapping<'_>>, at: Cell, raw: &str) -> bool {
        let kind = mapped.and_then(|m| m.kind(at, raw));
        if raw.starts_with('=') && !self.allows(kind, mapped.is_some_and(|m| m.edited(at, raw))) {
            return false;
        }
        // Reject dependencies whose restored Excel type could change a
        // result. Work treats headings as text and parses numeric strings
        // in the body as numbers, even when Excel stored them as text.
        if mapped.and_then(|m| m.date(at, raw)).is_some()
            || mapped.and_then(|m| m.number(at, raw)).is_some_and(|n| n.original.is_some())
            || matches!(kind, Some(CellKind::Boolean | CellKind::Error))
        {
            return false;
        }
        if kind == Some(CellKind::Text) {
            return !raw.trim().is_empty()
                && (at.row == 0 || !raw.trim().parse::<f64>().is_ok_and(f64::is_finite));
        }
        if at.row == 0 { return kind != Some(CellKind::Number) || !numeric(raw); }
        compatible_for(raw, self)
    }
}

#[derive(Default)]
struct Strings<'a> {
    index: BTreeMap<&'a str, usize>,
    count: usize,
    xml: String,
}
impl<'a> Strings<'a> {
    fn store(&mut self, value: &'a str) -> Result<usize> {
        self.count += 1;
        if let Some(id) = self.index.get(value) { return Ok(*id); }
        let id = self.index.len();
        self.index.insert(value, id);
        write!(self.xml, r#"<si><t xml:space="preserve">{}</t></si>"#, spreadsheet_text(value)).unwrap();
        if self.xml.len() > 24 * 1024 * 1024 - 1024 { return Err(LIMIT); }
        Ok(id)
    }
}

fn sheet<'a>(
    table: &'a Value, formulas: Formulas, preview: Option<&Preview>, strings: &mut Strings<'a>, source: Option<Mapping<'_>>,
    registry: &mut numbers::Styles, current: &impl Fn() -> bool,
) -> Result<String> {
    let rows = table["rows"].as_array().ok_or(INVALID)?;
    let columns = table["columns"].as_array().ok_or(INVALID)?;
    let mapped = source.as_ref();
    let mut widths = vec![12usize; columns.len()];
    let mut body = String::new();
    for (row, values) in std::iter::once(&table["columns"]).chain(rows).enumerate() {
        if !current() { return Err(CANCELLED); }
        let values = values.as_array().filter(|r| r.len() == columns.len()).ok_or(INVALID)?;
        write!(body, r#"<row r="{}">"#, row + 1).unwrap();
        for (column, value) in values.iter().enumerate() {
            let raw = value.as_str().ok_or(INVALID)?;
            let cell = Cell { row, column };
            let address = cell.address();
            let date = mapped.and_then(|m| m.date(cell, raw));
            let number = mapped.and_then(|m| m.number(cell, raw));
            let kind = mapped.and_then(|m| m.kind(cell, raw));
            let formula = preview.as_ref()
                .filter(|_| formulas.allows(kind, mapped.is_some_and(|m| m.edited(cell, raw))))
                .and_then(|p| p.result(cell)).and_then(|r| r.ok())
                .filter(|n| n.is_finite() && !n.is_subnormal())
                .zip(raw.strip_prefix('='))
                .filter(|(_, expr)| formula_xml_text(expr) && formula_excel_supported(expr, formulas));
            let style = match (date, number) {
                (Some(d), _) if row == 0 => d.style + 3,
                (Some(d), _) => d.style,
                (_, Some(n)) if kind == Some(CellKind::Number) || formula.is_some() => {
                    registry.index(n.format, row == 0)
                }
                _ if row == 0 => 1,
                _ => 2,
            };
            let longest = raw.split('\n').map(|line| line.chars().take(54).count()).max().unwrap_or(0);
            let min = if date.is_some() { 28 } else if number.is_some() { 20 } else { 12 };
            widths[column] = widths[column].max(longest + 3).max(min);
            write!(body, r#"<c r="{address}" s="{style}""#).unwrap();
            if let Some(d) = date {
                if let Some(serial) = &d.serial {
                    write!(body, "><v>{serial}</v></c>").unwrap();
                } else {
                    write!(body, r#" t="d"><v>{}</v></c>"#, escape(&d.text)).unwrap();
                }
            } else if let Some(serial) = number.and_then(|n| n.original.as_deref()) {
                // Only validated original literals from an unchanged cell
                // can supply <v>. Edited text follows the usual rules below.
                if kind != Some(CellKind::Number) || !numeric(serial) { return Err(INVALID); }
                write!(body, "><v>{serial}</v></c>").unwrap();
            } else if kind == Some(CellKind::Text) {
                write!(body, r#" t="s"><v>{}</v></c>"#, strings.store(raw)?).unwrap();
            } else if kind == Some(CellKind::Boolean) {
                let bit = match raw { "TRUE" => 1, "FALSE" => 0, _ => return Err(INVALID) };
                write!(body, r#" t="b"><v>{bit}</v></c>"#).unwrap();
            } else if kind == Some(CellKind::Error) {
                write!(body, r#" t="e"><v>{}</v></c>"#, escape(raw)).unwrap();
            } else if raw.is_empty() {
                body.push_str("><v/></c>");
            } else if (row > 0 || kind == Some(CellKind::Number)) && numeric(raw) {
                write!(body, "><v>{raw}</v></c>").unwrap();
            } else if let Some((n, expr)) = formula {
                // A successful preview requires a complete parse, valid
                // references and a finite, acyclic result. Never use the
                // workbook's cached result to authorize an expression.
                write!(body, "><f>{}</f><v>{n}</v></c>", escape(expr)).unwrap();
            } else {
                write!(body, r#" t="s"><v>{}</v></c>"#, strings.store(raw)?).unwrap();
            }
        }
        body.push_str("</row>");
        if body.len() > 24 * 1024 * 1024 - 8192 { return Err(LIMIT); }
    }
    let last = Cell { row: rows.len(), column: columns.len() - 1 }.address();
    let mut xml = format!(r#"{HEADER}<worksheet xmlns="{MAIN}"><dimension ref="A1:{last}"/><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/><selection pane="bottomLeft" activeCell="A2" sqref="A2"/></sheetView></sheetViews><cols>"#);
    for (i, width) in widths.iter().enumerate() {
        let col = i + 1;
        write!(xml, r#"<col min="{col}" max="{col}" width="{width}" customWidth="1"/>"#).unwrap();
    }
    xml.push_str("</cols><sheetData>");
    xml.push_str(&body);
    xml.push_str("</sheetData>");
    if let Some(mapping) = mapped {
        let ranges = mapping.sheet.merges.iter().copied()
            .filter(|area| mapping.can_merge(*area, table)).collect::<Vec<_>>();
        if !ranges.is_empty() {
            write!(xml, r#"<mergeCells count="{}">"#, ranges.len()).unwrap();
            for area in ranges {
                write!(xml, r#"<mergeCell ref="{}"/>"#, area.address()).unwrap();
            }
            xml.push_str("</mergeCells>");
        }
    }
    xml.push_str("</worksheet>");
    Ok(xml)
}

pub(super) fn render(saved: &Saved, formulas: bool, current: &impl Fn() -> bool) -> Result<Vec<u8>> {
    let mode = if formulas { FormulaExport::Existing } else { FormulaExport::Text };
    render_mode(saved, mode, current)
}

pub(super) fn render_edited(saved: &Saved, current: &impl Fn() -> bool) -> Result<Vec<u8>> {
    render_mode(saved, FormulaExport::EditedSameSheet, current)
}

fn render_mode(saved: &Saved, export: FormulaExport, current: &impl Fn() -> bool) -> Result<Vec<u8>> {
    let formulas = export != FormulaExport::Text;
    let blocks = saved.document["data"]["blocks"].as_array().ok_or(INVALID)?;
    let original = Original::open(saved, current)?;
    if export == FormulaExport::EditedSameSheet && original.is_none() {
        return Err("Edited formula export requires the verified retained original workbook. Use standard Excel export to keep formulas as text.");
    }
    // Portable copies can retain workbook metadata but lose the sheet IDs.
    // The loader deliberately omits source bytes for ambiguous/unbound tables.
    // Never let that downgrade an imported document to local formula rules.
    let imported = original.is_some() || saved.document["assets"].as_array()
        .is_some_and(|assets| assets.iter().any(|a| a["mediaType"] == workbook::MIME))
        || blocks.iter().any(|b| b["type"] == "table"
            && b["id"].as_str().is_some_and(|id| id.starts_with("xlsx-")));
    let mut names = BTreeSet::new();
    let mut strings = Strings::default();
    let mut types = format!(r#"{HEADER}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="{MIME}.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="{MIME}.styles+xml"/>"#);
    let calendar = if original.as_ref().is_some_and(|o| {
        o.book.date1904 && blocks.iter().any(|b| b["type"] == "table" && o.mapping(b).is_some())
    }) {
        r#"<workbookPr date1904="1"/>"#
    } else { "" };
    let mut book = format!(r#"{HEADER}<workbook xmlns="{MAIN}" xmlns:r="{REL}">{calendar}<bookViews><workbookView activeTab="0"/></bookViews><sheets>"#);
    let mut rels = format!(r#"{HEADER}<Relationships xmlns="{PKG}"><Relationship Id="styles" Type="{REL}/styles" Target="styles.xml"/>"#);
    let mut archive = Archive::new();
    let mut expanded = 0usize;
    let mut add = |name: &str, xml: &str| {
        if !current() { return Err(CANCELLED); }
        expanded += xml.len();
        if xml.len() > 24 * 1024 * 1024 || expanded > 32 * 1024 * 1024 {
            return Err(LIMIT);
        }
        archive.add(name, xml.as_bytes())
    };
    let root = format!(r#"{HEADER}<Relationships xmlns="{PKG}"><Relationship Id="workbook" Type="{REL}/officeDocument" Target="xl/workbook.xml"/></Relationships>"#);
    add("_rels/.rels", &root)?;
    let mut registry = numbers::Styles::default();
    let mut plan = Vec::new();
    let mut entries = Vec::new();
    let mut total = 0usize;
    for (offset, table) in blocks.iter().enumerate().filter(|(_, b)| b["type"] == "table") {
        if !current() { return Err(CANCELLED); }
        let i = names.len() + 1;
        let rows = table["rows"].as_array().ok_or(INVALID)?.len();
        let columns = table["columns"].as_array().ok_or(INVALID)?.len();
        if i > 64 || !(1..=30).contains(&columns) || rows > 2000 { return Err(LIMIT); }
        total += (rows + 1) * columns;
        if total > 100_000 { return Err(LIMIT); }
        let heading = offset.checked_sub(1).map(|n| &blocks[n]).filter(|b| b["type"] == "heading");
        let heading = heading_text(heading);
        let name = sheet_name(&heading, i, &mut names);
        let source = original.as_ref().and_then(|book| book.mapping(table));
        // Excel resolves references against the emitted names. Never let a
        // renamed, resized or substituted sheet capture another tab's links.
        let target = source.as_ref().and_then(|m| m.sheet.export_name.as_ref())
            .filter(|original| **original == name).cloned();
        let mode = match export {
            FormulaExport::Text => Formulas::Disabled,
            FormulaExport::Existing if imported && source.is_none() => Formulas::Disabled,
            FormulaExport::Existing if imported => Formulas::Original,
            FormulaExport::Existing => Formulas::Local,
            FormulaExport::EditedSameSheet if imported && source.is_some() && target.is_some() && heading == name => {
                Formulas::EditedSameSheet
            }
            FormulaExport::EditedSameSheet => Formulas::Disabled,
        };
        // The separate edited-formula review permits only unqualified A1
        // references on each verified sheet. No workbook target names enter
        // this calculation, even for unchanged original formulas or dependencies.
        entries.push((if export == FormulaExport::EditedSameSheet { None } else { target }, table));
        plan.push((name, source, mode));
    }
    if export == FormulaExport::EditedSameSheet
        && !plan.iter().any(|(_, _, mode)| *mode == Formulas::EditedSameSheet)
    {
        return Err("Edited formula export requires a sheet with its verified original identity, name and dimensions. Use standard Excel export to keep formulas as text.");
    }
    let previews = if formulas && imported && original.is_some() {
        let compatible = |index: usize, at: Cell, raw: &str| {
            let (_, mapping, mode) = &plan[index];
            matches!(*mode, Formulas::Original | Formulas::EditedSameSheet)
                && mode.compatible(mapping.as_ref(), at, raw)
        };
        let preview = if export == FormulaExport::EditedSameSheet {
            Preview::for_edited_workbook_export(&entries, compatible)
        } else {
            Preview::for_workbook_export(&entries, compatible)
        };
        Some(preview.ok_or(INVALID)?)
    } else { None };
    for (index, (name, source, mode)) in plan.into_iter().enumerate() {
        if !current() { return Err(CANCELLED); }
        let table = entries[index].1;
        let i = index + 1;
        let name = spreadsheet_text(&name);
        let path = format!("worksheets/sheet{i}.xml");
        write!(types, r#"<Override PartName="/xl/{path}" ContentType="{MIME}.worksheet+xml"/>"#).unwrap();
        write!(book, r#"<sheet name="{name}" sheetId="{i}" r:id="sheet{i}"/>"#).unwrap();
        write!(rels, r#"<Relationship Id="sheet{i}" Type="{REL}/worksheet" Target="{path}"/>"#).unwrap();
        let local = if mode == Formulas::Local {
            Some(Preview::for_export(table, |at, raw| mode.compatible(None, at, raw)).ok_or(INVALID)?)
        } else { None };
        let preview = previews.as_ref().map(|all| &all[index]).or(local.as_ref());
        let xml = sheet(table, mode, preview, &mut strings, source, &mut registry, current)?;
        add(&format!("xl/{path}"), &xml)?;
    }
    if names.is_empty() { return Err("Insert a table to export an Excel workbook."); }
    add("xl/styles.xml", &styles(&registry))?;
    if strings.count > 0 {
        write!(types, r#"<Override PartName="/xl/sharedStrings.xml" ContentType="{MIME}.sharedStrings+xml"/>"#).unwrap();
        write!(rels, r#"<Relationship Id="strings" Type="{REL}/sharedStrings" Target="sharedStrings.xml"/>"#).unwrap();
        let xml = format!(r#"{HEADER}<sst xmlns="{MAIN}" count="{}" uniqueCount="{}">{}</sst>"#, strings.count, strings.index.len(), strings.xml);
        add("xl/sharedStrings.xml", &xml)?;
    }
    types.push_str("</Types>");
    rels.push_str("</Relationships>");
    book.push_str("</sheets>");
    if formulas { book.push_str(r#"<calcPr calcId="0" calcMode="auto" fullCalcOnLoad="1"/>"#); }
    book.push_str("</workbook>");
    add("[Content_Types].xml", &types)?;
    add("xl/workbook.xml", &book)?;
    add("xl/_rels/workbook.xml.rels", &rels)?;
    let bytes = archive.finish()?;
    if !current() { return Err(CANCELLED); }
    if bytes.len() > 32 * 1024 * 1024 { return Err(LIMIT); }
    Ok(bytes)
}
