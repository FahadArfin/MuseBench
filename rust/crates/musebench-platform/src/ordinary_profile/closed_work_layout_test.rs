#[test]
fn closed_work_layout_reopens_three_original_editors() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{
        controls::{
            layout::{BoardChange, Geometry},
            Action,
        },
        CreativeChange,
    };
    use serde_json::Value;
    let fixture = Fixture::new();
    let path = fixture.root.join("cold-layout");
    let mut library =
        OrdinaryWorkLibrary::open(Arc::new(fixture.create("cold-layout").unwrap())).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-cold-controls.mjs");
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
    for row in original("seed-layout").as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let kind = row["kind"].as_str().unwrap();
        let title = format!("Saved {kind}");
        let from = row["surface"].as_str().unwrap();
        let node = row["target"].as_str().unwrap();
        library.list("", None, None).unwrap();
        let mut page = library.document(id, 0, 0, 0).unwrap();
        let mut rev = 0;
        let values = Geometry([14.25, -33.5, 501., 150.75, 22.5, 0.8]);
        assert!(library
            .fixture_creative(
                id,
                0,
                CreativeChange::Manage(&Action::Geometry {
                    surface: from.into(),
                    id: "non-issued".into(),
                    values: values.clone()
                })
            )
            .is_err());
        let mut op = Action::Geometry {
            surface: from.into(),
            id: node.into(),
            values,
        };
        for next in [
            Some(BoardChange::Duplicate),
            Some(BoardChange::Resize(320, 240)),
            Some(BoardChange::Rename("Cover variation".into())),
            Some(BoardChange::Background("#127ba4".into())),
            Some(BoardChange::SafeArea(12.5)),
            Some(BoardChange::Resize(794, 1123)),
            Some(BoardChange::Background("transparent".into())),
            Some(BoardChange::Add),
            Some(BoardChange::Select(from.into())),
            Some(BoardChange::Remove),
            None,
        ] {
            assert!(op.permitted(&page.controls), "{kind} {op:?}");
            let saved = library
                .fixture_creative(id, rev, CreativeChange::Manage(&op))
                .unwrap_or_else(|e| panic!("{kind} {op:?} {e:?}"));
            rev += 1;
            assert_eq!(saved.revision, rev);
            page = library
                .open_written_selection(
                    &saved,
                    &title,
                    kind,
                    if kind == "slides" { Some(from) } else { None },
                )
                .unwrap();
            let (Some(boards), Some(change)) = (&page.controls.boards, next) else {
                break;
            };
            op = Action::Board {
                surface: boards.active.clone(),
                change,
            };
        }
    }
    drop(library);
    assert_eq!(
        original("verify-layout"),
        serde_json::json!({"formats":3,"revisions":23})
    );
    println!(
        "Original image, design and slides exactly recovered 23 geometry and artboard revisions including duplicated IDs, margins and untouched siblings."
    );
}

