//! Disposable actor/storage coverage for the bundled Inter transaction.
use super::super::tests::{fixture_directory, open_test_profile};
use super::*;
use std::{fs, path::Path, time::Duration};

#[::core::prelude::v1::test]
fn native_sites_inter_atomic_review_collision_history_and_reopen() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let directory = fixture_directory(&repo);
    let profile = open_test_profile(&directory, "--new-native-data-dir");
    let mut actor = LocalSitesActor::new(profile);
    let wait = |ticket: SitesTicket| ticket.0.recv_timeout(Duration::from_secs(45)).unwrap();
    let request = |actor: &LocalSitesActor, value: Value| wait(actor.request(value).unwrap());
    let list = request(&actor, json!({"operation":"list"})).unwrap();
    let created=request(&actor,json!({"operation":"create","revision":list["revision"],"title":"Inter fixture","template":"blank"})).unwrap();
    let id = created["item"]["id"].as_str().unwrap().to_owned();
    let old = created["item"]["draftHash"].as_str().unwrap().to_owned();
    let revision = created["revision"].as_str().unwrap().to_owned();
    let original = created["text"].as_str().unwrap().to_owned();
    let operation = json!({"operation":"changeSource","action":"inter","id":id,
        "revision":revision,"draftHash":old,"file":"index.html","destination":"fonts/inter/inter.css"});
    let library = directory.join("source-data/sites/library.json");
    let before = fs::read(&library).unwrap();
    let mut stale = operation.clone();
    stale["revision"] = json!("stale");
    assert!(request(&actor, stale).is_err());
    assert_eq!(fs::read(&library).unwrap(), before);
    let saved = request(&actor, operation.clone()).unwrap();
    assert!(request(&actor, operation).is_err());
    let current = saved["item"]["draftHash"].as_str().unwrap().to_owned();
    let revision = saved["revision"].as_str().unwrap().to_owned();
    assert_ne!(current, old);
    let page = request(
        &actor,
        json!({"operation":"files","id":id,"revision":revision,"draftHash":current,"offset":0}),
    )
    .unwrap();
    for name in [
        "fonts/inter/inter-latin-wght-normal.woff2",
        "fonts/inter/inter-latin-wght-italic.woff2",
        "fonts/inter/LICENSE.txt",
        "fonts/inter/inter.css",
    ] {
        assert!(
            page[if name.ends_with(".woff2") {
                "assets"
            } else {
                "files"
            }]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["path"] == name),
            "{name}"
        );
    }
    let css = request(
        &actor,
        json!({"operation":"openFile","id":id,"revision":revision,"draftHash":current,
        "file":"fonts/inter/inter.css","pageId":page["pageId"]}),
    )
    .unwrap();
    assert!(css["text"].as_str().unwrap().contains("@font-face"));
    let after = fs::read(&library).unwrap();
    let collision = json!({"operation":"changeSource","action":"inter","id":id,"revision":revision,
        "draftHash":current,"file":"fonts/inter/inter.css","destination":"fonts/inter/inter.css"});
    assert!(matches!(
        request(&actor, collision),
        Err(HostError::Conflict)
    ));
    assert_eq!(fs::read(&library).unwrap(), after);
    actor.release();
    drop(actor);

    let profile = open_test_profile(&directory, "--existing-native-data-dir");
    let mut reopened = LocalSitesActor::new(profile.clone());
    let list = request(&reopened, json!({"operation":"list"})).unwrap();
    let selected = request(
        &reopened,
        json!({"operation":"open","id":id,"revision":list["revision"],"draftHash":current}),
    )
    .unwrap();
    assert_eq!(selected["text"], original);
    let versions = request(
        &reopened,
        json!({"operation":"versions","id":id,"revision":list["revision"],"draftHash":current}),
    )
    .unwrap();
    let version = versions["versions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["hash"] == old)
        .unwrap();
    let prior = request(
        &reopened,
        json!({"operation":"versionRead","id":id,"revision":list["revision"],"draftHash":current,
        "versionId":version["id"],"versionHash":old,"file":"index.html"}),
    )
    .unwrap();
    assert_eq!(prior["text"], original);
    reopened.release();
    drop(reopened);
    let storage = OrdinaryLocalSites::open(profile).unwrap();
    let bundle = storage.sites_bundle(&id, &current).unwrap().unwrap();
    let mut found = std::collections::BTreeMap::new();
    sites_bundle::scan_editor(&bundle, &current, None, |path, bytes, _| {
        if path.starts_with("fonts/inter/") {
            found.insert(path.to_owned(), bytes.to_vec());
        }
        Some(())
    })
    .unwrap();
    assert_eq!(found.len(), 4);
    for name in [
        "fonts/inter/inter-latin-wght-normal.woff2",
        "fonts/inter/inter-latin-wght-italic.woff2",
    ] {
        assert!(found[name].starts_with(b"wOF2"), "{name}");
    }
    for (name, expected) in [
        (
            "inter-latin-wght-normal.woff2",
            "3100e775e8616cd2611beecfa23a4263d7037586789b43f035236a2e6fbd4c62",
        ),
        (
            "inter-latin-wght-italic.woff2",
            "7291b5970da2237441273c03b424a504b70b18f09791473fab99687dcc314720",
        ),
        (
            "LICENSE.txt",
            "3b0a5fca3d17942cde889069889dedbbbd075e9b599968c82a95f4d944e9b345",
        ),
    ] {
        let bytes = &found[&format!("fonts/inter/{name}")];
        assert_eq!(format!("{:x}", Sha256::digest(bytes)), expected, "{name}");
    }
    assert!(
        std::str::from_utf8(&found["fonts/inter/inter.css"])
            .unwrap()
            .contains("@font-face")
    );
}
