#[test]
fn draft_attachment_stage_discards_interrupted_write_and_keeps_verified_bytes() {
    use super::super::closed_code_composer::prepare_blob_stage;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("draft-stage-recovery").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile).unwrap();
    let parent = &roots.handles.directories[0].file;
    let data = roots.data_dir();
    let interrupted = ".capture-draft-interrupted";
    let file = nt_open_shared_inner(Some(parent), interrupted, true, true, Some(1), true).unwrap();
    assert!(prepare_blob_stage(&file, b"synthetic attachment", || false).is_err());
    drop(file);
    assert!(!data.join(interrupted).exists());
    let complete = ".capture-draft-complete";
    let file = nt_open_shared_inner(Some(parent), complete, true, true, Some(1), true).unwrap();
    prepare_blob_stage(&file, b"synthetic attachment", || true).unwrap();
    drop(file);
    assert_eq!(fs::read(data.join(complete)).unwrap(), b"synthetic attachment");
}

#[test]
fn saved_native_image_marks_and_browser_notes_reopen_and_shared_digests_survive() {
    use super::super::closed_code_composer::{ColdComposerError, OrdinarySavedComposer};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let f = Fixture::new();
    let profile = Arc::new(f.create("draft-images").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let (data, projects) = roots.work_rehome_paths().unwrap();
    let chosen = Path::new(&projects).join("chosen.png");
    for (name, color) in [
        ("source.png", [1u8, 3, 8, 255]),
        ("chosen.png", [60, 82, 121, 255]),
        ("second.png", [24, 16, 8, 255]),
    ] {
        image::RgbaImage::from_pixel(32, 22, image::Rgba(color))
            .save(Path::new(&projects).join(name))
            .unwrap();
    }
    let node = |args: &[&str]| {
        let o = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-cold-draft-media.mjs",
                args[0],
                &data,
                &projects,
            ])
            .args(&args[1..])
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        o.stdout
    };
    let ids: serde_json::Value = serde_json::from_slice(&node(&["seed"])).unwrap();
    let (p, t, shared) = (
        ids["projectId"].as_str().unwrap(),
        ids["taskId"].as_str().unwrap(),
        ids["shared"].as_str().unwrap(),
    );
    let until = || Instant::now() + Duration::from_secs(10);
    let open = || OrdinarySavedComposer::open(profile.clone(), p, t, until()).unwrap();
    // A bad later file, duplicated content and over-capacity selections
    // cannot save an earlier valid member of the same batch.
    let root = Path::new(&projects);
    std::fs::write(root.join("broken.png"), b"incomplete").unwrap();
    let batch = |names: &[&str]| names.iter().map(|&name| {
        (File::open(root.join(name)).unwrap(), name.to_owned())
    }).collect::<Vec<_>>();
    let mut writer = open();
    // A picker grant already revoked or an expired review must not publish.
    // A selected PNG presented under a JPEG name must also fail raster validation.
    let source_bytes = std::fs::read(&chosen).unwrap();
    assert_eq!(writer.attach_saved_image(File::open(&chosen).unwrap(), "chosen.png", || false, until()), Err(ColdComposerError::Stale));
    assert_eq!(writer.attach_saved_image(File::open(&chosen).unwrap(), "chosen.png", || true, Instant::now() - Duration::from_secs(1)), Err(ColdComposerError::Stale));
    assert_eq!(writer.attach_saved_image(File::open(&chosen).unwrap(), "chosen.jpg", || true, until()), Err(ColdComposerError::Unsupported));
    assert_eq!(std::fs::read(&chosen).unwrap(), source_bytes);
    assert_eq!(open().saved_images().unwrap().len(), 1);
    for names in [
        &["chosen.png", "broken.png"][..],
        &["chosen.png", "chosen.png"],
        &["chosen.png", "source.png"],
        &["chosen.png", "second.png", "source.png", "chosen.png"],
    ] {
        assert_eq!(writer.attach_saved_images(batch(names), || true, until()), Err(ColdComposerError::Unsupported));
        assert_eq!(open().saved_images().unwrap().len(), 1);
    }
    File::create(root.join("large.png")).unwrap().set_len(8 * 1024 * 1024 + 1).unwrap();
    assert_eq!(writer.attach_saved_images(batch(&["chosen.png", "large.png"]), || true, until()), Err(ColdComposerError::Unsupported));
    let pair = || batch(&["chosen.png", "second.png"]);
    // Revoke immediately after the first successful publish. Only that
    // newly created digest can be considered for cleanup.
    use sha2::{Digest, Sha256};
    let store = Path::new(&data).join("code-images").join(format!("{:x}", Sha256::digest(p.as_bytes())));
    let first = store.join(format!("{:x}.png", Sha256::digest(std::fs::read(&chosen).unwrap())));
    let shared_file = store.join(format!("{shared}.png"));
    assert!(shared_file.is_file());
    assert!(!first.try_exists().unwrap());
    let revoked = std::cell::Cell::new(false);
    assert_eq!(writer.attach_saved_images(pair(), || {
        if first.try_exists().unwrap() { revoked.set(true); }
        !revoked.get()
    }, until()), Err(ColdComposerError::Stale));
    assert!(revoked.get());
    assert!(!first.try_exists().unwrap());
    assert!(shared_file.is_file());
    assert_eq!(open().saved_images().unwrap().len(), 1);
    let mut writer = open();
    let mut earlier = open();
    writer.attach_saved_images(pair(), || true, until()).unwrap();
    let mut reopened = open();
    let rows = reopened.saved_images().unwrap();
    assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["source.png", "chosen.png", "second.png"]);
    assert_eq!(reopened.saved_browser_annotations().unwrap()[0]["note"], "Keep the caption accessible.");
    assert_eq!(earlier.attach_saved_images(pair(), || true, until()), Err(ColdComposerError::Stale));
    reopened.remove_saved_image(2, &rows[2].id, until()).unwrap();
    reopened.remove_saved_image(1, &rows[1].id, until()).unwrap();
    assert!(!first.try_exists().unwrap());
    assert!(shared_file.is_file());
    let mut owner = open();
    let mut stale = open();
    assert_eq!(
        owner.saved_browser_annotations().unwrap()[0]["note"],
        "Keep the caption accessible."
    );
    assert_eq!(
        owner
            .preview_saved_image(0, shared, false, until())
            .unwrap()
            .width(),
        32
    );
    assert_eq!(
        owner.attach_saved_image(
            File::open(&chosen).unwrap(),
            "chosen.png",
            || false,
            until()
        ),
        Err(ColdComposerError::Stale)
    );
    owner
        .attach_saved_image(File::open(&chosen).unwrap(), "chosen.png", || true, until())
        .unwrap();
    assert_eq!(
        stale.remove_saved_image(0, shared, until()),
        Err(ColdComposerError::Stale)
    );
    let new = owner.saved_images().unwrap()[1].id.clone();
    assert_eq!(
        owner.attach_saved_image(File::open(&chosen).unwrap(), "chosen.png", || true, until()),
        Err(ColdComposerError::Unsupported)
    );
    let marks = serde_json::from_value::<Vec<_>>(
        serde_json::json!([{"kind":"comment","x":0.5,"y":0.25,"text":"Save this point."}]),
    )
    .unwrap();
    owner
        .annotate_saved_image(1, &new, &marks, until())
        .unwrap();
    let edited = owner.saved_images().unwrap()[1].id.clone();
    assert_ne!(edited, new);
    drop(owner);
    node(&["annotated", p, t, shared, &new, &edited]);
    let mut owner = open();
    owner
        .annotate_saved_image(1, &edited, &[], until())
        .unwrap();
    assert_eq!(owner.saved_images().unwrap()[1].id, new);
    owner.remove_saved_image(1, &new, until()).unwrap();
    owner.remove_saved_image(0, shared, until()).unwrap();
    owner
        .remove_saved_browser_annotation(0, "fixture-note", until())
        .unwrap();
    drop(owner);
    node(&["removed", p, t, shared, &new, &edited]);
}
