use super::*;
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    process::{Command, Stdio},
};

#[test]
fn reviewed_local_feed_matches_the_original_windows_updater_and_rejects_another_owner() {
    let mut child = Command::new("node")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-local-update-feed.mjs")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    assert!(output.read_line(&mut line).unwrap() > 0);
    let fixture: serde_json::Value = serde_json::from_str(&line).unwrap();
    let port = fixture["port"].as_u64().unwrap() as u16;
    let port_text = port.to_string();
    let pin = fixture["pin"].as_str().unwrap();
    let mut expected = Vec::new();
    for current in ["0.1.0", "0.3.0", "0.4.0"] {
        let result = LocalFeedReview::review(&port_text, pin).unwrap();
        assert_eq!(result.pid(), child.id());
        let result = result
            .check(&Identity::experimental(current).unwrap())
            .unwrap();
        assert_eq!(
            result.newer,
            fixture["results"][current]["status"] == "available"
        );
        assert_eq!(result.version, "0.3.0");
        assert_eq!(result.commit, "a".repeat(40));
        expected.extend([
            "/release-manifest.json",
            "/latest.yml",
            "/native-manifest.json",
        ]);
    }
    let current = Identity::experimental("0.1.0").unwrap();
    assert!(matches!(
        LocalFeedReview::review(&port_text, &"f".repeat(64))
            .unwrap()
            .check(&current),
        Err(LocalFeedError::ManifestMismatch)
    ));
    expected.push("/release-manifest.json");
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).unwrap();
    let root = std::env::temp_dir().join(format!(
        "musebench-local-feed-{:032x}",
        u128::from_le_bytes(nonce)
    ));
    std::fs::create_dir(&root).unwrap();
    std::fs::write(
        root.join("migration-fixture.json"),
        br#"{"schemaVersion":1,"purpose":"MuseBench disposable storage migration fixture"}"#,
    )
    .unwrap();
    let (_, stage) = LocalFeedReview::review(&port_text, pin)
        .unwrap()
        .prepare(&current)
        .unwrap();
    let path = stage.unwrap().stage(&root).unwrap();
    assert!(path.starts_with(&std::fs::canonicalize(&root).unwrap()));
    assert_eq!(
        std::fs::read(path).unwrap(),
        b"synthetic final installer bytes"
    );
    expected.extend([
        "/release-manifest.json",
        "/latest.yml",
        "/native-manifest.json",
        "/MuseBench-Native-Experimental-Setup-0.3.0.exe",
    ]);
    let stale = LocalFeedReview::review(&port_text, pin).unwrap();
    drop(child.stdin.take());
    line.clear();
    assert!(output.read_line(&mut line).unwrap() > 0);
    assert!(child.wait().unwrap().success());
    let report: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(report["requests"], serde_json::json!(expected));
    let replacement = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
    assert!(matches!(
        stale.check(&current),
        Err(LocalFeedError::OwnerUnavailable)
    ));
    replacement.set_nonblocking(true).unwrap();
    match replacement.accept() {
        Ok((mut untouched, _)) => {
            untouched.set_nonblocking(false).unwrap();
            untouched
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            assert_eq!(untouched.read(&mut [0u8; 32]).unwrap(), 0);
        }
        Err(error) => assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock),
    }
}
