//! Import the visible WordprocessingML story of a single selected text box.
//! Never search the whole shape for text, which would include private payloads,
//! nested objects, deletion markup or a second compatibility representation.
use super::*;

pub(super) const WPS: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingShape";
const VML: &str = "urn:schemas-microsoft-com:vml";

fn one<'a, 'i>(
    owner: Node<'a, 'i>,
    accepts: impl Fn(Node<'a, 'i>) -> bool,
) -> Option<Node<'a, 'i>> {
    let mut candidates = compat::children(owner).filter(|n| accepts(*n));
    let node = candidates.next()?;
    candidates.next().is_none().then_some(node)
}

fn visible(n: Node<'_, '_>) -> bool {
    if n.attributes().any(|a| match a.name() {
        "hidden" => !matches!(a.value(), "0" | "false" | "off" | "f"),
        "visibility" => !a.value().eq_ignore_ascii_case("visible"),
        "display" | "opacity" | "clip" | "clipPath" | "clippath" | "ole" | "oleicon" => true,
        _ => false,
    }) {
        return false;
    }
    let css = n.attribute("style").unwrap_or_default();
    if css.len() > 4096 || !css.is_ascii() || css.contains(['\\', '/', '{', '}']) {
        return false;
    }
    let lower = css.to_ascii_lowercase();
    for decl in lower.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((key, v)) = decl.split_once(':') else {
            return false;
        };
        match key.trim() {
            "visibility" if v.trim() != "visible" => return false,
            "display" | "opacity" | "mso-hide" | "clip" | "clip-path" | "filter"
            | "mso-next-textbox" => return false,
            "width" | "height"
                if !v
                    .trim()
                    .trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%')
                    .trim()
                    .parse::<f64>()
                    .is_ok_and(|n| n.is_finite() && n > 0.) =>
            {
                return false;
            }
            _ => {}
        }
    }
    true
}

fn legacy<'a, 'i>(object: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let mut found = None;
    for n in compat::children(object).filter(Node::is_element) {
        if n.has_tag_name((VML, "shapetype"))
            && n.attribute("id") == Some("_x0000_t202")
            && n.attribute("style").is_none()
            && visible(n)
        {
            continue;
        }
        if !(n.has_tag_name((VML, "shape")) || n.has_tag_name((VML, "rect")))
            || found.replace(n).is_some()
        {
            return None;
        }
    }
    let shape = found?;
    if !visible(shape)
        || shape.attribute("type").is_some_and(|v| v != "#_x0000_t202")
        || compat::children(shape).any(|n| n.has_tag_name((VML, "imagedata")))
    {
        return None;
    }
    one(shape, |n| n.has_tag_name((VML, "textbox")))
}

// Choice selection itself must not recurse into compat::children. Inspect
// only the direct authored path, independent of visibility. Once selected,
// even a hidden or empty story must suppress the fallback representation.
pub(super) fn choice(choice: Node<'_, '_>) -> bool {
    let mut roots = choice.children().filter(Node::is_element);
    let Some(mut root) = roots.next() else {
        return false;
    };
    if roots.next().is_some() {
        return false;
    }
    if tag(root) == "r" {
        let mut wrapped = root
            .children()
            .filter(|n| n.is_element() && tag(*n) != "rPr");
        let Some(drawing) = wrapped.next() else {
            return false;
        };
        if wrapped.next().is_some() {
            return false;
        }
        root = drawing;
    }
    if tag(root) != "drawing" {
        return false;
    }
    for step in 0..6 {
        let mut children = root.children().filter(|n| match step {
            0 => pictures::wp(*n, "inline") || pictures::wp(*n, "anchor"),
            1 => pictures::drawing(*n, "graphic"),
            2 => pictures::drawing(*n, "graphicData") && n.attribute("uri") == Some(WPS),
            3 => n.has_tag_name((WPS, "wsp")),
            4 => n.has_tag_name((WPS, "txbx")),
            _ => tag(*n) == "txbxContent",
        });
        let Some(next) = children.next() else {
            return false;
        };
        if children.next().is_some() {
            return false;
        }
        root = next;
    }
    true
}

fn modern<'a, 'i>(object: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let frame = one(object, |n| {
        pictures::wp(n, "inline") || pictures::wp(n, "anchor")
    })?;
    let graphic = one(frame, |n| pictures::drawing(n, "graphic"))?;
    let data = one(graphic, |n| pictures::drawing(n, "graphicData"))?;
    if data.attribute("uri") != Some(WPS) || !visible(frame) {
        return None;
    }
    if compat::children(frame)
        .filter(|n| pictures::wp(*n, "extent"))
        .any(|ext| {
            ["cx", "cy"].into_iter().any(|k| {
                !ext.attribute(k)
                    .and_then(|s| s.parse::<u64>().ok())
                    .is_some_and(|v| v > 0)
            })
        })
    {
        return None;
    }
    let shape = one(data, |n| n.is_element())?;
    if !shape.has_tag_name((WPS, "wsp"))
        || !visible(shape)
        || compat::children(shape).any(|n| n.has_tag_name((WPS, "linkedTxbx")))
    {
        return None;
    }
    one(shape, |n| n.has_tag_name((WPS, "txbx")))
}

impl Reader<'_, '_> {
    pub(super) fn text_box(&mut self, object: Node<'_, '_>) -> Result<Option<Vec<Value>>> {
        let container = if tag(object) == "pict" {
            legacy(object)
        } else {
            modern(object)
        };
        let Some(container) = container else {
            return Ok(None);
        };
        if !visible(object) || !visible(container) || pictures::hidden(object) {
            self.notes.insert(HIDDEN);
            return Ok(Some(Vec::new()));
        }
        let Some(story) = one(container, |n| tag(n) == "txbxContent") else {
            self.notes.insert(OMITTED);
            return Ok(Some(Vec::new()));
        };
        // Unlinked frames share definitions, never the main story's counters.
        let previous = self.numbering.take_story();
        let mut blocks = Vec::new();
        for p in authored(story, &mut self.notes)? {
            if tag(p) != "p" {
                self.notes.insert(OMITTED);
                continue;
            }
            self.box_paragraphs += 1;
            if self.box_paragraphs > 5000 {
                return Err(LIMIT);
            }
            let props = self.styles.properties(p)?;
            let mut runs = Vec::new();
            for token in self.inline(p, Flow::TextBox)? {
                let Inline::Run(run) = token else {
                    return Err(BAD);
                };
                runs.push(run);
            }
            if runs.is_empty() {
                runs.push(json!({"text":""}));
            }
            if let Some(item) = self.list_item(p, props, None)? {
                if !item.marker.is_empty() {
                    runs.insert(0, json!({"text":item.marker}));
                    self.notes.insert("Lists inside text boxes use editable text labels.");
                }
            }
            let block = if let Some(level) = props.heading.filter(|v| *v != 0) {
                json!({"type":"heading","level":level,"runs":runs})
            } else {
                json!({"type":"paragraph","runs":runs})
            };
            blocks.push(block);
        }
        self.numbering.restore_story(previous);
        self.notes.insert("Text boxes become editable paragraphs at their anchors. Floating layout, frames and nested objects are omitted.");
        Ok(Some(blocks))
    }
}
