fn draft_body(prefix: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "model":"muse-spark-1.3","reasoning_effort":"minimal","max_tokens":512,
        "messages":[
            {"role":"system","content":"Predict what the user types next. Output only a short, natural suffix of one to five words. Include a leading space for a new word. Do not answer the prompt or repeat it."},
            {"role":"user","content":prefix}
        ]
    })).unwrap_or_default()
}
fn draft_suffix(prefix: &str, body: &[u8]) -> Option<String> {
    let json: serde_json::Value = serde_json::from_slice(body).ok()?;
    let choice = &json["choices"][0];
    if choice["finish_reason"] != "stop" {
        return None;
    }
    let raw = choice["message"]["content"].as_str()?.trim_end();
    let raw = raw.strip_prefix(prefix).unwrap_or(raw);
    if raw.is_empty()
        || raw.chars().count() > 64
        || raw
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    {
        return None;
    }
    let suffix = if prefix.ends_with(char::is_whitespace) {
        raw.trim_start()
    } else {
        raw
    };
    (!suffix.is_empty()).then(|| suffix.to_owned())
}
impl super::OrdinaryProfile {
    pub fn suggest_prompt(
        &self,
        prefix: &str,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Option<String> {
        let until = Instant::now() + Duration::from_secs(10);
        let live = || Instant::now() < until && !cancel.load(std::sync::atomic::Ordering::Acquire);
        if !live()
            || prefix.is_empty()
            || prefix.chars().count() > 240
            || tokio::runtime::Handle::try_current().is_ok()
        {
            return None;
        }
        let secret = self.voice_secret().ok()?;
        let verify = || {
            if self.voice_secret().map_err(|_| AUTH)?.key != secret.key {
                return Err(AUTH);
            }
            Ok(())
        };
        let body = Zeroizing::new(draft_body(prefix));
        authorized_request(
            HOST,
            &secret.key,
            verify,
            live,
            "/v1/chat/completions",
            (
                "application/json".into(),
                Full::new(Bytes::from_owner(body)),
            ),
            65536,
            |_, bytes| draft_suffix(prefix, bytes).ok_or(INVALID),
        )
        .ok()
    }
    pub fn import_meta_key(&self, name: &str) -> Result<(), &'static str> {
        if !matches!(name, "MODEL_API_KEY" | "META_API_KEY") {
            return Err("Unknown key source.");
        }
        if self.voice_keywords().is_ok() {
            return Err("A key is already saved.");
        }
        let value = Zeroizing::new(std::env::var(name).map_err(|_| "Meta API key isn’t set.")?);
        self.save_voice_key(&value, "")
    }
}
#[cfg(test)]
#[test]
fn muse_live_autocomplete_mock() {
    let prefix = "Help me";
    let request: serde_json::Value = serde_json::from_slice(&draft_body(prefix)).unwrap();
    assert_eq!(request["messages"][1]["content"], prefix);
    let response = |s: &str| {
        serde_json::to_vec(
            &serde_json::json!({"choices":[{"finish_reason":"stop","message":{"content":s}}]}),
        )
        .unwrap()
    };
    assert_eq!(
        draft_suffix(prefix, &response("Help me test this")).as_deref(),
        Some(" test this")
    );
    assert!(draft_suffix(prefix, &response("bad\ncommand")).is_none());
    assert!(draft_suffix(prefix, b"{}").is_none());
}
