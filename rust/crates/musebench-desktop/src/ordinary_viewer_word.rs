//! Word's authored flow layout within an explicit page or reading section.
use super::super::pictures::Picture;
use super::{A, Deadline, Node, Result, W, child_xml, is};
use gpui_kit::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

#[path = "ordinary_viewer_word_style.rs"]
mod style;
#[path = "ordinary_viewer_word_table.rs"]
mod table;
#[path = "ordinary_viewer_word_grid.rs"]
mod geometry;
use style::{Format, Styles};
#[path = "ordinary_viewer_word_page.rs"]
mod display;
#[path = "ordinary_viewer_word_notes.rs"]
mod notes;
#[path = "ordinary_viewer_word_numbering.rs"]
mod numbering;
#[path = "ordinary_viewer_word_sections.rs"]
mod sections;

type Parts = BTreeMap<String, Vec<u8>>;
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is(*c, W, name))
}
fn attr<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<&'a str> {
    n.attributes()
        .find(|a| a.name() == name && a.namespace().is_some_and(|s| super::ns_matches(s, W)))
        .map(|a| a.value())
}
fn relationship<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<&'a str> {
    n.attributes()
        .find(|a| a.name() == name && matches!(a.namespace(), Some(OFFICE | STRICT)))
        .map(|a| a.value())
}
fn number(n: Node<'_, '_>, attr_name: &str) -> Option<f32> {
    attr(n, attr_name)?
        .parse::<i32>()
        .ok()
        .map(|v| v as f32 / 15.)
}
fn enabled(n: Node<'_, '_>) -> bool {
    !matches!(attr(n, "val"), Some("0" | "off" | "false"))
}

