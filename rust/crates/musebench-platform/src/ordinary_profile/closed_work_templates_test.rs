#[test]
fn original_gallery_reopens_twelve_builtin_projects_and_owned_template_media() {
    use super::super::closed_work_library::{OrdinaryWorkLibrary, TemplateChange};
    let f = Fixture::new();
    let root = f.root.join("cold-templates");
    let mut lib = OrdinaryWorkLibrary::open(Arc::new(f.create("cold-templates").unwrap())).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/native-work-templates.mjs");
    let run = |mode: &str| {
        let o = std::process::Command::new("node")
            .arg(&script)
            .arg(&root)
            .arg(mode)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        serde_json::from_slice::<serde_json::Value>(&o.stdout).unwrap()
    };
    let seed = run("seed");
    let source = seed["item"].as_str().unwrap();
    let user = seed["template"].as_str().unwrap();
    lib.list("", None, None).unwrap();
    lib.document(source, 0, 0, 0).unwrap();
    let review = lib.work_templates().unwrap();
    use sha2::{Digest, Sha256};
    let preview = lib
        .paint_template(
            &review,
            user,
            || true,
            |saved, board| {
                let id = board["nodes"][0]["assetId"].as_str().unwrap();
                assert_eq!(
                    (
                        board["nodes"][0]["width"].as_u64(),
                        board["nodes"][0]["height"].as_u64()
                    ),
                    (Some(128), Some(96))
                );
                let media = &saved.assets[id];
                assert_eq!(
                    format!("{:x}", Sha256::digest(&media.bytes)),
                    "df228597d5f4600cf63105c94497bd447e829e94068b25d5ac6cce3d614ea5f7"
                );
                Ok(media.bytes.clone())
            },
        )
        .unwrap();
    assert!(
        matches!(preview,crate::ordinary_profile::TemplatePreview::Raster(bytes) if !bytes.is_empty())
    );
    let all = review.rows("", None, None, false);
    assert_eq!(all.len(), 13);
    assert_eq!(review.rows("slide STORY", None, None, false).len(), 1);
    assert_eq!(review.rows("", None, None, true).len(), 1);
    assert!(lib
        .fixture_template_change(
            &review,
            TemplateChange::Remove {
                template: "creative-report"
            }
        )
        .is_err());
    let next = lib
        .fixture_template_change(
            &review,
            TemplateChange::Favorite {
                template: "creative-report",
                value: true,
            },
        )
        .unwrap();
    assert!(lib
        .fixture_template_change(
            &review,
            TemplateChange::Favorite {
                template: "creative-report",
                value: false
            }
        )
        .is_err());
    let next = lib
        .fixture_template_change(
            &next,
            TemplateChange::Save {
                item: source,
                revision: 0,
                title: "Saved source Ω",
                category: "personal",
            },
        )
        .unwrap();
    for t in &all {
        let (receipt, title, kind) = lib
            .fixture_template_create(&next, &t.id, None)
            .unwrap_or_else(|e| panic!("{}: {e:?}", t.id));
        lib.open_written(&receipt, &title, &kind).unwrap();
        assert_eq!(receipt.revision, 0);
    }
    let next = lib
        .fixture_template_change(&next, TemplateChange::Remove { template: user })
        .unwrap();
    assert_eq!(next.rows("", None, None, false).len(), 13);
    drop(lib);
    println!("Original template consumers: {}", run("verify"));
}
