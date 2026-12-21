// This test creates all data under the native disposable Fixture root.
#[test]
fn portable_work_library_export_reviews_and_rejects_stale_or_cancelled_source() {
    use crate::ordinary_profile::{WorkLibraryPublication, WorkLibraryTransfer};
    use crate::windows_services::WorkExportFolder;
    use std::cell::Cell;

    let fixture = Fixture::new();
    // The seeding script enforces this fixed disposable profile name and root.
    let profile = Arc::new(fixture.create("cold-portable-project").unwrap());
    let _roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let profile_path = fixture.root.join("cold-portable-project");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-portable-project.mjs");
    let seed = std::process::Command::new("node").arg(script).arg(&profile_path)
        .arg("seed").output().unwrap();
    assert!(seed.status.success(), "{}", String::from_utf8_lossy(&seed.stderr));
    // Two synthetic workspace inputs are listed in the source library. The
    // portable library must disclose their omission and never export their paths.
    let manifest_path = profile_path.join("source-data/work/manifest.json");
    let mut original: serde_json::Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    original["items"][0]["item"]["sources"] = serde_json::json!([
        {"id":"11111111-1111-4111-8111-111111111111","path":"inputs/private-one.csv","bytes":5,"name":"one.csv","addedAt":"2026-11-01T14:00:00.000Z"},
        {"id":"22222222-2222-4222-8222-222222222222","path":"inputs/private-two.json","bytes":7,"name":"two.json","addedAt":"2026-11-01T14:00:00.000Z"}
    ]);
    fs::write(&manifest_path,serde_json::to_vec(&original).unwrap()).unwrap();
    let review = WorkLibraryTransfer::prepare(profile.clone()).unwrap();
    assert_eq!(review.omitted_inputs, 2);
    assert_eq!(review.items, 1);
    assert_eq!(review.revisions, 2);
    assert!(review.files > 0 && review.bytes > 0);
    let parent = fixture.root.join("work-export-output");
    fs::create_dir(&parent).unwrap();
    let folder = WorkExportFolder::for_fixture(&parent).unwrap();

    let calls = Cell::new(0);
    assert!(WorkLibraryTransfer::export(profile.clone(), &review, &folder, &WorkLibraryPublication::new(), || {
        calls.set(calls.get() + 1);
        false
    }).is_err());
    assert!(calls.get() > 0);
    for entry in fs::read_dir(&parent).unwrap() {
        assert!(!entry.unwrap().path().join("migration-fixture.json").exists());
    }

    let name = WorkLibraryTransfer::export(profile.clone(), &review, &folder, &WorkLibraryPublication::new(), || true).unwrap();
    let wrapper = parent.join(&name);
    let id = name.strip_prefix("MuseBench-Work-").unwrap();
    let exported = fs::read(wrapper.join("stages").join(id).join("data/work/manifest.json")).unwrap();
    let sanitized: serde_json::Value = serde_json::from_slice(&exported).unwrap();
    assert_eq!(sanitized["items"][0]["item"]["sources"],serde_json::json!([]));
    assert!(!String::from_utf8_lossy(&exported).contains("private-one"));
    assert!(!String::from_utf8_lossy(&exported).contains("private-two"));
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&fs::read(&manifest_path).unwrap()).unwrap(),original);
    let source = crate::storage::review_local_migration_source(&wrapper).unwrap();
    let work: Vec<_> = source.choices().iter().filter(|c| c.id.starts_with("work:")).collect();
    assert_eq!(work.len(), 1);
    let id=work[0].id.clone();
    let destination=fixture.root.join("work-reimport");
    drop(fixture.create("work-reimport").unwrap());
    let plan=crate::storage::prepare_local_migration_from_review(source,&destination).unwrap();
    let receipt=plan.commit(&[id]).unwrap();
    assert_eq!(receipt.profile_path,destination);
    {
        let restored=crate::ordinary_profile::open_existing_migration_profile(&destination).unwrap();
        let reread=WorkLibraryTransfer::prepare(restored.profile.clone()).unwrap();
        assert_eq!((reread.items,reread.revisions),(1,2));
        assert_eq!(reread.omitted_inputs,0);
    }
    crate::storage::prepare_local_rollback(&destination).unwrap().commit().unwrap();
    for entry in ["source-data","projects","new-projects","cli-profile"] {
        assert_eq!(fs::read_dir(destination.join(entry)).unwrap().count(),0);
    }

    // A source change after review must invalidate publication, even when it
    // leaves valid JSON. No installed profile or external project is touched.
    let manifest = profile_path.join("source-data/work/manifest.json");
    let mut bytes = fs::read(&manifest).unwrap();
    bytes.push(b' ');
    fs::write(&manifest, bytes).unwrap();
    assert!(WorkLibraryTransfer::export(profile.clone(), &review, &folder, &WorkLibraryPublication::new(), || true).is_err());
}

