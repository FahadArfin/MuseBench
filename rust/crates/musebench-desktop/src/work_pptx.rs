use crate::work_docx::{archive::Archive, xml};
use musebench_core::work::{document_print::source::Saved, json::js_stringify};
use serde_json::Value;
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write as _,
};
#[path = "work_pptx_chart.rs"]
mod chart;
#[path = "work_pptx_static.rs"]
mod fixed;
#[path = "work_pptx_groups.rs"]
mod groups;
#[path = "work_pptx_nodes.rs"]
mod nodes;
#[path = "work_pptx_rich.rs"]
mod rich;
#[path = "work_pptx_picture.rs"]
mod picture;
const XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const DRAW: &str = "http://schemas.openxmlformats.org/drawingml/2006";
const PPT: &str = "application/vnd.openxmlformats-officedocument.presentationml";
fn arr(v: &Value) -> &[Value] {
    v.as_array().expect("validated slide array")
}
fn string(v: &Value) -> &str {
    v.as_str().expect("validated slide text")
}
fn numeric(v: &Value) -> Result<String, &'static str> {
    js_stringify(v).map_err(|_| "Invalid PowerPoint cell")
}
fn color<'a>(v: &'a Value, fallback: &'a str) -> &'a str {
    v.as_str()
        .and_then(|s| s.strip_prefix('#'))
        .filter(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        .unwrap_or(fallback)
}
fn round(n: f64) -> i64 {
    (n + 0.5).floor() as i64
}
fn emu(v: &Value) -> i64 {
    round(v.as_f64().expect("validated slide geometry") * 12700.)
}
fn opacity(node: &Value) -> i64 {
    round(node["opacity"].as_f64().unwrap_or(1.) * 100_000.).clamp(0, 100_000)
}
fn font(family: &Value) -> Result<String, &'static str> {
    let primary = family.as_str().unwrap_or("").split(',').next().unwrap_or("")
        .trim().trim_matches(['\'', '"']).trim();
    xml(if primary.is_empty() { "Arial" } else { primary })
}
fn rel(id: &str, kind: &str, target: &str) -> String {
    format!(r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"/>"#)
}
fn relationships(rels: &[String]) -> String {
    format!(
        r#"{XML}<Relationships xmlns="{REL}">{}</Relationships>"#,
        rels.concat()
    )
}
/// Substitute only markers from our fixed XML. An escaped value is never scanned again.
fn template(source: &str, values: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = source;
    while let Some((prefix, slot)) = rest.split_once("@@") {
        let (key, tail) = slot
            .split_once("@@")
            .expect("fixed PowerPoint XML delimiter");
        out.push_str(prefix);
        out.push_str(
            values
                .iter()
                .find(|(k, _)| *k == key)
                .expect("fixed PowerPoint XML key")
                .1,
        );
        rest = tail;
    }
    out.push_str(rest);
    out
}
fn override_part(types: &mut String, part: &str, mime: &str) {
    write!(
        types,
        r#"<Override PartName="/{part}" ContentType="{mime}"/>"#
    )
    .unwrap();
}
pub(crate) fn warnings(saved: &Saved, range: &str) -> Result<Vec<String>, &'static str> {
    warnings_for(saved, range, false)
}

pub(crate) fn warnings_with_hidden(saved: &Saved, range: &str) -> Result<Vec<String>, &'static str> {
    warnings_for(saved, range, true)
}

