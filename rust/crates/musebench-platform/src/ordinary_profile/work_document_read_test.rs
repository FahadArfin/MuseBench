include!("closed_work_creative_test.rs");

#[test]
fn saved_document_page_reads_only_the_selected_original_snapshot() {
    use sha2::{Digest, Sha256};
    const BYTES: &[u8] = include_bytes!(
        "../../../../../test/fixtures/rust-work-golden-supported-v2/projects/document.json"
    );
    const ID: &str = "8376e721-6f65-4a61-8079-533bad8cf79e";
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("saved-document").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile).unwrap();
    let key = format!("{:x}", Sha256::digest(ID));
    let hash = format!("{:x}", Sha256::digest(BYTES));
    let dir = roots
        .data_dir()
        .join("work/documents")
        .join(key)
        .join("snapshots");
    let slot = dir.join(format!("r0-{hash}.json"));
    fs::create_dir_all(&dir).unwrap();
    fs::write(&slot, BYTES).unwrap();
    let read = || roots.saved_document_page(ID, 0, &hash, BYTES.len() as u64, 0, 0);
    assert_eq!(
        read().unwrap().unwrap().text,
        "Golden source café\n\nItem | Amount\nSynthetic | 42"
    );
    assert!(roots.saved_document_page(ID, 0, &hash, 1, 0, 0).is_err());
    let alias = dir.join("alias");
    fs::hard_link(&slot, &alias).unwrap();
    assert!(read().is_err());
    fs::remove_file(alias).unwrap();
    let mut different = BYTES.to_vec();
    let tail = different.len() - 1;
    different[tail] = b' ';
    fs::write(&slot, different).unwrap();
    assert!(read().is_err());
}

#[test]
fn closed_work_blank_creation_and_edit_reopen_in_original_service() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;
    use serde_json::Value;
    for existing in [false, true] {
        let fixture = Fixture::new();
        let profile = Arc::new(fixture.create("cold-create").unwrap());
        let mut owner = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
        let path = fixture.root.join("cold-create");
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../test/fixtures/native-work-cold-create.mjs");
        let manifest = path.join("source-data/work/manifest.json");
        let run = |args: &[&str]| {
            let r = std::process::Command::new("node")
                .arg(&script)
                .arg(&path)
                .args(args)
                .output()
                .unwrap();
            assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
            serde_json::from_slice::<Value>(&r.stdout).unwrap()
        };
        let prior = if existing {
            run(&["seed"]);
            let mut data: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
            data["userFields"] = serde_json::json!({"é":[4,true]});
            data["items"][0]["userMarker"] = "preserve existing record".into();
            fs::write(&manifest, serde_json::to_vec(&data).unwrap()).unwrap();
            Some(data)
        } else {
            None
        };
        owner.list("", None, None).unwrap();
        assert!(owner
            .create_fixture_blank(BlankKind::Document, "\ninvalid")
            .is_err());
        let receipt = owner
            .create_fixture_blank(BlankKind::Document, "Native café 🧭")
            .expect("create source document");
        let after: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(after["activeId"], receipt.item_id);
        if let Some(prior) = prior {
            assert_eq!(after["userFields"], prior["userFields"]);
            assert_eq!(after["items"][0], prior["items"][0]);
        }
        owner.list("", None, None).unwrap();
        let doc = owner.document(&receipt.item_id, 0, 0, 0).unwrap();
        assert_eq!(doc.editable.len(), 1);
        let block = &doc.editable[0].block_id;
        let saved = owner
            .commit_fixture_paragraph(&receipt.item_id, 0, block, "", "First native paragraph")
            .unwrap();
        assert_eq!(saved.revision, 1);
        drop(owner);
        let verified = run(&["verify", &receipt.item_id, block]);
        assert_eq!(verified["revision"], 1);
        println!(
            "closed Work create existing={existing} original cold read revision 1, initial sha256 {}, edited sha256 {}",
            receipt.sha256, saved.sha256
        );
        if existing {
            use musebench_core::work::creative_edit::CreativeChange;
            let mut owner = OrdinaryWorkLibrary::open(profile).unwrap();
            let before: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
            let mut creations = Vec::new();
            for kind in BlankKind::ALL
                .into_iter()
                .filter(|k| *k != BlankKind::Document)
            {
                owner.list("", None, None).unwrap();
                let receipt = owner
                    .create_fixture_blank(kind, &kind.default_title())
                    .unwrap();
                let row = owner
                    .list(&kind.default_title(), Some(kind.key()), None)
                    .unwrap();
                assert!(row.items.iter().any(|row| row.id == receipt.item_id));
                let preview = owner.document(&receipt.item_id, 0, 0, 0).unwrap();
                assert_eq!(preview.kind, kind.key());
                assert!(!preview.has_captions);
                if kind == BlankKind::Video {
                    assert!(owner
                        .fixture_export_subtitles(&receipt.item_id, 0, "srt")
                        .is_err());
                }
                let id = &receipt.item_id;
                assert!(owner
                    .fixture_creative(id, 0, CreativeChange::AddText { surface: "other" })
                    .is_err());
                let addition = if kind == BlankKind::Video {
                    assert!(preview.insert_targets.is_empty());
                    CreativeChange::FirstCaption
                } else {
                    assert_eq!(preview.insert_targets.len(), 1);
                    CreativeChange::AddText {
                        surface: &preview.insert_targets[0].id,
                    }
                };
                let added = owner.fixture_creative(id, 0, addition).unwrap();
                let read = owner
                    .open_written(&added, &kind.default_title(), kind.key())
                    .unwrap();
                assert_eq!(added.revision, 1);
                let field = read.editable.last().expect("default text or caption");
                let after = "Native second revision 🧭";
                let edit = if kind == BlankKind::Video {
                    assert!(read.has_captions);
                    assert!(owner
                        .fixture_creative(id, 1, CreativeChange::FirstCaption)
                        .is_err());
                    CreativeChange::Caption {
                        id: &field.block_id,
                        before: &field.text,
                        after,
                    }
                } else {
                    CreativeChange::ObjectText {
                        surface: field.surface_id.as_deref().unwrap(),
                        node: &field.block_id,
                        before: &field.text,
                        after,
                    }
                };
                assert_eq!(owner.fixture_creative(id, 1, edit).unwrap().revision, 2);
                creations.push(serde_json::json!({"id":receipt.item_id,"kind":kind.key(),"sha256":receipt.sha256}));
            }
            drop(owner);
            let after: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
            assert_eq!(after["userFields"], before["userFields"]);
            assert!(after["items"]
                .as_array()
                .unwrap()
                .starts_with(before["items"].as_array().unwrap()));
            assert_eq!(after["activeId"], creations.last().unwrap()["id"]);
            let checked = run(&[
                "verify-creations",
                &serde_json::to_string(&creations).unwrap(),
            ]);
            assert_eq!(checked["verified"], 5);
            println!(
                "Five fresh native creative revisions exactly matched original Start blank documents, immutable bytes and cold workspace owners: {creations:?}"
            );
        }
    }
}

