#[test]
fn native_work_image_job_storage_and_explicit_insertion_fixture() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;
    use std::io::Cursor;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-image-journal").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    library.list("", None, None).unwrap();
    let title = "Synthetic image result";
    let created = library.create_fixture_blank(BlankKind::Image, title).unwrap();
    let item = created.item_id.as_str();
    library.open_written(&created, title, "image").unwrap();
    assert!(library.fixture_image_document_assets(item, 0).unwrap().is_empty());

    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 3, image::Rgba([32, 64, 128, 255])))
        .write_to(&mut png, image::ImageFormat::Png).unwrap();
    let receipt = library.fixture_complete_image_job(item, 0, png.into_inner()).unwrap();
    assert_eq!(receipt["origin"]["providerId"], "muse-image");
    assert_eq!(receipt["origin"]["requestId"], "fixture-image-result");
    assert_eq!(receipt["origin"]["sourceItemId"], item);
    assert_eq!(receipt["origin"]["sourceRevision"], 0);
    assert_eq!(receipt["origin"]["settings"]["count"], 1);
    assert_eq!(receipt["width"], 2);
    assert_eq!(receipt["height"], 3);
    assert!(library.fixture_image_document_assets(item, 0).unwrap().is_empty(),
        "a completed generated asset is not inserted automatically");
    drop(library);

    let mut reopened = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    reopened.open_written(&created, title, "image").unwrap();
    let result = reopened.latest_image_result(item, 0).unwrap().unwrap();
    assert_eq!((result.width, result.height), (2, 3));
    assert_eq!(&result.thumbnail[..8], b"\x89PNG\r\n\x1a\n");
    assert!(reopened.fixture_image_document_assets(item, 0).unwrap().is_empty());

    // A newer completed job in the same revision must neither substitute its
    // output for the reviewed result nor prevent inserting that exact result.
    let mut later_png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(3, 2, image::Rgba([4, 9, 16, 255])))
        .write_to(&mut later_png, image::ImageFormat::Png).unwrap();
    let later = reopened.fixture_complete_image_job(item, 0, later_png.into_inner()).unwrap();
    assert_ne!(receipt["id"], later["id"]);
    let latest = reopened.latest_image_result(item, 0).unwrap().unwrap();
    assert_eq!((latest.width, latest.height), (3, 2));
    let jobs = reopened.saved_image_jobs(item, 0).unwrap();
    assert_eq!(jobs.len(), 2);
    let selected_latest = reopened.selected_image_result(item, 0, &jobs[0]).unwrap().unwrap();
    let selected_older = reopened.selected_image_result(item, 0, &jobs[1]).unwrap().unwrap();
    assert_eq!((selected_latest.width, selected_latest.height), (3, 2));
    assert_eq!((selected_older.width, selected_older.height), (2, 3));
    assert_eq!(selected_latest.thumbnail, latest.thumbnail);
    assert_eq!(selected_older.thumbnail, result.thumbnail);
    assert_ne!(selected_older.thumbnail, selected_latest.thumbnail);
    let inserted = reopened.insert_image_result(&result).unwrap();
    assert_eq!(inserted.revision, 1);
    assert!(reopened.insert_image_result(&result).is_err(), "stale insert review is single-use");
    drop(reopened);

    let mut final_owner = OrdinaryWorkLibrary::open(profile).unwrap();
    final_owner.open_written(&inserted, title, "image").unwrap();
    let assets = final_owner.fixture_image_document_assets(item, 1).unwrap();
    assert_eq!(assets.len(), 1);
    assert_eq!(assets[0]["id"], receipt["id"]);
    assert_eq!(assets[0]["hash"], receipt["hash"]);
    assert_eq!(assets[0]["origin"], receipt["origin"]);
    assert!(final_owner.selected_image_result(item, 1, &jobs[1]).is_err(),
        "an earlier revision cannot authorize a current-revision result");    // Journal ordering spans revisions for this item; a current review must
    // never mistake an older result for the newest request on the new revision.
    let mut current_png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(1, 1, image::Rgba([8, 16, 24, 255])))
        .write_to(&mut current_png, image::ImageFormat::Png).unwrap();
    final_owner.fixture_complete_image_job(item, 1, current_png.into_inner()).unwrap();
    let all = final_owner.saved_image_jobs(item, 1).unwrap();
    assert_eq!(all.iter().map(|job| job.source_revision).collect::<Vec<_>>(), vec![1, 0, 0]);
    assert_eq!(all[0].status, "completed");
    assert!(final_owner.selected_image_result(item, 1, &all[1]).is_err());
    assert!(final_owner.selected_image_result(item, 0, &all[0]).is_err());
    let current = final_owner.selected_image_result(item, 1, &all[0]).unwrap().unwrap();
    assert_eq!((current.width, current.height), (1, 1));
}
#[test]
fn native_work_image_prompt_recovery_is_bound_to_exact_snapshot() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;
    use std::io::Cursor;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-image-prompt-recovery").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    library.list("", None, None).unwrap();
    let title = "Prompt checkpoint";
    let created = library.create_fixture_blank(BlankKind::Image,title).unwrap();
    let item = created.item_id.as_str();
    library.open_written(&created,title,"image").unwrap();
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2,3,image::Rgba([20,30,40,255])))
        .write_to(&mut png,image::ImageFormat::Png).unwrap();
    let asset = library.fixture_complete_image_job(item,0,png.into_inner()).unwrap();
    let id = asset["id"].as_str().unwrap();
    let hash = asset["hash"].as_str().unwrap();
    let mut plain = library.review_plain_recovery(item,0,"title",title).unwrap();
    plain.checkpoint(&library,"Earlier field").unwrap();
    let mut stale = library.review_image_prompt_recovery(item,0).unwrap();
    let mut ticket = library.review_image_prompt_recovery(item,0).unwrap();
    assert!(!ticket.occupied());
    assert!(ticket.checkpoint(&library,"Draft 🧭","1536x1024",Some((id,&"0".repeat(64)))).is_err());
    assert!(ticket.checkpoint(&library,"Draft 🧭","1536x1024",Some((id,hash))).unwrap());
    assert!(stale.clear(&library).is_err());
    library.list("", None, None).unwrap();
    let other = library.create_fixture_blank(BlankKind::Image,"Other item").unwrap();
    library.open_written(&other,"Other item","image").unwrap();
    let unrelated = library.review_image_prompt_recovery(&other.item_id,0).unwrap();
    assert!(unrelated.other_source());
    assert!(!unrelated.earlier_copy_available(&library));
    assert!(unrelated.earlier_text_for_copy(&library).is_err());
    drop(library);

    let mut reopened = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    reopened.open_written(&created,title,"image").unwrap();
    let mut ticket = reopened.review_image_prompt_recovery(item,0).unwrap();
    let restored = ticket.restore(&reopened).unwrap();
    assert_eq!(restored.prompt,"Draft 🧭");
    assert_eq!(restored.size,"1536x1024");
    assert_eq!(restored.reference,Some((id.to_owned(),hash.to_owned())));
    let result = reopened.latest_image_result(item,0).unwrap().unwrap();
    let inserted = reopened.insert_image_result(&result).unwrap();
    drop(reopened);

    let mut newer = OrdinaryWorkLibrary::open(profile).unwrap();
    newer.open_written(&inserted,title,"image").unwrap();
    assert!(ticket.restore(&newer).is_err());
    assert!(ticket.clear(&newer).is_err());
    let field = newer.retained_plain_recovery_text(item,1).unwrap().unwrap();
    assert_eq!(field.revision,0);
    assert_eq!(field.text,"Earlier field");
    assert!(newer.retained_plain_recovery_text(item,1).unwrap().as_ref() == Some(&field));
    let mut history = newer.review_image_prompt_recovery(item,1).unwrap();
    assert!(history.other_source());
    assert!(history.earlier_copy_available(&newer));
    assert!(history.restore(&newer).is_err());
    assert_eq!(history.earlier_text_for_copy(&newer).unwrap(),"Draft 🧭");
    assert!(history.checkpoint(&newer,"another","1024x1024",None).is_err());
    history.discard_other(&newer).unwrap();
    assert!(!newer.review_image_prompt_recovery(item,1).unwrap().occupied());
}
#[test]
fn native_work_image_pending_interleaving_retains_unknown_and_exact_completion() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;
    use std::io::Cursor;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-image-interleaved-journal").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    library.list("",None,None).unwrap();
    let first = library.create_fixture_blank(BlankKind::Image,"Interleaved first").unwrap();
    library.list("",None,None).unwrap();
    let second = library.create_fixture_blank(BlankKind::Image,"Interleaved second").unwrap();
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2,3,image::Rgba([15,25,35,255])))
        .write_to(&mut png,image::ImageFormat::Png).unwrap();
    let exact = library.fixture_interleaved_image_jobs(&first,&second,png.into_inner()).unwrap();
    drop(library);

    let mut reopened = OrdinaryWorkLibrary::open(profile).unwrap();
    reopened.open_written(&first,"Interleaved first","image").unwrap();
    let unknown = reopened.saved_image_jobs(&first.item_id,first.revision).unwrap();
    assert_eq!(unknown.len(),1);
    assert_eq!(unknown[0].status,"interrupted");
    assert_eq!(unknown[0].remote_outcome,"unknown");
    assert!(reopened.latest_image_result(&first.item_id,first.revision).is_err());
    reopened.open_written(&second,"Interleaved second","image").unwrap();
    let completed = reopened.saved_image_jobs(&second.item_id,second.revision).unwrap();
    assert_eq!(completed.len(),1);
    assert_eq!(completed[0].status,"completed");
    reopened.open_written(&first,"Interleaved first","image").unwrap();
    assert!(reopened.selected_image_result(&first.item_id,first.revision,&completed[0]).is_err(),
        "a summary from another item must never reveal a result");
    reopened.open_written(&second,"Interleaved second","image").unwrap();
    let result = reopened.latest_image_result(&second.item_id,second.revision).unwrap().unwrap();
    assert_eq!((result.width,result.height),(2,3));
    let inserted = reopened.insert_image_result(&result).unwrap();
    reopened.open_written(&inserted,"Interleaved second","image").unwrap();
    let assets = reopened.fixture_image_document_assets(&second.item_id,inserted.revision).unwrap();
    assert_eq!(assets.len(),1);
    assert_eq!(assets[0]["id"],exact["id"]);
    assert_eq!(assets[0]["hash"],exact["hash"]);
}

