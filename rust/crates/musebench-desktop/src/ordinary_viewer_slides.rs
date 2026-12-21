//! Native projection of positioned DrawingML objects from the selected slide.
use super::{A, P, child_xml, is};
use gpui_kit::*;
use roxmltree::Node;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

const EMU_PER_PIXEL: f32 = 9525.;
#[path = "ordinary_viewer_slide_charts.rs"]
pub(super) mod charts;
#[path = "ordinary_viewer_slide_table.rs"]
pub(super) mod tables;
#[path = "ordinary_viewer_slide_templates.rs"]
mod templates;
#[path = "ordinary_viewer_slide_vectors.rs"]
pub(super) mod vectors;
use templates::{Palette, Templates};
type Parts = BTreeMap<String, Vec<u8>>;
fn child<'a, 'i>(n: Node<'a, 'i>, family: &str, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is(*c, family, name))
}
fn number(n: Node<'_, '_>, attr: &str) -> Option<f32> {
    let v = n.attribute(attr)?.parse::<i64>().ok()?;
    (v.unsigned_abs() <= 2_147_483_647).then_some(v as f32)
}
fn attr_bool(n: Node<'_, '_>, attr: &str) -> bool {
    n.attribute(attr)
        .is_some_and(|v| matches!(v, "true" | "1" | "on"))
}
pub(super) fn source_hidden(node: Node<'_, '_>) -> bool {
    if !node.is_element() {
        return false;
    }
    let (tag, props) = match node.tag_name().name() {
        "sp" => ("sp", "nvSpPr"),
        "pic" => ("pic", "nvPicPr"),
        "graphicFrame" => ("graphicFrame", "nvGraphicFramePr"),
        "cxnSp" => ("cxnSp", "nvCxnSpPr"),
        "grpSp" => ("grpSp", "nvGrpSpPr"),
        _ => return false,
    };
    is(node, P, tag)
        && child(node, P, props)
            .and_then(|n| child(n, P, "cNvPr"))
            .is_some_and(|n| attr_bool(n, "hidden"))
}
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}
#[derive(Clone, Copy)]
struct Transform {
    x: f32,
    y: f32,
    sx: f32,
    sy: f32,
}
impl Transform {
    fn root() -> Self {
        Self {
            x: 0.,
            y: 0.,
            sx: 1. / EMU_PER_PIXEL,
            sy: 1. / EMU_PER_PIXEL,
        }
    }
    fn rect(self, x: Node<'_, '_>) -> Option<Rect> {
        if number(x, "rot").unwrap_or(0.) != 0. || attr_bool(x, "flipH") || attr_bool(x, "flipV") {
            return None;
        }
        let off = child(x, A, "off")?;
        let ext = child(x, A, "ext")?;
        let rect = Rect {
            x: self.x + self.sx * number(off, "x")?,
            y: self.y + self.sy * number(off, "y")?,
            w: self.sx * number(ext, "cx")?,
            h: self.sy * number(ext, "cy")?,
        };
        (rect.w > 0.
            && rect.h > 0.
            && rect.w.max(rect.h) < 20000.
            && rect.x.abs().max(rect.y.abs()) < 20000.)
            .then_some(rect)
    }
    fn group(self, x: Node<'_, '_>) -> Option<Self> {
        let rect = self.rect(x)?;
        let off = child(x, A, "chOff")?;
        let ext = child(x, A, "chExt")?;
        let w = number(ext, "cx")?;
        let h = number(ext, "cy")?;
        if w <= 0. || h <= 0. {
            return None;
        }
        let sx = rect.w / w;
        let sy = rect.h / h;
        Some(Self {
            x: rect.x - number(off, "x")? * sx,
            y: rect.y - number(off, "y")? * sy,
            sx,
            sy,
        })
    }
}
#[derive(Clone, Debug)]
pub struct Style {
    pub size: f32,
    pub color: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub font: Option<String>,
}
impl Default for Style {
    fn default() -> Self {
        Self {
            size: 24.,
            color: 0x000000,
            bold: false,
            italic: false,
            underline: false,
            font: None,
        }
    }
}
impl Style {
    fn overlay(&self, props: Option<Node<'_, '_>>, palette: &Palette) -> Self {
        let Some(n) = props else {
            return self.clone();
        };
        let mut s = self.clone();
        if let Some(size) = number(n, "sz").filter(|n| (100.0..=40000.).contains(n)) {
            s.size = size / 100. * 96. / 72.;
        }
        if let Some(c) = palette.solid(n) {
            s.color = c;
        }
        if n.has_attribute("b") {
            s.bold = attr_bool(n, "b");
        }
        if n.has_attribute("i") {
            s.italic = attr_bool(n, "i");
        }
        if let Some(u) = n.attribute("u") {
            s.underline = u != "none";
        }
        if let Some(font) = child(n, A, "latin")
            .and_then(|f| f.attribute("typeface"))
            .and_then(|f| match f {
                "+mj-lt" => palette.major.as_deref(),
                "+mn-lt" => palette.minor.as_deref(),
                _ => Some(f),
            })
            .filter(|f| {
                !f.starts_with('+')
                    && !f.is_empty()
                    && f.len() <= 80
                    && !f.chars().any(char::is_control)
            })
        {
            s.font = Some(font.to_owned());
        }
        s
    }
}
pub struct Run {
    pub text: String,
    pub style: Style,
}
pub struct Paragraph {
    align: String,
    pub runs: Vec<Run>,
}
pub enum Object {
    Vector(vectors::Shape),
    Chart {
        source_offset: usize,
        rect: Rect,
        data: charts::Chart,
    },
    Table {
        rect: Rect,
        data: tables::Table,
    },
    Shape {
        rect: Rect,
        geom: String,
        fill: Option<u32>,
        stroke: Option<(u32, f32)>,
        paragraphs: Vec<Paragraph>,
        padding: [f32; 4],
        anchor: String,
    },
    Picture {
        rect: Rect,
        image: Arc<RenderImage>,
        description: String,
        crop: [f32; 4],
    },
}
pub struct Layout {
    pub width: f32,
    pub height: f32,
    pub background: u32,
    pub objects: Vec<Object>,
    pub omissions: BTreeSet<&'static str>,
}
#[derive(Default)]
pub struct ImageCache {
    decoded: usize,
    images: BTreeMap<String, Arc<RenderImage>>,
}
impl ImageCache {
    fn get(&mut self, parts: &Parts, part: &str) -> Option<Arc<RenderImage>> {
        if let Some(hit) = self.images.get(part) {
            return Some(hit.clone());
        }
        let bytes = parts.get(part)?;
        let format = image::guess_format(bytes).ok()?;
        if !matches!(
            format,
            image::ImageFormat::Png | image::ImageFormat::Jpeg | image::ImageFormat::WebP
        ) {
            return None;
        }
        let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
            .into_dimensions()
            .ok()?;
        let pixels = (w as usize).checked_mul(h as usize)?;
        if pixels == 0 || pixels > 4_000_000 || pixels > 8_000_000 - self.decoded {
            return None;
        }
        let mut rgb = image::load_from_memory_with_format(bytes, format)
            .ok()?
            .into_rgba8();
        for pixel in rgb.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let image = Arc::new(RenderImage::new(vec![image::Frame::new(rgb)]));
        self.decoded += pixels;
        self.images.insert(part.to_owned(), image.clone());
        Some(image)
    }
}
pub fn size(doc: &roxmltree::Document<'_>) -> Option<(f32, f32)> {
    let n = child(doc.root_element(), P, "sldSz")?;
    let w = number(n, "cx")? / EMU_PER_PIXEL;
    let h = number(n, "cy")? / EMU_PER_PIXEL;
    ((1.0..=6000.).contains(&w) && (1.0..=6000.).contains(&h)).then_some((w, h))
}
fn related_targets(parts: &Parts, path: &str, charts: bool) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some((dir, name)) = path.rsplit_once('/') else {
        return map;
    };
    let Ok(rels) = child_xml(parts, &format!("{dir}/_rels/{name}.rels")) else {
        return map;
    };
    for r in rels.root_element().children().filter(|r| {
        r.has_tag_name((
            "http://schemas.openxmlformats.org/package/2006/relationships",
            "Relationship",
        ))
    }) {
        let kind = r.attribute("Type").and_then(|uri| {
            uri.strip_prefix("http://schemas.openxmlformats.org/officeDocument/2006/relationships/")
                .or_else(|| {
                    uri.strip_prefix("http://purl.oclc.org/ooxml/officeDocument/relationships/")
                })
        });
        if kind != Some(if charts { "chart" } else { "image" })
            || r.attribute("TargetMode").is_some_and(|m| m != "Internal")
        {
            continue;
        }
        let Some((id, target)) = r.attribute("Id").zip(r.attribute("Target")) else {
            continue;
        };
        let Some(leaf) = target
            .strip_prefix(if charts { "../charts/" } else { "../media/" })
            .or_else(|| {
                target.strip_prefix(if charts {
                    "/ppt/charts/"
                } else {
                    "/ppt/media/"
                })
            })
        else {
            continue;
        };
        if (charts && !leaf.ends_with(".xml"))
            || leaf.is_empty()
            || leaf.starts_with('.')
            || leaf.contains(['/', '\\', ':', '?', '#', '%'])
        {
            continue;
        }
        if map
            .insert(
                id.into(),
                format!("ppt/{}/{leaf}", if charts { "charts" } else { "media" }),
            )
            .is_some()
        {
            return BTreeMap::new();
        }
    }
    map
}
fn paragraphs(body: Node<'_, '_>, inherited: &Style, palette: &Palette) -> Vec<Paragraph> {
    let mut lines = Vec::new();
    for p in body.children().filter(|p| is(*p, A, "p")) {
        let props = child(p, A, "pPr");
        let base = inherited.overlay(props.and_then(|p| child(p, A, "defRPr")), palette);
        let align = props
            .and_then(|p| p.attribute("algn"))
            .unwrap_or("l")
            .to_owned();
        let mut line = Paragraph {
            align: align.clone(),
            runs: Vec::new(),
        };
        for run in p.children().filter(Node::is_element) {
            if is(run, A, "br") {
                lines.push(line);
                line = Paragraph {
                    align: align.clone(),
                    runs: Vec::new(),
                };
            }
            if is(run, A, "r") || is(run, A, "fld") {
                if let Some(text) = child(run, A, "t").and_then(|n| n.text()) {
                    line.runs.push(Run {
                        text: text.into(),
                        style: base.overlay(child(run, A, "rPr"), palette),
                    });
                }
            }
        }
        lines.push(line);
    }
    lines
}
struct Reader<'a> {
    template: Templates,
    parts: &'a Parts,
    images: &'a mut ImageCache,
    styles: &'a BTreeMap<String, Node<'a, 'a>>,
    rel: BTreeMap<String, String>,
    charts: BTreeMap<String, String>,
    chart_xml_budget: usize,
    visited: usize,
}
impl Reader<'_> {
    fn walk(&mut self, layout: &mut Layout, tree: Node<'_, '_>, t: Transform, depth: usize) {
        if depth > 12 {
            layout.omissions.insert("deep groups");
            return;
        }
        for n in tree.children().filter(Node::is_element) {
            if source_hidden(n) {
                continue;
            }
            self.visited += 1;
            if self.visited > 600 {
                layout.omissions.insert("additional objects");
                break;
            }
            if is(n, P, "grpSp") {
                if let Some(next) = child(n, P, "grpSpPr")
                    .and_then(|p| child(p, A, "xfrm"))
                    .and_then(|x| t.group(x))
                {
                    self.walk(layout, n, next, depth + 1);
                } else {
                    layout.omissions.insert("transformed groups");
                }
                continue;
            }
            if is(n, P, "graphicFrame") {
                let graphic = child(n, A, "graphic").and_then(|g| child(g, A, "graphicData"));
                if let Some(g) = graphic.filter(|g| {
                    g.attribute("uri")
                        .is_some_and(|u| super::ns_matches(u, super::C))
                }) {
                    if let Some(rect) = child(n, P, "xfrm").and_then(|x| t.rect(x)) {
                        let target=child(g,super::C,"chart").and_then(|c|c.attributes().find(|a|a.name()=="id"&&matches!(a.namespace(),Some("http://schemas.openxmlformats.org/officeDocument/2006/relationships" | "http://purl.oclc.org/ooxml/officeDocument/relationships")))).and_then(|id|self.charts.get(id.value()));
                        let data = target
                            .and_then(|p| {
                                let bytes = self.parts.get(p)?.len();
                                if bytes > 1024 * 1024 || bytes > self.chart_xml_budget {
                                    return None;
                                }
                                self.chart_xml_budget -= bytes;
                                child_xml(self.parts, p).ok()
                            })
                            .map(|doc| {
                                let root = doc.root_element();
                                let chart = charts::Chart::read(
                                    root,
                                    &self.template.palette,
                                    600 - self.visited,
                                );
                                if !matches!(chart, charts::Chart::Unsupported(_)) {
                                    charts::Chart::note_details(root, &mut layout.omissions);
                                }
                                chart
                            })
                            .unwrap_or(charts::Chart::Unsupported(
                                "Chart has no readable internal cached part",
                            ));
                        self.visited += data.cost();
                        layout.objects.push(Object::Chart {
                            source_offset: n.range().start,
                            rect,
                            data,
                        });
                    } else {
                        layout.omissions.insert("transformed charts");
                    }
                } else if let Some(table) = graphic.and_then(|g| child(g, A, "tbl")) {
                    let rect = child(n, P, "xfrm").and_then(|x| t.rect(x));
                    if let Some((rect, data)) = rect.and_then(|rect| {
                        tables::Table::parse(
                            table,
                            t,
                            &self.template.palette,
                            self.styles,
                            600 - self.visited,
                            &mut layout.omissions,
                        )
                        .map(|data| (data.frame(rect), data))
                    }) {
                        self.visited += data.slots();
                        layout.objects.push(Object::Table { rect, data });
                    } else {
                        layout
                            .omissions
                            .insert("unsupported table grid or transform");
                    }
                } else {
                    layout
                        .omissions
                        .insert("unsupported diagrams or embedded objects");
                }
                continue;
            }
            if is(n, P, "sp") || is(n, P, "cxnSp") {
                if let Some(vector) =
                    vectors::Shape::read(n, t, &self.template.palette, &mut layout.omissions)
                {
                    layout.objects.push(Object::Vector(vector));
                    continue;
                }
            }
            if !(is(n, P, "sp") || is(n, P, "pic")) {
                if is(n, P, "cxnSp") {
                    layout.omissions.insert("connectors");
                }
                continue;
            }
            let Some(props) = child(n, P, "spPr") else {
                layout.omissions.insert("inherited placeholders");
                continue;
            };
            let original = self.template.original(n);
            let frame = match child(props, A, "xfrm") {
                Some(transform) => t.rect(transform),
                None => original.as_ref().and_then(|(r, _)| *r),
            };
            let Some(rect) = frame else {
                let text = child(n, P, "txBody").is_some_and(|body| {
                    body.descendants()
                        .any(|r| is(r, A, "t") && r.text().is_some_and(|s| !s.is_empty()))
                });
                let rotated = child(props, A, "xfrm").is_some_and(|x| {
                    number(x, "rot").unwrap_or(0.) != 0.
                        || attr_bool(x, "flipH")
                        || attr_bool(x, "flipV")
                });
                layout.omissions.insert(if text && rotated {
                    "rotated or flipped text boxes"
                } else {
                    "inherited or transformed objects"
                });
                continue;
            };
            if is(n, P, "pic") {
                let blip = child(n, P, "blipFill").and_then(|b| child(b, A, "blip"));
                let id=blip.and_then(|b|b.attributes().find(|a|a.name()=="embed"&&matches!(a.namespace(),Some("http://schemas.openxmlformats.org/officeDocument/2006/relationships"|"http://purl.oclc.org/ooxml/officeDocument/relationships")))).map(|a|a.value());
                let Some(image) = id
                    .and_then(|id| self.rel.get(id))
                    .and_then(|part| self.images.get(self.parts, part))
                else {
                    layout.omissions.insert("unavailable images");
                    continue;
                };
                let description = child(n, P, "nvPicPr")
                    .and_then(|p| child(p, P, "cNvPr"))
                    .and_then(|p| p.attribute("descr").or_else(|| p.attribute("name")))
                    .unwrap_or("Embedded image")
                    .chars()
                    .take(240)
                    .collect();
                let bounds = child(n, P, "blipFill").and_then(|b| child(b, A, "srcRect"));
                let crop = ["l", "t", "r", "b"]
                    .map(|edge| bounds.and_then(|b| number(b, edge)).unwrap_or(0.) / 100000.);
                if crop.iter().any(|v| !(0.0..1.).contains(v))
                    || crop[0] + crop[2] >= 0.999
                    || crop[1] + crop[3] >= 0.999
                {
                    layout.omissions.insert("unsupported image crop");
                    continue;
                }
                layout.objects.push(Object::Picture {
                    rect,
                    image,
                    description,
                    crop,
                });
                continue;
            }
            let geom = child(props, A, "prstGeom")
                .and_then(|n| n.attribute("prst"))
                .unwrap_or("rect");
            let body = child(n, P, "txBody");
            let has_text = body.is_some_and(|b| b.descendants().any(|c| {
                is(c, A, "t") && c.text().is_some_and(|s| !s.is_empty())
            }));
            let vector = if has_text && matches!(geom, "diamond" | "hexagon" | "octagon" | "roundRect") {
                vectors::Shape::read_with_text(n, t, &self.template.palette, &mut layout.omissions, true)
            } else {
                None
            };
            let vector_background = vector.is_some();
            if let Some(vector) = vector {
                layout.objects.push(Object::Vector(vector));
            }
            if !vector_background && !matches!(geom, "rect" | "roundRect" | "ellipse") {
                layout.omissions.insert("custom geometry");
            }
            let fill = (!vector_background).then(|| self.template.palette.solid(props)).flatten();
            let stroke = (!vector_background).then(|| child(props, A, "ln").and_then(|line| {
                self.template
                    .palette
                    .solid(line)
                    .map(|c| (c, number(line, "w").unwrap_or(9525.) / EMU_PER_PIXEL))
            })).flatten();
            if props
                .children()
                .any(|n| is(n, A, "gradFill") || is(n, A, "pattFill") || is(n, A, "blipFill"))
            {
                layout.omissions.insert("complex fills");
            }
            let b = body.and_then(|n| child(n, A, "bodyPr"));
            let inset = |attr: &str, default: f32| {
                b.and_then(|n| number(n, attr))
                    .map(|n| (n / EMU_PER_PIXEL).clamp(0., 500.))
                    .unwrap_or(default)
            };
            let padding = [
                inset("lIns", 9.6),
                inset("tIns", 4.8),
                inset("rIns", 9.6),
                inset("bIns", 4.8),
            ];
            layout.objects.push(Object::Shape {
                rect,
                geom: geom.to_string(),
                fill,
                stroke,
                paragraphs: body
                    .map(|b| {
                        paragraphs(
                            b,
                            &original.map(|(_, style)| style).unwrap_or_default(),
                            &self.template.palette,
                        )
                    })
                    .unwrap_or_default(),
                padding,
                anchor: b.and_then(|n| n.attribute("anchor")).unwrap_or("t").into(),
            });
        }
    }
}
pub(super) fn table_styles<'a, 'i>(
    part: Option<&'a roxmltree::Document<'i>>,
) -> BTreeMap<String, Node<'a, 'i>> {
    let mut styles = BTreeMap::new();
    if let Some(root) = part
        .map(|p| p.root_element())
        .filter(|n| is(*n, A, "tblStyleLst"))
    {
        for node in root.children().filter(|n| is(*n, A, "tblStyle")) {
            if let Some(id) = node
                .attribute("styleId")
                .filter(|s| !s.is_empty() && s.len() <= 128)
            {
                styles.entry(id.to_owned()).or_insert(node);
            }
        }
    }
    if part.is_some_and(|doc| is(doc.root_element(), A, "tblStyleLst")) {
        static SOURCE: std::sync::OnceLock<roxmltree::Document<'static>> =
            std::sync::OnceLock::new();
        let builtins = SOURCE.get_or_init(|| {
            roxmltree::Document::parse(include_str!("../licenses/office-table-styles/source.xml"))
                .expect("verified built-in DrawingML definitions")
        });
        for node in builtins
            .root_element()
            .children()
            .filter(|n| is(*n, A, "tblStyle"))
        {
            if let Some(id) = node.attribute("styleId") {
                styles.entry(id.to_owned()).or_insert(node);
            }
        }
    }
    styles
}
pub fn parse(
    parts: &Parts,
    slide_path: &str,
    slide: Node<'_, '_>,
    size: Option<(f32, f32)>,
    images: &mut ImageCache,
    styles: &BTreeMap<String, Node<'_, '_>>,
) -> Option<Layout> {
    let (width, height) = size?;
    let common = child(slide, P, "cSld")?;
    let tree = child(common, P, "spTree")?;
    let bg = child(common, P, "bg").and_then(|n| child(n, P, "bgPr"));
    let template = Templates::load(parts, slide_path, slide);
    let mut layout = Layout {
        width,
        height,
        background: bg
            .and_then(|n| template.palette.solid(n))
            .or(template.background)
            .unwrap_or(0xffffff),
        objects: Vec::new(),
        omissions: BTreeSet::new(),
    };
    if bg.is_some() && bg.and_then(|n| template.palette.solid(n)).is_none() {
        layout.omissions.insert("theme or complex background");
    }
    let mut reader = Reader {
        styles,
        template,
        parts,
        images,
        rel: related_targets(parts, slide_path, false),
        charts: related_targets(parts, slide_path, true),
        chart_xml_budget: 4 * 1024 * 1024,
        visited: 0,
    };
    reader.walk(&mut layout, tree, Transform::root(), 0);
    if layout.objects.is_empty() && !layout.omissions.is_empty() {
        None
    } else {
        Some(layout)
    }
}

