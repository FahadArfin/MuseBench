//! Convert a reviewed workbook into existing v2 document blocks. Worksheet
//! coordinates stay absolute so A1 references still address the same cells.
use musebench_core::work::{
    blocks,
    creative_edit::controls::document::fields::table::{Cell, Selection, workbook},
    json::check_json_budget,
};
use roxmltree::{Document, Node, ParsingOptions};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, BTreeSet}, time::{Duration, Instant}};

#[path = "work_xlsx_values.rs"]
mod values;
#[path = "work_xlsx_dates.rs"]
mod dates;
#[path = "work_xlsx_groups.rs"]
mod groups;
#[path = "ordinary_viewer_archive.rs"]
#[allow(dead_code)]
mod archive;

#[cfg(test)]
#[path = "work_xlsx_export_tests.rs"]
mod export_tests;

type Parts = BTreeMap<String, Vec<u8>>;
type Result<T> = std::result::Result<T, &'static str>;
const INVALID: &str = "This Excel workbook contains unsupported or damaged worksheet data.";
const LIMIT: &str = "The workbook exceeds Work’s import limits.";
const NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const STRICT: &str = "http://purl.oclc.org/ooxml/spreadsheetml/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const STRICT_REL: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const GRID: &str = "Work accepts up to 64 visible sheets, 100,000 cells in total, and populated addresses through AD2001 per sheet. Reduce the workbook and try again.";
const TEXT_LIMIT: &str = "Work accepts up to 10,000 characters per cell and 6 MiB of cell text per workbook.";
const PAGE_LIMIT: &str = "The workbook exceeds Work’s page or text limits. Shorten long cells or split the workbook.";
const INVALID_CELL: &str = "This workbook contains an unsupported or inconsistent cell address or value.";

struct Deadline<'a> {
    until: Instant,
    current: &'a dyn Fn() -> bool,
}
impl Deadline<'_> {
    fn check(&self) -> Result<()> {
        if Instant::now() >= self.until || !(self.current)() {
            return Err("Reading the Excel workbook was cancelled or timed out.");
        }
        Ok(())
    }
}

fn xml<'a>(parts: &'a Parts, path: &str) -> Result<Document<'a>> {
    let text = std::str::from_utf8(parts.get(path).ok_or(INVALID)?).map_err(|_| INVALID)?;
    let doc = Document::parse_with_options(text, ParsingOptions {
        allow_dtd: false, nodes_limit: 500_000, ..Default::default()
    }).map_err(|_| INVALID)?;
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

pub(crate) struct Workbook {
    pub(crate) data: Value,
    pub(crate) summary: String,
    pub(super) sheets: Vec<Sheet>,
    pub(super) date1904: bool,
}

#[derive(Default)]
pub(super) struct Sheet {
    pub export_name: Option<String>,
    pub width: usize,
    pub height: usize,
    pub merges: Vec<Selection>,
    pub dates: BTreeMap<(usize, usize), Date>,
    pub numbers: BTreeMap<(usize, usize), Number>,
    has_formulas: bool,
    pub kinds: BTreeMap<(usize, usize), CellKind>,
    formula_cells: BTreeSet<(usize, usize)>,
    omitted_input: bool,
}

// Reconstructed from the verified workbook during export. The editable
// document still contains only strings and never supplies its own types.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CellKind {
    Text,
    Number,
    Boolean,
    Error,
    Formula,
}

pub(super) struct Date {
    pub text: String,
    pub serial: Option<String>,
    pub style: usize,
}

pub(super) struct Number {
    pub format: super::numbers::Format,
    // Only needed when the editable representation differs from the literal.
    pub original: Option<String>,
}