// Separate v2 transfer proves bytes from an owned workspace survive migration.
#[::core::prelude::v1::test]
fn portable_work_library_with_owned_inputs_roundtrips_and_rolls_back() {
    use crate::ordinary_profile::{WorkLibraryPublication, WorkLibraryTransfer};
    use crate::windows_services::WorkExportFolder;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-portable-project").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let profile_path = fixture.root.join("cold-portable-project");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-portable-project.mjs");
    let seed = std::process::Command::new("node").arg(script).arg(&profile_path)
        .arg("seed").output().unwrap();
    assert!(seed.status.success(), "{}", String::from_utf8_lossy(&seed.stderr));
    let manifest_path = profile_path.join("source-data/work/manifest.json");
    let mut manifest: serde_json::Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let source_id = manifest["items"][0]["item"]["id"].as_str().unwrap().to_owned();
    // Input transfer currently supports legacy Work items, not v2 documents.
    let item = manifest["items"][0]["item"].as_object_mut().unwrap();
    item.remove("documentVersion");
    item.remove("documentRevision");
    let artifacts = profile_path.join("source-data/work/artifacts");
    fs::create_dir_all(&artifacts).unwrap();
    fs::write(artifacts.join(format!("{source_id}.json")), serde_json::to_vec(&serde_json::json!({
        "version":1,"kind":"document","title":"Portable input fixture",
        "sections":[{"heading":"Fixture","body":"Synthetic owned input"}]
    })).unwrap()).unwrap();
    let input = b"fixture,amount\nalpha,42\n";
    let input_dir = profile_path.join("new-projects/musebench-native-workspaces")
        .join(format!("work-{source_id}")).join("inputs");
    fs::create_dir_all(&input_dir).unwrap();
    fs::write(input_dir.join("11111111-1111-4111-8111-111111111111-sample.csv"), input).unwrap();
    manifest["items"][0]["item"]["sources"] = serde_json::json!([{
        "id":"11111111-1111-4111-8111-111111111111", "path":"inputs/11111111-1111-4111-8111-111111111111-sample.csv",
        "bytes":input.len(), "name":"sample.csv", "addedAt":"2026-11-01T14:00:00.000Z"
    }]);
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let review = WorkLibraryTransfer::prepare_with_inputs(profile.clone()).unwrap();
    assert_eq!(review.included_inputs, 1);
    assert_eq!(review.omitted_inputs, 0);
    let parent = fixture.root.join("work-v2-export");
    fs::create_dir(&parent).unwrap();
    let folder = WorkExportFolder::for_fixture(&parent).unwrap();
    // Same-length changes must invalidate the approved bytes, not merely the descriptor.
    let input_path = input_dir.join("11111111-1111-4111-8111-111111111111-sample.csv");
    let mut changed = input.to_vec();
    changed[0] ^= 1;
    fs::write(&input_path, &changed).unwrap();
    assert!(WorkLibraryTransfer::export(profile.clone(), &review, &folder, &WorkLibraryPublication::new(), || true).is_err());
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    fs::write(&input_path, input).unwrap();
    let review = WorkLibraryTransfer::prepare_with_inputs(profile.clone()).unwrap();
    assert_eq!(review.included_inputs, 1);
    let name = WorkLibraryTransfer::export(profile.clone(), &review, &folder, &WorkLibraryPublication::new(), || true).unwrap();
    let source = crate::storage::review_local_migration_source(&parent.join(name)).unwrap();
    let ids: Vec<_> = source.choices().iter().filter(|c| c.id.starts_with("work:"))
        .map(|c| c.id.clone()).collect();
    assert_eq!(ids.len(), 1);
    let destination = fixture.root.join("work-v2-reimport");
    drop(fixture.create("work-v2-reimport").unwrap());
    let receipt = crate::storage::prepare_local_migration_from_review(source, &destination).unwrap()
        .commit(&ids).unwrap();
    assert_eq!(receipt.profile_path, destination);
    {
        let restored = crate::ordinary_profile::open_existing_migration_profile(&destination).unwrap();
        let reread = WorkLibraryTransfer::prepare_with_inputs(restored.profile.clone()).unwrap();
        assert_eq!(reread.included_inputs, 1);
        let restored_manifest: serde_json::Value = serde_json::from_slice(
            &fs::read(destination.join("source-data/work/manifest.json")).unwrap()).unwrap();
        let item = &restored_manifest["items"][0]["item"];
        let restored_id = item["id"].as_str().unwrap();
        assert_ne!(restored_id, source_id);
        assert_eq!(item["sources"][0]["path"], "inputs/11111111-1111-4111-8111-111111111111-sample.csv");
        let restored_input = destination.join("new-projects/musebench-native-workspaces")
            .join(format!("work-{restored_id}")).join("inputs/11111111-1111-4111-8111-111111111111-sample.csv");
        assert_eq!(fs::read(restored_input).unwrap(), input);
    }
    crate::storage::prepare_local_rollback(&destination).unwrap().commit().unwrap();
    for entry in ["source-data", "projects", "new-projects", "cli-profile"] {
        assert_eq!(fs::read_dir(destination.join(entry)).unwrap().count(), 0);
    }
    assert_eq!(fs::read(input_dir.join("11111111-1111-4111-8111-111111111111-sample.csv")).unwrap(), input);
    drop(roots);
}

