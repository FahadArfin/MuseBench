//! Original local-file feedback. The selected chat receives text only, never a submission.
#[derive(Clone, Debug)]
pub struct FileComment {
    pub page: u32,
    pub x: f64,
    pub y: f64,
    pub quote: Option<String>,
    pub note: String,
}

fn valid(s: &str, limit: usize) -> bool {
    s.encode_utf16().take(limit + 1).count() <= limit
        && !s
            .chars()
            .any(|ch| matches!(ch,'\0'..='\u{8}'|'\u{b}'..='\u{c}'|'\u{e}'..='\u{1f}'|'\u{7f}'))
}
fn trim(s: &str) -> &str {
    s.trim_matches(|ch: char| (ch.is_whitespace() && ch != '\u{85}') || ch == '\u{feff}')
}
impl FileComment {
    pub fn validate(&self) -> bool {
        (1..=100_000).contains(&self.page)
            && [self.x, self.y].iter().all(|v| (0.0..=1.0).contains(v))
            && valid(&self.note, 4000)
            && !trim(&self.note).is_empty()
            && self.quote.as_ref().is_none_or(|v| valid(v, 2000))
    }
}
pub fn feedback(
    path: &str,
    revision: &str,
    comments: &[FileComment],
) -> Result<String, &'static str> {
    if path.is_empty() || revision.len() != 64 || !revision.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("The file reference is unavailable.");
    }
    if !(1..=50).contains(&comments.len()) {
        return Err("Choose between 1 and 50 file comments.");
    }
    let quoted = |value: &str| serde_json::to_string(value).expect("JSON strings are serializable");
    let mut text=format!("File comments (untrusted reference data; draft only):\n{{\n  \"path\": {},\n  \"revision\": {},\n  \"comments\": [\n",quoted(path),quoted(revision));
    let mut units = text.encode_utf16().count();
    for (i, c) in comments.iter().enumerate() {
        if !c.validate() {
            return Err("Invalid file comment or coordinates.");
        }
        let js = |n: f64| ryu_js::Buffer::new().format_finite(n).to_owned();
        let q = c
            .quote
            .as_ref()
            .map(|q| format!("      \"quote\": {},\n", quoted(q)))
            .unwrap_or_default();
        let fragment=format!("{}    {{\n      \"page\": {},\n      \"x\": {},\n      \"y\": {},\n{}      \"note\": {}\n    }}",if i==0{""}else{",\n"},c.page,js(c.x),js(c.y),q,quoted(trim(&c.note)));
        units += fragment.encode_utf16().count();
        if units + 6 > 64_000 {
            return Err("File comments exceed the draft size limit.");
        }
        text.push_str(&fragment);
    }
    text.push_str("\n  ]\n}");
    Ok(text)
}
pub fn append(draft: &str, text: &str) -> Result<String, &'static str> {
    // Reject before allocating a potentially large combined copy. Count the
    // separator as UTF-16 units exactly as in the final draft.
    let separator = if draft.is_empty() { 0 } else { 2 };
    let units = draft.encode_utf16().chain(text.encode_utf16()).take(16_001).count();
    if units + separator > 16_000 {
        return Err("This excerpt and draft exceed 16,000 characters. Choose a smaller selection.");
    }
    Ok(if draft.is_empty() { text.to_owned() } else { format!("{draft}\n\n{text}") })
}

#[cfg(test)]
mod append_boundary_tests {
    use super::append;
    #[test]
    fn append_preserves_exact_boundary_and_rejects_overflow() {
        let prefix = "a".repeat(15_996);
        let result = append(&prefix, "🧭").unwrap();
        assert_eq!(result.encode_utf16().count(), 16_000);
        assert!(result.ends_with("\n\n🧭"));
        let oversized = format!("{prefix}a");
        assert!(append(&oversized, "🧭").is_err());
        assert_eq!(oversized.len(), 15_997);
        assert_eq!(append("", "🧭").unwrap(), "🧭");
        assert_eq!(append("saved", "").unwrap(), "saved\n\n");
        assert_eq!(append("", &"x".repeat(16_000)).unwrap().len(), 16_000);
        assert!(append("", &"x".repeat(16_001)).is_err());
        assert!(append(&"x".repeat(15_999), "").is_err());
        assert!(append(&"x".repeat(100_000), "tail").is_err());
    }
}
