use super::*;
use serde_json::value::RawValue;
use std::collections::HashMap;

const OUTPUT_PAGE: usize = 4096;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored<'a> {
    #[serde(borrow)]
    call_id: &'a RawValue,
    run_id: &'a RawValue,
    tool_name: &'a RawValue,
    command: &'a RawValue,
    output: &'a RawValue,
    exit_code: f64,
    terminal_status: &'a str,
    terminal_reason: Option<&'a RawValue>,
    truncated: Option<&'a RawValue>,
    outcome: &'a RawValue,
}

fn units(raw: &RawValue) -> Option<Vec<u16>> {
    if !raw.get().starts_with('"') {
        return None;
    }
    // serde_bytes retains a JS slice ending in an isolated surrogate as WTF-8.
    let data: serde_bytes::ByteBuf = serde_json::from_str(raw.get()).ok()?;
    let mut tail = data.as_slice();
    let mut out = Vec::new();
    loop {
        match std::str::from_utf8(tail) {
            Ok(v) => {
                out.extend(v.encode_utf16());
                return Some(out);
            }
            Err(e) => {
                let (prefix, rest) = tail.split_at(e.valid_up_to());
                out.extend(std::str::from_utf8(prefix).ok()?.encode_utf16());
                let [0xed, hi @ 0xa0..=0xbf, lo @ 0x80..=0xbf, ..] = rest else {
                    return None;
                };
                out.push(0xd000 | (u16::from(*hi & 63) << 6) | u16::from(*lo & 63));
                tail = &rest[3..];
            }
        }
    }
}

fn json_content_bytes(units: &[u16]) -> usize {
    char::decode_utf16(units.iter().copied())
        .map(|c| match c {
            Err(_) => 6,
            Ok('"' | '\\' | '\u{8}' | '\t' | '\n' | '\u{c}' | '\r') => 2,
            Ok(c) if c < ' ' => 6,
            Ok(c) => c.len_utf8(),
        })
        .sum()
}

struct Record {
    call: Vec<u16>,
    run: Vec<u16>,
    command: Vec<u16>,
    output: Vec<u16>,
    reason: Option<Vec<u16>>,
    outcome: Vec<u16>,
    exit: i64,
    status: String,
    truncated: bool,
}
impl Record {
    fn restore(raw: &RawValue) -> Option<Self> {
        let s: Stored = serde_json::from_str(raw.get()).ok()?;
        if units(s.tool_name)? != "powershell".encode_utf16().collect::<Vec<_>>()
            || s.exit_code.fract() != 0.0
            || s.exit_code.abs() > 9_007_199_254_740_991.0
            || !matches!(s.terminal_status, "completed" | "failed")
        {
            return None;
        }
        let call = units(s.call_id)?;
        let run = units(s.run_id)?;
        if call.is_empty() || run.is_empty() || call.len() > 200 || run.len() > 200 {
            return None;
        }
        let mut truncated = s.truncated.is_some_and(|v| v.get() == "true");
        let mut clip = |v: &RawValue, n: usize| {
            let mut value = units(v)?;
            if value.len() > n {
                value.truncate(n);
                truncated = true;
            }
            Some(value)
        };
        let command = clip(s.command, 16_000)?;
        let output = clip(s.output, 65_536)?;
        let reason = s.terminal_reason.and_then(|v| clip(v, 1000));
        let outcome = clip(s.outcome, 200)?;
        Some(Self {
            call,
            run,
            command,
            output,
            reason,
            outcome,
            exit: s.exit_code as i64,
            status: s.terminal_status.into(),
            truncated,
        })
    }
    fn json_bytes(&self) -> usize {
        let mut empty = json!({"callId":"","runId":"","toolName":"powershell","command":"","output":"","exitCode":self.exit,
            "terminalStatus":self.status,"truncated":self.truncated,"outcome":""});
        if self.reason.is_some() {
            empty["terminalReason"] = json!("");
        }
        empty.to_string().len()
            + [
                &self.call,
                &self.run,
                &self.command,
                &self.output,
                &self.outcome,
            ]
            .into_iter()
            .map(|s| json_content_bytes(s))
            .sum::<usize>()
            + self.reason.as_ref().map_or(0, |s| json_content_bytes(s))
    }
    fn page(&self, page: usize) -> Result<Value, ReadError> {
        let first = page.checked_mul(OUTPUT_PAGE).ok_or(ReadError::Stale)?;
        if first > 0 && first >= self.output.len() {
            return Err(ReadError::Stale);
        }
        let last = (first + OUTPUT_PAGE).min(self.output.len());
        let pair_before = |at: usize| {
            at > 0
                && at < self.output.len()
                && (0xd800..=0xdbff).contains(&self.output[at - 1])
                && (0xdc00..=0xdfff).contains(&self.output[at])
        };
        let display = &self.output
            [first - usize::from(pair_before(first))..last - usize::from(pair_before(last))];
        let mut row = json!({"call":String::from_utf16_lossy(&self.call),"run":String::from_utf16_lossy(&self.run),
            "command":String::from_utf16_lossy(&self.command),"outcome":String::from_utf16_lossy(&self.outcome),
            "reason":self.reason.as_ref().map(|v|String::from_utf16_lossy(v)),"status":self.status,"exit":self.exit,
            "truncated":self.truncated,"offset":first,"length":self.output.len(),"next":last<self.output.len(),
            "output":String::from_utf16_lossy(display)});
        if String::from_utf16(&self.output[first..last]).is_err() {
            row["outputUnits"] = json!(&self.output[first..last]);
        }
        Ok(row)
    }
}

