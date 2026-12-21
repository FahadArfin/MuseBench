#[test]
fn work_rich_recovery_reopens_exact_revision_and_preserves_conflicting_checkpoint() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{
        CreativeChange, controls::{Action, document::{Change, fields::rich::Draft}},
    };
    let fixture = Fixture::new();
    let path = fixture.root.join("document-tools");
    let profile = Arc::new(fixture.create("document-tools").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    let seed = std::process::Command::new("node")
        .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../test/fixtures/native-work-cold-document-tools.mjs"))
        .arg(&path).arg("seed").output().unwrap();
    assert!(seed.status.success());
    let data: serde_json::Value = serde_json::from_slice(&seed.stdout).unwrap();
    let item = data["itemId"].as_str().unwrap();
    let heading = data["heading"].as_str().unwrap();
    let para = data["para"].as_str().unwrap();
    library.list("", None, None).unwrap();
    let doc = library.document(item, 0, 0, 0).unwrap();
    let mut draft = Draft::open(&doc.controls.document.as_ref().unwrap().blocks[1].fields).unwrap();
    let mut first = library.review_rich_recovery(item, 0, heading).unwrap();
    let mut stale = library.review_rich_recovery(item, 0, heading).unwrap();
    let text = "Unpublished 🧭 draft";
    draft.input(text, text.len()).unwrap();
    assert!(first.checkpoint(&library, &draft, "Label", "").unwrap());
    assert!(stale.checkpoint(&library, &draft, "", "").is_err());
    let slot = path.join("source-data/dictation-recovery-v1.json");
    assert!(!std::fs::read_to_string(&slot).unwrap().contains("Unpublished"));
    drop(library);
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    library.list("", None, None).unwrap();
    library.document(item, 0, 0, 0).unwrap();
    let other = library.review_rich_recovery(item, 0, para).unwrap();
    assert!(other.other_source());
    assert!(other.restore(&library).is_err());
    let mut reopened = library.review_rich_recovery(item, 0, heading).unwrap();
    let (restored, label, url) = reopened.restore(&library).unwrap();
    assert_eq!(restored.text(), text);
    assert_eq!(label, "Label");
    reopened.checkpoint(&library, &restored, "Updated", "").unwrap();
    assert!(first.clear(&library).is_err());
    let action = Action::Document(Change::Rich(restored.edit(&label, &url).unwrap()));
    let saved = library.fixture_creative(item, 0, CreativeChange::Manage(&action)).unwrap();
    library.open_written(&saved, "Print document 界", "document").unwrap();
    assert!(reopened.restore(&library).is_err());
    reopened.clear(&library).unwrap();
    assert!(!std::fs::read_to_string(slot).unwrap().contains("native-work-rich-v1"));
}

#[test]
fn closed_work_structured_blocks_and_pagination_reopen_in_original_editor() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::{
        json::js_stringify,
        blocks::pagination::paginate,
        creative_edit::{
            CreativeChange,
            controls::{
                Action,
                document::{Change, Insert},
            },
        },
    };
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    let fixture = Fixture::new();
    let path = fixture.root.join("document-tools");
    let mut library =
        OrdinaryWorkLibrary::open(Arc::new(fixture.create("document-tools").unwrap())).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-cold-document-tools.mjs");
    let original = |mode| {
        let r = std::process::Command::new("node")
            .arg(&script)
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        serde_json::from_slice::<Value>(&r.stdout).unwrap()
    };
    let seed = original("seed");
    let item = seed["itemId"].as_str().unwrap();
    let lookup = |key: &str| seed[key].as_str().unwrap().to_owned();
    let pages = paginate(&seed["data"]).unwrap();
    assert_eq!(
        format!(
            "{:x}",
            Sha256::digest(js_stringify(&pages).unwrap().as_bytes())
        ),
        seed["pageHash"]
    );
    let n = seed["pages"].as_u64().unwrap() as usize;
    library.list("", None, None).unwrap();
    assert!(library.print_document_page(item, 0, 0).is_err());
    library.document(item, 0, 0, 0).unwrap();
    assert!(library.print_document_page(item, 0, n - 1).is_err());
    let first = library
        .print_document_page(item, 0, 0)
        .unwrap()
        .paper
        .unwrap();
    assert_eq!((first.pages, first.width, first.height), (n, 390., 320.));
    assert!(first.blocks.iter().any(|b| b.text.contains("Unicode 🧭")));
    let last = library
        .print_document_page(item, 0, n - 1)
        .unwrap()
        .paper
        .unwrap();
    assert_eq!(last.header, "Private header");
    assert_eq!(last.footer, "Private footer");
    assert_eq!(last.number, n);
    let mut actions = vec![
        Change::Heading(lookup("heading"), 4),
        Change::Numbered(lookup("list"), true),
        Change::ListItem(lookup("list")),
        Change::TableRow(lookup("table")),
        Change::TableColumn(lookup("table")),
        Change::ChartType(lookup("chart"), true),
    ];
    actions.extend(Insert::ALL.into_iter().map(|kind| Change::Insert {
        after: Some(lookup("para")),
        kind,
    }));
    actions.push(Change::Delete(lookup("br")));
    let mut rev = 0;
    for change in actions {
        let action = Action::Document(change);
        let mut current = library.document(item, rev, 0, 0).unwrap();
        let mut p = 0;
        while !action.permitted(&current.controls) {
            assert!(current.more_paragraphs);
            p += 1;
            current = library.document(item, rev, 0, p).unwrap();
        }
        let saved = library
            .fixture_creative(item, rev, CreativeChange::Manage(&action))
            .unwrap_or_else(|err| panic!("{rev} {action:?} {err:?}"));
        rev += 1;
        assert_eq!(saved.revision, rev);
        library
            .open_written(&saved, "Print document 界", "document")
            .unwrap();
    }
    drop(library);
    assert_eq!(original("verify")["revision"], 13);
    println!(
        "Original reader matched all 13 immutable block edits. Rust and original pagination matched on {n} pages containing mixed marked Unicode runs, a long table, list, chart and explicit break."
    );
}
