//! Normalize the source reply before measuring or previewing it. The MCP SDK
//! allows extensions on the outer result, but strips unknown block fields.
use serde_json::{Value, json};

fn valid_base64(value: &Value) -> bool {
    let Some(text) = value.as_str() else {
        return false;
    };
    let (mut data, mut padding) = (0usize, 0usize);
    for b in text.bytes() {
        match b {
            b' ' | b'\t' | b'\n' | b'\r' | 12 => continue,
            b'=' if padding < 2 => padding += 1,
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'+' | b'/' if padding == 0 => data += 1,
            _ => return false,
        }
    }
    data % 4 != 1 && (padding == 0 || (data + padding).is_multiple_of(4))
}

fn optional_strings(v: &Value, keys: &[&str]) -> bool {
    keys.iter()
        .all(|key| v.get(*key).is_none_or(Value::is_string))
}

fn clean_annotations(v: &mut Value) -> Option<()> {
    if let Some(audience) = v.get("audience") {
        if audience
            .as_array()?
            .iter()
            .any(|item| !matches!(item.as_str(), Some("user" | "assistant")))
        {
            return None;
        }
    }
    if let Some(priority) = v.get("priority") {
        if !(0.0..=1.0).contains(&priority.as_f64()?) {
            return None;
        }
    }
    if let Some(time) = v.get("lastModified") {
        let text = time.as_str()?;
        if text.as_bytes().get(10) != Some(&b'T') {
            return None;
        }
        if chrono::DateTime::parse_from_rfc3339(text).is_err() {
            // An ISO minute without seconds is also accepted by the SDK.
            let suffix = text.get(16..)?;
            if !suffix.starts_with(['Z', '+', '-']) {
                return None;
            }
            chrono::DateTime::parse_from_rfc3339(&format!("{}:00{suffix}", text.get(..16)?))
                .ok()?;
        }
    }
    v.as_object_mut()?
        .retain(|key, _| matches!(key.as_str(), "audience" | "priority" | "lastModified"));
    Some(())
}

fn clean_icon(icon: &mut Value) -> Option<()> {
    icon["src"].as_str()?;
    if !optional_strings(icon, &["mimeType"])
        || icon
            .get("theme")
            .is_some_and(|v| !matches!(v.as_str(), Some("light" | "dark")))
    {
        return None;
    }
    if let Some(sizes) = icon.get("sizes") {
        if !sizes.as_array()?.iter().all(Value::is_string) {
            return None;
        }
    }
    icon.as_object_mut()?
        .retain(|key, _| matches!(key.as_str(), "src" | "mimeType" | "sizes" | "theme"));
    Some(())
}

fn clean_block(block: &mut Value) -> Option<()> {
    if let Some(meta) = block.get("_meta") {
        meta.as_object()?;
    }
    if let Some(annotations) = block.get_mut("annotations") {
        clean_annotations(annotations)?;
    }
    let keep: &[&str] = match block.get("type")?.as_str()? {
        "text" => {
            block["text"].as_str()?;
            &["text"]
        }
        "audio" | "image" => {
            block["mimeType"].as_str()?;
            if !valid_base64(&block["data"]) {
                return None;
            }
            &["data", "mimeType"]
        }
        "resource_link" => {
            block["uri"].as_str()?;
            block["name"].as_str()?;
            if !optional_strings(block, &["mimeType", "description", "title"])
                || block.get("size").is_some_and(|v| !v.is_number())
            {
                return None;
            }
            if let Some(icons) = block.get_mut("icons") {
                for icon in icons.as_array_mut()? {
                    clean_icon(icon)?;
                }
            }
            &[
                "name",
                "title",
                "icons",
                "uri",
                "description",
                "mimeType",
                "size",
            ]
        }
        "resource" => {
            let resource = block.get_mut("resource")?;
            resource["uri"].as_str()?;
            if !optional_strings(resource, &["mimeType"]) {
                return None;
            }
            if let Some(meta) = resource.get("_meta") {
                meta.as_object()?;
            }
            let field = if resource["text"].is_string() {
                "text"
            } else if valid_base64(&resource["blob"]) {
                "blob"
            } else {
                return None;
            };
            resource.as_object_mut()?.retain(|key, _| {
                key == field || matches!(key.as_str(), "uri" | "mimeType" | "_meta")
            });
            &["resource"]
        }
        _ => return None,
    };
    block.as_object_mut()?.retain(|key, _| {
        matches!(key.as_str(), "type" | "annotations" | "_meta") || keep.contains(&key.as_str())
    });
    Some(())
}

pub(super) fn normalize(result: &Value) -> Option<Value> {
    result.as_object()?;
    if let Some(content) = result.get("structuredContent") {
        content.as_object()?;
    }
    if let Some(error) = result.get("isError") {
        error.as_bool()?;
    }
    let mut result = result.clone();
    if let Some(meta) = result.get_mut("_meta") {
        meta.as_object()?;
        if let Some(id) = meta.get("progressToken") {
            if !id.is_string()
                && !id
                    .as_f64()
                    .is_some_and(|n| n.fract() == 0. && n.abs() <= 9_007_199_254_740_991.0)
            {
                return None;
            }
        }
        if let Some(task) = meta.get_mut("io.modelcontextprotocol/related-task") {
            task["taskId"].as_str()?;
            task.as_object_mut()?.retain(|key, _| key == "taskId");
        }
    }
    if result.get("content").is_none() {
        result["content"] = json!([]);
    }
    for block in result.get_mut("content")?.as_array_mut()? {
        clean_block(block)?;
    }
    Some(result)
}
