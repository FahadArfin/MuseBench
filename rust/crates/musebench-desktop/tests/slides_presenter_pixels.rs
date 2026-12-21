//! Actual source-owned audience raster branch, without opening a display or WebView.
#[path = "../src/work_scene_shapes.rs"]
mod shapes;
use musebench_core::work::slide_presenter::Viewport;
use musebench_platform::{
    ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
    ordinary_profile::{OrdinaryProfile, OrdinaryWorkLibrary, WorkSaveError},
    process::OrdinaryWorker,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};
#[test]
fn original_slide_shapes_render_at_full_hd_and_4k_without_private_content() {
    let target = fs::canonicalize(std::env::var_os("CARGO_TARGET_DIR").unwrap()).unwrap();
    let text = target.to_str().unwrap();
    let target = Path::new(text.strip_prefix(r"\\?\").unwrap_or(text));
    let mut token = [0; 16];
    getrandom::fill(&mut token).unwrap();
    let root = target.join(format!(
        "work-presenter-{}",
        token.iter().map(|v| format!("{v:02x}")).collect::<String>()
    ));
    fs::create_dir(&root).unwrap();
    let path = root.join("profile");
    let intent = OrdinaryLaunchIntent::parse(
        &[
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            path.to_str().unwrap().into(),
        ],
        UnverifiedOwnerClaim {
            generation: Some("audience-pixels"),
            capability: Some(&"a".repeat(64)),
        },
    )
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    OrdinaryWorker::initialize_new_workspace(profile.clone()).unwrap();
    let original = |mode| {
        let output = Command::new("node")
            .arg(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../test/fixtures/native-work-presenter.mjs"),
            )
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let oracle = original("seed");
    let id = oracle["itemId"].as_str().unwrap();
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    library.list("", None, None).unwrap();
    library.document(id, 0, 0, 0).unwrap();
    let deck = library.presenter_deck(id, 0, 2, || true).unwrap();
    for (w, h) in [(0, 1080), (1920, 0), (8192, 2160), (4096, 4096)] {
        assert!(Viewport::new(w, h).is_err());
    }
    assert_eq!(
        Viewport::new(2160, 3840).unwrap().fit(720., 405.).unwrap(),
        (2160, 1215)
    );
    assert!(Viewport::new(1920, 1080)
        .unwrap()
        .fit(f64::NAN, 405.)
        .is_err());
    let source: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("original.json")).unwrap()).unwrap();
    assert!(Viewport::new(1920, 1080)
        .unwrap()
        .board(&source, &deck.current().id)
        .is_err());
    let mut results = Vec::new();
    for (w, h) in [(1920, 1080), (3840, 2160)] {
        let viewport = Viewport::new(w, h).unwrap();
        let frame = library
            .presenter_audience_frame(
                &deck,
                2,
                viewport,
                || true,
                |saved, slide, viewport| {
                    assert!(!saved.document.to_string().contains("PRIVATE"));
                    assert_eq!(
                        saved.document["data"]["slides"].as_array().unwrap().len(),
                        1
                    );
                    assert_eq!(
                        saved.document["data"]["slides"][0]["nodes"]
                            .as_array()
                            .unwrap()
                            .len(),
                        1
                    );
                    assert!(saved.assets.is_empty());
                    let board = viewport.board(&saved.document, slide).unwrap();
                    shapes::render(&board, &|| true, Some(viewport))
                        .expect("Fixture takes actual software scene branch")
                        .map_err(|_| WorkSaveError::Compatibility)
                },
            )
            .unwrap();
        let image = image::load_from_memory(&frame.png).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (w, h));
        assert_eq!(image.get_pixel(0, 0).0, [255, 255, 255, 255]);
        assert_eq!(
            image.get_pixel(w / 10 + 2, h / 10 + 2).0,
            [240, 32, 64, 255]
        );
        assert_eq!(
            image.get_pixel(w / 10 - 2, h / 10 + 2).0,
            [255, 255, 255, 255]
        );
        assert_eq!(
            image.get_pixel(3 * w / 10 - 2, 3 * h / 10 - 2).0,
            [240, 32, 64, 255]
        );
        assert_eq!(
            image.get_pixel(3 * w / 10 + 2, 3 * h / 10 - 2).0,
            [255, 255, 255, 255]
        );
        fs::write(root.join(format!("audience-{w}x{h}.png")), &frame.png).unwrap();
        results.push(serde_json::json!({"width":w,"height":h,"bytes":frame.png.len(),"sourceAlignedEdges":true,"hiddenOverlayAbsent":true}));
    }
    let viewport = Viewport::new(1920, 1080).unwrap();
    let small = library
        .presenter_slide(
            &deck,
            2,
            || true,
            |saved, slide| {
                let board = viewport.board(&saved.document, slide).unwrap();
                shapes::render(&board, &|| true, None)
                    .unwrap()
                    .map_err(|_| WorkSaveError::Compatibility)
            },
        )
        .unwrap();
    assert_eq!(
        image::load_from_memory(&small.audience.png)
            .unwrap()
            .width(),
        720
    );
    assert_eq!(small.private_notes, "PRIVATE NEXT NOTES");
    assert!(library
        .presenter_audience_frame(
            &deck,
            2,
            viewport,
            || true,
            |_, _, _| Ok(small.audience.png.clone())
        )
        .is_err());
    assert!(library
        .presenter_audience_frame(
            &deck,
            1,
            viewport,
            || true,
            |_, _, _| panic!("Hidden source reached audience")
        )
        .is_err());
    assert!(library
        .presenter_audience_frame(
            &deck,
            2,
            viewport,
            || false,
            |_, _, _| panic!("Cancelled source reached audience")
        )
        .is_err());
    drop(library);
    let readback = original("verify");
    fs::write(root.join("audience-pixel-proof.json"),serde_json::to_vec_pretty(&serde_json::json!({"frames":results,"privatePreviewWidth":720,"wrongSizeRejected":true,"readback":readback,"displayOpened":false,"softwareShapeBranch":true,"mixedContentDisplayEvidence":false})).unwrap()).unwrap();
    println!("Audience pixel proof: {}", root.display());
}
