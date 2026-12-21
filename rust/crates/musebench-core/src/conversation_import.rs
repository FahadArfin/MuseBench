//! Convert an already-held export snapshot into inert conversations.
//! The caller owns file selection, digest revalidation, and preview lifetime.
mod attachments;
mod portable;
mod rows;
mod timestamp;
mod zip;

use crate::work::error::utf16_prefix;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{io, time::Instant};

pub use attachments::{
    Attachment, CONVERSATION_ATTACHMENTS, MESSAGE_ATTACHMENT_BYTES, MESSAGE_ATTACHMENTS, SELECTED_ATTACHMENT_BYTES,
    ARCHIVE_IMAGE_BYTES, ARCHIVE_PART_IMAGE_BYTES, ARCHIVE_IMAGE_TOTAL, ARCHIVE_MESSAGE_IMAGES, ARCHIVE_MESSAGE_ATTACHMENTS,
};
pub use portable::{valid_archive_date, ArchiveDetails, ArchiveSource, ArchivedReference, ImageComment, ARCHIVE_MESSAGE_DETAIL_BYTES, CHAT_DETAILS};

pub const SOURCE_BYTES: usize = 128 * 1024 * 1024;
pub const DECODED_BYTES: usize = 32 * 1024 * 1024;
pub const SELECTED_CONVERSATIONS: usize = 100;
pub const SELECTED_BYTES: usize = 2 * 1024 * 1024;
pub const SELECTED_MESSAGES: usize = 2_000;
pub const SELECTED_INDEX_TERMS: usize = 20_000;
const CONVERSATIONS: usize = 2_000;
const MESSAGES: usize = 50_000;
const MESSAGE_BYTES: usize = 1024 * 1024;
// The native history writer retains messages by UTF-16 units, not UTF-8 bytes.
pub const ARCHIVE_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
pub const ARCHIVE_MESSAGE_UTF16: usize = 1024 * 1024;
const TEXT_BYTES: usize = 16 * 1024 * 1024;
const TIMEOUT: &str = "Conversation import exceeded its time limit. Choose a smaller export.";
const BAD_TYPE: &str = "Choose a JSON, ZIP, Markdown or text export.";

#[derive(Clone, Default, Debug)]
pub struct Export {
    pub conversations: Vec<Conversation>,
    pub skipped_conversations: usize,
    pub text_bytes: usize,
    pub attachment_bytes: usize,
    pub image_bytes: usize,
    pub attachment_count: usize,
}

#[derive(Clone, Debug)]
pub struct Conversation {
    pub title: String,
    pub format: String,
    pub source_id: Option<String>,
    pub messages: Vec<Message>,
    pub text_bytes: usize,
    pub attachment_bytes: usize,
    pub image_bytes: usize,
    pub attachment_count: usize,
    pub index_terms: usize,
    pub omitted_messages: usize,
    pub omitted_blocks: usize,
    /// Original omission counts for an explicitly marked retained copy; null means unknown.
    pub retained_omissions: Option<(Option<u64>, Option<u64>)>,
    pub fingerprint: String,
}

// Field order and explicit null dates are part of the stored fingerprint.
#[derive(Clone, Debug, Serialize)]
pub struct Message {
    pub role: String,
    pub text: String,
    pub at: Option<String>,
    // Keep text-only imports byte-for-byte compatible with previous fingerprints.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Attachment>,
    #[serde(rename = "captureTruncated", skip_serializing_if = "not_truncated")]
    pub capture_truncated: bool,
    #[serde(rename = "archiveDetails", skip_serializing_if = "Option::is_none")]
    pub details: Option<ArchiveDetails>,
}

fn not_truncated(value: &bool) -> bool { !*value }

fn deadline_check(deadline: Instant) -> Result<(), String> {
    if Instant::now() >= deadline {
        return Err(TIMEOUT.into());
    }
    Ok(())
}

fn clean_char(ch: char) -> char {
    match ch {
        '\x00'..='\x1f' | '\x7f' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => ' ',
        _ => ch,
    }
}

fn prefix(text: &str) -> Result<String, String> {
    utf16_prefix(text, 200)
        .ok_or_else(|| "The export contains a name split across a UTF-16 character.".into())
}

