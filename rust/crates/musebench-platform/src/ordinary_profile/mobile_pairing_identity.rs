//! Private, transient TLS identity for the original protected mobile record.
//! Windows CNG generates an ephemeral RSA key; neither a key container nor a
//! certificate store entry is persisted. Only the owner's protected JSON commit
//! may persist the resulting PEM values.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use rustls::pki_types::{pem::PemObject, CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};
use std::ffi::c_void;
use windows::{
    core::{w, PCSTR, PCWSTR, PSTR, PWSTR},
    Win32::{
        Foundation::{FILETIME, SYSTEMTIME},
        Security::Cryptography::*,
    },
};

pub(super) struct MobileTlsIdentity {
    pub(super) config: Arc<rustls::ServerConfig>,
    pub(super) fingerprint: String,
}
struct KeyProvider(NCRYPT_PROV_HANDLE);
impl Drop for KeyProvider {
    fn drop(&mut self) {
        unsafe {
            let _ = NCryptFreeObject(NCRYPT_HANDLE(self.0 .0));
        }
    }
}
struct Key(NCRYPT_KEY_HANDLE);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = NCryptFreeObject(NCRYPT_HANDLE(self.0 .0));
        }
    }
}
struct Certificate(*const CERT_CONTEXT);
impl Drop for Certificate {
    fn drop(&mut self) {
        unsafe {
            let _ = CertFreeCertificateContext(Some(self.0));
        }
    }
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn FileTimeToSystemTime(file: *const FILETIME, system: *mut SYSTEMTIME) -> i32;
}
const EPOCH_MS: u64 = 11_644_473_600_000;
const DAY: u64 = 86_400_000;
fn system_time(ms: u64) -> Result<SYSTEMTIME, MobileDevicesError> {
    let ticks = ms
        .checked_add(EPOCH_MS)
        .and_then(|v| v.checked_mul(10_000))
        .ok_or(MobileDevicesError::Invalid)?;
    let f = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let mut out = SYSTEMTIME::default();
    if unsafe { FileTimeToSystemTime(&f, &mut out) } == 0 {
        return Err(MobileDevicesError::Invalid);
    }
    Ok(out)
}
fn millis(f: FILETIME) -> Result<u64, MobileDevicesError> {
    let ticks = (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    (ticks / 10_000)
        .checked_sub(EPOCH_MS)
        .ok_or(MobileDevicesError::Invalid)
}
fn pem(label: &str, bytes: &[u8]) -> String {
    let encoded = Zeroizing::new(STANDARD.encode(bytes));
    let mut s = format!("-----BEGIN {label}-----\n");
    for part in encoded.as_bytes().chunks(64) {
        s.push_str(std::str::from_utf8(part).expect("base64"));
        s.push('\n');
    }
    s.push_str(&format!("-----END {label}-----\n"));
    s
}
fn encode(kind: PCSTR, value: *const c_void) -> Result<Vec<u8>, MobileDevicesError> {
    let mut n = 0;
    unsafe {
        CryptEncodeObjectEx(
            X509_ASN_ENCODING,
            kind,
            value,
            CRYPT_ENCODE_OBJECT_FLAGS(0),
            None,
            None,
            &mut n,
        )
    }
    .map_err(|_| MobileDevicesError::Unavailable)?;
    if n == 0 || n > 64 * 1024 {
        return Err(MobileDevicesError::Invalid);
    }
    let mut out = vec![0u8; n as usize];
    unsafe {
        CryptEncodeObjectEx(
            X509_ASN_ENCODING,
            kind,
            value,
            CRYPT_ENCODE_OBJECT_FLAGS(0),
            None,
            Some(out.as_mut_ptr().cast()),
            &mut n,
        )
    }
    .map_err(|_| MobileDevicesError::Unavailable)?;
    out.truncate(n as usize);
    Ok(out)
}
fn generate(now_ms: u64) -> Result<(String, Zeroizing<String>), MobileDevicesError> {
    let mut provider = NCRYPT_PROV_HANDLE::default();
    unsafe { NCryptOpenStorageProvider(&mut provider, MS_KEY_STORAGE_PROVIDER, 0) }
        .map_err(|_| MobileDevicesError::Unavailable)?;
    let provider = KeyProvider(provider);
    let mut key = NCRYPT_KEY_HANDLE::default();
    unsafe {
        NCryptCreatePersistedKey(
            provider.0,
            &mut key,
            NCRYPT_RSA_ALGORITHM,
            PCWSTR::null(),
            CERT_KEY_SPEC(0),
            NCRYPT_SILENT_FLAG,
        )
    }
    .map_err(|_| MobileDevicesError::Unavailable)?;
    let key = Key(key);
    unsafe {
        NCryptSetProperty(
            NCRYPT_HANDLE(key.0 .0),
            NCRYPT_LENGTH_PROPERTY,
            &2048u32.to_le_bytes(),
            NCRYPT_SILENT_FLAG,
        )
    }
    .map_err(|_| MobileDevicesError::Unavailable)?;
    let policy = NCRYPT_ALLOW_EXPORT_FLAG | NCRYPT_ALLOW_PLAINTEXT_EXPORT_FLAG;
    unsafe {
        NCryptSetProperty(
            NCRYPT_HANDLE(key.0 .0),
            NCRYPT_EXPORT_POLICY_PROPERTY,
            &policy.to_le_bytes(),
            NCRYPT_SILENT_FLAG,
        )
    }
    .map_err(|_| MobileDevicesError::Unavailable)?;
    unsafe { NCryptFinalizeKey(key.0, NCRYPT_SILENT_FLAG) }
        .map_err(|_| MobileDevicesError::Unavailable)?;
    let mut size = 0u32;
    unsafe {
        NCryptExportKey(
            key.0,
            None,
            NCRYPT_PKCS8_PRIVATE_KEY_BLOB,
            None,
            None,
            &mut size,
            NCRYPT_SILENT_FLAG,
        )
    }
    .map_err(|_| MobileDevicesError::Unavailable)?;
    if !(1..=65536).contains(&size) {
        return Err(MobileDevicesError::Invalid);
    }
    let mut secret = Zeroizing::new(vec![0u8; size as usize]);
    unsafe {
        NCryptExportKey(
            key.0,
            None,
            NCRYPT_PKCS8_PRIVATE_KEY_BLOB,
            None,
            Some(secret.as_mut_slice()),
            &mut size,
            NCRYPT_SILENT_FLAG,
        )
    }
    .map_err(|_| MobileDevicesError::Unavailable)?;
    secret.truncate(size as usize);
    let mut subject_len = 0u32;
    unsafe {
        CertStrToNameW(
            X509_ASN_ENCODING,
            w!("CN=MuseBench desktop"),
            CERT_X500_NAME_STR,
            None,
            None,
            &mut subject_len,
            None,
        )
    }
    .map_err(|_| MobileDevicesError::Unavailable)?;
    if !(1..=65536).contains(&subject_len) {
        return Err(MobileDevicesError::Invalid);
    }
    let mut subject = vec![0u8; subject_len as usize];
    unsafe {
        CertStrToNameW(
            X509_ASN_ENCODING,
            w!("CN=MuseBench desktop"),
            CERT_X500_NAME_STR,
            None,
            Some(subject.as_mut_ptr()),
            &mut subject_len,
            None,
        )
    }
    .map_err(|_| MobileDevicesError::Unavailable)?;
    let subject_blob = CRYPT_INTEGER_BLOB {
        cbData: subject_len,
        pbData: subject.as_mut_ptr(),
    };
    let mut hostname: Vec<u16> = "localhost\0".encode_utf16().collect();
    let mut ip = [127u8, 0, 0, 1];
    let mut names = [
        CERT_ALT_NAME_ENTRY {
            dwAltNameChoice: 3,
            Anonymous: CERT_ALT_NAME_ENTRY_0 {
                pwszDNSName: PWSTR(hostname.as_mut_ptr()),
            },
        },
        CERT_ALT_NAME_ENTRY {
            dwAltNameChoice: 8,
            Anonymous: CERT_ALT_NAME_ENTRY_0 {
                IPAddress: CRYPT_INTEGER_BLOB {
                    cbData: 4,
                    pbData: ip.as_mut_ptr(),
                },
            },
        },
    ];
    let alt = CERT_ALT_NAME_INFO {
        cAltEntry: 2,
        rgAltEntry: names.as_mut_ptr(),
    };
    let mut alt_der = encode(
        X509_ALTERNATE_NAME,
        (&alt as *const CERT_ALT_NAME_INFO).cast(),
    )?;
    let constraints = CERT_BASIC_CONSTRAINTS2_INFO {
        fCA: true.into(),
        fPathLenConstraint: false.into(),
        dwPathLenConstraint: 0,
    };
    let mut ca_der = encode(
        X509_BASIC_CONSTRAINTS2,
        (&constraints as *const CERT_BASIC_CONSTRAINTS2_INFO).cast(),
    )?;
    let mut extensions = [
        CERT_EXTENSION {
            pszObjId: PSTR(szOID_BASIC_CONSTRAINTS2.0 as *mut u8),
            fCritical: false.into(),
            Value: CRYPT_INTEGER_BLOB {
                cbData: ca_der.len() as u32,
                pbData: ca_der.as_mut_ptr(),
            },
        },
        CERT_EXTENSION {
            pszObjId: PSTR(szOID_SUBJECT_ALT_NAME2.0 as *mut u8),
            fCritical: false.into(),
            Value: CRYPT_INTEGER_BLOB {
                cbData: alt_der.len() as u32,
                pbData: alt_der.as_mut_ptr(),
            },
        },
    ];
    let ext = CERT_EXTENSIONS {
        cExtension: 2,
        rgExtension: extensions.as_mut_ptr(),
    };
    let algorithm = CRYPT_ALGORITHM_IDENTIFIER {
        pszObjId: PSTR(szOID_RSA_SHA256RSA.0 as *mut u8),
        Parameters: CRYPT_INTEGER_BLOB::default(),
    };
    let start = system_time(now_ms)?;
    let end = system_time(
        now_ms
            .checked_add(365 * DAY)
            .ok_or(MobileDevicesError::Invalid)?,
    )?;
    let ctx = unsafe {
        CertCreateSelfSignCertificate(
            Some(HCRYPTPROV_OR_NCRYPT_KEY_HANDLE(key.0 .0)),
            &subject_blob,
            CERT_CREATE_SELFSIGN_NO_KEY_INFO,
            None,
            Some(&algorithm),
            Some(&start),
            Some(&end),
            Some(&ext),
        )
    };
    if ctx.is_null() {
        return Err(MobileDevicesError::Unavailable);
    }
    let ctx = Certificate(ctx);
    let info = unsafe { (*ctx.0).pCertInfo.as_ref() }.ok_or(MobileDevicesError::Invalid)?;
    let oid = info.SignatureAlgorithm.pszObjId.0;
    if oid.is_null()
        || unsafe { std::ffi::CStr::from_ptr(oid.cast()) }.to_bytes() != b"1.2.840.113549.1.1.11"
    {
        return Err(MobileDevicesError::Invalid);
    }
    let (encoded, length) = unsafe { ((*ctx.0).pbCertEncoded, (*ctx.0).cbCertEncoded as usize) };
    if encoded.is_null() || length == 0 || length > 64 * 1024 {
        return Err(MobileDevicesError::Invalid);
    }
    let bytes = unsafe { std::slice::from_raw_parts(encoded, length) };
    Ok((
        pem("CERTIFICATE", bytes),
        Zeroizing::new(pem("PRIVATE KEY", &secret)),
    ))
}
fn parse(
    cert: &str,
    key: &str,
    now_ms: u64,
) -> Result<(MobileTlsIdentity, u64), MobileDevicesError> {
    let cert = cert.trim();
    let key = key.trim();
    if cert.len() > 128 * 1024
        || key.len() > 128 * 1024
        || cert.matches("-----BEGIN ").count() != 1
        || key.matches("-----BEGIN ").count() != 1
        || cert.matches("-----END ").count() != 1
        || key.matches("-----END ").count() != 1
        || !cert.starts_with("-----BEGIN CERTIFICATE-----")
        || !cert.ends_with("-----END CERTIFICATE-----")
        || !["PRIVATE KEY", "RSA PRIVATE KEY", "EC PRIVATE KEY"]
            .iter()
            .any(|label| {
                key.starts_with(&format!("-----BEGIN {label}-----"))
                    && key.ends_with(&format!("-----END {label}-----"))
            })
    {
        return Err(MobileDevicesError::Invalid);
    }
    let der = CertificateDer::from_pem_slice(cert.as_bytes())
        .map_err(|_| MobileDevicesError::Invalid)?
        .into_owned();
    let privkey = PrivateKeyDer::from_pem_slice(key.as_bytes())
        .map_err(|_| MobileDevicesError::Invalid)?
        .clone_key();
    let ctx = unsafe { CertCreateCertificateContext(X509_ASN_ENCODING, der.as_ref()) };
    if ctx.is_null() {
        return Err(MobileDevicesError::Invalid);
    }
    let ctx = Certificate(ctx);
    let (encoded, length) = unsafe { ((*ctx.0).pbCertEncoded, (*ctx.0).cbCertEncoded as usize) };
    if encoded.is_null()
        || length != der.len()
        || unsafe { std::slice::from_raw_parts(encoded, length) } != der.as_ref()
    {
        return Err(MobileDevicesError::Invalid);
    }
    let info = unsafe { (*ctx.0).pCertInfo.as_ref() }.ok_or(MobileDevicesError::Invalid)?;
    let from = millis(info.NotBefore)?;
    let until = millis(info.NotAfter)?;
    if from > now_ms || until <= from {
        return Err(MobileDevicesError::Invalid);
    }
    let config = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| MobileDevicesError::Unavailable)?
    .with_no_client_auth()
    .with_single_cert(vec![der.clone()], privkey)
    .map_err(|_| MobileDevicesError::Invalid)?;
    Ok((
        MobileTlsIdentity {
            config: Arc::new(config),
            fingerprint: format!("{:x}", Sha256::digest(der.as_ref())),
        },
        until,
    ))
}
pub(super) fn prepare(
    record: &mut Value,
    now_ms: u64,
) -> Result<MobileTlsIdentity, MobileDevicesError> {
    let had_certificate = record.get("cert").is_some_and(|v| !v.is_null());
    let cert = record.get("cert").filter(|v| !v.is_null());
    let key = record.get("key").filter(|v| !v.is_null());
    let replace = match (cert, key) {
        (None, None) => true,
        (Some(c), Some(k)) => {
            let c = c.as_str().ok_or(MobileDevicesError::Invalid)?;
            let k = k.as_str().ok_or(MobileDevicesError::Invalid)?;
            let (identity, expires) = parse(c, k, now_ms)?;
            if expires > now_ms.checked_add(DAY).ok_or(MobileDevicesError::Invalid)? {
                return Ok(identity);
            }
            true
        }
        _ => return Err(MobileDevicesError::Invalid),
    };
    if replace {
        let (cert, key) = generate(now_ms)?;
        let (identity, _) = parse(&cert, &key, now_ms)?;
        let object = record.as_object_mut().ok_or(MobileDevicesError::Invalid)?;
        object.insert("cert".into(), Value::String(cert));
        object.insert("key".into(), Value::String(key.to_string()));
        if had_certificate {
            record["devices"] = serde_json::json!([]);
            record["receipts"] = serde_json::json!([]);
        }
        return Ok(identity);
    }
    Err(MobileDevicesError::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn original_node_reads_reopened_identity_and_rotation_clears_only_on_success() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let mut record = serde_json::json!({"version":1,"devices":[{"id":"fixture"}],"receipts":[{"id":"fixture"}],"opaque":{"unchanged":true}});
        let first = prepare(&mut record, now).unwrap();
        let snapshot = record.clone();
        let second = prepare(&mut record, now).unwrap();
        assert_eq!(first.fingerprint, second.fingerprint);
        assert!(record == snapshot);
        let mut child = std::process::Command::new("node")
            .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .arg("test/fixtures/native-mobile-identity-original.mjs")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(serde_json::to_string(&record).unwrap().as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let data: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(data["fingerprint"], first.fingerprint);
        let rotated = prepare(&mut record, now + 364 * DAY).unwrap();
        assert_ne!(rotated.fingerprint, first.fingerprint);
        assert_eq!(record["devices"], serde_json::json!([]));
        assert_eq!(record["receipts"], serde_json::json!([]));
        assert_eq!(record["opaque"], serde_json::json!({"unchanged":true}));
        let before = record.clone();
        let mut extra = CertificateDer::from_pem_slice(before["cert"].as_str().unwrap().as_bytes()).unwrap().as_ref().to_vec();
        extra.push(0);
        record["cert"] = Value::String(pem("CERTIFICATE", &extra));
        let malformed_certificate = record.clone();
        assert!(prepare(&mut record, now + 364 * DAY).is_err());
        assert!(record == malformed_certificate);
        record = before.clone();
        record["key"] = snapshot["key"].clone();
        let mismatch = record.clone();
        assert!(prepare(&mut record, now + 364 * DAY).is_err());
        assert!(record == mismatch);
        record = before.clone();
        record["key"] = serde_json::json!("invalid");
        let malformed = record.clone();
        assert!(prepare(&mut record, now + 364 * DAY).is_err());
        assert!(record == malformed);
        assert!(record != before);
    }
}
