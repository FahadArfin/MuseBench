// Pure image transport fixtures. These never construct a connection or submit a job.
fn image_test_body(body: Full<Bytes>) -> Bytes {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async { body.collect().await.unwrap().to_bytes() })
}

#[test]
fn work_image_http_generation_payload_fixed_contract() {
    let prompt = "A painting with \"quoted\" text\nand a moon 🌙";
    let (content_type, body) = payload(prompt, "1024x1536", None).unwrap();
    assert_eq!(content_type, "application/json");
    let actual: serde_json::Value = serde_json::from_slice(&image_test_body(body)).unwrap();
    assert_eq!(actual, serde_json::json!({
        "model": "muse-image-1.0", "prompt": prompt, "size": "1024x1536", "n": 1,
        "output_format": "png", "response_format": "b64_json",
        "tool_enablement": {"enable_image_search":false,"enable_web_search":false,"enable_shell":false}
    }));
}

#[test]
fn work_image_http_reference_payload_preserves_binary_bytes() {
    // The transport checks only the PNG signature. The managed asset owner decodes it.
    let reference = b"\x89PNG\r\n\x1a\n\x00\xff\x80";
    let (content_type, body) = payload("Keep the moon", "1024x1024", Some(reference)).unwrap();
    assert_eq!(content_type, "application/json");
    let actual: serde_json::Value = serde_json::from_slice(&image_test_body(body)).unwrap();
    assert_eq!(actual, serde_json::json!({
        "model":"muse-image-1.0", "prompt":"Keep the moon", "size":"1024x1024", "n":1,
        "response_format":"b64_json", "output_format":"png",
        "tool_enablement":{"enable_image_search":false,"enable_web_search":false,"enable_shell":false},
        "images":[{"image_url":format!("data:image/png;base64,{}",STANDARD.encode(reference))}]
    }));
}

#[test]
fn work_image_http_rejects_invalid_requests_before_dispatch() {
    for prompt in ["", " \t", "bad\0prompt"] {
        assert!(matches!(payload(prompt, "1024x1024", None), Err(REQUEST)));
    }
    assert!(payload(&"🌙".repeat(2000), "1536x1024", None).is_ok());
    assert!(matches!(payload(&"🌙".repeat(2001), "1536x1024", None), Err(REQUEST)));
    assert!(matches!(payload("Moon", "4096x4096", None), Err(REQUEST)));
    assert!(matches!(payload("Moon", "1024x1024", Some(b"not a PNG")), Err("INVALID_REFERENCE")));
}

#[test]
fn work_image_http_reference_limit_includes_base64_expansion() {
    let mut image=vec![0u8;MAX_REFERENCE];image[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
    let (_,body)=payload(&"🌙".repeat(2000),"1024x1024",Some(&image)).unwrap();
    assert!(image_test_body(body).len()<=MAX_REQUEST);
    image.push(0);
    assert!(matches!(payload("safe","1024x1024",Some(&image)),Err("INVALID_REFERENCE")));
}

#[test]
fn work_image_http_response_requires_one_base64_png() {
    let png = b"\x89PNG\r\n\x1a\n\x00\xff\x80";
    let encoded = STANDARD.encode(png);
    let valid = serde_json::json!({"data": [{"b64_json": encoded}]}).to_string();
    assert_eq!(parse_png(valid.as_bytes()).unwrap(), png.to_vec());
    let multiple = serde_json::json!({"data": [{"b64_json": encoded}, {"b64_json": encoded}]}).to_string();
    assert_eq!(parse_png(multiple.as_bytes()), Err(INVALID));
    for invalid in [
        r#"{"data":[]}"#, r#"{"data":[{"url":"https://example.invalid/image.png"}]}"#,
        r#"{"data":[{"b64_json":"***"}]}"#, r#"{"data":[{"b64_json":"aGVsbG8="}]}"#,
        "invalid JSON",
    ] {
        assert_eq!(parse_png(invalid.as_bytes()), Err(INVALID));
    }
}

#[test]
fn work_image_http_reference_edit_never_infers_a_brush_mask() {
    // Distinct bytes after the PNG signature make accidental cropping or mask
    // substitution visible at the actual serialization boundary.
    let reference = b"\x89PNG\r\n\x1a\n\x00\x01\xff\x80\x7f";
    let (_, body) = payload("Change the sky", "1024x1024", Some(reference)).unwrap();
    let request: serde_json::Value = serde_json::from_slice(&image_test_body(body)).unwrap();
    let url = request["images"][0]["image_url"].as_str().unwrap();
    let encoded = url.strip_prefix("data:image/png;base64,").unwrap();
    assert_eq!(STANDARD.decode(encoded).unwrap(), reference);
    assert!(request.get("mask").is_none());
    assert!(request.get("masks").is_none());
    assert!(request["images"][0].get("mask").is_none());
    assert_eq!(request["prompt"], "Change the sky");
}