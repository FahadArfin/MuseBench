//! Disposable Finance migration key lane. No file paths or plaintext records enter
//! this process; only one generated Finance data key can be sealed and reopened.
#[cfg(windows)]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use musebench_platform::{
        protection::{ProtectedBytes, SecretBytes, SecretProtector, SecretPurpose},
        storage::FixtureCapability,
    };
    use std::{
        io::{self, BufRead, Read, Write},
        path::Path,
    };
    use zeroize::Zeroize;
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 2 || args[0] != "--synthetic-finance-migration" {
        return Err("invalid fixture invocation".into());
    }
    let _fixture = FixtureCapability::open(Path::new(&args[1]))?;
    let protector = SecretProtector::windows();
    let stdin = io::stdin();
    let mut stdout = io::stdout().lock();
    let mut sealed: Option<Vec<u8>> = None;
    let mut opens = 0u8;
    let mut input = stdin.lock();
    loop {
        let mut line = Vec::new();
        let count = input.by_ref().take(8193).read_until(b'\n', &mut line)?;
        if count == 0 {
            break;
        }
        if count > 8192 || line.last() != Some(&b'\n') {
            line.zeroize();
            return Err("invalid request".into());
        }
        let parsed = serde_json::from_slice(&line);
        line.zeroize();
        let mut value: serde_json::Value = parsed?;
        let object = value.as_object_mut().ok_or("invalid request")?;
        let method = object
            .get("method")
            .and_then(|v| v.as_str())
            .ok_or("invalid request")?
            .to_owned();
        let result = match method.as_str() {
            "available" if object.len() == 1 => {
                serde_json::json!({"available":protector.available(SecretPurpose::Finance)})
            }
            "sealKey" if object.len() == 2 && sealed.is_none() => {
                let mut encoded = match object.remove("key") {
                    Some(serde_json::Value::String(value)) => value,
                    _ => return Err("invalid key".into()),
                };
                let decoded = STANDARD.decode(encoded.as_bytes())?;
                encoded.zeroize();
                let key = SecretBytes::new(decoded);
                if key.expose().len() != 32 {
                    return Err("invalid key".into());
                }
                let output = protector
                    .protect(SecretPurpose::Finance, key.expose())?
                    .envelope()
                    .to_vec();
                let result = serde_json::json!({"sealed":STANDARD.encode(&output)});
                sealed = Some(output);
                result
            }
            "openKey" if object.len() == 2 && opens < 2 && sealed.is_some() => {
                let mut encoded = match object.remove("sealed") {
                    Some(serde_json::Value::String(value)) => value,
                    _ => return Err("invalid envelope".into()),
                };
                let bytes = STANDARD.decode(encoded.as_bytes())?;
                encoded.zeroize();
                if Some(&bytes) != sealed.as_ref() {
                    return Err("wrong envelope".into());
                }
                let key = protector.unprotect(
                    SecretPurpose::Finance,
                    &ProtectedBytes::from_envelope(bytes),
                )?;
                if key.expose().len() != 32 {
                    return Err("invalid key".into());
                }
                opens += 1;
                serde_json::json!({"key":STANDARD.encode(key.expose())})
            }
            _ => return Err("invalid request".into()),
        };
        writeln!(stdout, "{}", result)?;
        stdout.flush()?;
    }
    Ok(())
}
#[cfg(not(windows))]
fn run() -> Result<(), Box<dyn std::error::Error>> {
    Err("Windows DPAPI required".into())
}
fn main() {
    if run().is_err() {
        eprintln!("Synthetic Finance key lane failed");
        std::process::exit(1);
    }
}
