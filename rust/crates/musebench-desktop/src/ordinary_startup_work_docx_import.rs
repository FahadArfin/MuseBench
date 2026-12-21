//! Editable Word flow from the bounded, non-extracting Office archive.
use super::{Deadline, Draft, Parts, xml};
use roxmltree::Node;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[path = "ordinary_startup_work_docx_compat.rs"]
mod compat;
#[path = "ordinary_startup_work_docx_styles.rs"]
mod styles;
use styles::{Marks, Styles};
#[path = "ordinary_startup_work_docx_lists.rs"]
mod lists;
#[path = "ordinary_startup_work_docx_fields.rs"]
mod fields;
#[path = "ordinary_startup_work_docx_chart.rs"]
pub(super) mod charts;
#[path = "ordinary_startup_work_docx_margins.rs"]
mod margins;
#[path = "ordinary_startup_work_docx_notes.rs"]
mod references;
#[path = "ordinary_startup_work_docx_pictures.rs"]
mod pictures;
#[path = "ordinary_startup_work_docx_textbox.rs"]
mod textbox;
use margins::authored;

type Result<T> = std::result::Result<T, &'static str>;
const BAD: &str = "The Word document contains invalid or unsupported structure.";
const LIMIT: &str = "The document is too large or its page settings are outside the supported Work range.";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const MARGINS: &str = "Work uses the last section’s page layout and one header and footer throughout.";
const FIELDS: &str = "Computed fields and unsupported links keep their visible text only.";
const OMITTED: &str = "Unsupported objects, annotations or embedded content are omitted.";
const HIDDEN: &str = "Hidden runs and tracked deletions are omitted from the editable copy.";

fn word(uri: Option<&str>) -> bool {
    matches!(uri, Some("http://schemas.openxmlformats.org/wordprocessingml/2006/main"
        | "http://purl.oclc.org/ooxml/wordprocessingml/main"))
}
/// Import the document default only when explicit language overrides agree.
/// Word's script-specific and mixed-language settings cannot be represented by
/// Work's single document language.
fn document_language(parts: &Parts, path: &str, root: Node<'_, '_>, notes: &mut Notes) -> Result<Option<String>> {
    const UNKNOWN: &str = "Document language is undetermined or mixed. Set the language in page settings for accessibility.";
    if !parts.contains_key(path) { notes.insert(UNKNOWN); return Ok(None); }
    let styles = xml(parts, path)?;
    let style_root = styles.root_element();
    let default = child(style_root, "docDefaults")
        .and_then(|n| child(n, "rPrDefault")).and_then(|n| child(n, "rPr"))
        .and_then(|n| child(n, "lang")).and_then(|n| attr(n, "val"));
    let Some(default) = default.filter(|tag| musebench_core::work::blocks::valid_language(tag)) else {
        notes.insert(UNKNOWN);
        return Ok(None);
    };
    let differs = |n: Node<'_, '_>| tag(n) == "lang" &&
        (attr(n, "val").is_some_and(|v| v != default)
            || attr(n, "eastAsia").is_some_and(|v| v != default)
            || attr(n, "bidi").is_some_and(|v| v != default));
    if root.descendants().any(differs) || style_root.descendants().any(differs) {
        notes.insert(UNKNOWN);
        return Ok(None);
    }
    if default == "und" { notes.insert(UNKNOWN); }
    Ok(Some(default.to_owned()))
}

fn tag<'a, 'i>(node: Node<'a, 'i>) -> &'a str {
    if node.is_element() && word(node.tag_name().namespace()) { node.tag_name().name() } else { "" }
}
fn child<'a, 'i>(node: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    compat::children(node).find(|n| tag(*n) == name)
}
fn attr<'a, 'i>(node: Node<'a, 'i>, key: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == key && word(a.namespace())).map(|a| a.value())
}
fn value<'a, 'i>(node: Node<'a, 'i>, key: &str) -> Option<&'a str> {
    attr(child(node, key)?, "val")
}
// The private-use codes in legacy Symbol fonts are glyph IDs, not Unicode.
// Decode only explicitly known glyphs; unknown encodings remain warned about.
fn unicode_symbol(node: Node<'_, '_>) -> Option<char> {
    let font = attr(node, "font")?;
    let code = attr(node, "char")?;
    if code.len() != 4 || !code.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
    let value = u32::from_str_radix(code, 16).ok()?;
    if font.eq_ignore_ascii_case("Symbol") {
        return match value {
            0xf041 => Some('Α'),
            0xf043 => Some('Χ'),
            0xf045 => Some('Ε'),
            0xf046 => Some('Φ'),
            0xf048 => Some('Η'),
            0xf049 => Some('Ι'),
            0xf04b => Some('Κ'),
            0xf04d => Some('Μ'),
            0xf04e => Some('Ν'),
            0xf04f => Some('Ο'),
            0xf051 => Some('Θ'),
            0xf052 => Some('Ρ'),
            0xf054 => Some('Τ'),
            0xf055 => Some('Υ'),
            0xf058 => Some('Ξ'),
            0xf059 => Some('Ψ'),
            0xf05a => Some('Ζ'),
            0xf042 => Some('Β'),
            0xf047 => Some('Γ'),
            0xf044 => Some('Δ'),
            0xf04c => Some('Λ'),
            0xf050 => Some('Π'),
            0xf053 => Some('Σ'),
            0xf057 => Some('Ω'),
            0xf061 => Some('α'),
            0xf063 => Some('χ'),
            0xf065 => Some('ε'),
            0xf068 => Some('η'),
            0xf069 => Some('ι'),
            0xf06b => Some('κ'),
            0xf06d => Some('μ'),
            0xf06e => Some('ν'),
            0xf06f => Some('ο'),
            0xf071 => Some('θ'),
            0xf072 => Some('ρ'),
            0xf074 => Some('τ'),
            0xf075 => Some('υ'),
            0xf078 => Some('ξ'),
            0xf079 => Some('ψ'),
            0xf07a => Some('ζ'),
            0xf062 => Some('β'),
            0xf064 => Some('δ'),
            0xf067 => Some('γ'),
            0xf06c => Some('λ'),
            0xf070 => Some('π'),
            0xf073 => Some('σ'),
            0xf077 => Some('ω'),
            _ => None,
        };
    }
    // Match the same established Wingdings glyphs used for Word list markers.
    if font.eq_ignore_ascii_case("Wingdings") {
        return match value {
            0xf0a7 => Some('▪'),
            0xf0fc => Some('✓'),
            0xf0d8 => Some('➢'),
            _ => None,
        };
    }
    if !["Arial", "Calibri", "Cambria", "Times New Roman", "Courier New", "Segoe UI Symbol"]
        .iter().any(|name| font.eq_ignore_ascii_case(name)) { return None; }
    let ch = char::from_u32(value)?;
    if ch.is_control() || (0xe000..=0xf8ff).contains(&value) || matches!(value, 0xfffe | 0xffff) { return None; }
    Some(ch)
}
fn relation<'a, 'i>(node: Node<'a, 'i>, key: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == key && matches!(a.namespace(), Some(REL | STRICT)))
        .map(|a| a.value())
}
fn on(node: Node<'_, '_>) -> bool {
    !attr(node, "val").is_some_and(|v| matches!(v.to_ascii_lowercase().as_str(),
        "false" | "off" | "0" | "none"))
}

type Notes = BTreeSet<&'static str>;
type Links = BTreeMap<String, (String, String)>;
fn relationships(parts: &Parts, notes: &mut Notes) -> Result<Links> {
    let mut links = BTreeMap::new();
    let path = "word/_rels/document.xml.rels";
    if !parts.contains_key(path) { return Ok(links); }
    let doc = xml(parts, path)?;
    let root = doc.root_element();
    if !root.has_tag_name((PKG, "Relationships")) { return Err(BAD); }
    let mut seen = BTreeSet::new();
    for item in root.children().filter(|n| n.has_tag_name((PKG, "Relationship"))) {
        let id = item.attribute("Id").ok_or(BAD)?;
        if id.is_empty() || id.len() > 256 || !seen.insert(id) || seen.len() > 4096 { return Err(BAD); }
        let (ns, kind) = item.attribute("Type").and_then(|s| s.rsplit_once('/')).ok_or(BAD)?;
        if !matches!(ns, REL | STRICT) { continue; }
        if item.attribute("TargetMode").is_some_and(|v| !v.eq_ignore_ascii_case("Internal")) {
            if kind == "styles" { return Err(BAD); }
            if kind == "hyperlink" && item.attribute("TargetMode").is_some_and(|v| v.eq_ignore_ascii_case("External")) {
                if let Some(url) = item.attribute("Target").and_then(fields::address) {
                    links.insert(id.to_owned(), (kind.to_owned(), url.to_owned()));
                } else if let Some(url) = item.attribute("Target").and_then(crate::work_docx::source_target)
                    .filter(|_| id.starts_with("rSource"))
                {
                    // Query strings may contain private data. Only an exact
                    // match to an already visible Work attribution can use one.
                    links.insert(id.to_owned(), ("visible-source".into(), url.to_owned()));
                } else { notes.insert(FIELDS); }
            } else { notes.insert("Externally linked objects are omitted."); }
            continue;
        }
        if !matches!(kind, "image" | "header" | "footer" | "numbering" | "styles" | "chart"
            | "footnotes" | "endnotes" | "theme") { continue; }
        let target = item.attribute("Target").ok_or(BAD)?;
        let local = target.strip_prefix("/word/").unwrap_or(target);
        if local.len() > 512 || local.contains(['\\', ':', '%', '#', '?'])
            || local.split('/').any(|s| s.is_empty() || s.starts_with('.'))
        {
            return Err(BAD);
        }
        let path = format!("word/{local}");
        if kind == "styles" {
            // The relationship determines the active style definitions. A
            // missing or ambiguous part must never default hidden runs to
            // visible, even if an unrelated word/styles.xml is present.
            if !local.ends_with(".xml") || !parts.contains_key(&path)
                || links.values().any(|(prior, _)| prior == "styles")
            {
                return Err(BAD);
            }
        }
        // Only the document's explicitly related local theme can supply chart colors.
        if kind == "theme" && !local.strip_prefix("theme/").is_some_and(|leaf|
            !leaf.contains('/') && leaf.starts_with("theme") && leaf.ends_with(".xml"))
        { continue; }
        if kind == "numbering" && path != "word/numbering.xml" { return Err(BAD); }
        if matches!(kind, "footnotes" | "endnotes") {
            if path != format!("word/{kind}.xml") { notes.insert(OMITTED); continue; }
            if links.values().any(|(prior, _)| prior == kind) { return Err(BAD); }
        }
        if kind == "chart" && !local.strip_prefix("charts/").is_some_and(|leaf| {
            !leaf.contains('/') && leaf.starts_with("chart") && leaf.ends_with(".xml")
        }) { continue; }
        links.insert(id.to_owned(), (kind.to_owned(), path));
    }
    Ok(links)
}


enum Inline {
    Run(Value),
    Break,
    Drawing(Value),
    Page(bool),
}

