use super::*;
use musebench_core::conversation_import::{self as imports, Export, Message};
use musebench_core::history_find::history_terms;
use super::import_images::ImportImages;
use std::cell::RefCell;
use std::sync::atomic::AtomicBool;

type ReviewResult<T> = std::result::Result<T, String>;
use crate::image_media::valid_import_image;

const EXPIRED: &str = "This import preview expired. Choose the export again.";
const CHANGED: &str = "The selected export changed or is unavailable. Choose it again.";
const REVOKED: &str = "Import access changed. Choose the export again.";
const UNAVAILABLE: &str = "The conversation library is busy or unavailable. Try again when the profile is idle.";
const UNCONFIRMED: &str = "The import could not be confirmed. Reopen the profile and check Imported chats before retrying.";
const TIMEOUT: &str = "Conversation import exceeded its time limit. Choose a smaller export.";

// The Windows picker grants one open, deny-write/delete file. Retain that
// handle across preview and confirmation. A display name is never reopened.
struct Source {
    file: File,
    identity: Identity,
    leaf: String,
    length: usize,
    modified: u64,
}

impl Source {
    fn leaf(file: &File) -> ReviewResult<String> {
        let path = Zeroizing::new(normalized_path(file, 0).map_err(|_| CHANGED)?);
        let leaf = Path::new(path.as_str())
            .file_name()
            .and_then(|v| v.to_str())
            .filter(|name| !name.is_empty() && !name.contains(':'))
            .ok_or(CHANGED)?;
        Ok(leaf.to_owned())
    }

    fn open(file: File) -> ReviewResult<Self> {
        let identity = file_identity(&file).map_err(|_| CHANGED)?;
        check_regular(&file, identity).map_err(|_| CHANGED)?;
        let leaf = Self::leaf(&file)?;
        let meta = file.metadata().map_err(|_| CHANGED)?;
        if meta.len() > imports::SOURCE_BYTES as u64 {
            return Err("Export exceeds the 128 MiB file limit.".into());
        }
        let suffix = leaf.rsplit_once('.').map(|(_, suffix)| suffix.to_ascii_lowercase());
        match suffix.as_deref() {
            Some("zip") => {}
            Some("json" | "md" | "txt") => {
                if meta.len() > imports::DECODED_BYTES as u64 {
                    return Err("Export exceeds the 32 MiB decoded-text limit.".into());
                }
            }
            _ => return Err("Choose a JSON, ZIP, Markdown or text export.".into()),
        }
        if meta.len() == 0 {
            return Err("Choose a conversation export containing text.".into());
        }
        Ok(Self {
            file,
            identity,
            leaf,
            length: meta.len() as usize,
            modified: meta.last_write_time(),
        })
    }

    fn check(&self) -> ReviewResult<()> {
        check_regular(&self.file, self.identity).map_err(|_| CHANGED)?;
        let meta = self.file.metadata().map_err(|_| CHANGED)?;
        if meta.len() != self.length as u64 || meta.last_write_time() != self.modified
            || Self::leaf(&self.file)? != self.leaf
        {
            return Err(CHANGED.into());
        }
        Ok(())
    }

    fn read(&self, deadline: Instant, mut capture: Option<&mut Vec<u8>>) -> ReviewResult<String> {
        self.check()?;
        let mut hash = Sha256::new();
        let mut chunk = Zeroizing::new([0u8; 64 * 1024]);
        let mut offset = 0;
        while offset < self.length {
            if Instant::now() >= deadline {
                return Err(TIMEOUT.into());
            }
            let size = (self.length - offset).min(chunk.len());
            let count = self.file.seek_read(&mut chunk[..size], offset as u64).map_err(|_| CHANGED)?;
            if count == 0 {
                return Err(CHANGED.into());
            }
            hash.update(&chunk[..count]);
            if let Some(bytes) = capture.as_mut() {
                bytes.extend_from_slice(&chunk[..count]);
            }
            offset += count;
        }
        self.check()?;
        Ok(format!("{:x}", hash.finalize()))
    }
}

/// A review holds no SQLite connection or write permit while the user reads it.
/// Confirmations serialize on this review and acquire a fresh profile transaction.
pub struct ConversationReview {
    roots: OrdinarySourceRoots,
    database: Identity,
    source: Source,
    name: String,
    digest: String,
    export: Export,
    duplicates: Vec<AtomicBool>,
    expires: Instant,
    invalid: AtomicBool,
    confirming: Mutex<()>,
}

