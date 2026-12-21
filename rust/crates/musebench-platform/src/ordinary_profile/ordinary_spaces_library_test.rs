#[test]
fn ordinary_spaces_opens_original_encrypted_memberships_without_starting_the_hub() {
    use crate::protection::SecretPurpose;
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("spaces-library").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile).unwrap();
    let directory = roots.data_dir().join("spaces");
    let owner = ordinary_spaces_owner::OrdinarySpacesOwner::open(roots).unwrap();
    let (digest, empty) = owner.cold_library().unwrap().unwrap();
    assert_eq!(digest, "missing");
    assert_eq!(empty["spaces"], json!([]));
    let id = "10000000-0000-0000-0000-000000000001";
    let remote = "10000000-0000-0000-0000-000000000002";
    let token = "x".repeat(43);
    let saved = json!({"version":1,"activeId":id,"connections":[
        {"id":id,"spaceId":remote,"url":"http://127.0.0.1:31234","name":"Local 🌙","local":true,"token":token},
        {"id":remote,"spaceId":id,"url":"https://spaces.example.com","name":"Remote","local":false,"token":token}
    ]});
    let mut bytes = original_envelope(&saved, SecretPurpose::Spaces);
    let slot = directory.join("connections.bin");
    fs::write(&slot, &bytes).unwrap();
    let (digest, page) = owner.cold_library().unwrap().unwrap();
    assert_eq!(digest, format!("{:x}", Sha256::digest(&bytes)));
    assert_eq!(page["activeId"], id);
    assert_eq!(page["spaces"], json!([{"id":id,"name":"Local 🌙"},{"id":remote,"name":"Remote","guest":true,"origin":"https://spaces.example.com"}]));
    assert!(!page.to_string().contains(&token));
    assert!(!directory.join("hub/spaces.sqlite").exists());
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(slot, bytes).unwrap();
    assert!(owner.cold_library().is_err());
}

include!("ordinary_spaces_listener_test.rs");

