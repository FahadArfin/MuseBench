use super::*;
mod media {
    include!("closed_code_shelf_media.rs");
    mod draft {
        include!("closed_saved_draft_media.rs");
    }
    pub(in crate::ordinary_profile) use draft::SelectedImageBlob;
}

pub(in crate::ordinary_profile) use media::{PromptImages, SelectedImageBlob, prompt_images};
#[derive(Clone, Debug)]
pub struct ParkedDraft {
    pub text: String,
    pub mode: String,
    pub files: Vec<String>,
    pub images: Vec<String>,
    pub annotations: usize,
}
#[derive(Clone, Debug)]
pub struct ParkedPrompt {
    pub id: String,
    pub draft: ParkedDraft,
}
#[derive(Debug, Clone)]
pub enum ShelfChange {
    Park,
    SaveCopy,
    Restore(String),
    AppendText(String),
    Remove(String),
    SaveProjectDraft(String, String),
    AttachProjectFile { index: usize, expected: DraftFileRow },
    RemoveProjectFile { index: usize, expected: DraftFileRow },
    RemoveProjectImage { index: usize, id: String },
    ChangeProjectAnnotation { index: usize, id: String, note: Option<String> },
    EditSaved {
        id: String,
        text: String,
        mode: String,
    },
    MoveProjectDraft {
        task: String,
    },
}
#[derive(PartialEq, Eq)]
struct Recipient {
    id: String,
    title: String,
    app_hash: [u8; 32],
    task_hash: [u8; 32],
}
#[derive(PartialEq, Eq)]
struct Stored {
    root: String,
    staged: bool,
    draft: Option<String>,
    entries: Vec<(String, String)>,
    recipient: Option<Recipient>,
}
pub struct OrdinarySavedShelf {
    roots: OrdinarySourceRoots,
    project: String,
    active: Option<String>,
    owner: Option<String>,
    workspace: OrdinaryModelWorkspace,
    file: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    stored: Stored,
    project_files: Option<Vec<DraftFileRow>>,
    file_page: Option<ShelfFilePage>,
    pub draft: Option<ParkedDraft>,
    pub entries: Vec<ParkedPrompt>,
    pub staged: bool,
}
include!("closed_code_prompt_shelf_files.rs");
include!("closed_code_prompt_shelf_images.rs");
include!("closed_code_prompt_shelf_annotations.rs");

fn key(p: &str, t: Option<&str>) -> String {
    format!("{p}:{}", t.unwrap_or("new"))
}

