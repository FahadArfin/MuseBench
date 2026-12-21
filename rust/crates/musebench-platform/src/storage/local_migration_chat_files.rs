//! Historical file labels and captured text are data, never permission to open
//! an external path. Only a current draft can create a recovered project file.
use super::{
    exists, fail, hash, hash_id, ident, relative_file, Budget, Connection, Result, Sha256,
    StorageError, Value, MAX_FILE, MAX_ROW,
};
use musebench_core::chat_transcript::archive::possible_credential;
use rusqlite::{params, OptionalExtension};
use sha2::Digest;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub(super) fn safe_path(path: &str) -> bool {
    relative_file(path)
        && path.encode_utf16().count() <= 1024
        && !path.chars().any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*'
            | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        && path.split('/').all(|part| {
            let name = part.to_ascii_lowercase();
            !name.starts_with('.')
                && name != "auth.json"
                && !["password", "secret", "credential", "token", "id_rsa", "id_ed25519",
                    "private_key", "private-key"].iter().any(|s| name.contains(*s))
                && ![".pem", ".key", ".p12", ".pfx", ".kdbx", ".env"]
                    .iter().any(|s| name.ends_with(*s))
        })
}

// Keep authoritative nulls and empty arrays. Omitting either field would
// allow a cached task message to supply different content on cold read.
pub(super) fn retain_history(
    original: &Value,
    retained: &mut Value,
    id: &str,
    role: &str,
) -> Result<()> {
    if original.get("files").is_none() && original.get("sources").is_none() {
        return Ok(());
    }
    if !ident(id) || original["id"] != id || original["role"] != role {
        return fail("CONFLICT");
    }
    let mut files = BTreeMap::new();
    let mut units = 0usize;
    for field in ["files", "sources"] {
        let Some(value) = original.get(field) else { continue };
        if value.is_null() {
            retained[field] = Value::Null;
            continue;
        }
        let items = value.as_array().filter(|v| v.len() <= 8).ok_or(StorageError("UNSUPPORTED"))?;
        if role != "user" && !items.is_empty() {
            return fail("UNSUPPORTED");
        }
        let mut paths = BTreeSet::new();
        for item in items {
            let path = item["path"].as_str().filter(|p| safe_path(p)).ok_or(StorageError("UNSUPPORTED"))?;
            let digest = item["hash"].as_str().filter(|s| hash_id(s)).ok_or(StorageError("CORRUPT"))?;
            if !paths.insert(path)
                || files.insert(path, digest).is_some_and(|previous| previous != digest)
            {
                return fail("CONFLICT");
            }
            let snapshot = field == "sources";
            if item.as_object().is_none_or(|o| o.len() != 2 + usize::from(snapshot)) {
                return fail("UNSUPPORTED");
            }
            if snapshot {
                let text = item["text"].as_str().ok_or(StorageError("CORRUPT"))?;
                units += item.to_string().encode_utf16().count();
                if units > 24_000 || text.contains('\0') || possible_credential(text) {
                    return fail("UNSUPPORTED");
                }
                if hash(text.as_bytes()) != digest {
                    return fail("CORRUPT");
                }
            }
        }
        retained[field] = value.clone();
    }
    Ok(())
}

// Authenticate the controller's whole file-list revision, then require an
// exact path and content digest for every requested attachment.
pub(super) struct BoundBaseline(Value);

