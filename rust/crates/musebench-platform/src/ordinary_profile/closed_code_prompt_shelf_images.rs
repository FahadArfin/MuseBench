// Project screenshot changes are independent of the selected chat. Both the
// chooser and removal confirmation are bound to the exact held shelf.
impl OrdinarySourceRoots {
    pub(in crate::ordinary_profile) fn saved_screenshot_preview(
        &self, project: &str, image: &serde_json::Value, original: bool,
    ) -> Result<(image::RgbaImage, bool)> {
        let annotated = image.pointer("/annotation/source").is_some();
        let source = if original { image.pointer("/annotation/source").ok_or(Stale)? } else { image };
        let bytes = self.saved_screenshot_bytes(project, source).map_err(|_| Stale)?;
        let decoded = crate::image_media::decode_raster(&bytes, source["mime"].as_str().ok_or(Unsupported)?)
            .ok_or(Unsupported)?;
        let pixels = if decoded.width() > 1440 || decoded.height() > 900 {
            decoded.thumbnail(1440, 900).into_rgba8()
        } else {
            decoded.into_rgba8()
        };
        Ok((pixels, annotated))
    }
}

impl OrdinarySavedShelf {
    pub fn preview_project_image(
        &self, index: usize, id: &str, original: bool, deadline: Instant,
    ) -> Result<image::RgbaImage> {
        self.verify_project_shelf(deadline)?;
        let draft = json_value(self.stored.draft.as_deref().ok_or(Stale)?)?;
        let item = draft["images"].get(index).filter(|v| v["id"] == id).ok_or(Stale)?;
        self.decode_shelf_image(item, original, deadline)
    }

    pub fn preview_saved_image(
        &self, slot: &str, index: usize, original: bool, deadline: Instant,
    ) -> Result<(image::RgbaImage, bool)> {
        self.verify_shelf_snapshot(deadline)?;
        let (_, raw) = self.stored.entries.iter().find(|(key, _)| key == slot).ok_or(Stale)?;
        let draft = json_value(raw)?;
        let item = draft["images"].get(index).ok_or(Stale)?;
        let annotated = item.pointer("/annotation/source").is_some();
        Ok((self.decode_shelf_image(item, original, deadline)?, annotated))
    }

    fn decode_shelf_image(
        &self, item: &serde_json::Value, original: bool, deadline: Instant,
    ) -> Result<image::RgbaImage> {
        let (pixels, _) = self.roots.saved_screenshot_preview(&self.project, item, original)?;
        self.verify_shelf_snapshot(deadline)?;
        Ok(pixels)
    }

    pub fn project_image_review(&self, index: usize) -> Option<(String, bool)> {
        self.project_draft_files()?;
        let draft = json_value(self.stored.draft.as_deref()?).ok()?;
        let image = draft["images"].as_array()?.get(index)?;
        Some((image["id"].as_str()?.to_owned(), image.get("annotation").is_some()))
    }