#[test]
fn closed_work_library_reads_two_original_pages_without_a_source_worker_and_fences_stale_selections(
) {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-work").unwrap());
    // Source-root layout is created by the owner before the original app writes its fixture.
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    let profile_path = fixture.root.join("cold-work");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-cold-library.mjs");
    let output = std::process::Command::new("node")
        .arg(script)
        .arg(&profile_path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "original fixture failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected: Value = serde_json::from_slice(&output.stdout).unwrap();
    // The original source process has exited. All following calls run in this Rust process.
    let id = expected["row"]["id"].as_str().unwrap();
    let rev = expected["row"]["documentRevision"].as_u64().unwrap();
    assert!(library.document(id, rev, 0, 0).is_err());
    let page = library.list("CAFÉ", Some("document"), None).unwrap();
    assert_eq!(page.items.len(), 1);
    assert!(page.next_cursor.is_none());
    let row = &page.items[0];
    assert_eq!(row.id, id);
    assert_eq!(row.title, expected["row"]["title"].as_str().unwrap());
    assert!(library.document(id, rev, 1, 0).is_err());
    let first = library.document(id, rev, 0, 0).unwrap();
    assert_eq!(first.text, expected["first"].as_str().unwrap());
    assert_eq!(
        serde_json::to_value(&first.editable).unwrap(),
        expected["editable"]
    );
    assert!(first.more_text);
    assert_eq!(
        library.document(id, rev, 1, 0).unwrap().text,
        expected["last"].as_str().unwrap()
    );
    let root = profile_path.join("source-data/work");
    let manifest = root.join("manifest.json");
    let raw = fs::read(&manifest).unwrap();
    let mut change: Value = serde_json::from_slice(&raw).unwrap();
    change["futureMetadata"] = true.into();
    fs::write(&manifest, change.to_string()).unwrap();
    assert!(library.document(id, rev, 0, 0).is_err());
    fs::write(&manifest, raw).unwrap();
    library.list("", None, None).unwrap();
    library.document(id, rev, 0, 0).unwrap();
    let pointer = root
        .join("documents")
        .join(format!("{:x}", Sha256::digest(id)))
        .join("revisions.json");
    let bytes = fs::read(&pointer).unwrap();
    let alias = pointer.with_extension("alias");
    fs::hard_link(&pointer, &alias).unwrap();
    assert!(library.document(id, rev, 0, 0).is_err());
    fs::remove_file(alias).unwrap();
    assert_eq!(fs::read(pointer).unwrap(), bytes);
}

#[test]
fn selected_paragraph_stage_keeps_history_and_publishes_only_the_reviewed_native_bytes() {
    use super::super::work_publication::WorkPublicationPhase;
    use musebench_core::work::document_edit::ParagraphChange;
    use sha2::{Digest, Sha256};
    const ORIGINAL: &[u8] = include_bytes!(
        "../../../../../test/fixtures/rust-work-golden-supported-v2/projects/document.json"
    );
    let item = "8376e721-6f65-4a61-8079-533bad8cf79e";
    let fixture = Fixture::new();
    let roots = OrdinarySourceRoots::prepare(Arc::new(fixture.create("native-paragraph").unwrap()))
        .unwrap();
    let dir = roots
        .data_dir()
        .join("work/documents")
        .join(format!("{:x}", Sha256::digest(item)));
    let snapshots = dir.join("snapshots");
    fs::create_dir_all(&snapshots).unwrap();
    let hash = Sha256::digest(ORIGINAL);
    let hash_string = format!("{hash:x}");
    let old_leaf = format!("r0-{hash_string}.json");
    fs::write(snapshots.join(&old_leaf), ORIGINAL).unwrap();
    let pointer = serde_json::json!({"version":1,"itemId":item,"head":0,"history":[{"revision":0,"file":old_leaf,"bytes":ORIGINAL.len(),"hash":hash_string}]});
    fs::write(dir.join("revisions.json"), pointer.to_string()).unwrap();
    let mut lease = roots.acquire_work_write(item).unwrap();
    let temp = ".work-document-9f4b2c3d-0abc-4abc-8abc-0123456789ab.tmp";
    let now = "2026-12-01T10:00:00.000Z";
    let edit = ParagraphChange {
        block_id: "paragraph",
        original: "Golden source café",
        text: "Native 🧭",
    };
    let stale = ParagraphChange {
        original: "different",
        ..edit
    };
    assert!(lease
        .stage_paragraph(0, 2, now, hash.into(), ORIGINAL.len() as u64, temp, &stale)
        .is_err());
    assert!(!snapshots.join(temp).exists());
    let (len, digest) = lease
        .stage_paragraph(0, 2, now, hash.into(), ORIGINAL.len() as u64, temp, &edit)
        .unwrap();
    assert!(lease
        .stage_paragraph(0, 2, now, hash.into(), ORIGINAL.len() as u64, temp, &edit)
        .is_err());
    let expected = fs::read(snapshots.join(temp)).unwrap();
    let mut document: serde_json::Value = serde_json::from_slice(ORIGINAL).unwrap();
    document["data"]["blocks"][0]["runs"][0]["text"] = "Native 🧭".into();
    document["updatedAt"] = now.into();
    document["revision"] = 2.into();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&expected).unwrap(),
        document
    );
    lease
        .publish_staged(WorkPublicationPhase::Snapshot, 2, temp, len, digest)
        .unwrap();
    assert_eq!(
        fs::read(snapshots.join(format!("r2-{}.json", super::super::hex(&digest)))).unwrap(),
        expected
    );
    assert_eq!(fs::read(snapshots.join(old_leaf)).unwrap(), ORIGINAL);
    let hidden = format!(r#"{{"id":"{item}","revision":2,"data":{{"chartLabel":"\ud800"}}}}"#);
    fs::write(dir.join(temp), &hidden).unwrap();
    lease
        .publish_staged(
            WorkPublicationPhase::Mirror,
            2,
            temp,
            hidden.len() as u64,
            Sha256::digest(hidden.as_bytes()).into(),
        )
        .unwrap();
    assert_eq!(
        fs::read_to_string(dir.join("work-document.json")).unwrap(),
        hidden
    );
}