#[test]
fn native_work_image_local_save_after_rejection() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;
    use std::io::Cursor;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-image-local-save").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    library.list("", None, None).unwrap();
    let title = "Synthetic image result";
    let created = library.create_fixture_blank(BlankKind::Image, title).unwrap();
    let item = created.item_id.as_str();
    library.open_written(&created, title, "image").unwrap();
    assert!(library.fixture_image_document_assets(item, 0).unwrap().is_empty());

    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 3, image::Rgba([32, 64, 128, 255])))
        .write_to(&mut png, image::ImageFormat::Png).unwrap();
    library.fixture_local_image_save(item, 0, png.into_inner());
    assert!(library.fixture_image_document_assets(item, 0).unwrap().is_empty());
}

#[test]
fn native_work_image_reference_revalidates_pinned_size_and_stale_review() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-image-reference-validation").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    library.list("", None, None).unwrap();
    let title = "Offline reference validation";
    let created = library.create_fixture_blank(BlankKind::Image, title).unwrap();
    let item = created.item_id.as_str();
    library.open_written(&created, title, "image").unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 3, image::Rgba([32, 64, 128, 255])))
        .write_to(&mut png, image::ImageFormat::Png).unwrap();
    library.fixture_local_image_save(item, 0, png.into_inner());
    let row = library.list_managed_assets(item, 0).unwrap().remove(0);
    library.fixture_image_reference_validation(item, 0, &row.id, &row.hash, row.bytes as usize);
}

