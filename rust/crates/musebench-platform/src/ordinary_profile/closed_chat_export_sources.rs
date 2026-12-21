// A historical user message may retain a path and hash without a sources
// field. Only the same task's original, inline baseline can fill that gap.
// Never consult the live project, object directory, another chat or a URL.
type SourceCache = BTreeMap<String, (String, Arc<Zeroizing<String>>)>;

struct SavedSources<'a> {
    db: &'a Connection,
    task: &'a str,
    files: Option<SourceCache>,
}

fn source_digest(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

impl SavedSources<'_> {
    fn read(&self, deadline: Instant) -> Result<SourceCache> {
        let mut files = BTreeMap::new();
        let saved: Option<(String, String)> = self.db.query_row(
            "SELECT b.revision,b.json FROM baselines b JOIN tasks t ON t.id=b.task_id
             WHERE b.task_id=?1 AND t.json->>'$.id'=?1
               AND t.json->>'$.baselineRevision'=b.revision AND octet_length(b.revision)=64
               AND 1=(SELECT count(*) FROM json_each(t.json) WHERE key='baselineRevision')
               AND octet_length(b.json)<=2097152 AND json_valid(b.json)
               AND NOT EXISTS(SELECT 1 FROM json_tree(b.json) WHERE typeof(key)='text'
                              GROUP BY parent,key HAVING count(*)>1)",
            [self.task], |r| Ok((r.get(0)?,r.get(1)?)),
        ).optional()?;
        let Some((revision, raw)) = saved else { return Ok(files); };
        if !source_digest(&revision) { return Ok(files); }
        let raw = Zeroizing::new(raw);
        let Ok(Value::Object(rows)) = serde_json::from_str::<Value>(&raw) else { return Ok(files); };
        if rows.len() > 4096 { return Ok(files); }
        // Same UTF-16 key order and NUL-delimited digest as the controller's
        // source snapshots. A changed or partial baseline contributes nothing.
        let mut rows: Vec<_> = rows.into_iter().collect();
        rows.sort_unstable_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
        let mut snapshot = Sha256::new();
        for (path, mut row) in rows {
            if Instant::now() >= deadline { return Err(Unsupported); }
            let Some(hash) = row["hash"].as_str().filter(|s| source_digest(s)) else {
                return Ok(BTreeMap::new());
            };
            if path.is_empty() || path.contains('\0') { return Ok(BTreeMap::new()); }
            snapshot.update(path.as_bytes());
            snapshot.update([0]);
            snapshot.update(hash.as_bytes());
            snapshot.update([0]);
            if row["binary"] != false || !safe_source(&path) || label(&path).is_none()
                || row.get("object").is_some_and(|object| object != hash)
            { continue; }
            let hash = hash.to_owned();
            let Some(Value::String(text)) = row.as_object_mut().and_then(|map| map.remove("text"))
                else { continue; };
            let text = Zeroizing::new(text);
            if text.contains('\0') || text.len() > 96 * 1024
                || row["size"].as_u64() != Some(text.len() as u64)
                || format!("{:x}", Sha256::digest(text.as_bytes())) != hash
            { continue; }
            files.insert(path, (hash, Arc::new(text)));
        }
        if format!("{:x}", snapshot.finalize()) != revision { files.clear(); }
        Ok(files)
    }

    fn matching(&mut self, path: &str, hash: &str, deadline: Instant) -> Result<Option<Arc<Zeroizing<String>>>> {
        if self.files.is_none() { self.files = Some(self.read(deadline)?); }
        Ok(self.files.as_ref().and_then(|files| files.get(path))
            .filter(|(stored, _)| stored == hash).map(|(_, text)| text.clone()))
    }
}