pub(super) fn retained(bytes: &[u8], current: &impl Fn() -> bool) -> Result<Workbook> {
    if bytes.len() > workbook::MAX_BYTES || !bytes.starts_with(b"PK\x03\x04") {
        return Err(INVALID);
    }
    let until = Instant::now() + Duration::from_secs(25);
    let budget = Deadline { until, current };
    budget.check()?;
    let parts = archive::workbook(bytes, &budget)?;
    const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    let types = xml(&parts, "[Content_Types].xml")?;
    let root = types.root_element();
    let mut entries = root.children().filter(|n| n.has_tag_name((TYPES, "Override"))
        && n.attribute("PartName") == Some("/xl/workbook.xml"));
    if !root.has_tag_name((TYPES, "Types")) || entries.next().and_then(|n| n.attribute("ContentType"))
        != Some("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml")
        || entries.next().is_some()
    {
        return Err(INVALID);
    }
    read(&parts, until, current)
}

fn element(node: Node<'_, '_>, tag: &str) -> bool {
    node.has_tag_name((NS, tag)) || node.has_tag_name((STRICT, tag))
}
fn child<'a, 'i>(node: Node<'a, 'i>, tag: &str) -> Result<Option<Node<'a, 'i>>> {
    let mut nodes = node.children().filter(|n| element(*n, tag));
    let first = nodes.next();
    if nodes.next().is_some() { return Err(INVALID); }
    Ok(first)
}
fn flag(value: Option<&str>, fallback: bool) -> Result<bool> {
    match value {
        None => Ok(fallback),
        Some("1" | "true") => Ok(true),
        Some("0" | "false") => Ok(false),
        _ => Err(INVALID),
    }
}

#[derive(Default)]
struct Index {
    sheets: BTreeMap<String, String>,
    chart_sheets: BTreeSet<String>,
    shared: bool,
    styles: bool,
}

// Only index the ordinary in-package workbook, worksheet and string parts.
// A relationship target never becomes a filesystem path or a network request.
fn relationships(parts: &Parts, budget: &Deadline) -> Result<Index> {
    let mut book = false;
    let mut index = Index::default();
    for path in ["_rels/.rels", "xl/_rels/workbook.xml.rels"] {
        let root_rels = path == "_rels/.rels";
        let doc = xml(parts, path)?;
        let root = doc.root_element();
        if !root.has_tag_name((PACKAGE, "Relationships")) { return Err(INVALID); }
        let mut seen = BTreeSet::new();
        for node in root.children().filter(|n| n.has_tag_name((PACKAGE, "Relationship"))) {
            budget.check()?;
            let id = node.attribute("Id").filter(|s| !s.is_empty() && s.len() <= 256).ok_or(INVALID)?;
            if seen.len() >= 10_000 || !seen.insert(id) { return Err(INVALID); }
            if node.attribute("TargetMode").unwrap_or("Internal") != "Internal" { continue; }
            let kind = node.attribute("Type").ok_or(INVALID)?;
            let Some(part) = kind.strip_prefix(REL).or_else(|| kind.strip_prefix(STRICT_REL)) else {
                continue;
            };
            let target = node.attribute("Target").ok_or(INVALID)?;
            if root_rels {
                if part == "/officeDocument" {
                    if book || !matches!(target, "xl/workbook.xml" | "/xl/workbook.xml") {
                        return Err(INVALID);
                    }
                    book = true;
                }
                continue;
            }
            let relative = target.strip_prefix("/xl/").unwrap_or(target);
            match part {
                "/worksheet" => {
                    let leaf = relative.strip_prefix("worksheets/").ok_or(INVALID)?;
                    if leaf.len() > 240 || !leaf.ends_with(".xml") || leaf.starts_with('.')
                        || leaf.contains(['/', '\\', ':', '?', '#', '%'])
                    {
                        return Err(INVALID);
                    }
                    index.sheets.insert(id.to_owned(), format!("xl/{relative}"));
                }
                "/chartsheet" => { index.chart_sheets.insert(id.to_owned()); }
                "/sharedStrings" if !index.shared && relative == "sharedStrings.xml" => {
                    index.shared = true;
                }
                "/sharedStrings" => return Err(INVALID),
                "/styles" if !index.styles && relative == "styles.xml" => { index.styles = true; }
                "/styles" => return Err(INVALID),
                _ => {}
            }
        }
    }
    if !book { return Err(INVALID); }
    Ok(index)
}

