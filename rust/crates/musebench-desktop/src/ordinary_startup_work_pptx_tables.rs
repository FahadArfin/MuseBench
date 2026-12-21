//! Expand horizontal and vertical PowerPoint table spans into bounded editable cells.
use super::*;

#[path = "ordinary_startup_work_pptx_vertical.rs"]
mod vertical;
pub(super) use vertical::Vertical;
use vertical::Span;

const MAX_COLUMNS: usize = 100;

// Accept a property from either location, but reject contradictory definitions.
fn property<'a>(cell: Node<'a, '_>, key: &str) -> Result<Option<&'a str>> {
    let direct = cell.attribute(key);
    let nested = child(cell, A, "tcPr").and_then(|p| p.attribute(key));
    if direct.zip(nested).is_some_and(|(a, b)| a != b) {
        return Err(INVALID);
    }
    Ok(direct.or(nested))
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Axis {
    Uniform,
    Proportions(Vec<u64>),
    Unavailable,
}

fn axis(values: impl Iterator<Item = Option<u64>>, expected: usize) -> Axis {
    // Limit collection before processing untrusted table dimensions.
    let values: Vec<_> = values.take(MAX_COLUMNS.max(1001) + 1).collect();
    if values.len() != expected || values.iter().any(|n| n.is_none_or(|n| n == 0 || n > i32::MAX as u64)) {
        return Axis::Unavailable;
    }
    let values: Vec<_> = values.into_iter().flatten().collect();
    if values.windows(2).all(|w| w[0] == w[1]) { Axis::Uniform } else { Axis::Proportions(values) }
}

pub(super) fn dimensions(table: Node<'_, '_>, columns: usize, rows: usize) -> (Axis, Axis) {
    let cols = child(table, A, "tblGrid").map(|grid| axis(
        super::super::compat::elements(grid).filter(|n| is(*n, A, "gridCol"))
            .map(|n| n.attribute("w").and_then(|v| v.parse().ok())), columns
    )).unwrap_or(Axis::Unavailable);
    let heights = axis(super::super::compat::elements(table).filter(|n| is(*n, A, "tr"))
        .map(|n| n.attribute("h").and_then(|v| v.parse().ok())), rows);
    (cols, heights)
}

pub(super) fn ordered(data: &Value, grids: &std::collections::BTreeMap<String, (Vec<u64>, Vec<u64>, Vec<musebench_core::work::slide_layout::TableMerge>)>)
    -> Vec<musebench_core::work::slide_layout::TableGrid> {
    let mut ordinal = 0;
    let mut result = Vec::new();
    for node in data["slides"].as_array().into_iter().flatten()
        .flat_map(|slide| slide["nodes"].as_array().into_iter().flatten()) {
        if node["type"] != "table" { continue; }
        ordinal += 1;
        if let Some((columns, rows, merges)) = node["id"].as_str().and_then(|id| grids.get(id)) {
            result.push(musebench_core::work::slide_layout::TableGrid {
                ordinal, columns: columns.clone(), rows: rows.clone(), merges: merges.clone(),
            });
        }
    }
    result
}

#[derive(Default)]
pub(super) struct Row {
    cells: Vec<Value>,
    pending: usize,
    spans: Vec<Span>,
    pending_span: Span,
}

impl Row {
    pub(super) fn push(&mut self, cell: Node<'_, '_>, value: String) -> Result<()> {
        let span = match property(cell, "gridSpan")? {
            None => 1,
            Some(raw) => raw
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=MAX_COLUMNS).contains(n))
                .ok_or(INVALID)?,
        };
        let merged = match property(cell, "hMerge")? {
            None | Some("0" | "false") => false,
            Some("1" | "true") => true,
            _ => return Err(INVALID),
        };
        if merged && span != 1 {
            return Err(INVALID);
        }
        let mut vertical = Span::read(cell)?;
        if merged && self.pending != 0 {
            if property(cell, "rowSpan")?.is_none() && property(cell, "vMerge")?.is_none() {
                vertical = self.pending_span;
            }
            // Explicit merge follower occupies one reserved grid column.
            self.pending -= 1;
        } else {
            // Some producers omit followers. Fill their reserved columns
            // before accepting the next independent cell.
            self.flush()?;
            self.pending_span = vertical;
        }
        if self
            .cells
            .len()
            .checked_add(1 + self.pending)
            .is_none_or(|n| n > MAX_COLUMNS)
        {
            return Err(LIMIT);
        }
        self.spans.push(vertical);
        self.cells.push(Value::String(value));
        self.pending = self.pending.checked_add(span - 1).ok_or(LIMIT)?;
        if self
            .cells
            .len()
            .checked_add(self.pending)
            .is_none_or(|n| n > MAX_COLUMNS)
        {
            return Err(LIMIT);
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<()> {
        let length = self
            .cells
            .len()
            .checked_add(self.pending)
            .filter(|n| *n <= MAX_COLUMNS)
            .ok_or(LIMIT)?;
        self.cells
            .resize_with(length, || Value::String(String::new()));
        self.spans.resize(length, self.pending_span);
        self.pending = 0;
        Ok(())
    }

    pub(super) fn aligned(mut self, vertical: &mut Vertical) -> Result<Vec<Value>> {
        self.flush()?;
        vertical.align(self.cells, self.spans)
    }

    #[cfg(test)]
    fn finish(mut self) -> Result<Vec<Value>> {
        self.flush()?;
        Ok(self.cells)
    }
}

#[cfg(test)]
#[test]
fn horizontal_spans_keep_columns_with_or_without_followers() {
    fn read(xml: &str) -> Result<Vec<Value>> {
        let document = roxmltree::Document::parse(xml).map_err(|_| INVALID)?;
        let mut row = Row::default();
        for (index, cell) in document
            .root_element()
            .children()
            .filter(Node::is_element)
            .enumerate()
        {
            let follower = property(cell, "hMerge")? == Some("1");
            row.push(
                cell,
                if index == 0 {
                    "Merged"
                } else if follower {
                    ""
                } else {
                    "Next"
                }
                .into(),
            )?;
        }
        row.finish()
    }
    let omitted = r#"<r><tc gridSpan="3"/><tc/></r>"#;
    let explicit = r#"<r><tc gridSpan="3"/><tc hMerge="1"/><tc hMerge="1"/><tc/></r>"#;
    let partial = r#"<r><tc gridSpan="3"/><tc hMerge="1"/><tc/></r>"#;
    let nested = r#"<r xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><tc><a:tcPr gridSpan="3"/></tc><tc><a:tcPr hMerge="1"/></tc><tc/></r>"#;
    for xml in [omitted, explicit, partial, nested] {
        assert_eq!(
            read(xml).unwrap(),
            vec![json!("Merged"), json!(""), json!(""), json!("Next")]
        );
    }
    assert!(read(r#"<r><tc gridSpan="101"/></r>"#).is_err());
    assert!(read(r#"<r><tc gridSpan="2"/><tc hMerge="bad"/></r>"#).is_err());
    assert!(read(r#"<r><tc gridSpan="100"/><tc/></r>"#).is_err());
}

#[cfg(test)]
#[test]
fn dimensions_retain_only_bounded_matching_nonuniform_axes() {
    let xml = r#"<a:tbl xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:tblGrid><a:gridCol w="100"/><a:gridCol w="300"/></a:tblGrid><a:tr h="20"/><a:tr h="40"/></a:tbl>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    assert_eq!(dimensions(doc.root_element(), 2, 2), (Axis::Proportions(vec![100,300]), Axis::Proportions(vec![20,40])));
    assert_eq!(dimensions(doc.root_element(), 3, 2), (Axis::Unavailable, Axis::Proportions(vec![20,40])));
    let xml = r#"<a:tbl xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><a:tblGrid><a:gridCol w="1"/><a:gridCol w="2147483648"/></a:tblGrid><a:tr h="20"/><a:tr h="20"/></a:tbl>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    assert_eq!(dimensions(doc.root_element(), 2, 2), (Axis::Unavailable, Axis::Uniform));
}

#[cfg(test)]
#[test]
fn table_grid_ordinals_include_unmapped_chart_fallbacks() {
    let data = json!({"slides":[{"nodes":[{"id":"fallback","type":"table"},
        {"id":"text","type":"text"},{"id":"one","type":"table"}]},
        {"nodes":[{"id":"two","type":"table"}]}]});
    let grids = std::collections::BTreeMap::from([
        ("one".into(), (vec![1,3], vec![], vec![])), ("two".into(), (vec![], vec![2,7], vec![]))
    ]);
    let result = ordered(&data, &grids);
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].ordinal, 2);
    assert_eq!(result[0].columns, [1,3]);
    assert_eq!(result[1].ordinal, 3);
    assert_eq!(result[1].rows, [2,7]);
}


pub(super) fn declares_merge(table: Node<'_, '_>) -> bool {
    super::super::compat::elements(table)
        .filter(|n| is(*n, A, "tr"))
        .flat_map(super::super::compat::elements)
        .filter(|n| is(*n, A, "tc"))
        .any(|cell| {
            ["gridSpan", "rowSpan"].iter().any(|key| {
                property(cell, key).ok().flatten().is_some_and(|v| v != "1")
            }) || ["hMerge", "vMerge"].iter().any(|key| {
                matches!(property(cell, key), Ok(Some("1" | "true")))
            })
        })
}

/// A verified source rectangle in logical grid coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SourceMerge { pub row: usize, pub column: usize, pub rows: usize, pub columns: usize }

/// Resolve source coordinates through the editable grid's own span expansion.
/// Only omit followers inside known rectangles. Reject overlaps and ragged rows.
pub(super) fn source_merges(table: Node<'_, '_>, width: usize, height: usize) -> Option<Vec<SourceMerge>> {
    if width == 0 || width > MAX_COLUMNS || height == 0 || height > 1001 { return None; }
    let rows: Vec<_> = super::super::compat::elements(table).filter(|n| is(*n, A, "tr")).take(height + 1).collect();
    if rows.len() != height { return None; }
    let mut occupied = vec![None; width.checked_mul(height)?];
    let mut continuation = Vertical::default();
    let mut result = Vec::new();
    for (r, tr) in rows.iter().enumerate() {
        let cells: Vec<_> = super::super::compat::elements(*tr).filter(|n| is(*n, A, "tc")).take(width + 1).collect();
        let mut logical = Row::default();
        for (index, cell) in cells.iter().enumerate() {
            logical.push(*cell, String::new()).ok()?;
            *logical.cells.last_mut()? = Value::from(index);
        }
        let positions = logical.aligned(&mut continuation).ok()?;
        if positions.len() != width { return None; }
        for (c, marker) in positions.iter().enumerate() {
            if marker.as_str() == Some("") {
                // Row/Vertical inserted a follower. Independent padding must
                // never silently acquire merge authority.
                occupied[r * width + c]?;
                continue;
            }
            let cell = cells.get(usize::try_from(marker.as_u64()?).ok()?)?;
            let flag = |key| -> Option<bool> { match property(*cell, key).ok()? {
                None | Some("0" | "false") => Some(false), Some("1" | "true") => Some(true), _ => None
            }};
            let horizontal = flag("hMerge")?;
            let vertical = flag("vMerge")?;
            let span = |key| -> Option<usize> { property(*cell, key).ok()?.unwrap_or("1").parse::<usize>().ok().filter(|n| *n > 0) };
            let w = span("gridSpan")?;
            let h = span("rowSpan")?;
            if horizontal || vertical {
                let (right, below, span_w, span_h) = occupied[r * width + c]?;
                if (horizontal, vertical) != (right, below)
                    || (w != 1 && (right || w != span_w))
                    || (h != 1 && (below || h != span_h)) { return None; }
                continue;
            }
            if occupied[r * width + c].is_some() { return None; }
            let end_r = r.checked_add(h).filter(|n| *n <= height)?;
            let end_c = c.checked_add(w).filter(|n| *n <= width)?;
            if h == 1 && w == 1 { continue; }
            for y in r..end_r { for x in c..end_c {
                let index = y * width + x;
                if occupied[index].is_some() { return None; }
                occupied[index] = Some((x > c, y > r, w, h));
            }}
            result.push(SourceMerge { row: r, column: c, rows: h, columns: w });
        }
    }
    Some(result)
}

#[cfg(test)]
#[test]
fn source_merge_rectangles_are_bounded_and_align_omitted_followers() {
    fn read(body: &str, w: usize, h: usize) -> Option<Vec<SourceMerge>> {
        let xml = format!(r#"<a:tbl xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">{body}</a:tbl>"#);
        let doc = roxmltree::Document::parse(&xml).ok()?;
        source_merges(doc.root_element(), w, h)
    }
    let valid = r#"<a:tr><a:tc gridSpan="2" rowSpan="2"/><a:tc hMerge="1"/></a:tr><a:tr><a:tc vMerge="1"/><a:tc hMerge="1" vMerge="1"/></a:tr>"#;
    assert_eq!(read(valid,2,2), Some(vec![SourceMerge {row:0,column:0,rows:2,columns:2}]));
    let explicit = valid.replace("hMerge=\"1\"/>", "hMerge=\"1\" rowSpan=\"2\"/>")
        .replace("<a:tc vMerge=\"1\"/>", "<a:tc vMerge=\"1\" gridSpan=\"2\"/>");
    assert_eq!(read(&explicit, 2, 2), read(valid, 2, 2));
    let compact = r#"<a:tr><a:tc gridSpan="2"/><a:tc/><a:tc gridSpan="2"/></a:tr>"#;
    assert_eq!(read(compact, 5, 1), Some(vec![
        SourceMerge {row:0,column:0,rows:1,columns:2},
        SourceMerge {row:0,column:3,rows:1,columns:2},
    ]));
    assert!(read(compact, 6, 1).is_none());
    let vertical = r#"<a:tr><a:tc rowSpan="2"/><a:tc/></a:tr><a:tr><a:tc/></a:tr>"#;
    assert_eq!(read(vertical, 2, 2), Some(vec![
        SourceMerge {row:0,column:0,rows:2,columns:1},
    ]));
    assert!(read(valid,1,2).is_none());
    assert!(read(r#"<a:tr><a:tc gridSpan="2"/><a:tc/></a:tr>"#,2,1).is_none());
    assert!(read(r#"<a:tr><a:tc hMerge="1"/></a:tr>"#,1,1).is_none());
    assert!(read(valid,101,2).is_none());
}
