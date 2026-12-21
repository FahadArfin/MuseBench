use super::*;
use draft_files::DraftFileRow;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Evidence {
    item: String,
    revision: u64,
    root: String,
    workspace: Option<String>,
    original: Vec<DraftFileRow>,
    choices: Vec<DraftFileRow>,
    sizes: BTreeMap<String, usize>,
    notes: Vec<(String, String, bool)>,
    note_overheads: Vec<usize>,
    screenshots: Vec<String>,
}

pub(super) fn reject_duplicate_keys(db: &Connection, raw: &str) -> Result<()> {
    // SQLite paths select the first key while serde_json keeps the last.
    let ambiguous: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM json_tree(?1) WHERE typeof(key)='text'
         GROUP BY parent,key HAVING count(*)>1)", [raw], |r| r.get(0),
    )?;
    if ambiguous { return Err(Unsupported); }
    Ok(())
}

// Text-only projection of the exact saved row. Existing validators bound and
// validate the complete file-reference and annotation shapes; do not open the
// referenced files or follow the saved page URLs.
pub(super) fn retained_text(prompt: &Value) -> Result<(Vec<String>, Vec<String>)> {
    let files=draft_files::references(prompt)?.into_iter().map(|f|f.path).collect();
    let _ = PromptMedia::read(prompt)?;
    let mut notes=Vec::new();
    for row in prompt["annotations"].as_array().into_iter().flatten() {
        let page=row["page"].as_str().ok_or(Unsupported)?;
        let tag=row["target"]["tag"].as_str().ok_or(Unsupported)?;
        let selector=row["target"]["selector"].as_str().ok_or(Unsupported)?;
        let note=row["note"].as_str().ok_or(Unsupported)?;
        let styles=row.get("styleChanges").filter(|v|v.as_object().is_some_and(|m|!m.is_empty()))
            .map(|v|format!("\nRequested styles: {v}")).unwrap_or_default();
        notes.push(format!("Page: {page}\nTarget: {tag} · {selector}\nNote: {note}{styles}"));
    }
    Ok((files,notes))
}

fn target(task: &Value, item: &str) -> Result<(usize, u64)> {
    let rows = items(task)?;
    if task["mode"] != "muse"
        || task["archived"] == true
        || task["queuePaused"] != true
        || task["queueHold"] != true
        || rows.iter().any(|r| r.delivery == "sending")
    {
        return Err(Stale);
    }
    let i = rows
        .iter()
        .position(|r| r.id == item && r.editable)
        .ok_or(Stale)?;
    let prompt = &task["promptQueue"][i];
    // A workflow, handoff or prepared digest can bind its own copy of the
    // context. Do not reinterpret that payload as a plain file reference.
    if !prompt.as_object().is_some_and(|obj| {
        obj.keys().all(|k| {
            matches!(
                k.as_str(),
                "id" | "mode"
                    | "revision"
                    | "text"
                    | "at"
                    | "updatedAt"
                    | "runOptions"
                    | "delivery"
                    | "requiredChecks"
                    | "files"
                    | "images"
                    | "annotations"
            )
        })
    }) || !options(&prompt["runOptions"])
        || prompt.get("delivery").is_some_and(|v| v != "ready")
        || prompt
            .get("requiredChecks")
            .is_some_and(|v| !v.as_array().is_some_and(Vec::is_empty))
        || (rows[i].files == 0 && rows[i].annotations == 0 && rows[i].images == 0)
    {
        return Err(Unsupported);
    }
    Ok((i, rows[i].revision))
}

