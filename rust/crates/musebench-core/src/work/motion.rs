//! Pure motion schema, keyframe edits, sampling and source conversions.
use super::{
    blocks::property,
    json::{js_json_utf8_len, js_object_keys, utf16_len},
    scene::{js_number, spread, truthy, validate_scene_nodes_with_assets_option},
    ValidationContext, WorkContext, WorkError,
};
use serde_json::{json, Value};
pub(super) const PROPERTIES: [&str; 6] = ["x", "y", "scaleX", "scaleY", "rotation", "opacity"];
pub(super) const EASINGS: [&str; 5] = ["linear", "ease-in", "ease-out", "ease-in-out", "step"];
fn err(s: impl Into<String>) -> WorkError {
    WorkError::plain("Error", s)
}
fn fail(p: &str, s: &str) -> WorkError {
    err(format!("motion.{p} {s}."))
}
fn ty(s: impl Into<String>) -> WorkError {
    WorkError::plain("TypeError", s)
}
fn fields(v: &Value, keys: &[&str], p: &str) -> Result<(), WorkError> {
    let m = spread(v)?;
    for k in js_object_keys(&m) {
        if !keys.contains(&k) {
            return Err(fail(&format!("{p}.{k}"), "is not supported"));
        }
    }
    Ok(())
}
fn object(v: &Value, p: &str) -> Result<(), WorkError> {
    if v.is_object() || v.is_array() {
        Ok(())
    } else {
        Err(fail(p, "must be an object"))
    }
}
fn num(v: &Value, p: &str, min: f64, max: f64, integer: bool) -> Result<Value, WorkError> {
    if !v.as_f64().is_some_and(|n| {
        n.is_finite()
            && n >= min
            && n <= max
            && (!integer || (n.fract() == 0.0 && n.abs() <= 9007199254740991.0))
    }) {
        return Err(fail(
            p,
            &format!(
                "must be {} from {min} to {max}",
                if integer { "an integer" } else { "a number" }
            ),
        ));
    }
    Ok(v.clone())
}
fn text(v: &Value, p: &str, max: usize) -> Result<Value, WorkError> {
    if !v.as_str().is_some_and(|s| {
        !s.trim_matches(super::document::js_whitespace).is_empty() && utf16_len(s) <= max
    }) {
        return Err(fail(p, "must be nonempty bounded text"));
    }
    Ok(v.clone())
}
fn array<'a>(v: &'a Value, p: &str, max: usize) -> Result<&'a Vec<Value>, WorkError> {
    v.as_array()
        .filter(|a| a.len() <= max)
        .ok_or_else(|| fail(p, &format!("must be an array of at most {max} entries")))
}
fn claim(
    v: &Value,
    p: &str,
    ctx: &mut ValidationContext,
    invalid: bool,
) -> Result<Value, WorkError> {
    let id = text(v, p, 160)?;
    if invalid {
        return Err(ty("ids.has is not a function"));
    }
    if !ctx.ids.insert(id.as_str().unwrap().into()) {
        return Err(fail(p, "contains duplicate ID"));
    }
    Ok(id)
}
fn unique(v: impl Iterator<Item = Value>, p: &str) -> Result<(), WorkError> {
    let mut old = vec![];
    for n in v {
        if old.iter().any(|v| same(Some(v), Some(&n))) {
            return Err(fail(p, "contains duplicate IDs"));
        }
        old.push(n);
    }
    Ok(())
}
fn same(a: Option<&Value>, b: Option<&Value>) -> bool {
    match (a, b) {
        (Some(Value::Number(a)), Some(Value::Number(b))) => a.as_f64() == b.as_f64(),
        _ => a == b,
    }
}
fn minimum(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else {
        a.min(b)
    }
}
fn color(v: &Value, p: &str) -> Result<Value, WorkError> {
    text(v, p, 128)?;
    let s = v.as_str().unwrap();
    let safe = if let Some(h) = s.strip_prefix('#') {
        (3..=8).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit())
    } else if (1..=32).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic()) {
        true
    } else {
        let s = s.to_ascii_lowercase();
        ["rgb(", "rgba(", "hsl(", "hsla("].iter().any(|pre| {
            s.strip_prefix(pre)
                .and_then(|s| s.strip_suffix(')'))
                .is_some_and(|s| {
                    !s.is_empty()
                        && s.chars().all(|c| {
                            c.is_ascii_digit()
                                || super::document::js_whitespace(c)
                                || ".,%+-".contains(c)
                        })
                })
        })
    };
    if !safe {
        return Err(fail(p, "must be a safe color"));
    }
    Ok(v.clone())
}
pub fn create(ctx: &mut WorkContext) -> Result<Value, WorkError> {
    Ok(
        json!({"width":1280,"height":720,"timebase":1000,"durationTicks":5000,"fps":30,"loop":false,"scenes":[{"id":ctx.take_id()?,"name":"Scene 1","startTicks":0,"durationTicks":5000,"background":"#ffffff","nodes":[],"tracks":[]}]}),
    )
}
pub fn validate(v: &Value, ctx: &mut ValidationContext) -> Result<Value, WorkError> {
    validate_impl(v, ctx, None)
}
fn validate_impl(
    v: &Value,
    ctx: &mut ValidationContext,
    options: Option<&Value>,
) -> Result<Value, WorkError> {
    object(v, "data")?;
    fields(
        v,
        &[
            "width",
            "height",
            "timebase",
            "durationTicks",
            "fps",
            "loop",
            "scenes",
        ],
        "data",
    )?;
    if options.is_some_and(Value::is_null) {
        return Err(ty("Cannot read properties of null (reading 'ids')"));
    }
    let invalid_ids = options.and_then(|v| v.get("ids")).is_some_and(truthy);
    let invalid_assets = options.and_then(|v| v.get("assetIds")).is_some_and(truthy);
    let mut data = json!({"width":num(&v["width"],"width",16.,7680.,true)?,"height":num(&v["height"],"height",16.,7680.,true)?,"timebase":1000,"durationTicks":num(&v["durationTicks"],"durationTicks",1.,120000.,true)?,"fps":num(&v["fps"],"fps",1.,60.,true)?,"loop":v["loop"]});
    let duration = data["durationTicks"].as_f64().unwrap();
    if v["timebase"] != 1000 {
        return Err(fail("timebase", "must be 1000"));
    }
    if !data["loop"].is_boolean() {
        return Err(fail("loop", "must be boolean"));
    }
    let mut scenes = vec![];
    let mut total = 0;
    for (i, s) in array(&v["scenes"], "scenes", 120)?.iter().enumerate() {
        let p = format!("scenes[{i}]");
        object(s, &p)?;
        fields(
            s,
            &[
                "id",
                "name",
                "sourceId",
                "startTicks",
                "durationTicks",
                "background",
                "nodes",
                "tracks",
            ],
            &p,
        )?;
        let raw_nodes = array(&s["nodes"], &format!("{p}.nodes"), 2000)?;
        let nodes: Vec<Value> = raw_nodes
            .iter()
            .map(|n| {
                let mut m = spread(n)?;
                m.remove("sourceId");
                Ok(Value::Object(m))
            })
            .collect::<Result<_, WorkError>>()?;
        total += nodes.len();
        if total > 10000 {
            return Err(fail("nodes", "exceeds total node limit"));
        }
        let id = claim(&s["id"], &format!("{p}.id"), ctx, invalid_ids)?;
        let name = text(&s["name"], &format!("{p}.name"), 160)?;
        let start = num(
            &s["startTicks"],
            &format!("{p}.startTicks"),
            0.,
            duration - 1.,
            true,
        )?;
        let len = num(
            &s["durationTicks"],
            &format!("{p}.durationTicks"),
            1.,
            duration,
            true,
        )?;
        let bg = color(&s["background"], &format!("{p}.background"))?;
        let old = std::mem::replace(&mut ctx.path, format!("motion.{p}.nodes"));
        let validated = validate_scene_nodes_with_assets_option(&json!(nodes), ctx, invalid_assets);
        ctx.path = old;
        let mut scene = json!({"id":id,"name":name,"startTicks":start,"durationTicks":len,"background":bg,"nodes":validated?});
        let scene_duration = len.as_f64().unwrap();
        if start.as_f64().unwrap() + scene_duration > duration {
            return Err(fail(&p, "extends beyond duration"));
        }
        if let Some(source) = s.get("sourceId") {
            scene["sourceId"] = text(source, &format!("{p}.sourceId"), 160)?;
        }
        for (j, n) in scene["nodes"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            if let Some(source) = raw_nodes[j].get("sourceId") {
                n["sourceId"] = text(source, &format!("{p}.nodes[{j}].sourceId"), 160)?;
            }
        }
        let mut tracks = vec![];
        for (j, t) in array(&s["tracks"], &format!("{p}.tracks"), 3000)?
            .iter()
            .enumerate()
        {
            let q = format!("{p}.tracks[{j}]");
            object(t, &q)?;
            fields(t, &["id", "nodeId", "property", "keyframes"], &q)?;
            if !scene["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n.get("id") == t.get("nodeId"))
            {
                return Err(fail(&format!("{q}.nodeId"), "must reference a scene node"));
            }
            let prop = t["property"].as_str().unwrap_or("");
            if !PROPERTIES.contains(&prop) {
                return Err(fail(&format!("{q}.property"), "is unsupported"));
            }
            let tid = claim(&t["id"], &format!("{q}.id"), ctx, invalid_ids)?;
            let mut keys = vec![];
            for (h, k) in array(&t["keyframes"], &format!("{q}.keyframes"), 2000)?
                .iter()
                .enumerate()
            {
                let r = format!("{q}.keyframes[{h}]");
                object(k, &r)?;
                if !EASINGS.contains(&k["easing"].as_str().unwrap_or("")) {
                    return Err(fail(&format!("{r}.easing"), "is unsupported"));
                }
                fields(k, &["id", "tick", "value", "easing"], &r)?;
                keys.push(json!({"id":claim(&k["id"],&format!("{r}.id"),ctx,invalid_ids)?,"tick":num(&k["tick"],&format!("{r}.tick"),0.,scene_duration,true)?,"value":num(&k["value"],&format!("{r}.value"),if prop=="opacity"{0.}else if prop.starts_with("scale"){0.001}else{-100000.},if prop=="opacity"{1.}else if prop.starts_with("scale"){100.}else{100000.},false)?,"easing":k["easing"]}));
            }
            keys.sort_by(|a, b| {
                a["tick"]
                    .as_f64()
                    .unwrap()
                    .total_cmp(&b["tick"].as_f64().unwrap())
            });
            unique(
                keys.iter().map(|k| k["id"].clone()),
                &format!("{q}.keyframes"),
            )?;
            unique(
                keys.iter().map(|k| k["tick"].clone()),
                &format!("{q}.ticks"),
            )?;
            tracks.push(
                json!({"id":tid,"nodeId":t["nodeId"],"property":t["property"],"keyframes":keys}),
            );
        }
        unique(
            tracks.iter().map(|t| t["id"].clone()),
            &format!("{p}.tracks"),
        )?;
        unique(
            tracks.iter().map(|t| {
                json!(format!(
                    "{}:{}",
                    t["nodeId"].as_str().unwrap(),
                    t["property"].as_str().unwrap()
                ))
            }),
            &format!("{p}.properties"),
        )?;
        scene["tracks"] = json!(tracks);
        scenes.push(scene);
    }
    if scenes.is_empty() {
        return Err(fail("scenes", "needs a scene"));
    }
    unique(scenes.iter().map(|s| s["id"].clone()), "scenes")?;
    let mut ordered: Vec<_> = scenes.iter().collect();
    ordered.sort_by(|a, b| {
        a["startTicks"]
            .as_f64()
            .unwrap()
            .total_cmp(&b["startTicks"].as_f64().unwrap())
    });
    for pair in ordered.windows(2) {
        if pair[1]["startTicks"].as_f64().unwrap()
            < pair[0]["startTicks"].as_f64().unwrap() + pair[0]["durationTicks"].as_f64().unwrap()
        {
            return Err(fail("scenes", "must not overlap"));
        }
    }
    data["scenes"] = json!(scenes);
    if js_json_utf8_len(&data)? > 8 * 1024 * 1024 {
        return Err(fail("data", "exceeds motion byte limit"));
    }
    Ok(data)
}
fn n(v: Option<&Value>) -> Result<f64, WorkError> {
    v.map(js_number).unwrap_or(Ok(f64::NAN))
}
fn fallback(v: Option<&Value>, default: Value) -> Value {
    v.filter(|v| truthy(v)).cloned().unwrap_or(default)
}
pub(super) fn apply(
    input: Option<&Value>,
    op: Option<&Value>,
    ctx: &mut WorkContext,
) -> Result<Value, WorkError> {
    let mut data = validate(
        input.unwrap_or(&Value::Null),
        &mut ValidationContext::default(),
    )?;
    let scene_id = property(op, "sceneId")?;
    let index = data["scenes"]
        .as_array()
        .unwrap()
        .iter()
        .position(|s| s.get("id") == scene_id);
    let typ = property(op, "type")?.and_then(Value::as_str).unwrap_or("");
    let op = op.unwrap();
    if typ == "replaceData" {
        return validate(&op["data"], &mut ValidationContext::default());
    }
    if typ == "settings" {
        for k in ["width", "height", "fps", "durationTicks", "loop"] {
            if let Some(v) = op.get(k) {
                data[k] = v.clone();
            }
        }
        return validate(&data, &mut ValidationContext::default());
    }
    let index = index.ok_or_else(|| err("Motion scene not found."))?;
    match typ {
        "sceneDuration" => {
            let scene = &data["scenes"][index];
            let delta = n(op.get("durationTicks"))? - n(scene.get("durationTicks"))?;
            let end = n(scene.get("startTicks"))? + n(scene.get("durationTicks"))?;
            for (i, s) in data["scenes"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .enumerate()
            {
                if i != index && n(s.get("startTicks"))? >= end {
                    s["startTicks"] = json!(n(s.get("startTicks"))? + delta);
                }
            }
            data["scenes"][index]["durationTicks"] =
                op.get("durationTicks").cloned().unwrap_or(Value::Null);
            data["durationTicks"] = json!(n(data.get("durationTicks"))? + delta);
        }
        "replaceNodes" => {
            let nodes = op.get("nodes");
            let tracks = data["scenes"][index]["tracks"].as_array().unwrap();
            let mut kept = vec![];
            for t in tracks {
                let a = property(nodes, "some")?;
                let _ = a;
                let a = nodes
                    .and_then(Value::as_array)
                    .ok_or_else(|| ty("scene.nodes.some is not a function"))?;
                let mut keep = false;
                for node in a {
                    if property(Some(node), "id")? == t.get("nodeId") {
                        keep = true;
                        break;
                    }
                }
                if keep {
                    kept.push(t.clone());
                }
            }
            data["scenes"][index]["nodes"] = nodes.cloned().unwrap_or(Value::Null);
            data["scenes"][index]["tracks"] = json!(kept);
        }
        "setKeyframe" => {
            let scene = &mut data["scenes"][index];
            if !scene["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.get("id") == op.get("nodeId"))
                || !PROPERTIES.contains(&op["property"].as_str().unwrap_or(""))
            {
                return Err(err("Motion keyframe target or property not found."));
            }
            let tracks = scene["tracks"].as_array_mut().unwrap();
            let at = if let Some(i) = tracks.iter().position(|t| {
                t.get("nodeId") == op.get("nodeId") && t.get("property") == op.get("property")
            }) {
                i
            } else {
                tracks.push(json!({"id":ctx.take_id()?,"nodeId":op["nodeId"],"property":op["property"],"keyframes":[]}));
                tracks.len() - 1
            };
            let keys = tracks[at]["keyframes"].as_array_mut().unwrap();
            let old = keys.iter().find(|k| same(k.get("tick"), op.get("tick")));
            let id = if let Some(id) = old
                .and_then(|k| k.get("id"))
                .filter(|v| truthy(v))
                .or_else(|| op.get("id").filter(|v| truthy(v)))
            {
                id.clone()
            } else {
                json!(ctx.take_id()?)
            };
            let easing = fallback(
                op.get("easing"),
                fallback(old.and_then(|k| k.get("easing")), json!("linear")),
            );
            let mut key = json!({"id":id,"easing":easing});
            for k in ["tick", "value"] {
                if let Some(v) = op.get(k) {
                    key[k] = v.clone();
                }
            }
            keys.retain(|k| !same(k.get("tick"), op.get("tick")));
            keys.push(key);
        }
        "moveKeyframe" | "deleteKeyframe" => {
            let tracks = data["scenes"][index]["tracks"].as_array_mut().unwrap();
            let t = tracks
                .iter_mut()
                .find(|t| t.get("id") == op.get("trackId"))
                .ok_or_else(|| err("Motion keyframe not found."))?;
            let keys = t["keyframes"].as_array_mut().unwrap();
            let i = keys
                .iter()
                .position(|k| k.get("id") == op.get("keyframeId"))
                .ok_or_else(|| err("Motion keyframe not found."))?;
            if typ == "deleteKeyframe" {
                keys.remove(i);
            } else {
                keys[i]["tick"] = op.get("tick").cloned().unwrap_or(Value::Null);
            }
        }
        "preset" => {
            let scene = &data["scenes"][index];
            let node = scene["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|n| n.get("id") == op.get("nodeId"))
                .ok_or_else(|| err("Motion preset target not found."))?;
            let duration = minimum(
                n(op.get("durationTicks")
                    .filter(|v| !v.is_null())
                    .or(Some(&json!(1000))))?,
                n(scene.get("durationTicks"))?,
            );
            let opacity = n(node.get("opacity"))?;
            let pairs = match op["preset"].as_str().unwrap_or("") {
                "fade" => vec![("opacity", 0., opacity)],
                "slide" => vec![
                    ("x", n(node.get("x"))? - 160., n(node.get("x"))?),
                    ("opacity", 0., opacity),
                ],
                "scale" => vec![
                    ("scaleX", 0.5, 1.),
                    ("scaleY", 0.5, 1.),
                    ("opacity", 0., opacity),
                ],
                _ => return Err(err("Unknown motion preset.")),
            };
            let sid = scene["id"].clone();
            let nid = node["id"].clone();
            for (prop, start, end) in pairs {
                data = apply(
                    Some(&data),
                    Some(
                        &json!({"type":"setKeyframe","sceneId":sid,"nodeId":nid,"property":prop,"tick":0,"value":start,"easing":"ease-out"}),
                    ),
                    ctx,
                )?;
                data = apply(
                    Some(&data),
                    Some(
                        &json!({"type":"setKeyframe","sceneId":sid,"nodeId":nid,"property":prop,"tick":duration,"value":end,"easing":"linear"}),
                    ),
                    ctx,
                )?;
            }
            return Ok(data);
        }
        _ => return Err(err("Unsupported motion operation.")),
    }
    validate(&data, &mut ValidationContext::default())
}
fn method_array<'a>(
    v: Option<&'a Value>,
    method: &str,
    label: &str,
) -> Result<&'a Vec<Value>, WorkError> {
    property(v, method)?;
    v.and_then(Value::as_array)
        .ok_or_else(|| ty(format!("{label}.{method} is not a function")))
}
fn undefined_output() -> WorkError {
    WorkError {
        name: "AssertionError".into(),
        message: "Unsupported JSON value".into(),
        code: Some("ERR_ASSERTION".into()),
        path: None,
    }
}
// Keep JavaScript undefined/nonfinite intermediate values until the direct export
// finishes. Turning them into serde_json::Value earlier would erase source errors.
#[derive(Clone)]
enum MotionValue {
    Undefined,
    Number(f64),
    Json(Value),
}
impl MotionValue {
    fn read(value: Option<&Value>) -> Self {
        match value {
            None => Self::Undefined,
            Some(Value::Number(n)) => Self::Number(n.as_f64().unwrap()),
            Some(v) => Self::Json(v.clone()),
        }
    }
    fn number(&self) -> Result<f64, WorkError> {
        match self {
            Self::Undefined => Ok(f64::NAN),
            Self::Number(n) => Ok(*n),
            Self::Json(v) => js_number(v),
        }
    }
    fn primitive(&self) -> Result<Self, WorkError> {
        match self {
            Self::Json(v) if v.is_object() || v.is_array() => {
                Ok(Self::Json(json!(super::scene::js_text(v)?)))
            }
            _ => Ok(self.clone()),
        }
    }
    fn text(&self) -> Result<String, WorkError> {
        match self {
            Self::Undefined => Ok("undefined".into()),
            Self::Number(n) if n.is_nan() => Ok("NaN".into()),
            Self::Number(n) if *n == f64::INFINITY => Ok("Infinity".into()),
            Self::Number(n) if *n == f64::NEG_INFINITY => Ok("-Infinity".into()),
            Self::Number(n) => super::scene::js_text(&json!(n)),
            Self::Json(v) => super::scene::js_text(v),
        }
    }
    fn truthy(&self) -> bool {
        match self {
            Self::Undefined => false,
            Self::Number(n) => *n != 0. && !n.is_nan(),
            Self::Json(v) => truthy(v),
        }
    }
    fn output(&self) -> Result<Value, WorkError> {
        match self {
            Self::Undefined => Err(undefined_output()),
            Self::Number(n) if !n.is_finite() => Err(undefined_output()),
            Self::Number(n) => Ok(json!(n)),
            Self::Json(v) => Ok(v.clone()),
        }
    }
    fn is_string(&self) -> bool {
        matches!(self, Self::Json(Value::String(_)))
    }
}
fn raw_same(a: &MotionValue, b: &MotionValue) -> bool {
    match (a, b) {
        (MotionValue::Undefined, MotionValue::Undefined) => true,
        (MotionValue::Number(a), MotionValue::Number(b)) => a == b,
        (MotionValue::Json(a), MotionValue::Json(b)) => {
            !a.is_object() && !a.is_array() && !b.is_object() && !b.is_array() && a == b
        }
        _ => false,
    }
}
fn raw_add(a: &MotionValue, b: &MotionValue) -> Result<MotionValue, WorkError> {
    let a = a.primitive()?;
    let b = b.primitive()?;
    if a.is_string() || b.is_string() {
        Ok(MotionValue::Json(json!(format!(
            "{}{}",
            a.text()?,
            b.text()?
        ))))
    } else {
        Ok(MotionValue::Number(a.number()? + b.number()?))
    }
}
fn raw_compare(a: &MotionValue, b: &MotionValue, op: &str) -> Result<bool, WorkError> {
    let a = a.primitive()?;
    let b = b.primitive()?;
    if let (MotionValue::Json(Value::String(a)), MotionValue::Json(Value::String(b))) = (&a, &b) {
        let order = a.encode_utf16().cmp(b.encode_utf16());
        return Ok(match op {
            "<" => order.is_lt(),
            "<=" => !order.is_gt(),
            ">" => order.is_gt(),
            _ => !order.is_lt(),
        });
    }
    let a = a.number()?;
    let b = b.number()?;
    Ok(match op {
        "<" => a < b,
        "<=" => a <= b,
        ">" => a > b,
        _ => a >= b,
    })
}
fn interpolate_raw(
    track: Option<&Value>,
    tick: &MotionValue,
    base: MotionValue,
) -> Result<MotionValue, WorkError> {
    let keys = property(track, "keyframes")?;
    property(keys, "length")?;
    let length = match keys {
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::String(s)) => !s.is_empty(),
        Some(v) => v.get("length").is_some_and(truthy),
        None => false,
    };
    if !length {
        return Ok(base);
    }
    let keys = keys
        .and_then(Value::as_array)
        .ok_or_else(|| ty("keys.findIndex is not a function"))?;
    let first = keys.first();
    let last = keys.last();
    if raw_compare(tick, &MotionValue::read(property(first, "tick")?), "<=")? {
        return Ok(MotionValue::read(property(first, "value")?));
    }
    if raw_compare(tick, &MotionValue::read(property(last, "tick")?), ">=")? {
        return Ok(MotionValue::read(property(last, "value")?));
    }
    let mut end = None;
    for (i, k) in keys.iter().enumerate() {
        if raw_compare(&MotionValue::read(property(Some(k), "tick")?), tick, ">")? {
            end = Some(i);
            break;
        }
    }
    let a = end.and_then(|i| i.checked_sub(1)).and_then(|i| keys.get(i));
    let b = end.and_then(|i| keys.get(i));
    let at = MotionValue::read(property(a, "tick")?).number()?;
    let bt = MotionValue::read(property(b, "tick")?).number()?;
    let mut t = (tick.number()? - at) / (bt - at);
    match property(a, "easing")?.and_then(Value::as_str).unwrap_or("") {
        "step" => t = 0.,
        "ease-in" => t *= t,
        "ease-out" => t = 1. - (1. - t).powi(2),
        "ease-in-out" => {
            t = if t < 0.5 {
                2. * t * t
            } else {
                1. - (-2. * t + 2.).powi(2) / 2.
            }
        }
        _ => {}
    }
    let av = MotionValue::read(property(a, "value")?);
    let delta = (MotionValue::read(property(b, "value")?).number()? - av.number()?) * t;
    raw_add(&av, &MotionValue::Number(delta))
}
pub(super) fn interpolate(
    track: Option<&Value>,
    tick: Option<&Value>,
    base: Option<&Value>,
) -> Result<Value, WorkError> {
    interpolate_raw(track, &MotionValue::read(tick), MotionValue::read(base))?.output()
}
fn node_read(
    node: &Value,
    changes: &[(String, MotionValue)],
    key: &str,
) -> Result<MotionValue, WorkError> {
    match changes.iter().find(|(k, _)| k == key) {
        Some((_, v)) => Ok(v.clone()),
        None => Ok(MotionValue::read(property(Some(node), key)?)),
    }
}
fn node_set(
    node: &Value,
    changes: &mut Vec<(String, MotionValue)>,
    key: &str,
    value: MotionValue,
) -> Result<(), WorkError> {
    if !node.is_object() && !node.is_array() {
        let kind = match node {
            Value::Number(_) => "number",
            Value::Bool(_) => "boolean",
            Value::String(_) => "string",
            _ => "object",
        };
        return Err(ty(format!(
            "Cannot create property '{key}' on {kind} '{}'",
            super::scene::js_text(node)?
        )));
    }
    if let Some((_, old)) = changes.iter_mut().find(|(k, _)| k == key) {
        *old = value;
    } else {
        changes.push((key.into(), value));
    }
    Ok(())
}
fn extended_array() -> WorkError {
    WorkError {
        name: "AssertionError".into(),
        message: "Unsupported sparse or extended JSON array".into(),
        code: Some("ERR_ASSERTION".into()),
        path: None,
    }
}
pub(super) fn sample(
    input: Option<&Value>,
    tick: Option<&Value>,
    options: Option<&Value>,
) -> Result<Value, WorkError> {
    let loop_value = if let Some(o) = options {
        match property(Some(o), "loop")? {
            Some(v) => Some(v.clone()),
            None => property(input, "loop")?.cloned(),
        }
    } else {
        property(input, "loop")?.cloned()
    };
    let duration = MotionValue::read(property(input, "durationTicks")?);
    let mut time = tick
        .and_then(Value::as_f64)
        .filter(|n| n.is_finite())
        .unwrap_or(0.)
        .max(0.);
    time = if loop_value.as_ref().is_some_and(truthy) {
        time % duration.number()?
    } else {
        minimum(time, duration.number()?)
    };
    let time_value = MotionValue::Number(time);
    let scenes = method_array(property(input, "scenes")?, "find", "data.scenes")?;
    let mut found = None;
    for scene in scenes {
        let start = MotionValue::read(property(Some(scene), "startTicks")?);
        if raw_compare(&time_value, &start, ">=")? {
            let end = raw_add(
                &start,
                &MotionValue::read(property(Some(scene), "durationTicks")?),
            )?;
            if raw_compare(&time_value, &end, "<")? {
                found = Some(scene);
                break;
            }
        }
    }
    if found.is_none() && raw_same(&time_value, &duration) {
        for scene in scenes {
            let end = raw_add(
                &MotionValue::read(property(Some(scene), "startTicks")?),
                &MotionValue::read(property(Some(scene), "durationTicks")?),
            )?;
            if raw_same(&end, &time_value) {
                found = Some(scene);
                break;
            }
        }
    }
    let width = property(input, "width")?;
    let height = property(input, "height")?;
    let Some(scene) = found else {
        return Ok(
            json!({"id":"empty","name":"Empty","width":MotionValue::read(width).output()?,"height":MotionValue::read(height).output()?,"background":"#000000","nodes":[],"localTick":time_value.output()?}),
        );
    };
    let local = minimum(
        time - n(property(Some(scene), "startTicks")?)?,
        n(property(Some(scene), "durationTicks")?)?,
    );
    let nodes = method_array(property(Some(scene), "nodes")?, "map", "scene.nodes")?;
    let mut out_nodes = vec![];
    let mut output_problem = None;
    for source in nodes {
        let mut changes = vec![];
        let mut sx = MotionValue::Number(1.);
        let mut sy = MotionValue::Number(1.);
        let tracks = method_array(property(Some(scene), "tracks")?, "filter", "scene.tracks")?;
        let mut selected = vec![];
        // Source filter reads every track before interpolation starts.
        for track in tracks {
            let target = MotionValue::read(property(Some(track), "nodeId")?);
            let id = node_read(source, &changes, "id")?;
            if raw_same(&target, &id) {
                selected.push(track);
            }
        }
        for track in selected {
            let prop = property(Some(track), "property")?;
            property(prop, "startsWith")?;
            let prop = prop
                .and_then(Value::as_str)
                .ok_or_else(|| ty("t.property.startsWith is not a function"))?;
            let base = if prop.starts_with("scale") {
                MotionValue::Number(1.)
            } else {
                node_read(source, &changes, prop)?
            };
            let value = interpolate_raw(Some(track), &MotionValue::Number(local), base)?;
            match prop {
                "scaleX" => sx = value,
                "scaleY" => sy = value,
                _ => node_set(source, &mut changes, prop, value)?,
            }
        }
        let width =
            MotionValue::Number(node_read(source, &changes, "width")?.number()? * sx.number()?);
        node_set(source, &mut changes, "width", width)?;
        let height =
            MotionValue::Number(node_read(source, &changes, "height")?.number()? * sy.number()?);
        node_set(source, &mut changes, "height", height)?;
        let mut style_problem = false;
        if raw_same(
            &node_read(source, &changes, "type")?,
            &MotionValue::Json(json!("text")),
        ) && !raw_same(&sy, &MotionValue::Number(1.))
        {
            let old = node_read(source, &changes, "style")?;
            let old_json = match &old {
                MotionValue::Json(v) => v.clone(),
                _ => Value::Null,
            };
            let font = if old_json.is_null() {
                MotionValue::Undefined
            } else {
                MotionValue::read(old_json.get("fontSize"))
            };
            let font = if font.truthy() {
                font
            } else {
                MotionValue::Number(32.)
            };
            let font = MotionValue::Number(font.number()? * sy.number()?);
            let mut style = Value::Object(spread(&old_json)?);
            match font.output() {
                Ok(v) => style["fontSize"] = v,
                Err(_) => {
                    style["fontSize"] = Value::Null;
                    style_problem = true;
                }
            }
            node_set(source, &mut changes, "style", MotionValue::Json(style))?;
        }
        let mut node = source.clone();
        let mut node_problem = None;
        if node.is_array() {
            node_problem = Some(extended_array());
        } else {
            for (key, value) in changes {
                match value.output() {
                    Ok(v) => node[&key] = v,
                    Err(e) => {
                        node_problem.get_or_insert(e);
                    }
                }
            }
        }
        if style_problem {
            node_problem.get_or_insert_with(undefined_output);
        }
        if output_problem.is_none() {
            output_problem = node_problem;
        }
        out_nodes.push(node);
    }
    if let Some(e) = output_problem {
        return Err(e);
    }
    let mut out = Value::Object(spread(scene)?);
    out["width"] = MotionValue::read(width).output()?;
    out["height"] = MotionValue::read(height).output()?;
    out["localTick"] = MotionValue::Number(local).output()?;
    out["nodes"] = json!(out_nodes);
    Ok(out)
}
// JavaScript optional length and computed property reads admit array-like objects.
// Indexed strings are UTF-16 code units, including temporary surrogate halves.
// This internal value is consumed as chart metadata; it is never serialized.
enum ChartPropertyValue {
    Json(Value),
    StringUnit(u16),
}
impl ChartPropertyValue {
    fn truthy(&self) -> bool {
        match self {
            Self::Json(v) => truthy(v),
            Self::StringUnit(_) => true,
        }
    }
    fn number(&self) -> Result<f64, WorkError> {
        match self {
            Self::Json(v) => js_number(v),
            Self::StringUnit(unit) => match String::from_utf16(&[*unit]) {
                Ok(s) => js_number(&json!(s)),
                // Numeric conversion of a lone surrogate is NaN, not a
                // serialization attempt or an unsupported-input refusal.
                Err(_) => Ok(f64::NAN),
            },
        }
    }
    fn chart_field(&self, key: &str) -> Result<Option<&Value>, WorkError> {
        match self {
            Self::Json(v) => property(Some(v), key),
            // String primitives have none of type/labels/values/title, even
            // when the single code unit cannot be represented as Rust UTF-8.
            Self::StringUnit(_) => Ok(None),
        }
    }
}
fn js_property(value: Option<&Value>, key: &str) -> Result<Option<ChartPropertyValue>, WorkError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    if key == "length" {
        if let Some(a) = value.as_array() {
            return Ok(Some(ChartPropertyValue::Json(json!(a.len()))));
        }
        if let Some(s) = value.as_str() {
            return Ok(Some(ChartPropertyValue::Json(json!(utf16_len(s)))));
        }
    }
    if let Some(m) = value.as_object() {
        return Ok(m.get(key).cloned().map(ChartPropertyValue::Json));
    }
    if let Ok(index) = key.parse::<usize>() {
        if index.to_string() == key {
            if let Some(a) = value.as_array() {
                return Ok(a.get(index).cloned().map(ChartPropertyValue::Json));
            }
            if let Some(s) = value.as_str() {
                return Ok(s
                    .encode_utf16()
                    .nth(index)
                    .map(ChartPropertyValue::StringUnit));
            }
        }
    }
    Ok(None)
}
fn make_id(options: Option<&Value>, ctx: &mut WorkContext) -> Result<Value, WorkError> {
    if options.and_then(|o| o.get("makeId")).is_some() {
        return Err(ty("makeId is not a function"));
    }
    Ok(json!(ctx.take_id()?))
}
fn convert(
    source: Option<&Value>,
    options: Option<&Value>,
    ctx: &mut WorkContext,
) -> Result<Value, WorkError> {
    if options.is_some_and(Value::is_null) {
        return Err(ty("Cannot destructure property 'surfaceId' of '(intermediate value)(intermediate value)(intermediate value)' as it is null."));
    }
    let version = property(source, "version")?;
    let kind = property(source, "kind")?
        .and_then(Value::as_str)
        .unwrap_or("");
    if version == Some(&json!(2)) && ["design", "image", "slides"].contains(&kind) {
        let data = property(source, "data")?;
        let surfaces = property(
            data,
            if kind == "slides" {
                "slides"
            } else {
                "artboards"
            },
        )?;
        let surfaces = method_array(surfaces, "find", "surfaces")?;
        let surface_id = options.and_then(|v| v.get("surfaceId"));
        let mut surface = None;
        for s in surfaces {
            if property(Some(s), "id")? == surface_id {
                surface = Some(s);
                break;
            }
        }
        let surface = surface
            .or(surfaces.first())
            .ok_or_else(|| err("Source surface not found."))?;
        let width = fallback(
            surface.get("width"),
            property(data, "width")?.cloned().unwrap_or(Value::Null),
        );
        let height = fallback(
            surface.get("height"),
            property(data, "height")?.cloned().unwrap_or(Value::Null),
        );
        let duration = options
            .and_then(|v| v.get("durationTicks"))
            .cloned()
            .unwrap_or(json!(5000));
        let id = make_id(options, ctx)?;
        let mut scene = json!({"id":id,"startTicks":0,"durationTicks":duration,"name":fallback(surface.get("name"),fallback(property(source,"title")?,json!("Animated design"))),"tracks":[]});
        if let Some(v) = surface.get("id") {
            scene["sourceId"] = v.clone();
        }
        if let Some(v) = surface.get("background") {
            scene["background"] = v.clone();
        }
        let nodes = method_array(surface.get("nodes"), "map", "surface.nodes")?;
        let mut mapped = vec![];
        for node in nodes {
            let mut copied = Value::Object(spread(node)?);
            copied["id"] = make_id(options, ctx)?;
            if let Some(id) = property(Some(node), "id")? {
                copied["sourceId"] = id.clone();
            }
            mapped.push(copied);
        }
        scene["nodes"] = json!(mapped);
        return validate(
            &json!({"width":width,"height":height,"timebase":1000,"durationTicks":duration,"fps":30,"loop":false,"scenes":[scene]}),
            &mut ValidationContext::default(),
        );
    }
    if version == Some(&json!(1)) && kind == "motion" {
        let scenes = method_array(property(source, "scenes")?, "map", "source.scenes")?;
        let mut start = 0.;
        let mut output = vec![];
        for (i, s) in scenes.iter().enumerate() {
            let duration = (n(property(Some(s), "duration")?)? * 1000. + 0.5).floor();
            let charts = property(source, "charts")?;
            let length = js_property(charts, "length")?;
            let chart = if let Some(length) = length.as_ref().filter(|v| v.truthy()) {
                let index = i as f64 % length.number()?;
                js_property(charts, &MotionValue::Number(index).text()?)?
            } else {
                None
            };
            let chart = chart.filter(ChartPropertyValue::truthy);
            let mut scene = json!({"id":make_id(options,ctx)?,"sourceId":format!("legacy-scene-{i}"),"startTicks":start,"durationTicks":duration,"background":"#102036","tracks":[]});
            if let Some(v) = property(Some(s), "title")? {
                scene["name"] = v.clone();
            }
            let mut nodes = vec![];
            for (field, y, w, h, size) in [
                ("title", 100, 1120, 150, 56),
                (
                    "body",
                    290,
                    if chart.is_some() { 560 } else { 1120 },
                    300,
                    30,
                ),
            ] {
                let mut node = json!({"id":make_id(options,ctx)?,"type":"text","x":80,"y":y,"width":w,"height":h,"rotation":0,"opacity":1,"locked":false,"hidden":false,"style":{"fontSize":size,"color":"#ffffff"}});
                if let Some(v) = property(Some(s), field)? {
                    node["text"] = v.clone();
                }
                nodes.push(node);
            }
            if property(Some(s), "kicker")?.is_some_and(truthy) {
                nodes.push(json!({"id":make_id(options,ctx)?,"type":"text","x":80,"y":40,"width":1120,"height":40,"rotation":0,"opacity":1,"locked":false,"hidden":false,"text":s["kicker"],"style":{"fontSize":18,"color":"#b9c8ed"}}));
            }
            if let Some(chart) = chart.as_ref() {
                let id = make_id(options, ctx)?;
                let mut content = json!({});
                for k in ["type", "labels", "values", "title"] {
                    if let Some(v) = chart.chart_field(k)? {
                        content[k] = v.clone();
                    }
                }
                nodes.push(json!({"id":id,"type":"chart","x":700,"y":280,"width":500,"height":330,"rotation":0,"opacity":1,"locked":false,"hidden":false,"chart":content,"style":{"color":"#ffffff"}}));
            }
            scene["nodes"] = json!(nodes);
            start += duration;
            output.push(scene);
        }
        return validate(
            &json!({"width":1280,"height":720,"timebase":1000,"durationTicks":start,"fps":30,"loop":false,"scenes":output}),
            &mut ValidationContext::default(),
        );
    }
    Err(err(
        "Motion conversion supports a design, image, slide, or legacy motion artifact.",
    ))
}
fn document(
    source: Option<&Value>,
    options: Option<&Value>,
    ctx: &mut WorkContext,
) -> Result<Value, WorkError> {
    if options.is_some_and(Value::is_null) {
        return Err(ty("Cannot read properties of null (reading 'makeId')"));
    }
    let title = if let Some(v) = options.and_then(|o| o.get("title")) {
        Some(v.clone())
    } else {
        property(source, "title")?.cloned()
    };
    let now = options
        .and_then(|o| o.get("now"))
        .cloned()
        .unwrap_or(json!(ctx.now));
    let id = make_id(options, ctx)?;
    let assets = fallback(property(source, "assets")?, json!([]));
    let data = convert(source, options, ctx)?;
    let out = json!({"version":2,"id":id,"kind":"motion","title":title.ok_or_else(undefined_output)?,"revision":0,"createdAt":now,"updatedAt":now,"assets":assets,"data":data});
    Ok(out)
}
pub fn call(export: &str, args: &[Value], ctx: &mut WorkContext) -> Result<Value, WorkError> {
    match export {
        "MOTION_PROPERTIES" => Ok(json!(PROPERTIES)),
        "MOTION_EASINGS" => Ok(json!(EASINGS)),
        "createMotionData" => {
            if args.first().is_some_and(Value::is_null) {
                return Err(ty("Cannot read properties of null (reading 'makeId')"));
            }
            if args.first().and_then(|v| v.get("makeId")).is_some() {
                return Err(ty("makeId is not a function"));
            }
            create(ctx)
        }
        "validateMotionData" => validate_impl(
            args.first().unwrap_or(&Value::Null),
            &mut ValidationContext::default(),
            args.get(1),
        ),
        "applyMotionOperation" => apply(args.first(), args.get(1), ctx),
        "interpolateMotionTrack" => interpolate(args.first(), args.get(1), args.get(2)),
        "sampleMotionScene" => sample(args.first(), args.get(1), args.get(2)),
        "motionFrameTimes" => {
            let data = args.first().unwrap_or(&Value::Null);
            validate(data, &mut ValidationContext::default())?;
            let count = (n(data.get("durationTicks"))? * n(data.get("fps"))?
                / n(data.get("timebase"))?)
            .ceil() as usize;
            Ok(json!((0..count)
                .map(|i| i as f64 * data["timebase"].as_f64().unwrap()
                    / data["fps"].as_f64().unwrap())
                .collect::<Vec<_>>()))
        }
        "convertToMotionData" => convert(args.first(), args.get(1), ctx),
        "createMotionDocumentFromSource" => document(args.first(), args.get(1), ctx),
        _ => Err(WorkError::unsupported("work-motion-operations", export)),
    }
}
