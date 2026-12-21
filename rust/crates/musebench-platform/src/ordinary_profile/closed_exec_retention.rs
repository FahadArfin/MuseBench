// Native ordinary run retention, in the same transaction as run admission.
// Never remove a live or unconfirmed record; release evicted visual references after commit.
const RUNS: usize = 40;
const UNITS: usize = 300_000;
fn text(v: &Value, max: usize) -> Result<String> {
    clip(v.as_str().unwrap_or(""), max)
}
fn ident(v: &Value) -> bool {
    v.as_str()
        .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 1024)
}
fn status(v: &Value) -> bool {
    matches!(
        v.as_str(),
        Some(
            "queued" | "working" | "waiting" | "completed" | "failed" | "cancelled" | "interrupted"
        )
    )
}
fn normalize_image(v: &Value) -> Result<Option<Value>> {
    let Some(id) = v["id"].as_str().filter(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }) else {
        return Ok(None);
    };
    let Some(mime) = v["mime"]
        .as_str()
        .filter(|s| matches!(*s, "image/png" | "image/jpeg" | "image/webp"))
    else {
        return Ok(None);
    };
    let Some(name) = v["name"]
        .as_str()
        .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 160)
    else {
        return Ok(None);
    };
    let Some(bytes) = v["bytes"]
        .as_u64()
        .filter(|n| *n > 0 && *n <= 8 * 1024 * 1024)
    else {
        return Ok(None);
    };
    let mut image = json!({"id":id,"name":name,"mime":mime,"bytes":bytes});
    if let Some(annotation) = v.get("annotation") {
        if annotation["source"].get("annotation").is_some() {
            return Ok(None);
        }
        let Some(source) = normalize_image(&annotation["source"])? else {
            return Ok(None);
        };
        let Some(rows) = annotation["marks"].as_array().filter(|v| v.len() <= 40) else {
            return Ok(None);
        };
        let point = |p: &Value| -> Option<Value> {
            let x = p["x"]
                .as_f64()
                .filter(|n| n.is_finite() && (0.0..=1.0).contains(n))?;
            let y = p["y"]
                .as_f64()
                .filter(|n| n.is_finite() && (0.0..=1.0).contains(n))?;
            let number = |n: f64| if n == 0.0 { json!(0) } else if n == 1.0 { json!(1) } else { json!(n) };
            Some(json!({"x":number(x),"y":number(y)}))
        };
        let mut marks = Vec::new();
        let mut count = 0usize;
        for row in rows {
            if row["kind"] == "comment" {
                let Some(raw) = row["text"]
                    .as_str()
                    .filter(|s| s.encode_utf16().count() <= 1000 && !s.contains('\0'))
                else {
                    return Ok(None);
                };
                let content = raw
                    .trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace());
                if content.is_empty() {
                    return Ok(None);
                }
                let Some(p) = point(row) else { return Ok(None) };
                marks.push(json!({"kind":"comment","x":p["x"],"y":p["y"],"text":content}));
            } else {
                let Some(kind) = row["kind"]
                    .as_str()
                    .filter(|v| matches!(*v, "pen" | "arrow" | "rect"))
                else {
                    return Ok(None);
                };
                let Some(color) = row["color"]
                    .as_str()
                    .filter(|v| matches!(*v, "#ef4444" | "#3b82f6" | "#eab308"))
                else {
                    return Ok(None);
                };
                let Some(points) = row["points"]
                    .as_array()
                    .filter(|v| (2..=500).contains(&v.len()) && (kind == "pen" || v.len() == 2))
                else {
                    return Ok(None);
                };
                count += points.len();
                if count > 4000 {
                    return Ok(None);
                }
                let mut mapped = Vec::new();
                for value in points {
                    let Some(p) = point(value) else {
                        return Ok(None);
                    };
                    mapped.push(p);
                }
                marks.push(json!({"kind":kind,"color":color,"points":mapped}));
            }
        }
        image["annotation"] = json!({"source":source,"marks":marks});
    }
    Ok(Some(image))
}
fn normalized_visuals(value: &Value) -> Result<Vec<Value>> {
    let rows = value.as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut result = Vec::new();
    for row in rows.iter().skip(rows.len().saturating_sub(12)) {
        let Some(id) = row["id"].as_str().filter(|id| {
            id.strip_prefix("visual:").is_some_and(|tail| {
                !tail.is_empty()
                    && tail.len() <= 100
                    && tail.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            })
        }) else {
            continue;
        };
        let Some(kind) = row["visual"]["kind"]
            .as_str()
            .filter(|s| matches!(*s, "view" | "capture"))
        else {
            continue;
        };
        let Some(project) = row["visual"]["projectId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.encode_utf16().count() <= 200)
        else {
            continue;
        };
        if row["kind"] != "tool" || row["status"] != "completed" {
            continue;
        }
        let Some(images) = row["images"].as_array().filter(|v| v.len() == 1) else {
            continue;
        };
        let image = &images[0];
        let Some(image) = normalize_image(image)? else {
            continue;
        };
        let (tool, title) = if kind == "view" {
            ("visual_view", "Viewed an image")
        } else {
            ("visual_capture", "Captured a screenshot")
        };
        result.push(json!({"id":id,"kind":"tool","status":"completed","tool":tool,"title":title,"detail":"Preview of the inspected image.","output":"","subject":text(&row["subject"],1000)?,"images":[image],"visual":{"projectId":project,"kind":kind}}));
    }
    Ok(result)
}
fn workspace_batch(v: &Value) -> Option<Value> {
    let calls = v.get("calls")?.as_array()?;
    if v["version"] != 1 || calls.is_empty() || calls.len() > 8 {
        return None;
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut projected = Vec::new();
    for row in calls {
        let id = row["id"].as_str().filter(|s| {
            !s.is_empty()
                && s.len() <= 40
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        })?;
        if !seen.insert(id) {
            return None;
        }
        let op = row["operation"].as_str().filter(|s| {
            matches!(
                *s,
                "definition"
                    | "references"
                    | "implementation"
                    | "hover"
                    | "workspace_symbols"
                    | "document_symbols"
                    | "syntax_diagnostics"
            )
        })?;
        let status = row["status"]
            .as_str()
            .filter(|s| matches!(*s, "completed" | "failed"))?;
        let count = row.get("count")?;
        if !count.is_null() && !count.as_u64().is_some_and(|n| n <= 200) {
            return None;
        }
        let path = row.get("path")?;
        if !path.is_null()
            && !path.as_str().is_some_and(|s| {
                s.encode_utf16().count() <= 1000
                    && !s.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
            })
        {
            return None;
        }
        let error = if status == "failed" {
            let e = row["error"].as_str().filter(|s| {
                matches!(
                    *s,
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
            })?;
            json!(e)
        } else {
            Value::Null
        };
        projected.push(json!({"id":id,"operation":op,"status":status,"count":count,"path":path,"error":error,"truncated":row["truncated"]==true}));
    }
    Some(json!({"version":1,"calls":projected}))
}
fn normalized_run(db: &Connection, r: &Value) -> Result<Value> {
    if !ident(&r["id"])
        || !ident(&r["promptId"])
        || !r["prompt"].is_string()
        || !status(&r["status"])
    {
        return Err(Unsupported);
    }
    let date = |v: &Value| -> Result<bool> {
        let Some(v) = v.as_str() else {
            return Ok(false);
        };
        Ok(db.query_row(
            "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1) IS NOT NULL",
            [v],
            |row| row.get(0),
        )?)
    };
    if !date(&r["startedAt"])? {
        return Err(Unsupported);
    }
    let activities = r["activities"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let mut projected = Vec::new();
    for item in activities.iter().take(120) {
        if !ident(&item["id"])
            || !matches!(item["kind"].as_str(), Some("model" | "tool" | "agent"))
            || !status(&item["status"])
        {
            continue;
        }
        // Match the original activity projection before applying the UTF-16 budget.
        let mut v = json!({"id":item["id"],"kind":item["kind"],"title":text(&item["title"],160)?,"tool":text(&item["tool"],160)?,"status":item["status"],"detail":text(&item["detail"],1000)?,"output":text(&item["output"],6000)?,"truncated":item["truncated"]==true});
        if ident(&item["callId"]) {
            v["callId"] = item["callId"].clone();
        }
        if item["subject"].is_string() {
            v["subject"] = json!(text(&item["subject"], 1200)?);
        }
        if item["agentId"].as_str().is_some_and(|s| !s.is_empty()) {
            v["agentId"] = json!(text(&item["agentId"], 200)?);
        }
        if item["tool"] == "mcp__musebench_workspace__workspace_tool_batch"
            && item["status"] == "completed"
        {
            if let Some(batch) = workspace_batch(&item["workspaceBatch"]) {
                v["workspaceBatch"] = batch;
            }
        }
        if item["tool"] == "workflow"
            && ident(&item["workflow"]["parentRunId"])
            && item["workflow"]["parallelLimit"]
                .as_u64()
                .is_some_and(|n| n > 0 && n <= 9_007_199_254_740_991)
        {
            v["workflow"] = json!({"parentRunId":item["workflow"]["parentRunId"],"parallelLimit":item["workflow"]["parallelLimit"]});
        }
        projected.push(v);
    }
    let owned = r["ownedRunIds"]
        .as_array()
        .map(|v| {
            v.iter()
                .filter(|v| ident(v))
                .take(5)
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let visuals = normalized_visuals(&r["visuals"])?;
    let mut v = json!({"id":r["id"],"promptId":r["promptId"],"prompt":text(&r["prompt"],1000)?,"runId":if ident(&r["runId"]){r["runId"].clone()}else{Value::Null},"ownedRunIds":owned,"status":r["status"],"startedAt":r["startedAt"],"reason":text(&r["reason"],1000)?,"activities":projected,"visuals":visuals,"visualsTruncated":r["visualsTruncated"]==true,"truncated":r["truncated"]==true});
    if date(&r["endedAt"])? {
        v["endedAt"] = r["endedAt"].clone();
    }
    Ok(v)
}
fn discardable(db: &Connection, task: &str, run: &Value) -> Result<bool> {
    if !matches!(
        run["status"].as_str(),
        Some("completed" | "failed" | "cancelled" | "interrupted")
    ) {
        return Ok(false);
    }
    let id = run["id"].as_str().ok_or(Unsupported)?;
    Ok(db.query_row("SELECT NOT EXISTS(SELECT 1 FROM execution_receipts WHERE task_id=?1 AND id=?2 AND (CASE WHEN json_valid(json) THEN (json_extract(json,'$.phase') IS NOT 'settled' OR coalesce(json_extract(json,'$.result') IN ('rejected','completed','failed','cancelled'),0)=0 OR coalesce(json_extract(json,'$.acceptance') IN ('accepted','rejected'),0)=0 OR json_extract(json,'$.cleanup') IS NOT 'confirmed' OR coalesce(json_extract(json,'$.delivery') IN ('not-requested','shown','failed','unsupported'),0)=0) ELSE 1 END)) AND NOT EXISTS(SELECT 1 FROM run_changes WHERE task_id=?1 AND run_id=?2 AND (CASE WHEN json_valid(json) THEN json_extract(json,'$.status') IS NOT 'complete' ELSE 1 END))",params![task,id],|r|r.get(0))?)
}
pub(in super::super) fn append(
    db: &Connection,
    task: &mut Value,
    run: Value,
) -> Result<Vec<Value>> {
    let id = task["id"].as_str().ok_or(Unsupported)?.to_owned();
    let current = list_mut(task, "runs")?;
    let mut next = current.clone();
    next.push(run);
    let runs = &mut next;
    let first = runs.len().saturating_sub(RUNS);
    let mut keep_from = runs.len();
    let mut total = 0usize;
    for i in (first..runs.len()).rev() {
        let normalized = normalized_run(db, &runs[i])?;
        total = total
            .checked_add(musebench_core::work::json::js_json_utf16_len(&normalized).map_err(|_| Unsupported)?)
            .ok_or(Unsupported)?;
        if total > UNITS {
            break;
        }
        keep_from = i;
    }
    // Never evict a protected record, including older records excluded by 40.
    for row in &runs[..keep_from] {
        if !discardable(db, &id, row)? {
            return Err(Unsupported);
        }
    }
    let mut removed = Vec::new();
    for row in &runs[..keep_from] {
        for visual in normalized_visuals(&row["visuals"])? {
            removed.extend(visual["images"].as_array().into_iter().flatten().cloned());
        }
    }
    runs.drain(..keep_from);
    *current = next;
    Ok(removed)
}
const SAFE: &str = "CASE WHEN json_valid(r.json) THEN coalesce(json_extract(r.json,'$.status')='complete',0) ELSE 0 END AND NOT EXISTS(SELECT 1 FROM execution_receipts e WHERE e.task_id=r.task_id AND e.id=r.run_id AND CASE WHEN json_valid(e.json) THEN (json_extract(e.json,'$.phase') IS NOT 'settled' OR coalesce(json_extract(e.json,'$.result') IN ('rejected','completed','failed','cancelled'),0)=0 OR coalesce(json_extract(e.json,'$.acceptance') IN ('accepted','rejected'),0)=0 OR json_extract(e.json,'$.cleanup') IS NOT 'confirmed' OR coalesce(json_extract(e.json,'$.delivery') IN ('not-requested','shown','failed','unsupported'),0)=0) ELSE 1 END)";
pub(super) fn capacity(db: &Connection, task: &str) -> Result<()> {
    let sql=format!("SELECT (SELECT count(*) FROM run_changes r WHERE r.task_id=?1 AND NOT coalesce(({SAFE}),0))<20 AND (SELECT count(*) FROM run_changes r WHERE NOT coalesce(({SAFE}),0))<100");
    if !db.query_row(&sql, [task], |r| r.get::<_, bool>(0))? {
        return Err(Unsupported);
    }
    Ok(())
}
pub(in super::super) fn prune(db: &Connection, task: &str) -> Result<()> {
    let task_sql=format!("DELETE FROM run_changes WHERE rowid IN (SELECT r.rowid FROM run_changes r WHERE r.task_id=?1 AND {SAFE} ORDER BY r.rowid ASC LIMIT max((SELECT count(*) FROM run_changes WHERE task_id=?1)-20,0))");
    db.execute(&task_sql, [task])?;
    let global_sql=format!("DELETE FROM run_changes WHERE rowid IN (SELECT r.rowid FROM run_changes r WHERE {SAFE} ORDER BY r.rowid ASC LIMIT max((SELECT count(*) FROM run_changes)-100,0))");
    db.execute(&global_sql, [])?;
    let ok:bool=db.query_row("SELECT (SELECT count(*) FROM run_changes WHERE task_id=?1)<=20 AND (SELECT count(*) FROM run_changes)<=100",[task],|r|r.get(0))?;
    if !ok {
        return Err(Unsupported);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn database() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE run_changes(task_id TEXT NOT NULL,run_id TEXT NOT NULL,json TEXT NOT NULL,PRIMARY KEY(task_id,run_id)); CREATE TABLE execution_receipts(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,json TEXT NOT NULL);").unwrap();
        db
    }
    fn run(id: &str) -> Value {
        json!({"id":id,"promptId":id,"prompt":"hello 🧭","status":"completed","startedAt":"2026-12-01T01:01:01.000Z","activities":[],"visuals":[]})
    }
    #[test]
    fn retention_prunes_oldest_completed_but_keeps_pending_and_unknown() {
        let db = database();
        for i in 0..20 {
            db.execute(
                "INSERT INTO run_changes VALUES('task',?1,?2)",
                params![format!("t{i}"), json!({"status":"complete"}).to_string()],
            )
            .unwrap();
        }
        for i in 0..80 {
            db.execute(
                "INSERT INTO run_changes VALUES('other',?1,?2)",
                params![format!("o{i}"), json!({"status":"complete"}).to_string()],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO execution_receipts VALUES('t0','task',?1)",
            [json!({"phase":"settled","result":"unknown"}).to_string()],
        )
        .unwrap();
        capacity(&db, "task").unwrap();
        db.execute(
            "INSERT INTO run_changes VALUES('task','new',?1)",
            [json!({"status":"pending"}).to_string()],
        )
        .unwrap();
        prune(&db, "task").unwrap();
        let exists = |task: &str, id: &str| {
            db.query_row(
                "SELECT count(*) FROM run_changes WHERE task_id=?1 AND run_id=?2",
                params![task, id],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
        };
        assert_eq!(exists("task", "t0"), 1);
        assert_eq!(exists("task", "t1"), 0);
        assert_eq!(exists("task", "new"), 1);
        assert_eq!(
            db.query_row("SELECT count(*) FROM run_changes", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            100
        );
        assert_eq!(exists("other", "o0"), 1);
    }
    #[test]
    fn run_projection_respects_original_utf16_budget_and_fences_protected_eviction() {
        let db = database();
        let mut task = json!({"id":"task","runs":[]});
        for i in 0..40 {
            let mut r = run(&format!("{i}"));
            r["activities"] = json!([{ "id":"a","kind":"tool","status":"completed","output":"🧭".repeat(3000)},{ "id":"b","kind":"tool","status":"completed","output":"🧭".repeat(3000)}]);
            append(&db, &mut task, r).unwrap();
        }
        let rows = task["runs"].as_array().unwrap();
        assert!(rows.len() < 40);
        assert!(rows.len() > 5);
        let total: usize = rows
            .iter()
            .map(|r| {
                normalized_run(&db, r)
                    .unwrap()
                    .to_string()
                    .encode_utf16()
                    .count()
            })
            .sum();
        assert!(total <= 300_000);
        // Compare the exact 41-to-40 boundary against the original JS reader.
        let mut before: Vec<Value> = (0..40).map(|i| run(&format!("r{i}"))).collect();
        before[1]["activities"] = json!([{"id":"batch","kind":"tool","status":"completed","tool":"mcp__musebench_workspace__workspace_tool_batch","workspaceBatch":{"version":1,"calls":[{"id":"c1","operation":"references","status":"failed","count":null,"path":null,"error":"SEMANTIC_WORKER","truncated":false}]}}]);
        let image = json!({"id":"a".repeat(64),"name":"Annotated","mime":"image/png","bytes":1,"annotation":{"source":{"id":"b".repeat(64),"name":"Source","mime":"image/png","bytes":1},"marks":[{"kind":"comment","x":0.000001,"y":1,"text":" Review "}]}});
        before[1]["visuals"] = json!([{"id":"visual:one","kind":"tool","status":"completed","visual":{"kind":"view","projectId":"p"},"images":[image]}]);
        let mut fixture = json!({"id":"task","runs":before.clone()});
        let next = run("new");
        let mut original = before.clone();
        original.push(next.clone());
        let mut child=std::process::Command::new("node")
            .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["--input-type=module","-e", "import {restoreRuns} from './src/shared/activity.mjs';let text='';for await(const part of process.stdin)text+=part;const rows=restoreRuns(JSON.parse(text),{interrupt:false});console.log(JSON.stringify({rows,units:JSON.stringify(rows[0]).length})); "])
            .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn().unwrap();
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&original).unwrap())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
        let original_first = &expected["rows"].as_array().unwrap()[0];
        let native_first = normalized_run(&db, &before[1]).unwrap();
        assert_eq!(&native_first, original_first);
        assert_eq!(musebench_core::work::json::js_json_utf16_len(&native_first).unwrap(), expected["units"].as_u64().unwrap() as usize);
        append(&db, &mut fixture, next).unwrap();
        assert_eq!(
            json!(fixture["runs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v["id"].clone())
                .collect::<Vec<_>>()),
            json!(expected["rows"].as_array().unwrap().iter().map(|v| v["id"].clone()).collect::<Vec<_>>())
        );
        let mut protected = run("protected");
        protected["status"] = json!("working");
        let mut task = json!({"id":"task","runs":[protected]});
        for i in 0..39 {
            task["runs"]
                .as_array_mut()
                .unwrap()
                .push(run(&i.to_string()));
        }
        assert!(append(&db, &mut task, run("new")).is_err());
        let mut visual = run("visual");
        visual["visuals"] = json!([{"id":"visual:a","kind":"tool","status":"completed","visual":{"kind":"view","projectId":"p"},"images":[{"id":"a".repeat(64),"mime":"image/png","name":"image","bytes":1}]}]);
        let mut task = json!({"id":"task","runs":[visual]});
        for i in 0..39 {
            task["runs"]
                .as_array_mut()
                .unwrap()
                .push(run(&i.to_string()));
        }
        assert_eq!(append(&db, &mut task, run("new")).unwrap().len(), 1);
    }
}
