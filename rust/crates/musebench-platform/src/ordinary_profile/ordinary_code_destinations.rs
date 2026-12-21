// Home and Projects use the same read transaction as the project sidebar.
// The recent five span projects and ignore pins. No message bodies enter this projection.
impl OrdinarySourceRoots {
    pub(crate) fn read_code_destinations(
        &self, query: &str, offset: usize, revision: Option<&str>, deadline: Instant,
    ) -> Result<Option<Value>, ProfileError> {
        const PAGE: usize = 48;
        let end = code_destination_page_end(query, offset, revision, PAGE)?;
        let needle = query.trim().to_lowercase();
        self.read_projected_bootstrap_db(deadline, |db| {
            use sha2::{Digest, Sha256};
            use std::collections::{BTreeMap, BTreeSet};
            check_table(db, "tasks", "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")?;
            let mut digest = Sha256::new();
            digest.update(needle.as_bytes());
            let mut folders = Vec::new();
            let mut lookup = BTreeMap::new();
            let mut statement = db.prepare(
                "SELECT p.id,json_extract(p.json,'$.name'),json_extract(p.json,'$.root'),
                         json_extract(p.json,'$.id')=p.id AND json_extract(entry.value,'$.root')=json_extract(p.json,'$.root')
                 FROM app,json_each(app.json,'$.projects') entry
                 LEFT JOIN projects p ON p.id=json_extract(entry.value,'$.id') AND length(CAST(p.json AS BLOB))<=524288
                 WHERE app.id=1 AND length(CAST(app.json AS BLOB))<=16777216 ORDER BY CAST(entry.key AS INTEGER)")?;
            let mut rows = statement.query([])?;
            while let Some(row) = rows.next()? {
                if Instant::now() >= deadline || folders.len() >= 25000 { return Err(ReadError::Compatibility); }
                let id: String = row.get(0)?;
                let name: String = row.get(1)?;
                let root: String = row.get(2)?;
                if !row.get::<_, bool>(3)? || id.is_empty() || id.len() > 800 || id.contains('\0')
                    || name.len() > 4096 || root.encode_utf16().count() > MAX_PATH_UNITS
                    || lookup.insert(id.clone(), folders.len()).is_some() {
                    return Err(ReadError::Stale);
                }
                for s in [&id, &name, &root] {
                    digest.update((s.len() as u64).to_le_bytes());
                    digest.update(s.as_bytes());
                }
                folders.push((id, name, 0usize));
            }
            let mut seen = BTreeSet::new();
            let mut recent = Vec::with_capacity(5);
            let mut tasks = db.prepare(
                "SELECT t.id,json_extract(t.json,'$.projectId'),json_extract(t.json,'$.title'),json_extract(t.json,'$.updatedAt'),
                         json_extract(t.json,'$.id')=t.id AND json_extract(t.json,'$.projectId')=json_extract(entry.value,'$.projectId')
                         AND json_extract(t.json,'$.updatedAt') IS json_extract(entry.value,'$.updatedAt')
                         AND json_extract(t.json,'$.title') IS json_extract(entry.value,'$.title')
                         AND coalesce(json_extract(t.json,'$.archived'),0)=0
                 FROM app,json_each(app.json,'$.tasks') entry
                 LEFT JOIN tasks t ON t.id=json_extract(entry.value,'$.id') AND length(CAST(t.json AS BLOB))<=16777216
                 WHERE app.id=1 AND length(CAST(app.json AS BLOB))<=16777216
                   AND coalesce(json_extract(entry.value,'$.archived'),0)=0
                 ORDER BY json_extract(entry.value,'$.updatedAt') DESC,CAST(entry.key AS INTEGER)")?;
            let mut rows = tasks.query([])?;
            while let Some(row) = rows.next()? {
                if Instant::now() >= deadline || seen.len() >= 100000 { return Err(ReadError::Compatibility); }
                let id: String = row.get(0)?;
                let project: String = row.get(1)?;
                let title: String = row.get(2)?;
                let updated: String = row.get(3)?;
                let index = *lookup.get(&project).ok_or(ReadError::Stale)?;
                if !row.get::<_, bool>(4)? || id.is_empty() || id.contains('\0') || id.len() > 800
                    || title.len() > 4096 || updated.len() > 128 || !seen.insert(id.clone()) {
                    return Err(ReadError::Stale);
                }
                let (_, name, count) = &mut folders[index];
                *count += 1;
                if recent.len() < 5 {
                    recent.push(json!({"id":id,"title":title,"project":project,"name":name,"updated":updated}));
                }
            }
            let mut total = 0usize;
            let mut projects = Vec::new();
            for (id, name, count) in folders {
                digest.update((count as u64).to_le_bytes());
                if !name.to_lowercase().contains(&needle) { continue; }
                if (offset..end).contains(&total) {
                    projects.push(json!({"id":id,"name":name,"count":count}));
                }
                total += 1;
            }
            let current = format!("{:x}", digest.finalize());
            if revision.is_some_and(|r| r != current) || offset > 0 && offset >= total {
                return Err(ReadError::Stale);
            }
            Ok(json!({"recent":recent,"projects":projects,"total":total,"start":offset,"revision":current}))
        }, |out, db| {
            let mut ids = sidebar_project_ids(out, db)?;
            for recent in out["recent"].as_array().ok_or(ReadError::Compatibility)? {
                ids.push(sidebar_id(&recent["project"])?);
            }
            Ok(ids)
        })
    }
}


fn code_destination_page_end(
    query: &str, offset: usize, revision: Option<&str>, page: usize,
) -> Result<usize, ProfileError> {
    if query.encode_utf16().count() > 200 || query.contains('\0') || page == 0
        || !offset.is_multiple_of(page) || offset > 0 && revision.is_none()
    {
        return Err(ProfileError::InvalidRequest);
    }
    offset.checked_add(page).ok_or(ProfileError::InvalidRequest)
}

#[cfg(test)]
#[test]
fn code_destination_page_rejects_extreme_offsets_before_database_access() {
    assert_eq!(code_destination_page_end("", 0, None, 48).unwrap(), 48);
    assert_eq!(code_destination_page_end("", 48, Some("revision"), 48).unwrap(), 96);
    let aligned_max = usize::MAX - usize::MAX % 48;
    for offset in [1, usize::MAX, aligned_max] {
        assert!(code_destination_page_end("", offset, Some("revision"), 48).is_err());
    }
    assert!(code_destination_page_end("", 48, None, 48).is_err());
    assert!(code_destination_page_end("", 0, None, 0).is_err());
    assert!(code_destination_page_end(&"😀".repeat(101), 0, None, 48).is_err());
    assert!(code_destination_page_end("a\0b", 0, None, 48).is_err());
}
