use super::*;

fn trimmed(value: &str) -> &str {
    value.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace())
}
fn short(value: &str, limit: usize) -> Result<&str> {
    let text = trimmed(value);
    if text.is_empty() || value.encode_utf16().count() > limit {
        return Err(Unsupported);
    }
    Ok(text)
}
fn instructions(p: &Value) -> Result<&str> {
    if p["instructions"].is_null() {
        Ok("")
    } else {
        p["instructions"].as_str().ok_or(Unsupported)
    }
}
fn ledger(p: &Value) -> Result<Vec<Value>> {
    if p["lessons"].is_null() {
        return Ok(Vec::new());
    }
    let rows = p["lessons"].as_array().ok_or(Unsupported)?;
    if rows.len() > 50
        || rows.iter().any(|row| {
            !row["id"].is_string()
                || !row["title"].is_string()
                || !row["text"].is_string()
                || !row["applicability"].is_string()
                || !matches!(
                    row["status"].as_str(),
                    Some("proposed" | "accepted" | "rejected" | "revoked")
                )
        })
    {
        return Err(Unsupported);
    }
    Ok(rows.clone())
}
#[derive(Clone, Copy)]
pub enum SavedLessonDecision {
    Accept,
    Reject,
    Revoke,
}
pub struct SavedLessonMessage {
    id: String,
    role: String,
    text: String,
    metadata: Value,
    project: String,
    task: String,
    epoch: u64,
    file: Identity,
    stamp: DatabaseStamp,
    revision: String,
}
impl SavedLessonMessage {
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn role(&self) -> &str {
        &self.role
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn metadata(&self) -> &Value {
        &self.metadata
    }
}
pub struct SavedProjectLessons {
    roots: OrdinarySourceRoots,
    workspace: OrdinaryModelWorkspace,
    project: String,
    task: Option<String>,
    source: Value,
    instructions: String,
    lessons: Vec<Value>,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
}
fn selected(db: &Connection, project: &str, task: Option<&str>) -> Result<Target> {
    let mut bound=refresh_target(db,project,task)?;
    bound.project=json_value(&bound.app)?["activeProject"].clone();
    Ok(bound)
}
fn message(db: &Connection, task: &str, id: &str) -> Result<(String, String, Value)> {
    read_message(db, task, id, true)
}
fn read_message(db: &Connection, task: &str, id: &str, complete: bool) -> Result<(String, String, Value)> {
    let (role,text,raw):(String,String,String)=db.query_row("SELECT h.role,h.text,h.metadata FROM chat_history h
        LEFT JOIN history_coverage c ON c.task_id=h.task_id WHERE h.task_id=?1 AND h.message_id=?2
        AND coalesce(c.coverage,'app-received') IN ('app-received','retained-legacy') AND length(CAST(h.text AS BLOB))<=48000
        AND length(CAST(h.metadata AS BLOB))<=524288",params![task,id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(Unsupported)?;
    let metadata = json_value(&raw)?;
    // A lesson source must never present a NUL-truncated prefix as complete.
    if complete && (text.contains('\0')
        || !matches!(metadata["captureTruncated"], Value::Null | Value::Bool(false)))
    {
        return Err(Unsupported);
    }
    let text = text.split_once('\0').map_or(text.as_str(), |(s, _)| s);
    if metadata["id"] != id
        || metadata["role"] != role
        || metadata["captureTruncated"] == true
        || short(text, 12000).is_err()
        || !matches!(role.as_str(), "user" | "assistant" | "system")
        || raw.len() + text.len() + 32 > 524288
    {
        return Err(Unsupported);
    }
    Ok((role, text.into(), metadata))
}
fn unique_lesson<'a>(rows: &'a [Value], id: &str) -> Option<&'a Value> {
    let mut matches = rows.iter().filter(|row| row["id"] == id);
    let row = matches.next()?;
    (!trimmed(id).is_empty() && matches.next().is_none()).then_some(row)
}

fn promotion_evidence(row: &Value) -> bool {
    row["status"] == "accepted"
        && row["validation"]["status"] == "passed"
        && row["revision"].as_str().is_some_and(|revision| {
            !trimmed(revision).is_empty() && row["validation"]["revision"] == revision
        })
}

fn source_fingerprint(role: &str, text: &str) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::new().chain_update(role).chain_update([0u8]).chain_update(text).finalize())
}

