#[test]
fn native_portable_large_screenshot_roundtrip_and_removal() {
    use crate::ordinary_profile::{ConversationReview, SavedImports};
    use image::ImageEncoder;
    use musebench_core::chat_transcript::archive::{Kind, Writer};
    use musebench_core::conversation_import::MESSAGE_ATTACHMENT_BYTES;
    use sha2::{Digest, Sha256};
    use std::time::{Duration, Instant};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("archive-image-roundtrip").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    roots.initialize_new_controller().unwrap();
    let deadline = || Instant::now() + Duration::from_secs(30);
    // Deterministic incompressible pixels exceed the legacy inline row limit.
    let mut state = 0x9132_ac76u32;
    let pixels: Vec<_> = (0..640 * 480 * 3)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .collect();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png)
        .write_image(&pixels, 640, 480, image::ExtendedColorType::Rgb8)
        .unwrap();
    assert!(png.len() > MESSAGE_ATTACHMENT_BYTES);
    let digest = format!("{:x}", Sha256::digest(&png));
    let mut bytes = Vec::new();
    let mut writer = Writer::new(&mut bytes, deadline()).unwrap();
    let member = writer.file(Kind::Png, &png).unwrap();
    let manifest = serde_json::json!({
        "format":"musebench-conversations","version":1,"conversations":[{
            "title":"Portable image","coverage":"app-received","requestOrigin":"history",
            "createdAt":null,"updatedAt":null,"messageCount":1,"excludedSystemMessages":0,
            "truncatedCaptures":0,"attachmentCount":1,"annotationCount":1,
            "withheldForPrivacy":0,"unavailableReferences":0,"messages":[{
                "ordinal":1,"role":"user","text":"Archive image marker","at":null,
                "attachments":[{"name":"Sent image","sha256":digest,"size":png.len(),
                    "mime":"image/png","archivePath":member,
                    "annotation":{"comments":[{"text":"Inspect this pixel","x":0.25,"y":0.5}]}}]
            }]
        }]
    });
    writer
        .finish(&serde_json::to_vec(&manifest).unwrap())
        .unwrap();
    let path = fixture.root.join("portable-image.zip");
    fs::write(&path, &bytes).unwrap();
    let source = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    let review = ConversationReview::prepare(profile.clone(), source, deadline()).unwrap();
    assert_eq!(review.export().conversations[0].image_bytes, png.len());
    assert_eq!(review.confirm(&[0], deadline()).unwrap(), (1, 0));
    drop(review);
    let catalog = SavedImports::search(profile.clone(), "image marker", deadline()).unwrap();
    let stored = catalog.open(0, deadline()).unwrap();
    let row = &stored.messages[0];
    assert_eq!(row.attachments[0].bytes(), png.as_slice());
    assert_eq!(
        row.details.as_ref().unwrap().references[0].comments[0].text,
        "Inspect this pixel"
    );
    drop(stored);
    let images = profile.data_dir().join("source-data").join("code-images");
    let files = || {
        fs::read_dir(&images)
            .into_iter()
            .flatten()
            .map(|d| d.unwrap().path().join(format!("{digest}.png")))
            .filter(|p| p.is_file())
            .collect::<Vec<_>>()
    };
    assert_eq!(files().len(), 1);
    let published = files().pop().unwrap();
    assert_eq!(fs::read(&published).unwrap(), png);
    let mut altered = png.clone();
    altered[64] ^= 1;
    fs::write(&published, altered).unwrap();
    assert!(catalog.open(0, deadline()).is_err());
    assert!(catalog.review_removal(0, deadline()).is_err());
    fs::write(&published, &png).unwrap();
    let sibling = images.join("f".repeat(64));
    fs::create_dir(&sibling).unwrap();
    let other = sibling.join(format!("{digest}.png"));
    fs::write(&other, &png).unwrap();
    catalog
        .review_removal(0, deadline())
        .unwrap()
        .confirm(deadline())
        .unwrap();
    assert!(!published.exists());
    assert_eq!(fs::read(other).unwrap(), png);
    assert_eq!(fs::read(path).unwrap(), bytes);
}