#[test]
fn closed_work_paragraph_save_original_reopen_and_unknown_commit_do_not_replay() {
    use super::super::closed_work_library::{OrdinaryWorkLibrary, WorkSaveError};
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    for conflict in [false, true] {
        let fixture = Fixture::new();
        let profile = Arc::new(fixture.create("cold-work").unwrap());
        let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
        let profile_path = fixture.root.join("cold-work");
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../test/fixtures/native-work-cold-library.mjs");
        let source = std::process::Command::new("node")
            .arg(&script)
            .arg(&profile_path)
            .output()
            .unwrap();
        assert!(
            source.status.success(),
            "original fixture failed: {}",
            String::from_utf8_lossy(&source.stderr)
        );
        let expected: Value = serde_json::from_slice(&source.stdout).unwrap();
        let id = expected["row"]["id"].as_str().unwrap();
        let work = profile_path.join("source-data/work");
        let manifest = work.join("manifest.json");
        let mut initial: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        initial["userLibraryMetadata"] = serde_json::json!({"preserve":"café"});
        fs::write(&manifest, serde_json::to_vec(&initial).unwrap()).unwrap();
        let dir = work
            .join("documents")
            .join(format!("{:x}", Sha256::digest(id)));
        let old_pointer = fs::read(dir.join("revisions.json")).unwrap();
        let prior: Value = serde_json::from_slice(&old_pointer).unwrap();
        let old_snapshot = dir
            .join("snapshots")
            .join(prior["history"][0]["file"].as_str().unwrap());
        let old_bytes = fs::read(&old_snapshot).unwrap();
        let _rows = library.list("", None, None).unwrap();
        let view = library.document(id, 0, 0, 0).unwrap();
        let p = &view.editable[0];
        let new_text = "Edited in native Work · 🧭";
        assert_eq!(
            library
                .commit_fixture_paragraph(id, 0, &p.block_id, "unreviewed", new_text)
                .unwrap_err(),
            WorkSaveError::Rejected
        );
        // Simulate an orphan revision 7. Its number cannot be reused.
        let orphan = dir
            .join("snapshots")
            .join(format!("r7-{}.json", "a".repeat(64)));
        fs::write(orphan, br#"{"unregistered":true}"#).unwrap();
        let blocker = conflict.then(|| {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&manifest)
                .unwrap()
        });
        let result = library.commit_fixture_paragraph(id, 0, &p.block_id, &p.text, new_text);
        if conflict {
            assert_eq!(result.unwrap_err(), WorkSaveError::Unknown);
            assert_eq!(
                library
                    .commit_fixture_paragraph(id, 0, &p.block_id, &p.text, new_text)
                    .unwrap_err(),
                WorkSaveError::Unknown
            );
            assert_eq!(
                serde_json::from_slice::<Value>(&fs::read(&manifest).unwrap()).unwrap(),
                initial
            );
        } else {
            let done = result.unwrap();
            assert_eq!(done.revision, 8);
            let current: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
            assert_eq!(
                current["userLibraryMetadata"],
                initial["userLibraryMetadata"]
            );
            assert_eq!(
                library
                    .commit_fixture_paragraph(id, 0, &p.block_id, &p.text, new_text)
                    .unwrap_err(),
                WorkSaveError::Rejected
            );
        }
        drop(blocker);
        drop(library);
        assert_eq!(fs::read(&old_snapshot).unwrap(), old_bytes);
        let backup: Value =
            serde_json::from_slice(&fs::read(dir.join("revisions.previous.json")).unwrap())
                .unwrap();
        assert_eq!(backup, prior);
        let published: Value =
            serde_json::from_slice(&fs::read(dir.join("revisions.json")).unwrap()).unwrap();
        assert_eq!(published["head"], 8);
        let leaf = published["history"].as_array().unwrap().last().unwrap()["file"]
            .as_str()
            .unwrap();
        let new_bytes = fs::read(dir.join("snapshots").join(leaf)).unwrap();
        assert_eq!(new_bytes, fs::read(dir.join("work-document.json")).unwrap());
        let read = std::process::Command::new("node")
            .arg(&script)
            .arg(&profile_path)
            .args(["read-saved", id, "8", new_text])
            .output()
            .unwrap();
        assert!(
            read.status.success(),
            "original cold reopen failed: {}",
            String::from_utf8_lossy(&read.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&read.stdout).unwrap()["historyIntact"],
            true
        );
        let recovered: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
        assert_eq!(
            recovered["userLibraryMetadata"],
            initial["userLibraryMetadata"]
        );
        println!(
            "ordinary-work-closed-save {} rev0={} bytes {:x}, rev8={} bytes {:x}, original reopened",
            if conflict { "recovered" } else { "confirmed" },
            old_bytes.len(),
            Sha256::digest(&old_bytes),
            new_bytes.len(),
            Sha256::digest(&new_bytes)
        );
    }
}