#[derive(Default)]
struct Fidelity {
    paragraph_ordinals: BTreeMap<&'static str, usize>,
    alignments: BTreeMap<&'static str, usize>,
    alignment_examples: Vec<String>,
    spacing: BTreeMap<&'static str, usize>,
    spacing_examples: Vec<String>,
    tables: usize,
    table_losses: BTreeMap<&'static str, usize>,
    table_examples: Vec<String>,
}

impl Fidelity {
    fn alignment(&mut self, properties: styles::Paragraph, flow: Flow) {
        let location = match flow {
            Flow::Main => "Body paragraph",
            Flow::Cell => "Cell paragraph",
            Flow::Margin => "Header/footer paragraph",
            Flow::Note => "Note paragraph",
            Flow::TextBox => "Text box paragraph",
        };
        let ordinal = self.paragraph_ordinals.entry(location).or_default();
        *ordinal += 1;
        if properties.spacing {
            *self.spacing.entry("explicit or inherited spacing").or_default() += 1;
            if self.spacing_examples.len() < 32 {
                self.spacing_examples.push(format!("{location} {ordinal} · explicit or inherited spacing"));
            }
        }
        let Some(alignment) = properties.alignment_loss() else { return; };
        *self.alignments.entry(alignment).or_default() += 1;
        if self.alignment_examples.len() < 32 {
            self.alignment_examples.push(format!("{location} {ordinal} · {alignment}"));
        }
    }

    fn table_loss(&mut self, table: usize, row: usize, column: usize, loss: &'static str, span: usize) {
        *self.table_losses.entry(loss).or_default() += 1;
        if self.table_examples.len() < 48 {
            let example = if row == 0 {
                format!("Table {table} · {loss} · {span} columns")
            } else {
                format!("Table {table} · row {row} · column {column} · {loss} · span {span}")
            };
            self.table_examples.push(example);
        }
    }

    fn append(&self, summary: &mut String) {
        for (counts, examples, heading) in [
            (&self.alignments, &self.alignment_examples, "Paragraph alignment normalized to Work defaults"),
            (&self.spacing, &self.spacing_examples, "Paragraph spacing may change in the editable copy"),
            (&self.table_losses, &self.table_examples, "Table layout conversions"),
        ] {
            if counts.is_empty() { continue; }
            let total: usize = counts.values().sum();
            summary.push_str(&format!("\n{heading} · {total}"));
            for (kind, count) in counts {
                summary.push_str(&format!("\n{kind} · {count}"));
            }
            summary.push_str(&format!("\nLocations · {} of {total} (import order)", examples.len()));
            for example in examples {
                summary.push('\n');
                summary.push_str(example);
            }
        }
    }
}

fn stored_cell_span(cell: Node<'_, '_>) -> Result<usize> {
    let span = child(cell, "tcPr").and_then(|props| value(props, "gridSpan"))
        .map(|s| s.parse::<usize>().map_err(|_| BAD)).transpose()?.unwrap_or(1);
    if span == 0 { return Err(BAD); }
    Ok(span)
}

fn cell_span(cell: Node<'_, '_>, columns: usize) -> Result<usize> {
    let span = stored_cell_span(cell)?;
    if span > 30usize.saturating_sub(columns) {
        return Err("Word tables may have up to 30 columns.");
    }
    Ok(span)
}

fn row_grid_gap(row: Node<'_, '_>, key: &str) -> Result<usize> {
    let count = child(row, "trPr").and_then(|props| value(props, key))
        .map(|v| v.parse::<usize>().map_err(|_| BAD)).transpose()?.unwrap_or(0);
    if count > 30 { return Err(LIMIT); }
    Ok(count)
}

struct Reader<'a, 'b> {
    parts: &'a Parts,
    budget: &'a Deadline<'b>,
    links: Links,
    chart_theme: charts::Palette,
    styles: Styles,
    numbering: lists::Lists,
    references: references::References,
    images: Vec<(String, Vec<u8>)>,
    pictures: pictures::Pictures,
    table_pictures: Vec<Value>,
    blocks: Vec<Value>,
    list: Option<u32>,
    notes: Notes,
    fidelity: Fidelity,
    runs: usize,
    cells: usize,
    link_bytes: usize,
    chart_bytes: usize,
    box_paragraphs: usize,
    work_style: bool,
}

impl Reader<'_, '_> {
    fn record_cell_layout(&mut self, table: usize, row: usize, column: usize, cell: Node<'_, '_>, span: usize) {
        let props = child(cell, "tcPr");
        if span > 1 {
            self.fidelity.table_loss(table, row, column, "horizontal grid span expanded", span);
            self.notes.insert("Merged cells are expanded to plain table cells.");
        }
        for (key, restart, continuation, unknown) in [
            ("vMerge", "vertical merge start", "vertical merge continuation", "unrecognized vertical merge flag"),
            ("hMerge", "legacy horizontal merge start", "legacy horizontal merge continuation", "unrecognized horizontal merge flag"),
        ] {
            if let Some(merge) = props.and_then(|n| child(n, key)) {
                let loss = match attr(merge, "val") {
                    Some("restart") => restart,
                    None | Some("continue") => continuation,
                    _ => unknown,
                };
                self.fidelity.table_loss(table, row, column, loss, span);
                self.notes.insert("Merged cells are expanded to plain table cells.");
            }
        }
    }

    fn push(&mut self, mut block: Value) -> Result<()> {
        if self.blocks.len() >= 5000 { return Err(LIMIT); }
        block["id"] = format!("office-block-{}", self.blocks.len()).into();
        self.blocks.push(block);
        self.list = None;
        Ok(())
    }

    fn drawing(&mut self, drawing: Node<'_, '_>) -> Result<Option<Value>> {
        if pictures::hidden(drawing) {
            self.notes.insert(HIDDEN);
            return Ok(None);
        }
        if tag(drawing) == "pict" { return self.picture(drawing); }
        let Some(chart) = charts::reference(drawing) else { return self.picture(drawing); };
        let Some((kind, path)) = relation(chart, "id").and_then(|id| self.links.get(id))
            else { return Ok(None); };
        if kind != "chart" { return Ok(None); }
        let Some(bytes) = self.parts.get(path) else { return Ok(None); };
        // Count repeated references as well as distinct ZIP parts.
        self.chart_bytes = self.chart_bytes.checked_sub(bytes.len()).ok_or(LIMIT)?;
        self.budget.check()?;
        let block = charts::read(self.parts, path, &self.chart_theme)?;
        self.budget.check()?;
        if let Some(table) = block.as_ref().filter(|block| block["type"] == "table") {
            self.cells += table["columns"].as_array().ok_or(BAD)?.len()
                * (1 + table["rows"].as_array().ok_or(BAD)?.len());
            if self.cells > 250_000 { return Err(LIMIT); }
            self.notes.insert("Charts outside the editable chart formats are shown as tables of cached data. Blank cells preserve missing values.");
        }
        if block.is_some() {
            self.notes.insert("Charts use cached data and supported literal or locally resolved theme colors. Original formulas, external links and unsupported styling are omitted.");
        }
        Ok(block)
    }

    fn run(&mut self, text: &mut String, marks: Marks, inline: &mut Vec<Inline>) -> Result<()> {
        self.runs += 1;
        if self.runs > 100_000 || text.encode_utf16().count() > 100_000 { return Err(LIMIT); }
        if !text.is_empty() {
            if marks.color_loss { self.notes.insert("Word text color may be normalized in the editable copy and exported document."); }
            if marks.highlight_loss { self.notes.insert("Word text highlighting or shading may be omitted in the editable copy and exported document."); }
            if marks.strike_loss { self.notes.insert("Unsupported Word strikethrough variants may be omitted in the editable copy and exported document."); }
        }
        let mut run = json!({"text":std::mem::take(text)});
        for (key, flag) in [("bold",marks.bold),("italic",marks.italic),
            ("underline",marks.underline),("code",marks.code)]
        {
            if let Some(v) = flag { run[key] = v.into(); }
        }
        marks.write_colors(&mut run);
        if marks.strike == Some(true) { run["strike"] = true.into(); }
        inline.push(Inline::Run(run));
        Ok(())
    }

