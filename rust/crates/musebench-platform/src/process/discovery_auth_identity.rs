//! Identity projections compatible with src/runtime/discovery-auth-identity.mjs.
//! The caller supplies reviewed profile paths and an approved public endpoint.
//! These helpers neither resolve paths or hosts nor load credentials.
use musebench_core::work::json::{js_stringify, utf16_len};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use url::Url;
use zeroize::Zeroizing;

type Checked<T> = Result<T, &'static str>;
const SOURCE: &str = "Invalid authentication source.";
const PROVENANCE: &str = "Invalid authentication provenance.";
const HEADERS: &str = "Invalid authentication headers.";
const ENDPOINT: &str = "Invalid authentication endpoint.";
const BINDING: &str = "Invalid authentication binding.";
const REVISION: &str = "Invalid authentication binding revision.";

fn text(s: &str, max: usize) -> bool {
    !s.is_empty() && utf16_len(s) <= max && !s.bytes().any(|b| b.is_ascii_control())
}

fn global_id(s: &str) -> bool {
    s.strip_prefix("global:").is_some_and(|id| {
        (1..=100).contains(&id.len())
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
    })
}

fn digest(mut projection: Value) -> Checked<String> {
    // Every projected object key (including normalized header names) is ASCII.
    // js_stringify also enumerates array-index property names in numeric order.
    projection.sort_all_objects();
    let json = Zeroizing::new(js_stringify(&projection).map_err(|_| BINDING)?);
    Ok(format!("{:x}", Sha256::digest(json.as_bytes())))
}

fn canonical_path(input: &str) -> Checked<String> {
    if !text(input, 16_384) {
        return Err(PROVENANCE);
    }
    // Lexical Windows normalization. ".." cannot remove a drive or UNC share.
    let path = input.replace('/', "\\");
    let drive =
        path.as_bytes()[0].is_ascii_alphabetic() && path.as_bytes().get(1..3) == Some(b":\\");
    if !drive && !path.starts_with('\\') {
        return Err(PROVENANCE);
    }
    let fold = drive || input.starts_with("\\\\");
    let (mut root, tail) = if drive {
        (path[..3].to_owned(), &path[3..])
    } else {
        ("\\".to_owned(), path.as_str())
    };
    let mut segments = tail.split('\\').filter(|part| !part.is_empty());
    if tail.starts_with("\\\\") && !tail.starts_with("\\\\\\") && !drive {
        let mut unc = segments.clone();
        if let (Some(host), Some(share)) = (unc.next(), unc.next()) {
            root = format!("\\\\{host}\\{share}\\");
            segments = unc;
        }
    }
    let mut parts = Vec::new();
    for segment in segments {
        match segment {
            "." => (),
            ".." => {
                parts.pop();
            }
            _ => parts.push(segment),
        }
    }
    root.push_str(&parts.join("\\"));
    if fold {
        return Ok(root.trim_end_matches('\\').to_lowercase());
    }
    if path.ends_with('\\') && !root.ends_with('\\') {
        root.push('\\');
    }
    Ok(root)
}

fn literal_headers(headers: &Value) -> Checked<Value> {
    let mut result = Map::new();
    for (key, value) in headers.as_object().ok_or(HEADERS)? {
        let name = key.to_lowercase();
        let literal = value.as_str().ok_or(HEADERS)?;
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+.^_\x60|~-".contains(&b))
            || result.contains_key(&name)
            || utf16_len(literal) > 16_384
            || literal.contains(['\r', '\n', '\0'])
            // These would be expanded by discovery-sources.mjs. This API only
            // accepts values whose template and resolved forms are identical.
            || literal.contains("${")
            || literal.contains("$$")
        {
            return Err(HEADERS);
        }
        result.insert(name, value.clone());
    }
    Ok(Value::Object(result))
}

fn endpoint(s: &str) -> Checked<Url> {
    if !text(s, 16_384) {
        return Err(ENDPOINT);
    }
    let url = Url::parse(s).map_err(|_| ENDPOINT)?;
    if !matches!(url.scheme(), "https" | "http")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some_and(|s| !s.is_empty())
    {
        return Err(ENDPOINT);
    }
    Ok(url)
}

pub(crate) fn source_identity(
    source_id: &str,
    settings_path: &str,
    profile_path: &str,
    url_template: &str,
    resolved: &str,
    headers: &Value,
    policy: &Value,
) -> Checked<String> {
    if !global_id(source_id)
        || !text(url_template, 16_384)
        || policy.as_object().is_none_or(|p| p.len() != 2)
        || !policy["version"]
            .as_f64()
            .is_some_and(|v| v.fract() == 0.0 && v.abs() <= 9_007_199_254_740_991.0)
        || !policy["mode"].as_str().is_some_and(|mode| text(mode, 200))
    {
        return Err(SOURCE);
    }
    let settings = canonical_path(settings_path)?;
    let profile = canonical_path(profile_path)?;
    let resolved = endpoint(resolved)?;
    if resolved.scheme() != "https" {
        return Err(ENDPOINT);
    }
    let headers = literal_headers(headers)?;
    digest(json!({
        "version": 1,
        "sourceId": source_id,
        "transport": "streamable-http",
        "provenance": {"settingsPath": settings, "profilePath": profile},
        "endpoint": {"template": url_template, "resolved": resolved.as_str()},
        "headers": {"template": headers, "resolved": headers},
        "authPolicy": policy
    }))
}

fn js_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

