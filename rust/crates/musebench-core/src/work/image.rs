//! Non-destructive image adjustments. Original managed asset references are retained.
use super::{
    scene::{js_add, js_text, spread, truthy, validate_scene_nodes},
    ValidationContext, WorkError,
};
use serde_json::{json, Value};
pub fn default_image_adjustments() -> Value {
    json!({"crop":{"x":0,"y":0,"width":1,"height":1},"brightness":0,"contrast":1,"saturation":1,"flipX":false,"flipY":false,"mask":"none","fit":"contain"})
}
fn error(message: &str) -> WorkError {
    WorkError::plain("Error", message)
}
fn adjust(node: &Value, patch: Option<&Value>) -> Result<Value, WorkError> {
    if node.is_null() {
        return Err(WorkError::plain(
            "TypeError",
            "Cannot read properties of null (reading 'type')",
        ));
    }
    if node["type"] != "image" {
        return Err(error("Select an image layer"));
    }
    let mut image = default_image_adjustments().as_object().unwrap().clone();
    image.extend(spread(&node["image"])?);
    if let Some(patch) = patch {
        image.extend(spread(patch)?);
    }
    for (k, min, max) in [
        ("brightness", -1.0, 1.0),
        ("contrast", 0.0, 2.0),
        ("saturation", 0.0, 2.0),
    ] {
        if !image[k]
            .as_f64()
            .is_some_and(|v| v.is_finite() && v >= min && v <= max)
        {
            return Err(error(&format!("Invalid image {k}")));
        }
    }
    if !image["mask"]
        .as_str()
        .is_some_and(|v| ["none", "ellipse", "rounded"].contains(&v))
        || !image["fit"]
            .as_str()
            .is_some_and(|v| ["cover", "contain"].contains(&v))
        || !image["flipX"].is_boolean()
        || !image["flipY"].is_boolean()
    {
        return Err(error("Invalid image transform"));
    }
    let patch = patch.filter(|v| !v.is_null()).ok_or_else(|| {
        WorkError::plain("TypeError", "Cannot convert undefined or null to object")
    })?;
    let defaults = default_image_adjustments();
    for key in spread(patch)?.keys() {
        if !defaults.as_object().unwrap().contains_key(key)
            && ![
                "constructor",
                "toString",
                "valueOf",
                "hasOwnProperty",
                "isPrototypeOf",
                "propertyIsEnumerable",
                "toLocaleString",
                "__defineGetter__",
                "__defineSetter__",
                "__lookupGetter__",
                "__lookupSetter__",
                "__proto__",
            ]
            .contains(&key.as_str())
        {
            return Err(error("Unsupported image adjustment"));
        }
    }
    let mut result = Value::Object(spread(node)?);
    result["image"] = Value::Object(image);
    let nodes = validate_scene_nodes(&json!([result]), &mut ValidationContext::default())?;
    Ok(nodes[0].clone())
}
pub fn call(export: &str, args: &[Value]) -> Result<Value, WorkError> {
    let node = args.first().unwrap_or(&Value::Null);
    if ["adjustImage", "resetImage"].contains(&export) && args.first().is_none_or(Value::is_null) {
        return Err(WorkError::plain(
            "TypeError",
            format!(
                "Cannot read properties of {} (reading 'type')",
                if args.is_empty() { "undefined" } else { "null" }
            ),
        ));
    }
    match export {
        "defaultImageAdjustments" => Ok(default_image_adjustments()),
        "adjustImage" => adjust(node, args.get(1)),
        "resetImage" => adjust(node, Some(&default_image_adjustments())),
        "cropImage" => {
            let crop = args.get(1).unwrap_or(&Value::Null);
            if !["x", "y", "width", "height"]
                .iter()
                .all(|k| crop[k].as_f64().is_some_and(f64::is_finite))
                || crop["x"].as_f64().unwrap() < 0.0
                || crop["y"].as_f64().unwrap() < 0.0
                || crop["width"].as_f64().unwrap() <= 0.0
                || crop["height"].as_f64().unwrap() <= 0.0
                || crop["x"].as_f64().unwrap() + crop["width"].as_f64().unwrap() > 1.000001
                || crop["y"].as_f64().unwrap() + crop["height"].as_f64().unwrap() > 1.000001
            {
                return Err(error("Crop must stay inside original image"));
            }
            adjust(node, Some(&json!({"crop":crop})))
        }
        "imageFilter" => {
            if args.first().is_some_and(Value::is_null) {
                return Err(WorkError::plain(
                    "TypeError",
                    "Cannot read properties of null (reading 'brightness')",
                ));
            }
            let zero = json!(0);
            let one = json!(1);
            let brightness = node
                .get("brightness")
                .filter(|v| truthy(v))
                .unwrap_or(&zero);
            let contrast = node
                .get("contrast")
                .filter(|v| !v.is_null())
                .unwrap_or(&one);
            let saturation = node
                .get("saturation")
                .filter(|v| !v.is_null())
                .unwrap_or(&one);
            Ok(json!(format!(
                "brightness({}) contrast({}) saturate({})",
                js_text(&js_add(&one, brightness)?)?,
                js_text(contrast)?,
                js_text(saturation)?
            )))
        }
        _ => Err(WorkError::unsupported("work-image-operations", export)),
    }
}
