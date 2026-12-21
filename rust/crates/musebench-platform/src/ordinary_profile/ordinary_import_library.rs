// Imported conversations are immutable copies. Their IDs never become project
// selections. Keep the profile, result identity and page positions inside the
// reader so a UI row number cannot name an arbitrary task or a different owner.
use sha2::{Digest, Sha256};
use crate::storage::local_migration_code::import_attachments::{archive_image_owner, ArchiveBudget};
use musebench_core::conversation_import::{ArchiveDetails, ArchiveSource, Attachment};
use std::ops::Range;

const PAGE: usize = 12;
const CATALOG_LIMIT: usize = 25_000;

pub struct ImportCard {
    id: String,
    fingerprint: String,
    record: [u8; 32],
    messages: [u8; 32],
    pub title: String,
    pub format: String,
    pub source_name: Option<String>,
    pub source_digest: Option<String>,
    pub imported_at: String,
    pub count: usize,
    pub attachment_count: usize,
    pub attachment_bytes: usize,
    pub complete_metadata: bool,
    pub archive: Option<ArchiveSource>,
    pub omitted_messages: Option<u64>,
    pub omitted_blocks: Option<u64>,
    pub simulation: bool,
    pub snippet: Option<String>,
}

pub struct ImportMessage {
    pub role: String,
    pub text: String,
    pub at: Option<String>,
    pub truncated: bool,
    pub hit: Option<Range<usize>>,
    pub attachments: Vec<Attachment>,
    pub details: Option<ArchiveDetails>,
}

pub struct SavedImportedChat {
    pub messages: Vec<ImportMessage>,
}

pub struct SavedImports {
    profile: Arc<OrdinaryProfile>,
    query: String,
    revision: [u8; 32],
    items: Vec<ImportCard>,
    starts: Vec<usize>,
    end: usize,
    total: usize,
}

// The row number belongs only to its original catalog. Retain its private
// identity and the digests of both the full record and the ordered messages
// when handing the review to the closed database writer.
pub(in crate::ordinary_profile::native) struct ImportedCopyBinding {
    pub(in crate::ordinary_profile::native) id: String,
    pub(in crate::ordinary_profile::native) fingerprint: String,
    pub(in crate::ordinary_profile::native) count: usize,
    record: [u8; 32],
    messages: [u8; 32],
}

impl ImportedCopyBinding {
    fn from_card(card: &ImportCard) -> Self {
        Self {
            id: card.id.clone(),
            fingerprint: card.fingerprint.clone(),
            count: card.count,
            record: card.record,
            messages: card.messages,
        }
    }

    fn read(&self, roots: &OrdinarySourceRoots, db: &Connection, needle: Option<&LiteralQuery>, deadline: Instant)
        -> Result<SavedImportedChat, ReadError>
    {
        tables(db)?;
        let mut stmt = db.prepare(&format!(
            "SELECT {} FROM imported_chats i WHERE i.id=? AND i.fingerprint=?", columns()
        ))?;
        let mut rows = stmt.query(params![self.id, self.fingerprint])?;
        let mut budget = SearchBudget { rows: 1, bytes: 128 * 1024, output: 0, deadline };
        let current = card(rows.next()?.ok_or(ReadError::Stale)?, &mut budget)?;
        if current.record != self.record || (current.count != 0 && current.count != self.count) {
            return Err(ReadError::Stale);
        }
        let (revision, chat, _) = body(roots, db, &current, needle, deadline)?;
        if revision != self.messages || chat.messages.len() != self.count {
            return Err(ReadError::Stale);
        }
        Ok(chat)
    }

    pub(in crate::ordinary_profile::native) fn matches(&self, roots: &OrdinarySourceRoots, db: &Connection, deadline: Instant) -> bool {
        self.read(roots, db, None, deadline).is_ok()
    }
}

fn roots(profile: Arc<OrdinaryProfile>) -> Result<OrdinarySourceRoots, ProfileError> {
    let roots = OrdinarySourceRoots::prepare(profile)?;
    crate::storage::verify_migration_profile_ready(&roots)
        .map_err(|_|ProfileError::IdentityChanged)?;
    Ok(roots)
}

fn digest_fields(hash: &mut Sha256, fields: &[&str]) {
    for field in fields {
        hash.update((field.len() as u64).to_le_bytes());
        hash.update(field.as_bytes());
    }
}

