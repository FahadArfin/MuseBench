// Only fixed labels, known states, counts and timestamps leave this reader.
// Reasons, prompts, answers, commands and native identifiers stay in the snapshot.
use sha2::{Digest, Sha256};

const PAGE: usize = 8;

include!("ordinary_saved_task_text.rs");

include!("ordinary_task_sources.rs");
include!("ordinary_task_summary.rs");
include!("ordinary_task_activity.rs");
include!("ordinary_task_review.rs");

fn state(value: &Value) -> Option<String> {
    let s = value.as_str()?;
    match s {
        "readResult" => Some("read result".into()),
        "followupTask" => Some("follow-up task".into()),
        "sendMessage" => Some("send message".into()),
        "interrupt" | "stop" | "close" | "reopen" | "retry" | "skip" | "in-progress"
        | "ready" | "needs-recovery" | "running" | "idle" | "busy" | "started"
        | "unavailable" | "connecting" | "connected" | "disconnected" | "working"
        | "closed" | "checking-permissions" | "noop" | "engage"
        | "planning" | "waiting" | "blocked" | "uncertain" | "interrupted"
        | "waiting-for-input" | "waiting-for-approval" | "awaiting-approval"
        | "awaiting-input" | "stopping" | "cancelled" | "failed" | "completed"
        | "complete" | "succeeded" | "error" | "confirmed" | "unconfirmed"
        | "queued" | "intent" | "dispatched" | "unknown" | "settled" | "accepted"
        | "rejected" | "not-accepted" | "not-requested" | "pending" | "delivered"
        | "submitting" | "submitted" | "suppressed" | "unsupported" | "shown"
        | "releasing" | "released" | "verifying" | "paused" | "active" | "stopped"
        | "validating" | "scheduled" | "expired" | "dismissed" | "answered"
        | "submit" | "dismiss" | "answer" | "cancel" | "msp" | "exec" | "none"
        | "standard" | "extended" | "deep" | "minimal" | "low" | "medium" | "high"
        | "xhigh" | "max" | "ultra" | "ask" | "auto" | "never" | "manual"
        | "correctness" | "tests" | "investigator" => Some(s.replace('-', " ")),
        _ => None,
    }
}

fn timestamp(value: &Value) -> Option<String> {
    let s = value.as_str()?.get(..19)?;
    s.bytes().enumerate().all(|(i, b)| match i {
        4 | 7 => b == b'-',
        10 => b == b'T',
        13 | 16 => b == b':',
        _ => b.is_ascii_digit(),
    }).then(|| s.replace('T', " "))
}

fn details(value: &Value, keys: &[(&str, &str)]) -> Vec<String> {
    keys.iter().filter_map(|&(key, label)| {
        let v = &value[key];
        let text = match key {
            "startedAt" | "endedAt" | "createdAt" | "updatedAt" | "integratedAt"
            | "at" | "deadline" => timestamp(v)?,
            "rounds" | "maxRounds" | "minutes" | "repeatedFailures" | "count"
            | "tokensBefore" | "tokensAfter" => v.as_u64()?.to_string(),
            "hostVersion" => v.as_str().filter(|version| version.len() <= 32
                && version.split('.').count() == 3
                && version.split('.').all(|part| !part.is_empty()
                    && part.bytes().all(|b| b.is_ascii_digit())))?.to_owned(),
            "runtimeStatus" | "status" | "budget" | "reasoning" | "approval"
            | "transport" | "cleanup" | "phase" | "role" | "outcome" | "result"
            | "acceptance" | "delivery" | "operation" | "action" => state(v)?,
            _ => if v.as_bool()? { "yes".to_owned() } else { "no".to_owned() },
        };
        Some(format!("{label} {text}"))
    }).collect()
}

fn line(rows: &mut Vec<String>, label: &str, parts: Vec<String>) {
    if !parts.is_empty() {
        rows.push(format!("{label} · {}", parts.join(" · ")));
    }
}

struct Owner<'a> {
    project: &'a str,
    task: &'a str,
    root: &'a str,
    session: Option<&'a str>,
}