/// The only part of the selected path suitable for saved provenance.
pub fn source_name(file_name: &str) -> Result<String, String> {
    if file_name.encode_utf16().take(32_769).count() > 32_768 {
        return Err("Choose a shorter local export path.".into());
    }
    let name = file_name.rsplit(['/', '\\']).next().unwrap_or_default();
    if name.is_empty() {
        return Err(BAD_TYPE.into());
    }
    prefix(&name.chars().map(clean_char).collect::<String>())
}

fn decode(bytes: &[u8]) -> Result<&str, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Export must contain valid UTF-8 text.")?;
    Ok(text.strip_prefix('\u{feff}').unwrap_or(text))
}

pub fn parse(bytes: &[u8], file_name: &str, deadline: Instant) -> Result<Export, String> {
    parse_inner(bytes, file_name, deadline, None)
}

/// Native import can retain locally referenced third-party ZIP images outside
/// the inline metadata budget only when a bounded raster decoder is available.
pub fn parse_with_image_validation(
    bytes: &[u8],
    file_name: &str,
    deadline: Instant,
    validator: fn(&[u8], &str) -> bool,
) -> Result<Export, String> {
    parse_inner(bytes, file_name, deadline, Some(validator))
}

type ImageValidator = fn(&[u8], &str) -> bool;

fn parse_inner(
    bytes: &[u8],
    file_name: &str,
    deadline: Instant,
    validator: Option<ImageValidator>,
) -> Result<Export, String> {
    deadline_check(deadline)?;
    if bytes.len() > SOURCE_BYTES {
        return Err("Export exceeds the 128 MiB file limit.".into());
    }
    let display_name = source_name(file_name)?;
    let (_, suffix) = file_name.rsplit_once('.').ok_or(BAD_TYPE)?;
    let mut reader = rows::Reader::new(deadline);
    if suffix.eq_ignore_ascii_case("zip") {
        zip::read(bytes, deadline, |part, assets| {
            assets.validator = validator;
            reader.json(decode(part)?, Some(assets))
        })?;
        if reader.output.conversations.is_empty() {
            return Err("ZIP has no readable conversation JSON entries.".into());
        }
    } else {
        if bytes.len() > DECODED_BYTES {
            return Err("Export exceeds the 32 MiB decoded-text limit.".into());
        }
        if suffix.eq_ignore_ascii_case("json") {
            reader.json(decode(bytes)?, None)?;
        } else if suffix.eq_ignore_ascii_case("md") || suffix.eq_ignore_ascii_case("txt") {
            reader.plain(decode(bytes)?, &display_name)?;
        } else {
            return Err(BAD_TYPE.into());
        }
        if reader.output.conversations.is_empty() {
            return Err("The export contains no readable user or assistant text.".into());
        }
    }
    deadline_check(deadline)?;
    Ok(reader.output)
}

// Stream compact JSON directly into SHA-256. Re-escaping every control character
// in a large conversation must not require another full serialized export.
struct FingerprintSink {
    digest: Sha256,
    deadline: Instant,
}

impl io::Write for FingerprintSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        for chunk in bytes.chunks(64 * 1024) {
            if Instant::now() >= self.deadline {
                return Err(io::Error::other(TIMEOUT));
            }
            self.digest.update(chunk);
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn fingerprint(conversation: &Conversation, deadline: Instant) -> Result<String, String> {
    use io::Write;

    // Matches conversationFingerprintInput in src/shared/conversation-import.mjs.
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Input<'a> {
        format: &'a str,
        source_id: Option<&'a str>,
        title: &'a str,
        messages: &'a [Message],
        #[serde(skip_serializing_if = "Option::is_none")]
        retained_omissions: Option<(Option<u64>, Option<u64>)>,
    }

