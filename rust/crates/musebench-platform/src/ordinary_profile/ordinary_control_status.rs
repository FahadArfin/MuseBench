// All-project metadata for app_status. Only scalar fields from admitted task records
// cross this boundary. The selected task's live state comes from the same window.
use serde_json::value::RawValue;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct StatusChat {
    id: String,
    project_id: String,
    title: Box<RawValue>,
    archived: bool,
    status: String,
}

pub(super) struct StatusChats {
    chats: Vec<StatusChat>,
    truncated: bool,
    active_runs: Vec<(String, String, String)>,
}

impl StatusChats {
    pub(super) fn merge(mut self, mut window: Value) -> Option<String> {
        let selected = window["selectedTaskId"].as_str();
        if let Some(
            status @ ("running"
            | "connected"
            | "starting"
            | "connecting"
            | "submitting"
            | "checking-permissions"),
        ) = window["runtime"]["status"].as_str()
        {
            if let Some(chat) = self
                .chats
                .iter_mut()
                .find(|c| Some(c.id.as_str()) == selected)
            {
                chat.status = status.to_owned();
            }
        }
        for held in window
            .get("heldChatActivity")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(4)
        {
            let Some(status @ ("working" | "waiting")) = held["status"].as_str() else {
                continue;
            };
            if !self.active_runs.iter().any(|(p, t, r)| {
                held["projectId"] == *p && held["taskId"] == *t && held["runId"] == *r
            }) {
                continue;
            }
            if let Some(chat) = self
                .chats
                .iter_mut()
                .find(|c| held["taskId"] == c.id && held["projectId"] == c.project_id)
            {
                chat.status = if status == "working" {
                    "running"
                } else {
                    "waiting"
                }
                .into();
            }
        }
        let fields = window.as_object_mut()?;
        fields.remove("heldChatActivity");
        fields.remove("chats");
        fields.insert("chatsScope".into(), json!("all-admitted-projects"));
        fields.insert("chatsTruncated".into(), json!(self.truncated));
        let mut raw = std::collections::BTreeMap::new();
        for (key, value) in fields {
            raw.insert(key.as_str(), serde_json::value::to_raw_value(value).ok()?);
        }
        raw.insert("chats", serde_json::value::to_raw_value(&self.chats).ok()?);
        serde_json::to_string(&raw).ok()
    }
}

fn clean_status_title(raw: &str) -> Option<Box<RawValue>> {
    use std::fmt::Write;
    let mut input = raw.strip_prefix('"')?.chars();
    let mut units = Vec::with_capacity(240);
    while units.len() < 240 {
        match input.next()? {
            '"' => break,
            '\\' => {
                let unit = match input.next()? {
                    'u' => {
                        let mut value = 0u16;
                        for _ in 0..4 {
                            value =
                                (value << 4) | u16::try_from(input.next()?.to_digit(16)?).ok()?;
                        }
                        value
                    }
                    'b' => 8,
                    'f' => 12,
                    'n' => 10,
                    'r' => 13,
                    't' => 9,
                    c @ ('"' | '/' | '\\') => c as u16,
                    _ => return None,
                };
                units.push(unit);
            }
            c => units.extend_from_slice(c.encode_utf16(&mut [0; 2])),
        }
    }
    units.truncate(240);
    // Keep JSON well-formed even where JS slice(0, 240) retains an unpaired surrogate.
    let mut out = String::from("\"");
    for point in char::decode_utf16(units) {
        match point {
            Ok(c) if c < ' ' || c == '\u{7f}' => out.push(' '),
            Ok(c @ ('"' | '\\')) => {
                out.push('\\');
                out.push(c);
            }
            Ok(c) => out.push(c),
            Err(e) => write!(out, "\\u{:04x}", e.unpaired_surrogate()).ok()?,
        }
    }
    out.push('"');
    RawValue::from_string(out).ok()
}

fn sortable_chat_timestamp(s: &str) -> bool {
    // The original uses localeCompare. For canonical ISO-UTC stamps the order matches SQLite BINARY.
    let pattern = b"0000-00-00T00:00:00.000Z";
    let bytes = s.as_bytes();
    if bytes.len() != pattern.len()
        || !bytes.iter().zip(pattern).all(|(&v, &p)| {
            if p == b'0' {
                v.is_ascii_digit()
            } else {
                v == p
            }
        })
    {
        return false;
    }
    let n = |i: usize| (bytes[i] - b'0') * 10 + bytes[i + 1] - b'0';
    let year = u32::from(n(0)) * 100 + u32::from(n(2));
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match n(5) {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days).contains(&n(8)) && n(11) < 24 && n(14) < 60 && n(17) < 60
}

impl OrdinarySourceRoots {
    #[cfg(test)]
    pub(super) fn control_status_chats(
        &self,
        project: Option<&str>,
        task: Option<&str>,
        deadline: Instant,
    ) -> Result<Option<StatusChats>, ProfileError> {
        self.control_status_with_activity(project, task, &[], deadline)
    }

