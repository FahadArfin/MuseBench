//! Convert slide objects in drawing order, preserving the Work v2 schema.
use super::*;
#[path = "ordinary_startup_work_pptx_tables.rs"]
mod tables;

fn text(body: Node<'_, '_>, max: usize, defaults: lists::Defaults, plain: bool) -> Result<(String, bool)> {
    let mut text = String::new();
    let mut marked = String::new();
    let mut list = lists::Lists::new(body, defaults);
    let mut changed = false;
    for (i, p) in super::compat::elements(body).filter(|n| is(*n, A, "p")).enumerate() {
        if i > 0 {
            text.push('\n');
        }
        let start = text.len();
        if plain {
            let level = child(p, A, "pPr").and_then(|props| props.attribute("lvl"))
                .and_then(|value| value.parse::<usize>().ok()).unwrap_or(0).min(8);
            text.push_str(&"\t".repeat(level));
        }
        for run in super::compat::elements(p) {
            if is(run, A, "br") {
                text.push('\n');
            } else if is(run, A, "r") || is(run, A, "fld") {
                for piece in super::compat::elements(run).filter(|n| is(*n, A, "t")) {
                    for part in piece.children().filter(Node::is_text) {
                        let value = part.text().unwrap_or_default();
                        if text.len() + value.len() > max * 4 {
                            return Err(LIMIT);
                        }
                        text.push_str(value);
                    }
                }
            }
        }
        if text.len() > max * 4 {
            return Err(LIMIT);
        }
        // Labels apply to a whole paragraph, including its manual line breaks.
        // Never create visible bullets for empty placeholder paragraphs.
        if marked.len() <= max * 4 {
            if i > 0 {
                marked.push('\n');
            }
            let paragraph = &text[start..];
            if !plain && !paragraph.trim().is_empty() {
                if let Some(prefix) = list.prefix(p) {
                    changed = true;
                    marked.push_str(&prefix);
                }
            }
            marked.push_str(paragraph);
        }
    }
    if text.encode_utf16().count() > max {
        return Err(LIMIT);
    }
    // Extra list glyphs must not turn a formerly valid text box into an
    // oversized object or truncate its original contents.
    if changed && marked.len() <= max * 4 && marked.encode_utf16().count() <= max {
        Ok((marked, true))
    } else {
        Ok((text, false))
    }
}

// Preserve independent DrawingML fill and line coverage. Work supports CSS
// alpha in each paint, while node opacity would apply to both at once.
fn paint_coverage(color: String, coverage: Option<f64>) -> String {
    if color.starts_with('#') && color.len() == 7 && coverage.is_some_and(|a| a < 1.) {
        let alpha = (coverage.unwrap_or(1.).clamp(0., 1.) * 255.).round() as u8;
        format!("{color}{alpha:02X}")
    } else {
        color
    }
}

fn style(
    shape: Node<'_, '_>,
    is_text: bool,
    template: &Template,
    font: &TextStyle,
    placement: &transforms::Placement,
) -> (Value, f64) {
    let props = child(shape, P, "spPr");
    let line = props.and_then(|p| child(p, A, "ln"));
    let refs = child(shape, P, "style");
    let palette = &template.palette;
    let mut source = props;
    if props.is_some_and(|p| child(p, A, "grpFill").is_some()) {
        source = shape
            .ancestors()
            .filter(|n| is(*n, P, "grpSp"))
            .filter_map(|group| child(group, P, "grpSpPr"))
            .find(|p| child(*p, A, "grpFill").is_none());
    }
    let (fill, fill_alpha) = palette.paint(source, refs.and_then(|n| child(n, A, "fillRef")));
    let (stroke, stroke_alpha) = palette.paint(line, refs.and_then(|n| child(n, A, "lnRef")));
    let width = line.and_then(|l| number(l, "w")).map(|w| w / EMU).unwrap_or(if stroke == "transparent" {
        0.
    } else {
        1.
    });
    let width = (width * placement.stroke_scale).clamp(0., 1000.);
    // Text opacity controls the label; an extracted text frame has separate
    // per-paint coverage. Plain shapes likewise keep both coverages independent.
    let opacity = if is_text { font.alpha.unwrap_or(1.) } else { 1. };
    (
        json!({
            "fill":paint_coverage(fill, fill_alpha), "stroke":paint_coverage(stroke, stroke_alpha),
            "strokeWidth":width, "fontFamily":font.family,
            "fontSize":(font.size * placement.font_scale * font.layout.font_scale.unwrap_or(1.)).clamp(1., 2000.),
            "fontWeight":if font.bold { 700 } else { 400 },
            "fontStyle":if font.italic { "italic" } else { "normal" },
            "textAlign":font.align, "color":font.color,
        }),
        opacity,
    )
}

