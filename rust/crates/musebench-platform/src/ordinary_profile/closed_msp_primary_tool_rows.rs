// restoreRuns in shared/activity.mjs bounds the sum of normalized JSON lengths.
// Keep room for an accepted root's final reason (1,000 potentially escaped units),
// timestamp and four possible native reporting identities. Saturating tool output
// must not make a previously acknowledged user turn disappear on original reopen.
const MAX_RUN_JSON_UNITS: usize = 300_000;
const TERMINAL_ROOM: usize = 8_000;

fn json_units(value: &Value) -> usize {
    value.to_string().encode_utf16().count()
}

pub(super) fn merge_observed_tools<'a>(
    db: &Connection,
    task: &mut Value,
    p: &PendingInteractiveTurn,
    turn: &str,
    rows: impl Iterator<Item = &'a Value>,
    truncated: bool,
) -> Result<()> {
    merge_selected_tools(db, task, &p.task, &p.prompt, turn, rows, truncated)
}
pub(in super::super) fn merge_selected_tools<'a>(
    db: &Connection,
    task: &mut Value,
    task_id: &str,
    prompt: &str,
    turn: &str,
    incoming: impl Iterator<Item = &'a Value>,
    truncated: bool,
) -> Result<()> {
    let mut incoming = incoming.peekable();
    if incoming.peek().is_none() {
        return Ok(());
    }
    if task["id"] != task_id {
        return Err(Stale);
    }
    let runs = task["runs"].as_array_mut().ok_or(Unsupported)?;
    let mut candidates = runs
        .iter()
        .enumerate()
        .filter(|(_, r)| r["id"] == prompt || r["runId"] == turn);
    let (at, run) = candidates.next().ok_or(Stale)?;
    if candidates.next().is_some()
        || run["promptId"] != prompt
        || run["id"] != prompt
        || run["runId"] != turn
    {
        return Err(Stale);
    }
    let rows = runs[at]["activities"].as_array_mut().ok_or(Unsupported)?;
    let mut positions = std::collections::HashMap::new();
    let mut duplicate = false;
    for (i,row) in rows.iter().enumerate(){
        let id=row["id"].as_str().ok_or(Unsupported)?;
        if positions.insert(id.to_owned(),i).is_some(){duplicate=true;}
    }
    if duplicate {
        // The original Map keeps the first position and the last value for a
        // repeated ID in a legacy run.
        positions.clear();
        for row in std::mem::take(rows){
            let id=row["id"].as_str().ok_or(Unsupported)?;
            if let Some(index)=positions.get(id){rows[*index]=row;}
            else {positions.insert(id.to_owned(),rows.len());rows.push(row);}
        }
    }
    let changes = incoming
        .filter(|item| {
            item["id"]
                .as_str()
                .and_then(|id| positions.get(id))
                .is_none_or(|i| rows[*i] != **item)
        })
        .collect::<Vec<_>>();
    if changes.is_empty() {
        if truncated {
            runs[at]["truncated"] = json!(true);
        }
        return Ok(());
    }
    let total = runs.iter().map(json_units).sum::<usize>();
    let mut remaining = MAX_RUN_JSON_UNITS.saturating_sub(total.saturating_add(TERMINAL_ROOM));
    let run = &mut runs[at];
    let started = run["startedAt"].as_str().ok_or(Stale)?.to_owned();
    let rows = run["activities"].as_array_mut().ok_or(Unsupported)?;
    let mut omitted = truncated;
    let mut indexed = Vec::new();
    for item in changes {
        let id = item["id"].as_str().ok_or(Unsupported)?;
        let position = positions.get(id).copied();
        if position.is_none() && rows.len() >= 120 {
            omitted = true;
            continue;
        }
        let credit = position.map_or(0, |i| json_units(&rows[i]));
        let separator = usize::from(position.is_none() && !rows.is_empty());
        let allowance = remaining.saturating_add(credit).saturating_sub(separator);
        let mut bounded = item.clone();
        let mut size = json_units(item);
        if size > allowance {
            omitted = true;
            // The native event retains the complete available projection. The original
            // run record retains the metadata and explicitly marks shortened output.
            bounded["truncated"] = json!(true);
            bounded["output"] = json!("");
            let base = json_units(&bounded);
            if base > allowance {
                if let Some(i) = position {
                    // In particular, never leave a completed or refused action working.
                    let old = &mut rows[i];
                    old["status"] = item["status"].clone();
                    old["truncated"] = json!(true);
                }
                continue;
            }
            let output = item["output"].as_str().unwrap_or("");
            let mut used = 0;
            let mut end = 0;
            for (at, c) in output.char_indices() {
                let cost = match c {
                    '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
                    c if c <= '\u{1f}' => 6,
                    _ => c.len_utf16(),
                };
                if used + cost > allowance - base {
                    break;
                }
                used += cost;
                end = at + c.len_utf8();
            }
            bounded["output"] = json!(&output[..end]);
            size = base + used;
        }
        remaining = remaining
            .saturating_add(credit)
            .saturating_sub(size + separator);
        if let Some(i) = position {
            rows[i] = bounded;
        } else {
            positions.insert(id.to_owned(), rows.len());
            rows.push(bounded);
        }
        indexed.push(item);
    }
    if omitted {
        run["truncated"] = json!(true);
    }
    exec_turn::index_run_activities(db, task_id, prompt, &started, indexed.into_iter())
}