#[derive(Default)]
struct Report {
    sheets: usize,
    preview: Vec<String>,
    hidden: usize,
    charts: usize,
    skipped_cells: usize,
    cells: usize,
    text_bytes: usize,
    formulas: usize,
    escaped_formulas: usize,
    followers: usize,
    text_followers: usize,
    qualified_followers: usize,
    local_only: bool,
    compact: bool,
    cached: usize,
    missing: usize,
    widest: usize,
    merged: usize,
    restorable: usize,
    dates: usize,
    iso_dates: usize,
    raw_dates: usize,
    formatted: usize,
    number_styles: usize,
    leap: bool,
    date1904: bool,
}
impl Report {
    fn summary(&self) -> String {
        let mut summary = format!(
            "{} editable tables · {} cells · {} hidden sheets skipped · {} chart sheets skipped\nRow 1 becomes the column headings. Hidden rows and columns leave blanks ({} stored cells omitted).",
            self.sheets, self.cells, self.hidden, self.charts, self.skipped_cells,
        );
        for line in &self.preview {
            summary.push('\n');
            summary.push_str(line);
        }
        if self.sheets > self.preview.len() {
            summary.push_str(&format!("\n… and {} more worksheets.", self.sheets - self.preview.len()));
        }
        summary.push_str(&format!(
            "\n{} formulas kept as text, including {} translated shared formulas. No calculations run on import. {} missing expressions use cached values and {} show #N/A.",
            self.formulas, self.followers, self.cached, self.missing,
        ));
        if self.escaped_formulas > 0 {
            summary.push_str(&format!("\n{} formulas were prefixed with an apostrophe and kept as literal text because their sheet may depend on omitted workbook data. This includes indirect dependencies; calculation and formula export are disabled for these imported expressions.", self.escaped_formulas));
        }
        if self.text_followers > 0 {
            let count = self.text_followers;
            let copies = if count == 1 { "copy uses" } else { "copies use" };
            summary.push_str(&format!(
                "\n{count} shared {copies} additional Excel syntax. These formulas remain editable. Unsupported syntax exports as text.",
            ));
            if self.qualified_followers > 0 {
                let count = self.qualified_followers;
                let noun = if count == 1 { "copy retains" } else { "copies retain" };
                summary.push_str(&format!(
                    "\n{count} shared {noun} worksheet names. Calculate formulas supports numeric references to visible Work tables in this workbook. External links stay inactive.",
                ));
            }
        }
        if self.local_only {
            summary.push_str("\nExpanding references to other worksheets exceeded Work’s size limits. Those shared copies use cached values or #N/A.");
        } else if self.compact {
            summary.push_str("\nExpanding additional shared formulas exceeded Work’s size limits. Those cells use cached values or #N/A. The original workbook retains the formulas.");
        }
        if self.dates + self.raw_dates > 0 {
            summary.push_str(&format!(
                "\n{} dates or times shown as ISO text using Excel’s {} calendar, rounded to milliseconds. {} ambiguous or elapsed values keep their serial numbers.",
                self.dates, if self.date1904 { 1904 } else { 1900 }, self.raw_dates,
            ));
        }
        if self.leap { summary.push_str(" Excel’s fictitious 1900-02-29 is shown as written."); }
        if self.iso_dates != 0 {
            summary.push_str(&format!("\n{} explicit ISO dates keep their original text.", self.iso_dates));
        }
        if self.number_styles != 0 {
            summary.push_str(&format!(
                "\n{} cells use supported number formats. Work shows formatted text for {} values and keeps raw numbers on sheets with formulas or where formatting would round a value. Excel export restores formats for unchanged numbers and eligible exported formulas.",
                self.number_styles, self.formatted,
            ));
        }
        if self.merged > 0 {
            summary.push_str(&format!(
                "\n{} merged ranges become separate cells. Values keep their positions. {} ranges are eligible for restoration on Excel export.",
                self.merged, self.restorable,
            ));
        }
        summary.push_str("\nWork edits cells as text. Excel export can restore unchanged text, numbers, booleans, standard errors, dates and safe merges from the verified original when the table dimensions still match. Copied or resized tables lose that mapping.");
        summary.push_str("\nStandard Excel export keeps formulas as text. The existing formula export admits unchanged formulas in their original cells. A separate edited same-sheet formula export can admit bounded numeric edits, including numeric ranges and leading-decimal literals, on an exactly mapped original sheet; unsupported expressions and worksheet-qualified references remain text in that mode.");
        summary.push_str("\nOther number formats, styling, pictures, charts, filters and hyperlinks stay in the original workbook.");
        summary
    }
}

