//! Caption edits, Unicode line breaking, and SRT/VTT strings. No rendering or I/O.
use super::{
    json::{js_round, utf16_len},
    scene::{js_add, js_text, spread},
    video::{enumerable_keys, error, n, property, validate_captions, validated_spread},
    WorkContext, WorkError,
};
use serde_json::{json, Value};
pub fn default_style() -> Value {
    json!({"fontSize":48,"color":"#ffffff","background":"#000000","position":"bottom","safeArea":0.1})
}
fn create(input: Option<&Value>, ctx: &mut WorkContext) -> Result<Value, WorkError> {
    let empty = json!({});
    let input = input.unwrap_or(&empty);
    property(Some(input), "id")?;
    let id = match input.get("id") {
        Some(v) => v.clone(),
        None => json!(ctx.take_id()?),
    };
    let mut style = default_style();
    style
        .as_object_mut()
        .unwrap()
        .extend(validated_spread(input.get("style").unwrap_or(&json!({})))?);
    let value = json!({"id":id,"start":input.get("start").unwrap_or(&json!(0)),"end":input.get("end").unwrap_or(&json!(30000)),"text":input.get("text").unwrap_or(&json!("Caption")),"style":style});
    let output = validate_captions(&json!([value]))?;
    Ok(output[0].clone())
}
fn in_ranges(c: char, ranges: &[(u32, u32)]) -> bool {
    let n = c as u32;
    ranges
        .binary_search_by(|&(a, b)| {
            if n < a {
                std::cmp::Ordering::Greater
            } else if n > b {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
        .is_ok()
}
fn whitespace(c: char) -> bool {
    super::document::js_whitespace(c)
}
fn weight(c: char) -> f64 {
    if in_ranges(c, MARKS) {
        0.
    } else if matches!(c as u32,0x2e80..=0xa4cf|0xac00..=0xd7ff|0xf900..=0xfaff|0xfe10..=0xfe6f|0xff01..=0xff60|0xffe0..=0xffe6)
        || in_ranges(c, PICTOGRAPHIC)
    {
        1.
    } else if whitespace(c) {
        0.33
    } else {
        0.6
    }
}
fn wrap(text: &Value, options: Option<&Value>) -> Result<Value, WorkError> {
    if options.is_none_or(Value::is_null) {
        return Err(WorkError::plain(
            "TypeError",
            if options.is_none() {
                "Cannot destructure property 'width' of 'undefined' as it is undefined."
            } else {
                "Cannot destructure property 'width' of 'object null' as it is null."
            },
        ));
    }
    let o = options.unwrap();
    let width = n(&o["width"]);
    let size = n(&o["fontSize"]);
    let Some(text) = text.as_str() else {
        return Err(error("Invalid caption layout"));
    };
    Ok(json!(wrap_for_export(text,width,size)?))
}
pub fn wrap_for_export(text:&str,width:f64,size:f64)->Result<String,WorkError>{
    if utf16_len(text)>10000 || !width.is_finite() || width <= 0. || !size.is_finite() || size <= 0. {
        return Err(error("Invalid caption layout"));
    }
    let mut lines = Vec::<String>::new();
    for paragraph in text.split('\n') {
        let mut current = Vec::<char>::new();
        let mut current_width = 0.;
        for ch in paragraph.chars() {
            if !current.is_empty() && current_width + weight(ch) * size > width {
                let space = current.iter().rposition(|&c| whitespace(c));
                if let Some(i) = space.filter(|&i| i > 0) {
                    lines.push(
                        current[..i]
                            .iter()
                            .collect::<String>()
                            .trim_end_matches(whitespace)
                            .into(),
                    );
                    current = current[i + 1..].to_vec();
                    let skip = current.iter().take_while(|&&c| whitespace(c)).count();
                    current.drain(..skip);
                } else {
                    lines.push(current.iter().collect());
                    current.clear();
                }
                current_width = current.iter().map(|&c| weight(c) * size).sum();
                if current.is_empty() && whitespace(ch) {
                    continue;
                }
            }
            current.push(ch);
            current_width += weight(ch) * size;
        }
        lines.push(current.iter().collect());
    }
    Ok(lines.join("\n"))
}
fn timestamp(value: &str) -> Result<f64, WorkError> {
    let bad = || error("Invalid subtitle timestamp");
    let sep = value.rfind(['.', ',']).ok_or_else(bad)?;
    let ms = &value[sep + 1..];
    if ms.len() != 3 || !ms.bytes().all(|b| b.is_ascii_digit()) {
        return Err(bad());
    }
    let parts: Vec<&str> = value[..sep].split(':').collect();
    if ![2, 3].contains(&parts.len())
        || parts.iter().any(|s| !s.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err(bad());
    }
    let (h, min, sec) = if parts.len() == 3 {
        if parts[0].len() < 2 {
            return Err(bad());
        }
        (
            parts[0].parse::<f64>().unwrap_or(f64::INFINITY),
            parts[1],
            parts[2],
        )
    } else {
        (0., parts[0], parts[1])
    };
    if min.len() != 2 || sec.len() != 2 {
        return Err(bad());
    }
    let min = min.parse::<f64>().map_err(|_| bad())?;
    let sec = sec.parse::<f64>().map_err(|_| bad())?;
    if min > 59. || sec > 59. {
        return Err(bad());
    }
    Ok((h * 3600. + min * 60. + sec) * 1000. + ms.parse::<f64>().unwrap())
}
fn safe_positive(v: &Value) -> bool {
    v.as_f64()
        .is_some_and(|n| n > 0. && n.fract() == 0. && n <= 9007199254740991.)
}
fn options<'a>(options: Option<&'a Value>, key: &str) -> Result<Option<&'a Value>, WorkError> {
    match options {
        None => Ok(None),
        Some(v) => property(Some(v), key),
    }
}
#[derive(Debug)]
pub struct SubtitleImport { pub(crate) timebase:u64, pub(crate) cues:Value }
impl SubtitleImport {
    pub fn parse(text:String,timebase:u64)->Result<Self,WorkError>{
        let mut ctx=WorkContext{now:String::new(),ids:Vec::new(),next_id:0};
        let mut cues=import(&Value::String(text),Some(&json!({"timebase":timebase})),&mut ctx)?;
        // Saved documents use JavaScript's integral JSON representation for validated ticks.
        for cue in cues.as_array_mut().ok_or_else(||error("Invalid subtitles"))? {
            for key in ["start","end"] {cue[key]=json!(cue[key].as_f64().ok_or_else(||error("Invalid subtitle timing"))? as u32);}
        }
        Ok(Self{timebase,cues})
    }
}
fn import(text: &Value, opts: Option<&Value>, ctx: &mut WorkContext) -> Result<Value, WorkError> {
    // Destructuring options is evaluated before the function body.
    let tb = options(opts, "timebase")?.cloned().unwrap_or(json!(30000));
    let offset = options(opts, "offset")?.cloned().unwrap_or(json!(0));
    let Some(text) = text.as_str().filter(|s| utf16_len(s) <= 5 * 1024 * 1024) else {
        return Err(error("Subtitle file too large"));
    };
    if !safe_positive(&tb) {
        return Err(error("Invalid timebase"));
    }
    let clean = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let clean = clean.trim_matches(whitespace);
    // The JS separator is /\n\s*\n/: whitespace-only lines, including ECMAScript
    // whitespace spanning newlines, delimit cues. Preserve other whitespace verbatim.
    let mut blocks = Vec::new();
    let mut start = 0;
    let bytes = clean.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'\n' {
            let mut last = None;
            for (off, ch) in clean[at + 1..].char_indices() {
                if !whitespace(ch) {
                    break;
                }
                if ch == '\n' {
                    last = Some(at + 1 + off + 1);
                }
            }
            if let Some(end) = last {
                blocks.push(&clean[start..at]);
                start = end;
                at = end;
                continue;
            }
        }
        at += 1;
    }
    blocks.push(&clean[start..]);
    let mut captions = Vec::new();
    for block in blocks {
        let lines: Vec<&str> = block.split('\n').collect();
        let first = lines[0];
        let is_header = first.trim_matches(whitespace) == "WEBVTT";
        let ignored = ["NOTE", "STYLE", "REGION"].iter().any(|s| {
            first
                .strip_prefix(s)
                .is_some_and(|tail| tail.is_empty() || tail.chars().next().is_some_and(whitespace))
        });
        if is_header || ignored {
            if is_header && lines.len() > 1 {
                return Err(error("Unsupported VTT header metadata"));
            }
            continue;
        }
        let at = lines
            .iter()
            .position(|l| l.contains("-->"))
            .ok_or_else(|| error("Subtitle cue is missing timing"))?;
        if at > 1 {
            return Err(error("Invalid subtitle cue"));
        }
        let timing = lines[at];
        let Some(arrow) = timing.find("-->") else {
            unreachable!()
        };
        let left = &timing[..arrow];
        let right = &timing[arrow + 3..];
        let start = left.trim_end_matches(whitespace);
        let end = right.trim_matches(whitespace);
        if start.is_empty()
            || end.is_empty()
            || start.chars().any(whitespace)
            || end.chars().any(whitespace)
            || start.len() == left.len()
            || right.chars().next().is_none_or(|c| !whitespace(c))
        {
            return Err(error("Unsupported subtitle cue settings"));
        }
        let start = js_add(
            &json!(js_round(timestamp(start)? * n(&tb) / 1000.)),
            &offset,
        )?;
        let end = js_add(&json!(js_round(timestamp(end)? * n(&tb) / 1000.)), &offset)?;
        captions.push(create(Some(&json!({"id":format!("subtitle-{}",captions.len()+1),"start":start,"end":end,"text":lines[at+1..].join("\n")})),ctx)?);
    }
    validate_captions(&json!(captions))
}
fn format_time(tick: f64, timebase: f64, separator: char) -> String {
    let mut ms = js_round(tick / timebase * 1000.);
    let h = (ms / 3600000.).floor();
    ms -= h * 3600000.;
    let m = (ms / 60000.).floor();
    ms -= m * 60000.;
    let s = (ms / 1000.).floor();
    ms -= s * 1000.;
    format!("{h:02.0}:{m:02.0}:{s:02.0}{separator}{ms:03.0}")
}
const EMPTY_LINE_WARNING:&str="Empty lines inside or at the edges of captions are removed in subtitle exports.";
fn export(value: &Value, opts: Option<&Value>) -> Result<Value, WorkError> {
    let tb = options(opts, "timebase")?.cloned().unwrap_or(json!(30000));
    let format = options(opts, "format")?.cloned().unwrap_or(json!("srt"));
    let (text, _) = render_saved_captions(value, &tb, &format)?;
    Ok(Value::String(text))
}

