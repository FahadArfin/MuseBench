//! Shared Work scene/design validation and immutable geometry operations.
use super::{
    document::{array, boolean, fail, id, number, object, one, string},
    json::js_object_keys,
    ValidationContext, WorkContext, WorkError,
};
use serde_json::{json, Map, Value};

#[path = "scene_curves.rs"]
pub mod curves;

#[path = "scene_presets.rs"]
pub mod presets;

pub(crate) fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}
pub(crate) fn js_text(v: &Value) -> Result<String, WorkError> {
    super::document::path_argument(v)
}
pub(crate) fn js_number(v: &Value) -> Result<f64, WorkError> {
    Ok(match v {
        Value::Null => 0.0,
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Value::Number(n) => n.as_f64().ok_or_else(|| {
            WorkError::plain("UnsupportedWorkBoundary", "Scene number cannot be represented as a finite native number.")
        })?,
        Value::String(s) => {
            let s = s.trim_matches(super::document::js_whitespace);
            if s.is_empty() {
                0.0
            } else if ["Infinity", "+Infinity"].contains(&s) {
                f64::INFINITY
            } else if s == "-Infinity" {
                f64::NEG_INFINITY
            } else if s.len() > 2
                && s.get(..2)
                    .is_some_and(|p| ["0x", "0X", "0o", "0O", "0b", "0B"].contains(&p))
            {
                let radix = match s.as_bytes()[1] {
                    b'x' | b'X' => 16,
                    b'o' | b'O' => 8,
                    _ => 2,
                };
                if s[2..].chars().all(|c| c.is_digit(radix)) {
                    s[2..].chars().fold(0.0, |n, c| {
                        n * radix as f64 + c.to_digit(radix).unwrap() as f64
                    })
                } else {
                    f64::NAN
                }
            } else if s
                .bytes()
                .all(|b| b.is_ascii_digit() || b"+-.eE".contains(&b))
            {
                s.parse().unwrap_or(f64::NAN)
            } else {
                f64::NAN
            }
        }
        _ => return js_number(&Value::String(js_text(v)?)),
    })
}
pub(crate) fn js_add(a: &Value, b: &Value) -> Result<Value, WorkError> {
    let a = if a.is_object() || a.is_array() {
        Value::String(js_text(a)?)
    } else {
        a.clone()
    };
    let b = if b.is_object() || b.is_array() {
        Value::String(js_text(b)?)
    } else {
        b.clone()
    };
    if a.is_string() || b.is_string() {
        Ok(json!(format!("{}{}", js_text(&a)?, js_text(&b)?)))
    } else {
        Ok(json!(js_number(&a)? + js_number(&b)?))
    }
}
/// Object.keys needs UTF-16 indices, not the corresponding (possibly lone-surrogate)
/// string values. Keep key enumeration separate from JSON value materialization.
fn enumerable_keys(value: &Value) -> Vec<String> {
    match value {
        Value::Object(map) => js_object_keys(map).into_iter().map(str::to_owned).collect(),
        Value::Array(values) => (0..values.len()).map(|i| i.to_string()).collect(),
        Value::String(text) => (0..super::json::utf16_len(text))
            .map(|i| i.to_string())
            .collect(),
        _ => Vec::new(),
    }
}
pub(crate) fn spread(value: &Value) -> Result<Map<String, Value>, WorkError> {
    match value {
        Value::Object(m) => Ok(m.clone()),
        Value::Array(a) => Ok(a
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect()),
        Value::String(s) => {
            if s.chars().any(|c| c.len_utf16() > 1) {
                return Err(WorkError::plain(
                    "UnsupportedWorkBoundary",
                    "Object spread splits a UTF-16 surrogate pair.",
                ));
            }
            Ok(s.chars()
                .enumerate()
                .map(|(i, c)| (i.to_string(), json!(c.to_string())))
                .collect())
        }
        _ => Ok(Map::new()),
    }
}
fn color(v: &Value, path: &str) -> Result<Value, WorkError> {
    string(v, path, 128, true)?;
    let s = v.as_str().unwrap();
    if !safe_paint(s) {
        return Err(fail(path, "expected safe color"));
    }
    Ok(v.clone())
}
pub(super) fn safe_paint(s: &str) -> bool {
    if let Some(hex) = s.strip_prefix('#') {
        (3..=8).contains(&hex.len()) && hex.bytes().all(|b| b.is_ascii_hexdigit())
    } else if (1..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic()) {
        true
    } else {
        let lower = s.to_ascii_lowercase();
        ["rgb(", "rgba(", "hsl(", "hsla("].iter().any(|p| {
            lower
                .strip_prefix(p)
                .and_then(|v| v.strip_suffix(')'))
                .is_some_and(|v| {
                    !v.is_empty()
                        && v.chars().all(|c| {
                            c.is_ascii_digit()
                                || super::document::js_whitespace(c)
                                || ".,%+-".contains(c)
                        })
                })
        })
    }
}
fn style(v: &Value, path: &str) -> Result<Value, WorkError> {
    object(
        v,
        path,
        &[
            "fill",
            "stroke",
            "strokeWidth",
            "strokeDash",
            "fontFamily",
            "fontSize",
            "fontWeight",
            "fontStyle",
            "textAlign",
            "color",
            "numbering",
        ],
    )?;
    let mut o = Map::new();
    for k in ["fill", "stroke", "color"] {
        if let Some(v) = v.get(k) {
            o.insert(k.into(), color(v, &format!("{path}.{k}"))?);
        }
    }
    if let Some(v) = v.get("strokeDash") {
        o.insert("strokeDash".into(), one(v, &["solid", "dash", "dot", "dashDot"], &format!("{path}.strokeDash"))?);
    }
    for (k, min, max) in [("strokeWidth", 0.0, 1000.0), ("fontSize", 1.0, 2000.0)] {
        if let Some(v) = v.get(k) {
            o.insert(k.into(), number(v, &format!("{path}.{k}"), min, max)?);
        }
    }
    if let Some(v) = v.get("fontFamily") {
        let p = format!("{path}.fontFamily");
        let f = string(v, &p, 200, true)?;
        let text = f.as_str().unwrap();
        if text.chars().any(|c| "<>;{}\\".contains(c)) || text.to_ascii_lowercase().contains("url(")
        {
            return Err(fail(&p, "unsafe font family"));
        }
        o.insert("fontFamily".into(), f);
    }
    if let Some(v) = v.get("fontWeight") {
        let p = format!("{path}.fontWeight");
        o.insert(
            "fontWeight".into(),
            if v.is_number() {
                number(v, &p, 1.0, 1000.0)?
            } else {
                one(v, &["normal", "bold"], &p)?
            },
        );
    }
    for (k, choices) in [
        ("fontStyle", &["normal", "italic"][..]),
        ("textAlign", &["left", "center", "right", "justify"][..]),
    ] {
        if let Some(v) = v.get(k) {
            o.insert(k.into(), one(v, choices, &format!("{path}.{k}"))?);
        }
    }
    if let Some(n) = v.get("numbering") {
        let p = format!("{path}.numbering");
        object(n, &p, &["format", "start", "levels"])?;
        let mut numbering = list_style(n, &p)?;
        if let Some(raw) = n.get("levels") {
            let levels = raw.as_array().filter(|a| (1..=8).contains(&a.len()))
                .ok_or_else(|| fail(&p, "expected one to eight nested numbering levels"))?;
            if numbering["format"] == "none" {
                return Err(fail(&p, "nested lists need a numbered parent"));
            }
            let mut checked = Vec::with_capacity(levels.len());
            for (index, level) in levels.iter().enumerate() {
                let at = format!("{p}.levels[{index}]");
                object(level, &at, &["format", "start"])?;
                let child = list_style(level, &at)?;
                if child["format"] == "none" {
                    return Err(fail(&at, "nested numbering needs a format"));
                }
                checked.push(child);
            }
            numbering["levels"] = Value::Array(checked);
        }
        o.insert("numbering".into(), numbering);
    }
    Ok(Value::Object(o))
}

