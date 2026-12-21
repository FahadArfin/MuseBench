// Used by both saved project checks and repeated goal failure detection.
// Field order and truncation are part of the existing failure fingerprint.
#[derive(serde::Serialize)]
pub(crate) struct Diagnostic {
    pub(super) path: String,
    pub(super) line: u64,
    pub(super) column: u64,
    pub(super) severity: &'static str,
    pub(super) message: String,
}

fn diagnostic(line: &str) -> Option<Diagnostic> {
    let line = line.trim_end_matches('\r');
    for (i, _) in line.match_indices(':') {
        let label = line[i + 1..].trim_start();
        let (severity, word) = if label
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("error"))
        {
            ("error", 5)
        } else if label
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("warning"))
        {
            ("warning", 7)
        } else {
            continue;
        };
        if label
            .as_bytes()
            .get(word)
            .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
        {
            continue;
        }
        let left = &line[..i];
        let loc = if let Some(s) = left.strip_suffix(')') {
            s.rsplit_once('(')
                .and_then(|(path, loc)| loc.split_once(',').map(|(l, c)| (path, l, c)))
        } else {
            left.rsplit_once(':')
                .and_then(|(left, c)| left.rsplit_once(':').map(|(path, l)| (path, l, c)))
        };
        let Some((path, l, c)) = loc else { continue };
        let path = path.replace('\\', "/");
        if path.is_empty()
            || path.starts_with('/')
            || path.contains(':')
            || path.encode_utf16().count() > 1024
            || path.split('/').any(|v| v == "." || v == "..")
            || ![l, c]
                .iter()
                .all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
        {
            continue;
        }
        let message = label[word..].trim_start();
        let mut length = 0;
        let end = message
            .char_indices()
            .find_map(|(i, ch)| {
                length += ch.len_utf16();
                (length > 1000).then_some(i)
            })
            .unwrap_or(message.len());
        return Some(Diagnostic {
            path,
            line: l.parse().ok()?,
            column: c.parse().ok()?,
            severity,
            message: message[..end].to_owned(),
        });
    }
    None
}

pub(super) fn parse(log: &str) -> Vec<Diagnostic> {
    let mut clean = String::with_capacity(log.len());
    let mut cursor = 0;
    while let Some(at) = log[cursor..].find("\x1b[") {
        let at = cursor + at;
        clean.push_str(&log[cursor..at]);
        let end = at
            + 2
            + log[at + 2..]
                .bytes()
                .take_while(|b| b.is_ascii_digit() || *b == b';')
                .count();
        if log.as_bytes().get(end) == Some(&b'm') {
            cursor = end + 1;
        } else {
            clean.push('\x1b');
            cursor = at + 1;
        }
    }
    clean.push_str(&log[cursor..]);
    clean.split('\n').filter_map(diagnostic).take(100).collect()
}