impl Layout {
    pub fn view(&self, percent: u32) -> Div {
        let zoom = percent as f32 / 100.;
        let mut slide = div()
            .relative()
            .flex_shrink_0()
            .overflow_hidden()
            .w(px(self.width * zoom))
            .h(px(self.height * zoom))
            .bg(rgb(self.background));
        for (index, node) in self.objects.iter().enumerate() {
            let rect = match node {
                Object::Vector(shape) => &shape.frame,
                Object::Shape { rect, .. }
                | Object::Picture { rect, .. }
                | Object::Table { rect, .. }
                | Object::Chart { rect, .. } => rect,
            };
            let mut frame = div()
                .absolute()
                .overflow_hidden()
                .left(px(rect.x * zoom))
                .top(px(rect.y * zoom))
                .w(px(rect.w * zoom))
                .h(px(rect.h * zoom));
            match node {
                Object::Vector(shape) => slide = slide.child(shape.view(frame, index, zoom)),
                Object::Chart { data, .. } => {
                    slide = slide.child(data.view(frame, index, rect.w, rect.h, zoom))
                }
                Object::Table { data, .. } => slide = slide.child(data.view(frame, index, zoom)),
                Object::Picture {
                    image,
                    description,
                    crop,
                    ..
                } => {
                    let w = rect.w * zoom / (1. - crop[0] - crop[2]);
                    let h = rect.h * zoom / (1. - crop[1] - crop[3]);
                    slide = slide.child(
                        frame
                            .id(("ordinary.slide.picture", index))
                            .role(Role::Group)
                            .aria_label(description.clone())
                            .child(
                                img(image.clone())
                                    .absolute()
                                    .w(px(w))
                                    .h(px(h))
                                    .left(px(-w * crop[0]))
                                    .top(px(-h * crop[1]))
                                    .object_fit(ObjectFit::Fill),
                            ),
                    );
                }
                Object::Shape {
                    geom,
                    fill,
                    stroke,
                    paragraphs,
                    padding,
                    anchor,
                    ..
                } => {
                    if geom == "ellipse" {
                        frame = frame.rounded_full();
                    } else if geom == "roundRect" {
                        frame = frame.rounded(px(8. * zoom));
                    }
                    if let Some(fill) = fill {
                        frame = frame.bg(rgb(*fill));
                    }
                    if let Some((color, width)) = stroke {
                        frame = frame
                            .border(px((width * zoom).clamp(0., 30.)))
                            .border_color(rgb(*color));
                    }
                    frame = frame
                        .flex()
                        .flex_col()
                        .pl(px(padding[0] * zoom))
                        .pt(px(padding[1] * zoom))
                        .pr(px(padding[2] * zoom))
                        .pb(px(padding[3] * zoom));
                    frame = match anchor.as_str() {
                        "ctr" => frame.justify_center(),
                        "b" => frame.justify_end(),
                        _ => frame,
                    };
                    frame = paint_paragraphs(frame, paragraphs, zoom);
                    slide = slide.child(frame);
                }
            }
        }
        slide
    }
}

fn paint_paragraphs(mut frame: Div, paragraphs: &[Paragraph], zoom: f32) -> Div {
    for paragraph in paragraphs {
        let mut line = div()
            .flex()
            .flex_wrap()
            .items_baseline()
            .flex_shrink_0()
            .min_h(px(1.));
        line = match paragraph.align.as_str() {
            "ctr" => line.justify_center(),
            "r" => line.justify_end(),
            _ => line,
        };
        for run in &paragraph.runs {
            let style = &run.style;
            let mut text = div()
                .text_size(px(style.size * zoom))
                .line_height(relative(1.15))
                .text_color(rgb(style.color));
            if style.bold {
                text = text.font_weight(FontWeight::BOLD);
            }
            if style.italic {
                text = text.italic();
            }
            if let Some(font) = &style.font {
                text = text.font_family(font.clone());
            }
            let body =
                StyledText::new(run.text.clone()).with_highlights(style.underline.then_some((
                    0..run.text.len(),
                    HighlightStyle {
                        underline: Some(UnderlineStyle {
                            thickness: px(1.),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                )));
            line = line.child(text.child(body));
        }
        frame = frame.child(line);
    }
    frame
}
