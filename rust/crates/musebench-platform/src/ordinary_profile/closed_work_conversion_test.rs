#[test]
fn original_editors_reopen_all_six_native_conversion_routes_and_reports() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::project_conversion::{Options, Target};
    use std::collections::BTreeSet;
    let f = Fixture::new();
    let root = f.root.join("cold-conversion");
    let mut owner =
        OrdinaryWorkLibrary::open(Arc::new(f.create("cold-conversion").unwrap())).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-conversion.mjs");
    let original = |a: &str| {
        let out = std::process::Command::new("node")
            .arg(&script)
            .arg(&root)
            .arg(a)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let seed = original("seed");
    let mut first = None;
    for (src, tgt, media, selected) in [
        ("document", Target::Slides, true, None),
        ("slides", Target::Design, true, None),
        ("slides", Target::Motion, true, Some("title-slide")),
        ("slides", Target::Video, true, None),
        ("design", Target::Motion, true, None),
        ("image", Target::Motion, false, None),
    ] {
        let id = seed[src].as_str().unwrap();
        owner.list("", None, None).unwrap();
        owner.document(id, 0, 0, 0).unwrap();
        let sources = owner.conversion_sources(id, 0).unwrap();
        assert!(!sources.is_empty());
        assert!(owner.conversion_report(id, 0).unwrap().is_none());
        let options = Options {
            target: tgt,
            copy_media: media,
            classic: true,
            selected: selected
                .into_iter()
                .map(str::to_owned)
                .collect::<BTreeSet<_>>(),
        };
        let review = owner.review_conversion(id, 0, &options).unwrap();
        assert_eq!(review.kind(), tgt.kind());
        if src == "document" {
            first = Some(owner.review_conversion(id, 0, &options).unwrap());
        }
        if src == "slides" && tgt == Target::Design {
            assert!(owner
                .fixture_convert_project(first.as_ref().unwrap())
                .is_err());
        }
        let receipt = owner
            .fixture_convert_project(&review)
            .unwrap_or_else(|e| panic!("{src} to {tgt:?} publication: {e:?}"));
        let (saved, title, kind) = receipt;
        assert_eq!(saved.revision, 0);
        owner.open_written(&saved, &title, &kind).unwrap();
        assert_eq!(
            owner.conversion_report(&saved.item_id, 0).unwrap().as_ref(),
            Some(review.report())
        );
    }
    drop(owner);
    println!("Original cross-format conversions: {}", original("verify"));
}