#[test]
fn ordinary_spaces_reads_authenticated_active_space_index_from_checkpointed_hub() {
    use crate::protection::SecretPurpose;
    use rusqlite::{Connection,params};
    use serde_json::json;
    use sha2::{Digest,Sha256};
    use std::time::{Duration,Instant};
    let fixture=Fixture::new();let profile=Arc::new(fixture.create("spaces-cold-index").unwrap());
    let roots=OrdinarySourceRoots::prepare(profile).unwrap();let directory=roots.data_dir().join("spaces");
    let owner=ordinary_spaces_owner::OrdinarySpacesOwner::open(roots).unwrap();
    let connection="10000000-0000-0000-0000-000000000001";
    let space="10000000-0000-0000-0000-000000000002";
    let member="10000000-0000-0000-0000-000000000003";
    let page="10000000-0000-0000-0000-000000000004";
    let token="x".repeat(43);
    let saved=json!({"version":1,"activeId":connection,"connections":[{"id":connection,"spaceId":space,
        "url":"http://127.0.0.1:31234","name":"Previously saved name","local":true,"token":token}]});
    let encrypted=original_envelope(&saved,SecretPurpose::Spaces);
    fs::write(directory.join("connections.bin"),&encrypted).unwrap();
    fs::write(directory.join("hub.json"),br#"{"port":31234}"#).unwrap();
    let path=directory.join("hub/spaces.sqlite");
    let db=Connection::open(&path).unwrap();
    let hub=include_str!("../../../../../src/spaces/hub.mjs");
    let ddl=hub.split_once("db.exec(`").unwrap().1.split_once('`').unwrap().0;
    db.execute_batch(ddl).unwrap();
    db.execute("INSERT INTO spaces VALUES(?,?,?,?)",params![space,"Current café","Private local","t"]).unwrap();
    db.execute("INSERT INTO members VALUES(?,?,?,?,?,?,NULL)",params![member,space,"Writer","owner",format!("{:x}",Sha256::digest(token.as_bytes())),"j"]).unwrap();
    db.execute("INSERT INTO pages VALUES(?,?,?,'note',?,NULL,2,?,?)",params![page,space,"Reviewed note","Body stays private","t",member]).unwrap();
    for n in 1..=2 {
        db.execute("INSERT INTO revisions VALUES(?,?,?,'note',?,NULL,?,?)",params![page,n,format!("Heading {n}"),format!("Body {n}"),member,"r"]).unwrap();
    }
    for n in 0..6 {
        let comment=format!("20000000-0000-0000-0000-{n:012}");
        db.execute("INSERT INTO comments VALUES(?,?,?,?,?,?)",params![comment,page,format!("Reply {n}"),member,"c",n%2]).unwrap();
    }
    drop(db);
    let before=fs::read(&path).unwrap();
    let digest=format!("{:x}",Sha256::digest(&encrypted));let deadline=Instant::now()+Duration::from_secs(10);
    let state=owner.cold_snapshot(&digest,deadline).unwrap().unwrap();
    assert_eq!(state,json!({"serial":1,"spaces":[{"id":connection,"name":"Current café"}],"activeId":connection,
        "snapshot":{"space":{"id":space,"name":"Current café","description":"Private local","createdAt":"t"},
        "self":{"id":member,"name":"Writer","role":"owner","joinedAt":"j"},"pages":[{"id":page,"title":"Reviewed note","type":"note","revision":2,"updatedAt":"t","updatedBy":"Writer"}]},
        "page":null,"history":[],"discussion":{"offset":0,"total":0,"items":[]},"conflict":false}));
    assert_eq!(before,fs::read(&path).unwrap());
    let (database,note)=owner.cold_view(&digest,Some(page),5,12,deadline).unwrap().unwrap();
    assert_eq!(database,format!("{:x}",Sha256::digest(&before)));
    assert_eq!(note["serial"],12);assert_eq!(note["page"]["body"],"Body stays private");
    assert_eq!(note["page"]["revision"],2);
    assert_eq!(note["history"],json!([{"revision":2,"title":"Heading 2","at":"r","by":"Writer"},{"revision":1,"title":"Heading 1","at":"r","by":"Writer"}]));
    assert_eq!(note["discussion"],json!({"offset":5,"total":6,"items":[{"id":"20000000-0000-0000-0000-000000000005","text":"Reply 5","by":"Writer","createdAt":"c","resolved":true,"canResolve":true}]}));
    assert!(owner.cold_view(&digest,Some(page),10,13,deadline).unwrap().is_none());
    assert!(!directory.join("hub/spaces.sqlite-wal").exists()&&!directory.join("hub/spaces.sqlite-shm").exists());
    let edit=|state:&serde_json::Value,title:&str|json!({"operation":"savePage","pageId":page,"serial":state["serial"],"expectedRevision":state["page"]["revision"],"title":title,"body":"Unicode 🌙\nsecond line"});
    let (next_hash,updated)=owner.edit_cold_note(&digest,&database,&note,&edit(&note,"Current Δ"),deadline).unwrap();
    assert_eq!(updated["page"]["revision"],3);
    assert_eq!(updated["page"]["body"],"Unicode 🌙\nsecond line");
    assert!(matches!(owner.edit_cold_note(&digest,&database,&note,&edit(&note,"Stale"),deadline),Err(ordinary_spaces_owner::SpacesPublicationError::Rejected)));
    let (next_hash,restored)=owner.edit_cold_note(&digest,&next_hash,&updated,&json!({"operation":"restorePage","serial":13,"pageId":page,"expectedRevision":3,"revision":1}),deadline).unwrap();
    assert_eq!(restored["page"]["revision"],4);assert_eq!(restored["page"]["body"],"Body 1");
    let (next_hash,commented)=owner.edit_cold_note(&digest,&next_hash,&restored,&json!({"operation":"comment","serial":14,"pageId":page,"text":"Another 🌙"}),deadline).unwrap();
    assert_eq!(commented["discussion"]["total"],7);assert_eq!(commented["discussion"]["offset"],5);
    let (next_hash,resolved)=owner.edit_cold_note(&digest,&next_hash,&commented,&json!({"operation":"resolveComment","serial":15,"pageId":page,"commentId":commented["discussion"]["items"][1]["id"],"resolved":true}),deadline).unwrap();
    assert_eq!(resolved["discussion"]["items"][1]["resolved"],true);
    let (_,new)=owner.edit_cold_note(&digest,&next_hash,&resolved,&json!({"operation":"savePage","serial":16,"pageId":null,"expectedRevision":null,"title":"New note","body":""}),deadline).unwrap();
    assert_ne!(new["page"]["id"],page);assert_eq!(new["history"][0]["revision"],1);
    // The original hub serves the same restored head after opening the Rust-written database.
    let original=std::process::Command::new("node").args(["--input-type=module","-e",
        "import assert from 'node:assert/strict';import {createSpacesHub} from './src/spaces/hub.mjs';const [dataDir,spaceId,pageId]=process.argv.slice(1);const hub=await createSpacesHub({dataDir});try{assert.deepEqual(hub.inspectNoteRevision({spaceId,pageId,revision:4}),{revision:4,title:'Heading 1',body:'Body 1'});}finally{await hub.close();}"])
        .arg(directory.join("hub")).args([space,page]).current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")).status().unwrap();
    assert!(original.success());
    let db=Connection::open(&path).unwrap();
    db.execute("UPDATE members SET revoked_at='now' WHERE id=?",[member]).unwrap();drop(db);
    assert!(owner.cold_snapshot(&digest,deadline).unwrap().is_none());
}

#[test]
fn ordinary_spaces_recovers_only_the_original_empty_pending_tree() {
    use ordinary_spaces_owner::OrdinarySpacesOwner;
    use sha2::{Digest, Sha256};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("spaces-owner-recovery").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile).unwrap();
    let base = roots.data_dir();
    let live = base.join("spaces");
    std::fs::create_dir(&live).unwrap();
    assert!(OrdinarySpacesOwner::open(roots.clone()).is_err());
    std::fs::remove_dir(&live).unwrap();
    drop(OrdinarySpacesOwner::open(roots.clone()).unwrap());
    let bytes = std::fs::read(base.join(".ordinary-spaces-owner.json")).unwrap();
    let pending = base.join(format!(".ordinary-spaces-{:x}.pending", Sha256::digest(&bytes)));
    // The profile lease excludes path-based moves through its parent.
    // Use the same handle-relative no-replace operation as production.
    let rename = |from: &Path, to: &Path| {
        let source = &roots.handles.directories[0].file;
        let dir = open_relative_for_delete(source, from.file_name().unwrap().to_str().unwrap(), false).unwrap();
        fresh_controller::rename_leaf(&dir, None, to.file_name().unwrap().to_str().unwrap()).unwrap();
    };
    rename(&live, &pending);
    let extra = pending.join("hub").join("unexpected");
    std::fs::write(&extra, b"preserve").unwrap();
    assert!(OrdinarySpacesOwner::open(roots.clone()).is_err());
    assert_eq!(std::fs::read(&extra).unwrap(), b"preserve");
    std::fs::remove_file(extra).unwrap();
    let original = base.join("original");
    rename(&pending, &original);
    std::fs::create_dir_all(pending.join("hub")).unwrap();
    assert!(OrdinarySpacesOwner::open(roots.clone()).is_err());
    std::fs::remove_dir(pending.join("hub")).unwrap();
    std::fs::remove_dir(&pending).unwrap();
    rename(&original, &pending);
    drop(OrdinarySpacesOwner::open(roots.clone()).unwrap());
    assert!(live.join("hub").is_dir());
    assert!(!pending.exists());
    assert_eq!(std::fs::read(base.join(".ordinary-spaces-owner.json")).unwrap(), bytes);
}
