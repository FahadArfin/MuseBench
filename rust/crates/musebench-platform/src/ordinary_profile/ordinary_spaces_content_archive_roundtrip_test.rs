#[test]
fn spaces_content_archive_roundtrip_creates_fresh_owner_and_preserves_revoked_attribution() {
    use crate::ordinary_profile::{OrdinaryLocalSpaces as Spaces, SpacesArchiveReview};
    use serde_json::{json, Value};
    use std::{
        fs::OpenOptions,
        os::windows::fs::OpenOptionsExt,
        time::{Duration, Instant},
    };

    fn deadline() -> Instant { Instant::now() + Duration::from_secs(30) }
    fn call(session: &mut Spaces, request: Value) -> Value {
        session.request(&request, deadline()).unwrap()
    }

    let host_fixture = Fixture::new();
    let guest_fixture = Fixture::new();
    let target_fixture = Fixture::new();
    let host_profile = Arc::new(host_fixture.create("archive-source").unwrap());
    let guest_profile = Arc::new(guest_fixture.create("archive-guest").unwrap());
    let target_profile = Arc::new(target_fixture.create("archive-destination").unwrap());
    let mut host = Spaces::open(host_profile.clone()).unwrap();
    let mut guest = Spaces::open(guest_profile).unwrap();
    let mut target = Spaces::open(target_profile.clone()).unwrap();

    let list = call(&mut host, json!({"operation":"list"}));
    let room = call(&mut host, json!({
        "operation":"create","serial":list["serial"],"name":"Archive room",
        "description":"Detached roundtrip","displayName":"Original owner"
    }));
    let source_room_id = room["snapshot"]["space"]["id"].as_str().unwrap();
    let source_owner_id = room["snapshot"]["self"]["id"].as_str().unwrap();
    let people = call(&mut host, json!({"operation":"reviewPeople","serial":room["serial"]}));
    let invite = call(&mut host, json!({
        "operation":"invite","serial":people["view"]["serial"],"role":"editor"
    }));
    let catalog = call(&mut guest, json!({"operation":"list"}));
    let reviewed = call(&mut guest, json!({
        "operation":"reviewJoin","serial":catalog["serial"],"invitation":invite["invitation"]
    }));
    let joined = call(&mut guest, json!({
        "operation":"join","serial":catalog["serial"],"reviewId":reviewed["join"]["reviewId"],
        "displayName":"Historical editor"
    }));
    let source_guest_id = joined["snapshot"]["self"]["id"].as_str().unwrap();
    let note = call(&mut guest, json!({
        "operation":"savePage","serial":joined["serial"],"pageId":null,"expectedRevision":null,
        "title":"Saved note","body":"Initial version"
    }));
    let page_id = note["page"]["id"].as_str().unwrap();
    let commented = call(&mut guest, json!({
        "operation":"comment","serial":note["serial"],"pageId":page_id,"text":"Historical comment"
    }));
    let source_comment_id = commented["discussion"]["items"][0]["id"].as_str().unwrap();
    call(&mut guest, json!({
        "operation":"resolveComment","serial":commented["serial"],"pageId":page_id,
        "commentId":source_comment_id,"resolved":true
    }));
    let refreshed = call(&mut host, json!({"operation":"refresh","serial":invite["view"]["serial"]}));
    let opened = call(&mut host, json!({
        "operation":"openPage","serial":refreshed["serial"],"pageId":page_id
    }));
    call(&mut host, json!({
        "operation":"savePage","serial":opened["serial"],"pageId":page_id,"expectedRevision":1,
        "title":"Saved note","body":"Current version"
    }));

    // Exercise the real archive writer with an isolated create-new file,
    // then the held, read-only review API used after the bounded picker grant.
    let (digest, summary, bytes) = host.archive_owned_content(deadline()).unwrap();
    let archive_path = host_fixture.root.join("detached-content.json");
    let mut output = OpenOptions::new().read(true).write(true).create_new(true)
        .open(&archive_path).unwrap();
    assert_eq!(host.write_owned_content_archive(&digest, &summary, bytes.len(), &mut output, || true, deadline()).unwrap(), bytes.len());
    drop(output);
    let source_room: Value = serde_json::from_slice::<Value>(&bytes).unwrap()["rooms"][0].clone();
    let file = OpenOptions::new().read(true).share_mode(1).open(&archive_path).unwrap();
    let review = SpacesArchiveReview::open(file, deadline()).unwrap();
    assert_eq!(review.digest(), digest);
    assert_eq!(review.bytes(), bytes.len());
    assert_eq!(review.rooms(), vec![(source_room_id.to_owned(), "Archive room".to_owned())]);
    assert!(review.room_summary(source_room_id).unwrap().contains("2 retained revisions"));

    let target_list = call(&mut target, json!({"operation":"list"}));
    assert_eq!(target_list["spaces"], json!([]));
    let imported = target.apply_content_archive(
        review, source_room_id, "Fresh owner", target_list["serial"].as_u64().unwrap(), || true, deadline()
    ).unwrap();
    let target_room_id = imported["snapshot"]["space"]["id"].as_str().unwrap();
    let target_owner_id = imported["snapshot"]["self"]["id"].as_str().unwrap();
    assert_ne!(target_room_id, source_room_id);
    assert_ne!(target_owner_id, source_owner_id);
    assert_ne!(target_owner_id, source_guest_id);
    assert_eq!(imported["snapshot"]["self"]["role"], "owner");
    assert_eq!(imported["snapshot"]["self"]["name"], "Fresh owner");
    let target_page = imported["snapshot"]["pages"][0]["id"].as_str().unwrap();
    assert_ne!(target_page, page_id);
    let view = call(&mut target, json!({
        "operation":"openPage","serial":imported["serial"],"pageId":target_page
    }));
    assert_eq!(view["page"]["body"], "Current version");
    assert_eq!(view["page"]["revision"], 2);
    assert_eq!(view["discussion"]["items"][0]["resolved"], true);
    assert_ne!(view["discussion"]["items"][0]["id"], source_comment_id);
    let people = call(&mut target, json!({"operation":"reviewPeople","serial":view["serial"]}));
    assert_eq!(people["people"]["members"].as_array().unwrap().len(), 1);
    assert_eq!(people["people"]["members"][0]["id"], target_owner_id);
    assert_eq!(people["people"]["invites"], json!([]));

    // Re-export the copy to verify all content and historical display names
    // survived exactly, allowing only regenerated destination identifiers.
    let (_, _, copied_bytes) = target.archive_owned_content(deadline()).unwrap();
    let copied_room: Value = serde_json::from_slice::<Value>(&copied_bytes).unwrap()["rooms"][0].clone();
    assert_eq!(copied_room["room"]["name"], source_room["room"]["name"]);
    assert_eq!(copied_room["room"]["description"], source_room["room"]["description"]);
    let mut expected_page = source_room["pages"][0].clone();
    expected_page["id"] = json!(target_page);
    assert_eq!(copied_room["pages"], json!([expected_page]));
    let mut expected_revisions = source_room["revisions"].clone();
    for revision in expected_revisions.as_array_mut().unwrap() {
        revision["pageId"] = json!(target_page);
    }
    assert_eq!(copied_room["revisions"], expected_revisions);
    assert_eq!(copied_room["revisions"][0]["author"], "Historical editor");
    assert_eq!(copied_room["revisions"][1]["author"], "Original owner");
    let mut expected_comment = source_room["comments"][0].clone();
    expected_comment["id"] = copied_room["comments"][0]["id"].clone();
    expected_comment["pageId"] = json!(target_page);
    assert_eq!(copied_room["comments"], json!([expected_comment]));
    assert_eq!(copied_room["comments"][0]["author"], "Historical editor");
    assert_eq!(host.archive_owned_content(deadline()).unwrap().0, digest);
    assert_eq!(fs::read(&archive_path).unwrap(), bytes);

    let target_data = OrdinarySourceRoots::prepare(target_profile).unwrap().data_dir().join("spaces");
    drop(target);
    // Verify historical foreign-key rows were recreated as revoked placeholders
    // and no membership or invitation grant from the source survived.
    let db = rusqlite::Connection::open_with_flags(
        target_data.join("hub/spaces.sqlite"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
    ).unwrap();
    let count = |sql: &str| db.query_row(sql, [], |row| row.get::<_, i64>(0)).unwrap();
    assert_eq!(count("SELECT COUNT(*) FROM members WHERE revoked_at IS NULL"), 1);
    assert_eq!(count("SELECT COUNT(*) FROM members WHERE revoked_at IS NOT NULL AND role='viewer'"), 2);
    assert_eq!(count("SELECT COUNT(*) FROM invites"), 0);
    assert_eq!(count("SELECT COUNT(*) FROM owner_setups"), 0);
    let original_members: i64 = db.query_row(
        "SELECT COUNT(*) FROM members WHERE id IN (?1,?2)",
        rusqlite::params![source_owner_id, source_guest_id], |row| row.get(0)
    ).unwrap();
    assert_eq!(original_members, 0);
}


#[test]
fn synthetic_owner_v2_archive_imports_and_cold_reexports() {
    use crate::ordinary_profile::{OrdinaryLocalSpaces as Spaces, SpacesArchiveReview};
    use serde_json::{json, Value};
    use std::{
        fs::OpenOptions,
        os::windows::fs::OpenOptionsExt,
        time::{Duration, Instant},
    };

    fn deadline() -> Instant {
        Instant::now() + Duration::from_secs(30)
    }
    fn call(session: &mut Spaces, request: Value) -> Value {
        session.request(&request, deadline()).unwrap()
    }
    let input = fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/spaces-owner-v2.json"),
    )
    .unwrap();
    let bytes = input.as_slice();
    let archive: Value = serde_json::from_slice(bytes).unwrap();
    assert_eq!(archive["format"], "musebench-spaces-content-archive");
    assert_eq!(archive["version"], 2);
    let source = &archive["rooms"][0];
    assert_eq!(archive["rooms"].as_array().unwrap().len(), 1);
    assert_eq!(source["pages"].as_array().unwrap().len(), 2);
    assert_eq!(source["revisions"].as_array().unwrap().len(), 4);
    assert_eq!(source["comments"].as_array().unwrap().len(), 2);
    let source_room = source["room"]["id"].as_str().unwrap();
    let source_note = source["pages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["title"] == "Synthetic plan revised")
        .unwrap();
    let source_artifact = source["pages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["title"] == "Synthetic report")
        .unwrap();
    assert_eq!(source_note["body"], "Final synthetic note.\nSecond line.");
    assert_eq!(source_artifact["artifact"]["kind"], "document");

    let f = Fixture::new();
    let profile = Arc::new(f.create("owner-v2-import").unwrap());
    let archive_path = f.root.join("synthetic-owner-v2.json");
    fs::write(&archive_path, bytes).unwrap();
    let file = OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&archive_path)
        .unwrap();
    let review = SpacesArchiveReview::open(file, deadline()).unwrap();
    let mut target = Spaces::open(profile.clone()).unwrap();
    let list = call(&mut target, json!({"operation":"list"}));
    let imported = target
        .apply_content_archive(
            review,
            source_room,
            "Imported owner",
            list["serial"].as_u64().unwrap(),
            || true,
            deadline(),
        )
        .unwrap();
    let room = imported["snapshot"]["space"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(room, source_room);
    assert_eq!(imported["snapshot"]["self"]["role"], "owner");
    let pages = imported["snapshot"]["pages"].as_array().unwrap();
    let note = pages
        .iter()
        .find(|p| p["title"] == "Synthetic plan revised")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let artifact = pages
        .iter()
        .find(|p| p["title"] == "Synthetic report")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(note, source_note["id"].as_str().unwrap());
    assert_ne!(artifact, source_artifact["id"].as_str().unwrap());
    let opened = call(
        &mut target,
        json!({"operation":"openPage","serial":imported["serial"],"pageId":note}),
    );
    assert_eq!(
        opened["page"]["body"],
        "Final synthetic note.\nSecond line."
    );
    assert_eq!(opened["page"]["revision"], 3);
    let comments = opened["discussion"]["items"].as_array().unwrap();
    assert_eq!(comments.len(), 2);
    for original in source["comments"].as_array().unwrap() {
        let copy = comments
            .iter()
            .find(|c| c["text"] == original["text"])
            .unwrap();
        assert_ne!(copy["id"], original["id"]);
        assert_eq!(copy["resolved"], original["resolved"]);
    }
    let people = call(
        &mut target,
        json!({"operation":"reviewPeople","serial":opened["serial"]}),
    );
    assert_eq!(people["people"]["members"].as_array().unwrap().len(), 1);
    assert_eq!(
        people["people"]["members"][0]["id"],
        imported["snapshot"]["self"]["id"]
    );
    assert_eq!(imported["snapshot"]["self"]["name"], "Imported owner");
    assert_eq!(people["people"]["invites"], json!([]));
    drop(target);

    let mut target = Spaces::open(profile).unwrap();
    let list = call(&mut target, json!({"operation":"list"}));
    let selected = call(
        &mut target,
        json!({"operation":"select","serial":list["serial"],"id":imported["activeId"]}),
    );
    assert_eq!(selected["snapshot"]["space"]["id"], room);
    let reopened = call(
        &mut target,
        json!({"operation":"readArtifact","serial":selected["serial"],"pageId":artifact,"expectedRevision":source_artifact["revision"]}),
    );
    assert_eq!(reopened["artifact"], source_artifact["artifact"]);
    let (_, _, output) = target.archive_owned_content(deadline()).unwrap();
    let exported: Value = serde_json::from_slice(&output).unwrap();
    let copy = &exported["rooms"][0];
    assert_eq!(copy["room"]["id"], room);
    for (old, new_id) in [(source_note, &note), (source_artifact, &artifact)] {
        let mut expected = old.clone();
        expected["id"] = json!(new_id);
        let actual = copy["pages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"].as_str() == Some(new_id.as_str()))
            .unwrap();
        assert_eq!(actual, &expected);
    }
    let mut revisions = source["revisions"].clone();
    for revision in revisions.as_array_mut().unwrap() {
        if revision["pageId"] == source_note["id"] {
            revision["pageId"] = json!(note);
        } else {
            assert_eq!(revision["pageId"], source_artifact["id"]);
            revision["pageId"] = json!(artifact);
        }
    }
    // New page IDs can reverse the archive's page order.
    revisions.as_array_mut().unwrap().sort_by(|a, b| {
        a["pageId"]
            .as_str()
            .cmp(&b["pageId"].as_str())
            .then_with(|| a["revision"].as_u64().cmp(&b["revision"].as_u64()))
    });
    assert_eq!(copy["revisions"], revisions);
    for original in source["comments"].as_array().unwrap() {
        let actual = copy["comments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["text"] == original["text"])
            .unwrap();
        let mut expected = original.clone();
        assert_ne!(original["id"], actual["id"]);
        expected["id"] = actual["id"].clone();
        expected["pageId"] = json!(note);
        assert_eq!(actual, &expected);
    }
}
