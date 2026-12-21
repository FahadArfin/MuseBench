//! Display the official release description as bounded plain text, matching the desktop updater.
use chrono::{DateTime, SecondsFormat, Utc};
use regex::{Captures, Regex};
use std::sync::LazyLock;

static EMBEDDED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s:<(?i-u:script)(?-u:\b)[^>]*>.*?</(?i-u:script)>|<(?i-u:style)(?-u:\b)[^>]*>.*?</(?i-u:style)>)").unwrap()
});
static BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"</?(?i-u:p|div|h[1-6]|li|br)(?-u:\b)[^>]*>").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());
static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(amp|lt|gt|quot|#39);").unwrap());
static LINES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n{3,}").unwrap());

fn prefix(text: &str, units: usize) -> &str {
    let mut size = 0;
    for (at, c) in text.char_indices() {
        size += c.len_utf16();
        if size > units {
            return &text[..at];
        }
    }
    text
}

pub(super) fn plain(text: &str) -> String {
    let bounded = prefix(text, 16_000);
    let safe = EMBEDDED.replace_all(bounded, "");
    let blocks = BLOCK.replace_all(&safe, "\n");
    let text = TAG.replace_all(&blocks, "");
    let decoded = ENTITY.replace_all(&text, |m: &Captures| match &m[1] {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "#39" => "'",
        _ => unreachable!(),
    });
    let visible:String=decoded.chars().filter(|c|!matches!(*c,
        '\0'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}'|'\u{7f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')).collect();
    let compact = LINES.replace_all(&visible, "\n\n");
    prefix(compact.trim(), 8000).into()
}

pub(super) fn published_date(text: &str) -> Option<String> {
    if text.len() > 50 {
        return None;
    }
    let at = DateTime::parse_from_rfc3339(text).ok()?;
    Some(
        at.with_timezone(&Utc)
            .to_rfc3339_opts(SecondsFormat::Millis, true),
    )
}
