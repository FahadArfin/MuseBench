#[test]
fn pinned_sdk_and_rust_send_the_same_handshake_to_an_inert_peer() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../test/fixtures/msp-stdio-interop.mjs");
    let status = std::process::Command::new("node")
        .arg(fixture)
        .arg("compare")
        .arg(env!("CARGO_BIN_EXE_musebench-msp-stdio"))
        .status()
        .expect("Node must be available for the pinned SDK interoperability check");
    assert!(
        status.success(),
        "MSP interoperability fixture failed: {status}"
    );
}
