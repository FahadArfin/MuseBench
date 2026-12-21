// The chat menu copies retained user-visible text. Unlike file export, an
// initial request is optional and each shortened capture is marked in place.
use super::*;

const MAX_UNITS: usize = 2_000_000;
const MAX_ROWS: usize = 2_000;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    title: String,
    request: String,
    request_origin: Option<String>,
    chat_relation: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    id: String,
    role: String,
    capture_truncated: Option<bool>,
    images: Option<Value>,
}

struct Markdown {
    bytes: Zeroizing<Vec<u8>>,
    remaining: usize,
}

impl Markdown {
    fn push(&mut self, text: &str) -> Result<()> {
        if text.contains('\0') { return Err(Unsupported); }
        self.remaining = self.remaining.checked_sub(text.encode_utf16().count()).ok_or(Unsupported)?;
        self.bytes.extend_from_slice(text.as_bytes());
        Ok(())
    }

    fn images(&mut self, images: Option<Value>) -> Result<()> {
        let Some(images) = images else { return Ok(()) };
        // Reuse the validated image projection and exact marker numbering.
        // No file reads, binary media, browser notes or paths enter this text.
        let mut message = json!({});
        message["images"] = images;
        let media = match prompt_media::PromptMedia::read(&message) {
            Ok(v)=>v,
            Err(Unsupported)=>return self.push("\n\n[Image details omitted because the saved references could not be verified.]"),
            Err(e)=>return Err(e),
        };
        let items = media.images.as_array().ok_or(Unsupported)?;
        for (index, image) in items.iter().enumerate() {
            let name = image["name"].as_str().ok_or(Unsupported)?;
            if name.contains(['/', '\\', '\r', '\n']) { return Err(Unsupported); }
            self.push(if index == 0 { "\n\nAttached images: " } else { ", " })?;
            self.push(name)?;
        }
        if !media.notes.is_empty() {
            self.push("\n\n")?;
            self.push(&media.notes)?;
        }
        Ok(())
    }
}

pub(super) fn render(
    db: &Connection, task: &str, raw: &str, deadline: Instant,
) -> Result<(Zeroizing<Vec<u8>>, usize)> {
    let chat: Header = serde_json::from_str(raw).map_err(|_| Unsupported)?;
    let initial = match chat.request_origin.as_deref() {
        Some("initial") => true,
        Some("history" | "placeholder") => false,
        None => match chat.chat_relation.as_ref() {
            None => true,
            Some(link) if matches!(link["kind"].as_str(), Some("side" | "fork")) => false,
            _ => return Err(Unsupported),
        },
        _ => return Err(Unsupported),
    };
    let mut request = (initial && !chat.request.is_empty()).then_some(chat.request.as_str());
    let mut out = Markdown { bytes: Zeroizing::new(Vec::new()), remaining: MAX_UNITS };
    out.push("# ")?;
    out.push(&chat.title.replace(['\r', '\n'], " "))?;
    out.push("\n\n")?;
    let mut budget = 32 * 1024 * 1024usize;
    let mut body_units = MAX_UNITS;
    let mut truncated = 0;
    let mut count = 0;
    let mut wrote = false;
    let mut stmt = db.prepare(
        "SELECT message_id, role,
            CASE WHEN length(CAST(text AS BLOB))<=4194304 THEN text END,
            CASE WHEN length(CAST(metadata AS BLOB))<=1048576 THEN metadata END
         FROM chat_history WHERE task_id=?1 ORDER BY seq LIMIT ?2",
    )?;
    let mut rows = stmt.query(params![task, MAX_ROWS as i64 + 1])?;
    while let Some(row) = rows.next()? {
        count += 1;
        if count > MAX_ROWS || Instant::now() >= deadline { return Err(Unsupported); }
        let field = |index| row.get_ref(index)?.as_str().map_err(|_| Unsupported);
        let (id, role, text, meta) = (field(0)?, field(1)?, field(2)?, field(3)?);
        budget = budget.checked_sub(id.len() + role.len() + text.len() + meta.len()).ok_or(Unsupported)?;
        body_units = body_units.checked_sub(text.encode_utf16().count()).ok_or(Unsupported)?;
        if role == "system" { continue; }
        if !matches!(role, "user" | "assistant") || id.is_empty() || id.len() > 800 {
            return Err(Unsupported);
        }
        let info: Metadata = serde_json::from_str(meta).map_err(|_| Unsupported)?;
        if info.id != id || info.role != role { return Err(Stale); }
        if let Some(first) = request.take().filter(|first| *first != text) {
            out.push("## You\n\n")?;
            out.push(first)?;
            out.push("\n\n")?;
        }
        if wrote { out.push("\n\n")?; }
        wrote = true;
        out.push(if role == "user" { "## You\n\n" } else { "## Muse\n\n" })?;
        // A Windows clipboard terminates at NUL. Preserve both sides of
        // the saved message and make the substitution visible in the preview.
        if text.contains('\0') {
            out.push(&text.replace('\0', "␀"))?;
            out.push("\n\n[Embedded null characters are shown as ␀.]")?;
        } else {
            out.push(text)?;
        }
        out.images(info.images)?;
        if info.capture_truncated == Some(true) {
            truncated += 1;
            out.push("\n\n[The saved capture was truncated.]")?;
        }
    }
    if let Some(first) = request {
        out.push("## You\n\n")?;
        out.push(first)?;
        out.push("\n\n")?;
    }
    out.push("\n")?;
    Ok((out.bytes, truncated))
}