fn valid_digest(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|ch|ch.is_ascii_digit() || (b'a'..=b'f').contains(&ch))
}

fn field<'a>(row: &'a Row<'_>, column: usize) -> Result<&'a str, ReadError> {
    let value = row.get_ref(column)?.as_str().map_err(|_|ReadError::Compatibility)?;
    if value.contains('\0') { return Err(ReadError::Compatibility); }
    Ok(value)
}

fn provenance(meta: &Value, key: &str, limit: usize) -> Result<Option<String>,ReadError> {
    match meta.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.contains('\0') && s.len() <= limit => Ok(Some(s.clone())),
        _ => Err(ReadError::Compatibility),
    }
}

fn count(meta: &Value, key: &str) -> Result<Option<u64>, ReadError> {
    match meta.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().filter(|n|*n <= 9_007_199_254_740_991).map(Some)
            .ok_or(ReadError::Compatibility),
    }
}

fn card(row: &Row<'_>, budget: &mut SearchBudget) -> Result<ImportCard,ReadError> {
    let (id,fp,title,raw,created)=(field(row,0)?,field(row,1)?,field(row,2)?,field(row,3)?,field(row,4)?);
    budget.consume(id.len()+fp.len()+title.len()+raw.len()+created.len())?;
    if !id.starts_with("import:") || !(8..100).contains(&id.len())
        || !id[7..].bytes().all(|b|b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_'|b'.'))
        || !valid_digest(fp) || title.len()>4096 || created.len()>128 || row.get::<_,bool>(5)? {
        return Err(ReadError::Stale);
    }
    let metadata: Value=serde_json::from_str(raw).map_err(|_|ReadError::Compatibility)?;
    if !metadata.is_object() { return Err(ReadError::Compatibility); }
    let mut identity=Sha256::new();
    digest_fields(&mut identity,&[id,fp,title,raw,created]);
    let format=provenance(&metadata,"format",128)?.filter(|v|!v.trim().is_empty());
    let source_name=provenance(&metadata,"sourceName",2048)?
        .and_then(|s|s.rsplit(['/', '\\']).next().filter(|s|!s.is_empty()).map(str::to_owned));
    let source_digest=provenance(&metadata,"sourceDigest",64)?;
    if source_digest.as_deref().is_some_and(|s|!valid_digest(s)) { return Err(ReadError::Compatibility); }
    // Legacy imports can omit display metadata. Infer a missing count only
    // from the bounded, verified transcript. A conflicting count still fails.
    let messages=match count(&metadata,"messageCount")? {
        Some(n @ 1..=2000) => n as usize,
        Some(_) => return Err(ReadError::Compatibility),
        None => 0,
    };
    let complete_metadata = messages != 0 && format.is_some();
    Ok(ImportCard {
        id:id.to_owned(), fingerprint:fp.to_owned(), record:identity.finalize().into(), messages:[0;32],
        title:title.to_owned(), format:format.unwrap_or_else(||"Unknown format".into()),
        complete_metadata, source_name,source_digest,
        imported_at:provenance(&metadata,"importedAt",128)?.unwrap_or_else(||created.to_owned()),
        count:messages, attachment_count:0, attachment_bytes:0, archive:None,
        omitted_messages:count(&metadata,"omittedMessages")?,
        omitted_blocks:count(&metadata,"omittedBlocks")?,
        simulation:metadata["simulation"].as_bool().unwrap_or(false),snippet:None,
    })
}

fn columns() -> &'static str {
    "CASE WHEN length(CAST(i.id AS BLOB))<100 THEN i.id END,
     CASE WHEN length(CAST(i.fingerprint AS BLOB))=64 THEN i.fingerprint END,
     CASE WHEN length(CAST(i.title AS BLOB))<=4096 THEN i.title END,
     CASE WHEN length(CAST(i.provenance AS BLOB))<=65536 THEN i.provenance END,
     CASE WHEN length(CAST(i.created_at AS BLOB))<=128 THEN i.created_at END,
     EXISTS(SELECT 1 FROM tasks t WHERE t.id=i.id)"
}