// Use cached chart values only. Nothing opens a backing workbook or evaluates
// formulas. Missing, sparse or conflicting points cannot shift another label.
fn points(parent: Node<'_, '_>) -> Option<Vec<String>> {
    let mut entries = BTreeMap::new();
    for point in super::compat::descendants(parent).filter(|n| is(*n, C, "pt")) {
        let idx = point.attribute("idx")?.parse::<usize>().ok()?;
        let value = child(point, C, "v")?.text().unwrap_or_default();
        if idx >= 1000 || value.encode_utf16().count() > 1000 || entries.insert(idx, value).is_some() {
            return None;
        }
    }
    if entries.is_empty() || entries.keys().copied().ne(0..entries.len()) {
        return None;
    }
    if let Some(total) = super::compat::descendants(parent).find(|n| is(*n, C, "ptCount")) {
        if total.attribute("val")?.parse::<usize>().ok()? != entries.len() {
            return None;
        }
    }
    Some(entries.values().map(|v| (*v).to_owned()).collect())
}

fn chart(root: Node<'_, '_>) -> Option<(Value, f64)> {
    if !is(root, C, "chartSpace") {
        return None;
    }
    let chart = child(root, C, "chart")?;
    let plot = child(chart, C, "plotArea")?;
    // Use the same bounded projection as Word for complete chart caches.
    // Keep the legacy parser only for simple single-series slides, which
    // may omit ptCount or use compatibility wrappers and a wider range.
    if let Some(spec) = super::super::docx::charts::project_data(root, &BTreeMap::new(), true) {
        return Some(spec);
    }
    let mut series = super::compat::descendants(plot).filter(|n| is(*n, C, "ser"));
    let ser = series.next()?;
    if series.next().is_some() {
        return None;
    }
    let parent = ser.ancestors().skip(1).find(|n| n.tag_name().namespace() != Some(compat::MC))?;
    let kind = if is(parent, C, "barChart") {
        match child(parent, C, "barDir").and_then(|n| n.attribute("val")).unwrap_or("col") {
            "col" => "bar",
            "bar" => "horizontalBar",
            _ => return None,
        }
    } else if is(parent, C, "lineChart") {
        "line"
    } else {
        return None;
    };
    let mut groups = super::compat::elements(parent).filter(|n| is(*n, C, "grouping"));
    if let Some(group) = groups.next() {
        let expected = if kind == "line" { "standard" } else { "clustered" };
        if group.attribute("val") != Some(expected) || groups.next().is_some() {
            return None;
        }
    }
    let labels = points(child(ser, C, "cat")?)?;
    let raw = points(child(ser, C, "val")?)?;
    if raw.len() != labels.len() {
        return None;
    }
    let values = raw
        .iter()
        .map(|v| v.trim().parse::<f64>().ok().filter(|n| n.is_finite() && n.abs() <= 1e100))
        .collect::<Option<Vec<_>>>()?;
    let mut out = json!({"type":kind, "labels":labels, "values":values});
    if let Some(title) = child(chart, C, "title")
        .and_then(|n| child(n, C, "tx"))
        .and_then(|n| child(n, C, "rich"))
        .and_then(|n| text(n, 1000, lists::Defaults::default(), false).ok())
        .map(|(s, _)| s)
        .filter(|s| !s.is_empty())
    {
        out["title"] = Value::String(title);
    }
    Some((out, 1.))
}