// Managed document sources use the same reviewed owner and byte checks.
#[::core::prelude::v1::test]
fn portable_managed_image_inputs_require_opt_in_and_roundtrip_exact_bytes() {
    use crate::ordinary_profile::{WorkLibraryPublication, WorkLibraryTransfer};
    use crate::windows_services::WorkExportFolder;
    use std::io::Cursor;
    let fixture=Fixture::new();
    let profile=Arc::new(fixture.create("cold-portable-project").unwrap());
    let _roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let root=fixture.root.join("cold-portable-project");
    let script=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/native-work-portable-project.mjs");
    let seed=std::process::Command::new("node").arg(script).arg(&root).arg("seed").output().unwrap();
    assert!(seed.status.success(), "{}", String::from_utf8_lossy(&seed.stderr));
    let manifest_path=root.join("source-data/work/manifest.json");
    let mut manifest:serde_json::Value=serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let id=manifest["items"][0]["item"]["id"].as_str().unwrap().to_owned();
    let inputs=root.join("new-projects/musebench-native-workspaces").join(format!("work-{id}")).join("inputs");
    fs::create_dir_all(&inputs).unwrap();
    let mut expected=Vec::new();
    for (sid,ext,format) in [("11111111-1111-4111-8111-111111111111","png",image::ImageFormat::Png),
        ("22222222-2222-4222-8222-222222222222","jpeg",image::ImageFormat::Jpeg)] {
        let mut output=Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(2,2).write_to(&mut output,format).unwrap();
        let bytes=output.into_inner();let name=format!("{sid}-sample.{ext}");
        fs::write(inputs.join(&name),&bytes).unwrap();
        expected.push((sid,name,bytes));
    }
    manifest["items"][0]["item"]["sources"]=serde_json::Value::Array(expected.iter().map(|(sid,name,bytes)|
        serde_json::json!({"id":sid,"name":name,"path":format!("inputs/{name}"),"bytes":bytes.len(),"addedAt":"2026-11-01T14:00:00.000Z"})).collect());
    fs::write(&manifest_path,serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert_eq!(WorkLibraryTransfer::prepare(profile.clone()).unwrap().omitted_inputs,2);
    assert!(WorkLibraryTransfer::prepare_with_inputs(profile.clone()).is_err());
    let review=WorkLibraryTransfer::prepare_with_image_inputs(profile.clone()).unwrap();
    assert_eq!((review.included_inputs,review.omitted_inputs),(2,0));
    let parent=fixture.root.join("work-image-export");fs::create_dir(&parent).unwrap();
    let folder=WorkExportFolder::for_fixture(&parent).unwrap();
    let changed_path=inputs.join(&expected[0].1);
    let mut changed=expected[0].2.clone();let last=changed.len()-1;changed[last]^=1;
    fs::write(&changed_path,&changed).unwrap();
    assert!(WorkLibraryTransfer::export(profile.clone(),&review,&folder,&WorkLibraryPublication::new(),||true).is_err());
    assert_eq!(fs::read_dir(&parent).unwrap().count(),0);
    fs::write(&changed_path,&expected[0].2).unwrap();
    let review=WorkLibraryTransfer::prepare_with_image_inputs(profile.clone()).unwrap();
    let name=WorkLibraryTransfer::export(profile.clone(),&review,&folder,&WorkLibraryPublication::new(),||true).unwrap();
    let wrapper=parent.join(name);
    crate::storage::test_work_input_cache(&wrapper).unwrap();
    let source=crate::storage::review_local_migration_source(&wrapper).unwrap();
    let choices:Vec<_>=source.choices().iter().filter(|c|c.id.starts_with("work:")).map(|c|c.id.clone()).collect();
    assert_eq!(choices.len(),1);
    let destination=fixture.root.join("work-image-reimport");drop(fixture.create("work-image-reimport").unwrap());
    crate::storage::prepare_local_migration_from_review(source,&destination).unwrap().commit(&choices).unwrap();
    let restored:serde_json::Value=serde_json::from_slice(&fs::read(destination.join("source-data/work/manifest.json")).unwrap()).unwrap();
    let restored_id=restored["items"][0]["item"]["id"].as_str().unwrap();
    assert_ne!(restored_id,id);
    for (_,name,bytes) in expected {
        assert_eq!(fs::read(destination.join("new-projects/musebench-native-workspaces").join(format!("work-{restored_id}")).join("inputs").join(name)).unwrap(),bytes);
    }
    crate::storage::prepare_local_rollback(&destination).unwrap().commit().unwrap();
    for root in ["source-data","projects","new-projects","cli-profile"] {
        assert_eq!(fs::read_dir(destination.join(root)).unwrap().count(),0);
    }
}

#[::core::prelude::v1::test]
fn portable_managed_document_owned_inputs_roundtrip_and_reject_changes() {
    use crate::ordinary_profile::{WorkLibraryPublication, WorkLibraryTransfer};
    use crate::windows_services::WorkExportFolder;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-portable-project").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let profile_path = fixture.root.join("cold-portable-project");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-portable-project.mjs");
    let seed = std::process::Command::new("node").arg(script).arg(&profile_path)
        .arg("seed").output().unwrap();
    assert!(seed.status.success(), "{}", String::from_utf8_lossy(&seed.stderr));
    let manifest_path = profile_path.join("source-data/work/manifest.json");
    let mut manifest: serde_json::Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let source_id = manifest["items"][0]["item"]["id"].as_str().unwrap().to_owned();
    let input = "fixture,amount\r\ncafé,42\r\n".as_bytes();
    let input_dir = profile_path.join("new-projects/musebench-native-workspaces")
        .join(format!("work-{source_id}")).join("inputs");
    fs::create_dir_all(&input_dir).unwrap();
    fs::write(input_dir.join("11111111-1111-4111-8111-111111111111-sample.csv"), input).unwrap();
    manifest["items"][0]["item"]["sources"] = serde_json::json!([{
        "id":"11111111-1111-4111-8111-111111111111", "path":"inputs/11111111-1111-4111-8111-111111111111-sample.csv",
        "bytes":input.len(), "name":"sample.csv", "addedAt":"2026-11-01T14:00:00.000Z"
    }]);
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    // The ordinary review discloses omission and its published manifest contains
    // neither the descriptor nor an input payload.
    let standard = WorkLibraryTransfer::prepare(profile.clone()).unwrap();
    assert_eq!((standard.included_inputs, standard.omitted_inputs), (0, 1));
    let standard_parent = fixture.root.join("work-standard-export");
    fs::create_dir(&standard_parent).unwrap();
    let standard_folder = WorkExportFolder::for_fixture(&standard_parent).unwrap();
    let standard_name = WorkLibraryTransfer::export(profile.clone(), &standard, &standard_folder,
        &WorkLibraryPublication::new(), || true).unwrap();
    let stage_id = standard_name.strip_prefix("MuseBench-Work-").unwrap();
    let stage = standard_parent.join(&standard_name).join("stages").join(stage_id);
    let portable: serde_json::Value = serde_json::from_slice(&fs::read(stage.join("data/work/manifest.json")).unwrap()).unwrap();
    assert_eq!(portable["items"][0]["item"]["sources"], serde_json::json!([]));
    assert!(!stage.join("data/work-inputs").exists());

    let review = WorkLibraryTransfer::prepare_with_inputs(profile.clone()).unwrap();
    assert_eq!(review.included_inputs, 1);
    assert_eq!(review.omitted_inputs, 0);
    let parent = fixture.root.join("work-v2-export");
    fs::create_dir(&parent).unwrap();
    let folder = WorkExportFolder::for_fixture(&parent).unwrap();
    // Same-length changes must invalidate the approved bytes, not merely the descriptor.
    let input_path = input_dir.join("11111111-1111-4111-8111-111111111111-sample.csv");
    let mut changed = input.to_vec();
    changed[0] ^= 1;
    fs::write(&input_path, &changed).unwrap();
    assert!(WorkLibraryTransfer::export(profile.clone(), &review, &folder, &WorkLibraryPublication::new(), || true).is_err());
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    fs::write(&input_path, input).unwrap();
    let review = WorkLibraryTransfer::prepare_with_inputs(profile.clone()).unwrap();
    assert_eq!(review.included_inputs, 1);
    let name = WorkLibraryTransfer::export(profile.clone(), &review, &folder, &WorkLibraryPublication::new(), || true).unwrap();
    let source = crate::storage::review_local_migration_source(&parent.join(name)).unwrap();
    let ids: Vec<_> = source.choices().iter().filter(|c| c.id.starts_with("work:"))
        .map(|c| c.id.clone()).collect();
    assert_eq!(ids.len(), 1);
    let destination = fixture.root.join("work-v2-reimport");
    drop(fixture.create("work-v2-reimport").unwrap());
    let receipt = crate::storage::prepare_local_migration_from_review(source, &destination).unwrap()
        .commit(&ids).unwrap();
    assert_eq!(receipt.profile_path, destination);
    {
        let restored = crate::ordinary_profile::open_existing_migration_profile(&destination).unwrap();
        let reread = WorkLibraryTransfer::prepare_with_inputs(restored.profile.clone()).unwrap();
        assert_eq!(reread.included_inputs, 1);
        let restored_manifest: serde_json::Value = serde_json::from_slice(
            &fs::read(destination.join("source-data/work/manifest.json")).unwrap()).unwrap();
        let item = &restored_manifest["items"][0]["item"];
        assert_eq!(item["documentVersion"], 2);
        let restored_id = item["id"].as_str().unwrap();
        assert_ne!(restored_id, source_id);
        // Revisions and managed image bytes survive, with only the item and
        // asset identities remapped. Compare the full normalized documents.
        fn snapshots(profile: &std::path::Path, id: &str) -> Vec<serde_json::Value> {
            use sha2::{Digest, Sha256};
            let dir = profile.join("source-data/work/documents")
                .join(format!("{:x}", Sha256::digest(id.as_bytes())));
            let pointer: serde_json::Value = serde_json::from_slice(&fs::read(dir.join("revisions.json")).unwrap()).unwrap();
            pointer["history"].as_array().unwrap().iter().map(|entry| {
                serde_json::from_slice(&fs::read(dir.join("snapshots").join(entry["file"].as_str().unwrap())).unwrap()).unwrap()
            }).collect()
        }
        let before = snapshots(&profile_path, &source_id);
        let after = snapshots(&destination, restored_id);
        assert_eq!((before.len(), after.len()), (2, 2));
        for (original, imported) in before.iter().zip(&after) {
            let mut normalized = original.clone();
            normalized["id"] = imported["id"].clone();
            let source_assets = original["assets"].as_array().unwrap();
            let target_assets = imported["assets"].as_array().unwrap();
            assert_eq!(source_assets.len(), target_assets.len());
            for (index, asset) in source_assets.iter().enumerate() {
                let target = &target_assets[index];
                assert_eq!(asset["hash"], target["hash"]);
                let source_path = profile_path.join("source-data/work/studio/assets").join(&source_id)
                    .join("assets").join(asset["storageRef"].as_str().unwrap());
                let target_path = destination.join("source-data/work/studio/assets").join(restored_id)
                    .join("assets").join(target["storageRef"].as_str().unwrap());
                assert_eq!(fs::read(source_path).unwrap(), fs::read(target_path).unwrap());
                let old_id = asset["id"].as_str().unwrap();
                let new_id = target["id"].as_str().unwrap();
                assert_ne!(old_id, new_id);
                normalized["assets"][index]["id"] = serde_json::json!(new_id);
                for block in normalized["data"]["blocks"].as_array_mut().unwrap() {
                    if block["assetId"] == old_id { block["assetId"] = serde_json::json!(new_id); }
                }
            }
            assert_eq!(&normalized, imported);
        }
        assert_eq!(item["sources"][0]["path"], "inputs/11111111-1111-4111-8111-111111111111-sample.csv");
        let restored_input = destination.join("new-projects/musebench-native-workspaces")
            .join(format!("work-{restored_id}")).join("inputs/11111111-1111-4111-8111-111111111111-sample.csv");
        assert_eq!(fs::read(restored_input).unwrap(), input);
    }
    crate::storage::prepare_local_rollback(&destination).unwrap().commit().unwrap();
    for entry in ["source-data", "projects", "new-projects", "cli-profile"] {
        assert_eq!(fs::read_dir(destination.join(entry)).unwrap().count(), 0);
    }
    assert_eq!(fs::read(input_dir.join("11111111-1111-4111-8111-111111111111-sample.csv")).unwrap(), input);
    drop(roots);
}


