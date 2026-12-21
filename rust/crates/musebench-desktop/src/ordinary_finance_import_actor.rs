use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};

const LIMIT: usize = 16 * 1024 * 1024;

pub(super) fn matches_sample(displayed: &Value, reviewed: &Value) -> bool {
    let (Some(displayed), Some(reviewed)) = (displayed.as_array(), reviewed.as_array()) else {
        return false;
    };
    displayed.len() == reviewed.len()
        && displayed.iter().zip(reviewed).all(|(shown, source)| {
            let (Some(shown), Some(source)) = (shown.as_object(), source.as_object()) else {
                return false;
            };
            shown.len() == source.len() + 1
                && source.iter().all(|(k, v)| shown.get(k) == Some(v))
                && shown
                    .get("formattedAmount")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.is_empty() && s.len() <= 128)
        })
}

pub(super) fn accept_chunk(p: &Value, bytes: &mut Zeroizing<Vec<u8>>) -> Result<Value, HostError> {
    if !exact(p, &["phase", "offset", "data"])
        || p["phase"] != "chunk"
        || p["offset"].as_u64() != Some(bytes.len() as u64)
    {
        return Err(HostError::UnknownOutcome);
    }
    let encoded = p["data"]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 32768usize.div_ceil(3) * 4)
        .ok_or(HostError::UnknownOutcome)?;
    let chunk = Zeroizing::new(
        STANDARD
            .decode(encoded)
            .map_err(|_| HostError::UnknownOutcome)?,
    );
    if chunk.is_empty()
        || chunk.len() > 32768
        || bytes.len() + chunk.len() > LIMIT
        || STANDARD.encode(&*chunk) != encoded
    {
        return Err(HostError::UnknownOutcome);
    }
    bytes.extend_from_slice(&chunk);
    Ok(json!({"nextOffset":bytes.len()}))
}

// The original process must publish the exact same review it just showed the
// user. The actor keeps the payload digest out of UI-visible return values.
pub(super) fn take_proof(result: &mut Value, p: &Value) -> Result<Value, HostError> {
    let proof = result
        .as_object_mut()
        .and_then(|o| o.remove("nativeImport"))
        .ok_or(HostError::UnknownOutcome)?;
    let preview = &result["preview"];
    if proof["id"] != preview["id"]
        || proof["revision"] != result["revision"]
        || ["rows", "added", "duplicates"]
            .iter()
            .any(|k| proof[*k] != preview[*k])
        || proof["columns"] != p["columns"]
    {
        return Err(HostError::UnknownOutcome);
    }
    Ok(proof)
}