    let input = Input {
        format: &conversation.format,
        source_id: conversation.source_id.as_deref(),
        title: &conversation.title,
        messages: &conversation.messages,
        retained_omissions: conversation.retained_omissions,
    };
    let mut sink = FingerprintSink {
        digest: Sha256::new(),
        deadline,
    };
    let mut writer = io::BufWriter::new(&mut sink);
    serde_json::to_writer(&mut writer, &input).map_err(|error| error.to_string())?;
    writer.flush().map_err(|error| error.to_string())?;
    drop(writer);
    Ok(format!("{:x}", sink.digest.finalize()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    #[test]
    fn full_history_archive_preserves_long_multilingual_row_and_large_details() {
        // One retained UTF-16-bounded row exceeds the normal 2 MiB selection
        // limit. Image comments also exceed the old 64 KiB detail limit.
        let text = "界".repeat(800_000);
        let note = "界".repeat(1000);
        let comments = vec![json!({"text":note,"x":0.25,"y":0.75}); 40];
        let source = json!({
            "format":"musebench-conversations","version":1,"conversations":[{
                "title":"Long retained history","coverage":"app-received","requestOrigin":"history",
                "createdAt":null,"updatedAt":null,"messageCount":2,"excludedSystemMessages":0,
                "truncatedCaptures":0,"attachmentCount":0,"annotationCount":40,
                "withheldForPrivacy":0,"unavailableReferences":1,"messages":[
                    {"ordinal":1,"role":"user","text":text,"at":null,"attachments":[{
                        "name":"Sent image","sha256":"a".repeat(64),"mime":"image/png",
                        "available":false,"archivePath":"","annotation":{"comments":comments}
                    }]},
                    {"ordinal":2,"role":"assistant","text":"Following message","at":null}
                ]
            }]
        });
        let bytes = serde_json::to_vec(&source).unwrap();
        let export = parse(&bytes, "conversations.json", Instant::now() + Duration::from_secs(10)).unwrap();
        assert_eq!(export.conversations.len(), 2);
        assert_eq!(export.conversations[0].messages.len(), 1);
        let retained = &export.conversations[0].messages[0];
        assert_eq!(retained.text, text);
        let details = retained.details.as_ref().unwrap();
        assert!(details.checked_size(&retained.attachments).unwrap() > 64 * 1024);
        assert_eq!(details.references[0].comments.len(), 40);
        assert_eq!(details.references[0].comments[0].text, note);
        assert_eq!(details.source.as_ref().unwrap().parts, 2);
        assert_eq!(export.conversations[1].messages[0].text, "Following message");
        assert_eq!(export.conversations[1].messages[0].details.as_ref().unwrap().ordinal, 2);
        assert_eq!(export.text_bytes, text.len() + "Following message".len());
    }

    #[test]
    fn full_history_archive_keeps_legacy_text_limit_and_caps_retained_utf16() {
        let text = "界".repeat(ARCHIVE_MESSAGE_UTF16 + 1);
        let archive = json!({"format":"musebench-conversations","version":1,"conversations":[{
            "title":"Too long","coverage":"app-received","requestOrigin":"history",
            "createdAt":null,"updatedAt":null,"messageCount":1,"excludedSystemMessages":0,
            "truncatedCaptures":0,"attachmentCount":0,"annotationCount":0,
            "withheldForPrivacy":0,"unavailableReferences":0,"messages":[
                {"ordinal":1,"role":"assistant","text":text,"at":null}
            ]
        }]});
        let deadline = Instant::now() + Duration::from_secs(10);
        assert!(parse(&serde_json::to_vec(&archive).unwrap(), "conversation.json", deadline).is_err());
        assert!(parse(text.as_bytes(), "legacy.txt", deadline).is_err());
    }

    #[test]
    fn retained_archive_provenance_requires_contiguous_bounded_excerpt() {
        let mut archive = json!({"format":"musebench-conversations","version":1,"conversations":[{
            "title":"Retained part","coverage":"app-received","requestOrigin":"history",
            "createdAt":null,"updatedAt":null,"messageCount":2,"excludedSystemMessages":0,
            "truncatedCaptures":0,"attachmentCount":0,"annotationCount":0,
            "withheldForPrivacy":0,"unavailableReferences":0,
            "retainedArchiveSource":{"coverage":"app-received","requestOrigin":"history",
                "createdAt":null,"updatedAt":null,"messageCount":8,"excludedSystemMessages":2,
                "truncatedCaptures":1,"attachmentCount":0,"annotationCount":0,
                "withheldForPrivacy":0,"unavailableReferences":0,"part":2,"parts":3},
            "messages":[
                {"ordinal":1,"retainedArchiveOrdinal":4,"role":"user","text":"Retained","at":null},
                {"ordinal":2,"retainedArchiveOrdinal":5,"role":"assistant","text":"Reply","at":null}
            ]
        }]});
        let read = |value: &serde_json::Value| parse(&serde_json::to_vec(value).unwrap(),
            "conversations.json", Instant::now() + Duration::from_secs(10));
        let accepted = read(&archive).unwrap();
        let rows = &accepted.conversations[0].messages;
        let first = rows[0].details.as_ref().unwrap();
        assert_eq!(first.ordinal, 1);
        assert_eq!(first.retained_archive_ordinal, Some(4));
        assert_eq!(first.retained_archive_source.as_ref().unwrap().excluded_system_messages, 2);
        assert_eq!(rows[1].details.as_ref().unwrap().retained_archive_ordinal, Some(5));

        archive["conversations"][0]["messages"][1]["retainedArchiveOrdinal"] = json!(6);
        assert!(read(&archive).is_err());
        archive["conversations"][0]["messages"][1]["retainedArchiveOrdinal"] = json!(5);
        archive["conversations"][0]["retainedArchiveSource"]["messageCount"] = json!(5);
        assert!(read(&archive).is_err());
        archive["conversations"][0]["retainedArchiveSource"]["messageCount"] = json!(8);
        archive["conversations"][0]["retainedArchiveSource"]["requestOrigin"] = json!("initial");
        assert!(read(&archive).is_err());
    }

    // A valid 1x1 PNG with a large ancillary text chunk retains the same pixels
    // across all sizes while exercising exact archival byte preservation.
    fn archive_png(size: usize) -> Vec<u8> {
        fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], payload: &[u8]) {
            let mut crc = flate2::Crc::new();
            crc.update(kind);
            crc.update(payload);
            out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(payload);
            out.extend_from_slice(&crc.sum().to_be_bytes());
        }
        let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
        chunk(&mut image, b"IHDR", &[0,0,0,1,0,0,0,1,8,6,0,0,0]);
        let mut compressed = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        std::io::Write::write_all(&mut compressed, &[0,0,0,0,255]).unwrap();
        let idat = compressed.finish().unwrap();
        let mut notes = b"Comment\0".to_vec();
        notes.resize(size - image.len() - idat.len() - 36, b'x');
        chunk(&mut image, b"tEXt", &notes);
        chunk(&mut image, b"IDAT", &idat);
        chunk(&mut image, b"IEND", &[]);
        assert_eq!(image.len(), size);
        image
    }