fn tables(db: &Connection) -> Result<(), ReadError> {
    check_table(db, "imported_chats", IMPORT_TABLE)?;
    check_table(db, "chat_history", HISTORY_DDL)?;
    check_table(db, "tasks", "CREATE TABLE tasks(id TEXT PRIMARY KEY,json TEXT NOT NULL)")
}

// LiteralQuery returns UTF-16 positions. Derive both UTF-8 byte boundaries
// without slicing through a supplementary character.
fn hit(text:&str, query: &LiteralQuery) -> Option<Range<usize>> {
    let (start, len) = query.find(text,true,None)??;
    let mut offset=0;
    let mut first=None;
    for (byte, ch) in text.char_indices() {
        if offset==start { first=Some(byte); }
        offset += ch.len_utf16();
        if offset==start+len { return Some(first?..byte+ch.len_utf8()); }
    }
    None
}

fn body(
    roots: &OrdinarySourceRoots, db: &Connection, owner: &ImportCard, query: Option<&LiteralQuery>, deadline: Instant,
) -> Result<([u8;32], SavedImportedChat, usize),ReadError> {
    let mut digest=Sha256::new();
    digest.update(owner.record);
    let mut budget=SearchBudget{rows:2000,bytes:8*1024*1024,output:0,deadline};
    let mut stmt=db.prepare(&format!("SELECT {IMPORT_MESSAGE_COLUMNS} FROM chat_history WHERE task_id=?1 ORDER BY seq LIMIT 2001"))?;
    let mut rows=stmt.query([&owner.id])?;
    let mut messages=Vec::with_capacity(owner.count);
    let mut archive=ArchiveBudget::default();
    while let Some(row)=rows.next()? {
        let (id,role,text,raw)=(field(row,1)?,field(row,2)?,field(row,3)?,field(row,4)?);
        budget.consume(id.len()+role.len()+text.len()+raw.len())?;
        let metadata:Value=serde_json::from_str(raw).map_err(|_|ReadError::Compatibility)?;
        if id.is_empty() || id.len()>200 || metadata["id"]!=id || metadata["role"]!=role
            || !matches!(role,"user"|"assistant"|"system") || text.encode_utf16().count()>1_048_576 {
            return Err(ReadError::Stale);
        }
        digest.update(row.get::<_,i64>(0)?.to_le_bytes());
        digest_fields(&mut digest,&[id,role,text,raw]);
        let truncated=match metadata.get("captureTruncated") {
            None|Some(Value::Null)=>false,
            Some(Value::Bool(b))=>*b,
            _=>return Err(ReadError::Compatibility),
        };
        let (attachments, details) = archive.message(raw.as_bytes(), &metadata, id, role, text.len(),
            |sha256,size,mime| {
                if Instant::now() >= deadline { return None; }
                let project = archive_image_owner(&owner.id)?;
                let reference = json!({"id":sha256,"bytes":size,"mime":mime,"name":"Archived image"});
                let bytes = roots.saved_screenshot_bytes(&project, &reference).ok()?;
                (Instant::now() < deadline).then_some(bytes)
            })
            .ok_or(ReadError::Compatibility)?;
        messages.push(ImportMessage {
            role:role.to_owned(),at:provenance(&metadata,"at",512)?,truncated,
            text:text.to_owned(),hit:query.and_then(|q|hit(text,q)),
            attachments, details,
        });
    }
    if !archive.complete() || messages.is_empty() || (owner.count != 0 && messages.len()!=owner.count) {
        return Err(ReadError::Stale);
    }
    Ok((digest.finalize().into(), SavedImportedChat{messages}, 8*1024*1024-budget.bytes + archive.image_bytes))
}

fn snippet(message:&ImportMessage) -> Option<String> {
    let range=message.hit.as_ref()?;
    let before = message.text[..range.start].char_indices().rev().nth(49).map_or(0,|(at,_)|at);
    let text = &message.text[before..];
    let mut snippet=String::new();
    if before>0 { snippet.push('…'); }
    snippet.extend(text.chars().take(260));
    if text.chars().nth(260).is_some() { snippet.push('…'); }
    Some(snippet)
}

