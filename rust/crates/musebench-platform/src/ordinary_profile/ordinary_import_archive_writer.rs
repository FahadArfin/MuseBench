// Reassemble the selected, verified imported part as a self-contained portable
// conversation. Numbered ZIP entries never derive from saved attachment names.
use super::*;
use musebench_core::chat_transcript::archive::{Kind, Writer, MANIFEST_BYTES};
use musebench_core::conversation_import::{Message, SELECTED_MESSAGES, ARCHIVE_MESSAGE_BYTES,
    ARCHIVE_PART_IMAGE_BYTES, SELECTED_ATTACHMENT_BYTES, CONVERSATION_ATTACHMENTS, CHAT_DETAILS, ARCHIVE_MESSAGE_IMAGES, Attachment};
use sha2::{Digest, Sha256};

const INVALID: &str = "The reviewed imported archive could not be exported intact.";
const LEGACY_IMAGE_LIMIT: &str = "Native reimport supports at most four retained images per message. Keep the original archive to preserve every image.";

fn kind(mime: &str) -> Option<Kind> {
    match mime {
        "text/plain" => Some(Kind::Text),
        "image/png" => Some(Kind::Png),
        "image/jpeg" => Some(Kind::Jpeg),
        "image/webp" => Some(Kind::WebP),
        _ => None,
    }
}

#[derive(Default)]
struct Counts {
    truncated: usize,
    withheld: usize,
    available: usize,
    unavailable: usize,
    missing_payloads: usize,
    annotations: usize,
    files: usize,
    inline_bytes: usize,
    image_bytes: usize,
    details_bytes: usize,
    text_bytes: usize,
}