    #[test]
    fn referenced_third_party_image_uses_separate_budget_without_native_provenance() {
        use crate::chat_transcript::archive::{Kind, Writer};
        let deadline = Instant::now() + Duration::from_secs(10);
        let png = archive_png(1024 * 1024);
        let mut zip = Vec::new();
        let mut writer = Writer::new(&mut zip, deadline).unwrap();
        let member = writer.file(Kind::Png, &png).unwrap();
        let reference = json!({"name":"Screenshot.png", "archivePath":member,"size":png.len()});
        let mut annotated = reference.clone();
        annotated["annotation"] = json!({"note":"not portable"});
        let mut conflict = reference.clone();
        conflict["mime"] = json!("image/jpeg");
        let mut wrong_hash = reference.clone();
        wrong_hash["sha256"] = json!("0".repeat(64));
        let source = json!({"name":"Offline sample", "chat_messages":[
            {"sender":"human","text":"Inspect","files":[reference, reference, annotated, conflict, wrong_hash]},
            {"sender":"assistant","text":"Text only","files":[{"url":"https://example.invalid/Screenshot.png","name":"Screenshot.png"}]}
        ]});
        writer.finish(&serde_json::to_vec(&source).unwrap()).unwrap();
        let inline_only = parse(&zip, "chat.zip", deadline).unwrap();
        assert_eq!(inline_only.attachment_count, 0);
        let rejected = parse_with_image_validation(&zip, "chat.zip", deadline, |_, _| false).unwrap();
        assert_eq!(rejected.attachment_count, 0);
        let checked = parse_with_image_validation(&zip, "chat.zip", deadline,
            |bytes, mime| bytes.len() == 1024 * 1024 && mime == "image/png").unwrap();
        assert_eq!((checked.attachment_count, checked.attachment_bytes, checked.image_bytes), (1, 0, png.len()));
        let row = &checked.conversations[0];
        assert_eq!(row.omitted_blocks, 4);
        assert!(row.messages[0].details.is_none());
        assert_eq!(row.messages[0].attachments[0].bytes(), png.as_slice());
        assert!(row.messages[1].attachments.is_empty());
    }