impl Owner<'_> {
    fn matches_task(&self, row: &Value) -> bool {
        row.is_object() && [
            ("projectId", Some(self.project)), ("taskId", Some(self.task)),
            ("root", Some(self.root)), ("nativeSessionId", self.session),
        ].into_iter().all(|(key, expected)| {
            row[key].is_null() || expected.is_some_and(|s| row[key].as_str() == Some(s))
        })
    }

    fn matches(&self, row: &Value) -> bool {
        self.matches_task(row) && (row["sessionId"].is_null()
            || self.session.is_some_and(|id| row["sessionId"] == id))
    }

    fn matches_fork(&self, row: &Value) -> bool {
        // Both the source and the resulting chat retain this same fork receipt.
        let Some(id) = self.session else { return false };
        let Some(source) = row["sessionId"].as_str().filter(|s| !s.is_empty()) else { return false };
        self.matches_task(row) && (source == id || row["childSessionId"] == id)
            && (row["sourceSessionId"].is_null() || row["sourceSessionId"] == source)
    }
}

fn runtime_facts(task: &Value, summary: &Value, runtime: &Value, owner: &Owner<'_>) -> Vec<String> {
    let mut rows = vec![];
    line(&mut rows, "Chat", details(summary, &[
        ("runtimeStatus", "status"), ("runtimeBusy", "busy"), ("runtimeComplete", "complete"),
    ]));
    line(&mut rows, "Run preferences", details(&task["runOptions"], &[
        ("budget", "budget"), ("reasoning", "reasoning"), ("approval", "approval"),
    ]));
    if !owner.matches(runtime) {
        rows.push("No matching connection snapshot for this chat.".into());
        return rows;
    }
    for (label, fields) in [
        ("Connection", &[("status","status"), ("transport","transport"), ("cleanup","cleanup")][..]),
        ("Access", &[("permissionVerified","permission verified"), ("shellEnabled","shell enabled"),
            ("fullAccess","full access"), ("workspaceTools","workspace tools")][..]),
        ("Work", &[("planning","planning"), ("operationBusy","operation busy"),
            ("childrenBusy","child work busy"), ("inputAccepted","input accepted")][..]),
        ("Support", &[("interactiveAvailable","interactive"), ("imagesSupported","images"),
            ("modelsSupported","models"), ("questionsSupported","questions")][..]),
        ("Controls", &[("steeringSupported","steering"), ("compactionSupported","compaction"),
            ("childControlsSupported","child controls"), ("durableSessions","durable sessions")][..]),
    ] {
        line(&mut rows, label, details(runtime, fields));
    }
    for (key, label) in [("sdkVersion", "SDK"), ("hostVersion", "Host")] {
        if let Some(version) = runtime[key].as_str().filter(|v| v.len() <= 32
            && (2..=4).contains(&v.split('.').count())
            && v.split('.').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))) {
            rows.push(format!("{label} version {version}"));
        }
    }
    rows
}

fn session_facts(db: &Connection, task: &Value, owner: &Owner<'_>) -> Result<Vec<String>, ReadError> {
    let mut rows = vec![];
    let native = &task["nativeSession"];
    if owner.session.is_some() {
        line(&mut rows, "Native session", details(native, &[
            ("status","status"), ("transport","transport"), ("seeded","history seeded"),
            ("fullAccess","full access requested"), ("workspaceTools","workspace tools requested"),
        ]));
    } else {
        rows.push("No matching native session recorded.".into());
    }
    let goal = &task["goal"];
    let mut progress = details(goal, &[("status","status")]);
    progress.extend(details(&goal["driver"], &[
        ("armed","armed"), ("phase","phase"), ("rounds","rounds"), ("maxRounds","round limit"),
        ("minutes","minutes"), ("deadline","deadline"), ("repeatedFailures","repeated failures"),
    ]));
    if let Some(millis) = goal["driver"]["deadline"].as_i64() {
        let date: Option<String> = db.query_row(
            "SELECT strftime('%Y-%m-%d %H:%M:%S UTC', ?1 / 1000, 'unixepoch')",
            [millis], |r| r.get(0),
        )?;
        if let Some(utc) = date { progress.push(format!("deadline {utc}")); }
    }
    line(&mut rows, "Goal", progress);
    let recent = &task["recentContext"];
    let mut context = details(recent, &[("count","items"), ("autoPrepare","auto prepare")]);
    let prepared = &recent["prepared"];
    if owner.session.is_some() && owner.matches(prepared) && prepared["projectId"] == owner.project
        && prepared["taskId"] == owner.task && prepared["sessionId"].as_str() == owner.session {
        context.extend(details(prepared, &[("count", "prepared items")]));
    }
    line(&mut rows, "Recent context", context);
    line(&mut rows, "Independent review", details(&task["reviewContract"], &[
        ("role","role"), ("budget","budget"), ("createdAt","created"), ("integratedAt","integrated"),
    ]));
    if let Some(children) = task["reviewChildren"].as_array().filter(|a| !a.is_empty()) {
        rows.push(format!("Review chats  {}", children.len()));
    }
    Ok(rows)
}

