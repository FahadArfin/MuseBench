#[test]
fn ordinary_personal_pins_round_trip_through_the_original_store() {
    use serde_json::json;
    use sha2::{Digest, Sha256};
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("personal-pins").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile).unwrap();
    let owner = OrdinaryPersonalLease::open(roots.clone()).unwrap();
    let dir = roots.data_dir().join("personal");
    let original = |step: &str| {
        let script = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../test/fixtures/native-personal-pins.mjs");
        let status = std::process::Command::new("node")
            .arg(script)
            .arg(step)
            .arg(&dir)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "{}",
            String::from_utf8_lossy(&status.stderr)
        );
    };
    original("seed");
    let account = format!("meta:{:x}", Sha256::digest("fixture_alpha"));
    let initial = owner.read_pin_rows(&account).unwrap();
    assert_eq!(initial["rows"].as_array().unwrap().len(), 2);
    assert!(initial["rows"][1]["title"]
        .as_str()
        .unwrap()
        .ends_with('\u{fffd}'));
    let row = &initial["rows"][0];
    assert_eq!(row["title"], "A café 🎵");
    let basis = initial["basis"].as_str().unwrap();
    let id = row["id"].as_str().unwrap();
    let wire = |v: &serde_json::Value| {
        json!({"titleUtf16":v["title"].as_str().unwrap().encode_utf16().collect::<Vec<_>>(),
        "labelUtf16":v["label"].as_str().unwrap().encode_utf16().collect::<Vec<_>>(),"path":v["path"]})
    };
    let source_row = wire(row);
    assert!(owner
        .set_pin(&account, basis, &source_row, "unissued", false)
        .is_err());
    owner
        .set_pin(&account, basis, &source_row, id, false)
        .unwrap();
    let next = owner.read_pin_rows(&account).unwrap();
    assert_eq!(next["rows"].as_array().unwrap().len(), 1);
    let new = wire(&json!({"title":"Rust pin","label":"Saved locally","path":"/c/fixture-two"}));
    let id = hex(&Sha256::digest(format!("{account}\0/c/fixture-two"))[..12]);
    assert!(owner.set_pin(&account, basis, &new, &id, true).is_err());
    owner
        .set_pin(&account, next["basis"].as_str().unwrap(), &new, &id, true)
        .unwrap();
    drop(owner);
    assert_eq!(
        OrdinaryPersonalLease::open(roots)
            .unwrap()
            .read_pin_rows(&account)
            .unwrap()["rows"][1]["id"],
        id
    );
    original("verify");
}

#[test]
fn ordinary_personal_external_buttons_dispatch_only_the_original_public_destinations() {
    use crate::services::PlatformOutcome;
    use crate::windows_services::dispatch_personal_destination;
    use musebench_core::personal::PersonalDestination;
    let fixture = Fixture::new();
    let profile = fixture.create("personal-external").unwrap();
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let original_destinations = r#"
        import { personalTarget } from './electron/personal-policy.mjs';
        console.log(JSON.stringify(['bot', 'chat', 'ideas', 'goals'].map(personalTarget)));
    "#;
    let source = std::process::Command::new("node")
        .current_dir(repo)
        .args(["--input-type=module", "-e", original_destinations])
        .output()
        .unwrap();
    assert!(source.status.success());
    let original: Vec<String> = serde_json::from_slice(&source.stdout).unwrap();
    let mut requests = Vec::new();
    for destination in [
        PersonalDestination::Bot,
        PersonalDestination::Chat,
        PersonalDestination::Ideas,
        PersonalDestination::Goals,
    ] {
        let result = dispatch_personal_destination(&profile, destination, |target| {
            requests.push(target);
            PlatformOutcome::Completed(())
        });
        assert_eq!(result, PlatformOutcome::Completed(()));
    }
    assert_eq!(requests, original);
    assert_eq!(
        requests,
        [
            "https://muse.ai/",
            "https://www.meta.ai/",
            "https://muse.ai/ideas",
            "https://muse.ai/goals",
        ]
    );
}