fn library(db: &Connection) -> Result<()> {
    current_schema(db)?;
    let present: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=?1 AND json_valid(json))",
        [MEMBERS_LIMIT], |row| row.get(0),
    )?;
    if !present {
        return Err(Stale);
    }
    Ok(())
}

fn duplicates(db: &Connection, export: &Export) -> Result<Vec<bool>> {
    library(db)?;
    let mut seen = BTreeSet::new();
    let mut existing = db.prepare("SELECT EXISTS(SELECT 1 FROM imported_chats WHERE fingerprint=?1)")?;
    let mut flags = Vec::with_capacity(export.conversations.len());
    for item in &export.conversations {
        flags.push(!seen.insert(&item.fingerprint)
            || existing.query_row([&item.fingerprint], |row| row.get::<_, bool>(0))?);
    }
    Ok(flags)
}

fn metadata(id: &str, message: &Message) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine as _};

    let mut meta = json!({"id":id,"role":message.role,"at":message.at,"captureTruncated":message.capture_truncated});
    if let Some(details) = &message.details {
        meta["archiveDetails"] = json!(details);
    }
    if !message.attachments.is_empty() {
        // Small generic archive files retain their existing inline format.
        // Raster images refer to an immutable imported-chat owner, never a
        // live project image or user-selected filesystem path.
        meta["archiveAttachments"] = Value::Array(message.attachments.iter().map(|a| {
            let mut attachment = json!({
                "name":a.name(), "size":a.bytes().len(), "sha256":a.sha256(),
            });
            if let Some(mime) = a.archive_image_mime() {
                attachment["archiveImageMime"] = mime.into();
            } else {
                attachment["base64"] = STANDARD.encode(a.bytes()).into();
            }
            attachment
        }).collect());
    }
    meta.to_string()
}

struct Added {
    index: usize,
    id: String,
    at: String,
    provenance: String,
}

impl ConversationReview {
    pub fn prepare(profile: Arc<OrdinaryProfile>, file: File, deadline: Instant) -> ReviewResult<Self> {
        let deadline = deadline.min(Instant::now() + Duration::from_secs(30));
        let source = Source::open(file)?;
        let name = imports::source_name(&source.leaf)?;
        let mut bytes = Zeroizing::new(Vec::new());
        bytes.try_reserve_exact(source.length).map_err(|_| "Choose a smaller conversation export.")?;
        let digest = source.read(deadline, Some(&mut *bytes))?;
        let export = imports::parse_with_image_validation(&bytes, &source.leaf, deadline, valid_import_image)?;
        drop(bytes);
        let roots = OrdinarySourceRoots::prepare(profile).map_err(|_| UNAVAILABLE)?;
        let (database, _, _, flags) = read_closed_db(&roots, deadline, |db| duplicates(db, &export))
            .map_err(|_| UNAVAILABLE)?;
        source.check()?;
        Ok(Self {
            roots,
            database,
            source,
            name,
            digest,
            export,
            duplicates: flags.into_iter().map(AtomicBool::new).collect(),
            expires: Instant::now() + Duration::from_secs(600),
            invalid: AtomicBool::new(false),
            confirming: Mutex::new(()),
        })
    }

    pub fn export(&self) -> &Export {
        &self.export
    }
    pub fn source_name(&self) -> &str {
        &self.name
    }
    pub fn source_digest(&self) -> &str {
        &self.digest
    }
    pub fn duplicate(&self, index: usize) -> bool {
        self.duplicates.get(index).is_none_or(|flag| flag.load(Ordering::Acquire))
    }
    pub fn expired(&self) -> bool {
        self.invalid.load(Ordering::Acquire) || Instant::now() >= self.expires
    }

