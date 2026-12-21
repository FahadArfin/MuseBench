use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The original chat's most recent native occupancy observation.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SavedContextUsage {
    pub session_id: String,
    pub view_cursor: String,
    pub source: String,
    pub observed_at: String,
    pub used_tokens: u64,
    pub window_tokens: Option<u64>,
    pub pressure: String,
    pub connected: bool,
}
pub(crate) fn normalize(db: &Connection, v: &Value) -> rusqlite::Result<Option<SavedContextUsage>> {
    let Some(session) = v["sessionId"]
        .as_str()
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 200)
    else {
        return Ok(None);
    };
    let Some(cursor) = v["viewCursor"]
        .as_str()
        .filter(|s| s.encode_utf16().count() <= 4096)
    else {
        return Ok(None);
    };
    let Some(source) = v["source"]
        .as_str()
        .filter(|s| *s == "restored" || *s == "live" && !cursor.is_empty())
    else {
        return Ok(None);
    };
    let Some(at) = v["observedAt"]
        .as_str()
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 64)
    else {
        return Ok(None);
    };
    let count = |v: &Value| {
        v.as_f64()
            .filter(|x| x.fract() == 0.0 && (0.0..=9_007_199_254_740_991.0).contains(x))
            .map(|x| x as u64)
    };
    let Some(used) = count(&v["usedTokens"]) else {
        return Ok(None);
    };
    if !db.query_row("SELECT julianday(?) IS NOT NULL", [at], |r| {
        r.get::<_, bool>(0)
    })? {
        return Ok(None);
    }
    Ok(Some(SavedContextUsage {
        session_id: session.into(),
        view_cursor: cursor.into(),
        source: source.into(),
        observed_at: at.into(),
        used_tokens: used,
        window_tokens: count(&v["windowTokens"]).filter(|n| *n > 0),
        pressure: match v["pressure"].as_str() {
            Some("normal") => "normal",
            Some("warning") => "warning",
            Some("blocked") => "blocked",
            _ => "unknown",
        }
        .into(),
        connected: false,
    }))
}
pub(crate) fn read_task(
    db: &Connection,
    task: &str,
) -> rusqlite::Result<Option<SavedContextUsage>> {
    let raw:Option<String>=db.query_row("SELECT CASE WHEN json_type(json,'$.nativeContextUsage')='object' AND length(CAST(json_extract(json,'$.nativeContextUsage') AS BLOB))<=24576 THEN json_extract(json,'$.nativeContextUsage') END FROM tasks WHERE id=?",[task],|r|r.get(0))?;
    let Some(value) = raw.and_then(|s| serde_json::from_str(&s).ok()) else {
        return Ok(None);
    };
    normalize(db, &value)
}
pub(crate) fn original_value(reading: Option<SavedContextUsage>) -> Value {
    json!(reading)
}
fn grouped(value: u128) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.bytes().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(char::from(digit));
    }
    out
}
impl SavedContextUsage {
    pub fn tokens(&self) -> String {
        let used = grouped(u128::from(self.used_tokens));
        match self.window_tokens {
            Some(max) => format!("{used} / {} tokens", grouped(u128::from(max))),
            None => format!("{used} tokens"),
        }
    }
    pub fn label(&self) -> String {
        let Some(window) = self.window_tokens else {
            return format!("Context · {} tokens", grouped(u128::from(self.used_tokens)));
        };
        // The original native floor is shown to one decimal place and may exceed 100 percent.
        let tenth = (self.used_tokens as f64 / window as f64 * 1000.0).floor() as u128;
        let units = grouped(tenth / 10);
        if tenth % 10 == 0 {
            format!("Context · ≥{units}%")
        } else {
            format!("Context · ≥{units}.{}%", tenth % 10)
        }
    }
}
