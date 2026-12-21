//! One view of Word markup-compatibility branches for text, formatting and
//! drawings. Keep the original DOM, including namespace scope and node IDs.
use super::{tag, word, Node, Notes, Result, BAD, LIMIT, OMITTED, REL, STRICT};

const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

fn supported(uri: Option<&str>) -> bool {
    word(uri)
        || matches!(
            uri,
            Some(
                REL | STRICT
                    | "http://schemas.openxmlformats.org/drawingml/2006/main"
                    | "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                    | "http://schemas.openxmlformats.org/drawingml/2006/picture"
                    | "http://schemas.openxmlformats.org/drawingml/2006/chart"
                    | "http://purl.oclc.org/ooxml/drawingml/main"
                    | "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing"
                    | "http://purl.oclc.org/ooxml/drawingml/picture"
                    | "http://purl.oclc.org/ooxml/drawingml/chart"
            )
        )
}

fn select<'a, 'i>(node: Node<'a, 'i>) -> Result<Option<Node<'a, 'i>>> {
    let mut choice = None;
    let mut fallback = None;
    let mut count = 0;
    for item in node.children() {
        if item.is_text() && !item.text().unwrap_or_default().trim().is_empty() {
            return Err(BAD);
        }
        if !item.is_element() {
            continue;
        }
        if fallback.is_some() {
            return Err(BAD);
        }
        if item.has_tag_name((MC, "Choice")) {
            count += 1;
            let required = item.attribute("Requires").ok_or(BAD)?;
            if count > 32 || required.len() > 512 || required.split_ascii_whitespace().count() > 32 {
                return Err(LIMIT);
            }
            if required.trim().is_empty() {
                return Err(BAD);
            }
            if choice.is_none()
                && required
                    .split_ascii_whitespace()
                    .all(|prefix| {
                        let uri = item.lookup_namespace_uri(Some(prefix));
                        // A WordprocessingShape namespace alone does not imply
                        // support for arbitrary shapes. Only prefer a text frame.
                        supported(uri) || uri == Some(super::textbox::WPS)
                            && super::textbox::choice(item)
                    })
            {
                choice = Some(item);
            }
        } else if count > 0 && item.has_tag_name((MC, "Fallback")) {
            fallback = Some(item);
        } else {
            return Err(BAD);
        }
    }
    if count == 0 {
        return Err(BAD);
    }
    // Never retry the fallback if a supported choice is empty or hidden.
    Ok(choice.or(fallback))
}

// Only the selected branch is transparent. All other wrappers retain their
// normal parent/child boundaries for the caller's allowlist checks.
fn walk<'a, 'i>(node: Node<'a, 'i>, recursive: bool) -> impl Iterator<Item = Result<Node<'a, 'i>>> {
    let mut next = node.first_child();
    let mut pending = Vec::new();
    std::iter::from_fn(move || loop {
        let item = next.take().or_else(|| pending.pop())?;
        next = item.next_sibling();
        let alternate = item.has_tag_name((MC, "AlternateContent"));
        let descend = if alternate {
            match select(item) {
                Ok(Some(branch)) => branch.first_child(),
                Ok(None) => return Some(Ok(item)),
                Err(error) => return Some(Err(error)),
            }
        } else if item.is_element() && item.tag_name().namespace() == Some(MC) {
            return Some(Err(BAD));
        } else if recursive {
            item.first_child()
        } else {
            None
        };
        if let Some(first) = descend {
            if let Some(sibling) = next.replace(first) {
                pending.push(sibling);
            }
        }
        if !alternate {
            return Some(Ok(item));
        }
    })
}

// Validate once before reading a story so malformed formatting can never
// silently default to visible. An unhandled choice without a fallback is empty.
pub(super) fn check(root: Node<'_, '_>, notes: &mut Notes) -> Result<()> {
    for item in walk(root, true) {
        let node = item?;
        if node.has_tag_name((MC, "AlternateContent")) {
            notes.insert(OMITTED);
            // Omitted blocks cannot leak text. Omitted *properties* could
            // change visibility of content outside the omitted subtree.
            let owner = parent(node).ok_or(BAD)?;
            let ambiguous = match tag(owner) {
                "r" | "rPr" | "p" | "pPr" | "styles" | "style" | "docDefaults" | "rPrDefault"
                | "pPrDefault" => node.descendants().any(|n| {
                    matches!(tag(n), "vanish" | "webHidden" | "specVanish" | "rStyle" | "pStyle" | "basedOn")
                }),
                "tr" | "trPr" | "tc" | "tcPr" => {
                    node.descendants().any(|n| matches!(tag(n), "del" | "cellDel"))
                }
                _ => false,
            };
            if ambiguous
                || owner.ancestors().any(|n| tag(n) == "drawing")
                    && node.descendants().any(|n| {
                        n.is_element()
                            && (n.tag_name().name() == "srcRect" || n.attribute("hidden").is_some())
                    })
            {
                return Err(BAD);
            }
        }
    }
    Ok(())
}

pub(super) fn children<'a, 'i>(node: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    walk(node, false).flatten().filter(|n| !n.has_tag_name((MC, "AlternateContent")))
}

pub(super) fn descendants<'a, 'i>(node: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    walk(node, true).flatten().filter(|n| !n.has_tag_name((MC, "AlternateContent")))
}

// Call only for nodes reached through the selected view above.
pub(super) fn parent<'a, 'i>(node: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let mut parent = node.parent()?;
    while parent.has_tag_name((MC, "Choice")) || parent.has_tag_name((MC, "Fallback")) {
        let alternate = parent.parent()?;
        if !alternate.has_tag_name((MC, "AlternateContent")) {
            return None;
        }
        parent = alternate.parent()?;
    }
    Some(parent)
}
