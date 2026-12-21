//! Bounded native failure/cancellation text following the original adapter's credential and URL masking.
use regex::{Captures, Regex};
use serde_json::Value;
use std::sync::LazyLock;

fn clipped(text: &str, units: usize) -> String {
    String::from_utf16_lossy(&text.encode_utf16().take(units).collect::<Vec<_>>())
}
fn source_trim(text: &str) -> &str {
    text.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace())
}
/// Only the turn-authoritative value matters. Never copy provider refusal
/// details into an assistant message, diagnostic, or saved run.
pub fn finish_notice(params: &Value) -> Option<&'static str> {
    match params["finishReason"].as_str()? {
        "length" => Some("The reply reached the model’s output limit and may be incomplete."),
        "content_filter" => Some("The provider’s safety filter limited this reply."),
        _ => None,
    }
}

pub fn terminal_reason(
    params: &Value,
    url_without_credentials: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    if !matches!(params["terminal"].as_str(), Some("failed" | "cancelled")) {
        return None;
    }
    let text = [&params["reason"], &params["error"]["message"]]
        .into_iter()
        .filter_map(Value::as_str)
        .find(|s| !source_trim(s).is_empty())?;
    fn pattern(s: &str) -> Regex {
        // ECMAScript whitespace, including BOM, without Unicode-dependent regex features.
        Regex::new(&s.replace("WS",r"\x09-\x0d\x20\u{a0}\u{1680}\u{2000}-\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}")).unwrap()
    }
    static AUTH: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i-u:\b(?:bearer|basic))[WS]+[^WS,;]+"));
    static SECRET: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r#"(?i-u:\b(?:[A-Z0-9]+_)*(?:api[_-]?key|access[_-]?token|refresh[_-]?token|token|password|secret))["']?[WS]*[:=][WS]*(?:"(?:\\(?s:.)|[^"\\])*(?:"|\\?$)|'(?:\\(?s:.)|[^'\\])*(?:'|\\?$)|[^WS,;}]+)"#,
        )
    });
    static KEY: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?-u:\bsk-[A-Za-z0-9_-]{8,})"));
    static URL: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i-u:https?)://[^WS<>]+"));
    let value = clipped(text, 16384);
    let value = AUTH.replace_all(&value, "credential [redacted]");
    let value = SECRET.replace_all(&value, "credential=[redacted]");
    let value = KEY.replace_all(&value, "[redacted]");
    let value = URL.replace_all(&value, |m: &Captures| {
        url_without_credentials(&m[0]).unwrap_or_else(|| "[redacted URL]".into())
    });
    let value: String = value
        .chars()
        .map(|c| {
            if c <= '\u{1f}' || c == '\u{7f}' {
                ' '
            } else {
                c
            }
        })
        .collect();
    let value = clipped(source_trim(&value), 1200);
    (!value.is_empty()).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn static_patterns_compile_and_redact_terminal_reason() {
        let notice = terminal_reason(&json!({"terminal":"failed", "reason":
            "Bearer example-secret api_key=private-value sk-abcdefgh https://example.invalid/path"}), |_| None).unwrap();
        for secret in ["example-secret", "private-value", "sk-abcdefgh", "example.invalid"] {
            assert!(!notice.contains(secret));
        }
        assert!(notice.contains("[redacted"));
    }
}