// A new-chat draft may move only to the selected, idle Muse task. A stored
// empty draft still belongs to that task and must never be overwritten.
fn recipient(db: &Connection, project: &str, task: &str, root: &str) -> Result<Recipient> {
    if task == "new" || !valid_id(task) {
        return Err(Unsupported);
    }
    let (_, app) = navigation_owner(db, Some(project), Some(task), true, &[])?;
    let target = &app["task"];
    if target["projectId"] != project
        || target["mode"] != "muse"
        || !target["recentContext"]["stagedDigest"].is_null()
        || !target["recentContext"]["prepared"].is_null()
    {
        return Err(Unsupported);
    }
    let basis = read_basis(db, project, task)?;
    if basis.raw.is_some() || basis.project_root != root {
        return Err(Unsupported);
    }
    let title = target["title"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.encode_utf16().count() <= 500 && !s.contains('\0'))
        .ok_or(Unsupported)?;
    Ok(Recipient {
        id: task.into(),
        title: title.into(),
        app_hash: basis.app,
        task_hash: basis.task,
    })
}
fn shelf_entry_fits(existing: usize, bytes: usize) -> bool {
    existing < 200 && bytes <= 512 * 1024
}
fn capture(
    db: &Connection,
    project: &str,
    active: Option<&str>,
    task: Option<&str>,
    deadline: Instant,
) -> Result<Stored> {
    current_schema(db)?;
    let (root,id,busy):(String,Option<String>,bool)=db.query_row("SELECT json_extract(p.json,'$.root'),json_extract(a.json,'$.task.id'),
      coalesce(json_extract(a.json,'$.busy'),0)=1 OR coalesce(json_extract(a.json,'$.runtime.permissionVerified'),0)=1
        OR json_extract(a.json,'$.runtime.sessionId') IS NOT NULL FROM app a JOIN projects p ON p.id=?1 WHERE a.id=1 AND json_extract(a.json,'$.activeProject.id')=p.id
      AND json_extract(a.json,'$.activeProject.root')=json_extract(p.json,'$.root') AND p.id=json_extract(p.json,'$.id')
      AND 1=(SELECT count(*) FROM json_each(a.json,'$.projects') j WHERE json_extract(j.value,'$.id')=p.id AND json_extract(j.value,'$.root')=json_extract(p.json,'$.root'))
      AND length(CAST(a.json AS BLOB))<=?2",params![project,MEMBERS_LIMIT],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?.ok_or(Stale)?;
    if id.as_deref() != active {
        return Err(Stale);
    }
    if busy {
        return Err(Unsupported);
    }
    let staged = if let Some(task) = task {
        db.query_row("SELECT coalesce(json_extract(t.json,'$.recentContext.stagedDigest'),'')<>'' FROM tasks t,app a WHERE t.id=?1 AND json_extract(t.json,'$.projectId')=?2
         AND a.id=1 AND json_extract(t.json,'$.id')=t.id AND 1=(SELECT count(*) FROM json_each(a.json,'$.tasks') s WHERE json_extract(s.value,'$.id')=t.id
             AND json_extract(s.value,'$.projectId')=?2)",params![task,project],|r|r.get(0)).optional()?.ok_or(Stale)?
    } else {
        false
    };
    let owner = key(project, task);
    let draft:Option<Option<String>>=db.query_row("SELECT CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json END FROM code_drafts WHERE draft_key=?",[&owner],|r|r.get(0)).optional()?;
    let draft = draft.map(|r| r.ok_or(Unsupported)).transpose()?;
    let mut bytes = draft.as_ref().map_or(0, |v| v.len());
    let mut entries = Vec::new();
    let mut stmt=db.prepare("SELECT id,CASE WHEN length(CAST(json AS BLOB))<=524288 THEN json END FROM saved_prompts WHERE owner_key=? ORDER BY rowid DESC LIMIT 201")?;
    let mut rs = stmt.query([&owner])?;
    while let Some(row) = rs.next()? {
        let id: String = row.get(0)?;
        let raw: String = row.get(1)?;
        bytes += id.len() + raw.len();
        if !valid_id(&id) || !shelf_entry_fits(entries.len(), bytes) || Instant::now() >= deadline
        {
            return Err(Unsupported);
        }
        entries.push((id, raw));
    }
    // The project shelf remains readable when a selected chat cannot accept a draft.
    let recipient = if task.is_none() && draft.is_some() {
        active.and_then(|t| recipient(db, project, t, &root).ok())
    } else {
        None
    };
    Ok(Stored {
        root,
        staged,
        draft,
        entries,
        recipient,
    })
}
fn display(raw: &str) -> Result<ParkedDraft> {
    let v = json_value(raw)?;
    let text = v["text"]
        .as_str()
        .filter(|s| s.encode_utf16().count() <= 16000 && !s.contains('\0'))
        .ok_or(Unsupported)?
        .into();
    let mode = v["mode"]
        .as_str()
        .filter(|s| matches!(*s, "chat" | "plan"))
        .ok_or(Unsupported)?
        .into();
    let list = |k: &str, f: &str| -> Result<Vec<String>> {
        let Some(list) = v.get(k) else {
            return Ok(Vec::new());
        };
        list.as_array()
            .ok_or(Unsupported)?
            .iter()
            .map(|r| {
                r[f].as_str()
                    .filter(|s| s.encode_utf16().count() <= 1024)
                    .map(str::to_string)
                    .ok_or(Unsupported)
            })
            .collect()
    };
    let annotations = v
        .get("annotations")
        .map(|v| v.as_array().map(Vec::len).ok_or(Unsupported))
        .transpose()?
        .unwrap_or(0);
    Ok(ParkedDraft {
        text,
        mode,
        files: list("files", "path")?,
        images: list("images", "name")?,
        annotations,
    })
}
// A shelf is one reviewed ownership snapshot. Never silently hide a record:
// actions and image lifetime checks must see the same complete set.
fn project_entries(entries: &[(String, String)]) -> Result<Vec<ParkedPrompt>> {
    entries.iter().map(|(id, raw)| {
        Ok(ParkedPrompt { id: id.clone(), draft: display(raw)? })
    }).collect()
}

#[cfg(test)]
#[test]
fn shelf_projection_rejects_unsupported_record_without_truncating_others() {
    assert!(shelf_entry_fits(199, 512 * 1024));
    assert!(!shelf_entry_fits(200, 1));
    assert!(!shelf_entry_fits(0, 512 * 1024 + 1));
    let good = r#"{"text":"synthetic","mode":"chat","files":[],"images":[],"annotations":[]}"#;
    let bad = r#"{"text":"synthetic","mode":"future-mode","files":[],"images":[],"annotations":[]}"#;
    let entries = vec![("first".into(), good.into()), ("second".into(), bad.into())];
    assert!(matches!(project_entries(&entries), Err(Unsupported)));
    assert_eq!(entries[0].1, good);
    assert_eq!(entries[1].1, bad);
    let valid = vec![("first".into(), good.into()), ("second".into(), good.into())];
    let projected = project_entries(&valid).unwrap();
    assert_eq!(projected.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["first", "second"]);
    let many = (0..21).map(|i| (format!("id-{i}"), good.to_owned())).collect::<Vec<_>>();
    let projected = project_entries(&many).unwrap();
    assert_eq!(projected.len(), 21);
    assert_eq!(projected[20].id, "id-20");
}

impl ParkedDraft {
    pub fn with_appended_text(&self, saved: &Self) -> Option<String> {
        if saved.text.trim().is_empty() {
            return None;
        }
        let separator = if self.text.is_empty() || self.text.ends_with("\n\n") {
            ""
        } else if self.text.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        let text = format!("{}{separator}{}", self.text, saved.text);
        (text.encode_utf16().count() <= 16000).then_some(text)
    }
}

#[cfg(test)]
#[test]
fn reusable_prompt_append_preserves_draft_and_bounds() {
    let draft = |text: &str| ParkedDraft { text: text.into(), mode: "chat".into(), files: vec![], images: vec![], annotations: 0 };
    let template = draft("Reusable prompt");
    assert_eq!(draft("").with_appended_text(&template).as_deref(), Some("Reusable prompt"));
    assert_eq!(draft("Existing").with_appended_text(&template).as_deref(), Some("Existing\n\nReusable prompt"));
    assert!(draft(&"a".repeat(16000)).with_appended_text(&template).is_none());
    assert!(draft("Existing").with_appended_text(&draft("  ")).is_none());
}

impl OrdinarySavedShelf {
    pub fn project_draft_recipient(&self) -> Option<(&str, &str)> {
        self.stored
            .recipient
            .as_ref()
            .map(|r| (r.id.as_str(), r.title.as_str()))
    }

    pub fn open(
        profile: Arc<OrdinaryProfile>,
        project: &str,
        active_task: Option<&str>,
        owner: Option<&str>,
        deadline: Instant,
    ) -> Result<Self> {
        if !valid_id(project)
            || active_task.is_some_and(|s| !valid_id(s))
            || owner.is_some_and(|s| !valid_id(s) || s == "new")
        {
            return Err(Unsupported);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let (file, stamp, epoch, (stored, project_files)) = read_closed_db(&roots, deadline, |db| {
            let stored = capture(db, project, active_task, owner, deadline)?;
            let files = if owner.is_none() {
                project_file_rows(db, &stored).ok()
            } else {
                None
            };
            Ok((stored, files))
        })?;
        let workspace = roots.hold_project_workspace(&stored.root)?;
        let draft = stored.draft.as_deref().map(display).transpose()?;
        let entries = project_entries(&stored.entries)?;
        roots.check_project_workspace(&workspace)?;
        let (f, st, e, ()) = read_closed_db(&roots, deadline, |_| Ok(()))?;
        if f != file || st != stamp || e != epoch {
            return Err(Stale);
        }
        Ok(Self {
            roots,
            project: project.into(),
            active: active_task.map(str::to_owned),
            owner: owner.map(str::to_owned),
            workspace,
            file,
            stamp,
            epoch,
            staged: stored.staged,
            stored,
            project_files,
            file_page: None,
            draft,
            entries,
        })
    }
    pub fn change(self, action: ShelfChange, deadline: Instant) -> Result<()> {
        let before = &self.stored;
        let key = key(&self.project, self.owner.as_deref());
        let selected = match &action {
            ShelfChange::AttachProjectFile { index, expected } => {
                return self.change_project_file(*index, expected, true, deadline);
            }
            ShelfChange::RemoveProjectFile { index, expected } => {
                return self.change_project_file(*index, expected, false, deadline);
            }
            ShelfChange::RemoveProjectImage { index, id } => {
                return self.remove_project_image(*index, id, deadline);
            }
            ShelfChange::Park
            | ShelfChange::SaveCopy
            | ShelfChange::ChangeProjectAnnotation { .. }
            | ShelfChange::SaveProjectDraft(..)
            | ShelfChange::MoveProjectDraft { .. } => None,
            ShelfChange::Restore(id)
            | ShelfChange::AppendText(id)
            | ShelfChange::Remove(id)
            | ShelfChange::EditSaved { id, .. } => Some(
                before
                    .entries
                    .iter()
                    .find(|(k, _)| k == id)
                    .ok_or(Stale)?
                    .1
                    .as_str(),
            ),
        };
        let remove = matches!(action, ShelfChange::Remove(_));
        let moving = if let ShelfChange::MoveProjectDraft { task } = &action {
            let recipient = before.recipient.as_ref().ok_or(Stale)?;
            if self.owner.is_some()
                || before.draft.is_none()
                || self.active.as_ref() != Some(task)
                || &recipient.id != task
            {
                return Err(Stale);
            }
            Some(recipient)
        } else {
            None
        };
        if !remove && before.staged
            || matches!(action, ShelfChange::Park | ShelfChange::SaveCopy)
                && (before.entries.len() >= 20 || before.draft.is_none())
            || matches!(action, ShelfChange::SaveCopy) && self.owner.is_some()
        {
            return Err(Unsupported);
        }
        let mut media_files = Vec::new();
        let mut release = Vec::new();
        let src = if remove {
            release = media::images(&json_value(selected.ok_or(Stale)?)?)?;
            None
        } else {
            let src = source::SourceCapture::open(&self.roots, &before.root, deadline)?;
            for raw in before.draft.as_deref().into_iter().chain(selected) {
                display(raw)?;
                source::reviewed_files(raw, &src)?;
                let value = json_value(raw)?;
                media::annotations(&value)?;
                media_files.extend(media::hold(
                    &self.roots,
                    &self.project,
                    &media::images(&value)?,
                )?);
            }
            Some(src)
        };
        let read = |db: &Connection| {
            capture(
                db,
                &self.project,
                self.active.as_deref(),
                self.owner.as_deref(),
                deadline,
            )
        };
        let verify_move = |db: &Connection, after: &Stored| -> Result<()> {
            if let Some(r) = moving {
                let dest = read_basis(db, &self.project, &r.id)?;
                // Leave the recipient within the same shelf size and ownership limits.
                let target = capture(db, &self.project, Some(&r.id), Some(&r.id), deadline)?;
                if dest.raw != before.draft
                    || dest.app != r.app_hash
                    || dest.task != r.task_hash
                    || target.staged
                    || target.draft != before.draft
                    || target.root != before.root
                    || after.draft.is_some()
                    || after.entries != before.entries
                {
                    return Err(Stale);
                }
            }
            Ok(())
        };
        let (after, next_epoch) = commit_closed(
            &self.roots,
            self.file,
            &self.stamp,
            self.epoch,
            deadline,
            |db| {
                if read(db)? != *before {
                    return Err(Stale);
                }
                match &action {
                    ShelfChange::AttachProjectFile { .. }
                    | ShelfChange::RemoveProjectFile { .. }
                    | ShelfChange::RemoveProjectImage { .. } => {
                        return Err(Unsupported);
                    }
                    ShelfChange::ChangeProjectAnnotation { index, id, note } => {
                        if self.owner.is_some() { return Err(Unsupported); }
                        if project_file_rows(db, before)?.as_slice() != self.project_draft_files().ok_or(Stale)? {
                            return Err(Stale);
                        }
                        let raw = before.draft.as_deref().ok_or(Stale)?;
                        let edited = edit_project_annotation(db, raw, *index, id, note.as_deref())?;
                        let updated = match &edited {
                            Some(value) => db.execute(
                                "UPDATE code_drafts SET json=?1 WHERE draft_key=?2 AND json=?3",
                                params![value, key, raw],
                            )?,
                            None => db.execute(
                                "DELETE FROM code_drafts WHERE draft_key=?1 AND json=?2",
                                params![key, raw],
                            )?,
                        };
                        if updated != 1 { return Err(Stale); }
                        let check = read(db)?;
                        if check.draft != edited || check.entries != before.entries { return Err(Stale); }
                    }
                    ShelfChange::MoveProjectDraft { task } => {
                        let destination = format!("{}:{task}", self.project);
                        if db.execute(
                            "UPDATE code_drafts SET draft_key=?1 WHERE draft_key=?2 AND json=?3
                             AND NOT EXISTS (SELECT 1 FROM code_drafts WHERE draft_key=?1)",
                            params![destination, key, before.draft],
                        )? != 1
                        {
                            return Err(Stale);
                        }
                    }
                    ShelfChange::EditSaved { id, text, mode } => {
                        let raw = selected.ok_or(Stale)?;
                        let old = display(raw)?;
                        if self.owner.is_some() && self.owner != self.active
                            || !matches!(mode.as_str(), "chat" | "plan")
                            || text.encode_utf16().count() > 16000
                            || text.contains('\0')
                            || text.trim().is_empty()
                                && old.files.is_empty()
                                && old.images.is_empty()
                                && old.annotations == 0
                        {
                            return Err(Unsupported);
                        }
                        let edited: String = db.query_row(
                            "SELECT json_set(?1,'$.text',?2,'$.mode',?3,'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
                            params![raw, text, mode], |row| row.get(0),
                        )?;
                        if db.execute(
                            "UPDATE saved_prompts SET json=? WHERE owner_key=? AND id=? AND json=?",
                            params![edited, key, id, raw],
                        )? != 1
                        {
                            return Err(Stale);
                        }
                    }
                    ShelfChange::SaveProjectDraft(text, mode) => {
                        if self.owner.is_some()
                            || !matches!(mode.as_str(), "chat" | "plan")
                            || text.encode_utf16().count() > 16000
                            || text.contains('\0')
                        {
                            return Err(Unsupported);
                        }
                        let raw = before.draft.as_deref().unwrap_or(
                            r#"{"text":"","mode":"chat","files":[],"images":[],"annotations":[]}"#,
                        );
                        let old = display(raw)?;
                        if text.is_empty()
                            && old.files.is_empty()
                            && old.images.is_empty()
                            && old.annotations == 0
                        {
                            db.execute("DELETE FROM code_drafts WHERE draft_key=?", [&key])?;
                        } else {
                            let edited:String=db.query_row("SELECT json_set(?1,'$.text',?2,'$.mode',?3,'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",params![raw,text,mode],|r|r.get(0))?;
                            db.execute("INSERT INTO code_drafts(draft_key,json) VALUES(?,?) ON CONFLICT(draft_key) DO UPDATE SET json=excluded.json",params![key,edited])?;
                        }
                    }
                    ShelfChange::SaveCopy => {
                        if self.owner.is_some() { return Err(Unsupported); }
                        let id = journal::uuid(db)?;
                        db.execute(
                            "INSERT INTO saved_prompts(id,owner_key,json) VALUES(?,?,?)",
                            params![id, key, before.draft],
                        )?;
                        let check = read(db)?;
                        if check.draft != before.draft || check.entries.len() != before.entries.len() + 1 {
                            return Err(Stale);
                        }
                    }
                    ShelfChange::Park => {
                        let id = journal::uuid(db)?;
                        db.execute(
                            "INSERT INTO saved_prompts(id,owner_key,json) VALUES(?,?,?)",
                            params![id, key, before.draft],
                        )?;
                        if db.execute(
                            "DELETE FROM code_drafts WHERE draft_key=? AND json=?",
                            params![key, before.draft],
                        )? != 1
                        {
                            return Err(Stale);
                        }
                    }
                    ShelfChange::AppendText(_) => {
                        if self.owner.is_some() && self.owner != self.active {
                            return Err(Stale);
                        }
                        let raw = before.draft.as_deref().unwrap_or(
                            r#"{"text":"","mode":"chat","files":[],"images":[],"annotations":[]}"#,
                        );
                        let current = display(raw)?;
                        let saved = display(selected.ok_or(Stale)?)?;
                        let text = current.with_appended_text(&saved).ok_or(Unsupported)?;
                        let edited: String = db.query_row(
                            "SELECT json_set(?1,'$.text',?2,'$.updatedAt',strftime('%Y-%m-%dT%H:%M:%fZ','now'))",
                            params![raw, text], |row| row.get(0),
                        )?;
                        let changed = if before.draft.is_some() {
                            db.execute("UPDATE code_drafts SET json=?1 WHERE draft_key=?2 AND json=?3",
                                params![edited, key, raw])?
                        } else {
                            db.execute("INSERT INTO code_drafts(draft_key,json) VALUES(?1,?2)", params![key, edited])?
                        };
                        if changed != 1 { return Err(Stale); }
                        let check = read(db)?;
                        if check.draft.as_ref() != Some(&edited) || check.entries != before.entries {
                            return Err(Stale);
                        }
                    }
                    ShelfChange::Restore(id) => {
                        let raw = selected.ok_or(Stale)?;
                        if let Some(current) = &before.draft {
                            if db.execute("UPDATE saved_prompts SET json=? WHERE id=? AND owner_key=? AND json=?",params![current,id,key,raw])?!=1{return Err(Stale);}
                        } else if db.execute(
                            "DELETE FROM saved_prompts WHERE id=? AND owner_key=? AND json=?",
                            params![id, key, raw],
                        )? != 1
                        {
                            return Err(Stale);
                        }
                        db.execute("INSERT INTO code_drafts(draft_key,json) VALUES(?,?) ON CONFLICT(draft_key) DO UPDATE SET json=excluded.json",params![key,raw])?;
                    }
                    ShelfChange::Remove(id) => {
                        if db.execute(
                            "DELETE FROM saved_prompts WHERE id=? AND owner_key=? AND json=?",
                            params![id, key, selected],
                        )? != 1
                        {
                            return Err(Stale);
                        }
                        media::unreferenced(db, &self.project, &release)?;
                    }
                }
                let after = read(db)?;
                verify_move(db, &after)?;
                Ok(after)
            },
            || {
                self.roots.check_project_workspace(&self.workspace)?;
                if let Some(src) = &src {
                    src.verify(&self.roots, deadline)?;
                }
                Ok(())
            },
        )?;
        let (fid, _, ep, ()) = read_closed_db(&self.roots, deadline, |db| {
            check_regular(&database_file(&self.roots, 1)?, self.file)?;
            if self.roots.handles.code_write_epoch.load(Ordering::Acquire) != next_epoch
                || read(db)? != after
            {
                return Err(Unknown);
            }
            self.roots.check_project_workspace(&self.workspace)?;
            verify_move(db, &after)?;
            let abandoned = media::unreferenced(db, &self.project, &release)?;
            media::release(&self.roots, &self.project, abandoned)?;
            Ok(())
        })
        .map_err(|_| Unknown)?;
        if fid != self.file || ep != next_epoch {
            return Err(Unknown);
        }
        drop(media_files);
        Ok(())
    }
}

pub(super) fn check_fork_media(message: &Value) -> Result<()> {
    media::images(message)?;
    media::annotations(message)?;
    let supported_image = |v: &Value| {
        v.as_object().is_some_and(|fields| {
            fields.keys().all(|key| {
                matches!(
                    key.as_str(),
                    "id" | "bytes" | "mime" | "name" | "annotation"
                )
            })
        })
    };
    for image in message["images"].as_array().into_iter().flatten() {
        if !supported_image(image) {
            return Err(Unsupported);
        }
        if let Some(annotation) = image.get("annotation") {
            if !annotation.as_object().is_some_and(|fields| {
                fields
                    .keys()
                    .all(|key| matches!(key.as_str(), "source" | "marks"))
            }) || !supported_image(&annotation["source"])
            {
                return Err(Unsupported);
            }
        }
    }
    Ok(())
}

pub(in crate::ordinary_profile) fn release_removed_images(
    db: &Connection,
    roots: &OrdinarySourceRoots,
    project: &str,
    previous: &Value,
    next: &Value,
) -> Result<()> {
    let after = media::images(next)?;
    let removed: Vec<_> = media::images(previous)?
        .into_iter()
        .filter(|r| !after.contains(r))
        .collect();
    media::release(roots, project, media::unreferenced(db, project, &removed)?)
}
pub(super) fn hold_relation_images(
    roots: &OrdinarySourceRoots,
    project: &str,
    row: &Value,
) -> Result<impl Send + Sync + use<>> {
    media::hold(roots, project, &media::images(row)?)
}