impl Import<'_, '_, '_> {
    pub(super) fn editable_text(
        &mut self,
        body: Node<'_, '_>,
        max: usize,
        defaults: lists::Defaults,
        plain: bool,
    ) -> Result<String> {
        let (content, marked) = text(body, max, defaults, plain)?;
        if marked {
            self.warn("Nested, mixed or unsupported list markers imported as fixed text");
        }
        Ok(content)
    }

    fn remember_table_grid(&mut self, id: &str, table: Node<'_, '_>, columns: usize, rows: usize, editable: &Value) {
        use tables::Axis;
        let (cols, heights) = tables::dimensions(table, columns, rows);
        let mut choose = |axis: Axis| match axis {
            Axis::Uniform => Vec::new(),
            Axis::Unavailable => { self.warn("Some table dimensions use equal proportions because source sizes are missing or unsupported"); Vec::new() },
            Axis::Proportions(values) => {
                if self.table_grids.len() >= 256 || self.table_grid_entries + values.len() > 2048 {
                    self.warn("Some table dimensions use equal proportions because retained layout limits were reached");
                    Vec::new()
                } else {
                    self.table_grid_entries += values.len();
                    values
                }
            }
        };
        let mut cols = choose(cols);
        let mut heights = choose(heights);
        let mut merges = Vec::new();
        if let Some(source) = tables::source_merges(table, columns, rows) {
            let cells = std::iter::once(&editable["columns"]).chain(editable["rows"].as_array().into_iter().flatten()).collect::<Vec<_>>();
            let safe = source.iter().all(|m| (m.row..m.row + m.rows).all(|r| (m.column..m.column + m.columns).all(|c|
                (r == m.row && c == m.column) || cells.get(r).and_then(|v| v.as_array()).and_then(|v| v.get(c)).and_then(Value::as_str).is_some_and(str::is_empty))));
            let extra = source.len() * 4 + if cols.is_empty() { columns } else { 0 } + if heights.is_empty() { rows } else { 0 };
            if !source.is_empty() && safe && self.table_grids.len() < 256 && self.table_grid_entries + extra <= 2048 {
                if cols.is_empty() { cols = vec![1; columns]; }
                if heights.is_empty() { heights = vec![1; rows]; }
                self.table_grid_entries += extra;
                merges = source.into_iter().map(|m| musebench_core::work::slide_layout::TableMerge { row:m.row, col:m.column, width:m.columns, height:m.rows }).collect();
            }
        }
        if merges.is_empty() && tables::declares_merge(table) {
            self.warn("Merged table cells expanded");
        }
        if !cols.is_empty() || !heights.is_empty() {
            self.table_grids.insert(id.to_owned(), (cols, heights, merges));
        }
    }

    pub(super) fn ordered_table_grids(&self, data: &Value) -> Vec<musebench_core::work::slide_layout::TableGrid> {
        tables::ordered(data, &self.table_grids)
    }

    fn table(&mut self, table: Node<'_, '_>) -> Result<Option<Value>> {
        let mut rows = Vec::new();
        let mut width = 0usize;
        let mut vertical = tables::Vertical::default();
        for row in super::compat::elements(table).filter(|n| is(*n, A, "tr")) {
            self.budget.check()?;
            if rows.len() >= 1001 {
                return Err(LIMIT);
            }
            let mut cells = tables::Row::default();
            for cell in super::compat::elements(row).filter(|n| is(*n, A, "tc")) {
                let value = match child(cell, A, "txBody") {
                    Some(body) => self.editable_text(
                        body,
                        if rows.is_empty() { 1000 } else { 10_000 },
                        lists::Defaults::default(), false,
                    )?,
                    None => String::new(),
                };
                cells.push(cell, value)?;
            }
            let cells = cells.aligned(&mut vertical)?;
            width = width.max(cells.len());
            rows.push(cells);
        }
        if width == 0 {
            return Ok(None);
        }
        self.cells += width * rows.len();
        if self.cells > 250_000 {
            return Err(LIMIT);
        }
        for row in &mut rows {
            row.resize_with(width, || Value::String(String::new()));
        }
        let mut rows = rows.into_iter();
        let columns = rows.next().ok_or(INVALID)?;
        let mut table = json!({});
        table["columns"] = Value::Array(columns);
        table["rows"] = Value::Array(rows.map(Value::Array).collect());
        Ok(Some(table))
    }

    pub(super) fn object(
        &mut self,
        shape: Node<'_, '_>,
        links: &Links,
        template: &Template,
        transform: Transform,
        text_overlay: bool,
        from_template: bool,
    ) -> Result<Option<Value>> {
        let (inherited, mut font) = template.defaults(shape);
        let preview = graphics::preview(shape);
        let preview_props = preview.as_ref().and_then(|pic| pic.props);
        // Inherited placeholder coordinates have already been mapped to
        // the slide. Do not apply a second group transform to that box.
        let grouped = transform.group.is_some();
        let mut placement_transform = transform;
        // The frame owns the displayed rectangle. A nested picture often
        // repeats that same rectangle, so never compose the two offsets.
        let local = match geometry(shape, if grouped { None } else { inherited }) {
            Ok(None) if preview_props.is_some() => {
                transforms::from_transform(preview_props.and_then(|p| child(p, A, "xfrm")), None)
            }
            result => result,
        };
        let raw = match local {
            Ok(None) if grouped && inherited.is_some() => {
                self.warn("Grouped placeholders without full positions use slide defaults");
                placement_transform = Transform::root();
                inherited
            }
            Ok(bounds) => bounds,
            Err(_) if transform.group.is_some() => {
                self.warn("Invalid group coordinates omitted");
                return Ok(None);
            }
            Err(e) => return Err(e),
        }
        .unwrap_or_else(|| {
            self.warn("Some positions approximated");
            Bounds { x: 0., y: 0., width: 100., height: 50., rotation: 0., flip_x: false, flip_y: false }
        });
        let props = preview_props.or_else(|| child(shape, P, "spPr"));
        let preset = props.and_then(|p| child(p, A, "prstGeom")).and_then(|n| n.attribute("prst"));
        let line = (is(shape, P, "cxnSp") || matches!(preset, Some("line" | "straightConnector1")))
            && child(shape, P, "txBody").is_none()
            && props.is_none_or(|p| child(p, A, "blipFill").is_none());
        let Some(placement) = placement_transform.place(raw, line) else {
            self.warn("Objects outside Work geometry limits omitted");
            return Ok(None);
        };
        let bounds = placement.bounds;
        if placement.shear {
            self.warn("Skew approximated by rotated boxes");
        }
        let hidden = transform.hidden
            || preview.as_ref().is_some_and(|pic| pic.hidden)
            || super::compat::elements(shape)
                .filter_map(|p| child(p, P, "cNvPr"))
                .any(|n| yes(n, "hidden"));
        let mut node = json!({
            "id":format!("office-node-{}", self.nodes + 1),
            "x":bounds.x,"y":bounds.y,"width":bounds.width,"height":bounds.height,
            "rotation":bounds.rotation,"opacity":1,"hidden":hidden,"locked":false,
        });
        if let Some(group) = transform.group {
            node["groupId"] = format!("office-group-{group}").into();
        }
        let image = preview
            .as_ref()
            .map(|pic| pic.fill)
            .or_else(|| child(shape, P, "blipFill"))
            .or_else(|| props.and_then(|p| child(p, A, "blipFill")));
        if let Some(fill) = image.filter(|_| !text_overlay) {
            let blip = child(fill, A, "blip");
            let path = links.target(blip.and_then(|n| ref_id(n, "embed")), "image");
            let index = match path {
                Some(path) => self.image(path)?,
                None => None,
            };
            let Some(index) = index else {
                self.warn("Missing or unsupported pictures omitted");
                return Ok(None);
            };
            node["type"] = "image".into();
            node["assetId"] = format!("office-image-{index}").into();
            let mut settings = json!({});
            if bounds.flip_x {
                settings["flipX"] = true.into();
            }
            if bounds.flip_y {
                settings["flipY"] = true.into();
            }
            // Work's rounded mask has a fixed radius. Report source guides
            // that cannot be represented instead of silently changing them.
            if preset == Some("roundRect") {
                let guides = props.and_then(|p| child(p, A, "prstGeom"))
                    .and_then(|g| child(g, A, "avLst"));
                let mut entries = guides.into_iter().flat_map(|g| g.children())
                    .filter(|n| is(*n, A, "gd"));
                let canonical = entries.next().is_some_and(|g|
                    g.attribute("name") == Some("adj") && g.attribute("fmla") == Some("val 12000"))
                    && entries.next().is_none();
                if !canonical {
                    self.warn("Rounded picture corners use Work's default radius");
                }
            }
            match preset {
                Some("ellipse") => settings["mask"] = "ellipse".into(),
                Some("roundRect") => settings["mask"] = "rounded".into(),
                Some("rect") => {}
                None if props.is_none_or(|p| child(p, A, "custGeom").is_none()
                    && child(p, A, "prstGeom").is_none()) => {}
                Some(kind @ ("diamond" | "rtTriangle" | "triangle")) if props
                    .and_then(|p| child(p, A, "prstGeom"))
                    .and_then(|g| child(g, A, "avLst"))
                    .is_none_or(|list| !list.children().any(|n| is(n, A, "gd"))) => {
                        node["_pictureMask"] = kind.into();
                    }
                _ => self.warn("Unsupported picture masks omitted"),
            }
            self.picture_settings(&mut node, fill, settings, bounds, index)?;
            if preview.as_ref().is_some_and(|pic| pic.embedded) {
                self.warn("Embedded object previews kept as static pictures");
            }
        } else if is(shape, P, "pic") {
            self.warn("Missing or unsupported pictures omitted");
            return Ok(None);
        } else if is(shape, P, "graphicFrame") {
            let data = child(shape, A, "graphic").and_then(|g| child(g, A, "graphicData"));
            if let Some(tbl) = data.and_then(|n| child(n, A, "tbl")) {
                let Some(table) = self.table(tbl)? else {
                    self.warn("Empty tables omitted");
                    return Ok(None);
                };
                let columns = table["columns"].as_array().map_or(0, Vec::len);
                let rows = table["rows"].as_array().map_or(0, Vec::len) + 1;
                let id = node["id"].as_str().ok_or(INVALID)?.to_owned();
                self.remember_table_grid(&id, tbl, columns, rows, &table);
                node["type"] = "table".into();
                node["table"] = table;
            } else if let Some(link) = data.and_then(|n| child(n, C, "chart")) {
                let chart = match links.target(ref_id(link, "id"), "chart") {
                    Some(path) => match self.document(path) {
                        Ok(doc) => {
                            let root = doc.root_element();
                            chart(root).map(|(data, opacity)| ("chart", data, opacity)).or_else(|| {
                                super::super::docx::charts::cached_table(root, 100)
                                    .map(|data| ("table", data, 1.))
                            })
                        }
                        Err(INVALID) => None,
                        Err(e) => return Err(e),
                    },
                    None => None,
                };
                let Some((kind, data, opacity)) = chart else {
                    self.warn("Charts without usable cached data omitted");
                    return Ok(None);
                };
                if kind == "table" {
                    self.cells += data["columns"].as_array().ok_or(INVALID)?.len()
                        * (1 + data["rows"].as_array().ok_or(INVALID)?.len());
                    if self.cells > 250_000 {
                        return Err(LIMIT);
                    }
                    self.warn("Charts outside editable chart formats imported as tables of cached data");
                }
                node["type"] = kind.into();
                node[kind] = data;
                node["opacity"] = opacity.into();
            } else if let Some(link) = data.and_then(graphics::drawing).filter(|n| is(*n, DGM, "relIds")) {
                let Some(text) = self.diagram_outline(link, links)? else {
                    self.warn("SmartArt without readable local labels omitted");
                    return Ok(None);
                };
                let (mut style, opacity) = style(shape, true, template, &font, &placement);
                style["textAlign"] = "left".into();
                let lines = text.lines().count().max(1) as f64;
                let width = text.lines().map(|line| line.chars().count()).max().unwrap_or(1).max(1);
                let size = style["fontSize"].as_f64().unwrap_or(24.);
                style["fontSize"] = size.min(bounds.height / (lines * 1.3))
                    .min(bounds.width / (width as f64 * 0.65)).max(size.min(6.)).into();
                node["type"] = "text".into();
                node["text"] = text.into();
                node["style"] = style;
                node["opacity"] = opacity.into();
                self.warn("SmartArt labels imported as editable outlines without diagram graphics");
            } else {
                self.warn("Unsupported graphics omitted");
                return Ok(None);
            }
        } else {
            let body = child(shape, P, "txBody");
            let numbering = body.and_then(|b| lists::Lists::editable_numbering(b, font.markers));
            let content =
                body.map(|b| self.editable_text(b, 100_000, font.markers, numbering.is_some())).transpose()?.unwrap_or_default();
            let is_text =
                !content.is_empty() || super::compat::descendants(shape).any(|n| is(n, P, "cNvSpPr") && yes(n, "txBox"));
            if matches!(preset, Some("roundRect" | "diamond" | "hexagon" | "octagon"))
                && props.and_then(|p| child(p, A, "prstGeom"))
                    .and_then(|g| child(g, A, "avLst"))
                    .is_some_and(|list| list.children().any(|n| is(n, A, "gd")))
            {
                self.warn("Shape preset adjustments replaced with defaults");
            }
            if is_text {
                if preset.is_some_and(|p| !matches!(p, "rect" | "ellipse" | "roundRect" | "diamond" | "hexagon" | "octagon")) {
                    self.warn("Text box geometry simplified");
                }
                node["type"] = "text".into();
                node["text"] = content.into();
            } else {
                let kind = match preset {
                    Some("rect" | "ellipse" | "line" | "roundRect" | "diamond" | "hexagon" | "octagon") => preset.unwrap_or("rect"),
                    Some("straightConnector1") => "line",
                    None if is(shape, P, "cxnSp") => "line",
                    None if props.is_none_or(|p| child(p, A, "custGeom").is_none()) => "rect",
                    _ => {
                        self.warn("Unsupported shapes omitted");
                        return Ok(None);
                    }
                };
                node["type"] = "shape".into();
                node["shape"] = kind.into();
            }
            font.overlay_base(shape, &template.palette);
            let base = font.clone();
            if let Some(body) = body {
                font.apply_paragraph(body, child(body, A, "p"), &template.palette, true);
            }
            let (mut style, opacity) = style(shape, is_text, template, &font, &placement);
            if !is_text && ["fill", "stroke"].iter().any(|key| {
                style[*key].as_str().is_some_and(|v| v.starts_with('#') && v.len() == 9)
            }) {
                self.warn("Shape fill and outline transparency are rounded to 8-bit opacity");
            }
            if text_overlay {
                style["fill"] = "transparent".into();
            }
            if line && !is_text {
                // Give the horizontal stroke enough room in Work's clipped
                // line box while preserving both mapped endpoints.
                let height = (style["strokeWidth"].as_f64().unwrap_or(1.) * 4.).max(1.);
                let y = bounds.y + (bounds.height - height) * 0.5;
                if y.abs() <= 100_000. {
                    node["height"] = height.into();
                    node["y"] = y.into();
                }
            }
            if is_text {
                if let Some(numbering) = numbering {
                    style["numbering"] = numbering;
                }
            }
            node["style"] = style;
            node["opacity"] = opacity.into();
            if is_text {
                self.prepare_text(shape, &mut node, from_template, raw, bounds, font.layout);
                if let Some(body) = body.filter(|_| node["style"].get("numbering").is_none()) {
                    self.plan_paragraphs(
                        body,
                        &mut node,
                        &base,
                        &template.palette,
                        placement.font_scale,
                        from_template,
                    )?;
                }
            }
        }
        if (bounds.flip_x || bounds.flip_y)
            && matches!(node["type"].as_str(), Some("text" | "chart" | "table"))
        {
            self.warn("Mirrored text and data kept readable");
        }
        Ok(Some(node))
    }
}

