use super::{Deadline, archive};
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::{BTreeMap, BTreeSet};
#[path = "ordinary_viewer_slides.rs"]
pub(super) mod slide_layout;

#[path = "ordinary_viewer_word.rs"]
pub(super) mod word_layout;

type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "The document does not contain a supported Office content layout.";
const LIMIT: &str = "The text or page count exceeds the local Office preview limits.";
const W: &str = "wordprocessingml/2006/main";
const C: &str = "drawingml/2006/chart";
const P: &str = "presentationml/2006/main";
const A: &str = "drawingml/2006/main";

fn ns_matches(uri: &str, family: &str) -> bool {
    let strict = match family {
        W => "wordprocessingml/main",
        P => "presentationml/main",
        A => "drawingml/main",
        C => "drawingml/chart",
        _ => return false,
    };
    uri.strip_prefix("http://schemas.openxmlformats.org/") == Some(family)
        || uri.strip_prefix("http://purl.oclc.org/ooxml/") == Some(strict)
}
fn is(node: Node<'_, '_>, family: &str, local: &str) -> bool {
    node.is_element()
        && node.tag_name().name() == local
        && node
            .tag_name()
            .namespace()
            .is_some_and(|uri| ns_matches(uri, family))
}
fn child_xml<'a>(parts: &'a BTreeMap<String, Vec<u8>>, path: &str) -> Result<Document<'a>> {
    let xml = std::str::from_utf8(parts.get(path).ok_or(BAD)?).map_err(|_| BAD)?;
    Document::parse_with_options(
        xml,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: 500000,
            ..Default::default()
        },
    )
    .map_err(|_| BAD)
}
fn main_part(parts: &BTreeMap<String, Vec<u8>>, slides: bool) -> Result<()> {
    let doc = child_xml(parts, "[Content_Types].xml")?;
    let (name, typ) = if slides {
        (
            "/ppt/presentation.xml",
            "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
        )
    } else {
        (
            "/word/document.xml",
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml",
        )
    };
    let root = doc.root_element();
    if root.tag_name().namespace()
        != Some("http://schemas.openxmlformats.org/package/2006/content-types")
        || !root.children().any(|n| {
            n.has_tag_name((root.tag_name().namespace().unwrap_or(""), "Override"))
                && n.attribute("PartName") == Some(name)
                && n.attribute("ContentType") == Some(typ)
        })
    {
        return Err(BAD);
    }
    Ok(())
}

pub(super) struct Office {
    pub pages: Vec<String>,
    pub slides: bool,
    pub header_footer: Vec<(String, String)>,
    pub layouts: Vec<Option<slide_layout::Layout>>,
    pub word_layout: Option<word_layout::Layout>,
}
struct Sections {
    pages: Vec<String>,
    used: usize,
}
impl Sections {
    fn new() -> Self {
        Self {
            pages: vec![String::new()],
            used: 0,
        }
    }
    fn push(&mut self, s: &str) -> Result<()> {
        if self.used + s.len() > 4 * 1024 * 1024 {
            return Err(LIMIT);
        }
        self.used += s.len();
        self.pages.last_mut().ok_or(BAD)?.push_str(s);
        Ok(())
    }
    fn next(&mut self) -> Result<()> {
        if self.pages.len() >= 300 {
            return Err(LIMIT);
        }
        self.pages.push(String::new());
        Ok(())
    }
    fn paragraph_end(&mut self) -> Result<()> {
        self.push("\n")?;
        // Independent reading sections keep very long unpaginated Word documents navigable.
        if self.pages.last().is_some_and(|s| s.len() >= 32000) {
            self.next()?;
        }
        Ok(())
    }
}
fn word_paragraph(n: &Node<'_, '_>) -> bool {
    is(*n, W, "p") && !n.ancestors().skip(1).any(|a| is(a, W, "del") || is(a, W, "moveFrom"))
}