    fn inline(&mut self, p: Node<'_, '_>, flow: Flow) -> Result<Vec<Inline>> {
        self.budget.check()?;
        let paragraph = self.styles.paragraph(p)?;
        match self.styles.properties(p) {
            Ok(properties) => self.fidelity.alignment(properties, flow),
            Err(_) => { self.notes.insert("Some flattened Word text has unverified paragraph alignment."); }
        }
        let mut result = Vec::new();
        let mut fields = fields::Fields::default();
        let mut links = fields::Links::default();
        let mut simple_field = None;
        for (index, r) in compat::descendants(p).filter(|n| tag(*n) == "r"
            || tag(*n) == "fldSimple" && !n.children().any(|v| v.is_element())).enumerate()
        {
            if index % 256 == 0 { self.budget.check()?; }
            if result.len() > 10_000 { return Err(LIMIT); }
            let mut allowed = true;
            let mut field = None;
            let mut hyperlink = None;
            let parents = std::iter::successors(compat::parent(r), |n| compat::parent(*n));
            for ancestor in parents.take_while(|&n| n != p) {
                match tag(ancestor) {
                    // A text box's inner runs are read only with its own paragraph context.
                    "p" if r.ancestors().take_while(|&n| n != p).any(|n| tag(n) == "txbxContent") => {
                        allowed = false;
                        break;
                    }
                    "ins" | "moveTo" => { self.notes.insert("Tracked insertions are included as ordinary text."); }
                    "hyperlink" => { hyperlink = relation(ancestor, "id"); }
                    "fldSimple" => { field = Some(ancestor); }
                    "smartTag" | "sdt" | "sdtContent" | "customXml" | "dir" | "bdo" => {}
                    "del" | "moveFrom" => { self.notes.insert(HIDDEN); allowed = false; break; }
                    _ => { self.notes.insert(OMITTED); allowed = false; break; }
                }
            }
            if !allowed { continue; }
            if tag(r) == "fldSimple" {
                if attr(r, "instr").is_some_and(|s| s.len() > 4096) { return Err(LIMIT); }
                if let Some(total) = attr(r, "instr").and_then(page_field)
                    .filter(|_| flow == Flow::Margin && !paragraph.invisible() && !fields.suppress())
                {
                    result.push(Inline::Page(total));
                } else if !fields.suppress() && !paragraph.invisible() {
                    if let Some(ch) = attr(r, "instr").and_then(fields::literal_symbol) {
                        self.run(&mut ch.to_string(), paragraph, &mut result)?;
                    } else {
                        self.notes.insert(FIELDS);
                    }
                }
                continue;
            }
            let marks = self.styles.run(r, paragraph)?;
            if marks.invisible() {
                self.notes.insert(if marks.unresolved() {
                    "Text and objects with cyclic or excessively deep style inheritance were omitted."
                } else { HIDDEN });
                continue;
            }
            let mut simple_link = None;
            if let Some(field) = field {
                if attr(field, "instr").is_some_and(|s| s.len() > 4096) { return Err(LIMIT); }
                if let Some(total) = attr(field, "instr").and_then(page_field).filter(|_| flow == Flow::Margin) {
                    if simple_field != Some(field.id()) && !fields.suppress() {
                        result.push(Inline::Page(total));
                        simple_field = Some(field.id());
                    }
                    continue;
                }
                simple_link = attr(field, "instr").and_then(fields::hyperlink);
                if simple_link.is_none() { self.notes.insert(FIELDS); }
            }
            let mut start = result.len();
            let mut text = String::new();
            let mut explicit = false;
            for item in compat::children(r).filter(|n| n.is_element()) {
                match tag(item) {
                    "fldChar" | "instrText" => {
                        if explicit || !text.is_empty() { self.run(&mut text, marks, &mut result)?; }
                        explicit = false;
                        links.visible(&mut result, start, fields.link(), &mut self.notes, &mut self.link_bytes)?;
                        fields.control(item, flow, &mut result, &mut self.notes)?;
                        start = result.len();
                    }
                    _ if fields.suppress() => {}
                    "t" => {
                        if item.children().any(|n| n.is_element()) { return Err(BAD); }
                        explicit = true;
                        for part in item.children().filter(|n| n.is_text()) {
                            text.push_str(part.text().unwrap_or(""));
                        }
                    }
                    "tab" => text.push('\t'),
                    "ptab" => {
                        text.push('\t');
                        self.notes.insert("Word positional tabs become ordinary tabs; their alignment and leader may change.");
                    }
                    "sym" => match unicode_symbol(item) {
                        Some(ch) => text.push(ch),
                        None => { self.notes.insert("Some Word font-encoded symbols are omitted from the editable copy."); }
                    },
                    "br" if flow == Flow::Main && attr(item, "type") == Some("page") => {
                        if explicit || !text.is_empty() { self.run(&mut text, marks, &mut result)?; }
                        explicit = false;
                        result.push(Inline::Break);
                    }
                    "br" | "cr" => text.push('\n'),
                    "noBreakHyphen" => text.push('\u{2011}'),
                    "softHyphen" => text.push('\u{ad}'),
                    "footnoteReference" | "endnoteReference" if matches!(flow, Flow::Main | Flow::Cell) => {
                        self.references.mark(item, &mut text, &mut self.notes)?;
                    }
                    "footnoteRef" | "endnoteRef" if flow == Flow::Note => {}
                    "drawing" | "pict" if matches!(flow, Flow::Main | Flow::Cell) => {
                        if let Some(blocks) = self.text_box(item)? {
                            if blocks.is_empty() { continue; }
                            if flow == Flow::Cell {
                                for (index, block) in blocks.iter().enumerate() {
                                    if index > 0 { text.push('\n'); }
                                    for run in block["runs"].as_array().ok_or(BAD)? {
                                        text.push_str(run["text"].as_str().ok_or(BAD)?);
                                        if text.len() > 160_004 { return Err(LIMIT); }
                                    }
                                }
                            } else {
                                if explicit || !text.is_empty() { self.run(&mut text, marks, &mut result)?; }
                                explicit = false;
                                result.extend(blocks.into_iter().map(Inline::Drawing));
                            }
                            continue;
                        }
                        let Some(block) = self.drawing(item)? else {
                            self.notes.insert("Unsupported or unavailable drawings are omitted.");
                            continue;
                        };
                        if flow == Flow::Cell {
                            if self.table_pictures.len() >= 5000 { return Err(LIMIT); }
                            let label = if block["type"] == "image" { "Picture" } else { "Chart" };
                            self.table_pictures.push(block);
                            text.push_str(&format!("[{label} {}]", self.table_pictures.len()));
                            continue;
                        }
                        if explicit || !text.is_empty() { self.run(&mut text, marks, &mut result)?; }
                        explicit = false;
                        result.push(Inline::Drawing(block));
                    }
                    "rPr" | "lastRenderedPageBreak" | "delText" => {}
                    _ => { self.notes.insert(OMITTED); }
                }
            }
            if explicit || !text.is_empty() { self.run(&mut text, marks, &mut result)?; }
            // Notes, headers and footers have independent relationship scopes. Never
            // bind one of their IDs against document.xml.rels.
            let target = hyperlink.filter(|_| matches!(flow, Flow::Main | Flow::Cell | Flow::TextBox))
                .and_then(|id| self.links.get(id)).filter(|(kind, url)| kind == "hyperlink"
                    || kind == "visible-source" && self.work_style && flow == Flow::Main
                        && matches!(&result[start..], [Inline::Run(run)] if run["text"].as_str() == Some(url.as_str())))
                .map(|(_, target)| target.as_str()).or(simple_link).or_else(|| fields.link());
            if hyperlink.is_some() && target.is_none() { self.notes.insert(FIELDS); }
            links.visible(&mut result, start, target, &mut self.notes, &mut self.link_bytes)?;
            if result.len() > 10_000 { return Err(LIMIT); }
        }
        links.finish(&mut result, &mut self.notes, &mut self.link_bytes)?;
        if result.len() > 10_000 { return Err(LIMIT); }
        Ok(result)
    }

    fn list_item(
        &mut self,
        p: Node<'_, '_>,
        props: styles::Paragraph,
        previous: Option<u32>,
    ) -> Result<Option<lists::Item>> {
        let style = self.styles.paragraph_style(p);
        self.numbering.next(props, style, previous, &mut self.notes)
    }

    fn segment(
        &mut self,
        props: styles::Paragraph,
        list: &mut Option<lists::Item>,
        mut runs: Vec<Value>,
    ) -> Result<()> {
        if runs.is_empty() { runs.push(json!({"text":""})); }
        // A drawing or page break can split one Word paragraph. Consume its
        // counter only once, even when Work needs several separate blocks.
        if let Some(item) = list.take() {
            if item.native {
                if self.list != Some(item.id) {
                    self.push(json!({"type":"list","ordered":item.ordered,"items":[]}))?;
                    self.list = Some(item.id);
                }
                let at = self.blocks.len();
                let items = self.blocks.last_mut().and_then(|b| b["items"].as_array_mut()).ok_or(BAD)?;
                if items.len() >= 2000 { return Err(LIMIT); }
                let id = format!("office-item-{at}-{}", items.len());
                items.push(json!({"id":id,"runs":runs}));
                return Ok(());
            }
            if !item.marker.is_empty() {
                runs.insert(0, json!({"text":item.marker}));
                self.notes.insert("Nested lists, custom markers and continued numbering use editable text labels.");
            }
        }
        if let Some(level) = props.heading.filter(|n| *n != 0) {
            self.push(json!({"type":"heading","level":level,"runs":runs}))
        } else {
            self.push(json!({"type":"paragraph","runs":runs}))
        }
    }

    fn paragraph(&mut self, p: Node<'_, '_>) -> Result<()> {
        if self.work_style && self.blocks.last().is_some_and(|b| b["type"] == "table")
            && self.parts.get("word/document.xml").and_then(|part| part.get(p.range()))
                == Some(crate::work_docx::TABLE_SEPARATOR.as_bytes())
        {
            return Ok(());
        }
        let properties = self.styles.properties(p)?;
        if properties.alignment_loss().is_some() {
            self.notes.insert("Word paragraph alignment uses Work’s default alignment in the editable copy.");
        }
        if properties.page_before == Some(true) {
            self.push(json!({"type":"pageBreak"}))?;
        }
        let tokens = self.inline(p, Flow::Main)?;
        if self.work_style {
            if let Some(source) = fields::source(p, &tokens, &self.links) {
                if let Some(previous) = self.blocks.last_mut().filter(|b| b.get("source").is_none()) {
                    previous["source"] = source;
                    self.list = None;
                    return Ok(());
                }
            }
        }
        let mut list = self.list_item(p, properties, self.list)?;
        if tokens.is_empty() { return self.segment(properties, &mut list, Vec::new()); }
        let mut runs = Vec::new();
        let mixed = tokens.iter().any(|t| matches!(t, Inline::Run(_)));
        // A drawing-only list item still consumes and displays a number.
        if list.is_some() && !matches!(tokens.first(), Some(Inline::Run(_))) {
            self.segment(properties, &mut list, Vec::new())?;
        }
        for token in tokens {
            match token {
                Inline::Run(run) => runs.push(run),
                Inline::Page(_) => return Err(BAD),
                Inline::Break => {
                    if !runs.is_empty() { self.segment(properties, &mut list, std::mem::take(&mut runs))?; }
                    self.push(json!({"type":"pageBreak"}))?;
                }
                Inline::Drawing(block) => {
                    if mixed && block["runs"].is_null() { self.notes.insert("Pictures and charts embedded in text become separate blocks."); }
                    if !runs.is_empty() { self.segment(properties, &mut list, std::mem::take(&mut runs))?; }
                    self.push(block)?;
                }
            }
        }
        if !runs.is_empty() { self.segment(properties, &mut list, runs)?; }
        Ok(())
    }

    fn table(&mut self, node: Node<'_, '_>) -> Result<()> {
        self.fidelity.tables += 1;
        let table = self.fidelity.tables;
        let mut rows = Vec::new();
        let declared = child(node, "tblGrid").map_or(0, |grid|
            compat::children(grid).filter(|n| tag(*n) == "gridCol").count());
        let mut width = if declared <= 30 { declared } else { 0 };
        if declared > 30 {
            self.fidelity.table_loss(table, 0, 0, "declared grid exceeds Work’s 30-column limit", declared);
            self.notes.insert("A Word table declares more than 30 grid columns. Empty columns outside its represented cells are omitted.");
        }
        for (source_row, tr) in authored(node, &mut self.notes)?.into_iter().filter(|n| tag(*n) == "tr").enumerate() {
            if rows.len() >= 2001 { return Err("Word tables may have up to 2,000 rows plus the header."); }
            if child(tr, "trPr").and_then(|n| child(n, "del")).is_some() {
                self.notes.insert(HIDDEN);
                continue;
            }
            let mut row = vec![String::new(); row_grid_gap(tr, "gridBefore")?];
            for tc in authored(tr, &mut self.notes)?.into_iter().filter(|n| tag(*n) == "tc") {
                let props = child(tc, "tcPr");
                let column = row.len() + 1;
                let span = cell_span(tc, row.len())?;
                if props.and_then(|n| child(n, "cellDel")).is_some() {
                    self.notes.insert(HIDDEN);
                    self.fidelity.table_loss(table, source_row + 1, column, "tracked deleted cell kept blank", span);
                    row.resize(row.len() + span, String::new());
                    continue;
                }
                self.record_cell_layout(table, source_row + 1, column, tc, span);
                let text = self.cell_text(tc)?;
                if text.encode_utf16().count() > 10_000 { return Err(LIMIT); }
                row.push(text);
                row.resize(row.len() + span - 1, String::new());
            }
            let after = row_grid_gap(tr, "gridAfter")?;
            if after > 30 - row.len() { return Err(LIMIT); }
            row.resize(row.len() + after, String::new());
            width = width.max(row.len());
            rows.push(row);
        }
        if width == 0 || rows.is_empty() { self.notes.insert(OMITTED); return Ok(()); }
        // Include columns introduced by grid spans or irregular rows before
        // expanding any more cells into the Work value tree.
        self.cells += rows.len() * width;
        if self.cells > 250_000 { return Err(LIMIT); }
        for row in &mut rows { row.resize(width, String::new()); }
        let columns = rows.remove(0);
        self.push(json!({"type":"table","columns":columns,"rows":rows}))?;
        if !self.table_pictures.is_empty() {
            self.notes.insert("Numbered picture and chart references in cells correspond to editable objects after each table, in order.");
            for block in std::mem::take(&mut self.table_pictures) { self.push(block)?; }
        }
        Ok(())
    }


