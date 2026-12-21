use super::*;
use musebench_core::code_protocol::{
    CodeDraftSaveParamsImagesItem as DraftImage,
    CodeDraftSaveParamsImagesItemAnnotationMarksItem as Mark,
};

fn draft(basis: &Basis) -> Result<Value> {
    let v = match &basis.raw {
        Some(raw) => serde_json::from_str(raw).map_err(|_| Unsupported)?,
        None => json!({"text":"","mode":"chat","files":[],"images":[],"annotations":[]}),
    };
    images(&v)?;
    annotations(&v)?;
    Ok(v)
}

include!("closed_selected_image_blob.rs");

fn image_directory(roots: &OrdinarySourceRoots, project: &str) -> Result<ImageDirectory> {
    let scope = |parent: &DirectoryLease, name: &str| -> Result<DirectoryLease> {
        let child = match open_relative(&parent.file, name, false, false) {
            Ok(child) => child,
            Err(ProfileError::MissingEntry) => match open_relative(&parent.file, name, true, false)
            {
                Ok(child) => child,
                Err(_) => open_relative(&parent.file, name, false, false)?,
            },
            Err(e) => return Err(e.into()),
        };
        let child = DirectoryLease::from_file(child)?;
        check_parent(&parent.facts, &child.facts)?;
        Ok(child)
    };
    let base = scope(&roots.handles.directories[0], "code-images")?;
    let dir = scope(&base, &format!("{:x}", Sha256::digest(project.as_bytes())))?;
    Ok(ImageDirectory { base, dir })
}

fn ref_at<'a>(value: &'a Value, index: usize, id: &str) -> Result<&'a Value> {
    value
        .get("images")
        .and_then(Value::as_array)
        .and_then(|v| v.get(index))
        .filter(|v| v["id"] == id)
        .ok_or(Stale)
}

impl OrdinarySavedComposer {
    pub fn saved_images(&self) -> Result<Vec<DraftImage>> {
        let v = draft(&self.basis)?;
        serde_json::from_value(v.get("images").cloned().unwrap_or_else(|| json!([])))
            .map_err(|_| Unsupported)
    }

