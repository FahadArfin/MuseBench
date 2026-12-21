//! Decode worksheet values as literal Work strings. Never evaluate Excel
//! expressions or follow links. Rich-text and phonetic runs are distinct.
use super::{
    Cell, CellKind, Deadline, INVALID, INVALID_CELL, LIMIT, Parts, Report, Result, Sheet, TEXT_LIMIT,
    child, dates::Format, element, groups::{Shared, TextGroup}, xml,
};
use roxmltree::Node;

// SpreadsheetML's _xHHHH_ escapes encode UTF-16 units. Decode once so that
// _x005F_x000D_ remains the literal seven-character string "_x000D_".
pub(super) fn decode(raw: &str) -> Result<String> {
    if raw.len() > 70_000 { return Err(TEXT_LIMIT); }
    if !raw.contains("_x") { return Ok(raw.to_owned()); }
    let mut units = Vec::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find("_x") {
        units.extend(rest[..i].encode_utf16());
        rest = &rest[i..];
        if let Some(digits) = rest.get(2..6).filter(|s| {
            rest.as_bytes().get(6) == Some(&b'_') && s.bytes().all(|b| b.is_ascii_hexdigit())
        }) {
            units.push(u16::from_str_radix(digits, 16).map_err(|_| INVALID_CELL)?);
            rest = &rest[7..];
        } else {
            units.push(b'_' as u16);
            rest = &rest[1..];
        }
    }
    units.extend(rest.encode_utf16());
    String::from_utf16(&units).map_err(|_| INVALID_CELL)
}

pub(super) fn contents(node: Node<'_, '_>) -> Result<String> {
    let mut raw = String::new();
    for child in node.children() {
        if child.is_element() { return Err(INVALID_CELL); }
        if !child.is_text() { continue; }
        let part = child.text().unwrap_or("");
        if raw.len() + part.len() > 70_000 { return Err(TEXT_LIMIT); }
        raw.push_str(part);
    }
    Ok(raw)
}

fn literal(node: Node<'_, '_>) -> Result<String> {
    let mut text = String::new();
    // Concatenate ordinary and rich text, omitting phonetic annotations.
    for part in node.children().filter(|n| n.is_element()) {
        let t = if element(part, "t") {
            part
        } else if element(part, "r") {
            child(part, "t")?.ok_or(INVALID_CELL)?
        } else {
            continue;
        };
        text.push_str(&decode(&contents(t)?)?);
        if text.len() > 40_000 { return Err(TEXT_LIMIT); }
    }
    if text.encode_utf16().count() > 10_000 { return Err(TEXT_LIMIT); }
    Ok(text)
}

pub(super) fn shared(parts: &Parts, budget: &Deadline) -> Result<Vec<String>> {
    let doc = xml(parts, "xl/sharedStrings.xml")?;
    let root = doc.root_element();
    if !element(root, "sst") { return Err(INVALID); }
    let mut strings = Vec::new();
    let mut total = 0usize;
    for item in root.children().filter(|n| element(*n, "si")) {
        budget.check()?;
        if strings.len() >= 100_000 { return Err(LIMIT); }
        let text = literal(item)?;
        total += text.len();
        if total > 16 * 1024 * 1024 { return Err(LIMIT); }
        strings.push(text);
    }
    Ok(strings)
}

