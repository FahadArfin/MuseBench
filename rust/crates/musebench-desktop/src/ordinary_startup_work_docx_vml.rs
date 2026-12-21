//! Read only a single, selected legacy Word picture. Never interpret a shape
//! program or resolve a URL, linked file, arbitrary fill or embedded object.
use super::*;

const VML: &str = "urn:schemas-microsoft-com:vml";
const OFFICE: &str = "urn:schemas-microsoft-com:office:office";

fn points(value: &str) -> Option<f64> {
    for (unit, scale) in [
        ("pt", 1.),
        ("px", 0.75),
        ("in", 72.),
        ("cm", 72. / 2.54),
        ("mm", 72. / 25.4),
        ("pc", 12.),
        ("", 0.75),
    ] {
        if let Some(raw) = value.strip_suffix(unit) {
            let n = raw.trim().parse::<f64>().ok()? * scale;
            return (0.001..=1_000_000.).contains(&n).then_some(n);
        }
    }
    None
}

fn crop(raw: &str) -> Option<u32> {
    let raw = raw.trim();
    let fraction = if let Some(n) = raw.strip_suffix('f') {
        n.parse::<u32>().ok()? as f64 / 65536.
    } else if let Some(n) = raw.strip_suffix('%') {
        n.parse::<f64>().ok()? / 100.
    } else {
        raw.parse::<f64>().ok()?
    };
    if !(0.0..1.0).contains(&fraction) {
        return None;
    }
    Some((fraction * 100_000.).ceil() as u32)
}

fn visible(node: Node<'_, '_>) -> bool {
    !node.attributes().any(|a| match a.name() {
        "hidden" | "printHidden" => flag(Some(a.value())),
        "visibility" => !a.value().eq_ignore_ascii_case("visible"),
        "display" | "opacity" | "clip" | "clipPath" | "clippath" => true,
        _ => false,
    })
}

pub(super) fn read<'a, 'i>(object: Node<'a, 'i>, notes: &mut Notes) -> Option<Picture<'a>> {
    let mut found = None;
    let mut template = false;
    for n in compat::children(object).filter(Node::is_element) {
        if n.has_tag_name((VML, "shapetype")) {
            // The built-in picture frame template often accompanies the first
            // use. Do not inherit hidden, cropped or linked template content.
            if template
                || n.attribute("id") != Some("_x0000_t75")
                || n.attribute("style").is_some()
                || !visible(n)
                || compat::descendants(n).any(|c| c.has_tag_name((VML, "imagedata")))
            {
                return None;
            }
            template = true;
        } else if n.has_tag_name((VML, "shape")) || n.has_tag_name((VML, "rect")) {
            if found.replace(n).is_some() {
                return None;
            }
        } else {
            return None;
        }
    }
    let shape = found?;
    if !visible(object)
        || !visible(shape)
        || shape.attribute("type").is_some_and(|t| t != "#_x0000_t75")
        || shape.attribute("path").is_some()
        || shape
            .attributes()
            .any(|a| matches!(a.name(), "ole" | "oleicon" | "href" | "src" | "cliptowrap"))
    {
        return None;
    }
    let mut images = compat::children(shape).filter(|n| n.has_tag_name((VML, "imagedata")));
    let data = images.next()?;
    if images.next().is_some()
        || !visible(data)
        || data.attribute("style").is_some()
        || compat::children(data).any(|n| n.is_element())
        || compat::children(shape).any(|n| {
            n.is_element()
                && matches!(
                    n.tag_name().name(),
                    "textbox" | "clippath" | "path" | "fill" | "group" | "shape"
                )
        })
    {
        return None;
    }
    // Only a direct, unambiguous image may supply pixels.
    if compat::descendants(shape).any(|n| n != data && n.has_tag_name((VML, "imagedata"))) {
        return None;
    }
    let mut id = None;
    for attr in data.attributes() {
        match (attr.namespace(), attr.name()) {
            (Some(REL | STRICT), "id") | (Some(OFFICE), "relid") => {
                if id.replace(attr.value()).is_some() {
                    return None;
                }
            }
            (_, "src" | "href" | "althref" | "pict" | "link" | "oleid") => return None,
            (Some(_), name) if name.starts_with("crop") => return None,
            _ => {}
        }
    }
    let mut picture = Picture {
        id: id?,
        transform: Transform::default(),
        width: None,
        height: None,
        alt: [
            shape.attribute("alt"),
            data.attribute((OFFICE, "title")),
            shape.attribute("title"),
        ]
        .into_iter()
        .flatten()
        .find(|s| !s.trim().is_empty()),
    };
    let style = shape.attribute("style").unwrap_or_default();
    if style.len() > 4096 || !style.is_ascii() || style.contains(['\\', '/', '{', '}']) {
        return None;
    }
    let style = style.to_ascii_lowercase();
    for declaration in style.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let (key, value) = declaration.split_once(':')?;
        let value = value.trim();
        match key.trim() {
            "width" => picture.width = Some(points(value)?),
            "height" => picture.height = Some(points(value)?),
            "position" if value != "static" => {
                notes.insert("Floating pictures are placed inline.");
            }
            "visibility" if value != "visible" => return None,
            "display" | "mso-hide" | "opacity" | "clip" | "clip-path" | "filter" => return None,
            "flip" => match value {
                "x" => picture.transform.horizontal = true,
                "y" => picture.transform.vertical = true,
                "xy" | "yx" | "x y" | "y x" => {
                    picture.transform.horizontal = true;
                    picture.transform.vertical = true;
                }
                _ => return None,
            },
            "rotation" => {
                let degrees = value.parse::<i32>().ok()?;
                if degrees % 90 != 0 {
                    return None;
                }
                picture.transform.turns = (degrees / 90).rem_euclid(4) as u8;
            }
            _ => {}
        }
    }
    for (i, key) in ["cropleft", "croptop", "cropright", "cropbottom"]
        .into_iter()
        .enumerate()
    {
        if let Some(raw) = data.attribute(key) {
            let Some(value) = crop(raw) else {
                notes.insert(CROP_OMITTED);
                return None;
            };
            picture.transform.trim[i] = value;
        }
    }
    let [l, t, r, b] = picture.transform.trim;
    if l + r >= 100_000 || t + b >= 100_000 {
        notes.insert(CROP_OMITTED);
        return None;
    }
    notes.insert("Legacy Word pictures are placed inline. Borders and visual effects may differ.");
    Some(picture)
}
