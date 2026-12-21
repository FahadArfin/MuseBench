//! Versioned purpose-bound Windows user DPAPI envelopes; no legacy fallback.
//!
//! Wire layout: `MBSP`, version 1, provider 1 (user DPAPI), purpose byte,
//! little-endian u32 ciphertext length, opaque DPAPI ciphertext. Purpose also
//! enters DPAPI optional entropy, so editing the header cannot change purpose.
//! Electron safeStorage bytes require a trusted explicit legacy decryptor and
//! staged verification; they are never guessed or decoded by this module.
use sha2::{Digest, Sha256};
#[cfg(windows)]
#[path = "ordinary_record_protection.rs"]
mod ordinary_record;
#[cfg(windows)]
pub(crate) use ordinary_record::{open_ordinary_record, seal_ordinary_record};

const LIMIT: usize = 1_048_576;
const CIPHER_LIMIT: usize = LIMIT + 65_536;
const HEADER: usize = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SecretPurpose {
    Finance = 1,
    BrowserLogin = 2,
    ProviderCredential = 3,
    Spaces = 4,
    MobileDevices = 5,
    LocalProfile = 6,
    DiscoveryLogin = 7,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectionProvider {
    ElectronSafeStorageV1,
    WindowsUserDpapiV1,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtectionError {
    Denied,
    Unavailable,
}
impl std::fmt::Display for ProtectionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Denied => "protection denied",
            Self::Unavailable => "protection unavailable",
        })
    }
}
impl std::error::Error for ProtectionError {}

