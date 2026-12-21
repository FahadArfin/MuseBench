//! Bounded, synthetic fixture-file runner only. Not a production bridge.
use musebench_core::work::{self, WorkContext, WorkError};
use serde_json::Value;
use std::{io::Read, path::Path};
const MAX_BYTES: u64 = 32 * 1024 * 1024;

// WorkContext supplies an already-formatted clock value. Date parsing and clock
// normalization belong to the caller, not the portable Work domain. The synthetic
// fixture adapter admits only the shared four-digit canonical UTC convention.
fn canonical_context_now(now: &str) -> bool {
    let bytes = now.as_bytes();
    let separators = [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'.'),
        (23, b'Z'),
    ];
    if bytes.len() != 24
        || separators.iter().any(|(i, c)| bytes[*i] != *c)
        || bytes
            .iter()
            .enumerate()
            .any(|(i, c)| !separators.iter().any(|(j, _)| i == *j) && !c.is_ascii_digit())
    {
        return false;
    }
    let two = |i| u32::from(bytes[i] - b'0') * 10 + u32::from(bytes[i + 1] - b'0');
    let year = two(0) * 100 + two(2);
    let month = two(5);
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return false,
    };
    (1..=days).contains(&two(8)) && two(11) < 24 && two(14) < 60 && two(17) < 60
}

fn invalid(message: &str) -> WorkError {
    WorkError {
        name: "WorkFixtureAdapterError".into(),
        message: message.into(),
        code: Some("INVALID_WORK_FIXTURE".into()),
        path: None,
    }
}
fn run() -> Result<Value, WorkError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 2 || args[0] != "--request" || !Path::new(&args[1]).is_absolute() {
        return Err(invalid("Use --request <absolute-json-file>."));
    }
    let file = std::fs::File::open(&args[1]).map_err(|_| invalid("Request file unavailable."))?;
    if file
        .metadata()
        .map_err(|_| invalid("Request metadata unavailable."))?
        .len()
        > MAX_BYTES
    {
        return Err(invalid("Request exceeds 32 MiB."));
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid("Request file unreadable."))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid("Request exceeds 32 MiB."));
    }
    let request: Value = serde_json::from_slice(&bytes)
        .map_err(|_| invalid("Request must be supported JSON without lone UTF-16 surrogates."))?;
    let object = request
        .as_object()
        .ok_or_else(|| invalid("Expected request object."))?;
    if object.len() != 5
        || !["module", "export", "args", "now", "ids"]
            .iter()
            .all(|key| object.contains_key(*key))
    {
        return Err(invalid(
            "Request fields must be exactly module, export, args, now, ids.",
        ));
    }
    let module = request["module"]
        .as_str()
        .ok_or_else(|| invalid("Expected module string."))?;
    let export = request["export"]
        .as_str()
        .ok_or_else(|| invalid("Expected export string."))?;
    if work::json::utf16_len(module) > 512 || work::json::utf16_len(export) > 512 {
        return Err(invalid(
            "Module/export exceed the 512 UTF-16 unit adapter limit.",
        ));
    }
    let args = request["args"]
        .as_array()
        .ok_or_else(|| invalid("Expected args array."))?;
    let now = request["now"]
        .as_str()
        .ok_or_else(|| invalid("Expected explicit now string."))?;
    if !canonical_context_now(now) {
        return Err(invalid(
            "Expected canonical UTC timestamp YYYY-MM-DDTHH:mm:ss.sssZ for context now.",
        ));
    }
    let ids = request["ids"]
        .as_array()
        .ok_or_else(|| invalid("Expected explicit IDs array."))?
        .iter()
        .map(|id| {
            id.as_str()
                .map(str::to_owned)
                .ok_or_else(|| invalid("Expected string IDs."))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut context = WorkContext {
        now: now.into(),
        ids,
        next_id: 0,
    };
    let result = match (module, export) {
        // Test probes do not pollute the public Work export dispatcher.
        ("work-json-probe", "admit") => work::json::check_json_budget(
            args.first()
                .ok_or_else(|| invalid("Missing probe value."))?,
        )
        .map(|()| Value::Null),
        ("work-json-probe", "stringify") => work::json::js_stringify(
            args.first()
                .ok_or_else(|| invalid("Missing probe value."))?,
        )
        .map(Value::String),
        ("work-documents", "WorkDocumentValidationError") => Err(WorkError::document(
            args.first()
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("Expected error path string."))?,
            args.get(1)
                .and_then(Value::as_str)
                .ok_or_else(|| invalid("Expected error message string."))?,
            args.get(2).and_then(Value::as_str),
        )),
        _ => work::call(
            module,
            export,
            args,
            &mut context,
            &mut work::compat::NoCompatibility,
        ),
    };
    Ok(work::envelope(result, &context))
}
fn main() {
    let result =
        run().unwrap_or_else(|error| serde_json::json!({"ok":false,"error":error,"idsConsumed":0}));
    // Measure before allocation; transport diagnostics never include request/path content.
    let output_limit = if result["ok"] == false {
        8192
    } else {
        MAX_BYTES
    };
    let output = match work::json::js_json_utf8_len(&result) {
        Ok(size) if size as u64 <= output_limit => work::json::js_stringify(&result).unwrap(),
        _ => {
            let error =
                invalid("Output exceeds 32 MiB, diagnostic exceeds 8 KiB, or unsupported JSON.");
            serde_json::to_string(
                &serde_json::json!({"ok":false,"error":error,"idsConsumed":result["idsConsumed"]}),
            )
            .unwrap()
        }
    };
    println!("{output}");
}
