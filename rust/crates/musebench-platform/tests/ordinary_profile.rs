//! The public migration owner rejects reopen intent before consulting either path.
//! Filesystem ownership and recovery cases run inside the library with its real storage module.
#[cfg(windows)]
#[test]
fn migration_destination_requires_new_profile_intent() {
    use musebench_platform::ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim};
    use musebench_platform::ordinary_profile::{create_empty_migration_destination, ProfileError};
    use std::path::Path;

    let capability = "a".repeat(64);
    let intent = OrdinaryLaunchIntent::parse(
        &["--ordinary-code".into(), "--existing-native-data-dir".into(), r"C:\unused-test-path".into()],
        UnverifiedOwnerClaim { generation: Some("test"), capability: Some(&capability) },
    ).unwrap();
    assert_eq!(
        create_empty_migration_destination(intent.profile_request(), intent.scope(), Path::new("unused")),
        Err(ProfileError::InvalidRequest)
    );
}
