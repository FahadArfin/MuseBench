//! Convert Word running text into Work's editable header and footer. Supported
//! unchanged runs can be restored on export; table rows become text.
use super::{attr, child, compat, on, relation, stored_cell_span, tag, value, xml, Flow, Inline, Node, Notes, Reader, Result,
    BAD, HIDDEN, LIMIT, MARGINS, OMITTED};
use std::collections::BTreeMap;

// Flatten only known authored wrappers. An arbitrary descendant scan could
// include deleted text, unused content-control metadata or fallback drawings.
pub(super) fn authored<'a, 'i>(node: Node<'a, 'i>, notes: &mut Notes) -> Result<Vec<Node<'a, 'i>>> {
    fn visit<'a, 'i>(
        parent: Node<'a, 'i>, out: &mut Vec<Node<'a, 'i>>, notes: &mut Notes, depth: usize,
    ) -> Result<()> {
        if depth > 32 { return Err(LIMIT); }
        for n in compat::children(parent).filter(|n| n.is_element()) {
            match tag(n) {
                "sdt" => {
                    if let Some(content) = child(n, "sdtContent") {
                        visit(content, out, notes, depth + 1)?;
                    }
                }
                "customXml" | "sdtContent" | "smartTag" => visit(n, out, notes, depth + 1)?,
                "ins" | "moveTo" => {
                    notes.insert("Tracked insertions are included as ordinary text.");
                    visit(n, out, notes, depth + 1)?;
                }
                "del" | "moveFrom" => { notes.insert(HIDDEN); }
                "bookmarkStart" | "bookmarkEnd" | "proofErr" | "customXmlPr"
                    | "trPr" | "tcPr" | "tblPr" | "tblGrid" => {}
                _ => {
                    if out.len() >= 16_384 { return Err(LIMIT); }
                    out.push(n);
                }
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    visit(node, &mut out, notes, 0)?;
    Ok(out)
}

fn prefix(text: &str) -> &str {
    let trimmed = text.trim_end();
    let label = trimmed.split_whitespace().next_back().unwrap_or("");
    if ["page", "pg.", "pg", "p."].iter().any(|s| label.eq_ignore_ascii_case(s)) {
        trimmed[..trimmed.len() - label.len()].trim_end_matches([' ', '\t', '|', '-', '—', '·'])
    } else {
        text.trim_end_matches([' ', '\t'])
    }
}

fn margin_line(tokens: Vec<Inline>, numbered: &mut bool, notes: &mut Notes) -> Result<String> {
    let mut segments = Vec::new();
    let mut fields = Vec::new();
    let mut line = String::new();
    for token in tokens {
        match token {
            Inline::Run(run) => line.push_str(run["text"].as_str().ok_or(BAD)?),
            Inline::Page(total) => {
                segments.push(std::mem::take(&mut line));
                fields.push(total);
            }
            _ => return Err(BAD),
        }
    }
    if fields.is_empty() { return Ok(line); }
    *numbered = true;
    if fields == [false, true] && line.is_empty() && segments[1] == " / " {
        if let Some(original) = segments[0].strip_suffix("  ") {
            // Exact suffix produced by the Word exporter. Do not trim spaces
            // the author explicitly entered before that suffix.
            return Ok(original.to_owned());
        }
    }
    notes.insert("Page fields use Work’s standard page numbering.");
    if fields.len() == 1 && line.trim().is_empty() {
        return Ok(prefix(&segments[0]).to_owned());
    }
    if fields == [false, true] && matches!(segments[1].trim().to_ascii_lowercase().as_str(),
        "/" | "of" | "out of" | "de" | "sur" | "von" | "di" | "|")
    {
        let mut out = prefix(&segments[0]).to_owned();
        out.push_str(&line);
        return Ok(out);
    }
    segments.push(line);
    Ok(segments.concat())
}

impl Reader<'_, '_> {
    pub(super) fn cell_text(&mut self, cell: Node<'_, '_>) -> Result<String> {
        let mut ignored = false;
        self.plain_text(cell, &mut ignored, 0, Flow::Cell)
    }

    pub(super) fn plain_table(
        &mut self, table: Node<'_, '_>, numbered: &mut bool, depth: usize, flow: Flow,
    ) -> Result<String> {
        let limit = match flow {
            Flow::Note => 100_000,
            Flow::Cell => 40_001,
            _ => 8192,
        };
        self.notes.insert(match flow {
            Flow::Note => "Tables in notes use tabs and line breaks.",
            Flow::Cell => "Nested table cells are kept as text with tabs and line breaks.",
            _ => "Tables in headers or footers use tabs and line breaks.",
        });
        self.fidelity.tables += 1;
        let table_number = self.fidelity.tables;
        let mut rows = Vec::new();
        let mut bytes = 0usize;
        for (source_row, row) in authored(table, &mut self.notes)?.into_iter().filter(|n| tag(*n) == "tr").enumerate() {
            self.budget.check()?;
            if child(row, "trPr").and_then(|v| child(v, "del")).is_some() {
                self.notes.insert(HIDDEN);
                continue;
            }
            let before = child(row, "trPr").and_then(|props| value(props, "gridBefore"))
                .map(|raw| raw.parse::<usize>().map_err(|_| BAD)).transpose()?.unwrap_or(0);
            bytes = bytes.checked_add(before).filter(|n| *n <= limit).ok_or(LIMIT)?;
            let mut cells = vec![String::new(); before];
            for cell in authored(row, &mut self.notes)?.into_iter().filter(|n| tag(*n) == "tc") {
                let column = cells.len() + 1;
                let span = stored_cell_span(cell)?;
                bytes = bytes.checked_add(span).filter(|n| *n <= limit).ok_or(LIMIT)?;
                if child(cell, "tcPr").and_then(|v| child(v, "cellDel")).is_some() {
                    self.notes.insert(HIDDEN);
                    self.fidelity.table_loss(table_number, source_row + 1, column, "tracked deleted cell kept blank", span);
                    cells.resize(cells.len() + span, String::new());
                    continue;
                }
                self.record_cell_layout(table_number, source_row + 1, column, cell, span);
                let text = self.plain_text(cell, numbered, depth + 1, flow)?;
                bytes = bytes.checked_add(text.len()).filter(|n| *n <= limit).ok_or(LIMIT)?;
                cells.push(text);
                cells.resize(cells.len() + span - 1, String::new());
            }
            while cells.last().is_some_and(String::is_empty) { cells.pop(); }
            if !cells.is_empty() { rows.push(cells.join("\t")); }
        }
        Ok(rows.join("\n"))
    }

    fn plain_text(
        &mut self, root: Node<'_, '_>, numbered: &mut bool, depth: usize, flow: Flow,
    ) -> Result<String> {
        if depth > 8 { return Err(LIMIT); }
        let limit = match flow {
            Flow::Cell => 40_001,
            Flow::Note => 100_000,
            _ => 8192,
        };
        let mut lines = Vec::new();
        let mut size = 0usize;
        for n in authored(root, &mut self.notes)? {
            self.budget.check()?;
            let line = match tag(n) {
                "p" => {
                    let tokens = self.inline(n, flow)?;
                    let has_field = tokens.iter().any(|t| matches!(t, Inline::Page(_)));
                    let mut line = margin_line(tokens, numbered, &mut self.notes)?;
                    if matches!(flow, Flow::Cell | Flow::Note) {
                        let props = self.styles.properties(n)?;
                        if let Some(item) = self.list_item(n, props, None)? {
                            line.insert_str(0, &item.marker);
                        }
                    }
                    if has_field && line.trim().is_empty() { continue; }
                    line
                }
                "tbl" => self.plain_table(n, numbered, depth, flow)?,
                _ => { self.notes.insert(OMITTED); continue; }
            };
            size += line.len() + 1;
            if size > limit { return Err(LIMIT); }
            lines.push(line);
        }
        Ok(lines.join("\n"))
    }

    fn margin(&mut self, id: &str, kind: &str, retained: Option<&mut crate::work_docx::MarginRuns>) -> Result<(String, bool)> {
        let (typ, path) = self.links.get(id).ok_or(BAD)?;
        if typ != kind { return Err(BAD); }
        let source = xml(self.parts, path)?;
        let root = source.root_element();
        if tag(root) != if kind == "header" { "hdr" } else { "ftr" } { return Err(BAD); }
        compat::check(root, &mut self.notes)?;
        let mut numbered = false;
        let text = self.plain_text(root, &mut numbered, 0, Flow::Margin)?;
        if text.encode_utf16().count() > 2000 { return Err(LIMIT); }
        let paragraphs = if !numbered {
            let mut budget = super::RichTableBudget { paragraphs: 128, runs: 2048, bytes: 8192, exhausted: false };
            super::retained_paragraphs(self, root, &text, &mut budget)?
        } else { None };
        if let Some(paragraphs) = paragraphs {
            if let Some(retained) = retained {
                retained.insert(kind.to_owned(), paragraphs);
            }
        } else if !text.is_empty() || numbered {
            self.notes.insert("Header/footer formatting could not be retained. DOCX export uses plain text for that part.");
        }
        Ok((text, numbered))
    }

    pub(super) fn margins(&mut self, sections: &[Node<'_, '_>], page: &mut serde_json::Value, mut retained: Option<&mut crate::work_docx::MarginRuns>) -> Result<()> {
        let title = sections.last().and_then(|s| child(*s, "titlePg")).is_some_and(on);
        let even = if self.parts.contains_key("word/settings.xml") {
            let settings = xml(self.parts, "word/settings.xml")?;
            compat::check(settings.root_element(), &mut self.notes)?;
            child(settings.root_element(), "evenAndOddHeaders").is_some_and(on)
        } else { false };
        for (reference, kind) in [("headerReference", "header"), ("footerReference", "footer")] {
            let mut selected = BTreeMap::new();
            for section in sections {
                let mut current = BTreeMap::new();
                for n in compat::children(*section).filter(|n| tag(*n) == reference) {
                    let variant = attr(n, "type").unwrap_or("default");
                    let id = relation(n, "id").ok_or(BAD)?;
                    if !matches!(variant, "default" | "first" | "even") || current.insert(variant, id).is_some() {
                        return Err(BAD);
                    }
                }
                // Each variant is inherited independently across sections.
                selected.extend(current);
            }
            if selected.len() > 1 || selected.keys().any(|v| *v != "default") {
                self.notes.insert(MARGINS);
            }
            let id = selected.get("default")
                .or_else(|| selected.get("first").filter(|_| title))
                .or_else(|| selected.get("even").filter(|_| even));
            if let Some(id) = id {
                let unambiguous = sections.len() == 1 && selected.len() == 1
                    && selected.contains_key("default") && !title && !even;
                if !unambiguous {
                    self.notes.insert("Section-specific header/footer formatting could not be retained. DOCX export uses plain text for that part.");
                }
                let target = if unambiguous { retained.as_deref_mut() } else { None };
                let (content, numbered) = self.margin(id, kind, target)?;
                page[kind] = content.into();
                if numbered { page["pageNumbers"] = true.into(); }
            }
        }
        Ok(())
    }
}
