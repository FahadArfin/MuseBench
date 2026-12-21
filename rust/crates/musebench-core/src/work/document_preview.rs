//! Read-only text and editable paragraph pages of a saved version-two document.
use super::validate_work_document;
use crate::protocol::valid_identifier;
use serde::Serialize;
use serde_json::Value;
#[path="document_paper.rs"]
pub mod paper;

const PROJECTION_LIMIT: usize = 16 * 1024 * 1024;
const PAGE_BYTES: usize = 50_000;
pub const NOTICE: &str = "Read-only text of the recorded saved revision. Layout and graphics are not shown; source links are text only.";
#[derive(Clone, Serialize, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EditableParagraph {
    #[serde(skip)]
    pub surface_id: Option<String>,
    pub block_id: String,
    pub text: String,
    pub position: usize,
}
pub struct DocumentPage {
    pub blocks:Option<super::creative_edit::controls::document::Document>,
    pub paper:Option<paper::PaperPage>,
    pub title: String,
    pub updated_at: String,
    pub text: String,
    pub more_text: bool,
    pub editable: Vec<EditableParagraph>,
    pub more_paragraphs: bool,
}

fn runs(value: &Value) -> Option<String> {
    value
        .as_array()?
        .iter()
        .map(|run| run["text"].as_str())
        .collect()
}
fn cells(value: &Value) -> Option<String> {
    Some(
        value
            .as_array()?
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()?
            .join(" | "),
    )
}
fn block_text(block: &Value) -> Option<String> {
    let mut text = match block["type"].as_str()? {
        "paragraph" => runs(&block["runs"])?,
        "heading" => format!(
            "Heading {}: {}",
            block["level"].as_f64()? as u32,
            runs(&block["runs"])?
        ),
        "list" => {
            let ordered = block["ordered"].as_bool()?;
            block["items"]
                .as_array()?
                .iter()
                .enumerate()
                .map(|(index, item)| {
                    let prefix = if ordered {
                        format!("{}. ", index + 1)
                    } else {
                        "• ".into()
                    };
                    Some(prefix + &runs(&item["runs"])?)
                })
                .collect::<Option<Vec<_>>>()?
                .join("\n")
        }
        "table" => {
            let mut table = cells(&block["columns"])?;
            for row in block["rows"].as_array()? {
                table.push('\n');
                table.push_str(&cells(row)?);
            }
            table
        }
        "pageBreak" => "[Page break]".into(),
        "image" => format!(
            "[Image: {}]",
            block["alt"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("no description")
        ),
        "chart" => match block["chart"]["title"].as_str().filter(|s| !s.is_empty()) {
            Some(title) => format!("[Chart: {title}]"),
            None => "[Chart]".into(),
        },
        _ => "[Unsupported content]".into(),
    };
    if let Some(source) = block.get("source") {
        text.push_str("\nSource: ");
        text.push_str(source["label"].as_str()?);
        if let Some(url) = source["url"].as_str().filter(|s| !s.is_empty()) {
            text.push_str(" — ");
            text.push_str(url);
        }
    }
    Some(text)
}
/// Resolve a reviewed block to the text page containing its start. The
/// projection and UTF-8 page boundaries match `from_snapshot` exactly.
pub fn page_for_block(bytes:&[u8], id:&str, revision:u64, target:&str) -> Option<usize> {
    if bytes.is_empty() || bytes.len() > PROJECTION_LIMIT { return None; }
    let raw:Value=serde_json::from_slice(bytes).ok()?;
    let document=validate_work_document(&raw).ok()?;
    if document["id"]!=id || document["kind"]!="document" || document["revision"].as_u64()!=Some(revision) { return None; }
    let mut text=String::new(); let mut first=true; let mut offset=None;
    let mut append=|part:&str, selected:bool| -> Option<()> {
        if !first {text.push_str("\n\n");} first=false;
        if selected {if part.is_empty() {return None;} offset=Some(text.len());}
        if text.len().checked_add(part.len())?>PROJECTION_LIMIT {return None;}
        text.push_str(part); Some(())
    };
    if let Some(header)=document["data"]["page"]["header"].as_str().filter(|s|!s.is_empty()) {append(&format!("Header: {header}"),false)?;}
    for block in document["data"]["blocks"].as_array()? {append(&block_text(block)?,block["id"]==target)?;}
    if let Some(footer)=document["data"]["page"]["footer"].as_str().filter(|s|!s.is_empty()) {append(&format!("Footer: {footer}"),false)?;}
    let target=offset?; let mut start=0usize; let mut page=0usize;
    loop {
        let mut end=(start+PAGE_BYTES).min(text.len());
        while !text.is_char_boundary(end) {end-=1;}
        if target<end {return Some(page);}
        if end==text.len() {return None;}
        start=end;page+=1;
        if page>=PROJECTION_LIMIT.div_ceil(PAGE_BYTES-3) {return None;}
    }
}

pub fn from_snapshot(
    bytes: &[u8],
    id: &str,
    revision: u64,
    text_page: usize,
    paragraph_page: usize,
) -> Option<DocumentPage> {
    projection(bytes,id,revision,text_page,paragraph_page,false,None)
}
pub fn editor_page(bytes:&[u8],id:&str,revision:u64,text_page:usize,paragraph_page:usize,print_page:Option<usize>)->Option<DocumentPage>{
    projection(bytes,id,revision,text_page,paragraph_page,true,print_page)
}
fn projection(bytes:&[u8],id:&str,revision:u64,text_page:usize,paragraph_page:usize,editor:bool,print_page:Option<usize>)->Option<DocumentPage>{
    if bytes.is_empty()
        || bytes.len() > PROJECTION_LIMIT
        || text_page >= PROJECTION_LIMIT.div_ceil(PAGE_BYTES - 3)
        || paragraph_page >= 500
    {
        return None;
    }
    let raw: Value = serde_json::from_slice(bytes).ok()?;
    let document = validate_work_document(&raw).ok()?;
    if document["id"] != id
        || document["kind"] != "document"
        || document["revision"].as_f64() != Some(revision as f64)
    {
        return None;
    }
    let blocks = document["data"]["blocks"].as_array()?;
    let doc_controls = if editor {
        use super::creative_edit::controls::document::{Document, fields::table::workbook};
        let mut controls = Document::read(&document["data"], paragraph_page)?;
        if controls.blocks.iter().any(|block| block.kind == "table" && block.id.starts_with("xlsx-")) {
            controls.sheets = workbook::Sheets::from_document(&document);
        }
        Some(controls)
    } else { None };
    let paper=if let Some(n)=print_page{Some(paper::page(&document["data"],n)?)}else{None};
    let page = &document["data"]["page"];
    let mut text = String::new();
    let mut first = true;
    let mut append = |s: &str| {
        if !first {
            text.push_str("\n\n");
        }
        first = false;
        if text.len().checked_add(s.len())? > PROJECTION_LIMIT {
            return None;
        }
        text.push_str(s);
        Some(())
    };
    if let Some(header) = page["header"].as_str().filter(|s| !s.is_empty()) {
        append(&format!("Header: {header}"))?;
    }
    let mut editable = Vec::new();
    let mut count = 0;
    for (i, block) in blocks.iter().enumerate() {
        append(&block_text(block)?)?;
        if block["type"] != "paragraph" {
            continue;
        }
        let Some(block_id) = block["id"].as_str().filter(|id| valid_identifier(id)) else {
            continue;
        };
        let Some([run]) = block["runs"].as_array().map(Vec::as_slice) else {
            continue;
        };
        let Some(value) = run["text"]
            .as_str()
            .filter(|s| s.len() <= 4000 && !s.chars().any(char::is_control))
        else {
            continue;
        };
        if count / 10 == paragraph_page {
            editable.push(EditableParagraph {
                surface_id: None,
                block_id: block_id.into(),
                text: value.into(),
                position: i + 1,
            });
        }
        count += 1;
    }
    if let Some(footer) = page["footer"].as_str().filter(|s| !s.is_empty()) {
        append(&format!("Footer: {footer}"))?;
    }
    if paragraph_page > 0 && editable.is_empty() && doc_controls.as_ref().is_none_or(|d|d.blocks.is_empty()) {
        return None;
    }
    let mut rest = text.as_str();
    for index in 0..=text_page {
        let mut end = rest.len().min(PAGE_BYTES);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        if index == text_page {
            return Some(DocumentPage {
                more_paragraphs: count > (paragraph_page + 1) * 10 || doc_controls.as_ref().is_some_and(|d|d.more),
                blocks:doc_controls,paper,
                title: document["title"].as_str()?.into(),
                updated_at: document["updatedAt"].as_str()?.into(),
                text: rest[..end].into(),
                more_text: end < rest.len(),
                editable,
            });
        }
        if end == rest.len() {
            return None;
        }
        rest = &rest[end..];
    }
    None
}
