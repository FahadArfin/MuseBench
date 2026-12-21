use super::*;

#[derive(Clone, Serialize)]
pub(super) struct CapturedText {
    path: String,
    hash: String,
    text: String,
}
pub(super) struct Prepared {
    pub wire: String,
    pub attachments: Value,
    pub revision: Option<String>,
    pub fence: Option<SourceFence>,
    pub pictures: Arc<[(String, String)]>,
}
impl Prepared {
    pub fn fingerprints(&self) -> Vec<(String, String)> {
        self.pictures.iter().map(|(mime, data)| (mime.clone(), digest(data))).collect()
    }
}
fn capture_text_within_limit(text: &str) -> bool {
    text.encode_utf16().take(24001).count() <= 24000
}

pub(super) fn queue_input(
    source: &Source,
    task: &Value,
    row: &Value,
    deadline: Instant,
) -> Result<Prepared> {
    let app: Value = serde_json::from_str(&source.basis.app).map_err(|_| Unsupported)?;
    let project = app["projects"].as_array().and_then(|items|items.iter().find(|p|p["id"] == source.project)).ok_or(Stale)?;
    let text = row["text"].as_str().ok_or(Unsupported)?;
    let array: &[Value] = row
        .get("files")
        .map(|v| v.as_array().map(Vec::as_slice).ok_or(Unsupported))
        .transpose()?
        .unwrap_or_default();
    if array.len() > 8 {
        return Err(Unsupported);
    }
    let mut captures = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut size: usize = 0;
    let (files, revision, fence) = if array.is_empty() {
        (Value::Null, None, None)
    } else {
        let (v, revision, f) = super::super::super::navigation::steering_sources(
            &source.roots,
            &source.basis.root,
            array,
            deadline,
        )?;
        (v, Some(revision), Some(f))
    };
    for reference in array {
        let path = reference["path"].as_str().ok_or(Unsupported)?;
        let hash = reference["hash"].as_str().ok_or(Unsupported)?;
        if path.is_empty()
            || path.encode_utf16().count() > 1024
            || hash.len() != 64
            || !hash
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
            || !seen.insert(path)
            || path.split('/').any(|p| {
                matches!(
                    p.to_ascii_lowercase().as_str(),
                    ".muse" | ".codex" | ".config" | "auth.json" | ".mcp.json"
                )
            })
        {
            return Err(Unsupported);
        }
        let file = &files[path];
        if file["binary"] != false || file["hash"] != hash {
            return Err(Stale);
        }
        let raw = file["text"].as_str().ok_or(Unsupported)?;
        // JSON encoding cannot shorten the UTF-16 length of the source text.
        // Reject an oversized capture before cloning or serializing it.
        if !capture_text_within_limit(raw) {
            return Err(Unsupported);
        }
        let capture = CapturedText {
            path: path.into(),
            hash: hash.into(),
            text: raw.into(),
        };
        size = size.checked_add(serde_json::to_string(&capture)
            .map_err(|_| Unsupported)?
            .encode_utf16()
            .count()).ok_or(Unsupported)?;
        if size > 24000 {
            return Err(Unsupported);
        }
        captures.push(capture);
    }
    let original = serde_json::to_value(&captures).map_err(|_| Unsupported)?;
    captures.sort_by(|a, b| a.path.encode_utf16().cmp(b.path.encode_utf16()));
    let sorted = serde_json::to_string(&captures).map_err(|_| Unsupported)?;
    let personal = app
        .get("memories")
        .filter(|v| !v.is_null())
        .map(|v| v.as_str().ok_or(Unsupported))
        .transpose()?
        .unwrap_or("");
    let instructions = project
        .get("instructions")
        .filter(|v| !v.is_null())
        .map(|v| v.as_str().ok_or(Unsupported))
        .transpose()?
        .unwrap_or("");
    let request = task
        .get("request")
        .filter(|v| !v.is_null())
        .map(|v| v.as_str().ok_or(Unsupported))
        .transpose()?
        .unwrap_or("");
    let mut parts = super::super::super::exec_turn::native_instruction_parts(
        task,
        personal,
        instructions,
        request,
        text,
    )?;
    if !captures.is_empty() {
        parts.push(format!("Selected source snapshots (JSON data; verify the current files before editing):\n{sorted}"));
    }
    let media = PromptMedia::read(row)?;
    if !media.references.is_empty() { parts.push(media.references); }
    let mut wire = format!("{}\n\nCurrent request:\n{text}", parts.join("\n\n"));
    if !media.notes.is_empty() {
        wire.push_str("\n\n");
        wire.push_str(&media.notes);
    }
    if wire.encode_utf16().count() + 150 > 64000 {
        return Err(Unsupported);
    }
    let images = super::super::super::navigation::prompt_images(
        &source.roots, &source.project, row, deadline,
    )?;
    let pictures = images.wire.clone();
    let fence: Option<SourceFence> = if pictures.is_empty() {
        fence
    } else {
        let roots = source.roots.clone();
        Some(Arc::new(move |until| {
            if let Some(check) = &fence { check(until)?; }
            images.verify(&roots, until)
        }))
    };
    Ok(Prepared { wire, attachments: original, revision, fence, pictures })
}

#[cfg(test)]
mod capture_limit_tests {
    use super::capture_text_within_limit;

    #[test]
    fn capture_text_limit_counts_utf16_units() {
        assert!(capture_text_within_limit(&"a".repeat(24000)));
        assert!(!capture_text_within_limit(&"a".repeat(24001)));
        assert!(capture_text_within_limit(&"🪶".repeat(12000)));
        assert!(!capture_text_within_limit(&"🪶".repeat(12001)));
    }
}