impl SavedQueue {
    /// A refresh can renew a database stamp, but must never transfer pending
    /// edits to a different queue row, draft or project snapshot.
    pub fn same_prompt_review(&self, refreshed: &Self, item: &str) -> bool {
        self.owner.file == refreshed.owner.file
            && self.workspace.is_some() && self.workspace == refreshed.workspace
            && self.project == refreshed.project
            && self.task == refreshed.task
            && self.record_hash == refreshed.record_hash
            && self.draft_hash == refreshed.draft_hash
            && refreshed.editable_task && refreshed.held
            && self.attachment_review.as_ref().is_some_and(|e| e.item == item)
            && self.attachment_review == refreshed.attachment_review
    }
    pub fn review_prompt_attachments(
        &mut self,
        profile: Arc<OrdinaryProfile>,
        item: &str,
        deadline: Instant,
    ) -> Result<()> {
        self.attachment_review = None;
        if !self.editable_task || !self.held || self.handoff.is_some() {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, (before, draft)) = read_closed_db(&roots, deadline, |db| {
            let before = review_queue_edit(db,
                Some(&self.project),
                Some(&self.task),
                &self.project,
                &self.task,
                &self.updated,
            )?;
            reject_duplicate_keys(db, &before.task_raw)?;
            Ok((before, draft_row(db, &self.project, &self.task)?))
        })?;
        self.check_turn_review(
            &self.project,
            &self.task,
            file,
            &stamp,
            epoch,
            &before.task_raw,
            draft.as_deref(),
        )?;
        let (i, revision) = target(&before.record, item)?;
        let prompt = &before.record["promptQueue"][i];
        let original = draft_files::references(prompt)?;
        let media = PromptMedia::read(prompt)?;
        let screenshots = media.images.as_array().ok_or(Unsupported)?.iter().map(|image| {
            let name = image["name"].as_str().ok_or(Unsupported)?;
            let marks = image["annotation"]["marks"].as_array().map_or(0, Vec::len);
            Ok(if marks == 0 { name.to_owned() } else { format!("{name} · {marks} image marks") })
        }).collect::<Result<Vec<_>>>()?;
        // Count the persisted targets and styles, including escaping, rather
        // than the normalized labels shown in the editor.
        let note_overheads = prompt["annotations"].as_array().into_iter().flatten()
            .map(|a| a.to_string().encode_utf16().count() - a["note"].to_string().encode_utf16().count())
            .collect();
        let notes = media
            .annotations
            .as_array()
            .ok_or(Unsupported)?
            .iter()
            .map(|row| {
                let label = format!(
                    "{} · {} · {}{}",
                    row["page"].as_str().ok_or(Unsupported)?,
                    row["target"]["tag"].as_str().ok_or(Unsupported)?,
                    row["target"]["selector"].as_str().ok_or(Unsupported)?,
                    row["styleChanges"].as_object().filter(|styles| !styles.is_empty())
                        .map(|styles| format!("\nRequested styles · {}", styles.iter()
                            .map(|(key, value)| format!("{key} = {value}"))
                            .collect::<Vec<_>>().join(" · "))).unwrap_or_default()
                );
                Ok((
                    label,
                    row["note"].as_str().ok_or(Unsupported)?.to_owned(),
                    row["styleChanges"]
                        .as_object()
                        .is_some_and(|s| !s.is_empty()),
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let root = roots.hold_project_workspace(&before.root)?;
        self.check_workspace(&roots, &root)?;
        let mut choices = Vec::new();
        let mut sizes = BTreeMap::new();
        let workspace = if original.is_empty() {
            None
        } else {
            let src = source::SourceCapture::open(&roots, &before.root, deadline)?;
            for (path, entry) in src.files_json.as_object().ok_or(Unsupported)? {
                if !draft_files::allowed_path(path) {
                    continue;
                }
                let file = DraftFileRow {
                    path: path.clone(),
                    hash: entry["hash"].as_str().ok_or(Unsupported)?.into(),
                };
                if let Some(size) = draft_files::captured_size(&file, entry).ok().filter(|n| *n <= 24000) {
                    sizes.insert(path.clone(), size);
                    choices.push(file);
                }
            }
            choices.sort_by(|a, b| a.path.encode_utf16().cmp(b.path.encode_utf16()));
            src.verify(&roots, deadline)?;
            Some(src.revision)
        };
        let (last, version, generation, ()) = read_closed_db(&roots, deadline, |_| Ok(()))?;
        self.check_workspace(&roots, &root)?;
        if self.owner != TaskReviewStamp::from(last, generation, &version) {
            return Err(Stale);
        }
        self.attachment_review = Some(Arc::new(Evidence {
            item: item.into(),
            revision,
            root: before.root,
            workspace,
            original,
            choices,
            sizes,
            notes,
            note_overheads,
            screenshots,
        }));
        Ok(())
    }
    pub fn reviewed_prompt_attachments(
        &self,
        item: &str,
    ) -> Option<(&[DraftFileRow], &[DraftFileRow], &[(String, String, bool)])> {
        let r = self
            .attachment_review
            .as_deref()
            .filter(|r| r.item == item)?;
        Some((&r.original, &r.choices, &r.notes))
    }
    pub fn reviewed_prompt_screenshots(&self, item: &str) -> Option<&[String]> {
        self.attachment_review.as_deref().filter(|r| r.item == item)
            .map(|e| e.screenshots.as_slice())
    }
    pub fn reviewed_prompt_sizes(&self, item: &str) -> Option<(&BTreeMap<String, usize>, &[usize])> {
        let r = self.attachment_review.as_deref().filter(|r| r.item == item)?;
        Some((&r.sizes, &r.note_overheads))
    }
}

// The unchanged queue baseline binds every image ID, source and mark.
// Reject malformed removal sets before changing even the temporary copy.
pub(super) fn remove_screenshots(row: &mut Value, removed: &[usize]) -> Result<()> {
    if removed.is_empty() { return Ok(()); }
    let images = row.get_mut("images").and_then(Value::as_array_mut).ok_or(Stale)?;
    if images.len() > 4 || removed.iter().any(|&index| index >= images.len())
        || removed.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(Stale);
    }
    for &index in removed.iter().rev() {
        images.remove(index);
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn queued_screenshot_removal_preserves_retained_marks_notes_and_siblings() {
    let db = Connection::open_in_memory().unwrap();
    let original = json!({
        "id":"edit", "revision":2, "text":"before", "mode":"chat",
        "files":[{"path":"note.txt","hash":"preserve"}],
        "images":[{"id":"remove-one"}, {"id":"keep","annotation":{
            "source":{"id":"original"}, "marks":[{"x":0.125,"y":0.75,"text":"keep this"}]
        }}, {"id":"remove-two"}],
        "annotations":[{"note":"before","target":{"selector":"#title"},"styleChanges":{"color":"red"}}]
    });
    for invalid in [&[0,0][..], &[2,0][..], &[0,3][..]] {
        let mut row = original.clone();
        assert!(remove_screenshots(&mut row, invalid).is_err());
        assert_eq!(row, original);
    }
    let sibling = json!({"id":"other","images":[{"id":"remove-one"}]});
    let raw = json!({"promptQueue":[original,sibling]}).to_string();
    let mut expected = json!([original,sibling]);
    remove_screenshots(&mut expected[0], &[0,2]).unwrap();
    assert_eq!(expected[0]["images"], json!([original["images"][1]]));
    expected[0]["text"] = json!("after");
    expected[0]["revision"] = json!(3);
    expected[0]["annotations"][0]["note"] = json!("after");
    let action = SavedQueueChange::EditFiles {
        item: "edit".into(), text: "after".into(), mode: "chat".into(),
        files: vec![], notes: vec![Some("after".into())], remove_images: vec![0,2],
    };
    let patched = patch_edit(&db, &raw, &action, &expected).unwrap();
    assert_eq!(json_value(&patched).unwrap()["promptQueue"], expected);
    assert!(patch_edit(&db, &raw, &action, &json!([original,sibling])).is_err());
}

pub(super) fn apply(
    queue: &SavedQueue,
    item: &str,
    files: &[Option<DraftFileRow>],
    notes: &[Option<String>],
    remove_images: &[usize],
    root: &str,
    source: Option<&source::SourceCapture>,
    task: &mut Value,
) -> Result<()> {
    let evidence = queue.attachment_review.as_deref().ok_or(Stale)?;
    let (i, revision) = target(task, item)?;
    let row = &mut task["promptQueue"][i];
    if !queue.editable_task
        || !queue.held
        || queue.handoff.is_some()
        || evidence.item != item
        || evidence.root != root
        || revision != evidence.revision
        || draft_files::references(row)? != evidence.original
        || files.len() != evidence.original.len()
        || notes.len() != evidence.notes.len()
        || row["images"].as_array().map_or(0, Vec::len) != evidence.screenshots.len()
        || evidence.workspace.as_deref() != source.map(|s| s.revision.as_str())
    {
        return Err(Stale);
    }
    remove_screenshots(row, remove_images)?;
    if !files.is_empty() {
        // Each slot may be replaced or removed. Only a reviewed reference
        // from this project can survive, including unchanged siblings.
        let mut paths = BTreeSet::new();
        let mut selected = Vec::new();
        for file in files.iter().flatten() {
            if !evidence.choices.contains(file) || !paths.insert(file.path.to_lowercase()) {
                return Err(Stale);
            }
            selected.push(file);
        }
        let replacement = json!(selected);
        if row["files"] != replacement {
            row["files"] = replacement;
        }
        draft_files::references(row)?;
        source::reviewed_files(&row.to_string(), source.ok_or(Stale)?)?;
    }
    if !notes.is_empty() {
        let original = row["annotations"].as_array().ok_or(Stale)?;
        if notes.len() != original.len() {
            return Err(Stale);
        }
        let mut updated = Vec::new();
        for (old, edit) in original.iter().zip(notes) {
            if let Some(text) = edit {
                if trim(text).is_empty() && old["styleChanges"].as_object().is_none_or(|s| s.is_empty()) {
                    return Err(Unsupported);
                }
                let mut annotation = old.clone();
                annotation["note"] = json!(text);
                updated.push(annotation);
            }
        }
        row["annotations"] = Value::Array(updated);
    }
    PromptMedia::read(row)?;
    Ok(())
}

// Only touch the reviewed leaves. Re-encoding an entire queue through Value
// can change captured geometry, image marks and opaque sibling payloads.
pub(in super::super) fn patch_edit(
    db: &Connection,
    raw: &str,
    action: &SavedQueueChange,
    expected: &Value,
) -> Result<String> {
    let item = match action {
        SavedQueueChange::Edit { item, .. }
        | SavedQueueChange::EditPrompt { item, .. }
        | SavedQueueChange::EditFiles { item, .. } => item,
        _ => return Err(Unsupported),
    };
    let i = expected.as_array().ok_or(Stale)?.iter()
        .position(|row| row["id"].as_str() == Some(item.as_str())).ok_or(Stale)?;
    let path = format!("$.promptQueue[{i}]");
    let row = &expected[i];
    let mut changed: String = db.query_row(
        "SELECT json_set(json_extract(?1,?2),'$.text',?3,'$.mode',?4,'$.revision',?5)",
        params![raw, path, row["text"].as_str().ok_or(Stale)?,
            row["mode"].as_str().ok_or(Stale)?, row["revision"].as_i64().ok_or(Stale)?],
        |r| r.get(0),
    )?;
    if let SavedQueueChange::EditFiles { notes, remove_images, .. } = action {
        let original = json_value(&changed)?;
        // Remove complete image references in reverse order, preserving the
        // exact stored marks and source metadata on every retained image.
        for index in remove_images.iter().rev() {
            changed = db.query_row(
                "SELECT json_remove(?1,?2)", params![changed, format!("$.images[{index}]")],
                |r| r.get(0),
            )?;
        }
        if original["files"] != row["files"] {
            changed = db.query_row(
                "SELECT json_set(?1,'$.files',json(?2))",
                params![changed, row["files"].to_string()], |r| r.get(0),
            )?;
        }
        // Work backwards so removing an annotation cannot shift an index
        // still to be edited.
        for (n, note) in notes.iter().enumerate().rev() {
            let key = format!("$.annotations[{n}]");
            if let Some(text) = note {
                if original["annotations"][n]["note"].as_str() != Some(text.as_str()) {
                    changed = db.query_row(
                        "SELECT json_set(?1,?2,?3)",
                        params![changed, format!("{key}.note"), text], |r| r.get(0),
                    )?;
                }
            } else {
                changed = db.query_row(
                    "SELECT json_remove(?1,?2)", params![changed, key], |r| r.get(0),
                )?;
            }
        }
    }
    if &json_value(&changed)? != row {
        return Err(Stale);
    }
    let patched: String = db.query_row(
        "SELECT json_set(?1,?2,json(?3))", params![raw, path, changed], |r| r.get(0),
    )?;
    if &json_value(&patched)?["promptQueue"] != expected {
        return Err(Stale);
    }
    Ok(patched)
}
