//! Sealed app-owned source operations. Never accepts JavaScript or CSS input.
use musebench_platform::permissions::{NavigationDecision, PersonalPolicy, RemoteRole};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PersonalDocumentBinding {
    pub generation: String,
    pub view_id: String,
    pub navigation_epoch: u64,
    pub account_generation: u64,
    pub origin: String,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PersonalScriptRequest {
    pub binding: PersonalDocumentBinding,
    pub operation: String,
    pub args: Vec<Value>,
}

// Count serialized bytes without allocating a second copy of potentially
// oversized arguments. The limit includes JSON punctuation and escapes.
const MAX_ARGUMENT_BYTES: usize = 8192;
struct ArgumentBudget(usize);
impl std::io::Write for ArgumentBudget {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > self.0 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        self.0 -= bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}
fn arguments_fit(args: &[Value]) -> bool {
    serde_json::to_writer(ArgumentBudget(MAX_ARGUMENT_BYTES), args).is_ok()
}

pub fn compile_personal_script(
    request: &PersonalScriptRequest,
    current: &PersonalDocumentBinding,
) -> Result<String, &'static str> {
    if request.binding != *current
        || current.generation.is_empty()
        || current.generation.len() > 128
        || current.view_id.is_empty()
        || current.view_id.len() > 128
        || request.operation.len() > 64
    {
        return Err("Stale Personal document binding");
    }
    if request.args.len() > 4 || !arguments_fit(&request.args) {
        return Err("Invalid Personal operation arguments");
    }
    // Auth pages receive no presentation/action scripts. Their navigation is
    // governed separately by PersonalPolicy and the actual controller owner.
    let muse = current.origin == "https://muse.ai";
    let meta = matches!(
        current.origin.as_str(),
        "https://www.meta.ai" | "https://meta.ai"
    );
    if (!muse && !meta)
        || ((request.operation.starts_with("meta.")
            || request.operation == "account.read"
            || request.operation == "style.meta")
            && !meta)
        || ((request.operation.starts_with("library.")
            || request.operation.starts_with("presentation.")
            || request.operation.starts_with("fonts.")
            || request.operation == "style.muse")
            && !muse)
    {
        return Err("Personal operation origin denied");
    }
    static MANIFEST: OnceLock<Result<Value, serde_json::Error>> = OnceLock::new();
    let manifest = MANIFEST
        .get_or_init(|| serde_json::from_str(include_str!("personal-script-manifest.json")))
        .as_ref()
        .map_err(|_| "Invalid packaged Personal catalog")?;
    let operation = manifest["operations"]
        .as_array()
        .and_then(|ops| {
            ops.iter()
                .find(|op| op["operation"].as_str() == Some(request.operation.as_str()))
        })
        .ok_or("Unknown Personal operation")?;
    let schema = operation["schema"]
        .as_array()
        .ok_or("Invalid packaged schema")?;
    if schema.len() != request.args.len()
        || !schema
            .iter()
            .zip(&request.args)
            .all(|(s, value)| accepts(s, value))
    {
        return Err("Invalid Personal operation arguments");
    }
    if let Some(variants) = operation["variants"].as_array() {
        return variants
            .iter()
            .find(|variant| variant["args"] == Value::Array(request.args.clone()))
            .and_then(|variant| variant["script"].as_str())
            .map(str::to_owned)
            .ok_or("Unknown Personal style variant");
    }
    let mut script = String::new();
    for part in operation["parts"]
        .as_array()
        .ok_or("Invalid packaged template")?
    {
        if let Some(literal) = part["literal"].as_str() {
            script.push_str(literal);
        } else {
            let index = usize::try_from(part["arg"].as_u64().ok_or("Invalid packaged argument")?)
                .map_err(|_| "Invalid packaged argument")?;
            let value = request.args.get(index).ok_or("Missing Personal argument")?;
            script.push_str(&serde_json::to_string(value).map_err(|_| "Invalid JSON argument")?);
        }
    }
    if script.len() > 2 * 1024 * 1024 {
        return Err("Packaged Personal operation exceeds budget");
    }
    Ok(script)
}