#[::core::prelude::v1::test]
fn horizontal_chart_retains_cached_points_and_rejects_unsupported_layout() {
    let xml = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:barDir val="bar"/><c:ser><c:cat><c:strLit><c:ptCount val="2"/><c:pt idx="0"><c:v>Loss</c:v></c:pt><c:pt idx="1"><c:v>Gain</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:ptCount val="2"/><c:pt idx="0"><c:v>-4</c:v></c:pt><c:pt idx="1"><c:v>8</c:v></c:pt></c:numLit></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#;
    let doc = roxmltree::Document::parse(xml).unwrap();
    let (data, _) = chart(doc.root_element()).unwrap();
    assert_eq!(data["type"], "horizontalBar");
    assert_eq!(data["labels"], serde_json::json!(["Loss", "Gain"]));
    assert_eq!(data["values"], serde_json::json!([-4.0, 8.0]));
    let unsupported = xml.replace(r#"<c:barDir val="bar"/>"#, r#"<c:barDir val="unknown"/>"#);
    let doc = roxmltree::Document::parse(&unsupported).unwrap();
    assert!(chart(doc.root_element()).is_none());
}

#[::core::prelude::v1::test]
fn pptx_stacked_chart_reopens_with_all_series_and_percentage_falls_back() {
    use musebench_core::work::document_print::source::Saved;
    use std::time::{Duration, Instant};
    let presentation = format!(r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}">
        <p:sldIdLst><p:sldId id="256" r:id="rSlide"/></p:sldIdLst>
        <p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#);
    let links = format!(r#"<Relationships xmlns="{RELS}"><Relationship Id="rSlide" Type="{R}/slide" Target="slides/slide1.xml"/></Relationships>"#);
    let slide_links = format!(r#"<Relationships xmlns="{RELS}"><Relationship Id="rChart" Type="{R}/chart" Target="../charts/chart1.xml"/></Relationships>"#);
    let slide = format!(r#"<p:sld xmlns:p="{P}" xmlns:a="{A}" xmlns:c="{C}" xmlns:r="{R}">
        <p:cSld><p:spTree><p:graphicFrame>
        <p:nvGraphicFramePr><p:cNvPr id="2" name="Revenue"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
        <p:xfrm><a:off x="127000" y="127000"/><a:ext cx="5080000" cy="2540000"/></p:xfrm>
        <a:graphic><a:graphicData uri="{C}"><c:chart r:id="rChart"/></a:graphicData></a:graphic>
        </p:graphicFrame></p:spTree></p:cSld></p:sld>"#);
    let series = |name: &str, n: i32, rgb: &str| format!(r#"<ser><tx><v>{name}</v></tx>
        <spPr><a:solidFill><a:srgbClr val="{rgb}"/></a:solidFill></spPr>
        <cat><strLit><ptCount val="1"/><pt idx="0"><v>Q1</v></pt></strLit></cat>
        <val><numLit><ptCount val="1"/><pt idx="0"><v>{n}</v></pt></numLit></val></ser>"#);
    let first = series("East", 5, "128AC4");
    let second = series("West", -4, "753113");
    let graph = format!(r#"<chartSpace xmlns="{C}" xmlns:a="{A}"><chart><plotArea>
        <barChart><barDir val="bar"/><grouping val="stacked"/>{first}{second}</barChart>
        </plotArea></chart></chartSpace>"#);
    let mut parts = BTreeMap::from([
        (MAIN.into(), presentation.into_bytes()),
        ("ppt/_rels/presentation.xml.rels".into(), links.into_bytes()),
        ("ppt/slides/slide1.xml".into(), slide.into_bytes()),
        ("ppt/slides/_rels/slide1.xml.rels".into(), slide_links.into_bytes()),
        ("ppt/charts/chart1.xml".into(), graph.as_bytes().to_vec()),
    ]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(15), current: &|| true };
    let draft = super::parse(&parts, &budget).unwrap();
    let mut saved = Saved { document: json!({"title":"Revenue","assets":[],"data":draft.data}), assets:BTreeMap::new() };
    saved.document["data"]["slides"][0]["nodes"][0]["opacity"] = json!(0.6);
    let output = crate::work_pptx::render(&saved, "").unwrap();
    let exported = super::super::archive::collect(&output, true, &budget, true).unwrap();
    let reopened = super::parse(&exported, &budget).unwrap();
    for data in [&saved.document["data"], &reopened.data] {
        assert_eq!(data["slides"][0]["nodes"][0]["opacity"], 0.6);
        let chart = &data["slides"][0]["nodes"][0]["chart"];
        assert_eq!(chart["type"], "horizontalBar");
        assert_eq!(chart["grouping"], "stacked");
        assert_eq!(chart["labels"], json!(["Q1"]));
        assert_eq!(chart["seriesName"], "East");
        assert_eq!(chart["color"], "#128AC4");
        assert_eq!(chart["values"][0].as_f64(), Some(5.0));
        let west = &chart["additionalSeries"][0];
        assert_eq!(west["seriesName"], "West");
        assert_eq!(west["color"], "#753113");
        assert_eq!(west["values"][0].as_f64(), Some(-4.0));
    }
    let percent = graph.replace("stacked", "percentStacked");
    parts.insert("ppt/charts/chart1.xml".into(), percent.clone().into_bytes());
    let table = super::parse(&parts, &budget).unwrap();
    assert_eq!(table.data["slides"][0]["nodes"][0]["table"]["rows"], json!([["Q1","5","-4"]]));
    let single = percent.replace(&second, "");
    assert!(chart(Document::parse(&single).unwrap().root_element()).is_none());
}

#[::core::prelude::v1::test]
fn imported_shape_keeps_fill_and_outline_opacity_independent() {
    assert_eq!(paint_coverage("#FF0000".into(), Some(0.25)), "#FF000040");
    assert_eq!(paint_coverage("#0000FF".into(), Some(0.75)), "#0000FFBF");
    assert_eq!(paint_coverage("#123456".into(), Some(1.)), "#123456");
    assert_eq!(paint_coverage("transparent".into(), Some(0.25)), "transparent");
}
