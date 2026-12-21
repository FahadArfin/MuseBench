// The caller owns the search result and any issued cursor. The same transaction
// verifies the imported identity and reads both the rows and their page boundary.
impl OrdinarySourceRoots {
    pub(crate) fn read_imported_page(
        &self,
        id: &str,
        source: &crate::ordinary_profile::ImportedPageSource,
        deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        if !id.starts_with("import:")
            || id.len() >= 100
            || source.fingerprint.len() != 64
            || !source
                .fingerprint
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || source.offset > 1_048_576
            || source.before.is_some() && source.message_id.is_some()
            || source.message_id.is_none() && source.offset != 0
            || [&source.before, &source.message_id]
                .into_iter()
                .flatten()
                .any(|v| v.is_empty() || v.len() > 200)
        {
            return Err(ProfileError::IdentityChanged);
        }
        self.read_history_snapshot(deadline, |db| {
            check_table(db, "imported_chats", "CREATE TABLE imported_chats(id TEXT PRIMARY KEY,fingerprint TEXT NOT NULL UNIQUE,title TEXT NOT NULL,provenance TEXT NOT NULL,created_at TEXT NOT NULL)")?;
            let verified: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM imported_chats WHERE id=? AND fingerprint=?)",
                params![id,source.fingerprint], |row| row.get(0))?;
            if !verified { return Err(ReadError::Stale); }
            let total: i64 = db.query_row("SELECT count(*) FROM chat_history WHERE task_id=?", [id], |row| row.get(0))?;
            let (where_clause, parameter) = match (&source.before, &source.message_id) {
                (_, Some(message)) => ("message_id=?2", rusqlite::types::Value::Text(message.clone())),
                (before, None) => {
                    let sequence = if let Some(before) = before {
                        db.query_row("SELECT seq FROM chat_history WHERE task_id=? AND message_id=?",
                            params![id,before], |row| row.get::<_, i64>(0)).optional()?.ok_or(ReadError::Stale)?
                    } else { 9_007_199_254_740_991 };
                    ("seq<?2", rusqlite::types::Value::Integer(sequence))
                }
            };
            let mut stmt = db.prepare(&format!("SELECT {IMPORT_MESSAGE_COLUMNS} FROM chat_history WHERE task_id=?1 AND {where_clause} ORDER BY seq DESC LIMIT 11"))?;
            let mut rows = stmt.query(params![id,parameter])?;
            let mut messages = Vec::new();
            let mut before = None;
            while let Some(row) = rows.next()? {
                if messages.len()==10 {
                    before=messages.last().and_then(|m: &Value| m.get("id")).cloned();
                    break;
                }
                if Instant::now() >= deadline { return Err(ReadError::Compatibility); }
                let field = |idx| row.get_ref(idx)?.as_str().map_err(|_|ReadError::Compatibility);
                let (message_id,role,body,metadata) = (field(1)?,field(2)?,field(3)?,field(4)?);
                let info: Value = serde_json::from_str(metadata).map_err(|_|ReadError::Compatibility)?;
                if info["id"].as_str()!=Some(message_id) || info["role"].as_str()!=Some(role)
                    || !matches!(role, "user"|"assistant"|"system") || body.contains('\0') {
                    return Err(ReadError::Compatibility);
                }
                let units=body.encode_utf16().count();
                if source.offset>units || units>1_048_576 { return Err(ReadError::Compatibility); }
                let mut start=0;
                let mut at=0;
                while at<source.offset {
                    let ch=body[start..].chars().next().ok_or(ReadError::Stale)?;
                    at+=ch.len_utf16();
                    start+=ch.len_utf8();
                }
                if at!=source.offset { return Err(ReadError::Stale); }
                let mut end=body.len().min(start+2048);
                while !body.is_char_boundary(end) {end-=1;}
                let mut item=json!({"id":message_id,"role":role,"text":&body[start..end],"textLength":units,"offset":source.offset});
                for key in ["at","captureTruncated"] {
                    if let Some(value)=info.get(key) {
                        if (key=="at" && !value.is_null() && value.as_str().is_none_or(|s| s.len()>512))
                            || (key=="captureTruncated" && !value.is_boolean()) {
                            return Err(ReadError::Compatibility);
                        }
                        item[key]=value.clone();
                    }
                }
                messages.push(item);
            }
            messages.reverse();
            Ok(json!({"messages":messages,"before":before,"coverage":"imported","total":total}))
        })
    }
}