pub fn render_saved_captions(
    value: &Value,
    timebase: &Value,
    format: &Value,
) -> Result<(String, Vec<String>), WorkError> {
    let validated = validate_captions(value)?;
    if !["srt", "vtt"].iter().any(|s| format == *s) || !safe_positive(timebase) {
        return Err(error("Invalid subtitle export options"));
    }
    let cues = validated
        .as_array()
        .unwrap()
        .iter()
        .map(|c| SubtitleCue {
            start: n(&c["start"]) as u32,
            end: n(&c["end"]) as u32,
            text: c["text"].as_str().unwrap().to_owned(),
        })
        .collect();
    render_subtitles(cues, n(timebase) as u64, format.as_str().unwrap())
}

/// Only the fields needed by subtitle formats leave the selected saved document.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubtitleCue {
    pub start: u32,
    pub end: u32,
    pub text: String,
}

pub fn render_subtitles(
    mut cues: Vec<SubtitleCue>,
    timebase: u64,
    format: &str,
) -> Result<(String, Vec<String>), WorkError> {
    use std::fmt::Write;
    if !matches!(format, "srt" | "vtt") || !(1..=9_007_199_254_740_991).contains(&timebase) {
        return Err(error("Invalid subtitle export options"));
    }
    if cues.len() > 10_000
        || cues.iter().any(|cue| {
            cue.end <= cue.start
                || cue.end > i32::MAX as u32
                || utf16_len(&cue.text) > 10_000
                || cue.text.trim_matches(whitespace).is_empty()
                || cue
                    .text
                    .chars()
                    .any(|ch| matches!(ch as u32, 0..=8 | 11 | 12 | 14..=31))
        })
    {
        return Err(error("Invalid subtitle cues"));
    }
    cues.sort_by_key(|cue| (cue.start, cue.end));
    let srt = format == "srt";
    let separator = if srt { ',' } else { '.' };
    let mut output = String::from(if srt { "" } else { "WEBVTT\n\n" });
    let mut removed_lines = false;
    for (index, cue) in cues.iter().enumerate() {
        if index > 0 {
            output.push_str("\n\n");
        }
        if srt {
            writeln!(output, "{}", index + 1).unwrap();
        }
        let start = format_time(f64::from(cue.start), timebase as f64, separator);
        let end = format_time(f64::from(cue.end), timebase as f64, separator);
        writeln!(output, "{start} --> {end}").unwrap();
        let mut first = true;
        for line in cue.text.split('\n') {
            if line.trim_matches(whitespace).is_empty() {
                removed_lines = true;
                continue;
            }
            if !first {
                output.push('\n');
            }
            output.push_str(line);
            first = false;
        }
    }
    output.push('\n');
    let warnings = if removed_lines {
        vec![EMPTY_LINE_WARNING.into()]
    } else {
        Vec::new()
    };
    Ok((output, warnings))
}
fn includes(ids: Option<&Value>, id: &Value) -> Result<bool, WorkError> {
    property(ids, "includes")?;
    let ids = ids.unwrap();
    if let Some(a) = ids.as_array() {
        Ok(a.contains(id))
    } else if let Some(s) = ids.as_str() {
        Ok(s.contains(&js_text(id)?))
    } else {
        Err(WorkError::plain(
            "TypeError",
            "op.ids.includes is not a function",
        ))
    }
}
pub(super) fn apply(value: &Value, op: Option<&Value>, ctx: &mut WorkContext) -> Result<Value, WorkError> {
    let validated = validate_captions(value)?;
    let mut captions = validated.as_array().unwrap().clone();
    property(op, "type")?;
    let op = op.unwrap();
    match op["type"].as_str().unwrap_or("") {
        "add" => captions.push(create(op.get("caption"), ctx)?),
        "offset" => {
            for c in &mut captions {
                for k in ["start", "end"] {
                    c[k] = if let Some(ticks) = op.get("ticks") {
                        js_add(&c[k], ticks)?
                    } else {
                        Value::Null
                    };
                }
            }
        }
        "merge" => {
            let mut selected = Vec::new();
            for c in &captions {
                if includes(op.get("ids"), &c["id"])? {
                    selected.push(c.clone());
                }
            }
            selected.sort_by(|a, b| n(&a["start"]).partial_cmp(&n(&b["start"])).unwrap());
            if selected.len() < 2 {
                return Err(error("Select at least two captions"));
            }
            let mut merged = selected[0].clone();
            // Validated caption times are integers. Keep the selected source
            // representation for the saved snapshot's archival round trip.
            merged["end"] = selected.iter()
                .max_by(|a,b| n(&a["end"]).total_cmp(&n(&b["end"])))
                .unwrap()["end"].clone();
            merged["text"] = json!(selected
                .iter()
                .map(|c| c["text"].as_str().unwrap())
                .collect::<Vec<_>>()
                .join("\n"));
            let mut retained = Vec::new();
            for c in captions {
                if !includes(op.get("ids"), &c["id"])? {
                    retained.push(c);
                }
            }
            retained.push(merged);
            return validate_captions(&json!(retained));
        }
        typ => {
            let i = captions
                .iter()
                .position(|c| c["id"] == op["id"])
                .ok_or_else(|| error("Caption not found"))?;
            match typ {
                "delete" => {
                    captions.remove(i);
                    return Ok(json!(captions));
                }
                "update" => {
                    let patch = op.get("patch");
                    if patch.is_none_or(Value::is_null) {
                        return Err(WorkError::plain(
                            "TypeError",
                            "Cannot convert undefined or null to object",
                        ));
                    }
                    if enumerable_keys(patch.unwrap())
                        .iter()
                        .any(|k| !["start", "end", "text", "style"].contains(&k.as_str()))
                    {
                        return Err(error("Unsupported caption edit"));
                    }
                    let patch = spread(patch.unwrap())?;
                    let mut style = captions[i]["style"].clone();
                    style.as_object_mut().unwrap().extend(validated_spread(
                        patch.get("style").unwrap_or(&Value::Null),
                    )?);
                    captions[i].as_object_mut().unwrap().extend(patch);
                    captions[i]["style"] = style;
                }
                "split" => {
                    let tick = n(&op["tick"]);
                    if !op["tick"].is_number()
                        || tick.fract() != 0.
                        || tick.abs() > 9007199254740991.
                        || tick <= n(&captions[i]["start"])
                        || tick >= n(&captions[i]["end"])
                    {
                        return Err(error("Split must be inside caption"));
                    }
                    let mut next = captions[i].clone();
                    if let Some(id) = op.get("newId") {
                        next["id"] = id.clone();
                    } else {
                        next.as_object_mut().unwrap().remove("id");
                    }
                    next["start"] = op["tick"].clone();
                    captions[i]["end"] = op["tick"].clone();
                    captions.insert(i + 1, next);
                }
                _ => return Err(error("Unsupported caption operation")),
            }
        }
    }
    validate_captions(&json!(captions))
}
pub fn call(export_name: &str, args: &[Value], ctx: &mut WorkContext) -> Result<Value, WorkError> {
    let null = Value::Null;
    let first = args.first().unwrap_or(&null);
    match export_name {
        "DEFAULT_CAPTION_STYLE" => Ok(default_style()),
        "createCaption" => create(args.first(), ctx),
        "wrapCaptionText" => wrap(first, args.get(1)),
        "importSubtitles" => import(first, args.get(1), ctx),
        "exportSubtitles" => export(first, args.get(1)),
        "subtitleExportWarnings" => {
            let cues=validate_captions(first)?;
            let removed=cues.as_array().unwrap().iter().any(|cue|cue["text"].as_str().unwrap().split('\n').any(|line|line.trim_matches(whitespace).is_empty()));
            Ok(if removed{json!([EMPTY_LINE_WARNING])}else{json!([])})
        }
        "applyCaptionOperation" => apply(first, args.get(1), ctx),
        _ => Err(WorkError::unsupported(
            "work-caption-operations",
            export_name,
        )),
    }
}

