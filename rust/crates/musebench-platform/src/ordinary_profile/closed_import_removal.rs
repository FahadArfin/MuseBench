use super::*;
use super::super::ordinary_history_find::imports::ImportedCopyBinding;
use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

const CHANGED: &str = "The saved copy or its history changed. Refresh Imported chats and review the copy again.";
const UNAVAILABLE: &str = "The import library could not be verified. Refresh Imported chats when the profile is idle.";
const UNKNOWN: &str = "Removal could not be confirmed. Reopen the profile and check Imported chats before trying again.";
const MEDIA_UNKNOWN: &str = "The imported chat was removed, but its external image cleanup could not be confirmed.";

/// A single-use review, issued by the catalog rather than from a caller-supplied
/// chat ID. No database connection or lock is kept open during confirmation.
pub struct ImportedRemovalReview {
    roots: OrdinarySourceRoots,
    binding: ImportedCopyBinding,
    database: Identity,
    stamp: DatabaseStamp,
    epoch: u64,
    index: [u8; 32],
    images: Mutex<Option<Vec<import_images::ImportedImagePin>>>,
    expires: Instant,
    used: AtomicBool,
}

fn isolated(db: &Connection, id: &str) -> Result<()> {
    current_schema(db)?;
    // A malformed profile must not let an imported copy claim the history of
    // a project chat, even if its active or sidebar record is orphaned.
    let isolated: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM app a WHERE a.id=1
            AND length(CAST(a.json AS BLOB))<=?2 AND json_valid(a.json)
            AND json_extract(a.json,'$.task.id') IS NOT ?1
            AND NOT EXISTS(SELECT 1 FROM json_each(a.json,'$.tasks') t
                WHERE json_extract(t.value,'$.id')=?1))
         AND NOT EXISTS(SELECT 1 FROM tasks WHERE id=?1)",
        params![id, MEMBERS_LIMIT], |r| r.get(0),
    )?;
    if !isolated || !id.starts_with("import:") {
        return Err(Stale);
    }
    Ok(())
}

fn snapshot(roots: &OrdinarySourceRoots, db: &Connection, binding: &ImportedCopyBinding, deadline: Instant) -> Result<[u8; 32]> {
    isolated(db, &binding.id)?;
    if !binding.matches(roots, db, deadline) {
        return Err(Stale);
    }
    let coverage: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM history_coverage WHERE task_id=?1 AND coverage='app-received')",
        [&binding.id], |r| r.get(0),
    )?;
    if !coverage {
        return Err(Stale);
    }
    // The catalog covers the record, provenance, sequence, and exact message
    // data. Seal the secondary rows that the original delete triggers own too.
    let mut hash = Sha256::new();
    let mut remaining = 16usize * 1024 * 1024;
    for (kind, sql, limit) in [
        (b'T', "SELECT CASE WHEN length(CAST(term AS BLOB))<=4194304 THEN term END,
                       CASE WHEN length(CAST(message_id AS BLOB))<=200 THEN message_id END
                  FROM history_terms WHERE task_id=?1 ORDER BY term,message_id LIMIT 20001",
            musebench_core::conversation_import::SELECTED_INDEX_TERMS),
        (b'I', "SELECT CASE WHEN length(CAST(message_id AS BLOB))<=200 THEN message_id END,
                       CASE WHEN length(CAST(image_id AS BLOB))<=200 THEN image_id END
                  FROM history_images WHERE task_id=?1 ORDER BY message_id,image_id LIMIT 16001",
            16_000),
    ] {
        let mut stmt = db.prepare(sql)?;
        let mut rows = stmt.query([&binding.id])?;
        let mut count = 0;
        while let Some(row) = rows.next()? {
            count += 1;
            if count > limit || Instant::now() >= deadline {
                return Err(Unsupported);
            }
            hash.update([kind]);
            for column in [0, 1] {
                let field = row.get_ref(column)?.as_str().map_err(|_| Unsupported)?;
                remaining = remaining.checked_sub(field.len()).ok_or(Unsupported)?;
                hash.update((field.len() as u64).to_le_bytes());
                hash.update(field.as_bytes());
            }
        }
    }
    Ok(hash.finalize().into())
}

