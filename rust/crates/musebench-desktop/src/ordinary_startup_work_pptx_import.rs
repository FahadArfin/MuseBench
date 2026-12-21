//! Editable PowerPoint import. Relationships are keys in the bounded Office
//! archive, never filesystem paths, network locations or executable content.
use super::{xml, Deadline, Draft, Parts, INVALID, LIMIT};
use roxmltree::{Document, Node};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[path = "ordinary_startup_work_pptx_compat.rs"]
mod compat;
#[path = "ordinary_startup_work_pptx_connectors.rs"]
mod connectors;
#[path = "ordinary_startup_work_pptx_diagrams.rs"]
mod diagrams;
#[path = "ordinary_startup_work_pptx_graphics.rs"]
mod graphics;
#[path = "ordinary_startup_work_pptx_layout.rs"]
mod layout;
#[path = "ordinary_startup_work_pptx_lists.rs"]
mod lists;
#[path = "ordinary_startup_work_pptx_objects.rs"]
mod objects;
#[path = "ordinary_startup_work_pptx_paragraphs.rs"]
mod paragraphs;
#[path = "ordinary_startup_work_pptx_pictures.rs"]
mod pictures;
#[path = "work_pptx_rich.rs"]
mod rich;
#[path = "ordinary_startup_work_pptx_runs.rs"]
mod runs;
#[path = "ordinary_startup_work_pptx_text_frames.rs"]
mod text_frames;
#[path = "ordinary_startup_work_pptx_theme.rs"]
mod theme;
#[path = "ordinary_startup_work_pptx_transforms.rs"]
mod transforms;
use layout::Template;
use theme::{Palette, TextStyle};
use transforms::{geometry, Bounds, Transform};

type Result<T> = std::result::Result<T, &'static str>;
const MAIN: &str = "ppt/presentation.xml";
const EMU: f64 = 12_700.; // Work presentations are measured in points.
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const DGM: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const STRICT_R: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

fn is(n: Node<'_, '_>, ns: &str, name: &str) -> bool {
    if !n.is_element() || n.tag_name().name() != name {
        return false;
    }
    let Some(uri) = n.tag_name().namespace() else { return false };
    uri == ns
        || matches!(
            (ns, uri),
            (P, "http://purl.oclc.org/ooxml/presentationml/main")
                | (A, "http://purl.oclc.org/ooxml/drawingml/main")
                | (C, "http://purl.oclc.org/ooxml/drawingml/chart")
                | (DGM, "http://purl.oclc.org/ooxml/drawingml/diagram")
        )
}

fn child<'a, 'b>(n: Node<'a, 'b>, ns: &str, name: &str) -> Option<Node<'a, 'b>> {
    compat::elements(n).find(|v| is(*v, ns, name))
}

fn ref_id<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    match (n.attribute((R, name)), n.attribute((STRICT_R, name))) {
        (Some(id), None) | (None, Some(id)) => Some(id),
        _ => None,
    }
}

fn number(n: Node<'_, '_>, name: &str) -> Option<f64> {
    n.attribute(name)?.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn yes(n: Node<'_, '_>, key: &str) -> bool {
    n.attribute(key).map(str::trim)
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("on"))
}

fn disabled(n: Node<'_, '_>, key: &str) -> bool {
    n.attribute(key).map(str::trim)
        .is_some_and(|v| v == "0" || v.eq_ignore_ascii_case("false") || v.eq_ignore_ascii_case("off"))
}

