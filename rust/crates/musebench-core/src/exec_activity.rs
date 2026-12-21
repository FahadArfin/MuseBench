//! Original single-run activity and usage projections for a read-only exec turn.
use super::{label, safe_integer, ExecError, Purpose};
use serde_json::{json, Value};

pub(super) fn usage(p: &Value) -> Option<Value> {
    let models = p["models"].as_array().filter(|models| models.len() <= 64)?;
    let count = |k: &str| safe_integer(&p[k]);
    let mut totals = [0u64; 4];
    for model in models {
        safe_integer(&model["calls"])?;
        for (i, key) in [
            "input_tokens",
            "cached_tokens",
            "output_tokens",
            "reasoning_tokens",
        ]
        .iter()
        .enumerate()
        {
            totals[i] = totals[i].checked_add(safe_integer(&model[*key])?)?;
            if totals[i] > 9_007_199_254_740_991 {
                return None;
            }
        }
    }
    Some(
        json!({"inputTokens":totals[0],"cachedTokens":totals[1],"outputTokens":totals[2],
        "reasoningTokens":totals[3],"calls":count("calls")?,"completedCalls":count("completed_calls")?,
        "failedCalls":count("failed_calls")?,"cancelledCalls":count("cancelled_calls")?,
        "childrenIncluded":p["children_included"].as_bool()?,"reportedRuns":1,"totalRuns":1}),
    )
}

#[derive(Default)]
pub(super) struct Activity {
    items: Vec<Value>,
    truncated: bool,
}

// Truncate only at a complete Unicode scalar boundary; never synthesize replacement text.
fn clip(text: &str, limit: usize, tail: bool) -> Result<String, ExecError> {
    // Scan only the requested prefix or suffix. Collecting the entire UTF-16
    // input first can allocate far more than the displayed activity limit.
    let mut remaining = limit;
    let mut clipped = String::new();
    let mut append = |c: char| {
        let width = c.len_utf16();
        if width > remaining { return false; }
        remaining -= width;
        clipped.push(c);
        true
    };
    if tail {
        for c in text.chars().rev() { if !append(c) { break; } }
        Ok(clipped.chars().rev().collect())
    } else {
        for c in text.chars() { if !append(c) { break; } }
        Ok(clipped)
    }
}

