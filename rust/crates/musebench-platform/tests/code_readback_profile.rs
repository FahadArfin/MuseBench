use musebench_platform::profile::PilotProfile;
use std::{fs, path::PathBuf};
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "code-readback-profile-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("profiles/run")).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        Self(root)
    }
    fn data(&self) -> PathBuf {
        self.0.join("profiles/run")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn fixed_readback_files_are_bounded_single_link_and_create_new() {
    let f = Fixture::new();
    let owner = PilotProfile::open(&f.0, &f.data()).unwrap();
    let request = f.data().join("code-readback-request.json");
    assert!(owner.read_code_readback_admission().unwrap().is_none());
    fs::write(f.data().join("code-readback-admission.json"), b"{}").unwrap();
    assert!(owner.read_code_readback_admission().unwrap().is_none());
    fs::write(f.data().join("code-readback-admission.ready"), b"").unwrap();
    assert_eq!(
        owner.read_code_readback_admission().unwrap().unwrap(),
        b"{}"
    );
    fs::write(&request, b"{}").unwrap();
    assert_eq!(owner.read_code_readback_request().unwrap(), b"{}");
    fs::write(&request, vec![b'x'; 65537]).unwrap();
    assert!(owner.read_code_readback_request().is_err());
    fs::remove_file(&request).unwrap();
    let outside = f.0.join("outside");
    fs::write(&outside, b"untouched").unwrap();
    fs::hard_link(&outside, &request).unwrap();
    assert!(owner.read_code_readback_request().is_err());
    assert!(owner
        .write_code_readback_result(&vec![b'x'; 65537])
        .is_err());
    owner.write_code_readback_result(b"{}").unwrap();
    assert!(owner.write_code_readback_result(b"replacement").is_err());
    assert_eq!(
        fs::read(f.data().join("code-readback-result.json")).unwrap(),
        b"{}"
    );
    assert_eq!(fs::read(outside).unwrap(), b"untouched");
}
#[test]
fn fresh_os_lease_reopens_the_same_persistent_inode_after_normal_drop() {
    let f = Fixture::new();
    let first = PilotProfile::open(&f.0, &f.data()).unwrap();
    let lock = f.data().join(".musebench-pilot-owner.lock");
    assert!(PilotProfile::open(&f.0, &f.data()).is_err());
    drop(first);
    assert!(lock.is_file());
    // A separate link lets us distinguish reopening the held inode from an
    // implementation that unlinks/recreates a same-sized replacement.
    let alias = f.data().join("retained-inode-alias");
    fs::hard_link(&lock, &alias).unwrap();
    fs::write(&alias, b"original inode sentinel").unwrap();
    let second = PilotProfile::open(&f.0, &f.data()).unwrap();
    drop(second);
    fs::write(&alias, b"same inode after reopen").unwrap();
    assert_eq!(fs::read(&lock).unwrap(), b"same inode after reopen");
    assert!(lock.is_file());
}