fn group_hidden(tree: Node<'_, '_>) -> bool {
    child(tree, P, "nvGrpSpPr").and_then(|p| child(p, P, "cNvPr")).is_some_and(|p| yes(p, "hidden"))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn pptx_reference_tree_visibility_reaches_nested_groups() {
    let input = format!(r#"<p:spTree xmlns:p="{P}" show=" false ">
        <p:nvGrpSpPr><p:cNvPr hidden=" 1 "/></p:nvGrpSpPr><p:grpSp/>
    </p:spTree>"#);
    let doc = Document::parse(&input).unwrap();
    let tree = doc.root_element();
    let transform = Transform::tree(tree);
    assert!(disabled(tree, "show"));
    assert!(transform.hidden);
    assert!(transform.descend(child(tree, P, "grpSp").unwrap(), 1).unwrap().hidden);
}

#[derive(Default)]
struct Links {
    // A relationship's type and its location must both match the consumer.
    paths: BTreeMap<String, (&'static str, String)>,
    external: bool,
}

impl Links {
    fn target(&self, id: Option<&str>, kind: &str) -> Option<&str> {
        let (actual, path) = self.paths.get(id?)?;
        (*actual == kind).then_some(path.as_str())
    }

    fn single(&self, kind: &str) -> Option<&str> {
        let mut found = self.paths.values().filter(|(ty, _)| *ty == kind);
        let path = &found.next()?.1;
        found.next().is_none().then_some(path.as_str())
    }
}

fn part_name(base: &str, uri: &str, target: &str) -> Option<(&'static str, String)> {
    let kind = uri.strip_prefix(R).or_else(|| uri.strip_prefix(STRICT_R))?.strip_prefix('/')?;
    let (kind, folder) = match kind {
        "slide" if base == MAIN => ("slide", "slides"),
        "image" => ("image", "media"),
        "slideLayout" if base.starts_with("ppt/slides/") => ("slideLayout", "slideLayouts"),
        "slideMaster" if base.starts_with("ppt/slideLayouts/") => ("slideMaster", "slideMasters"),
        "theme" if base.starts_with("ppt/slideMasters/") => ("theme", "theme"),
        "notesSlide" => ("notesSlide", "notesSlides"),
        "chart" => ("chart", "charts"),
        "diagramData" if base.starts_with("ppt/slides/") || base.starts_with("ppt/slideLayouts/")
            || base.starts_with("ppt/slideMasters/") => ("diagramData", "diagrams"),
        _ => return None,
    };
    let target = target.strip_prefix("/ppt/").or_else(|| {
        if base == MAIN {
            Some(target)
        } else {
            target.strip_prefix("../")
        }
    })?;
    let leaf = target.strip_prefix(folder)?.strip_prefix('/')?;
    if leaf.is_empty()
        || leaf.len() > 512
        || leaf.starts_with('.')
        || leaf.contains(['/', '\\', ':', '#', '?', '%'])
        || leaf.chars().any(char::is_control)
        || (kind != "image" && !leaf.ends_with(".xml"))
    {
        return None;
    }
    Some((kind, format!("ppt/{folder}/{leaf}")))
}

struct Import<'a, 'b, 'd> {
    parts: &'a Parts,
    budget: &'b Deadline<'d>,
    xml_left: usize,
    nodes: usize,
    groups: usize,
    text_frames: BTreeMap<String, text_frames::Frame>,
    paragraphs: paragraphs::Plans,
    inherited: usize,
    scanned: usize,
    cells: usize,
    table_grids: BTreeMap<String, (Vec<u64>, Vec<u64>, Vec<musebench_core::work::slide_layout::TableMerge>)>,
    table_grid_entries: usize,
    bytes: usize,
    images: Vec<(String, Vec<u8>)>,
    image_aspects: Vec<f64>,
    image_ids: BTreeMap<String, Option<usize>>,
    hashes: BTreeMap<[u8; 32], usize>,
    image_bytes: usize,
    converted_pixels: u64,
    hidden: usize,
    notes: usize,
    slide_number: usize,
    warnings: BTreeMap<&'static str, BTreeSet<usize>>,
}

impl<'a> Import<'a, '_, '_> {
    fn warn(&mut self, text: &'static str) {
        self.warnings.entry(text).or_default().insert(self.slide_number);
    }

    fn document(&mut self, path: &str) -> Result<Document<'a>> {
        self.budget.check()?;
        // Also bound cumulative parsing when a tiny deck reuses a large
        // layout, notes or chart part many times.
        let len = self.parts.get(path).ok_or(INVALID)?.len();
        self.xml_left = self.xml_left.checked_sub(len).ok_or(LIMIT)?;
        xml(self.parts, path)
    }

    fn links(&mut self, base: &str) -> Result<Links> {
        let (dir, leaf) = base.rsplit_once('/').ok_or(INVALID)?;
        let path = format!("{dir}/_rels/{leaf}.rels");
        let mut links = Links::default();
        if !self.parts.contains_key(&path) {
            return Ok(links);
        }
        let doc = self.document(&path)?;
        let root = doc.root_element();
        if !root.has_tag_name((RELS, "Relationships")) {
            return Err(INVALID);
        }
        let mut ids = BTreeSet::new();
        for link in root.children().filter(Node::is_element) {
            if ids.len() >= 4096 {
                return Err(LIMIT);
            }
            if !link.has_tag_name((RELS, "Relationship")) {
                return Err(INVALID);
            }
            let id = link.attribute("Id").filter(|s| !s.is_empty() && s.len() <= 512).ok_or(INVALID)?;
            if !ids.insert(id) {
                return Err(INVALID);
            }
            if link.attribute("TargetMode").is_some_and(|mode| mode != "Internal") {
                links.external = true;
                continue;
            }
            let uri = link.attribute("Type").ok_or(INVALID)?;
            let target = link.attribute("Target").ok_or(INVALID)?;
            if let Some(pair) = part_name(base, uri, target) {
                links.paths.insert(id.to_owned(), pair);
            } else if (base.starts_with("ppt/slides/") && uri.ends_with("/slideLayout"))
                || (base.starts_with("ppt/slideLayouts/") && uri.ends_with("/slideMaster"))
                || (base.starts_with("ppt/slideMasters/") && uri.ends_with("/theme"))
            {
                self.warn("Unsupported layout or theme references omitted");
            } else if base.starts_with("ppt/slides/") && uri.ends_with("/notesSlide") {
                self.warn("Unsupported speaker notes references omitted");
            }
        }
        Ok(links)
    }

    fn image(&mut self, path: &str) -> Result<Option<usize>> {
        if let Some(id) = self.image_ids.get(path) {
            return Ok(*id);
        }
        self.budget.check()?;
        let parts = self.parts;
        let Some(bytes) = parts.get(path) else { return Ok(None) };
        let ext = path.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
        let expected = match ext.as_str() {
            "jpg" | "jpeg" => image::ImageFormat::Jpeg,
            "png" => image::ImageFormat::Png,
            "webp" => image::ImageFormat::WebP,
            _ => return Ok(None),
        };
        self.image_ids.insert(path.to_owned(), None);
        if bytes.len() > 8 * 1024 * 1024 || image::guess_format(bytes).ok() != Some(expected) {
            return Ok(None);
        }
        let hash: [u8; 32] = Sha256::digest(bytes).into();
        if let Some(&index) = self.hashes.get(&hash) {
            self.image_ids.insert(path.to_owned(), Some(index));
            return Ok(Some(index));
        }
        let index = self.images.len();
        if index >= 64 || self.image_bytes >= 16 * 1024 * 1024 {
            self.warn("Pictures beyond Work’s image count or size limits omitted");
            return Ok(None);
        }
        let Some((ext, media, aspect)) = self.picture_asset(bytes, &ext, expected) else {
            return Ok(None);
        };
        self.budget.check()?;
        if !picture_bytes_fit(self.image_bytes, media.len()) {
            self.warn("Pictures beyond Work’s image count or size limits omitted");
            return Ok(None);
        }
        self.image_bytes += media.len();
        self.images.push((ext, media));
        self.image_aspects.push(aspect);
        self.image_ids.insert(path.to_owned(), Some(index));
        self.hashes.insert(hash, index);
        Ok(Some(index))
    }

    fn count_bytes(&mut self, value: &Value) -> Result<()> {
        self.bytes += musebench_core::work::json::js_json_utf8_len(value).map_err(|_| LIMIT)?;
        if self.bytes > 16 * 1024 * 1024 {
            return Err(LIMIT);
        }
        Ok(())
    }

    fn notes_text(&mut self, path: &str) -> Result<String> {
        let doc = self.document(path)?;
        let root = doc.root_element();
        if !is(root, P, "notes") {
            return Err(INVALID);
        }
        let tree = child(root, P, "cSld").and_then(|s| child(s, P, "spTree")).ok_or(INVALID)?;
        let mut notes = String::new();
        let mut hidden_groups = BTreeMap::new();
        // Notes can contain a tree of grouped text boxes. Follow only real
        // drawing groups through the chosen compatibility branch, excluding extensions.
        for shape in compat::descendants(tree).filter(|n| is(*n, P, "sp")) {
            self.budget.check()?;
            if !shape.ancestors().skip(1).take_while(|n| *n != tree).all(|n| {
                is(n, P, "grpSp") || is(n, compat::MC, "AlternateContent")
                    || is(n, compat::MC, "Choice") || is(n, compat::MC, "Fallback")
            }) {
                continue;
            }
            let props = child(shape, P, "nvSpPr");
            if props.and_then(|n| child(n, P, "cNvPr")).is_some_and(|n| yes(n, "hidden"))
                || shape.ancestors().skip(1).any(|n| {
                    (n == tree || is(n, P, "grpSp"))
                        && *hidden_groups.entry(n.range().start).or_insert_with(|| group_hidden(n))
                })
            {
                self.warn("Hidden speaker notes omitted and retained in the original");
                continue;
            }
            let role = props
                .and_then(|n| child(n, P, "nvPr"))
                .and_then(|n| child(n, P, "ph"))
                .and_then(|n| n.attribute("type"));
            if matches!(role, Some("sldNum" | "sldImg" | "hdr" | "ftr" | "dt")) {
                continue;
            }
            if let Some(body) = child(shape, P, "txBody") {
                let text = self.editable_text(body, 100_000, lists::Defaults::default(), false)?;
                if !text.is_empty() {
                    if !notes.is_empty() {
                        notes.push('\n');
                    }
                    notes.push_str(&text);
                    if notes.len() > 400_000 {
                        return Err(LIMIT);
                    }
                }
            }
        }
        if notes.encode_utf16().count() > 100_000 {
            return Err(LIMIT);
        }
        Ok(notes)
    }

    fn slide(&mut self, path: &str, dimensions: (f64, f64), presentation_style: Option<Node<'_, '_>>) -> Result<Value> {
        let doc = self.document(path)?;
        let root = doc.root_element();
        if !is(root, P, "sld") {
            return Err(INVALID);
        }
        let links = self.links(path)?;
        if links.external {
            self.warn("External links ignored");
        }
        let common = child(root, P, "cSld").ok_or(INVALID)?;
        let hidden = disabled(root, "show");
        self.hidden += usize::from(hidden);
        self.scanned = 0;
        let (background, nodes) = self.scenery(root, &links, dimensions, presentation_style)?;
        let notes = match links.single("notesSlide") {
            Some(path) => match self.notes_text(path) {
                Ok(notes) => notes,
                Err(INVALID) => {
                    self.warn("Missing or unreadable notes omitted");
                    String::new()
                }
                Err(e) => return Err(e),
            },
            None => {
                if links.paths.values().any(|(kind, _)| *kind == "notesSlide") {
                    self.warn("Ambiguous speaker notes references omitted");
                }
                String::new()
            },
        };
        self.notes += usize::from(!notes.is_empty());
        let index = self.slide_number;
        let name = common
            .attribute("name")
            .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 240)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Slide {index}"));
        let mut slide = json!({
            "id":format!("office-slide-{index}"), "name":name, "background":background, "notes":notes,
        });
        if hidden {
            slide["hidden"] = true.into();
        }
        self.count_bytes(&slide)?;
        slide["nodes"] = Value::Array(nodes);
        Ok(slide)
    }
}