fn positive(raw: &str, max: usize) -> Result<usize> {
    if !raw.bytes().all(|b| b.is_ascii_digit()) { return Err(INVALID_CELL); }
    raw.parse::<usize>().ok().filter(|n| (1..=max).contains(n)).ok_or(INVALID_CELL)
}

fn column(address: &str, row: usize) -> Result<usize> {
    let n = address.bytes().take_while(u8::is_ascii_alphabetic).count();
    if !(1..=3).contains(&n) || positive(&address[n..], 1_048_576)? != row {
        return Err(INVALID_CELL);
    }
    let col = address[..n].bytes().fold(0usize, |acc, b| {
        acc * 26 + usize::from(b.to_ascii_uppercase() - b'A') + 1
    });
    if col > 16_384 { return Err(INVALID_CELL); }
    Ok(col)
}

fn worksheet(
    parts: &Parts, path: &str, strings: &[String], styles: &dates::Styles, report: &mut Report,
    budget: &Deadline, tabs: Option<&groups::TabNames>,
) -> Result<(Value, Sheet)> {
    let doc = xml(parts, path)?;
    let root = doc.root_element();
    if !element(root, "worksheet") { return Err(INVALID); }
    let mut sheet = Sheet::default();
    let hidden_default = flag(
        child(root, "sheetFormatPr")?.and_then(|n| n.attribute("zeroHeight")), false,
    )?;
    // Difference array avoids expanding every declared column interval.
    let mut boundaries = vec![0i32; 16_386];
    let mut column_styles = [None; 30];
    for group in root.children().filter(|n| element(*n, "cols")) {
        for node in group.children().filter(|n| element(*n, "col")) {
            let hidden = flag(node.attribute("hidden"), false)?;
            if !hidden && node.attribute("style").is_none() { continue; }
            let first = positive(node.attribute("min").ok_or(INVALID)?, 16_384)?;
            let last = positive(node.attribute("max").ok_or(INVALID)?, 16_384)?;
            if first > last { return Err(INVALID); }
            if hidden {
                boundaries[first] += 1;
                boundaries[last + 1] -= 1;
            } else if first <= 30 {
                column_styles[first - 1..last.min(30)].fill(node.attribute("style"));
            }
        }
    }
    let mut hidden_columns = 0;
    for boundary in &mut boundaries {
        hidden_columns += *boundary;
        *boundary = hidden_columns;
    }
    let mut hidden_rows = vec![hidden_default; 2001];
    let mut shared = groups::Shared::default();
    let mut visible = Vec::new();
    let mut width = 1;
    let mut height = 1;
    let mut row = 0usize;
    let data = child(root, "sheetData")?.ok_or(INVALID)?;
    for r in data.children().filter(|n| element(*n, "row")) {
        budget.check()?;
        let next = match r.attribute("r") {
            Some(id) => positive(id, 1_048_576)?,
            None => row + 1,
        };
        if next <= row || next > 1_048_576 { return Err(INVALID_CELL); }
        row = next;
        let hidden = flag(r.attribute("hidden"), hidden_default && r.attribute("ht").is_none())?;
        if row <= 2001 { hidden_rows[row - 1] = hidden; }
        let row_style = if flag(r.attribute("customFormat"), false)? { r.attribute("s") } else { None };
        let mut col = 0usize;
        for c in r.children().filter(|n| element(*n, "c")) {
            let next = match c.attribute("r") {
                Some(id) => column(id, row)?,
                None => col + 1,
            };
            if next <= col || next > 16_384 { return Err(INVALID_CELL); }
            col = next;
            if hidden || boundaries[col] > 0 {
                report.skipped_cells += 1;
                if c.children().any(|v| element(v, "f") || element(v, "v") || element(v, "is")) {
                    sheet.omitted_input = true;
                }
                continue;
            }
            // Ignore cells carrying only a style, even beyond the used area.
            if !c.children().any(|v| element(v, "f") || element(v, "v") || element(v, "is")) {
                continue;
            }
            if col > 30 || row > 2001 { return Err(GRID); }
            height = height.max(row);
            width = width.max(col);
            if report.cells + width * height > 100_000 { return Err(GRID); }
            let at = Cell { row: row - 1, column: col - 1 };
            // Determine this before converting any values, including inputs
            // that precede a formula near the end of the worksheet.
            sheet.has_formulas |= c.children().any(|v| element(v, "f"));
            shared.add(c, at, tabs)?;
            let style = styles.format(c, row_style.or(column_styles[at.column]))?;
            visible.push((at, c, style));
        }
    }
    let mut cells = Vec::with_capacity(visible.len());
    for (at, c, style) in visible {
        budget.check()?;
        let text = values::cell(c, at, strings, style, &shared, &mut sheet, report)?;
        report.text_bytes += text.len();
        if report.text_bytes > 6 * 1024 * 1024 || text.encode_utf16().count() > 10_000 {
            return Err(TEXT_LIMIT);
        }
        cells.push((at.row, at.column, text));
    }
    let visibility = groups::Visibility { rows: &hidden_rows, columns: &boundaries };
    sheet.merges = groups::merges(root, visibility, &cells, &mut width, &mut height, report, budget)?;
    sheet.width = width;
    sheet.height = height;
    report.widest = report.widest.max(width);
    report.cells += width * height;
    if report.cells > 100_000 { return Err(GRID); }
    let mut matrix = vec![vec![String::new(); width]; height];
    for (row, col, text) in cells { matrix[row][col] = text; }
    let mut rows = matrix.into_iter();
    let columns = rows.next().ok_or(INVALID)?;
    Ok((json!({
        "type":"table", "id":format!("xlsx-table-{}", report.sheets),
        "columns":columns, "rows":rows.collect::<Vec<_>>(),
    }), sheet))
}