    #[test]
    fn full_history_archive_external_image_preserves_large_zip_payload() {
        use crate::chat_transcript::archive::{Kind, Writer};
        let deadline = Instant::now() + Duration::from_secs(10);
        let image = archive_png(1024 * 1024);
        let mut zip = Vec::new();
        let mut writer = Writer::new(&mut zip, deadline).unwrap();
        let path = writer.file(Kind::Png, &image).unwrap();
        let hash = format!("{:x}", Sha256::digest(&image));
        let source = json!({"format":"musebench-conversations","version":1,"conversations":[{
            "title":"External media","coverage":"app-received","requestOrigin":"history",
            "createdAt":null,"updatedAt":null,"messageCount":1,"excludedSystemMessages":0,
            "truncatedCaptures":0,"attachmentCount":1,"annotationCount":0,
            "withheldForPrivacy":0,"unavailableReferences":0,"messages":[{
                "ordinal":1,"role":"user","text":"Review this image","at":null,"attachments":[{
                    "name":"Large screenshot.png","sha256":hash,"mime":"image/png",
                    "size":image.len(),"archivePath":path
                }]
            }]
        }]});
        writer.finish(&serde_json::to_vec(&source).unwrap()).unwrap();
        let parsed = parse(&zip, "chat.zip", deadline).unwrap();
        assert_eq!(parsed.image_bytes, image.len());
        assert_eq!(parsed.attachment_bytes, 0);
        let chat = &parsed.conversations[0];
        assert_eq!(chat.image_bytes, image.len());
        assert_eq!(chat.attachment_count, 1);
        let attached = &chat.messages[0].attachments[0];
        assert_eq!(attached.archive_image_mime(), Some("image/png"));
        assert_eq!(attached.bytes(), image.as_slice());
        assert_eq!(attached.sha256(), hash);
        assert!(Attachment::from_archive_image("wrong.webp", &image, "image/webp").is_none());
        assert!(Attachment::from_bytes("generic.png", &image).is_none());
    }

    #[test]
    fn full_history_archive_splits_on_logical_external_image_bytes() {
        use crate::chat_transcript::archive::{Kind, Writer};
        let deadline = Instant::now() + Duration::from_secs(20);
        let image = archive_png(ARCHIVE_IMAGE_BYTES);
        let mut zip = Vec::new();
        let mut writer = Writer::new(&mut zip, deadline).unwrap();
        let path = writer.file(Kind::Png, &image).unwrap();
        let hash = format!("{:x}", Sha256::digest(&image));
        let messages: Vec<_> = (1..=5).map(|ordinal| json!({"ordinal":ordinal,"role":"user",
            "text":"Review this image","at":null,"attachments":[{
                "name":"Repeated screenshot.png","sha256":hash,"mime":"image/png",
                "size":image.len(),"archivePath":path
            }]})).collect();
        let source = json!({"format":"musebench-conversations","version":1,"conversations":[{
            "title":"External media","coverage":"app-received","requestOrigin":"history",
            "createdAt":null,"updatedAt":null,"messageCount":5,"excludedSystemMessages":0,
            "truncatedCaptures":0,"attachmentCount":5,"annotationCount":0,
            "withheldForPrivacy":0,"unavailableReferences":0,"messages":messages
        }]});
        writer.finish(&serde_json::to_vec(&source).unwrap()).unwrap();
        let parsed = parse(&zip, "chat.zip", deadline).unwrap();
        assert_eq!(parsed.image_bytes, 5 * ARCHIVE_IMAGE_BYTES);
        assert_eq!(parsed.conversations.len(), 2);
        assert_eq!(parsed.conversations[0].image_bytes, ARCHIVE_PART_IMAGE_BYTES);
        assert_eq!(parsed.conversations[0].messages.len(), 4);
        assert_eq!(parsed.conversations[1].image_bytes, ARCHIVE_IMAGE_BYTES);
        assert_eq!(parsed.conversations[1].messages.len(), 1);
    }
}
