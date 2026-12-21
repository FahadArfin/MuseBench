//! Resolve the authored table style, banding, edge cells and direct overrides.
use super::*;

type Line = (u32, f32);
const TOP: usize = 0;
const RIGHT: usize = 1;
const BOTTOM: usize = 2;
const LEFT: usize = 3;
const HORIZONTAL: usize = 4;
const VERTICAL: usize = 5;

fn stroke(n: Node<'_, '_>) -> Option<Option<Line>> {
    if matches!(attr(n, "val")?, "none" | "nil") {
        return Some(None);
    }
    let color = attr(n, "color").and_then(style::hex_color).unwrap_or(0);
    let weight = attr(n, "sz").and_then(|v| v.parse::<u16>().ok())
        .map_or(1., |v| f32::from(v) / 6.).clamp(0.25, 16.);
    Some(Some((color, weight)))
}

#[derive(Clone, Copy, Default)]
enum Alignment {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Default)]
pub(super) struct Paint {
    pub(super) run: Format,
    pub(super) para: Format,
    fill: Option<Option<u32>>,
    align: Option<Alignment>,
    margins: [Option<f32>; 4],
    // A direct cell edge overrides the shared outer border or interior rule.
    borders: [Option<Option<Line>>; 6],
    edges: [Option<Option<Line>>; 4],
}

fn edge(n: Node<'_, '_>) -> Option<usize> {
    match n.tag_name().name() {
        "top" => Some(TOP),
        "right" | "end" => Some(RIGHT),
        "bottom" => Some(BOTTOM),
        "left" | "start" => Some(LEFT),
        "insideH" => Some(HORIZONTAL),
        "insideV" => Some(VERTICAL),
        _ => None,
    }
}

