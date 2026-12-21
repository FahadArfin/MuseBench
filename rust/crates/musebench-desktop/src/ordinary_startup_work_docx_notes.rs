//! Word references become fixed labels and editable note paragraphs. Only
//! visible references open a relationship, never arbitrary archive members.
use super::*;

const MISSING: &str = "Some notes have no matching visible content in this document.";
const MAX_NOTES: usize = 4096;

#[derive(Default)]
pub(super) struct References {
    labels: BTreeMap<(bool, i32), usize>,
    order: [Vec<i32>; 2],
}

fn label(end: bool, number: usize) -> String {
    if end {
        format!("[E{number}]")
    } else {
        format!("[F{number}]")
    }
}

impl References {
    pub(super) fn mark(
        &mut self,
        reference: Node<'_, '_>,
        text: &mut String,
        notes: &mut Notes,
    ) -> Result<()> {
        let end = tag(reference) == "endnoteReference";
        let Some(id) = attr(reference, "id")
            .and_then(|s| s.parse::<i32>().ok())
            .filter(|i| *i >= 0)
        else {
            notes.insert(MISSING);
            return Ok(());
        };
        let number = if let Some(existing) = self.labels.get(&(end, id)) {
            *existing
        } else {
            if self.labels.len() >= MAX_NOTES {
                return Err(LIMIT);
            }
            let ids = &mut self.order[usize::from(end)];
            ids.push(id);
            self.labels.insert((end, id), ids.len());
            ids.len()
        };
        text.push_str(&label(end, number));
        Ok(())
    }
}

impl Reader<'_, '_> {
    pub(super) fn append_referenced_notes(&mut self) -> Result<usize> {
        if self.references.labels.is_empty() {
            return Ok(0);
        }
        let mut imported = 0;
        let mut remaining = 2 * 1024 * 1024usize;
        for (end, kind, name, heading) in [
            (false, "footnotes", "footnote", "Footnotes"),
            (true, "endnotes", "endnote", "Endnotes"),
        ] {
            let ids = std::mem::take(&mut self.references.order[usize::from(end)]);
            if ids.is_empty() {
                continue;
            }
            self.budget.check()?;
            let Some((_, path)) = self
                .links
                .values()
                .find(|(k, _)| k == kind)
                .filter(|(_, path)| self.parts.contains_key(path))
            else {
                self.notes.insert(MISSING);
                continue;
            };
            let doc = xml(self.parts, path)?;
            let root = doc.root_element();
            if tag(root) != kind {
                return Err(BAD);
            }
            compat::check(root, &mut self.notes)?;
            let mut bodies = BTreeMap::new();
            for (index, note) in compat::children(root).filter(|n| tag(*n) == name).enumerate() {
                if index % 256 == 0 {
                    self.budget.check()?;
                }
                // Continuation separators and unreferenced notes are not
                // authored body content. Never traverse them looking for runs.
                if attr(note, "type").is_some_and(|t| t != "normal") {
                    continue;
                }
                let Some(id) = attr(note, "id").and_then(|s| s.parse::<i32>().ok()) else {
                    continue;
                };
                if self.references.labels.contains_key(&(end, id))
                    && bodies.insert(id, note).is_some()
                {
                    return Err(BAD);
                }
            }
            // Each note story has its own numbering sequence. Main-document
            // counters have already been consumed and must not affect it.
            self.numbering.reset();
            let mut titled = false;
            for (offset, id) in ids.into_iter().enumerate() {
                self.budget.check()?;
                let Some(&body) = bodies.get(&id) else {
                    self.notes.insert(MISSING);
                    continue;
                };
                let mut first = true;
                for node in authored(body, &mut self.notes)? {
                    self.budget.check()?;
                    let mut runs = Vec::new();
                    match tag(node) {
                        "p" => {
                            for token in self.inline(node, Flow::Note)? {
                                if let Inline::Run(run) = token {
                                    runs.push(run);
                                }
                            }
                            if runs
                                .iter()
                                .all(|run| run["text"].as_str().is_none_or(|s| s.trim().is_empty()))
                            {
                                continue;
                            }
                            let props = self.styles.properties(node)?;
                            if let Some(item) = self.list_item(node, props, None)? {
                                if !item.marker.is_empty() {
                                    runs.insert(0, json!({"text":item.marker}));
                                }
                            }
                        }
                        "tbl" => {
                            let mut ignored = false;
                            let text = self.plain_table(node, &mut ignored, 0, Flow::Note)?;
                            if text.trim().is_empty() {
                                continue;
                            }
                            runs.push(json!({"text":text}));
                        }
                        _ => {
                            self.notes.insert(OMITTED);
                            continue;
                        }
                    }
                    if !titled {
                        self.push(json!({"type":"heading","level":2,"runs":[{"text":heading}]}))?;
                        titled = true;
                    }
                    if first {
                        let prefix = format!("{} ", label(end, offset + 1));
                        runs.insert(0, json!({"text":prefix,"bold":true}));
                        first = false;
                        imported += 1;
                    }
                    for run in &runs {
                        remaining = remaining
                            .checked_sub(run["text"].as_str().ok_or(BAD)?.len())
                            .ok_or(LIMIT)?;
                    }
                    self.push(json!({"type":"paragraph","runs":runs}))?;
                }
                if first {
                    self.notes.insert(MISSING);
                }
            }
        }
        Ok(imported)
    }
}
