//! Pull a graphic frame's static drawing from its supported container.
//! Embedded object and external link relationships never supply image bytes.
use super::*;

const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const STRICT_PIC: &str = "http://purl.oclc.org/ooxml/drawingml/picture";

// Some producers place the compatibility branch inside graphicData or
// oleObj rather than around the entire graphic frame. Only inspect a
// single selected branch. Never scan arbitrary descendants for a blip (a table
// can have many unrelated picture fills and bullets).
pub(super) fn drawing<'a, 'b>(container: Node<'a, 'b>) -> Option<Node<'a, 'b>> {
    let mut children = compat::elements(container)
        .filter(|n| !is(*n, P, "embed") && !is(*n, P, "link") && !is(*n, P, "extLst"));
    let first = children.next()?;
    if children.next().is_some() {
        return None;
    }
    Some(first)
}

pub(super) struct Preview<'a, 'b> {
    pub fill: Node<'a, 'b>,
    pub props: Option<Node<'a, 'b>>,
    pub hidden: bool,
    pub embedded: bool,
}

pub(super) fn preview<'a, 'b>(shape: Node<'a, 'b>) -> Option<Preview<'a, 'b>> {
    if !is(shape, P, "graphicFrame") {
        return None;
    }
    let data = child(child(shape, A, "graphic")?, A, "graphicData")?;
    let item = drawing(data)?;
    let embedded = is(item, P, "oleObj");
    let pic = if embedded { drawing(item)? } else { item };
    let ns = if is(pic, P, "pic") {
        P
    } else if is(pic, PIC, "pic") {
        PIC
    } else if is(pic, STRICT_PIC, "pic") {
        STRICT_PIC
    } else {
        return None;
    };
    let fill = child(pic, ns, "blipFill")?;
    let props = child(pic, ns, "spPr");
    let hidden =
        child(pic, ns, "nvPicPr").and_then(|n| child(n, ns, "cNvPr")).is_some_and(|n| yes(n, "hidden"));
    Some(Preview { fill, props, hidden, embedded })
}
