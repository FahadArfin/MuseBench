//! Netlify's static file deployment and restore requests. The caller owns
//! reviewed site and bundle identities and a durable remote-operation fence.
use super::{http, read};
use ring::digest::{SHA1_FOR_LEGACY_USE_ONLY, digest};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    time::{Duration, Instant},
};

const MAX_FILES: usize = 200;
const MAX_FILE_BYTES: usize = 5 * 1024 * 1024;
const MAX_BUNDLE_BYTES: usize = 25 * 1024 * 1024;
const UNCERTAIN: &str = "REMOTE_UNCERTAIN";
const UPLOAD_BUDGET: Duration = Duration::from_secs(180);
const REQUEST_BUDGET: Duration = Duration::from_secs(30);

fn initial_mutation_error(error: &'static str) -> &'static str {
    match error {
        "AUTH_REQUIRED" | "FORBIDDEN" | "RATE_LIMITED" => error,
        _ => UNCERTAIN,
    }
}

fn identifier(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

// Validate the returned deployment identity separately so the durable fence
// can retain it even if subsequent response fields or file transfers fail.
fn returned_id<'a>(
    value: &'a Value,
    token: &str,
    site_id: &str,
    expected: Option<&str>,
) -> Result<&'a str, &'static str> {
    if !value.is_object() || value["site_id"].as_str() != Some(site_id) {
        return Err(UNCERTAIN);
    }
    let id = value["id"]
        .as_str()
        .filter(|id| {
            identifier(id)
                && (token.is_empty() || !id.contains(token))
                && expected.is_none_or(|expected| expected == *id)
        })
        .ok_or(UNCERTAIN)?;
    Ok(id)
}

#[link(name = "normaliz")]
unsafe extern "system" {
    fn IsNormalizedString(form: i32, source: *const u16, count: i32) -> i32;
}

fn blocked_component(part: &str) -> bool {
    if part.is_empty()
        || part.starts_with('.')
        || part.ends_with(['.', ' '])
        || part.encode_utf16().count() > 255
    {
        return true;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let reserved_port = stem
        .strip_prefix("com")
        .or_else(|| stem.strip_prefix("lpt"))
        .is_some_and(|suffix| matches!(suffix.as_bytes(), [b'1'..=b'9']));
    reserved_port
        || matches!(
            stem.as_str(),
            "con"
                | "prn"
                | "aux"
                | "nul"
                | "src"
                | "source"
                | "sources"
                | "node_modules"
                | "vendor"
                | "private"
                | "secret"
                | "secrets"
                | "credential"
                | "credentials"
                | "config"
                | "configuration"
                | "package"
                | "package-lock"
                | "npm-shrinkwrap"
                | "yarn"
                | "pnpm-lock"
                | "bun"
                | "tsconfig"
                | "jsconfig"
                | "netlify"
                | "vercel"
                | "wrangler"
                | "firebase"
                | "dockerfile"
                | "docker-compose"
                | "id_rsa"
                | "id_ed25519"
                | "authorized_keys"
                | "known_hosts"
        )
}

pub(super) fn text_file(path: &str) -> Option<bool> {
    // Match the native Sites bundle admission policy. Windows NFC validation
    // avoids adding a second normalization dependency to the platform crate.
    let wide: Vec<u16> = path.encode_utf16().collect();
    if wide.is_empty()
        || wide.len() > 512
        || path
            .chars()
            .any(|ch| ch.is_ascii_control() || "\\:%?#<>\"|*".contains(ch))
        || path.split('/').count() > 16
        || path.split('/').any(blocked_component)
        || unsafe { IsNormalizedString(1, wide.as_ptr(), wide.len() as i32) } == 0
    {
        return None;
    }
    let (_, extension) = path.rsplit('/').next()?.rsplit_once('.')?;
    match extension.to_lowercase().as_str() {
        "html" | "htm" | "css" | "js" | "mjs" | "json" | "svg" | "txt" | "xml" | "webmanifest" => {
            Some(true)
        }
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "ico" | "avif" | "woff" | "woff2" | "ttf"
        | "otf" => Some(false),
        _ => None,
    }
}

// Netlify accepts a path per requested digest. Encode each UTF-8 path
// component separately; slash separators belong to the fixed API path.
fn encoded_path(path: &str) -> String {
    let mut encoded = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'/' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | 0x27 | b'(' | b')'
            )
        {
            encoded.push(byte as char);
        } else {
            // String formatting cannot fail.
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

fn sha1(bytes: &[u8]) -> String {
    // This digest is required by the provider's legacy file API. Local bundle
    // approval and identity use the caller's separate SHA-256 validation.
    let mut result = String::with_capacity(40);
    for byte in digest(&SHA1_FOR_LEGACY_USE_ONLY, bytes).as_ref() {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

struct Prepared<'a> {
    body: Vec<u8>,
    by_hash: BTreeMap<String, (&'a str, &'a [u8])>,
}

fn prepare(files: &BTreeMap<String, Vec<u8>>) -> Result<Prepared<'_>, &'static str> {
    if files.is_empty() || files.len() > MAX_FILES || !files.contains_key("index.html") {
        return Err("The reviewed site bundle is invalid.");
    }
    let mut manifest = BTreeMap::new();
    let mut paths = BTreeSet::new();
    let mut by_hash: BTreeMap<String, (&str, &[u8])> = BTreeMap::new();
    let mut total = 0usize;
    for (path, bytes) in files {
        total = total
            .checked_add(bytes.len())
            .ok_or("The site bundle exceeds the size limit.")?;
        let text =
            text_file(path).ok_or("The reviewed site contains an unsupported public file path.")?;
        if !paths.insert(path.to_lowercase())
            || encoded_path(path).len() > 7900
            || bytes.len() > MAX_FILE_BYTES
            || total > MAX_BUNDLE_BYTES
        {
            return Err(
                "The reviewed site bundle exceeds the static file limits or has conflicting paths.",
            );
        }
        if text
            && (std::str::from_utf8(bytes).is_err()
                || bytes
                    .iter()
                    .any(|&byte| matches!(byte, 0..=8 | 11..=12 | 14..=31 | 127)))
        {
            return Err("The reviewed site contains malformed public text.");
        }
        let hash = sha1(bytes);
        if let Some((_, existing)) = by_hash.get(&hash) {
            if *existing != bytes.as_slice() {
                return Err("Two different site files have the same provider digest.");
            }
        } else {
            by_hash.insert(hash.clone(), (path, bytes));
        }
        manifest.insert(format!("/{path}"), hash);
    }
    if paths.iter().any(|path| {
        path.match_indices('/')
            .any(|(index, _)| paths.contains(&path[..index]))
    }) {
        return Err("The reviewed site contains conflicting file and directory paths.");
    }
    let body = serde_json::to_vec(&json!({"files": manifest, "draft": false, "async": false}))
        .map_err(|_| "The reviewed site manifest could not be encoded.")?;
    if body.len() > MAX_FILE_BYTES {
        return Err("The reviewed site manifest exceeds the provider request limit.");
    }
    Ok(Prepared { body, by_hash })
}

/// Build the exact provider manifest without sending any request.
pub(super) fn validate(files: &BTreeMap<String, Vec<u8>>) -> Result<(), &'static str> {
    prepare(files).map(|_| ())
}

pub(super) fn publish(
    token: &str,
    site_id: &str,
    files: &BTreeMap<String, Vec<u8>>,
    record: impl FnOnce(&str) -> Result<(), &'static str>,
) -> Result<read::Deploy, &'static str> {
    if !identifier(site_id) || (!token.is_empty() && site_id.contains(token)) {
        return Err("The reviewed Netlify site identifier is invalid.");
    }
    let Prepared { body, by_hash } = prepare(files)?;
    let deadline = Instant::now() + UPLOAD_BUDGET;
    let value = http::request(
        token,
        "POST",
        &format!("/sites/{site_id}/deploys"),
        Some(&body),
        false,
    )
    .map_err(initial_mutation_error)?;
    let id = returned_id(&value, token, site_id, None)?;
    record(id).map_err(|_| UNCERTAIN)?;
    let deployment = read::parse_deploy(&value, token, site_id).map_err(|_| UNCERTAIN)?;
    if deployment.id != id || deployment.site_id != site_id {
        return Err(UNCERTAIN);
    }
    // Check the entire response before sending even one file. Static bundle
    // approval cannot authorize a server or function upload.
    for field in [
        "required_functions",
        "required_edge_functions",
        "required_server",
    ] {
        match value.get(field) {
            None | Some(Value::Null) => {}
            Some(Value::Array(rows)) if rows.is_empty() => {}
            _ => return Err(UNCERTAIN),
        }
    }
    let required = match value.get("required") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(rows)) if rows.len() <= files.len() => rows.as_slice(),
        _ => return Err(UNCERTAIN),
    };
    let mut uploads = BTreeSet::new();
    for row in required {
        let hash = row.as_str().ok_or(UNCERTAIN)?;
        if !by_hash.contains_key(hash) {
            return Err(UNCERTAIN);
        }
        uploads.insert(hash);
    }
    for hash in uploads {
        // The transport permits a 30-second request. Do not start another
        // upload when that full request no longer fits the operation budget.
        if deadline.saturating_duration_since(Instant::now()) < REQUEST_BUDGET {
            return Err(UNCERTAIN);
        }
        let &(path, bytes) = by_hash.get(hash).ok_or(UNCERTAIN)?;
        let path = encoded_path(path);
        http::request(
            token,
            "PUT",
            &format!("/deploys/{}/files/{path}", deployment.id),
            Some(bytes),
            true,
        )
        .map_err(|_| UNCERTAIN)?;
    }
    if Instant::now() >= deadline {
        return Err(UNCERTAIN);
    }
    // Return the exact accepted deploy identity for the caller's durable
    // Awaiting record. A separate explicit read confirms actual publication.
    Ok(deployment)
}

pub(super) fn restore(
    token: &str,
    site_id: &str,
    deploy_id: &str,
    record: impl FnOnce(&str) -> Result<(), &'static str>,
) -> Result<read::Deploy, &'static str> {
    if !identifier(site_id)
        || !identifier(deploy_id)
        || (!token.is_empty() && (site_id.contains(token) || deploy_id.contains(token)))
    {
        return Err("The reviewed site or deploy identifier is invalid.");
    }
    // The caller has already read and reviewed the exact ready deploy before
    // the durable restore admission. Send this mutation once.
    let value = http::request(
        token,
        "POST",
        &format!("/sites/{site_id}/deploys/{deploy_id}/restore"),
        None,
        false,
    )
    .map_err(initial_mutation_error)?;
    let id = returned_id(&value, token, site_id, Some(deploy_id))?;
    record(id).map_err(|_| UNCERTAIN)?;
    let restored = read::parse_deploy(&value, token, site_id).map_err(|_| UNCERTAIN)?;
    if restored.id != deploy_id || restored.site_id != site_id {
        return Err(UNCERTAIN);
    }
    // The caller records Awaiting before independently reading the site's
    // current published deploy pointer and exact deploy state.
    Ok(restored)
}