// Count-only saved queue view: never return prompt text, IDs or file names.
fn queue_summary(task: &Value) -> Option<(Vec<String>, Vec<String>)> {
    let items = match task.get("promptQueue") {
        None => return Some((vec!["No saved queue recorded.".into()], Vec::new())),
        Some(value) => value.as_array().filter(|rows| rows.len() <= 5)?,
    };
    let flag = |key:&str| match task.get(key).and_then(Value::as_bool) {
        Some(true) => "yes", Some(false) => "no", None => "unknown",
    };
    let facts=vec![format!("Saved queue · paused {} · held {} · enabled {}",flag("queuePaused"),flag("queueHold"),flag("queueEnabled"))];
    let mut rows=Vec::with_capacity(items.len());
    for (i,item) in items.iter().enumerate() {
        if !item.is_object() {return None;}
        let mode=match item["mode"].as_str() {Some("chat")=>"chat",Some("plan")=>"plan",_=>"unknown"};
        let delivery=match item.get("delivery") {None|Some(Value::Null)=>"ready",Some(v) if v=="ready"=>"ready",Some(v) if v=="sending"=>"sending",_=>"unknown"};
        // An absent optional field means no attachments; an explicit null
        // is not the saved queue's array shape and must not be reported as zero.
        let count=|key:&str| -> Option<usize> {match item.get(key) {None=>Some(0),Some(v)=>v.as_array().map(Vec::len)}};
        let (files,images,annotations)=(count("files")?,count("images")?,count("annotations")?);
        rows.push(format!("Item {} · mode {mode} · delivery {delivery} · {files} files · {images} images · {annotations} annotations",i+1));
    }
    Some((facts,rows))
}

#[cfg(test)]
#[test]
fn queue_summary_is_bounded_and_does_not_expose_content() {
    let task=json!({"queuePaused":true,"queueHold":true,"promptQueue":[{"id":"secret-id","text":"private text","mode":"plan","delivery":"ready","files":[{"path":"secret.txt"}]}]});
    let (facts,rows)=queue_summary(&task).unwrap();
    assert!(facts[0].contains("paused yes · held yes"));
    assert!(rows[0].contains("mode plan · delivery ready · 1 files"));
    assert!(!format!("{facts:?}{rows:?}").contains("secret"));
    assert!(queue_summary(&json!({"promptQueue":[null]})).is_none());
    assert!(queue_summary(&json!({"promptQueue":[{},{},{},{},{},{}]})).is_none());
    assert!(queue_summary(&json!({"promptQueue":[{"files":"invalid"}]})).is_none());
    assert!(queue_summary(&json!({"promptQueue":[{"files":null}]})).is_none());
}

struct Records {
    start: usize,
    total: usize,
    rows: Vec<String>,
}

impl Records {
    fn add(&mut self, label: &str, row: &Value, keys: &[(&str, &str)]) {
        self.total += 1;
        if self.total <= self.start || self.rows.len() == PAGE {
            return;
        }
        let mut parts = details(row, keys);
        if label == "Run" {
            for key in ["activities", "visuals"] {
                if let Some(items) = row[key].as_array() {
                    parts.push(format!("{} {key}", items.len()));
                }
            }
        } else if label == "Fork" {
            parts.extend(details(&row["release"], &[("outcome", "release")]));
        }
        if matches!((label, row["status"].as_str()),
            ("Fork", Some("submitting" | "releasing" | "verifying"))
            | ("Input" | "Compaction", Some("accepted" | "submitting"))
            | ("Child" | "Steering", Some("submitting"))
            | ("Context", Some("in-progress"))
            | ("Child" | "Steering" | "Input" | "Compaction" | "Context" | "Fork", Some("unknown" | "interrupted")))
        {
            parts.push("outcome unconfirmed".into());
        }
        if parts.is_empty() {
            parts.push("No state recorded".into());
        }
        line(&mut self.rows, label, parts);
    }
}