#[test]
fn closed_work_alignment_reopens_original_across_layer_pages() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{
        controls::{layout::Alignment, Action},
        CreativeChange,
    };
    use serde_json::Value;
    let fixture = Fixture::new();
    let path = fixture.root.join("cold-alignment");
    let mut library =
        OrdinaryWorkLibrary::open(Arc::new(fixture.create("cold-alignment").unwrap())).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-cold-controls.mjs");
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
    for row in original("seed-alignment").as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let kind = row["kind"].as_str().unwrap();
        let surface = row["surface"].as_str().unwrap();
        let ids: Vec<String> = serde_json::from_value(row["ids"].clone()).unwrap();
        assert!(ids.len() > 10);
        library.list("", None, None).unwrap();
        let mut page = library.document(id, 0, 0, 0).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        for index in 0..3 {
            page = library.document(id, 0, 0, index).unwrap();
            seen.extend(page.controls.layers.iter().map(|l| l.id.clone()));
        }
        assert!(ids.iter().all(|id| seen.contains(id)));
        assert!(ids
            .iter()
            .any(|id| !page.controls.layers.iter().any(|l| l.id == *id)));
        let build = |surface: &str, ids: Vec<String>, mode: &str| {
            Action::Align(Alignment {
                surface: surface.into(),
                ids,
                mode: mode.into(),
            })
        };
        for invalid in [
            build(surface, vec![ids[1].clone(); 2], "left"),
            build(surface, vec!["missing".into(), ids[1].clone()], "left"),
            build("other", ids.clone(), "left"),
            build(surface, vec![ids[0].clone(), ids[1].clone()], "left"),
            build(surface, ids.clone(), "unknown"),
        ] {
            assert!(!invalid.permitted(&page.controls));
            assert!(library
                .fixture_creative(id, 0, CreativeChange::Manage(&invalid))
                .is_err());
        }
        for (rev, mode) in [
            "left",
            "left",
            "right",
            "center",
            "top",
            "middle",
            "bottom",
            "distribute-x",
            "distribute-y",
        ]
        .into_iter()
        .enumerate()
        {
            let op = build(surface, ids.clone(), mode);
            assert!(op.permitted(&page.controls));
            if rev > 0 {
                assert!(library
                    .fixture_creative(id, rev as u64 - 1, CreativeChange::Manage(&op))
                    .is_err());
            }
            let saved = library
                .fixture_creative(id, rev as u64, CreativeChange::Manage(&op))
                .unwrap();
            assert_eq!(saved.revision, rev as u64 + 1);
            page = library
                .open_written_selection(&saved, &format!("Saved {kind}"), kind, None)
                .unwrap();
        }
    }
    drop(library);
    assert_eq!(
        original("verify-alignment"),
        serde_json::json!({"formats":2,"revisions":18})
    );
}

#[test]
fn closed_work_selection_reopens_original_groups_and_copies() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{
        controls::{
            layout::{SelectedLayers, SelectionAction},
            Action,
        },
        CreativeChange,
    };
    use serde_json::Value;
    let fixture = Fixture::new();
    let path = fixture.root.join("cold-selection");
    let mut library =
        OrdinaryWorkLibrary::open(Arc::new(fixture.create("cold-selection").unwrap())).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-cold-controls.mjs");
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
    for row in original("seed-selection").as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let kind = row["kind"].as_str().unwrap();
        let surface = row["surface"].as_str().unwrap();
        let mut ids: Vec<String> = serde_json::from_value(row["ids"].clone()).unwrap();
        ids.reverse();
        assert!(ids.len() > 10);
        library.list("", None, None).unwrap();
        let mut page = library.document(id, 0, 0, 0).unwrap();
        for index in 1..3 {
            page = library.document(id, 0, 0, index).unwrap();
        }
        assert!(ids
            .iter()
            .any(|id| !page.controls.layers.iter().any(|l| &l.id == id)));
        let build = |surface: &str, ids: Vec<String>, operation| {
            Action::Selected(SelectedLayers {
                surface: surface.into(),
                ids,
                operation,
            })
        };
        for operation in [
            SelectionAction::Group,
            SelectionAction::Ungroup,
            SelectionAction::Duplicate,
            SelectionAction::Delete,
        ] {
            for bad in [
                build(surface, vec![], operation),
                build(surface, vec![ids[0].clone(); 2], operation),
                build("foreign", ids.clone(), operation),
                build(surface, vec!["missing".into()], operation),
            ] {
                assert!(!bad.permitted(&page.controls));
                assert!(library
                    .fixture_creative(id, 0, CreativeChange::Manage(&bad))
                    .is_err());
            }
        }
        let mut full = page.controls.clone();
        full.boards.as_mut().unwrap().active_nodes = 2000;
        assert!(!build(surface, ids.clone(), SelectionAction::Duplicate).permitted(&full));
        for (rev, operation) in [
            SelectionAction::Group,
            SelectionAction::Duplicate,
            SelectionAction::Ungroup,
            SelectionAction::Group,
            SelectionAction::Delete,
        ]
        .into_iter()
        .enumerate()
        {
            let action = build(surface, ids.clone(), operation);
            assert!(action.permitted(&page.controls));
            assert_eq!(
                action.id_count(&page.controls),
                match operation {
                    SelectionAction::Group => 1,
                    SelectionAction::Duplicate => ids.len(),
                    _ => 0,
                }
            );
            if rev > 0 {
                assert!(library
                    .fixture_creative(id, rev as u64 - 1, CreativeChange::Manage(&action))
                    .is_err());
            }
            let saved = library
                .fixture_creative(id, rev as u64, CreativeChange::Manage(&action))
                .unwrap();
            assert_eq!(saved.revision, rev as u64 + 1);
            page = library
                .open_written_selection(&saved, &format!("Saved {kind}"), kind, None)
                .unwrap();
        }
        // Deleted IDs cannot be reused; the selected locked original remains.
        assert!(!build(surface, ids.clone(), SelectionAction::Duplicate).permitted(&page.controls));
        assert_eq!(page.controls.boards.as_ref().unwrap().active_nodes, 25);
    }
    drop(library);
    assert_eq!(
        original("verify-selection"),
        serde_json::json!({"formats":2,"revisions":10})
    );
}

