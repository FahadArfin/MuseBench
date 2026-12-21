//! Bound the encoded JSONL reply, including a worst-case request ID.
use crate::work::json::{js_json_utf8_len, js_stringify};
use serde_json::{Value, json};
use std::collections::VecDeque;

const MAX_FRAME: usize = 131_072;
const MAX_POINTS: usize = 16_000;

pub fn discovery_result_wire_bytes(value: &Value) -> usize {
    let Ok(text) = js_stringify(value) else {
        return MAX_FRAME + 1;
    };
    let wire = json!({"jsonrpc":"2.0","id":"\0".repeat(128),"result":{"content":[{"type":"text","text":text}]}});
    js_json_utf8_len(&wire).unwrap_or(MAX_FRAME) + 1
}

#[derive(Default)]
struct Points {
    head: Vec<char>,
    tail: VecDeque<char>,
    total: usize,
    non_text: usize,
}

impl Points {
    fn collect(blocks: &[Value]) -> Option<Self> {
        let mut points = Self::default();
        for block in blocks {
            if block.get("type")?.as_str()? != "text" {
                points.non_text += 1;
                continue;
            }
            for ch in block.get("text")?.as_str()?.chars() {
                if points.head.len() < MAX_POINTS {
                    points.head.push(ch);
                }
                if points.tail.len() == MAX_POINTS / 2 {
                    points.tail.pop_front();
                }
                points.tail.push_back(ch);
                points.total += 1;
            }
        }
        Some(points)
    }
    fn excerpt(&self, limit: usize) -> (String, usize) {
        if self.total <= limit {
            return (self.head.iter().collect(), 0);
        }
        let mut retained = limit;
        let marker = loop {
            let marker = format!(
                "\n[... {} text code points omitted ...]\n",
                self.total - retained
            );
            let next = limit.saturating_sub(marker.len());
            if next >= retained {
                break marker;
            }
            retained = next;
        };
        let mut text: String = self.head[..retained.div_ceil(2)].iter().collect();
        text.push_str(&marker);
        text.extend(self.tail.iter().skip(self.tail.len() - retained / 2));
        (text, self.total - retained)
    }
}

/// Validate MCP content and preserve the outcome of oversized replies.
/// Return None when even the receipt with a minimal preview cannot be sent.
pub fn bound_discovery_result(receipt: &Value, result: &Value) -> Option<Value> {
    receipt.as_object()?;
    let result = super::content::normalize(result)?;
    let outcome = match result.get("isError") {
        Some(Value::Bool(true)) => "failed",
        None | Some(Value::Bool(false)) => "completed",
        _ => return None,
    };
    let mut value = receipt.clone();
    value["outcome"] = json!(outcome);
    value["result"] = result;
    let original = discovery_result_wire_bytes(&value);
    if original <= MAX_FRAME {
        return Some(value);
    }
    let result = value.as_object_mut()?.remove("result")?;
    let blocks = result.get("content")?.as_array()?;
    let points = Points::collect(blocks)?;
    let mut notice = String::from(
        "Lossy gateway preview of a validated tool result. Only text content is retained; media, structured output and metadata are omitted. ",
    );
    notice.push_str(if points.total > 0 {
        "Text is concatenated in source order; omission counts are Unicode code points. "
    } else {
        "No text content is available to preview. "
    });
    notice.push_str("originalWireBytes measures the complete original encoded JSON-RPC frame in bytes with the maximum admitted request-ID reserve. ");
    if result["truncated"] == true {
        notice.push_str("The source also marked its result truncated. ");
    }
    notice.push_str("The operation was not retried; inspect its effects before another request.");
    value["truncated"] = json!(true);
    value["notice"] = Value::String(notice);
    let preview = |limit| {
        let mut candidate = value.clone();
        let (text, omitted) = points.excerpt(limit);
        candidate["preview"] = json!({"text":text,"originalWireBytes":original,"omittedTextCodePoints":omitted,"omittedNonTextBlocks":points.non_text});
        candidate
    };
    let full = preview(MAX_POINTS);
    if discovery_result_wire_bytes(&full) <= MAX_FRAME {
        return Some(full);
    }
    // Text is JSON-escaped twice. Measure candidates in the final envelope.
    let (mut low, mut high) = (0, MAX_POINTS);
    while low < high {
        let middle = (low + high).div_ceil(2);
        if discovery_result_wire_bytes(&preview(middle)) <= MAX_FRAME {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    let best = preview(low);
    (discovery_result_wire_bytes(&best) <= MAX_FRAME).then_some(best)
}