fn warnings_for(saved: &Saved, range: &str, include_hidden: bool) -> Result<Vec<String>, &'static str> {
    let slides =
        musebench_core::work::slide_export::selected(&saved.document["data"], range, false)?;
    let hidden: usize = slides
        .iter()
        .map(|s| {
            arr(&s["nodes"])
                .iter()
                .filter(|n| n["hidden"] == true)
                .count()
        })
        .sum();
    let mut warnings = vec![
        "Text wrapping can differ if the fonts are missing on the computer opening this deck."
            .into(),
    ];
    let hidden_slides = slides.iter().filter(|s| s["hidden"] == true).count();
    if hidden_slides > 0 {
        warnings.push(format!(
            "The file retains {hidden_slides} hidden slide{} and any speaker notes. Recipients can reveal hidden slides.",
            if hidden_slides == 1 { "" } else { "s" }
        ));
    }
    if include_hidden && hidden > 0 {
        warnings.push(format!("The editable copy contains {hidden} hidden object(s). Recipients can reveal them."));
    }
    if hidden > 0 && !include_hidden {
        warnings.push(format!(
            "{hidden} hidden slide object{} omitted from editable PPTX.",
            if hidden == 1 { " was" } else { "s were" }
        ));
    }
    let mut seen = HashSet::new();
    for s in slides {
        let layout = groups::Layout::new(s, include_hidden);
        let name = string(&s["name"]);
        let mut warn = |message: &str| {
            let m = format!("{name} · {message}");
            if seen.insert(m.clone()) {
                warnings.push(m);
            }
        };
        if layout.interleaved {
            warn("Objects interleaved with other layers stay separate to preserve their stacking order.");
        }
        if layout.nodes.iter().any(|node| picture::color_adjusted(node)) {
            warn("PowerPoint approximates the picture color adjustments. Colors may differ.");
        }
        if layout.nodes.iter().any(|node| nodes::uses_default_color(node)) {
            warn("Some objects use default colors. Use hex colors or transparent for editable PPTX.");
        }
    }
    Ok(warnings)
}
// DrawingML represents line boundaries as paragraphs. Keep whitespace and
// encode carriage returns explicitly so XML newline normalization cannot alter it.
fn notes_xml(notes: &str) -> Result<String, &'static str> {
    let mut output = String::new();
    for line in notes.split('\n') {
        let text = xml(line)?.replace('\r', "&#13;");
        write!(output, r#"<a:p><a:r><a:rPr lang="en-US" dirty="0"/><a:t xml:space="preserve">{text}</a:t></a:r><a:endParaRPr lang="en-US" dirty="0"/></a:p>"#).unwrap();
    }
    Ok(output)
}

#[cfg(test)]
#[test]
fn notes_xml_preserves_whitespace_line_boundaries_and_carriage_returns() {
    let source = " leading \n\nlast\rline & \n";
    let xml = format!(r#"<root xmlns:a="{DRAW}/main">{}</root>"#, notes_xml(source).unwrap());
    let document = roxmltree::Document::parse(&xml).unwrap();
    let paragraphs: Vec<_> = document.root_element().children().filter(|n| n.is_element())
        .map(|p| p.descendants().find(|n| n.is_element() && n.tag_name().name() == "t")
            .and_then(|n| n.text()).unwrap_or("").to_owned()).collect();
    assert_eq!(paragraphs.join("\n"), source);
}

pub(crate) fn render(saved: &Saved, range: &str) -> Result<Vec<u8>, &'static str> {
    render_for(saved, range, false)
}

pub(crate) fn render_with_hidden(saved: &Saved, range: &str) -> Result<Vec<u8>, &'static str> {
    render_for(saved, range, true)
}

// Only fixed exporter-generated object markup is accepted. If its single
// nonvisual properties element changes, fail rather than reveal a hidden node.
fn hide_object(mut markup: String) -> Result<String, &'static str> {
    const PREFIX: &str = "<p:cNvPr ";
    let start = markup.find(PREFIX).ok_or("PowerPoint hidden object cannot be preserved")?;
    if markup[start + PREFIX.len()..].contains(PREFIX) {
        return Err("PowerPoint hidden object cannot be preserved");
    }
    let end = markup[start..].find('>').map(|i| start + i)
        .and_then(|i| i.checked_sub(1))
        .filter(|&i| markup.as_bytes()[i] == b'/')
        .ok_or("PowerPoint hidden object cannot be preserved")?;
    markup.insert_str(end, " hidden=\"1\"");
    Ok(markup)
}

