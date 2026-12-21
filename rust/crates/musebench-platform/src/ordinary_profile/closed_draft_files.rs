use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftFileRow {
    pub path: String,
    pub hash: String,
}

#[derive(Clone)]
pub struct DraftFilePage {
    rows: Vec<DraftFileRow>,
    pub has_more: bool,
    pub offset: usize,
    owner: (String, String),
    basis: Option<[u8; 32]>,
    epoch: u64,
}

impl DraftFilePage {
    pub fn rows(&self) -> &[DraftFileRow] {
        &self.rows
    }
}

fn draft_hash(basis: &Basis) -> Option<[u8; 32]> {
    basis
        .raw
        .as_ref()
        .map(|s| Sha256::digest(s.as_bytes()).into())
}

pub(super) fn allowed_path(path: &str) -> bool {
    !path.is_empty() && path.encode_utf16().count() <= 1024
        && !path.chars().any(|c| c.is_control() || matches!(c, ':' | '\\' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        && path.split('/').all(|p| !matches!(p.to_ascii_lowercase().as_str(),
            "" | "." | ".." | ".muse" | ".codex" | ".config" | "auth.json" | ".mcp.json"))
}

fn selected(db: &Connection, project: &str, task: &str) -> Result<()> {
    let ok: bool = db.query_row(
        "SELECT json_extract(json,'$.activeProject.id')=?1 AND json_extract(json,'$.task.id')=?2 FROM app WHERE id=1",
        params![project, task], |row| row.get(0))?;
    if ok {
        Ok(())
    } else {
        Err(Stale)
    }
}

fn saved_files(basis: &Basis) -> Result<Vec<DraftFileRow>> {
    let Some(raw) = &basis.raw else {
        return Ok(Vec::new());
    };
    if raw.len() > DRAFT_LIMIT as usize { return Err(Unsupported); }
    let draft: Value = serde_json::from_str(raw).map_err(|_| Unsupported)?;
    references(&draft)
}

pub(super) fn references(draft: &Value) -> Result<Vec<DraftFileRow>> {
    let mut seen = BTreeSet::new();
    let files: Vec<DraftFileRow> = match draft.get("files") {
        None => Vec::new(),
        Some(rows) => {
            // Reject excess entries before cloning the JSON array and allocating
            // a second set of attacker-controlled paths and hashes.
            if rows.as_array().is_none_or(|entries| entries.len() > 8) {
                return Err(Unsupported);
            }
            serde_json::from_value(rows.clone()).map_err(|_| Unsupported)?
        },
    };
    if files.len() > 8
        || files.iter().any(|f| {
            !seen.insert(f.path.as_str())
                || !allowed_path(&f.path)
                || f.hash.len() != 64
                || !f
                    .hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    {
        return Err(Unsupported);
    }
    Ok(files)
}

pub(super) fn captured_size(row: &DraftFileRow, entry: &Value) -> Result<usize> {
    let text = entry["text"].as_str().ok_or(Unsupported)?;
    if entry["hash"] != row.hash || entry["binary"] != false {
        return Err(Stale);
    }
    Ok(
        serde_json::to_string(&json!({"path":row.path,"hash":row.hash,"text":text}))
            .map_err(|_| Unsupported)?
            .encode_utf16()
            .count(),
    )
}

pub(super) fn check_page(query: &str, offset: usize) -> Result<()> {
    if offset >= 4096
        || offset % 16 != 0
        || query.encode_utf16().count() > 200
        || query.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
    {
        return Err(Unsupported);
    }
    Ok(())
}
pub(super) fn eligible_files(
    files: &Value,
    query: &str,
    saved: &[DraftFileRow],
    offset: usize,
) -> Result<(Vec<DraftFileRow>, bool)> {
    let mut eligible = Vec::new();
    for (path, file) in files.as_object().ok_or(Unsupported)? {
        let folded = path.to_lowercase();
        if !allowed_path(path)
            || !folded.contains(query)
            || saved.iter().any(|f| f.path.to_lowercase() == folded)
        {
            continue;
        }
        let Some(hash) = file["hash"].as_str() else {
            return Err(Unsupported);
        };
        let row = DraftFileRow {
            path: path.clone(),
            hash: hash.into(),
        };
        if captured_size(&row, file).is_ok_and(|n| n <= 24000) {
            eligible.push(row);
        }
    }
    eligible.sort_by(|a, b| a.path.encode_utf16().cmp(b.path.encode_utf16()));
    let has_more = eligible.len() > offset + 16;
    Ok((
        eligible.into_iter().skip(offset).take(16).collect(),
        has_more,
    ))
}

impl OrdinarySavedComposer {
    /// A reviewed paste is a real project file. Never accept a caller-supplied
    /// path, overwrite an existing file, or publish an unchecked draft reference.
    pub fn attach_paste(&mut self, stamp: u128, text: &str, deadline: Instant) -> Result<()> {
        use std::os::windows::fs::FileExt;
        let path = format!("pasted-text-{stamp}.txt");
        if text.is_empty() || text.contains('\0') || text.len() > 96_000
            || serde_json::to_string(text).map_err(|_| Unsupported)?.encode_utf16().count() > 23_500
        {
            return Err(Unsupported);
        }
        let hash = format!("{:x}", Sha256::digest(text.as_bytes()));
        let page = self.file_page(&path, 0, deadline)?;
        if !page.rows.is_empty() || Instant::now() >= deadline { return Err(Unsupported); }
        let saved = self.saved_file_rows()?;
        let cost = captured_size(
            &DraftFileRow {path: path.clone(), hash: hash.clone()},
            &json!({"text":text,"hash":hash,"binary":false}),
        )?;
        if !saved.is_empty() {
            exec_turn::draft_file_snapshot(&self.roots, &self.basis.project_root, &saved, deadline, |files, verify| {
                let mut total = cost;
                for row in &saved { total += captured_size(row, &files[&row.path])?; }
                if total > 24_000 { return Err(Unsupported); }
                verify()
            })?;
        }
        self.roots.check_project_workspace(&self.workspace)?;
        let parent = &self.workspace.held.last().ok_or(Unsupported)?.file;
        if Instant::now() >= deadline { return Err(Unsupported); }
        let file = match nt_open_shared_inner(Some(parent), &path, true, true, Some(1), true) {
            Ok(file) => file,
            Err(ProfileError::CreationFailed) => {
                // The native call may have created the entry before failing.
                self.poisoned = true;
                return Err(Unknown);
            }
            Err(_) => return Err(Unsupported),
        };
        let write = (|| -> Result<()> {
            check_regular(&file, file_identity(&file)?)?;
            let mut offset = 0;
            while offset < text.len() {
                let n = file.seek_write(&text.as_bytes()[offset..], offset as u64).map_err(|_| Unsupported)?;
                if n == 0 { return Err(Unsupported); }
                offset += n;
            }
            file.sync_all().map_err(|_| Unsupported)
        })();
        if let Err(e) = write {
            // A failed cleanup may leave a partially written project file.
            // Preserve that uncertainty instead of treating it as a simple rejection.
            if mark_delete_on_close(&file).is_err() {
                self.poisoned = true;
                return Err(Unknown);
            }
            return Err(e);
        }
        // Release the exclusive creator before the normal snapshot reader.
        // A later failure leaves the user-confirmed text file intact.
        drop(file);
        let attached = (|| {
            let page = self.file_page(&path, 0, deadline)?;
            let index = page.rows.iter().position(|r| r.path == path && r.hash == hash).ok_or(Stale)?;
            self.attach_reviewed_file(&page, index, deadline)
        })();
        // The file is already durable. Never report a clean rejection if the
        // subsequent draft attachment could not be confirmed.
        if attached.is_err() {
            self.poisoned = true;
            return Err(Unknown);
        }
        attached
    }

    pub fn saved_file_rows(&self) -> Result<Vec<DraftFileRow>> {
        saved_files(&self.basis)
    }

    pub fn file_page(
        &self,
        query: &str,
        offset: usize,
        deadline: Instant,
    ) -> Result<DraftFilePage> {
        if self.poisoned {
            return Err(Unknown);
        }
        check_page(query, offset)?;
        let (id, stamp, epoch, ()) = read_closed_db(&self.roots, deadline, |db| {
            selected(db, &self.project, &self.task)?;
            if read_basis(db, &self.project, &self.task)? != self.basis {
                return Err(Stale);
            }
            Ok(())
        })?;
        if id != self.file || stamp != self.stamp || epoch != self.epoch {
            return Err(Stale);
        }
        let saved = saved_files(&self.basis)?;
        if saved.len() >= 8 {
            return Err(Unsupported);
        }
        let query = query.trim().to_lowercase();
        exec_turn::draft_file_snapshot(
            &self.roots,
            &self.basis.project_root,
            &[],
            deadline,
            |files, verify| {
                let (eligible, has_more) = eligible_files(files, &query, &saved, offset)?;
                verify()?;
                Ok(DraftFilePage {
                    rows: eligible,
                    has_more,
                    offset,
                    owner: (self.project.clone(), self.task.clone()),
                    basis: draft_hash(&self.basis),
                    epoch: self.epoch,
                })
            },
        )
    }

    pub fn attach_reviewed_file(
        &mut self,
        page: &DraftFilePage,
        index: usize,
        deadline: Instant,
    ) -> Result<()> {
        if self.poisoned
            || page.owner.0 != self.project
            || page.owner.1 != self.task
            || page.basis != draft_hash(&self.basis)
            || page.epoch != self.epoch
        {
            return Err(Stale);
        }
        let row = page.rows.get(index).ok_or(Unsupported)?.clone();
        let mut refs = saved_files(&self.basis)?;
        if refs.len() >= 8
            || refs
                .iter()
                .any(|f| f.path.to_lowercase() == row.path.to_lowercase())
        {
            return Err(Stale);
        }
        refs.push(row.clone());
        let roots = self.roots.clone();
        let project_root = self.basis.project_root.clone();
        exec_turn::draft_file_snapshot(&roots, &project_root, &refs, deadline, |_, verify| {
            self.write(deadline,|db,basis,project,task|{
                selected(db,project,task)?;
                verify()?;
                let raw=basis.raw.as_deref().unwrap_or(r#"{"text":"","mode":"chat","files":[],"images":[],"annotations":[]}"#);
                let key=format!("{project}:{task}");
                let leaf=serde_json::to_string(&row).map_err(|_|Unsupported)?;
                let changed:String=db.query_row(
                    "SELECT json_set(json_insert(json_set(?1,'$.files',json(COALESCE(json_extract(?1,'$.files'),'[]'))),'$.files[#]',json(?2)),'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
                    params![raw,leaf], |r| r.get(0))?;
                if changed.len()>DRAFT_LIMIT as usize{return Err(Unsupported);}
                db.execute("INSERT INTO code_drafts(draft_key,json) VALUES(?1,?2) ON CONFLICT(draft_key) DO UPDATE SET json=excluded.json",params![key,changed])?;
                verify()
            })
        })
    }

    pub fn remove_saved_file(
        &mut self,
        index: usize,
        expected: &DraftFileRow,
        deadline: Instant,
    ) -> Result<()> {
        if saved_files(&self.basis)?.get(index) != Some(expected) {
            return Err(Stale);
        }
        self.write(deadline,|db,basis,project,task|{
            selected(db,project,task)?;
            let raw=basis.raw.as_deref().ok_or(Stale)?;
            let path=format!("$.files[{index}]");
            db.execute("UPDATE code_drafts SET json=json_set(json_remove(?1,?2),'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now')) WHERE draft_key=?3",
                params![raw,path,format!("{project}:{task}")])?;
            Ok(())
        })
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn draft_references_accepts_eight_distinct_valid_paths() {
    let rows: Vec<_> = (0..8).map(|n| json!({"path":format!("src/{n}.txt"),"hash":"a".repeat(64)})).collect();
    assert_eq!(references(&json!({"files": rows})).unwrap().len(), 8);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn draft_references_rejects_excess_before_decoding() {
    let malformed = json!({"files": [null, null, null, null, null, null, null, null, null]});
    assert!(references(&malformed).is_err());
    assert!(references(&json!({"files": {}})).is_err());
    assert!(references(&json!({"files": []})).unwrap().is_empty());
}
