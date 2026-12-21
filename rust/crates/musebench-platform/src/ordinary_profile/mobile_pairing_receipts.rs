//! The protected mobile record owns replay prevention. Only a newly published
//! pending receipt may release a command to the desktop.
use super::*;
use musebench_core::work::{document::js_whitespace, json::js_stringify};
use serde_json::json;

type Reply = (u16, Value);

pub(super) struct Command {
    pub(super) kind: String,
    pub(super) task_id: String,
    pub(super) request_id: String,
    pub(super) snapshot_id: Option<String>,
    pub(super) text: Option<String>,
}

struct Request {
    command: Command,
    issued_at: i64,
    fingerprint: String,
}

fn reject(code: u16, error: &str) -> Reply {
    (code, json!({"error":error}))
}

pub(super) fn valid_request_id(id: &str) -> bool {
    id.len() == 36 && id.bytes().all(|c| matches!(c, b'-' | b'a'..=b'f' | b'0'..=b'9'))
}

fn validate(body: &[u8]) -> Result<Request, Reply> {
    let input: Value = serde_json::from_slice(body).map_err(|_| reject(400, "Invalid JSON."))?;
    let invalid = || reject(400, "Invalid companion command.");
    if input.as_object().ok_or_else(invalid)?.keys().any(|k| {
        !matches!(
            k.as_str(),
            "kind" | "taskId" | "requestId" | "issuedAt" | "text" | "snapshotId"
        )
    }) {
        return Err(invalid());
    }
    let kind = input["kind"].as_str().ok_or_else(invalid)?;
    let task_id = input["taskId"].as_str().ok_or_else(invalid)?;
    let request_id = input["requestId"].as_str().ok_or_else(invalid)?;
    let snapshot_id = match input.get("snapshotId") {
        None => None,
        Some(Value::String(id)) if id.strip_prefix("v1:").is_some_and(|suffix| {
            suffix.len() == 32 && suffix.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        }) => Some(id.clone()),
        _ => return Err(invalid()),
    };
    let issued = input["issuedAt"].as_f64().ok_or_else(invalid)?;
    if !matches!(kind, "select" | "send" | "stop")
        || !companion_id(task_id)
        || !valid_request_id(request_id)
        || issued.fract() != 0.0
        || issued.abs() > 9_007_199_254_740_991.0
    {
        return Err(invalid());
    }
    let text = if kind == "send" {
        let Some(text) = input["text"].as_str().filter(|s| {
            !s.trim_matches(js_whitespace).is_empty() && s.encode_utf16().count() <= 16_000
        }) else {
            return Err(reject(400, "Use a message up to 16,000 characters."));
        };
        Some(text.to_owned())
    } else {
        if input.get("text").is_some() {
            return Err(reject(400, "Unexpected command text."));
        }
        None
    };
    // Electron fingerprints JSON.stringify(input), including the client's
    // property order, independent of whitespace and JSON escape spelling.
    let serialized = Zeroizing::new(js_stringify(&input).map_err(|_| invalid())?);
    Ok(Request {
        command: Command {
            kind: kind.into(),
            task_id: task_id.into(),
            request_id: request_id.into(),
            snapshot_id,
            text,
        },
        issued_at: issued as i64,
        fingerprint: hex(&Sha256::digest(serialized.as_bytes())),
    })
}

fn clean(message: &str) -> String {
    let mut remaining = 300usize;
    message
        .chars()
        .take_while(|c| {
            let Some(left) = remaining.checked_sub(c.len_utf16()) else {
                return false;
            };
            remaining = left;
            true
        })
        .map(|c| if c < ' ' || c == '\u{7f}' { ' ' } else { c })
        .collect()
}

fn public_receipt(item: &Value) -> Value {
    let mut result = json!({
        "requestId":item["requestId"].as_str(),
        "status":item["status"].as_str().unwrap_or("unknown")
    });
    if let Some(message) = item["error"].as_str().filter(|s| !s.is_empty()) {
        result["error"] = Value::String(clean(message));
    }
    result
}

/// Resolve one receipt from an already authenticated device record. Absence
/// is identical for a missing, pruned, or another device's request ID.
pub(super) fn lookup(record: &Value, device: &str, request_id: &str) -> Result<Value, MobileDevicesError> {
    if !valid_request_id(request_id) {
        return Err(MobileDevicesError::Invalid);
    }
    let mut matches = record["receipts"].as_array().ok_or(MobileDevicesError::Invalid)?
        .iter().filter(|row| row["deviceId"].as_str() == Some(device)
            && row["requestId"].as_str() == Some(request_id));
    let receipt = match matches.next() {
        None => Value::Null,
        Some(row) => {
            if matches.next().is_some() || !matches!(row["status"].as_str(), Some("pending" | "completed" | "failed" | "unknown")) {
                return Err(MobileDevicesError::Invalid);
            }
            public_receipt(row)
        }
    };
    Ok(json!({"requestId":request_id,"receipt":receipt}))
}