fn picture_bytes_fit(current: usize, next: usize) -> bool {
    current.checked_add(next).is_some_and(|total| total <= 16 * 1024 * 1024)
}

#[test]
fn picture_budget_includes_the_next_image() {
    let limit = 16 * 1024 * 1024;
    assert!(picture_bytes_fit(limit - 1, 1));
    assert!(!picture_bytes_fit(limit - 1, 2));
    assert!(!picture_bytes_fit(usize::MAX, 1));
}

pub(super) fn parse(parts: &Parts, budget: &Deadline<'_>) -> Result<Draft> {
    let mut import = Import {
        parts,
        budget,
        xml_left: 96 * 1024 * 1024,
        nodes: 0,
        cells: 0,
        table_grids: BTreeMap::new(),
        table_grid_entries: 0,
        bytes: 0,
        groups: 0,
        text_frames: BTreeMap::new(),
        paragraphs: Default::default(),
        inherited: 0,
        scanned: 0,
        images: Vec::new(),
        image_aspects: Vec::new(),
        image_ids: BTreeMap::new(),
        hashes: BTreeMap::new(),
        image_bytes: 0,
        converted_pixels: 0,
        hidden: 0,
        notes: 0,
        slide_number: 0,
        warnings: BTreeMap::new(),
    };
    let doc = import.document(MAIN)?;
    let root = doc.root_element();
    if !is(root, P, "presentation") {
        return Err(INVALID);
    }
    let size = child(root, P, "sldSz").ok_or(INVALID)?;
    let dimension =
        |key| number(size, key).map(|n| n / EMU).filter(|n| (72.0..=10_000.0).contains(n)).ok_or(INVALID);
    let (width, height) = (dimension("cx")?, dimension("cy")?);
    let mut data = json!({"width":width, "height":height});
    let order = child(root, P, "sldIdLst").ok_or(INVALID)?;
    let presentation_style = child(root, P, "defaultTextStyle");
    let links = import.links(MAIN)?;
    let mut visited = BTreeSet::new();
    let mut slides = Vec::new();
    for slide in compat::elements(order).filter(|s| is(*s, P, "sldId")) {
        if slides.len() >= 500 {
            return Err(LIMIT);
        }
        let path = links.target(ref_id(slide, "id"), "slide").ok_or(INVALID)?;
        if !visited.insert(path) {
            return Err(INVALID);
        }
        import.slide_number = slides.len() + 1;
        slides.push(import.slide(path, (width, height), presentation_style)?);
    }
    if slides.is_empty() {
        return Err(INVALID);
    }
    budget.check()?;
    let slide_count = slides.len();
    import.fit_picture_copies(&mut slides)?;
    data["slides"] = Value::Array(slides);
    import.add_text_frames(&mut data)?;
    import.add_styled_paragraphs(&mut data)?;
    let mut validation = musebench_core::work::ValidationContext {
        asset_ids: Some((0..import.images.len()).map(|i| format!("office-image-{i}")).collect()),
        ..Default::default()
    };
    budget.check()?;
    musebench_core::work::json::check_json_budget(&data).map_err(|_| LIMIT)?;
    let data = musebench_core::work::slides::validate(&data, &mut validation).map_err(|_| INVALID)?;
    budget.check()?;
    let table_grids = import.ordered_table_grids(&data);
    let mut summary = format!(
        "{} slides · {} editable objects · {} embedded images · {} slides with speaker notes\n{:.1} × {:.1} pt",
        slide_count, import.nodes, import.images.len(), import.notes, width, height,
    );
    if import.hidden != 0 {
        summary.push_str(&format!("\n{} hidden slides remain hidden during presentation.", import.hidden));
        if import.hidden == slide_count {
            summary.push_str(" Unhide a slide before presenting.");
        }
    }
    if import.inherited > 0 {
        summary.push_str(&format!(
            "\n{} layout and master objects are editable copies on individual slides.",
            import.inherited
        ));
    }
    summary.push_str("\nEmbedded fonts are omitted. Mixed text styles may use separate editable boxes.");
    if links.external {
        summary.push_str("\nExternal presentation links were ignored.");
    }
    let mut slide_warnings: BTreeMap<usize, Vec<&'static str>> = (1..=slide_count)
        .map(|index| {
            let mut warnings = vec!["Embedded fonts are omitted. Mixed text styles may use separate editable boxes."];
            if links.external {
                warnings.push("External presentation links were ignored.");
            }
            (index, warnings)
        }).collect();
    for (message, affected) in import.warnings {
        for index in &affected {
            if let Some(warnings) = slide_warnings.get_mut(index) {
                warnings.push(message);
            }
        }
        let list = affected.iter().take(4).map(usize::to_string).collect::<Vec<_>>().join(", ");
        let more = if affected.len() > 4 { "…" } else { "" };
        summary.push_str(&format!("\n{message} · slides {list}{more}"));
    }
    Ok(Draft { data, images: import.images, summary, slide_warnings, table_grids })
}