pub struct SecretBytes(Vec<u8>);
impl SecretBytes {
    /// Host-only: never serialize, log, or pass into a page-facing snapshot.
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
    pub fn expose(&self) -> &[u8] {
        &self.0
    }
}
impl std::fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretBytes([redacted])")
    }
}
impl Drop for SecretBytes {
    fn drop(&mut self) {
        wipe(&mut self.0);
    }
}
fn wipe(bytes: &mut [u8]) {
    for byte in bytes {
        unsafe { std::ptr::write_volatile(byte, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}
pub struct ProtectedBytes(Vec<u8>);
impl ProtectedBytes {
    pub fn from_envelope(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
    pub fn envelope(&self) -> &[u8] {
        &self.0
    }
}
impl std::fmt::Debug for ProtectedBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProtectedBytes([redacted])")
    }
}

/// Backend is a trusted host dependency, never chosen by request/page input.
pub trait ProtectionBackend {
    fn available(&self, purpose: SecretPurpose) -> bool;
    fn protect(&self, purpose: SecretPurpose, plaintext: &[u8])
        -> Result<Vec<u8>, ProtectionError>;
    fn unprotect(
        &self,
        purpose: SecretPurpose,
        ciphertext: &[u8],
    ) -> Result<SecretBytes, ProtectionError>;
}
pub struct UnavailableProtection;
impl ProtectionBackend for UnavailableProtection {
    fn available(&self, _: SecretPurpose) -> bool {
        false
    }
    fn protect(&self, _: SecretPurpose, _: &[u8]) -> Result<Vec<u8>, ProtectionError> {
        Err(ProtectionError::Unavailable)
    }
    fn unprotect(&self, _: SecretPurpose, _: &[u8]) -> Result<SecretBytes, ProtectionError> {
        Err(ProtectionError::Unavailable)
    }
}
pub struct SecretProtector<B: ProtectionBackend> {
    backend: B,
}
impl<B: ProtectionBackend> SecretProtector<B> {
    pub fn new(backend: B) -> Self {
        Self { backend }
    }
    pub fn available(&self, purpose: SecretPurpose) -> bool {
        self.backend.available(purpose)
    }
    pub fn protect(
        &self,
        purpose: SecretPurpose,
        plaintext: &[u8],
    ) -> Result<ProtectedBytes, ProtectionError> {
        if plaintext.len() > LIMIT {
            return Err(ProtectionError::Denied);
        }
        if !self.available(purpose) {
            return Err(ProtectionError::Unavailable);
        }
        let cipher = self.backend.protect(purpose, plaintext)?;
        if cipher.is_empty() || cipher.len() > CIPHER_LIMIT {
            return Err(ProtectionError::Denied);
        }
        let mut envelope = Vec::with_capacity(HEADER + cipher.len());
        envelope.extend_from_slice(b"MBSP");
        envelope.extend_from_slice(&[1, 1, purpose as u8]);
        envelope.extend_from_slice(&(cipher.len() as u32).to_le_bytes());
        envelope.extend_from_slice(&cipher);
        Ok(ProtectedBytes(envelope))
    }
    pub fn unprotect(
        &self,
        purpose: SecretPurpose,
        ciphertext: &ProtectedBytes,
    ) -> Result<SecretBytes, ProtectionError> {
        let bytes = ciphertext.envelope();
        if bytes.len() < HEADER
            || bytes.len() > HEADER + CIPHER_LIMIT
            || bytes[..7] != [b'M', b'B', b'S', b'P', 1, 1, purpose as u8]
        {
            return Err(ProtectionError::Denied);
        }
        let size = u32::from_le_bytes(
            bytes[7..11]
                .try_into()
                .map_err(|_| ProtectionError::Denied)?,
        ) as usize;
        if size == 0 || size != bytes.len() - HEADER {
            return Err(ProtectionError::Denied);
        }
        if !self.available(purpose) {
            return Err(ProtectionError::Unavailable);
        }
        let plaintext = self.backend.unprotect(purpose, &bytes[HEADER..])?;
        if plaintext.expose().len() > LIMIT {
            return Err(ProtectionError::Denied);
        }
        Ok(plaintext)
    }
    /// Creates a verified, one-use stage capability. This DOES NOT swap any file.
    /// The storage transaction owner must compare the original hash and atomically
    /// publish the stage only after durable staging, verification and owner checks.
    pub fn stage_legacy(
        &self,
        source: ProtectionProvider,
        destination: ProtectionProvider,
        purpose: SecretPurpose,
        original: &[u8],
        decrypt: impl FnOnce(&[u8]) -> Result<SecretBytes, ProtectionError>,
    ) -> Result<VerifiedLegacyStage, ProtectionError> {
        if source != ProtectionProvider::ElectronSafeStorageV1
            || destination != ProtectionProvider::WindowsUserDpapiV1
            || original.len() > CIPHER_LIMIT
        {
            return Err(ProtectionError::Denied);
        }
        if !self.available(purpose) {
            return Err(ProtectionError::Unavailable);
        }
        let plaintext = decrypt(original)?;
        let encrypted = self.protect(purpose, plaintext.expose())?;
        let verified = self.unprotect(purpose, &encrypted)?;
        if verified.expose() != plaintext.expose() {
            return Err(ProtectionError::Denied);
        }
        Ok(VerifiedLegacyStage {
            source,
            original_hash: Sha256::digest(original).into(),
            encrypted,
        })
    }
}
pub struct VerifiedLegacyStage {
    source: ProtectionProvider,
    original_hash: [u8; 32],
    encrypted: ProtectedBytes,
}
impl VerifiedLegacyStage {
    pub fn source_provider(&self) -> ProtectionProvider {
        self.source
    }
    pub fn original_hash(&self) -> [u8; 32] {
        self.original_hash
    }
    /// Consume only inside the storage owner's atomic compare-and-swap transaction.
    pub fn into_verified_envelope(
        self,
        observed_original_hash: [u8; 32],
    ) -> Result<ProtectedBytes, ProtectionError> {
        if self.original_hash != observed_original_hash {
            return Err(ProtectionError::Denied);
        }
        Ok(self.encrypted)
    }
}

#[cfg(windows)]
pub struct DpapiProtection;
#[cfg(windows)]
impl SecretProtector<DpapiProtection> {
    pub fn windows() -> Self {
        Self::new(DpapiProtection)
    }
}
#[cfg(windows)]
impl ProtectionBackend for DpapiProtection {
    fn available(&self, purpose: SecretPurpose) -> bool {
        dpapi(purpose, b"synthetic-availability", false).is_ok()
    }
    fn protect(
        &self,
        purpose: SecretPurpose,
        plaintext: &[u8],
    ) -> Result<Vec<u8>, ProtectionError> {
        dpapi(purpose, plaintext, false)
    }
    fn unprotect(
        &self,
        purpose: SecretPurpose,
        ciphertext: &[u8],
    ) -> Result<SecretBytes, ProtectionError> {
        dpapi(purpose, ciphertext, true).map(SecretBytes)
    }
}
#[cfg(windows)]
fn dpapi(purpose: SecretPurpose, input: &[u8], decrypt: bool) -> Result<Vec<u8>, ProtectionError> {
    use windows::{
        core::PCWSTR,
        Win32::{
            Foundation::{LocalFree, HLOCAL},
            Security::Cryptography::{
                CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
            },
        },
    };
    if input.len() > CIPHER_LIMIT {
        return Err(ProtectionError::Denied);
    }
    let mut entropy = b"MuseBench/MBSP/v1/user-DPAPI/purpose/".to_vec();
    entropy.push(purpose as u8);
    let data = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_ptr() as *mut u8,
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: entropy.len() as u32,
        pbData: entropy.as_mut_ptr(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let result = if decrypt {
            CryptUnprotectData(
                &data,
                None,
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptProtectData(
                &data,
                PCWSTR::null(),
                Some(&entropy),
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if result.is_err() {
            return Err(if decrypt {
                ProtectionError::Denied
            } else {
                ProtectionError::Unavailable
            });
        }
        if out.pbData.is_null() {
            return Err(ProtectionError::Unavailable);
        }
        let result = if out.cbData as usize > CIPHER_LIMIT {
            Err(ProtectionError::Denied)
        } else {
            Ok(std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec())
        };
        wipe(std::slice::from_raw_parts_mut(
            out.pbData,
            out.cbData as usize,
        ));
        LocalFree(Some(HLOCAL(out.pbData.cast())));
        result
    }
}
