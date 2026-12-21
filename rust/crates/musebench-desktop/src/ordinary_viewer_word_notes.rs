//! Resolve references from the document's own relationships. Footnote numbering
//! restarts on each visible page in the original viewer; endnotes span the document.
use super::*;

fn visit_paragraphs(
    blocks: &mut [Block],
    visit: &mut impl FnMut(&mut Paragraph) -> Result<()>,
) -> Result<()> {
    for block in blocks {
        match block {
            Block::Text(p) => visit(p)?,
            Block::Table { rows, .. } => {
                for cell in rows.iter_mut().flatten() {
                    visit_paragraphs(&mut cell.blocks, visit)?;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn collect(
    reader: &Reader<'_>,
    pages: &mut [Vec<Block>],
) -> Result<Vec<Vec<(bool, usize, String)>>> {
    let mut bodies = BTreeMap::new();
    let mut bytes = 0;
    for (kind, path) in reader
        .links
        .values()
        .filter(|(k, _)| matches!(k.as_str(), "footnotes" | "endnotes"))
    {
        let doc = child_xml(reader.parts, path)?;
        let end = kind == "endnotes";
        for node in doc
            .root_element()
            .children()
            .filter(|n| is(*n, W, if end { "endnote" } else { "footnote" }))
        {
            reader.budget.check()?;
            let Some(id) = attr(node, "id").and_then(|v| v.parse::<i32>().ok()) else {
                continue;
            };
            if attr(node, "type").is_some_and(|v| v != "normal") {
                continue;
            }
            let mut text = String::new();
            for para in node.descendants().filter(super::super::word_paragraph) {
                if !text.is_empty() {
                    text.push('\n')
                }
                for s in super::super::word_inline(para).filter_map(super::super::inline_text) {
                    text.push_str(s);
                }
            }
            bytes += text.len();
            if bytes > 1_048_576 || bodies.len() >= 4096 {
                return Err(LAYOUT_LIMIT);
            }
            if bodies.insert((end, id), text).is_some() {
                return Err(super::super::BAD);
            }
        }
    }
    let mut out = vec![Vec::new(); pages.len()];
    let mut end_count = 0;
    let mut endnotes = Vec::new();
    let mut copied = 0;
    for (index, page) in pages.iter_mut().enumerate() {
        let mut foot_count = 0;
        let mut add = |p: &mut Paragraph| -> Result<()> {
            for item in &mut p.items {
                let Item::Note { end, id, number } = item else {
                    continue;
                };
                let count = if *end {
                    &mut end_count
                } else {
                    &mut foot_count
                };
                *count += 1;
                *number = *count;
                if let Some(text) = bodies.get(&(*end, *id)) {
                    copied += text.len();
                    if copied > 2_097_152 {
                        return Err(LAYOUT_LIMIT);
                    }
                    let destination = if *end { &mut endnotes } else { &mut out[index] };
                    destination.push((*end, *number, text.clone()));
                }
            }
            Ok(())
        };
        visit_paragraphs(page, &mut add)?;
    }
    if let Some(last) = out.last_mut() {
        last.append(&mut endnotes)
    }
    Ok(out)
}