#[cfg(test)]
#[test]
fn pptx_presentation_and_master_text_defaults_precede_direct_formatting() {
    use std::time::{Duration, Instant};
    let presentation = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
      <p:sldIdLst><p:sldId id="256" r:id="rSlide"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/>
      <p:defaultTextStyle><a:defPPr><a:defRPr><a:latin typeface="Tahoma"/><a:solidFill><a:srgbClr val="336699"/></a:solidFill></a:defRPr></a:defPPr>
        <a:lvl1pPr algn="ctr"><a:defRPr sz="3200" i="1"/></a:lvl1pPr><a:lvl2pPr algn="ctr"><a:defRPr sz="1900"/></a:lvl2pPr></p:defaultTextStyle>
    </p:presentation>"#;
    let presentation_links = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rSlide" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
    let slide = br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree>
      <p:sp><p:nvSpPr><p:cNvPr id="1" name="Inherited"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="127000" y="127000"/><a:ext cx="3810000" cy="762000"/></a:xfrm></p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Inherited</a:t></a:r></a:p></p:txBody></p:sp>
      <p:sp><p:nvSpPr><p:cNvPr id="2" name="Direct"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="127000" y="1270000"/><a:ext cx="3810000" cy="762000"/></a:xfrm></p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr algn="l"><a:defRPr sz="1800" b="0"/></a:pPr>
          <a:r><a:rPr i="0"><a:solidFill><a:srgbClr val="AA2200"/></a:solidFill></a:rPr><a:t>Direct</a:t></a:r></a:p></p:txBody></p:sp>
      <p:sp><p:nvSpPr><p:cNvPr id="3" name="Layout"/><p:cNvSpPr/><p:nvPr><p:ph idx="7"/></p:nvPr></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="127000" y="2540000"/><a:ext cx="3810000" cy="762000"/></a:xfrm></p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Layout</a:t></a:r></a:p></p:txBody></p:sp>
      <p:sp><p:nvSpPr><p:cNvPr id="5" name="Nested"/><p:cNvSpPr/><p:nvPr><p:ph idx="7"/></p:nvPr></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="127000" y="3810000"/><a:ext cx="3810000" cy="762000"/></a:xfrm></p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr lvl="1"/><a:r><a:t>Nested</a:t></a:r></a:p></p:txBody></p:sp>
      <p:sp><p:nvSpPr><p:cNvPr id="6" name="Deep"/><p:cNvSpPr/><p:nvPr><p:ph idx="7"/></p:nvPr></p:nvSpPr>
        <p:spPr><a:xfrm><a:off x="127000" y="4826000"/><a:ext cx="3810000" cy="762000"/></a:xfrm></p:spPr>
        <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr lvl="8"/><a:r><a:t>Deep</a:t></a:r></a:p></p:txBody></p:sp>
    </p:spTree></p:cSld></p:sld>"#;
    let slide_links = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rLayout" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/></Relationships>"#;
    let layout = br#"<p:sldLayout xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree>
      <p:sp><p:nvSpPr><p:cNvPr id="4" name="Layout placeholder"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="7"/></p:nvPr></p:nvSpPr><p:spPr/>
        <p:txBody><a:bodyPr/><a:lstStyle><a:lvl1pPr algn="r"><a:defRPr sz="2400" b="1"/></a:lvl1pPr><a:lvl2pPr algn="l"/><a:lvl9pPr><a:defRPr sz="1100"/></a:lvl9pPr></a:lstStyle><a:p/></p:txBody>
      </p:sp></p:spTree></p:cSld></p:sldLayout>"#;
    let layout_links = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rMaster" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/></Relationships>"#;
    let master = br#"<p:sldMaster xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree/></p:cSld><p:txStyles><p:bodyStyle><a:lvl2pPr><a:defRPr b="1"/></a:lvl2pPr></p:bodyStyle><p:otherStyle><a:defPPr><a:defRPr sz="2800" b="1"/></a:defPPr></p:otherStyle></p:txStyles></p:sldMaster>"#;
    let parts = BTreeMap::from([
        (MAIN.into(), presentation.to_vec()),
        ("ppt/_rels/presentation.xml.rels".into(), presentation_links.to_vec()),
        ("ppt/slides/slide1.xml".into(), slide.to_vec()),
        ("ppt/slides/_rels/slide1.xml.rels".into(), slide_links.to_vec()),
        ("ppt/slideLayouts/slideLayout1.xml".into(), layout.to_vec()),
        ("ppt/slideLayouts/_rels/slideLayout1.xml.rels".into(), layout_links.to_vec()),
        ("ppt/slideMasters/slideMaster1.xml".into(), master.to_vec()),
    ]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(15), current: &|| true };
    let draft = parse(&parts, &budget).unwrap();
    let nodes = draft.data["slides"][0]["nodes"].as_array().unwrap();
    let inherited = &nodes.iter().find(|node| node["text"] == "Inherited").unwrap()["style"];
    assert_eq!(inherited["fontFamily"], "Tahoma");
    assert_eq!(inherited["fontSize"].as_f64(), Some(28.));
    assert_eq!(inherited["fontWeight"], 700);
    assert_eq!(inherited["fontStyle"], "italic");
    assert_eq!(inherited["textAlign"], "center");
    assert_eq!(inherited["color"], "#336699");
    let layout_style = &nodes.iter().find(|node| node["text"] == "Layout").unwrap()["style"];
    assert_eq!(layout_style["fontFamily"], "Tahoma");
    assert_eq!(layout_style["fontSize"].as_f64(), Some(24.));
    assert_eq!(layout_style["fontWeight"], 700);
    assert_eq!(layout_style["fontStyle"], "italic");
    assert_eq!(layout_style["textAlign"], "right");
    assert_eq!(layout_style["color"], "#336699");
    let nested = &nodes.iter().find(|node| node["text"] == "Nested").unwrap()["style"];
    assert_eq!(nested["fontSize"].as_f64(),Some(19.));
    assert_eq!(nested["fontWeight"],700);
    assert_eq!(nested["fontStyle"],"normal");
    assert_eq!(nested["textAlign"],"left");
    let deep = &nodes.iter().find(|node| node["text"] == "Deep").unwrap()["style"];
    assert_eq!(deep["fontSize"].as_f64(),Some(11.));
    assert_eq!(deep["fontWeight"],400);
    assert_eq!(deep["fontFamily"],"Tahoma");
    let direct = &nodes.iter().find(|node| node["text"] == "Direct").unwrap()["style"];
    assert_eq!(direct["fontSize"].as_f64(), Some(18.));
    assert_eq!(direct["fontWeight"], 400);
    assert_eq!(direct["fontStyle"], "normal");
    assert_eq!(direct["textAlign"], "left");
    assert_eq!(direct["color"], "#AA2200");
}


