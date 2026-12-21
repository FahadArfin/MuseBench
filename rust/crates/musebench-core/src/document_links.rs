//! The original Markdown discovery grammar. Match only the bounded prefix of the saved message.
use regex::Regex;
use std::sync::LazyLock;

static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s:```.*?```)|`[^`]*`").unwrap());
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([^\]\n]{1,300})\]\(<?([^\n)<>]+)>?\)").unwrap());

// SessionFiles lists links in retained message text in addition to explicit
// change records and file references. Its grammar allows a quoted title and
// angle-delimited targets with spaces, independently of chat link buttons.
static OUTPUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\[([^\]\n]{0,500})\]\(\s*(?:<([^>\n]+)>|([^\s)]+))(?:\s+"[^"\n]*")?\s*\)"#).unwrap()
});

pub fn visit_session_files(text: &str, mut visit: impl FnMut(&str) -> bool) {
    let mut units = 0;
    let end = text.char_indices().find_map(|(i, c)| {
        units += c.len_utf16();
        (units > 500_000).then_some(i)
    }).unwrap_or(text.len());
    for capture in OUTPUT.captures_iter(&text[..end]) {
        if capture[1].encode_utf16().count() > 500 {
            continue;
        }
        if let Some(target) = capture.get(2).or_else(|| capture.get(3)) {
            if target.len() <= 12_000 && !visit(target.as_str()) {
                break;
            }
        }
    }
}

pub fn visit(text: &str, mut link: impl FnMut(&str, &str) -> bool) {
    let mut units = 0usize;
    let end = text
        .char_indices()
        .find_map(|(i, c)| {
            units += c.len_utf16();
            (units > 128_000).then_some(i)
        })
        .unwrap_or(text.len());
    if !text[..end].contains('[') {
        return;
    }
    let clean = CODE.replace_all(&text[..end], "");
    for m in LINK.captures_iter(&clean) {
        let label = &m[1];
        let target = &m[2];
        if label.encode_utf16().count() <= 300
            && target.encode_utf16().count() <= 4096
            && !link(label, target)
        {
            break;
        }
    }
}
