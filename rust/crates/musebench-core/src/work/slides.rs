//! Slide schemas, layouts and immutable edits.
use super::{
    blocks::property,
    json::{js_object_keys, utf16_len},
    scene::{js_number, spread, truthy, validate_scene_nodes_with_assets_option},
    ValidationContext, WorkContext, WorkError,
};
use serde_json::{json, Value};
fn error(s: &str) -> WorkError {
    WorkError::plain("Error", s)
}
fn strict(v: &Value, allowed: &[&str], path: &str) -> Result<(), WorkError> {
    let m = v
        .as_object()
        .ok_or_else(|| error(&format!("{path} must be plain object.")))?;
    for k in js_object_keys(m) {
        if !allowed.contains(&k) {
            return Err(error(&format!("{path}.{k} unrecognized field.")));
        }
    }
    Ok(())
}
fn color(v: &Value) -> bool {
    v.as_str().is_some_and(|s| {
        s.len() == 7 && s.starts_with('#') && s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
    })
}
pub(super) const MAX_SLIDES: usize = 500;
pub fn validate(value: &Value, context: &mut ValidationContext) -> Result<Value, WorkError> {
    validate_impl(value, context, None)
}
fn validate_impl(
    v: &Value,
    ctx: &mut ValidationContext,
    raw_options: Option<&Value>,
) -> Result<Value, WorkError> {
    strict(v, &["width", "height", "slides", "theme"], "slides")?;
    if !["width", "height"]
        .iter()
        .all(|k| v[k].as_f64().is_some_and(|n| (72.0..=10000.0).contains(&n)))
    {
        return Err(error("slides dimensions must be between 72 and 10000."));
    }
    let slides = v["slides"]
        .as_array()
        .filter(|a| !a.is_empty() && a.len() <= MAX_SLIDES)
        .ok_or_else(|| error("slides must contain 1 to 500 slides."))?;
    if raw_options.is_some_and(Value::is_null) {
        return Err(WorkError::plain(
            "TypeError",
            "Cannot read properties of null (reading 'ids')",
        ));
    }
    let invalid_ids = raw_options.and_then(|v| v.get("ids")).is_some_and(truthy);
    let invalid_assets = raw_options
        .and_then(|v| v.get("assetIds"))
        .is_some_and(truthy);
    let mut normalized = Vec::new();
    for (i, s) in slides.iter().enumerate() {
        strict(
            s,
            &["id", "name", "background", "notes", "nodes", "hidden"],
            &format!("slides.{i}"),
        )?;
        let sid = s["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| error("Slide IDs must be unique."))?;
        if invalid_ids {
            return Err(WorkError::plain("TypeError", "ids.has is not a function"));
        }
        if !ctx.ids.insert(sid.into()) {
            return Err(error("Slide IDs must be unique."));
        }
        if !s["name"].as_str().is_some_and(|s| utf16_len(s) <= 240)
            || !s["notes"].as_str().is_some_and(|s| utf16_len(s) <= 100000)
            || !color(&s["background"])
            || s.get("hidden").is_some_and(|v| !v.is_boolean())
        {
            return Err(error("Invalid slide fields."));
        }
        let old = std::mem::replace(&mut ctx.path, format!("slides.{i}.nodes"));
        let nodes = validate_scene_nodes_with_assets_option(&s["nodes"], ctx, invalid_assets);
        ctx.path = old;
        let mut slide = s.clone();
        slide["nodes"] = nodes?;
        normalized.push(slide);
    }
    let mut result = json!({"width":v["width"],"height":v["height"],"slides":normalized});
    if v.get("theme").is_some_and(truthy) {
        let t = &v["theme"];
        strict(
            t,
            &["name", "fontFamily", "accent", "background", "color"],
            "theme",
        )?;
        for k in ["name", "fontFamily", "accent", "background", "color"] {
            if !t[k]
                .as_str()
                .is_some_and(|s| !s.is_empty() && utf16_len(s) <= 120)
            {
                return Err(error("Invalid theme."));
            }
        }
        for k in ["accent", "background", "color"] {
            if !color(&t[k]) {
                return Err(error("Invalid theme color."));
            }
        }
        let font = t["fontFamily"].as_str().unwrap();
        if font.chars().any(|c| "<>;{}\\".contains(c)) || font.to_ascii_lowercase().contains("url(")
        {
            return Err(error("Invalid theme font."));
        }
        result["theme"] = t.clone();
    }
    Ok(result)
}
/// Nonfinite layout geometry is tracked until the caller's source-equivalent validation.
fn layout(
    layout: Option<&Value>,
    width: Option<&Value>,
    height: Option<&Value>,
    ctx: &mut WorkContext,
) -> Result<(Value, bool), WorkError> {
    let layout = layout.cloned().unwrap_or(json!("title"));
    let width = width.cloned().unwrap_or(json!(960));
    let height = height.cloned().unwrap_or(json!(540));
    let id = ctx.take_id()?;
    let mut nodes = vec![];
    let mut nonfinite = false;
    if layout != "blank" {
        let mut text = |title: &str, y: f64, h: f64, size: i64| -> Result<Value, WorkError> {
            // Evaluate the geometry arguments before entering text(), including its ID allocation.
            let x = js_number(&width)? * 0.07;
            let y = js_number(&height)? * y;
            let w = js_number(&width)? * 0.86;
            let h = js_number(&height)? * h;
            nonfinite |= [x, y, w, h].iter().any(|n| !n.is_finite());
            let nid = ctx.take_id()?;
            Ok(
                json!({"id":nid,"type":"text","text":title,"x":x,"y":y,"width":w,"height":h,"rotation":0,"opacity":1,"locked":false,"hidden":false,"style":{"fontFamily":"Arial","fontSize":size,"color":"#172033"}}),
            )
        };
        nodes.push(text(
            if layout == "section" {
                "Section title"
            } else {
                "Slide title"
            },
            0.15,
            0.2,
            if layout == "section" { 48 } else { 40 },
        )?);
        if layout == "content" {
            nodes.push(text("Add your content", 0.4, 0.45, 24)?);
        }
    }
    Ok((
        json!({"id":id,"name":"Untitled slide","background":"#FFFFFF","notes":"","nodes":nodes}),
        nonfinite,
    ))
}
pub fn create(options: Option<&Value>, context: &mut WorkContext) -> Result<Value, WorkError> {
    if options.is_some_and(Value::is_null) {
        return Err(WorkError::plain(
            "TypeError",
            "Cannot read properties of null (reading 'width')",
        ));
    }
    let width = options
        .and_then(|v| v.get("width"))
        .cloned()
        .unwrap_or(json!(960));
    let height = options
        .and_then(|v| v.get("height"))
        .cloned()
        .unwrap_or(json!(540));
    let (s, _) = layout(Some(&json!("title")), Some(&width), Some(&height), context)?;
    validate(
        &json!({"width":width,"height":height,"slides":[s],"theme":{"name":"Classic","fontFamily":"Arial","accent":"#5168E8","background":"#FFFFFF","color":"#172033"}}),
        &mut ValidationContext::default(),
    )
}
fn splice_index(v: Option<&Value>, len: usize) -> Result<usize, WorkError> {
    let n = v
        .filter(|v| !v.is_null())
        .map(js_number)
        .transpose()?
        .unwrap_or(len as f64);
    let n = if n.is_nan() { 0.0 } else { n.trunc() };
    Ok(if n < 0.0 {
        (len as f64 + n).max(0.0) as usize
    } else {
        n.min(len as f64) as usize
    })
}
fn apply(input: &Value, op: Option<&Value>, ctx: &mut WorkContext) -> Result<Value, WorkError> {
    let mut data = validate(input, &mut ValidationContext::default())?;
    let sid = property(op, "slideId")?;
    let index = data["slides"]
        .as_array()
        .unwrap()
        .iter()
        .position(|s| Some(&s["id"]) == sid);
    let op = op.unwrap();
    let typ = op["type"].as_str().unwrap_or("");
    if !["addSlide", "setTheme", "resizeDeck"].contains(&typ) && index.is_none() {
        return Err(error("Slide not found."));
    }
    match typ {
        "addSlide" => {
            let (s, _) = layout(
                op.get("layout"),
                Some(&data["width"]),
                Some(&data["height"]),
                ctx,
            )?;
            let at = splice_index(op.get("index"), data["slides"].as_array().unwrap().len())?;
            data["slides"].as_array_mut().unwrap().insert(at, s);
        }
        "duplicateSlide" => {
            let i = index.unwrap();
            let mut copy = data["slides"][i].clone();
            copy["id"] = json!(ctx.take_id()?);
            for n in copy["nodes"].as_array_mut().unwrap() {
                n["id"] = json!(ctx.take_id()?);
                n.as_object_mut().unwrap().shift_remove("groupId");
            }
            data["slides"].as_array_mut().unwrap().insert(i + 1, copy);
        }
        "deleteSlide" => {
            let list = data["slides"].as_array_mut().unwrap();
            if list.len() == 1 {
                return Err(error("Keep at least one slide."));
            }
            list.remove(index.unwrap());
        }
        "moveSlide" => {
            let list = data["slides"].as_array_mut().unwrap();
            let to = op["index"]
                .as_f64()
                .filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n < list.len() as f64)
                .ok_or_else(|| error("Invalid slide position."))? as usize;
            let s = list.remove(index.unwrap());
            list.insert(to, s);
        }
        "setNotes" | "renameSlide" | "setBackground" | "replaceNodes" | "setSlideHidden" => {
            let k = match typ {
                "setNotes" => "notes",
                "renameSlide" => "name",
                "setBackground" => "background",
                "setSlideHidden" => "hidden",
                _ => "nodes",
            };
            data["slides"][index.unwrap()][k] = op[k].clone();
        }
        "setTheme" => {
            data["theme"] = op["theme"].clone();
            for s in data["slides"].as_array_mut().unwrap() {
                s["background"] = property(op.get("theme"), "background")?
                    .cloned()
                    .unwrap_or(Value::Null);
                for n in s["nodes"].as_array_mut().unwrap() {
                    let mut style = spread(&n["style"])?;
                    let font = property(op.get("theme"), "fontFamily")?;
                    if let Some(font) = font {
                        style.insert("fontFamily".into(), font.clone());
                    } else {
                        style.shift_remove("fontFamily");
                    }
                    if n["type"] == "text" {
                        if let Some(color) = property(op.get("theme"), "color")? {
                            style.insert("color".into(), color.clone());
                        } else {
                            style.shift_remove("color");
                        }
                    }
                    n["style"] = Value::Object(style);
                }
            }
        }
        "resizeDeck" => {
            data["width"] = op["width"].clone();
            data["height"] = op["height"].clone();
        }
        _ => return Err(error("Unsupported slide operation.")),
    }
    validate(&data, &mut ValidationContext::default())
}
pub fn call(export: &str, args: &[Value], context: &mut WorkContext) -> Result<Value, WorkError> {
    match export {
        "validateSlidesData" => validate_impl(
            args.first().unwrap_or(&Value::Null),
            &mut ValidationContext::default(),
            args.get(1),
        ),
        "createSlidesData" => create(args.first(), context),
        "slideLayout" => {
            let (v, nonfinite) = layout(args.first(), args.get(1), args.get(2), context)?;
            if nonfinite {
                Err(WorkError::plain(
                    "UnsupportedWorkBoundary",
                    "slideLayout produces nonfinite geometry.",
                ))
            } else {
                Ok(v)
            }
        }
        "applySlideOperation" => apply(args.first().unwrap_or(&Value::Null), args.get(1), context),
        _ => Err(WorkError::unsupported("work-slides-schema", export)),
    }
}

#[cfg(test)]
mod hidden_slide_tests {
    use super::*;
    #[test]
    fn optional_hidden_flag_is_preserved_and_strict() {
        let mut data=json!({"width":960,"height":540,"slides":[{"id":"s","name":"Hidden","background":"#ffffff","notes":"note","nodes":[],"hidden":true}]});
        assert_eq!(validate(&data,&mut ValidationContext::default()).unwrap()["slides"][0]["hidden"],true);
        data["slides"][0]["hidden"]=json!("true");
        assert!(validate(&data,&mut ValidationContext::default()).is_err());
        data["slides"][0].as_object_mut().unwrap().remove("hidden");
        assert!(validate(&data,&mut ValidationContext::default()).is_ok());
    }
}