fn records(raw: &str, allow: &[Vec<u16>], has_runs: bool) -> Result<Vec<Record>, ReadError> {
    let source: Vec<&RawValue> = serde_json::from_str(raw).map_err(|_| ReadError::Compatibility)?;
    let mut slots = HashMap::new();
    let mut list = Vec::new();
    for row in source {
        let Some(v) = Record::restore(row) else {
            continue;
        };
        let mut id = v.run.clone();
        id.push(0);
        id.extend(&v.call);
        if let Some(&index) = slots.get(&id) {
            list[index] = v;
        } else {
            slots.insert(id, list.len());
            list.push(v);
        }
    }
    // Original mergeShellResults retains the newest consecutive suffix that fits 512 KiB.
    let mut bytes = 2;
    let mut kept: Vec<_> = list
        .into_iter()
        .rev()
        .take(100)
        .take_while(|r| {
            bytes += r.json_bytes() + 1;
            bytes <= 512 * 1024
        })
        .filter(|r| !has_runs || allow.contains(&r.run))
        .collect();
    kept.reverse();
    Ok(kept)
}

impl OrdinarySourceRoots {
    pub(crate) fn saved_command_result(
        &self,
        project: &str,
        task: &str,
        record: usize,
        page: usize,
        revision: Option<&str>,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        if [project, task]
            .iter()
            .any(|s| s.is_empty() || s.len() > 800)
            || record >= 100
            || page >= 16
            || ((record > 0 || page > 0) && revision.is_none())
        {
            return Err(ProfileError::InvalidRequest);
        }
        self.read_bootstrap_task_db(task, deadline, |db| {
            valid_member(db, task)?;
            let source: Option<(String, i64)> = db.query_row(
                "SELECT CASE WHEN json_type(t.json,'$.shellResults')='array' THEN t.json -> '$.shellResults' ELSE '[]' END,
                        coalesce(json_array_length(t.json,'$.runs'),0)
                 FROM tasks t JOIN app a ON a.id=1
                 WHERE t.id=?2 AND json_extract(t.json,'$.id')=?2 AND json_extract(t.json,'$.projectId')=?1
                   AND json_extract(a.json,'$.activeProject.id')=?1 AND json_extract(a.json,'$.task.id')=?2
                   AND json_extract(a.json,'$.task.projectId')=?1
                   AND json_extract(a.json,'$.task.updatedAt')=json_extract(t.json,'$.updatedAt')
                   AND (t.json -> '$.shellResults') IS (a.json -> '$.task.shellResults')
                   AND coalesce(length(CAST((t.json -> '$.shellResults') AS BLOB)),0)<=4194304
                   AND coalesce(json_array_length(t.json,'$.runs'),0)<=40",
                params![project, task],
                |r| Ok((r.get(0)?, r.get(1)?))
            ).optional()?;
            let (text, run_count) = source.ok_or(ReadError::Stale)?;
            let mut hash = Sha256::new();
            hash.update(text.as_bytes());
            hash.update(run_count.to_le_bytes());
            let allowed = owned_run_ids(db, task, &mut hash)?;
            let current = format!("{:x}", hash.finalize());
            if revision.is_some_and(|expected| expected != current) {
                return Err(ReadError::Stale);
            }
            let list = records(&text, &allowed, run_count > 0)?;
            let row = if list.is_empty() && record == 0 && page == 0 {
                Value::Null
            } else {
                list.get(record).ok_or(ReadError::Stale)?.page(page)?
            };
            Ok(json!({"revision":current, "count":list.len(), "record":record, "page":page, "row":row}))
        })
    }
}

fn owned_run_ids(
    db: &Connection,
    task: &str,
    hash: &mut Sha256,
) -> Result<Vec<Vec<u16>>, ReadError> {
    let mut allowed = Vec::new();
    let mut statement = db.prepare(
        "SELECT r.value -> '$.runId', r.value -> '$.ownedRunIds'
         FROM tasks t, json_each(t.json,'$.runs') r WHERE t.id=?1 AND r.type='object'
           AND json_type(r.value,'$.id')='text' AND json_type(r.value,'$.promptId')='text'",
    )?;
    let mut rows = statement.query([task])?;
    while let Some(row) = rows.next()? {
        let root: Option<String> = row.get(0)?;
        let children: Option<String> = row.get(1)?;
        for field in [root.as_deref(), children.as_deref()] {
            hash.update([0xff]);
            if let Some(raw) = field {
                if raw.len() > 65536 {
                    return Err(ReadError::Compatibility);
                }
                hash.update(raw.as_bytes());
            }
        }
        if let Some(id) = root
            .as_deref()
            .and_then(|s| serde_json::from_str::<&RawValue>(s).ok())
            .and_then(units)
        {
            allowed.push(id);
        }
        if let Some(ids) = children
            .as_deref()
            .and_then(|s| serde_json::from_str::<Vec<&RawValue>>(s).ok())
        {
            allowed.extend(
                ids.into_iter()
                    .filter_map(units)
                    .filter(|id| !id.is_empty() && id.len() <= 1024)
                    .take(5),
            );
        }
    }
    Ok(allowed)
}