pub(super) fn cell(
    cell: Node<'_, '_>, at: Cell, strings: &[String], style: Format, groups: &Shared,
    sheet: &mut Sheet, report: &mut Report,
) -> Result<String> {
    let value = child(cell, "v")?.map(contents).transpose()?;
    let inline = child(cell, "is")?;
    let key = (at.row, at.column);
    let ty = cell.attribute("t").unwrap_or("n");
    if let Some(formula) = child(cell, "f")? {
        let source = contents(formula)?;
        let text_group = groups.text_group(formula);
        let expression = if !source.trim().is_empty() {
            if source.len() > 40_000 { return Err(TEXT_LIMIT); }
            Some(source)
        } else {
            let translated = groups.follower(formula, at);
            if translated.is_some() {
                report.followers += 1;
                report.text_followers += usize::from(text_group.is_some());
                report.qualified_followers += usize::from(matches!(text_group, Some(TextGroup::Qualified)));
            }
            translated
        };
        if let Some(source) = expression {
            sheet.formula_cells.insert(key);
            // Only an actual scalar formula or a resolved shared formula
            // can authorize formula export. A cached string beginning with
            // '=' and an array or data table expression must remain inert.
            if matches!(text_group, Some(TextGroup::Local)) {
                // Additional local Excel syntax cannot be evaluated safely.
                // Qualified formulas must still pass the complete workbook
                // evaluator and original-cell checks before becoming active.
                sheet.kinds.insert(key, CellKind::Text);
            } else if inline.is_none() && matches!(ty, "n" | "b" | "str" | "e" | "d")
                && matches!(formula.attribute("t"), None | Some("normal" | "shared"))
            {
                sheet.kinds.insert(key, CellKind::Formula);
                if let Some(format) = style.number().filter(|_| ty == "n") {
                    sheet.numbers.insert(key, super::Number { format, original: None });
                    report.number_styles += 1;
                }
            }
            report.formulas += 1;
            return Ok(format!("={source}"));
        }
        // Unresolved shared formulas and data tables may omit the expression.
        sheet.omitted_input = true;
        // Never infer references from a cached value.
        if value.as_deref().is_none_or(str::is_empty) && inline.is_none() {
            report.missing += 1;
            return Ok("#N/A".into());
        }
        report.cached += 1;
    }
    let raw = value.as_deref().unwrap_or("");
    let text = match ty {
        "inlineStr" => inline.map(literal).transpose().map(Option::unwrap_or_default),
        "s" => raw.trim().parse::<usize>().ok()
            .and_then(|index| strings.get(index)).cloned().ok_or(INVALID_CELL),
        "b" => match raw.trim() {
            "1" | "true" => Ok("TRUE".into()),
            "0" | "false" => Ok("FALSE".into()),
            _ => Err(INVALID_CELL),
        },
        "str" | "e" => decode(raw),
        "d" => {
            if let Some(date) = super::dates::iso(raw) {
                report.iso_dates += 1;
                sheet.dates.insert(key, date);
            }
            decode(raw)
        }
        "n" => {
            let number = raw.trim();
            if number.len() > 40_000 { return Err(TEXT_LIMIT); }
            if !number.is_empty() && !number.parse::<f64>().is_ok_and(f64::is_finite) {
                return Err(INVALID_CELL);
            }
            if let Some(date) = style.display(number, report) {
                let text = date.text.clone();
                sheet.dates.insert(key, date);
                return Ok(text);
            }
            let mut text = number.to_owned();
            if let Some(format) = style.number().filter(|_| {
                number.len() <= 64 && super::super::numeric(number)
            }) {
                // Work stores table cells as strings. Don't turn an input
                // such as 0.2 into nonnumeric "20%" on a formula sheet.
                if !sheet.has_formulas {
                    if let Some(display) = format.display(number) { text = display; }
                }
                let original = (text != number).then(|| number.to_owned());
                report.formatted += usize::from(original.is_some());
                report.number_styles += 1;
                sheet.numbers.insert(key, super::Number { format, original });
            }
            Ok(text)
        }
        _ => Err(INVALID_CELL),
    }?;
    let kind = match ty {
        "n" => CellKind::Number,
        "b" => CellKind::Boolean,
        "e" if matches!(text.as_str(),
            "#NULL!" | "#DIV/0!" | "#VALUE!" | "#REF!" | "#NAME?" | "#NUM!" | "#N/A" | "#GETTING_DATA"
        ) => CellKind::Error,
        _ => CellKind::Text,
    };
    sheet.kinds.insert(key, kind);
    Ok(text)
}