// Unicode property ranges captured from the same V8/ICU runtime as the oracle.
// Regeneration must accompany the fixture runtime fingerprint and live source tests.
const MARKS: &[(u32, u32)] = &[
    (0x300, 0x36f),
    (0x483, 0x489),
    (0x591, 0x5bd),
    (0x5bf, 0x5bf),
    (0x5c1, 0x5c2),
    (0x5c4, 0x5c5),
    (0x5c7, 0x5c7),
    (0x610, 0x61a),
    (0x64b, 0x65f),
    (0x670, 0x670),
    (0x6d6, 0x6dc),
    (0x6df, 0x6e4),
    (0x6e7, 0x6e8),
    (0x6ea, 0x6ed),
    (0x711, 0x711),
    (0x730, 0x74a),
    (0x7a6, 0x7b0),
    (0x7eb, 0x7f3),
    (0x7fd, 0x7fd),
    (0x816, 0x819),
    (0x81b, 0x823),
    (0x825, 0x827),
    (0x829, 0x82d),
    (0x859, 0x85b),
    (0x897, 0x89f),
    (0x8ca, 0x8e1),
    (0x8e3, 0x903),
    (0x93a, 0x93c),
    (0x93e, 0x94f),
    (0x951, 0x957),
    (0x962, 0x963),
    (0x981, 0x983),
    (0x9bc, 0x9bc),
    (0x9be, 0x9c4),
    (0x9c7, 0x9c8),
    (0x9cb, 0x9cd),
    (0x9d7, 0x9d7),
    (0x9e2, 0x9e3),
    (0x9fe, 0x9fe),
    (0xa01, 0xa03),
    (0xa3c, 0xa3c),
    (0xa3e, 0xa42),
    (0xa47, 0xa48),
    (0xa4b, 0xa4d),
    (0xa51, 0xa51),
    (0xa70, 0xa71),
    (0xa75, 0xa75),
    (0xa81, 0xa83),
    (0xabc, 0xabc),
    (0xabe, 0xac5),
    (0xac7, 0xac9),
    (0xacb, 0xacd),
    (0xae2, 0xae3),
    (0xafa, 0xaff),
    (0xb01, 0xb03),
    (0xb3c, 0xb3c),
    (0xb3e, 0xb44),
    (0xb47, 0xb48),
    (0xb4b, 0xb4d),
    (0xb55, 0xb57),
    (0xb62, 0xb63),
    (0xb82, 0xb82),
    (0xbbe, 0xbc2),
    (0xbc6, 0xbc8),
    (0xbca, 0xbcd),
    (0xbd7, 0xbd7),
    (0xc00, 0xc04),
    (0xc3c, 0xc3c),
    (0xc3e, 0xc44),
    (0xc46, 0xc48),
    (0xc4a, 0xc4d),
    (0xc55, 0xc56),
    (0xc62, 0xc63),
    (0xc81, 0xc83),
    (0xcbc, 0xcbc),
    (0xcbe, 0xcc4),
    (0xcc6, 0xcc8),
    (0xcca, 0xccd),
    (0xcd5, 0xcd6),
    (0xce2, 0xce3),
    (0xcf3, 0xcf3),
    (0xd00, 0xd03),
    (0xd3b, 0xd3c),
    (0xd3e, 0xd44),
    (0xd46, 0xd48),
    (0xd4a, 0xd4d),
    (0xd57, 0xd57),
    (0xd62, 0xd63),
    (0xd81, 0xd83),
    (0xdca, 0xdca),
    (0xdcf, 0xdd4),
    (0xdd6, 0xdd6),
    (0xdd8, 0xddf),
    (0xdf2, 0xdf3),
    (0xe31, 0xe31),
    (0xe34, 0xe3a),
    (0xe47, 0xe4e),
    (0xeb1, 0xeb1),
    (0xeb4, 0xebc),
    (0xec8, 0xece),
    (0xf18, 0xf19),
    (0xf35, 0xf35),
    (0xf37, 0xf37),
    (0xf39, 0xf39),
    (0xf3e, 0xf3f),
    (0xf71, 0xf84),
    (0xf86, 0xf87),
    (0xf8d, 0xf97),
    (0xf99, 0xfbc),
    (0xfc6, 0xfc6),
    (0x102b, 0x103e),
    (0x1056, 0x1059),
    (0x105e, 0x1060),
    (0x1062, 0x1064),
    (0x1067, 0x106d),
    (0x1071, 0x1074),
    (0x1082, 0x108d),
    (0x108f, 0x108f),
    (0x109a, 0x109d),
    (0x135d, 0x135f),
    (0x1712, 0x1715),
    (0x1732, 0x1734),
    (0x1752, 0x1753),
    (0x1772, 0x1773),
    (0x17b4, 0x17d3),
    (0x17dd, 0x17dd),
    (0x180b, 0x180d),
    (0x180f, 0x180f),
    (0x1885, 0x1886),
    (0x18a9, 0x18a9),
    (0x1920, 0x192b),
    (0x1930, 0x193b),
    (0x1a17, 0x1a1b),
    (0x1a55, 0x1a5e),
    (0x1a60, 0x1a7c),
    (0x1a7f, 0x1a7f),
    (0x1ab0, 0x1ace),
    (0x1b00, 0x1b04),
    (0x1b34, 0x1b44),
    (0x1b6b, 0x1b73),
    (0x1b80, 0x1b82),
    (0x1ba1, 0x1bad),
    (0x1be6, 0x1bf3),
    (0x1c24, 0x1c37),
    (0x1cd0, 0x1cd2),
    (0x1cd4, 0x1ce8),
    (0x1ced, 0x1ced),
    (0x1cf4, 0x1cf4),
    (0x1cf7, 0x1cf9),
    (0x1dc0, 0x1dff),
    (0x20d0, 0x20f0),
    (0x2cef, 0x2cf1),
    (0x2d7f, 0x2d7f),
    (0x2de0, 0x2dff),
    (0x302a, 0x302f),
    (0x3099, 0x309a),
    (0xa66f, 0xa672),
    (0xa674, 0xa67d),
    (0xa69e, 0xa69f),
    (0xa6f0, 0xa6f1),
    (0xa802, 0xa802),
    (0xa806, 0xa806),
    (0xa80b, 0xa80b),
    (0xa823, 0xa827),
    (0xa82c, 0xa82c),
    (0xa880, 0xa881),
    (0xa8b4, 0xa8c5),
    (0xa8e0, 0xa8f1),
    (0xa8ff, 0xa8ff),
    (0xa926, 0xa92d),
    (0xa947, 0xa953),
    (0xa980, 0xa983),
    (0xa9b3, 0xa9c0),
    (0xa9e5, 0xa9e5),
    (0xaa29, 0xaa36),
    (0xaa43, 0xaa43),
    (0xaa4c, 0xaa4d),
    (0xaa7b, 0xaa7d),
    (0xaab0, 0xaab0),
    (0xaab2, 0xaab4),
    (0xaab7, 0xaab8),
    (0xaabe, 0xaabf),
    (0xaac1, 0xaac1),
    (0xaaeb, 0xaaef),
    (0xaaf5, 0xaaf6),
    (0xabe3, 0xabea),
    (0xabec, 0xabed),
    (0xfb1e, 0xfb1e),
    (0xfe00, 0xfe0f),
    (0xfe20, 0xfe2f),
    (0x101fd, 0x101fd),
    (0x102e0, 0x102e0),
    (0x10376, 0x1037a),
    (0x10a01, 0x10a03),
    (0x10a05, 0x10a06),
    (0x10a0c, 0x10a0f),
    (0x10a38, 0x10a3a),
    (0x10a3f, 0x10a3f),
    (0x10ae5, 0x10ae6),
    (0x10d24, 0x10d27),
    (0x10d69, 0x10d6d),
    (0x10eab, 0x10eac),
    (0x10efc, 0x10eff),
    (0x10f46, 0x10f50),
    (0x10f82, 0x10f85),
    (0x11000, 0x11002),
    (0x11038, 0x11046),
    (0x11070, 0x11070),
    (0x11073, 0x11074),
    (0x1107f, 0x11082),
    (0x110b0, 0x110ba),
    (0x110c2, 0x110c2),
    (0x11100, 0x11102),
    (0x11127, 0x11134),
    (0x11145, 0x11146),
    (0x11173, 0x11173),
    (0x11180, 0x11182),
    (0x111b3, 0x111c0),
    (0x111c9, 0x111cc),
    (0x111ce, 0x111cf),
    (0x1122c, 0x11237),
    (0x1123e, 0x1123e),
    (0x11241, 0x11241),
    (0x112df, 0x112ea),
    (0x11300, 0x11303),
    (0x1133b, 0x1133c),
    (0x1133e, 0x11344),
    (0x11347, 0x11348),
    (0x1134b, 0x1134d),
    (0x11357, 0x11357),
    (0x11362, 0x11363),
    (0x11366, 0x1136c),
    (0x11370, 0x11374),
    (0x113b8, 0x113c0),
    (0x113c2, 0x113c2),
    (0x113c5, 0x113c5),
    (0x113c7, 0x113ca),
    (0x113cc, 0x113d0),
    (0x113d2, 0x113d2),
    (0x113e1, 0x113e2),
    (0x11435, 0x11446),
    (0x1145e, 0x1145e),
    (0x114b0, 0x114c3),
    (0x115af, 0x115b5),
    (0x115b8, 0x115c0),
    (0x115dc, 0x115dd),
    (0x11630, 0x11640),
    (0x116ab, 0x116b7),
    (0x1171d, 0x1172b),
    (0x1182c, 0x1183a),
    (0x11930, 0x11935),
    (0x11937, 0x11938),
    (0x1193b, 0x1193e),
    (0x11940, 0x11940),
    (0x11942, 0x11943),
    (0x119d1, 0x119d7),
    (0x119da, 0x119e0),
    (0x119e4, 0x119e4),
    (0x11a01, 0x11a0a),
    (0x11a33, 0x11a39),
    (0x11a3b, 0x11a3e),
    (0x11a47, 0x11a47),
    (0x11a51, 0x11a5b),
    (0x11a8a, 0x11a99),
    (0x11c2f, 0x11c36),
    (0x11c38, 0x11c3f),
    (0x11c92, 0x11ca7),
    (0x11ca9, 0x11cb6),
    (0x11d31, 0x11d36),
    (0x11d3a, 0x11d3a),
    (0x11d3c, 0x11d3d),
    (0x11d3f, 0x11d45),
    (0x11d47, 0x11d47),
    (0x11d8a, 0x11d8e),
    (0x11d90, 0x11d91),
    (0x11d93, 0x11d97),
    (0x11ef3, 0x11ef6),
    (0x11f00, 0x11f01),
    (0x11f03, 0x11f03),
    (0x11f34, 0x11f3a),
    (0x11f3e, 0x11f42),
    (0x11f5a, 0x11f5a),
    (0x13440, 0x13440),
    (0x13447, 0x13455),
    (0x1611e, 0x1612f),
    (0x16af0, 0x16af4),
    (0x16b30, 0x16b36),
    (0x16f4f, 0x16f4f),
    (0x16f51, 0x16f87),
    (0x16f8f, 0x16f92),
    (0x16fe4, 0x16fe4),
    (0x16ff0, 0x16ff1),
    (0x1bc9d, 0x1bc9e),
    (0x1cf00, 0x1cf2d),
    (0x1cf30, 0x1cf46),
    (0x1d165, 0x1d169),
    (0x1d16d, 0x1d172),
    (0x1d17b, 0x1d182),
    (0x1d185, 0x1d18b),
    (0x1d1aa, 0x1d1ad),
    (0x1d242, 0x1d244),
    (0x1da00, 0x1da36),
    (0x1da3b, 0x1da6c),
    (0x1da75, 0x1da75),
    (0x1da84, 0x1da84),
    (0x1da9b, 0x1da9f),
    (0x1daa1, 0x1daaf),
    (0x1e000, 0x1e006),
    (0x1e008, 0x1e018),
    (0x1e01b, 0x1e021),
    (0x1e023, 0x1e024),
    (0x1e026, 0x1e02a),
    (0x1e08f, 0x1e08f),
    (0x1e130, 0x1e136),
    (0x1e2ae, 0x1e2ae),
    (0x1e2ec, 0x1e2ef),
    (0x1e4ec, 0x1e4ef),
    (0x1e5ee, 0x1e5ef),
    (0x1e8d0, 0x1e8d6),
    (0x1e944, 0x1e94a),
    (0xe0100, 0xe01ef),
];
const PICTOGRAPHIC: &[(u32, u32)] = &[
    (0xa9, 0xa9),
    (0xae, 0xae),
    (0x203c, 0x203c),
    (0x2049, 0x2049),
    (0x2122, 0x2122),
    (0x2139, 0x2139),
    (0x2194, 0x2199),
    (0x21a9, 0x21aa),
    (0x231a, 0x231b),
    (0x2328, 0x2328),
    (0x2388, 0x2388),
    (0x23cf, 0x23cf),
    (0x23e9, 0x23f3),
    (0x23f8, 0x23fa),
    (0x24c2, 0x24c2),
    (0x25aa, 0x25ab),
    (0x25b6, 0x25b6),
    (0x25c0, 0x25c0),
    (0x25fb, 0x25fe),
    (0x2600, 0x2605),
    (0x2607, 0x2612),
    (0x2614, 0x2685),
    (0x2690, 0x2705),
    (0x2708, 0x2712),
    (0x2714, 0x2714),
    (0x2716, 0x2716),
    (0x271d, 0x271d),
    (0x2721, 0x2721),
    (0x2728, 0x2728),
    (0x2733, 0x2734),
    (0x2744, 0x2744),
    (0x2747, 0x2747),
    (0x274c, 0x274c),
    (0x274e, 0x274e),
    (0x2753, 0x2755),
    (0x2757, 0x2757),
    (0x2763, 0x2767),
    (0x2795, 0x2797),
    (0x27a1, 0x27a1),
    (0x27b0, 0x27b0),
    (0x27bf, 0x27bf),
    (0x2934, 0x2935),
    (0x2b05, 0x2b07),
    (0x2b1b, 0x2b1c),
    (0x2b50, 0x2b50),
    (0x2b55, 0x2b55),
    (0x3030, 0x3030),
    (0x303d, 0x303d),
    (0x3297, 0x3297),
    (0x3299, 0x3299),
    (0x1f000, 0x1f0ff),
    (0x1f10d, 0x1f10f),
    (0x1f12f, 0x1f12f),
    (0x1f16c, 0x1f171),
    (0x1f17e, 0x1f17f),
    (0x1f18e, 0x1f18e),
    (0x1f191, 0x1f19a),
    (0x1f1ad, 0x1f1e5),
    (0x1f201, 0x1f20f),
    (0x1f21a, 0x1f21a),
    (0x1f22f, 0x1f22f),
    (0x1f232, 0x1f23a),
    (0x1f23c, 0x1f23f),
    (0x1f249, 0x1f3fa),
    (0x1f400, 0x1f53d),
    (0x1f546, 0x1f64f),
    (0x1f680, 0x1f6ff),
    (0x1f774, 0x1f77f),
    (0x1f7d5, 0x1f7ff),
    (0x1f80c, 0x1f80f),
    (0x1f848, 0x1f84f),
    (0x1f85a, 0x1f85f),
    (0x1f888, 0x1f88f),
    (0x1f8ae, 0x1f8ff),
    (0x1f90c, 0x1f93a),
    (0x1f93c, 0x1f945),
    (0x1f947, 0x1faff),
    (0x1fc00, 0x1fffd),
];
