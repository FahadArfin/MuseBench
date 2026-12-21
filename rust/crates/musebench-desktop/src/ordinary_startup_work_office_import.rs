//! Convert a single, granted Office snapshot into an unsaved Work draft.
use musebench_core::work::document_create::{BlankKind, valid_title};
use roxmltree::{Document, ParsingOptions};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs::File,
    io::Read,
    time::{Duration, Instant},
};

#[path = "ordinary_viewer_archive.rs"]
mod archive;
#[path = "ordinary_startup_work_docx_import.rs"]
mod docx;
#[path = "ordinary_startup_work_pptx_import.rs"]
mod pptx;
#[path = "ordinary_startup_work_office_reference.rs"]
mod reference;

type Parts = BTreeMap<String, Vec<u8>>;
const INVALID: &str = "Choose a supported Word document, Excel workbook or PowerPoint presentation.";
const LIMIT: &str = "The selected Office file exceeds Work’s import limits.";
const READ_FAILED: &str = "Could not read the selected Office file. Check access and select it again.";

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in super::super) enum Kind { Word, Workbook, PowerPoint }
impl Kind {
    pub(super) fn extension(self) -> &'static str {
        match self { Self::Word => "docx", Self::Workbook => "xlsx", Self::PowerPoint => "pptx" }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Word => "Word document",
            Self::Workbook => "Excel workbook",
            Self::PowerPoint => "PowerPoint presentation",
        }
    }
}

struct Deadline<'a> {
    until: Instant,
    current: &'a dyn Fn() -> bool,
}
impl Deadline<'_> {
    fn check(&self) -> Result<(), &'static str> {
        if Instant::now() >= self.until || !(self.current)() {
            return Err("Office import expired. Select the file again.");
        }
        Ok(())
    }
}

fn xml<'a>(parts: &'a Parts, path: &str) -> Result<Document<'a>, &'static str> {
    let bytes = parts.get(path).ok_or(INVALID)?;
    let text = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
    let doc = Document::parse_with_options(text, ParsingOptions {
        allow_dtd: false,
        nodes_limit: 500_000,
        ..Default::default()
    }).map_err(|_| INVALID)?;
    // Limit traversal depth without a recursive walk or per-node parent scans.
    let mut parents = Vec::new();
    for node in doc.root().descendants().filter(|n| n.is_element()) {
        let parent = node.parent();
        while parents.last().is_some_and(|previous| Some(*previous) != parent) {
            parents.pop();
        }
        if parents.len() >= 128 { return Err(LIMIT); }
        parents.push(node);
    }
    Ok(doc)
}

fn main_part(parts: &Parts, source: Kind) -> Result<(), &'static str> {
    const NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    let (name, mime) = match source {
        Kind::PowerPoint => ("/ppt/presentation.xml", "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"),
        Kind::Word => ("/word/document.xml", "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"),
        Kind::Workbook => ("/xl/workbook.xml", "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"),
    };
    let doc = xml(parts, "[Content_Types].xml")?;
    let root = doc.root_element();
    if !root.has_tag_name((NS, "Types")) { return Err(INVALID); }
    let mut found = false;
    for part in root.children().filter(|n| n.has_tag_name((NS, "Override"))) {
        if part.attribute("PartName") == Some(name) {
            if found || part.attribute("ContentType") != Some(mime) { return Err(INVALID); }
            found = true;
        }
    }
    if !found { return Err(INVALID); }
    Ok(())
}

#[cfg(test)]
#[path = "ordinary_startup_work_pptx_grid_test.rs"]
mod grid_test;

struct Draft {
    table_grids: Vec<musebench_core::work::slide_layout::TableGrid>,
    data: Value,
    images: Vec<(String, Vec<u8>)>,
    summary: String,
    // Native PPTX warnings keyed by the original one-based slide position.
    slide_warnings: BTreeMap<usize, Vec<&'static str>>,
}

