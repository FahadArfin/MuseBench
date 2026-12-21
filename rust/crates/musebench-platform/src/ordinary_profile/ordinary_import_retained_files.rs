use super::{ReadError, SavedImportedChat};
use musebench_core::chat_transcript::archive::{Kind, Writer};
use musebench_core::conversation_import::parse_with_image_validation;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::time::Instant;
use zeroize::Zeroizing;

/// Write only the retained, ordered user/assistant rows. Never synthesize
/// provider IDs, native history ordinals, project paths or a source grant.
pub(super) fn build(
    chat: &SavedImportedChat,
    title: &str,
    original_format: &str,
    deadline: Instant,
    omissions: (Option<u64>, Option<u64>),
) -> Result<(Zeroizing<Vec<u8>>, String, String), ReadError> {
    use ReadError::Compatibility;
    if [omissions.0, omissions.1]
        .into_iter()
        .flatten()
        .any(|n| n > 9_007_199_254_740_991)
    {
        return Err(Compatibility);
    }
    let mut output = Zeroizing::new(Vec::new());
    let mut writer = Writer::new(&mut output, deadline).ok_or(Compatibility)?;
    let mut rows = Vec::with_capacity(chat.messages.len());
    let mut count = 0usize;
    let mut total = 0usize;
    for message in &chat.messages {
        if Instant::now() >= deadline
            || message.details.is_some()
            || message.truncated
            || !matches!(message.role.as_str(), "user" | "assistant")
        {
            return Err(Compatibility);
        }
        let mut files = Vec::with_capacity(message.attachments.len());
        for attachment in &message.attachments {
            let data = attachment.bytes();
            let mime = attachment.archive_image_mime();
            let path = match mime {
                Some("image/png") => writer.file(Kind::Png, data),
                Some("image/jpeg") => writer.file(Kind::Jpeg, data),
                Some("image/webp") => writer.file(Kind::WebP, data),
                None => writer.opaque_file(data),
                Some(_) => return Err(Compatibility),
            }
            .ok_or(Compatibility)?;
            files.push(json!({"name":attachment.name(), "size":data.len(),
                "sha256":attachment.sha256(), "archivePath":path, "mime":mime}));
            count += 1;
            total = total.checked_add(data.len()).ok_or(Compatibility)?;
        }
        rows.push(
            json!({"role":message.role, "text":message.text, "at":message.at, "attachments":files}),
        );
    }
    if count == 0 {
        return Err(Compatibility);
    }
    let manifest = Zeroizing::new(
        serde_json::to_vec(&json!({
            "format":"musebench-conversations","version":1,
            "conversations":[{"title":title,"messages":rows, "retainedCopyOmissions": {
                "omittedMessages":omissions.0,"omittedBlocks":omissions.1}}]
        }))
        .map_err(|_| Compatibility)?,
    );
    writer.finish(&manifest).ok_or(Compatibility)?;

    // Recheck the exact portable representation before offering it. A
    // round trip that omits even one attachment is not an export success.
    let parsed = parse_with_image_validation(
        &output,
        "retained.zip",
        deadline,
        crate::image_media::valid_import_image,
    )
    .map_err(|_| Compatibility)?;
    let [copy] = parsed.conversations.as_slice() else {
        return Err(Compatibility);
    };
    if copy.title != title
        || copy.retained_omissions != Some(omissions)
        || copy.omitted_blocks != 0
        || copy.omitted_messages != 0
        || copy.messages.len() != chat.messages.len()
        || copy.attachment_count != count
    {
        return Err(Compatibility);
    }
    for (before, after) in chat.messages.iter().zip(&copy.messages) {
        if Instant::now() >= deadline
            || before.role != after.role
            || before.text != after.text
            || before.at != after.at
            || before.attachments.len() != after.attachments.len()
            || before
                .attachments
                .iter()
                .zip(&after.attachments)
                .any(|(a, b)| {
                    a.name() != b.name()
                        || a.archive_image_mime() != b.archive_image_mime()
                        || a.sha256() != b.sha256()
                        || a.bytes() != b.bytes()
                })
        {
            return Err(Compatibility);
        }
    }
    let digest = format!("{:x}", Sha256::digest(output.as_slice()));
    let summary = format!(
        "{} retained messages from a saved {original_format} import · {count} files · {total} file bytes. The ZIP contains message text, dates, file names and exact retained bytes, including private metadata. It excludes provider records and unavailable content. Reimport creates a MuseBench portable copy.",
        chat.messages.len()
    );
    Ok((output, digest, summary))
}

#[cfg(test)]
mod tests {
    use super::super::ImportMessage;
    use super::*;
    use musebench_core::conversation_import::Attachment;
    use std::time::Duration;

    #[::core::prelude::v1::test]
    fn retained_zip_roundtrips_named_binary_and_image_without_live_authority() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2, 3)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let mut chat = SavedImportedChat {
            messages: vec![ImportMessage {
                role: "user".into(),
                text: "A local report".into(),
                at: Some("2026-12-01T00:00:00.000Z".into()),
                truncated: false,
                hit: None,
                details: None,
                attachments: vec![
                    Attachment::from_bytes("data.bin", &[0, 255, 3]).unwrap(),
                    Attachment::from_archive_image("plot.png", png.get_ref(), "image/png").unwrap(),
                ],
            }],
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        let first = build(&chat, "Example", "ChatGPT", deadline, (Some(2), None))
            .ok()
            .unwrap();
        let second = build(&chat, "Example", "ChatGPT", deadline, (Some(2), None))
            .ok()
            .unwrap();
        assert_eq!(first, second);
        let reopened = parse_with_image_validation(
            &first.0,
            "copy.zip",
            deadline,
            crate::image_media::valid_import_image,
        )
        .unwrap();
        assert_eq!(
            reopened.conversations[0].retained_omissions,
            Some((Some(2), None))
        );
        assert!(first.2.contains("2 files"));
        chat.messages[0].truncated = true;
        assert!(build(&chat, "Example", "ChatGPT", deadline, (Some(2), None)).is_err());
    }
}
