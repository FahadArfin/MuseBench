include!("ordinary_spaces_host_resume_test.rs");
include!("ordinary_spaces_content_archive_roundtrip_test.rs");

#[test]
fn ordinary_spaces_listener_serves_original_client_on_rust_created_space() {
    use crate::ordinary_profile::OrdinaryLocalSpaces;
    use crate::protection::{open_ordinary_record, SecretPurpose};
    use serde_json::{json, Value};
    use std::{
        io::Write,
        net::TcpListener,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("spaces-host").unwrap());
    let mut session = OrdinaryLocalSpaces::open(profile.clone()).unwrap();
    let mut call = |p: Value| {
        session
            .request(&p, Instant::now() + Duration::from_secs(15))
            .unwrap()
    };
    let listed = call(json!({"operation":"list"}));
    let first = call(
        json!({"operation":"create","serial":listed["serial"],"name":"First Space","displayName":"First owner"}),
    );
    let second = call(
        json!({"operation":"create","serial":first["serial"],"name":"Hosted Space","description":"Design notes 🌙\nChapter two.","displayName":"Desk owner"}),
    );
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let directory = roots.data_dir().join("spaces");
    let mut envelope =
        zeroize::Zeroizing::new(fs::read(directory.join("connections.bin")).unwrap());
    let membership = open_ordinary_record(&mut envelope, SecretPurpose::Spaces).unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut child = Command::new("node")
        .current_dir(repo)
        .arg("test/fixtures/native-spaces-loopback.mjs")
        .arg(&fixture.root)
        .arg("Design notes 🌙\nChapter two.")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(membership).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success(), "Original Spaces client failed");
    let receipt: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(second["snapshot"]["space"]["id"], receipt["space"]);
    let port = receipt["port"].as_u64().unwrap() as u16;
    assert!(TcpListener::bind(("127.0.0.1", port)).is_err());
    drop(session);
    // The port is reusable immediately after the native profile window closes.
    let reserved = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let mut cold = OrdinaryLocalSpaces::open(profile).unwrap();
    let catalog = cold
        .request(
            &json!({"operation":"list"}),
            Instant::now() + Duration::from_secs(10),
        )
        .unwrap();
    let overview = cold
        .request(
            &json!({"operation":"refresh","serial":catalog["serial"]}),
            Instant::now() + Duration::from_secs(10),
        )
        .unwrap();
    let view = cold
        .request(
            &json!({"operation":"openPage","serial":overview["serial"],"pageId":receipt["note"]}),
            Instant::now() + Duration::from_secs(10),
        )
        .unwrap();
    assert_eq!(view["page"]["body"], "Original draft 🌙");
    assert_eq!(view["page"]["revision"], 3);
    assert_eq!(view["discussion"]["items"][0]["resolved"], true);
    assert!(!directory.join("hub/spaces.sqlite-wal").exists());
    drop(reserved);
}