// Follow the displayed revision when extracting selectable text. A nested
// paragraph (for example a text box) is read separately in authored order.
fn word_inline<'a, 'i>(p: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    let mut skip_to = 0;
    p.descendants().skip(1).filter(move |n| {
        if !n.is_element() || n.range().start < skip_to {
            return false;
        }
        let hidden = is(*n, W, "r") && n.children().find(|c| is(*c, W, "rPr"))
            .is_some_and(|props| props.children().any(|v| is(v, W, "vanish")
                && !v.attributes().any(|a| a.name() == "val" && matches!(a.value(), "0" | "off" | "false"))));
        if hidden || is(*n, W, "p") || is(*n, W, "del") || is(*n, W, "moveFrom")
            || is(*n, W, "pPr") || is(*n, W, "rPr")
        {
            skip_to = n.range().end;
            return false;
        }
        true
    })
}

fn inline_text<'a, 'i>(n: Node<'a, 'i>) -> Option<&'a str> {
    if is(n, W, "t") {
        n.text()
    } else if is(n, W, "tab") {
        Some("\t")
    } else if is(n, W, "br") || is(n, W, "cr") {
        Some("\n")
    } else if is(n, W, "noBreakHyphen") {
        Some("\u{2011}")
    } else if is(n, W, "softHyphen") {
        Some("\u{ad}")
    } else {
        None
    }
}