fn fingerprint(digest: &mut Sha256, raw: &str) {
    digest.update((raw.len() as u64).to_le_bytes());
    digest.update(raw.as_bytes());
}

// Historical execution receipts are read-only summaries. Bind the database
// row to its retained run and original owner without relaxing any matching
// used by live session controls.
fn historical_execution_matches(owner: &Owner<'_>, task: &Value, id: &str, receipt: &Value) -> bool {
    let identifier = |value: &Value| value.as_str().is_some_and(|s|
        !s.is_empty() && s.len() <= 800 && !s.chars().any(char::is_control));
    let owned = |row: &Value| {
        row.is_object()
            && (row["projectId"].is_null() || row["projectId"] == owner.project)
            && (row["taskId"].is_null() || row["taskId"] == owner.task)
            && (row["root"].is_null() || row["root"] == owner.root)
    };
    if id.is_empty() || id.len() > 800 || id.chars().any(char::is_control)
        || receipt["id"] != id || receipt["taskId"] != owner.task || !owned(receipt)
        || !receipt["promptHash"].as_str().is_some_and(|hash| hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    {
        return false;
    }
    let session = &receipt["nativeSessionId"];
    if !session.is_null() && !identifier(session)
        || !receipt["sessionId"].is_null() && (!identifier(&receipt["sessionId"])
            || receipt["sessionId"] != *session)
    {
        return false;
    }
    let Some(run_id) = receipt.get("runId") else { return false; };
    if !run_id.is_null() && !identifier(run_id) { return false; }
    let Some(runs) = task["runs"].as_array() else { return false; };
    // Retention limits the native run list. Do not scan an unbounded array.
    if runs.len() > 100000 { return false; }
    let mut matching = runs.iter().filter(|run| run["id"] == id || run["promptId"] == id);
    let Some(run) = matching.next() else { return false; };
    if matching.next().is_some() || run["id"] != id || run["promptId"] != id
        || run.get("runId") != Some(run_id)
    {
        return false;
    }

    let recovery = &receipt["nativeRecovery"];
    if recovery.is_null() {
        // Earlier stored receipts did not include a recovery marker. Their
        // task-owned row and unique saved request/run tuple still identify
        // the historical observation; no session can be inferred from it.
        return true;
    }
    if !owned(recovery) || recovery["version"] != 1
        || recovery["projectId"] != owner.project || recovery["taskId"] != owner.task
        || recovery["promptId"] != id
    {
        return false;
    }
    match recovery["owner"].as_str() {
        Some("musebench-gpui-primary-msp") => identifier(session)
            && recovery["sessionId"] == *session,
        Some("musebench-gpui-restricted-exec") => recovery["root"] == owner.root
            && recovery["promptHash"] == receipt["promptHash"]
            && recovery.get("revision").is_some()
            && recovery["revision"] == receipt["revision"]
            && recovery["sessionId"].is_null()
            && (session.is_null() || !run_id.is_null()),
        _ => false,
    }
}

// The filter recognizes only explicit saved states. Unrecognized or absent
// values are not treated as successful outcomes.
fn flagged_execution(item: &Value) -> bool {
    ["phase", "result", "acceptance", "delivery", "cleanup"].iter().any(|key|
        matches!(item[*key].as_str(), Some("failed" | "error" | "unknown" | "interrupted"
            | "rejected" | "not-accepted" | "unconfirmed")))
}

fn executions(db: &Connection, owner: &Owner<'_>, task: &Value, records: &mut Records, digest: &mut Sha256,
    deadline: Instant, all: bool, flagged: bool) -> Result<(), ReadError> {
    check_table(db, "execution_receipts",
        "CREATE TABLE execution_receipts(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,json TEXT NOT NULL)")?;
    let query = if all { "SELECT CASE WHEN length(CAST(id AS BLOB))<=800 THEN id END,
        CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json END
        FROM execution_receipts WHERE task_id=?1 ORDER BY rowid DESC" } else { "SELECT CASE WHEN length(CAST(id AS BLOB))<=800 THEN id END,
        CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json END
        FROM execution_receipts WHERE task_id=?1 ORDER BY rowid DESC LIMIT 20" };
    let mut stmt = db.prepare(query)?;
    let mut rows = stmt.query([owner.task])?;
    let (mut scanned, mut bytes, mut historical_work) = (0usize, 0usize, 0usize);
    while let Some(row) = rows.next()? {
        if Instant::now() >= deadline { return Err(ReadError::Compatibility); }
        let id: String = row.get(0)?;
        let encoded: String = row.get(1)?;
        scanned = scanned.checked_add(1).ok_or(ReadError::Compatibility)?;
        bytes = bytes.checked_add(encoded.len()).ok_or(ReadError::Compatibility)?;
        if scanned > 100000 || bytes > 16 * 1024 * 1024 { return Err(ReadError::Compatibility); }
        let item: Value = serde_json::from_str(&encoded).map_err(|_| ReadError::Stale)?;
        if item["id"] != id || item["taskId"] != owner.task { return Err(ReadError::Stale); }
        fingerprint(digest, &encoded);
        let current = owner.matches(&item) && (item["nativeRecovery"].is_null()
            || owner.matches(&item["nativeRecovery"]));
        if !current {
            historical_work = historical_work.checked_add(task["runs"].as_array().map_or(0, Vec::len))
                .ok_or(ReadError::Compatibility)?;
            if historical_work > 1_000_000 { return Err(ReadError::Compatibility); }
        }
        if !current && !historical_execution_matches(owner, task, &id, &item) { continue; }
        if flagged && !flagged_execution(&item) { continue; }
        // The historical label makes clear that this saved observation is
        // separate from the current connection facts.
        records.add(if current { "Execution" } else { "Historical execution" }, &item, &[
            ("updatedAt","updated"), ("phase","phase"), ("result","result"),
            ("acceptance","acceptance"), ("delivery","delivery"), ("cleanup","cleanup"),
            ("hostVersion","saved CLI host version"),
        ]);
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn execution_history_pages_all_matching_rows_and_fingerprints_later_changes() {
    let db=Connection::open_in_memory().unwrap();
    db.execute_batch("CREATE TABLE execution_receipts(id TEXT PRIMARY KEY,task_id TEXT NOT NULL,json TEXT NOT NULL)").unwrap();
    for i in 0..25 {
        let id=format!("receipt-{i}");
        let row=json!({"id":id,"taskId":"task","phase":"completed","prompt":"private text"}).to_string();
        db.execute("INSERT INTO execution_receipts(id,task_id,json) VALUES(?1,?2,?3)",params![id,"task",row]).unwrap();
    }
    let owner=Owner {project:"project",task:"task",root:"root",session:None};
    let read=|start| {
        let mut records=Records {start,total:0,rows:Vec::new()};
        let mut digest=Sha256::new();
        executions(&db,&owner,&json!({"runs":[]}),&mut records,&mut digest,Instant::now()+std::time::Duration::from_secs(5),true,false).unwrap();
        (records,format!("{:x}",digest.finalize()))
    };
    let (first,revision)=read(0);
    let (third,same)=read(16);
    assert_eq!(first.total,25);
    assert_eq!(first.rows.len(),8);
    assert_eq!(third.rows.len(),8);
    assert_eq!(revision,same);
    assert!(!format!("{:?}",third.rows).contains("private"));
    db.execute("UPDATE execution_receipts SET json=?1 WHERE id='receipt-0'",[json!({"id":"receipt-0","taskId":"task","phase":"failed"}).to_string()]).unwrap();
    assert_ne!(revision,read(0).1);
    let mut flagged=Records {start:0,total:0,rows:Vec::new()};
    let mut digest=Sha256::new();
    executions(&db,&owner,&json!({"runs":[]}),&mut flagged,&mut digest,Instant::now()+std::time::Duration::from_secs(5),true,true).unwrap();
    assert_eq!(flagged.total,1);
    assert!(flagged.rows[0].contains("failed"));
    assert!(!flagged_execution(&json!({"result":"completed","message":"failed"})));
    assert!(flagged_execution(&json!({"delivery":"unconfirmed"})));
}

impl OrdinarySourceRoots {
    pub(crate) fn read_saved_task_details(
        &self, project: &str, task: &str, updated: &str, section: &str, start: usize,
        expected: Option<&str>, deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        if [project, task, updated].iter().any(|s| s.is_empty() || s.len() > 800 || s.contains('\0'))
            || updated.len() > 128 || !matches!(section, "summary" | "activity" | "review" | "runtime" | "session" | "queue" | "executions" | "executions_flagged")
            || start > 100000 || start % PAGE != 0 || start > 0 && expected.is_none() {
            return Err(ProfileError::InvalidRequest);
        }
        self.read_bootstrap_project_db(project, deadline, |db| {
            check_table(db, "tasks", "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            // The app-wide runtime belongs only to the exact saved selection. It cannot
            // be substituted for a background or archived chat's own summary.
            let mut stmt = db.prepare(
                "SELECT t.json, s.value, json_extract(p.json,'$.root'),
                 CASE WHEN json_extract(a.json,'$.activeProject.id')=p.id
                   AND json_extract(a.json,'$.activeProject.root')=json_extract(p.json,'$.root')
                   AND json_extract(a.json,'$.task.id')=t.id
                   AND json_extract(a.json,'$.task.projectId')=p.id
                   AND json_extract(a.json,'$.task.updatedAt')=?3
                   AND json_extract(a.json,'$.task.nativeSession') IS json_extract(t.json,'$.nativeSession')
                   AND coalesce(json_extract(t.json,'$.archived'),0)=0
                   AND json_type(a.json,'$.runtime')='object'
                 THEN json_extract(a.json,'$.runtime') ELSE 'null' END
                 FROM app a JOIN projects p ON p.id=?1 JOIN tasks t ON t.id=?2,
                 json_each(a.json,'$.tasks') s
                 WHERE a.id=1 AND length(CAST(a.json AS BLOB))<=16777216
                   AND length(CAST(t.json AS BLOB))<=16777216 AND length(CAST(p.json AS BLOB))<=524288
                   AND json_extract(p.json,'$.id')=p.id AND json_extract(t.json,'$.id')=t.id
                   AND json_extract(t.json,'$.projectId')=p.id AND json_extract(t.json,'$.updatedAt')=?3
                   AND json_extract(s.value,'$.id')=t.id AND json_extract(s.value,'$.projectId')=p.id
                   AND json_extract(s.value,'$.updatedAt')=?3
                   AND json_extract(s.value,'$.title') IS json_extract(t.json,'$.title')
                   AND coalesce(json_extract(s.value,'$.pinned'),0)=coalesce(json_extract(t.json,'$.pinned'),0)
                   AND coalesce(json_extract(s.value,'$.archived'),0)=coalesce(json_extract(t.json,'$.archived'),0)
                 LIMIT 2")?;
            let mut cursor = stmt.query(params![project, task, updated])?;
            let row = cursor.next()?.ok_or(ReadError::Stale)?;
            let raw: String = row.get(0)?;
            let summary: String = row.get(1)?;
            let root: String = row.get(2)?;
            let runtime: String = row.get(3)?;
            if cursor.next()?.is_some() || Instant::now() >= deadline { return Err(ReadError::Stale); }
            let mut digest = Sha256::new();
            for part in [section, project, task, updated, &root, &raw, &summary, &runtime] {
                fingerprint(&mut digest, part);
            }
            let parse = |s: &str| serde_json::from_str::<Value>(s).map_err(|_| ReadError::Stale);
            let saved = parse(&raw)?;
            let summary = parse(&summary)?;
            if [&saved, &summary].iter().any(|v| v["id"] != task || v["projectId"] != project
                || v["updatedAt"] != updated) { return Err(ReadError::Stale); }
            let native = &saved["nativeSession"];
            let session = native["id"].as_str().filter(|id| {
                let valid_id = if native["transport"] == "msp" {
                    !id.is_empty() && id.encode_utf16().count() <= 200 && !id.chars().any(char::is_control)
                } else {
                    // Older exec sessions omitted the transport and used UUIDs.
                    (native.get("transport").is_none() || native["transport"] == "exec")
                        && id.len() == 36 && id.bytes().enumerate().all(|(i, b)| {
                            if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() }
                        })
                };
                valid_id && saved["mode"] == "muse" && native["root"] == root
                    && matches!(native["status"].as_str(), Some("ready" | "running" | "needs-recovery"))
            });
            if !native.is_null() && session.is_none() { return Err(ReadError::Stale); }
            let owner = Owner { project, task, root: &root, session };
            let mut records = Records { start, total: 0, rows: vec![] };
            let session_section = section == "session";
            let facts = if section == "summary" {
                let draft = detail_draft(db, &owner, &mut digest)?;
                saved_summary(&saved, &summary, &draft, &mut records)?
            } else if section == "activity" {
                let events = detail_inbox(db, task, &mut digest)?;
                saved_activity(&Value::Null, &events, &owner, &mut records, deadline)?
            } else if section == "review" {
                let checkpoints = detail_checkpoints(db, task, &mut digest, deadline)?;
                saved_review(&saved, &checkpoints, &owner, &mut records, deadline)?
            } else if session_section {
                executions(db, &owner, &saved, &mut records, &mut digest, deadline, false, false)?;
                session_facts(db, &saved, &owner)?
            } else if matches!(section, "executions" | "executions_flagged") {
                let flagged = section == "executions_flagged";
                executions(db, &owner, &saved, &mut records, &mut digest, deadline, true, flagged)?;
                vec![if flagged { "Explicit failed, interrupted, rejected, unknown or unconfirmed states · newest first. Other states are not classified as successful." } else { "Saved matching execution receipts · newest first. Current connection status is not inferred." }.into()]
            } else if section == "queue" {
                let (facts, rows)=queue_summary(&saved).ok_or(ReadError::Compatibility)?;
                records.total=rows.len();
                records.rows=rows.into_iter().skip(start).take(PAGE).collect();
                facts
            } else {
                runtime_facts(&saved, &summary, &parse(&runtime)?, &owner)
            };
            let sources: &[(&str, &str)] = if session_section {
                &[("forkReceipts","Fork"), ("compactionReceipts","Compaction"),
                  ("inputReceipts","Input"), ("steeringReceipts","Steering"),
                  ("childControlReceipts","Child"), ("contextCompactions","Context")]
            } else if section == "runtime" {
                &[("runs","Run")]
            } else {
                &[]
            };
            let mut scanned = 0;
            for &(key, label) in sources {
                let Some(items) = saved[key].as_array() else { continue };
                for item in items.iter().rev() {
                    scanned += 1;
                    if scanned > 100000 || Instant::now() >= deadline { return Err(ReadError::Compatibility); }
                    let matches = match key {
                        "forkReceipts" => owner.matches_fork(item),
                        "compactionReceipts" | "inputReceipts" | "childControlReceipts" | "contextCompactions" => owner.matches(item)
                            && session.is_some() && item["sessionId"].as_str() == session,
                        _ => owner.matches(item),
                    };
                    if !matches { continue; }
                    if key == "runs" {
                        records.add(label, item, &[
                            ("status","status"), ("startedAt","started"), ("endedAt","ended"),
                            ("activitiesTruncated","activity truncated"), ("visualsTruncated","visuals truncated"),
                        ]);
                    } else {
                        records.add(label, item, &[
                            ("at","recorded"), ("status","status"), ("operation","operation"),
                            ("action","action"), ("outcome","outcome"),
                            ("tokensBefore","tokens before"), ("tokensAfter","tokens after"),
                        ]);
                    }
                }
            }
            if Instant::now() >= deadline { return Err(ReadError::Stale); }
            let revision = format!("{:x}", digest.finalize());
            if expected.is_some_and(|r| r != revision) || start > 0 && start >= records.total {
                return Err(ReadError::Stale);
            }
            Ok(json!({"project":project, "task":task, "updated":updated, "section":section,
                "facts":facts, "records":records.rows, "total":records.total, "start":start, "revision":revision}))
        })
    }
}