#[test]
fn native_work_image_rejected_draft_is_exact_after_reopening() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-image-rejection").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    library.list("", None, None).unwrap();
    let title = "Offline rejected image";
    let created = library.create_fixture_blank(BlankKind::Image, title).unwrap();
    let item = created.item_id.as_str();
    library.open_written(&created, title, "image").unwrap();
    library.fixture_rejected_image(item, 0, "Blue sky");
    drop(library);
    let mut reopened = OrdinaryWorkLibrary::open(profile).unwrap();
    reopened.open_written(&created, title, "image").unwrap();
    let first = reopened.saved_image_jobs(item, 0).unwrap().remove(0);
    assert_eq!(reopened.rejected_image_draft(item, 0, &first).unwrap(),
        ("Blue sky".into(), "1536x1024".into(), false));
    reopened.fixture_rejected_image(item, 0, "Red sky");
    assert!(reopened.rejected_image_draft(item, 0, &first).is_err());
    let rows = reopened.saved_image_jobs(item, 0).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(reopened.rejected_image_draft(item, 0, &rows[0]).unwrap().0, "Red sky");
}

#[test]
fn native_image_prompt_missing_reference_preserves_protected_recovery() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;
    use std::io::Cursor;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-image-missing-reference").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let data = roots.data_dir().to_path_buf();
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    library.list("", None, None).unwrap();
    let created = library.create_fixture_blank(BlankKind::Image, "Reference recovery").unwrap();
    let item = created.item_id.as_str();
    library.open_written(&created, "Reference recovery", "image").unwrap();
    let mut png = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 3, image::Rgba([11, 22, 33, 255])))
        .write_to(&mut png, image::ImageFormat::Png).unwrap();
    let asset = library.fixture_complete_image_job(item, 0, png.into_inner()).unwrap();
    let id = asset["id"].as_str().unwrap();
    let hash = asset["hash"].as_str().unwrap();
    let storage = asset["storageRef"].as_str().unwrap();
    let path = data.join("work/studio/assets").join(item).join("assets").join(storage);
    let original = fs::read(&path).unwrap();

    let mut ticket = library.review_image_prompt_recovery(item, 0).unwrap();
    assert!(ticket.checkpoint(&library, "Keep this prompt 🧭", "1536x1024", Some((id, hash))).unwrap());
    assert!(ticket.restore(&library).is_ok());
    // Simulate an unavailable managed image only inside the disposable profile.
    fs::write(&path, b"damaged synthetic image").unwrap();
    assert!(ticket.restore(&library).is_err());
    let review = ticket.restore_without_reference_check(&library).unwrap();
    assert_eq!(review.prompt, "Keep this prompt 🧭");
    assert_eq!(review.size, "1536x1024");
    assert_eq!(review.reference, Some((id.to_owned(), hash.to_owned())));
    assert_eq!(ticket.prompt_for_copy(&library).unwrap(), review.prompt);
    // Prompt-only review leaves the sealed copy unchanged and cannot checkpoint
    // the unverified reference. A new reviewed ticket still sees the same copy.
    assert!(ticket.checkpoint(&library, "Overwrite", "1536x1024", Some((id, hash))).is_err());
    drop(ticket);
    drop(library);
    drop(roots);

    let mut reopened = OrdinaryWorkLibrary::open(profile).unwrap();
    reopened.open_written(&created, "Reference recovery", "image").unwrap();
    let mut fresh = reopened.review_image_prompt_recovery(item, 0).unwrap();
    assert!(fresh.restore(&reopened).is_err());
    let retained = fresh.restore_without_reference_check(&reopened).unwrap();
    assert_eq!(retained.prompt, review.prompt);
    assert_eq!(retained.reference, review.reference);
    // Restoring the original bytes makes full recovery possible again.
    fs::write(&path, original).unwrap();
    assert_eq!(fresh.restore(&reopened).unwrap().reference, retained.reference);
}