// Only the confirmed imported-chat owner's external image metadata grants a
// candidate for deletion. Inline legacy attachments have no independent file.
fn pin_images(roots: &OrdinarySourceRoots, db: &Connection, binding: &ImportedCopyBinding, deadline: Instant)
    -> Result<Vec<import_images::ImportedImagePin>>
{
    use musebench_core::conversation_import::{ARCHIVE_IMAGE_BYTES, ARCHIVE_PART_IMAGE_BYTES, CONVERSATION_ATTACHMENTS};
    let mut stmt = db.prepare("SELECT CASE WHEN length(CAST(metadata AS BLOB))<=1048576 THEN metadata
        WHEN length(CAST(metadata AS BLOB))<=2097152 THEN
            CASE WHEN json_valid(metadata) THEN
                CASE WHEN json_type(metadata,'$.archiveDetails')='object' THEN metadata END
            END
        END
        FROM chat_history WHERE task_id=?1 ORDER BY seq LIMIT 2001")?;
    let mut rows = stmt.query([&binding.id])?;
    let mut count = 0;
    let mut remaining = 8 * 1024 * 1024usize;
    let mut descriptors = std::collections::BTreeMap::new();
    let mut image_count = 0usize;
    let mut image_bytes = 0usize;
    while let Some(row) = rows.next()? {
        count += 1;
        if count > binding.count || Instant::now() >= deadline { return Err(Stale); }
        let raw = row.get_ref(0)?.as_str().map_err(|_| Unsupported)?;
        remaining = remaining.checked_sub(raw.len()).ok_or(Unsupported)?;
        let meta: Value = serde_json::from_str(raw).map_err(|_| Unsupported)?;
        let Some(attachments) = meta.get("archiveAttachments") else { continue; };
        let attachments = attachments.as_array().ok_or(Unsupported)?;
        for item in attachments {
            let Some(mime) = item.get("archiveImageMime") else { continue; };
            let mime = mime.as_str().ok_or(Unsupported)?;
            let hash = item["sha256"].as_str().filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))).ok_or(Unsupported)?;
            let size = item["size"].as_u64().filter(|v| *v > 0 && *v <= ARCHIVE_IMAGE_BYTES as u64).ok_or(Unsupported)? as usize;
            if !matches!(mime, "image/png" | "image/jpeg" | "image/webp")
                || !item.as_object().is_some_and(|o| o.len() == 4 && o.contains_key("name"))
            { return Err(Unsupported); }
            image_count = image_count.checked_add(1).ok_or(Unsupported)?;
            image_bytes = image_bytes.checked_add(size).ok_or(Unsupported)?;
            if image_count > CONVERSATION_ATTACHMENTS || image_bytes > ARCHIVE_PART_IMAGE_BYTES { return Err(Unsupported); }
            if descriptors.insert((hash.to_owned(), mime.to_owned()), size).is_some_and(|prior| prior != size) {
                return Err(Stale);
            }
        }
    }
    if count != binding.count { return Err(Stale); }
    let mut pins = Vec::with_capacity(descriptors.len());
    for ((hash, mime), size) in descriptors {
        if Instant::now() >= deadline { return Err(Unsupported); }
        pins.push(import_images::pin(roots, &binding.id, &hash, &mime, size)?);
    }
    Ok(pins)
}

fn verify_absent(db: &Connection, binding: &ImportedCopyBinding) -> Result<()> {
    isolated(db, &binding.id)?;
    let absent: bool = db.query_row(
        "SELECT NOT EXISTS(SELECT 1 FROM imported_chats WHERE id=?1 OR fingerprint=?2)
            AND NOT EXISTS(SELECT 1 FROM chat_history WHERE task_id=?1)
            AND NOT EXISTS(SELECT 1 FROM history_coverage WHERE task_id=?1)
            AND NOT EXISTS(SELECT 1 FROM history_terms WHERE task_id=?1)
            AND NOT EXISTS(SELECT 1 FROM history_images WHERE task_id=?1)",
        params![binding.id, binding.fingerprint], |r| r.get(0),
    )?;
    if absent { Ok(()) } else { Err(Stale) }
}

