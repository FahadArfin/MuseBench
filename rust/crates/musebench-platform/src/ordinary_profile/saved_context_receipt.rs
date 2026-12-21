// A saved context receipt records the app's preparation of a request. It is
// independent of any subsequent provider acknowledgement and contains no source text.
pub(super) fn project(input: &Value, selected_project: &str, selected_task: &str) -> Option<Value> {
    if input["version"] != 1 || input["nativeContext"] != "unknown" {
        return None;
    }
    let nullable_hash = |v: &Value| {
        if v.is_null() {
            Some(Value::Null)
        } else {
            sha(v).map(|id| json!(id))
        }
    };
    let hash = sha(&input["promptHash"])?;
    let mode = input["historyMode"]
        .as_str()
        .filter(|m| matches!(*m, "replay" | "native" | "connection"))?;
    let chars = counter(&input["characters"])?;
    let messages = input["messages"]
        .as_array()
        .filter(|rows| rows.len() <= 150)?;
    let mut shortened = 0;
    for message in messages {
        if !matches!(message["role"].as_str(), Some("user" | "assistant"))
            || message["id"]
                .as_str()
                .is_none_or(|id| id.is_empty() || id.encode_utf16().count() > 1024)
        {
            return None;
        }
        if message["truncated"].as_bool()? {
            shortened += 1;
        }
    }
    let obj = input["instructions"].as_object()?;
    let mut result = json!({"version":1,"promptHash":hash,"revision":nullable_hash(input.get("revision")?)?,"historyMode":mode,"characters":chars,
        "messages":messages.len(),"shortened":shortened,"personal":nullable_hash(obj.get("personal")?)?,"project":nullable_hash(obj.get("project")?)?});
    let mut sources = Vec::new();
    for file in input["sources"]
        .as_array()
        .filter(|rows| rows.len() <= 64)?
    {
        let (path, hash) = path_ref(file)?;
        sources.push(json!({"path":path,"hash":hash,"characters":counter(&file["characters"])?}));
    }
    result["sources"] = json!(sources);
    if let Some(scope) = input.get("instructionSnapshot").filter(|v| v.is_object()) {
        let state = |key: &str| {
            scope[key]
                .as_str()
                .filter(|v| matches!(*v, "included" | "empty"))
        };
        if scope["version"] != 1 || scope["scope"] != "app-settings" {
            return None;
        }
        result["instructionSnapshot"] =
            json!({"version":1,"personal":state("personal")?,"project":state("project")?});
    }
    if let Some(r) = input.get("recentContext").filter(|v| v.is_object()) {
        if r["projectId"] != selected_project || r["taskId"] != selected_task {
            return None;
        }
        let rows = r["sources"]
            .as_array()
            .filter(|v| !v.is_empty() && v.len() <= 8)?;
        if rows
            .iter()
            .any(|row| sha(&row["hash"]).is_none() || text_field(row, "id", 200).is_none())
        {
            return None;
        }
        result["recent"] = json!({"digest":sha(&r["digest"])?,"characters":counter(&r["characters"])?,"messages":rows.len()});
    }
    Some(result)
}