#[test]
fn ordinary_spaces_work_publishes_and_copies_original_artifacts_across_profiles() {
    use crate::ordinary_profile::OrdinaryLocalSpaces as Spaces;
    use serde_json::{json, Value};
    use std::{
        process::Command,
        time::{Duration, Instant},
    };
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let host_root = Fixture::new();
    let guest_root = Fixture::new();
    let host_profile = Arc::new(host_root.create("cold-legacy").unwrap());
    let guest_profile = Arc::new(guest_root.create("cold-legacy").unwrap());
    let mut host = Spaces::open(host_profile).unwrap();
    let mut guest = Spaces::open(guest_profile).unwrap();
    let original = |folder: &Path, script: &str, args: &[&str]| {
        let res = Command::new("node")
            .current_dir(&repo)
            .arg(script)
            .arg(folder.join("cold-legacy"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            res.status.success(),
            "{}",
            String::from_utf8_lossy(&res.stderr)
        );
        serde_json::from_slice::<Value>(&res.stdout).unwrap()
    };
    let seed = original(
        &host_root.root,
        "test/fixtures/native-work-cold-legacy.mjs",
        &["seed"],
    );
    original(
        &guest_root.root,
        "test/fixtures/native-work-cold-legacy.mjs",
        &["seed"],
    );
    let work_id = &seed[0]["id"];
    fn call(space: &mut Spaces, p: Value) -> Value {
        let op = p["operation"].as_str().unwrap();
        space
            .request(&p, Instant::now() + Duration::from_secs(20))
            .unwrap_or_else(|e| panic!("{op} failed: {e:?}"))
    }
    call(&mut host, json!({"operation":"list"}));
    let room = call(
        &mut host,
        json!({"operation":"create","serial":0,"name":"Work share","displayName":"Owner"}),
    );
    let catalog = call(
        &mut host,
        json!({"operation":"listWork","serial":room["serial"],"cursor":null}),
    );
    assert!(catalog["work"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["id"] == *work_id));
    let options = catalog["work"]["items"].as_array().unwrap();
    let hint = &options.iter().find(|v| &v["id"]==work_id).unwrap()["kind"];
    let query = format!("  {}  ",hint.as_str().unwrap().to_uppercase());
    let matches=call(&mut host,json!({"operation":"listWork","serial":room["serial"],"cursor":null,"query":query}));
    assert_eq!(matches["work"]["query"],query);
    assert!(matches["work"]["items"].as_array().unwrap().iter().any(|row|&row["id"]==work_id));
    let no_match=call(&mut host,json!({"operation":"listWork","serial":room["serial"],"cursor":null,"query":"unknown search 92482"}));
    assert!(no_match["work"]["items"].as_array().unwrap().is_empty());
    assert!(host.request(&json!({"operation":"reviewWork","serial":room["serial"],"workId":work_id}),Instant::now()+Duration::from_secs(8)).is_err());
    call(&mut host,json!({"operation":"listWork","serial":room["serial"],"cursor":null,"query":""}));
    let preview = call(
        &mut host,
        json!({"operation":"reviewWork","serial":room["serial"],"workId":work_id}),
    );
    let published = call(
        &mut host,
        json!({"operation":"publishWork","serial":room["serial"],"workId":work_id,"pageId":null,"expectedRevision":null}),
    );
    assert_eq!(published["artifact"], preview["artifact"]);
    assert_eq!(published["source"]["revision"], 1);
    let page = published["source"]["id"].clone();
    let people = call(
        &mut host,
        json!({"operation":"reviewPeople","serial":published["view"]["serial"]}),
    );
    let invitation = call(
        &mut host,
        json!({"operation":"invite","serial":people["view"]["serial"],"role":"editor"}),
    );
    call(&mut guest, json!({"operation":"list"}));
    let review = call(
        &mut guest,
        json!({"operation":"reviewJoin","serial":0,"invitation":invitation["invitation"]}),
    );
    let joined = call(
        &mut guest,
        json!({"operation":"join","serial":0,"reviewId":review["join"]["reviewId"],"displayName":"Editor"}),
    );
    let read = call(
        &mut guest,
        json!({"operation":"readArtifact","serial":joined["serial"],"pageId":page,"expectedRevision":1}),
    );
    assert_eq!(read["artifact"], preview["artifact"]);
    let copied = call(
        &mut guest,
        json!({"operation":"copyToWork","serial":read["view"]["serial"],"pageId":page,"expectedRevision":1,"team":"engineering"}),
    );
    let copy_id = copied["copied"]["id"].as_str().unwrap();
    assert_ne!(copy_id, work_id.as_str().unwrap());
    let serial = &copied["view"]["serial"];
    call(
        &mut guest,
        json!({"operation":"listWork","serial":serial,"cursor":null}),
    );
    call(
        &mut guest,
        json!({"operation":"reviewWork","serial":serial,"workId":copy_id}),
    );
    let replaced = call(
        &mut guest,
        json!({"operation":"publishWork","serial":serial,"workId":copy_id,"pageId":page,"expectedRevision":1}),
    );
    assert_eq!(replaced["source"], json!({"id":page,"revision":2}));
    assert_eq!(replaced["artifact"], published["artifact"]);
    let fresh = call(
        &mut host,
        json!({"operation":"refresh","serial":invitation["view"]["serial"]}),
    );
    let changed = call(
        &mut host,
        json!({"operation":"readArtifact","serial":fresh["serial"],"pageId":page,"expectedRevision":2}),
    );
    assert_eq!(changed["artifact"], published["artifact"]);
    drop(guest);
    drop(host);
    assert_eq!(
        original(
            &guest_root.root,
            "test/fixtures/native-spaces-work-copy.mjs",
            &[copy_id, seed[0]["hash"].as_str().unwrap()]
        ),
        json!({"items":5,"team":"engineering"})
    );
}

#[test]
fn ordinary_spaces_two_native_profiles_join_persist_and_revoke() {
    use crate::ordinary_profile::{OrdinaryLocalSpaces as Spaces, SpacesRequestError};
    use serde_json::{json, Value};
    use std::time::{Duration, Instant};
    fn call(s: &mut Spaces, p: Value) -> Result<Value, SpacesRequestError> {
        s.request(&p, Instant::now() + Duration::from_secs(12))
    }
    let host_fixture = Fixture::new();
    let guest_fixture = Fixture::new();
    let host_profile = Arc::new(host_fixture.create("native-share-host").unwrap());
    let guest_profile = Arc::new(guest_fixture.create("native-share-guest").unwrap());
    let mut host = Spaces::open(host_profile).unwrap();
    let mut guest = Spaces::open(guest_profile.clone()).unwrap();
    call(&mut host, json!({"operation":"list"})).unwrap();
    let room = call(
        &mut host,
        json!({"operation":"create","serial":0,"name":"Two profiles","displayName":"Owner"}),
    )
    .unwrap();
    let people = call(
        &mut host,
        json!({"operation":"reviewPeople","serial":room["serial"]}),
    )
    .unwrap();
    let invitation = call(
        &mut host,
        json!({"operation":"invite","serial":people["view"]["serial"],"role":"editor"}),
    )
    .unwrap();
    call(&mut guest, json!({"operation":"list"})).unwrap();
    let review = call(
        &mut guest,
        json!({"operation":"reviewJoin","serial":0,"invitation":invitation["invitation"]}),
    )
    .unwrap();
    assert_eq!(review["join"]["spaceId"], room["snapshot"]["space"]["id"]);
    let joined=call(&mut guest,json!({"operation":"join","serial":0,"reviewId":review["join"]["reviewId"],"displayName":"Collaborator"})).unwrap();
    assert_eq!(joined["snapshot"]["self"]["role"], "editor");
    assert_eq!(joined["snapshot"]["self"]["name"], "Collaborator");
    let member = joined["snapshot"]["self"]["id"].clone();
    let saved=call(&mut guest,json!({"operation":"savePage","serial":joined["serial"],"pageId":null,"expectedRevision":null,"title":"Native guest page","body":"First"})).unwrap();
    let page = saved["page"]["id"].clone();
    assert!(page.is_string());
    let updated=call(&mut guest,json!({"operation":"savePage","serial":saved["serial"],"pageId":page,"expectedRevision":1,"title":"Native guest page","body":"Second"})).unwrap();
    let restored=call(&mut guest,json!({"operation":"restorePage","serial":updated["serial"],"pageId":page,"expectedRevision":2,"revision":1})).unwrap();
    assert_eq!(restored["page"]["body"], "First");
    let commented = call(
        &mut guest,
        json!({"operation":"comment","serial":restored["serial"],"pageId":page,"text":"Checked"}),
    )
    .unwrap();
    let resolved=call(&mut guest,json!({"operation":"resolveComment","serial":commented["serial"],"pageId":page,"commentId":commented["discussion"]["items"][0]["id"],"resolved":true})).unwrap();
    assert_eq!(resolved["discussion"]["items"][0]["resolved"], true);
    drop(guest);
    let mut guest = Spaces::open(guest_profile).unwrap();
    let catalog = call(&mut guest, json!({"operation":"list"})).unwrap();
    assert_eq!(catalog["spaces"][0]["guest"], true);
    assert_eq!(catalog["spaces"][0]["name"], "Two profiles");
    let reviewed=call(&mut guest,json!({"operation":"reviewGuest","serial":catalog["serial"],"id":catalog["spaces"][0]["id"]})).unwrap();
    let reopened=call(&mut guest,json!({"operation":"openGuest","serial":catalog["serial"],"reviewId":reviewed["guest"]["reviewId"]})).unwrap();
    assert_eq!(reopened["snapshot"]["self"]["id"], member);
    let read = call(
        &mut guest,
        json!({"operation":"openPage","serial":reopened["serial"],"pageId":page}),
    )
    .unwrap();
    assert_eq!(read["page"]["revision"], 3);
    let state = call(
        &mut host,
        json!({"operation":"refresh","serial":invitation["view"]["serial"]}),
    )
    .unwrap();
    assert!(state["snapshot"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .any(|p| p["id"] == page && p["revision"] == 3));
    let selected = call(&mut host, json!({"operation":"openPage","serial":state["serial"],"pageId":page})).unwrap();
    let state = call(&mut host, json!({"operation":"savePage","serial":selected["serial"],"pageId":page,"expectedRevision":3,"title":"Native guest page","body":"Owner revision"})).unwrap();
    let conflict = call(&mut guest, json!({"operation":"savePage","serial":read["serial"],"pageId":page,"expectedRevision":3,"title":"Native guest page","body":"Stale guest draft"})).unwrap();
    assert_eq!(conflict["conflict"], true);
    assert_eq!(conflict["page"]["revision"], 4);
    assert_eq!(conflict["page"]["body"], "Owner revision");
    assert!(matches!(call(&mut guest, json!({"operation":"savePage","serial":conflict["serial"],"pageId":page,"expectedRevision":4,"title":"Native guest page","body":"Unreviewed retry"})), Err(SpacesRequestError::Rejected)));
    let read = call(&mut guest, json!({"operation":"openPage","serial":conflict["serial"],"pageId":page})).unwrap();
    assert_eq!(read["conflict"], false);
    assert_eq!(read["page"], conflict["page"]);

    let people = call(
        &mut host,
        json!({"operation":"reviewPeople","serial":state["serial"]}),
    )
    .unwrap();
    let removed = call(
        &mut host,
        json!({"operation":"removeMember","serial":people["view"]["serial"],"memberId":member}),
    )
    .unwrap();
    assert_eq!(removed["people"]["members"].as_array().unwrap().len(), 1);
    assert!(call(
        &mut guest,
        json!({"operation":"refresh","serial":read["serial"]})
    )
    .is_err());
    let cleared = call(&mut guest, json!({"operation":"list"})).unwrap();
    assert!(cleared["snapshot"].is_null() && cleared["page"].is_null());
}

#[test]
fn ordinary_spaces_native_owner_manages_original_guest_and_shared_artifact() {
    use crate::ordinary_profile::{OrdinaryLocalSpaces, SpacesRequestError};
    use serde_json::{json, Value};
    use std::{
        io::Write,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("spaces-owner-collaboration").unwrap());
    let mut host = OrdinaryLocalSpaces::open(profile).unwrap();
    let mut call = |p: Value| host.request(&p, Instant::now() + Duration::from_secs(12));
    call(json!({"operation":"list"})).unwrap();
    let space =
        call(json!({"operation":"create","name":"Review room","displayName":"Host","serial":0}))
            .unwrap();
    let people = call(json!({"operation":"reviewPeople","serial":space["serial"]})).unwrap();
    assert_eq!(people["people"]["members"].as_array().unwrap().len(), 1);
    let invite =
        call(json!({"operation":"invite","role":"viewer","serial":people["view"]["serial"]}))
            .unwrap();
    let revoked=call(json!({"operation":"revokeInvite","inviteId":invite["people"]["invites"][0]["id"],"serial":invite["view"]["serial"]})).unwrap();
    assert_eq!(revoked["people"]["invites"][0]["revoked"], true);
    let invite =
        call(json!({"operation":"invite","role":"editor","serial":revoked["view"]["serial"]}))
            .unwrap();
    let mut child = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-spaces-review-guest.mjs")
        .arg(&fixture.root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(invite["invitation"].as_str().unwrap().as_bytes())
        .unwrap();
    let response = child.wait_with_output().unwrap();
    assert!(response.status.success());
    let guest: Value = serde_json::from_slice(&response.stdout).unwrap();
    assert!(matches!(
        call(json!({"operation":"reviewPeople","serial":invite["view"]["serial"]})),
        Err(SpacesRequestError::Stale)
    ));
    call(json!({"operation":"list"})).unwrap();
    let latest = call(json!({"operation":"refresh","serial":0})).unwrap();
    let artifact=call(json!({"operation":"readArtifact","pageId":guest["page"],"expectedRevision":1,"serial":latest["serial"]})).unwrap();
    assert_eq!(
        artifact["artifact"]["sections"][0]["body"],
        "Guest publication"
    );
    let people =
        call(json!({"operation":"reviewPeople","serial":artifact["view"]["serial"]})).unwrap();
    assert!(people["people"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m["id"] == guest["id"] && m["role"] == "editor"));
    let removed=call(json!({"operation":"removeMember","memberId":guest["id"],"serial":people["view"]["serial"]})).unwrap();
    assert_eq!(removed["people"]["members"].as_array().unwrap().len(), 1);
    assert!(call(json!({"operation":"removeMember","memberId":removed["view"]["snapshot"]["self"]["id"],"serial":removed["view"]["serial"]})).is_err());
}

include!("ordinary_spaces_original_claim_hub_test.rs");
include!("ordinary_spaces_guest_people_test.rs");
include!("ordinary_spaces_join_recovery_test.rs");
