//! The original four Work artifact formats, before version-2 creative documents.
//! Construction normalizes public fields in the same order as validateArtifact.
use super::{document::js_whitespace, json, WorkError};
use serde_json::{json, Map, Value};

pub const MAX_BYTES: usize = 512 * 1024;
type Result<T> = std::result::Result<T, WorkError>;

#[derive(Clone, Debug)]
pub struct Artifact(Value);

impl Artifact {
    pub fn from_value(value:&Value)->Result<Self>{validate_artifact(value).map(Self)}
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(error("artifact exceeds the maximum size of 512 KiB."));
        }
        let text = std::str::from_utf8(bytes)
            .ok()
            .filter(|s| !s.contains('\0'))
            .ok_or_else(|| error("Work sources must be UTF-8 text."))?;
        let value: Value = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text))
            .map_err(|_| error("Saved Work artifact is not supported JSON."))?;
        Self::from_value(&value)
    }
    pub fn value(&self) -> &Value {
        &self.0
    }
    pub fn into_value(self) -> Value {
        self.0
    }
    pub fn title(&self) -> &str {
        self.0["title"].as_str().unwrap()
    }
    /// The Work create command trims the library title; the saved artifact retains its original text.
    pub fn private_title(&self) -> &str {
        self.title().trim_matches(js_whitespace)
    }
    pub fn kind(&self) -> &str {
        self.0["kind"].as_str().unwrap()
    }
}

fn error(message: impl Into<String>) -> WorkError {
    WorkError::plain("Error", message)
}
fn object<'a>(value: &'a Value, path: &str) -> Result<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| error(format!("{path} must be an object.")))
}
fn string(value: Option<&Value>, path: &str, max: usize, required: bool) -> Result<Value> {
    let text = value
        .and_then(Value::as_str)
        .ok_or_else(|| error(format!("{path} must be text.")))?;
    if text.encode_utf16().count() > max {
        return Err(error(format!(
            "{path} exceeds the maximum length of {max}."
        )));
    }
    if required && text.trim_matches(js_whitespace).is_empty() {
        return Err(error(format!("{path} must not be empty.")));
    }
    Ok(Value::String(
        text.chars()
            .filter(|c| !matches!(c, '\u{0}'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'))
            .collect(),
    ))
}
fn field(
    entry: &Map<String, Value>,
    key: &str,
    path: &str,
    max: usize,
    required: bool,
) -> Result<Value> {
    string(entry.get(key), &format!("{path}.{key}"), max, required)
}
fn add_optional(
    out: &mut Value,
    entry: &Map<String, Value>,
    path: &str,
    fields: &[(&str, usize)],
) -> Result<()> {
    for &(key, max) in fields {
        if let Some(v) = entry.get(key) {
            out[key] = string(Some(v), &format!("{path}.{key}"), max, false)?;
        }
    }
    Ok(())
}
fn array<'a>(
    value: Option<&'a Value>,
    path: &str,
    max: usize,
    default_empty: bool,
) -> Result<&'a [Value]> {
    if value.is_none() && default_empty {
        return Ok(&[]);
    }
    let entries = value
        .and_then(Value::as_array)
        .ok_or_else(|| error(format!("{path} must be an array.")))?;
    if entries.len() > max {
        return Err(error(format!("{path} must contain at most {max} entries.")));
    }
    Ok(entries)
}
fn mapped(
    entries: &[Value],
    path: &str,
    mut map: impl FnMut(&Value, &str) -> Result<Value>,
) -> Result<Value> {
    entries
        .iter()
        .enumerate()
        .map(|(i, v)| map(v, &format!("{path}[{i}]")))
        .collect::<Result<Vec<_>>>()
        .map(Value::Array)
}
fn number(value: &Value, path: &str) -> Result<Value> {
    value
        .as_f64()
        .filter(|n| n.is_finite())
        .ok_or_else(|| error(format!("{path} must be a finite number.")))?;
    // JSON.parse yields a binary64 number even when the source token is a large integer.
    serde_json::from_str(&json::js_stringify(value)?).map_err(|_| error("Invalid saved number."))
}
fn chart(v: &Value, p: &str) -> Result<Value> {
    let e = object(v, p)?;
    let kind = e
        .get("type")
        .and_then(Value::as_str)
        .filter(|s| matches!(*s, "bar" | "line"))
        .ok_or_else(|| error(format!("{p}.type must be bar or line.")))?;
    let lp = format!("{p}.labels");
    let labels = mapped(array(e.get("labels"), &lp, 120, false)?, &lp, |v, p| {
        string(Some(v), p, 160, false)
    })?;
    let vp = format!("{p}.values");
    let values = mapped(array(e.get("values"), &vp, 120, false)?, &vp, number)?;
    if labels.as_array().unwrap().is_empty()
        || labels.as_array().unwrap().len() != values.as_array().unwrap().len()
    {
        return Err(error(format!(
            "{p} needs 1–120 points with matching labels and values."
        )));
    }
    let mut out =
        json!({"title":field(e,"title",p,160,true)?,"type":kind,"labels":labels,"values":values});
    add_optional(
        &mut out,
        e,
        p,
        &[("unit", 80), ("calculation", 4000), ("source", 2000)],
    )?;
    Ok(out)
}
fn table(v: &Value) -> Result<Value> {
    let e = object(v, "artifact.table")?;
    let cp = "artifact.table.columns";
    let cols = mapped(array(e.get("columns"), cp, 12, false)?, cp, |v, p| {
        string(Some(v), p, 160, true)
    })?;
    let count = cols.as_array().unwrap().len();
    if count == 0 {
        return Err(error("artifact.table needs at least one column."));
    }
    let rp = "artifact.table.rows";
    let rows = mapped(array(e.get("rows"), rp, 200, false)?, rp, |v, p| {
        let cells = array(Some(v), p, 12, false)?;
        if cells.len() != count {
            return Err(error(format!("{p} must match the column count.")));
        }
        mapped(cells, p, |v, p| {
            if v.is_number() {
                number(v, p)
            } else {
                string(Some(v), &format!("{p} cell"), 2000, false)
            }
        })
    })?;
    Ok(json!({"columns":cols,"rows":rows}))
}