// This snapshot outlives the picker. Confirming imports only these exact bytes,
// never a later version reopened by a path.
pub(in super::super) struct Review {
    pub table_grids: Vec<musebench_core::work::slide_layout::TableGrid>,
    pub kind: BlankKind,
    pub title: String,
    pub name: String,
    pub original: Vec<u8>,
    pub data: Value,
    pub images: Vec<(String, Vec<u8>)>,
    pub summary: String,
    slide_warnings: BTreeMap<usize, Vec<&'static str>>,
}

pub(crate) fn retained_word_layout(
    bytes: &[u8], current: &dyn Fn() -> bool,
    tables: Option<&mut BTreeMap<usize, crate::work_docx::TableLayout>>,
) -> Result<BTreeMap<usize, crate::work_docx::Layout>, &'static str> {
    retained_word_parts(bytes, current, tables, None)
}

pub(crate) fn retained_word_parts(
    bytes: &[u8], current: &dyn Fn() -> bool,
    tables: Option<&mut BTreeMap<usize, crate::work_docx::TableLayout>>,
    margins: Option<&mut crate::work_docx::MarginRuns>,
) -> Result<BTreeMap<usize, crate::work_docx::Layout>, &'static str> {
    let budget = Deadline { until: Instant::now() + Duration::from_secs(25), current };
    budget.check()?;
    let parts = archive::parts(bytes, false, &budget)?;
    main_part(&parts, Kind::Word)?;
    let mut layouts = BTreeMap::new();
    docx::parse_with_parts(&parts, &budget, Some(&mut layouts), tables, margins)?;
    budget.check()?;
    Ok(layouts)
}