#[test]
fn work_studio_edits_undo_redo_and_diverge_at_the_reviewed_head() {
    use super::super::closed_work_library::{OrdinaryWorkLibrary, WorkSaveError};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-work").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    let root = fixture.root.join("cold-work");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/native-work-cold-library.mjs");
    let output = std::process::Command::new("node").arg(&script).arg(&root).output().unwrap();
    assert!(output.status.success(), "{}",String::from_utf8_lossy(&output.stderr));
    let original: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let id = original["row"]["id"].as_str().unwrap();
    library.list("", None, None).unwrap();
    let view = library.document(id, 0, 0, 0).unwrap();
    assert!(!view.can_undo && !view.can_redo);
    let p = &view.editable[0];
    let first = library.commit_fixture_paragraph(id, 0, &p.block_id, &p.text, "Revised text").unwrap();
    let revised = library.open_written(&first, &view.title, &view.kind).unwrap();
    assert!(revised.can_undo && !revised.can_redo);
    assert!(matches!(library.step_history(id, 0, false),Err(WorkSaveError::Rejected)));
    let (back, undone) = library.step_history(id, first.revision, false).unwrap();
    assert!(back.revision > first.revision && !undone.can_undo && undone.can_redo);
    assert_eq!(undone.editable[0].text, p.text);
    let (again, redone) = library.step_history(id, back.revision, true).unwrap();
    assert!(again.revision > back.revision && redone.can_undo && !redone.can_redo);
    assert_eq!(redone.editable[0].text, "Revised text");
    let (second_back, _) = library.step_history(id, again.revision, false).unwrap();
    let different = library.commit_fixture_paragraph(id, second_back.revision, &p.block_id, &p.text, "A different edit").unwrap();
    let doc = library.open_written(&different, &view.title, &view.kind).unwrap();
    assert!(doc.can_undo && !doc.can_redo);
    drop(library);
    let original = std::process::Command::new("node").arg(&script).arg(&root)
        .args(["read-saved", id, &different.revision.to_string(), "A different edit"]).output().unwrap();
    assert!(original.status.success(),"{}",String::from_utf8_lossy(&original.stderr));
    let session = std::process::Command::new("node").arg(&script).arg(&root)
        .args(["verify-studio-history", id])
        .args([first.revision, back.revision, again.revision, second_back.revision, different.revision].map(|r|r.to_string()))
        .output().unwrap();
    assert!(session.status.success(), "{}",String::from_utf8_lossy(&session.stderr));
    let mut cold = OrdinaryWorkLibrary::open(profile).unwrap();
    cold.list("",None,None).unwrap();
    let doc = cold.document(id,different.revision,0,0).unwrap();
    assert_eq!(doc.editable[0].text,"A different edit");
    assert!(!doc.can_undo && !doc.can_redo);
}