#[test]
fn native_work_image_reopened_rejection_snapshot_survives_unrelated_jobs() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-image-rejection-snapshot").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    library.list("", None, None).unwrap();
    let first = library.create_fixture_blank(BlankKind::Image, "First image").unwrap();
    library.open_written(&first, "First image", "image").unwrap();
    library.fixture_rejected_image(&first.item_id, 0, "First prompt");
    let snapshot = library.saved_image_jobs(&first.item_id, 0).unwrap().remove(0);
    let second = library.create_fixture_blank(BlankKind::Image, "Second image").unwrap();
    library.open_written(&second, "Second image", "image").unwrap();
    library.fixture_rejected_image(&second.item_id, 0, "Second prompt");
    drop(library);
    let mut reopened = OrdinaryWorkLibrary::open(profile).unwrap();
    reopened.open_written(&first, "First image", "image").unwrap();
    assert_eq!(reopened.rejected_image_draft(&first.item_id, 0, &snapshot).unwrap().0, "First prompt");
    reopened.fixture_rejected_image(&first.item_id, 0, "Replacement prompt");
    assert!(reopened.rejected_image_draft(&first.item_id, 0, &snapshot).is_err());
}

#[test]
fn native_work_image_bounded_page_preserves_older_uncertainty_per_item() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-image-bounded-page").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    library.list("", None, None).unwrap();
    let first = library.create_fixture_blank(BlankKind::Image, "First").unwrap();
    library.open_written(&first, "First", "image").unwrap();
    library.fixture_image_page_with_older_uncertainty(&first.item_id, first.revision);
    library.list("", None, None).unwrap();
    let second = library.create_fixture_blank(BlankKind::Image, "Second").unwrap();
    library.open_written(&second, "Second", "image").unwrap();
    library.fixture_rejected_image(&second.item_id, second.revision, "Unrelated rejection");
    drop(library);

    let mut reopened = OrdinaryWorkLibrary::open(profile).unwrap();
    reopened.open_written(&second, "Second", "image").unwrap();
    let unrelated = reopened.saved_image_jobs(&second.item_id, second.revision).unwrap();
    assert_eq!(unrelated.len(), 1);
    assert_eq!(unrelated[0].status, "failed");
    reopened.open_written(&first, "First", "image").unwrap();
    let jobs = reopened.saved_image_jobs(&first.item_id, first.revision).unwrap();
    assert_eq!(jobs.len(), 20);
    assert_eq!(jobs[0].status, "failed");
    assert_eq!(jobs[19].status, "interrupted");
    assert_eq!(jobs[19].remote_outcome, "unknown");
    assert!(reopened.latest_image_result(&first.item_id, first.revision).is_err());
    // The other item's rejection cannot clear the older uncertain request.
}

