//! A table shares one column grid across all rows. Resolve it against the
//! containing cell at display time, before zooming the page.
use super::*;

const MAX_COLUMNS: usize = 64;
const MAX_DEPTH: usize = 8;

#[derive(Clone, Copy)]
enum Width {
    Pixels(f32),
    Fraction(f32),
}

impl Width {
    fn read(node: Node<'_, '_>) -> Option<Self> {
        match attr(node, "type") {
            Some("pct") => {
                let value = attr(node, "w")?;
                let fraction = if let Some(percent) = value.strip_suffix('%') {
                    percent.parse::<f32>().ok()? / 100.
                } else {
                    value.parse::<u32>().ok()? as f32 / 5000.
                };
                (fraction.is_finite() && fraction > 0.).then_some(Self::Fraction(fraction.min(1.)))
            }
            Some("dxa") | None => number(node, "w")
                .filter(|v| *v > 0.)
                .map(|v| Self::Pixels(v.min(4096.))),
            _ => None,
        }
    }

    fn resolve(self, space: f32) -> f32 {
        match self {
            Self::Pixels(px) => px,
            Self::Fraction(f) => space * f,
        }
    }
}

pub(super) struct Grid {
    columns: Vec<Option<Width>>,
    preferred: Option<Width>,
    indent: f32,
    alignment: f32,
}

impl Grid {
    fn read(node: Node<'_, '_>) -> Result<Self> {
        let props = child(node, "tblPr");
        let alignment = match props.and_then(|p| child(p, "jc")).and_then(|v| attr(v, "val")) {
            Some("center") => 0.5,
            Some("end" | "right") => 1.,
            _ => 0.,
        };
        let indent = match props.and_then(|p| child(p, "tblInd")).and_then(Width::read) {
            Some(Width::Pixels(v)) if alignment == 0. => v,
            _ => 0.,
        };
        let columns: Vec<_> = child(node, "tblGrid").into_iter()
            .flat_map(|v| v.children())
            .filter(|n| is(*n, W, "gridCol"))
            .take(MAX_COLUMNS + 1)
            .map(Width::read)
            .collect();
        if columns.len() > MAX_COLUMNS { return Err(LAYOUT_LIMIT); }
        Ok(Self {
            columns,
            preferred: props.and_then(|p| child(p, "tblW")).and_then(Width::read),
            indent,
            alignment,
        })
    }

    fn ensure_columns(&mut self, end: usize) -> Result<()> {
        if end > MAX_COLUMNS { return Err(LAYOUT_LIMIT); }
        if end > self.columns.len() { self.columns.resize(end, None); }
        Ok(())
    }

    // A merged cell is not evidence of equal widths in its underlying grid.
    // Prefer a later unmerged cell when the document has no explicit grid.
    fn observe(&mut self, start: usize, span: usize, tc: Node<'_, '_>) -> Result<()> {
        self.ensure_columns(start + span)?;
        if span == 1 && self.columns[start].is_none() {
            self.columns[start] = child(tc, "tcPr").and_then(|p| child(p, "tcW")).and_then(Width::read);
        }
        Ok(())
    }

    pub(super) fn positions(&self, available: f32) -> Vec<f32> {
        let indent = self.indent.min(available);
        let room = available - indent;
        let requested = self.preferred.map_or(room, |w| w.resolve(available).min(room));
        let mut widths: Vec<f32> = self.columns.iter()
            .map(|w| w.map_or(0., |w| w.resolve(requested)))
            .collect();
        let measured = widths.iter().sum::<f32>();
        let missing = widths.iter().filter(|&&v| v == 0.).count();
        if missing > 0 {
            let fill = if measured < requested {
                (requested - measured) / missing as f32
            } else {
                measured / (widths.len() - missing).max(1) as f32
            };
            for w in &mut widths {
                if *w == 0. { *w = fill; }
            }
        }
        let total = widths.iter().sum::<f32>();
        let target = if self.preferred.is_some() { requested } else { total.min(room) };
        let mut x = indent + (room - target) * self.alignment;
        let mut edges = Vec::with_capacity(widths.len() + 1);
        edges.push(x);
        for width in widths {
            if total > 0. { x += width / total * target; }
            edges.push(x.min(available));
        }
        edges
    }
}

fn count(props: Option<Node<'_, '_>>, name: &str, default: usize) -> Result<usize> {
    let Some(node) = props.and_then(|p| child(p, name)) else { return Ok(default) };
    attr(node, "val").and_then(|v| v.parse::<usize>().ok())
        .filter(|&n| n <= MAX_COLUMNS && (n != 0 || name != "gridSpan"))
        .ok_or(LAYOUT_LIMIT)
}

// Exact row heights clip overflowing cell content; auto/at-least rows grow.
fn row_height(props: Option<Node<'_, '_>>) -> (f32, bool, bool) {
    let Some(height)=props.and_then(|p|child(p,"trHeight")) else {return (0.,false,false)};
    if attr(height,"hRule")==Some("auto") {return (0.,false,false);}
    let Some(value)=number(height,"val") else {return (0.,false,true)};
    let unsupported=value<0. || value>2400. || !matches!(attr(height,"hRule"),None|Some("atLeast"|"exact"));
    (value.clamp(0.,2400.),attr(height,"hRule")==Some("exact") && !unsupported,unsupported)
}

