#[test]
fn original_readers_reopen_nine_legacy_conversions_and_source_notes() {
    use super::super::closed_work_library::OrdinaryWorkLibrary;
    use musebench_core::work::{
        json::js_stringify,
        legacy_project_conversion::{Choice, Destination, Selection},
    };
    use sha2::{Digest, Sha256};
    let f = Fixture::new();
    let root = f.root.join("cold-legacy");
    let mut lib = OrdinaryWorkLibrary::open(Arc::new(f.create("cold-legacy").unwrap())).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-cold-legacy.mjs");
    let run = |mode: &str| {
        let out = std::process::Command::new("node")
            .arg(&script)
            .arg(&root)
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
    let seeded = run("seed-conversions");
    let mut stale = None;
    for row in seeded.as_array().unwrap() {
        let id = row["id"].as_str().unwrap();
        let kind = row["raw"]["kind"].as_str().unwrap();
        let choices = if kind == "dashboard" {
            [Selection::Chart(0), Selection::Table]
                .into_iter()
                .flat_map(|s| {
                    [
                        Destination::Slides,
                        Destination::Document,
                        Destination::Design,
                    ]
                    .map(|d| Choice::Figure(s, d))
                })
                .collect::<Vec<_>>()
        } else {
            vec![Choice::Editable]
        };
        for choice in choices {
            lib.list("", None, None).unwrap();
            let source = lib.legacy_artifact(id).unwrap();
            let hash: [u8; 32] = Sha256::digest(js_stringify(source.value()).unwrap()).into();
            if kind=="dashboard"{
                let index=source.value()["charts"].as_array().unwrap().len()-1;
                assert!(lib.review_legacy_conversion(id,hash,Choice::Figure(Selection::Chart(index),Destination::Document)).is_err());
            }
            if stale.is_none() {
                stale = Some(lib.review_legacy_conversion(id, hash, choice).unwrap());
            }
            if kind == "motion" {
                assert!(lib
                    .fixture_convert_project(stale.as_ref().unwrap())
                    .is_err());
            }
            assert!(lib.review_legacy_conversion(id, [0; 32], choice).is_err());
            let reviewed = lib
                .review_legacy_conversion(id, hash, choice)
                .unwrap_or_else(|e| panic!("{kind} review: {e:?}"));
            let (saved, title, tgt) = lib
                .fixture_convert_project(&reviewed)
                .unwrap_or_else(|e| panic!("{kind} publication: {e:?}"));
            lib.open_written(&saved, &title, &tgt)
                .unwrap_or_else(|e| panic!("{kind} {tgt} open: {e:?}"));
            assert_eq!(
                lib.conversion_report(&saved.item_id, 0).unwrap().as_ref(),
                Some(reviewed.report())
            );
        }
    }
    drop(lib);
    println!(
        "Originally reopened legacy copies: {}",
        run("verify-conversions")
    );
}
