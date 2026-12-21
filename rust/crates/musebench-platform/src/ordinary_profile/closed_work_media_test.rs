#[test]
fn native_selected_media_import_and_relink_reopen_with_originals_and_history() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{
        controls::{timeline::Change, Action},
        CreativeChange,
    };
    let f = Fixture::new();
    let profile = Arc::new(f.create("cold-media-intake").unwrap());
    let path = f.root.join("cold-media-intake");
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-managed-import.mjs");
    let original = |mode: &str| {
        let r = std::process::Command::new("node")
            .arg(&script)
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        serde_json::from_slice::<serde_json::Value>(&r.stdout).unwrap()
    };
    let seeded = original("seed");
    let id = seeded["id"].as_str().unwrap();
    let selected = |i: usize| File::open(path.join(seeded["names"][i].as_str().unwrap())).unwrap();
    library.list("", None, None).unwrap();
    library.document(id, 0, 0, 0).unwrap();
    let first = library.fixture_import(id, 0, selected(0), None).unwrap();
    library
        .open_written(&first, "Imported footage", "video")
        .unwrap();
    let a = original("favorite");
    let duplicate = library.fixture_import(id, 1, selected(0), None).unwrap();
    library
        .open_written(&duplicate, "Imported footage", "video")
        .unwrap();
    let rows = library.list_managed_assets(id, 2).unwrap();
    assert_eq!(rows.len(), 1);
    let key = a["id"].as_str().unwrap();
    let sha = a["hash"].as_str().unwrap();
    assert_eq!(rows[0].id, key);
    assert!(library
        .fixture_import(id, 1, selected(1), Some((key, sha)))
        .is_err());
    assert!(library
        .fixture_import(id, 2, selected(1), Some((key, &"0".repeat(64))))
        .is_err());
    let saved = library
        .fixture_import(id, 2, selected(1), Some((key, sha)))
        .unwrap();
    let v = library
        .open_written(&saved, "Imported footage", "video")
        .unwrap();
    let a = v.controls.timeline.unwrap().assets.remove(0);
    assert_eq!(a.reference.id, key);
    assert_ne!(a.reference.hash, sha);
    let op = Action::Timeline(Change::Insert {
        asset: a.reference,
        track: "video-1".into(),
        at: 0,
    });
    let saved = library
        .fixture_creative(id, 3, CreativeChange::Manage(&op))
        .unwrap();
    let verified = original("verify");
    library
        .open_written(&saved, "Imported footage", "video")
        .unwrap();
    let extra = library.fixture_import(id, 4, selected(0), None).unwrap();
    library
        .open_written(&extra, "Imported footage", "video")
        .unwrap();
    use super::super::closed_work_library::WorkAssetAction;
    let mut entries = library.list_managed_assets(id, 5).unwrap();
    assert_eq!(entries.len(), 2);
    let used = entries.remove(0);
    let spare = entries.remove(0);
    assert!(used.favorite && !used.missing && used.uses == 1 && spare.uses == 0);
    let thumb = library
        .managed_asset_thumbnail(id, 5, &used.id, &used.hash)
        .unwrap();
    assert_eq!(&thumb[..8], b"\x89PNG\r\n\x1a\n");
    assert!(library
        .fixture_asset_change(id, 5, &used.id, &used.hash, WorkAssetAction::Remove)
        .is_err());
    original("external-favorite");
    assert!(library
        .fixture_asset_change(
            id,
            5,
            &spare.id,
            &spare.hash,
            WorkAssetAction::Rename("Stale".into())
        )
        .is_err());
    library.list_managed_assets(id, 5).unwrap();
    library
        .fixture_asset_change(
            id,
            5,
            &used.id,
            &used.hash,
            WorkAssetAction::Rename("Camera roll – café".into()),
        )
        .unwrap();
    library.list_managed_assets(id, 5).unwrap();
    library
        .fixture_asset_change(
            id,
            5,
            &used.id,
            &used.hash,
            WorkAssetAction::Favorite(false),
        )
        .unwrap();
    library.list_managed_assets(id, 5).unwrap();
    library
        .fixture_asset_change(id, 5, &spare.id, &spare.hash, WorkAssetAction::Remove)
        .unwrap();
    let rows = library.list_managed_assets(id, 5).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].name, "Camera roll – café");
    assert!(!rows[0].favorite);
    let catalog = original("verify-catalog");
    assert_eq!(catalog["retainedRevision"], 5);
    println!("Original catalog: {catalog}");
    assert_eq!(verified["usage"], 1);
    let history = library.saved_versions(id, 5, 0).unwrap();
    assert_eq!(history.entries.len(), 6);
    assert!(library.preview_version(id, 5, 10, 0).is_err());
    let preview = library.preview_version(id, 5, 1, 0).unwrap();
    assert_eq!(preview.title, "Imported footage");
    library
        .fixture_name_version(id, 5, "  A named cut – قبل  ")
        .unwrap();
    let renamed = library
        .fixture_creative(
            id,
            5,
            CreativeChange::Rename {
                before: "Imported footage",
                after: "Temporary title",
            },
        )
        .unwrap();
    library
        .open_written(&renamed, "Temporary title", "video")
        .unwrap();
    let history = library.saved_versions(id, 6, 0).unwrap();
    assert_eq!(
        history.entries[5].name.as_deref(),
        Some("A named cut – قبل")
    );
    // A retained historical render can be reviewed without restoring it or
    // reading a destination from the job. Rewriting the job invalidates review.
    {
        use sha2::{Digest,Sha256};
        let data=path.join("source-data/work");
        let dir=data.join("documents").join(format!("{:x}",Sha256::digest(id)));
        let pointer=std::fs::read(dir.join("revisions.json")).unwrap();
        let json:serde_json::Value=serde_json::from_slice(&pointer).unwrap();
        let hash=json["history"][5]["hash"].as_str().unwrap();
        let doc:serde_json::Value=serde_json::from_slice(
            &std::fs::read(dir.join(format!("snapshots/r5-{hash}.json"))).unwrap()).unwrap();
        let jobs=data.join("studio/jobs");
        std::fs::create_dir_all(&jobs).unwrap();
        let key="a68c9b58-55aa-45e1-bb56-716fd85ede39";
        let file=jobs.join(format!("{key}.json"));
        let mut record=serde_json::json!({"id":key,"itemId":id,"kind":"export",
            "format":"mp4","revision":5,"document":doc,"remote":false,
            "settings":{},"state":"failed","progress":0});
        std::fs::write(&file,serde_json::to_vec(&record).unwrap()).unwrap();
        let stamp=||library.saved_jobs().unwrap().into_iter().find(|r|r.id==key).unwrap().catalog;
        let before=stamp();
        let mut filtered=OrdinaryWorkLibrary::open(profile.clone()).unwrap();
        assert!(filtered.list("No such video 97f62",None,None).unwrap().items.is_empty());
        assert!(filtered.review_historical_job(key,before).is_err());
        assert!(filtered.locate_job_source(key,[0;32]).is_err());
        let located=filtered.locate_job_source(key,before).unwrap();
        assert!(located.items.iter().any(|v|v.id==id && v.document_revision==Some(6)));
        assert_eq!(filtered.review_historical_job(key,before).unwrap().revision,5);
        drop(filtered);
        let review=library.review_historical_job(key,before).unwrap();
        assert_eq!((review.head,review.revision),(6,5));
        assert_eq!(review.history_sha,<[u8;32]>::from(Sha256::digest(&pointer)));
        {
            use musebench_core::work::{document_print::source::Format, saved_library::jobs::JobCheck};
            let folder=data.join("render-artifacts");
            std::fs::create_dir_all(&folder).unwrap();
            let artifact=folder.join(format!("{key}.mp4"));
            let bytes=b"\0\0\0\x20ftypisom0000000000000000000000000000";
            std::fs::write(&artifact,bytes).unwrap();
            let mut finished=record.clone();
            finished["state"]="completed".into();
            finished["destinationPath"]=serde_json::json!(artifact.canonicalize().unwrap());
            finished["receipt"]=serde_json::json!({"itemId":id,"revision":5,"format":"mp4",
                "hash":format!("{:x}",Sha256::digest(bytes)),"bytes":bytes.len()});
            std::fs::write(&file,serde_json::to_vec(&finished).unwrap()).unwrap();
            let receipt=stamp();
            let observed=library.inspect_saved_job(key,receipt,JobCheck::ManagedArtifact).unwrap();
            assert_eq!(observed.copy_format,Some(Format::VideoMp4));
            let copy=f.root.join("verified-copy.mp4");
            let mut target=std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&copy).unwrap();
            std::fs::write(&artifact,vec![0;bytes.len()]).unwrap();
            assert!(library.copy_saved_output(key,receipt,Format::VideoMp4,&mut target,||true).is_err());
            assert_eq!(target.metadata().unwrap().len(),0);
            std::fs::write(&artifact,bytes).unwrap();
            assert!(library.copy_saved_output(key,receipt,Format::Pdf,&mut target,||true).is_err());
            library.copy_saved_output(key,receipt,Format::VideoMp4,&mut target,||true).unwrap();
            assert!(library.copy_saved_output(key,receipt,Format::VideoMp4,&mut target,||true).is_err());
            drop(target);
            assert_eq!(std::fs::read(copy).unwrap(),bytes);
        }
        record["document"]["title"]="A different document".into();
        std::fs::write(&file,serde_json::to_vec(&record).unwrap()).unwrap();
        assert!(library.review_historical_job(key,before).is_err());
        assert!(library.review_historical_job(key,stamp()).is_err());
        assert_eq!(std::fs::read(dir.join("revisions.json")).unwrap(),pointer);
    }
    original("external-checkpoint");
    assert!(library.fixture_restore_version(id, 6, 1).is_err());
    library.saved_versions(id, 6, 0).unwrap();
    let restored = library.fixture_restore_version(id, 6, 1).unwrap();
    let current = library
        .open_written(&restored, "Imported footage", "video")
        .unwrap();
    assert_eq!(
        current.controls.timeline.unwrap().assets[0].reference.hash,
        sha
    );
    drop(library);
    let versions = original("verify-versions");
    assert_eq!(versions["restored"], 7);
    println!("Original versions: {versions}");
    println!("Original consumer: {verified}");
}