impl Paint {
    fn read(node: Node<'_, '_>) -> Self {
        let mut result = Self {
            run: Format::run(child(node, "rPr")),
            para: Format::para(child(node, "pPr")),
            ..Self::default()
        };
        if let Some(props) = child(node, "tblPr") {
            result.props(props, false);
        }
        if let Some(props) = child(node, "tcPr") {
            result.props(props, true);
        }
        result
    }
    fn props(&mut self, props: Node<'_, '_>, cell: bool) {
        if let Some(fill) = style::shading(props) {
            self.fill = Some(fill);
        }
        if let Some(align) = child(props, "vAlign").and_then(|v| attr(v, "val")) {
            self.align = Some(match align {
                "center" => Alignment::Middle,
                "bottom" => Alignment::Bottom,
                _ => Alignment::Top,
            });
        }
        if let Some(margin) = child(props, if cell { "tcMar" } else { "tblCellMar" }) {
            for node in margin.children().filter(Node::is_element) {
                let Some(i) = edge(node).filter(|i| *i < 4) else { continue };
                if !is(node, W, node.tag_name().name()) { continue; }
                match attr(node, "type") {
                    Some("nil") => self.margins[i] = Some(0.),
                    Some("dxa") | None => {
                        if let Some(width) = number(node, "w") {
                            self.margins[i] = Some(width.clamp(0., 480.));
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(borders) = child(props, if cell { "tcBorders" } else { "tblBorders" }) {
            for node in borders.children().filter(Node::is_element) {
                let Some(i) = edge(node) else { continue };
                if !is(node, W, node.tag_name().name()) { continue; }
                let Some(line) = stroke(node) else { continue };
                if cell && i < 4 {
                    self.edges[i] = Some(line);
                } else {
                    self.borders[i] = Some(line);
                }
            }
        }
    }
    fn overlay(&mut self, next: &Self) {
        self.run.overlay(&next.run);
        self.para.overlay(&next.para);
        self.fill = next.fill.or(self.fill);
        self.align = next.align.or(self.align);
        for i in 0..4 {
            self.margins[i] = next.margins[i].or(self.margins[i]);
            self.edges[i] = next.edges[i].or(self.edges[i]);
        }
        for i in 0..6 {
            self.borders[i] = next.borders[i].or(self.borders[i]);
        }
    }
}

#[derive(Default)]
pub(super) struct Theme {
    base: Paint,
    rules: BTreeMap<String, Paint>,
    row_band: Option<usize>,
    column_band: Option<usize>,
}

fn band(n: Node<'_, '_>, key: &str) -> Option<usize> {
    attr(child(n, key)?, "val")?.parse::<usize>().ok().map(|n| n.clamp(1, 256))
}

impl Theme {
    pub(super) fn parse(n: Node<'_, '_>) -> Self {
        let props = child(n, "tblPr");
        let mut result = Self {
            base: Paint::read(n),
            row_band: props.and_then(|p| band(p, "tblStyleRowBandSize")),
            column_band: props.and_then(|p| band(p, "tblStyleColBandSize")),
            ..Self::default()
        };
        for rule in n.children().filter(|v| is(*v, W, "tblStylePr")) {
            if let Some(kind) = attr(rule, "type").filter(|k| matches!(*k,
                "wholeTable" | "firstRow" | "lastRow" | "firstCol" | "lastCol"
                | "band1Vert" | "band2Vert" | "band1Horz" | "band2Horz"
                | "neCell" | "nwCell" | "seCell" | "swCell"))
            {
                result.rules.insert(kind.to_owned(), Paint::read(rule));
            }
        }
        result
    }
    pub(super) fn overlay(&mut self, next: &Self) {
        self.base.overlay(&next.base);
        for (k, rule) in &next.rules {
            self.rules.entry(k.clone()).or_default().overlay(rule);
        }
        self.row_band = next.row_band.or(self.row_band);
        self.column_band = next.column_band.or(self.column_band);
    }
}

pub(super) struct Grid {
    theme: Theme,
    direct: Paint,
    first_row: bool,
    last_row: bool,
    first_col: bool,
    last_col: bool,
    rows: bool,
    columns: bool,
}
impl Grid {
    pub(super) fn read(n: Node<'_, '_>, styles: &Styles) -> Self {
        let props = child(n, "tblPr");
        let id = props.and_then(|p| child(p, "tblStyle")).and_then(|v| attr(v, "val"));
        let mut theme = styles.table(id);
        let mut direct = Paint::default();
        if let Some(p) = props {
            direct.props(p, false);
            theme.row_band = band(p, "tblStyleRowBandSize").or(theme.row_band);
            theme.column_band = band(p, "tblStyleColBandSize").or(theme.column_band);
        }
        let look = props.and_then(|p| child(p, "tblLook"));
        let bits = look.and_then(|l| attr(l, "val"))
            .and_then(|s| u16::from_str_radix(s, 16).ok()).unwrap_or(0);
        let flag = |key, mask: u16| look.and_then(|l| attr(l, key))
            .map_or(bits & mask != 0, |v| matches!(v, "1" | "true" | "on"));
        Self {
            theme, direct,
            first_row: flag("firstRow", 0x0020), last_row: flag("lastRow", 0x0040),
            first_col: flag("firstColumn", 0x0080), last_col: flag("lastColumn", 0x0100),
            rows: !flag("noHBand", 0x0200), columns: !flag("noVBand", 0x0400),
        }
    }
    pub(super) fn top(&self) -> Option<Line> {
        self.direct.borders[TOP].or(self.theme.base.borders[TOP]).flatten()
    }
    pub(super) fn cell(
        &self, cell: Node<'_, '_>, row: usize, col: usize, bottom: bool, right: bool, height: f32, exact_height: bool,
    ) -> (Paint, Appearance) {
        let mut paint = self.theme.base.clone();
        let mut apply = |kind: &str| {
            if let Some(rule) = self.theme.rules.get(kind) {
                paint.overlay(rule);
            }
        };
        let first_row = row == 0 && self.first_row;
        let last_row = bottom && self.last_row;
        let first_col = col == 0 && self.first_col;
        let last_col = right && self.last_col;
        apply("wholeTable");
        if self.columns && !first_col && !last_col {
            let band = col.saturating_sub(usize::from(self.first_col)) / self.theme.column_band.unwrap_or(1);
            apply(if band % 2 == 0 { "band1Vert" } else { "band2Vert" });
        }
        if self.rows && !first_row && !last_row {
            let band = row.saturating_sub(usize::from(self.first_row)) / self.theme.row_band.unwrap_or(1);
            apply(if band % 2 == 0 { "band1Horz" } else { "band2Horz" });
        }
        if first_col { apply("firstCol"); }
        if last_col { apply("lastCol"); }
        if first_row { apply("firstRow"); }
        if last_row { apply("lastRow"); }
        if first_row && first_col { apply("nwCell"); }
        if first_row && last_col { apply("neCell"); }
        if last_row && first_col { apply("swCell"); }
        if last_row && last_col { apply("seCell"); }
        paint.overlay(&self.direct);
        if let Some(props) = child(cell, "tcPr") {
            paint.props(props, true);
        }
        let mut lines = [
            if row == 0 { paint.borders[TOP] } else { paint.borders[HORIZONTAL] },
            if right { paint.borders[RIGHT] } else { None },
            if bottom { paint.borders[BOTTOM] } else { None },
            if col == 0 { paint.borders[LEFT] } else { paint.borders[VERTICAL] },
        ];
        for (i, line) in lines.iter_mut().enumerate() {
            *line = paint.edges[i].or(*line);
        }
        let appearance = Appearance {
            placement: Placement::Normal,
            fill: paint.fill.flatten(),
            lines,
            margins: paint.margins,
            align: paint.align.unwrap_or_default(),
            height,
            exact_height,
        };
        (paint, appearance)
    }
}

#[derive(Default)]
pub(super) struct Appearance {
    pub(super) placement: Placement,
    fill: Option<u32>,
    lines: [Option<Option<Line>>; 4],
    margins: [Option<f32>; 4],
    align: Alignment,
    height: f32,
    exact_height: bool,
}
impl Appearance {
    pub(super) fn row_height(&self) -> f32 { self.height }

    pub(super) fn content_width(&self, width: f32) -> f32 {
        (width - self.margins[LEFT].unwrap_or(4.8) - self.margins[RIGHT].unwrap_or(4.8)).max(0.)
    }

    pub(super) fn apply(&self, mut cell: Stateful<Div>, scale: f32, top_border: Option<Line>) -> Stateful<Div> {
        if let Some(color) = self.fill {
            cell = cell.bg(rgb(color));
        }
        let [top, right, bottom, left] = self.margins;
        cell = cell.relative().min_h(px(self.height * scale));
        if self.exact_height {cell = cell.h(px(self.height * scale)).overflow_hidden();}
        cell = cell.pt(px(top.unwrap_or(0.) * scale)).pb(px(bottom.unwrap_or(0.) * scale))
            .pl(px(left.unwrap_or(4.8) * scale)).pr(px(right.unwrap_or(4.8) * scale));
        cell = match self.align {
            Alignment::Top => cell,
            Alignment::Middle => cell.justify_center(),
            Alignment::Bottom => cell.justify_end(),
        };
        for (i, line) in self.lines.iter().enumerate() {
            let Some((color, weight)) = line.unwrap_or(if i == TOP { top_border } else { None }) else { continue };
            let stroke = div().absolute().bg(rgb(color));
            let size = px(weight * scale);
            cell = cell.child(match i {
                TOP => stroke.left_0().top_0().w_full().h(size),
                RIGHT => stroke.right_0().top_0().h_full().w(size),
                BOTTOM => stroke.left_0().bottom_0().w_full().h(size),
                _ => stroke.left_0().top_0().h_full().w(size),
            });
        }
        cell
    }
}

/// A fixed-height rectangle is painted once. For auto-height rows, keep a
/// continuous background and sides while allowing each row to grow naturally.
#[derive(Clone, Copy, Default)]
pub(super) enum Placement {
    #[default]
    Normal,
    FixedAnchor { first: f32 },
    Spacer,
    Continuation,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Merge { None, Start, Continue, Unsupported }

pub(super) fn merge(props: Option<Node<'_, '_>>) -> Merge {
    let Some(props) = props else { return Merge::None };
    let mut marks = props.children().filter(|n| is(*n, W, "vMerge"));
    let Some(mark) = marks.next() else { return Merge::None };
    if marks.next().is_some() { return Merge::Unsupported; }
    match attr(mark, "val") {
        Some("restart") => Merge::Start,
        None | Some("continue") => Merge::Continue,
        _ => Merge::Unsupported,
    }
}

// Never conceal text, notes, drawings, or nested tables in an unexpected
// continuation. Validate the full chain before changing its appearance.
pub(super) fn resolve_merges(rows: &mut [Vec<Cell>], marks: &[Vec<Merge>]) -> bool {
    let mut pending = BTreeMap::<usize, usize>::new();
    let mut chains: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut complete = true;
    for (r, cells) in rows.iter().enumerate() {
        let mut next = BTreeMap::new();
        for (j, cell) in cells.iter().enumerate() {
            let key = cell.column;
            match marks[r][j] {
                Merge::None => {}
                Merge::Unsupported => complete = false,
                Merge::Start => {
                    next.insert(key, chains.len());
                    chains.push(vec![(r, j)]);
                }
                Merge::Continue => {
                    let Some(&chain) = pending.get(&key) else {
                        complete = false;
                        continue;
                    };
                    next.insert(key, chain);
                    chains[chain].push((r, j));
                }
            }
        }
        pending = next;
    }
    for chain in chains {
        if chain.len() < 2 { continue; }
        let (r, c) = chain[0];
        let anchor = &rows[r][c];
        let mut fixed = anchor.appearance.exact_height;
        let first = anchor.appearance.height;
        let mut height = first;
        let mut valid = true;
        for &(i, j) in &chain[1..] {
            let other = &rows[i][j];
            valid &= other.columns == anchor.columns && other.blocks.iter().all(|b| {
                matches!(b, Block::Text(p) if p.items.iter().all(|item| matches!(item, Item::Text(t, _) if t.is_empty())))
            });
            fixed &= other.appearance.exact_height;
            height += other.appearance.height;
        }
        if !valid || (!fixed && (anchor.appearance.exact_height
            || !matches!(anchor.appearance.align, Alignment::Top))) {
            complete = false;
            continue;
        }
        let (last_r, last_c) = chain[chain.len() - 1];
        let bottom = rows[last_r][last_c].appearance.lines[BOTTOM];
        let fill = anchor.appearance.fill;
        let sides = (anchor.appearance.lines[LEFT], anchor.appearance.lines[RIGHT]);
        let head = &mut rows[r][c].appearance;
        if fixed {
            head.height = height;
            head.placement = Placement::FixedAnchor { first };
            head.lines[BOTTOM] = bottom.or(head.lines[BOTTOM]);
        } else {
            head.lines[BOTTOM] = Some(None);
        }
        for &(i, j) in &chain[1..] {
            let part = &mut rows[i][j].appearance;
            if fixed {
                part.placement = Placement::Spacer;
            } else {
                part.placement = Placement::Continuation;
                part.fill = fill;
                part.lines[TOP] = Some(None);
                part.lines[LEFT] = sides.0;
                part.lines[RIGHT] = sides.1;
                if i != last_r { part.lines[BOTTOM] = Some(None); }
            }
        }
    }
    complete
}

#[cfg(test)]
mod vertical_merge_tests {
    use super::*;

    fn read(extra: &str, follower: &str, fixed: bool) -> Layout {
        let props = if fixed {
            r#"<w:trPr><w:trHeight w:val="300" w:hRule="exact"/></w:trPr>"#
        } else { "" };
        let doc = format!(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
          <w:body><w:tbl><w:tr>{props}<w:tc><w:tcPr><w:gridSpan w:val="2"/>
          <w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>Heading</w:t></w:r></w:p></w:tc></w:tr>
          {extra}<w:tr>{props}<w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr>
          <w:p>{follower}</w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#);
        let parts = Parts::from([("word/document.xml".to_owned(), doc.into_bytes())]);
        let budget = Deadline::new(Arc::new(std::sync::atomic::AtomicBool::new(true)));
        parse(&parts, &["Heading".into()], &budget).unwrap().unwrap()
    }

    fn cells(layout: &Layout) -> &[Vec<Cell>] {
        let Block::Table { rows, .. } = &layout.pages[0][0] else { panic!("missing table") };
        rows
    }

    #[::core::prelude::v1::test]
    fn word_viewer_vertical_merges_keep_fixed_and_auto_layouts() {
        let layout = read("", "", true);
        assert!(!layout.omissions.contains("vertical cell merging"));
        let rows = cells(&layout);
        assert_eq!(rows[0][0].columns, 2);
        assert!(matches!(rows[0][0].appearance.placement, Placement::FixedAnchor { first } if first == 20.));
        assert_eq!(rows[0][0].appearance.height, 40.);
        assert!(matches!(rows[1][0].appearance.placement, Placement::Spacer));
        let layout = read("", "", false);
        assert!(!layout.omissions.contains("vertical cell merging"));
        let rows = cells(&layout);
        assert_eq!(rows[0][0].appearance.lines[BOTTOM], Some(None));
        assert_eq!(rows[1][0].appearance.lines[TOP], Some(None));
        assert!(matches!(rows[1][0].appearance.placement, Placement::Continuation));
    }

    #[::core::prelude::v1::test]
    fn word_viewer_vertical_merges_preserve_conflicting_content_and_row_gaps() {
        let layout = read("", "<w:r><w:t>Keep me</w:t></w:r>", true);
        assert!(layout.omissions.contains("vertical cell merging"));
        let rows = cells(&layout);
        assert!(matches!(rows[1][0].appearance.placement, Placement::Normal));
        assert!(matches!(&rows[1][0].blocks[0], Block::Text(p)
            if matches!(&p.items[..], [Item::Text(t, _)] if t == "Keep me")));
        let layout = read("<w:tr/>", "", true);
        assert!(layout.omissions.contains("vertical cell merging"));
        assert!(matches!(cells(&layout)[0][0].appearance.placement, Placement::Normal));
    }
}