    pub fn saved_browser_annotations(&self) -> Result<Vec<Value>> {
        let v = draft(&self.basis)?;
        Ok(v.get("annotations")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }

    pub fn preview_saved_image(
        &self,
        index: usize,
        id: &str,
        original: bool,
        deadline: Instant,
    ) -> Result<image::RgbaImage> {
        if self.poisoned {
            return Err(Unknown);
        }
        let v = draft(&self.basis)?;
        let item = ref_at(&v, index, id)?;
        let base = if original {
            item.pointer("/annotation/source").unwrap_or(item)
        } else {
            item
        };
        let r = image_ref(base)?;
        let (fid, stamp, epoch, bytes) = read_closed_db(&self.roots, deadline, |db| {
            history_tools::selected(db, &self.project, &self.task)?;
            if read_basis(db, &self.project, &self.task)? != self.basis {
                return Err(Stale);
            }
            self.roots.check_project_workspace(&self.workspace)?;
            let held = hold(&self.roots, &self.project, std::slice::from_ref(&r))?.ok_or(Stale)?;
            bounded_bytes(&held._files[0], r.bytes)
        })?;
        if fid != self.file || stamp != self.stamp || epoch != self.epoch {
            return Err(Stale);
        }
        crate::image_media::decode_raster(&bytes, base["mime"].as_str().ok_or(Unsupported)?)
            .map(|v| v.into_rgba8())
            .ok_or(Unsupported)
    }

    pub fn attach_saved_image(
        &mut self,
        file: File,
        name: &str,
        live: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<()> {
        if !live() || Instant::now() >= deadline {
            return Err(Stale);
        }
        let mut value = draft(&self.basis)?;
        let selected=SelectedImageBlob::open(file,name)?;
        selected.append(&mut value)?;
        self.change_media(value,Some((selected.reference,&selected.bytes)),live,deadline)
    }

    /// Validate the entire native selection in memory before publishing any
    /// image. All references are committed in one revision of this draft.
    pub fn attach_saved_images(
        &mut self,
        files: Vec<(File, String)>,
        live: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<()> {
        let current = || live() && Instant::now() < deadline;
        if !current() { return Err(Stale); }
        let mut value = draft(&self.basis)?;
        let used = value.get("images").and_then(Value::as_array).map_or(0, Vec::len);
        if files.is_empty() || files.len() > crate::services::CODE_DRAFT_IMAGE_LIMIT.saturating_sub(used) {
            return Err(Unsupported);
        }
        let mut selection = Vec::with_capacity(files.len());
        for (file, name) in files {
            if !current() { return Err(Stale); }
            let item = SelectedImageBlob::open(file, &name)?;
            item.append(&mut value)?;
            selection.push(item);
        }
        let blobs: Vec<_> = selection.iter()
            .map(|item| (item.reference.clone(), item.bytes.as_slice()))
            .collect();
        self.change_media_batch(value, &blobs, current, deadline)
    }

    /// Only a PNG snapshot is accepted here. No path, name or MIME type is
    /// supplied by the clipboard owner.
    pub fn attach_pasted_png(
        &mut self,
        bytes: Vec<u8>,
        live: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<()> {
        if !live() || Instant::now() >= deadline {
            return Err(Stale);
        }
        let mut value = draft(&self.basis)?;
        let selected = SelectedImageBlob::validated(bytes, "Pasted screenshot.png", "image/png")?;
        selected.append(&mut value)?;
        self.change_media(value, Some((selected.reference, &selected.bytes)), live, deadline)
    }

    pub fn annotate_saved_image(
        &mut self,
        index: usize,
        id: &str,
        edits: &[Mark],
        deadline: Instant,
    ) -> Result<()> {
        let mut v = draft(&self.basis)?;
        let item = ref_at(&v, index, id)?.clone();
        let mut original = item
            .pointer("/annotation/source")
            .cloned()
            .unwrap_or_else(|| item.clone());
        original
            .as_object_mut()
            .ok_or(Unsupported)?
            .remove("annotation");
        let marks_value = serde_json::to_value(edits).map_err(|_| Unsupported)?;
        if !marks(&marks_value) {
            return Err(Unsupported);
        }
        if edits.is_empty() {
            v["images"][index] = original;
            return self.change_media(v, None, || true, deadline);
        }
        let mut raster = self.preview_saved_image(index, id, true, deadline)?;
        for pixel in raster.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let bytes = crate::image_media::composite_png(
            raster.width(),
            raster.height(),
            raster.as_raw(),
            edits,
        )
        .map_err(|_| Unsupported)?;
        let result = json!({"id":format!("{:x}",Sha256::digest(&bytes)),"mime":"image/png","bytes":bytes.len(),"name":item["name"],"annotation":{"source":original,"marks":marks_value}});
        let blob = image_ref(&result)?;
        v["images"][index] = result;
        self.change_media(v, Some((blob, &bytes)), || true, deadline)
    }

    pub fn remove_saved_image(&mut self, index: usize, id: &str, deadline: Instant) -> Result<()> {
        let mut v = draft(&self.basis)?;
        ref_at(&v, index, id)?;
        v["images"].as_array_mut().ok_or(Stale)?.remove(index);
        self.change_media(v, None, || true, deadline)
    }

    pub fn remove_saved_browser_annotation(
        &mut self,
        index: usize,
        id: &str,
        deadline: Instant,
    ) -> Result<()> {
        let mut v = draft(&self.basis)?;
        let rows = v["annotations"].as_array_mut().ok_or(Stale)?;
        if rows.get(index).is_none_or(|v| v["id"] != id) {
            return Err(Stale);
        }
        rows.remove(index);
        self.change_media(v, None, || true, deadline)
    }

    /// The snapshot is optional. The browser never receives a store handle or
    /// the user's draft. Both the image and the notes belong to one draft CAS.
    pub fn attach_browser_notes(
        &mut self,
        text: &str,
        mode: &str,
        notes: &[Value],
        jpeg: Option<&[u8]>,
        live: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<()> {
        if !live() || Instant::now() >= deadline { return Err(Stale); }
        if text.contains('\0') || text.encode_utf16().take(16_001).count() > 16_000
            || !matches!(mode, "chat" | "plan") || !(1..=20).contains(&notes.len())
        {
            return Err(Unsupported);
        }
        let mut next = draft(&self.basis)?;
        next["text"] = json!(text);
        next["mode"] = json!(mode);
        if next.get("annotations").is_none() { next["annotations"] = json!([]); }
        let rows = next["annotations"].as_array_mut().ok_or(Unsupported)?;
        for note in notes {
            let page = note["page"].as_str().ok_or(Unsupported)?;
            let url = url::Url::parse(page).map_err(|_| Unsupported)?;
            if url.query().is_some() || url.fragment().is_some() || page != url.as_str()
                || note["page"] != notes[0]["page"]
            {
                return Err(Unsupported);
            }
            rows.push(note.clone());
        }
        annotations(&next)?;
        let blob = if let Some(bytes) = jpeg {
            if crate::image_media::decode_raster(bytes, "image/jpeg").is_none() {
                return Err(Unsupported);
            }
            let id = format!("{:x}", Sha256::digest(bytes));
            let item = json!({"id":id,"mime":"image/jpeg","bytes":bytes.len(),"name":"Browser viewport.jpg"});
            let reference = image_ref(&item)?;
            if next.get("images").is_none() { next["images"] = json!([]); }
            let items = next["images"].as_array_mut().ok_or(Unsupported)?;
            if items.iter().any(|row| row["id"] == id) {
                None // The identical image is already pinned to this draft.
            } else {
                items.push(item);
                Some((reference, bytes))
            }
        } else { None };
        self.change_media(next, blob, live, deadline)
    }

    fn change_media(
        &mut self,
        next: Value,
        blob: Option<(ImageRef, &[u8])>,
        live: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<()> {
        self.change_media_batch(next, blob.as_slice(), live, deadline)
    }

    fn change_media_batch(
        &mut self,
        next: Value,
        blobs: &[(ImageRef, &[u8])],
        live: impl Fn() -> bool,
        deadline: Instant,
    ) -> Result<()> {
        use std::cell::RefCell;
        if !live() {
            return Err(Stale);
        }
        let old = images(&draft(&self.basis)?)?;
        let retained = images(&next)?;
        annotations(&next)?;
        let roots = self.roots.clone();
        let pins = RefCell::new(None);
        let mut staged = Vec::new();
        let outcome=self.write_fenced(deadline,|db,_,project,task|{
            history_tools::selected(db,project,task)?;
            if !live(){return Err(Stale);}
            let edited:String=db.query_row("SELECT json_set(?1,'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",[next.to_string()],|r|r.get(0))?;
            if edited.len()>DRAFT_LIMIT as usize{return Err(Unsupported);}
            if !blobs.is_empty() {
                let dir = image_directory(&roots, project)?;
                for (reference, bytes) in blobs {
                    if !live() { return Err(Stale); }
                    let published = store_blob_tracked(&dir.dir.file, &reference.leaf, bytes, true, || {
                        staged.push(reference.clone());
                    })?.ok_or(Stale)?;
                    dir.verify(&roots)?;
                    drop(published);
                }
            }
            *pins.borrow_mut()=hold(&roots,project,&retained)?;
            db.execute("INSERT INTO code_drafts(draft_key,json) VALUES(?,?) ON CONFLICT(draft_key) DO UPDATE SET json=excluded.json",params![format!("{project}:{task}"),edited])?;
            Ok(())
        },|| if live(){Ok(())}else{Err(Stale)});
        drop(pins);
        let release_refs = match &outcome {
            Ok(()) => old.into_iter().filter(|r| !retained.contains(r)).collect(),
            Err(Unknown) => return outcome,
            Err(_) if !staged.is_empty() => staged,
            Err(_) => return outcome,
        };
        if release_refs.is_empty() { return outcome; }
        // Only a clean source read that denies writers may retire a digest. The
        // original blob can still belong to another draft, shelf or transcript.
        let cleanup_deadline = if outcome.is_err() {
            Instant::now() + std::time::Duration::from_secs(5)
        } else { deadline };
        let cleanup = read_closed_db(&self.roots, cleanup_deadline, |db| {
            check_regular(&database_file(&self.roots, 1)?, self.file)?;
            self.roots.check_project_workspace(&self.workspace)?;
            let orphaned = unreferenced(db, &self.project, &release_refs)?;
            release(&self.roots, &self.project, orphaned)
        });
        if outcome.is_ok() && cleanup.is_err() {
            self.poisoned = true;
            return Err(Unknown);
        }
        outcome
    }
}
