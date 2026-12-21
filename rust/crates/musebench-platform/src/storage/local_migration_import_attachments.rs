//! Validate embedded archived files identically when reading an imported
//! conversation and when carrying its metadata to a detached Code candidate.
use base64::{engine::general_purpose::STANDARD, Engine as _};
use musebench_core::conversation_import::{
    valid_archive_date, ArchiveDetails, ArchiveSource, Attachment, CHAT_DETAILS, ARCHIVE_MESSAGE_BYTES,
    CONVERSATION_ATTACHMENTS, MESSAGE_ATTACHMENTS, MESSAGE_ATTACHMENT_BYTES,
    ARCHIVE_IMAGE_BYTES, ARCHIVE_PART_IMAGE_BYTES, ARCHIVE_MESSAGE_ATTACHMENTS, ARCHIVE_MESSAGE_IMAGES,
    SELECTED_ATTACHMENT_BYTES, SELECTED_BYTES, SELECTED_MESSAGES,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Saved {
    id: String,
    role: String,
    at: Option<String>,
    capture_truncated: bool,
    #[serde(default)]
    archive_attachments: Vec<Member>,
    archive_details: Option<ArchiveDetails>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Member {
    Inline(InlineMember),
    ArchiveImage(ArchiveImageMember),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InlineMember {
    name: String,
    sha256: String,
    size: usize,
    base64: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ArchiveImageMember {
    name: String,
    sha256: String,
    size: usize,
    archive_image_mime: String,
}

pub(crate) fn archive_image_owner(chat_id: &str) -> Option<String> {
    if !chat_id.starts_with("import:") || !(8..100).contains(&chat_id.len())
        || !chat_id[7..].bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-'|b'_'|b'.')) {
        return None;
    }
    Some(format!("MuseBench imported archive v1\0{chat_id}"))
}

fn image_extension(sha256: &str, mime: &str) -> Option<&'static str> {
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    match mime {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/webp" => Some("webp"),
        _ => None,
    }
}

pub(crate) fn archive_image_path(chat_id: &str, sha256: &str, mime: &str) -> Option<String> {
    let owner = archive_image_owner(chat_id)?;
    let ext = image_extension(sha256, mime)?;
    Some(format!("code-images/{:x}/{sha256}.{ext}", Sha256::digest(owner.as_bytes())))
}

#[derive(Default)]
pub(crate) struct ArchiveBudget {
    pub(crate) count: usize,
    pub(crate) bytes: usize,
    pub(crate) image_bytes: usize,
    rows: usize,
    text: usize,
    history: usize,
    oversized: bool,
    source: Option<ArchiveSource>,
    retained_first: Option<usize>,
    last: usize,
    detail_bytes: usize,
    truncated: usize,
    available: usize,
    missing: usize,
    withheld: usize,
    notes: usize,
}

impl ArchiveBudget {
    pub(crate) fn message(
        &mut self, raw: &[u8], metadata: &Value, id: &str, role: &str, text_bytes: usize,
        mut read_image: impl FnMut(&str, usize, &str) -> Option<Vec<u8>>,
    ) -> Option<(Vec<Attachment>, Option<ArchiveDetails>)> {
        self.rows = self.rows.checked_add(1)?;
        self.text = self.text.checked_add(text_bytes)?;
        self.history = self.history.checked_add(raw.len())?.checked_add(text_bytes)?
            .checked_add(id.len())?.checked_add(role.len())?;
        let files = metadata.get("archiveAttachments");
        let details = metadata.get("archiveDetails");
        let (text_limit, meta_limit) = if details.is_some() {
            (ARCHIVE_MESSAGE_BYTES, 2 * 1024 * 1024)
        } else {
            (1024 * 1024, 1024 * 1024)
        };
        self.oversized |= raw.len() > meta_limit || text_bytes > text_limit;
        // A native part is contiguous, including empty and metadata-only rows.
        if self.rows > 1 && self.source.is_some() != details.is_some() { return None; }
        // Legacy conversations without archived bytes retain their prior limits.
        if files.is_none() && details.is_none() && self.count == 0 {
            return Some((Vec::new(), None));
        }
        let total_text_limit = if self.rows == 1 && details.is_some() {
            ARCHIVE_MESSAGE_BYTES
        } else {
            SELECTED_BYTES
        };
        if self.history > 8 * 1024 * 1024 || self.rows > SELECTED_MESSAGES
            || self.text > total_text_limit || self.oversized
        {
            return None;
        }
        if files.is_none() && details.is_none() { return Some((Vec::new(), None)); }
        if let Some(files) = files {
            let max = if details.is_some() { ARCHIVE_MESSAGE_ATTACHMENTS } else { MESSAGE_ATTACHMENTS };
            if !(1..=max).contains(&files.as_array()?.len()) { return None; }
        }
        if id.is_empty() || id.len() > 200 || id.contains('\0')
            || !matches!(role, "user" | "assistant")
        {
            return None;
        }
        // Parse the original row to catch duplicate fields before accepting
        // the copy that is materialized by serde_json::Value.
        let saved: Saved = serde_json::from_slice(raw).ok()?;
        if saved.id != id || saved.role != role
            || details.is_some() != saved.archive_details.is_some()
            || (saved.archive_details.is_none() && saved.capture_truncated)
            || saved.at.as_ref().is_some_and(|s| s.len() > 512 || s.contains('\0'))
        {
            return None;
        }
        self.count = self.count.checked_add(saved.archive_attachments.len())?;
        if self.count > CONVERSATION_ATTACHMENTS { return None; }
        let mut remaining = MESSAGE_ATTACHMENT_BYTES;
        let mut out = Vec::with_capacity(saved.archive_attachments.len());
        let mut images = 0usize;
        let mut inline = 0usize;
        for (index, file) in saved.archive_attachments.into_iter().enumerate() {
            let checked = match file {
                Member::Inline(file) => {
                    inline += 1;
                    remaining = remaining.checked_sub(file.size)?;
                    self.bytes = self.bytes.checked_add(file.size)?;
                    if inline > MESSAGE_ATTACHMENTS || self.bytes > SELECTED_ATTACHMENT_BYTES
                        || file.sha256.len() != 64 || file.base64.len() != file.size.div_ceil(3) * 4 {
                        return None;
                    }
                    let bytes = STANDARD.decode(&file.base64).ok()?;
                    let checked = Attachment::from_bytes(&file.name, &bytes)?;
                    if bytes.len() != file.size || checked.sha256() != file.sha256 { return None; }
                    checked
                }
                Member::ArchiveImage(file) => {
                    // Native portable references must match their reviewed
                    // details. Third-party imports have no such source summary;
                    // their descriptor is still bound to this imported owner by
                    // the caller, then checked against exact stored bytes below.
                    if let Some(details) = saved.archive_details.as_ref() {
                        let reference = details.references.iter().find(|r| r.file == Some(index))?;
                        if reference.name != file.name || reference.sha256 != file.sha256
                            || reference.size != Some(file.size)
                            || reference.mime.as_deref() != Some(file.archive_image_mime.as_str()) {
                            return None;
                        }
                    }
                    image_extension(&file.sha256, &file.archive_image_mime)?;
                    images += 1;
                    self.image_bytes = self.image_bytes.checked_add(file.size)?;
                    if images > ARCHIVE_MESSAGE_IMAGES || !(1..=ARCHIVE_IMAGE_BYTES).contains(&file.size)
                        || self.image_bytes > ARCHIVE_PART_IMAGE_BYTES {
                        return None;
                    }
                    let bytes = read_image(&file.sha256, file.size, &file.archive_image_mime)?;
                    if bytes.len() != file.size { return None; }
                    let checked = Attachment::from_archive_image(&file.name, &bytes, &file.archive_image_mime)?;
                    if checked.sha256() != file.sha256 { return None; }
                    if saved.archive_details.is_none() {
                        // Third-party still images must pass the same admission
                        // policy on reopen and migration as at initial import.
                        if !crate::image_media::valid_import_image(&bytes, &file.archive_image_mime) {return None;}
                    } else {
                        crate::image_media::decode_raster(&bytes, &file.archive_image_mime)?;
                    }
                    checked
                }
            };
            out.push(checked);
        }
        if let Some(details) = &saved.archive_details {
            self.detail_bytes = self.detail_bytes.checked_add(details.checked_size(&out)?)?;
            if self.detail_bytes > CHAT_DETAILS || id != format!("m{}", self.rows - 1)
                || saved.at.as_deref().is_some_and(|s| !valid_archive_date(s))
            { return None; }
            if self.rows == 1 {
                let source = details.source.as_ref()?;
                if details.ordinal < source.part || (source.part == 1) != (details.ordinal == 1) {
                    return None;
                }
                self.source = Some(source.clone());
                match (&details.retained_archive_source, details.retained_archive_ordinal) {
                    (None, None) => (),
                    (Some(original), Some(ordinal)) => {
                        let first = ordinal.checked_sub(details.ordinal - 1)?;
                        if !original.validates_retained_excerpt(source, first) { return None; }
                        self.retained_first = Some(first);
                    }
                    _ => return None,
                }
            } else if details.source.is_some() || details.retained_archive_source.is_some() || details.ordinal != self.last + 1 {
                return None;
            }
            let source = self.source.as_ref()?;
            if details.retained_archive_ordinal != self.retained_first.map(|first| first + details.ordinal - 1) {
                return None;
            }
            if details.ordinal > source.message_count - (source.parts - source.part)
                || (details.initial_request && (role != "user" || details.ordinal != 1
                    || source.request_origin != "initial"))
            { return None; }
            self.last = details.ordinal;
            self.truncated += usize::from(saved.capture_truncated);
            self.withheld += usize::from(details.content_withheld);
            self.notes += details.notes.len();
            for reference in &details.references {
                self.notes += reference.comments.len();
                if reference.size.is_some() { self.available += 1; } else { self.missing += 1; }
            }
        }
        Some((out, saved.archive_details))
    }

    pub(crate) fn complete(&self) -> bool {
        let Some(s) = &self.source else { return true; };
        (s.part != s.parts || self.last == s.message_count)
            && self.withheld <= s.withheld_for_privacy && self.missing <= s.unavailable_references
            && self.truncated <= s.truncated_captures && self.available <= s.attachment_count
            && self.notes <= s.annotation_count
            && (s.parts != 1 || (self.truncated == s.truncated_captures
                && self.available == s.attachment_count && self.notes == s.annotation_count))
    }
}

#[cfg(test)]
mod third_party_image_tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;

    fn chunk(kind:&[u8;4], data:&[u8])->Vec<u8> {
        let mut out=Vec::new();out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(kind);out.extend_from_slice(data);
        let mut crc=0xffff_ffffu32;
        for byte in kind.iter().chain(data) {crc^=u32::from(*byte);for _ in 0..8 {crc=(crc>>1)^if crc&1!=0 {0xedb8_8320} else {0};}}
        out.extend_from_slice(&(!crc).to_be_bytes());out
    }

    #[test]
    fn details_free_images_require_exact_bytes_and_obey_message_limits() {
        let mut output = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1)
            .write_to(&mut output, image::ImageFormat::Png).unwrap();
        let png = output.into_inner();
        let hash = format!("{:x}", Sha256::digest(&png));
        let image = json!({"name":"image.png","sha256":hash,
            "size":png.len(),"archiveImageMime":"image/png"});
        let row = json!({"id":"m0","role":"user","at":null,
            "captureTruncated":false,"archiveAttachments":[image.clone()]});
        let raw = serde_json::to_vec(&row).unwrap();
        let mut budget = ArchiveBudget::default();
        let (files, details) = budget.message(&raw, &row, "m0", "user", 1,
            |_, _, _| Some(png.clone())).unwrap();
        assert!(details.is_none());
        assert_eq!(files[0].bytes(), png);
        assert_eq!(files[0].archive_image_mime(), Some("image/png"));
        assert!(budget.complete());
        assert!(ArchiveBudget::default().message(&raw, &row, "m0", "user", 1,
            |_, _, _| Some(vec![0; png.len()])).is_none());
        let many = json!({"id":"m0","role":"user","at":null,
            "captureTruncated":false,"archiveAttachments":vec![image; 5]});
        let many_raw = serde_json::to_vec(&many).unwrap();
        assert!(ArchiveBudget::default().message(&many_raw, &many, "m0", "user", 1,
            |_, _, _| Some(png.clone())).is_none());
    }

    #[test]
    fn details_free_apng_is_rejected_as_it_is_on_import() {
        let mut out=Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1,1).write_to(&mut out,image::ImageFormat::Png).unwrap();
        let png=out.into_inner();
        let mut apng=png[..33].to_vec();
        apng.extend(chunk(b"acTL", &[0,0,0,1, 0,0,0,0]));
        apng.extend(chunk(b"fcTL", &[0,0,0,0, 0,0,0,1, 0,0,0,1, 0,0,0,0, 0,0,0,0, 0,1, 0,10, 0,0]));
        apng.extend_from_slice(&png[33..]);
        assert!(crate::image_media::decode_raster(&apng,"image/png").is_some());
        assert!(!crate::image_media::valid_import_image(&apng,"image/png"));
        let row=json!({"id":"m0","role":"user","at":null,"captureTruncated":false,
            "archiveAttachments":[{"name":"animated.png","sha256":format!("{:x}",Sha256::digest(&apng)),
                "size":apng.len(),"archiveImageMime":"image/png"}]});
        let raw=serde_json::to_vec(&row).unwrap();
        assert!(ArchiveBudget::default().message(&raw,&row,"m0","user",1,|_,_,_|Some(apng.clone())).is_none());
    }
}
