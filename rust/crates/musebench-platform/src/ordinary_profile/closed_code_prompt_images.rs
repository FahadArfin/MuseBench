use base64::{engine::general_purpose::STANDARD, Engine};

pub(in crate::ordinary_profile) struct PromptImages {
    pins: Option<HeldImages>,
    pub(in crate::ordinary_profile) wire: std::sync::Arc<[(String, String)]>,
}
impl PromptImages {
    pub(in crate::ordinary_profile) fn verify(
        &self,
        roots: &OrdinarySourceRoots,
        deadline: Instant,
    ) -> Result<()> {
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        if let Some(held) = &self.pins {
            held._dir.verify(roots)?;
        }
        Ok(())
    }
}
pub(in crate::ordinary_profile) fn prompt_images(
    roots: &OrdinarySourceRoots,
    project: &str,
    draft: &Value,
    deadline: Instant,
) -> Result<PromptImages> {
    let refs = images(draft)?;
    let mut choices = Vec::new();
    let mut index = 0;
    let mut remaining = 7 * 1024 * 1024;
    for image in draft["images"].as_array().into_iter().flatten() {
        let reference = &refs[index];
        if !(8..=remaining).contains(&reference.bytes) {
            return Err(Unsupported);
        }
        choices.push((index, image["mime"].as_str().ok_or(Unsupported)?));
        remaining -= reference.bytes;
        index += if image.get("annotation").is_some() {
            2
        } else {
            1
        };
    }
    let pins = hold(roots, project, &refs)?;
    let mut wire = Vec::with_capacity(choices.len());
    for (idx, mime) in choices {
        if Instant::now() >= deadline {
            return Err(Stale);
        }
        let f = &pins.as_ref().ok_or(Stale)?._files[idx];
        let mut bytes = vec![0; refs[idx].bytes];
        if f.seek_read(&mut bytes, 0).map_err(|_| Stale)? != bytes.len() {
            return Err(Stale);
        }
        let matches = match mime {
            "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
            "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
            _ => false,
        };
        if !matches {
            return Err(Unsupported);
        }
        wire.push((mime.to_owned(), STANDARD.encode(bytes)));
    }
    let output = PromptImages {
        pins,
        wire: wire.into(),
    };
    output.verify(roots, deadline)?;
    Ok(output)
}
