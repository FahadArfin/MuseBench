// Build a portable copy from the selected project's retained history in one
// read transaction. Only the fields projected here leave the local profile.
use super::*;
use musebench_core::chat_transcript::archive::{Kind, Writer, MANIFEST_BYTES, possible_credential};
use std::collections::BTreeMap;

pub(super) struct Bundle {
    pub(super) bytes: Zeroizing<Vec<u8>>,
    pub(super) coverage: String,
    pub(super) truncated: usize,
    pub(super) digest: String,
    pub(super) summary: String,
}

// Preserve explicit empty and null metadata. Only an absent field can inherit
// captured media from a matching task message.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    id: String,
    role: String,
    at: Option<String>,
    outcome: Option<Value>,
    capture_truncated: Option<bool>,
    context_truncated: Option<bool>,
    text: Option<String>,
    #[serde(default, deserialize_with = "present")]
    files: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    sources: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    images: Option<Value>,
    #[serde(default, deserialize_with = "present")]
    annotations: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Chat {
    title: String,
    request: String,
    request_origin: Option<String>,
    chat_relation: Option<Value>,
    created_at: Option<String>,
    updated_at: Option<String>,
    #[serde(default)]
    messages: Vec<Record>,
}

fn date(value: Option<&str>) -> Option<&str> {
    value.filter(|s| musebench_core::conversation_import::valid_archive_date(s))
}