fn display(error: ColdComposerError) -> String {
    match error {
        Stale => CHANGED,
        Unknown => UNKNOWN,
        Unsupported => UNAVAILABLE,
    }.into()
}

impl ImportedRemovalReview {
    pub(in crate::ordinary_profile::native) fn capture(
        profile: Arc<OrdinaryProfile>,
        binding: ImportedCopyBinding,
        deadline: Instant,
    ) -> std::result::Result<Self, String> {
        let roots = OrdinarySourceRoots::prepare(profile).map_err(|_| UNAVAILABLE)?;
        let (database, stamp, epoch, (index, images)) = read_closed_db(&roots, deadline, |db| {
            Ok((snapshot(&roots, db, &binding, deadline)?, pin_images(&roots, db, &binding, deadline)?))
        }).map_err(display)?;
        Ok(Self {
            roots, binding, database, stamp, epoch, index, images: Mutex::new(Some(images)),
            expires: Instant::now() + Duration::from_secs(600),
            used: AtomicBool::new(false),
        })
    }

    pub fn confirm(&self, deadline: Instant) -> std::result::Result<(), String> {
        self.confirm_current(deadline, || true)
    }

    pub fn confirm_current(
        &self,
        deadline: Instant,
        current: impl Fn() -> bool,
    ) -> std::result::Result<(), String> {
        if !current() || Instant::now() >= self.expires || self.used.swap(true, Ordering::AcqRel) {
            return Err("This removal review is no longer current. Review the saved copy again.".into());
        }
        let cutoff = deadline.min(self.expires);
        let target = &self.binding;
        let images = self.images.lock().map_err(|_| UNAVAILABLE)?.take().ok_or(UNAVAILABLE)?;
        let ((), committed_epoch) = commit_closed(
            &self.roots, self.database, &self.stamp, self.epoch, cutoff,
            |db| {
                if snapshot(&self.roots, db, target, cutoff)? != self.index || !current() {
                    return Err(Stale);
                }
                for image in &images { image.verify(&self.roots)?; }
                // current_schema qualified both history_delete triggers. They
                // remove exactly this owner's term and image references. An
                // orphan or unexpected count rolls the entire transaction back.
                if db.execute("DELETE FROM chat_history WHERE task_id=?1", [&target.id])? != target.count
                    || db.execute("DELETE FROM history_coverage WHERE task_id=?1 AND coverage='app-received'",
                        [&target.id])? != 1
                    || db.execute("DELETE FROM imported_chats WHERE id=?1 AND fingerprint=?2",
                        params![target.id, target.fingerprint])? != 1
                {
                    return Err(Stale);
                }
                verify_absent(db, target)
            },
            || {
                if !current() || Instant::now() >= cutoff {
                    return Err(Stale);
                }
                self.roots.revalidate()?;
                for image in &images { image.verify(&self.roots)?; }
                Ok(())
            },
        ).map_err(display)?;
        let (actual, _, epoch, ()) = read_closed_db(&self.roots, deadline, |db| {
            verify_absent(db, target)
        }).map_err(|_| UNKNOWN)?;
        if actual != self.database || epoch != committed_epoch {
            return Err(UNKNOWN.into());
        }
        // The SQL commit and independent readback both succeeded. Hold a new
        // deny-write read guard while retiring the captured exact identities;
        // the same chat cannot be re-imported between verification and removal.
        if !images.is_empty() {
            read_closed_db(&self.roots, deadline, |db| {
                if self.roots.controller_epoch().load(Ordering::Acquire) != committed_epoch || Instant::now() >= deadline {
                    return Err(Stale);
                }
                check_regular(&database_file(&self.roots, 1)?, self.database)?;
                verify_absent(db, target)?;
                for image in &images { image.verify(&self.roots)?; }
                for image in images {
                    if Instant::now() >= deadline { return Err(Unsupported); }
                    image.retire(&self.roots)?;
                }
                Ok(())
            }).map_err(|_| MEDIA_UNKNOWN)?;
        }
        Ok(())
    }
}
