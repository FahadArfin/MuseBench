// A page belongs to this exact held shelf. The UI can only select an index
// from it. A path supplied by a caller never becomes filesystem authority.
struct ShelfFilePage {
    rows: Vec<DraftFileRow>,
    offset: usize,
    more: bool,
}

fn project_file_rows(db: &Connection, stored: &Stored) -> Result<Vec<DraftFileRow>> {
    let reserved: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks WHERE id='new')", [], |r| r.get(0),
    )?;
    if reserved || stored.staged {
        return Err(Unsupported);
    }
    let Some(raw) = stored.draft.as_deref() else { return Ok(Vec::new()) };
    let duplicate: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM json_tree(?1) WHERE typeof(key)='text'
         GROUP BY parent,key HAVING count(*)>1)", [raw], |r| r.get(0),
    )?;
    let draft = json_value(raw)?;
    if duplicate || !draft.as_object().is_some_and(|o| o.keys().all(|k| matches!(
        k.as_str(), "text" | "mode" | "files" | "images" | "annotations" | "updatedAt"
    ))) || draft.get("updatedAt").is_some_and(|v| !v.is_string()) {
        return Err(Unsupported);
    }
    display(raw)?;
    check_fork_media(&draft)?;
    draft_files::references(&draft)
}

impl OrdinarySavedShelf {
    pub fn project_draft_files(&self) -> Option<&[DraftFileRow]> {
        self.project_files.as_deref()
    }

    pub fn reviewed_project_files(&self) -> Option<(&[DraftFileRow], usize, bool)> {
        self.file_page.as_ref().map(|p| (p.rows.as_slice(), p.offset, p.more))
    }

    fn verify_project_shelf(&self, deadline: Instant) -> Result<()> {
        if self.owner.is_some() || self.project_files.is_none() {
            return Err(Unsupported);
        }
        self.verify_shelf_snapshot(deadline)
    }

    fn verify_shelf_snapshot(&self, deadline: Instant) -> Result<()> {
        self.roots.check_project_workspace(&self.workspace)?;
        let (file, stamp, epoch, current) = read_closed_db(&self.roots, deadline, |db| {
            capture(db, &self.project, self.active.as_deref(), self.owner.as_deref(), deadline)
        })?;
        if file != self.file || stamp != self.stamp || epoch != self.epoch || current != self.stored {
            return Err(Stale);
        }
        Ok(())
    }

    pub fn find_project_files(&mut self, query: &str, offset: usize, deadline: Instant) -> Result<()> {
        self.file_page = None;
        draft_files::check_page(query, offset)?;
        self.verify_project_shelf(deadline)?;
        let saved = self.project_draft_files().filter(|r| r.len() < 8).ok_or(Unsupported)?;
        let query = query.trim().to_lowercase();
        let page = exec_turn::draft_file_snapshot(
            &self.roots, &self.stored.root, &[], deadline, |files, verify| {
                let mut remaining = 24_000usize;
                for row in saved {
                    let size = draft_files::captured_size(row, &files[&row.path])?;
                    remaining = remaining.checked_sub(size).ok_or(Unsupported)?;
                }
                // Filter before pagination so all displayed choices fit the
                // combined context limit with the existing references.
                let mut available = files.clone();
                available.as_object_mut().ok_or(Unsupported)?.retain(|path, item| {
                    let Some(hash) = item["hash"].as_str() else { return false };
                    let row = DraftFileRow { path: path.clone(), hash: hash.to_owned() };
                    draft_files::captured_size(&row, item).is_ok_and(|n| n <= remaining)
                });
                let (rows, more) = draft_files::eligible_files(&available, &query, saved, offset)?;
                verify()?;
                Ok(ShelfFilePage { rows, offset, more })
            },
        )?;
        self.verify_project_shelf(deadline)?;
        self.file_page = Some(page);
        Ok(())
    }

    fn change_project_file(
        &self, index: usize, expected: &DraftFileRow, attach: bool, deadline: Instant,
    ) -> Result<()> {
        self.verify_project_shelf(deadline)?;
        let mut files = self.project_draft_files().ok_or(Unsupported)?.to_vec();
        if attach {
            let row = self.file_page.as_ref().and_then(|page| page.rows.get(index)).ok_or(Stale)?;
            if row != expected || files.len() >= 8
                || files.iter().any(|f| f.path.to_lowercase() == row.path.to_lowercase())
            {
                return Err(Stale);
            }
            files.push(row.clone());
        } else {
            if files.get(index) != Some(expected) { return Err(Stale); }
            files.remove(index);
        }
        let raw = self.stored.draft.as_deref().unwrap_or(
            r#"{"text":"","mode":"chat","files":[],"images":[],"annotations":[]}"#,
        );
        let draft = json_value(raw)?;
        let held = media::hold(&self.roots, &self.project, &media::images(&draft)?)?;
        let key = key(&self.project, None);
        let encoded = serde_json::to_string(&files).map_err(|_| Unsupported)?;
        let read = |db: &Connection| capture(db, &self.project, self.active.as_deref(), None, deadline);
        let update = |verify: &dyn Fn() -> Result<()>| {
            let (after, epoch) = commit_closed(
                &self.roots, self.file, &self.stamp, self.epoch, deadline,
                |db| {
                    if read(db)? != self.stored { return Err(Stale); }
                    let changed: String = db.query_row(
                        "SELECT json_set(?1,'$.files',json(?2),'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
                        params![raw, encoded], |r| r.get(0),
                    )?;
                    if changed.len() > DRAFT_LIMIT as usize { return Err(Unsupported); }
                    if db.execute(
                        "INSERT INTO code_drafts(draft_key,json) VALUES(?1,?2)
                         ON CONFLICT(draft_key) DO UPDATE SET json=excluded.json",
                        params![key, changed],
                    )? != 1 { return Err(Stale); }
                    let after = read(db)?;
                    if after.draft.as_ref() != Some(&changed) || after.entries != self.stored.entries
                        || after.root != self.stored.root || project_file_rows(db, &after)? != files
                    {
                        return Err(Stale);
                    }
                    Ok(after)
                },
                || {
                    self.roots.check_project_workspace(&self.workspace)?;
                    verify()
                },
            )?;
            let (file, _, current, observed) = read_closed_db(&self.roots, deadline, |db| {
                self.roots.check_project_workspace(&self.workspace)?;
                read(db)
            }).map_err(|_| Unknown)?;
            if file != self.file || current != epoch || observed != after { return Err(Unknown); }
            Ok(())
        };
        let result = if !attach {
            // Detaching changes only the reviewed reference. Preserve every
            // remaining hash verbatim even if other files also went missing.
            update(&|| Ok(()))
        } else {
            exec_turn::draft_file_snapshot(
                &self.roots, &self.stored.root, &files, deadline, |_, verify| update(verify),
            )
        };
        drop(held);
        result
    }
}