impl SavedImports {
    pub fn search(profile:Arc<OrdinaryProfile>, query:&str, deadline:Instant) -> Result<Self,ProfileError> {
        if query.encode_utf16().count()>200 || query.contains('\0') { return Err(ProfileError::InvalidRequest); }
        let query=query.trim_matches(|c:char|c=='\u{feff}' || c!='\u{85}' && c.is_whitespace());
        Self::load(profile,query.to_owned(),vec![0],None,deadline)
    }

    fn load(profile:Arc<OrdinaryProfile>, query:String, starts:Vec<usize>, prior:Option<[u8;32]>, deadline:Instant) -> Result<Self,ProfileError> {
        let roots=roots(profile.clone())?;
        let start=starts.last().copied().ok_or(ProfileError::InvalidRequest)?;
        let needle=LiteralQuery::new(&query);
        roots.with_bootstrap_db(deadline,|db|{
            tables(db)?;
            let mut index=Sha256::new();
            let mut budget=SearchBudget{rows:CATALOG_LIMIT,bytes:24*1024*1024,output:0,deadline};
            let mut items=Vec::new();
            let (mut total, mut end, mut consumed, mut lines)=(0,start,0,0);
            let mut stmt=db.prepare(&format!(
                "SELECT {} FROM imported_chats i ORDER BY i.created_at DESC,i.id LIMIT 25001",columns()))?;
            let mut rows=stmt.query([])?;
            while let Some(row)=rows.next()? {
                let mut current=card(row,&mut budget)?;
                index.update(current.record);
                total+=1;
                // Keep both sparse searches and dense result sets bounded.
                // A page with no results may still have a continuation.
                if total<=start || items.len()==PAGE || end-start>=200
                    || consumed>=12*1024*1024 || lines>=12_000 { continue; }
                let (revision, chat, bytes)=body(&roots,db,&current,needle.as_ref(),deadline)?;
                current.messages=revision;
                current.count=chat.messages.len();
                current.archive=chat.messages.first().and_then(|m|m.details.as_ref())
                    .and_then(|d|d.source.clone());
                current.attachment_count=chat.messages.iter().map(|m|m.attachments.len()).sum();
                current.attachment_bytes=chat.messages.iter()
                    .flat_map(|m|&m.attachments).map(|a|a.bytes().len()).sum();
                consumed+=bytes;
                lines+=chat.messages.len();
                end=total;
                if let Some(q)=&needle {
                    current.snippet=chat.messages.iter().rev().find_map(snippet);
                    if current.snippet.is_none() && !q.contains(&current.title) { continue; }
                }
                items.push(current);
            }
            let revision=index.finalize().into();
            if prior.is_some_and(|saved|saved!=revision) || start>total {
                return Err(ReadError::Stale);
            }
            Ok(Self{profile,query,revision,items,starts,end,total})
        })?.ok_or(ProfileError::MissingEntry)
    }

    pub fn items(&self) -> &[ImportCard] { &self.items }
    pub fn query(&self) -> &str { &self.query }
    pub fn total(&self) -> usize { self.total }
    pub fn range(&self) -> Range<usize> { *self.starts.last().unwrap_or(&0)..self.end }
    pub fn has_next(&self) -> bool { self.end<self.total }
    pub fn has_previous(&self) -> bool { self.starts.len()>1 }

    pub fn page(&self, forward:bool, deadline:Instant) -> Result<Self,ProfileError> {
        let mut starts=self.starts.clone();
        if forward && self.has_next() { starts.push(self.end); }
        else if !forward && self.has_previous() { starts.pop(); }
        else { return Err(ProfileError::InvalidRequest); }
        Self::load(self.profile.clone(),self.query.clone(),starts,Some(self.revision),deadline)
    }

    pub fn open(&self, index:usize, deadline:Instant) -> Result<SavedImportedChat,ProfileError> {
        let selected=self.items.get(index).ok_or(ProfileError::InvalidRequest)?;
        let roots=roots(self.profile.clone())?;
        let needle=LiteralQuery::new(&self.query);
        let binding = ImportedCopyBinding::from_card(selected);
        roots.with_bootstrap_db(deadline, |db| binding.read(&roots, db, needle.as_ref(), deadline))?
            .ok_or(ProfileError::MissingEntry)
    }