    pub(super) fn control_status_with_activity(
        &self,
        project: Option<&str>,
        task: Option<&str>,
        held: &[Value],
        deadline: Instant,
    ) -> Result<Option<StatusChats>, ProfileError> {
        self.read_chat_inventory_db(deadline, |db| {
            check_table(db,"tasks","CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            let (p,t):(Option<String>,Option<String>)=db.query_row("SELECT json_extract(json,'$.activeProject.id'),json_extract(json,'$.task.id') FROM app WHERE id=1", [], |r| Ok((r.get(0)?,r.get(1)?)))?;
            if p.as_deref()!=project || t.as_deref()!=task {return Err(ReadError::Stale);}
            let (count,bytes):(i64,i64)=db.query_row("SELECT count(*),coalesce(sum(octet_length(json)),0) FROM tasks",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
            if count>25000 || bytes>512*1024*1024 {return Err(ReadError::Compatibility);}
            // Persisted summaries are the membership list produced by the original controller
            // after restoring task records. Do not surface a leftover SQLite row on its own.
            let mut members=std::collections::BTreeMap::<String,String>::new();
            let mut admitted=db.prepare("SELECT s.value->>'$.id',s.value->>'$.projectId' FROM app,json_each(app.json,'$.tasks') s WHERE app.id=1 LIMIT 25001")?;
            let mut summaries=admitted.query([])?;
            while let Some(row)=summaries.next()? {
                let id:String=row.get(0)?;
                let owner:String=row.get(1)?;
                if Instant::now()>=deadline || members.len()>=25000 || members.insert(id,owner).is_some() {return Err(ReadError::Compatibility);}
            }
            let mut stmt = db.prepare("WITH admitted(id) AS (SELECT json_extract(p.value,'$.id') FROM app,json_each(app.json,'$.projects') p WHERE app.id=1)
                SELECT t.rowid,t.id,t.json->>'$.projectId',t.json->>'$.updatedAt',
                    CASE WHEN json_type(t.json,'$.title')='text' THEN substr(t.json->'$.title',1,1450) ELSE '\"\"' END,
                    json_type(t.json,'$.archived') IS 'true'
                FROM tasks t WHERE json_valid(t.json) AND t.json->>'$.id'=t.id AND t.json->>'$.projectId' IN admitted")?;
            let mut rows=stmt.query([])?;
            let mut newest=std::collections::BTreeMap::new();
            let mut matched=0;
            let mut selected_present=task.is_none();
            while let Some(row)=rows.next()? {
                if Instant::now()>=deadline {return Err(ReadError::Compatibility);}
                let updated=row.get_ref(3)?.as_str().map_err(|_|ReadError::Compatibility)?;
                if !sortable_chat_timestamp(updated) {return Err(ReadError::Compatibility);}
                let id=row.get_ref(1)?.as_str().map_err(|_|ReadError::Compatibility)?;
                let project_id=row.get_ref(2)?.as_str().map_err(|_|ReadError::Compatibility)?;
                if [id,project_id].iter().any(|s|s.is_empty() || s.len()>4096 || s.contains('\0')) {return Err(ReadError::Compatibility);}
                if members.remove(id).as_deref()!=Some(project_id) {return Err(ReadError::Compatibility);}
                selected_present |= task==Some(id) && project==Some(project_id);
                matched+=1;
                let order=(updated.to_owned(),row.get::<_,i64>(0)?);
                if newest.len()==100 {
                    if newest.first_key_value().is_some_and(|(oldest,_)|oldest>=&order) {continue;}
                    newest.pop_first();
                }
                let title=clean_status_title(row.get_ref(4)?.as_str().map_err(|_|ReadError::Compatibility)?).ok_or(ReadError::Compatibility)?;
                newest.insert(order,StatusChat {id:id.to_owned(), project_id:project_id.to_owned(), title, archived:row.get(5)?,status:"idle".into()});
            }
            if !selected_present || !members.is_empty() {return Err(ReadError::Stale);}
            let chats:Vec<_>=newest.into_values().rev().collect();
            let mut active_runs=Vec::new();
            let mut lookup=db.prepare("SELECT count(*) FROM tasks t, json_each(t.json,'$.runs') r WHERE t.id=?1
                AND t.json->>'$.projectId'=?2 AND r.value->>'$.id'=?3 AND r.value->>'$.status' IN ('queued','working','running','waiting')")?;
            for owner in held.iter().take(4) {
                let (Some(p),Some(t),Some(r))=(owner["projectId"].as_str(),owner["taskId"].as_str(),owner["runId"].as_str()) else{continue};
                if r.is_empty() || r.len()>4096 || !chats.iter().any(|chat|chat.id==t && chat.project_id==p) {continue;}
                let present:i64=lookup.query_row(params![t,p,r], |row| row.get(0))?;
                if present==1 {active_runs.push((p.into(),t.into(),r.into()));}
            }
            Ok(StatusChats{chats,truncated:matched>100,active_runs})
        }, |value| value.chats.iter().map(|r|r.project_id.clone()).collect())
    }
}
