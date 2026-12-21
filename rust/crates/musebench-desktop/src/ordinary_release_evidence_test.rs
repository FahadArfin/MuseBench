use super::*;
use musebench_public_web::releases::Asset;
use serde_json::Value;

#[test]
fn published_windows_metadata_matches_the_original_release_manifest() {
    let source = std::process::Command::new("node")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .arg("test/fixtures/native-original-release-check.mjs").output().unwrap();
    assert!(source.status.success(), "{}", String::from_utf8_lossy(&source.stderr));
    let fixture: Value = serde_json::from_slice(&source.stdout).unwrap();
    let listing = || ReleaseListing {
        version: "1.2.3".into(), notes:"Update details".into(), published_at:Some("2026-10-29T12:00:00.000Z".into()),
        assets: fixture["listing"]["assets"].as_array().unwrap().iter().map(|row| Asset {
            id: row["id"].as_u64().unwrap(), name: row["name"].as_str().unwrap().into(), size: row["size"].as_u64().unwrap(),
            sha256: Some(row["digest"].as_str().unwrap().trim_start_matches("sha256:").into()),
        }).collect(),
        release_manifest: Some(fixture["manifest"].as_str().unwrap().as_bytes().to_vec()),
    };
    let ok = verify(listing()).unwrap();
    assert_eq!(ok.source_commit, Some("a".repeat(40)));
    assert_eq!(ok.windows.len(), 1);
    assert!(ok.windows[0].starts_with("MuseBench-Setup-1.2.3.exe"));
    let mut mismatch = listing();
    mismatch.release_manifest.as_mut().unwrap()[10] ^= 1;
    assert!(verify(mismatch).is_err());
    let mut changed = listing();
    changed.assets[0].size += 1;
    assert!(verify(changed).is_err());
    let mut old = listing();
    old.release_manifest = None;
    assert!(verify(old).unwrap().source_commit.is_none());
}