#[cfg(test)]
mod tool_limit_test {
    use super::*;
    #[test]
    fn original_run_limit_keeps_acknowledged_prompt_and_marks_shortened_tools() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE analytics_events(task_id,event_id,kind,at,label,PRIMARY KEY(task_id,event_id,kind))").unwrap();
        let mut task = json!({"id":"chat","runs":[{"id":"prompt","promptId":"prompt","runId":"turn","prompt":"original input","ownedRunIds":["turn"],"reason":"","status":"working","visuals":[],"visualsTruncated":false,"startedAt":"2026-12-01T01:01:01.000Z","activities":[],"truncated":false}]});
        let tools=(0..120).map(|i|json!({"id":i.to_string(),"kind":"tool","tool":"read_file","title":"Read file","subject":"","detail":"Native tool completed","status":"completed","output":"\"Ω\\\n".repeat(1500),"truncated":false})).collect::<Vec<_>>();
        merge_selected_tools(
            &db,
            &mut task,
            "chat",
            "prompt",
            "turn",
            tools.iter(),
            false,
        )
        .unwrap();
        let run = &task["runs"][0];
        let kept = run["activities"].as_array().unwrap();
        assert!(json_units(run) <= MAX_RUN_JSON_UNITS - TERMINAL_ROOM);
        assert!(kept.len() > 15 && kept.len() < 120);
        assert_eq!(run["truncated"], true);
        assert_eq!(kept.last().unwrap()["truncated"], true);
        assert!(
            kept.last().unwrap()["output"].as_str().unwrap().len()
                < tools[0]["output"].as_str().unwrap().len()
        );
        // Verify the original restoreRuns reader retains this same run and every
        // visible row at the exact aggregate cutoff. This check has no filesystem state.
        let mut original=std::process::Command::new("node")
            .args(["--input-type=module","-e","import {restoreRuns} from './src/shared/activity.mjs';import fs from 'node:fs';const rows=JSON.parse(fs.readFileSync(0,'utf8'));if(JSON.stringify(restoreRuns(rows,{interrupt:false}).map(r=>[r.id,r.activities.map(i=>[i.id,i.output,i.truncated])]))!==JSON.stringify(rows.map(r=>[r.id,r.activities.map(i=>[i.id,i.output,i.truncated])])))process.exit(1);"])
            .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .stdin(std::process::Stdio::piped()).spawn().unwrap();
        std::io::Write::write_all(
            &mut original.stdin.take().unwrap(),
            task["runs"].to_string().as_bytes(),
        )
        .unwrap();
        assert!(original.wait().unwrap().success());
        assert_eq!(
            db.query_row("SELECT count(*) FROM analytics_events", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            kept.len() as i64
        );
    }
}
