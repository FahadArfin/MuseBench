include!("closed_work_media_test.rs");
include!("closed_work_image_journal_test.rs");

#[test]
fn native_work_layout_and_text_recovery_are_independent_on_reopen() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::document_create::BlankKind;
    use serde_json::json;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("work-field-checkpoints").unwrap());
    let mut first = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    first.list("", None, None).unwrap();
    let title = "Recovery example";
    let created = first.create_fixture_blank(BlankKind::Image, title).unwrap();
    let id = &created.item_id;
    let view = first.open_written(&created, title, "image").unwrap();
    let board = view.controls.boards.unwrap();
    let key = json!(["board", board.active, "dimensions"]).to_string();
    let initial = json!({"inputs":[board.width.to_string(),board.height.to_string()],"lockedAspect":false}).to_string();
    let draft = json!({"inputs":["1400",""],"lockedAspect":true}).to_string();
    let mut layout = first.review_layout_recovery(id,0,&key,&initial).unwrap();
    let mut stale = first.review_layout_recovery(id,0,&key,&initial).unwrap();
    let mut plain = first.review_plain_recovery(id,0,"title",title).unwrap();
    layout.checkpoint(&first,&draft).unwrap();
    assert!(stale.checkpoint(&first,&initial).is_err());
    plain.checkpoint(&first,"Private draft 🧭").unwrap();
    drop(first);
    let mut reopened = OrdinaryWorkLibrary::open(profile).unwrap();
    reopened.open_written(&created,title,"image").unwrap();
    let mut layout = reopened.review_layout_recovery(id,0,&key,&initial).unwrap();
    assert_eq!(layout.restore(&reopened).unwrap(),draft);
    layout.clear(&reopened).unwrap();
    let plain = reopened.review_plain_recovery(id,0,"title",title).unwrap();
    assert_eq!(plain.restore(&reopened).unwrap(),"Private draft 🧭");
    assert!(!reopened.review_layout_recovery(id,0,&key,&initial).unwrap().occupied());
}
include!("closed_work_image_placement_test.rs");
include!("closed_work_package_test.rs");

#[test]
fn imported_slide_table_grids_survive_cold_reopen_without_original_media() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::slide_layout::{TableGrid, TableMerge};
    use serde_json::json;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("office-table-grid-cold").unwrap());
    let mut owner = OrdinaryWorkLibrary::open(profile.clone()).unwrap();
    owner.list("", None, None).unwrap();
    let table = |id: &str| json!({"id":id,"type":"table","x":60,"y":140,
        "width":320,"height":200,"rotation":0,"opacity":1,"locked":false,"hidden":false,
        "style":{},"table":{"columns":["Item","Value"],"rows":[["One","Two"]]}});
    let mut content = json!({"width":960,"height":540,"slides":[
        {"id":"hidden-slide","name":"Hidden","background":"#FFFFFF","notes":"","hidden":true,"nodes":[table("hidden-table")]},
        {"id":"visible-slide","name":"Visible","background":"#FFFFFF","notes":"","nodes":[table("visible-table")]}
    ]});
    content["slides"][1]["nodes"][0]["table"]["columns"][1] = json!("");
    let grids = vec![TableGrid { ordinal:1, columns:vec![1,3], rows:vec![2,5], merges:vec![] },
                     TableGrid { ordinal:2, columns:vec![3,1], rows:vec![4,1], merges:vec![TableMerge { row:0, col:0, width:2, height:1 }] }];
    // The reviewed-import boundary retains these exact bytes; no parser or
    // external Office process is involved in this storage fixture.
    let receipt = owner.fixture_import_reviewed_office("Grid fixture", b"PK\x03\x04synthetic", &content, &grids).unwrap();
    owner.open_written(&receipt, "Grid fixture", "slides").unwrap();
    let (read, original_loaded) = owner.fixture_read_slide_grids(&receipt.item_id, receipt.revision).unwrap();
    assert_eq!(read, grids.iter().cloned().map(Some).collect::<Vec<_>>());
    assert!(!original_loaded);
    let (copy, copy_title, copy_kind) = owner.fixture_duplicate_project(&receipt.item_id, receipt.revision, "Copied grid").unwrap();
    owner.open_written(&copy, &copy_title, &copy_kind).unwrap();
    let (read, original_loaded) = owner.fixture_read_slide_grids(&copy.item_id, copy.revision).unwrap();
    assert_eq!(read, grids.iter().cloned().map(Some).collect::<Vec<_>>());
    assert!(!original_loaded);
    drop(owner);
    let mut cold = OrdinaryWorkLibrary::open(profile).unwrap();
    cold.list("", None, None).unwrap();
    cold.open_written(&receipt, "Grid fixture", "slides").unwrap();
    let (read, original_loaded) = cold.fixture_read_slide_grids(&receipt.item_id, receipt.revision).unwrap();
    assert_eq!(read, grids.iter().cloned().map(Some).collect::<Vec<_>>());
    assert!(!original_loaded);
    cold.open_written(&copy, &copy_title, &copy_kind).unwrap();
    let (read, original_loaded) = cold.fixture_read_slide_grids(&copy.item_id, copy.revision).unwrap();
    assert_eq!(read, grids.into_iter().map(Some).collect::<Vec<_>>());
    assert!(!original_loaded);
}

