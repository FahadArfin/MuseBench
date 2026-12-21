use super::*;

// A saved user prompt can span several pages. Offsets are UTF-16 positions,
// so an emoji can split across a page boundary. Decode only after the
// verified original units have been joined.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Part {
    id: String,
    role: String,
    revision: String,
    offset: usize,
    text_length: usize,
    text: String,
    text_units: Option<Vec<u16>>,
    capture_truncated: bool,
}

pub(super) fn prompt(
    profile: Arc<OrdinaryProfile>, task: &str, id: &str, revision: &str,
    cancel: &AtomicBool, deadline: Instant,
) -> Option<String> {
    read_prompt(profile, task, id, revision, None, 1_048_576, cancel, deadline)
}

/// Read only the exact saved prompt length that recall reviewed, bounded to
/// the draft limit. Keep the complete UTF-16 decoding shared with Copy.
pub(in crate::ordinary_startup_view) fn recall_prompt(
    profile: Arc<OrdinaryProfile>, task: &str, id: &str, revision: &str,
    length: usize, deadline: Instant,
) -> Option<String> {
    let cancel = AtomicBool::new(false);
    if !(1..=16_000).contains(&length) { return None; }
    read_prompt(profile, task, id, revision, Some(length), 16_000, &cancel, deadline)
        .filter(|text| !text.trim().is_empty())
}

fn read_prompt(
    profile: Arc<OrdinaryProfile>, task: &str, id: &str, revision: &str,
    mut expected: Option<usize>, limit: usize, cancel: &AtomicBool, deadline: Instant,
) -> Option<String> {
    let mut units = Vec::new();
    loop {
        if cancel.load(Ordering::Acquire) || Instant::now() >= deadline { return None; }
        let offset = units.len();
        let row = OrdinaryWorker::read_bootstrap_history_part(
            profile.clone(), task, id, revision, offset, deadline,
        ).ok()??;
        let page: Part = serde_json::from_value(row).ok()?;
        if page.id != id || page.role != "user" || page.revision != revision
            || page.capture_truncated || page.offset != offset || page.text_length <= offset
            || !(1..=limit).contains(&page.text_length)
            || expected.is_some_and(|n| n != page.text_length)
        {
            return None;
        }
        expected = Some(page.text_length);
        let chunk = page.text_units.unwrap_or_else(|| page.text.encode_utf16().collect());
        if chunk.is_empty() || chunk.len() != (page.text_length - offset).min(saved_history::BODY_UNITS)
            || chunk.contains(&0)
        {
            return None;
        }
        units.extend(chunk);
        if units.len() == page.text_length { return String::from_utf16(&units).ok(); }
    }
}

pub(super) fn quote(text: String) -> Option<String> {
    let normal = text.replace("\r\n", "\n").replace('\r', "\n");
    let size = normal.encode_utf16().count() + 2 * (1 + normal.matches('\n').count());
    if size > 2_000_000 { return None; }
    Some(format!("> {}", normal.replace('\n', "\n> ")))
}
