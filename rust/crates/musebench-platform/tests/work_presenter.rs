use base64::{engine::general_purpose::STANDARD, Engine as _};
use musebench_core::work::slide_presenter::{Deck, Navigation};
use musebench_platform::{
    ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
    ordinary_profile::{OrdinaryProfile, OrdinaryWorkLibrary, WorkSaveError},
    process::OrdinaryWorker,
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};
#[path = "fixtures/cargo_target.rs"]
mod cargo_target;

#[test]
fn original_saved_presenter_navigation_private_notes_and_lazy_assets() {
    let target = fs::canonicalize(cargo_target::cargo_test_target()).unwrap();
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
            generation: Some("presenter-source"),
            capability: Some(&"a".repeat(64)),
        },
    )
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    OrdinaryWorker::initialize_new_workspace(profile.clone()).unwrap();
    let original = |mode| {
        let out = Command::new("node")
            .env("CARGO_TARGET_DIR", target)
            .arg(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../test/fixtures/native-work-presenter.mjs"),
            )
            .arg(&path)
            .arg(mode)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let oracle = original("seed");
    let id = oracle["itemId"].as_str().unwrap();
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    library.list("", None, None).unwrap();
    library.document(id, 0, 0, 0).unwrap();
    let mut deck = library.presenter_deck(id, 0, 1, || true).unwrap();
    assert_eq!(deck.item(), id);
    assert_eq!(deck.revision(), 0);
    assert_eq!((deck.width(), deck.height()), (720., 405.));
    assert_eq!(deck.count(), 3);
    assert_eq!(deck.position(), 1);
    assert_eq!(deck.current().source_index, 2);
    assert_eq!(deck.previous().unwrap().source_index, 0);
    assert_eq!(deck.next().unwrap().source_index, 3);
    assert!(deck.navigate(Navigation::First));
    assert!(!deck.navigate(Navigation::Previous));
    assert!(deck.navigate(Navigation::Next));
    assert!(deck.navigate(Navigation::Last));
    assert!(!deck.navigate(Navigation::Next));
    assert!(deck.select_source(1).is_err());
    assert_eq!(deck.current().source_index, 3);
    deck.select_source(0).unwrap();
    assert_eq!(
        library
            .presenter_deck(id, 0, 999, || true)
            .unwrap()
            .current()
            .source_index,
        3
    );
    assert!(library.presenter_deck(id, 1, 0, || true).is_err());
    assert!(library.presenter_deck(id, 0, 0, || false).is_err());
    let mut source: serde_json::Value =
        serde_json::from_slice(&fs::read(root.join("original.json")).unwrap()).unwrap();
    assert!(deck.matches_saved(&source));
    source["data"]["slides"][0]["notes"] = "Changed private note".into();
    assert!(!deck.matches_saved(&source));
    let altered = Deck::from_saved(&source, 0).unwrap();
    assert!(library
        .presenter_slide(
            &altered,
            0,
            || true,
            |_, _| panic!("Changed source reached renderer")
        )
        .is_err());
    let png = STANDARD.decode(oracle["png"].as_str().unwrap()).unwrap();
    let page = library
        .presenter_slide(
            &deck,
            0,
            || true,
            |saved, slide| {
                assert_eq!(slide, oracle["slideIds"][0].as_str().unwrap());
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
                assert_eq!(saved.document["data"]["slides"][0]["notes"], "");
                assert!(!saved.document.to_string().contains("PRIVATE"));
                assert_eq!(saved.assets.len(), 1);
                assert_eq!(saved.document["assets"].as_array().unwrap().len(), 1);
                let a = &saved.assets[oracle["visibleAssetId"].as_str().unwrap()];
                assert_eq!(
                    format!("{:x}", Sha256::digest(&a.bytes)),
                    oracle["visibleAssetSha256"].as_str().unwrap()
                );
                // Source-access proof: decode/re-encode the admitted original image, not a display claim.
                let image = image::load_from_memory(&a.bytes).unwrap();
                let mut encoded = std::io::Cursor::new(Vec::new());
                image
                    .write_to(&mut encoded, image::ImageFormat::Png)
                    .unwrap();
                Ok(encoded.into_inner())
            },
        )
        .unwrap();
    assert_eq!(page.private_notes, oracle["notes"].as_str().unwrap());
    assert_eq!(page.audience.slide.source_index, 0);
    assert!(!page.audience.png.is_empty());
    library
        .presenter_slide(
            &deck,
            2,
            || true,
            |saved, _| {
                assert!(saved.assets.is_empty());
                assert_eq!(saved.document["assets"].as_array().unwrap().len(), 0);
                Ok(png.clone())
            },
        )
        .unwrap();
    assert!(library
        .presenter_slide(&deck, 1, || true, |_, _| panic!("Hidden slide rendered"))
        .is_err());
    assert!(library
        .presenter_slide(
            &deck,
            0,
            || false,
            |_, _| panic!("Cancelled slide rendered")
        )
        .is_err());
    assert!(library
        .presenter_slide(&deck, 0, || true, |_, _| Ok(vec![0; 4 * 1024 * 1024 + 1]))
        .is_err());
    let all_hidden = {
        let mut doc = source.clone();
        for s in doc["data"]["slides"].as_array_mut().unwrap() {
            s["hidden"] = true.into();
        }
        doc
    };
    assert!(Deck::from_saved(&all_hidden, 0).is_err());
    let unchanged = library.document(id, 0, 0, 0).unwrap();
    assert_eq!(
        unchanged.controls.slide.as_ref().unwrap().id,
        oracle["slideIds"][0].as_str().unwrap()
    );
    drop(library);
    let readback = original("verify");
    fs::write(root.join("presenter-proof.json"),serde_json::to_vec_pretty(&serde_json::json!({"visibleSourceIndices":[0,2,3],"initialSourceIndex":2,"visibleCount":3,"dimensions":[720,405],"notesPrivateAndUntruncated":true,"lazyOriginalAssetSha256":oracle["visibleAssetSha256"],"hiddenAndStaleRejected":true,"originalSelectionUnchanged":true,"readback":readback,"sourceAccessOnly":true,"displayOpened":false})).unwrap()).unwrap();
    println!("Presenter source proof: {}", root.display());
}