pub(crate) fn normalize_binding(value: &Value) -> Checked<Value> {
    let mut scopes = value["scopes"]
        .as_array()
        .filter(|s| s.len() <= 256)
        .ok_or(BINDING)?
        .iter()
        .map(|s| {
            s.as_str()
                .filter(|s| text(s, 200) && !s.chars().any(js_space))
                .ok_or(BINDING)
        })
        .collect::<Checked<Vec<_>>>()?;
    scopes.sort_unstable_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    if scopes.windows(2).any(|pair| pair[0] == pair[1])
        || !value["grantId"].as_str().is_some_and(|s| text(s, 200))
        || !value["registrationId"]
            .as_str()
            .is_some_and(|s| text(s, 200))
        || !value["sourceId"].as_str().is_some_and(global_id)
        || !value["authSourceIdentity"].as_str().is_some_and(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
    {
        return Err(BINDING);
    }
    // Validate without rewriting the issuer or audience used for exact matching.
    for key in ["endpoint", "issuer", "resource"] {
        endpoint(value[key].as_str().ok_or(ENDPOINT)?)?;
    }
    let mut binding = json!({
        "grantId": value["grantId"],
        "sourceId": value["sourceId"],
        "authSourceIdentity": value["authSourceIdentity"],
        "endpoint": value["endpoint"],
        "issuer": value["issuer"],
        "resource": value["resource"],
        "registrationId": value["registrationId"],
        "scopes": scopes
    });
    let revision = digest(binding.clone())?;
    if value
        .get("bindingRevision")
        .is_some_and(|v| v.as_str() != Some(revision.as_str()))
    {
        return Err(REVISION);
    }
    binding["bindingRevision"] = Value::String(revision);
    Ok(binding)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic vectors from authSourceIdentity and normalizeAuthBinding in
    // src/runtime/discovery-auth-identity.mjs (Node on Windows).
    const FIRST: &str = "e1722e9ac2620992c48ae1c12c813144b9abc650198cd396c6c7a892854c94cd";
    const SECOND: &str = "751b44a939f042e90ebe4392ce4ed828cffeb1b451019221df4b715d9709d66f";
    const FIXTURE: &str = "https://resource.example/mcp";
    const TEAM: &str = "https://EXAMPLE.org:443/caf\u{e9}";

    fn binding(id: &str, identity: &str, url: &str) -> Value {
        json!({
            "grantId":"enrollment", "sourceId":id, "authSourceIdentity":identity,
            "endpoint":url, "issuer":"https://ISSUER.example:443/tenant",
            "resource":"https://resource.example:443", "registrationId":"registration",
            "scopes":["write", "\u{e000}", "read", "\u{1f642}"], "unrelated":true
        })
    }

    #[test]
    fn node_source_vectors() {
        let policy = json!({"version":1,"mode":"public-native-bearer"});
        for profile in [r"c:\FIXTURE\profile\.", "C:/fixture/profile/"] {
            assert_eq!(
                source_identity(
                    "global:fixture",
                    "C:/Fixture/Profile/settings.json",
                    profile,
                    FIXTURE,
                    FIXTURE,
                    &json!({}),
                    &policy
                )
                .unwrap(),
                FIRST
            );
        }
        let headers = json!({"X-Group":"demo","10":"ten","2":"two","x-note":"\u{3b1}\tok"});
        assert_eq!(
            source_identity(
                "global:Team.docs-1",
                "D:/Profile/prev/../Config/./Settings.json",
                r"\\Server\Share\Team\..\Profile\",
                TEAM,
                TEAM,
                &headers,
                &json!({"mode":"native","version":2})
            )
            .unwrap(),
            SECOND
        );
    }

    #[test]
    fn node_binding_vectors_preserve_original_urls_and_sort_utf16_scopes() {
        let cases = [
            (
                binding("global:fixture", FIRST, FIXTURE),
                "6a469430ebeb37971d8bd432f0ba4104c91b50218bc39485c1bdd00e094674ba",
            ),
            (
                binding("global:Team.docs-1", SECOND, TEAM),
                "08a87f1a1bbfedd0e40b10457aa884fc6e5fcc66e956ba434b80b3e04cf1162e",
            ),
        ];
        for (input, expected) in cases {
            let normalized = normalize_binding(&input).unwrap();
            assert_eq!(normalized["bindingRevision"], expected);
            assert_eq!(
                normalized["scopes"],
                json!(["read", "write", "\u{1f642}", "\u{e000}"])
            );
            assert!(normalized.get("unrelated").is_none());
            for key in ["issuer", "resource", "endpoint"] {
                assert_eq!(normalized[key], input[key]);
            }
            assert_eq!(normalize_binding(&normalized).unwrap(), normalized);
        }
    }

    #[test]
    fn reject_ambiguous_source_and_binding_inputs() {
        assert_eq!(canonical_path("C:relative"), Err(PROVENANCE));
        for headers in [
            json!({"X-Test":"ok","x-test":"other"}),
            json!({"test":"\r\nvalue"}),
            json!({"test":"\u{24}{VAR}"}),
        ] {
            assert_eq!(literal_headers(&headers), Err(HEADERS));
        }
        let original = binding("global:fixture", FIRST, FIXTURE);
        for scopes in [
            json!(["read", "read"]),
            json!(["read\u{feff}"]),
            json!(["\u{1f642}".repeat(101)]),
        ] {
            let mut input = original.clone();
            input["scopes"] = scopes;
            assert_eq!(normalize_binding(&input), Err(BINDING));
        }
        let mut input = normalize_binding(&original).unwrap();
        input["resource"] = json!("https://resource.example/");
        assert_eq!(normalize_binding(&input), Err(REVISION));
        input["issuer"] = json!("https://issuer.example/#tenant");
        assert_eq!(normalize_binding(&input), Err(ENDPOINT));
    }
}