fn list_style(n: &Value, path: &str) -> Result<Value, WorkError> {
    let format = one(&n["format"], NUMBERING_FORMATS, &format!("{path}.format"))?;
    let start = number(&n["start"], &format!("{path}.start"), 1., 32767.)?;
    let Some(start) = start.as_f64().filter(|v| v.fract() == 0.) else {
        return Err(fail(path, "numbering start must be an integer"));
    };
    Ok(json!({"format":format,"start":start as u32}))
}

pub const NUMBERING_FORMATS: &[&str] = &[
    "none", "decimal", "decimalParen", "decimalBoth",
    "alphaLcPeriod", "alphaUcPeriod", "romanLcPeriod", "romanUcPeriod",
];

fn list_ordinal(format: &str, mut number: u64) -> String {
    let mut word = String::new();
    match format {
        "alphaLcPeriod" | "alphaUcPeriod" => {
            while number > 0 {
                number -= 1;
                word.insert(0, char::from(b'A' + (number % 26) as u8));
                number /= 26;
            }
        }
        "romanLcPeriod" | "romanUcPeriod" if number <= 3999 => {
            for (value, symbol) in [
                (1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"),
                (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"),
                (5, "V"), (4, "IV"), (1, "I"),
            ] {
                while number >= value {
                    number -= value;
                    word.push_str(symbol);
                }
            }
        }
        _ => return number.to_string(),
    }
    if matches!(format, "alphaLcPeriod" | "romanLcPeriod") {
        word.make_ascii_lowercase();
    }
    word
}

/// Only explicitly nested lists interpret leading tabs as indentation.
/// A parent's next paragraph restarts all of its child counters.
pub struct ListLine<'a> {
    pub level: usize,
    pub text: &'a str,
    pub format: &'a str,
    pub number: u64,
    pub restart: bool,
}

pub fn list_lines<'a>(text: &'a str, numbering: &'a Value) -> impl Iterator<Item = ListLine<'a>> {
    let children = numbering["levels"].as_array().map_or(&[][..], Vec::as_slice);
    let mut counters = [0u64; 9];
    let mut depth = 0;
    text.split('\n').map(move |line| {
        let level = line.bytes().take(depth.min(children.len()).min(8))
            .take_while(|&b| b == b'\t').count();
        depth = level + 1;
        counters[depth..].fill(0);
        let style = if level == 0 { numbering } else { &children[level - 1] };
        let start = style["start"].as_u64().filter(|n| (1..=32767).contains(n)).unwrap_or(1);
        let restart = counters[level] == 0;
        let number = if restart { start } else { counters[level].saturating_add(1) };
        counters[level] = number;
        ListLine { level, text: &line[level..], format: style["format"].as_str().unwrap_or("none"), number, restart }
    })
}

/// Display labels are derived from paragraphs, so editing text preserves numbering.
pub fn numbered_text(node: &Value) -> String {
    let text = node["text"].as_str().unwrap_or("");
    let n = &node["style"]["numbering"];
    let format = n["format"].as_str().unwrap_or("none");
    if format == "none" || !NUMBERING_FORMATS.contains(&format) {
        return text.to_owned();
    }
    list_lines(text, n).map(|item| {
        let indent = "  ".repeat(item.level);
        let number = item.number;
        let line = item.text;
        match item.format {
            "decimalParen" => format!("{indent}{number}) {line}"),
            "decimalBoth" => format!("{indent}({number}) {line}"),
            format => format!("{indent}{}. {line}", list_ordinal(format, number)),
        }
    }).collect::<Vec<_>>().join("\n")
}
fn image(v: &Value, path: &str) -> Result<Value, WorkError> {
    object(
        v,
        path,
        &[
            "crop",
            "brightness",
            "contrast",
            "saturation",
            "flipX",
            "flipY",
            "mask",
            "fit",
        ],
    )?;
    let mut o = Map::new();
    if let Some(c) = v.get("crop") {
        let p = format!("{path}.crop");
        object(c, &p, &["x", "y", "width", "height"])?;
        let mut crop = Map::new();
        for k in ["x", "y", "width", "height"] {
            crop.insert(
                k.into(),
                number(
                    &c[k],
                    &format!("{p}.{k}"),
                    if k == "width" || k == "height" {
                        f64::EPSILON
                    } else {
                        0.0
                    },
                    1.0,
                )?,
            );
        }
        if crop["x"].as_f64().unwrap() + crop["width"].as_f64().unwrap() > 1.000000001
            || crop["y"].as_f64().unwrap() + crop["height"].as_f64().unwrap() > 1.000000001
        {
            return Err(fail(&p, "crop exceeds image"));
        }
        o.insert("crop".into(), Value::Object(crop));
    }
    for k in ["brightness", "contrast", "saturation"] {
        if let Some(v) = v.get(k) {
            o.insert(
                k.into(),
                number(
                    v,
                    &format!("{path}.{k}"),
                    if k == "brightness" { -1.0 } else { 0.0 },
                    if k == "brightness" { 1.0 } else { 2.0 },
                )?,
            );
        }
    }
    for k in ["flipX", "flipY"] {
        if let Some(v) = v.get(k) {
            o.insert(k.into(), boolean(v, &format!("{path}.{k}"))?);
        }
    }
    for (k, choices) in [
        ("mask", &["none", "ellipse", "rounded"][..]),
        ("fit", &["cover", "contain"][..]),
    ] {
        if let Some(v) = v.get(k) {
            o.insert(k.into(), one(v, choices, &format!("{path}.{k}"))?);
        }
    }
    Ok(Value::Object(o))
}
// JSON cannot carry Set instances. Absent options use the native context sets;
// explicit falsy ids disable uniqueness, while truthy JSON substitutes fail lazily,
// at the same .has call as the source rather than being silently ignored.
#[derive(Default)]
struct ValidationOptions {
    skip_ids: bool,
    invalid_ids: bool,
    invalid_assets: bool,
}
fn scene_id(
    value: &Value,
    path: &str,
    ctx: &mut ValidationContext,
    options: &ValidationOptions,
) -> Result<Value, WorkError> {
    if options.invalid_ids {
        id(value, path, None)?;
        return Err(WorkError::plain("TypeError", "ids.has is not a function"));
    }
    id(
        value,
        path,
        if options.skip_ids {
            None
        } else {
            Some(&mut ctx.ids)
        },
    )
}
pub(crate) fn call_validator(export: &str, args: &[Value]) -> Result<Value, WorkError> {
    let raw = args.get(1);
    if raw.is_some_and(Value::is_null) {
        return Err(WorkError::plain("TypeError","Cannot destructure property 'assetIds' of '(intermediate value)(intermediate value)(intermediate value)' as it is null."));
    }
    let raw_ids = raw.and_then(|v| v.get("ids"));
    let options = ValidationOptions {
        skip_ids: raw_ids.is_some_and(|v| !truthy(v)),
        invalid_ids: raw_ids.is_some_and(truthy),
        invalid_assets: raw.and_then(|v| v.get("assetIds")).is_some_and(truthy),
    };
    let mut ctx = ValidationContext::default();
    let value = args.first().unwrap_or(&Value::Null);
    if export == "validateDesignData" {
        return validate_design_impl(value, &mut ctx, &options);
    }
    // For an empty valid array the path is never interpolated/coerced by JS.
    if value.as_array().is_some_and(Vec::is_empty) {
        return Ok(json!([]));
    }
    ctx.path = match raw.and_then(|v| v.get("path")) {
        Some(v) => js_text(v)?,
        None => "nodes".into(),
    };
    validate_nodes_impl(value, &mut ctx, &options)
}
fn scene_node(
    v: &Value,
    path: &str,
    ctx: &mut ValidationContext,
    options: &ValidationOptions,
) -> Result<Value, WorkError> {
    object(
        v,
        path,
        &[
            "id", "type", "x", "y", "width", "height", "rotation", "opacity", "locked", "hidden",
            "groupId", "text", "assetId", "style", "shape", "chart", "table", "image", "curve", "richText",
        ],
    )?;
    let mut o = Map::new();
    o.insert(
        "id".into(),
        scene_id(&v["id"], &format!("{path}.id"), ctx, options)?,
    );
    o.insert(
        "type".into(),
        one(
            &v["type"],
            &["text", "shape", "image", "chart", "table"],
            &format!("{path}.type"),
        )?,
    );
    for (k, min, max) in [
        ("x", -100000.0, 100000.0),
        ("y", -100000.0, 100000.0),
        ("width", f64::EPSILON, 32768.0),
        ("height", f64::EPSILON, 32768.0),
        ("rotation", -360000.0, 360000.0),
        ("opacity", 0.0, 1.0),
    ] {
        o.insert(k.into(), number(&v[k], &format!("{path}.{k}"), min, max)?);
    }
    for k in ["locked", "hidden"] {
        o.insert(k.into(), boolean(&v[k], &format!("{path}.{k}"))?);
    }
    if let Some(v) = v.get("groupId") {
        o.insert("groupId".into(), id(v, &format!("{path}.groupId"), None)?);
    }
    if let Some(v) = v.get("text") {
        o.insert(
            "text".into(),
            string(v, &format!("{path}.text"), 100000, false)?,
        );
    }
    if let Some(v) = v.get("assetId") {
        let p = format!("{path}.assetId");
        o.insert("assetId".into(), id(v, &p, None)?);
        if options.invalid_assets {
            return Err(WorkError::plain(
                "TypeError",
                "ctx.assetIds.has is not a function",
            ));
        }
        if ctx
            .asset_ids
            .as_ref()
            .is_some_and(|ids| !ids.contains(v.as_str().unwrap()))
        {
            return Err(fail(&p, "dangling asset reference"));
        }
    }
    if o["type"] == "image" && !o.contains_key("assetId") {
        return Err(fail(
            &format!("{path}.assetId"),
            "image requires asset reference",
        ));
    }
    if let Some(v) = v.get("style") {
        o.insert("style".into(), style(v, &format!("{path}.style"))?);
    }
    // Retain imported run formatting as bounded, validated export metadata.
    // An edited text, style or opacity can still retain this snapshot. Consumers
    // must check the snapshot before using its runs.
    if let Some(rich) = v.get("richText") {
        let p = format!("{path}.richText");
        if o["type"] != "text" {
            return Err(fail(&p, "rich text requires a text node"));
        }
        object(rich, &p, &["baseStyle", "baseOpacity", "runs", "source", "parts"])?;
        let base = style(&rich["baseStyle"], &format!("{p}.baseStyle"))?;
        let opacity = number(&rich["baseOpacity"], &format!("{p}.baseOpacity"), 0., 1.)?;
        let runs = array(&rich["runs"], &format!("{p}.runs"), 256)?;
        if runs.is_empty() { return Err(fail(&p, "empty rich text")); }
        let mut normalized = Vec::with_capacity(runs.len());
        let mut length = 0usize;
        for (i, run) in runs.iter().enumerate() {
            let q = format!("{p}.runs.{i}");
            object(run, &q, &["text", "style"])?;
            let text = string(&run["text"], &format!("{q}.text"), 100000, false)?;
            length = length.saturating_add(super::json::utf16_len(text.as_str().unwrap()));
            if length > 100000 { return Err(fail(&p, "rich text exceeds size limit")); }
            normalized.push(json!({"text":text,"style":style(&run["style"], &format!("{q}.style"))?}));
        }
        let mut saved = json!({"baseStyle":base,"baseOpacity":opacity,"runs":normalized});
        if rich.get("source").is_some() || rich.get("parts").is_some() {
            let source = &rich["source"];
            if source.get("richText").is_some() || source["type"] != "text" {
                return Err(fail(&p, "invalid rich text source"));
            }
            let source = scene_node(source, &format!("{p}.source"), &mut ValidationContext::default(), &ValidationOptions::default())?;
            let parts = array(&rich["parts"], &format!("{p}.parts"), 256)?;
            if parts.len() < 2 || parts.iter().any(|v| !v.as_str().is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))) {
                return Err(fail(&p, "invalid rich text parts"));
            }
            saved["source"] = source;
            saved["parts"] = Value::Array(parts.to_vec());
        }
        o.insert("richText".into(), saved);
    }
    if let Some(v) = v.get("shape") {
        o.insert(
            "shape".into(),
            one(v, &["rect", "ellipse", "line", "diamond", "hexagon", "octagon", "roundRect"], &format!("{path}.shape"))?,
        );
    }
    if let Some(curve) = v.get("curve") {
        let p = format!("{path}.curve");
        if o["type"] != "shape" || o.get("shape").is_none_or(|s| s != "line") {
            return Err(fail(&p, "curves require a line shape"));
        }
        let points = array(curve, &p, curves::MAX_POINTS)?;
        if points.len() < 4 || (points.len() - 1) % 3 != 0 {
            return Err(fail(&p, "expected a start and complete cubic segments"));
        }
        for (i, point) in points.iter().enumerate() {
            let q = format!("{p}.{i}");
            let pair = array(point, &q, 2)?;
            if pair.len() != 2 { return Err(fail(&q, "expected two coordinates")); }
            for (j, value) in pair.iter().enumerate() {
                number(value, &format!("{q}.{j}"), 0., 1.)?;
            }
        }
        o.insert("curve".into(), curve.clone());
    }
    if let Some(v) = v.get("image") {
        let p = format!("{path}.image");
        if o["type"] != "image" {
            return Err(fail(&p, "image adjustments require image node"));
        }
        o.insert("image".into(), image(v, &p)?);
    }
    if let Some(c) = v.get("chart") {
        let p = format!("{path}.chart");
        // Extended Office charts use the same bounds and series contract in
        // documents and slides. Keep existing slide-only numeric limits for
        // legacy charts that do not use the Office extensions.
        if crate::work::blocks::has_chart_series_metadata(c) {
            super::blocks::validate_chart(c, &p)?;
            o.insert("chart".into(), c.clone());
        } else {
            object(c, &p, &["type", "labels", "values", "title"])?;
            let typ = one(&c["type"], &["bar", "horizontalBar", "line"], &format!("{p}.type"))?;
            let labels = array(&c["labels"], &format!("{p}.labels"), 1000)?
                .iter()
                .enumerate()
                .map(|(i, v)| string(v, &format!("{p}.labels.{i}"), 1000, false))
                .collect::<Result<Vec<_>, _>>()?;
            let values = array(&c["values"], &format!("{p}.values"), 1000)?
                .iter()
                .enumerate()
                .map(|(i, v)| number(v, &format!("{p}.values.{i}"), -1e100, 1e100))
                .collect::<Result<Vec<_>, _>>()?;
            if labels.is_empty() || labels.len() != values.len() {
                return Err(fail(&p, "labels and values must match"));
            }
            let mut chart = json!({"type":typ,"labels":labels,"values":values});
            if let Some(v) = c.get("title") {
                chart["title"] = string(v, &format!("{p}.title"), 1000, false)?;
            }
            o.insert("chart".into(), chart);
        }
    }
    if let Some(t) = v.get("table") {
        let p = format!("{path}.table");
        object(t, &p, &["columns", "rows"])?;
        let columns = array(&t["columns"], &format!("{p}.columns"), 100)?
            .iter()
            .enumerate()
            .map(|(i, v)| string(v, &format!("{p}.columns.{i}"), 1000, false))
            .collect::<Result<Vec<_>, _>>()?;
        if columns.is_empty() {
            return Err(fail(&p, "empty columns"));
        }
        let rows = array(&t["rows"], &format!("{p}.rows"), 1000)?
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let row = array(row, &format!("{p}.rows.{i}"), columns.len())?;
                if row.len() != columns.len() {
                    return Err(fail(&p, "ragged row"));
                }
                row.iter()
                    .enumerate()
                    .map(|(j, v)| {
                        let path = format!("{p}.rows.{i}.{j}");
                        if v.is_number() {
                            number(v, &path, -1e100, 1e100)
                        } else {
                            string(v, &path, 10000, false)
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .collect::<Result<Vec<_>, _>>()?;
        o.insert("table".into(), json!({"columns":columns,"rows":rows}));
    }
    for typ in ["chart", "table"] {
        if o["type"] == typ && !o.contains_key(typ) {
            return Err(fail(
                &format!("{path}.{typ}"),
                &format!("{typ} node requires {typ}"),
            ));
        }
    }
    Ok(Value::Object(o))
}
pub fn validate_scene_nodes(
    value: &Value,
    context: &mut ValidationContext,
) -> Result<Value, WorkError> {
    let old = context.path.clone();
    if context.path.is_empty() {
        context.path = "nodes".into();
    }
    let result = validate_nodes_impl(value, context, &ValidationOptions::default());
    context.path = old;
    result
}
/// Slides share global IDs but direct JSON options can carry an invalid asset Set.
pub(crate) fn validate_scene_nodes_with_assets_option(
    value: &Value,
    context: &mut ValidationContext,
    invalid_assets: bool,
) -> Result<Value, WorkError> {
    validate_nodes_impl(
        value,
        context,
        &ValidationOptions {
            invalid_assets,
            ..ValidationOptions::default()
        },
    )
}
fn validate_nodes_impl(
    value: &Value,
    context: &mut ValidationContext,
    options: &ValidationOptions,
) -> Result<Value, WorkError> {
    let path = context.path.clone();
    let nodes = array(value, &path, 2000)?
        .iter()
        .enumerate()
        .map(|(i, n)| scene_node(n, &format!("{path}.{i}"), context, options))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Value::Array(nodes))
}
pub fn validate_design_data(
    value: &Value,
    context: &mut ValidationContext,
) -> Result<Value, WorkError> {
    validate_design_impl(value, context, &ValidationOptions::default())
}
fn validate_design_impl(
    value: &Value,
    context: &mut ValidationContext,
    options: &ValidationOptions,
) -> Result<Value, WorkError> {
    object(value, "data", &["artboards", "activeArtboardId"])?;
    let mut boards = Vec::new();
    let mut count = 0;
    for (i, b) in array(&value["artboards"], "data.artboards", 100)?
        .iter()
        .enumerate()
    {
        let p = format!("data.artboards.{i}");
        object(
            b,
            &p,
            &[
                "id",
                "name",
                "width",
                "height",
                "background",
                "nodes",
                "margin",
                "safeArea",
            ],
        )?;
        let mut o = Map::new();
        o.insert(
            "id".into(),
            scene_id(&b["id"], &format!("{p}.id"), context, options)?,
        );
        o.insert(
            "name".into(),
            string(&b["name"], &format!("{p}.name"), 240, true)?,
        );
        for k in ["width", "height"] {
            o.insert(k.into(), number(&b[k], &format!("{p}.{k}"), 1.0, 32768.0)?);
        }
        o.insert(
            "background".into(),
            color(&b["background"], &format!("{p}.background"))?,
        );
        let old = std::mem::replace(&mut context.path, format!("{p}.nodes"));
        let nodes = validate_nodes_impl(&b["nodes"], context, options);
        context.path = old;
        let nodes = nodes?;
        count += nodes.as_array().unwrap().len();
        o.insert("nodes".into(), nodes);
        for k in ["margin", "safeArea"] {
            if let Some(v) = b.get(k) {
                let max = o["width"]
                    .as_f64()
                    .unwrap()
                    .min(o["height"].as_f64().unwrap())
                    / 2.0;
                o.insert(k.into(), number(v, &format!("{p}.{k}"), 0.0, max)?);
            }
        }
        boards.push(Value::Object(o));
    }
    if boards.is_empty() || count > 10000 {
        return Err(fail("data.artboards", "artboard/node limit exceeded"));
    }
    let mut out = json!({"artboards":boards});
    if let Some(v) = value.get("activeArtboardId") {
        out["activeArtboardId"] = id(v, "data.activeArtboardId", None)?;
        if !out["artboards"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| b["id"] == *v)
        {
            return Err(fail("data.activeArtboardId", "missing artboard"));
        }
    }
    Ok(out)
}
fn error(message: &str) -> WorkError {
    WorkError::plain("Error", message)
}
fn checked(node: Value) -> Result<Value, WorkError> {
    for k in ["x", "y", "width", "height", "rotation", "opacity"] {
        if !node[k].as_f64().is_some_and(f64::is_finite) {
            return Err(error(&format!("Invalid {k}")));
        }
    }
    if node["width"].as_f64().unwrap() <= 0.0
        || node["height"].as_f64().unwrap() <= 0.0
        || !(0.0..=1.0).contains(&node["opacity"].as_f64().unwrap())
    {
        return Err(error("Invalid scene geometry"));
    }
    Ok(node)
}
fn selected(ids: Option<&Value>, node: &Value) -> Result<bool, WorkError> {
    // JS obtains ids.includes first, then evaluates node.id, then checks callability.
    // Only a missing/null receiver fails before evaluating the argument.
    if node.is_null() && ids.is_some_and(|v| !v.is_null()) {
        return Err(WorkError::plain(
            "TypeError",
            "Cannot read properties of null (reading 'id')",
        ));
    }
    match ids {
        Some(Value::Array(ids)) => Ok(node.get("id").is_some_and(|id| ids.iter().any(|v| v == id))),
        Some(Value::String(ids)) => Ok(ids.contains(
            &node
                .get("id")
                .map(js_text)
                .transpose()?
                .unwrap_or_else(|| "undefined".into()),
        )),
        Some(Value::Null) => Err(WorkError::plain(
            "TypeError",
            "Cannot read properties of null (reading 'includes')",
        )),
        None => Err(WorkError::plain(
            "TypeError",
            "Cannot read properties of undefined (reading 'includes')",
        )),
        _ => Err(WorkError::plain(
            "TypeError",
            "ids.includes is not a function",
        )),
    }
}
fn prop_number(n: &Value, k: &str) -> Result<f64, WorkError> {
    n.get(k)
        .map(js_number)
        .transpose()
        .map(|v| v.unwrap_or(f64::NAN))
}
fn extent(node: &Value, coordinate: &str, dimension: &str) -> Result<f64, WorkError> {
    let (Some(a), Some(b)) = (node.get(coordinate), node.get(dimension)) else {
        return Ok(f64::NAN);
    };
    if a.is_number() && b.is_number() {
        return Ok(js_number(a)? + js_number(b)?);
    }
    js_number(&js_add(a, b)?)
}
pub fn call(export: &str, args: &[Value], context: &mut WorkContext) -> Result<Value, WorkError> {
    if export == "resizeArtboard" {
        let width = args.get(1).and_then(Value::as_f64);
        let height = args.get(2).and_then(Value::as_f64);
        if !width.is_some_and(|n| n.is_finite() && n > 0.0 && n <= 16384.0)
            || !height.is_some_and(|n| n.is_finite() && n > 0.0 && n <= 16384.0)
        {
            return Err(error("Artboard dimensions must be 1-16384"));
        }
        let board = args.first().unwrap_or(&Value::Null);
        if board.is_null() {
            return Err(WorkError::plain(
                "TypeError",
                format!(
                    "Cannot read properties of {} (reading 'nodes')",
                    if args.is_empty() { "undefined" } else { "null" }
                ),
            ));
        }
        // Source cloning/spreading JSON cannot fail. Delay native representation checks
        // until the source's node validation has had its turn to produce an error.
        let nodes = validate_scene_nodes(&board["nodes"], &mut ValidationContext::default())?;
        let mut next = Value::Object(spread(board)?);
        next["width"] = args[1].clone();
        next["height"] = args[2].clone();
        next["nodes"] = nodes;
        for k in ["margin", "safeArea"] {
            if let Some(v) = next.get(k) {
                let original = js_number(v)?;
                let adjusted = if original.is_nan() {
                    f64::NAN
                } else {
                    original.min(width.unwrap().min(height.unwrap()) / 2.0)
                };
                if !adjusted.is_finite() {
                    return Err(WorkError::plain(
                        "UnsupportedWorkBoundary",
                        "Scene resize produced a non-finite margin or safeArea.",
                    ));
                }
                next[k] = json!(adjusted);
            }
        }
        return Ok(next);
    }
    if ![
        "editScene",
        "duplicateSceneNodes",
        "alignScene",
        "reorderScene",
        "groupScene",
        "transformScene",
    ]
    .contains(&export)
    {
        return Err(WorkError::unsupported("work-scene-operations", export));
    }
    // Source checks patch keys and transform parameters before touching nodes.
    if export == "editScene" {
        let patch = args.get(2).filter(|v| !v.is_null()).ok_or_else(|| {
            WorkError::plain("TypeError", "Cannot convert undefined or null to object")
        })?;
        for key in enumerable_keys(patch) {
            if ![
                "x", "y", "width", "height", "rotation", "opacity", "locked", "hidden", "groupId",
                "text", "style", "image", "assetId", "shape",
            ]
            .contains(&key.as_str())
            {
                return Err(error(&format!("Unsupported scene field {key}")));
            }
        }
    }
    if export == "transformScene" {
        if args.get(2).is_some_and(Value::is_null) {
            return Err(WorkError::plain(
                "TypeError",
                "Cannot read properties of null (reading 'dx')",
            ));
        }
        if let Some(t) = args.get(2) {
            for k in ["dx", "dy", "scaleX", "scaleY", "rotation"] {
                if let Some(v) = t.get(k) {
                    if !v.as_f64().is_some_and(|n| {
                        n.is_finite() && (!["scaleX", "scaleY"].contains(&k) || n > 0.0)
                    }) {
                        return Err(error("Invalid scene transform"));
                    }
                }
            }
        }
    }
    let nodes = args.first().and_then(Value::as_array).ok_or_else(|| {
        let field = match export {
            "alignScene" | "transformScene" | "duplicateSceneNodes" => "filter",
            "reorderScene" => "findIndex",
            _ => "map",
        };
        let message =
            if export == "duplicateSceneNodes" && !args.first().is_some_and(Value::is_string) {
                "structuredClone is not a function or its return value is not iterable".into()
            } else if args.first().is_none_or(Value::is_null) {
                format!(
                    "Cannot read properties of {} (reading '{field}')",
                    if args.is_empty() { "undefined" } else { "null" }
                )
            } else {
                format!(
                    "{}.{field} is not a function",
                    if export == "reorderScene" {
                        "result"
                    } else {
                        "nodes"
                    }
                )
            };
        WorkError::plain("TypeError", &message)
    })?;
    let mut result = nodes.clone();
    let empty = json!({});
    let argument = args.get(2).unwrap_or(&empty);
    match export {
        "editScene" => {
            let patch = spread(argument)?;
            for (i, n) in nodes.iter().enumerate() {
                if selected(args.get(1), n)? && !truthy(&n["locked"]) {
                    let mut copy = spread(n)?;
                    copy.extend(patch.clone());
                    result[i] = checked(Value::Object(copy))?;
                }
            }
        }
        "duplicateSceneNodes" => {
            for n in nodes {
                if selected(args.get(1), n)? {
                    if args.get(2).is_some() {
                        return Err(WorkError::plain("TypeError", "idFactory is not a function"));
                    }
                    let mut copy = Value::Object(spread(n)?);
                    copy["id"] = json!(context.take_id()?);
                    copy["x"] = if let Some(v) = n.get("x") {
                        js_add(v, &json!(16))?
                    } else {
                        Value::Null
                    };
                    copy["y"] = if let Some(v) = n.get("y") {
                        js_add(v, &json!(16))?
                    } else {
                        Value::Null
                    };
                    copy["locked"] = json!(false);
                    copy.as_object_mut().unwrap().remove("groupId");
                    result.push(copy);
                }
            }
        }
        "reorderScene" => {
            let mut found = None;
            for (i, n) in nodes.iter().enumerate() {
                if n.is_null() {
                    return Err(WorkError::plain(
                        "TypeError",
                        "Cannot read properties of null (reading 'id')",
                    ));
                }
                if n.get("id") == args.get(1) {
                    found = Some(i);
                    break;
                }
            }
            if let Some(from) = found {
                let dir = args.get(2).and_then(Value::as_str);
                let target = match dir {
                    Some("front") => nodes.len() - 1,
                    Some("back") => 0,
                    Some("up") => (from + 1).min(nodes.len() - 1),
                    _ => from.saturating_sub(1),
                };
                let n = result.remove(from);
                result.insert(target, n);
            }
        }
        "groupScene" => {
            for (i, n) in nodes.iter().enumerate() {
                if selected(args.get(1), n)? && !truthy(&n["locked"]) {
                    let mut copy = spread(n)?;
                    if args.get(2).is_some_and(truthy) {
                        copy.insert("groupId".into(), argument.clone());
                    } else {
                        copy.remove("groupId");
                    }
                    result[i] = Value::Object(copy);
                }
            }
        }
        "alignScene" | "transformScene" => {
            let mut transform = [0.0, 0.0, 1.0, 1.0, 0.0];
            if export == "transformScene" {
                if argument.is_null() {
                    return Err(WorkError::plain(
                        "TypeError",
                        "Cannot read properties of null (reading 'dx')",
                    ));
                }
                for (i, k) in ["dx", "dy", "scaleX", "scaleY", "rotation"]
                    .iter()
                    .enumerate()
                {
                    if let Some(v) = argument.get(k) {
                        transform[i] = v.as_f64().unwrap_or(f64::NAN);
                    }
                }
                if !transform.iter().all(|v| v.is_finite())
                    || transform[2] <= 0.0
                    || transform[3] <= 0.0
                {
                    return Err(error("Invalid scene transform"));
                }
            }
            let chosen = nodes
                .iter()
                .enumerate()
                .map(|(i, n)| Ok((i, selected(args.get(1), n)? && !truthy(&n["locked"]))))
                .collect::<Result<Vec<_>, WorkError>>()?
                .into_iter()
                .filter_map(|(i, yes)| yes.then_some(i))
                .collect::<Vec<_>>();
            if !chosen.is_empty() {
                let mut left = f64::INFINITY;
                let mut right = f64::NEG_INFINITY;
                let mut top = f64::INFINITY;
                let mut bottom = f64::NEG_INFINITY;
                for &i in &chosen {
                    let n = &nodes[i];
                    let x = prop_number(n, "x")?;
                    let y = prop_number(n, "y")?;
                    left = if x.is_nan() || left.is_nan() {
                        f64::NAN
                    } else {
                        left.min(x)
                    };
                    top = if y.is_nan() || top.is_nan() {
                        f64::NAN
                    } else {
                        top.min(y)
                    };
                    let r = extent(n, "x", "width")?;
                    let b = extent(n, "y", "height")?;
                    right = if r.is_nan() || right.is_nan() {
                        f64::NAN
                    } else {
                        right.max(r)
                    };
                    bottom = if b.is_nan() || bottom.is_nan() {
                        f64::NAN
                    } else {
                        bottom.max(b)
                    };
                }
                let mode = args.get(2).and_then(Value::as_str).unwrap_or("");
                let mut sorted = chosen.clone();
                let axis = if mode == "distribute-y" { "y" } else { "x" };
                sorted.sort_by(|&a, &b| {
                    prop_number(&nodes[a], axis)
                        .unwrap_or(f64::NAN)
                        .partial_cmp(&prop_number(&nodes[b], axis).unwrap_or(f64::NAN))
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
                for &i in &chosen {
                    let n = &nodes[i];
                    let mut next = Value::Object(spread(n)?);
                    let w = prop_number(n, "width")?;
                    let h = prop_number(n, "height")?;
                    if export == "transformScene" {
                        let [dx, dy, sx, sy, rotation] = transform;
                        let cx = (left + right) / 2.0;
                        let cy = (top + bottom) / 2.0;
                        let r = rotation * std::f64::consts::PI / 180.0;
                        let px = js_number(&js_add(&n["x"], &json!(w / 2.0))?)? - cx;
                        let py = js_number(&js_add(&n["y"], &json!(h / 2.0))?)? - cy;
                        let rx = cx + px * r.cos() - py * r.sin();
                        let ry = cy + px * r.sin() + py * r.cos();
                        next["x"] = json!(left + (rx - w / 2.0 - left) * sx + dx);
                        next["y"] = json!(top + (ry - h / 2.0 - top) * sy + dy);
                        next["width"] = json!(w * sx);
                        next["height"] = json!(h * sy);
                        next["rotation"] = js_add(&n["rotation"], &json!(rotation))?;
                        next = checked(next)?;
                    } else {
                        match mode {
                            "left" => next["x"] = json!(left),
                            "right" => next["x"] = json!(right - w),
                            "center" => next["x"] = json!((left + right - w) / 2.0),
                            "top" => next["y"] = json!(top),
                            "bottom" => next["y"] = json!(bottom - h),
                            "middle" => next["y"] = json!((top + bottom - h) / 2.0),
                            "distribute-x" | "distribute-y" if chosen.len() > 2 => {
                                let vertical = mode == "distribute-y";
                                let dimension = if vertical { "height" } else { "width" };
                                let rank = sorted.iter().position(|&j| i == j).unwrap();
                                let preceding =
                                    sorted[..rank].iter().try_fold(json!(0), |sum, &j| {
                                        js_add(&sum, &nodes[j][dimension])
                                    })?;
                                let total = chosen.iter().try_fold(json!(0), |sum, &j| {
                                    js_add(&sum, &nodes[j][dimension])
                                })?;
                                let (start, end) = if vertical {
                                    (top, bottom)
                                } else {
                                    (left, right)
                                };
                                let sum = js_add(&json!(start), &preceding)?;
                                let gap = rank as f64 * (end - start - js_number(&total)?)
                                    / (chosen.len() - 1) as f64;
                                next[if vertical { "y" } else { "x" }] = js_add(&sum, &json!(gap))?;
                            }
                            _ => {}
                        }
                    }
                    result[i] = next;
                }
            }
        }
        _ => unreachable!(),
    }
    validate_scene_nodes(&Value::Array(result), &mut ValidationContext::default())
}


#[cfg(test)]
mod numbering_tests {
    use super::*;

    #[test]
    fn nested_numbering_restarts_children_and_preserves_literal_tabs() {
        let spec = json!({"format":"decimal","start":3,"levels":[
            {"format":"alphaLcPeriod","start":2}, {"format":"romanUcPeriod","start":1}
        ]});
        let parsed = style(&json!({"numbering":spec}), "style").unwrap();
        let node = json!({"text":"One\n\tChild\n\t\tEntry\n\tNext\nTwo\n\tChild","style":parsed});
        assert_eq!(numbered_text(&node), "3. One\n  b. Child\n    I. Entry\n  c. Next\n4. Two\n  b. Child");
        let plain = json!({"text":"A\n\tB","style":{"numbering":{"format":"decimal","start":1}}});
        assert_eq!(numbered_text(&plain), "1. A\n2. \tB");
        for bad in [json!([]), json!([{"format":"none","start":1}]), json!([{"format":"decimal","start":0}])] {
            let mut invalid = spec.clone();
            invalid["levels"] = bad;
            assert!(style(&json!({"numbering":invalid}), "style").is_err());
        }
    }

    #[test]
    fn editable_letter_and_roman_lists_renumber_after_insertion() {
        for (format, start, expected) in [
            ("alphaUcPeriod", 26, "Z. One\nAA. Two"),
            ("alphaLcPeriod", 27, "aa. One\nab. Two"),
            ("romanLcPeriod", 9, "ix. One\nx. Two"),
            ("romanUcPeriod", 39, "XXXIX. One\nXL. Two"),
        ] {
            let style = style(&json!({"numbering":{"format":format,"start":start}}), "style").unwrap();
            assert_eq!(numbered_text(&json!({"text":"One\nTwo","style":style})), expected);
        }
    }

    #[test]
    fn numbered_text_tracks_insertions_and_validates_formats() {
        let style_value = style(&json!({"numbering":{"format":"decimalBoth","start":9}}), "style").unwrap();
        let mut node = json!({"text":"First\nLast","style":style_value});
        assert_eq!(numbered_text(&node), "(9) First\n(10) Last");
        node["text"] = json!("First\nMiddle\nLast");
        assert_eq!(numbered_text(&node), "(9) First\n(10) Middle\n(11) Last");
        node["style"]["numbering"]["format"] = json!("none");
        assert_eq!(numbered_text(&node), "First\nMiddle\nLast");
        for bad in [
            json!({"format":"decimal","start":0}),
            json!({"format":"decimal","start":1.5}),
            json!({"format":"decimal","start":32768}),
            json!({"format":"roman","start":1}),
        ] {
            assert!(style(&json!({"numbering":bad}), "style").is_err());
        }
    }
}

#[cfg(test)]
mod scene_number_boundary_tests {
    use super::*;

    #[test]
    fn scene_extent_uses_checked_number_conversion() {
        assert_eq!(js_number(&json!(42)).unwrap(), 42.0);
        assert_eq!(extent(&json!({"x": 12, "width": 4.5}), "x", "width").unwrap(), 16.5);
        assert_eq!(extent(&json!({"x": "12", "width": 4}), "x", "width").unwrap(), 124.0);
        assert!(extent(&json!({"x": 12}), "x", "width").unwrap().is_nan());
    }
}
