#[test]
fn closed_work_rich_fields_reopen_in_original_editor() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{
        CreativeChange,
        controls::{
            Action,
            document::{Change, fields::Replacement},
        },
    };
    let fixture = Fixture::new();
    let path = fixture.root.join("document-fields");
    let mut library =
        OrdinaryWorkLibrary::open(Arc::new(fixture.create("document-fields").unwrap())).unwrap();
    let original = |mode| {
        let result = std::process::Command::new("node")
            .arg(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../test/fixtures/native-work-cold-document-fields.mjs"),
            )
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()
    };
    let seed = original("seed");
    let item = seed["itemId"].as_str().unwrap();
    library.list("", None, None).unwrap();
    let text = |s: &str| Replacement::Text(s.to_owned());
    let changes = [
        (
            0,
            1,
            Replacement::Rich {
                text: "Edited 🧭\nline".into(),
                marks: [false, true, true, true, false],
            },
        ),
        (
            1,
            0,
            Replacement::Rich {
                text: "Heading 界".into(),
                marks: [true, false, false, false, false],
            },
        ),
        (2, 2, text("第二")),
        (3, 2, text("Third heading")),
        (3, 31, text("Reviewed 🧭")),
        (4, 0, text("Net change")),
        (4, 3, text("Updated label")),
        (4, 2, text("-9.25")),
        (5, 0, text("One-pixel sample")),
        (2, 3, text("Original reference")),
        (2, 4, text("https://example.invalid/local-reference")),
        (2, 4, text("")),
    ];
    for (i, (block, offset, replacement)) in changes.into_iter().enumerate() {
        let rev = i as u64;
        let current = library.document(item, rev, 0, 0).unwrap();
        let controls = current.controls.document.as_ref().unwrap();
        let selected = controls.blocks[block].fields.at(offset).unwrap();
        if i == 0 {
            let fields = &controls.blocks[3].fields;
            assert!(fields.at(fields.count()).is_none());
            assert!(
                controls.blocks[2]
                    .fields
                    .at(4)
                    .unwrap()
                    .change(text("file:///not-allowed"))
                    .is_none()
            );
            let mut stale = selected.clone();
            stale.text = "mismatched".into();
            let action =
                Action::Document(Change::Field(stale.change(text("wrong revision")).unwrap()));
            assert!(!action.permitted(&current.controls));
            assert!(
                library
                    .fixture_creative(item, rev, CreativeChange::Manage(&action))
                    .is_err()
            );
        }
        let action = Action::Document(Change::Field(selected.change(replacement).unwrap()));
        assert!(action.permitted(&current.controls));
        let receipt = library
            .fixture_creative(item, rev, CreativeChange::Manage(&action))
            .unwrap_or_else(|e| panic!("field {i}: {e:?}"));
        assert_eq!(receipt.revision, rev + 1);
        library
            .open_written(&receipt, "Editable fields", "document")
            .unwrap();
        if i == 0 {
            let first = library
                .print_document_page(item, rev + 1, 0)
                .unwrap()
                .paper
                .unwrap();
            let block = &first.blocks[0];
            assert!(block.styles.iter().any(|s| {
                !s.bold
                    && s.italic
                    && s.underline
                    && s.code
                    && block
                        .text
                        .get(s.bytes.clone())
                        .is_some_and(|t| t.contains("Edited 🧭"))
            }));
        }
    }
    drop(library);
    let result = original("verify");
    assert_eq!(result["revisions"], 12);
    println!(
        "Original saved-item reader matched all 12 immutable field edits and original image bytes (SHA-256 {}).",
        result["asset"]
    );
}