#[::core::prelude::v1::test]
fn portable_managed_webp_input_v4_cold_roundtrip() {
    use crate::ordinary_profile::{WorkLibraryPublication, WorkLibraryTransfer};
    use crate::windows_services::WorkExportFolder;
    use std::io::Cursor;

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-portable-project").unwrap());
    let _roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let root = fixture.root.join("cold-portable-project");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-portable-project.mjs");
    let seed = std::process::Command::new("node").arg(script).arg(&root).arg("seed").output().unwrap();
    assert!(seed.status.success(), "{}", String::from_utf8_lossy(&seed.stderr));
    let manifest_path = root.join("source-data/work/manifest.json");
    let mut manifest: serde_json::Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let id = manifest["items"][0]["item"]["id"].as_str().unwrap().to_owned();
    let inputs = root.join("new-projects/musebench-native-workspaces").join(format!("work-{id}")).join("inputs");
    fs::create_dir_all(&inputs).unwrap();
    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2).write_to(&mut output, image::ImageFormat::WebP).unwrap();
    let bytes = output.into_inner();
    let name = "11111111-1111-4111-8111-111111111111-synthetic.webp";
    fs::write(inputs.join(name), &bytes).unwrap();
    manifest["items"][0]["item"]["sources"] = serde_json::json!([{
        "id":"11111111-1111-4111-8111-111111111111", "name":name,
        "path":format!("inputs/{name}"), "bytes":bytes.len(), "addedAt":"2026-11-01T14:00:00.000Z"
    }]);
    fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    assert!(WorkLibraryTransfer::prepare_with_image_inputs(profile.clone()).is_err());
    let review = WorkLibraryTransfer::prepare_with_webp_inputs(profile.clone()).unwrap();
    assert_eq!((review.included_inputs, review.omitted_inputs), (1, 0));
    let parent = fixture.root.join("work-webp-export");
    fs::create_dir(&parent).unwrap();
    let folder = WorkExportFolder::for_fixture(&parent).unwrap();
    let mut changed = bytes.clone();
    let last = changed.len() - 1;
    changed[last] ^= 1;
    fs::write(inputs.join(name), &changed).unwrap();
    assert!(WorkLibraryTransfer::export(profile.clone(), &review, &folder, &WorkLibraryPublication::new(), || true).is_err());
    assert_eq!(fs::read_dir(&parent).unwrap().count(), 0);
    fs::write(inputs.join(name), &bytes).unwrap();
    let review = WorkLibraryTransfer::prepare_with_webp_inputs(profile.clone()).unwrap();
    let published = WorkLibraryTransfer::export(profile, &review, &folder, &WorkLibraryPublication::new(), || true).unwrap();
    let source = crate::storage::review_local_migration_source(&parent.join(published)).unwrap();
    let choices: Vec<_> = source.choices().iter().filter(|c| c.id.starts_with("work:")).map(|c| c.id.clone()).collect();
    assert_eq!(choices.len(), 1);
    let destination = fixture.root.join("work-webp-reimport");
    drop(fixture.create("work-webp-reimport").unwrap());
    crate::storage::prepare_local_migration_from_review(source, &destination).unwrap().commit(&choices).unwrap();
    let restored = crate::ordinary_profile::open_existing_migration_profile(&destination).unwrap();
    let reread = WorkLibraryTransfer::prepare_with_webp_inputs(restored.profile.clone()).unwrap();
    assert_eq!((reread.included_inputs, reread.omitted_inputs), (1, 0));
    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(destination.join("source-data/work/manifest.json")).unwrap()).unwrap();
    let item = &manifest["items"][0]["item"];
    let restored_id = item["id"].as_str().unwrap();
    assert_ne!(restored_id, id);
    assert_eq!(item["sources"][0]["path"], format!("inputs/{name}"));
    let restored_input = destination.join("new-projects/musebench-native-workspaces")
        .join(format!("work-{restored_id}")).join("inputs").join(name);
    assert_eq!(fs::read(restored_input).unwrap(), bytes);
    // The export review deliberately pins the opened profile through publication.
    // Rollback must reacquire exclusive ownership after those handles are gone.
    drop(reread);
    drop(restored);
    crate::storage::prepare_local_rollback(&destination).unwrap().commit().unwrap();
    for root in ["source-data", "projects", "new-projects", "cli-profile"] {
        assert_eq!(fs::read_dir(destination.join(root)).unwrap().count(), 0);
    }
}