#[test]
fn closed_work_layer_slide_and_caption_actions_reopen_in_original_editors() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{
        CreativeChange,
        controls::{Action, DeckAction, LayerAction},
    };
    use serde_json::Value;
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("cold-controls").unwrap());
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    let path = fixture.root.join("cold-controls");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-cold-controls.mjs");
    let original = |mode| {
        let result = std::process::Command::new("node")
            .arg(&script)
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<Value>(&result.stdout).unwrap()
    };
    let seeded = original("seed");
    for row in seeded.as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let kind = row["kind"].as_str().unwrap();
        let title = format!("Saved {kind}");
        let surface = row["surface"].as_str().unwrap_or("");
        let target = row["target"].as_str().unwrap_or("");
        let layer = |action| Action::Layer {
            surface: surface.into(),
            id: target.into(),
            action,
        };
        let deck = |action| Action::Deck {
            slide: surface.into(),
            action,
        };
        library.list("", None, None).unwrap();
        assert!(library
            .fixture_creative(id, 0, CreativeChange::Manage(&layer(LayerAction::Delete)))
            .is_err());
        let read = library.document(id, 0, 0, 0).unwrap();
        if let Some(other) = row["other"].as_str() {
            assert!(!read.controls.layers.iter().any(|l| l.id == other));
            assert!(library
                .fixture_creative(
                    id,
                    0,
                    CreativeChange::Manage(&Action::Layer {
                        surface: surface.into(),
                        id: other.into(),
                        action: LayerAction::Delete
                    })
                )
                .is_err());
        }
        let mut rev = 0;
        let mut change = |op: Action, accept: bool| {
            if kind == "video" && accept {
                let first = library.document(id, rev, 0, 0).unwrap();
                if !op.permitted(&first.controls) {
                    assert!(first.more_paragraphs);
                    library.document(id, rev, 0, 1).unwrap();
                }
            }
            let removed = matches!(
                op,
                Action::Deck {
                    action: DeckAction::Remove,
                    ..
                }
            );
            let result = library.fixture_creative(id, rev, CreativeChange::Manage(&op));
            if !accept {
                assert!(result.is_err());
                return None;
            }
            let result =
                result.unwrap_or_else(|e| panic!("{kind} {op:?} after revision {rev}: {e:?}"));
            rev += 1;
            assert_eq!(result.revision, rev);
            let retained = (kind == "slides" && !removed).then_some(surface);
            let view = library
                .open_written_selection(&result, &title, kind, retained)
                .unwrap();
            if let Some(selected) = retained {
                assert_eq!(view.slide_id.as_deref(), Some(selected));
            }
            if matches!(op, Action::AddCaption { .. }) {
                Some(library.document(id, rev, 0, 1).unwrap())
            } else {
                Some(view)
            }
        };
        if matches!(kind, "image" | "design") {
            for op in [LayerAction::Hide, LayerAction::Show, LayerAction::Lock] {
                change(layer(op), true);
            }
            change(layer(LayerAction::Delete), false);
            for op in [
                LayerAction::Unlock,
                LayerAction::Raise,
                LayerAction::Lower,
                LayerAction::Delete,
            ] {
                change(layer(op), true);
            }
        } else if kind == "motion" || kind == "slides" {
            change(layer(LayerAction::Raise), false);
            change(layer(LayerAction::Delete), true);
            if kind == "slides" {
                for op in [
                    DeckAction::Hide,
                    DeckAction::Show,
                    DeckAction::Duplicate,
                    DeckAction::Later,
                    DeckAction::Earlier,
                    DeckAction::AddTitle,
                    DeckAction::AddContent,
                    DeckAction::AddSection,
                    DeckAction::AddBlank,
                    DeckAction::Remove,
                ] {
                    change(deck(op), true);
                }
            }
        } else {
            let one = row["c1"].as_str().unwrap();
            let two = row["c2"].as_str().unwrap();
            assert_eq!(read.controls.cues.len(), 10);
            use musebench_core::work::creative_edit::controls::caption_style::Field;
            for (field,input,accepted) in [(Field::FontSize,"8.25",true),(Field::SafeArea,"21",true),
                (Field::Position,"center",true),(Field::Color,"#00aaFF",true),(Field::Background,"#00112280",true),
                (Field::Background,"black",false),(Field::SafeArea,"41",false)] {
                change(Action::CaptionStyle{id:one.into(),field,input:input.into()},accepted);
            }
            change(
                Action::Merge {
                    ids: vec![one.into(), two.into()],
                },
                false,
            );
            change(
                Action::Split {
                    id: one.into(),
                    tick: 100,
                },
                false,
            );
            let added = change(Action::AddCaption { tick: 400 }, true)
                .unwrap()
                .controls
                .cues
                .last()
                .unwrap()
                .id
                .clone();
            change(
                Action::Split {
                    id: one.into(),
                    tick: 800,
                },
                true,
            );
            change(
                Action::Start {
                    id: two.into(),
                    tick: 300,
                },
                true,
            );
            change(
                Action::End {
                    id: two.into(),
                    tick: 6500,
                },
                true,
            );
            change(
                Action::Merge {
                    ids: vec![one.into(), one.into()],
                },
                false,
            );
            change(
                Action::Merge {
                    ids: vec![two.into(), one.into()],
                },
                true,
            );
            change(Action::DeleteCue { id: added }, true);
            use musebench_core::work::captions::SubtitleImport;
            let parse=|s:&str|SubtitleImport::parse(s.into(),read.controls.timebase);
            assert!(parse("not a subtitle").is_err());
            change(Action::ImportSubtitles(parse("1\r\n00:00:00,250 --> 00:00:02,500\r\nFirst Ω\r\nsecond line").unwrap()),true);
            change(Action::ImportSubtitles(parse("WEBVTT\n\n00:00:01.500 --> 00:00:03.750\nمرحبا").unwrap()),true);
        }
    }
    drop(library);
    let check = original("verify");
    assert_eq!(check, serde_json::json!({"formats":5,"revisions":39}));
    println!("Original cold editors matched all 39 revisions and immutable source files across five creative formats.");
}