    fn selection(&self, selected: &[usize]) -> ReviewResult<()> {
        const INVALID: &str = "Choose a valid selection of at most 100 conversations.";
        if selected.is_empty() || selected.len() > imports::SELECTED_CONVERSATIONS {
            return Err(INVALID.into());
        }
        let extended = selected.len() == 1 && self.export.conversations.get(selected[0])
            .is_some_and(|item| item.messages.len() == 1 && item.messages[0].details.is_some());
        let text_limit = if extended { imports::ARCHIVE_MESSAGE_BYTES } else { imports::SELECTED_BYTES };
        let mut unique = BTreeSet::new();
        let mut attachments = 0usize;
        let mut image_bytes = 0usize;
        let (mut bytes, mut messages, mut terms) = (0usize, 0usize, 0usize);
        for &index in selected {
            let item = self.export.conversations.get(index).ok_or(INVALID)?;
            if !unique.insert(index) {
                return Err(INVALID.into());
            }
            bytes = bytes.saturating_add(item.text_bytes);
            attachments = attachments.saturating_add(item.attachment_bytes);
            if attachments > imports::SELECTED_ATTACHMENT_BYTES {
                return Err("Selection exceeds 2 MiB of archived files. Choose fewer conversations.".into());
            }
            image_bytes = image_bytes.saturating_add(item.image_bytes);
            if image_bytes > imports::ARCHIVE_IMAGE_TOTAL {
                return Err("Selection exceeds 64 MiB of archived images. Choose fewer conversations.".into());
            }
            messages = messages.saturating_add(item.messages.len());
            terms = terms.saturating_add(item.index_terms);
            if bytes > text_limit {
                return Err("Selection exceeds the text limit. Choose fewer conversations, or select a long portable archive part individually.".into());
            }
            if messages > imports::SELECTED_MESSAGES {
                return Err("Selection exceeds 2,000 messages. Choose fewer conversations.".into());
            }
            if terms > imports::SELECTED_INDEX_TERMS {
                return Err("Selection exceeds 20,000 search terms. Choose fewer conversations.".into());
            }
            if item.messages.iter().any(|m| m.text.contains('\0')) {
                return Err("A selected conversation contains unsupported null characters.".into());
            }
        }
        Ok(())
    }

