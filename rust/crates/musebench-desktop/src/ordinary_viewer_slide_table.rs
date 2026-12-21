//! Authored DrawingML table grids share the same positioned slide viewport as the original shapes.
use super::*;

pub struct Table {
    widths: Vec<f32>,
    heights: Vec<f32>,
    pub(super) cells: Vec<Cell>,
    background: Option<u32>,
}

pub(super) struct Cell {
    pub row: usize,
    pub column: usize,
    pub rows: usize,
    pub columns: usize,
    pub rect: Rect,
    pub paragraphs: Vec<Paragraph>,
    pub fill: Option<u32>,
    opacity: f32,
    pub borders: [Option<(u32, f32)>; 4],
    margins: [f32; 4],
    anchor: String,
}

fn dimensions(lengths: impl Iterator<Item = Option<f32>>, scale: f32) -> Option<Vec<f32>> {
    let lengths: Vec<f32> = lengths.take(65).collect::<Option<_>>()?;
    if lengths.is_empty() || lengths.len() > 64 || lengths.iter().any(|n| *n <= 0.) {
        return None;
    }
    let result: Vec<_> = lengths.iter().map(|n| n * scale).collect();
    (result.iter().sum::<f32>() < 20_000.).then_some(result)
}

fn span(n: Node<'_, '_>, name: &str) -> Option<usize> {
    let value = n.attribute(name).unwrap_or("1").parse::<usize>().ok()?;
    (value > 0).then_some(value)
}

fn enabled(n: Option<Node<'_, '_>>, key: &str) -> bool {
    n.is_some_and(|n| {
        attr_bool(n, key)
            || child(n, A, key).is_some_and(|n| n.attribute("val").is_none() || attr_bool(n, "val"))
    })
}

fn style_sections<'a, 'i>(
    style: Node<'a, 'i>,
    options: Option<Node<'_, '_>>,
    r: usize,
    c: usize,
    rows: usize,
    cols: usize,
) -> Vec<Node<'a, 'i>> {
    let first_row = enabled(options, "firstRow");
    let first_col = enabled(options, "firstCol") && c == 0;
    let last_col = enabled(options, "lastCol") && c + 1 == cols;
    let last_row = enabled(options, "lastRow") && r + 1 == rows;
    let mut sections = Vec::new();
    let mut add = |name| {
        if let Some(s) = child(style, A, name) {
            sections.push(s)
        }
    };
    add("wholeTbl");
    if enabled(options, "bandRow") {
        if let Some(band) = r.checked_sub(usize::from(first_row)) {
            add(if band % 2 == 0 { "band1H" } else { "band2H" });
        }
    }
    if enabled(options, "bandCol") {
        add(if c % 2 == 0 { "band1V" } else { "band2V" });
    }
    if first_row && r == 0 {
        add("firstRow");
    }
    if last_row {
        add("lastRow");
    }
    if first_col {
        add("firstCol");
    }
    if last_col {
        add("lastCol");
    }
    if first_row && r == 0 && first_col {
        add("nwCell");
    }
    if first_row && r == 0 && last_col {
        add("neCell");
    }
    if last_row && first_col {
        add("swCell");
    }
    if last_row && last_col {
        add("seCell");
    }
    sections
}

fn set_fill(
    out: &mut Option<u32>,
    opacity: &mut f32,
    n: Node<'_, '_>,
    palette: &Palette,
    omissions: &mut BTreeSet<&'static str>,
) {
    if child(n, A, "noFill").is_some() {
        *out = None;
        *opacity = 1.;
    } else if let Some((c, a)) = palette.solid_alpha(n) {
        *out = Some(c);
        *opacity = a;
    } else if n.children().any(|c| {
        ["gradFill", "blipFill", "pattFill", "fillRef"]
            .iter()
            .any(|name| is(c, A, name))
    }) {
        omissions.insert("complex table fills");
    }
}

fn set_line(
    out: &mut Option<(u32, f32)>,
    n: Node<'_, '_>,
    palette: &Palette,
    omissions: &mut BTreeSet<&'static str>,
) {
    if child(n, A, "noFill").is_some() {
        *out = None;
        return;
    }
    if let Some(c) = palette.solid(n) {
        let width = (number(n, "w").unwrap_or(EMU_PER_PIXEL) / EMU_PER_PIXEL).clamp(0., 30.);
        *out = (width > 0.).then_some((c, width));
        if child(n, A, "prstDash").is_some_and(|x| x.attribute("val").is_some_and(|v| v != "solid"))
        {
            omissions.insert("table border dash patterns");
        }
    }
}