impl BoundBaseline {
    pub(super) fn read(
        db: &Connection,
        project: &str,
        task: &str,
        budget: &Budget,
    ) -> Result<Self> {
        budget.check()?;
        if !exists(db, "baselines")? || task == "new" || !ident(task) {
            return fail("UNSUPPORTED");
        }
        let (revision, raw): (String, String) = db.query_row(
            "SELECT b.revision,b.json FROM baselines b JOIN tasks t ON t.id=b.task_id
             WHERE b.task_id=?1 AND json_extract(t.json,'$.id')=?1
               AND json_extract(t.json,'$.projectId')=?2
               AND json_extract(t.json,'$.baselineRevision')=b.revision
               AND 3=(SELECT count(*) FROM json_each(t.json) WHERE key IN ('id','projectId','baselineRevision'))
               AND length(CAST(b.json AS BLOB))<=?3
               AND NOT EXISTS(SELECT 1 FROM json_tree(b.json) WHERE typeof(key)='text'
                              GROUP BY parent,key HAVING count(*)>1)",
            params![task, project, MAX_ROW as i64],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional().map_err(|_| StorageError("CORRUPT"))?.ok_or(StorageError("UNSUPPORTED"))?;
        let value: Value = serde_json::from_str(&raw).map_err(|_| StorageError("CORRUPT"))?;
        let files = value.as_object().filter(|files| files.len() <= 4096)
            .ok_or(StorageError("UNSUPPORTED"))?;
        let mut paths: Vec<_> = files.keys().collect();
        paths.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
        let mut snapshot = Sha256::new();
        for path in paths {
            budget.check()?;
            if path.is_empty() || path.contains('\0') {
                return fail("CORRUPT");
            }
            let digest = files[path.as_str()]["hash"].as_str().filter(|id| hash_id(id))
                .ok_or(StorageError("CORRUPT"))?;
            snapshot.update(path.as_bytes());
            snapshot.update([0]);
            snapshot.update(digest.as_bytes());
            snapshot.update([0]);
        }
        if format!("{:x}", snapshot.finalize()) != revision {
            return fail("CORRUPT");
        }
        Ok(Self(value))
    }

    pub(super) fn bytes(&self, path: &str, digest: &str) -> Result<Vec<u8>> {
        if !safe_path(path) {
            return fail("UNSUPPORTED");
        }
        let item = self.0.get(path).ok_or(StorageError("UNSUPPORTED"))?;
        if item.get("object").is_some() || item["binary"] != false || item["hash"] != digest {
            return fail("CONFLICT");
        }
        let text = item["text"].as_str().ok_or(StorageError("UNSUPPORTED"))?;
        if text.len() > MAX_FILE || text.contains('\0') || possible_credential(text) {
            return fail("UNSUPPORTED");
        }
        if item.get("size").is_some_and(|v| v.as_u64() != Some(text.len() as u64))
            || hash(text.as_bytes()) != digest
        {
            return fail("CORRUPT");
        }
        Ok(text.as_bytes().to_vec())
    }
}

type VerifiedObjects = BTreeMap<String, Arc<Vec<u8>>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Omission {
    InvalidReference,
    MissingSnapshot,
    SnapshotMismatch,
    UnsafeContent,
    Limit,
}

#[derive(Clone, Default, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct JournalOmissions {
    pub(super) invalid_reference: usize,
    pub(super) missing_snapshot: usize,
    pub(super) snapshot_mismatch: usize,
    pub(super) unsafe_content: usize,
    pub(super) limit: usize,
}

impl JournalOmissions {
    pub(super) fn is_empty(&self) -> bool {
        self.invalid_reference + self.missing_snapshot + self.snapshot_mismatch
            + self.unsafe_content + self.limit == 0
    }

    fn record(&mut self, reason: Omission, count: usize) {
        let target = match reason {
            Omission::InvalidReference => &mut self.invalid_reference,
            Omission::MissingSnapshot => &mut self.missing_snapshot,
            Omission::SnapshotMismatch => &mut self.snapshot_mismatch,
            Omission::UnsafeContent => &mut self.unsafe_content,
            Omission::Limit => &mut self.limit,
        };
        *target += count;
    }
}

#[derive(Default)]
pub(super) struct JournalRecovery {
    pub(super) recovered: usize,
    pub(super) omissions: JournalOmissions,
}

