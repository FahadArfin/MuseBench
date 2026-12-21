//! Resolve DrawingML compatibility wrappers before choosing editable content.
//! Namespace declarations on each Choice can shadow those on the slide.
use super::{is, Node, A, C, DGM, P, R, STRICT_R};

pub(super) const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

fn supported(ns: Option<&str>) -> bool {
    matches!(ns, Some(P | A | C | DGM | R | STRICT_R
        | "http://purl.oclc.org/ooxml/drawingml/diagram"
        | "http://purl.oclc.org/ooxml/presentationml/main"
        | "http://purl.oclc.org/ooxml/drawingml/main"
        | "http://purl.oclc.org/ooxml/drawingml/chart"
        | "http://schemas.openxmlformats.org/drawingml/2006/picture"
        | "http://purl.oclc.org/ooxml/drawingml/picture"))
}

// Never retry a fallback when an understood branch is hidden or empty.
// An ambiguous container supplies no drawing. Limit repeated namespace work
// independently of the XML size, parser node and nesting limits.
pub(super) fn select<'a, 'i>(wrapper: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let mut chosen = None;
    let mut fallback = None;
    let mut count = 0;
    for item in wrapper.children() {
        if item.is_text() && !item.text().unwrap_or_default().trim().is_empty() {
            return None;
        }
        if !item.is_element() {
            continue;
        }
        if fallback.is_some() {
            return None;
        }
        if is(item, MC, "Choice") {
            count += 1;
            let required = item.attribute("Requires")?;
            if count > 32 || required.len() > 512 || !(1..=32).contains(&required.split_ascii_whitespace().count()) {
                return None;
            }
            if chosen.is_none() && required.split_ascii_whitespace()
                .all(|prefix| supported(item.lookup_namespace_uri(Some(prefix)))) {
                chosen = Some(item);
            }
        } else if is(item, MC, "Fallback") {
            fallback = Some(item);
        } else {
            return None;
        }
    }
    chosen.or(fallback)
}

// Keep the element order of a logical XML tree. Only selected branches
// become transparent. The iterative cursor is bounded by document depth.
fn walk<'a, 'i>(root: Node<'a, 'i>, recursive: bool) -> impl Iterator<Item = Node<'a, 'i>> {
    let mut next = root.first_child();
    let mut pending = Vec::new();
    std::iter::from_fn(move || loop {
        let node = next.take().or_else(|| pending.pop())?;
        next = node.next_sibling();
        if !node.is_element() {
            continue;
        }
        let alternate = is(node, MC, "AlternateContent");
        let nested = if alternate {
            select(node).and_then(|branch| branch.first_child())
        } else if node.tag_name().namespace() == Some(MC) {
            continue;
        } else if recursive {
            node.first_child()
        } else {
            None
        };
        if let Some(first) = nested {
            if let Some(after) = next {
                pending.push(after);
            }
            next = Some(first);
        }
        if !alternate {
            return Some(node);
        }
    })
}

pub(super) fn elements<'a, 'i>(root: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    walk(root, false)
}

pub(super) fn descendants<'a, 'i>(root: Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    walk(root, true)
}
