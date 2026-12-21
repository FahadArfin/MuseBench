use serde_json::json;
fn clip_tool(value: &str, max: usize) -> String {
    String::from_utf16_lossy(&value.encode_utf16().take(max).collect::<Vec<_>>())
}
fn clean_subject(value: Option<&str>) -> String {
    let stripped = value
        .unwrap_or("")
        .chars()
        .map(|c| {
            if c <= '\u{1f}' || c == '\u{7f}' {
                ' '
            } else {
                c
            }
        })
        .collect::<String>();
    clip_tool(
        stripped.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}'),
        1200,
    )
}
fn classification(tool: &str) -> (&'static str, &'static str) {
    let name = tool.strip_prefix("tool.").unwrap_or(tool);
    match name {
        "powershell" | "bash" | "shell" | "command" | "terminal" => ("command", "Run command"),
        "write_file" | "edit_file" | "apply_patch" => ("edit", "Edit file"),
        "read_file" => ("read", "Read file"),
        "view_image" | "mcp__musebench_browser__view_image" => ("image", "View image"),
        "view_chat_image" | "mcp__musebench_browser__view_chat_image" => ("chat_image", "View chat image"),
        "list_chat_images" | "mcp__musebench_browser__list_chat_images" => ("tool", "List chat images"),
        "mcp__musebench_browser__browser_capture" => ("tool", "Capture browser"),
        "web_search" => ("search", "Search the web"),
        "web_fetch" | "mcp__musebench_web__read_web_page" => ("web", "Read webpage"),
        "mcp__musebench_workspace__workspace_tool_search" if tool == name => {
            ("search", "Search workspace tools")
        }
        "mcp__musebench_workspace__workspace_tool_call" if tool == name => {
            ("search", "Read workspace source")
        }
        "mcp__musebench_workspace__workspace_tool_batch" if tool == name => {
            ("search", "Workspace analysis batch")
        }
        "mcp__musebench_discovery__discovery_search" if tool == name => {
            ("tool", "Search reviewed on-demand tools")
        }
        "mcp__musebench_discovery__discovery_call" if tool == name => {
            ("tool", "Invoke reviewed on-demand tool")
        }
        "search" | "grep" | "glob" | "list_directory" => ("search", "Search files"),
        _ if [
            "workspace_tool_search",
            "workspace_tool_call",
            "workspace_tool_batch",
        ]
        .iter()
        .any(|p| name.ends_with(p)) =>
        {
            ("search", "Search files")
        }
        _ => ("tool", "Use tool"),
    }
}
fn subject(kind: &str, args: &Value) -> String {
    let Some(input) = args.as_str().filter(|s| s.encode_utf16().count() <= 65536) else {
        return String::new();
    };
    let Ok(obj) = serde_json::from_str::<Value>(input) else {
        return String::new();
    };
    let fallback = |a: &str, b: &str| {
        if obj[a].is_null() {
            obj[b].as_str()
        } else {
            obj[a].as_str()
        }
    };
    match kind {
        "command" => clean_subject(obj["command"].as_str()),
        // Display only the local file name or the attachment reference. Do not
        // copy image payloads, signed URLs or unrelated input into chat history.
        "image" | "chat_image" => {
            let Some(raw)=obj[if kind=="image" {"path"} else {"id"}].as_str() else {
                return String::new();
            };
            if raw.contains("://") || raw.contains(['?', '#']) || raw.to_ascii_lowercase().starts_with("data:") {
                return String::new();
            }
            let leaf=raw.rsplit(['/', '\\']).next().unwrap_or_default();
            if leaf.len()>256 {return String::new();}
            clean_subject(Some(leaf))
        }
        "edit" | "read" => clean_subject(fallback("path", "file_path")),
        "search" => clean_subject(fallback("query", "pattern")),
        "web" => obj["url"]
            .as_str()
            .and_then(|s| url::Url::parse(s).ok())
            .filter(|u| {
                matches!(u.scheme(), "http" | "https")
                    && u.username().is_empty()
                    && u.password().is_none()
            })
            .map_or_else(String::new, |u| clean_subject(Some(u.as_str()))),
        _ => String::new(),
    }
}
fn decoded_output(raw: &str) -> Option<Value> {
    if raw.encode_utf16().count() > 131072 {
        return None;
    }
    let mut value: Value = serde_json::from_str(raw).ok()?;
    if let Some(parts) = value["content"]
        .as_array()
        .filter(|a| a.len() == 1 && a[0]["type"] == "text" && a[0]["text"].is_string())
    {
        value = serde_json::from_str(parts[0]["text"].as_str()?).ok()?;
    }
    Some(value)
}
fn batch_summary(tool: &str, output: &str, truncated: bool) -> Option<Value> {
    if tool != "mcp__musebench_workspace__workspace_tool_batch" || truncated {
        return None;
    }
    let value = decoded_output(output)?;
    if value["kind"] != "workspace-batch" || value["version"] != 1 {
        return None;
    }
    let calls = value["calls"]
        .as_array()
        .filter(|rows| (1..=8).contains(&rows.len()))?;
    let mut ids = std::collections::HashSet::new();
    let mut projected = Vec::with_capacity(calls.len());
    for row in calls {
        let id = row["id"].as_str().filter(|s| {
            !s.is_empty()
                && s.len() <= 40
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })?;
        if !ids.insert(id)
            || !matches!(
                row["operation"].as_str(),
                Some(
                    "definition"
                        | "references"
                        | "implementation"
                        | "hover"
                        | "workspace_symbols"
                        | "document_symbols"
                        | "syntax_diagnostics"
                )
            )
        {
            return None;
        }
        let status = row["status"].as_str()?;
        if !(status == "completed"
            || status == "failed"
                && matches!(
                    row["error"].as_str(),
                    Some(
                        "SEMANTIC_INPUT"
                            | "SEMANTIC_PATH"
                            | "SEMANTIC_POSITION"
                            | "SEMANTIC_BUSY"
                            | "SEMANTIC_LIMIT"
                            | "SEMANTIC_STALE"
                            | "SEMANTIC_TIMEOUT"
                            | "SEMANTIC_DISPOSED"
                            | "SEMANTIC_WORKER"
                            | "SEMANTIC_UNAVAILABLE"
                            | "SEMANTIC_CANCELLED"
                            | "SEMANTIC_OUTPUT_LIMIT"
                    )
                ))
        {
            return None;
        }
        let result = &row["result"];
        let hover = &result["hover"];
        let count = result["items"].as_array().map(|a| a.len()).or_else(|| {
            (!hover.is_null() && hover != false && hover != "" && hover.as_f64() != Some(0.0))
                .then_some(1)
        });
        let path = result["path"].as_str();
        if count.is_some_and(|n| n > 200)
            || path.is_some_and(|s| {
                s.encode_utf16().count() > 1000 || s.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
            })
        {
            return None;
        }
        projected.push(json!({"id":id,"operation":row["operation"],"status":status,"count":count,"path":path,"error":if status=="failed"{&row["error"]}else{&Value::Null},"truncated":result["truncated"]==true}));
    }
    Some(json!({"version":1,"calls":projected}))
}
#[cfg(test)]
#[test]
fn transcript_tool_subjects_keep_only_visible_image_references() {
    let mut tools=ObservedTools::default();
    let turn=["owned".to_owned()];
    for (i,(tool,args,want)) in [
        ("tool.mcp__musebench_browser__view_image",json!({"path":"images\\welcome.png","extra":"private"}),"welcome.png"),
        ("view_chat_image",json!({"id":"image-2","content":"private"}),"image-2"),
        ("view_image",json!({"path":"https://example.invalid/img.jpg?key=private"}),""),
        ("view_image",json!({"path":"data:image/png;base64,private"}),""),
        ("shell",json!({"command":"cargo check","env":"private"}),"cargo check"),
    ].into_iter().enumerate() {
        let item=json!({"kind":"toolCall","turnId":"owned","itemId":i.to_string(),"tool":tool,
            "status":"completed","revision":1,"args":args.to_string()});
        assert!(!tools.observe(&item,&[]));
        assert!(tools.observe(&item,&turn));
        let row=tools.rows().last().unwrap();
        assert_eq!(row["subject"],want);
        assert!(!row.to_string().contains("private"));
    }
}