#[test]
fn selected_hidden_slide_export_holds_only_authorized_images_through_publication() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use serde_json::json;
    use std::{cell::Cell, fs::{self, OpenOptions}, io::{Cursor, Read, Seek}};

    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("hidden-slide-export").unwrap());
    let mut owner = OrdinaryWorkLibrary::open(profile).unwrap();
    owner.list("", None, None).unwrap();
    let images: Vec<_> = [11u8, 22, 33, 44].into_iter().map(|red| {
        let image = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2, 2, image::Rgba([red, 0, 0, 255])));
        let mut bytes = Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        ("png".to_owned(), bytes.into_inner())
    }).collect();
    let node = |n: usize, hidden: bool| json!({
        "id":format!("node-{n}"), "type":"image", "assetId":format!("office-image-{n}"),
        "x":0, "y":0, "width":100, "height":100, "rotation":0,
        "opacity":1, "locked":false, "hidden":hidden, "image":{}
    });
    let content = json!({"width":720,"height":405,"slides":[
        {"id":"slide-1","name":"Visible","background":"#FFFFFF","notes":"","hidden":false,
         "nodes":[node(0,false),node(1,true)]},
        {"id":"slide-2","name":"Hidden","background":"#FFFFFF","notes":"","hidden":true,
         "nodes":[node(2,false),node(3,true)]}
    ]});
    let receipt = owner.fixture_import_slides_with_images(&content, &images).unwrap();
    owner.open_written(&receipt, "Hidden media fixture", "slides").unwrap();
    let id = &receipt.item_id;
    let rev = receipt.revision;

    // The platform owns authorization and file publication. The desktop's
    // renderer separately tests actual OOXML ZIP parts for these same scopes.
    let inspect = |saved: &musebench_core::work::document_print::source::Saved, expected: &[usize]| {
        let mut actual: Vec<_> = saved.assets.values().map(|asset| {
            images.iter().position(|(_, bytes)| bytes == &asset.bytes)
                .expect("only fixture images may be passed to the renderer")
        }).collect();
        actual.sort_unstable();
        assert_eq!(actual, expected);
    };
    let output = |name: &str| OpenOptions::new().read(true).write(true).create_new(true)
        .open(fixture.root.join(name)).unwrap();
    let mut standard = output("standard.pptx");
    owner.fixture_standard_slide_export(id, rev, "2", &mut standard, |saved| {
        inspect(saved, &[2]);
        // A sentinel exercises the platform publication path. ZIP structure
        // and slide XML are covered by the desktop renderer fixture.
        Ok(b"PK\x03\x04standard fixture publication with padding".to_vec())
    }).unwrap();
    let mut editable = output("editable.pptx");
    let (_, written) = owner.export_hidden_slides(id, rev, "2", &mut editable, || true, |saved| {
        inspect(saved, &[2,3]);
        Ok(b"PK\x03\x04editable fixture publication with padding".to_vec())
    }).unwrap();
    assert_eq!(written, b"PK\x03\x04editable fixture publication with padding".len());
    editable.rewind().unwrap();
    let mut published = Vec::new();
    editable.read_to_end(&mut published).unwrap();
    assert_eq!(published, b"PK\x03\x04editable fixture publication with padding");
    let current = Cell::new(true);
    let mut cancelled = output("cancelled.pptx");
    assert!(owner.export_hidden_slides(id, rev, "2", &mut cancelled, || current.get(), |saved| {
        inspect(saved, &[2,3]);
        current.set(false);
        Ok(b"PK\x03\x04cancelled fixture publication with padding".to_vec())
    }).is_err());
    assert_eq!(cancelled.metadata().unwrap().len(), 0);
    assert!(owner.export_hidden_slides(id, rev + 1, "2", &mut cancelled, || true, |_| {
        panic!("stale revision must be rejected before rendering")
    }).is_err());
    drop(standard);
    assert_eq!(fs::read(fixture.root.join("standard.pptx")).unwrap(),
        b"PK\x03\x04standard fixture publication with padding");
}