#[test]
fn word_layout_follows_verified_blocks_after_reordering_and_editing() {
    use crate::work_docx::{archive::Archive, render};
    use musebench_core::work::{document_print::source::{Saved, Media}, word_layout::{MIME, block_id}};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let mut original = Archive::new();
    original.add("[Content_Types].xml", br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).unwrap();
    original.add("word/styles.xml", br#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:styleId="Centered"><w:pPr><w:jc w:val="center"/><w:spacing w:before="120" w:after="200" w:line="360" w:lineRule="auto"/></w:pPr></w:style></w:styles>"#).unwrap();
    original.add("word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:pPr><w:pStyle w:val="Centered"/><w:spacing w:after="0"/></w:pPr><w:r><w:t>Old text</w:t></w:r></w:p>
      <w:p><w:pPr><w:jc w:val="right"/><w:spacing w:line="260" w:lineRule="exact"/></w:pPr><w:r><w:t>Second</w:t></w:r></w:p>
    </w:body></w:document>"#).unwrap();
    let bytes = original.finish().unwrap();
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let mut saved = Saved {
        assets: BTreeMap::from([("source".into(), Media { name:"source.docx".into(), media_type:MIME.into(), bytes:bytes.clone() })]),
        document: json!({"title":"Edited","id":"project","assets":[{"id":"source","hash":digest,"bytes":bytes.len(),"mediaType":MIME,"origin":"import"}],
            "data":{"page":{"width":612,"height":792,"marginTop":36,"marginBottom":36,"marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false},
            "blocks":[
                {"type":"paragraph","id":block_id("project",&digest,2),"runs":[{"text":"Second"}]},
                {"type":"paragraph","id":"new","runs":[{"text":"New"}]},
                {"type":"paragraph","id":block_id("project",&digest,1),"runs":[{"text":"Edited body"}]}
            ]}}),
    };
    let output = render(&saved, &|| true).unwrap();
    let budget = Deadline { until: Instant::now() + Duration::from_secs(10), current:&||true };
    let parts = archive::parts(&output, false, &budget).unwrap();
    let body = std::str::from_utf8(&parts["word/document.xml"]).unwrap();
    assert!(body.contains("Edited body") && !body.contains("Old text"));
    let layouts = retained_word_layout(&output, &|| true, None).unwrap();
    assert_eq!(layouts[&1].jc, Some("right"));
    assert_eq!(layouts[&1].line, Some((260, "exact")));
    assert_eq!(layouts[&2].jc, None);
    assert_eq!(layouts[&3].jc, Some("center"));
    assert_eq!(layouts[&3].before, Some(120));
    assert_eq!(layouts[&3].after, Some(0));
    assert_eq!(layouts[&3].line, Some((360, "auto")));
    assert!(render(&saved, &|| false).is_err());
    saved.document["assets"][0]["hash"] = "changed".into();
    assert!(render(&saved, &|| true).is_err());
}

pub(super) fn read(
    file: File,
    source: Kind,
    current: &dyn Fn() -> bool,
) -> Result<Review, &'static str> {
    let budget = Deadline { until: Instant::now() + Duration::from_secs(25), current };
    budget.check()?;
    let purpose = if source == Kind::Workbook { "workWorkbook" } else { "workOffice" };
    let name = crate::native_file_name::import_file_name(&file, purpose).map_err(|_| INVALID)?;
    let (stem, extension) = name.rsplit_once('.').ok_or(INVALID)?;
    let kind = if source == Kind::PowerPoint { BlankKind::Slides } else { BlankKind::Document };
    if !extension.eq_ignore_ascii_case(source.extension()) { return Err(INVALID); }
    let title = if valid_title(stem.trim()) { stem.trim().to_owned() } else { kind.default_title() };
    let size = file.metadata().map_err(|_| READ_FAILED)?.len();
    if size == 0 { return Err(INVALID); }
    if size > 32 * 1024 * 1024 { return Err("The Office file exceeds 32 MiB. Reduce its size and choose it again."); }
    let mut original = Vec::with_capacity(size as usize);
    file.take(size + 1).read_to_end(&mut original).map_err(|_| READ_FAILED)?;
    verify_snapshot(&original, size)?;
    budget.check()?;
    let parts = match source {
        Kind::Workbook => archive::workbook(&original, &budget)?,
        Kind::PowerPoint => archive::collect(&original, true, &budget, true)?,
        Kind::Word => archive::parts(&original, false, &budget)?,
    };
    main_part(&parts, source)?;
    budget.check()?;
    let Draft { data, images, summary, slide_warnings, table_grids } = match source {
        Kind::Workbook => {
            let workbook = crate::work_document_export::xlsx::input::read(&parts, budget.until, current)?;
            Draft { table_grids: Vec::new(), data: workbook.data, images: Vec::new(), summary: workbook.summary, slide_warnings: BTreeMap::new() }
        }
        Kind::PowerPoint => pptx::parse(&parts, &budget)?,
        Kind::Word => docx::parse(&parts, &budget)?,
    };
    budget.check()?;
    review_images(&images)?;
    Ok(Review { kind, title, name, original, data, images, summary, slide_warnings, table_grids })
}

fn verify_snapshot(bytes: &[u8], expected: u64) -> Result<(), &'static str> {
    if bytes.len() as u64 != expected {
        return Err("The selected Office file changed while being read. Select it again.");
    }
    if !bytes.starts_with(b"PK\x03\x04") { return Err(INVALID); }
    Ok(())
}

#[test]
fn office_snapshot_distinguishes_change_from_invalid_format() {
    assert!(verify_snapshot(b"PK\x03\x04", 4).is_ok());
    assert!(verify_snapshot(b"PK\x03\x04", 5).unwrap_err().contains("changed"));
    assert_eq!(verify_snapshot(b"text", 4), Err(INVALID));
}

fn review_images(images: &[(String, Vec<u8>)]) -> Result<(), &'static str> {
    if images.iter().any(|(ext, bytes)| !matches!(ext.as_str(), "png" | "jpg" | "jpeg") || bytes.is_empty()) {
        return Err(INVALID);
    }
    if images.len() > 64 || images.iter().any(|(_, bytes)| bytes.len() > 8 * 1024 * 1024)
        || images.iter().map(|(_, bytes)| bytes.len()).sum::<usize>() > 16 * 1024 * 1024 {
        return Err("The editable Office import exceeds Work’s picture limits: up to 64 pictures, 8 MiB each and 16 MiB total. Reduce the pictures and choose the file again.");
    }
    Ok(())
}

