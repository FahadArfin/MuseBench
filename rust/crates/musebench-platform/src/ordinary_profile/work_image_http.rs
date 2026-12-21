// Single-output Muse Image transport. Billing approval and the pre-dispatch
// journal belong to the Work owner. No URL, file path or provider from UI.
use super::*;
use base64::{Engine,engine::general_purpose::STANDARD};

const MAX_PNG: usize = 25 * 1024 * 1024;
const REQUEST: &str = "INVALID_REQUEST";
const MODEL: &str = "muse-image-1.0";

// Meta Image 1 supports these explicit planner controls on both Images
// endpoints. Serialize borrowed prompt and a zeroizing data URL without Value.
#[derive(serde::Serialize)]
struct ImageTools { enable_image_search: bool, enable_web_search: bool, enable_shell: bool }
#[derive(serde::Serialize)]
struct InlineImage<'a> { image_url: &'a str }
#[derive(serde::Serialize)]
struct ImageRequest<'a> {
    model: &'static str, prompt: &'a str, size: &'a str, n: u8,
    output_format: &'static str, response_format: &'static str,
    tool_enablement: ImageTools,
    #[serde(skip_serializing_if = "Option::is_none")]
    images: Option<[InlineImage<'a>; 1]>,
}
const MAX_REFERENCE: usize = 20 * 1024 * 1024;
const MAX_REQUEST: usize = 28 * 1024 * 1024;

#[derive(serde::Deserialize)]
struct Reply { data: Vec<Output> }
#[derive(serde::Deserialize)]
struct Output { b64_json: String }

fn parse_png(bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
    let Reply { mut data } = serde_json::from_slice(bytes).map_err(|_| INVALID)?;
    if data.len() != 1 { return Err(INVALID); }
    let encoded = Zeroizing::new(data.pop().ok_or(INVALID)?.b64_json);
    if encoded.len() > MAX_PNG.div_ceil(3) * 4 { return Err(INVALID); }
    let png = STANDARD.decode(encoded.as_bytes()).map_err(|_| INVALID)?;
    if png.len() > MAX_PNG || !png.starts_with(b"\x89PNG\r\n\x1a\n") { return Err(INVALID); }
    // The managed asset owner decodes the PNG under its normal pixel limits.
    Ok(png)
}

fn payload(prompt: &str, size: &str, reference: Option<&[u8]>) -> Result<(String,Full<Bytes>), &'static str> {
    if prompt.trim().is_empty() || prompt.contains('\0') || prompt.encode_utf16().count() > 4000
        || !matches!(size,"1024x1024"|"1536x1024"|"1024x1536"|"1792x1024"|"1024x1792") {
        return Err(REQUEST);
    }
    // Inline JSON edit images and tool_enablement are documented in the
    // official Images schema. Do not log this body or serialize to Value.
    let mut url = Zeroizing::new(String::new());
    if let Some(image) = reference {
        if image.len()>MAX_REFERENCE || !image.starts_with(b"\x89PNG\r\n\x1a\n") { return Err("INVALID_REFERENCE"); }
        let encoded_len = image.len().div_ceil(3).checked_mul(4).ok_or(REQUEST)?;
        url.reserve_exact("data:image/png;base64,".len().checked_add(encoded_len).ok_or(REQUEST)?);
        url.push_str("data:image/png;base64,");
        STANDARD.encode_string(image, &mut url);
    }
    let request = ImageRequest { model:MODEL, prompt, size, n:1, output_format:"png", response_format:"b64_json",
        tool_enablement:ImageTools { enable_image_search:false, enable_web_search:false, enable_shell:false },
        images:reference.map(|_|[InlineImage { image_url:url.as_str() }]) };
    // Reserve the worst-case JSON escaping for the prompt so reallocation
    // cannot leave earlier secret-bearing buffers behind.
    let capacity=url.len().checked_add(prompt.len().checked_mul(6).ok_or(REQUEST)?).and_then(|n|n.checked_add(1024)).ok_or(REQUEST)?;
    if capacity>MAX_REQUEST { return Err(REQUEST); }
    let mut body=Zeroizing::new(Vec::with_capacity(capacity));
    serde_json::to_writer(&mut *body, &request).map_err(|_|REQUEST)?;
    if body.len()>MAX_REQUEST { return Err(REQUEST); }
    Ok(("application/json".into(),Full::new(Bytes::from_owner(body))))
}

pub(in super::super) fn submit_image(roots:&OrdinarySourceRoots, connection:&str, job:&str,
    prompt:&str,size:&str,reference:Option<&[u8]>,live:impl Fn()->bool)
    ->Result<(String,Vec<u8>),&'static str>{
    let route=if reference.is_some(){"/v1/images/edits"}else{"/v1/images/generations"};
    request_once(roots,connection,live,route,payload(prompt,size,reference)?,36*1024*1024,
        |id,bytes| Ok((id.unwrap_or_else(||job.to_owned()),parse_png(bytes)?)))
}

#[cfg(test)]
include!("work_image_http_test.rs");
