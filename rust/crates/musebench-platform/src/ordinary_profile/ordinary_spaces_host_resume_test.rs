#[test]
fn saved_spaces_host_resumes_on_its_original_port_for_a_returning_original_client() {
    use crate::ordinary_profile::{OrdinaryLocalSpaces as Spaces, SpacesHosting};
    use crate::protection::{open_ordinary_record, SecretPurpose};
    use serde_json::{json, Value};
    use std::{io::{ErrorKind, Write}, net::TcpListener, process::{Command, Stdio}, time::{Duration, Instant}};

    fn deadline() -> Instant { Instant::now() + Duration::from_secs(15) }
    fn call(session: &mut Spaces, request: Value) -> Value {
        session.request(&request, deadline()).unwrap_or_else(|e| panic!("{}: {e:?}",request["operation"]))
    }
    fn create(session: &mut Spaces, name: &str) -> Value {
        let list = call(session, json!({"operation":"list"}));
        call(session, json!({"operation":"create","serial":list["serial"],"name":name,"displayName":"Owner"}))
    }
    fn invitation(session: &mut Spaces, view: &Value) -> Value {
        let members = call(session, json!({"operation":"reviewPeople","serial":view["serial"]}));
        call(session, json!({"operation":"invite","serial":members["view"]["serial"],"role":"editor"}))
    }
    fn join(session: &mut Spaces, url: &Value) -> Value {
        let list = call(session, json!({"operation":"list"}));
        let review = call(session, json!({"operation":"reviewJoin","serial":list["serial"],"invitation":url}));
        call(session, json!({"operation":"join","serial":list["serial"],"reviewId":review["join"]["reviewId"],"displayName":"Returning editor"}))
    }
    let host_fixture = Fixture::new();
    let guest_fixture = Fixture::new();
    let host_profile = Arc::new(host_fixture.create("saved-host").unwrap());
    let guest_profile = Arc::new(guest_fixture.create("saved-guest").unwrap());
    let host_dir = OrdinarySourceRoots::prepare(host_profile.clone()).unwrap().data_dir().join("spaces");
    let guest_dir = OrdinarySourceRoots::prepare(guest_profile.clone()).unwrap().data_dir().join("spaces");
    let mut host = Spaces::open(host_profile.clone()).unwrap();
    let mut guest = Spaces::open(guest_profile.clone()).unwrap();
    assert_eq!(guest.restore_local_sharing(deadline()), SpacesHosting::NoOwnedSpaces);
    assert!(!guest_dir.exists());
    let room = create(&mut host, "Owned room");
    let port = host.sharing_port().unwrap();
    let offered = invitation(&mut host, &room);
    let membership = join(&mut guest, &offered["invitation"]);
    let editor = membership["snapshot"]["self"]["id"].clone();
    // A guest grant alone holds no local archival authority.
    assert!(guest.archive_owned_content(deadline()).is_err());
    let mut old_guest_grant = zeroize::Zeroizing::new(fs::read(guest_dir.join("connections.bin")).unwrap());
    drop(guest);
    let mut guest = Spaces::open(guest_profile).unwrap();
    assert_eq!(guest.restore_local_sharing(deadline()), SpacesHosting::NoOwnedSpaces);
    assert!(!guest_dir.join("hub.json").exists());
    assert!(!guest_dir.join("hub/spaces.sqlite").exists());

    // A profile can first join as a guest, then create its own first Space.
    let other = create(&mut guest, "Other room");
    let other_invite = invitation(&mut guest, &other);
    let refreshed = call(&mut host, json!({"operation":"refresh","serial":offered["view"]["serial"]}));
    assert_eq!(refreshed["snapshot"]["self"]["role"], "owner");
    let remote = join(&mut host, &other_invite["invitation"]);
    assert_eq!(remote["snapshot"]["space"]["id"], other["snapshot"]["space"]["id"]);
    // Both profiles can own one room while retaining a remote guest membership.
    // Archive scope follows current local ownership, independent of the active room.
    for (session, own, foreign) in [
        (&host, &room, &other),
        (&guest, &other, &room),
    ] {
        let (digest, summary, bytes) = session.archive_owned_content(deadline()).unwrap();
        let content: Value = serde_json::from_slice(&bytes).unwrap();
        let rooms = content["rooms"].as_array().unwrap();
        assert_eq!(rooms.len(), 1);
        assert_eq!(rooms[0]["room"]["id"], own["snapshot"]["space"]["id"]);
        assert_ne!(rooms[0]["room"]["id"], foreign["snapshot"]["space"]["id"]);
        assert!(summary.contains("1 locally owned rooms"));
        assert!(!String::from_utf8_lossy(&bytes).contains("tokenHash"));
        assert_eq!(session.archive_owned_content(deadline()).unwrap(), (digest, summary, bytes));
    }
    let original_cipher = fs::read(host_dir.join("connections.bin")).unwrap();
    let original_address = fs::read(host_dir.join("hub.json")).unwrap();
    drop(host);
    let impostor = TcpListener::bind(("127.0.0.1", port)).unwrap();
    impostor.set_nonblocking(true).unwrap();
    let mut host = Spaces::open(host_profile.clone()).unwrap();
    assert_eq!(host.restore_local_sharing(deadline()), SpacesHosting::AddressInUse(port));
    assert_eq!(host.sharing_port(), None);
    assert_eq!(impostor.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    assert!(fs::read(host_dir.join("connections.bin")).unwrap()==original_cipher);
    assert_eq!(fs::read(host_dir.join("hub.json")).unwrap(), original_address);
    drop(impostor);
    assert_eq!(host.restore_local_sharing(deadline()), SpacesHosting::Listening(port));
    assert_eq!(host.restore_local_sharing(deadline()), SpacesHosting::Listening(port));
    assert!(fs::read(host_dir.join("connections.bin")).unwrap()==original_cipher);

    // Reopen the actual original JS client with its previously issued guest grant.
    let mut original = Command::new("node")
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-spaces-resumed-owner.mjs").arg(&guest_fixture.root)
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::inherit()).spawn().unwrap();
    original.stdin.take().unwrap().write_all(open_ordinary_record(&mut old_guest_grant,SecretPurpose::Spaces).unwrap()).unwrap();
    let output = original.wait_with_output().unwrap();
    assert!(output.status.success(), "Returning original Spaces client failed");
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["member"], editor);
    assert_eq!(receipt["space"], room["snapshot"]["space"]["id"]);
    let available = call(&mut host, json!({"operation":"list"}));
    assert!(available["activeId"].is_null(), "The previous selection is still a guest");
    let selected = call(&mut host, json!({"operation":"select","serial":available["serial"],"id":room["activeId"]}));
    let note = call(&mut host, json!({"operation":"openPage","serial":selected["serial"],"pageId":receipt["page"]}));
    assert_eq!(note["page"]["revision"],1);
    assert_eq!(note["page"]["body"],"Written after the owner restarted.");
    drop(host);

    let db = rusqlite::Connection::open(host_dir.join("hub/spaces.sqlite")).unwrap();
    assert_eq!(db.execute("UPDATE members SET revoked_at='2026-01-01' WHERE space_id=? AND role='owner'",
        [room["snapshot"]["space"]["id"].as_str().unwrap()]).unwrap(),1);
    drop(db);
    let mut revoked = Spaces::open(host_profile).unwrap();
    assert_eq!(revoked.restore_local_sharing(deadline()), SpacesHosting::Unavailable);
    let _free = TcpListener::bind(("127.0.0.1", port)).unwrap();
}