impl Table {
    pub(super) fn parse(
        table: Node<'_, '_>,
        transform: Transform,
        palette: &Palette,
        styles: &BTreeMap<String, Node<'_, '_>>,
        budget: usize,
        omissions: &mut BTreeSet<&'static str>,
    ) -> Option<Self> {
        let grid = child(table, A, "tblGrid")?;
        let widths = dimensions(
            grid.children()
                .filter(|n| is(*n, A, "gridCol"))
                .map(|n| number(n, "w")),
            transform.sx,
        )?;
        let rows: Vec<_> = table
            .children()
            .filter(|n| is(*n, A, "tr"))
            .take(65)
            .collect();
        let heights = dimensions(rows.iter().map(|&r| number(r, "h")), transform.sy)?;
        let count = widths.len().checked_mul(heights.len())?;
        if count > budget {
            return None;
        }
        let options = child(table, A, "tblPr");
        let style_id = options
            .and_then(|p| {
                if let Some(id) = child(p, A, "tableStyleId") {
                    id.text().or_else(|| id.attribute("val"))
                } else if let Some(style) = child(p, A, "tblStyle") {
                    style.attribute("val").or_else(|| style.text())
                } else {
                    p.attribute("tblStyle")
                }
            })
            .map(str::trim);
        let style = style_id.and_then(|id| styles.get(id).copied());
        if style_id.is_some_and(|id| !id.trim().is_empty()) && style.is_none() {
            omissions.insert("unavailable table style");
        }
        let background = style.and_then(|s| child(s, A, "tblBg")).and_then(|bg| {
            if let Some(reference) = child(bg, A, "fillRef") {
                let value = palette.table_background(reference);
                if value.is_none() {
                    omissions.insert("complex table background");
                }
                value
            } else {
                palette.solid(bg)
            }
        });
        let mut cells = Vec::new();
        let mut occupied = vec![None; count];
        for (row, tr) in rows.iter().enumerate() {
            let mut col = 0;
            for tc in tr.children().filter(|n| is(*n, A, "tc")) {
                let h = attr_bool(tc, "hMerge");
                let v = attr_bool(tc, "vMerge");
                if h || v {
                    if col >= widths.len() {
                        return None;
                    }
                    let (r, c) = occupied[row * widths.len() + col]?;
                    if (h && c >= col) || (v && r >= row) {
                        return None;
                    }
                    col += 1;
                    continue;
                }
                while col < widths.len() && occupied[row * widths.len() + col].is_some() {
                    col += 1;
                }
                let columns = span(tc, "gridSpan")?;
                let row_count = span(tc, "rowSpan")?;
                if col.checked_add(columns)? > widths.len()
                    || row.checked_add(row_count)? > heights.len()
                {
                    return None;
                }
                for rr in row..row + row_count {
                    for cc in col..col + columns {
                        if occupied[rr * widths.len() + cc]
                            .replace((row, col))
                            .is_some()
                        {
                            return None;
                        }
                    }
                }
                let rect = Rect {
                    x: widths[..col].iter().sum(),
                    y: heights[..row].iter().sum(),
                    w: widths[col..col + columns].iter().sum(),
                    h: heights[row..row + row_count].iter().sum(),
                };
                let mut fill = None;
                let mut opacity = 1.;
                let mut borders = [None; 4];
                let mut text = Style::default();
                if let Some(s) = style {
                    for section in style_sections(s, options, row, col, rows.len(), widths.len()) {
                        if let Some(tc_style) = child(section, A, "tcStyle") {
                            if let Some(f) = child(tc_style, A, "fill") {
                                set_fill(&mut fill, &mut opacity, f, palette, omissions);
                            }
                            if let Some(lines) = child(tc_style, A, "tcBdr") {
                                for (i, name) in
                                    ["left", "top", "right", "bottom"].iter().enumerate()
                                {
                                    let outer = [
                                        col == 0,
                                        row == 0,
                                        col + columns == widths.len(),
                                        row + row_count == rows.len(),
                                    ][i];
                                    let inside = if i == 0 || i == 2 {
                                        "insideV"
                                    } else {
                                        "insideH"
                                    };
                                    let edge = if outer {
                                        child(lines, A, name)
                                    } else {
                                        child(lines, A, inside).or_else(|| child(lines, A, name))
                                    };
                                    if let Some(line) = edge.and_then(|e| child(e, A, "ln")) {
                                        set_line(&mut borders[i], line, palette, omissions);
                                    }
                                }
                            }
                        }
                        if let Some(s) = child(section, A, "tcTxStyle") {
                            // The original chooses the most specific text-style section as a unit.
                            text = Style::default().overlay(Some(s), palette);
                            if let Some(color) = palette.color(s) {
                                text.color = color;
                            }
                            if let Some(font) = child(s, A, "font") {
                                text = text.overlay(Some(font), palette);
                            }
                            if text.font.is_none() {
                                text.font = child(s, A, "fontRef")
                                    .and_then(|f| f.attribute("idx"))
                                    .and_then(|key| match key {
                                        "major" => palette.major.clone(),
                                        "minor" => palette.minor.clone(),
                                        _ => None,
                                    });
                            }
                        }
                    }
                }
                let props = child(tc, A, "tcPr");
                if let Some(props) = props {
                    set_fill(&mut fill, &mut opacity, props, palette, omissions);
                    for (i, name) in ["lnL", "lnT", "lnR", "lnB"].iter().enumerate() {
                        if let Some(line) = child(props, A, name) {
                            set_line(&mut borders[i], line, palette, omissions);
                        }
                    }
                    if props.attribute("vert").is_some_and(|v| v != "horz") {
                        omissions.insert("vertical table text");
                    }
                }
                let margins = std::array::from_fn(|i| {
                    let n = props.and_then(|p| number(p, ["marL", "marT", "marR", "marB"][i]));
                    n.map(|v| (v / EMU_PER_PIXEL).clamp(0., 500.))
                        .unwrap_or([9.6, 4.8, 9.6, 4.8][i])
                });
                let paragraphs = child(tc, A, "txBody")
                    .map(|b| paragraphs(b, &text, palette))
                    .unwrap_or_default();
                let anchor = props
                    .and_then(|p| p.attribute("anchor"))
                    .unwrap_or("t")
                    .to_owned();
                cells.push(Cell {
                    row,
                    column: col,
                    rows: row_count,
                    columns,
                    rect,
                    paragraphs,
                    fill,
                    opacity,
                    borders,
                    margins,
                    anchor,
                });
                col += 1;
            }
            if occupied[row * widths.len()..(row + 1) * widths.len()]
                .iter()
                .any(Option::is_none)
            {
                return None;
            }
        }
        Some(Self {
            widths,
            heights,
            cells,
            background,
        })
    }