#[test]
fn native_work_image_transport_outcomes_survive_reopen_and_fence_unknown() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("native-image-transport-journal").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    library.list("", None, None).unwrap();
    let cases = [
        ("REQUEST_NOT_SENT", "failed", "rejected", true, true),
        ("AUTH_UNAVAILABLE", "failed", "rejected", true, true),
        ("INVALID_REQUEST", "failed", "rejected", true, true),
        ("INVALID_REFERENCE", "failed", "rejected", true, true),
        ("AUTH_REJECTED", "failed", "rejected", false, true),
        ("RATE_LIMIT", "failed", "rejected", false, true),
        ("PROMPT_REJECTED", "failed", "rejected", false, true),
        ("REFERENCE_REJECTED", "failed", "rejected", false, true),
        ("REMOTE_UNCERTAIN", "interrupted", "unknown", false, false),
        ("INVALID_OUTPUT", "interrupted", "unknown", false, false),
        ("UNRECOGNIZED", "interrupted", "unknown", false, false),
        ("REMOTE_COMPLETED", "interrupted", "completed", false, false),
    ];
    let mut receipts = Vec::new();
    for (code, status, remote, not_sent, settled) in cases {
        library.list("", None, None).unwrap();
        let created = library.create_fixture_blank(BlankKind::Image, code).unwrap();
        library.open_written(&created, code, "image").unwrap();
        library.fixture_image_transport_failure(&created.item_id, created.revision, code, settled);
        receipts.push((created, code, status, remote, not_sent));
    }
    drop(library);
    let mut reopened = OrdinaryWorkLibrary::open(profile).unwrap();
    for (created, code, status, remote, not_sent) in receipts {
        reopened.open_written(&created, code, "image").unwrap();
        let jobs = reopened.saved_image_jobs(&created.item_id, created.revision).unwrap();
        // Settled fixtures append an explicit second no-send attempt.
        let original = if status == "failed" { &jobs[1] } else { &jobs[0] };
        assert_eq!((original.status.as_str(), original.remote_outcome.as_str(), original.not_sent),
            (status, remote, not_sent), "{code}");
    }
}
