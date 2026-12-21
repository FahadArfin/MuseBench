//! Pure integer-tick video schema and timeline edits; managed references only.
use super::{
    json::{js_object_keys, js_round, utf16_len},
    scene::{js_add, js_number, js_text, spread, truthy},
    ValidationContext, WorkContext, WorkError,
};
use serde_json::{json, Value};
use std::collections::HashSet;
const MAX: f64 = 2147483647.;
pub(super) const MAX_CLIPS: usize = 10_000;
pub(super) const MAX_VIDEO_ID: usize = 200;
pub(crate) fn error(message: impl Into<String>) -> WorkError {
    WorkError::plain("Error", message)
}
fn fail(field: &str, message: impl AsRef<str>) -> WorkError {
    error(format!("Invalid video {field}: {}", message.as_ref()))
}
pub(crate) fn property<'a>(
    value: Option<&'a Value>,
    key: &str,
) -> Result<Option<&'a Value>, WorkError> {
    match value {
        None | Some(Value::Null) => Err(WorkError::plain(
            "TypeError",
            format!(
                "Cannot read properties of {} (reading '{key}')",
                if value.is_none() { "undefined" } else { "null" }
            ),
        )),
        Some(v) => Ok(v.get(key)),
    }
}
fn object(v: &Value, f: &str, keys: &[&str]) -> Result<(), WorkError> {
    let Some(m) = v.as_object() else {
        return Err(fail(f, "expected object"));
    };
    for k in js_object_keys(m) {
        if !keys.contains(&k) {
            return Err(fail(&format!("{f}.{k}"), "unsupported field"));
        }
    }
    Ok(())
}
fn num(v: &Value, f: &str, min: f64, max: f64, integer: bool) -> Result<(), WorkError> {
    if !v.as_f64().is_some_and(|n| {
        n.is_finite()
            && n >= min
            && n <= max
            && (!integer || n.fract() == 0. && n.abs() <= 9007199254740991.)
    }) {
        return Err(fail(
            f,
            format!(
                "expected {}{}..{}",
                if integer { "integer " } else { "" },
                min,
                max
            ),
        ));
    }
    Ok(())
}
fn text(v: &Value, f: &str, max: usize, empty: bool) -> Result<(), WorkError> {
    if !v.as_str().is_some_and(|s| {
        utf16_len(s) <= max
            && (empty || !s.trim_matches(super::document::js_whitespace).is_empty())
            && !s.chars().any(|c| matches!(c as u32,0..=8|11|12|14..=31))
    }) {
        return Err(fail(f, "invalid text"));
    }
    Ok(())
}
fn id(v: &Value, f: &str) -> Result<(), WorkError> {
    text(v, f, MAX_VIDEO_ID, false)
}
fn choice(v: &Value, f: &str, choices: &[&str]) -> Result<(), WorkError> {
    if !v.as_str().is_some_and(|s| choices.contains(&s)) {
        return Err(fail(f, "unsupported value"));
    }
    Ok(())
}
fn boolean(v: &Value, f: &str) -> Result<(), WorkError> {
    if !v.is_boolean() {
        return Err(fail(f, "expected boolean"));
    }
    Ok(())
}
fn array<'a>(v: &'a Value, f: &str, max: usize) -> Result<&'a Vec<Value>, WorkError> {
    v.as_array()
        .filter(|a| a.len() <= max)
        .ok_or_else(|| fail(f, format!("expected array with at most {max} entries")))
}
fn unique(list: &[Value], f: &str) -> Result<(), WorkError> {
    let mut ids = HashSet::new();
    let mut duplicate = false;
    for v in list {
        let value = property(Some(v), "id")?;
        // JSON object/array occurrences have distinct identities at the JS boundary.
        // Set compares those references, never their serialized content.
        if value.is_some_and(|v| v.is_object() || v.is_array()) {
            continue;
        }
        let key = value
            .map(|v| super::json::js_stringify(v).unwrap())
            .unwrap_or_else(|| "undefined".into());
        duplicate |= !ids.insert(key);
    }
    if duplicate {
        return Err(fail(f, "duplicate IDs"));
    }
    Ok(())
}
pub(crate) fn validate_captions(v: &Value) -> Result<Value, WorkError> {
    let list = array(v, "captions", 10000)?;
    unique(list, "captions")?;
    for c in list {
        object(c, "caption", &["id", "start", "end", "text", "style"])?;
        id(&c["id"], "caption.id")?;
        num(&c["start"], "caption.start", 0., MAX, true)?;
        num(&c["end"], "caption.end", n(&c["start"]) + 1., MAX, true)?;
        text(&c["text"], "caption.text", 10000, false)?;
        object(
            &c["style"],
            "caption.style",
            &["fontSize", "color", "background", "position", "safeArea"],
        )?;
        let s = &c["style"];
        num(&s["fontSize"], "caption.fontSize", 8., 300., false)?;
        for k in ["color", "background"] {
            let t = match s.get(k) {
                Some(v) => js_text(v)?,
                None => "undefined".into(),
            };
            if !t.strip_prefix('#').is_some_and(|s| {
                [6, 8].contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
            }) {
                return Err(fail(&format!("caption.{k}"), "expected hex color"));
            }
        }
        choice(
            &s["position"],
            "caption.position",
            &["top", "center", "bottom"],
        )?;
        num(&s["safeArea"], "caption.safeArea", 0., 0.4, false)?;
    }
    Ok(v.clone())
}
pub(crate) fn validate_storyboard(v: &Value) -> Result<Value, WorkError> {
    let list = array(v, "storyboard", 1000)?;
    unique(list, "storyboard")?;
    let mut total = 0.;
    for s in list {
        object(
            s,
            "scene",
            &[
                "id",
                "title",
                "duration",
                "narration",
                "assetId",
                "caption",
                "transition",
            ],
        )?;
        id(&s["id"], "scene.id")?;
        text(&s["title"], "scene.title", 1000, true)?;
        num(&s["duration"], "scene.duration", 1., MAX, true)?;
        total += n(&s["duration"]);
        if total > MAX {
            return Err(fail("storyboard.duration", "too long"));
        }
        text(&s["narration"], "scene.narration", 10000, true)?;
        if let Some(a) = s.get("assetId") {
            id(a, "scene.assetId")?;
        }
        if let Some(a) = s.get("caption") {
            text(a, "scene.caption", 10000, true)?;
        }
        choice(&s["transition"], "scene.transition", &["cut", "crossfade"])?;
    }
    Ok(v.clone())
}
pub fn validate(v: &Value, _context: &mut ValidationContext) -> Result<Value, WorkError> {
    object(
        v,
        "data",
        &[
            "width",
            "height",
            "timebase",
            "frameRate",
            "tracks",
            "captions",
            "storyboard",
        ],
    )?;
    for k in ["width", "height"] {
        num(&v[k], k, 16., 8192., true)?;
    }
    num(&v["timebase"], "timebase", 1., 1000000., true)?;
    let fr = &v["frameRate"];
    object(fr, "frameRate", &["numerator", "denominator"])?;
    num(&fr["numerator"], "frameRate.numerator", 1., 120000., true)?;
    num(&fr["denominator"], "frameRate.denominator", 1., 1001., true)?;
    let fps = n(&fr["numerator"]) / n(&fr["denominator"]);
    if !(1. ..=120.).contains(&fps) || n(&v["timebase"]) < fps {
        return Err(fail("frameRate", "unsupported frame rate/timebase"));
    }
    let tracks = array(&v["tracks"], "tracks", 64)?;
    unique(tracks, "tracks")?;
    let mut count = 0;
    let mut ids = HashSet::new();
    for t in tracks {
        object(
            t,
            "track",
            &["id", "name", "type", "muted", "locked", "gain", "clips"],
        )?;
        id(&t["id"], "track.id")?;
        text(&t["name"], "track.name", 200, false)?;
        choice(
            &t["type"],
            "track.type",
            &["video", "audio", "text", "overlay"],
        )?;
        boolean(&t["muted"], "track.muted")?;
        boolean(&t["locked"], "track.locked")?;
        num(&t["gain"], "track.gain", 0., 4., false)?;
        let clips = array(&t["clips"], "track.clips", MAX_CLIPS)?;
        count += clips.len();
        if count > MAX_CLIPS {
            return Err(fail("clips", "too many clips"));
        }
        for c in clips {
            object(
                c,
                "clip",
                &[
                    "id",
                    "kind",
                    "assetId",
                    "start",
                    "duration",
                    "sourceIn",
                    "speed",
                    "linkedGroupId",
                    "text",
                    "transform",
                    "audio",
                    "transition",
                ],
            )?;
            id(&c["id"], "clip.id")?;
            if !ids.insert(c["id"].as_str().unwrap()) {
                return Err(fail("clip.id", "duplicate ID"));
            }
            choice(
                &c["kind"],
                "clip.kind",
                &["video", "audio", "image", "text", "placeholder"],
            )?;
            if t["type"] == "audio" && c["kind"] != "audio" {
                return Err(fail("clip.kind", "audio tracks require audio clips"));
            }
            if t["type"] == "text" && c["kind"] != "text" {
                return Err(fail("clip.kind", "text tracks require titles"));
            }
            if let Some(a) = c.get("assetId") {
                id(a, "clip.assetId")?;
            }
            if ["video", "audio", "image"].iter().any(|k| c["kind"] == *k) && !truthy(&c["assetId"])
            {
                return Err(fail("clip.assetId", "media clip requires managed asset ID"));
            }
            num(&c["start"], "clip.start", 0., MAX, true)?;
            num(
                &c["duration"],
                "clip.duration",
                1.,
                MAX - n(&c["start"]),
                true,
            )?;
            num(&c["sourceIn"], "clip.sourceIn", 0., MAX, true)?;
            num(&c["speed"], "clip.speed", 0.25, 4., false)?;
            if n(&c["sourceIn"]) + n(&c["duration"]) * n(&c["speed"]) > MAX {
                return Err(fail("clip.sourceIn", "source range too long"));
            }
            if let Some(a) = c.get("linkedGroupId") {
                id(a, "clip.linkedGroupId")?;
            }
            if let Some(a) = c.get("text") {
                text(a, "clip.text", 10000, true)?;
            }
            let tr = &c["transform"];
            object(
                tr,
                "clip.transform",
                &["x", "y", "scale", "rotation", "fit", "crop"],
            )?;
            for k in ["x", "y"] {
                num(&tr[k], &format!("transform.{k}"), -32768., 32768., false)?;
            }
            num(&tr["scale"], "transform.scale", 0.01, 20., false)?;
            num(&tr["rotation"], "transform.rotation", -3600., 3600., false)?;
            choice(&tr["fit"], "transform.fit", &["contain", "cover"])?;
            let crop = &tr["crop"];
            object(crop, "crop", &["left", "top", "right", "bottom"])?;
            for k in ["left", "top", "right", "bottom"] {
                num(&crop[k], &format!("crop.{k}"), 0., 0.99, false)?;
            }
            if n(&crop["left"]) + n(&crop["right"]) >= 1.
                || n(&crop["top"]) + n(&crop["bottom"]) >= 1.
            {
                return Err(fail("crop", "empty image"));
            }
            let a = &c["audio"];
            object(
                a,
                "audio",
                &["gain", "muted", "fadeIn", "fadeOut", "ducking"],
            )?;
            num(&a["gain"], "audio.gain", 0., 4., false)?;
            boolean(&a["muted"], "audio.muted")?;
            for k in ["fadeIn", "fadeOut"] {
                num(&a[k], &format!("audio.{k}"), 0., n(&c["duration"]), true)?;
            }
            if let Some(d) = a.get("ducking") {
                object(
                    d,
                    "ducking",
                    &["amount", "attack", "release", "sidechainTrackId"],
                )?;
                num(&d["amount"], "ducking.amount", 0., 1., false)?;
                for k in ["attack", "release"] {
                    num(&d[k], &format!("ducking.{k}"), 0., MAX, true)?;
                }
                id(&d["sidechainTrackId"], "ducking.sidechainTrackId")?;
                if !tracks.iter().any(|t| t["id"] == d["sidechainTrackId"])
                    || d["sidechainTrackId"] == t["id"]
                {
                    return Err(fail(
                        "ducking.sidechainTrackId",
                        "missing or self-referencing track",
                    ));
                }
            }
            let tr = &c["transition"];
            object(tr, "transition", &["type", "duration"])?;
            choice(&tr["type"], "transition.type", &["cut", "crossfade"])?;
            num(
                &tr["duration"],
                "transition.duration",
                0.,
                n(&c["duration"]),
                true,
            )?;
            if tr["type"] == "cut" && n(&tr["duration"]) != 0. {
                return Err(fail("transition.duration", "cut has no duration"));
            }
        }
    }
    validate_captions(&v["captions"])?;
    validate_storyboard(&v["storyboard"])?;
    Ok(v.clone())
}
pub fn default_data() -> Value {
    json!({"width":1920,"height":1080,"timebase":30000,"frameRate":{"numerator":30,"denominator":1},"tracks":[{"id":"video-1","name":"Video 1","type":"video","muted":false,"locked":false,"gain":1,"clips":[]},{"id":"audio-1","name":"Audio 1","type":"audio","muted":false,"locked":false,"gain":1,"clips":[]},{"id":"titles-1","name":"Titles","type":"text","muted":false,"locked":false,"gain":1,"clips":[]}],"captions":[],"storyboard":[]})
}
fn create(input: Option<&Value>, ctx: &mut WorkContext) -> Result<Value, WorkError> {
    let empty = json!({});
    let input = input.unwrap_or(&empty);
    let id = property(Some(input), "id")?;
    let id = if id.is_none_or(Value::is_null) {
        json!(ctx.take_id()?)
    } else {
        id.unwrap().clone()
    };
    let mut out = json!({"id":id,"kind":"video","start":0,"duration":90000,"sourceIn":0,"speed":1});
    out.as_object_mut().unwrap().extend(spread(input)?);
    for (k, base) in [
        (
            "transform",
            json!({"x":0,"y":0,"scale":1,"rotation":0,"fit":"contain","crop":{"left":0,"top":0,"right":0,"bottom":0}}),
        ),
        (
            "audio",
            json!({"gain":1,"muted":false,"fadeIn":0,"fadeOut":0}),
        ),
        ("transition", json!({"type":"cut","duration":0})),
    ] {
        let mut base = base;
        base.as_object_mut().unwrap().extend(spread(&input[k])?);
        out[k] = base;
    }
    Ok(out)
}
pub(crate) fn n(v: &Value) -> f64 {
    v.as_f64().unwrap_or(f64::NAN)
}
fn frame(data: &Value, tick: f64) -> f64 {
    let fr = &data["frameRate"];
    frame_time(tick,n(&data["timebase"]),n(&fr["numerator"]),n(&fr["denominator"]))
}
pub(super) fn frame_time(tick:f64,timebase:f64,numerator:f64,denominator:f64)->f64{
    let frame=js_round(tick*numerator/(timebase*denominator));
    let result=js_round(frame*timebase*denominator/numerator);
    if result.is_nan() {
        result
    } else {
        result.max(0.)
    }
}
pub(super) fn playhead(data: &Value, tick: u32) -> u32 {
    frame(data, f64::from(tick)).min(duration(data)) as u32
}
pub(super) fn duration(data: &Value) -> f64 {
    data["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["clips"].as_array().unwrap())
        .map(|c| n(&c["start"]) + n(&c["duration"]))
        .chain(
            data["captions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| n(&c["end"])),
        )
        .fold(0., f64::max)
}
pub(crate) fn gain(data: Option<&Value>, track: &Value, clip: &Value, tick: f64) -> Result<f64, WorkError> {
    if property(Some(track), "muted")?.is_some_and(truthy) {
        return Ok(0.);
    }
    let audio = property(Some(clip), "audio")?;
    if property(audio, "muted")?.is_some_and(truthy) {
        return Ok(0.);
    }
    let a = audio.unwrap();
    if tick < n(&clip["start"]) || tick >= n(&clip["start"]) + n(&clip["duration"]) {
        return Ok(0.);
    }
    let local = tick - n(&clip["start"]);
    let mut gain = n(&track["gain"]) * n(&a["gain"]);
    if truthy(&a["fadeIn"]) {
        gain *= (local / n(&a["fadeIn"])).min(1.);
    }
    if truthy(&a["fadeOut"]) {
        gain *= ((n(&clip["duration"]) - local) / n(&a["fadeOut"])).min(1.);
    }
    if let Some(d) = a.get("ducking").filter(|d| truthy(d)) {
        let tracks = method_array(property(data, "tracks")?, "find", "data.tracks")?;
        let mut side = None;
        for t in tracks {
            if property(Some(t), "id")? == d.get("sidechainTrackId") {
                side = Some(t);
                break;
            }
        }
        let mut envelope: f64 = 0.;
        if let Some(side) = side.filter(|s| !truthy(&s["muted"]) && n(&s["gain"]) > 0.) {
            let clips = side["clips"]
                .as_array()
                .ok_or_else(|| WorkError::plain("TypeError", "side.clips is not iterable"))?;
            for c in clips {
                if truthy(&c["audio"]["muted"]) || n(&c["audio"]["gain"]) <= 0. {
                    continue;
                }
                let end = n(&c["start"]) + n(&c["duration"]);
                if tick >= n(&c["start"]) && tick < end {
                    envelope = envelope.max(if truthy(&d["attack"]) {
                        ((tick - n(&c["start"])) / n(&d["attack"])).min(1.)
                    } else {
                        1.
                    });
                } else if tick >= end && truthy(&d["release"]) && tick < end + n(&d["release"]) {
                    envelope = envelope.max(1. - (tick - end) / n(&d["release"]));
                }
            }
        }
        gain *= 1. - envelope * (1. - n(&d["amount"]));
    }
    Ok(gain)
}
fn bound(c: &mut Value) {
    for k in ["fadeIn", "fadeOut"] {
        c["audio"][k] = json!(n(&c["audio"][k]).min(n(&c["duration"])));
    }
    c["transition"]["duration"] = json!(n(&c["transition"]["duration"]).min(n(&c["duration"])));
}
// Both the original single-group command and the timeline-wide cut use the
// same rounded source position, linked IDs and fade/transition limits.
pub(super) fn split_clip(
    c: &mut Value, tick: f64, id: Option<&Value>, primary: bool,
) -> Result<Value, WorkError> {
    if tick <= n(&c["start"]) || tick >= n(&c["start"]) + n(&c["duration"]) {
        return Err(error("Linked clip cannot split at this time"));
    }
    let left = tick - n(&c["start"]);
    let mut right = c.clone();
    let suffix = || id.map(js_text).transpose().map(|s| s.unwrap_or_else(|| "undefined".into()));
    if primary {
        set_optional(&mut right, "id", id);
    } else {
        right["id"] = json!(format!("{}:{}", suffix()?, js_text(&c["id"])?));
    }
    right["start"] = json!(tick);
    right["duration"] = json!(n(&c["duration"]) - left);
    right["sourceIn"] = json!(js_round(n(&c["sourceIn"]) + left * n(&c["speed"])));
    if truthy(&c["linkedGroupId"]) {
        right["linkedGroupId"] = json!(format!(
            "{}:split:{}", js_text(&c["linkedGroupId"])?, suffix()?
        ));
    }
    c["duration"] = json!(left);
    bound(c);
    bound(&mut right);
    Ok(right)
}
fn editable(t: &Value) -> Result<(), WorkError> {
    if truthy(&t["locked"]) {
        Err(error("Track is locked"))
    } else {
        Ok(())
    }
}
fn selected(d: &Value, id: &Value) -> Result<(usize, usize), WorkError> {
    for (ti, t) in d["tracks"].as_array().unwrap().iter().enumerate() {
        if let Some(ci) = t["clips"]
            .as_array()
            .unwrap()
            .iter()
            .position(|c| c["id"] == *id)
        {
            return Ok((ti, ci));
        }
    }
    Err(error("Clip not found"))
}
fn ripple(t: &mut Value, after: f64, delta: f64, ignore: &[Value]) {
    for c in t["clips"].as_array_mut().unwrap() {
        if !ignore.contains(&c["id"]) && n(&c["start"]) >= after {
            c["start"] = json!((n(&c["start"]) + delta).max(0.));
        }
    }
}
fn keys(p: Option<&Value>, allowed: &[&str]) -> Result<(), WorkError> {
    let Some(p) = p.filter(|p| truthy(p)) else {
        return Err(error("Unsupported clip edit"));
    };
    if enumerable_keys(p)
        .iter()
        .any(|k| !allowed.contains(&k.as_str()))
    {
        return Err(error("Unsupported clip edit"));
    }
    Ok(())
}
pub(crate) fn enumerable_keys(v: &Value) -> Vec<String> {
    match v {
        Value::Object(m) => js_object_keys(m).iter().map(|s| s.to_string()).collect(),
        Value::Array(a) => (0..a.len()).map(|i| i.to_string()).collect(),
        Value::String(s) => (0..utf16_len(s)).map(|i| i.to_string()).collect(),
        _ => vec![],
    }
}
fn assign(target: &mut Value, source: &Value) -> Result<(), WorkError> {
    target
        .as_object_mut()
        .unwrap()
        .extend(validated_spread(source)?);
    Ok(())
}
/// Only for an object immediately checked against a closed schema. Numeric keys
/// from a non-BMP string are rejected before any spread value is read. Retain the
/// keys to preserve ordinary validation error precedence; none can escape validation.
pub(crate) fn validated_spread(
    source: &Value,
) -> Result<serde_json::Map<String, Value>, WorkError> {
    if source
        .as_str()
        .is_some_and(|s| s.chars().any(|c| c.len_utf16() > 1))
    {
        return Ok(enumerable_keys(source)
            .into_iter()
            .map(|key| (key, Value::Null))
            .collect());
    }
    spread(source)
}
fn set_optional(target: &mut Value, k: &str, v: Option<&Value>) {
    if let Some(v) = v {
        target[k] = v.clone();
    } else {
        target.as_object_mut().unwrap().remove(k);
    }
}
fn apply(value: &Value, op: Option<&Value>) -> Result<Value, WorkError> {
    let mut d = validate(value, &mut ValidationContext::default())?;
    property(op, "type")?;
    let op = op.unwrap();
    let typ = op["type"].as_str().unwrap_or("");
    match typ {
        "addTrack" => {
            for t in d["tracks"].as_array().unwrap() {
                if Some(&t["id"]) == property(op.get("track"), "id")? {
                    return Err(error("Duplicate track"));
                }
            }
            let track = op.get("track").cloned().unwrap_or(Value::Null);
            d["tracks"].as_array_mut().unwrap().push(track);
        }
        "track" | "addClip" => {
            let index = d["tracks"]
                .as_array()
                .unwrap()
                .iter()
                .position(|t| t["id"] == op["trackId"])
                .ok_or_else(|| error("Track not found"))?;
            let t = &mut d["tracks"][index];
            if typ == "track" {
                keys(op.get("patch"), &["name", "muted", "locked", "gain"])?;
                assign(t, &op["patch"])?;
            } else {
                editable(t)?;
                t["clips"].as_array_mut().unwrap().push(op["clip"].clone());
            }
        }
        "project" => {
            keys(
                op.get("patch"),
                &["width", "height", "timebase", "frameRate"],
            )?;
            if op["patch"]
                .get("timebase")
                .is_some_and(|t| *t != d["timebase"])
                && duration(&d) > 0.
            {
                return Err(error("Timebase cannot change after clips are added"));
            }
            assign(&mut d, &op["patch"])?;
        }
        _ => {
            let (ti, ci) = selected(&d, &op["clipId"])?;
            let clip = d["tracks"][ti]["clips"][ci].clone();
            let mut group = Vec::new();
            for t in d["tracks"].as_array().unwrap() {
                for c in t["clips"].as_array().unwrap() {
                    if c["id"] == clip["id"]
                        || (truthy(&clip["linkedGroupId"])
                            && c["linkedGroupId"] == clip["linkedGroupId"])
                    {
                        editable(t)?;
                        group.push(c.clone());
                    }
                }
            }
            let ignore: Vec<Value> = group.iter().map(|c| c["id"].clone()).collect();
            let old_end = n(&clip["start"]) + n(&clip["duration"]);
            let rip = truthy(&op["ripple"]);
            match typ {
                "delete" => {
                    for c in &group {
                        let (ti, _) = selected(&d, &c["id"])?;
                        let t = &mut d["tracks"][ti];
                        t["clips"]
                            .as_array_mut()
                            .unwrap()
                            .retain(|x| x["id"] != c["id"]);
                        if rip {
                            ripple(
                                t,
                                n(&c["start"]) + n(&c["duration"]),
                                -n(&c["duration"]),
                                &ignore,
                            );
                        }
                    }
                }
                "split" => {
                    let tick = frame(
                        &d,
                        op.get("tick")
                            .map(js_number)
                            .transpose()?
                            .unwrap_or(f64::NAN),
                    );
                    if tick <= n(&clip["start"]) || tick >= old_end {
                        return Err(error("Split must be inside clip"));
                    }
                    for c in &group {
                        let (ti, ci) = selected(&d, &c["id"])?;
                        let right = split_clip(
                            &mut d["tracks"][ti]["clips"][ci], tick, op.get("id"), c["id"] == clip["id"],
                        )?;
                        d["tracks"][ti]["clips"]
                            .as_array_mut()
                            .unwrap()
                            .insert(ci + 1, right);
                    }
                }
                "trim" => {
                    let start = frame(
                        &d,
                        op.get("start")
                            .map(js_number)
                            .transpose()?
                            .unwrap_or(f64::NAN),
                    );
                    let end = frame(
                        &d,
                        op.get("end")
                            .map(js_number)
                            .transpose()?
                            .unwrap_or(f64::NAN),
                    );
                    if start < n(&clip["start"]) || end > old_end || end <= start {
                        return Err(error(
                            "Trim must retain a positive interval inside the clip",
                        ));
                    }
                    let left = start - n(&clip["start"]);
                    let right = old_end - end;
                    for c in &group {
                        if n(&c["duration"]) <= left + right {
                            return Err(error("Linked clip trim exceeds source"));
                        }
                        let (ti, ci) = selected(&d, &c["id"])?;
                        let before = n(&c["start"]) + n(&c["duration"]);
                        let target = &mut d["tracks"][ti]["clips"][ci];
                        target["sourceIn"] =
                            json!(js_round(n(&c["sourceIn"]) + left * n(&c["speed"])));
                        target["start"] = json!(n(&c["start"]) + if rip { 0. } else { left });
                        target["duration"] = json!(n(&c["duration"]) - left - right);
                        bound(target);
                        if rip {
                            ripple(&mut d["tracks"][ti], before, -left - right, &ignore);
                        }
                    }
                }
                "speed" => {
                    let speed = n(&op["speed"]);
                    if !speed.is_finite() || !(0.25..=4.).contains(&speed) {
                        return Err(error("Speed must be 0.25–4"));
                    }
                    for c in &group {
                        let (ti, ci) = selected(&d, &c["id"])?;
                        let before = n(&c["start"]) + n(&c["duration"]);
                        let duration =
                            frame(&d, n(&c["duration"]) * n(&c["speed"]) / speed).max(1.);
                        let target = &mut d["tracks"][ti]["clips"][ci];
                        target["speed"] = json!(speed);
                        target["duration"] = json!(duration);
                        bound(target);
                        if rip {
                            ripple(
                                &mut d["tracks"][ti],
                                before,
                                n(&c["start"]) + duration - before,
                                &ignore,
                            );
                        }
                    }
                }
                "move" => {
                    let start = frame(
                        &d,
                        op.get("start")
                            .map(js_number)
                            .transpose()?
                            .unwrap_or(f64::NAN),
                    );
                    let delta = start - n(&clip["start"]);
                    for c in &group {
                        if n(&c["start"]) + delta < 0. {
                            return Err(error("Linked clip would start before zero"));
                        }
                        let (ti, ci) = selected(&d, &c["id"])?;
                        d["tracks"][ti]["clips"][ci]["start"] = json!(n(&c["start"]) + delta);
                    }
                    if truthy(&op["trackId"]) && op["trackId"] != d["tracks"][ti]["id"] {
                        let target = d["tracks"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .position(|t| t["id"] == op["trackId"])
                            .ok_or_else(|| error("Track not found"))?;
                        editable(&d["tracks"][target])?;
                        let moved = d["tracks"][ti]["clips"].as_array_mut().unwrap().remove(ci);
                        d["tracks"][target]["clips"]
                            .as_array_mut()
                            .unwrap()
                            .push(moved);
                    }
                }
                "duplicate" => {
                    for c in &group {
                        let (ti, _) = selected(&d, &c["id"])?;
                        let mut copy = c.clone();
                        if c["id"] == clip["id"] {
                            set_optional(&mut copy, "id", op.get("id"));
                        } else {
                            copy["id"] = json!(format!(
                                "{}:{}",
                                op.get("id")
                                    .map(js_text)
                                    .transpose()?
                                    .unwrap_or_else(|| "undefined".into()),
                                js_text(&c["id"])?
                            ));
                        }
                        copy["start"] = json!(n(&c["start"]) + n(&c["duration"]));
                        if truthy(&c["linkedGroupId"]) {
                            copy["linkedGroupId"] = json!(format!(
                                "{}:copy:{}",
                                js_text(&c["linkedGroupId"])?,
                                op.get("id")
                                    .map(js_text)
                                    .transpose()?
                                    .unwrap_or_else(|| "undefined".into())
                            ));
                        }
                        d["tracks"][ti]["clips"].as_array_mut().unwrap().push(copy);
                    }
                }
                "replaceMedia" => {
                    if !["video", "audio", "image"].iter().any(|k| op["kind"] == *k) {
                        return Err(error("Unsupported replacement media"));
                    }
                    let c = &mut d["tracks"][ti]["clips"][ci];
                    c["kind"] = op["kind"].clone();
                    set_optional(c, "assetId", op.get("assetId"));
                    c["sourceIn"] = json!(0);
                    c["speed"] = json!(1);
                    c.as_object_mut().unwrap().remove("text");
                }
                "update" => {
                    keys(
                        op.get("patch"),
                        &["text", "transform", "audio", "transition", "duration"],
                    )?;
                    let p = &op["patch"];
                    let c = &mut d["tracks"][ti]["clips"][ci];
                    for k in ["transform", "audio", "transition"] {
                        if truthy(&p[k]) {
                            assign(&mut c[k], &p[k])?;
                        }
                    }
                    if let Some(text) = p.get("text") {
                        c["text"] = text.clone();
                    }
                    if let Some(dur) = p.get("duration") {
                        if !["image", "text", "placeholder"]
                            .iter()
                            .any(|k| c["kind"] == *k)
                        {
                            return Err(error("Use trim for media duration"));
                        }
                        c["duration"] = dur.clone();
                        bound(c);
                    }
                }
                _ => return Err(error("Unsupported video operation")),
            }
        }
    }
    validate(&d, &mut ValidationContext::default())
}
fn output(v: f64) -> Result<Value, WorkError> {
    if !v.is_finite() {
        Err(WorkError::plain(
            "UnsupportedWorkBoundary",
            "Video output is not a finite JSON number.",
        ))
    } else {
        Ok(json!(v))
    }
}
fn checked_frame(data: Option<&Value>, tick: Option<&Value>) -> Result<f64, WorkError> {
    let fr = property(data, "frameRate")?;
    let numerator = property(fr, "numerator")?;
    let tick = tick.map(js_number).transpose()?.unwrap_or(f64::NAN);
    let numerator = numerator.map(js_number).transpose()?.unwrap_or(f64::NAN);
    let tb = property(data, "timebase")?;
    let denominator = property(fr, "denominator")?;
    let tb = tb.map(js_number).transpose()?.unwrap_or(f64::NAN);
    let denominator = denominator.map(js_number).transpose()?.unwrap_or(f64::NAN);
    let frame = js_round(tick * numerator / (tb * denominator));
    let at = js_round(frame * tb * denominator / numerator);
    Ok(if at.is_nan() { at } else { at.max(0.) })
}
fn method_array<'a>(
    value: Option<&'a Value>,
    method: &str,
    expression: &str,
) -> Result<&'a Vec<Value>, WorkError> {
    property(value, method)?;
    value.unwrap().as_array().ok_or_else(|| {
        WorkError::plain(
            "TypeError",
            format!("{expression}.{method} is not a function"),
        )
    })
}
pub fn call(export: &str, args: &[Value], ctx: &mut WorkContext) -> Result<Value, WorkError> {
    let empty = Value::Null;
    let d = args.first().unwrap_or(&empty);
    match export {
        "validateVideoData" => validate(d, &mut ValidationContext::default()),
        "validateVideoCaptions" => validate_captions(d),
        "validateVideoStoryboard" => validate_storyboard(d),
        "createDefaultVideoData" => Ok(default_data()),
        "createVideoClip" => create(args.first(), ctx),
        "applyVideoOperation" => apply(d, args.get(1)),
        "videoDuration" => {
            let tracks = method_array(property(args.first(), "tracks")?, "flatMap", "data.tracks")?;
            let mut max: f64 = 0.;
            for t in tracks {
                for c in method_array(property(Some(t), "clips")?, "map", "t.clips")? {
                    let a = property(Some(c), "start")?;
                    let b = property(Some(c), "duration")?;
                    let end = match (a, b) {
                        (Some(a), Some(b)) => js_number(&js_add(a, b)?)?,
                        _ => f64::NAN,
                    };
                    if end.is_nan() {
                        max = f64::NAN;
                    } else if !max.is_nan() {
                        max = max.max(end);
                    }
                }
            }
            for c in method_array(property(args.first(), "captions")?, "map", "data.captions")? {
                let end = property(Some(c), "end")?
                    .map(js_number)
                    .transpose()?
                    .unwrap_or(f64::NAN);
                if end.is_nan() {
                    max = f64::NAN;
                } else if !max.is_nan() {
                    max = max.max(end);
                }
            }
            output(max)
        }
        "frameTick" => output(checked_frame(args.first(), args.get(1))?),
        "snapTick" => {
            let options = args.get(2);
            if options == Some(&Value::Null) {
                return Err(WorkError::plain(
                    "TypeError",
                    "Cannot read properties of null (reading 'excludeIds')",
                ));
            }
            let tick = args.get(1).map(js_number).transpose()?.unwrap_or(f64::NAN);
            let mut best = checked_frame(args.first(), args.get(1))?;
            let threshold = options
                .and_then(|o| o.get("threshold"))
                .cloned()
                .unwrap_or(json!(0));
            let mut delta = js_number(&js_add(&threshold, &json!(1))?)?;
            let threshold = js_number(&threshold)?;
            let exclude = options
                .and_then(|o| o.get("excludeIds"))
                .cloned()
                .unwrap_or(json!([]));
            for t in method_array(property(args.first(), "tracks")?, "flatMap", "data.tracks")? {
                for c in method_array(property(Some(t), "clips")?, "filter", "t.clips")? {
                    property(Some(c), "id")?;
                    let excluded = if let Some(a) = exclude.as_array() {
                        a.contains(&c["id"])
                    } else if let Some(s) = exclude.as_str() {
                        s.contains(&js_text(&c["id"])?)
                    } else {
                        return Err(WorkError::plain(
                            "TypeError",
                            "excludeIds.includes is not a function",
                        ));
                    };
                    if excluded {
                        continue;
                    }
                    for point in [n(&c["start"]), n(&c["start"]) + n(&c["duration"])] {
                        let distance = (point - tick).abs();
                        if distance <= threshold && distance < delta {
                            best = point;
                            delta = distance;
                        }
                    }
                }
            }
            output(best)
        }
        "audioGainAtTick" => {
            if property(args.get(1), "muted")?.is_some_and(truthy) {
                return Ok(json!(0));
            }
            let audio = property(args.get(2), "audio")?;
            if property(audio, "muted")?.is_some_and(truthy) {
                return Ok(json!(0));
            }
            property(args.get(2), "start")?;
            output(gain(
                args.first(),
                &args[1],
                &args[2],
                args.get(3).map(js_number).transpose()?.unwrap_or(f64::NAN),
            )?)
        }
        "sampleVideoAtTick" => {
            let at = checked_frame(args.first(), args.get(1))?;
            let mut out = vec![];
            for (ti, t) in
                method_array(property(args.first(), "tracks")?, "flatMap", "data.tracks")?
                    .iter()
                    .enumerate()
            {
                for c in method_array(property(Some(t), "clips")?, "filter", "track.clips")? {
                    property(Some(c), "start")?;
                    if n(&c["start"]) <= at && at < n(&c["start"]) + n(&c["duration"]) {
                        property(c.get("transition"), "type")?;
                        let opacity = if c["transition"]["type"] == "crossfade"
                            && truthy(&c["transition"]["duration"])
                        {
                            ((at - n(&c["start"])) / n(&c["transition"]["duration"])).min(1.)
                        } else {
                            1.
                        };
                        out.push(json!({"trackId":t["id"],"trackIndex":ti,"track":t,"clip":c,"sourceTick":js_round(n(&c["sourceIn"])+(at-n(&c["start"]))*n(&c["speed"])),"opacity":opacity,"gain":gain(Some(d),t,c,at)?}));
                    }
                }
            }
            Ok(json!(out))
        }
        _ => Err(WorkError::unsupported("work-video-operations", export)),
    }
}
