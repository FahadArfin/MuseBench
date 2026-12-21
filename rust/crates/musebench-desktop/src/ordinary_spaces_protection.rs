//! Private, parent-request-bound Spaces key operations for the ordinary worker.
//! Only freshly generated 32-byte data keys cross this lane; there is no path,
//! account or provider authority. The caller wipes the frame after writing it.
use base64::{engine::general_purpose::STANDARD, Engine};
use musebench_bridge::{encode_frame, HostError};
use serde_json::{json, Value};
use zeroize::Zeroizing;

fn exact(value: &Value, keys: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|key| o.contains_key(*key)))
}
fn decode(value: &Value, max: usize) -> Result<Zeroizing<Vec<u8>>, ()> {
    let text = value.as_str().ok_or(())?;
    if text.len() > max.div_ceil(3) * 4 {
        return Err(());
    }
    let bytes = Zeroizing::new(STANDARD.decode(text).map_err(|_| ())?);
    let canonical = Zeroizing::new(STANDARD.encode(&*bytes));
    if bytes.is_empty() || bytes.len() > max || canonical.as_str() != text {
        return Err(());
    }
    Ok(bytes)
}
fn operation(method: &str, params: &Value) -> Result<Value, ()> {
    match method {
        "available" if exact(params, &[]) => (),
        "sealKey" if exact(params, &["key"]) => (),
        "openKey" if exact(params, &["sealed"]) => (),
        _ => return Err(()),
    }
    #[cfg(windows)]
    {
        use musebench_platform::protection::{
            ProtectedBytes, SecretBytes, SecretProtector, SecretPurpose,
        };
        let protector = SecretProtector::windows();
        match method {
            "available" => Ok(json!({"available":protector.available(SecretPurpose::Spaces)})),
            "sealKey" => {
                let key = decode(&params["key"], 32)?;
                if key.len() != 32 {
                    return Err(());
                }
                let sealed = protector
                    .protect(SecretPurpose::Spaces, &key)
                    .map_err(|_| ())?;
                if sealed.envelope().len() > 4096 {
                    return Err(());
                }
                Ok(json!({"sealed":STANDARD.encode(sealed.envelope())}))
            }
            "openKey" => {
                let sealed =
                    ProtectedBytes::from_envelope(decode(&params["sealed"], 4096)?.to_vec());
                let key: SecretBytes = protector
                    .unprotect(SecretPurpose::Spaces, &sealed)
                    .map_err(|_| ())?;
                if key.expose().len() != 32 {
                    return Err(());
                }
                Ok(json!({"key":STANDARD.encode(key.expose())}))
            }
            _ => Err(()),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (method, params);
        Err(())
    }
}
/// Admit only one nested call from the currently pending Spaces operation.
pub(super) fn response(
    value: &mut Value,
    generation: &str,
    parent: &str,
) -> Result<Zeroizing<Vec<u8>>, HostError> {
    if !exact(
        value,
        &[
            "protocol",
            "generation",
            "kind",
            "parentRequestId",
            "requestId",
            "method",
            "params",
        ],
    ) || value["protocol"] != 2
        || value["generation"] != generation
        || value["kind"] != "spaces.protection.request"
        || value["parentRequestId"] != parent
    {
        return Err(HostError::UnknownOutcome);
    }
    let request_id = value["requestId"]
        .as_str()
        .filter(|s| {
            s.strip_prefix("spaces-key-").is_some_and(|n| {
                !n.is_empty() && n.len() <= 20 && n.bytes().all(|c| c.is_ascii_digit())
            })
        })
        .ok_or(HostError::UnknownOutcome)?
        .to_owned();
    let method = value["method"]
        .as_str()
        .ok_or(HostError::UnknownOutcome)?
        .to_owned();
    let result = operation(&method, &value["params"]);
    // The request may contain a base64 plaintext key. Wipe it regardless of outcome.
    if let Some(Value::String(key)) = value.get_mut("params").and_then(|p| p.get_mut("key")) {
        zeroize::Zeroize::zeroize(key);
    }
    let mut out = json!({"protocol":2,"generation":generation,"kind":"spaces.protection.response","parentRequestId":parent,"requestId":request_id,"method":method});
    match result {
        Ok(result) => out["result"] = result,
        Err(()) => out["error"] = json!({"code":"unavailable"}),
    }
    let encoded = encode_frame(&out);
    if let Some(Value::String(key)) = out.get_mut("result").and_then(|p| p.get_mut("key")) {
        zeroize::Zeroize::zeroize(key);
    }
    encoded.map(Zeroizing::new)
}