    pub fn review_removal(
        &self,
        index: usize,
        deadline: Instant,
    ) -> Result<crate::ordinary_profile::ImportedRemovalReview, String> {
        let selected = self.items.get(index).ok_or("Choose a saved imported conversation.")?;
        if !selected.complete_metadata {
            return Err("The original import format or message count is missing. This copy is read-only.".into());
        }
        crate::ordinary_profile::ImportedRemovalReview::capture(
            self.profile.clone(), ImportedCopyBinding::from_card(selected), deadline,
        )
    }
}



// The archive writer is pure and accepts only the existing validated import
// messages. The capture and destination authority stay with this module.
mod archive_writer { include!("ordinary_import_archive_writer.rs"); }
mod retained_files { include!("ordinary_import_retained_files.rs"); }

use std::io::{Seek, SeekFrom, Write};
use zeroize::Zeroizing;

pub struct ImportedChatImageArchive {
    profile: Arc<OrdinaryProfile>,
    binding: ImportedCopyBinding,
    title: String,
    kind: ImportedExportKind,
    payload: Zeroizing<Vec<u8>>,
    digest: String,
    summary: String,
}

enum ImportedExportKind {
    Archive,
    RetainedFiles { original_format: String, omissions: (Option<u64>, Option<u64>) },
    Markdown {
        format: String,
        complete_metadata: bool,
        omitted_messages: Option<u64>,
        omitted_blocks: Option<u64>,
        simulation: bool,
    },
}

impl ImportedExportKind {
    fn extension(&self) -> &str {
        match self {
            Self::Archive | Self::RetainedFiles { .. } => "zip",
            Self::Markdown { .. } => "md",
        }
    }

    fn capture(
        &self, roots: &OrdinarySourceRoots, db: &Connection, binding: &ImportedCopyBinding,
        title: &str, deadline: Instant,
    ) -> Result<(Zeroizing<Vec<u8>>, String, String), ReadError> {
        match self {
            Self::Archive => capture_image_archive(roots, db, binding, title, deadline),
            Self::RetainedFiles { original_format, omissions } => {
                let chat = binding.read(roots, db, None, deadline)?;
                retained_files::build(&chat, title, original_format, deadline, *omissions)
            }
            Self::Markdown { format, complete_metadata, omitted_messages, omitted_blocks, simulation } => {
                let chat = binding.read(roots, db, None, deadline)?;
                if chat.messages.iter().any(|m| m.details.is_some()) {
                    return Err(ReadError::Compatibility);
                }
                let count = chat.messages.len();
                let shortened = chat.messages.iter().filter(|m| m.truncated).count();
                let attachments: usize = chat.messages.iter().map(|m| m.attachments.len()).sum();
                let known_count = |value: Option<u64>| value.map_or_else(|| "unknown".into(), |n| n.to_string());
                let omitted_messages = known_count(*omitted_messages);
                let omitted_blocks = known_count(*omitted_blocks);
                let summary = format!(
                    "{count} retained messages · {shortened} shortened captures · Original omitted messages: {omitted_messages} · Original omitted content blocks: {omitted_blocks} · {attachments} retained attachment records excluded. Other attachment omissions may be unknown."
                );
                let quoted = |value: &str| serde_json::to_string(value).map_err(|_|ReadError::Compatibility);
                let mut payload = Zeroizing::new(Vec::new());
                append_markdown(&mut payload, &format!(
                    "# Saved imported conversation\n\nTitle: {}\n\nSource format: {}\n\n{}\n\n{}\n\n{}\n\nThis file contains the retained unfiltered message text. Original attachments and other content not present in the saved import are unavailable. No project chat, live provider conversation, or original source file is included.\n\n",
                    quoted(title)?, quoted(format)?, summary,
                    if *complete_metadata { "Saved import format and message count are recorded." } else { "Original import format or message count was not recorded. The message count is from the verified saved copy." },
                    if *simulation { "Source is marked as a simulation." } else { "Source is a saved imported copy." }
                ), deadline)?;
                for (index, message) in chat.messages.iter().enumerate() {
                    let role = match message.role.as_str() {
                        "user" => "User",
                        "assistant" => "Assistant",
                        "system" => "System",
                        _ => return Err(ReadError::Compatibility),
                    };
                    let at = message.at.as_deref().map(quoted).transpose()?.unwrap_or_else(|| "unavailable".into());
                    append_markdown(&mut payload, &format!(
                        "## Message {} · {role}\n\nDate: {at}\n\n{}{}",
                        index + 1,
                        if message.truncated { "[Original saved capture shortened.]\n\n" } else { "" },
                        if message.attachments.is_empty() { "" } else { "[Saved attachment data omitted from this Markdown.]\n\n" }
                    ), deadline)?;
                    append_markdown(&mut payload, &message.text, deadline)?;
                    append_markdown(&mut payload, "\n\n", deadline)?;
                }
                if Instant::now() >= deadline || payload.is_empty() {
                    return Err(ReadError::Compatibility);
                }
                let digest = format!("{:x}", Sha256::digest(payload.as_slice()));
                Ok((payload, digest, summary))
            }
        }
    }
}