    pub(super) fn slots(&self) -> usize {
        self.widths.len() * self.heights.len()
    }
    pub(super) fn frame(&self, origin: Rect) -> Rect {
        Rect {
            w: self.widths.iter().sum(),
            h: self.heights.iter().sum(),
            ..origin
        }
    }
    pub(super) fn view(&self, frame: Div, index: usize, zoom: f32) -> Div {
        let mut table = div()
            .id(("ordinary.slide.table", index))
            .relative()
            .size_full()
            .role(Role::Table)
            .aria_label(format!(
                "Slide table, {} rows and {} columns",
                self.heights.len(),
                self.widths.len()
            ));
        if let Some(bg) = self.background {
            table = table.bg(rgb(bg));
        }
        for (row, height) in self.heights.iter().enumerate() {
            let y: f32 = self.heights[..row].iter().sum();
            let mut line = div()
                .id(("ordinary.slide.table.row", index * 1024 + row))
                .role(Role::Row)
                .absolute()
                .top(px(y * zoom))
                .left_0()
                .w_full()
                .h(px(*height * zoom));
            for cell in self.cells.iter().filter(|c| c.row == row) {
                let b = &cell.rect;
                let mut group = div()
                    .absolute()
                    .left(px(b.x * zoom))
                    .top_0()
                    .w(px(b.w * zoom))
                    .h(px(b.h * zoom))
                    .overflow_hidden();
                if let Some(fill) = cell.fill {
                    let mut color = rgb(fill);
                    color.a = cell.opacity;
                    group = group.bg(color);
                }
                let [l, t, r, bottom] = cell.margins;
                let mut text = div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .pl(px(l * zoom))
                    .pt(px(t * zoom))
                    .pr(px(r * zoom))
                    .pb(px(bottom * zoom));
                text = match cell.anchor.as_str() {
                    "ctr" => text.justify_center(),
                    "b" => text.justify_end(),
                    _ => text,
                };
                group = group.child(paint_paragraphs(text, &cell.paragraphs, zoom));
                for (i, edge) in cell.borders.iter().enumerate() {
                    if let Some((color, width)) = edge {
                        let w = px(width * zoom);
                        let border = div().absolute().bg(rgb(*color));
                        group = group.child(match i {
                            0 => border.left_0().top_0().h_full().w(w),
                            1 => border.left_0().top_0().w_full().h(w),
                            2 => border.right_0().top_0().h_full().w(w),
                            _ => border.left_0().bottom_0().w_full().h(w),
                        });
                    }
                }
                let label = format!(
                    "Table row {}, column {}, spanning {} by {}",
                    row + 1,
                    cell.column + 1,
                    cell.rows,
                    cell.columns
                );
                line = line.child(
                    group
                        .id((
                            "ordinary.slide.table.cell",
                            index * 4096 + row * 64 + cell.column,
                        ))
                        .role(Role::Cell)
                        .aria_label(label),
                );
            }
            table = table.child(line);
        }
        frame.child(table)
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
#[ignore = "uses the original browser renderer and a disposable Office document"]
fn original_drawingml_table_cells() {
    use super::super::super::{Content, Deadline, Snapshot};
    use sha2::{Digest, Sha256};
    let dir = std::path::PathBuf::from(std::env::var_os("MUSEBENCH_SLIDE_TABLE_FIXTURE").unwrap());
    let original: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("original.json")).unwrap()).unwrap();
    assert_eq!(
        format!(
            "{:x}",
            Sha256::digest(std::fs::read(dir.join("table.pptx")).unwrap())
        ),
        original["sha256"]
    );
    let budget = Deadline::new(Arc::new(std::sync::atomic::AtomicBool::new(true)));
    let open = |name: &str| {
        let doc =
            Snapshot::from_held(std::fs::File::open(dir.join(name)).unwrap(), &budget).unwrap();
        let Content::Office(deck) = doc.content else {
            panic!("expected slides")
        };
        deck
    };
    let deck = open("table.pptx");
    let layout = deck.layouts[0].as_ref().unwrap();
    assert!(layout.omissions.is_empty(), "{:?}", layout.omissions);
    let Object::Table { rect, data } = &layout.objects[0] else {
        panic!("expected positioned table")
    };
    let source = &original["original"];
    let close = |actual: f32, expected: &serde_json::Value| {
        assert!(
            (actual as f64 - expected.as_f64().unwrap()).abs() < 0.1,
            "{actual} vs {expected}"
        );
    };
    close(rect.x, &source["position"]["x"]);
    close(rect.y, &source["position"]["y"]);
    close(rect.w, &source["size"]["w"]);
    close(rect.h, &source["size"]["h"]);
    let cells = source["cells"].as_array().unwrap();
    assert_eq!(data.cells.len(), cells.len());
    let color = |c: u32| format!("rgb({}, {}, {})", c >> 16, c >> 8 & 255, c & 255);
    for (cell, expected) in data.cells.iter().zip(cells) {
        let text: String = cell
            .paragraphs
            .iter()
            .flat_map(|p| p.runs.iter())
            .map(|r| r.text.as_str())
            .collect();
        assert_eq!(text, expected["text"]);
        assert_eq!(
            serde_json::json!([cell.rows, cell.columns]),
            expected["span"]
        );
        for (index, v) in [cell.rect.x, cell.rect.y, cell.rect.w, cell.rect.h]
            .into_iter()
            .enumerate()
        {
            close(v, &expected["rect"][index]);
        }
        assert_eq!(color(cell.fill.unwrap()), expected["fill"]);
        if let Some((rgb, width)) = cell.borders[1] {
            assert_eq!(color(rgb), expected["border"][0]);
            assert_eq!(format!("{width}px"), expected["border"][1]);
        } else {
            assert_eq!("0px", expected["border"][1]);
        }
    }
    let oversized = open("oversized-grid.pptx");
    assert!(oversized.layouts[0].is_none());
    assert!(oversized.pages[0].contains("Merged heading"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
#[ignore = "compares all predefined styles with the original renderer in offline Chromium"]
fn original_predefined_drawingml_tables() {
    use super::super::super::{Content, Deadline, Snapshot};
    use sha2::{Digest, Sha256};
    let dir =
        std::path::PathBuf::from(std::env::var_os("MUSEBENCH_PREDEFINED_TABLE_FIXTURE").unwrap());
    let original: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("original.json")).unwrap()).unwrap();
    let file = dir.join("builtins.pptx");
    assert_eq!(
        format!("{:x}", Sha256::digest(std::fs::read(&file).unwrap())),
        original["sha256"]
    );
    let budget = Deadline::new(Arc::new(std::sync::atomic::AtomicBool::new(true)));
    let Content::Office(deck) = Snapshot::from_held(std::fs::File::open(file).unwrap(), &budget)
        .unwrap()
        .content
    else {
        panic!("expected slides")
    };
    let expected = original["tables"].as_array().unwrap();
    let mut count = 0;
    let mut issues = BTreeMap::<&str, usize>::new();
    let mut examples = Vec::new();
    let report = |key: &'static str,
                  ok: bool,
                  label: String,
                  issues: &mut BTreeMap<&str, usize>,
                  examples: &mut Vec<String>| {
        if !ok {
            let total = issues.entry(key).or_default();
            *total += 1;
            if *total <= 3 {
                examples.push(format!("{key}: {label}"));
            }
        }
    };
    let css = |color: Option<u32>, alpha: f32| match color {
        None => "rgba(0, 0, 0, 0)".to_string(),
        Some(c) if alpha < 1. => format!(
            "rgba({}, {}, {}, {})",
            c >> 16,
            c >> 8 & 255,
            c & 255,
            alpha
        ),
        Some(c) => format!("rgb({}, {}, {})", c >> 16, c >> 8 & 255, c & 255),
    };
    for layout in deck.layouts.iter().map(|p| p.as_ref().unwrap()) {
        assert!(layout.omissions.is_empty(), "{:?}", layout.omissions);
        for obj in &layout.objects {
            let Object::Table { data, .. } = obj else {
                continue;
            };
            let reference = &expected[count];
            report(
                "background",
                css(data.background, 1.) == reference["background"],
                format!("{count} {:?} {}", data.background, reference["background"]),
                &mut issues,
                &mut examples,
            );
            assert_eq!(data.cells.len(), 16);
            for (i, (cell, orig)) in data
                .cells
                .iter()
                .zip(reference["cells"].as_array().unwrap())
                .enumerate()
            {
                let run = &cell.paragraphs[0].runs[0];
                assert_eq!(run.text, orig["value"]);
                for (key, actual, expected) in [
                    (
                        "fill",
                        css(cell.fill, cell.opacity),
                        orig["bg"].as_str().unwrap(),
                    ),
                    (
                        "text",
                        css(Some(run.style.color), 1.),
                        orig["ink"].as_str().unwrap(),
                    ),
                ] {
                    report(
                        key,
                        actual == expected,
                        format!("{count}/{i} {actual} vs {expected}"),
                        &mut issues,
                        &mut examples,
                    );
                }
                report(
                    "bold",
                    Some(run.style.bold) == orig["bold"].as_bool(),
                    format!("{count}/{i} {:?} vs {}", run.style.bold, orig["bold"]),
                    &mut issues,
                    &mut examples,
                );
                for j in 0..4 {
                    let orig = &orig["borders"][j];
                    let width = orig[1].as_f64().unwrap() as f32;
                    let good = match cell.borders[j] {
                        None => width == 0.,
                        Some((rgb, w)) => {
                            width > 0. && (width - w).abs() <= 1. && css(Some(rgb), 1.) == orig[0]
                        }
                    };
                    report(
                        "border",
                        good,
                        format!("{count}/{i}/{j} {:?} vs {orig}", cell.borders[j]),
                        &mut issues,
                        &mut examples,
                    );
                }
            }
            count += 1;
        }
    }
    assert_eq!(count, 74);
    assert!(issues.is_empty(), "{issues:?}: {examples:?}");
}
