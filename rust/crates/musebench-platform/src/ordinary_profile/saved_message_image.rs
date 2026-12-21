use super::*;

pub(super) fn stamp(item: &Value) -> String {
    format!("{:x}", Sha256::digest(item.to_string().as_bytes()))
}

struct Reviewed<'a> {
    project: &'a str,
    task: &'a str,
    message: &'a str,
    revision: &'a str,
    digest: &'a str,
    image_revision: &'a str,
}
impl Reviewed<'_> {
    fn image(&self, db: &Connection) -> Result<Value, ReadError> {
        valid_member(db, self.task)?;
        if links::selected_root(db, self.task, Some(self.project))?.is_none() {
            return Err(ReadError::Stale);
        }
        let mut stmt = db.prepare(&format!(
            "SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=? AND message_id=?"
        ))?;
        let mut rows = stmt.query(params![self.task, self.message])?;
        let row = rows.next()?.ok_or(ReadError::Stale)?;
        let mut capacity = 5 * 1024 * 1024;
        let saved = stored_message_for_history(row, &mut capacity, true)?;
        if saved.id != self.message || saved.revision != self.revision {
            return Err(ReadError::Stale);
        }
        let retained = task_messages(db, self.task)?;
        if !links::matches_retained(&saved, retained.get(self.message)) {
            return Err(ReadError::Stale);
        }
        let body = matching_body(&saved, retained.get(self.message).and_then(Option::as_ref));
        let images = refs(&saved.info, "images", body).ok_or(ReadError::Stale)?;
        if !super::super::super::closed_code_composer::valid_history_media("images", &images) {
            return Err(ReadError::Compatibility);
        }
        images.as_array().into_iter().flatten()
            .find(|v| v["id"] == self.digest && stamp(v) == self.image_revision)
            .cloned().ok_or(ReadError::Stale)
    }
}

impl OrdinaryProfile {
    /// Read only a screenshot cited by the selected historical message.
    /// No path, source-image reference or URL is accepted from the caller.
    pub fn saved_message_image(
        self: &Arc<Self>,
        project: &str,
        task: &str,
        message: &str,
        revision: &str,
        digest: &str,
        image_revision: &str,
        deadline: Instant,
    ) -> Result<(image::RgbaImage, Vec<String>), ProfileError> {
        if [project, task, message].iter().any(|s| s.is_empty() || s.len() > 800)
            || [revision, digest, image_revision].iter().any(|s| s.len() != 64)
            || Instant::now() >= deadline
        {
            return Err(ProfileError::InvalidRequest);
        }
        let roots = OrdinarySourceRoots::prepare(self.clone())?;
        crate::storage::verify_migration_profile_ready(&roots).map_err(|_| ProfileError::IdentityChanged)?;
        let reviewed = Reviewed { project, task, message, revision, digest, image_revision };
        let item = roots.read_bootstrap_task_db(task, deadline, |db| reviewed.image(db))?
            .ok_or(ProfileError::MissingEntry)?;
        let bytes = roots.saved_screenshot_bytes(project, &item)?;
        if Instant::now() >= deadline {
            return Err(ProfileError::IdentityChanged);
        }
        let mime = item["mime"].as_str().ok_or(ProfileError::InvalidRequest)?;
        let pixels = crate::image_media::decode_raster(&bytes, mime)
            .ok_or(ProfileError::InvalidRequest)?.into_rgba8();
        let comments = item["annotation"]["marks"].as_array().into_iter().flatten()
            .filter(|mark| mark["kind"] == "comment")
            .filter_map(|mark| mark["text"].as_str().map(str::to_owned)).collect();
        // Keep decoding outside the SQLite read. Recheck the entire binding
        // after the codec has finished, including any older task fallback.
        if Instant::now() >= deadline || roots.read_bootstrap_task_db(task, deadline, |db| {
            reviewed.image(db).map(|_| ())
        })?.is_none() {
            return Err(ProfileError::IdentityChanged);
        }
        Ok((pixels, comments))
    }
}

impl OrdinarySourceRoots {
    /// Visit image references in gallery order in the caller's read transaction.
    /// Read full bodies only for rows which might own an image, including older
    /// messages whose image metadata survives solely in the retained task.
    pub(in crate::ordinary_profile) fn visit_saved_chat_images(
        db: &Connection,
        project: &str,
        task: &str,
        root: &str,
        deadline: Instant,
        current: &dyn Fn() -> bool,
        mut visit: impl FnMut(&str, &str, &str, &Value, String),
    ) -> Result<(), ProfileError> {
        let mut read = || -> Result<(), ReadError> {
            valid_member(db, task)?;
            if links::selected_root(db, task, Some(project))?.as_deref() != Some(root) {
                return Err(ReadError::Stale);
            }
            let retained = task_messages(db, task)?;
            let mut page = db.prepare(
                "SELECT seq, message_id, CASE WHEN length(CAST(metadata AS BLOB))<=1048576
                     THEN coalesce(json_array_length(metadata,'$.images'),0) ELSE 0 END
                 FROM chat_history WHERE task_id=?1 AND seq IN (
                     SELECT seq FROM chat_history WHERE task_id=?1 AND seq<?2
                     ORDER BY seq DESC LIMIT 150
                 ) ORDER BY seq ASC",
            )?;
            let mut message = db.prepare(&format!(
                "SELECT {MESSAGE_COLUMNS} FROM chat_history WHERE task_id=? AND seq=?"
            ))?;
            let mut before = i64::MAX;
            let mut budget = 64 * 1024 * 1024;
            for _ in 0..5 {
                let mut rows = page.query(params![task, before])?;
                let mut count = 0;
                while let Some(row) = rows.next()? {
                    if Instant::now() >= deadline || !current() {
                        return Err(ReadError::Compatibility);
                    }
                    let seq: i64 = row.get(0)?;
                    before = before.min(seq);
                    count += 1;
                    let id = row.get_ref(1)?.as_str().map_err(|_| ReadError::Compatibility)?;
                    if id.is_empty() || id.len() > 800 || id.contains('\0') {
                        continue;
                    }
                    let fallback = retained.get(id);
                    let body = fallback.and_then(Option::as_ref);
                    if row.get::<_, i64>(2)? == 0
                        && !body.is_some_and(|m| m["images"].as_array().is_some_and(|v| !v.is_empty()))
                    {
                        continue;
                    }
                    let mut selected = message.query(params![task, seq])?;
                    let stored = selected.next()?.ok_or(ReadError::Stale)?;
                    let saved = stored_message_for_history(stored, &mut budget, true)?;
                    if saved.id != id || !links::matches_retained(&saved, fallback) {
                        continue;
                    }
                    let Some(images) = refs(&saved.info, "images", matching_body(&saved, body)) else {
                        continue;
                    };
                    if !super::super::super::closed_code_composer::valid_history_media("images", &images) {
                        continue;
                    }
                    for image in images.as_array().into_iter().flatten() {
                        visit(id, &saved.revision, saved.role, image, stamp(image));
                    }
                }
                if count < 150 {
                    break;
                }
            }
            Ok(())
        };
        read().map_err(|_| ProfileError::IdentityChanged)
    }
}
