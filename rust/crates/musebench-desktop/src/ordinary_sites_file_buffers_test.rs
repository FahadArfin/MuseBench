#[test]
fn sites_editor_preserves_two_buffers_and_replaces_a_reviewed_five_mib_file() {
    use crate::ordinary_code_view::sites::file_buffers::{Buffers, FILE_BYTES};
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let directory = fixture_directory(&repo);
    let mut bootstrap =
        LocalSitesActor::new(open_test_profile(&directory, "--new-native-data-dir"));
    bootstrap
        .request(json!({"operation":"list"}))
        .unwrap()
        .0
        .recv()
        .unwrap()
        .unwrap();
    bootstrap
        .request(json!({"operation":"create","revision":null,"title":"Unchanged neighbor"}))
        .unwrap()
        .0
        .recv()
        .unwrap()
        .unwrap();
    bootstrap.release();
    drop(bootstrap);
    let node = |mode: &str, id: &str| -> Value {
        let out = Command::new("node")
            .current_dir(&repo)
            .arg("test/fixtures/native-sites-file-buffers.mjs")
            .arg(mode)
            .arg(&directory)
            .arg(id)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    let seed = node("seed", "");
    let id = seed["id"].as_str().unwrap();
    let profile=open_test_profile(&directory, "--existing-native-data-dir");
    let mut actor=LocalSitesActor::new(profile.clone());
    let run = |params| {
        actor
            .request(params)
            .unwrap()
            .0
            .recv_timeout(Duration::from_secs(50))
            .unwrap()
    };
    let mut editor = Buffers::default();
    let open = |state: &Value, path: &str| -> Value {
        let mut q = json!({"operation":"open","id":id,"revision":state["revision"],"draftHash":state["item"]["draftHash"]});
        if path != "index.html" {
            q["file"] = json!(path);
        }
        run(q).unwrap()
    };
    let open_page = |editor: &mut Buffers, response: &Value| {
        editor.open(
            id,
            response["file"].as_str().unwrap(),
            response["text"].as_str().unwrap().to_owned(),
            response["fileSha1"].as_str().unwrap().to_owned(),
            false,
        )
    };
    let write = |state: &Value, text: String| {
        run(
            json!({"operation":"save","id":id,"revision":state["revision"],"draftHash":state["item"]["draftHash"],"file":state["file"],"text":text}),
        )
    };
    let listed = run(json!({"operation":"list"})).unwrap();
    let head = json!({"revision":listed["revision"],"item":listed["items"].as_array().unwrap().iter().find(|row|row["id"]==id).unwrap()});
    let initial = open(&head, "index.html");
    assert_eq!(initial["text"].as_str().unwrap().len(), FILE_BYTES);
    assert_eq!(initial["fileSha1"], seed["sha1"]);
    let first = open_page(&mut editor, &initial);
    assert!(first.len() < 32 * 1024 && first.contains("ORIGINAL"));
    let edited = first.replace("ORIGINAL", "REPLACED");
    let second = editor.page(&edited, true).unwrap();
    assert!(second.starts_with('q'));
    editor.park(&second).unwrap();
    let css = open(&head, "styles.css");
    let css_first = open_page(&mut editor, &css);
    editor.park(&css_first.replace("black", "teal")).unwrap();
    let reopened = open(&head, "index.html");
    let visible = open_page(&mut editor, &reopened);
    assert!(visible.contains("REPLACED"));
    assert_eq!(editor.other_dirty(), 1);
    // The ordinary Windows directory owner prevents a second Node writer from
    // renaming bundle files while it is held. A separately admitted native
    // editor publishes through the actual independent checked transaction.
    let mut other_writer=LocalSitesActor::new(profile);
    let independent=|q:Value|other_writer.request(q).unwrap().0.recv_timeout(Duration::from_secs(50)).unwrap().unwrap();
    independent(json!({"operation":"list"}));
    independent(json!({"operation":"open","id":id,"revision":head["revision"],"draftHash":head["item"]["draftHash"]}));
    let external=initial["text"].as_str().unwrap().replace("ORIGINAL","EXTERNAL");
    let changed=independent(json!({"operation":"save","id":id,"revision":head["revision"],"draftHash":head["item"]["draftHash"],"file":"index.html","text":external}));
    other_writer.release();
    drop(other_writer);
    let observed=node("changed",id);
    assert_eq!(observed["sha1"],changed["fileSha1"]);
    let full = editor.save_text(&visible, false).unwrap();
    assert_eq!(full.len(), FILE_BYTES);
    assert!(write(&reopened, full).is_err());
    let refreshed = actor
        .editor_reopen(id.into(), "index.html".into())
        .unwrap()
        .0
        .recv_timeout(Duration::from_secs(50))
        .unwrap()
        .unwrap();
    assert_eq!(refreshed["fileSha1"], changed["fileSha1"]);
    editor.park(&visible).unwrap();
    let visible = open_page(&mut editor, &refreshed);
    assert!(editor.conflict());
    assert!(editor.save_text(&visible, false).is_err());
    assert!(editor.save_text(&visible, true).is_err());
    editor.review();
    assert_eq!(editor.conflict_details().unwrap().1, changed["fileSha1"]);
    editor.move_review(true);
    assert!(editor.conflict_details().unwrap().2.starts_with('q'));
    assert!(validate_request(&json!({"operation":"save","id":id,"revision":refreshed["revision"],"draftHash":refreshed["item"]["draftHash"],"file":"index.html","text":editor.full()})).is_err());
    let saved = write(&refreshed, editor.save_text(&visible, true).unwrap()).unwrap();
    let clean = editor.open(
        id,
        "index.html",
        saved["text"].as_str().unwrap().into(),
        saved["fileSha1"].as_str().unwrap().into(),
        true,
    );
    editor.park(&clean).unwrap();
    let other = open(&saved, "styles.css");
    let restored = open_page(&mut editor, &other);
    assert_eq!(restored, "body { color: teal; }\n");
    assert!(!editor.conflict());
    let final_state = write(&other, editor.save_text(&restored, false).unwrap()).unwrap();
    let versions=run(json!({"operation":"versions","id":id,"revision":final_state["revision"],"draftHash":final_state["item"]["draftHash"]})).unwrap();
    let original = &versions["versions"][0];
    let historic=run(json!({"operation":"versionRead","id":id,"revision":versions["revision"],"draftHash":final_state["item"]["draftHash"],"versionId":original["id"],"versionHash":original["hash"],"file":"index.html"})).unwrap();
    let old = historic["text"].as_str().unwrap();
    assert_eq!(old.len(), FILE_BYTES);
    assert_eq!(
        sha1_smol::Sha1::from(old.as_bytes()).digest().to_string(),
        seed["sha1"]
    );
    actor.release();
    drop(actor);
    let verified = node("verify", id);
    assert_eq!(verified["bytes"], FILE_BYTES);
    assert_eq!(verified["version"], seed["version"]);
    assert_eq!(verified["sha1"], saved["fileSha1"]);
}