// Keep imported formulas inert on sheets with omitted inputs. If any sheet
// is uncertain, also quarantine sheets containing worksheet-qualified
// formulas: these may depend on it directly or through other sheets. This
// conservative rule avoids exposing hidden values or guessing dependencies.
fn escape_uncertain_formulas(blocks: &mut [Value], sheets: &mut [Sheet], report: &mut Report) -> Result<()> {
    let indices: Vec<usize> = blocks.iter().enumerate().filter_map(|(i, b)| (b["type"] == "table").then_some(i)).collect();
    if indices.len() != sheets.len() { return Err(INVALID); }
    let uncertain = report.hidden > 0 || sheets.iter().any(|s| s.omitted_input);
    if !uncertain { return Ok(()); }
    for (sheet, index) in sheets.iter_mut().zip(indices) {
        let table = &mut blocks[index];
        let cell = |table: &Value, row: usize, column: usize| -> Option<String> {
            let value = if row == 0 { table["columns"].get(column)? }
                else { table["rows"].get(row - 1)?.get(column)? };
            Some(value.as_str()?.to_owned())
        };
        let qualified = sheet.formula_cells.iter().any(|&(row, column)|
            cell(table, row, column).is_some_and(|s| s.contains('!')));
        if !sheet.omitted_input && !qualified { continue; }
        for &(row, column) in &sheet.formula_cells {
            let value = if row == 0 { table["columns"].get_mut(column) }
                else { table["rows"].get_mut(row - 1).and_then(|r| r.get_mut(column)) }
                .ok_or(INVALID)?;
            let source = value.as_str().filter(|s| s.starts_with('=')).ok_or(INVALID)?;
            if source.encode_utf16().count() >= 10_000 { return Err(TEXT_LIMIT); }
            let escaped = format!("'{source}");
            report.text_bytes = report.text_bytes.checked_add(1).ok_or(TEXT_LIMIT)?;
            if report.text_bytes > 6 * 1024 * 1024 { return Err(TEXT_LIMIT); }
            *value = escaped.into();
            sheet.kinds.insert((row, column), CellKind::Text);
            report.escaped_formulas += 1;
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn omitted_inputs_escape_dependent_sheets_but_preserve_independent_formulas() {
    let mut blocks = vec![
        json!({"type":"table","columns":["a","b"],"rows":[["=B2*2","=A2+1"]]}),
        json!({"type":"table","columns":["a","b"],"rows":[["=First!A2","=A2+1"]]}),
        json!({"type":"table","columns":["a"],"rows":[["=1+2"]]}),
    ];
    let mut sheets = vec![Sheet::default(), Sheet::default(), Sheet::default()];
    sheets[0].omitted_input = true;
    sheets[0].formula_cells.extend([(1, 0), (1, 1)]);
    sheets[1].formula_cells.extend([(1, 0), (1, 1)]);
    sheets[2].formula_cells.insert((1, 0));
    let mut report = Report::default();
    escape_uncertain_formulas(&mut blocks, &mut sheets, &mut report).unwrap();
    assert_eq!(blocks[0]["rows"][0][0], "'=B2*2");
    assert_eq!(blocks[0]["rows"][0][1], "'=A2+1");
    assert_eq!(blocks[1]["rows"][0][0], "'=First!A2");
    assert_eq!(blocks[1]["rows"][0][1], "'=A2+1");
    assert_eq!(blocks[2]["rows"][0][0], "=1+2");
    assert!(sheets[0].kinds.get(&(1, 0)) == Some(&CellKind::Text));
    assert_eq!(report.escaped_formulas, 4);
    assert!(report.summary().contains("kept as literal text"));
}

pub(crate) fn read(parts: &Parts, until: Instant, current: &dyn Fn() -> bool) -> Result<Workbook> {
    let budget = &Deadline { until, current };
    let mut report = Report::default();
    let exceeds_limits = |problem: &str| [TEXT_LIMIT, LIMIT, PAGE_LIMIT].contains(&problem);
    // Try the prior local-only projection first if the new qualified copies
    // made the document too large. Avoid losing unrelated local expressions.
    let result = match project(parts, budget, &mut report) {
        Err(problem) if report.qualified_followers > 0 && exceeds_limits(problem) => {
            report = Report { local_only: true, ..Report::default() };
            project(parts, budget, &mut report)
        }
        result => result,
    };
    match result {
        // A short cached result can expand to a long expression on every row.
        // Keep previously importable files usable, including when rebuilding
        // a retained source for export. All passes share a single deadline.
        Err(problem) if report.text_followers > 0 && exceeds_limits(problem) => {
            let mut compact = Report { compact: true, ..Report::default() };
            project(parts, budget, &mut compact)
        }
        result => result,
    }
}

fn project(parts: &Parts, budget: &Deadline, report: &mut Report) -> Result<Workbook> {
    budget.check()?;
    let index = relationships(parts, budget)?;
    let strings = if index.shared { values::shared(parts, budget)? } else { Vec::new() };
    let workbook = xml(parts, "xl/workbook.xml")?;
    let root = workbook.root_element();
    if !element(root, "workbook") { return Err(INVALID); }
    let sheets = child(root, "sheets")?.ok_or(INVALID)?;
    let date1904 = flag(child(root, "workbookPr")?.and_then(|p| p.attribute("date1904")), false)?;
    let styles = dates::Styles::read(parts, index.styles, date1904, budget)?;
    report.date1904 = date1904;
    let mut templates = Vec::new();
    let mut blocks = Vec::new();
    let mut targets = BTreeSet::new();
    // Resolve visibility for all tabs before importing the first worksheet.
    // A shared formula may refer to a later tab in the book.
    let mut tabs = groups::TabNames::default();
    let mut visible = Vec::new();
    for sheet in sheets.children().filter(|n| element(*n, "sheet")) {
        budget.check()?;
        let id = sheet.attribute((REL, "id")).or_else(|| sheet.attribute((STRICT_REL, "id")))
            .ok_or(INVALID)?;
        let name = sheet.attribute("name").filter(|n| !n.is_empty() && n.len() <= 256)
            .ok_or(INVALID).and_then(values::decode);
        if index.chart_sheets.contains(id) {
            if let Ok(name) = &name { tabs.register(name, false); }
            report.charts += 1;
            continue;
        }
        let target = index.sheets.get(id).ok_or(INVALID)?;
        if !targets.insert(target) { return Err(INVALID); }
        match sheet.attribute("state") {
            Some("hidden" | "veryHidden") => {
                if let Ok(name) = &name { tabs.register(name, false); }
                report.hidden += 1;
                continue;
            }
            None | Some("visible") => {}
            _ => return Err(INVALID),
        }
        if visible.len() >= 64 { return Err(GRID); }
        let name = name?;
        tabs.register(&name, true);
        visible.push((target, name));
    }
    let no_targets = groups::TabNames::default();
    let names = if report.compact { None } else if report.local_only { Some(&no_targets) } else { Some(&tabs) };
    for (target, name) in visible {
        budget.check()?;
        report.sheets += 1;
        let i = report.sheets;
        let (table, mut template) = worksheet(parts, target, &strings, &styles, report, budget, names)?;
        template.export_name = tabs.visible_key(&name).map(|_| name.clone());
        templates.push(template);
        if report.preview.len() < 4 {
            let title = name.chars().take(48).map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
            let width = table["columns"].as_array().ok_or(INVALID)?.len();
            let height = table["rows"].as_array().ok_or(INVALID)?.len() + 1;
            report.preview.push(format!("{title} · {height} rows × {width} columns"));
        }
        if i != 1 { blocks.push(json!({"type":"pageBreak", "id":format!("xlsx-break-{i}")})); }
        blocks.push(json!({
            "type":"heading", "id":format!("xlsx-title-{i}"), "level":1, "runs":[{"text":name}],
        }));
        blocks.push(table);
    }
    if blocks.is_empty() { return Err("No visible Excel worksheets were found."); }
    escape_uncertain_formulas(&mut blocks, &mut templates, report)?;
    budget.check()?;
    let mut data = json!({
        "page":{
            "width":(report.widest * 94 + 72).clamp(842, 2400), "height":595.28,
            "marginTop":36, "marginBottom":36, "marginLeft":36, "marginRight":36,
            "header":"", "footer":"", "pageNumbers":true
        }
    });
    data["blocks"] = Value::Array(blocks);
    check_json_budget(&data).map_err(|_| LIMIT)?;
    // The document renderer cannot split a single row over multiple pages.
    if blocks::pagination::paginate(&data).is_err() {
        budget.check()?;
        data["page"]["width"] = 2400.into();
        data["page"]["height"] = 2400.into();
        blocks::pagination::paginate(&data)
            .map_err(|_| PAGE_LIMIT)?;
    }
    budget.check()?;
    Ok(Workbook { data, summary: report.summary(), sheets: templates, date1904 })
}
