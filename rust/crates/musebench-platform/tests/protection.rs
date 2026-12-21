use musebench_platform::protection::*;
struct Denied;
impl ProtectionBackend for Denied {
    fn available(&self, _: SecretPurpose) -> bool {
        true
    }
    fn protect(&self, _: SecretPurpose, _: &[u8]) -> Result<Vec<u8>, ProtectionError> {
        Err(ProtectionError::Denied)
    }
    fn unprotect(&self, _: SecretPurpose, _: &[u8]) -> Result<SecretBytes, ProtectionError> {
        Err(ProtectionError::Denied)
    }
}
#[test]
fn denied_provider_and_oversize_secret_do_not_fall_back() {
    let p = SecretProtector::new(Denied);
    assert_eq!(
        p.protect(SecretPurpose::ProviderCredential, b"synthetic-only")
            .unwrap_err(),
        ProtectionError::Denied
    );
    assert_eq!(
        p.protect(SecretPurpose::Finance, &vec![0; 1_048_577])
            .unwrap_err(),
        ProtectionError::Denied
    );
    let secret = SecretBytes::new(b"synthetic-only".to_vec());
    assert_eq!(format!("{secret:?}"), "SecretBytes([redacted])");
}
#[test]
fn unavailable_never_falls_back_to_plaintext() {
    let p = SecretProtector::new(UnavailableProtection);
    assert!(!p.available(SecretPurpose::Finance));
    assert_eq!(
        p.protect(SecretPurpose::Finance, b"synthetic-only")
            .unwrap_err(),
        ProtectionError::Unavailable
    );
    assert_eq!(
        p.unprotect(
            SecretPurpose::Finance,
            &ProtectedBytes::from_envelope(b"plaintext".to_vec())
        )
        .unwrap_err(),
        ProtectionError::Denied
    );
}
#[cfg(windows)]
#[test]
fn dpapi_roundtrip_wrong_purpose_and_corrupt_original_preserved() {
    let p = SecretProtector::windows();
    let source = b"synthetic-finance-fixture";
    assert!(p.available(SecretPurpose::Finance));
    let encrypted = p.protect(SecretPurpose::Finance, source).unwrap();
    assert!(!encrypted
        .envelope()
        .windows(source.len())
        .any(|part| part == source));
    assert_eq!(
        p.unprotect(SecretPurpose::Finance, &encrypted)
            .unwrap()
            .expose(),
        source
    );
    assert_eq!(
        p.unprotect(SecretPurpose::BrowserLogin, &encrypted)
            .unwrap_err(),
        ProtectionError::Denied
    );
    let mut forged = encrypted.envelope().to_vec();
    forged[6] = SecretPurpose::BrowserLogin as u8;
    assert_eq!(
        p.unprotect(
            SecretPurpose::BrowserLogin,
            &ProtectedBytes::from_envelope(forged)
        )
        .unwrap_err(),
        ProtectionError::Denied
    );
    let mut corrupt = encrypted.envelope().to_vec();
    *corrupt.last_mut().unwrap() ^= 64;
    let preserved = corrupt.clone();
    let corrupt = ProtectedBytes::from_envelope(corrupt);
    assert!(p.unprotect(SecretPurpose::Finance, &corrupt).is_err());
    assert_eq!(corrupt.envelope(), preserved);
}
#[test]
fn secret_debug_is_redacted_and_legacy_requires_explicit_staging() {
    let p = SecretProtector::new(UnavailableProtection);
    let original = ProtectedBytes::from_envelope(b"electron-safeStorage-fixture".to_vec());
    assert_eq!(
        p.unprotect(SecretPurpose::BrowserLogin, &original)
            .unwrap_err(),
        ProtectionError::Denied
    );
    assert!(!format!("{original:?}").contains("electron"));
    assert_eq!(original.envelope(), b"electron-safeStorage-fixture");
}
#[cfg(windows)]
#[test]
fn synthetic_legacy_conversion_requires_provider_ids_and_verified_one_use_stage() {
    let p = SecretProtector::windows();
    let original = b"synthetic-legacy-provider-envelope";
    let stage = p
        .stage_legacy(
            ProtectionProvider::ElectronSafeStorageV1,
            ProtectionProvider::WindowsUserDpapiV1,
            SecretPurpose::Finance,
            original,
            |_| Ok(SecretBytes::new(b"synthetic-value".to_vec())),
        )
        .unwrap();
    assert_eq!(
        stage.source_provider(),
        ProtectionProvider::ElectronSafeStorageV1
    );
    let hash = stage.original_hash();
    let encrypted = stage.into_verified_envelope(hash).unwrap();
    assert_eq!(
        p.unprotect(SecretPurpose::Finance, &encrypted)
            .unwrap()
            .expose(),
        b"synthetic-value"
    );
    assert!(p
        .stage_legacy(
            ProtectionProvider::WindowsUserDpapiV1,
            ProtectionProvider::WindowsUserDpapiV1,
            SecretPurpose::Finance,
            original,
            |_| panic!("wrong source must never decrypt")
        )
        .is_err());
    let stage = p
        .stage_legacy(
            ProtectionProvider::ElectronSafeStorageV1,
            ProtectionProvider::WindowsUserDpapiV1,
            SecretPurpose::Finance,
            original,
            |_| Ok(SecretBytes::new(b"synthetic-value".to_vec())),
        )
        .unwrap();
    assert!(stage.into_verified_envelope([0; 32]).is_err());
    assert_eq!(original, b"synthetic-legacy-provider-envelope");
}
