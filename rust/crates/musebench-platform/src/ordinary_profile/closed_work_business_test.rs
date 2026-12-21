#[test]
fn original_business_service_reopens_selected_samples_team_briefs_and_custom_work() {
    use crate::ordinary_profile::{OrdinaryWorkLibrary, SavedAppearance};
    use musebench_core::work::business::Choice;
    let f = Fixture::new();
    let profile = Arc::new(f.create("cold-business").unwrap());
    let prefs = SavedAppearance::read(profile.clone()).unwrap();
    let mut desired = prefs.value.clone();
    desired.chat_defaults.reasoning = "minimal".into();
    desired.chat_defaults.approval = "auto".into();
    prefs.save(&desired).unwrap();
    let root = f.root.join("cold-business");
    let original = |mode: &str| {
        let output = std::process::Command::new("node")
            .arg(
                PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../../test/fixtures/native-work-business.mjs"),
            )
            .arg(&root)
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
    let seeded = original("seed");
    let mut lib = OrdinaryWorkLibrary::open(profile).unwrap();
    lib.list("", None, None).unwrap();
    assert!(lib
        .pending_work_request(seeded.as_str().unwrap())
        .unwrap()
        .contains("sales proposal"));
    assert!(lib
        .create_business_choice(&Choice::Catalog {
            id: "finance-document".into(),
            sample_team: Some("marketing".into())
        })
        .is_err());
    for (which, team) in [
        ("sample-dashboard", None),
        ("sample-motion", None),
        ("sample-document", None),
        ("sample-slides", None),
        ("sample-motion", Some("finance")),
        ("sample-dashboard", Some("sales")),
        ("finance-dashboard", None),
        ("marketing-motion", None),
        ("operations-document", None),
        ("engineering-slides", None),
    ] {
        lib.list("", None, None).unwrap();
        let choice = Choice::Catalog {
            id: which.into(),
            sample_team: team.map(str::to_owned),
        };
        let entry = choice.resolve().unwrap();
        let (id, _, _) = lib
            .create_business_choice(&choice)
            .unwrap_or_else(|e| panic!("{which}: {e:?}"));
        lib.list(&entry.title, Some(&entry.kind), None).unwrap();
        assert_eq!(lib.legacy_request(&id).unwrap(), entry.brief);
        if entry.sample {
            assert_eq!(lib.legacy_artifact(&id).unwrap().kind(), entry.kind);
        } else {
            assert_eq!(lib.pending_work_request(&id).unwrap(), entry.brief);
        }
    }
    lib.list("", None, None).unwrap();
    let choice = Choice::Custom {
        team: "sales".into(),
        kind: "document".into(),
        brief: "  Questions for tomorrow Ω\nKeep the original evidence, including 😀.  ".into(),
    };
    let (id, title, _) = lib.create_business_choice(&choice).unwrap();
    lib.list(&title, None, None).unwrap();
    assert!(lib.pending_work_request(&id).unwrap().ends_with("😀."));
    drop(lib);
    println!("Original business Work consumer: {}", original("verify"));
}