impl BoundBaseline {
    // A message is restored atomically. The first failing reference explains
    // why all its attachments were left as labels.
    fn sources(&self, refs: &[Value], objects: &VerifiedObjects) -> std::result::Result<Vec<Value>, Omission> {
        let mut result = Vec::new();
        let mut paths = BTreeSet::new();
        let mut units = 0;
        for item in refs {
            let path = item["path"].as_str().filter(|s| safe_path(s)).ok_or(Omission::InvalidReference)?;
            let id = item["hash"].as_str().filter(|s| hash_id(s)).ok_or(Omission::InvalidReference)?;
            if item.as_object().is_none_or(|o| o.len() != 2) || !paths.insert(path) {
                return Err(Omission::InvalidReference);
            }
            let file = self.0.get(path).ok_or(Omission::MissingSnapshot)?;
            if file["hash"] != id || file["binary"] != false {
                return Err(Omission::SnapshotMismatch);
            }
            let text = if let Some(object) = file.get("object") {
                if object != id { return Err(Omission::SnapshotMismatch); }
                let bytes = objects.get(&format!("source-objects/{id}")).ok_or(Omission::MissingSnapshot)?;
                if bytes.len() > 96_000 { return Err(Omission::Limit); }
                if file["size"].as_u64() != Some(bytes.len() as u64) || hash(bytes.as_slice()) != id {
                    return Err(Omission::SnapshotMismatch);
                }
                let captured = std::str::from_utf8(bytes).map_err(|_| Omission::SnapshotMismatch)?;
                if file.get("text").is_some_and(|v| v != captured) { return Err(Omission::SnapshotMismatch); }
                captured
            } else {
                let captured = file["text"].as_str().ok_or(Omission::MissingSnapshot)?;
                if captured.len() > 96_000 { return Err(Omission::Limit); }
                if file.get("size").is_some_and(|v| v.as_u64() != Some(captured.len() as u64))
                    || hash(captured.as_bytes()) != id
                {
                    return Err(Omission::SnapshotMismatch);
                }
                captured
            };
            if text.contains('\0') || possible_credential(text) { return Err(Omission::UnsafeContent); }
            let mut source = item.clone();
            source["text"] = Value::String(text.to_owned());
            units += source.to_string().encode_utf16().count();
            if units > 24_000 { return Err(Omission::Limit); }
            result.push(source);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod journal_source_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn journal_sources_require_exact_complete_verified_references() {
        let content = "example content";
        let digest = hash(content.as_bytes());
        let baseline = BoundBaseline(json!({
            "note.txt": {"hash": digest, "binary": false, "text": content}
        }));
        let valid = json!({"path": "note.txt", "hash": digest});
        let missing = json!({"path": "missing.txt", "hash": digest});
        let mismatch = json!({"path": "note.txt", "hash": hash(b"different")});
        let malformed = json!({"path": "note.txt", "hash": digest, "extra": true});
        let objects = VerifiedObjects::new();
        assert_eq!(baseline.sources(&[valid.clone()], &objects).unwrap()[0]["text"], content);
        for invalid in [missing, mismatch, malformed] {
            assert!(baseline.sources(&[valid.clone(), invalid], &objects).is_err());
        }
    }

    #[test]
    fn journal_recovery_keeps_unverified_labels_without_sources() {
        use std::time::{Duration, Instant};
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL); \
            CREATE TABLE baselines(task_id TEXT PRIMARY KEY,revision TEXT NOT NULL,json TEXT NOT NULL); \
            CREATE TABLE chat_history(task_id TEXT,message_id TEXT,role TEXT,text TEXT);").unwrap();
        let content = "verified source";
        let digest = hash(content.as_bytes());
        let revision = hash(format!("note.txt\0{digest}\0").as_bytes());
        let baseline = json!({"note.txt":{"hash":digest,"binary":false,"text":content}});
        let refs = [
            json!({"path":"note.txt","hash":digest}),
            json!({"path":"missing.txt","hash":digest}),
            json!({"path":"note.txt","hash":hash(b"different")}),
            json!({"path":"note.txt","hash":digest,"extra":true}),
        ];
        let messages: Vec<Value> = refs.iter().enumerate().map(|(i, file)|
            json!({"id":format!("m{i}"),"role":"user","at":"now","text":"prompt","files":[file]})).collect();
        let task = json!({"id":"task","projectId":"project","mode":"manual",
            "baselineRevision":revision,"messages":messages});
        db.execute("INSERT INTO tasks VALUES(?1,?2)", params!["task",task.to_string()]).unwrap();
        db.execute("INSERT INTO baselines VALUES(?1,?2,?3)", params!["task",revision,baseline.to_string()]).unwrap();
        let mut history = Vec::new();
        for i in 0..4 {
            let id = format!("m{i}");
            db.execute("INSERT INTO chat_history VALUES(?1,?2,'user','prompt')", params!["task",id]).unwrap();
            history.push(("task".to_string(),id.clone(),json!({"id":id,"role":"user","at":"now"})));
        }
        let mut tasks = vec![("task".to_string(),task)];
        let mut app = json!({"task":null});
        let mut budget = Budget { deadline: Instant::now() + Duration::from_secs(5), json: 0, rows: 0 };
        let recovery = recover_journal(&db,&mut tasks,&mut app,&BTreeSet::from(["task".into()]),
            &mut history,&VerifiedObjects::new(),&mut budget).unwrap();
        assert_eq!(recovery.recovered,1);
        assert_eq!(recovery.omissions.missing_snapshot,1);
        assert_eq!(recovery.omissions.snapshot_mismatch,1);
        assert_eq!(recovery.omissions.invalid_reference,1);
        assert_eq!(history[0].2["sources"][0]["text"],content);
        for i in 1..4 {
            assert!(history[i].2.get("sources").is_none());
            assert!(tasks[0].1["messages"][i].get("sources").is_none());
            assert_eq!(tasks[0].1["messages"][i]["files"][0],refs[i]);
        }
    }

    #[test]
    fn journal_sources_reject_misbound_object_bytes() {
        let expected = b"expected";
        let digest = hash(expected);
        let baseline = BoundBaseline(json!({
            "note.txt": {"hash": digest, "binary": false, "object": digest, "size": expected.len()}
        }));
        let refs = [json!({"path": "note.txt", "hash": digest})];
        let mut objects = VerifiedObjects::new();
        objects.insert(format!("source-objects/{digest}"), Arc::new(b"replaced".to_vec()));
        assert!(baseline.sources(&refs, &objects).is_err());
        objects.insert(format!("source-objects/{digest}"), Arc::new(expected.to_vec()));
        assert!(baseline.sources(&refs, &objects).is_ok());
    }
}

// The original manual/demo journal stores file references on the task but
// omits sources. Fill read-only history and its exact cached message together.
// Never change execution state, queued prompts or draft attachments.
// A partial or unavailable baseline leaves the original labels untouched.
pub(super) fn recover_journal(
    db: &Connection,
    tasks: &mut [(String, Value)],
    app: &mut Value,
    indexed: &BTreeSet<String>,
    history: &mut [(String, String, Value)],
    objects: &VerifiedObjects,
    budget: &mut Budget,
) -> Result<JournalRecovery> {
    if history.is_empty() { return Ok(JournalRecovery::default()); }
    let mut rows = BTreeMap::new();
    for (task, id, metadata) in history {
        if metadata["role"] == "user" && metadata["id"] == id.as_str()
            && metadata.get("files").is_none() && metadata.get("sources").is_none()
            && metadata["captureTruncated"] != true
        {
            rows.insert((task.clone(), id.clone()), metadata);
        }
    }
    let selected = app["task"]["id"].as_str().map(str::to_owned);
    let mut recovery = JournalRecovery::default();
    for (task_id, task) in tasks {
        budget.check()?;
        if !indexed.contains(task_id.as_str()) || !matches!(task["mode"].as_str(), Some("manual" | "demo"))
            || !task["baselineRevision"].as_str().is_some_and(hash_id)
        {
            continue;
        }
        let selected_task = selected.as_deref() == Some(task_id.as_str());
        if selected_task && app["task"] != *task {
            return fail("CONFLICT");
        }
        let project = task["projectId"].as_str().ok_or(StorageError("CORRUPT"))?.to_owned();
        let mut task_bytes = task.to_string().len();
        let mut updated_task = false;
        let Some(messages) = task["messages"].as_array_mut().filter(|v| v.len() <= 150) else { continue };
        let mut ids = BTreeSet::new();
        if messages.iter().filter_map(|m| m["id"].as_str()).any(|id| !ids.insert(id)) {
            continue;
        }
        drop(ids);
        let mut baseline = None;
        let mut unavailable = false;
        for message in messages {
            budget.check()?;
            let Some(files) = message["files"].as_array().filter(|v| (1..=8).contains(&v.len())) else { continue };
            let Some(id) = message["id"].as_str().filter(|id| ident(id)) else { continue };
            let Some(text) = message["text"].as_str() else { continue };
            if message["role"] != "user" || message.get("sources").is_some()
                || message["contextTruncated"] == true || message["captureTruncated"] == true
            {
                continue;
            }
            let Some(meta) = rows.remove(&(task_id.clone(), id.to_owned())) else { continue };
            if !message["at"].is_string() || message["at"] != meta["at"] { continue; }
            let matches: bool = db.query_row(
                "SELECT EXISTS(SELECT 1 FROM chat_history WHERE task_id=?1
                 AND message_id=?2 AND role='user' AND text=?3)",
                params![task_id.as_str(), id, text], |row| row.get(0),
            ).map_err(|_| StorageError("CORRUPT"))?;
            if !matches { continue; }
            if unavailable {
                recovery.omissions.record(Omission::MissingSnapshot, files.len());
                continue;
            }
            if baseline.is_none() {
                match BoundBaseline::read(db, &project, task_id.as_str(), budget) {
                    Ok(value) => baseline = Some(value),
                    Err(StorageError("UNSUPPORTED")) => {
                        unavailable = true;
                        recovery.omissions.record(Omission::MissingSnapshot, files.len());
                        continue;
                    },
                    Err(error) => return Err(error),
                }
            }
            let sources = match baseline.as_ref().expect("baseline loaded").sources(files, objects) {
                Ok(sources) => sources,
                Err(reason) => {
                    recovery.omissions.record(reason, files.len());
                    continue;
                }
            };
            let mut next = meta.clone();
            next["files"] = message["files"].clone();
            next["sources"] = Value::Array(sources);
            let mut cached = (*message).clone();
            // The source list is generated solely by the verified historical
            // path/hash/text proof above, with an exact full-message match.
            cached["sources"] = next["sources"].clone();
            let bytes = next.to_string().len();
            let history_extra = bytes.saturating_sub(meta.to_string().len());
            let cache_extra = cached.to_string().len().saturating_sub(message.to_string().len());
            let extra = history_extra.checked_add(cache_extra.saturating_mul(1 + usize::from(selected_task)))
                .ok_or(StorageError("UNSUPPORTED"))?;
            let next_task_bytes = task_bytes.checked_add(cache_extra).ok_or(StorageError("UNSUPPORTED"))?;
            if bytes > 1024 * 1024 || next_task_bytes > MAX_ROW
                || extra > super::MAX_JSON.saturating_sub(budget.json)
            {
                recovery.omissions.record(Omission::Limit, files.len());
                continue;
            }
            budget.json += extra;
            task_bytes = next_task_bytes;
            recovery.recovered += files.len();
            *meta = next;
            *message = cached;
            updated_task = true;
        }
        if selected_task && updated_task { app["task"] = task.clone(); }
    }
    Ok(recovery)
}
