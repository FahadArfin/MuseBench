#[test]
fn reviewed_images_place_in_all_five_original_editors_and_reopen() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{
        image_placement::{Place, Target},
        CreativeChange,
    };
    let fixture = Fixture::new();
    let mut library =
        OrdinaryWorkLibrary::open(Arc::new(fixture.create("cold-image-placement").unwrap()))
            .unwrap();
    let root = fixture.root.join("cold-image-placement");
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-image-placement.mjs");
    let original = |mode: &str| {
        let r = std::process::Command::new("node")
            .arg(&script)
            .arg(&root)
            .arg(mode)
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        serde_json::from_slice::<serde_json::Value>(&r.stdout).unwrap()
    };
    let seed = original("seed");
    let select = |i: usize| File::open(root.join(seed["names"][i].as_str().unwrap())).unwrap();
    for project in seed["projects"].as_array().unwrap() {
        let id = project["id"].as_str().unwrap();
        let kind = project["kind"].as_str().unwrap();
        let title = project["title"].as_str().unwrap();
        library.list("", None, None).unwrap();
        library.document(id, 0, 0, 0).unwrap();
        let first = library.fixture_import(id, 0, select(0), None).unwrap();
        let doc = library.open_written(&first, title, kind).unwrap();
        let source = library.list_managed_assets(id, 1).unwrap().remove(0);
        let target = if kind == "document" {
            Target::DocumentAfter(
                doc.controls
                    .document
                    .as_ref()
                    .unwrap()
                    .blocks
                    .first()
                    .map(|b| b.id.clone()),
            )
        } else {
            Target::Scene(doc.insert_targets[0].id.clone())
        };
        let place = Place {
            asset: source.id.clone(),
            hash: source.hash.clone(),
            target,
        };
        let mut stale = place.clone();
        stale.hash = "0".repeat(64);
        assert!(library
            .fixture_creative(id, 1, CreativeChange::PlaceImage(&stale))
            .is_err());
        let placed = library
            .fixture_creative(id, 1, CreativeChange::PlaceImage(&place))
            .unwrap();
        let doc = library.open_written(&placed, title, kind).unwrap();
        if matches!(kind, "design" | "image") {
            use musebench_core::work::creative_edit::controls::{
                image_adjustments::{Change, Settings},
                Action, LayerAction,
            };
            let layer = doc
                .controls
                .layers
                .iter()
                .find(|l| l.image.is_some())
                .unwrap();
            let node = layer.id.clone();
            let surface = layer.surface.clone();
            let mut settings = Settings {
                numbers: [12.5, 25., 50., 50., -0.2, 1.4, 0.7],
                flip_x: true,
                flip_y: false,
                cover: true,
                mask: 2,
            };
            let action = |change| Action::Image {
                surface: surface.clone(),
                id: node.clone(),
                change,
            };
            let mut invalid = settings.clone();
            invalid.numbers[2] = 100.;
            assert!(!action(Change::Set(invalid)).permitted(&doc.controls));
            let mut invalid = settings.clone();
            invalid.numbers[4] = f64::NAN;
            assert!(!action(Change::Set(invalid)).permitted(&doc.controls));
            assert!(library
                .fixture_creative(
                    id,
                    2,
                    CreativeChange::Manage(&Action::Image {
                        surface: "not-active".into(),
                        id: node.clone(),
                        change: Change::Set(settings.clone())
                    })
                )
                .is_err());
            for revision in 3..=5 {
                let change = if revision == 5 {
                    Change::Reset
                } else {
                    if revision == 4 {
                        settings.flip_x = false;
                        settings.flip_y = true;
                        settings.cover = false;
                        settings.mask = 1;
                    }
                    Change::Set(settings.clone())
                };
                let saved = library
                    .fixture_creative(id, revision - 1, CreativeChange::Manage(&action(change)))
                    .unwrap();
                let read = library.open_written(&saved, title, kind).unwrap();
                let actual = read
                    .controls
                    .layers
                    .iter()
                    .find(|l| l.id == node)
                    .unwrap()
                    .image
                    .as_ref()
                    .unwrap();
                let expected = if revision == 5 {
                    Settings::default()
                } else {
                    settings.clone()
                };
                assert_eq!(actual, &expected);
            }
            assert!(library
                .fixture_creative(
                    id,
                    4,
                    CreativeChange::Manage(&action(Change::Set(settings.clone())))
                )
                .is_err());
            assert!(library
                .fixture_creative(id, 5, CreativeChange::Manage(&action(Change::Reset)))
                .is_err());
            let lock = Action::Layer {
                surface: surface.clone(),
                id: node.clone(),
                action: LayerAction::Lock,
            };
            let locked = library
                .fixture_creative(id, 5, CreativeChange::Manage(&lock))
                .unwrap();
            let read = library.open_written(&locked, title, kind).unwrap();
            assert!(!action(Change::Set(settings.clone())).permitted(&read.controls));
            assert!(library
                .fixture_creative(
                    id,
                    6,
                    CreativeChange::Manage(&action(Change::Set(settings)))
                )
                .is_err());
        }
        if kind == "document" {
            let block = doc
                .controls
                .document
                .as_ref()
                .unwrap()
                .blocks
                .iter()
                .find(|b| b.kind == "image")
                .unwrap()
                .id
                .clone();
            let second = library.fixture_import(id, 2, select(1), None).unwrap();
            library.open_written(&second, title, kind).unwrap();
            let other = library
                .list_managed_assets(id, 3)
                .unwrap()
                .into_iter()
                .find(|a| a.id != source.id)
                .unwrap();
            assert!(!other.insert_first_document_image);
            let change = Place {
                asset: other.id,
                hash: other.hash,
                target: Target::ChangeBlock(block),
            };
            assert_eq!(
                library
                    .fixture_creative(id, 3, CreativeChange::PlaceImage(&change))
                    .unwrap()
                    .revision,
                4
            );
        }
    }
    drop(library);
    println!(
        "Original projects and source digests: {}",
        original("verify")
    );
}