fn source_message(db: &Connection, project: &str, lesson: &Value) -> Result<(String, String)> {
    let key = |field: &str| lesson[field].as_str()
        .filter(|s| !trimmed(s).is_empty() && !s.contains('\0')).ok_or(Unsupported);
    let task = key("sourceTaskId")?;
    let id = key("sourceMessageId")?;
    // History is keyed by task and message, not by project. Resolve ownership
    // from the stored task, independently of which chat is currently selected.
    let raw: String = db.query_row(
        "SELECT json FROM tasks WHERE id=?1 AND length(CAST(json AS BLOB))<=?2",
        params![task, MEMBERS_LIMIT], |r| r.get(0),
    ).optional()?.ok_or(Stale)?;
    let source = json_value(&raw)?;
    if source["id"] != task || source["projectId"] != project {
        return Err(Stale);
    }
    let (role, text, _) = read_message(db, task, id, true)?;
    if lesson.get("sourceMessageSha256").is_some_and(|digest| *digest != source_fingerprint(&role, &text)) {
        return Err(Stale);
    }
    Ok((role, text))
}

fn block(lesson: &Value) -> Result<String> {
    let get = |name: &str| lesson[name].as_str().ok_or(Unsupported);
    Ok(format!(
        "\n\n<!-- MuseBench lesson {} -->\n{} ({})\n{}\n<!-- End MuseBench lesson {} -->",
        get("id")?,
        get("title")?,
        get("applicability")?,
        get("text")?,
        get("id")?
    ))
}
fn clock(db: &Connection) -> Result<String> {
    Ok(
        db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| {
            r.get(0)
        })?,
    )
}
impl SavedProjectLessons {
    pub fn inspect(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<Self> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        no_pending_session_open(&roots)?;
        let (file, stamp, epoch, source) = read_closed_db(&roots, deadline, |db| {
            Ok(selected(db, project, task)?.project)
        })?;
        let text = instructions(&source)?.to_owned();
        let lessons = ledger(&source)?;
        if text.encode_utf16().count() > 4000
            || serde_json::to_vec(&lessons).map_err(|_| Unsupported)?.len() + text.len() > 524288
        {
            return Err(Unsupported);
        }
        let workspace =
            roots.hold_project_workspace(source["root"].as_str().ok_or(Unsupported)?)?;
        Ok(Self {
            roots,
            workspace,
            project: project.into(),
            task: task.map(str::to_owned),
            source,
            instructions: text,
            lessons,
            file,
            stamp,
            epoch,
        })
    }
    pub fn instructions(&self) -> &str {
        &self.instructions
    }
    pub fn lessons(&self) -> &[Value] {
        &self.lessons
    }
    /// Eligibility in this snapshot only. Recheck the source before acting.
    pub fn promotable(&self, lesson_id: &str) -> bool {
        unique_lesson(&self.lessons, lesson_id).is_some_and(promotion_evidence)
    }

    pub fn lesson_source(&self, lesson_id: &str, deadline: Instant) -> Result<(String, String)> {
        let lesson = unique_lesson(&self.lessons, lesson_id).ok_or(Stale)?;
        no_pending_session_open(&self.roots)?;
        self.roots.check_project_workspace(&self.workspace)?;
        let (file, stamp, epoch, body) = read_closed_db(&self.roots, deadline, |db| {
            let target = selected(db, &self.project, self.task.as_deref())?;
            if target.project != self.source {
                return Err(Stale);
            }
            source_message(db, &self.project, lesson)
        })?;
        if self.file != file || self.stamp != stamp || self.epoch != epoch {
            return Err(Stale);
        }
        self.roots.check_project_workspace(&self.workspace)?;
        no_pending_session_open(&self.roots)?;
        Ok(body)
    }