fn accepts(schema: &Value, value: &Value) -> bool {
    if let Some(alternatives) = schema["any"].as_array() {
        return alternatives.iter().any(|schema| accepts(schema, value));
    }
    if let Some(variants) = schema["enum"].as_array() {
        return variants.contains(value);
    }
    match schema["type"].as_str() {
        Some("boolean") => value.is_boolean(),
        Some("integer") => value.as_u64().is_some_and(|n| {
            n >= schema["min"].as_u64().unwrap_or(0) && n <= schema["max"].as_u64().unwrap_or(0)
        }),
        Some("string") => value.as_str().is_some_and(|text| {
            u64::try_from(text.encode_utf16().count()).unwrap_or(u64::MAX) <= schema["max"].as_u64().unwrap_or(0)
                && !text.chars().any(|c| c <= '\u{1f}' || c == '\u{7f}')
                && (schema["format"].as_str() != Some("personal-url")
                    || matches!(
                        PersonalPolicy::navigation(text, RemoteRole::Personal, None),
                        NavigationDecision::Allow(_)
                    ))
        }),
        Some("object") => schema["fields"]
            .as_object()
            .zip(value.as_object())
            .is_some_and(|(fields, object)| {
                fields.len() == object.len()
                    && fields.iter().all(|(key, schema)| {
                        object.get(key).is_some_and(|value| accepts(schema, value))
                    })
            }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn binding() -> PersonalDocumentBinding {
        PersonalDocumentBinding {
            generation: "g-1".into(),
            view_id: "v-1".into(),
            navigation_epoch: 3,
            account_generation: 2,
            origin: "https://muse.ai".into(),
        }
    }
    #[test]
    fn serialized_argument_budget_includes_escapes_and_delimiters() {
        // ["..."] contributes four bytes in addition to the string.
        assert!(arguments_fit(&[json!("x".repeat(MAX_ARGUMENT_BYTES - 4))]));
        assert!(!arguments_fit(&[json!("x".repeat(MAX_ARGUMENT_BYTES - 3))]));
        assert!(!arguments_fit(&[json!("\n".repeat(MAX_ARGUMENT_BYTES / 2))]));
        assert!(arguments_fit(&[]));
    }
    #[::core::prelude::v1::test]
    fn string_schema_uses_full_width_and_utf16_units() {
        assert!(accepts(&json!({"type":"string", "max": 4294967296u64}), &json!("a")));
        assert!(!accepts(&json!({"type":"string", "max": 1}), &json!("😀")));
        assert!(accepts(&json!({"type":"string", "max": 2}), &json!("😀")));
    }
    #[test]
    fn fixed_auth_body_is_available_only_to_current_remote_owner() {
        let mut request = PersonalScriptRequest {
            binding: binding(),
            operation: "auth.read".into(),
            args: vec![],
        };
        assert!(compile_personal_script(&request, &binding())
            .unwrap()
            .contains("data-hatch-dock"));
        request.binding.navigation_epoch -= 1;
        assert!(compile_personal_script(&request, &binding()).is_err());
    }
    #[test]
    fn arbitrary_code_extra_fields_and_out_of_schema_arguments_are_rejected() {
        let request = PersonalScriptRequest {
            binding: binding(),
            operation: "library.read".into(),
            args: vec![json!("cookies")],
        };
        assert!(compile_personal_script(&request, &binding()).is_err());
        assert!(serde_json::from_value::<PersonalScriptRequest>(
            json!({"binding":binding(),"operation":"auth.read","args":[],"script":"evil"})
        )
        .is_err());
        let request = PersonalScriptRequest {
            binding: binding(),
            operation: "executeJavaScript".into(),
            args: vec![json!("evil")],
        };
        assert!(compile_personal_script(&request, &binding()).is_err());
    }
    #[test]
    fn structured_arguments_are_json_encoded_and_styles_are_finite() {
        let request = PersonalScriptRequest {
            binding: binding(),
            operation: "library.activate".into(),
            args: vec![
                json!({"section":"ideas","target":{"type":"title","value":"\"; throw 1; //"},"title":"\"; throw 1; //"}),
            ],
        };
        let script = compile_personal_script(&request, &binding()).unwrap();
        assert!(script.contains("\\\"; throw 1; //"));
        let request = PersonalScriptRequest {
            binding: binding(),
            operation: "style.muse".into(),
            args: vec![
                json!({"theme":"light","textSize":"medium","font":"system","reducedMotion":false}),
            ],
        };
        assert!(compile_personal_script(&request, &binding())
            .unwrap()
            .contains("personal-style-muse"));
    }
    #[test]
    fn editor_origin_and_account_epoch_never_receive_personal_code() {
        let mut current = binding();
        current.origin = "https://editor.musebench.invalid".into();
        let request = PersonalScriptRequest {
            binding: current.clone(),
            operation: "auth.read".into(),
            args: vec![],
        };
        assert!(compile_personal_script(&request, &current).is_err());
        let request = PersonalScriptRequest {
            binding: binding(),
            operation: "auth.read".into(),
            args: vec![],
        };
        let mut current = binding();
        current.account_generation += 1;
        assert!(compile_personal_script(&request, &current).is_err());
    }
}