#[test]
fn native_narration_import_reopens_without_timeline_changes() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use sha2::{Digest, Sha256};

    let f = Fixture::new();
    let profile = Arc::new(f.create("cold-media-intake").unwrap());
    let path = f.root.join("cold-media-intake");
    // Initialize the disposable profile roots before the offline video seed.
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-managed-import.mjs");
    let seeded = std::process::Command::new("node")
        .arg(script)
        .arg(&path)
        .arg("seed")
        .output()
        .unwrap();
    assert!(
        seeded.status.success(),
        "{}",
        String::from_utf8_lossy(&seeded.stderr)
    );
    let seeded: serde_json::Value = serde_json::from_slice(&seeded.stdout).unwrap();
    let id = seeded["id"].as_str().unwrap();
    let dir = path
        .join("source-data/work/documents")
        .join(format!("{:x}", Sha256::digest(id)));
    let pointer_path = dir.join("revisions.json");
    let original_pointer = std::fs::read(&pointer_path).unwrap();
    let snapshot = |revision: u64| -> serde_json::Value {
        let pointer: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&pointer_path).unwrap()).unwrap();
        let entry = pointer["history"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["revision"].as_u64() == Some(revision))
            .unwrap();
        let hash = entry["hash"].as_str().unwrap();
        serde_json::from_slice(
            &std::fs::read(dir.join(format!("snapshots/r{revision}-{hash}.json"))).unwrap(),
        )
        .unwrap()
    };
    let before = snapshot(0);
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36u32 + 16000).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&8000u32.to_le_bytes());
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&16000u32.to_le_bytes());
    wav.resize(44 + 16000, 0);
    assert_eq!(OrdinaryWorkLibrary::narration_duration(&wav).unwrap(), 1.0);

    library.list("", None, None).unwrap();
    library.document(id, 0, 0, 0).unwrap();
    assert!(library
        .import_narration(id, 1, wav.clone(), || true)
        .is_err());
    assert!(library
        .import_narration(id, 0, wav.clone(), || false)
        .is_err());
    assert_eq!(std::fs::read(&pointer_path).unwrap(), original_pointer);
    assert!(library.list_managed_assets(id, 0).unwrap().is_empty());
    let receipt = library
        .import_narration(id, 0, wav.clone(), || true)
        .unwrap();
    assert_eq!(receipt.revision, 1);
    library
        .open_written(&receipt, "Imported footage", "video")
        .unwrap();
    drop(library);

    let mut reopened = OrdinaryWorkLibrary::open(profile).unwrap();
    reopened.list("", None, None).unwrap();
    reopened.document(id, 1, 0, 0).unwrap();
    let assets = reopened.list_managed_assets(id, 1).unwrap();
    assert_eq!(assets.len(), 1);
    let asset = &assets[0];
    let hash = format!("{:x}", Sha256::digest(&wav));
    assert_eq!(asset.hash, hash);
    assert_eq!(asset.name, "Windows narration.wav");
    assert_eq!(asset.media_type, "audio/wav");
    assert_eq!(asset.bytes, wav.len() as u64);
    assert!(!asset.missing);
    assert_eq!(asset.uses, 0);
    let original = path
        .join("source-data/work/studio/assets")
        .join(id)
        .join("assets/originals")
        .join(format!("{hash}.wav"));
    assert_eq!(std::fs::read(original).unwrap(), wav);
    let after = snapshot(1);
    assert_eq!(before["data"], after["data"]);
    assert_eq!(after["assets"].as_array().unwrap().len(), 1);
}