impl Activity {
    pub(super) fn accept(
        &mut self,
        name: &str,
        p: &Value,
        command: Option<&str>,
        run: Option<&str>,
        purpose: Purpose,
    ) -> Result<(), ExecError> {
        let e = &p["event"];
        let Some(kind) = e["kind"].as_str() else {
            return Ok(());
        };
        let Some(task) = p["task_id"].as_str() else {
            return Ok(());
        };
        if p["kind"] != "task_lifecycle"
            || name.strip_prefix("task.lifecycle.") != Some(kind)
            || label(&p["task_id"]).is_err()
            || p["task_stream"]["kind"] != "task"
            || p["task_stream"]["id"] != task
            || e["task_id"] != task
            || run.is_none()
            || p["run_stream"]["id"].as_str() != run
            || p["command_id"].as_str() != command
        {
            return Ok(());
        }
        let pos = self.items.iter().position(|item| item["id"] == task);
        let index = match pos {
            Some(i) => i,
            None if kind == "proposed" => {
                let Ok(tool) = label(&e["task_kind"]) else {
                    return Ok(());
                };
                let is_model = tool.starts_with("model.");
                let title = match (purpose, tool) {
                    (_, _) if is_model => "Thinking",
                    (Purpose::Plan | Purpose::ChatNoShell, "tool.read_file") => "Read file",
                    (Purpose::Plan | Purpose::ChatNoShell, "tool.search") => "Search",
                    (Purpose::ChatNoShell, "tool.write_file") => "Write file",
                    (Purpose::ChatNoShell, "tool.web_search") => "Search the web",
                    _ => return Err(ExecError::Interactive),
                };
                if self.items.len() >= 120 {
                    self.truncated = true;
                    return Ok(());
                }
                self.items.push(
                    json!({"id":task,"kind":if is_model {"model"}else{"tool"},"title":title,
                    "tool":tool,"status":"queued","detail":"Waiting to start","output":""}),
                );
                self.items.len() - 1
            }
            None => return Ok(()),
        };
        let item = &mut self.items[index];
        if matches!(
            item["status"].as_str(),
            Some("completed" | "failed" | "cancelled" | "interrupted")
        ) {
            return Ok(());
        }
        match kind {
            "started" => {
                item["status"] = json!("working");
                item["detail"] = json!(if item["kind"] == "model" {
                    "Muse is thinking…"
                } else {
                    "Running"
                });
            }
            "status" => {
                if let Some(text) = e["message"].as_str() {
                    item["detail"] = json!(clip(text, 1000, false)?);
                }
            }
            "side_effect_intent" => {
                if let (Some(tool), Some(op), Some(call)) = (
                    item["tool"].as_str(),
                    e["operation"].as_str(),
                    e["idempotency_key"]
                        .as_str()
                        .and_then(|v| v.strip_prefix("tool:")),
                ) {
                    if !call.is_empty()
                        && call.encode_utf16().count() <= 1024
                        && item.get("callId").is_none()
                        && op.strip_prefix("tool:")
                            == Some(tool.strip_prefix("tool.").unwrap_or(tool))
                    {
                        item["callId"] = json!(call);
                    }
                }
            }
            "output" if item["kind"] != "model" => {
                if let Some(chunk) = e["chunk"].as_str() {
                    let mut s = item["output"].as_str().unwrap_or("").to_owned();
                    s.push_str(chunk);
                    if s.encode_utf16().count() > 1500 {
                        self.truncated = true;
                        item["truncated"] = json!(true);
                    }
                    item["output"] = json!(clip(&s, 1500, true)?);
                }
            }
            "completed" => {
                item["status"] = json!("completed");
                item["detail"] = json!("Completed");
            }
            "failed" => {
                item["status"] = json!("failed");
                item["detail"] = json!(clip(
                    e["reason"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Task failed"),
                    1000,
                    false
                )?);
            }
            _ => (),
        }
        Ok(())
    }

    pub(super) fn finish(&mut self, terminal: &str) -> Value {
        let mut bytes = 0;
        let mut out = Vec::new();
        for mut item in self.items.drain(..) {
            if matches!(
                item["status"].as_str(),
                Some("queued" | "working" | "waiting")
            ) {
                item["status"] = json!(if terminal == "cancelled" {
                    "cancelled"
                } else {
                    "interrupted"
                });
                item["detail"] = json!(if terminal == "completed" {
                    "No final task status reported"
                } else {
                    "Run stopped before this task finished"
                });
            }
            let size = item.to_string().len();
            if bytes + size > 200000 {
                self.truncated = true;
                continue;
            }
            bytes += size;
            out.push(item);
        }
        json!({"items":out,"truncated":self.truncated})
    }
}

#[cfg(test)]
mod clipping_tests {
    use super::clip;

    #[test]
    fn clipping_large_activity_keeps_only_requested_scalars() {
        let text = format!("A{}Z", "\u{1f600}".repeat(100_000));
        assert_eq!(clip(&text, 4, false).unwrap(), "A\u{1f600}");
        assert_eq!(clip(&text, 4, true).unwrap(), "\u{1f600}Z");
    }

    #[test]
    fn clipping_keeps_complete_unicode_at_both_boundaries() {
        assert_eq!(clip("a\u{1f600}b", 2, false).unwrap(), "a");
        assert_eq!(clip("a\u{1f600}b", 2, true).unwrap(), "b");
        assert_eq!(clip("\u{1f600}", 1, false).unwrap(), "");
        assert_eq!(clip("\u{1f600}", 1, true).unwrap(), "");
        assert_eq!(clip("a\u{1f600}b", 3, false).unwrap(), "a\u{1f600}");
        assert_eq!(clip("a\u{1f600}b", 3, true).unwrap(), "\u{1f600}b");
        assert_eq!(clip("\u{1f600}", 0, false).unwrap(), "");
    }
}