fn append_markdown(payload: &mut Vec<u8>, text: &str, deadline: Instant) -> Result<(), ReadError> {
    // The verified imported body already bounds the source to 8 MiB and
    // 2,000 rows. Allow explicit date/role/omission headings without growing
    // past a separate total output limit.
    const LIMIT: usize = 16 * 1024 * 1024;
    if Instant::now() >= deadline || payload.len().checked_add(text.len()).is_none_or(|n|n > LIMIT) {
        return Err(ReadError::Compatibility);
    }
    payload.extend_from_slice(text.as_bytes());
    Ok(())
}

fn capture_image_archive(
    roots: &OrdinarySourceRoots,
    db: &Connection,
    binding: &ImportedCopyBinding,
    title: &str,
    deadline: Instant,
) -> Result<(Zeroizing<Vec<u8>>, String, String), ReadError> {
    let chat = binding.read(roots, db, None, deadline)?;
    if Instant::now() >= deadline || chat.messages.first().and_then(|m|m.details.as_ref())
        .and_then(|d|d.source.as_ref()).is_none() {
        return Err(ReadError::Compatibility);
    }
    let rows: Vec<_> = chat.messages.into_iter().map(|m| musebench_core::conversation_import::Message {
        role: m.role,
        text: m.text,
        at: m.at,
        attachments: m.attachments,
        capture_truncated: m.truncated,
        details: m.details,
    }).collect();
    let (payload, digest, summary) = archive_writer::build(title, &rows, deadline)
        .map_err(|_|ReadError::Compatibility)?;
    if Instant::now() >= deadline || payload.is_empty()
        || format!("{:x}", Sha256::digest(payload.as_slice())) != digest {
        return Err(ReadError::Compatibility);
    }
    Ok((payload,digest,summary))
}

impl SavedImports {
    /// A catalog index is meaningful only within this retained review. Resolve
    /// the original imported record and complete ordered history before every
    /// archive capture; never turn an arbitrary task ID into export authority.
    pub fn review_image_archive(&self, index: usize, deadline: Instant) -> Result<ImportedChatImageArchive,ProfileError> {
        let selected = self.items.get(index).ok_or(ProfileError::InvalidRequest)?;
        if selected.archive.is_none() { return Err(ProfileError::InvalidRequest); }
        self.review_export(selected, ImportedExportKind::Archive, deadline)
    }

    /// Keep the local ZIP option separate from text-only Markdown and
    /// verified native history archives with original message provenance.
    pub fn review_retained_files(
        &self,
        index: usize,
        deadline: Instant,
    ) -> Result<ImportedChatImageArchive, ProfileError> {
        let selected = self.items.get(index).ok_or(ProfileError::InvalidRequest)?;
        if selected.archive.is_some() || selected.simulation || selected.attachment_count == 0
            || !matches!(selected.format.as_str(), "ChatGPT" | "Claude" | "MuseBench")
        {
            return Err(ProfileError::InvalidRequest);
        }
        self.review_export(selected, ImportedExportKind::RetainedFiles {
            original_format: selected.format.clone(),
            omissions: (selected.omitted_messages, selected.omitted_blocks),
        }, deadline)
    }

    /// Export all retained message text for a non-archive import. Use the
    /// same record binding and destination recapture as the archive writer.
    pub fn review_markdown(&self, index: usize, deadline: Instant) -> Result<ImportedChatImageArchive,ProfileError> {
        let selected = self.items.get(index).ok_or(ProfileError::InvalidRequest)?;
        if selected.archive.is_some() { return Err(ProfileError::InvalidRequest); }
        let kind = ImportedExportKind::Markdown {
            format: selected.format.clone(),
            complete_metadata: selected.complete_metadata,
            omitted_messages: selected.omitted_messages,
            omitted_blocks: selected.omitted_blocks,
            simulation: selected.simulation,
        };
        self.review_export(selected, kind, deadline)
    }