// Only cross authored containers. A descendant scan would promote nested
// rows to the outer table or expose edits and content-control metadata.
fn authored<'a, 'i>(
    node: Node<'a, 'i>, names: &[&str], limit: usize,
) -> Result<Vec<Node<'a, 'i>>> {
    fn collect<'a, 'i>(
        node: Node<'a, 'i>, names: &[&str], limit: usize,
        depth: usize, out: &mut Vec<Node<'a, 'i>>,
    ) -> Result<()> {
        if depth > 16 { return Err(LAYOUT_LIMIT); }
        for n in node.children().filter(Node::is_element) {
            if names.iter().any(|name| is(n, W, name)) {
                if is(n, W, "tr") && child(n, "trPr").and_then(|p| child(p, "del")).is_some()
                    || is(n, W, "tc") && child(n, "tcPr").and_then(|p| child(p, "cellDel")).is_some()
                { continue; }
                if out.len() == limit { return Err(LAYOUT_LIMIT); }
                out.push(n);
            } else if is(n, W, "sdt") {
                if let Some(content) = child(n, "sdtContent") {
                    collect(content, names, limit, depth + 1, out)?;
                }
            } else if ["customXml", "sdtContent", "ins", "moveTo"].iter().any(|name| is(n, W, name)) {
                collect(n, names, limit, depth + 1, out)?;
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    collect(node, names, limit, 0, &mut out)?;
    Ok(out)
}

impl Reader<'_> {
    pub(super) fn table(&mut self, node: Node<'_, '_>) -> Result<Block> {
        self.table_at(node, 1)
    }

    fn table_at(&mut self, node: Node<'_, '_>, depth: usize) -> Result<Block> {
        if depth > MAX_DEPTH { return Err(LAYOUT_LIMIT); }
        self.budget.check()?;
        let mut geometry = Grid::read(node)?;
        let grid = table::Grid::read(node, &self.styles);
        let mut rows = Vec::new();
        let mut marks = Vec::new();
        let source_rows = authored(node, &["tr"], 256)?;
        for (i, &row) in source_rows.iter().enumerate() {
            self.budget.check()?;
            let props = child(row, "trPr");
            let (height, exact_height, height_unsupported) = row_height(props);
            if height_unsupported {self.omissions.insert("unsupported table row height");}
            let mut column = count(props, "gridBefore", 0)?;
            let after = count(props, "gridAfter", 0)?;
            let source_cells = authored(row, &["tc"], MAX_COLUMNS)?;
            let mut cells = Vec::new();
            let mut cell_marks = Vec::new();
            for (j, &cell) in source_cells.iter().enumerate() {
                self.items += 1;
                if self.items > 20_000 { return Err(LAYOUT_LIMIT); }
                let props = child(cell, "tcPr");
                let columns = count(props, "gridSpan", 1)?;
                geometry.observe(column, columns, cell)?;
                let (paint, appearance) = grid.cell(
                    cell, rows.len(), column, i + 1 == source_rows.len(),
                    j + 1 == source_cells.len() && after == 0, height, exact_height,
                );
                cell_marks.push(table::merge(props));
                if let Some(props) = props {
                    if child(props, "textDirection").is_some_and(|v| attr(v, "val") != Some("lrTb")) {
                        self.omissions.insert("vertical table text");
                    }
                }
                let mut blocks = Vec::new();
                for item in authored(cell, &["p", "tbl"], 1024)? {
                    self.budget.check()?;
                    self.items += 1;
                    if self.items > 20_000 { return Err(LAYOUT_LIMIT); }
                    if is(item, W, "tbl") {
                        blocks.push(self.table_at(item, depth + 1)?);
                    } else {
                        let mut span = self.paragraph(item, Some(&paint))?;
                        if span.len() != 1 { return Err(LAYOUT_LIMIT); }
                        blocks.push(Block::Text(span.remove(0)));
                    }
                }
                cells.push(Cell { blocks, column, columns, appearance });
                column += columns;
            }
            geometry.ensure_columns(column + after)?;
            rows.push(cells);
            marks.push(cell_marks);
        }
        // Keep empty rows until after validation so a chain cannot cross a gap.
        if !table::resolve_merges(&mut rows, &marks) {
            self.omissions.insert("vertical cell merging");
        }
        rows.retain(|row| !row.is_empty());
        Ok(Block::Table { geometry, rows, top_border: grid.top() })
    }
}

#[cfg(test)]
mod exact_row_height_tests {
    use super::*;
    fn height(rule: &str) -> (f32,bool,bool) {
        let xml=format!(r#"<w:trPr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:trHeight {rule}/></w:trPr>"#);
        let doc=roxmltree::Document::parse(&xml).unwrap();
        row_height(Some(doc.root_element()))
    }
    #[::core::prelude::v1::test]
    fn exact_rows_are_fixed_while_at_least_and_auto_can_grow() {
        assert_eq!(height(r#"w:val="300" w:hRule="exact""#),(20.,true,false));
        assert_eq!(height(r#"w:val="300" w:hRule="atLeast""#),(20.,false,false));
        assert_eq!(height(r#"w:val="300" w:hRule="auto""#),(0.,false,false));
        assert_eq!(height(r#"w:val="0" w:hRule="exact""#),(0.,true,false));
        assert_eq!(height(r#"w:val="bad" w:hRule="exact""#),(0.,false,true));
        assert_eq!(height(r#"w:val="90000" w:hRule="exact""#),(2400.,false,true));
    }
}