struct Media {
    image: Arc<RenderImage>,
    width: f32,
    height: f32,
    label: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AnchorAlign { Left, Center, Right }

// Support only an isolated top-and-bottom anchor with a zero paragraph offset.
// Other Word positioning, distances, layering and wrapping stay explicitly omitted.
fn anchor_alignment(drawing: Node<'_, '_>) -> Option<AnchorAlign> {
    let ns=drawing.tag_name().namespace()?;
    if drawing.tag_name().name()!="anchor" {return None;}
    for key in ["behindDoc", "simplePos"] {
        if drawing.attribute(key).is_some_and(|v| !matches!(v,"0"|"false")) {return None;}
    }
    for key in ["distT", "distB", "distL", "distR"] {
        if drawing.attribute(key).is_some_and(|v| v.parse::<u64>().ok()!=Some(0)) {return None;}
    }
    let direct=|name| drawing.children().filter(|n|n.has_tag_name((ns,name))).collect::<Vec<_>>();
    let h=direct("positionH"); let v=direct("positionV"); let wrap=direct("wrapTopAndBottom");
    if h.len()!=1 || v.len()!=1 || wrap.len()!=1 || h[0].attribute("relativeFrom")!=Some("column")
        || v[0].attribute("relativeFrom")!=Some("paragraph") {return None;}
    if drawing.children().any(|n|n.is_element() && n.tag_name().namespace()==Some(ns)
        && matches!(n.tag_name().name(),"wrapNone"|"wrapSquare"|"wrapTight"|"wrapThrough")) {return None;}
    for key in ["distT", "distB", "distL", "distR"] {
        if wrap[0].attribute(key).is_some_and(|x|x.parse::<u64>().ok()!=Some(0)) {return None;}
    }
    let position=v[0].children().filter(|n|n.is_element()).collect::<Vec<_>>();
    if position.len()!=1 || !position[0].has_tag_name((ns,"posOffset"))
        || position[0].text()?.trim().parse::<i64>().ok()!=Some(0) {return None;}
    let position=h[0].children().filter(|n|n.is_element()).collect::<Vec<_>>();
    if position.len()!=1 || !position[0].has_tag_name((ns,"align")) {return None;}
    match position[0].text()?.trim() {"left"=>Some(AnchorAlign::Left),"center"=>Some(AnchorAlign::Center),"right"=>Some(AnchorAlign::Right),_=>None}
}

enum Item {
    Text(String, Format),
    Picture(Media),
    Anchored(Media, AnchorAlign),
    Note { end: bool, id: i32, number: usize },
}
#[derive(Default)]
struct Paragraph {
    items: Vec<Item>,
    format: Format,
}
struct Cell {
    blocks: Vec<Block>,
    column: usize,
    columns: usize,
    appearance: table::Appearance,
}
enum Block {
    Text(Paragraph),
    Table {
        geometry: geometry::Grid,
        rows: Vec<Vec<Cell>>,
        top_border: Option<(u32, f32)>,
    },
}
#[derive(Clone)]
struct Paper {
    width: f32,
    height: f32,
    landscape: Option<bool>,
    top: f32,
    right: f32,
    bottom: f32,
    left: f32,
    header: f32,
    footer: f32,
    first: bool,
    even: bool,
    margins: BTreeMap<(bool, String), String>,
}
impl Paper {
    fn margin_text(&self, header: bool, index: usize, first_section_page: bool) -> Option<&str> {
        let lookup = |variant: &str| {
            self.margins
                .get(&(header, variant.into()))
                .map(String::as_str)
        };
        (self.first && first_section_page)
            .then(|| lookup("first"))
            .flatten()
            .or_else(|| {
                (self.even && index % 2 == 1)
                    .then(|| lookup("even"))
                    .flatten()
            })
            .or_else(|| lookup("default"))
    }
}
pub struct Layout {
    papers: Vec<Paper>,
    page_sections: Vec<(usize, usize)>,
    pages: Vec<Vec<Block>>,
    notes: Vec<Vec<(bool, usize, String)>>,
    omissions: BTreeSet<&'static str>,
}
struct Reader<'a> {
    parts: &'a Parts,
    budget: &'a Deadline,
    links: BTreeMap<String, (String, String)>,
    styles: Styles,
    lists: numbering::Lists,
    cache: BTreeMap<String, Arc<Picture>>,
    pixels: u64,
    items: usize,
    omissions: BTreeSet<&'static str>,
}
fn links(parts: &Parts) -> Result<BTreeMap<String, (String, String)>> {
    let mut out = BTreeMap::new();
    let path = "word/_rels/document.xml.rels";
    if !parts.contains_key(path) {
        return Ok(out);
    }
    let doc = child_xml(parts, path)?;
    for link in doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name((PKG, "Relationship")))
    {
        if link
            .attribute("TargetMode")
            .is_some_and(|m| !m.eq_ignore_ascii_case("Internal"))
        {
            continue;
        }
        let Some((authority, kind)) = link.attribute("Type").and_then(|s| s.rsplit_once('/'))
        else {
            continue;
        };
        if !matches!(authority, OFFICE | STRICT) {
            continue;
        }
        let Some(target) = link.attribute("Target") else {
            continue;
        };
        let relative = target.strip_prefix("/word/").unwrap_or(target);
        if relative.contains(['\\', ':', '?', '#', '%'])
            || relative
                .split('/')
                .any(|s| s.is_empty() || s.starts_with('.'))
        {
            continue;
        }
        if !matches!(
            kind,
            "image"
                | "header"
                | "footer"
                | "footnotes"
                | "endnotes"
                | "styles"
                | "settings"
                | "numbering"
        ) {
            continue;
        }
        let path = format!("word/{relative}");
        if parts.contains_key(&path)
            && out
                .insert(
                    link.attribute("Id").ok_or(super::BAD)?.into(),
                    (kind.into(), path),
                )
                .is_some()
        {
            return Err(super::BAD);
        }
    }
    Ok(out)
}
impl Reader<'_> {
    fn paper(&self, section: Option<Node<'_, '_>>) -> Result<Paper> {
        let mut p = Paper {
            width: 816.,
            height: 1056.,
            landscape: None,
            top: 96.,
            right: 96.,
            bottom: 96.,
            left: 96.,
            header: 48.,
            footer: 48.,
            first: false,
            even: false,
            margins: BTreeMap::new(),
        };
        if let Some(section) = section {
            if let Some(n) = child(section, "pgSz") {
                p.landscape = attr(n, "orient").map(|v| v == "landscape");
                p.width = number(n, "w").unwrap_or(p.width);
                p.height = number(n, "h").unwrap_or(p.height);
            }
            if let Some(n) = child(section, "pgMar") {
                for (name, value) in [
                    ("left", &mut p.left),
                    ("right", &mut p.right),
                    ("top", &mut p.top),
                    ("bottom", &mut p.bottom),
                    ("header", &mut p.header),
                    ("footer", &mut p.footer),
                ] {
                    *value = number(n, name).unwrap_or(*value).max(0.);
                }
            }
            p.first = child(section, "titlePg").is_some_and(enabled);
            if let Some((_, path)) = self.links.values().find(|(kind, _)| kind == "settings") {
                let settings = child_xml(self.parts, path)?;
                p.even = child(settings.root_element(), "evenAndOddHeaders").is_some_and(enabled);
            }
            for node in section
                .children()
                .filter(|n| is(*n, W, "headerReference") || is(*n, W, "footerReference"))
            {
                self.budget.check()?;
                let header = is(node, W, "headerReference");
                let Some((kind, path)) = relationship(node, "id").and_then(|id| self.links.get(id))
                else {
                    continue;
                };
                if kind != if header { "header" } else { "footer" } {
                    continue;
                }
                let document = child_xml(self.parts, path)?;
                if !is(
                    document.root_element(),
                    W,
                    if header { "hdr" } else { "ftr" },
                ) {
                    continue;
                }
                let lines: Vec<_> = document
                    .descendants()
                    .filter(super::word_paragraph)
                    .map(|para| super::word_inline(para).filter_map(super::inline_text).collect::<String>())
                    .collect();
                let text = lines.join("\n");
                if text.len() > 64000 {
                    return Err(super::LIMIT);
                }
                p.margins.insert(
                    (header, attr(node, "type").unwrap_or("default").into()),
                    text,
                );
            }
        }
        Ok(p)
    }
    fn picture(&mut self, node: Node<'_, '_>, cell: bool) -> Option<(Media, Option<AnchorAlign>)> {
        let drawing = node.children().find(|n| {
            n.is_element()
                && matches!(
                    n.tag_name().namespace(),
                    Some(
                        "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                            | "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing"
                    )
                )
                && matches!(n.tag_name().name(), "inline" | "anchor")
        })?;
        let anchor = if drawing.tag_name().name()=="anchor" {
            if cell {return None;}
            Some(anchor_alignment(drawing)?)
        } else {None};
        let direct = |name: &str| {
            drawing
                .children()
                .find(|n| n.has_tag_name((drawing.tag_name().namespace().unwrap_or(""), name)))
        };
        let extent = direct("extent")?;
        let size = |key: &str| {
            extent
                .attribute(key)?
                .parse::<u32>()
                .ok()
                .map(|v| v as f32 / 9525.)
                .filter(|n| *n > 0. && *n <= 8192.)
        };
        let (width, height) = (size("cx")?, size("cy")?);
        let name = direct("docPr")
            .and_then(|n| n.attribute("descr").or_else(|| n.attribute("name")))
            .unwrap_or("Embedded image");
        let id = drawing
            .descendants()
            .find(|n| is(*n, A, "blip"))
            .and_then(|n| relationship(n, "embed"))?;
        let (kind, path) = self.links.get(id)?;
        if kind != "image" || !path.starts_with("word/media/") {
            return None;
        }
        if !self.cache.contains_key(path) {
            let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
            let picture =
                Picture::open_limited(self.parts.get(path)?, &ext, self.budget, self.pixels)
                    .ok()?;
            self.pixels -= picture.decoded_pixels();
            self.cache.insert(path.clone(), Arc::new(picture));
        }
        Some((Media {
            image: self.cache.get(path)?.first_frame(),
            width,
            height,
            label: name.chars().take(256).collect(),
        }, anchor))
    }
    fn paragraph(&mut self, node: Node<'_, '_>, cell: Option<&table::Paint>) -> Result<Vec<Paragraph>> {
        let props = child(node, "pPr");
        let (mut para, base) = self.styles.paragraph(props, cell);
        let mut items = Vec::new();
        if para.list_id.is_some_and(|id| id != 0) {
            if let Some((label, format)) = self.lists.marker(&mut para, &base) {
                if !label.is_empty() {
                    items.push(Item::Text(label, format));
                }
            } else {
                self.omissions.insert("unavailable list labels");
            }
        }
        let mut out = vec![Paragraph {
            items,
            format: para.clone(),
        }];
        for run in node.descendants().filter(|n| is(*n, W, "r")) {
            self.budget.check()?;
            if run
                .ancestors()
                .skip(1)
                .take_while(|n| *n != node)
                .any(|n| is(n, W, "del") || is(n, W, "p") || is(n, W, "moveFrom"))
            {
                continue;
            }
            let fmt = self.styles.run(base.clone(), child(run, "rPr"));
            if fmt.hidden == Some(true) {
                continue;
            }
            for n in run.children().filter(|n| n.is_element()) {
                let page = is(n, W, "lastRenderedPageBreak")
                    || is(n, W, "br") && attr(n, "type") == Some("page");
                if page {
                    out.push(Paragraph {
                        items: vec![],
                        format: para.clone(),
                    });
                } else if is(n, W, "footnoteReference") || is(n, W, "endnoteReference") {
                    if let Some(id) = attr(n, "id").and_then(|v| v.parse::<i32>().ok()) {
                        out.last_mut().unwrap().items.push(Item::Note {
                            end: is(n, W, "endnoteReference"),
                            id,
                            number: 0,
                        });
                    }
                } else if is(n, W, "drawing") {
                    if let Some((image, anchor)) = self.picture(n, cell.is_some()) {
                        out.last_mut().unwrap().items.push(match anchor {
                            Some(align) => Item::Anchored(image, align),
                            None => Item::Picture(image),
                        })
                    } else {
                        self.omissions.insert("unavailable or floating images");
                    }
                } else {
                    let text = if is(n, W, "t") {
                        n.text().unwrap_or("")
                    } else if is(n, W, "tab") {
                        "\t"
                    } else if is(n, W, "br") || is(n, W, "cr") {
                        "\n"
                    } else if is(n, W, "noBreakHyphen") {
                        "\u{2011}"
                    } else if is(n, W, "softHyphen") {
                        "\u{ad}"
                    } else {
                        continue;
                    };
                    if !text.is_empty() {
                        out.last_mut()
                            .unwrap()
                            .items
                            .push(Item::Text(text.into(), fmt.clone()))
                    }
                }
                self.items += 1;
                if self.items > 20000 {
                    return Err(LAYOUT_LIMIT);
                }
            }
        }
        for paragraph in &mut out {
            if paragraph.items.iter().any(|item|matches!(item,Item::Anchored(..))) {
                if paragraph.items.len()!=1 {
                    paragraph.items.retain(|item|!matches!(item,Item::Anchored(..)));
                    self.omissions.insert("unsupported floating image layout");
                } else {
                    // The native viewer uses authored page breaks rather than a
                    // Word pagination engine, so vertical placement is approximate.
                    self.omissions.insert("floating image placement is approximate");
                }
            }
        }
        Ok(out)
    }
}
const LAYOUT_LIMIT: &str = "The document exceeds the formatted layout limit.";