#[test]
fn closed_work_transform_reopens_original_canvas_selection() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::creative_edit::{
        controls::{layout::{TransformSelection, SelectedLayers, SelectionAction}, Action},
        CreativeChange,
    };
    use serde_json::Value;
    let fixture = Fixture::new();
    let path = fixture.root.join("cold-transform");
    let mut library =
        OrdinaryWorkLibrary::open(Arc::new(fixture.create("cold-transform").unwrap())).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-cold-controls.mjs");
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
    for row in original("seed-transform").as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let kind = row["kind"].as_str().unwrap();
        let surface = row["surface"].as_str().unwrap();
        let ids: Vec<String> = serde_json::from_value(row["ids"].clone()).unwrap();
        library.list("", None, None).unwrap();
        let mut page = library.document(id, 0, 0, 0).unwrap();
        if kind=="slides" {
            page=library.document(id,0,1,0).unwrap();
            assert_eq!(page.slide_id.as_deref(),Some(surface));
            assert!(page.controls.boards.is_none());
            let canvas=page.controls.canvas().unwrap();
            assert_eq!((canvas.width,canvas.height),(row["width"].as_f64().unwrap(),row["height"].as_f64().unwrap()));
        }
        {
            let hit=&page.controls.canvas().unwrap().hit_layers;
        let text=&hit[23];
        assert!(text.text_page.is_some_and(|i|i>0));
        assert!(page.editable.iter().all(|p|p.block_id!=text.id));
        assert!(library.canvas_text_layer(id,0,&hit[0].id).is_err());
        assert!(library.canvas_text_layer(id,0,&hit[22].id).is_err());
        assert!(library.canvas_text_layer(id,1,&text.id).is_err());
        let picked=library.canvas_text_layer(id,0,&text.id).unwrap();
        assert!(picked.editable.iter().any(|p|p.block_id==text.id && p.text=="Layer 23" && p.surface_id.as_deref()==Some(surface)));
        }
        for i in 1..3 {
            page = library.document(id, 0, page.text_page, i).unwrap();
        }
        let boards = page.controls.canvas().unwrap();
        let hit = &boards.hit_layers;
        assert_eq!(hit.len(), 24);
        assert!(hit[0].locked);
        assert!(hit[22].hidden);
        assert_eq!(hit[2].x, 79.);
        assert_eq!(hit[2].width, 45.);
        let all: Vec<_> = hit.iter().map(|l| l.id.clone()).collect();
        assert_eq!(
            boards.pick_selection(&[], Some(&hit[1].id), false).unwrap(),
            all
        );
        assert_eq!(
            boards.pick_selection(&ids, Some(&ids[1]), false).unwrap(),
            ids
        );
        let lone = vec![hit[1].id.clone()];
        let added = vec![hit[1].id.clone(), hit[2].id.clone()];
        assert_eq!(
            boards
                .pick_selection(&lone, Some(&hit[2].id), true)
                .unwrap(),
            added
        );
        assert_eq!(
            boards
                .pick_selection(&lone, Some(&hit[0].id), false)
                .unwrap(),
            lone
        );
        assert_eq!(
            boards
                .pick_selection(&lone, Some(&hit[22].id), false)
                .unwrap(),
            lone
        );
        assert!(boards.pick_selection(&lone, None, true).unwrap().is_empty());
        assert!(boards
            .pick_selection(&["foreign".into()], Some(&hit[1].id), false)
            .is_none());
        assert!(boards
            .pick_selection(&lone, Some("foreign"), false)
            .is_none());
        let build = |dx, dy, sx, sy, rotation| TransformSelection {
            surface: surface.into(),
            ids: ids.clone(),
            dx,
            dy,
            scale_x: sx,
            scale_y: sy,
            rotation,
        };
        if let Some(sibling)=row["otherSurface"].as_str(){
            let mut bad=build(1.,0.,1.,1.,0.);bad.surface=sibling.into();
            let action=Action::Transform(bad);assert!(!action.permitted(&page.controls));
            assert!(library.fixture_creative(id,0,CreativeChange::Manage(&action)).is_err());
        }
        for bad in [
            build(f64::NAN, 0., 1., 1., 0.),
            build(0., 0., 0., 1., 0.),
            build(0., 0., 1., -1., 0.),
            build(0., 0., 1., 1., f64::INFINITY),
        ] {
            let action = Action::Transform(bad);
            assert!(!action.permitted(&page.controls));
            assert!(library
                .fixture_creative(id, 0, CreativeChange::Manage(&action))
                .is_err());
        }
        for invalid_ids in [vec![], vec!["foreign".into()], vec![ids[0].clone(); 2]] {
            let mut bad = build(1., 0., 1., 1., 0.);
            bad.ids = invalid_ids;
            assert!(!Action::Transform(bad).permitted(&page.controls));
        }
        let mut bad = build(1., 0., 1., 1., 0.);
        bad.surface = "foreign".into();
        assert!(!Action::Transform(bad).permitted(&page.controls));
        for (rev, values) in [
            (7.5, -13.25, 1., 1., 0.),
            (0., 0., 1.25, 0.75, 0.),
            (0., 0., 1., 1., 90.),
            (-3.25, 8., 0.9, 1.1, -30.),
        ]
        .into_iter()
        .enumerate()
        {
            let action = Action::Transform(build(values.0, values.1, values.2, values.3, values.4));
            assert!(action.permitted(&page.controls));
            if rev > 0 {
                assert!(library
                    .fixture_creative(id, rev as u64 - 1, CreativeChange::Manage(&action))
                    .is_err());
            }
            let saved = library
                .fixture_creative(id, rev as u64, CreativeChange::Manage(&action))
                .unwrap();
            assert_eq!(saved.revision, rev as u64 + 1);
            page = library
                .open_written_selection(&saved, &format!("Saved {kind}"), kind, (kind=="slides").then_some(surface))
                .unwrap();
            assert_eq!(page.controls.canvas().unwrap().active,surface);
            if kind=="slides" {assert_eq!(page.slide_id.as_deref(),Some(surface));assert!(page.controls.boards.is_none());}
        }
        if kind == "slides" {
            for operation in [SelectionAction::Group, SelectionAction::Ungroup, SelectionAction::Duplicate] {
                let action=Action::Selected(SelectedLayers {surface:surface.into(),ids:ids.clone(),operation});
                assert!(!action.permitted(&page.controls));
                assert!(library.fixture_creative(id,4,CreativeChange::Manage(&action)).is_err());
            }
            let action=Action::Selected(SelectedLayers {surface:surface.into(),ids:ids.clone(),operation:SelectionAction::Delete});
            assert!(action.permitted(&page.controls));
            assert!(library.fixture_creative(id,3,CreativeChange::Manage(&action)).is_err());
            let saved=library.fixture_creative(id,4,CreativeChange::Manage(&action)).unwrap();
            assert_eq!(saved.revision,5);
            page=library.open_written_selection(&saved,"Saved slides",kind,Some(surface)).unwrap();
            let canvas=page.controls.canvas().unwrap();
            assert_eq!(canvas.active,surface);
            assert_eq!(canvas.hit_layers.len(),24-(ids.len()-1));
            assert!(canvas.hit_layers.iter().any(|n| n.id==ids[0] && n.locked));
            assert!(canvas.hit_layers.iter().all(|n| n.locked || !ids.contains(&n.id)));
        }
    }
    drop(library);
    assert_eq!(
        original("verify-transform"),
        serde_json::json!({"formats":3,"revisions":13})
    );
}