fn word(parts: &BTreeMap<String, Vec<u8>>, budget: &Deadline) -> Result<Vec<String>> {
    let doc = child_xml(parts, "word/document.xml")?;
    let body = doc
        .root_element()
        .children()
        .find(|n| is(*n, W, "body"))
        .ok_or(BAD)?;
    let mut sections = Sections::new();
    for paragraph in body.descendants().filter(word_paragraph) {
        budget.check()?;
        if paragraph.children().filter(|n| is(*n, W, "pPr")).flat_map(|p| p.children()).any(|n| {
            is(n, W, "pageBreakBefore")
                && !n
                    .attributes()
                    .any(|a| a.name() == "val" && matches!(a.value(), "0" | "off" | "false"))
        }) && sections.pages.last().is_some_and(|p| !p.is_empty())
        {
            sections.next()?;
        }
        for n in word_inline(paragraph) {
            if is(n, W, "lastRenderedPageBreak")
                || is(n, W, "br") && n.attributes().any(|a| a.name() == "type" && a.value() == "page")
            {
                sections.next()?;
            } else if let Some(s) = inline_text(n) {
                sections.push(s)?;
            }
        }
        sections.paragraph_end()?;
    }
    if sections.pages.len() > 1 && sections.pages.last().is_some_and(String::is_empty) {
        sections.pages.pop();
    }
    Ok(sections.pages)
}
fn slide_target(rel: &str) -> Result<String> {
    let target = rel.strip_prefix("/ppt/").unwrap_or(rel);
    let name = target.strip_prefix("slides/").ok_or(BAD)?;
    if name.is_empty()
        || name.len() > 240
        || name.contains(['/', '\\', ':', '#', '?', '%'])
        || !name.ends_with(".xml")
        || name.starts_with('.')
    {
        return Err(BAD);
    }
    Ok(format!("ppt/slides/{name}"))
}
fn pptx(
    parts: &BTreeMap<String, Vec<u8>>,
    budget: &Deadline,
) -> Result<(Vec<String>, Vec<Option<slide_layout::Layout>>)> {
    let doc = child_xml(parts, "ppt/presentation.xml")?;
    let size = slide_layout::size(&doc);
    let style_part = child_xml(parts, "ppt/tableStyles.xml").ok();
    let table_styles = slide_layout::table_styles(style_part.as_ref());
    let mut layouts = Vec::new();
    let mut images = slide_layout::ImageCache::default();
    let rels = child_xml(parts, "ppt/_rels/presentation.xml.rels")?;
    let mut targets = BTreeMap::new();
    for rel in rels.root_element().children().filter(|n| {
        n.has_tag_name((
            "http://schemas.openxmlformats.org/package/2006/relationships",
            "Relationship",
        ))
    }) {
        if !matches!(
            rel.attribute("Type"),
            Some(
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide"
                    | "http://purl.oclc.org/ooxml/officeDocument/relationships/slide"
            )
        ) {
            continue;
        }
        if rel.attribute("TargetMode").is_some_and(|m| m != "Internal") {
            return Err(BAD);
        }
        let id = rel.attribute("Id").ok_or(BAD)?;
        if targets
            .insert(id, slide_target(rel.attribute("Target").ok_or(BAD)?)?)
            .is_some()
        {
            return Err(BAD);
        }
    }
    let list = doc
        .root_element()
        .children()
        .find(|n| is(*n, P, "sldIdLst"))
        .ok_or(BAD)?;
    let mut sections = Sections {
        pages: Vec::new(),
        used: 0,
    };
    let mut seen = BTreeSet::new();
    for entry in list.children().filter(|n| is(*n, P, "sldId")) {
        budget.check()?;
        let id = entry
            .attributes()
            .find(|a| {
                a.name() == "id"
                    && matches!(
                        a.namespace(),
                        Some(
                            "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                                | "http://purl.oclc.org/ooxml/officeDocument/relationships"
                        )
                    )
            })
            .ok_or(BAD)?
            .value();
        let target = targets.get(id).ok_or(BAD)?;
        if !seen.insert(target) {
            return Err(BAD);
        }
        let slide = child_xml(parts, target)?;
        layouts.push(slide_layout::parse(
            parts,
            target,
            slide.root_element(),
            size,
            &mut images,
            &table_styles,
        ));
        if !is(slide.root_element(), P, "sld") {
            return Err(BAD);
        }
        sections.next()?;
        let chart_text: BTreeMap<_, _> = layouts
            .last()
            .and_then(Option::as_ref)
            .into_iter()
            .flat_map(|layout| &layout.objects)
            .filter_map(|obj| match obj {
                slide_layout::Object::Chart {
                    source_offset,
                    data,
                    ..
                } => Some((*source_offset, data)),
                _ => None,
            })
            .collect();
        let mut hidden_until = 0;
        for paragraph in slide.descendants().filter(Node::is_element) {
            if paragraph.range().start < hidden_until {
                continue;
            }
            if slide_layout::source_hidden(paragraph) {
                hidden_until = paragraph.range().end;
                continue;
            }
            if is(paragraph, P, "graphicFrame") {
                if let Some(chart) = chart_text.get(&paragraph.range().start) {
                    sections.push(&chart.reading_text())?;
                    sections.push("\n")?;
                }
            }
            if !is(paragraph, A, "p") {
                continue;
            }
            for n in paragraph.descendants().filter(|n| n.is_element()) {
                if is(n, A, "t") {
                    if let Some(s) = n.text() {
                        sections.push(s)?;
                    }
                } else if is(n, A, "br") {
                    sections.push("\n")?;
                }
            }
            sections.push("\n")?;
        }
    }
    if sections.pages.is_empty() {
        return Err(BAD);
    }
    Ok((sections.pages, layouts))
}
impl Office {
    pub fn open(bytes: &[u8], slides: bool, budget: &Deadline) -> Result<Self> {
        let parts = archive::parts(bytes, slides, budget)?;
        main_part(&parts, slides)?;
        let (pages, layouts) = if slides {
            pptx(&parts, budget)?
        } else {
            (word(&parts, budget)?, Vec::new())
        };
        let header_footer = if slides {
            Vec::new()
        } else {
            referenced_margins(&parts, budget)?
        };
        let word_layout = if !slides {
            word_layout::parse(&parts, &pages, budget)?
        } else {
            None
        };
        Ok(Self {
            pages,
            word_layout,
            slides,
            header_footer,
            layouts,
        })
    }
}

