//! Included only by the native_tools module's test configuration.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "muse-native-tools-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(root.join("profiles/test")).unwrap();
        fs::write(root.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        for store in Store::ALL {
            let file = store.path(&root, &root.join("profiles/test"));
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, b"{}").unwrap();
        }
        let package = root.join(".local/share/muse/plugins/cache/native-tools-fixture");
        fs::create_dir_all(&package).unwrap();
        fs::write(
            package.join("plugin.json"),
            br#"{"id":"fixture-tools","display_name":"Fixture tools"}"#,
        )
        .unwrap();
        Self { root }
    }
    fn acquire(&self) -> NativeToolsStores {
        NativeToolsStores::acquire(Arc::new(
            PilotProfile::open(&self.root, &self.root.join("profiles/test")).unwrap(),
        ))
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
#[test]
fn exclusive_handles_pin_config_and_ancestors_and_compare_original_bytes() {
    let fixture = Fixture::new();
    let mut stores = fixture.acquire();
    assert_eq!(stores.read(Store::Settings).unwrap(), "{}");
    assert!(fs::write(
        Store::Settings.path(&fixture.root, &fixture.root.join("profiles/test")),
        b"attacker"
    )
    .is_err());
    assert!(fs::rename(
        fixture.root.join(".config/muse"),
        fixture.root.join(".config/moved")
    )
    .is_err());
    assert_eq!(
        stores.compare_and_swap(Store::Settings, "stale", "next"),
        Err(ToolsError::Conflict)
    );
    assert_eq!(stores.read(Store::Settings).unwrap(), "{}");
    stores
        .compare_and_swap(Store::Settings, "{}", "{\"kept\":true}")
        .unwrap();
    assert_eq!(stores.read(Store::Settings).unwrap(), "{\"kept\":true}");
    assert!(!fixture
        .root
        .join("profiles/test/.native-tools-settings.journal")
        .exists());
    drop(stores);
    assert_eq!(
        fs::read_to_string(fixture.root.join(".config/muse/settings.json")).unwrap(),
        "{\"kept\":true}"
    );
}
#[test]
fn corrupt_bytes_are_read_exactly_and_never_repaired_implicitly() {
    let fixture = Fixture::new();
    fs::write(fixture.root.join(".config/muse/settings.json"), "{broken").unwrap();
    let mut stores = fixture.acquire();
    assert_eq!(stores.read(Store::Settings).unwrap(), "{broken");
    assert_eq!(
        stores.compare_and_swap(Store::Settings, "{}", "{}"),
        Err(ToolsError::Conflict)
    );
    assert_eq!(stores.read(Store::Settings).unwrap(), "{broken");
}
#[test]
fn postwrite_failure_keeps_original_journal_and_sticky_unknown() {
    let fixture = Fixture::new();
    let mut stores = fixture.acquire();
    stores.fail_after_write = true;
    assert_eq!(
        stores.compare_and_swap(Store::Settings, "{}", "changed"),
        Err(ToolsError::Unknown)
    );
    assert_eq!(stores.read(Store::Settings), Err(ToolsError::Unknown));
    assert_eq!(
        stores.compare_and_swap(Store::Reviews, "{}", "changed"),
        Err(ToolsError::Unknown)
    );
    assert!(stores.unknown());
    assert!(
        fs::read(
            fixture
                .root
                .join("profiles/test/.native-tools-settings.journal")
        )
        .is_err(),
        "unknown journal remains exclusively held"
    );
    // Explicit test process teardown releases handles, but never deletes the journal.
    stores.release_for_test();
    drop(stores);
    let journal = fs::read(
        fixture
            .root
            .join("profiles/test/.native-tools-settings.journal"),
    )
    .unwrap();
    assert!(String::from_utf8_lossy(&journal).contains("original"));
    let profile =
        Arc::new(PilotProfile::open(&fixture.root, &fixture.root.join("profiles/test")).unwrap());
    assert!(
        NativeToolsStores::acquire(profile).is_err(),
        "journal reopening cannot replay or guess recovery"
    );
}
#[test]
fn fixed_store_and_package_bounds_and_read_only_imports() {
    let fixture = Fixture::new();
    let mut stores = fixture.acquire();
    assert_eq!(
        stores.compare_and_swap(Store::Imports, "{}", "[]"),
        Err(ToolsError::Denied)
    );
    assert_eq!(
        stores.compare_and_swap(Store::Settings, "{}", &"x".repeat(STORE_BYTES + 1)),
        Err(ToolsError::Denied)
    );
    let records = stores.package().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].name, "plugin.json");
}

#[test]
fn package_addition_invalidates_snapshot_instead_of_reusing_old_review() {
    let fixture = Fixture::new();
    let mut stores = fixture.acquire();
    fs::write(
        fixture
            .root
            .join(".local/share/muse/plugins/cache/native-tools-fixture/added.txt"),
        b"new",
    )
    .unwrap();
    assert!(stores.package().is_err());
}