#[cfg(test)]
#[test]
fn hidden_objects_require_unambiguous_nonvisual_properties() {
    for tag in ["sp", "pic", "graphicFrame"] {
        let input = format!(r#"<p:{tag}><p:cNvPr id="2" name="object"/></p:{tag}>"#);
        let marked = hide_object(input).unwrap();
        assert!(marked.contains(r#"name="object" hidden="1"/>"#));
    }
    assert!(hide_object("<p:sp/>".into()).is_err());
    assert!(hide_object(r#"<p:cNvPr id="1"><a:ext/></p:cNvPr>"#.into()).is_err());
    assert!(hide_object(r#"<p:cNvPr id="1"/><p:cNvPr id="2"/>"#.into()).is_err());
}

#[cfg(test)]
#[test]
fn hidden_layout_is_explicit_and_preserves_original_order() {
    let slide = serde_json::json!({"nodes":[
        {"id":"a","hidden":false}, {"id":"b","hidden":true}, {"id":"c","hidden":false}
    ]});
    let visible = groups::Layout::new(&slide, false);
    let all = groups::Layout::new(&slide, true);
    assert_eq!(visible.nodes.iter().map(|n| n["id"].as_str().unwrap()).collect::<Vec<_>>(), ["a", "c"]);
    assert_eq!(all.nodes.iter().map(|n| n["id"].as_str().unwrap()).collect::<Vec<_>>(), ["a", "b", "c"]);
}

fn render_for(saved: &Saved, range: &str, include_hidden: bool) -> Result<Vec<u8>, &'static str> {
    let layouts = musebench_core::work::slide_layout::Layouts::from_saved(saved);
    let doc = &saved.document;
    let data = &doc["data"];
    let slides = musebench_core::work::slide_export::selected(data, range, false)?;
    let mut p = Archive::for_presentation();
    for &(name, xml) in fixed::FIXED {
        p.add(name, xml.as_bytes())?;
    }
    p.add("ppt/theme/theme1.xml", fixed::theme(&data["theme"])?.as_bytes())?;
    let mut types = format!(
        r#"{XML}<Types xmlns="{TYPES}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpeg" ContentType="image/jpeg"/><Default Extension="xlsx" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"/>"#
    );
    for (path, suffix) in [
        ("ppt/presentation.xml", "presentation.main"),
        ("ppt/slideMasters/slideMaster1.xml", "slideMaster"),
        ("ppt/notesMasters/notesMaster1.xml", "notesMaster"),
        ("ppt/slideLayouts/slideLayout1.xml", "slideLayout"),
        ("ppt/presProps.xml", "presProps"),
        ("ppt/viewProps.xml", "viewProps"),
        ("ppt/tableStyles.xml", "tableStyles"),
    ] {
        override_part(&mut types, path, &format!("{PPT}.{suffix}+xml"));
    }
    override_part(
        &mut types,
        "ppt/theme/theme1.xml",
        "application/vnd.openxmlformats-officedocument.theme+xml",
    );
    override_part(
        &mut types,
        "docProps/core.xml",
        "application/vnd.openxmlformats-package.core-properties+xml",
    );
    override_part(
        &mut types,
        "docProps/app.xml",
        "application/vnd.openxmlformats-officedocument.extended-properties+xml",
    );
    let mut presentation_rels = vec![
        rel("rId1", "slideMaster", "slideMasters/slideMaster1.xml"),
        rel(
            "rNotesMaster",
            "notesMaster",
            "notesMasters/notesMaster1.xml",
        ),
    ];
    for (id, kind, path) in [
        ("rProps", "presProps", "presProps.xml"),
        ("rView", "viewProps", "viewProps.xml"),
        ("rTheme", "theme", "theme/theme1.xml"),
        ("rStyle", "tableStyles", "tableStyles.xml"),
    ] {
        presentation_rels.push(rel(id, kind, path));
    }
    let mut slide_ids = String::new();
    let mut titles = String::new();
    let mut images = BTreeMap::new();
    let metadata: BTreeMap<_, _> = doc["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|asset| Some((asset["id"].as_str()?, asset)))
        .collect();
    let mut charts = 0;
    for (i, slide) in slides.iter().enumerate() {
        let prepared = rich::slide(slide);
        let slide = &prepared;
        let n = i + 1;
        let rid = format!("rId{}", i + 2);
        write!(slide_ids, r#"<p:sldId id="{}" r:id="{rid}"/>"#, i + 256).unwrap();
        let title = match string(&slide["name"]) {
            "" => format!("Slide {n}"),
            name => xml(name)?,
        };
        write!(titles, "<vt:lpstr>{title}</vt:lpstr>").unwrap();
        presentation_rels.push(rel(&rid, "slide", &format!("slides/slide{n}.xml")));
        let mut slide_rels = vec![
            rel("rLayout", "slideLayout", "../slideLayouts/slideLayout1.xml"),
            rel(
                "rNotes",
                "notesSlide",
                &format!("../notesSlides/notesSlide{n}.xml"),
            ),
        ];
        let mut shapes = String::new();
        let mut names = BTreeMap::new();
        let layout = groups::Layout::new(slide, include_hidden);
        for (j, &node) in layout.nodes.iter().enumerate() {
            let mut relation = None;
            let mut meta = None;
            if node["type"] == "image" {
                let id = string(&node["assetId"]);
                meta = metadata.get(id).copied();
                let a = saved
                    .assets
                    .get(id)
                    .ok_or("Missing managed PowerPoint image")?;
                let leaf = if let Some(stored) = images.get(id) {
                    String::clone(stored)
                } else {
                    let ext = match a.media_type.as_str() {
                        "image/png" => "png",
                        "image/jpeg" => "jpeg",
                        _ => return Err("PowerPoint export supports managed PNG and JPEG images"),
                    };
                    let leaf = format!("image{}.{}", images.len() + 1, ext);
                    p.add(&format!("ppt/media/{leaf}"), &a.bytes)?;
                    images.insert(id.to_owned(), leaf.clone());
                    leaf
                };
                let id = format!("rObject{j}");
                slide_rels.push(rel(&id, "image", &format!("../media/{leaf}")));
                relation = Some(id);
            } else if node["type"] == "chart" {
                charts += 1;
                chart::add(&mut p, charts, node)?;
                let id = format!("rObject{j}");
                slide_rels.push(rel(&id, "chart", &format!("../charts/chart{charts}.xml")));
                relation = Some(id);
                override_part(
                    &mut types,
                    &format!("ppt/charts/chart{charts}.xml"),
                    "application/vnd.openxmlformats-officedocument.drawingml.chart+xml",
                );
            }
            // PptxGenJS counts textbox and shape names together, other types separately.
            let kind = string(&node["type"]);
            let next = names
                .entry(if kind == "shape" { "text" } else { kind })
                .or_insert(0);
            let mut object = nodes::render(node, j + 2, *next, relation.as_deref(), meta, layouts.for_node(node))?;
            if node["hidden"] == true {
                object = hide_object(object)?;
            }
            layout.append(&mut shapes, j, &object);
            *next += 1;
            if shapes.len() > 8 * 1024 * 1024 {
                return Err("PowerPoint slide exceeds the editable XML size limit");
            }
        }
        let nstr = n.to_string();
        let hidden = if slide["hidden"] == true {
            r#" show="0""#
        } else {
            ""
        };
        let path = format!("ppt/slides/slide{n}.xml");
        p.add(
            &path,
            template(
                include_str!("work_pptx_parts/slide.xml"),
                &[
                    ("NODES", &shapes),
                    ("NAME", &title),
                    ("HIDDEN", hidden),
                    ("BACKGROUND", color(&slide["background"], "FFFFFF")),
                ],
            )
            .as_bytes(),
        )?;
        override_part(&mut types, &path, &format!("{PPT}.slide+xml"));
        p.add(
            &format!("ppt/slides/_rels/slide{n}.xml.rels"),
            relationships(&slide_rels).as_bytes(),
        )?;
        let notes = notes_xml(slide["notes"].as_str().unwrap_or(""))?;
        let path = format!("ppt/notesSlides/notesSlide{n}.xml");
        p.add(
            &path,
            template(
                include_str!("work_pptx_parts/notes.xml"),
                &[("NUMBER", &nstr), ("NOTES", &notes)],
            )
            .as_bytes(),
        )?;
        override_part(&mut types, &path, &format!("{PPT}.notesSlide+xml"));
        p.add(
            &format!("ppt/notesSlides/_rels/notesSlide{n}.xml.rels"),
            relationships(&[
                rel("rId1", "notesMaster", "../notesMasters/notesMaster1.xml"),
                rel("rId2", "slide", &format!("../slides/slide{n}.xml")),
            ])
            .as_bytes(),
        )?;
    }
    let width = emu(&data["width"]).to_string();
    let height = emu(&data["height"]).to_string();
    p.add(
        "ppt/presentation.xml",
        template(
            include_str!("work_pptx_parts/presentation.xml"),
            &[
                ("WIDTH", &width),
                ("HEIGHT", &height),
                ("SLIDES", &slide_ids),
            ],
        )
        .as_bytes(),
    )?;
    p.add(
        "ppt/_rels/presentation.xml.rels",
        relationships(&presentation_rels).as_bytes(),
    )?;
    let core = format!(
        r#"{XML}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title><dc:subject>Editable Work presentation</dc:subject><dc:creator>MuseBench</dc:creator></cp:coreProperties>"#,
        xml(string(&doc["title"]))?
    );
    p.add("docProps/core.xml", core.as_bytes())?;
    let app = format!(
        r#"{XML}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties" xmlns:vt="http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes"><Application>Microsoft Office PowerPoint</Application><Slides>{n}</Slides><Notes>{n}</Notes><HiddenSlides>{hidden}</HiddenSlides><TitlesOfParts><vt:vector size="{n}" baseType="lpstr">{titles}</vt:vector></TitlesOfParts></Properties>"#,
        n = slides.len(),
        hidden = slides.iter().filter(|s| s["hidden"] == true).count()
    );
    p.add("docProps/app.xml", app.as_bytes())?;
    types.push_str("</Types>");
    p.add("[Content_Types].xml", types.as_bytes())?;
    p.finish()
}


#[cfg(test)]
#[test]
fn pptx_hidden_image_media_follows_selected_and_consented_objects() {
    use musebench_core::work::document_print::source::Media;
    use serde_json::json;
    use std::io::Read;

    // Inspect the actual ZIP parts emitted by Archive, including deflated media.
    fn parts(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
        let mut result = BTreeMap::new();
        let mut at = 0;
        while bytes.get(at..at + 4) == Some(&[0x50, 0x4b, 0x03, 0x04]) {
            let u16_at = |i| u16::from_le_bytes(bytes[i..i + 2].try_into().unwrap()) as usize;
            let u32_at = |i| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
            let method = u16_at(at + 8);
            let size = u32_at(at + 18);
            let name_len = u16_at(at + 26);
            let extra_len = u16_at(at + 28);
            let name = std::str::from_utf8(&bytes[at + 30..at + 30 + name_len]).unwrap().to_owned();
            let start = at + 30 + name_len + extra_len;
            let data = &bytes[start..start + size];
            let content = match method {
                0 => data.to_vec(),
                8 => {
                    let mut result = Vec::new();
                    flate2::read::DeflateDecoder::new(data).read_to_end(&mut result).unwrap();
                    result
                }
                _ => panic!("unexpected fixture ZIP method"),
            };
            assert!(result.insert(name, content).is_none());
            at = start + size;
        }
        result
    }
    let node = |id: &str, hidden: bool| json!({
        "type":"image", "id":id, "assetId":id, "hidden":hidden,
        "x":0, "y":0, "width":100, "height":100, "image":{}
    });
    let saved = Saved {
        document: json!({"title":"Media fixture", "assets":[], "data":{
            "width":720, "height":405, "slides":[
                {"name":"Visible", "hidden":false, "nodes":[node("visible",false),node("hidden-object",true)]},
                {"name":"Hidden", "hidden":true, "nodes":[node("hidden-slide",false),node("both-hidden",true)]}
            ]
        }}),
        assets: ["visible", "hidden-object", "hidden-slide", "both-hidden"].into_iter().map(|id| (
            id.to_owned(), Media { name:format!("{id}.png"), media_type:"image/png".into(), bytes:id.as_bytes().to_vec() }
        )).collect(),
    };
    let media = |archive: &BTreeMap<String, Vec<u8>>| -> Vec<Vec<u8>> {
        archive.iter().filter(|(path, _)| path.starts_with("ppt/media/"))
            .map(|(_, bytes)| bytes.clone()).collect()
    };
    let standard = parts(&render(&saved, "").unwrap());
    assert_eq!(media(&standard), [b"visible".to_vec(), b"hidden-slide".to_vec()]);
    assert!(std::str::from_utf8(&standard["ppt/slides/slide2.xml"]).unwrap().contains("show=\"0\""));
    let selected = parts(&render(&saved, "2").unwrap());
    assert_eq!(media(&selected), [b"hidden-slide".to_vec()]);
    let all_editable = parts(&render_with_hidden(&saved, "").unwrap());
    assert_eq!(media(&all_editable), [b"visible".to_vec(), b"hidden-object".to_vec(),
        b"hidden-slide".to_vec(), b"both-hidden".to_vec()]);
    let editable = parts(&render_with_hidden(&saved, "2").unwrap());
    assert_eq!(media(&editable), [b"hidden-slide".to_vec(), b"both-hidden".to_vec()]);
    let slide = std::str::from_utf8(&editable["ppt/slides/slide1.xml"]).unwrap();
    assert!(slide.contains("show=\"0\""));
    assert_eq!(slide.matches("hidden=\"1\"").count(), 1);
}