    pub fn attach_project_image(
        &self,
        file: File,
        name: &str,
        current: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<()> {
        if !current() { return Err(Stale); }
        self.verify_project_shelf(deadline)?;
        let blob = SelectedImageBlob::open(file, name)?;
        self.change_project_image(Some(blob), None, current, deadline)
    }

    fn remove_project_image(&self, index: usize, id: &str, deadline: Instant) -> Result<()> {
        self.verify_project_shelf(deadline)?;
        self.change_project_image(None, Some((index, id)), || true, deadline)
    }

    fn change_project_image(
        &self,
        blob: Option<SelectedImageBlob>,
        removal: Option<(usize, &str)>,
        current: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<()> {
        if !current() || Instant::now() >= deadline { return Err(Stale); }
        let raw = self.stored.draft.as_deref().unwrap_or(
            r#"{"text":"","mode":"chat","files":[],"images":[],"annotations":[]}"#,
        );
        let previous = json_value(raw)?;
        let mut next = previous.clone();
        let added = match (&blob, removal) {
            (Some(image), None) => {
                image.append(&mut next)?;
                Some(next["images"].as_array().and_then(|a| a.last()).ok_or(Stale)?.to_string())
            }
            (None, Some((index, id))) => {
                let rows = next["images"].as_array_mut().ok_or(Stale)?;
                if rows.get(index).is_none_or(|r| r["id"] != id) { return Err(Stale); }
                rows.remove(index);
                None
            }
            _ => return Err(Unsupported),
        };
        check_fork_media(&next)?;
        let retained = media::images(&next)?;
        let key = key(&self.project, None);
        let read = |db: &Connection| capture(db, &self.project, self.active.as_deref(), None, deadline);
        let mut published = None;
        let mut created = false;
        let mut pinned = None;
        let result = commit_closed(
            &self.roots, self.file, &self.stamp, self.epoch, deadline,
            |db| {
                if !current() || read(db)? != self.stored { return Err(Stale); }
                self.roots.check_project_workspace(&self.workspace)?;
                // Edit only the image array and timestamp. Preserve the original
                // spelling of retained annotation coordinates and other fields.
                let edited: String = if let Some(row) = &added {
                    db.query_row(
                        "SELECT json_set(json_insert(json_set(?1,'$.images',
                         json(coalesce(json_extract(?1,'$.images'),'[]'))),'$.images[#]',json(?2)),
                         '$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
                        params![raw, row], |r| r.get(0),
                    )?
                } else {
                    let (index, _) = removal.ok_or(Stale)?;
                    db.query_row(
                        "SELECT json_set(json_remove(?1,?2),'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
                        params![raw, format!("$.images[{index}]")], |r| r.get(0),
                    )?
                };
                if edited.len() > DRAFT_LIMIT as usize { return Err(Unsupported); }
                let changed = json_value(&edited)?;
                next["updatedAt"] = changed["updatedAt"].clone();
                if changed != next || !changed["updatedAt"].is_string() { return Err(Stale); }
                if let Some(image) = &blob {
                    if !current() { return Err(Stale); }
                    let (new, handle) = image.publish(&self.roots, &self.project)?;
                    created = new;
                    published = Some(handle);
                }
                pinned = media::hold(&self.roots, &self.project, &retained)?;
                if !current() || db.execute(
                    "INSERT INTO code_drafts(draft_key,json) VALUES(?1,?2)
                     ON CONFLICT(draft_key) DO UPDATE SET json=excluded.json",
                    params![key, edited],
                )? != 1 { return Err(Stale); }
                if removal.is_some() {
                    // Check that the complete reference inventory is readable
                    // before committing. Actual cleanup uses a fresh read.
                    media::unreferenced(db, &self.project, &media::images(&previous)?)?;
                }
                let after = read(db)?;
                if after.draft.as_ref() != Some(&edited) || after.entries != self.stored.entries
                    || after.root != self.stored.root
                    || project_file_rows(db, &after)?.as_slice() != self.project_draft_files().ok_or(Stale)?
                {
                    return Err(Stale);
                }
                Ok(after)
            },
            || {
                if !current() { return Err(Stale); }
                self.roots.check_project_workspace(&self.workspace)?;
                Ok(())
            },
        );
        drop(published);
        let (after, epoch) = match result {
            Ok(committed) => committed,
            Err(Unknown) => return Err(Unknown),
            Err(error) => {
                drop(pinned);
                if created {
                    // Only the newly published digest is eligible for rollback.
                    // A shared or uncertain image is retained.
                    read_closed_db(&self.roots, deadline, |db| {
                        check_regular(&database_file(&self.roots, 1)?, self.file)?;
                        self.roots.check_project_workspace(&self.workspace)?;
                        if read(db)? != self.stored { return Err(Stale); }
                        blob.as_ref().ok_or(Stale)?.discard_unreferenced(db, &self.roots, &self.project)
                    }).map_err(|_| Unknown)?;
                }
                return Err(error);
            }
        };
        // Defer any retirement until a clean deny-write read confirms the
        // commit. Check drafts, saved prompts, tasks and history again.
        let (file, _, observed, ()) = read_closed_db(&self.roots, deadline, |db| {
            check_regular(&database_file(&self.roots, 1)?, self.file)?;
            self.roots.check_project_workspace(&self.workspace)?;
            if self.roots.handles.code_write_epoch.load(Ordering::Acquire) != epoch
                || read(db)? != after
            {
                return Err(Unknown);
            }
            if removal.is_some() {
                release_removed_images(db, &self.roots, &self.project, &previous, &next)?;
            }
            Ok(())
        }).map_err(|_| Unknown)?;
        drop(pinned);
        if file != self.file || observed != epoch { return Err(Unknown); }
        Ok(())
    }
}
