use musebench_core::work::{
    document_print::{escape, source::Saved},
    json::js_stringify,
};
use serde_json::Value;
use std::{collections::BTreeMap, fmt::Write as _};
#[path = "work_docx_archive.rs"]
pub(crate) mod archive;
#[path = "work_docx_chart.rs"]
mod charts;

/// PowerPoint and Word share the DrawingML chart schema. Apply the slide
/// archive limits to the embedded spreadsheet as well as to the outer deck.
pub(crate) fn slide_chart_parts(chart: &Value, opacity: i64) -> Result<(String, Vec<u8>), &'static str> {
    let (plot, sheet) = charts::chart_parts(chart, opacity)?;
    let workbook = charts::workbook(&sheet, archive::Archive::for_presentation())?;
    Ok((plot, workbook))
}
const XML: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const DRAW: &str = "http://schemas.openxmlformats.org/drawingml/2006";
// Only this precise addition is recognized as a Work-generated style sheet.
// Other changes still require the ordinary source fidelity checks.
const STYLE_DEFAULT_END: &str = "</w:rPr></w:rPrDefault>";
pub(super) fn styles_for_language(language: Option<&str>) -> String {
    let template = include_str!("document_word_styles.xml");
    match language.filter(|tag| musebench_core::work::blocks::valid_language(tag)) {
        Some(tag) => template.replacen(STYLE_DEFAULT_END,
            &format!(r#"<w:lang w:val="{tag}"/>{STYLE_DEFAULT_END}"#), 1),
        None => template.to_owned(),
    }
}
pub(super) fn is_work_styles(bytes: &[u8]) -> bool {
    let template = include_str!("document_word_styles.xml");
    if bytes == template.as_bytes() { return true; }
    let Some((prefix, suffix)) = template.split_once(STYLE_DEFAULT_END) else { return false; };
    let Ok(text) = std::str::from_utf8(bytes) else { return false; };
    let Some(tag) = text.strip_prefix(prefix)
        .and_then(|s| s.strip_suffix(suffix))
        .and_then(|s| s.strip_prefix(r#"<w:lang w:val=""#))
        .and_then(|s| s.strip_suffix(r#""/></w:rPr></w:rPrDefault>"#)) else { return false; };
    musebench_core::work::blocks::valid_language(tag)
}
const BODY_LIMIT: usize = 64 * 1024 * 1024;
// Word joins adjacent tables with the same style. Separate them with an
// empty one-point paragraph, identifiable on direct Work reimport.
pub(crate) const TABLE_SEPARATOR: &str = r#"<w:p><w:pPr><w:keepNext/><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/><w:rPr><w:sz w:val="2"/></w:rPr></w:pPr></w:p>"#;
fn txt(value: &Value) -> &str {
    value.as_str().expect("validated document string")
}
fn arr(value: &Value) -> &[Value] {
    value.as_array().expect("validated document array")
}
fn decimal(value: &Value) -> f64 {
    value.as_f64().expect("validated document number")
}
pub(crate) fn xml(s: &str) -> Result<String, &'static str> {
    if s.chars().any(|ch|matches!(ch,'\u{0}'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'|'\u{fffe}'|'\u{ffff}')){return Err("Text contains a character Office XML cannot store");}
    Ok(escape(s))
}
fn bounded(body: &str) -> Result<(), &'static str> {
    if body.len() > BODY_LIMIT {
        return Err("Word document content exceeds its size limit");
    }
    Ok(())
}

// Only turn an explicitly visible HTTP source into a link. Keep malformed,
// credential-bearing and ambiguous targets as ordinary attribution text.
pub(crate) fn source_target(raw: &str) -> Option<&str> {
    let (scheme, rest) = raw.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    if raw.len() > 2048 || !raw.is_ascii() || host.is_empty() || host.contains('@')
        || !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        || raw.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        || raw.contains(['\\', '<', '>', '"', '{', '}', '|', '^', '`'])
        || raw.split('%').skip(1).any(|v| v.len() < 2 || !v.as_bytes()[..2].iter().all(u8::is_ascii_hexdigit))
    {
        return None;
    }
    let url = url::Url::parse(raw).ok()?;
    (url.has_host() && url.username().is_empty() && url.password().is_none()).then_some(raw)
}

/// Word uses dedicated elements for line breaks and tab stops. Keep them
/// inside the same styled run, including in table cells and running headers
/// and footers. Treat CRLF as one manual line break.
fn run(body: &mut String, text: &str, props: &str) -> Result<(), &'static str> {
    body.push_str("<w:r>");
    if !props.is_empty() {
        write!(body, "<w:rPr>{props}</w:rPr>").unwrap();
    }
    let escaped = xml(text)?;
    let mut rest = escaped.as_str();
    while let Some(i) = rest.find(['\r', '\n', '\t', '\u{ad}', '\u{2011}']) {
        if i > 0 {
            write!(body, r#"<w:t xml:space="preserve">{}</w:t>"#, &rest[..i]).unwrap();
        }
        let control = rest[i..].chars().next().expect("matched character");
        rest = &rest[i + control.len_utf8()..];
        match control {
            '\t' => body.push_str("<w:tab/>"),
            '\u{ad}' => body.push_str("<w:softHyphen/>"),
            '\u{2011}' => body.push_str("<w:noBreakHyphen/>"),
            _ => {
                body.push_str("<w:br/>");
                if control == '\r' { rest = rest.strip_prefix('\n').unwrap_or(rest); }
            }
        }
        bounded(body)?;
    }
    if !rest.is_empty() || text.is_empty() {
        write!(body, r#"<w:t xml:space="preserve">{rest}</w:t>"#).unwrap();
    }
    body.push_str("</w:r>");
    bounded(body)
}

fn runs(body: &mut String, values: &Value) -> Result<(), &'static str> {
    let mut after_cr = false;
    for v in arr(values) {
        let font = if v["code"] == true {
            "Courier New"
        } else {
            "Arial"
        };
        let mut props = format!(
            r#"<w:rFonts w:ascii="{font}" w:cs="{font}" w:eastAsia="{font}" w:hAnsi="{font}"/>"#
        );
        // Explicitly turning off a mark overrides an inherited Word style.
        for (key, yes, no) in [
            ("bold", "<w:b/><w:bCs/>", r#"<w:b w:val="0"/><w:bCs w:val="0"/>"#),
            ("italic", "<w:i/><w:iCs/>", r#"<w:i w:val="0"/><w:iCs w:val="0"/>"#),
            ("strike", "<w:strike/>", r#"<w:strike w:val="0"/>"#),
        ] {
            if let Some(enabled) = v[key].as_bool() {
                props.push_str(if enabled { yes } else { no });
            }
        }
        let colors = musebench_core::work::blocks::colors::RunColors::from_run(v);
        if let Some(color) = colors.foreground { write!(props, r#"<w:color w:val="{color:06X}"/>"#).unwrap(); }
        if let Some(name) = colors.highlight.and_then(musebench_core::work::blocks::colors::word_highlight_name) {
            write!(props, r#"<w:highlight w:val="{name}"/>"#).unwrap();
        }
        if let Some(enabled) = v["underline"].as_bool() {
            props.push_str(if enabled { r#"<w:u w:val="single"/>"# } else { r#"<w:u w:val="none"/>"# });
        }
        if let Some(color) = colors.shading {
            write!(props, r#"<w:shd w:val="clear" w:fill="{color:06X}"/>"#).unwrap();
        }
        let text = txt(&v["text"]);
        let part = if after_cr {
            text.strip_prefix('\n').unwrap_or(text)
        } else {
            text
        };
        if !text.is_empty() {
            after_cr = text.ends_with('\r');
        }
        run(body, part, &props)?;
    }
    Ok(())
}
#[derive(Clone, Debug)]
pub(crate) struct TableLayout {
    pub rows:Vec<Vec<String>>,
    pub spans:Vec<(usize,usize,usize)>,
    pub vertical:Vec<(usize,usize,bool)>,
    pub rich:BTreeMap<(usize,usize),Vec<Value>>,
}
impl TableLayout {
    fn span_at(&self,row:usize,col:usize)->usize {
        self.spans.binary_search_by_key(&(row,col),|&(r,c,_)|(r,c)).ok().map_or(1,|n|self.spans[n].2)
    }
    fn valid_vertical(&self)->bool {
        if !self.vertical.windows(2).all(|p|(p[0].0,p[0].1)<(p[1].0,p[1].1)) {return false;}
        self.vertical.iter().all(|&(row,col,start)| {
            let Some(cells)=self.rows.get(row) else{return false;};
            let span=self.span_at(row,col);
            let Some(end)=col.checked_add(span).filter(|end|*end<=cells.len()) else{return false;};
            let position=self.spans.partition_point(|&(r,c,_)|(r,c)<(row,col));
            if position>0 {
                let (r,c,n)=self.spans[position-1];
                if r==row && c.checked_add(n).is_some_and(|last|col<last) {return false;}
            }
            if start {return true;}
            row > 0 && cells[col..end].iter().all(String::is_empty)
                && self.vertical.binary_search_by_key(&(row-1,col),|&(r,c,_)|(r,c)).is_ok()
                && self.span_at(row-1,col)==span
        })
    }
    fn matches(&self,columns:&[String],rows:&[Vec<String>]) -> bool {
        self.rows.len()==rows.len()+1 && self.rows.first().is_some_and(|v|v==columns)
            && self.valid_vertical()
            && &self.rows[1..]==rows && self.spans.windows(2).all(|pair|
                (pair[0].0,pair[0].1)<(pair[1].0,pair[1].1)
                    && (pair[0].0!=pair[1].0 || pair[0].1.checked_add(pair[0].2).is_some_and(|end|end<=pair[1].1)))
            && self.spans.iter().all(|&(row,col,span)|
                span>1 && self.rows.get(row).is_some_and(|v|col.checked_add(span).is_some_and(|end|
                    end<=v.len() && v[col+1..end].iter().all(String::is_empty))))
    }
}
fn table(
    s: &mut String,
    available: i64,
    columns: &[String],
    rows: impl IntoIterator<Item = Vec<String>>,
    source:Option<&TableLayout>,
) -> Result<(), &'static str> {
    let rows:Vec<_>=rows.into_iter().collect();
    // Geometry requires the complete original table. Rich text can safely
    // survive an edit to a different cell in an unmerged, equally sized grid.
    // Each retained cell is independently checked against its current text.
    let rich_source=source.filter(|layout|
        layout.spans.is_empty() && layout.vertical.is_empty()
            && layout.rows.len()==rows.len()+1
            && layout.rows.iter().all(|row|row.len()==columns.len()));
    let source=source.filter(|layout|layout.matches(columns,&rows));
    let rich_source=source.or(rich_source);
    // Use the exact section width after the margins are rounded to twips.
    // Rounding cumulative edges keeps even a 30-column table on the page.
    let count = columns.len() as i64;
    if count == 0 || available < count {
        return Err("Word table has no usable column width");
    }
    let widths = (0..count)
        .map(|i| available * (i + 1) / count - available * i / count)
        .collect::<Vec<_>>();
    if s.ends_with("</w:tbl>") { s.push_str(TABLE_SEPARATOR); }
    s.push_str(r#"<w:tbl><w:tblPr><w:tblW w:type="pct" w:w="5000"/><w:tblBorders>"#);
    for edge in ["top", "left", "bottom", "right", "insideH", "insideV"] {
        write!(s, r#"<w:{edge} w:val="single" w:color="auto" w:sz="4"/>"#).unwrap();
    }
    let pad = (available / count / 8).min(90);
    write!(s, r#"</w:tblBorders><w:tblLayout w:type="fixed"/><w:tblCellMar><w:top w:w="60" w:type="dxa"/><w:left w:w="{pad}" w:type="dxa"/><w:bottom w:w="60" w:type="dxa"/><w:right w:w="{pad}" w:type="dxa"/></w:tblCellMar></w:tblPr><w:tblGrid>"#).unwrap();
    for width in &widths {
        write!(s, r#"<w:gridCol w:w="{width}"/>"#).unwrap();
    }
    s.push_str("</w:tblGrid>");
    for (i, row) in std::iter::once(columns.to_vec()).chain(rows).enumerate() {
        s.push_str(if i == 0 && !source.is_some_and(|layout| layout.vertical.iter().any(|&(row,_,_)| row == 0)) {
            "<w:tr><w:trPr><w:cantSplit/><w:tblHeader/></w:trPr>"
        } else {
            "<w:tr><w:trPr><w:cantSplit/></w:trPr>"
        });
        if row.len() != widths.len() {
            return Err("Word table row does not match its columns");
        }
        let mut column=0;
        while column<row.len() {
            let span=source.and_then(|layout|layout.spans.binary_search_by_key(&(i,column),|&(row,col,_)|(row,col)).ok().map(|n|layout.spans[n].2)).unwrap_or(1);
            let end=column+span;
            let width:i64=widths[column..end].iter().sum();
            let cell=&row[column];
            write!(s, r#"<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>"#).unwrap();
            if span>1 {write!(s,r#"<w:gridSpan w:val="{span}"/>"#).unwrap();}
            if let Some(start)=source.and_then(|layout|layout.vertical.binary_search_by_key(&(i,column),|&(row,col,_)|(row,col))
                .ok().map(|n|layout.vertical[n].2)) {
                s.push_str(if start {r#"<w:vMerge w:val="restart"/>"#} else {"<w:vMerge/>"});
            }
            if i == 0 {
                s.push_str(r#"<w:shd w:val="clear" w:fill="EDF3FC"/>"#);
            }
            s.push_str("</w:tcPr>");
            let rich = rich_source.and_then(|layout| layout.rich.get(&(i,column)))
                .filter(|paragraphs| {
                    if paragraphs.is_empty() { return false; }
                    let mut flat = String::new();
                    for (n, paragraph) in paragraphs.iter().enumerate() {
                        let Some(values) = paragraph.as_array() else { return false; };
                        if n > 0 { flat.push('\n'); }
                        for value in values {
                            let Some(text) = value.get("text").and_then(Value::as_str) else { return false; };
                            flat.push_str(text);
                        }
                    }
                    flat == *cell
                });
            if let Some(paragraphs) = rich {
                for paragraph in paragraphs {
                    s.push_str("<w:p>");
                    runs(s, paragraph)?;
                    s.push_str("</w:p>");
                }
            } else {
                s.push_str("<w:p>");
                run(s, cell, if i == 0 { "<w:b/><w:bCs/>" } else { "" })?;
                s.push_str("</w:p>");
            }
            s.push_str("</w:tc>");
            column=end;
        }
        s.push_str("</w:tr>");
    }
    s.push_str("</w:tbl>");
    bounded(s)
}
// Only use retained formatting when its visible text still describes the saved
// page field. Paragraph boundaries are represented by newlines in Work.
fn margin_paragraphs(text: &str, retained: Option<&Vec<Value>>) -> Result<Vec<String>, &'static str> {
    if let Some(paragraphs) = retained.filter(|p| !p.is_empty()) {
        let mut flattened = String::new();
        let mut valid = true;
        for (index, paragraph) in paragraphs.iter().enumerate() {
            if index > 0 { flattened.push('\n'); }
            let Some(items) = paragraph.as_array() else { valid = false; break; };
            for item in items {
                let Some(value) = item.get("text").and_then(Value::as_str) else { valid = false; break; };
                flattened.push_str(value);
                if flattened.len() > BODY_LIMIT { return Err("Word document content exceeds its size limit"); }
            }
            if !valid { break; }
        }
        if valid && flattened == text {
            let mut output = Vec::with_capacity(paragraphs.len());
            let mut size = 0usize;
            for paragraph in paragraphs {
                let mut rendered = String::new();
                runs(&mut rendered, paragraph)?;
                size = size.checked_add(rendered.len()).ok_or("Word document content exceeds its size limit")?;
                if size > BODY_LIMIT { return Err("Word document content exceeds its size limit"); }
                output.push(rendered);
            }
            return Ok(output);
        }
    }
    let mut plain = String::new();
    run(&mut plain, text, "")?;
    Ok(vec![plain])
}

fn margin_xml(paragraphs: &[String]) -> Result<String, &'static str> {
    let mut xml = String::new();
    for paragraph in paragraphs {
        write!(xml, "<w:p>{paragraph}</w:p>").unwrap();
        bounded(&xml)?;
    }
    Ok(xml)
}

fn part(kind: &str) -> String {
    format!("application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml")
}
#[derive(Clone, Copy, Default)]
pub(crate) struct Layout {
    pub heading: bool,
    pub jc: Option<&'static str>,
    pub before: Option<u32>,
    pub after: Option<u32>,
    pub line: Option<(u32, &'static str)>,
}

impl Layout {
    fn properties(self, body: &mut String) {
        write!(body, r#"<w:spacing w:after="{}""#, self.after.unwrap_or(160)).unwrap();
        if let Some(value) = self.before { write!(body, r#" w:before="{value}""#).unwrap(); }
        if let Some((value, rule)) = self.line {
            write!(body, r#" w:line="{value}" w:lineRule="{rule}""#).unwrap();
        }
        body.push_str("/>");
        if let Some(value) = self.jc { write!(body, r#"<w:jc w:val="{value}"/>"#).unwrap(); }
    }
}

pub(crate) type MarginRuns = BTreeMap<String, Vec<Value>>;

fn retained_layouts(
    saved: &Saved,
    current: &impl Fn() -> bool,
    tables: Option<&mut BTreeMap<usize, TableLayout>>,
    margins: Option<&mut MarginRuns>,
) -> Result<BTreeMap<String, Layout>, &'static str> {
    use musebench_core::work::word_layout::{MIME, MAX_BYTES, binding};
    use sha2::{Digest, Sha256};
    // Saved is publicly constructible. Validate the structured document before
    // any rendering or retained-layout code indexes its fields with expect.
    musebench_core::work::blocks::validate(
        &saved.document["data"], &mut musebench_core::work::ValidationContext::default(),
    ).map_err(|_| "The saved document is invalid and cannot be exported.")?;
    const INVALID: &str = "The original Word file no longer matches the saved document.";
    let mut retained = saved.assets.iter().filter(|(_, a)| a.media_type == MIME);
    let Some((key, source)) = retained.next() else { return Ok(BTreeMap::new()) };
    if !current() { return Err("Word export cancelled."); }
    if retained.next().is_some() || source.bytes.is_empty() || source.bytes.len() > MAX_BYTES {
        return Err(INVALID);
    }
    let doc = &saved.document;
    let mut assets = doc["assets"].as_array().ok_or(INVALID)?.iter()
        .filter(|a| a["mediaType"] == MIME && a["origin"] == "import");
    let meta = assets.next().ok_or(INVALID)?;
    let digest = format!("{:x}", Sha256::digest(&source.bytes));
    if assets.next().is_some() || meta["id"].as_str() != Some(key.as_str())
        || meta["hash"].as_str() != Some(digest.as_str())
        || meta["bytes"].as_u64() != Some(source.bytes.len() as u64)
    { return Err(INVALID); }
    let id = doc["id"].as_str().ok_or(INVALID)?;
    let layouts = crate::ordinary_startup_view::retained_word_parts(&source.bytes, current, tables, margins)?;
    let mut mapped = BTreeMap::new();
    for block in arr(&doc["data"]["blocks"]) {
        let Some(key) = block["id"].as_str() else { continue; };
        let Some(source) = binding(key, id, &digest) else { continue; };
        let Some(mut layout) = layouts.get(&source.ordinal).copied() else { continue; };
        if source.continuation {
            // A split always creates a body paragraph, even from a heading.
            // Its alignment is inherited; original spacing is not duplicated.
            layout.heading = false;
            layout.before = None;
            layout.after = None;
            layout.line = None;
        }
        mapped.insert(key.to_owned(), layout);
    }
    Ok(mapped)
}

fn pdf_line_spacing(line:Option<(u32,&str)>) -> Result<Option<musebench_core::work::document_print::source::LineSpacing>, &'static str> {
    use musebench_core::work::document_print::source::LineSpacing;
    match line {
        None=>Ok(None),
        Some((n,"auto")) if (1..=31680).contains(&n)=>Ok(Some(LineSpacing::Auto(n))),
        Some((n,"exact")) if (1..=31680).contains(&n)=>Ok(Some(LineSpacing::Exact(n))),
        Some((n,"atLeast")) if (1..=31680).contains(&n)=>Ok(Some(LineSpacing::AtLeast(n))),
        Some(_)=>Err("The original Word paragraph spacing is unsupported."),
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_pdf_line_spacing_is_bounded_and_allowlisted() {
    use musebench_core::work::document_print::source::LineSpacing;
    assert!(matches!(pdf_line_spacing(Some((240,"auto"))),Ok(Some(LineSpacing::Auto(240)))));
    assert!(matches!(pdf_line_spacing(Some((300,"exact"))),Ok(Some(LineSpacing::Exact(300)))));
    assert!(matches!(pdf_line_spacing(Some((320,"atLeast"))),Ok(Some(LineSpacing::AtLeast(320)))));
    assert!(matches!(pdf_line_spacing(None),Ok(None)));
    assert!(pdf_line_spacing(Some((0,"exact"))).is_err());
    assert!(pdf_line_spacing(Some((31681,"auto"))).is_err());
    assert!(pdf_line_spacing(Some((240,"other"))).is_err());
}

pub(crate) fn pdf_word_layout(saved:&Saved,current:&impl Fn()->bool)
    -> Result<BTreeMap<String,musebench_core::work::document_print::source::ParagraphLayout>, &'static str> {
    use musebench_core::work::document_print::source::{ParagraphAlignment,ParagraphLayout};
    let layouts=retained_layouts(saved, current, None, None)?;
    let mut result=BTreeMap::new();
    for block in arr(&saved.document["data"]["blocks"]) {
        let heading=match block["type"].as_str() {
            Some("paragraph")=>false, Some("heading")=>true, _=>continue,
        };
        let Some(id)=block["id"].as_str() else {continue;};
        let Some(layout)=layouts.get(id).filter(|layout|layout.heading==heading) else {continue;};
        let alignment=match layout.jc {
            Some("left")=>Some(ParagraphAlignment::Left), Some("center")=>Some(ParagraphAlignment::Center),
            Some("right")=>Some(ParagraphAlignment::Right), Some("both")=>Some(ParagraphAlignment::Justify), _=>None,
        };
        if layout.before.is_some_and(|v|v>31680) || layout.after.is_some_and(|v|v>31680) {
            return Err("The original Word paragraph spacing is unsupported.");
        }
        let line=pdf_line_spacing(layout.line)?;
        result.insert(id.to_owned(),ParagraphLayout {alignment,before:layout.before,after:layout.after,line});
    }
    Ok(result)
}

fn heading_level(value: &Value) -> Result<u8, &'static str> {
    value.as_f64()
        .filter(|n| n.fract() == 0.0 && (1.0..=6.0).contains(n))
        .map(|n| n as u8)
        .ok_or("Word heading level must be between 1 and 6")
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn malformed_saved_document_returns_error_before_rendering() {
    let saved = Saved { document: serde_json::json!({"data": {"blocks": null}}), assets: BTreeMap::new() };
    assert!(render(&saved, &|| true).is_err());
    assert!(pdf_word_layout(&saved, &|| true).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn heading_level_rejects_missing_zero_fractional_and_out_of_range() {
    assert_eq!(heading_level(&serde_json::json!(1)), Ok(1));
    assert_eq!(heading_level(&serde_json::json!(6)), Ok(6));
    for value in [serde_json::Value::Null, serde_json::json!(0), serde_json::json!(1.5), serde_json::json!(7)] {
        assert!(heading_level(&value).is_err());
    }
}

pub(super) fn render(saved: &Saved, current: &impl Fn() -> bool) -> Result<Vec<u8>, &'static str> {
    // Decode the verified original once for paragraph and table layout.
    let mut word_tables = BTreeMap::new();
    let mut word_margins = MarginRuns::new();
    let layouts = retained_layouts(saved, current, Some(&mut word_tables), Some(&mut word_margins))?;
    let doc = &saved.document;
    let data = &doc["data"];
    let page = &data["page"];
    let twips = |key: &str| (decimal(&page[key]) * 20.).round() as i64;
    let width = twips("width");
    let height = twips("height");
    let orientation = if width > height { "landscape" } else { "portrait" };
    let content_width = width - twips("marginLeft") - twips("marginRight");
    let content_height = height - twips("marginTop") - twips("marginBottom");
    if content_width <= 0 || content_height <= 0 {
        return Err("Word page margins leave no room for content");
    }
    let mut package = archive::Archive::new();
    let mut body = String::new();
    let mut numbering = String::new();
    let mut instances = String::new();
    let mut rels = format!(r#"{XML}<Relationships xmlns="{REL}">"#);
    let mut relationship = |id: &str, kind: &str, target: &str| {
        write!(
            rels,
            r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"/>"#
        )
        .unwrap()
    };
    for (id, kind, target) in [
        ("rStyles", "styles", "styles.xml"),
        ("rNum", "numbering", "numbering.xml"),
        ("rHeader", "header", "header1.xml"),
        ("rFooter", "footer", "footer1.xml"),
    ] {
        relationship(id, kind, target);
    }
    let mut media: BTreeMap<&str, String> = BTreeMap::new();
    let mut link_ids = BTreeMap::<&str, usize>::new();
    let mut hyperlinks = String::new();
    // Reserve the nine fixed parts and one part per distinct image. Each
    // editable chart adds its XML, a relationship part and an embedded workbook.
    let images = arr(&data["blocks"]).iter().filter(|b| b["type"] == "image")
        .filter_map(|b| b["assetId"].as_str()).collect::<std::collections::BTreeSet<_>>().len();
    let chart_blocks = arr(&data["blocks"]).iter().filter(|b| b["type"] == "chart").count();
    let max_charts = chart_blocks.min(512usize.saturating_sub(9 + images) / 3);
    let max_links = 4096usize.saturating_sub(4 + images + max_charts);
    let mut chart_count = 0usize;
    let mut list = 0;
    let mut drawing = 0usize;
    for b in arr(&data["blocks"]) {
        match txt(&b["type"]) {
            "paragraph" | "heading" => {
                let heading = b["type"] == "heading";
                let layout = b["id"].as_str().and_then(|id| layouts.get(id))
                    .filter(|l| l.heading == heading).copied().unwrap_or_default();
                body.push_str("<w:p><w:pPr>");
                if heading {
                    let level = heading_level(&b["level"])?;
                    write!(body, r#"<w:pStyle w:val="Heading{level}"/><w:keepNext/><w:keepLines/>"#).unwrap();
                    layout.properties(&mut body);
                    write!(body, r#"<w:outlineLvl w:val="{}"/>"#, level - 1).unwrap();
                } else {
                    layout.properties(&mut body);
                }
                body.push_str("</w:pPr>");
                runs(&mut body, &b["runs"])?;
                body.push_str("</w:p>");
            }
            "list" => {
                list += 1;
                let (fmt, pattern) = if b["ordered"] == true {
                    ("decimal", "%1.")
                } else {
                    ("bullet", "•")
                };
                write!(numbering,r#"<w:abstractNum w:abstractNumId="{list}"><w:multiLevelType w:val="singleLevel"/><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="{fmt}"/><w:suff w:val="tab"/><w:lvlText w:val="{pattern}"/><w:lvlJc w:val="left"/><w:pPr><w:tabs><w:tab w:val="num" w:pos="480"/></w:tabs><w:ind w:left="480" w:hanging="480"/></w:pPr></w:lvl></w:abstractNum>"#).unwrap();
                write!(
                    instances,
                    r#"<w:num w:numId="{list}"><w:abstractNumId w:val="{list}"/><w:lvlOverride w:ilvl="0"><w:startOverride w:val="1"/></w:lvlOverride></w:num>"#
                )
                .unwrap();
                for item in arr(&b["items"]) {
                    write!(body,r#"<w:p><w:pPr><w:pStyle w:val="ListParagraph"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{list}"/></w:numPr></w:pPr>"#).unwrap();
                    runs(&mut body, &item["runs"])?;
                    body.push_str("</w:p>");
                }
            }
            "table" => {
                let cells = |row: &Value| {
                    arr(row)
                        .iter()
                        .map(|v| txt(v).to_owned())
                        .collect::<Vec<_>>()
                };
                let geometry=b["id"].as_str().and_then(|key| {
                    let asset=doc["assets"].as_array()?.iter().find(|a|a["mediaType"]==musebench_core::work::word_layout::MIME && a["origin"]=="import")?;
                    let ordinal=musebench_core::work::word_layout::bound_table(key,doc["id"].as_str()?,asset["hash"].as_str()?)?;
                    word_tables.get(&ordinal)
                });
                table(
                    &mut body,
                    content_width,
                    &cells(&b["columns"]),
                    arr(&b["rows"]).iter().map(cells),
                    geometry,
                )?;
            }
            "chart" if chart_count < max_charts => {
                drawing += 1;
                chart_count += 1;
                relationship(&format!("rChart{chart_count}"), "chart", &format!("charts/chart{chart_count}.xml"));
                charts::add(&mut package, chart_count, &b["chart"])?;
                charts::drawing(&mut body, &b["chart"], drawing, chart_count, content_width, content_height)?;
            }
            // Preserve the data as an editable table beyond the ZIP part ceiling.
            "chart" => {
                let c = &b["chart"];
                body.push_str("<w:p>");
                run(&mut body, c["title"].as_str().unwrap_or("Chart data"), "<w:b/><w:bCs/>")?;
                body.push_str("</w:p>");
                let series = std::iter::once(c).chain(c["additionalSeries"].as_array().into_iter().flatten()).collect::<Vec<_>>();
                let mut columns = vec!["Label".to_owned()];
                for (index, entry) in series.iter().enumerate() {
                    columns.push(entry["seriesName"].as_str().map(str::to_owned).unwrap_or_else(|| {
                        if index == 0 { "Value".to_owned() } else { format!("Series {}", index + 1) }
                    }));
                }
                let rows = arr(&c["labels"]).iter().enumerate().map(|(i, label)| {
                    let mut row = vec![txt(label).to_owned()];
                    row.extend(series.iter().map(|entry| {
                        js_stringify(&entry["values"][i]).expect("validated chart number")
                    }));
                    row
                });
                table(&mut body, content_width, &columns, rows, None)?;
            }
            "pageBreak" => body.push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#),
            "image" => {
                drawing += 1;
                let id = txt(&b["assetId"]);
                let image = saved.assets.get(id).ok_or("Missing managed image")?;
                let ext = match image.media_type.as_str() {
                    "image/png" => "png",
                    "image/jpeg" => "jpg",
                    _ => return Err("Word export supports managed PNG and JPEG images"),
                };
                let rid = if let Some(r) = media.get(id) {
                    r.clone()
                } else {
                    let n = media.len() + 1;
                    let rid = format!("rImage{n}");
                    let name = format!("media/image{n}.{ext}");
                    relationship(&rid, "image", &name);
                    package.add(&format!("word/{name}"), &image.bytes)?;
                    media.insert(id, rid.clone());
                    rid
                };
                // Preserve proportions on both wide and short paper. One point
                // is 12,700 EMU, and each section measurement is in twips.
                let image_width = decimal(&b["width"]);
                let image_height = decimal(&b["height"]);
                let ratio = (content_width as f64 / 20. / image_width)
                    .min(content_height as f64 / 20. / image_height)
                    .min(1.);
                let cx = (image_width * ratio * 12700.).round() as i64;
                let cy = (image_height * ratio * 12700.).round() as i64;
                let desc = xml(txt(&b["alt"]))?;
                let name = xml(&image.name)?;
                write!(body,r#"<w:p><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{drawing}" name="{name}" descr="{desc}" title="{desc}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="{DRAW}/picture"><pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="{name}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#).unwrap();
            }
            _ => return Err("Unsupported Word block"),
        }
        if let Some(source) = b.get("source") {
            let mut s = format!("Source: {}", txt(&source["label"]));
            let url = source["url"].as_str().filter(|s| !s.is_empty());
            let props = r#"<w:i/><w:iCs/><w:sz w:val="16"/>"#;
            body.push_str("<w:p>");
            if let Some(target) = url.and_then(source_target)
                .filter(|t| link_ids.len() < max_links || link_ids.contains_key(*t))
            {
                let id = if let Some(&id) = link_ids.get(target) {
                    id
                } else {
                    let id = link_ids.len() + 1;
                    write!(hyperlinks, r#"<Relationship Id="rSource{id}" Type="{R}/hyperlink" Target="{}" TargetMode="External"/>"#, xml(target)?).unwrap();
                    link_ids.insert(target, id);
                    id
                };
                run(&mut body, &format!("{s} — "), props)?;
                write!(body, r#"<w:hyperlink r:id="rSource{id}" w:history="1">"#).unwrap();
                run(&mut body, target, r#"<w:i/><w:iCs/><w:color w:val="205DA8"/><w:sz w:val="16"/><w:u w:val="single"/>"#)?;
                body.push_str("</w:hyperlink>");
            } else {
                if let Some(url) = url { write!(s, " — {url}").unwrap(); }
                run(&mut body, &s, props)?;
            }
            body.push_str("</w:p>");
        }
        bounded(&body)?;
    }
    if body.is_empty() {
        body.push_str("<w:p/>");
    }
    write!(body,r#"<w:sectPr><w:headerReference w:type="default" r:id="rHeader"/><w:footerReference w:type="default" r:id="rFooter"/><w:pgSz w:w="{width}" w:h="{height}" w:orient="{orientation}"/><w:pgMar w:top="{}" w:right="{}" w:bottom="{}" w:left="{}" w:header="360" w:footer="360" w:gutter="0"/><w:pgNumType/><w:docGrid w:linePitch="360"/></w:sectPr>"#,twips("marginTop"),twips("marginRight"),twips("marginBottom"),twips("marginLeft")).unwrap();
    bounded(&body)?;
    let docxml = format!(
        r#"{XML}<w:document xmlns:w="{W}" xmlns:r="{R}" xmlns:wp="{DRAW}/wordprocessingDrawing" xmlns:a="{DRAW}/main" xmlns:pic="{DRAW}/picture"><w:body>{body}</w:body></w:document>"#
    );
    package.add("word/document.xml", docxml.as_bytes())?;
    let styles = styles_for_language(page.get("language").and_then(Value::as_str));
    package.add("word/styles.xml", styles.as_bytes())?;
    package.add(
        "word/numbering.xml",
        format!(r#"{XML}<w:numbering xmlns:w="{W}">{numbering}{instances}</w:numbering>"#)
            .as_bytes(),
    )?;
    let header = margin_paragraphs(txt(&page["header"]), word_margins.get("header"))?;
    let mut footer = margin_paragraphs(txt(&page["footer"]), word_margins.get("footer"))?;
    if page["pageNumbers"] == true {
        let last = footer.last_mut().expect("margin has a paragraph");
        for (prefix, name) in [("  ", "PAGE"), (" / ", "NUMPAGES")] {
            run(last, prefix, "")?;
            // Let Word paginate the editable document and refresh both fields.
            write!(last,r#"<w:r><w:fldChar w:fldCharType="begin" w:dirty="true"/></w:r><w:r><w:instrText xml:space="preserve">{name}</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#).unwrap();
        }
        bounded(last)?;
    }
    let header = margin_xml(&header)?;
    let footer = margin_xml(&footer)?;
    package.add(
        "word/header1.xml",
        format!(r#"{XML}<w:hdr xmlns:w="{W}">{header}</w:hdr>"#).as_bytes(),
    )?;
    package.add(
        "word/footer1.xml",
        format!(r#"{XML}<w:ftr xmlns:w="{W}">{footer}</w:ftr>"#).as_bytes(),
    )?;
    rels.push_str(&hyperlinks);
    rels.push_str("</Relationships>");
    package.add("word/_rels/document.xml.rels", rels.as_bytes())?;
    package.add("_rels/.rels",format!(r#"{XML}<Relationships xmlns="{REL}"><Relationship Id="doc" Type="{R}/officeDocument" Target="word/document.xml"/><Relationship Id="core" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#).as_bytes())?;
    let props = format!(
        r#"{XML}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title><dc:creator>MuseBench</dc:creator><dc:description>Editable Muse Work document</dc:description></cp:coreProperties>"#,
        xml(txt(&doc["title"]))?
    );
    package.add("docProps/core.xml", props.as_bytes())?;
    let mut types = format!(
        r#"{XML}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpg" ContentType="image/jpeg"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>"#
    );
    for (file, kind) in [
        ("document", "document.main"),
        ("numbering", "numbering"),
        ("styles", "styles"),
        ("header1", "header"),
        ("footer1", "footer"),
    ] {
        write!(
            types,
            r#"<Override PartName="/word/{file}.xml" ContentType="{}"/>"#,
            part(kind)
        )
        .unwrap();
    }
    if chart_count > 0 {
        types.push_str(r#"<Default Extension="xlsx" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"/>"#);
        for i in 1..=chart_count {
            write!(types, r#"<Override PartName="/word/charts/chart{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/>"#).unwrap();
        }
    }
    types.push_str("</Types>");
    package.add("[Content_Types].xml", types.as_bytes())?;
    package.finish()
}

#[cfg(test)]
#[test]
fn word_export_preserves_verified_split_alignment_and_heading_guard() {
    use musebench_core::work::{
        document_print::source::Media,
        word_layout::{block_id, continuation_id, MIME},
    };
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let mut original = archive::Archive::new();
    original.add("[Content_Types].xml", br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).unwrap();
    original.add("word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:jc w:val="center"/><w:spacing w:before="120" w:after="240" w:line="360" w:lineRule="auto"/></w:pPr><w:r><w:t>Original</w:t></w:r></w:p></w:body></w:document>"#).unwrap();
    let bytes = original.finish().unwrap();
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let parent = block_id("project", &digest, 1);
    let split = continuation_id(
        &parent,
        "project",
        &digest,
        "123e4567-e89b-42d3-a456-426614174000",
    )
    .unwrap();
    let foreign_parent = block_id("other", &digest, 1);
    let foreign = continuation_id(
        &foreign_parent,
        "other",
        &digest,
        "123e4567-e89b-42d3-a456-426614174001",
    )
    .unwrap();
    let mut saved = Saved {
        assets: BTreeMap::from([(
            "source".into(),
            Media {
                name: "source.docx".into(),
                media_type: MIME.into(),
                bytes: bytes.clone(),
            },
        )]),
        document: json!({"title":"Edited","id":"project","assets":[{"id":"source","hash":digest,"bytes":bytes.len(),"mediaType":MIME,"origin":"import"}],
            "data":{"page":{"width":612,"height":792,"marginTop":36,"marginBottom":36,"marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false},
            "blocks":[{"type":"paragraph","id":parent,"runs":[{"text":"First"}]},
                {"type":"paragraph","id":split,"runs":[{"text":"Second"}]},
                {"type":"paragraph","id":foreign,"runs":[{"text":"Unrelated"}]}]}}),
    };
    use musebench_core::work::document_print::source::{LineSpacing,ParagraphAlignment};
    let pdf = pdf_word_layout(&saved, &|| true).unwrap();
    let source=pdf.get(&parent).unwrap();
    assert_eq!(source.alignment,Some(ParagraphAlignment::Center));
    assert_eq!((source.before,source.after),(Some(120),Some(240)));
    assert!(matches!(source.line,Some(LineSpacing::Auto(360))));
    let continuation=pdf.get(&split).unwrap();
    assert_eq!(continuation.alignment,Some(ParagraphAlignment::Center));
    assert_eq!((continuation.before,continuation.after),(None,None));
    assert!(continuation.line.is_none());
    assert!(!pdf.contains_key(&foreign));
    let output = render(&saved, &|| true).unwrap();
    let result = crate::ordinary_startup_view::retained_word_layout(&output, &|| true, None).unwrap();
    assert_eq!(result[&1].jc, Some("center"));
    assert_eq!(result[&2].jc, Some("center"));
    assert_eq!(result[&2].before, None);
    assert_eq!(result[&3].jc, None);
    saved.document["data"]["blocks"][1]["type"] = "heading".into();
    saved.document["data"]["blocks"][1]["level"] = 2.into();
    assert!(!pdf_word_layout(&saved, &|| true).unwrap().contains_key(&split));
    let output = render(&saved, &|| true).unwrap();
    let result = crate::ordinary_startup_view::retained_word_layout(&output, &|| true, None).unwrap();
    assert_eq!(result[&2].jc, None);
    saved.document["assets"][0]["hash"] = "changed".into();
    assert!(pdf_word_layout(&saved, &|| true).is_err());
    assert!(render(&saved, &|| true).is_err());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn docx_strike_runs_are_explicit_and_plain_runs_remain_unmarked() {
    let mut body = String::new();
    runs(&mut body, &serde_json::json!([
        {"text":"Plain"}, {"text":"Marked","strike":true}, {"text":"Off","strike":false}
    ])).unwrap();
    let parts: Vec<_> = body.split("</w:r>").collect();
    assert!(!parts[0].contains("<w:strike"));
    assert!(parts[1].contains("<w:strike/>"));
    assert!(parts[2].contains(r#"<w:strike w:val="0"/>"#));
}

#[cfg(test)]
#[test]
fn word_export_preserves_optional_and_nonbreaking_hyphens_in_styled_runs() {
    let mut body = String::new();
    run(&mut body, "co\u{ad}operate non\u{2011}breaking & more\tend\r\nnext", "<w:b/>").unwrap();
    assert_eq!(body, concat!(
        "<w:r><w:rPr><w:b/></w:rPr>",
        "<w:t xml:space=\"preserve\">co</w:t><w:softHyphen/>",
        "<w:t xml:space=\"preserve\">operate non</w:t><w:noBreakHyphen/>",
        "<w:t xml:space=\"preserve\">breaking &amp; more</w:t><w:tab/>",
        "<w:t xml:space=\"preserve\">end</w:t><w:br/>",
        "<w:t xml:space=\"preserve\">next</w:t></w:r>"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_table_grid_span_requires_exact_unchanged_cells() {
    let columns=vec!["Head".to_owned(),String::new(),"C".to_owned()];
    let rows=vec![vec!["one".to_owned(),String::new(),"three".to_owned()]];
    let layout=TableLayout {rows:vec![columns.clone(),rows[0].clone()],spans:vec![(0,0,2),(1,0,2)],vertical:vec![],rich:BTreeMap::new()};
    let mut out=String::new();
    table(&mut out,6000,&columns,rows.clone(),Some(&layout)).unwrap();
    assert_eq!(out.matches("<w:gridSpan").count(),2);
    let mut changed=rows.clone();changed[0][1]="must remain".into();
    let mut out=String::new();table(&mut out,6000,&columns,changed,Some(&layout)).unwrap();
    assert!(!out.contains("<w:gridSpan"));assert!(out.contains("must remain"));
    let mut changed=rows;changed[0][0]="edited".into();
    let mut out=String::new();table(&mut out,6000,&columns,changed,Some(&layout)).unwrap();
    assert!(!out.contains("<w:gridSpan"));assert!(out.contains("edited"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_export_reopens_unchanged_bound_table_and_preserves_edited_cells() {
    use musebench_core::work::{document_print::source::Media,word_layout};
    use sha2::{Digest,Sha256};
    let mut original=archive::Archive::new();
    original.add("[Content_Types].xml",br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).unwrap();
    original.add("word/document.xml",br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:tbl><w:tblGrid><w:gridCol/><w:gridCol/><w:gridCol/></w:tblGrid><w:tr>
        <w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#).unwrap();
    let bytes=original.finish().unwrap();let digest=format!("{:x}",Sha256::digest(&bytes));
    let mut saved=Saved {assets:BTreeMap::from([("source".into(),Media{name:"source.docx".into(),media_type:word_layout::MIME.into(),bytes:bytes.clone()})]),
        document:serde_json::json!({"id":"project","title":"Table","assets":[{"id":"source","origin":"import","mediaType":word_layout::MIME,"hash":digest,"bytes":bytes.len()}],
            "data":{"page":{"width":612,"height":792,"marginTop":36,"marginBottom":36,"marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false},
            "blocks":[{"id":word_layout::table_id("project",&digest,1),"type":"table","columns":["A","","B"],"rows":[]}]}})};
    let out=render(&saved,&||true).unwrap();
    let mut tables = BTreeMap::new();
    crate::ordinary_startup_view::retained_word_layout(&out, &|| true, Some(&mut tables)).unwrap();
    assert_eq!(tables[&1].spans,vec![(0,0,2)]);
    saved.document["data"]["blocks"][0]["columns"][1]="edited".into();
    let out=render(&saved,&||true).unwrap();
    let mut tables = BTreeMap::new();
    crate::ordinary_startup_view::retained_word_layout(&out, &|| true, Some(&mut tables)).unwrap();
    let reopened = &tables[&1];
    assert!(reopened.spans.is_empty() && reopened.vertical.is_empty());
    assert_eq!(reopened.rows[0][1], "edited");
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_vertical_merge_preserves_unmodified_cells_and_rejects_unsafe_changes() {
    let columns=vec!["H1".into(),"H2".into()];
    let rows=vec![vec!["A".into(),"B".into()],vec!["".into(),"C".into()]];
    let layout=TableLayout {rows:vec![columns.clone(),rows[0].clone(),rows[1].clone()],
        spans:vec![],vertical:vec![(1,0,true),(2,0,false)],rich:BTreeMap::new()};
    let mut out=String::new();table(&mut out,6000,&columns,rows.clone(),Some(&layout)).unwrap();
    assert!(out.contains(r#"<w:vMerge w:val="restart"/>"#));assert!(out.contains("<w:vMerge/>"));
    let mut changed=rows;changed[1][0]="Keep me".into();
    let mut out=String::new();table(&mut out,6000,&columns,changed,Some(&layout)).unwrap();
    assert!(!out.contains("<w:vMerge"));assert!(out.contains("Keep me"));
    let mut missing=layout.clone();missing.vertical.remove(0);
    assert!(!missing.valid_vertical());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_export_reopens_verified_vertical_merge() {
    use musebench_core::work::{document_print::source::Media,word_layout};
    use sha2::{Digest,Sha256};
    let mut original=archive::Archive::new();
    original.add("[Content_Types].xml",br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).unwrap();
    original.add("word/document.xml",br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>
        <w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid>
        <w:tr><w:tc><w:p><w:r><w:t>H1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>H2</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>C</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl></w:body></w:document>"#).unwrap();
    let bytes=original.finish().unwrap();let digest=format!("{:x}",Sha256::digest(&bytes));
    let mut saved=Saved {assets:BTreeMap::from([("source".into(),Media{name:"source.docx".into(),media_type:word_layout::MIME.into(),bytes:bytes.clone()})]),
        document:serde_json::json!({"id":"project","title":"Table","assets":[{"id":"source","origin":"import","mediaType":word_layout::MIME,"hash":digest,"bytes":bytes.len()}],
            "data":{"page":{"width":612,"height":792,"marginTop":36,"marginBottom":36,"marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false},
            "blocks":[{"id":word_layout::table_id("project",&digest,1),"type":"table","columns":["H1","H2"],"rows":[["A","B"],["","C"]]}]}})};
    let out=render(&saved,&||true).unwrap();
    let mut tables=BTreeMap::new();
    crate::ordinary_startup_view::retained_word_layout(&out,&||true,Some(&mut tables)).unwrap();
    assert_eq!(tables[&1].vertical,vec![(1,0,true),(2,0,false)]);
    saved.document["data"]["blocks"][0]["rows"][1][0]="Keep".into();
    let out=render(&saved,&||true).unwrap();
    let mut tables=BTreeMap::new();
    crate::ordinary_startup_view::retained_word_layout(&out,&||true,Some(&mut tables)).unwrap();
    let reopened = &tables[&1];
    assert!(reopened.spans.is_empty() && reopened.vertical.is_empty());
    assert_eq!(reopened.rows[2][0], "Keep");
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_header_vertical_merge_disables_repetition_and_rejects_edits() {
    let columns=vec!["Header".into(),"".into(),"Other".into()];
    let rows=vec![vec!["".into(),"".into(),"Body".into()]];
    let layout=TableLayout {rows:vec![columns.clone(),rows[0].clone()],
        spans:vec![(0,0,2),(1,0,2)],vertical:vec![(0,0,true),(1,0,false)],rich:BTreeMap::new()};
    let mut out=String::new();table(&mut out,6000,&columns,rows.clone(),Some(&layout)).unwrap();
    assert!(out.contains(r#"<w:gridSpan w:val="2"/>"#));
    assert!(out.contains(r#"<w:vMerge w:val="restart"/>"#));
    assert!(out.contains("<w:vMerge/>"));assert!(!out.contains("<w:tblHeader/>"));
    let mut changed=rows.clone();changed[0][0]="Keep".into();
    let mut out=String::new();table(&mut out,6000,&columns,changed,Some(&layout)).unwrap();
    assert!(!out.contains("<w:vMerge"));assert!(out.contains("Keep"));assert!(out.contains("<w:tblHeader/>"));
    let mut mismatch=layout.clone();mismatch.spans.pop();assert!(!mismatch.valid_vertical());
    let mut orphan=layout.clone();orphan.vertical[0].2=false;assert!(!orphan.valid_vertical());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn run_colors_export_to_word() {
    let mut out = String::new();
    runs(&mut out, &serde_json::json!([{ "text":"<&", "color":"#123456", "highlight":"#FFFF00", "shading":"#ABCDEF", "underline":true }])).unwrap();
    assert!(out.contains(r#"<w:color w:val="123456"/><w:highlight w:val="yellow"/><w:u w:val="single"/><w:shd w:val="clear" w:fill="ABCDEF"/>"#));
    assert!(out.contains("&lt;&amp;"));
}

#[test]
fn word_table_rich_cells_require_matching_text_and_layout() {
    use serde_json::json;
    let columns = vec!["Head".to_owned()];
    let rows = vec![vec!["one\ntwo".to_owned()]];
    let mut layout = TableLayout { rows: vec![columns.clone(), rows[0].clone()], spans: vec![], vertical: vec![], rich: BTreeMap::new() };
    layout.rich.insert((1,0), vec![json!([{"text":"one","bold":true}]), json!([{"text":"two","italic":true}])]);
    let mut out = String::new();
    table(&mut out, 6000, &columns, rows.clone(), Some(&layout)).unwrap();
    assert!(out.contains("<w:b/><w:bCs/>"));
    assert!(out.contains("<w:i/><w:iCs/>"));
    layout.rich.insert((1,0), vec![json!([{"text":"different","italic":true}])]);
    let mut out = String::new();
    table(&mut out, 6000, &columns, rows.clone(), Some(&layout)).unwrap();
    assert!(!out.contains("<w:i/><w:iCs/>"));
    layout.rich.insert((1,0), vec![json!([{"text":"one\ntwo","italic":true}])]);
    let mut out = String::new();
    table(&mut out, 6000, &columns, vec![vec!["changed".into()]], Some(&layout)).unwrap();
    assert!(!out.contains("<w:i/><w:iCs/>"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn retained_margin_runs_require_matching_text_and_keep_paragraphs() {
    let rich = vec![
        serde_json::json!([{"text":"A & ","bold":true,"color":"#123456"}, {"text":"B","italic":true}]),
        serde_json::json!([{"text":"Next","underline":true,"highlight":"#FFFF00"}]),
    ];
    let paragraphs = margin_paragraphs("A & B\nNext", Some(&rich)).unwrap();
    let xml = margin_xml(&paragraphs).unwrap();
    assert_eq!(paragraphs.len(), 2);
    assert_eq!(xml.matches("<w:p>").count(), 2);
    assert!(xml.contains("A &amp; "));
    assert!(xml.contains("<w:b/>"));
    assert!(xml.contains("<w:i/>"));
    assert!(xml.contains(r#"<w:color w:val="123456"/>"#));
    assert!(xml.contains(r#"<w:highlight w:val="yellow"/>"#));
    let fallback = margin_xml(&margin_paragraphs("Edited & safe", Some(&rich)).unwrap()).unwrap();
    assert!(fallback.contains("Edited &amp; safe"));
    assert!(!fallback.contains("<w:b/>"));
    assert!(!fallback.contains("123456"));
    let invalid = vec![serde_json::json!([{"text": 2}])];
    assert!(margin_xml(&margin_paragraphs("2", Some(&invalid)).unwrap()).unwrap().contains(">2</w:t>"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_table_other_cell_edit_preserves_unchanged_rich_runs() {
    use serde_json::json;
    let columns=vec!["Heading".to_owned(),"Other".to_owned()];
    let rows=vec![vec!["Bold".to_owned(),"edited".to_owned()]];
    let mut layout=TableLayout {
        rows:vec![columns.clone(),vec!["Bold".to_owned(),"old".to_owned()]],
        spans:vec![],vertical:vec![],rich:BTreeMap::new(),
    };
    layout.rich.insert((1,0),vec![json!([{"text":"Bold","underline":true}])]);
    layout.rich.insert((1,1),vec![json!([{"text":"old","italic":true}])]);
    let mut out=String::new();
    table(&mut out,6000,&columns,rows.clone(),Some(&layout)).unwrap();
    assert!(out.contains(r#"<w:u w:val="single"/>"#));
    assert!(!out.contains("<w:i/><w:iCs/>"));
    assert!(out.contains("edited"));
    layout.spans.push((1,0,2));
    let mut out=String::new();
    table(&mut out,6000,&columns,rows,Some(&layout)).unwrap();
    assert!(!out.contains(r#"<w:u w:val="single"/>"#));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_table_reopen_preserves_rich_neighbor_after_edit() {
    use musebench_core::work::{document_print::source::Media,word_layout};
    use sha2::{Digest,Sha256};
    let mut original=archive::Archive::new();
    original.add("[Content_Types].xml",br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).unwrap();
    original.add("word/document.xml",br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:tbl><w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid><w:tr>
        <w:tc><w:p><w:r><w:rPr><w:i/></w:rPr><w:t>A</w:t></w:r></w:p></w:tc>
        <w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#).unwrap();
    let bytes=original.finish().unwrap();let digest=format!("{:x}",Sha256::digest(&bytes));
    let mut saved=Saved {assets:BTreeMap::from([("source".into(),Media{name:"source.docx".into(),media_type:word_layout::MIME.into(),bytes:bytes.clone()})]),
        document:serde_json::json!({"id":"project","title":"Table","assets":[{"id":"source","origin":"import","mediaType":word_layout::MIME,"hash":digest,"bytes":bytes.len()}],
            "data":{"page":{"width":612,"height":792,"marginTop":36,"marginBottom":36,"marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false},
            "blocks":[{"id":word_layout::table_id("project",&digest,1),"type":"table","columns":["A","B"],"rows":[]}]}})};
    let out=render(&saved,&||true).unwrap();
    let mut tables = BTreeMap::new();
    crate::ordinary_startup_view::retained_word_layout(&out, &|| true, Some(&mut tables)).unwrap();
    assert_eq!(tables[&1].rich[&(0,0)][0][0]["italic"], true);
    saved.document["data"]["blocks"][0]["columns"][1]="edited".into();
    let out=render(&saved,&||true).unwrap();
    let mut tables = BTreeMap::new();
    crate::ordinary_startup_view::retained_word_layout(&out, &|| true, Some(&mut tables)).unwrap();
    assert_eq!(tables[&1].rows[0][1], "edited");
    assert_eq!(tables[&1].rich[&(0,0)][0][0]["italic"], true);
}
