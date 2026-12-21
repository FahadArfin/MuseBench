include!("closed_work_controls_test.rs");
include!("closed_work_timeline_test.rs");
include!("closed_work_animation_test.rs");
include!("closed_work_legacy_test.rs");
include!("closed_work_layout_test.rs");
include!("closed_work_document_tools_test.rs");
include!("closed_work_document_fields_test.rs");

#[test]
fn closed_work_creative_rename_all_formats_and_edit_only_reviewed_slide_text() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::CreativeChange;
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-creative").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    let path = fixture.root.join("cold-creative");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-cold-creative.mjs");
    let original = |mode| {
        let out = std::process::Command::new("node")
            .arg(&script)
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<Value>(&out.stdout).unwrap()
    };
    let seeded = original("seed");
    for row in seeded.as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let kind = row["kind"].as_str().unwrap();
        let prior = format!("Original {kind}");
        let after = format!("Renamed {kind} 🧭");
        let change = || CreativeChange::Rename {
            before: &prior,
            after: &after,
        };
        library.list("", None, None).unwrap();
        assert!(library.fixture_creative(id, 0, change()).is_err());
        let read = library.document(id, 0, 0, 0).unwrap();
        assert_eq!(read.title, prior);
        assert_eq!(
            read.text,
            row["text"].as_str().unwrap(),
            "{kind} original preview"
        );
        let result = library.fixture_creative(id, 0, change()).unwrap();
        assert_eq!(result.revision, 1);
        let hash = row["sha"].as_str().unwrap();
        let folder = path.join(format!(
            "source-data/work/documents/{:x}/snapshots",
            Sha256::digest(id)
        ));
        let initial = fs::read(folder.join(format!("r0-{hash}.json"))).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(initial)), hash);
        if let Some(cue) = row["caption"].as_str() {
            library.list("", None, None).unwrap();
            let read = library.document(id, 1, 0, 0).unwrap();
            assert_eq!(read.editable[0].block_id, cue);
            let edit = CreativeChange::Caption {
                id: cue,
                before: "Original\ncaption 🧭",
                after: "Caption line one\nSecond café",
            };
            assert_eq!(library.fixture_creative(id, 1, edit).unwrap().revision, 2);
            library.list("", None, None).unwrap();
            assert!(library.fixture_export_subtitles(id, 2, "srt").is_err());
            library.document(id, 2, 0, 0).unwrap();
            assert!(library.fixture_export_subtitles(id, 1, "srt").is_err());
            assert!(library.fixture_export_subtitles(id, 2, "txt").is_err());
            for format in ["srt", "vtt"] {
                let (output, bytes, warnings) = library.fixture_export_subtitles(id, 2, format).unwrap();
                let saved = fs::read(output).unwrap();
                assert_eq!(saved.len(), bytes);
                let copy = fixture.root.join(format!("captions-copy.{format}"));
                let mut file = fs::OpenOptions::new().read(true).write(true).create_new(true).open(&copy).unwrap();
                assert!(library.save_subtitle_copy(id, 1, format, &mut file, || true).is_err());
                assert!(library.save_subtitle_copy(id, 2, format, &mut file, || false).is_err());
                assert_eq!(file.metadata().unwrap().len(), 0);
                let receipt = library.save_subtitle_copy(id, 2, format, &mut file, || true).unwrap();
                assert_eq!(receipt, (bytes, warnings.clone()));
                assert!(library.save_subtitle_copy(id, 2, format, &mut file, || true).is_err());
                drop(file);
                assert_eq!(fs::read(copy).unwrap(), saved);
                assert!(warnings.is_empty());
                println!("native {format} saved {bytes} bytes sha256 {:x}", Sha256::digest(&saved));
            }
        }
        if let Some(surface) = row["surface"].as_str() {
            library.list("", None, None).unwrap();
            let read = library.document(id, 1, 0, 0).unwrap();
            let object = row["node"].as_str().unwrap();
            assert!(read.notes.is_none());
            assert!(read
                .editable
                .iter()
                .any(|e| e.block_id == object && e.surface_id.as_deref() == Some(surface)));
            let change = |slide, node| CreativeChange::ObjectText {
                surface: slide,
                node,
                before: row["before"].as_str().unwrap(),
                after: "Final creative 界\nSecond line\t🧭",
            };
            if kind == "slides" {
                let slide = surface;
                for (slide, node) in [
                    (slide, row["locked"].as_str().unwrap()),
                    (slide, row["hidden"].as_str().unwrap()),
                    (row["other"].as_str().unwrap(), object),
                ] {
                    assert!(library
                        .fixture_creative(id, 1, change(slide, node))
                        .is_err());
                }
                library.document(id, 1, 1, 0).unwrap();
                assert!(library
                    .fixture_creative(id, 1, change(slide, object))
                    .is_err());
                library.document(id, 1, 0, 0).unwrap();
            }
            let receipt = library
                .fixture_creative(id, 1, change(surface, object))
                .unwrap();
            assert_eq!(receipt.revision, 2);
            println!(
                "{kind} multiline native revision 2 sha256 {}",
                receipt.sha256
            );
            if kind == "slides" {
                library.list("", None, None).unwrap();
                library.document(id, 2, 0, 0).unwrap();
                let edit = || CreativeChange::Notes {
                    slide: surface,
                    before: "Private speaker notes remain separate.",
                    after: "Speaker\nnotes with tab\t界",
                };
                assert!(library.fixture_creative(id, 2, edit()).is_err());
                assert!(library
                    .speaker_notes(id, 2, row["other"].as_str().unwrap())
                    .is_err());
                let notes = library.speaker_notes(id, 2, surface).unwrap();
                assert_eq!(
                    notes.notes.as_deref(),
                    Some("Private speaker notes remain separate.")
                );
                let receipt = library.fixture_creative(id, 2, edit()).unwrap();
                assert_eq!(receipt.revision, 3);
                println!("speaker notes native revision 3 sha256 {}", receipt.sha256);
            }
        }
    }
    drop(library);
    assert_eq!(
        original("verify"),
        serde_json::json!({"renamed":6,"textEdited":4,"notesEdited":1,"captionEdited":1})
    );
}

include!("closed_work_send_test.rs");