// Match the archive collector's internal Word relationship target rules.
// Paths are ZIP keys, preserving case and Unicode without filesystem resolution.
fn margin_part(target: &str) -> Result<String> {
    let local = target.strip_prefix("/word/").unwrap_or(target);
    if local.len() > 512 || !local.ends_with(".xml") || local.contains(['\\', ':', '%', '#', '?'])
        || local.chars().any(char::is_control)
        || local.split('/').any(|s| s.is_empty() || s.starts_with('.'))
    {
        return Err(BAD);
    }
    Ok(format!("word/{local}"))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn margin_part_preserves_nested_unicode_and_rejects_unsafe_targets() {
    assert_eq!(margin_part("/word/running/題名.xml").unwrap(), "word/running/題名.xml");
    assert_eq!(margin_part("running/Title.xml").unwrap(), "word/running/Title.xml");
    for target in ["../secret.xml", "running/../secret.xml", "a//b.xml", "a%2fb.xml",
        "https://example.test/a.xml", "/other/a.xml", "a\\b.xml", "a.xml#x"] {
        assert!(margin_part(target).is_err(), "{target}");
    }
}

// List a Word section's actual referenced running text separately. A text view
// cannot decide where Word's print engine placed a first/even/default header.
fn referenced_margins(
    parts: &BTreeMap<String, Vec<u8>>,
    budget: &Deadline,
) -> Result<Vec<(String, String)>> {
    let doc = child_xml(parts, "word/document.xml")?;
    if !parts.contains_key("word/_rels/document.xml.rels") {
        return Ok(Vec::new());
    }
    let rels = child_xml(parts, "word/_rels/document.xml.rels")?;
    let mut links = BTreeMap::new();
    for rel in rels.root_element().children().filter(|n| {
        n.has_tag_name((
            "http://schemas.openxmlformats.org/package/2006/relationships",
            "Relationship",
        ))
    }) {
        if rel
            .attribute("TargetMode")
            .is_some_and(|mode| mode != "Internal")
        {
            continue;
        }
        let Some((prefix, kind)) = rel.attribute("Type").and_then(|v| v.rsplit_once('/')) else {
            continue;
        };
        if !matches!(
            prefix,
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                | "http://purl.oclc.org/ooxml/officeDocument/relationships"
        ) || !matches!(kind, "header" | "footer")
        {
            continue;
        }
        let target = rel.attribute("Target").ok_or(BAD)?;
        let part = margin_part(target)?;
        if links.insert(rel.attribute("Id").ok_or(BAD)?, (kind, part)).is_some() {
            return Err(BAD);
        }
    }
    let mut result = Vec::new();
    let mut observed = BTreeSet::new();
    let mut total = 0;
    for n in doc
        .descendants()
        .filter(|n| is(*n, W, "headerReference") || is(*n, W, "footerReference"))
    {
        budget.check()?;
        let Some(id) = n.attributes().find(|a| {
            a.name() == "id"
                && matches!(
                    a.namespace(),
                    Some(
                        "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
                            | "http://purl.oclc.org/ooxml/officeDocument/relationships"
                    )
                )
        }) else {
            continue;
        };
        let Some((kind, part)) = links.get(id.value()) else {
            continue;
        };
        if (*kind == "header") != is(n, W, "headerReference") {
            return Err(BAD);
        }
        if !observed.insert(part) {
            continue;
        }
        let source = child_xml(parts, part)?;
        if !is(
            source.root_element(),
            W,
            if *kind == "header" { "hdr" } else { "ftr" },
        ) {
            return Err(BAD);
        }
        let mut lines = Vec::new();
        for p in source.descendants().filter(word_paragraph) {
            let line = word_inline(p).filter_map(inline_text).collect::<String>();
            total += line.len() + 1;
            if total > 64000 || result.len() >= 100 {
                return Err(LIMIT);
            }
            if !line.is_empty() {
                lines.push(line);
            }
        }
        if !lines.is_empty() {
            result.push((
                if *kind == "header" {
                    "Header".into()
                } else {
                    "Footer".into()
                },
                lines.join("\n"),
            ));
        }
    }
    Ok(result)
}
