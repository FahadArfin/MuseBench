use super::{super::limits::MAX_NODES_PER_SURFACE, surfaces};
use serde_json::{Value, json};

#[derive(Clone, Debug)]
pub struct TextTarget {
    pub id: String,
    pub name: String,
}
pub(super) fn accepts(kind: &str, surface: &Value) -> bool {
    surface["nodes"]
        .as_array()
        .is_some_and(|nodes| nodes.len() < MAX_NODES_PER_SURFACE)
        // Insertion appends one fresh node to the saved base scene. Never
        // write a sampled frame back over the existing animated layers.
        && (kind != "motion" || surface["tracks"].is_array())
}
pub fn targets(
    kind: &str,
    data: &Value,
    slide: Option<&str>,
    page: usize,
) -> Option<(Vec<TextTarget>, bool)> {
    let Some(key) = surfaces(kind) else {
        return Some((vec![], false));
    };
    let surfaces = data[key].as_array()?;
    let active = data["activeArtboardId"]
        .as_str()
        .or_else(|| surfaces.first()?.get("id")?.as_str());
    let mut eligible = surfaces
        .iter()
        .enumerate()
        .filter(|(_, surface)| {
            let id = surface["id"].as_str();
            accepts(kind, surface)
                && match kind {
                    "slides" => id == slide,
                    "image" | "design" => id == active,
                    "motion" => true,
                    _ => false,
                }
        })
        .skip(page.checked_mul(10)?);
    let rows = eligible
        .by_ref()
        .take(10)
        .map(|(position, s)| {
            let kind_label = match kind {
                "slides" => "Slide",
                "motion" => "Scene",
                _ => "Artboard",
            };
            let position = format!("{kind_label} {}", position + 1);
            let name = s["name"].as_str()?;
            Some(TextTarget {
                id: s["id"].as_str()?.into(),
                name: if name.is_empty() || name == position {
                    position
                } else {
                    format!("{position} · {name}")
                },
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some((rows, eligible.next().is_some()))
}

// Original WorkDesignEditor, WorkSlideEditor and WorkMotionEditor toolbar defaults.
// The new node has no keyframes. Existing tracks and layer identities stay intact.
pub fn text_node(kind: &str, data: &mut Value, target: &str, id: &str) -> Option<()> {
    let theme = &data["theme"];
    let themed = |key: &str, default: &str| {
        theme[key]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(default)
            .to_owned()
    };
    let (x, y, width, height, style, text) = match kind {
        "design" | "image" => (
            64,
            64,
            400,
            120,
            json!({"fontFamily":"Arial","fontSize":48,"color":"#172033"}),
            "Your text",
        ),
        "slides" => (
            60,
            140,
            320,
            70,
            json!({"fontFamily":themed("fontFamily","Arial"),"fontSize":28,"color":themed("color","#172033"),"fill":themed("accent","#5168E8")}),
            "Double-click to edit",
        ),
        "motion" => (
            80,
            80,
            320,
            160,
            json!({"fontSize":36,"color":"#171d2b"}),
            "Animate this text",
        ),
        _ => return None,
    };
    let key = surfaces(kind)?;
    if matches!(kind, "image" | "design")
        && data["activeArtboardId"]
            .as_str()
            .or_else(|| data[key][0]["id"].as_str())
            != Some(target)
    {
        return None;
    }
    let target = data[key]
        .as_array_mut()?
        .iter_mut()
        .find(|s| s["id"] == target)?;
    if !accepts(kind, target) {
        return None;
    }
    let mut node = json!({"id":id,"type":"text","x":x,"y":y,"width":width,"height":height,"rotation":0,"opacity":1,"locked":false,"hidden":false});
    if kind == "slides" {
        node["style"] = style;
        node["text"] = text.into();
    } else {
        node["text"] = text.into();
        node["style"] = style;
    }
    target["nodes"].as_array_mut()?.push(node);
    Some(())
}

pub fn first_caption(data: &mut Value, id: &str) -> Option<()> {
    let end = data["timebase"].as_u64()?.checked_mul(2)?;
    let cues = data["captions"].as_array_mut()?;
    if !cues.is_empty() {
        return None;
    }
    cues.push(json!({"id":id,"start":0,"end":end,"text":"Caption","style":super::super::captions::default_style()}));
    Some(())
}