fn label(name: &str) -> Option<&str> {
    let name = name.rsplit(['/', '\\']).next()?;
    if name.is_empty() || name.len() > 255 || name.trim() != name || name.ends_with('.')
        || name.chars().any(|c| c.is_control() || matches!(c,
            ':' | '?' | '#' | '%' | '*' | '<' | '>' | '|' | '"' | '\u{061c}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
        || possible_credential(name) { return None; }
    Some(name)
}

fn safe_source(path: &str) -> bool {
    draft_files::allowed_path(path) && path.split('/').all(|component| {
        let lower = component.to_ascii_lowercase();
        !lower.starts_with('.') && !["password", "secret", "credential", "token", "id_rsa",
            "id_ed25519", "private_key", "private-key"].iter().any(|s| lower.contains(*s))
            && ![".pem", ".key", ".p12", ".pfx", ".kdbx", ".env"].iter().any(|s| lower.ends_with(*s))
    })
}

include!("closed_chat_export_sources.rs");

fn reference(item: &Value) -> Option<(&str, &str)> {
    let path = item["path"].as_str()?;
    let hash = item["hash"].as_str()?;
    (safe_source(path) && source_digest(hash)).then_some((path, hash))
}

#[derive(Default)]
struct Counts {
    messages: usize,
    system: usize,
    truncated: usize,
    sensitive: usize,
    attachments: usize,
    recovered: usize,
    missing: usize,
    notes: usize,
    text: usize,
    bytes: usize,
}

struct Builder<'a> {
    writer: Writer<'a>,
    sources: SavedSources<'a>,
    roots: &'a OrdinarySourceRoots,
    project: &'a str,
    deadline: Instant,
    stats: Counts,
    manifest: Zeroizing<Vec<u8>>,
    entries: BTreeMap<(String, String), (String, usize)>,
}

impl Builder<'_> {
    fn check(&self) -> Result<()> {
        if Instant::now() >= self.deadline || self.manifest.len() > MANIFEST_BYTES {
            return Err(Unsupported);
        }
        Ok(())
    }

    fn attach(
        &mut self, files: &mut Vec<Value>, name: &str, hash: &str, mime: &str,
        payload: &[u8], kind: Kind,
    ) -> Result<()> {
        self.check()?;
        let key = (hash.to_owned(), mime.to_owned());
        let path = if let Some((path, size)) = self.entries.get(&key) {
            if *size != payload.len() { return Err(Stale); }
            path.clone()
        } else {
            let path = self.writer.file(kind, payload).ok_or(Unsupported)?;
            self.entries.insert(key, (path.clone(), payload.len()));
            self.stats.bytes += payload.len();
            path
        };
        self.stats.attachments += 1;
        files.push(json!({"name": name, "sha256": hash, "size": payload.len(),
            "mime": mime, "archivePath": path}));
        Ok(())
    }

    fn captured_files(
        &mut self, files: &mut Vec<Value>, refs: Option<&Value>,
        sources: Option<&Value>, recover: bool,
    ) -> Result<()> {
        let recover = recover && sources.is_none() && refs.and_then(Value::as_array)
            .is_some_and(|rows| rows.len() <= 8 && rows.iter().all(|r| {
                r.as_object().is_some_and(|fields| fields.len() == 2
                    && fields.contains_key("path") && fields.contains_key("hash"))
            }));
        let mut names = BTreeMap::new();
        let mut captured = BTreeMap::new();
        for (list, snapshot) in [(refs, false), (sources, true)] {
            let Some(list) = list.filter(|v| !v.is_null()) else { continue; };
            let Some(list) = list.as_array().filter(|a| a.len() <= 8) else {
                self.stats.missing += list.as_array().map_or(1, Vec::len);
                continue;
            };
            for item in list {
                let Some((path, hash)) = reference(item) else {
                    self.stats.missing += 1;
                    continue;
                };
                if let Some(old) = names.insert(path, hash) {
                    if old != hash || !snapshot { return Err(Stale); }
                }
                if snapshot {
                    let Some(text) = item["text"].as_str().filter(|s| !s.contains('\0') && s.len() <= 96 * 1024)
                        else { continue; };
                    if format!("{:x}", Sha256::digest(text.as_bytes())) != hash { return Err(Stale); }
                    if captured.insert(path, text).is_some() { return Err(Stale); }
                }
            }
        }
        for (path, hash) in names {
            let name = label(path).unwrap_or("Captured file");
            // An explicit empty, null, invalid or partial sources list is
            // authoritative. A missing field alone permits this recovery.
            let recovered = if recover {
                self.sources.matching(path, hash, self.deadline)?
            } else { None };
            let body = captured.get(path).copied().or_else(|| recovered.as_ref().map(|v| v.as_str()));
            match body {
                Some(text) if !possible_credential(text) => {
                    self.attach(files, name, hash, "text/plain", text.as_bytes(), Kind::Text)?;
                    self.stats.recovered += usize::from(recovered.is_some());
                }
                Some(_) => {
                    self.stats.sensitive += 1;
                    self.stats.missing += 1;
                }
                None => {
                    // A relative project reference alone does not authorize
                    // reading whatever happens to be in the workspace now.
                    files.push(json!({"name": name, "sha256": hash, "available": false, "archivePath": ""}));
                    self.stats.missing += 1;
                }
            }
        }
        Ok(())
    }

    fn images(&mut self, files: &mut Vec<Value>, items: Option<&Value>) -> Result<()> {
        let Some(items) = items.filter(|v| !v.is_null()) else { return Ok(()); };
        if !valid_history_media("images", items) {
            self.stats.missing += items.as_array().map_or(1, Vec::len);
            return Ok(());
        }
        for item in items.as_array().ok_or(Unsupported)? {
            self.check()?;
            let mime = item["mime"].as_str().ok_or(Unsupported)?;
            let (kind, format) = match mime {
                "image/png" => (Kind::Png, image::ImageFormat::Png),
                "image/jpeg" => (Kind::Jpeg, image::ImageFormat::Jpeg),
                "image/webp" => (Kind::WebP, image::ImageFormat::WebP),
                _ => return Err(Unsupported),
            };
            let name = item["name"].as_str().and_then(label).unwrap_or("Sent image");
            let hash = item["id"].as_str().ok_or(Unsupported)?;
            // Only the sent, possibly marked image. The unannotated original
            // can contain material intentionally obscured by the user.
            if let Some((path, size)) = self.entries.get(&(hash.to_owned(), mime.to_owned())) {
                if item["bytes"].as_u64() != Some(*size as u64) { return Err(Stale); }
                self.stats.attachments += 1;
                files.push(json!({"name":name, "sha256":hash, "size":size, "mime":mime, "archivePath":path}));
            } else {
                let bytes = self.roots.saved_screenshot_bytes(self.project, item).ok().map(Zeroizing::new);
                if let Some(bytes) = bytes.filter(|data| image::guess_format(data).ok() == Some(format)
                    && crate::image_media::preview_dimensions(data, format).is_some())
                {
                    self.attach(files, name, hash, mime, &bytes, kind)?;
                } else {
                    // A missing image does not invalidate its retained comments.
                    files.push(json!({"name": name, "sha256": hash, "mime":mime, "available":false, "archivePath":""}));
                    self.stats.missing += 1;
                }
            }
            let mut comments = Vec::new();
            for mark in item["annotation"]["marks"].as_array().into_iter().flatten() {
                if mark["kind"] != "comment" { continue; }
                let text = mark["text"].as_str().ok_or(Unsupported)?;
                if possible_credential(text) { self.stats.sensitive += 1; continue; }
                comments.push(json!({"text":text, "x":mark["x"], "y":mark["y"]}));
            }
            if !comments.is_empty() {
                self.stats.notes += comments.len();
                files.last_mut().ok_or(Unsupported)?["annotation"] = json!({"comments": comments});
            }
        }
        Ok(())
    }

    fn notes(&mut self, row: &mut Value, annotations: Option<&Value>) -> Result<()> {
        let Some(list) = annotations.filter(|v| !v.is_null()) else { return Ok(()); };
        if !valid_history_media("annotations", list) {
            self.stats.missing += list.as_array().map_or(1, Vec::len);
            return Ok(());
        }
        let mut notes = Vec::new();
        for a in list.as_array().ok_or(Unsupported)? {
            let note = a["note"].as_str().ok_or(Unsupported)?;
            if possible_credential(note) { self.stats.sensitive += 1; continue; }
            // Exclude browser URLs, selectors, captured page text and headers.
            if !note.trim().is_empty() { notes.push(json!({"note": note})); }
        }
        if !notes.is_empty() {
            self.stats.notes += notes.len();
            row["annotations"] = Value::Array(notes);
        }
        Ok(())
    }

    fn message(&mut self, role: &str, text: &str, at: Option<&str>, record: Option<(&Record, Option<&Record>)>) -> Result<()> {
        self.check()?;
        let mut row = json!({"role":role, "at":date(at), "ordinal":self.stats.messages + 1});
        if possible_credential(text) {
            self.stats.sensitive += 1;
            row["text"] = json!("[Message withheld because it may contain a credential.]");
            row["contentWithheld"] = json!(true);
        } else {
            row["text"] = json!(text);
        }
        self.stats.text += text.len();
        if self.stats.text > 16 * 1024 * 1024 { return Err(Unsupported); }
        if let Some((m, fallback)) = record {
            let truncated = m.capture_truncated.unwrap_or(false);
            row["captureTruncated"] = json!(truncated);
            if truncated { self.stats.truncated += 1; }
            if let Some(status) = m.outcome.as_ref().and_then(Value::as_str).filter(|v|
                matches!(*v, "completed" | "failed" | "cancelled" | "interrupted" | "stopped" | "error" | "success"))
            {
                row["outcome"] = json!(status);
            }
            let mut files = Vec::new();
            let refs = m.files.as_ref().or_else(|| fallback.and_then(|f| f.files.as_ref()));
            let sources = m.sources.as_ref().or_else(|| fallback.and_then(|f| f.sources.as_ref()));
            let images = m.images.as_ref().or_else(|| fallback.and_then(|f| f.images.as_ref()));
            let recover = role == "user" && !truncated && row["contentWithheld"] != true
                && refs.is_some() && sources.is_none();
            // During reimport an added historical copy must not displace a
            // sent image from the bounded per-message attachment budget.
            if recover { self.images(&mut files, images)?; }
            self.captured_files(&mut files, refs, sources, recover)?;
            if !recover { self.images(&mut files, images)?; }
            self.notes(&mut row, m.annotations.as_ref().or_else(|| fallback.and_then(|f| f.annotations.as_ref())))?;
            if !files.is_empty() { row["attachments"] = Value::Array(files); }
        } else {
            row["initialRequest"] = json!(true);
        }
        if self.stats.messages != 0 { self.manifest.push(b','); }
        serde_json::to_writer(&mut *self.manifest, &row).map_err(|_| Unsupported)?;
        self.stats.messages += 1;
        self.check()
    }
}

