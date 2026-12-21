//! Finite Streamable HTTP response decoding. No reconnect, continuation,
//! last-event ID, task polling or peer-initiated requests.
use super::{Checked, INVALID};
use serde::Deserialize;
use serde_json::{json, Value};

const FRAME: usize = 1024 * 1024;
const EVENTS: usize = 128;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Response {
    jsonrpc: String,
    id: u64,
    result: Value,
}

fn response(data: &[u8]) -> Checked<Value> {
    if data.is_empty() || data.len() > FRAME {
        return Err(INVALID);
    }
    let Response {
        jsonrpc,
        id,
        result,
    } = serde_json::from_slice(data).map_err(|_| INVALID)?;
    if jsonrpc != "2.0"
        || !result.is_object()
        || result.get("resultType").is_some_and(|v| v != "complete")
        || ["task", "inputRequests", "requestState"]
            .iter()
            .any(|k| result.get(*k).is_some())
    {
        return Err(INVALID);
    }
    Ok(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

// A modern POST carries the whole exchange. A legacy GET delivers
// one bounded event at a time, so a valid notification need not carry a reply.
fn event_stream(body: &[u8]) -> Checked<Option<Value>> {
    let text = std::str::from_utf8(body).map_err(|_| INVALID)?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // Normalize the three SSE line endings before looking for event boundaries.
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut result = None;
    let mut lines = normalized.as_str();
    let mut count = 0;
    while !lines.is_empty() {
        let Some((event, rest)) = lines.split_once("\n\n") else {
            if lines.trim().is_empty() {
                break;
            }
            return Err(INVALID);
        };
        lines = rest;
        count += 1;
        if count > EVENTS || event.len() > FRAME {
            return Err(INVALID);
        }
        let mut data = String::new();
        for line in event.split('\n') {
            if line.is_empty() || line.starts_with(':') {
                continue;
            }
            let (key, raw) = line.split_once(':').unwrap_or((line, ""));
            let value = raw.strip_prefix(' ').unwrap_or(raw);
            match key {
                "event" if !matches!(value, "" | "message") => return Err(INVALID),
                "data" => {
                    data.push_str(value);
                    data.push('\n');
                }
                // Never follow retry directives or forward an event ID.
                "event" | "id" | "retry" => {}
                _ => return Err(INVALID),
            }
        }
        if data.trim().is_empty() {
            continue;
        }
        if result.is_some() {
            return Err(INVALID);
        }
        if let Ok(reply) = response(data.as_bytes()) {
            result = Some(reply);
            continue;
        }
        // A small set of progress notifications may precede the response.
        // Reject list changes so the call cannot use an invalidated catalog.
        let note: Value = serde_json::from_str(&data).map_err(|_| INVALID)?;
        if note["jsonrpc"] != "2.0"
            || !matches!(
                note["method"].as_str(),
                Some("notifications/progress" | "notifications/message")
            )
            || note.as_object().is_none_or(|o| {
                o.keys()
                    .any(|k| !matches!(k.as_str(), "jsonrpc" | "method" | "params"))
            })
        {
            return Err(INVALID);
        }
    }
    Ok(result)
}

pub(super) fn legacy_reply(
    remaining: &mut usize,
    mut next: impl FnMut() -> Checked<zeroize::Zeroizing<Vec<u8>>>,
) -> Checked<Value> {
    // The stream reader enforces its own whole-connection deadline and
    // event count. Also charge every notification to the operation budget.
    for _ in 0..EVENTS {
        let event = next()?;
        *remaining = remaining.checked_sub(event.len()).ok_or(INVALID)?;
        if let Some(reply) = event_stream(&event)? {
            return Ok(reply);
        }
    }
    Err(INVALID)
}

pub(super) fn decode(content_type: &str, body: &[u8]) -> Checked<Value> {
    let mut parts = content_type.split(';');
    let mime = parts.next().ok_or(INVALID)?.trim();
    if let Some(parameter) = parts.next() {
        let (key, value) = parameter.split_once('=').ok_or(INVALID)?;
        if parts.next().is_some()
            || !key.trim().eq_ignore_ascii_case("charset")
            || !matches!(
                value.trim().to_ascii_lowercase().as_str(),
                "utf-8" | "\"utf-8\""
            )
        {
            return Err(INVALID);
        }
    }
    if mime.eq_ignore_ascii_case("application/json") {
        response(body)
    } else if mime.eq_ignore_ascii_case("text/event-stream") {
        event_stream(body)?.ok_or(INVALID)
    } else {
        Err(INVALID)
    }
}
