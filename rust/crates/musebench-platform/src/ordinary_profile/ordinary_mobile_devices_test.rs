#[test]
fn native_mobile_devices_revoke_selected_original_row_and_preserve_history() {
    use crate::ordinary_profile::{MobileDevicesError, SavedMobileDevices};
    use crate::protection::{SecretPurpose, open_ordinary_record, seal_ordinary_record};
    use serde_json::{Value, json};
    use sha2::{Digest, Sha256};
    use std::process::{Command, Stdio};
    fn original(mode: &str, dir: &Path, input: Option<Value>) -> Value {
        let mut child = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args(["test/fixtures/native-cold-mobile-devices.mjs", mode])
            .arg(dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if let Some(input) = input {
            child
                .stdin
                .take()
                .unwrap()
                .write_all(&serde_json::to_vec(&input).unwrap())
                .unwrap();
        }
        let result = child.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice(&result.stdout).unwrap()
    }
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("mobile-devices-fixture").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let data = roots.data_dir();
    let vault = data.join("native-mobile");
    let legacy = data.join("mobile-devices.bin");
    let empty = SavedMobileDevices::open(profile.clone()).unwrap();
    assert!(empty.devices().is_empty() && !empty.requires_legacy_pairing() && !vault.exists());
    let older = b"inert deliberately opaque earlier desktop pairing fixture";
    fs::write(&legacy, older).unwrap();
    let only_legacy = SavedMobileDevices::open(profile.clone()).unwrap();
    assert!(only_legacy.devices().is_empty() && only_legacy.requires_legacy_pairing());
    let original_data = original("oracle", &vault, None);
    let purpose = SecretPurpose::MobileDevices;
    let sealed = seal_ordinary_record(
        &mut serde_json::to_vec(&original_data["before"]).unwrap(),
        purpose,
    )
    .unwrap();
    fs::create_dir(&vault).unwrap();
    let file = vault.join("mobile-devices.bin");
    fs::write(&file, &sealed).unwrap();
    let first = SavedMobileDevices::open(profile.clone()).unwrap();
    let stale = SavedMobileDevices::open(profile.clone()).unwrap();
    assert_eq!(first.devices().len(), 2);
    assert_eq!(first.devices()[0].name, first.devices()[1].name);
    assert_eq!(first.devices()[0].created_at, 1700000000000);
    let remaining = first.disconnect(1).unwrap();
    assert_eq!(remaining.devices().len(), 1);
    assert!(matches!(
        stale.disconnect(0),
        Err(MobileDevicesError::Conflict)
    ));
    assert_eq!(fs::read(legacy).unwrap(), older);
    drop(remaining);
    let mut published = fs::read(&file).unwrap();
    let digest = format!("{:x}", Sha256::digest(&published));
    let native: Value =
        serde_json::from_slice(open_ordinary_record(&mut published, purpose).unwrap()).unwrap();
    assert_eq!(native, original_data["after"]);
    assert_eq!(
        original(
            "original-read",
            &vault,
            Some(json!({"rawSha256":digest,"record":native}))
        ),
        original_data["rows"]
    );
    let changed = SavedMobileDevices::open(profile.clone()).unwrap();
    fs::write(&file, &sealed).unwrap();
    assert!(matches!(
        changed.disconnect(0),
        Err(MobileDevicesError::Conflict)
    ));
    let mut tampered = sealed;
    tampered[0] ^= 1;
    fs::write(&file, &tampered).unwrap();
    assert!(matches!(
        SavedMobileDevices::open(profile),
        Err(MobileDevicesError::Invalid)
    ));
    assert_eq!(fs::read(file).unwrap(), tampered);
}