#[derive(Default, Clone, Debug)]
pub(crate) struct ObservedTools {
    rows: Vec<(u64, Arc<Value>)>,
    pub(crate) truncated: bool,
    version: u64,
}
impl ObservedTools {
    pub(crate) fn rows(&self) -> impl Iterator<Item = &Value> {
        self.rows.iter().map(|(_, r)| r.as_ref())
    }
    fn observe(&mut self, item: &Value, owned: &[String]) -> bool {
        if item["kind"] != "toolCall" || !owned.iter().any(|t| item["turnId"] == *t) {
            return false;
        }
        let Some(tool) = item["tool"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 160)
        else {
            return false;
        };
        let Some(id) = item["itemId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 200)
        else {
            return false;
        };
        let Some(rev) = item["revision"].as_u64().filter(|i| *i >= 1) else {
            return false;
        };
        let old = self.rows.iter().position(|(_, r)| r["id"] == id);
        if old.is_some_and(|i| self.rows[i].0 >= rev) {
            return false;
        }
        if old.is_none() && self.rows.len() >= 120 {
            let change = !self.truncated;
            self.truncated = true;
            if change {
                self.version += 1;
            }
            return change;
        }
        let status = match item["status"].as_str() {
            Some("inProgress") => {
                if item["held"] == true {
                    "waiting"
                } else {
                    "working"
                }
            }
            Some("completed") => "completed",
            Some("failed" | "declined" | "rejected") => "failed",
            Some("cancelled") => "cancelled",
            _ => "interrupted",
        };
        let raw = item["visibleOutput"].as_str().unwrap_or("");
        let (kind, title) = classification(tool);
        let mut detail = None;
        if status == "completed" && tool == "mcp__musebench_discovery__discovery_call" {
            if let Some(raw) = decoded_output(raw) {
                if let (Some(s), Some(tool), Some(outcome)) = (
                    raw["sourceId"]
                        .as_str()
                        .filter(|s| s.encode_utf16().count() <= 110),
                    raw["tool"]
                        .as_str()
                        .filter(|s| s.encode_utf16().count() <= 200),
                    raw["outcome"]
                        .as_str()
                        .filter(|s| matches!(*s, "completed" | "failed" | "unknown")),
                ) {
                    detail = Some(format!("{s} · {tool} · {outcome}"));
                }
            }
        }
        let detail = detail.unwrap_or_else(|| {
            item["statusLine"]
                .as_str()
                .filter(|s| {
                    !s.trim_matches(|c: char| c == '\u{feff}' || c.is_whitespace() && c != '\u{85}')
                        .is_empty()
                })
                .map_or_else(
                    || {
                        if item["status"] == "rejected" {
                            "Tool request was not approved"
                        } else if status == "working" {
                            "Native tool request in progress"
                        } else if status == "completed" {
                            "Native tool completed"
                        } else {
                            "Native tool did not complete"
                        }
                        .to_owned()
                    },
                    |s| clip_tool(s, 1000),
                )
        });
        let mut row = json!({"id":id,"kind":"tool","title":title,"tool":tool,"status":status,"subject":subject(kind,&item["args"]),
            "detail":detail,"output":clip_tool(raw,6000),"truncated":item["truncated"]==true||raw.encode_utf16().count()>6000});
        if let Some(call) = item["callId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 1024)
        {
            row["callId"] = json!(call);
        }
        if status == "completed" {
            if let Some(batch) = batch_summary(tool, raw, item["truncated"] == true) {
                row["workspaceBatch"] = batch;
            }
        }
        let record = (rev, Arc::new(row));
        if let Some(i) = old {
            self.rows[i] = record;
        } else {
            self.rows.push(record);
        }
        self.version += 1;
        true
    }
    fn finish(&mut self, status: &str) {
        for (_, row) in &mut self.rows {
            if matches!(
                row["status"].as_str(),
                Some("working" | "waiting" | "queued")
            ) {
                self.version += 1;
                let row = Arc::make_mut(row);
                row["status"] = json!(if status == "cancelled" {
                    "cancelled"
                } else {
                    "interrupted"
                });
                row["detail"] = json!("No final tool result was reported");
            }
        }
    }
}