pub(super) fn capture(
    roots: &OrdinarySourceRoots, db: &Connection, project: &str, task: &str, raw: &str, deadline: Instant,
) -> Result<Bundle> {
    let chat: Chat = serde_json::from_str(raw).map_err(|_| Unsupported)?;
    if chat.messages.len() > 25_000 || chat.title.len() > 4096 { return Err(Unsupported); }
    let mut visible = BTreeMap::new();
    for message in &chat.messages {
        if visible.insert(message.id.as_str(), message).is_some() { return Err(Stale); }
    }
    let coverage: String = db.query_row(
        "SELECT coverage FROM history_coverage WHERE task_id=? AND coverage IN ('app-received','retained-legacy')",
        [task], |row| row.get(0),
    ).optional()?.ok_or(Unsupported)?;
    let origin = match chat.request_origin.as_deref() {
        Some(v @ ("initial" | "history" | "placeholder")) => v,
        None => match chat.chat_relation.as_ref().and_then(|r| r["kind"].as_str()) {
            Some("side") => "placeholder",
            Some("fork") => "history",
            None if chat.chat_relation.is_none() => "initial",
            _ => return Err(Unsupported),
        },
        _ => return Err(Unsupported),
    };
    let mut bytes = Zeroizing::new(Vec::new());
    let mut bundle = Builder {
        sources: SavedSources { db, task, files: None },
        roots, project, deadline, writer: Writer::new(&mut bytes, deadline).ok_or(Unsupported)?,
        stats: Counts::default(), entries: BTreeMap::new(),
        manifest: Zeroizing::new(br#"{"format":"musebench-conversations","version":1,"conversations":[{"messages":["#.to_vec()),
    };
    let mut pending = origin == "initial" && !chat.request.trim().is_empty();
    let mut budget = 64usize * 1024 * 1024;
    let mut stmt = db.prepare(
        "SELECT message_id, role, CASE WHEN length(CAST(text AS BLOB))<=4194304 THEN text END,
            CASE WHEN length(CAST(metadata AS BLOB))<=1048576 THEN metadata END
         FROM chat_history WHERE task_id=? ORDER BY seq LIMIT 25001",
    )?;
    let mut rows = stmt.query([task])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        count += 1;
        if count > 25_000 { return Err(Unsupported); }
        bundle.check()?;
        let field = |index| row.get_ref(index)?.as_str().map_err(|_| Unsupported);
        let (id, role, text, metadata) = (field(0)?, field(1)?, field(2)?, field(3)?);
        budget = budget.checked_sub(id.len() + role.len() + text.len() + metadata.len()).ok_or(Unsupported)?;
        if id.is_empty() || id.len() > 800 || !matches!(role, "user" | "assistant" | "system") {
            return Err(Unsupported);
        }
        let fallback = visible.remove(id);
        if fallback.is_some_and(|m| m.role != role) { return Err(Stale); }
        if role == "system" {
            bundle.stats.system += 1;
            continue;
        }
        let info: Record = serde_json::from_str(metadata).map_err(|_| Unsupported)?;
        if info.id != id || info.role != role { return Err(Stale); }
        let matched = fallback.filter(|m| m.at == info.at && m.text.as_deref().is_some_and(|body|
            body == text || (m.context_truncated == Some(true) || body.encode_utf16().count() >= 16_000)
                && text.starts_with(body)));
        if let Some(m) = fallback.filter(|_| matched.is_none()) {
            // Never apply media from an older or divergent task-body snapshot.
            // Flag references that would otherwise be silently missing.
            for (authoritative, candidate) in [
                (&info.files, &m.files), (&info.sources, &m.sources),
                (&info.images, &m.images), (&info.annotations, &m.annotations),
            ] {
                if authoritative.is_none() {
                    bundle.stats.missing += candidate.as_ref().and_then(Value::as_array).map_or(0, Vec::len);
                }
            }
        }
        if pending {
            if role != "user" || text != chat.request {
                bundle.message("user", &chat.request, chat.created_at.as_deref(), None)?;
            }
            pending = false;
        }
        bundle.message(role, text, info.at.as_deref(), Some((&info, matched)))?;
    }
    if !visible.is_empty() { return Err(Stale); }
    if pending { bundle.message("user", &chat.request, chat.created_at.as_deref(), None)?; }
    let stats = &mut bundle.stats;
    if stats.messages == 0 { return Err(Unsupported); }
    let title = if possible_credential(&chat.title) {
        stats.sensitive += 1;
        "Untitled conversation"
    } else { chat.title.as_str() };
    let extras = json!({
        "title":title, "createdAt":date(chat.created_at.as_deref()), "updatedAt":date(chat.updated_at.as_deref()),
        "requestOrigin":origin, "coverage":coverage, "messageCount":stats.messages,
        "excludedSystemMessages":stats.system, "truncatedCaptures":stats.truncated,
        "attachmentCount":stats.attachments, "unavailableReferences":stats.missing,
        "annotationCount":stats.notes, "withheldForPrivacy":stats.sensitive,
    });
    // Keep JSON escaping entirely in serde while writing large messages only once.
    bundle.manifest.push(b']');
    for (key, value) in extras.as_object().ok_or(Unsupported)? {
        bundle.manifest.push(b',');
        serde_json::to_writer(&mut *bundle.manifest, key).map_err(|_| Unsupported)?;
        bundle.manifest.push(b':');
        serde_json::to_writer(&mut *bundle.manifest, value).map_err(|_| Unsupported)?;
    }
    bundle.manifest.extend_from_slice(b"}]}");
    bundle.writer.finish(&bundle.manifest).ok_or(Unsupported)?;
    let entry_count = bundle.entries.len();
    let digest = format!("{:x}", Sha256::digest(&*bytes));
    let mut summary = format!(
        "{} retained messages ({coverage}) · {} shortened captures · {} system messages excluded\n\
         {} archived attachments in {} files ({} bytes) · {} notes · {} missing or unsupported references\n\
         {} items withheld for possible credentials · {} bytes in the ZIP",
        stats.messages, stats.truncated, stats.system, stats.attachments, entry_count,
        stats.bytes, stats.notes, stats.missing, stats.sensitive, bytes.len(),
    );
    if stats.recovered > 0 {
        summary.push_str(&format!(
            "\nText files recovered from this chat’s saved project snapshot by matching file hashes · {}",
            stats.recovered,
        ));
    }
    if Instant::now() >= deadline { return Err(Unsupported); }
    Ok(Bundle { bytes, coverage, digest, summary, truncated:stats.truncated })
}
