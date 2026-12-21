#[test]
#[ignore = "Requires the original Android project's pinned JSON jar and a local JDK"]
fn fresh_mobile_pairing_uses_original_android_client_and_survives_native_reopen() {
    use crate::ordinary_profile::{MobilePairingHost, SavedMobileDevices};
    use crate::protection::{SecretPurpose, open_ordinary_record};
    use serde_json::Value;
    use std::process::{Command, Stdio};

    fn java(invite: &str, device: &str, mode: &str) -> Value {
        let mut child = Command::new("node")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "test/fixtures/native-mobile-pairing-client.mjs",
                device,
                mode,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(invite.as_bytes())
            .unwrap();
        let result = child.wait_with_output().unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice(&result.stdout).unwrap()
    }
    fn read(path: &Path) -> Value {
        let mut raw = fs::read(path).unwrap();
        serde_json::from_slice(
            open_ordinary_record(&mut raw, SecretPurpose::MobileDevices).unwrap(),
        )
        .unwrap()
    }
    let fixture = Fixture::new();
    let profile = Arc::new(fixture.create("mobile-pairing-fixture").unwrap());
    let roots = OrdinarySourceRoots::prepare(profile.clone()).unwrap();
    let target = roots.data_dir().join("native-mobile/mobile-devices.bin");
    assert!(!target.exists());

    let host = MobilePairingHost::start(profile.clone()).unwrap();
    assert!(MobilePairingHost::start(profile.clone()).is_err());
    let superseded = host.invite().unwrap();
    let first = host.invite().unwrap();
    assert!(!host.is_current(&superseded));
    assert_eq!(
        java(superseded.link(), "Fixture Phone", "denied")["denied"],
        true
    );
    let phone = java(first.link(), "Fixture Phone", "pair");
    assert_eq!(phone["wrongPinRejected"], true);
    assert_eq!(phone["replayRejected"], true);
    assert_eq!(phone["commandsUnavailable"], true);
    assert!(!host.is_current(&first));
    let expired = host.invite().unwrap();
    host.expire_for_fixture();
    assert_eq!(
        java(expired.link(), "Fixture Tablet", "denied")["denied"],
        true
    );
    let intact=fs::read(&target).unwrap();
    let mut replaced=read(&target);replaced["port"]=Value::from(0);
    let swapped=crate::protection::seal_ordinary_record(&mut serde_json::to_vec(&replaced).unwrap(),SecretPurpose::MobileDevices).unwrap();
    fs::write(&target,&swapped).unwrap();
    let changed=host.invite().unwrap();
    assert_eq!(java(changed.link(),"Fixture Tablet","changed")["denied"],true);
    assert_eq!(fs::read(&target).unwrap(),swapped);fs::write(&target,intact).unwrap();
    let second = host.invite().unwrap();
    let tablet = java(second.link(), "Fixture Tablet", "pair");
    assert_ne!(tablet["id"], phone["id"]);
    assert_eq!(host.changes(), 2);
    let issued = read(&target);
    assert_eq!(issued["devices"][0]["id"], phone["id"]);
    assert_eq!(issued["devices"][1]["id"], tablet["id"]);
    assert_eq!(
        issued["devices"][0]["tokenHash"].as_str().unwrap().len(),
        64
    );
    let port = issued["port"].as_u64().unwrap() as u16;
    drop(host);
    assert!(std::net::TcpStream::connect((std::net::Ipv4Addr::LOCALHOST, port)).is_err());

    let restored_host = MobilePairingHost::start(profile.clone()).unwrap();
    let restored = read(&target);
    assert_eq!(restored["cert"], issued["cert"]);
    assert!(restored["key"] == issued["key"]);
    assert_eq!(restored["port"], issued["port"]);
    assert_eq!(restored["devices"], issued["devices"]);
    let revoked = SavedMobileDevices::open(profile.clone())
        .unwrap()
        .disconnect(1)
        .unwrap();
    assert_eq!(revoked.devices().len(), 1);
    assert_eq!(revoked.devices()[0].name, "Fixture Phone");
    drop(restored_host);
    drop(revoked);
    let cold = read(&target);
    assert_eq!(cold["devices"].as_array().unwrap().len(), 1);
    assert_eq!(cold["devices"][0], issued["devices"][0]);
    assert_eq!(cold["receipts"], issued["receipts"]);
    assert!(cold["key"] == issued["key"]);
}
