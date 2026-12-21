use musebench_platform::artifact::{
    validate_launch, validate_package, verify_inventory, FileRecord, LaunchValidation,
};
use sha2::{Digest, Sha256};
use std::{fs, path::PathBuf};

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "musebench-artifact-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&root).unwrap();
        Self(fs::canonicalize(root).unwrap())
    }
    fn file(&self, path: &str, bytes: &[u8]) -> FileRecord {
        let target = self.0.join(path);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(target, bytes).unwrap();
        FileRecord {
            path: path.into(),
            bytes: bytes.len() as u64,
            sha256: format!("{:x}", Sha256::digest(bytes)),
        }
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn valid_closed_inventory_and_non_ascii_space_root_are_accepted() {
    let base = Directory::new();
    let root = base.0.join("portable package 你好");
    fs::create_dir(&root).unwrap();
    let directory = Directory(root);
    let records = vec![
        directory.file("LICENSE", b"license"),
        directory.file("runtime/node.exe", b"fixture runtime"),
    ];
    verify_inventory(&directory.0, &records).unwrap();
}

#[test]
fn tampered_and_missing_assets_are_rejected() {
    let d = Directory::new();
    let record = d.file("runtime/node.exe", b"expected bytes");
    fs::write(d.0.join(&record.path), b"tampered bytes").unwrap();
    assert!(verify_inventory(&d.0, std::slice::from_ref(&record)).is_err());
    fs::remove_file(d.0.join(&record.path)).unwrap();
    assert!(verify_inventory(&d.0, &[record]).is_err());
}

#[test]
fn extra_files_and_empty_directories_are_rejected() {
    let d = Directory::new();
    let record = d.file("required", b"expected");
    d.file("extra", b"unlisted");
    assert!(verify_inventory(&d.0, std::slice::from_ref(&record)).is_err());
    fs::remove_file(d.0.join("extra")).unwrap();
    fs::create_dir(d.0.join("empty-unlisted")).unwrap();
    assert!(verify_inventory(&d.0, &[record]).is_err());
}

#[test]
fn traversal_device_names_and_case_duplicate_records_are_rejected() {
    let d = Directory::new();
    let record = d.file("required", b"expected");
    for path in [
        "../outside",
        "C:/outside",
        "/outside",
        "a\\b",
        "a/../b",
        "a//b",
        "a/CON.txt",
        "nul",
        "a/trailing.",
        "a/trailing ",
        "a\0b",
    ] {
        let mut invalid = record.clone();
        invalid.path = path.into();
        assert!(verify_inventory(&d.0, &[invalid]).is_err(), "{path:?}");
    }
    let mut duplicate = record.clone();
    duplicate.path = "REQUIRED".into();
    assert!(verify_inventory(&d.0, &[duplicate, record]).is_err());
}

#[test]
fn file_symlinks_and_directory_links_are_rejected_without_reading_target() {
    let d = Directory::new();
    let outside = Directory::new();
    let mut record = outside.file("sentinel", b"outside");
    #[cfg(windows)]
    std::os::windows::fs::symlink_file(outside.0.join("sentinel"), d.0.join("link")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(outside.0.join("sentinel"), d.0.join("link")).unwrap();
    record.path = "link".into();
    assert!(verify_inventory(&d.0, std::slice::from_ref(&record)).is_err());
    fs::remove_file(d.0.join("link")).unwrap();
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(&outside.0, d.0.join("linked-dir")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside.0, d.0.join("linked-dir")).unwrap();
    record.path = "linked-dir/sentinel".into();
    assert!(verify_inventory(&d.0, &[record]).is_err());
    #[cfg(windows)]
    fs::remove_dir(d.0.join("linked-dir")).unwrap();
    #[cfg(unix)]
    fs::remove_file(d.0.join("linked-dir")).unwrap();
    assert_eq!(fs::read(outside.0.join("sentinel")).unwrap(), b"outside");
}

#[test]
fn absent_manifest_and_wrong_external_manifest_hash_are_rejected() {
    let d = Directory::new();
    assert!(validate_package(&d.0, None).is_err());
    d.file("manifest.json", b"{}");
    assert!(validate_package(&d.0, Some(&"0".repeat(64))).is_err());
}

#[test]
fn raw_binary_requires_explicit_fixture_development_mode() {
    let d = Directory::new();
    let exe = d.0.join("MuseBenchPilot.exe");
    fs::write(&exe, b"fixture executable").unwrap();
    assert!(validate_launch(&exe, &[]).is_err());
    assert!(validate_launch(&exe, &["--allow-fixture-development".into()]).is_err());
    assert!(validate_launch(
        &exe,
        &[
            "--validate-package".into(),
            "--allow-fixture-development".into()
        ]
    )
    .is_err());
}

#[test]
fn explicit_development_mode_holds_marked_profile_lease_and_cannot_bypass_manifest() {
    let d = Directory::new();
    let exe = d.0.join("MuseBenchPilot.exe");
    fs::write(&exe, b"fixture executable").unwrap();
    fs::create_dir_all(d.0.join("profiles/run")).unwrap();
    fs::write(d.0.join(".musebench-rust-pilot-fixture.json"),br#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
    let args = vec![
        "--allow-fixture-development".into(),
        "--fixture-root".into(),
        d.0.to_string_lossy().into(),
        "--data-dir".into(),
        d.0.join("profiles/run").to_string_lossy().into(),
    ];
    let validation = validate_launch(&exe, &args).unwrap();
    assert!(matches!(validation, LaunchValidation::Development(_)));
    assert!(
        validate_launch(&exe, &args).is_err(),
        "development guard must hold OS profile lease"
    );
    drop(validation);
    d.file("manifest.json", b"malformed");
    assert!(
        validate_launch(&exe, &args).is_err(),
        "present package cannot downgrade"
    );
}