    fn insert(&self, db: &Connection, selected: &[usize], deadline: Instant, images: &mut ImportImages) -> Result<Vec<Added>> {
        library(db)?;
        let mut existing = db.prepare("SELECT EXISTS(SELECT 1 FROM imported_chats WHERE fingerprint=?1)")?;
        let mut add = db.prepare("INSERT INTO imported_chats(id,fingerprint,title,provenance,created_at) VALUES(?,?,?,?,?)")?;
        let mut message = db.prepare("INSERT INTO chat_history(task_id,message_id,role,text,metadata) VALUES(?,?,?,?,?)")?;
        let mut term = db.prepare("INSERT INTO history_terms(task_id,term,message_id) VALUES(?,?,?)")?;
        let mut added = Vec::new();
        for &index in selected {
            let item = &self.export.conversations[index];
            // Check in the write transaction, including rows just inserted by
            // this batch. A repeated entry can be selected without its first copy.
            if existing.query_row([&item.fingerprint], |row| row.get::<_, bool>(0))? {
                continue;
            }
            let id = format!("import:{}", journal::uuid(db)?);
            let at: String = db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |r| r.get(0))?;
            let provenance = json!({
                "format":item.format, "sourceName":self.name, "sourceDigest":self.digest,
                "importedAt":at, "messageCount":item.messages.len(),
                "omittedMessages":item.retained_omissions.map_or(Some(item.omitted_messages as u64), |v| v.0),
                "omittedBlocks":item.retained_omissions.map_or(Some(item.omitted_blocks as u64), |v| v.1),
            }).to_string();
            if add.execute(params![id, item.fingerprint, item.title, provenance, at])? != 1
                || db.execute("INSERT INTO history_coverage(task_id,coverage) VALUES(?1,'app-received')", [&id])? != 1
            {
                return Err(Stale);
            }
            let mut indexed = 0usize;
            for (i, msg) in item.messages.iter().enumerate() {
                if Instant::now() >= deadline || !matches!(msg.role.as_str(), "user" | "assistant") {
                    return Err(Unsupported);
                }
                let key = format!("m{i}");
                for attachment in &msg.attachments {
                    if Instant::now() >= deadline { return Err(Unsupported); }
                    images.publish(&self.roots, &id, attachment)?;
                }
                let meta = metadata(&key, msg);
                let (text_limit, meta_limit) = if msg.details.is_some() {
                    (imports::ARCHIVE_MESSAGE_BYTES, 2 * 1024 * 1024)
                } else {
                    (1024 * 1024, 1024 * 1024)
                };
                if msg.text.len() > text_limit || msg.text.encode_utf16().count() > imports::ARCHIVE_MESSAGE_UTF16
                    || meta.len() > meta_limit { return Err(Unsupported); }
                if message.execute(params![id, key, msg.role, msg.text, meta])? != 1 {
                    return Err(Stale);
                }
                for word in history_terms(&msg.text) {
                    indexed += 1;
                    if indexed > item.index_terms || term.execute(params![id, word, key])? != 1 {
                        return Err(Unsupported);
                    }
                }
            }
            if indexed != item.index_terms {
                return Err(Unsupported);
            }
            added.push(Added { index, id, at, provenance });
        }
        Ok(added)
    }

    fn verify(&self, db: &Connection, added: &[Added]) -> Result<Vec<bool>> {
        let flags = duplicates(db, &self.export)?;
        let mut saved = db.prepare(
            "SELECT EXISTS(SELECT 1 FROM imported_chats i JOIN history_coverage c ON c.task_id=i.id
             WHERE i.id=?1 AND i.fingerprint=?2 AND i.title=?3 AND i.provenance=?4 AND i.created_at=?5
             AND c.coverage='app-received' AND (SELECT count(*) FROM history_terms WHERE task_id=i.id)=?6
             AND NOT EXISTS(SELECT 1 FROM history_images WHERE task_id=i.id))",
        )?;
        let mut messages = db.prepare(
            "SELECT message_id,role,text,metadata FROM chat_history WHERE task_id=?1 ORDER BY seq",
        )?;
        for row in added {
            let item = &self.export.conversations[row.index];
            if !saved.query_row(
                params![row.id, item.fingerprint, item.title, row.provenance, row.at, item.index_terms as i64],
                |r| r.get::<_, bool>(0),
            )? {
                return Err(Unknown);
            }
            let mut rows = messages.query([&row.id])?;
            for (index, msg) in item.messages.iter().enumerate() {
                let stored = rows.next()?.ok_or(Unknown)?;
                let key = format!("m{index}");
                if stored.get::<_, String>(0)? != key || stored.get::<_, String>(1)? != msg.role
                    || stored.get::<_, String>(2)? != msg.text
                    || stored.get::<_, String>(3)? != metadata(&key, msg)
                {
                    return Err(Unknown);
                }
            }
            if rows.next()?.is_some() {
                return Err(Unknown);
            }
        }
        Ok(flags)
    }

    pub fn confirm(&self, selected: &[usize], deadline: Instant) -> ReviewResult<(usize, usize)> {
        self.confirm_current(selected, deadline, || true)
    }

    pub fn confirm_current(
        &self,
        selected: &[usize],
        deadline: Instant,
        current: impl Fn() -> bool,
    ) -> ReviewResult<(usize, usize)> {
        let _pending = self.confirming.try_lock().map_err(|_| "Another import is being confirmed.")?;
        if self.expired() {
            return Err(EXPIRED.into());
        }
        self.selection(selected)?;
        if !current() {
            return Err(REVOKED.into());
        }
        let cutoff = deadline.min(self.expires);
        let read_deadline = cutoff.min(Instant::now() + Duration::from_secs(30));
        if self.source.read(read_deadline, None)? != self.digest {
            self.invalid.store(true, Ordering::Release);
            return Err(CHANGED.into());
        }
        if !current() {
            return Err(REVOKED.into());
        }

        // Imports are independent of the selected project and chat. Reacquire
        // the same profile database at its latest epoch without retaining a
        // stale snapshot across a long interactive selection.
        let (database, stamp, epoch, saved) = read_closed_db(&self.roots, cutoff, |db| {
            library(db)?;
            let mut existing = db.prepare("SELECT EXISTS(SELECT 1 FROM imported_chats WHERE fingerprint=?1)")?;
            for &index in selected {
                let fingerprint = &self.export.conversations[index].fingerprint;
                if !existing.query_row([fingerprint], |r| r.get::<_, bool>(0))? {
                    return Ok(None);
                }
            }
            // An all-duplicate confirmation changes neither the database nor
            // its write epoch. Keep other open reviews valid in that case.
            duplicates(db, &self.export).map(Some)
        }).map_err(|_| UNAVAILABLE)?;
        if database != self.database {
            self.invalid.store(true, Ordering::Release);
            return Err("The profile database changed. Choose the export again.".into());
        }
        if let Some(flags) = saved {
            if !current() {
                return Err(REVOKED.into());
            }
            self.source.check()?;
            if self.expired() {
                return Err(EXPIRED.into());
            }
            self.update_duplicates(flags);
            return Ok((0, selected.len()));
        }
        let authorize = || -> Result<()> {
            self.roots.revalidate()?;
            if self.expired() || !current() || self.source.check().is_err() {
                return Err(Stale);
            }
            Ok(())
        };
        let images = RefCell::new(ImportImages::default());
        let result = commit_closed(
            &self.roots, database, &stamp, epoch, cutoff,
            |db| {
                authorize()?;
                self.insert(db, selected, cutoff, &mut images.borrow_mut())
            },
            || {
                authorize()?;
                images.borrow().verify(&self.roots)
            },
        );
        let (added, committed_epoch) = match result {
            Ok(committed) => committed,
            Err(Unknown) => return self.unconfirmed(),
            Err(_) => {
                // Only a known transaction rollback may retire newly created
                // image identities, and only while a fresh read proves their
                // imported-chat owner is absent from the same database.
                let staged = images.into_inner();
                let cleanup_deadline = Instant::now() + Duration::from_secs(5);
                let _ = read_closed_db(&self.roots, cleanup_deadline, |db| {
                    check_regular(&database_file(&self.roots, 1)?, database)?;
                    library(db)?;
                    staged.rollback(&self.roots, db)
                });
                if self.expired() { return Err(EXPIRED.into()); }
                if !current() { return Err(REVOKED.into()); }
                if self.source.check().is_err() { return Err(CHANGED.into()); }
                if Instant::now() >= cutoff { return Err(TIMEOUT.into()); }
                return Err(UNAVAILABLE.into());
            }
        };

        // After COMMIT, a timeout or interrupted readback is an uncertain
        // result. Never replay automatically. Reopening discovers any saved
        // rows through the unique fingerprint in the original schema.
        let checked = read_closed_db(&self.roots, deadline, |db| {
            images.borrow().verify(&self.roots)?;
            self.verify(db, &added)
        });
        let Ok((actual, _, epoch, flags)) = checked else {
            return self.unconfirmed();
        };
        if actual != database || epoch != committed_epoch {
            return self.unconfirmed();
        }
        self.update_duplicates(flags);
        Ok((added.len(), selected.len() - added.len()))
    }

    fn update_duplicates(&self, flags: Vec<bool>) {
        for (flag, duplicate) in self.duplicates.iter().zip(flags) {
            flag.store(duplicate, Ordering::Release);
        }
    }

    fn unconfirmed<T>(&self) -> ReviewResult<T> {
        self.invalid.store(true, Ordering::Release);
        Err(UNCONFIRMED.into())
    }
}



