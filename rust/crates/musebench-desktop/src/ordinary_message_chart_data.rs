//! Only the reader's explicit column choices give the cells a meaning.
use markdown::mdast::Node;

pub(super) struct Table {
    pub headers: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub numeric: Vec<Option<Vec<f64>>>,
}

const SHAPE: &str = "Use one plain Markdown table with 2–8 columns and 2–40 data rows. Every cell needs text (up to 80 characters).";
const NUMBERS: &str = "Choose a table with at least one complete numeric column. Use plain signed decimals with up to 15 digits, without units, separators, percentages or exponents.";

fn number(cell: &str) -> Option<f64> {
    let unsigned = cell.strip_prefix(['+', '-']).unwrap_or(cell);
    let (whole, fraction) = match unsigned.split_once('.') {
        Some((_, "")) => return None,
        Some(parts) => parts,
        None => (unsigned, ""),
    };
    if whole.is_empty() || whole.len() + fraction.len() > 15
        || !whole.bytes().chain(fraction.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    cell.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn plain(cell: &Node) -> Result<String, &'static str> {
    let Node::TableCell(cell) = cell else { return Err(SHAPE) };
    let [Node::Text(text)] = cell.children.as_slice() else { return Err(SHAPE) };
    let value = text.value.trim();
    if value.is_empty() || value.chars().count() > 80
        || value.chars().any(|ch| ch.is_control() || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
        return Err(SHAPE);
    }
    Ok(value.to_owned())
}

pub(super) fn parse(source: &str) -> Result<Table, &'static str> {
    let Node::Root(root) = markdown::to_mdast(source, &markdown::ParseOptions::gfm())
        .map_err(|_| SHAPE)? else { return Err(SHAPE) };
    let mut tables = root.children.iter().filter_map(|node| match node {
        Node::Table(table) => Some(table),
        _ => None,
    });
    let table = tables.next().ok_or(SHAPE)?;
    if tables.next().is_some() {
        return Err("Multiple top-level tables found. Chart a reply containing a single table.");
    }
    let width = table.align.len();
    if !(2..=8).contains(&width) || !(3..=41).contains(&table.children.len()) {
        return Err(SHAPE);
    }
    let mut rows = Vec::new();
    for node in &table.children {
        let Node::TableRow(row) = node else { return Err(SHAPE) };
        if row.children.len() != width {
            return Err(SHAPE);
        }
        rows.push(row.children.iter().map(plain).collect::<Result<Vec<_>, _>>()?);
    }
    let headers = rows.remove(0);
    let numeric: Vec<Option<Vec<f64>>> = (0..width)
        .map(|i| rows.iter().map(|row| number(&row[i])).collect())
        .collect();
    if numeric.iter().all(Option::is_none) { return Err(NUMBERS); }
    Ok(Table { headers, rows, numeric })
}

// All values are bounded by the decimal grammar. Include zero, never give
// tiny nonzero bars an artificial minimum width, and retain exact labels.
pub(super) fn scale(values: &[f64]) -> (f64, f64) {
    (values.iter().copied().fold(0., f64::min), values.iter().copied().fold(0., f64::max))
}

pub(super) fn position(value: f64, (low, high): (f64, f64)) -> f32 {
    if high == low { 0. } else { ((value - low) / (high - low)).clamp(0., 1.) as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn message_chart_validates_every_cell_and_keeps_signed_source_values() {
        let t = parse("Report\n\n|City|A|B|\n|---|---:|---|\n|東京|-1.50|2%|\n|東京|+3.0|9|").unwrap();
        assert_eq!(t.rows[0][1], "-1.50");
        assert_eq!(t.rows.len(), 2);
        assert_eq!(t.numeric, vec![None, Some(vec![-1.5, 3.]), None]);
        for bad in ["1e-400", "(7", "$1.2bn", "1,000", "9%", "NaN", "inf", "1.", ".5", "1234567890123456", "7.2.3", ""] {
            assert!(number(bad).is_none(), "{bad}");
        }
    }

    #[::core::prelude::v1::test]
    fn message_chart_rejects_ambiguous_or_incomplete_tables_without_sampling() {
        let valid = "Name|Score\n---|---\na|1\nb|2";
        assert!(parse(valid).is_ok());
        for bad in [
            format!("```\n{valid}\n```"),
            format!("{valid}\n\n{valid}"),
            format!("{valid}\nc|3|4"),
            format!("{valid}\nc|"),
            format!("{valid}\nc|7kg"),
            format!("{valid}\n[web](https://example.org)|3"),
            format!("{valid}{}", "\nc|3".repeat(39)),
            "Name|Score\n---|---\na|1".to_owned(),
        ] {
            assert!(parse(&bad).is_err(), "{bad}");
        }
    }

    #[::core::prelude::v1::test]
    fn message_chart_scale_includes_zero_and_keeps_signs() {
        for (values, expected, zero) in [
            ([-3., 6.], (-3., 6.), 1. / 3.),
            ([1., 4.], (0., 4.), 0.),
            ([-9., -3.], (-9., 0.), 1.),
            ([0., 0.], (0., 0.), 0.),
        ] {
            assert_eq!(scale(&values), expected);
            assert_eq!(position(0., expected), zero);
        }
    }
}
