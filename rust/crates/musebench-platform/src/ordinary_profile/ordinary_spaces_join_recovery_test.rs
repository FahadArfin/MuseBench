#[test]
fn ordinary_spaces_interrupted_join_recovery_native_and_original() {
    use crate::ordinary_profile::{OrdinaryLocalSpaces as Spaces, SpacesRequestError};
    use crate::protection::{open_ordinary_record, SecretPurpose};
    use rusqlite::{Connection, OpenFlags};
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::time::{Duration, Instant};
    fn call(s: &mut Spaces, p: Value) -> Result<Value, SpacesRequestError> {
        s.request(&p, Instant::now() + Duration::from_secs(12))
    }
    fn interrupt(s: &mut Spaces, link: &Value, phase: u8) {
        let catalog = call(s, json!({"operation":"list"})).unwrap();
        let r = call(
            s,
            json!({"operation":"reviewJoin","serial":catalog["serial"],"invitation":link}),
        )
        .unwrap();
        s.interrupt_join_at(phase);
        assert!(matches!(
            call(
                s,
                json!({"operation":"join","serial":catalog["serial"],"reviewId":r["join"]["reviewId"],"displayName":"Recovered member"})
            ),
            Err(SpacesRequestError::UnknownOutcome)
        ));
    }
    fn check(s: &mut Spaces, id: &Value) -> Value {
        let reviewed = call(s, json!({"operation":"reviewJoinRecovery","receiptId":id})).unwrap();
        let record = &reviewed["pendingJoin"];
        assert!(record["peer"]
            .as_str()
            .is_some_and(|s| s.contains("process ")));
        call(
            s,
            json!({"operation":"resolveJoinRecovery","receiptId":id,"reviewId":record["reviewId"]}),
        )
        .unwrap()
    }
    fn readonly(p: &Path) -> Connection {
        Connection::open_with_flags(p, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap()
    }
    let fixtures = Fixture::new();
    let host_profile = Arc::new(fixtures.create("native-recovery-host").unwrap());
    let guest_profile = Arc::new(fixtures.create("native-recovery-guest").unwrap());
    let mut host = Spaces::open(host_profile.clone()).unwrap();
    let mut guest = Spaces::open(guest_profile.clone()).unwrap();
    call(&mut host, json!({"operation":"list"})).unwrap();
    let room = call(
        &mut host,
        json!({"operation":"create","name":"Recovered room","displayName":"Owner","serial":0}),
    )
    .unwrap();
    let people = call(
        &mut host,
        json!({"operation":"reviewPeople","serial":room["serial"]}),
    )
    .unwrap();
    let invite = call(
        &mut host,
        json!({"operation":"invite","role":"editor","serial":people["view"]["serial"]}),
    )
    .unwrap();
    interrupt(&mut guest, &invite["invitation"], 1);
    drop(guest);
    let mut guest = Spaces::open(guest_profile.clone()).unwrap();
    let pending = call(&mut guest, json!({"operation":"list"})).unwrap();
    assert_eq!(pending["spaces"], json!([]));
    assert_eq!(pending["pendingJoin"]["phase"], "uncertain");
    let id = &pending["pendingJoin"]["receiptId"];
    let state = check(&mut guest, id);
    assert!(state.get("pendingJoin").is_none());
    assert_eq!(&state["spaces"][0]["id"], id);
    assert!(state["snapshot"].is_null());
    let review = call(
        &mut guest,
        json!({"operation":"reviewGuest","serial":0,"id":id}),
    )
    .unwrap();
    let opened = call(
        &mut guest,
        json!({"operation":"openGuest","serial":0,"reviewId":review["guest"]["reviewId"]}),
    )
    .unwrap();
    assert_eq!(opened["snapshot"]["self"]["name"], "Recovered member");
    assert_eq!(opened["snapshot"]["self"]["role"], "editor");
    drop(host);
    let db = readonly(
        &fixtures
            .root
            .join("native-recovery-host/source-data/spaces/hub/spaces.sqlite"),
    );
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM members", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db.query_row(
            "SELECT COUNT(*) FROM invites WHERE used_at IS NOT NULL",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        1
    );
    drop(db);

    for (phase, diverged) in [(1u8, false), (2, false), (2, true)] {
        let fixture = Fixture::new();
        let profile = Arc::new(fixture.create("original-recovery-guest").unwrap());
        let (hub, link) = OriginalClaimHub::start(&fixture.root);
        let mut guest = Spaces::open(profile.clone()).unwrap();
        interrupt(&mut guest, &link, phase);
        drop(guest);
        if phase == 1 {
            let mut guest = Spaces::open(profile.clone()).unwrap();
            let p = call(&mut guest, json!({"operation":"list"})).unwrap();
            let id = &p["pendingJoin"]["receiptId"];
            let denied = check(&mut guest, id);
            assert_eq!(denied["pendingJoin"]["unconfirmed"], true);
            drop(guest);
            hub.close();
            // Absence of proof against an original hub survives another cold open.
            let mut guest = Spaces::open(profile.clone()).unwrap();
            let cold = call(&mut guest, json!({"operation":"list"})).unwrap();
            assert_eq!(&cold["pendingJoin"]["receiptId"], id);
            let cleared = call(
                &mut guest,
                json!({"operation":"forgetJoinRecovery","receiptId":id,"phase":"uncertain"}),
            )
            .unwrap();
            assert!(cleared.get("pendingJoin").is_none());
            assert_eq!(cleared["spaces"], json!([]));
        } else {
            hub.close();
            // The captured original random grant can be installed offline. An unrelated
            // membership written since the interrupted join requires a fresh local review.
            if diverged {
                let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
                let existing = json!({"version":1,"activeId":null,"connections":[{"id":"81890b5d-3b33-4c30-92b0-fd2d4186b6e2","spaceId":"bea7c3c0-bc87-4518-8607-ec26c567bb41","url":"http://127.0.0.1:32117","name":"Unrelated existing membership","token":"A".repeat(43),"local":false}]});
                fs::write(
                    roots.data_dir().join("spaces/connections.bin"),
                    original_envelope(&existing, SecretPurpose::Spaces),
                )
                .unwrap();
            }
            let mut guest = Spaces::open(profile.clone()).unwrap();
            let mut cold = call(&mut guest, json!({"operation":"list"})).unwrap();
            if diverged {
                let id = cold["pendingJoin"]["receiptId"].clone();
                assert_eq!(cold["pendingJoin"]["phase"], "received");
                assert_eq!(cold["spaces"][0]["name"], "Unrelated existing membership");
                assert!(call(
                    &mut guest,
                    json!({"operation":"forgetJoinRecovery","receiptId":id,"phase":"uncertain"})
                )
                .is_err());
                let reviewed = call(
                    &mut guest,
                    json!({"operation":"reviewJoinRecovery","receiptId":id}),
                )
                .unwrap();
                assert!(reviewed["pendingJoin"]["peer"].is_null());
                cold=call(&mut guest,json!({"operation":"resolveJoinRecovery","receiptId":id,"reviewId":reviewed["pendingJoin"]["reviewId"]})).unwrap();
                assert_eq!(cold["spaces"][0]["name"], "Unrelated existing membership");
            }
            assert!(cold.get("pendingJoin").is_none());
            assert_eq!(
                cold["spaces"].as_array().unwrap().len(),
                1 + usize::from(diverged)
            );
            let roots = OrdinarySourceRoots::prepare(profile).unwrap();
            let mut encrypted = zeroize::Zeroizing::new(
                fs::read(roots.data_dir().join("spaces/connections.bin")).unwrap(),
            );
            let plain = open_ordinary_record(&mut encrypted, SecretPurpose::Spaces).unwrap();
            let mut local: Value = serde_json::from_slice(plain).unwrap();
            let token = local["connections"][usize::from(diverged)]["token"].take();
            let digest = format!("{:x}", Sha256::digest(token.as_str().unwrap().as_bytes()));
            let db = readonly(&fixture.root.join("original-owner-hub/spaces.sqlite"));
            assert_eq!(db.query_row("SELECT COUNT(*) FROM members WHERE token_hash=? AND name='Recovered member' AND role='owner' AND revoked_at IS NULL",[digest],|r|r.get::<_,i64>(0)).unwrap(),1);
        }
        let db = readonly(&fixture.root.join("original-owner-hub/spaces.sqlite"));
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM owner_setups WHERE used_at IS NOT NULL",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
        assert_eq!(
            db.query_row(
                "SELECT COUNT(*) FROM members WHERE name='Recovered member'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            1
        );
    }
}