#[cfg(test)]
mod third_party_raster_tests {
    use super::valid_import_image;
    use image::ImageEncoder;
    use musebench_core::chat_transcript::archive::{Kind, Writer};
    use musebench_core::conversation_import::parse_with_image_validation;
    use serde_json::json;
    use std::time::{Duration, Instant};

    fn fixture(png: &[u8], claude: bool, deadline: Instant) -> Vec<u8> {
        let mut zip = Vec::new();
        let mut writer = Writer::new(&mut zip, deadline).unwrap();
        let member = writer.file(Kind::Png, png).unwrap();
        let attachment = json!({"name":"sample.png", "archivePath":member,
            "mime":"image/png", "size":png.len()});
        let manifest = if claude {
            json!([{"uuid":"synthetic-claude", "name":"Synthetic Claude",
                "chat_messages":[{"sender":"human", "text":"Inspect the image",
                    "attachments":[attachment]}]}])
        } else {
            json!([{"id":"synthetic-chatgpt", "title":"Synthetic ChatGPT",
                "current_node":"node", "mapping":{"node":{"id":"node", "parent":null,
                    "message":{"author":{"role":"user"},
                        "content":{"parts":["Inspect the image"]},
                        "metadata":{"attachments":[attachment]}}}}}])
        };
        writer.finish(&serde_json::to_vec(&manifest).unwrap()).unwrap();
        zip
    }

    #[test]
    fn third_party_zip_accepts_valid_raster_and_omits_truncated_payload() {
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[20, 40, 60], 1, 1, image::ExtendedColorType::Rgb8).unwrap();
        assert!(valid_import_image(&png, "image/png"));
        let truncated = &png[..png.len() / 2];
        assert!(!valid_import_image(truncated, "image/png"));
        for claude in [false, true] {
            let valid = parse_with_image_validation(&fixture(&png, claude, deadline),
                "synthetic.zip", deadline, valid_import_image).unwrap();
            let chat = &valid.conversations[0];
            assert_eq!(chat.image_bytes, png.len());
            assert_eq!(chat.messages[0].attachments[0].bytes(), png.as_slice());
            assert_eq!(chat.messages[0].attachments[0].archive_image_mime(), Some("image/png"));
            assert!(chat.messages[0].details.is_none());
            let broken = parse_with_image_validation(&fixture(truncated, claude, deadline),
                "synthetic.zip", deadline, valid_import_image).unwrap();
            assert!(broken.conversations[0].messages[0].attachments.is_empty());
            assert!(broken.conversations[0].omitted_blocks > 0);
        }
    }
}
