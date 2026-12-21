#[test]
fn historical_work_inventory_is_exact_and_package_mapping_is_bounded() {
    let source = "11111111-1111-1111-1111-111111111111";
    let item = "22222222-2222-2222-2222-222222222222";
    let project = "33333333-3333-3333-3333-333333333333";
    let task = "44444444-4444-4444-4444-444444444444";
    let source_asset = "55555555-5555-5555-5555-555555555555";
    let asset = "66666666-6666-6666-6666-666666666666";
    let source_asset_2 = "77777777-7777-7777-7777-777777777777";
    let asset_2 = "88888888-8888-8888-8888-888888888888";
    let old = "a".repeat(64);
    let head_source = "b".repeat(64);
    let old_out = "c".repeat(64);
    let head_out = "d".repeat(64);
    let img = "e".repeat(64);
    let video = "f".repeat(64);
    let record = json!({
        "source":{"itemId":source,"type":"creative","kind":"document","team":"finance","revision":2,"documentSha256":"1".repeat(64),
            "package":{"sha256":"2".repeat(64),"itemId":"external-item","snapshotItemId":source,
                "versions":[{"revision":10,"snapshotRevision":1,"documentSha256":"3".repeat(64)},
                            {"revision":20,"snapshotRevision":2,"documentSha256":"4".repeat(64)}],
                "assets":[{"assetId":"external-asset","snapshotAssetId":source_asset,"sha256":img},
                          {"assetId":"external-asset","snapshotAssetId":source_asset_2,"sha256":video}]}},
        "output":{"sourceItemId":source,"itemId":item,"projectId":project,"taskId":task,"revision":2,"documentSha256":head_out,
            "history":[{"revision":1,"sourceSha256":old,"documentSha256":old_out,"current":true,"previous":true},
                       {"revision":2,"sourceSha256":head_source,"documentSha256":head_out,"current":true,"previous":false}],
            "assets":[{"sourceAssetId":source_asset,"assetId":asset,"sha256":img,"bytes":8,"extension":"png","thumbnail":true},
                      {"sourceAssetId":source_asset_2,"assetId":asset_2,"sha256":video,"bytes":12,"extension":"mp4","thumbnail":false}]},
        "sourceSha256":head_source
    });
    let item_dir = format!("work/documents/{}", digest(item.as_bytes()));
    let asset_dir = format!("work/studio/assets/{item}/assets");
    let ws = format!("musebench-native-workspaces/work-{item}");
    let package = format!(r#"{{"name":"musebench-work-{item}","private":true,"scripts":{{}}}}"#);
    let package_hash = digest(package.as_bytes());
    let mut plan = base_receipt("prepared", vec![], vec![], vec![], vec![]);
    let mut put = |root: &str, path: String, sha: String, bytes: u64| {
        plan.files.push(LocalMigrationFileReceipt {
            root: root.into(),
            destination: path,
            sha256: sha,
            bytes,
            identity: None,
        })
    };
    put(
        "data",
        "work/controller/musebench.sqlite".into(),
        "0".repeat(64),
        1,
    );
    put("data", "work/manifest.json".into(), "0".repeat(64), 1);
    put(
        "new-projects",
        format!("{ws}/package.json"),
        package_hash.clone(),
        package.len() as u64,
    );
    put(
        "data",
        format!("work/controller/source-objects/{package_hash}"),
        package_hash,
        package.len() as u64,
    );
    put(
        "data",
        format!("{item_dir}/revisions.json"),
        "0".repeat(64),
        1,
    );
    put(
        "data",
        format!("{item_dir}/revisions.previous.json"),
        "0".repeat(64),
        1,
    );
    put(
        "data",
        format!("{item_dir}/work-document.json"),
        head_out.clone(),
        1,
    );
    put(
        "data",
        format!("{item_dir}/snapshots/r1-{old_out}.json"),
        old_out.clone(),
        1,
    );
    put(
        "data",
        format!("{item_dir}/snapshots/r2-{head_out}.json"),
        head_out.clone(),
        1,
    );
    put(
        "data",
        format!("{asset_dir}/catalog.json"),
        "0".repeat(64),
        1,
    );
    put(
        "data",
        format!("{asset_dir}/originals/{img}.png"),
        img.clone(),
        8,
    );
    put(
        "data",
        format!("{asset_dir}/thumbnails/{img}.png"),
        "0".repeat(64),
        1,
    );
    put(
        "data",
        format!("{asset_dir}/originals/{video}.mp4"),
        video.clone(),
        12,
    );
    let mut parents = BTreeSet::new();
    for file in &plan.files {
        let mut leaf = file.destination.as_str();
        while let Some((parent, _)) = leaf.rsplit_once('/') {
            parents.insert((file.root.clone(), parent.to_owned()));
            leaf = parent;
        }
    }
    plan.planned_directories = parents.into_iter().collect();
    let ids = vec![json!(source)];
    let items = json!([record]);
    assert!(verify_work_items(&ids, &items, true).is_ok());
    assert!(verify_work_items(&ids, &items, false).is_err());
    assert!(verify_native_work_inventory(&plan, &items).is_ok());
    let mut native_history=items.clone();
    native_history[0]["source"].as_object_mut().unwrap().remove("package");
    native_history[0]["output"]["assets"][1]["sourceAssetId"]=json!(source_asset);
    native_history[0]["output"]["assets"][1]["assetId"]=json!(asset);
    assert!(verify_work_items(&ids, &native_history, true).is_ok());
    let old_single = json!([{
        "source":{"itemId":source,"type":"creative","kind":"document","team":"finance","revision":3,"documentSha256":"1".repeat(64)},
        "output":{"sourceItemId":source,"itemId":item,"projectId":project,"taskId":task,"documentSha256":"2".repeat(64),"revision":0,"assets":[]},
        "sourceSha256":"3".repeat(64)
    }]);
    assert!(verify_work_items(&ids, &old_single, true).is_ok());
    assert!(verify_work_items(&ids, &old_single, false).is_ok());

    let mut bad = items.clone();
    bad[0]["source"]["package"]["snapshotItemId"] = json!(item);
    assert!(verify_work_items(&ids, &bad, true).is_err());
    bad = items.clone();
    bad[0]["source"]["package"]["assets"][1]["sha256"] = json!(img);
    assert!(verify_work_items(&ids, &bad, true).is_err());
    bad = items.clone();
    bad[0]["source"]["package"]["assets"][1]["snapshotAssetId"] = json!(source_asset);
    assert!(verify_work_items(&ids, &bad, true).is_err());
    bad = items.clone();
    bad[0]["output"]["history"][1]["current"] = json!(false);
    assert!(verify_work_items(&ids, &bad, true).is_err());
    let mut missing = plan.clone();
    missing
        .files
        .retain(|f| !f.destination.ends_with("revisions.previous.json"));
    assert!(verify_native_work_inventory(&missing, &items).is_err());
    let mut wrong = plan.clone();
    wrong
        .files
        .iter_mut()
        .find(|f| f.destination.ends_with(".mp4"))
        .unwrap()
        .bytes = 13;
    assert!(verify_native_work_inventory(&wrong, &items).is_err());
    let mut extra = plan.clone();
    extra.files.push(extra.files[0].clone());
    assert!(verify_native_work_inventory(&extra, &items).is_err());
}