#[test]
fn compared_document_jump_is_owner_bound_and_stale_after_edit() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;
    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("document-history-jump").unwrap());
    let mut library=OrdinaryWorkLibrary::open(profile).unwrap();
    library.list("",None,None).unwrap();
    let created=library.create_fixture_blank(BlankKind::Document,"History fixture").unwrap();
    library.list("",None,None).unwrap();
    let original=library.document(&created.item_id,0,0,0).unwrap();
    let block=original.editable[0].block_id.clone();
    let first=library.commit_fixture_paragraph(&created.item_id,0,&block,"","Earlier text").unwrap();
    library.open_written(&first,"History fixture","document").unwrap();
    let second=library.commit_fixture_paragraph(&created.item_id,1,&block,"Earlier text","Later text").unwrap();
    library.open_written(&second,"History fixture","document").unwrap();
    library.saved_versions(&created.item_id,2,0).unwrap();
    assert!(library.preview_compared_slide(&created.item_id,2,1).is_err());
    assert!(library.compare_document_version(&created.item_id,2,1).unwrap().1);
    let page=library.preview_compared_slide(&created.item_id,2,1).unwrap();
    assert!(page.text.contains("Earlier text"));
    assert!(library.preview_compared_slide("wrong-owner",2,1).is_err());
    let third=library.commit_fixture_paragraph(&created.item_id,2,&block,"Later text","Newest text").unwrap();
    library.open_written(&third,"History fixture","document").unwrap();
    assert!(library.preview_compared_slide(&created.item_id,2,1).is_err());
}