pub fn validate_artifact(value: &Value) -> Result<Value> {
    let e = object(value, "artifact")?;
    if e.get("version").and_then(Value::as_f64) != Some(1.0) {
        return Err(error("artifact.version must be 1."));
    }
    let kind = e
        .get("kind")
        .and_then(Value::as_str)
        .filter(|s| matches!(*s, "dashboard" | "motion" | "document" | "slides"))
        .ok_or_else(|| error("artifact.kind must be dashboard, motion, document, or slides."))?;
    let mut out = json!({"version":1,"kind":kind,"title":field(e,"title","artifact",160,true)?,
        "summary":match e.get("summary"){None=>Value::String(String::new()),v=>string(v,"artifact.summary",4000,false)?}});
    let list = |key: &str, max: usize, map: fn(&Value, &str) -> Result<Value>| {
        let p = format!("artifact.{key}");
        mapped(array(e.get(key), &p, max, true)?, &p, map)
    };
    out["sources"] = list("sources", 20, |v, p| {
        let e = object(v, p)?;
        Ok(json!({"name":field(e,"name",p,240,true)?,"detail":field(e,"detail",p,4000,false)?}))
    })?;
    out["metrics"] = list("metrics", 12, |v, p| {
        let e = object(v, p)?;
        let mut out =
            json!({"label":field(e,"label",p,160,true)?,"value":field(e,"value",p,160,true)?});
        add_optional(&mut out, e, p, &[("change", 160), ("detail", 4000)])?;
        Ok(out)
    })?;
    out["charts"] = list("charts", 8, chart)?;
    out["sections"] = list("sections", 30, |v, p| {
        let e = object(v, p)?;
        Ok(json!({"heading":field(e,"heading",p,240,true)?,"body":field(e,"body",p,12000,false)?}))
    })?;
    out["scenes"] = list("scenes", 12, |v, p| {
        let e = object(v, p)?;
        let duration = e
            .get("duration")
            .filter(|v| v.as_f64().is_some_and(|n| (2.0..=15.0).contains(&n)))
            .ok_or_else(|| {
                error(format!(
                    "{p}.duration must be a finite number from 2 to 15 seconds."
                ))
            })?;
        let mut v = json!({"title":field(e,"title",p,160,true)?,"body":field(e,"body",p,4000,false)?,"duration":number(duration,p)?});
        add_optional(&mut v, e, p, &[("kicker", 160)])?;
        Ok(v)
    })?;
    if let Some(v) = e.get("table") {
        out["table"] = table(v)?;
    }
    let scenes = out["scenes"].as_array().unwrap();
    if scenes
        .iter()
        .map(|s| s["duration"].as_f64().unwrap())
        .sum::<f64>()
        > 120.0
    {
        return Err(error("Total scene duration must be at most 120 seconds."));
    }
    let empty = |key: &str| out[key].as_array().unwrap().is_empty();
    match kind {
        "dashboard" if empty("metrics") && empty("charts") && out.get("table").is_none() => {
            return Err(error("A dashboard needs metrics, charts, or a table."));
        }
        "document" | "slides" if empty("sections") => {
            return Err(error(format!("{kind} needs at least one section.")));
        }
        "motion" if empty("scenes") => return Err(error("motion needs at least one scene.")),
        _ => (),
    }
    if json::js_json_utf8_len(&out)? > MAX_BYTES {
        return Err(error("artifact exceeds the maximum size of 512 KiB."));
    }
    Ok(out)
}