pub(super) fn list(record: &Value, device: &str) -> Value {
    const LIMIT: usize = 40;
    const RECENT: usize = 32;
    let rows: Vec<_> = record["receipts"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter(|r| r["deviceId"] == device)
        .collect();
    let recent = rows.len().min(RECENT);
    // Preserve the newest events even when older requests remain unsettled.
    // Use the other eight slots for older pending receipts, then unknown
    // outcomes. Pending commands can still settle; a reported unknown lets
    // the device distinguish uncertainty from a missing receipt.
    let older = rows.iter().enumerate().skip(recent);
    let mut selected: Vec<_> = (0..recent)
        .chain(
            older.clone()
                .filter(|(_, row)| row["status"] == "pending")
                .chain(older.clone().filter(|(_, row)| row["status"] == "unknown"))
                .chain(older.filter(|(_, row)| {
                    !matches!(row["status"].as_str(), Some("pending" | "unknown"))
                }))
                .map(|(index, _)| index)
                .take(LIMIT - recent),
        )
        .collect();
    // The original client expects oldest-to-newest display order. Sorting
    // by the reverse storage index restores that order without duplicates.
    selected.sort_unstable_by(|a, b| b.cmp(a));
    Value::Array(selected.into_iter().map(|index| public_receipt(rows[index])).collect())
}

enum Admission {
    New(Value),
    Replay(Value),
}

fn reserve(
    rows: &mut Vec<Value>,
    device: &str,
    request: &Request,
    clock: u64,
) -> Result<Admission, Reply> {
    let request_id = request.command.request_id.as_str();
    if let Some(prior) = rows
        .iter()
        .find(|r| r["deviceId"] == device && r["requestId"] == request_id)
    {
        if prior["fingerprint"] != request.fingerprint {
            return Err(reject(409, "Request ID was already used."));
        }
        return Ok(Admission::Replay(public_receipt(prior)));
    }
    if i128::from(clock).abs_diff(i128::from(request.issued_at)) > 600_000 {
        return Err(reject(
            400,
            "Command expired. Check the device clock and try again.",
        ));
    }
    rows.retain(|r| {
        r["status"] == "pending"
            || r["issuedAt"]
                .as_i64()
                .is_some_and(|at| i128::from(clock) - i128::from(at) < 86_400_000)
    });
    if rows.len() >= 2_000 {
        return Err(reject(
            429,
            "Companion request limit reached. Try again later.",
        ));
    }
    let item = json!({
        "deviceId":device,
        "requestId":request_id,
        "issuedAt":request.issued_at,
        "fingerprint":request.fingerprint,
        "status":"pending"
    });
    let result = public_receipt(&item);
    rows.push(item);
    Ok(Admission::New(result))
}

pub(super) fn accept(
    profile: &Arc<OrdinaryProfile>,
    shared: &Shared,
    hash: &[u8; 32],
    device: &str,
    body: &[u8],
) -> Result<(Value, Option<Command>), Reply> {
    let request = validate(body)?;
    let storage_error = |error| {
        if error == MobileDevicesError::Unknown {
            shared.stopping.store(true, Ordering::Release);
        }
        reject(503, "The desktop could not confirm the companion request.")
    };
    let mut owner = SavedMobileDevices::open(profile.clone()).map_err(storage_error)?;
    let mut immediate = None;
    let saved = owner.update(|record| {
        if shared.stopping.load(Ordering::Acquire)
            || !shared.endpoint.current()
            || protected_identity(record)? != shared.protected_identity
        {
            return Err(MobileDevicesError::Conflict);
        }
        let decision = if paired_id(record, hash)?.as_deref() != Some(device) {
            Err(reject(401, "Device was revoked."))
        } else {
            let rows = record["receipts"]
                .as_array_mut()
                .ok_or(MobileDevicesError::Invalid)?;
            reserve(rows, device, &request, now())
        };
        // Returning an error from update leaves the protected file untouched.
        // Replays and rejections have their own response, never a new command.
        immediate = Some(match decision {
            Ok(Admission::New(receipt)) => return Ok(receipt),
            Ok(Admission::Replay(receipt)) => Ok((receipt, None)),
            Err(reply) => Err(reply),
        });
        Err(MobileDevicesError::Conflict)
    });
    if let Some(response) = immediate {
        return response;
    }
    Ok((saved.map_err(storage_error)?, Some(request.command)))
}

fn settle(
    rows: &mut [Value],
    device: &str,
    request_id: &str,
    status: &str,
    error: Option<&str>,
) -> Result<(), MobileDevicesError> {
    if !matches!(status, "completed" | "failed" | "unknown") {
        return Err(MobileDevicesError::Invalid);
    }
    let mut matching = rows
        .iter_mut()
        .filter(|r| r["deviceId"] == device && r["requestId"] == request_id);
    let row = matching.next().ok_or(MobileDevicesError::Conflict)?;
    if matching.next().is_some() || row["status"] != "pending" {
        return Err(MobileDevicesError::Conflict);
    }
    row["status"] = Value::String(status.into());
    if let Some(message) = error.filter(|_| status != "completed") {
        row["error"] = Value::String(clean(message));
    }
    Ok(())
}

pub(super) fn complete(
    profile: &Arc<OrdinaryProfile>,
    shared: &Shared,
    device: &str,
    request_id: &str,
    status: &str,
    error: Option<&str>,
) -> Result<(), MobileDevicesError> {
    // A concurrent revocation may change the file after open. Settle the
    // original pending row even then, without restoring a revoked grant.
    let save = || {
        let mut owner = SavedMobileDevices::open(profile.clone())?;
        owner.update(|record| {
            if protected_identity(record)? != shared.protected_identity {
                return Err(MobileDevicesError::Conflict);
            }
            let rows = record["receipts"]
                .as_array_mut()
                .ok_or(MobileDevicesError::Invalid)?;
            settle(rows, device, request_id, status, error)
        })
    };
    let result = match save() {
        Err(MobileDevicesError::Conflict) => save(),
        other => other,
    };
    if result.is_err() {
        // Do not continue serving an indeterminate outcome as pending.
        // Listener startup recovers interrupted receipts as unknown.
        shared.stopping.store(true, Ordering::Release);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "12345678-1234-4234-8234-abcdef012345";
    const CLOCK: u64 = 1_700_000_000_000;
    const BODY: &[u8] = br#"{"kind":"send","taskId":"chat_1","requestId":"12345678-1234-4234-8234-abcdef012345","issuedAt":1700000000000,"text":"hello"}"#;

    #[test]
    fn validates_the_original_command_and_fingerprints_js_serialization() {
        let request = validate(br#"{ "kind":"send","taskId":"chat_1","requestId":"12345678-1234-4234-8234-abcdef012345","issuedAt":1.7e12,"text":"\u0068ello" }"#).unwrap();
        assert_eq!(request.fingerprint, hex(&Sha256::digest(BODY)));
        assert_eq!(request.command.text.as_deref(), Some("hello"));
        let mut input: Value = serde_json::from_slice(BODY).unwrap();
        let parse = |input: &Value| validate(&serde_json::to_vec(input).unwrap());
        input["text"] = json!("😀".repeat(8_000));
        assert!(parse(&input).is_ok());
        input["text"] = json!("😀".repeat(8_001));
        assert!(parse(&input).is_err());
        input["text"] = json!("\u{feff}\n");
        assert!(parse(&input).is_err());
        input["kind"] = json!("stop");
        input["text"] = Value::Null;
        assert!(parse(&input).is_err());
        input.as_object_mut().unwrap().remove("text");
        assert!(parse(&input).is_ok());
        for (key, bad) in [
            ("kind", json!("shell")),
            ("taskId", json!("a/b")),
            ("requestId", json!(ID.to_uppercase())),
            ("issuedAt", json!(9_007_199_254_740_992u64)),
            ("issuedAt", json!(0.5)),
            ("extra", json!(true)),
        ] {
            let mut invalid = input.clone();
            invalid[key] = bad;
            assert!(parse(&invalid).is_err());
        }
    }

    #[test]
    fn mobile_snapshot_echo_is_validated_and_bound_to_the_original_receipt() {
        let mut body: Value = serde_json::from_slice(BODY).unwrap();
        let parse = |input: &Value| validate(&serde_json::to_vec(input).unwrap());
        assert!(parse(&body).unwrap().command.snapshot_id.is_none());
        for invalid in [
            Value::Null, json!(1), json!("v1:abc"),
            json!("v2:00000000000000000000000000000001"),
            json!("v1:0000000000000000000000000000000z"),
        ] {
            body["snapshotId"] = invalid;
            assert!(parse(&body).is_err());
        }

        body["snapshotId"] = json!("v1:00000000000000000000000000000001");
        let request = parse(&body).unwrap();
        let mut rows = Vec::new();
        assert!(matches!(reserve(&mut rows, "a", &request, CLOCK), Ok(Admission::New(_))));
        assert!(rows[0].get("snapshotId").is_none());
        assert!(matches!(reserve(&mut rows, "a", &request, CLOCK), Ok(Admission::Replay(_))));
        body["snapshotId"] = json!("v1:00000000000000000000000000000002");
        assert!(matches!(reserve(&mut rows, "a", &parse(&body).unwrap(), CLOCK), Err((409, _))));
        assert!(matches!(reserve(&mut rows, "a", &validate(BODY).unwrap(), CLOCK), Err((409, _))));
    }

    #[test]
    fn retries_are_bound_to_the_original_device_and_precede_expiry_checks() {
        let mut rows = Vec::new();
        let request = validate(BODY).unwrap();
        assert!(matches!(
            reserve(&mut rows, "a", &request, CLOCK + 600_001),
            Err((400, _))
        ));
        assert!(matches!(
            reserve(&mut rows, "a", &request, CLOCK - 600_000),
            Ok(Admission::New(_))
        ));
        assert!(rows[0].get("text").is_none());
        assert!(matches!(
            reserve(&mut rows, "a", &request, CLOCK),
            Ok(Admission::Replay(_))
        ));
        assert!(matches!(
            reserve(&mut rows, "b", &request, CLOCK),
            Ok(Admission::New(_))
        ));
        settle(&mut rows, "a", ID, "unknown", Some("check\nfirst")).unwrap();
        settle(&mut rows, "b", ID, "completed", None).unwrap();
        assert!(settle(&mut rows, "a", ID, "completed", None).is_err());
        let late = CLOCK + 86_400_001;
        let Admission::Replay(replay) = reserve(&mut rows, "a", &request, late).unwrap() else {
            panic!()
        };
        assert_eq!(
            replay,
            json!({"requestId":ID,"status":"unknown","error":"check first"})
        );
        let changed = validate(
            std::str::from_utf8(BODY)
                .unwrap()
                .replace("hello", "changed")
                .as_bytes(),
        )
        .unwrap();
        assert!(matches!(
            reserve(&mut rows, "a", &changed, late),
            Err((409, _))
        ));
        assert_eq!(rows.len(), 2);
        assert_eq!(
            list(&json!({"receipts": rows}), "b"),
            json!([{"requestId":ID,"status":"completed"}])
        );
    }

    #[test]
    fn an_interrupted_request_is_unknown_after_restart_and_cannot_run_again() {
        let mut rows = Vec::new();
        let request = validate(BODY).unwrap();
        reserve(&mut rows, "a", &request, CLOCK).unwrap();
        reserve(&mut rows, "b", &request, CLOCK).unwrap();
        settle(&mut rows, "b", ID, "failed", Some("busy")).unwrap();
        let mut record = json!({"receipts":rows});
        recover_mobile_receipts(&mut record).unwrap();
        let rows = record["receipts"].as_array_mut().unwrap();
        let Admission::Replay(replay) = reserve(rows, "a", &request, CLOCK).unwrap() else {
            panic!()
        };
        assert_eq!(replay, json!({"requestId":ID,"status":"unknown"}));
        assert_eq!(
            list(&record, "b"),
            json!([{"requestId":ID,"status":"failed","error":"busy"}])
        );
    }

    #[test]
    fn prunes_only_old_settled_receipts_and_limits_history_per_device() {
        let request = validate(BODY).unwrap();
        let mut rows: Vec<_> = (0..2_000).map(|n| json!({
            "deviceId":"a","requestId":n.to_string(),"issuedAt":CLOCK-86_400_000,"status":"pending"
        })).collect();
        assert!(matches!(
            reserve(&mut rows, "b", &request, CLOCK),
            Err((429, _))
        ));
        settle(&mut rows, "a", "0", "failed", Some("error")).unwrap();
        assert!(matches!(
            reserve(&mut rows, "b", &request, CLOCK),
            Ok(Admission::New(_))
        ));
        assert_eq!(rows.len(), 2_000);
        assert_eq!(rows[0]["requestId"], "1");
        let page = list(&json!({"receipts":rows}), "a");
        assert_eq!(page.as_array().unwrap().len(), 40);
        assert_eq!(page[0]["requestId"], "1960");
        assert_eq!(page[39]["requestId"], "1999");
    }
}