pub fn parse(parts: &Parts, strings: &[String], budget: &Deadline) -> Result<Option<Layout>> {
    let result = parse_flow(parts, strings, budget);
    if matches!(result, Err(LAYOUT_LIMIT)) {
        Ok(None)
    } else {
        result
    }
}
fn parse_flow(parts: &Parts, strings: &[String], budget: &Deadline) -> Result<Option<Layout>> {
    let doc = child_xml(parts, "word/document.xml")?;
    let body = child(doc.root_element(), "body").ok_or(super::BAD)?;
    let links = links(parts)?;
    let style_part = links
        .values()
        .find(|(kind, _)| kind == "styles")
        .map(|(_, path)| path.as_str());
    let styles = Styles::open(parts, style_part)?;
    let numbering_part = links
        .values()
        .find(|(kind, _)| kind == "numbering")
        .map(|(_, path)| path.as_str());
    let lists = numbering::Lists::open(parts, numbering_part, budget)?;
    let mut reader = Reader {
        parts,
        budget,
        links,
        styles,
        lists,
        cache: BTreeMap::new(),
        pixels: 24 * 1024 * 1024,
        items: 0,
        omissions: BTreeSet::new(),
    };
    let mut flow = sections::Flow::new(&reader, child(body, "sectPr"))?;
    let mut todo = body.children().rev().collect::<Vec<_>>();
    while let Some(n) = todo.pop() {
        budget.check()?;
        if !n.is_element() {
            continue;
        }
        if is(n, W, "p") {
            let props = child(n, "pPr");
            if props
                .and_then(|p| child(p, "pageBreakBefore"))
                .is_some_and(enabled)
                && flow.has_content()
            {
                flow.split(None, true)?;
            }
            let section = props
                .and_then(|p| child(p, "sectPr"))
                .map(|node| flow.register(&reader, Some(node)))
                .transpose()?;
            let mut section = section;
            let mut paragraphs = reader.paragraph(n, None)?.into_iter().peekable();
            while let Some(para) = paragraphs.next() {
                let has_break = paragraphs.peek().is_some();
                flow.push(Block::Text(para))?;
                if has_break {
                    flow.split(section.take(), true)?;
                    // A break at the end of a run has no continuation paragraph.
                    if paragraphs.len() == 1
                        && paragraphs.peek().is_some_and(|p| p.items.is_empty())
                    {
                        break;
                    }
                }
            }
            if section.is_some() {
                flow.split(section, false)?;
            }
        } else if is(n, W, "tbl") {
            flow.push(reader.table(n)?)?;
        } else if ["sdt", "sdtContent", "customXml", "ins", "moveTo"]
            .iter()
            .any(|tag| is(n, W, tag))
        {
            todo.extend(n.children().rev());
        } else if ![
            "sectPr",
            "sdtPr",
            "bookmarkStart",
            "bookmarkEnd",
            "del",
            "moveFrom",
            "proofErr",
            "permStart",
            "permEnd",
        ]
        .iter()
        .any(|tag| is(n, W, tag))
        {
            reader.omissions.insert("unsupported document objects");
        }
    }
    let (papers, page_sections, mut pages) = flow.finish()?;
    // Long unpaginated source documents use bounded reading sections.
    if pages.len() != strings.len() {
        return Ok(None);
    }
    let notes = notes::collect(&reader, &mut pages)?;
    Ok(Some(Layout {
        papers,
        page_sections,
        pages,
        notes,
        omissions: reader.omissions,
    }))
}