    fn review_export(&self, selected: &ImportCard, kind: ImportedExportKind, deadline: Instant) -> Result<ImportedChatImageArchive,ProfileError> {
        let roots = roots(self.profile.clone())?;
        let binding = ImportedCopyBinding::from_card(selected);
        let (payload, digest, summary) = roots.with_bootstrap_db(deadline, |db| {
            kind.capture(&roots, db, &binding, &selected.title, deadline)
        })?.ok_or(ProfileError::MissingEntry)?;
        Ok(ImportedChatImageArchive {
            profile: self.profile.clone(), binding, title: selected.title.clone(), kind, payload, digest, summary,
        })
    }
}

impl ImportedChatImageArchive {
    pub fn summary(&self) -> &str { &self.summary }
    pub fn digest(&self) -> &str { &self.digest }
    pub fn bytes(&self) -> usize { self.payload.len() }

    /// The caller holds the original save grant. Reopen the exact imported
    /// record and reconstruct all reviewed bytes after the destination modal,
    /// then write only while the same grant remains current. No source writes.
    pub fn write(self, mut destination: crate::windows_services::ImportedTranscriptDestination, current: impl Fn() -> bool) -> Result<usize,ProfileError> {
        if !current() { return Err(ProfileError::IdentityChanged); }
        let output = destination.file_mut();
        let identity = file_identity(output)?;
        if output.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() != 0 {
            return Err(ProfileError::InvalidRequest);
        }
        let path = Zeroizing::new(normalized_path(output,0)?);
        if !Path::new(path.as_str()).extension().is_some_and(|ext|ext.eq_ignore_ascii_case(self.kind.extension())) {
            return Err(ProfileError::InvalidRequest);
        }
        let roots = roots(self.profile.clone())?;
        let deadline = Instant::now() + Duration::from_secs(30);
        let written = roots.with_bootstrap_db(deadline, |db| {
            let (payload,digest,summary) = self.kind.capture(&roots, db, &self.binding, &self.title, deadline)?;
            if payload.as_slice() != self.payload.as_slice() || digest != self.digest
                || summary != self.summary || Instant::now() >= deadline || !current() {
                return Err(ReadError::Stale);
            }
            if file_identity(output).map_err(|_| ReadError::Stale)? != identity { return Err(ReadError::Stale); }
            output.seek(SeekFrom::Start(0)).map_err(|_|ReadError::Stale)?;
            for chunk in payload.chunks(64 * 1024) {
                if !current() || Instant::now() >= deadline { return Err(ReadError::Stale); }
                output.write_all(chunk).map_err(|_|ReadError::Stale)?;
            }
            if !current() || Instant::now() >= deadline { return Err(ReadError::Stale); }
            output.set_len(payload.len() as u64).map_err(|_|ReadError::Stale)?;
            output.sync_all().map_err(|_|ReadError::Stale)?;
            if output.metadata().map_err(|_|ReadError::Stale)?.len() != payload.len() as u64 {
                return Err(ReadError::Stale);
            }
            let mut block = Zeroizing::new([0u8;64*1024]);
            let mut at=0;
            while at < payload.len() {
                if !current() || Instant::now() >= deadline { return Err(ReadError::Stale); }
                let n = output.seek_read(&mut block[..],at as u64).map_err(|_|ReadError::Stale)?;
                if n == 0 || payload.get(at..at+n) != Some(&block[..n]) {
                    return Err(ReadError::Stale);
                }
                at+=n;
            }
            if file_identity(output).map_err(|_| ReadError::Stale)? != identity { return Err(ReadError::Stale); }
            if !current() { return Err(ReadError::Stale); }
            Ok(payload.len())
        })?.ok_or(ProfileError::MissingEntry)?;
        if Instant::now() >= deadline || !current() { return Err(ProfileError::IdentityChanged); }
        destination.publish().map_err(|_| ProfileError::IdentityChanged)?;
        Ok(written)
    }
}