#[test]
fn office_picture_review_reports_limits_separately_from_invalid_media() {
    assert!(review_images(&[("png".into(), vec![1])]).is_ok());
    assert_eq!(review_images(&[("gif".into(), vec![1])]), Err(INVALID));
    let many = vec![("png".into(), vec![1]); 65];
    assert!(review_images(&many).unwrap_err().contains("64 pictures"));
    let large = vec![("png".into(), vec![0; 8 * 1024 * 1024 + 1])];
    assert!(review_images(&large).unwrap_err().contains("8 MiB each"));
    let mut group = vec![("png".into(), vec![0; 8 * 1024 * 1024]); 2];
    assert!(review_images(&group).is_ok());
    group.push(("jpg".into(), vec![1]));
    assert!(review_images(&group).unwrap_err().contains("16 MiB total"));
}

#[test]
fn word_table_direct_run_marks_survive_unchanged_export_and_fall_back_after_edit() {
    use crate::work_docx::{archive::Archive, render};
    use musebench_core::work::{document_print::source::{Media, Saved}, word_layout::{MIME, table_id}};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    use std::time::{Duration, Instant};

    let mut original = Archive::new();
    original.add("[Content_Types].xml", br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).unwrap();
    original.add("word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>
      <w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid>
      <w:tr><w:tc><w:p><w:r><w:t>Heading</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Other</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:p><w:r><w:rPr><w:b/><w:color w:val="123456"/></w:rPr><w:t xml:space="preserve">Bold &amp; </w:t></w:r><w:r><w:rPr><w:i/><w:color w:val="ABCDEF"/></w:rPr><w:t>italic</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Tail</w:t></w:r></w:p></w:tc></w:tr>
    </w:tbl></w:body></w:document>"#).unwrap();
    let bytes = original.finish().unwrap();
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let budget = Deadline { until: Instant::now() + Duration::from_secs(10), current: &|| true };
    let parts = archive::parts(&bytes, false, &budget).unwrap();
    let mut draft = docx::parse(&parts, &budget).unwrap();
    assert_eq!(draft.data["blocks"][0]["columns"], json!(["Heading", "Other"]));
    assert_eq!(draft.data["blocks"][0]["rows"], json!([["Bold & italic", "Tail"]]));
    draft.data["blocks"][0]["id"] = table_id("project", &digest, 1).into();
    let mut saved = Saved {
        assets: BTreeMap::from([("source".into(), Media { name: "source.docx".into(), media_type: MIME.into(), bytes: bytes.clone() })]),
        document: json!({"title":"Table marks","id":"project","assets":[{"id":"source","hash":digest,"bytes":bytes.len(),"mediaType":MIME,"origin":"import"}],"data":draft.data}),
    };
    let output = render(&saved, &|| true).unwrap();
    let output_parts = archive::parts(&output, false, &budget).unwrap();
    let xml = std::str::from_utf8(&output_parts["word/document.xml"]).unwrap();
    let doc = roxmltree::Document::parse(xml).unwrap();
    let word_run = |text: &str, mark: &str, color: &str| {
        doc.descendants().filter(|n| n.has_tag_name(("http://schemas.openxmlformats.org/wordprocessingml/2006/main", "r"))).any(|r| {
            r.descendants().any(|n| n.has_tag_name(("http://schemas.openxmlformats.org/wordprocessingml/2006/main", "t")) && n.text() == Some(text))
                && r.descendants().any(|n| n.tag_name().name() == mark)
                && r.descendants().any(|n| n.tag_name().name() == "color" && n.attributes().any(|a| a.name() == "val" && a.value() == color))
        })
    };
    assert!(word_run("Bold & ", "b", "123456"));
    assert!(word_run("italic", "i", "ABCDEF"));
    let reopened = docx::parse(&output_parts, &budget).unwrap();
    assert_eq!(reopened.data["blocks"][0]["rows"], json!([["Bold & italic", "Tail"]]));

    saved.document["data"]["blocks"][0]["rows"][0][0] = "Changed & safe".into();
    let edited = render(&saved, &|| true).unwrap();
    let edited_parts = archive::parts(&edited, false, &budget).unwrap();
    let edited_xml = std::str::from_utf8(&edited_parts["word/document.xml"]).unwrap();
    assert!(edited_xml.contains("Changed &amp; safe"));
    assert!(!edited_xml.contains("123456"));
    assert!(!edited_xml.contains("ABCDEF"));
    assert!(!edited_xml.contains("Bold &amp;"));
    let reopened = docx::parse(&edited_parts, &budget).unwrap();
    assert_eq!(reopened.data["blocks"][0]["rows"], json!([["Changed & safe", "Tail"]]));
}

#[test]
fn word_running_text_marks_survive_verified_original_and_edited_field_falls_back() {
    use crate::work_docx::{archive::Archive, render};
    use musebench_core::work::{document_print::source::{Media, Saved}, word_layout::MIME};
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let mut original = Archive::new();
    original.add("[Content_Types].xml", br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).unwrap();
    original.add("word/_rels/document.xml.rels", br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="h" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="f" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#).unwrap();
    original.add("word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="h"/><w:footerReference w:type="default" r:id="f"/></w:sectPr></w:body></w:document>"#).unwrap();
    original.add("word/header1.xml", br#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:rPr><w:b/><w:color w:val="123456"/></w:rPr><w:t xml:space="preserve">Bold &amp; </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>italic</w:t></w:r></w:p></w:hdr>"#).unwrap();
    original.add("word/footer1.xml", br#"<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:rPr><w:i/><w:color w:val="ABCDEF"/></w:rPr><w:t>Footer &lt;safe&gt;</w:t></w:r></w:p></w:ftr>"#).unwrap();
    let bytes = original.finish().unwrap();
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let budget = Deadline { until: Instant::now() + Duration::from_secs(10), current: &|| true };
    let parts = archive::parts(&bytes, false, &budget).unwrap();
    let mut draft = docx::parse(&parts, &budget).unwrap();
    assert_eq!(draft.data["page"]["header"], "Bold & italic");
    assert_eq!(draft.data["page"]["footer"], "Footer <safe>");
    draft.data["page"]["pageNumbers"] = true.into();
    let mut saved = Saved {
        assets: BTreeMap::from([("source".into(), Media { name:"source.docx".into(), media_type:MIME.into(), bytes:bytes.clone() })]),
        document: json!({"title":"Running text","id":"project","assets":[{"id":"source","hash":digest,"bytes":bytes.len(),"mediaType":MIME,"origin":"import"}],"data":draft.data}),
    };
    let output = render(&saved, &|| true).unwrap();
    let parts = archive::parts(&output, false, &budget).unwrap();
    let header = std::str::from_utf8(&parts["word/header1.xml"]).unwrap();
    let footer = std::str::from_utf8(&parts["word/footer1.xml"]).unwrap();
    assert!(header.contains("<w:b/>") && header.contains("123456") && header.contains("<w:i/>"));
    assert!(header.contains("Bold &amp; "));
    assert!(footer.contains("<w:i/>") && footer.contains("ABCDEF") && footer.contains("Footer &lt;safe&gt;"));
    assert!(footer.contains("PAGE") && footer.contains("NUMPAGES"));
    let reopened = docx::parse(&parts, &budget).unwrap();
    assert_eq!(reopened.data["page"]["header"], "Bold & italic");
    assert_eq!(reopened.data["page"]["footer"], "Footer <safe>");
    assert_eq!(reopened.data["page"]["pageNumbers"], true);
    saved.document["data"]["page"]["header"] = "Changed & safe".into();
    let edited = render(&saved, &|| true).unwrap();
    let parts = archive::parts(&edited, false, &budget).unwrap();
    let header = std::str::from_utf8(&parts["word/header1.xml"]).unwrap();
    let footer = std::str::from_utf8(&parts["word/footer1.xml"]).unwrap();
    assert!(header.contains("Changed &amp; safe") && !header.contains("123456"));
    assert!(footer.contains("ABCDEF") && footer.contains("PAGE") && footer.contains("NUMPAGES"));
    let reopened = docx::parse(&parts, &budget).unwrap();
    assert_eq!(reopened.data["page"]["header"], "Changed & safe");
    assert_eq!(reopened.data["page"]["footer"], "Footer <safe>");
    assert_eq!(reopened.data["page"]["pageNumbers"], true);
}