pub(super) fn build(title: &str, rows: &[Message], deadline: Instant)
    -> std::result::Result<(Zeroizing<Vec<u8>>, String, String), &'static str>
{
    if title.len() > 4096 || title.contains('\0') || rows.is_empty() || rows.len() > SELECTED_MESSAGES {
        return Err(INVALID);
    }
    let first = rows.first().and_then(|m| m.details.as_ref()).ok_or(INVALID)?;
    let original = first.source.as_ref().ok_or(INVALID)?;
    let retained_source = first.retained_archive_source.as_ref().unwrap_or(original);
    let retained_first = first.retained_archive_ordinal.unwrap_or(first.ordinal);
    let retained_last = retained_first.checked_add(rows.len()-1).ok_or(INVALID)?;
    if retained_last > retained_source.message_count || first.retained_archive_source.is_some() != first.retained_archive_ordinal.is_some() { return Err(INVALID); }
    // The original archive can span multiple import parts. This export contains
    // only the reviewed selected part. Its original ordinals and source
    // summary remain explicit extras in the manifest, while standard reader
    // fields describe the standalone part.
    let mut bytes = Zeroizing::new(Vec::new());
    let mut writer = Writer::new(&mut bytes, deadline).ok_or(INVALID)?;
    let mut manifest = Zeroizing::new(br#"{"format":"musebench-conversations","version":1,"conversations":[{"messages":["#.to_vec());
    let mut counts = Counts::default();

    for (index, message) in rows.iter().enumerate() {
        if Instant::now() >= deadline { return Err(INVALID); }
        let details = message.details.as_ref().ok_or(INVALID)?;
        if details.ordinal != first.ordinal.checked_add(index).ok_or(INVALID)?
            || (index > 0 && (details.source.is_some() || details.retained_archive_source.is_some()))
            || details.retained_archive_ordinal.is_some() != first.retained_archive_source.is_some()
            || details.retained_archive_ordinal.unwrap_or(details.ordinal) != retained_first.checked_add(index).ok_or(INVALID)?
            || !matches!(message.role.as_str(), "user" | "assistant")
            || message.text.contains('\0') || message.text.len() > ARCHIVE_MESSAGE_BYTES
            || (details.initial_request && (index != 0 || first.ordinal != 1 || message.role != "user"))
        {
            return Err(INVALID);
        }
        counts.details_bytes += details.checked_size(&message.attachments).ok_or(INVALID)?;
        counts.text_bytes += message.text.len();
        if counts.details_bytes > CHAT_DETAILS || counts.text_bytes > ARCHIVE_MESSAGE_BYTES {
            return Err(INVALID);
        }
        let mut image_count = 0;
        let mut paths = vec![None; message.attachments.len()];
        let mut attachments = Vec::with_capacity(details.references.len());
        for (reference_index, reference) in details.references.iter().enumerate() {
            if Instant::now() >= deadline { return Err(INVALID); }
            let mut value = json!({"name":reference.name,"sha256":reference.sha256});
            if let Some(size) = reference.size {
                let mime = reference.mime.as_deref().ok_or(INVALID)?;
                value["size"] = json!(size);
                value["mime"] = json!(mime);
                counts.available += 1;
                let path = if let Some(file_index) = reference.file {
                    let file = message.attachments.get(file_index).ok_or(INVALID)?;
                    let slot = paths.get_mut(file_index).ok_or(INVALID)?;
                    if slot.is_none() {
                        if file.bytes().len() != size || file.sha256() != reference.sha256
                            || format!("{:x}", Sha256::digest(file.bytes())) != reference.sha256
                        { return Err(INVALID); }
                        let image = matches!(mime, "image/png" | "image/jpeg" | "image/webp");
                        if let Some(image_mime) = file.archive_image_mime() {
                            if image_mime != mime { return Err(INVALID); }
                        } else if image && Attachment::from_archive_image(file.name(), file.bytes(), mime).is_none() {
                            return Err(INVALID);
                        }
                        // Older imports could store images as ordinary inline
                        // attachments. The new reader counts every declared
                        // image toward its four-image quota, including those
                        // legacy inline bytes. Refuse an archive that could
                        // silently lose an image on native reimport.
                        if image {
                            image_count += 1;
                            if image_count > ARCHIVE_MESSAGE_IMAGES { return Err(LEGACY_IMAGE_LIMIT); }
                            counts.image_bytes += size;
                        } else {
                            counts.inline_bytes += size;
                        }
                        counts.files += 1;
                        if counts.files > CONVERSATION_ATTACHMENTS
                            || counts.image_bytes > ARCHIVE_PART_IMAGE_BYTES
                            || counts.inline_bytes > SELECTED_ATTACHMENT_BYTES
                        { return Err(INVALID); }
                        *slot = Some(writer.file(kind(mime).ok_or(INVALID)?, file.bytes()).ok_or(INVALID)?);
                    }
                    slot.as_ref().ok_or(INVALID)?.clone()
                } else {
                    // The original manifest described bytes that were absent
                    // from the imported copy. Preserve their reference and
                    // intended size, with no ZIP member at that inert path.
                    counts.missing_payloads += 1;
                    format!("missing/{:04}-{:02}", index + 1, reference_index + 1)
                };
                value["archivePath"] = json!(path);
            } else {
                counts.unavailable += 1;
                value["available"] = json!(false);
                value["archivePath"] = json!("");
                if let Some(mime) = &reference.mime { value["mime"] = json!(mime); }
            }
            if !reference.comments.is_empty() {
                value["annotation"] = json!({"comments":reference.comments});
            }
            counts.annotations += reference.comments.len();
            attachments.push(value);
        }
        if paths.iter().any(Option::is_none) { return Err(INVALID); }
        counts.annotations += details.notes.len();
        counts.truncated += usize::from(message.capture_truncated);
        counts.withheld += usize::from(details.content_withheld);
        let mut row = json!({
            "role":message.role, "text":message.text, "at":message.at,
            "ordinal":index + 1, "initialRequest":details.initial_request,
            "captureTruncated":message.capture_truncated,
            "contentWithheld":details.content_withheld, "outcome":details.outcome,
            "retainedArchiveOrdinal":details.retained_archive_ordinal.unwrap_or(details.ordinal),
        });
        if !attachments.is_empty() { row["attachments"] = Value::Array(attachments); }
        if !details.notes.is_empty() {
            row["annotations"] = Value::Array(details.notes.iter().map(|note| json!({"note":note})).collect());
        }
        if index != 0 { manifest.push(b','); }
        serde_json::to_writer(&mut *manifest, &row).map_err(|_| INVALID)?;
        if manifest.len() > MANIFEST_BYTES { return Err(INVALID); }
    }

    let extra = json!({
        "title":title, "createdAt":original.created_at, "updatedAt":original.updated_at,
        "requestOrigin":original.request_origin, "coverage":original.coverage,
        "messageCount":rows.len(), "excludedSystemMessages":0,
        "truncatedCaptures":counts.truncated, "attachmentCount":counts.available,
        "annotationCount":counts.annotations, "withheldForPrivacy":counts.withheld,
        "unavailableReferences":counts.unavailable, "retainedArchiveSource":retained_source,
    });
    manifest.push(b']');
    for (key, value) in extra.as_object().ok_or(INVALID)? {
        manifest.push(b',');
        serde_json::to_writer(&mut *manifest, key).map_err(|_| INVALID)?;
        manifest.push(b':');
        serde_json::to_writer(&mut *manifest, value).map_err(|_| INVALID)?;
    }
    manifest.extend_from_slice(b"}]}");
    writer.finish(&manifest).ok_or(INVALID)?;
    if Instant::now() >= deadline { return Err(INVALID); }
    let recorded = counts.inline_bytes + counts.image_bytes;
    let summary = format!(
        "{} retained messages from imported archive part {} of {} (original ordinals {}–{}).\n         {} captured files, {} bytes ({} image bytes). {} reference(s) have unavailable bytes.\n         ZIP preserves the original source summary and message ordinals, while native reimport uses local part counts and ordinals. The original app imports text only. Review this local copy before sharing ({} ZIP bytes).",
        rows.len(), retained_source.part, retained_source.parts, retained_first,
        retained_last, counts.files, recorded, counts.image_bytes,
        counts.unavailable + counts.missing_payloads, bytes.len(),
    );
    let digest = format!("{:x}", Sha256::digest(&*bytes));
    if Instant::now() >= deadline { return Err(INVALID); }
    Ok((bytes, digest, summary))
}

#[cfg(test)]
mod tests {
    use super::*;
    use musebench_core::conversation_import::{ArchiveDetails, ArchiveSource, ArchivedReference, Attachment, ImageComment, parse};
    use std::{io::Cursor, time::Duration};

    #[test]
    fn selected_import_part_roundtrips_exact_images_and_unavailable_references() {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1, 1).write_to(&mut encoded, image::ImageFormat::Png).unwrap();
        let png = encoded.into_inner();
        let picture = Attachment::from_archive_image("review.png", &png, "image/png").unwrap();
        let note = Attachment::from_bytes("notes.txt", b"captured source").unwrap();
        let picture_hash = picture.sha256().to_owned();
        let source = ArchiveSource {
            coverage: "app-received".into(), request_origin: "history".into(),
            created_at: None, updated_at: None, message_count: 4,
            excluded_system_messages: 1, truncated_captures: 1, attachment_count: 3,
            annotation_count: 2, withheld_for_privacy: 0, unavailable_references: 1,
            part: 2, parts: 2,
        };
        let rows = [
            Message {
                role: "user".into(), text: "Review this image".into(), at: None,
                attachments: vec![picture, note.clone()], capture_truncated: false,
                details: Some(ArchiveDetails {
                    ordinal: 3, initial_request: false, content_withheld: false, outcome: Some("completed".into()),
                    references: vec![
                        ArchivedReference { name: "review.png".into(), sha256: picture_hash.clone(),
                            size: Some(png.len()), mime: Some("image/png".into()),
                            comments: vec![ImageComment { text: "Inspect this pixel".into(), x: 0.5, y: 0.5 }], file: Some(0) },
                        ArchivedReference { name: "notes.txt".into(), sha256: note.sha256().into(),
                            size: Some(note.bytes().len()), mime: Some("text/plain".into()), comments: vec![], file: Some(1) },
                        ArchivedReference { name: "missing.png".into(), sha256: "a".repeat(64),
                            size: Some(42), mime: Some("image/png".into()), comments: vec![], file: None },
                        ArchivedReference { name: "unavailable.png".into(), sha256: "b".repeat(64),
                            size: None, mime: Some("image/png".into()), comments: vec![], file: None },
                    ], notes: vec!["Original note".into()], source: Some(source),
                    retained_archive_ordinal: None, retained_archive_source: None,
                }),
            },
            Message {
                role: "assistant".into(), text: "Retained answer".into(), at: None,
                attachments: vec![], capture_truncated: true,
                details: Some(ArchiveDetails { ordinal: 4, initial_request: false,
                    content_withheld: false, outcome: Some("completed".into()),
                    references: vec![], notes: vec![], source: None, retained_archive_ordinal: None, retained_archive_source: None }),
            },
        ];
        let (bytes, digest, summary) = build("Selected archived part", &rows, deadline).unwrap();
        let (again, again_digest, again_summary) = build("Selected archived part", &rows, deadline).unwrap();
        assert_eq!(bytes.as_slice(), again.as_slice());
        assert_eq!(digest, again_digest);
        assert_eq!(summary, again_summary);
        assert!(summary.contains("part 2 of 2") && summary.contains("2 reference(s) have unavailable bytes"));
        for marker in [b"retainedArchiveSource".as_slice(), b"\"retainedArchiveOrdinal\":3".as_slice()] {
            assert!(bytes.windows(marker.len()).any(|window| window == marker));
        }
        let imported = parse(bytes.as_slice(), "chat.zip", deadline).unwrap();
        assert_eq!(imported.conversations.len(), 1);
        let transformed = &imported.conversations[0];
        assert_eq!(transformed.messages.len(), 2);
        let first = &transformed.messages[0];
        let details = first.details.as_ref().unwrap();
        assert_eq!(details.ordinal, 1);
        assert_eq!(details.retained_archive_ordinal, Some(3));
        assert_eq!(details.retained_archive_source.as_ref().unwrap().part, 2);
        assert_eq!(transformed.messages[1].details.as_ref().unwrap().retained_archive_ordinal, Some(4));
        assert_eq!(details.references.len(), 4);
        assert_eq!(details.references[0].comments[0].text, "Inspect this pixel");
        assert_eq!(details.notes.as_slice(), &["Original note".to_owned()]);
        assert!(details.references[2].file.is_none() && details.references[2].size == Some(42));
        assert!(details.references[3].file.is_none() && details.references[3].size.is_none());
        assert_eq!(first.attachments[details.references[0].file.unwrap()].bytes(), png.as_slice());
        assert_eq!(first.attachments[details.references[0].file.unwrap()].sha256(), picture_hash);
        assert_eq!(first.attachments[details.references[1].file.unwrap()].bytes(), note.bytes());
        assert!(transformed.messages[1].capture_truncated);
        let (reexported, _, reexport_summary) = build("Selected archived part", &transformed.messages, deadline).unwrap();
        assert_eq!(bytes.as_slice(), reexported.as_slice());
        assert_eq!(summary, reexport_summary);
    }
    #[test]
    fn legacy_inline_images_cannot_be_silently_omitted_on_reimport() {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut encoded = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(1,1).write_to(&mut encoded, image::ImageFormat::Png).unwrap();
        let png=encoded.into_inner();
        let attachments: Vec<_> = (0..5).map(|i| Attachment::from_bytes(&format!("legacy-{i}.png"), &png).unwrap()).collect();
        assert!(attachments.iter().all(|file|file.archive_image_mime().is_none()));
        let references = attachments.iter().enumerate().map(|(i,file)| ArchivedReference {
            name:file.name().to_owned(), sha256:file.sha256().to_owned(), size:Some(file.bytes().len()),
            mime:Some("image/png".into()),comments:vec![],file:Some(i),
        }).collect();
        let mut row=Message {
            role:"user".into(),text:"Review retained legacy images".into(),at:None,
            attachments,capture_truncated:false,
            details:Some(ArchiveDetails {
                ordinal:1, initial_request:false, content_withheld:false, outcome:None,
                references, notes:vec![], source:Some(ArchiveSource {
                    coverage:"app-received".into(),request_origin:"history".into(),created_at:None,updated_at:None,
                    message_count:1, excluded_system_messages:0,truncated_captures:0,attachment_count:5,
                    annotation_count:0,withheld_for_privacy:0,unavailable_references:0,part:1,parts:1,
                }), retained_archive_ordinal:None, retained_archive_source:None,
            }),
        };
        assert!(row.details.as_ref().unwrap().checked_size(&row.attachments).is_some());
        assert_eq!(build("Legacy images",std::slice::from_ref(&row),deadline).err(),Some(LEGACY_IMAGE_LIMIT));
        row.attachments.pop();
        let details=row.details.as_mut().unwrap();
        details.references.pop();
        details.source.as_mut().unwrap().attachment_count=4;
        let (bytes,_,_)=build("Legacy images",std::slice::from_ref(&row),deadline).unwrap();
        let reopened=parse(bytes.as_slice(),"legacy.zip",deadline).unwrap();
        let images=&reopened.conversations[0].messages[0].attachments;
        assert_eq!(images.len(),4);
        assert!(images.iter().all(|file|file.archive_image_mime()==Some("image/png") && file.bytes()==png.as_slice()));
    }
}
