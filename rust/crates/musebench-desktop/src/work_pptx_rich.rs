//! Guarded recombination of measured editable text layers for PPTX export.
use serde_json::Value;
use sha2::{Digest, Sha256};

fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries = map.iter().collect::<Vec<_>>();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| (k.clone(), sorted(v)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        _ => value.clone(),
    }
}

pub(super) fn fingerprint(node: &Value) -> Option<String> {
    // Do not clone untrusted nested rich metadata when hashing a layer.
    let map = node.as_object()?;
    let plain = Value::Object(
        map.iter()
            .filter(|(k, _)| k.as_str() != "richText")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    let text = musebench_core::work::json::js_stringify(&sorted(&plain)).ok()?;
    Some(format!("{:x}", Sha256::digest(text.as_bytes())))
}

fn plain_text_node(node: &Value, first: bool) -> bool {
    let Some(map) = node.as_object() else {
        return false;
    };
    const FIELDS: &[&str] = &[
        "id", "type", "x", "y", "width", "height", "rotation", "opacity", "locked", "hidden",
        "groupId", "text", "style",
    ];
    node["type"] == "text"
        && node["hidden"] == false
        && node["opacity"].as_f64().is_some_and(|v| v > 0. && v <= 1.)
        && node["text"].is_string()
        && node["style"].is_object()
        && map
            .keys()
            .all(|k| FIELDS.contains(&k.as_str()) || (first && k == "richText"))
}

fn same_run_style(layer: &Value, run: &Value) -> bool {
    let a = &layer["style"];
    let b = &run["style"];
    let Some(map) = b.as_object() else {
        return false;
    };
    if !map.keys().all(|k| {
        ["fontFamily", "fontSize", "fontWeight", "fontStyle", "color"].contains(&k.as_str())
    }) || a["fontFamily"] != b["fontFamily"]
        || a["fontSize"].as_f64() != b["fontSize"].as_f64()
        || a["fontWeight"].as_f64() != b["fontWeight"].as_f64()
        || a["fontStyle"] != b["fontStyle"]
    {
        return false;
    }
    let Some(color) = a["color"].as_str() else {
        return false;
    };
    let opacity = layer["opacity"].as_f64().unwrap_or(0.);
    let expected = if color.len() == 7 && color.starts_with('#') && opacity < 1. {
        format!(
            "{color}{:02X}",
            (opacity.clamp(0., 1.) * 255.).round() as u8
        )
    } else {
        color.to_owned()
    };
    b["color"]
        .as_str()
        .is_some_and(|c| c.eq_ignore_ascii_case(&expected))
}

fn contained(source: &Value, layer: &Value) -> bool {
    let n = |v: &Value, key| v[key].as_f64().filter(|x| x.is_finite());
    let Some((sx, sy, sw, sh, sr, x, y, w, h, r)) = (|| {
        Some((
            n(source, "x")?,
            n(source, "y")?,
            n(source, "width")?,
            n(source, "height")?,
            n(source, "rotation")?,
            n(layer, "x")?,
            n(layer, "y")?,
            n(layer, "width")?,
            n(layer, "height")?,
            n(layer, "rotation")?,
        ))
    })() else {
        return false;
    };
    if sw <= 0.
        || sh <= 0.
        || w <= 0.
        || h <= 0.
        || ((sr - r + 180.).rem_euclid(360.) - 180.).abs() > 0.01
    {
        return false;
    }
    let (sin, cos) = sr.to_radians().sin_cos();
    let dx = x + w * 0.5 - sx - sw * 0.5;
    let dy = y + h * 0.5 - sy - sh * 0.5;
    let local_x = dx * cos + dy * sin;
    let local_y = -dx * sin + dy * cos;
    local_x.abs() + w * 0.5 <= sw * 0.5 + 2. && local_y.abs() + h * 0.5 <= sh * 0.5 + 2.
}

fn matching_source(
    nodes: &[Value],
    index: usize,
    hashes: &mut [Option<Option<String>>],
) -> Option<usize> {
    let first = nodes.get(index)?;
    let rich = first.get("richText")?;
    let parts = rich["parts"].as_array()?;
    let source = rich.get("source")?;
    let runs = rich["runs"].as_array()?;
    if parts.len() < 2
        || parts.len() > 256
        || runs.is_empty()
        || runs.len() > 256
        || !plain_text_node(source, false)
        || source["id"] != first["id"]
        || source["style"] != rich["baseStyle"]
        || source["opacity"].as_f64() != rich["baseOpacity"].as_f64()
    {
        return None;
    }
    let layers = nodes.get(index..index.checked_add(parts.len())?)?;
    let group = first["groupId"].as_str().filter(|s| !s.is_empty())?;
    if source
        .get("groupId")
        .is_some_and(|v| v.as_str() != Some(group))
    {
        return None;
    }
    let text = source["text"].as_str()?;
    if text.len() > 400_000 || text.contains(['\n', '\r', '\t']) {
        return None;
    }
    let mut offset = 0usize;
    let mut run_index = 0usize;
    let mut run_offset = 0usize;
    // Check visible content and run styles before hashing any layer. A nested
    // candidate is never consumed, so expensive work cannot overlap candidates.
    for (j, layer) in layers.iter().enumerate() {
        if !plain_text_node(layer, j == 0)
            || layer["groupId"].as_str() != Some(group)
            || layer["locked"] != source["locked"]
            || !contained(source, layer)
        {
            return None;
        }
        let piece = layer["text"].as_str()?.as_bytes();
        if piece.is_empty() || !text.as_bytes().get(offset..)?.starts_with(piece) {
            return None;
        }
        let mut consumed = 0usize;
        while consumed < piece.len() {
            let run = runs.get(run_index)?;
            let bytes = run["text"].as_str()?.as_bytes();
            let rest = bytes.get(run_offset..)?;
            if rest.is_empty() || !same_run_style(layer, run) {
                return None;
            }
            let n = rest.len().min(piece.len() - consumed);
            if rest[..n] != piece[consumed..consumed + n] {
                return None;
            }
            consumed += n;
            run_offset += n;
            if run_offset == bytes.len() {
                run_index += 1;
                run_offset = 0;
            }
        }
        offset += piece.len();
    }
    if offset != text.len() || run_index != runs.len() || run_offset != 0 {
        return None;
    }
    for (j, (layer, expected)) in layers.iter().zip(parts).enumerate() {
        let actual = hashes[index + j].get_or_insert_with(|| fingerprint(layer));
        if actual.as_deref() != expected.as_str() {
            return None;
        }
    }
    Some(parts.len())
}

pub(super) fn slide(slide: &Value) -> Value {
    let Some(nodes) = slide["nodes"].as_array() else {
        return slide.clone();
    };
    let mut result = Vec::with_capacity(nodes.len());
    let mut hashes = vec![None; nodes.len()];
    let mut i = 0;
    while i < nodes.len() {
        if let Some(count) = matching_source(nodes, i, &mut hashes) {
            let rich = &nodes[i]["richText"];
            let mut source = rich["source"].clone();
            let mut retained = rich.clone();
            if let Some(map) = retained.as_object_mut() {
                map.remove("source");
                map.remove("parts");
            }
            source["richText"] = retained;
            result.push(source);
            i += count;
        } else {
            result.push(nodes[i].clone());
            i += 1;
        }
    }
    let mut result_slide = Value::Object(
        slide
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(key, _)| key.as_str() != "nodes")
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    );
    result_slide["nodes"] = Value::Array(result);
    result_slide
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn fixture() -> Value {
        let style = json!({"fontFamily":"Arial","fontSize":24,"fontWeight":400,"fontStyle":"normal","color":"#112233"});
        let a = json!({"id":"a","type":"text","text":"A","x":10,"y":10,"width":10,"height":28.8,"rotation":0,
            "opacity":1,"locked":false,"hidden":false,"groupId":"g","style":style});
        let mut b = a.clone();
        b["id"] = json!("b");
        b["text"] = json!("B");
        b["x"] = json!(20);
        let mut source = a.clone();
        source["text"] = json!("AB");
        source["width"] = json!(100);
        source.as_object_mut().unwrap().remove("groupId");
        let run_style = json!({"fontFamily":"Arial","fontSize":24,"fontWeight":400,"fontStyle":"normal","color":"#112233"});
        let mut first = a.clone();
        first["richText"] = json!({"source":source,"parts":[fingerprint(&a).unwrap(),fingerprint(&b).unwrap()],
            "baseStyle":style,"baseOpacity":1,"runs":[{"text":"A","style":run_style},{"text":"B","style":run_style}]});
        json!({"nodes":[first,b]})
    }
    #[test]
    fn pptx_grouped_rich_recombines_only_unchanged_layers() {
        let mut data = fixture();
        assert_eq!(slide(&data)["nodes"].as_array().unwrap().len(), 1);
        data["nodes"][1]["x"] = json!(21);
        assert_eq!(slide(&data)["nodes"].as_array().unwrap().len(), 2);
    }
    #[test]
    fn pptx_grouped_rich_rejects_forged_content_and_hidden_layers() {
        let mut data = fixture();
        data["nodes"][0]["richText"]["source"]["text"] = json!("AB secret");
        assert_eq!(slide(&data)["nodes"].as_array().unwrap().len(), 2);
        let mut data = fixture();
        data["nodes"][0]["richText"]["runs"][1]["text"] = json!("Secret");
        assert_eq!(slide(&data)["nodes"].as_array().unwrap().len(), 2);
        let mut data = fixture();
        data["nodes"][1]["hidden"] = json!(true);
        let hash = fingerprint(&data["nodes"][1]).unwrap();
        data["nodes"][0]["richText"]["parts"][1] = json!(hash);
        assert_eq!(slide(&data)["nodes"].as_array().unwrap().len(), 2);
        let mut data = fixture();
        data["nodes"][0]["richText"]["source"]["hidden"] = json!(true);
        assert_eq!(slide(&data)["nodes"].as_array().unwrap().len(), 2);
        let mut data = fixture();
        data["nodes"][0]["richText"]["source"]["assetId"] = json!("private");
        assert_eq!(slide(&data)["nodes"].as_array().unwrap().len(), 2);
        let mut data = fixture();
        data["nodes"][0]["richText"]["runs"][1]["style"]["fontWeight"] = json!(700);
        assert_eq!(slide(&data)["nodes"].as_array().unwrap().len(), 2);
    }
}