#[cfg(test)]
#[::core::prelude::v1::test]
fn pptx_decimal_numbering_remains_editable_through_export() {
    use musebench_core::work::document_print::source::Saved;
    use std::time::{Duration, Instant};
    let presentation = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rSlide"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#;
    let links = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rSlide" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
    let slide = br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree>
      <p:sp><p:nvSpPr><p:cNvPr id="2" name="Numbered"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="127000" y="127000"/><a:ext cx="5080000" cy="2540000"/></a:xfrm></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:buAutoNum type="arabicParenR" startAt="4"/></a:pPr><a:r><a:t>First</a:t></a:r></a:p>
      <a:p><a:pPr><a:buAutoNum type="arabicParenR"/></a:pPr><a:r><a:t>Second</a:t></a:r></a:p></p:txBody></p:sp>
      <p:sp><p:nvSpPr><p:cNvPr id="3" name="Nested"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="127000" y="3000000"/><a:ext cx="5080000" cy="1270000"/></a:xfrm></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr lvl="1"><a:buAutoNum type="romanUcPeriod"/></a:pPr><a:r><a:t>Nested</a:t></a:r></a:p></p:txBody></p:sp>
    </p:spTree></p:cSld></p:sld>"#;
    let parts = BTreeMap::from([
        (MAIN.into(), presentation.to_vec()),
        ("ppt/_rels/presentation.xml.rels".into(), links.to_vec()),
        ("ppt/slides/slide1.xml".into(), slide.to_vec()),
    ]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(15), current: &|| true };
    let draft = parse(&parts, &budget).unwrap();
    let nodes = draft.data["slides"][0]["nodes"].as_array().unwrap();
    let list = nodes.iter().find(|n| n["text"] == "First\nSecond").unwrap();
    assert_eq!(list["style"]["numbering"], json!({"format":"decimalParen","start":4}));
    assert_eq!(musebench_core::work::scene::numbered_text(list), "4) First\n5) Second");
    let nested = nodes.iter().find(|n| n["text"].as_str().is_some_and(|t| t.contains("Nested"))).unwrap();
    assert!(nested["style"].get("numbering").is_none());
    assert!(draft.summary.contains("unsupported list markers"));
    let mut saved = Saved {
        document: json!({"title":"Numbering fixture","assets":[],"data":draft.data}),
        assets: BTreeMap::new(),
    };
    saved.document["data"]["slides"][0]["nodes"].as_array_mut().unwrap().iter_mut()
        .find(|n| n["text"] == "First\nSecond").unwrap()["text"] = json!("First\nInserted\nSecond");
    let output = crate::work_pptx::render(&saved, "").unwrap();
    let exported = super::archive::collect(&output, true, &budget, true).unwrap();
    let xml = std::str::from_utf8(&exported["ppt/slides/slide1.xml"]).unwrap();
    assert!(xml.contains(r#"<a:buAutoNum type="arabicParenR" startAt="4"/>"#));
    assert_eq!(xml.matches(r#"<a:buAutoNum type="arabicParenR""#).count(), 3);
    let reopened = parse(&exported, &budget).unwrap();
    let list = reopened.data["slides"][0]["nodes"].as_array().unwrap().iter()
        .find(|n| n["text"] == "First\nInserted\nSecond").unwrap();
    assert_eq!(musebench_core::work::scene::numbered_text(list), "4) First\n5) Inserted\n6) Second");
    for (format, expected) in [
        ("alphaLcPeriod", "d. First\ne. Inserted\nf. Second"),
        ("romanUcPeriod", "IV. First\nV. Inserted\nVI. Second"),
    ] {
        let nodes = saved.document["data"]["slides"][0]["nodes"].as_array_mut().unwrap();
        let node = nodes.iter_mut().find(|n| n["text"] == "First\nInserted\nSecond").unwrap();
        node["style"]["numbering"]["format"] = json!(format);
        let output = crate::work_pptx::render(&saved, "").unwrap();
        let exported = super::archive::collect(&output, true, &budget, true).unwrap();
        let reopened = parse(&exported, &budget).unwrap();
        let nodes = reopened.data["slides"][0]["nodes"].as_array().unwrap();
        let list = nodes.iter().find(|n| n["text"] == "First\nInserted\nSecond").unwrap();
        assert_eq!(musebench_core::work::scene::numbered_text(list), expected);
    }
    let nodes = saved.document["data"]["slides"][0]["nodes"].as_array_mut().unwrap();
    let node = nodes.iter_mut().find(|n| n["text"] == "First\nInserted\nSecond").unwrap();
    node["style"]["numbering"] = json!({"format":"decimal","start":4,
        "levels":[{"format":"alphaLcPeriod","start":2},{"format":"romanUcPeriod","start":1}]});
    node["text"] = json!("First\n\tChild\n\t\tNested item\n\tAnother\nSecond\n\tLast");
    let output = crate::work_pptx::render(&saved, "").unwrap();
    let exported = super::archive::collect(&output, true, &budget, true).unwrap();
    let reopened = parse(&exported, &budget).unwrap();
    let nodes = reopened.data["slides"][0]["nodes"].as_array().unwrap();
    let list = nodes.iter().find(|n| n["text"].as_str().is_some_and(|v| v.starts_with("First"))).unwrap();
    assert_eq!(musebench_core::work::scene::numbered_text(list),
        "4. First\n  b. Child\n    I. Nested item\n  c. Another\n5. Second\n  b. Last");
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn pptx_mixed_runs_roundtrip_geometry_and_edited_fallback() {
    use musebench_core::work::document_print::source::Saved;
    use std::time::{Duration, Instant};
    let presentation = br#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rSlide"/></p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/></p:presentation>"#;
    let links = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rSlide" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#;
    let slide = br#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree>
      <p:sp><p:nvSpPr><p:cNvPr id="2" name="Mixed"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="127000" y="127000"/><a:ext cx="5080000" cy="1270000"/></a:xfrm></p:spPr>
      <p:txBody><a:bodyPr lIns="0" rIns="0" tIns="0" bIns="0"/><a:lstStyle/><a:p>
      <a:r><a:rPr b="1" sz="2400"><a:latin typeface="Arial"/></a:rPr><a:t>Bold</a:t></a:r>
      <a:r><a:rPr i="1" sz="2400"><a:latin typeface="Arial"/></a:rPr><a:t xml:space="preserve"> italic</a:t></a:r>
      </a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#;
    let parts = BTreeMap::from([(MAIN.into(), presentation.to_vec()),
        ("ppt/_rels/presentation.xml.rels".into(), links.to_vec()),
        ("ppt/slides/slide1.xml".into(), slide.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(15), current: &|| true };
    let draft = parse(&parts, &budget).unwrap();
    let mut saved = Saved { document: json!({"title":"Mixed","assets":[],"data":draft.data}), assets:BTreeMap::new() };
    let nodes = &saved.document["data"]["slides"][0]["nodes"];
    assert!(nodes.as_array().unwrap().iter().any(|n| n.get("richText").is_some()));
    let output = crate::work_pptx::render(&saved, "").unwrap();
    let exported = super::archive::collect(&output, true, &budget, true).unwrap();
    let xml = std::str::from_utf8(&exported["ppt/slides/slide1.xml"]).unwrap();
    let doc = Document::parse(xml).unwrap();
    assert_eq!(doc.descendants().filter(|n| n.has_tag_name("sp")).count(), 1);
    assert!(xml.contains(r#" b="1""#) && xml.contains(r#" i="1""#));
    let reopened = parse(&exported, &budget).unwrap();
    let source = nodes.as_array().unwrap().iter().find_map(|n| n.get("richText"))
        .and_then(|r| r.get("source")).unwrap_or(&nodes[0]);
    let again = reopened.data["slides"][0]["nodes"].as_array().unwrap().iter()
        .find_map(|n| n.get("richText").and_then(|r| r.get("source")).or_else(|| n.get("richText").map(|_| n))).unwrap();
    for key in ["x", "y", "width", "height", "rotation"] {
        assert!((source[key].as_f64().unwrap() - again[key].as_f64().unwrap()).abs() < 0.01);
    }
    let first = saved.document["data"]["slides"][0]["nodes"].as_array_mut().unwrap()
        .iter_mut().find(|n| n.get("richText").is_some()).unwrap();
    first["text"] = json!("Edited");
    let output = crate::work_pptx::render(&saved, "").unwrap();
    let exported = super::archive::collect(&output, true, &budget, true).unwrap();
    let xml = std::str::from_utf8(&exported["ppt/slides/slide1.xml"]).unwrap();
    assert!(xml.contains("Edited"));
}
