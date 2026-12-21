impl OrdinaryCheckpointReview {
    pub fn checkpoint_revision(&self) -> &str {
        // The metadata reader accepts only the digest of the saved file map.
        self.saved["revision"].as_str().unwrap_or_default()
    }

    // A fresh workspace capture has a digest for every text file, but the
    // object may not have been published yet. Read only a captured name, under
    // the held workspace, without populating the object store during review.
    fn current_text_row(&self, path: &str, row: &Value, deadline: Instant) -> Result<Value> {
        if row["binary"] != false || !path_allowed(path) || Instant::now() >= deadline {
            return Err(Unsupported);
        }
        let hash = hex(&row["hash"])?;
        let text = if let Some(text) = row["text"].as_str() {
            text.to_owned()
        } else {
            let mut parent = navigation::project_document_root(
                &self.source.roots,
                &self.source.workspace,
            )?;
            let mut parts = path.split('/');
            let name = parts.next_back().ok_or(Unsupported)?;
            for part in parts {
                if Instant::now() >= deadline {
                    return Err(Stale);
                }
                parent = optional_leaf(&parent, part, false)?.ok_or(Stale)?;
            }
            let file = optional_leaf(&parent, name, true)?.ok_or(Stale)?;
            String::from_utf8(bounded_bytes(&file, 2 * 1024 * 1024)?).map_err(|_| Stale)?
        };
        if text.contains('\0')
            || row["size"] != text.len()
            || format!("{:x}", Sha256::digest(text.as_bytes())) != hash
        {
            return Err(Stale);
        }
        Ok(json!({"binary":false, "hash":hash, "text":text}))
    }

    /// The old side is the workspace that would be overwritten. The new side
    /// is the checkpoint. Never accept a caller-supplied file name or digest.
    pub fn read_text_page(
        &self,
        index: usize,
        view: SavedReportView,
        page: usize,
        full: bool,
        deadline: Instant,
    ) -> Result<(String, usize, Option<(u64, u64, bool, usize)>)> {
        let chosen = self.paths.get(index).filter(|p| p.restorable).ok_or(Unsupported)?;
        let src = &self.source;
        src.current(deadline)?;
        context::reviewer_snapshot(&src.roots, &self.folder, deadline, None, |current, rev, verify| {
            if self.revision != rev {
                return Err(Stale);
            }
            let paths = change_paths(current, &self.saved["files"])?;
            let entry = paths.get(index).filter(|p| {
                p.restorable && p.path == chosen.path && p.change == chosen.change
            }).ok_or(Stale)?;
            let left = current.get(&entry.path);
            let right = self.saved["files"].get(&entry.path);
            let inline = if view == SavedReportView::After {
                None
            } else {
                left.map(|row| self.current_text_row(&entry.path, row, deadline)).transpose()?
            };
            let content = reports::project_file_content(
                &src.roots, inline.as_ref().or(left), right, view, page, deadline,
            )?;
            let result = match content {
                SavedReportContent::Comparison { before, after } if before.is_empty() && after.is_empty() => {
                    let message = if left.is_none() {
                        "Restoring creates an empty file."
                    } else {
                        "Restoring deletes the empty file."
                    };
                    (message.to_owned(), 1, None)
                }
                SavedReportContent::Comparison { before, after } => {
                    OrdinarySavedReports::diff_page(&before, &after, page, full)
                }
                SavedReportContent::TextPage { text, pages } => (text, pages, None),
                SavedReportContent::Message(message) => (message, 1, None),
            };
            if page >= result.1 || Instant::now() >= deadline {
                return Err(Stale);
            }
            let (file, stamp, epoch, ()) = read_closed_db(&src.roots, deadline, |db| {
                let raw = src.scoped_rows(db)?;
                if raw != src.rows || metadata(db, &src.task, &self.id)? != self.saved {
                    return Err(Stale);
                }
                idle(&src.roots, db, &raw)
            })?;
            if file != src.file || stamp != src.stamp || epoch != src.epoch {
                return Err(Stale);
            }
            src.roots.check_project_workspace(&src.workspace)?;
            verify()?;
            Ok(result)
        })
    }
}