    fn page(&mut self, sections: &[Node<'_, '_>], margins: Option<&mut crate::work_docx::MarginRuns>) -> Result<Value> {
        let mut page = json!({"width":595.28,"height":841.89,
            "marginLeft":54,"marginRight":54,"marginTop":54,"marginBottom":54,
            "header":"","footer":"","pageNumbers":false});
        if sections.len() > 1 { self.notes.insert(MARGINS); }
        for &section in sections {
            for (element, keys) in [
                ("pgSz", &[("w","width"),("h","height")][..]),
                ("pgMar", &[("top","marginTop"),("bottom","marginBottom"),
                    ("left","marginLeft"),("right","marginRight")][..]),
            ] {
                let Some(n) = child(section, element) else { continue; };
                for &(attribute, key) in keys {
                    if let Some(raw) = attr(n, attribute) {
                        let twips = raw.parse::<u32>().map_err(|_| LIMIT)?;
                        page[key] = (f64::from(twips) / 20.).into();
                    }
                }
            }
        }
        // Round-trip the named A4 preset despite Word integer-twip rounding.
        let a4 = [(595.30, 841.90, 595.28, 841.89), (841.90, 595.30, 841.89, 595.28)];
        for (w, h, width, height) in a4 {
            if page["width"].as_f64() == Some(w) && page["height"].as_f64() == Some(h) {
                page["width"] = Value::from(width);
                page["height"] = Value::from(height);
            }
        }
        self.margins(sections, &mut page, margins)?;
        Ok(page)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Flow { Main, Cell, Margin, Note, TextBox }

// Work can represent default decimal page fields only. Preserve cached text
// for other switches instead of silently substituting a different number.
fn page_field(text: &str) -> Option<bool> {
    if text.len() > 4096 { return None; }
    let mut words = text.split_whitespace();
    let name = words.next()?;
    let total = if name.eq_ignore_ascii_case("PAGE") { false }
        else if name.eq_ignore_ascii_case("NUMPAGES") { true }
        else { return None };
    while let Some(switch) = words.next() {
        if switch != r"\*" { return None; }
        let format = words.next()?;
        if !format.eq_ignore_ascii_case("MERGEFORMAT")
            && !format.eq_ignore_ascii_case("ARABIC") { return None; }
    }
    Some(total)
}

// Only simple horizontal spans and verified vertical continuations qualify.
// Unsupported geometry stays rectangular; no original XML is transplanted.
fn simple_table_layout(node:Node<'_, '_>,block:&Value)->Option<crate::work_docx::TableLayout> {
    let columns=block["columns"].as_array()?;
    let body=block["rows"].as_array()?;
    let width=columns.len();
    if width==0 || width>30 {return None;}
    if compat::children(node).filter(|n|n.is_element()).any(|n|!matches!(tag(n),"tblPr"|"tblGrid"|"tr")) {return None;}
    let rows:Vec<_>=compat::children(node).filter(|n|tag(*n)=="tr").collect();
    if rows.len()!=body.len()+1 {return None;}
    let mut expected=Vec::with_capacity(rows.len());
    expected.push(columns.iter().map(|v|v.as_str().map(str::to_owned)).collect::<Option<Vec<_>>>()?);
    for row in body {expected.push(row.as_array()?.iter().map(|v|v.as_str().map(str::to_owned)).collect::<Option<Vec<_>>>()?);}
    let mut spans=Vec::new();
    let mut vertical=Vec::new();
    let mut prior=std::collections::BTreeMap::new();
    for (row,tr) in rows.iter().enumerate() {
        let mut active=std::collections::BTreeMap::new();
        if compat::children(*tr).filter(|n|n.is_element()).any(|n|!matches!(tag(n),"trPr"|"tc"))
            || child(*tr,"trPr").is_some_and(|p|child(p,"del").is_some() || child(p,"gridBefore").is_some() || child(p,"gridAfter").is_some()) {return None;}
        let mut column=0;
        for cell in compat::children(*tr).filter(|n|tag(*n)=="tc") {
            let props=child(cell,"tcPr");
            if props.is_some_and(|p|child(p,"hMerge").is_some() || child(p,"cellDel").is_some()
                || compat::children(p).filter(|n|tag(*n)=="vMerge").count()>1) {return None;}
            let span=cell_span(cell,column).ok()?;
            let end=column.checked_add(span)?;
            if end>width || expected[row].len()!=width || expected[row][column+1..end].iter().any(|s|!s.is_empty()) {return None;}
            if let Some(merge)=props.and_then(|p|child(p,"vMerge")) {
                let start=match attr(merge,"val") {Some("restart")=>true,None|Some("continue")=>false,_=>return None};
                if !start && (prior.get(&column)!=Some(&span)
                    || expected[row][column..end].iter().any(|s|!s.is_empty())) {return None;}
                active.insert(column,span);
                vertical.push((row,column,start));
            }
            if span>1 {spans.push((row,column,span));}
            column=end;
        }
        if column!=width {return None;}
        prior=active;
    }
    Some(crate::work_docx::TableLayout {rows:expected,spans,vertical,rich: BTreeMap::new()})
}

// Bound extra retained JSON independently of the ordinary import limits.
struct RichTableBudget { paragraphs: usize, runs: usize, bytes: usize, exhausted: bool }
impl RichTableBudget {
    fn new() -> Self { Self { paragraphs: 20_000, runs: 100_000, bytes: 8 * 1024 * 1024, exhausted: false } }
    fn take(&mut self, paragraphs: usize, runs: usize, bytes: usize) -> bool {
        if self.exhausted || paragraphs > self.paragraphs || runs > self.runs || bytes > self.bytes {
            self.exhausted = true; return false;
        }
        self.paragraphs -= paragraphs; self.runs -= runs; self.bytes -= bytes; true
    }
}
// Only replay supported marks from runs that flatten to the exact editable text.
fn retained_paragraphs(
    reader: &Reader<'_, '_>, root: Node<'_, '_>, expected: &str, rich_budget: &mut RichTableBudget,
) -> Result<Option<Vec<Value>>> {
    let mut paragraphs = Vec::new();
    let mut texts = Vec::new();
    for part in compat::children(root).filter(|n| n.is_element()) {
        if tag(root) == "tc" && tag(part) == "tcPr" { continue; }
        if tag(part) != "p" { return Ok(None); }
        reader.budget.check()?;
        if !rich_budget.take(1, 0, 0) { return Ok(None); }
        let para = match reader.styles.paragraph(part) { Ok(p) => p, Err(_) => { return Ok(None); } };
        let mut runs = Vec::new();
        let mut text = String::new();
        for run in compat::children(part).filter(|n| n.is_element()) {
            if tag(run) == "pPr" { continue; }
            if tag(run) != "r" { return Ok(None); }
            reader.budget.check()?;
            if !rich_budget.take(0, 1, 0) { return Ok(None); }
            let marks = match reader.styles.run(run, para) { Ok(m) if !m.invisible() && !m.color_loss && !m.highlight_loss && !m.strike_loss => m, _ => { return Ok(None); } };
            let mut value = String::new();
            for item in compat::children(run).filter(|n| n.is_element()) {
                reader.budget.check()?;
                match tag(item) {
                    "rPr" => {},
                    "t" if !item.children().any(|n| n.is_element()) => {
                        let text = item.text().unwrap_or("");
                        if !rich_budget.take(0, 0, text.len()) { return Ok(None); }
                        value.push_str(text);
                    },
                    "tab" | "cr" | "br" if tag(item) != "br" || attr(item, "type").is_none() => {
                        if !rich_budget.take(0, 0, 1) { return Ok(None); }
                        value.push(if tag(item) == "tab" { '\t' } else { '\n' });
                    },
                    _ => { return Ok(None); }
                }
            }
            text.push_str(&value);
            let mut entry = json!({"text": value});
            for (key, flag) in [("bold", marks.bold), ("italic", marks.italic), ("underline", marks.underline), ("code", marks.code)] {
                if let Some(v) = flag { entry[key] = v.into(); }
            }
            if marks.strike == Some(true) { entry["strike"] = true.into(); }
            marks.write_colors(&mut entry);
            runs.push(entry);
        }
        texts.push(text);
        paragraphs.push(Value::Array(runs));
    }
    Ok((!paragraphs.is_empty() && expected == texts.join("\n")).then_some(paragraphs))
}

// Retain only straightforward paragraphs whose text exactly matches the editable cell.
fn retain_table_runs(reader: &Reader<'_, '_>, node: Node<'_, '_>, layout: &mut crate::work_docx::TableLayout, rich_budget: &mut RichTableBudget) -> Result<()> {
    if rich_budget.exhausted { return Ok(()); }
    for (row, tr) in compat::children(node).filter(|n| tag(*n) == "tr").enumerate() {
        reader.budget.check()?;
        let mut column = 0;
        for cell in compat::children(tr).filter(|n| tag(*n) == "tc") {
            reader.budget.check()?;
            let span = cell_span(cell, column)?;
            if let Some(expected) = layout.rows.get(row).and_then(|r| r.get(column)) {
                if let Some(paragraphs) = retained_paragraphs(reader, cell, expected, rich_budget)? {
                    layout.rich.insert((row, column), paragraphs);
                }
                if rich_budget.exhausted { return Ok(()); }
            }
            column += span;
        }
    }
    Ok(())
}

pub(super) fn parse(parts: &Parts, budget: &Deadline<'_>) -> Result<Draft> {
    parse_with_layout(parts, budget, None)
}

pub(super) fn parse_with_layout(
    parts: &Parts, budget: &Deadline<'_>,
    layouts: Option<&mut std::collections::BTreeMap<usize, crate::work_docx::Layout>>,
) -> Result<Draft> {
    parse_with_tables(parts,budget,layouts,None)
}
pub(super) fn parse_with_tables(
    parts:&Parts,budget:&Deadline<'_>,
    layouts:Option<&mut std::collections::BTreeMap<usize,crate::work_docx::Layout>>,
    tables:Option<&mut std::collections::BTreeMap<usize,crate::work_docx::TableLayout>>,
) -> Result<Draft> {
    parse_with_parts(parts, budget, layouts, tables, None)
}
pub(super) fn parse_with_parts(
    parts:&Parts,budget:&Deadline<'_>,
    mut layouts:Option<&mut std::collections::BTreeMap<usize,crate::work_docx::Layout>>,
    mut tables:Option<&mut std::collections::BTreeMap<usize,crate::work_docx::TableLayout>>,
    margins: Option<&mut crate::work_docx::MarginRuns>,
) -> Result<Draft> {
    let doc = xml(parts, "word/document.xml")?;
    let root = doc.root_element();
    if tag(root) != "document" { return Err(BAD); }
    let mut notes = Notes::new();
    compat::check(root, &mut notes)?;
    let mut bodies = compat::children(root).filter(|n| tag(*n) == "body");
    let body = bodies.next().ok_or(BAD)?;
    if bodies.next().is_some() { return Err(BAD); }
    let links = relationships(parts, &mut notes)?;
    let style_path = links.values().find(|(kind, _)| kind == "styles")
        .map_or("word/styles.xml", |(_, path)| path.as_str());
    let styles = Styles::read(parts, style_path, &mut notes)?;
    let work_style = parts.get(style_path)
        .is_some_and(|bytes| crate::work_docx::is_work_styles(bytes));
    let language = document_language(parts, style_path, root, &mut notes)?;
    let numbering = lists::Lists::read(parts, &styles, &mut notes)?;
    let chart_theme = charts::local_theme(parts, &links);
    let mut reader = Reader {
        parts, budget, links, chart_theme, styles, numbering,
        references: references::References::default(),
        images: Vec::new(), pictures: pictures::Pictures::default(), table_pictures: Vec::new(), blocks: Vec::new(),
        list: None, runs: 0, cells: 0, notes, fidelity: Fidelity::default(),
        link_bytes: 512 * 1024,
        chart_bytes: 16 * 1024 * 1024,
        box_paragraphs: 0,
        work_style,
    };
    let mut rich_table_budget = RichTableBudget::new();
    let mut sections = Vec::new();
    let mut pending_break = false;
    for node in authored(body, &mut reader.notes)? {
        budget.check()?;
        if pending_break && matches!(tag(node), "p" | "tbl") {
            reader.push(json!({"type":"pageBreak"}))?;
            pending_break = false;
        }
        match tag(node) {
            "p" => {
                let first = reader.blocks.len();
                reader.paragraph(node)?;
                if let Some(map) = layouts.as_deref_mut() {
                    let added = &reader.blocks[first..];
                    let (jc, before, after, line) = reader.styles.properties(node)?.export_layout();
                    let single = added.len() == 1 || (added.len() == 2 && added[0]["type"] == "pageBreak");
                    // Text on either side of a page break or inline drawing is
                    // emitted as separate editable blocks from this same Word
                    // paragraph. Preserve its supported alignment on each;
                    // spacing on split fragments is not safely representable.
                    let has_text_box = compat::descendants(node).any(|part| tag(part) == "txbxContent");
                    for (offset, block) in added.iter().enumerate() {
                        if !has_text_box && matches!(block["type"].as_str(), Some("paragraph" | "heading")) {
                            map.insert(first + offset + 1, crate::work_docx::Layout {
                                heading: block["type"] == "heading", jc,
                                before: if single { before } else { None },
                                after: if single { after } else { None },
                                line: if single { line } else { None },
                            });
                        }
                    }
                }
                if let Some(section) = child(node, "pPr").and_then(|n| child(n, "sectPr")) {
                    sections.push(section);
                    pending_break = !matches!(value(section, "type"), Some("continuous" | "nextColumn"));
                }
            }
            "tbl" => {
                let first=reader.blocks.len();
                reader.table(node)?;
                if let Some(map)=tables.as_deref_mut() {
                    if let Some(block)=reader.blocks.get(first).filter(|b|b["type"]=="table") {
                        if let Some(mut layout)=simple_table_layout(node,block) {
                            retain_table_runs(&reader, node, &mut layout, &mut rich_table_budget)?;
                            if !layout.spans.is_empty() || !layout.vertical.is_empty() || !layout.rich.is_empty() { map.insert(first+1,layout); }
                        }
                    }
                }
            },
            "sectPr" => sections.push(node),
            "bookmarkStart" | "bookmarkEnd" | "proofErr" => {}
            _ => { reader.notes.insert(OMITTED); }
        }
        if sections.len() > 5000 { return Err(LIMIT); }
    }
    if reader.blocks.is_empty() { return Err("No supported paragraphs, tables, charts or pictures were found."); }
    let mut page = reader.page(&sections, margins)?;
    if let Some(language) = language { page["language"] = language.into(); }
    let referenced_notes = reader.append_referenced_notes()?;
    let count = |kind: &str| reader.blocks.iter().filter(|b| b["type"] == kind).count();
    let mut summary = format!(
        "{} blocks · {} headings · {} lists · {} tables · {} charts · {} pictures · {} page breaks\n{} × {} pt · page numbers {}",
        reader.blocks.len(), count("heading"), count("list"), count("table"), count("chart"), count("image"),
        count("pageBreak"), page["width"], page["height"], if page["pageNumbers"] == true { "on" } else { "off" },
    );
    let sources = reader.blocks.iter().filter(|b| b.get("source").is_some()).count();
    if referenced_notes != 0 {
        summary.push_str(&format!("\nNotes retained at the end · {referenced_notes}. Note text is editable and reference labels are fixed."));
    }
    if sources != 0 { summary.push_str(&format!("\n{sources} source annotations recovered.")); }
    summary.push_str("\nHeaders and footers are edited as plain text. DOCX export restores supported original runs only while the text is unchanged. Editing a header or footer exports that part as plain text. The first table row becomes column headings. Fonts, spacing and pagination can change. DOCX export can restore supported body paragraph formatting and unchanged table merges from the verified original. Unsupported merges and merges in edited tables may export as separate cells. A restored vertical merge starting in the first row disables repeating that row in Word. Older imports without a verified original may also lose merges. Review tables in Word.");
    for note in reader.notes { summary.push('\n'); summary.push_str(note); }
    reader.fidelity.append(&mut summary);
    let mut data = json!({});
    data["page"] = page;
    data["blocks"] = Value::Array(reader.blocks);
    let mut validation = musebench_core::work::ValidationContext {
        asset_ids: Some((0..reader.images.len()).map(|i| format!("office-image-{i}")).collect()),
        ..Default::default()
    };
    budget.check()?;
    musebench_core::work::json::check_json_budget(&data).map_err(|_| LIMIT)?;
    let data = musebench_core::work::blocks::validate(&data, &mut validation).map_err(|_| LIMIT)?;
    Ok(Draft { table_grids: Vec::new(), data, images: reader.images, summary, slide_warnings: Default::default() })
}

#[cfg(test)]
#[test]
fn split_word_paragraph_retains_only_supported_alignment() {
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:pPr><w:jc w:val="center"/><w:spacing w:after="240"/></w:pPr><w:r><w:t>First</w:t><w:br w:type="page"/><w:t>Second</w:t></w:r></w:p>
      <w:p><w:pPr><w:jc w:val="end"/><w:bidi/></w:pPr><w:r><w:t>RTL</w:t></w:r></w:p>
      <w:p><w:pPr><w:jc w:val="distribute"/></w:pPr><w:r><w:t>Unsupported</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let parts = BTreeMap::from([("word/document.xml".into(), document.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let mut layouts = BTreeMap::new();
    let draft = parse_with_layout(&parts, &budget, Some(&mut layouts)).unwrap();
    assert_eq!(draft.data["blocks"][0]["type"], "paragraph");
    assert_eq!(draft.data["blocks"][1]["type"], "pageBreak");
    assert_eq!(draft.data["blocks"][2]["type"], "paragraph");
    assert_eq!(layouts[&1].jc, Some("center"));
    assert_eq!(layouts[&3].jc, Some("center"));
    assert_eq!(layouts[&1].after, None);
    assert_eq!(layouts[&3].after, None);
    assert_eq!(layouts[&4].jc, None);
    assert_eq!(layouts[&5].jc, None);
}

#[test]
fn word_grid_positions_and_normalized_alignment_are_reported() {
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:pPr><w:pStyle w:val="Centered"/></w:pPr><w:r><w:t>Heading</w:t></w:r></w:p>
      <w:p><w:pPr><w:jc w:val="start"/><w:bidi/></w:pPr><w:r><w:t>Direction</w:t></w:r></w:p>
      <w:tbl><w:tblGrid><w:gridCol/><w:gridCol/><w:gridCol/><w:gridCol/></w:tblGrid>
        <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>H</w:t></w:r></w:p></w:tc>
          <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr>
        <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:cellDel w:id="1"/></w:tcPr><w:p><w:r><w:t>Deleted private text</w:t></w:r></w:p></w:tc>
          <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p><w:r><w:t>C</w:t></w:r></w:p></w:tc></w:tr>
      </w:tbl>
    </w:body></w:document>"#;
    let styles = br#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:style w:type="paragraph" w:styleId="Centered"><w:pPr><w:jc w:val="center"/><w:spacing w:after="240"/></w:pPr></w:style>
    </w:styles>"#;
    let parts = BTreeMap::from([
        ("word/document.xml".into(), document.to_vec()),
        ("word/styles.xml".into(), styles.to_vec()),
    ]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let draft = parse(&parts, &budget).unwrap();
    let table = &draft.data["blocks"][2];
    assert_eq!(table["columns"], json!(["H", "", "B", ""]));
    assert_eq!(table["rows"], json!([["", "", "C", ""]]));
    assert!(!draft.data.to_string().contains("Deleted private text"));
    assert!(!draft.summary.contains("Deleted private text"));
    assert!(draft.summary.contains("Body paragraph 1 · center"));
    assert!(draft.summary.contains("Body paragraph 2 · right-to-left start"));
    assert!(draft.summary.contains("Table 1 · row 1 · column 1 · horizontal grid span expanded · span 2"));
    assert!(draft.summary.contains("Table 1 · row 2 · column 1 · tracked deleted cell kept blank · span 2"));
    assert!(draft.summary.contains("Table 1 · row 2 · column 3 · vertical merge continuation · span 1"));
}

#[::core::prelude::v1::test]
fn word_run_style_loss_reports_direct_and_inherited_properties() {
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:r><w:rPr><w:color w:val="FF0000"/></w:rPr><w:t>Direct</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="Child"/></w:pPr><w:r><w:rPr><w:rStyle w:val="Emphasis"/></w:rPr><w:t>Inherited</w:t></w:r></w:p>
      <w:p><w:r><w:rPr><w:dstrike/></w:rPr><w:t>Double</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let styles = br#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:style w:type="paragraph" w:styleId="Base"><w:rPr><w:strike/></w:rPr></w:style>
      <w:style w:type="paragraph" w:styleId="Child"><w:basedOn w:val="Base"/></w:style>
      <w:style w:type="character" w:styleId="Emphasis"><w:rPr><w:highlight w:val="yellow"/></w:rPr></w:style>
    </w:styles>"#;
    let parts=BTreeMap::from([("word/document.xml".into(),document.to_vec()),("word/styles.xml".into(),styles.to_vec())]);
    let budget=Deadline {until:Instant::now()+Duration::from_secs(5),current:&||true};
    let draft=parse(&parts,&budget).unwrap();
    assert!(!draft.summary.contains("Word text color may be normalized"));
    assert!(!draft.summary.contains("Word text highlighting or shading may be omitted"));
    assert!(draft.summary.contains("Unsupported Word strikethrough variants may be omitted"));
    assert_eq!(draft.data["blocks"][1]["runs"][0]["strike"], true);
    assert_eq!(draft.data["blocks"][0]["runs"][0]["text"],"Direct");
    assert_eq!(draft.data["blocks"][1]["runs"][0]["text"],"Inherited");
    assert_eq!(draft.data["blocks"][0]["runs"][0]["color"], "#FF0000");
}

#[::core::prelude::v1::test]
fn word_colors_inherit_independently_and_clear() {
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:pStyle w:val="Base"/></w:pPr>
      <w:r><w:t>Inherited</w:t></w:r>
      <w:r><w:rPr><w:color w:val="auto"/><w:highlight w:val="none"/><w:shd w:val="nil"/></w:rPr><w:t>Cleared</w:t></w:r>
      <w:r><w:rPr><w:color w:val="112233"/></w:rPr><w:t>Independent</w:t></w:r>
      <w:r><w:rPr><w:color w:themeColor="accent1" w:val="ABCDEF"/><w:shd w:val="pct20" w:fill="FFFFFF"/></w:rPr><w:t>Unsupported</w:t></w:r>
    </w:p></w:body></w:document>"#;
    let styles = br#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:styleId="Base"><w:rPr><w:color w:val="FF0000"/><w:highlight w:val="yellow"/><w:shd w:val="clear" w:fill="00FF00"/></w:rPr></w:style></w:styles>"#;
    let parts = BTreeMap::from([("word/document.xml".into(), document.to_vec()), ("word/styles.xml".into(), styles.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let draft = parse(&parts, &budget).unwrap();
    let runs = draft.data["blocks"][0]["runs"].as_array().unwrap();
    assert_eq!(runs[0]["color"], "#FF0000");
    assert_eq!(runs[0]["highlight"], "#FFFF00");
    assert_eq!(runs[0]["shading"], "#00FF00");
    for key in ["color", "highlight", "shading"] { assert!(runs[1].get(key).is_none()); }
    assert_eq!(runs[2]["color"], "#112233");
    assert_eq!(runs[2]["highlight"], "#FFFF00");
    assert_eq!(runs[2]["shading"], "#00FF00");
    assert_eq!(runs[3]["color"], "#ABCDEF");
    assert!(runs[3].get("shading").is_none());
    assert_eq!(runs[3]["highlight"], "#FFFF00");
    assert!(draft.summary.contains("Word text color may be normalized"));
    assert!(draft.summary.contains("Word text highlighting or shading may be omitted"));
}

#[::core::prelude::v1::test]
fn word_single_strike_inherits_toggles_and_direct_off() {
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:r><w:rPr><w:strike/></w:rPr><w:t>Direct</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="Base"/></w:pPr><w:r><w:t>Inherited</w:t></w:r>
      <w:r><w:rPr><w:strike w:val="false"/></w:rPr><w:t>Off</w:t></w:r></w:p>
      <w:p><w:pPr><w:pStyle w:val="Child"/></w:pPr><w:r><w:t>Toggled off</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let styles = br#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
      <w:style w:type="paragraph" w:styleId="Base"><w:rPr><w:strike/></w:rPr></w:style>
      <w:style w:type="paragraph" w:styleId="Child"><w:basedOn w:val="Base"/><w:rPr><w:strike/></w:rPr></w:style>
    </w:styles>"#;
    let parts = BTreeMap::from([("word/document.xml".into(), document.to_vec()), ("word/styles.xml".into(), styles.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let draft = parse(&parts, &budget).unwrap();
    assert_eq!(draft.data["blocks"][0]["runs"][0]["strike"], true);
    assert_eq!(draft.data["blocks"][1]["runs"][0]["strike"], true);
    assert!(draft.data["blocks"][1]["runs"][1].get("strike").is_none());
    assert!(draft.data["blocks"][2]["runs"][0].get("strike").is_none());
    assert!(!draft.summary.contains("strikethrough variants"));
}

#[::core::prelude::v1::test]
fn word_unicode_symbol_runs_remain_editable_and_unrecognized_fonts_warn() {
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Price </w:t><w:sym w:font="Arial" w:char="20AC"/><w:t> 4</w:t></w:r></w:p>
      <w:p><w:r><w:sym w:font="symbol" w:char="F041"/><w:sym w:font="Symbol" w:char="F042"/><w:sym w:font="Symbol" w:char="F047"/><w:sym w:font="Symbol" w:char="F070"/><w:sym w:font="Symbol" w:char="F044"/><w:sym w:font="Symbol" w:char="F057"/><w:sym w:font="Symbol" w:char="F061"/><w:sym w:font="Symbol" w:char="F077"/><w:sym w:font="Symbol" w:char="F043"/><w:sym w:font="Symbol" w:char="F063"/><w:sym w:font="Symbol" w:char="F06A"/><w:sym w:font="Wingdings" w:char="F0FE"/><w:sym w:font="Arial" w:char="E000"/></w:r></w:p>
    </w:body></w:document>"#;
    let parts = BTreeMap::from([("word/document.xml".into(), document.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let draft = parse(&parts, &budget).unwrap();
    assert_eq!(draft.data["blocks"][0]["runs"][0]["text"], "Price € 4");
    assert_eq!(draft.data["blocks"][0]["runs"][0]["bold"], true);
    assert_eq!(draft.data["blocks"][1]["runs"][0]["text"], "ΑΒΓπΔΩαωΧχ");
    assert!(draft.summary.contains("font-encoded symbols are omitted"));
}

#[::core::prelude::v1::test]
fn word_wingdings_known_symbols_follow_list_marker_mappings() {
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:rPr><w:b/></w:rPr><w:sym w:font="wingdings" w:char="F0A7"/><w:sym w:font="Wingdings" w:char="F0FC"/><w:sym w:font="Wingdings" w:char="F0D8"/><w:sym w:font="Wingdings" w:char="F0FE"/></w:r></w:p></w:body></w:document>"#;
    let parts = BTreeMap::from([("word/document.xml".into(), document.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let draft = parse(&parts, &budget).unwrap();
    assert_eq!(draft.data["blocks"][0]["runs"][0]["text"], "▪✓➢");
    assert_eq!(draft.data["blocks"][0]["runs"][0]["bold"], true);
    assert!(draft.summary.contains("font-encoded symbols are omitted"));
}

#[::core::prelude::v1::test]
fn word_symbol_text_survives_export_and_reimport() {
    use crate::work_docx::render;
    use musebench_core::work::document_print::source::Saved;
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:rPr><w:b/></w:rPr><w:sym w:font="Symbol" w:char="F043"/><w:sym w:font="Symbol" w:char="F063"/><w:sym w:font="Wingdings" w:char="F0FE"/></w:r></w:p></w:body></w:document>"#;
    let parts = BTreeMap::from([("word/document.xml".into(), document.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(10), current: &|| true };
    let mut draft = parse(&parts, &budget).unwrap();
    assert!(draft.summary.contains("font-encoded symbols are omitted"));
    draft.data["blocks"][0]["id"] = "symbol-paragraph".into();
    let saved = Saved {
        assets: BTreeMap::new(),
        document: json!({"id":"project","title":"Symbols","assets":[],"data":draft.data}),
    };
    let output = render(&saved, &|| true).unwrap();
    let reopened_parts = super::archive::parts(&output, false, &budget).unwrap();
    let reopened = parse(&reopened_parts, &budget).unwrap();
    assert_eq!(reopened.data["blocks"][0]["runs"][0]["text"], "Χχ");
    assert_eq!(reopened.data["blocks"][0]["runs"][0]["bold"], true);
}

#[::core::prelude::v1::test]
fn word_positional_tab_retains_editable_separator_and_warns_about_layout() {
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>Left</w:t><w:ptab w:alignment="right" w:relativeTo="margin" w:leader="dot"/><w:t>Right</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let parts = BTreeMap::from([("word/document.xml".into(), document.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let draft = parse(&parts, &budget).unwrap();
    assert_eq!(draft.data["blocks"][0]["runs"][0]["text"], "Left\tRight");
    assert_eq!(draft.data["blocks"][0]["runs"][0]["bold"], true);
    assert!(draft.summary.contains("positional tabs become ordinary tabs"));
}

#[::core::prelude::v1::test]
fn word_simple_horizontal_grid_span_is_bound_to_parsed_block() {
    use std::time::{Duration,Instant};
    let document=br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:r><w:t>Intro</w:t></w:r></w:p><w:tbl><w:tblGrid><w:gridCol/><w:gridCol/><w:gridCol/></w:tblGrid>
      <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc>
      <w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#;
    let parts=BTreeMap::from([("word/document.xml".into(),document.to_vec())]);
    let budget=Deadline {until:Instant::now()+Duration::from_secs(5),current:&||true};
    let mut layouts=BTreeMap::new();
    let draft=parse_with_tables(&parts,&budget,None,Some(&mut layouts)).unwrap();
    assert_eq!(draft.data["blocks"][1]["type"],"table");
    assert_eq!(layouts[&2].spans,vec![(0,0,2)]);
    assert_eq!(layouts[&2].rows[0],vec!["A","","B"]);
}

#[::core::prelude::v1::test]
fn word_vertical_merge_requires_prior_matching_span_and_empty_continuation() {
    use std::time::{Duration,Instant};
    let xml=br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:tbl><w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid>
      <w:tr><w:tc><w:p><w:r><w:t>H1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>H2</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>C</w:t></w:r></w:p></w:tc></w:tr>
      </w:tbl></w:body></w:document>"#;
    let parts=BTreeMap::from([("word/document.xml".into(),xml.to_vec())]);
    let budget=Deadline {until:Instant::now()+Duration::from_secs(5),current:&||true};
    let mut tables=BTreeMap::new();parse_with_tables(&parts,&budget,None,Some(&mut tables)).unwrap();
    assert_eq!(tables[&1].vertical,vec![(1,0,true),(2,0,false)]);
    let mut altered=String::from_utf8(xml.to_vec()).unwrap();
    altered=altered.replace("<w:vMerge/></w:tcPr><w:p/>","<w:vMerge/></w:tcPr><w:p><w:r><w:t>Keep</w:t></w:r></w:p>");
    let parts=BTreeMap::from([("word/document.xml".into(),altered.into_bytes())]);
    let mut rejected=BTreeMap::new();let draft=parse_with_tables(&parts,&budget,None,Some(&mut rejected)).unwrap();
    assert!(rejected.is_empty());assert_eq!(draft.data["blocks"][0]["rows"][1][0],"Keep");
}

#[::core::prelude::v1::test]
fn word_header_vertical_merge_import_requires_empty_matching_continuation() {
    use std::time::{Duration,Instant};
    let xml=br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>
      <w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid>
      <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>Head</w:t></w:r></w:p></w:tc></w:tr>
      <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr><w:p/></w:tc></w:tr>
      </w:tbl></w:body></w:document>"#;
    let budget=Deadline {until:Instant::now()+Duration::from_secs(5),current:&||true};
    let parts=BTreeMap::from([("word/document.xml".into(),xml.to_vec())]);
    let mut layouts=BTreeMap::new();parse_with_tables(&parts,&budget,None,Some(&mut layouts)).unwrap();
    assert_eq!(layouts[&1].vertical,vec![(0,0,true),(1,0,false)]);
    let altered=String::from_utf8(xml.to_vec()).unwrap().replace("<w:vMerge/></w:tcPr><w:p/>","<w:vMerge/></w:tcPr><w:p><w:r><w:t>Keep</w:t></w:r></w:p>");
    let parts=BTreeMap::from([("word/document.xml".into(),altered.into_bytes())]);
    let mut rejected=BTreeMap::new();let draft=parse_with_tables(&parts,&budget,None,Some(&mut rejected)).unwrap();
    assert!(rejected.is_empty());assert_eq!(draft.data["blocks"][0]["rows"][0][0],"Keep");
}

#[::core::prelude::v1::test]
fn word_empty_unicode_symbol_field_is_literal_and_bounded() {
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:fldSimple w:instr="SYMBOL 8364 \u"/><w:fldSimple w:instr="SYMBOL 65 \u \f Evil"/><w:fldSimple w:instr="INCLUDETEXT https://example.com"/></w:p></w:body></w:document>"#;
    let parts = BTreeMap::from([("word/document.xml".into(), document.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &||true };
    let draft = parse(&parts, &budget).unwrap();
    assert_eq!(draft.data["blocks"][0]["runs"][0]["text"], "€");
    assert!(draft.summary.contains(FIELDS));
    assert!(!draft.data.to_string().contains("example.com"));
}

#[::core::prelude::v1::test]
fn word_empty_unsupported_field_warns_about_loss() {
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:fldSimple w:instr="DATE"/></w:p></w:body></w:document>"#;
    let parts = BTreeMap::from([("word/document.xml".into(), document.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let draft = parse(&parts, &budget).unwrap();
    assert!(draft.summary.contains(FIELDS));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_header_vertical_merge_survives_export_and_reopen() {
    use crate::work_docx::{archive, render};
    use musebench_core::work::{document_print::source::{Media, Saved}, word_layout};
    use sha2::{Digest, Sha256};
    let mut source = archive::Archive::new();
    source.add("[Content_Types].xml", br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).unwrap();
    source.add("word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl><w:tblGrid><w:gridCol/><w:gridCol/></w:tblGrid><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>Head</w:t></w:r></w:p></w:tc></w:tr><w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr><w:p/></w:tc></w:tr></w:tbl></w:body></w:document>"#).unwrap();
    let bytes = source.finish().unwrap();
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let saved = Saved {
        assets: BTreeMap::from([("source".into(), Media { name: "source.docx".into(), media_type: word_layout::MIME.into(), bytes: bytes.clone() })]),
        document: json!({"id":"project","title":"Table","assets":[{"id":"source","origin":"import","mediaType":word_layout::MIME,"hash":digest,"bytes":bytes.len()}],
            "data":{"page":{"width":612,"height":792,"marginTop":36,"marginBottom":36,"marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false},
            "blocks":[{"id":word_layout::table_id("project",&digest,1),"type":"table","columns":["Head",""],"rows":[["",""]]}]}}),
    };
    let output = render(&saved, &|| true).unwrap();
    let mut layouts = BTreeMap::new();
    crate::ordinary_startup_view::retained_word_layout(&output, &|| true, Some(&mut layouts)).unwrap();
    assert_eq!(layouts[&1].rows, vec![vec!["Head", ""], vec!["", ""]]);
    assert_eq!(layouts[&1].spans, vec![(0,0,2),(1,0,2)]);
    assert_eq!(layouts[&1].vertical, vec![(0,0,true),(1,0,false)]);
}

#[::core::prelude::v1::test]
fn word_layered_run_colors_survive_docx_export_and_reimport() {
    use crate::work_docx::render;
    use musebench_core::work::document_print::source::Saved;
    use std::time::{Duration, Instant};

    // Paragraph styles supply three independent colors; direct formatting changes
    // only the foreground on the second run and clears all three on the third.
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:pStyle w:val="Base"/></w:pPr>
      <w:r><w:rPr><w:b/><w:u w:val="single"/></w:rPr><w:t xml:space="preserve">A &amp; &lt;B&gt; </w:t></w:r>
      <w:r><w:rPr><w:color w:val="112233"/><w:i/><w:strike/></w:rPr><w:t>Override</w:t></w:r>
      <w:r><w:rPr><w:color w:val="auto"/><w:highlight w:val="none"/><w:shd w:val="nil"/></w:rPr><w:t>Plain</w:t></w:r>
    </w:p></w:body></w:document>"#;
    let styles = br#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:styleId="Base"><w:rPr><w:color w:val="FF0000"/><w:highlight w:val="yellow"/><w:shd w:val="clear" w:fill="00FF00"/></w:rPr></w:style></w:styles>"#;
    let parts = BTreeMap::from([
        ("word/document.xml".into(), document.to_vec()),
        ("word/styles.xml".into(), styles.to_vec()),
    ]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(10), current: &|| true };
    let mut draft = parse(&parts, &budget).unwrap();
    draft.data["blocks"][0]["id"] = "colors-paragraph".into();
    let saved = Saved {
        assets: BTreeMap::new(),
        document: json!({"id":"project","title":"Colors","assets":[],"data":draft.data}),
    };
    let output = render(&saved, &|| true).unwrap();
    let reopened_parts = super::archive::parts(&output, false, &budget).unwrap();
    let xml = std::str::from_utf8(&reopened_parts["word/document.xml"]).unwrap();
    assert!(xml.contains("A &amp; &lt;B&gt; "));
    let reopened = parse(&reopened_parts, &budget).unwrap();
    let runs = reopened.data["blocks"][0]["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0]["text"], "A & <B> ");
    assert_eq!(runs[0]["color"], "#FF0000");
    assert_eq!(runs[0]["highlight"], "#FFFF00");
    assert_eq!(runs[0]["shading"], "#00FF00");
    assert_eq!(runs[0]["bold"], true);
    assert_eq!(runs[0]["underline"], true);
    assert_eq!(runs[1]["text"], "Override");
    assert_eq!(runs[1]["color"], "#112233");
    assert_eq!(runs[1]["highlight"], "#FFFF00");
    assert_eq!(runs[1]["shading"], "#00FF00");
    assert_eq!(runs[1]["italic"], true);
    assert_eq!(runs[1]["strike"], true);
    assert_eq!(runs[2]["text"], "Plain");
    for key in ["color", "highlight", "shading", "bold", "italic", "underline", "strike"] {
        assert!(runs[2].get(key).is_none(), "unexpected {key}: {}", runs[2]);
    }
}


#[cfg(test)]
#[::core::prelude::v1::test]
fn word_page_fields_reject_nondecimal_and_external_switches() {
    assert_eq!(page_field(" PAGE "), Some(false));
    assert_eq!(page_field(r"NUMPAGES \* Arabic \* MERGEFORMAT"), Some(true));
    for code in [r"PAGE \* ROMAN", r"PAGE \# 000", r"PAGE \*",
        "PAGEFOO", "INCLUDETEXT https://example.com", r"PAGE \* Arabic extra"] {
        assert_eq!(page_field(code), None, "{code}");
    }
    assert_eq!(page_field(&format!("PAGE{}", " ".repeat(4097))), None);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_unsupported_page_switch_keeps_cached_text_without_numbering() {
    use std::time::{Duration, Instant};
    let document = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
      <w:p><w:fldSimple w:instr="PAGE \* ROMAN"><w:r><w:t>IV</w:t></w:r></w:fldSimple></w:p>
      <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>NUMPAGES \* ROMAN</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>IX</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
    </w:body></w:document>"#;
    let parts = BTreeMap::from([("word/document.xml".into(), document.to_vec())]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let draft = parse(&parts, &budget).unwrap();
    assert_eq!(draft.data["blocks"][0]["runs"][0]["text"], "IV");
    assert_eq!(draft.data["blocks"][1]["runs"][0]["text"], "IX");
    assert_eq!(draft.data["page"]["pageNumbers"], false);
    assert!(draft.summary.contains(FIELDS));
}


#[cfg(test)]
#[::core::prelude::v1::test]
fn word_chart_roundtrip_preserves_stacks_and_multiple_series() {
    use crate::work_docx::render;
    use musebench_core::work::document_print::source::Saved;
    use std::time::{Duration, Instant};
    let budget = Deadline { until: Instant::now() + Duration::from_secs(10), current: &|| true };
    for (kind, stacked) in [("horizontalBar", true), ("bar", true), ("line", false), ("bar", false)] {
        let mut chart = json!({"type":kind,"title":"Net results","seriesName":"Sales","color":"#128AC4",
            "labels":["North","South"],"values":[-2.0,7.0],
            "additionalSeries":[{"seriesName":"Taxes & fees","color":"#D97706","values":[3.5,-8.0]}]});
        if stacked { chart["grouping"] = "stacked".into(); }
        let data = json!({"page":{"width":612,"height":792,"marginTop":36,"marginBottom":36,
            "marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false},
            "blocks":[{"id":"plot","type":"chart","chart":chart}]});
        let saved = Saved { assets: BTreeMap::new(),
            document: json!({"id":"project","title":"Chart","assets":[],"data":data}) };
        let bytes = render(&saved, &|| true).unwrap();
        let parts = super::archive::parts(&bytes, false, &budget).unwrap();
        let reopened = parse(&parts, &budget).unwrap();
        assert_eq!(reopened.data["blocks"][0]["chart"], chart);
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_chart_series_metadata_and_literal_color_survive_docx_roundtrip() {
    use crate::work_docx::render;
    use musebench_core::work::document_print::source::Saved;
    use std::time::{Duration, Instant};
    let budget = Deadline { until: Instant::now() + Duration::from_secs(10), current: &|| true };
    for kind in ["bar", "line"] {
        let data = json!({
            "page":{"width":612,"height":792,"marginTop":36,"marginBottom":36,
                "marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false},
            "blocks":[{"id":"chart","type":"chart","chart":{"type":kind,"title":"Revenue",
                "seriesName":"Net & gross","color":"#128AC4","labels":["A","B"],"values":[-2,7]}}]
        });
        let saved = Saved {
            assets: BTreeMap::new(),
            document: json!({"id":"project","title":"Chart","assets":[],"data":data}),
        };
        let bytes = render(&saved, &|| true).unwrap();
        let mut parts = super::archive::parts(&bytes, false, &budget).unwrap();
        // Even an untrusted formula is never evaluated or followed.
        let chart = parts.get_mut("word/charts/chart1.xml").unwrap();
        let xml = String::from_utf8(chart.clone()).unwrap();
        assert!(xml.contains("Net &amp; gross"));
        assert!(xml.contains("128AC4"));
        *chart = xml.replace("Data!$B$2:$B$3", "https://invalid.example/private").into_bytes();
        let imported = parse(&parts, &budget).unwrap();
        let chart = imported.data["blocks"][0]["chart"].clone();
        assert_eq!(chart["seriesName"], "Net & gross");
        assert_eq!(chart["color"], "#128AC4");
        assert_eq!(chart["values"], json!([-2.0, 7.0]));
        let mut again = saved;
        again.document["data"] = imported.data;
        again.document["data"]["blocks"][0]["id"] = "chart".into();
        let bytes = render(&again, &|| true).unwrap();
        let parts = super::archive::parts(&bytes, false, &budget).unwrap();
        let reopened = parse(&parts, &budget).unwrap();
        assert_eq!(reopened.data["blocks"][0]["chart"], chart);
    }
}

#[::core::prelude::v1::test]
fn word_running_rich_parts_round_trip_and_edited_part_falls_back() {
    use crate::work_docx::{archive, render};
    use musebench_core::work::{document_print::source::{Media, Saved}, word_layout};
    use sha2::{Digest, Sha256};
    use std::time::{Duration, Instant};

    let mut source = archive::Archive::new();
    source.add("[Content_Types].xml", br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#).unwrap();
    source.add("word/document.xml", br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="h"/><w:footerReference w:type="default" r:id="f"/></w:sectPr></w:body></w:document>"#).unwrap();
    source.add("word/_rels/document.xml.rels", br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="h" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="f" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#).unwrap();
    source.add("word/header1.xml", br#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:rPr><w:b/><w:color w:val="123456"/></w:rPr><w:t>Title &amp; </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>subtitle</w:t></w:r></w:p><w:p><w:r><w:t>Second</w:t></w:r></w:p></w:hdr>"#).unwrap();
    source.add("word/footer1.xml", br#"<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>Footer</w:t></w:r></w:p></w:ftr>"#).unwrap();
    let bytes = source.finish().unwrap();
    let budget = Deadline { until: Instant::now() + Duration::from_secs(10), current: &|| true };
    let parts = super::archive::parts(&bytes, false, &budget).unwrap();
    let mut draft = parse(&parts, &budget).unwrap();
    draft.data["blocks"][0]["id"] = "body-paragraph".into();
    assert_eq!(draft.data["page"]["header"], "Title & subtitle\nSecond");
    assert_eq!(draft.data["page"]["footer"], "Footer");
    let digest = format!("{:x}", Sha256::digest(&bytes));
    let mut saved = Saved {
        assets: BTreeMap::from([("source".into(), Media { name: "source.docx".into(), media_type: word_layout::MIME.into(), bytes: bytes.clone() })]),
        document: json!({"id":"project","title":"Running text","assets":[{"id":"source","origin":"import","mediaType":word_layout::MIME,"hash":digest,"bytes":bytes.len()}],"data":draft.data}),
    };
    let output = render(&saved, &|| true).unwrap();
    let reopened = super::archive::parts(&output, false, &budget).unwrap();
    let header = std::str::from_utf8(&reopened["word/header1.xml"]).unwrap();
    let footer = std::str::from_utf8(&reopened["word/footer1.xml"]).unwrap();
    assert!(header.contains("<w:b/>") && header.contains("123456") && header.contains("<w:i/>"));
    assert!(footer.contains("<w:u "));
    assert_eq!(parse(&reopened, &budget).unwrap().data["page"]["header"], "Title & subtitle\nSecond");
    saved.document["data"]["page"]["header"] = "Edited title".into();
    let output = render(&saved, &|| true).unwrap();
    let reopened = super::archive::parts(&output, false, &budget).unwrap();
    let header = std::str::from_utf8(&reopened["word/header1.xml"]).unwrap();
    assert!(header.contains("Edited title"));
    assert!(!header.contains("123456") && !header.contains("<w:b/>"));
    assert!(std::str::from_utf8(&reopened["word/footer1.xml"]).unwrap().contains("<w:u "));
    assert_eq!(parse(&reopened, &budget).unwrap().data["page"]["footer"], "Footer");
}

#[::core::prelude::v1::test]
fn word_running_field_reports_plain_text_fallback() {
    use std::time::{Duration, Instant};
    let parts = BTreeMap::from([
        ("word/document.xml".into(), br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr><w:footerReference w:type="default" r:id="f"/></w:sectPr></w:body></w:document>"#.to_vec()),
        ("word/_rels/document.xml.rels".into(), br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="f" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#.to_vec()),
        ("word/footer1.xml".into(), br#"<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>Page </w:t></w:r><w:fldSimple w:instr="PAGE"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p></w:ftr>"#.to_vec()),
    ]);
    let budget = Deadline { until: Instant::now() + Duration::from_secs(10), current: &|| true };
    let mut retained = crate::work_docx::MarginRuns::new();
    let draft = parse_with_parts(&parts, &budget, None, None, Some(&mut retained)).unwrap();
    assert_eq!(draft.data["page"]["pageNumbers"], true);
    assert!(draft.summary.contains("Header/footer formatting could not be retained"));
    assert!(!retained.contains_key("footer"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_document_language_round_trips_and_mixed_defaults_remain_undetermined() {
    use super::archive;
    use crate::work_docx::{is_work_styles, render, styles_for_language};
    use musebench_core::work::document_print::source::Saved;
    use std::time::{Duration, Instant};
    let deadline = Deadline { until: Instant::now() + Duration::from_secs(5), current: &|| true };
    let data = json!({
        "page":{"width":612,"height":792,"marginTop":36,"marginBottom":36,
            "marginLeft":36,"marginRight":36,"header":"","footer":"","pageNumbers":false,"language":"fr-CA"},
        "blocks":[{"id":"p","type":"paragraph","runs":[{"text":"Bonjour"}]}]
    });
    let saved = Saved { assets: BTreeMap::new(),
        document: json!({"id":"project","title":"Language","assets":[],"data":data}) };
    let bytes = render(&saved, &|| true).unwrap();
    let mut parts = archive::parts(&bytes, false, &deadline).unwrap();
    let styles = parts.get("word/styles.xml").unwrap();
    assert!(is_work_styles(styles));
    assert_eq!(styles.as_slice(), styles_for_language(Some("fr-CA")).as_bytes());
    let imported = parse(&parts, &deadline).unwrap();
    assert_eq!(imported.data["page"]["language"], "fr-CA");
    let mut again = saved;
    again.document["data"] = imported.data;
    let bytes = render(&again, &|| true).unwrap();
    let reopened = archive::parts(&bytes, false, &deadline).unwrap();
    assert_eq!(parse(&reopened, &deadline).unwrap().data["page"]["language"], "fr-CA");
    let document = parts.get_mut("word/document.xml").unwrap();
    let text = String::from_utf8(document.clone()).unwrap();
    *document = text.replacen("<w:rPr>", r#"<w:rPr><w:lang w:val="de-DE"/>"#, 1).into_bytes();
    let mixed = parse(&parts, &deadline).unwrap();
    assert!(mixed.data["page"].get("language").is_none());
    assert!(mixed.summary.contains("undetermined or mixed"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn word_language_style_recognition_rejects_other_changes() {
    use crate::work_docx::{is_work_styles, styles_for_language};
    let styles = styles_for_language(Some("zh-Hans"));
    assert!(is_work_styles(styles.as_bytes()));
    assert!(!is_work_styles(styles.replacen("Arial", "Other", 1).as_bytes()));
    assert!(!is_work_styles(styles.replacen("zh-Hans", "bad-tag", 1).as_bytes()));
    assert!(is_work_styles(styles_for_language(None).as_bytes()));
}


#[cfg(test)]
#[::core::prelude::v1::test]
fn word_chart_theme_colors_require_unique_local_untransformed_rgb() {
    let rel = |target: &str, mode: &str| format!(
        r#"<Relationships xmlns="{PKG}"><Relationship Id="theme" Type="{REL}/theme" Target="{target}" {mode}/></Relationships>"#
    );
    let theme = r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
      <a:themeElements><a:clrScheme><a:accent1><a:srgbClr val="12ab34"/></a:accent1>
      <a:accent2><a:srgbClr val="654321"><a:tint val="50000"/></a:srgbClr></a:accent2>
      <a:accent3><a:sysClr val="window" lastClr="ffffff"/></a:accent3></a:clrScheme></a:themeElements></a:theme>"#;
    let chart = r#"<chartSpace xmlns="http://schemas.openxmlformats.org/drawingml/2006/chart"
      xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><chart><plotArea><barChart><ser>
      <spPr><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></spPr>
      <cat><strLit><ptCount val="1"/><pt idx="0"><v>A</v></pt></strLit></cat>
      <val><numLit><ptCount val="1"/><pt idx="0"><v>4</v></pt></numLit></val>
      </ser></barChart></plotArea></chart></chartSpace>"#;
    let mut parts = Parts::from([
        ("word/_rels/document.xml.rels".into(), rel("theme/theme1.xml", "").into_bytes()),
        ("word/theme/theme1.xml".into(), theme.as_bytes().to_vec()),
        ("word/charts/chart1.xml".into(), chart.as_bytes().to_vec()),
    ]);
    let links = relationships(&parts, &mut Notes::new()).unwrap();
    let palette = charts::local_theme(&parts, &links);
    assert_eq!(palette.get("accent1").map(String::as_str), Some("#12AB34"));
    assert!(!palette.contains_key("accent2"));
    assert!(!palette.contains_key("accent3"));
    let read = |parts: &Parts, palette: &charts::Palette|
        charts::read(parts, "word/charts/chart1.xml", palette).unwrap().unwrap();
    assert_eq!(read(&parts, &palette)["chart"]["color"], "#12AB34");
    let transformed = chart.replace(r#"<a:schemeClr val="accent1"/>"#,
        r#"<a:schemeClr val="accent1"><a:tint val="50000"/></a:schemeClr>"#);
    parts.insert("word/charts/chart1.xml".into(), transformed.into_bytes());
    assert!(read(&parts, &palette)["chart"].get("color").is_none());
    let overridden = chart.replace("</chartSpace>", "<clrMapOvr/><clrMapOvr/></chartSpace>");
    parts.insert("word/charts/chart1.xml".into(), overridden.into_bytes());
    assert!(read(&parts, &palette)["chart"].get("color").is_none());
    parts.insert("word/charts/chart1.xml".into(), chart.as_bytes().to_vec());
    parts.insert("word/_rels/document.xml.rels".into(),
        rel("https://invalid.example/theme1.xml", r#"TargetMode="External""#).into_bytes());
    let links = relationships(&parts, &mut Notes::new()).unwrap();
    let palette = charts::local_theme(&parts, &links);
    assert!(palette.is_empty());
    assert!(read(&parts, &palette)["chart"].get("color").is_none());
}