    pub fn message(&self, id: &str, deadline: Instant) -> Result<SavedLessonMessage> {
        let task = self.task.as_deref().ok_or(Unsupported)?;
        let (file, stamp, epoch, (role, text, metadata, revision)) =
            read_closed_db(&self.roots, deadline, |db| {
                let target = selected(db, &self.project, Some(task))?;
                if target.project != self.source {
                    return Err(Stale);
                }
                let state = json_value(&target.app)?;
                let (role, text, meta) = message(db, task, id)?;
                Ok((
                    role,
                    text,
                    meta,
                    state["task"]["revision"]
                        .as_str()
                        .ok_or(Unsupported)?
                        .to_owned(),
                ))
            })?;
        if self.file != file || self.stamp != stamp || self.epoch != epoch {
            return Err(Stale);
        }
        let capture = source::SourceCapture::open_for_navigation(
            &self.roots,
            self.source["root"].as_str().ok_or(Unsupported)?,
            deadline,
            true,
        )?;
        if capture.revision != revision {
            return Err(Stale);
        }
        Ok(SavedLessonMessage {
            id: id.into(),
            role,
            text,
            metadata,
            revision,
            project: self.project.clone(),
            task: task.into(),
            file,
            stamp,
            epoch,
        })
    }
    pub fn propose(
        &self,
        source: &SavedLessonMessage,
        title: &str,
        text: &str,
        applicability: &str,
        deadline: Instant,
    ) -> Result<String> {
        let title = short(title, 100)?;
        let text = short(text, 1500)?;
        let applicability = short(applicability, 200)?;
        if source.project != self.project
            || Some(source.task.as_str()) != self.task.as_deref()
            || source.file != self.file
            || source.stamp != self.stamp
            || source.epoch != self.epoch
        {
            return Err(Stale);
        }
        if self.lessons.len() >= 50
            || self.lessons.iter().any(|l| {
                matches!(l["status"].as_str(), Some("proposed" | "accepted"))
                    && l["text"].as_str().is_some_and(|s| trimmed(s) == text)
            })
        {
            return Err(Unsupported);
        }
        let capture = source::SourceCapture::open_for_navigation(
            &self.roots,
            self.source["root"].as_str().ok_or(Unsupported)?,
            deadline,
            true,
        )?;
        if capture.revision != source.revision {
            return Err(Stale);
        }
        self.commit(deadline,|db,project,state|{
            let (role,body,meta)=message(db,&source.task,&source.id)?;if body!=source.text||role!=source.role||meta!=source.metadata||state["task"]["revision"]!=source.revision{return Err(Stale);}
            let id=journal::uuid(db)?;let mut lessons=ledger(project)?;
            let validation=state["task"]["checkReceipts"].as_array().and_then(|r|r.iter().rev().find(|v| v["status"]=="passed" && v["revision"]==source.revision)).cloned();
            lessons.push(json!({"id":id,"title":title,"text":text,"applicability":applicability,"sourceTaskId":source.task,"sourceMessageId":source.id,
                "sourceMessageSha256":source_fingerprint(&role,&body),"revision":capture.revision,"validation":validation,"base":self.instructions,"status":"proposed","createdAt":clock(db)?}));
            project["lessons"]=json!(lessons);Ok(id)
        },||capture.verify(&self.roots,deadline))
    }
    pub fn decide(&self, id: &str, decision: SavedLessonDecision, deadline: Instant) -> Result<()> {
        self.commit(
            deadline,
            |db, p, _| {
                let mut rows = ledger(p)?;
                let item = rows.iter_mut().find(|l| l["id"] == id).ok_or(Stale)?;
                match (decision, item["status"].as_str()) {
                    (SavedLessonDecision::Accept, Some("proposed")) => {
                        if item["base"] != self.instructions {
                            return Err(Stale);
                        }
                        let next = format!("{}{}", self.instructions, block(item)?);
                        if next.encode_utf16().count() > 4000 {
                            return Err(Unsupported);
                        }
                        p["instructions"] = json!(next);
                        item["status"] = json!("accepted");
                        item["acceptedAt"] = json!(clock(db)?);
                    }
                    (SavedLessonDecision::Reject, Some("proposed")) => {
                        item["status"] = json!("rejected")
                    }
                    (SavedLessonDecision::Revoke, Some("accepted")) => {
                        let marker = block(item)?;
                        if !self.instructions.contains(&marker) {
                            return Err(Stale);
                        }
                        p["instructions"] = json!(self.instructions.replacen(&marker, "", 1));
                        item["status"] = json!("revoked");
                    }
                    _ => return Err(Stale),
                }
                p["lessons"] = json!(rows);
                Ok(())
            },
            || Ok(()),
        )
    }
    fn commit<T>(
        &self,
        deadline: Instant,
        edit: impl FnOnce(&Connection, &mut Value, &Value) -> Result<T>,
        extra: impl Fn() -> Result<()>,
    ) -> Result<T> {
        let verify = || -> Result<()> {
            no_pending_session_open(&self.roots)?;
            self.roots.check_project_workspace(&self.workspace)?;
            extra()
        };
        verify()?;
        let ((result, expected), epoch) = commit_closed(
            &self.roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                let mut target = selected(db, &self.project, self.task.as_deref())?;
                if target.project != self.source {
                    return Err(Stale);
                }
                let mut a = json_value(&target.app)?;
                let result = edit(db, &mut target.project, &a)?;
                let member = a["projects"]
                    .as_array_mut()
                    .and_then(|r| r.iter_mut().find(|p| p["id"] == self.project))
                    .ok_or(Stale)?;
                *member = target.project.clone();
                a["activeProject"] = target.project.clone();
                a["error"] = Value::Null;
                let post = a.to_string();
                if post.len() > MEMBERS_LIMIT as usize
                    || db.execute(
                        "UPDATE projects SET json=?1 WHERE id=?2",
                        params![target.project.to_string(), self.project],
                    )? != 1
                    || db.execute(
                        "UPDATE app SET json=?1 WHERE id=1 AND json=?2",
                        params![post, target.app],
                    )? != 1
                {
                    return Err(Stale);
                }
                Ok((result, post))
            },
            verify,
        )?;
        let (id, _, current, stored) = read_closed_db(&self.roots, deadline, |db| {
            Ok(selected(db, &self.project, self.task.as_deref())?.app)
        })
        .map_err(|_| Unknown)?;
        if id != self.file || current != epoch || expected != stored || verify().is_err() {
            return Err(Unknown);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod lesson_source_tests {
    use super::*;

    #[test]
    fn promotion_requires_one_accepted_lesson_and_its_own_passing_revision() {
        let good = json!({"id":"l","status":"accepted","revision":"r",
            "validation":{"status":"passed","revision":"r"}});
        let eligible = |rows: &[Value]| unique_lesson(rows, "l").is_some_and(promotion_evidence);
        assert!(eligible(std::slice::from_ref(&good)));
        assert!(!eligible(&[]));
        assert!(!eligible(&[good.clone(), good.clone()]));
        for status in ["proposed", "rejected", "revoked"] {
            let mut row = good.clone();
            row["status"] = json!(status);
            assert!(!eligible(&[row]));
        }
        for receipt in [Value::Null, json!({"status":"failed","revision":"r"}),
            json!({"status":"passed","revision":"other"})] {
            let mut row = good.clone();
            row["validation"] = receipt;
            assert!(!eligible(&[row]));
        }
        let mut empty = good;
        empty["revision"] = json!("");
        empty["validation"]["revision"] = json!("");
        assert!(!eligible(&[empty]));
    }

    #[test]
    fn lesson_source_binds_the_saved_chat_and_project_and_requires_complete_text() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(r#"
            CREATE TABLE tasks(id TEXT PRIMARY KEY, json TEXT);
            CREATE TABLE chat_history(task_id TEXT, message_id TEXT, role TEXT, text TEXT, metadata TEXT);
            CREATE TABLE history_coverage(task_id TEXT, coverage TEXT);
            INSERT INTO tasks VALUES ('source','{"id":"source","projectId":"p"}');
            INSERT INTO chat_history VALUES
              ('current','m','user','wrong','{"id":"m","role":"user"}'),
              ('source','m','assistant','full text','{"id":"m","role":"assistant"}');
        "#).unwrap();
        let lesson = json!({"sourceTaskId":"source","sourceMessageId":"m"});
        let read = || source_message(&db, "p", &lesson);
        assert_eq!(read().unwrap(), ("assistant".into(), "full text".into()));
        assert_eq!(message(&db, "source", "m").unwrap().1, "full text");
        assert_eq!(message(&db, "current", "m").unwrap().1, "wrong");
        assert!(message(&db, "other", "m").is_err());
        assert!(source_message(&db, "other", &lesson).is_err());
        let mut bound = lesson.clone();
        bound["sourceMessageSha256"] = json!(source_fingerprint("assistant", "full text"));
        assert!(source_message(&db, "p", &bound).is_ok());
        db.execute("UPDATE chat_history SET text='replacement'", []).unwrap();
        assert!(source_message(&db, "p", &bound).is_err());
        db.execute("UPDATE chat_history SET text=?1", ["prefix\0suffix"]).unwrap();
        assert!(read().is_err());
        assert!(message(&db, "source", "m").is_err(), "proposal review must reject incomplete NUL text");
        db.execute_batch(r#"UPDATE chat_history SET text='short',
            metadata='{"id":"m","role":"assistant","captureTruncated":true}'"#).unwrap();
        assert!(read().is_err());
        assert!(message(&db, "source", "m").is_err(), "truncated captures cannot authorize proposals");
        db.execute_batch(r#"UPDATE chat_history SET metadata='{"id":"other","role":"assistant"}'"#).unwrap();
        assert!(read().is_err());
    }
}
