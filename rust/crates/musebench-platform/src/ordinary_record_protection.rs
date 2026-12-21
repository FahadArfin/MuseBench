use super::{ProtectedBytes, ProtectionError, SecretProtector, SecretPurpose};
use ring::aead::{self, Aad, LessSafeKey, Nonce, Tag, UnboundKey};

fn magic(purpose: SecretPurpose) -> Result<&'static [u8; 4], ProtectionError> {
    match purpose {
        SecretPurpose::Finance => Ok(b"MBFE"),
        SecretPurpose::Spaces => Ok(b"MBSE"),
        SecretPurpose::MobileDevices => Ok(b"MBMD"),
        _ => Err(ProtectionError::Denied),
    }
}

/// Produces the original Node-readable v1 envelope with a new key and nonce.
/// Replaces the caller's plaintext buffer in place with ciphertext.
pub(crate) fn seal_ordinary_record(
    plain: &mut [u8],
    purpose: SecretPurpose,
) -> Result<Vec<u8>, ProtectionError> {
    let magic = magic(purpose)?;
    if plain.len() > 20 * 1024 * 1024 {
        return Err(ProtectionError::Denied);
    }
    let mut key = zeroize::Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *key).map_err(|_| ProtectionError::Unavailable)?;
    let mut nonce = [0u8; 12];
    getrandom::fill(&mut nonce).map_err(|_| ProtectionError::Unavailable)?;
    let sealed = SecretProtector::windows().protect(purpose, &*key)?;
    if sealed.envelope().len() > 4096 {
        return Err(ProtectionError::Denied);
    }
    let mut out = Vec::with_capacity(26 + sealed.envelope().len() + 16 + plain.len());
    out.extend_from_slice(magic);
    out.extend_from_slice(&[1, 1]);
    out.extend_from_slice(&(sealed.envelope().len() as u32).to_le_bytes());
    out.extend_from_slice(&(plain.len() as u32).to_le_bytes());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(sealed.envelope());
    let key = LessSafeKey::new(
        UnboundKey::new(&aead::AES_256_GCM, &*key).map_err(|_| ProtectionError::Denied)?,
    );
    let tag = key
        .seal_in_place_separate_tag(Nonce::assume_unique_for_key(nonce), Aad::from(&out), plain)
        .map_err(|_| ProtectionError::Denied)?;
    out.extend_from_slice(tag.as_ref());
    out.extend_from_slice(plain);
    Ok(out)
}

/// Authenticates the complete v1 header and its purpose-bound DPAPI-wrapped
/// AES key before lending the caller any plaintext. The caller wipes its buffer.
pub(crate) fn open_ordinary_record(
    bytes: &mut [u8],
    purpose: SecretPurpose,
) -> Result<&[u8], ProtectionError> {
    let denied = ProtectionError::Denied;
    let magic = magic(purpose)?;
    if bytes.len() < 43 || &bytes[..4] != magic || bytes[4..6] != [1, 1] {
        return Err(denied);
    }
    let sealed_len = u32::from_le_bytes(bytes[6..10].try_into().unwrap()) as usize;
    let plain_len = u32::from_le_bytes(bytes[10..14].try_into().unwrap()) as usize;
    if !(1..=4096).contains(&sealed_len)
        || plain_len > 20 * 1024 * 1024
        || bytes.len() != 26 + sealed_len + 16 + plain_len
    {
        return Err(denied);
    }
    let (aad, body) = bytes.split_at_mut(26 + sealed_len);
    let sealed = ProtectedBytes::from_envelope(aad[26..].to_vec());
    let key = SecretProtector::windows().unprotect(purpose, &sealed)?;
    let key =
        LessSafeKey::new(UnboundKey::new(&aead::AES_256_GCM, key.expose()).map_err(|_| denied)?);
    let nonce = Nonce::assume_unique_for_key(aad[14..26].try_into().unwrap());
    let (tag, ciphertext) = body.split_at_mut(16);
    let tag = Tag::try_from(&*tag).map_err(|_| denied)?;
    let plain = key
        .open_in_place_separate_tag(nonce, Aad::from(&*aad), tag, ciphertext, 0..)
        .map_err(|_| denied)?;
    Ok(plain)
}