#[cfg(test)]
pub(in super::super) fn assert_original_page(layout: &Layout) {
    let paper = layout.paper(0, true);
    assert_eq!(
        (paper.width, paper.height, paper.top, paper.left),
        (816., 1056., 96., 96.)
    );
    assert_eq!(layout.running(true, 0), Some("Fixture header"));
    assert_eq!(layout.running(false, 1), Some("Fixture footer"));
    let first = &layout.pages[0];
    let Block::Text(title) = &first[0] else {
        panic!("missing first paragraph")
    };
    assert!(
        matches!(&title.items[..],[Item::Text(t,f)] if t=="Word fixture first page" && f.bold==Some(true))
    );
    let pictures: Vec<_> = first
        .iter()
        .filter_map(|b| match b {
            Block::Text(p) => Some(&p.items),
            _ => None,
        })
        .flatten()
        .filter_map(|i| match i {
            Item::Picture(p) => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(pictures.len(), 1);
    let shot = pictures[0];
    assert_eq!(
        (shot.width, shot.height, shot.label.as_str()),
        (96., 72., "Fixture image")
    );
    assert_eq!(
        &shot.image.as_bytes(0).unwrap()[0..4],
        &[0xad, 0x64, 0x12, 255]
    );
    let table = first
        .iter()
        .find_map(|b| {
            if let Block::Table {
                rows, top_border, ..
            } = b
            {
                Some((rows, top_border))
            } else {
                None
            }
        })
        .unwrap();
    assert!(table.1.is_some());
    let Block::Text(cell) = &table.0[0][0].blocks[0] else {
        panic!("missing first cell paragraph")
    };
    assert!(matches!(&cell.items[..],[Item::Text(t,_)] if t=="Authored table cell"));
    assert!(layout.omissions.contains("unavailable or floating images"));
    let Block::Text(final_paragraph) = &layout.pages[1][0] else {
        panic!("missing second page")
    };
    assert!(
        matches!(&final_paragraph.items[..],[Item::Text(t,_)] if t=="Word fixture second page")
    );
}

#[cfg(test)]
pub(in super::super) fn assert_original_notes(layout: &Layout) {
    assert_eq!(
        layout.notes[0],
        [(false, 1, "Citation first page".to_owned())]
    );
    assert_eq!(
        layout.notes[1],
        [(true, 1, "Source at document end".to_owned())]
    );
    let Block::Text(para) = &layout.pages[0][0] else {
        panic!("expected a styled paragraph")
    };
    let Item::Text(_, style) = &para.items[0] else {
        panic!("expected a styled run")
    };
    assert_eq!(style.color, Some(0x28528b));
    assert_eq!(style.italic, Some(true));
    assert_eq!(style.bold, Some(true));
    assert_eq!(style.size, Some(24.));
    let labels: Vec<_> = layout.pages[1]
        .iter()
        .filter_map(|b| {
            let Block::Text(para) = b else { return None };
            let [Item::Text(label, _), Item::Text(text, _)] = &para.items[..] else {
                return None;
            };
            text.starts_with("List entry").then_some(label.as_str())
        })
        .collect();
    assert_eq!(
        labels,
        ["III.\t", "c.a)\u{a0}", "c.b)\u{a0}", "IV.\t", "d.a)\u{a0}"]
    );
}

#[cfg(test)]
mod floating_image_tests {
    use super::*;

    fn classify(xml: &str) -> Option<AnchorAlign> {
        let doc=roxmltree::Document::parse(xml).unwrap();
        anchor_alignment(doc.root_element())
    }

    #[::core::prelude::v1::test]
    fn only_simple_isolated_top_bottom_position_is_classified() {
        let xml=r#"<wp:anchor xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" behindDoc="0" simplePos="0" distT="0" distB="0"><wp:positionH relativeFrom="column"><wp:align>center</wp:align></wp:positionH><wp:positionV relativeFrom="paragraph"><wp:posOffset>0</wp:posOffset></wp:positionV><wp:wrapTopAndBottom/></wp:anchor>"#;
        assert_eq!(classify(xml),Some(AnchorAlign::Center));
        assert_eq!(classify(&xml.replace(">center<",">left<")),Some(AnchorAlign::Left));
        assert_eq!(classify(&xml.replace(">center<",">right<")),Some(AnchorAlign::Right));
        assert_eq!(classify(&xml.replace("relativeFrom=\"column\"","relativeFrom=\"page\"")),None);
        assert_eq!(classify(&xml.replace("<wp:posOffset>0", "<wp:posOffset>1")),None);
        assert_eq!(classify(&xml.replace("distT=\"0\"","distT=\"3\"")),None);
        assert_eq!(classify(&xml.replace("behindDoc=\"0\"","behindDoc=\"1\"")),None);
        assert_eq!(classify(&xml.replace("wrapTopAndBottom", "wrapSquare")),None);
    }
}
