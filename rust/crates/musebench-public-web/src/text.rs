use regex::Regex;
use std::sync::LazyLock;

const SUPPRESS: &[&str] = &[
    "script", "style", "noscript", "template", "svg", "iframe", "head", "title",
];
const BLOCK: &[&str] = &[
    "p",
    "div",
    "li",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "section",
    "article",
    "tr",
    "blockquote",
    "pre",
];
static ENTITIES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i-u)&(#(?:x[0-9a-f]{1,6}|[0-9]{1,7})|[a-z]+);").unwrap());
static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i-u)<title[\t\n\x0c\r />]").unwrap());

fn entities(source: &str) -> String {
    ENTITIES
        .replace_all(source, |m: &regex::Captures| {
            let key = m[1].to_ascii_lowercase();
            if key.starts_with('#') {
                let number = if let Some(hex) = key.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16)
                } else {
                    key[1..].parse()
                };
                return number
                    .ok()
                    .filter(|n| *n > 0)
                    .and_then(char::from_u32)
                    .unwrap_or('\u{fffd}')
                    .to_string();
            }
            match key.as_str() {
                "amp" => "&",
                "lt" => "<",
                "gt" => ">",
                "quot" => "\"",
                "apos" => "'",
                "nbsp" => " ",
                "ndash" => "–",
                "mdash" => "—",
                "hellip" => "…",
                "copy" => "©",
                "reg" => "®",
                _ => &m[0],
            }
            .to_owned()
        })
        .into_owned()
}

// ECMAScript String.trim includes BOM and excludes NEL.
fn js_space(c: char) -> bool {
    matches!(c,'\u{0009}'..='\u{000d}'|' '|'\u{00a0}'|'\u{1680}'|'\u{2000}'..='\u{200a}'|'\u{2028}'|'\u{2029}'|'\u{202f}'|'\u{205f}'|'\u{3000}'|'\u{feff}')
}
fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut spaces = false;
    let mut newlines = 0;
    for c in s.chars() {
        match c {
            '\0'..='\x08' | '\x0b' | '\x0c' | '\x0e'..='\x1f' | '\x7f' => (),
            ' ' | '\t' => spaces = true,
            '\n' => {
                spaces = false;
                if newlines < 2 {
                    out.push('\n');
                }
                newlines += 1;
            }
            c => {
                if spaces && newlines == 0 {
                    out.push(' ');
                }
                spaces = false;
                newlines = 0;
                out.push(c);
            }
        }
    }
    out.trim_matches(js_space).to_owned()
}
/// The prefix includes the full scalar at a Windows UTF-16 cutoff. The flag
/// records when JSON.stringify would preserve just its first surrogate.
fn prefix(s: &str, max: usize) -> (&str, bool) {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        if units == max {
            return (&s[..i], false);
        }
        units += c.len_utf16();
        if units > max {
            return (&s[..i + c.len_utf8()], true);
        }
    }
    (s, false)
}
fn quoted(s: &str, cut_pair: bool) -> String {
    if cut_pair {
        let c = s.chars().next_back().expect("partial scalar");
        let mut escaped = serde_json::to_string(&s[..s.len() - c.len_utf8()]).unwrap();
        escaped.pop();
        let high = 0xd800 + ((c as u32 - 0x10000) >> 10);
        use std::fmt::Write;
        write!(escaped, "\\u{high:04x}\"").unwrap();
        escaped
    } else {
        serde_json::to_string(s).unwrap()
    }
}
fn without_tags(s: &str) -> (String, bool) {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('<') {
        out.push_str(&rest[..i]);
        let Some(end) = rest[i..].find('>') else {
            return (out, false);
        };
        rest = &rest[i + end + 1..];
    }
    out.push_str(rest);
    (out, true)
}
// Prefixes such as </scripture> are not closing tags for <script>.
fn closing_tag(lower: &str, tag: &str) -> Option<usize> {
    let needle = format!("</{tag}");
    lower.match_indices(&needle).find_map(|(at, _)| {
        let next = lower.as_bytes().get(at + needle.len()).copied()?;
        (next == b'>' || next == b'/' || next.is_ascii_whitespace()).then_some(at)
    })
}

pub(crate) fn extract(body: &str, html: bool) -> (String, String, bool) {
    let (title, text) = if html {
        let lower = body.to_ascii_lowercase();
        let title = TITLE
            .find(body)
            .and_then(|start| {
                let begin = body[start.start()..].find('>')? + start.start() + 1;
                let end = closing_tag(&lower[begin..], "title")? + begin;
                let (raw, half) = prefix(&body[begin..end], 2000);
                let (raw, tail_kept) = without_tags(raw);
                let value = clean(&entities(&raw));
                let (short, partial) = prefix(&value, 400);
                Some(quoted(
                    short,
                    partial || (half && tail_kept && short.len() == value.len()),
                ))
            })
            .unwrap_or_else(|| "null".into());
        let mut out = String::with_capacity(body.len());
        let mut pos = 0;
        while pos < body.len() {
            let Some(index) = body[pos..].find('<') else {
                out.push_str(&body[pos..]);
                break;
            };
            let open = pos + index;
            out.push_str(&body[pos..open]);
            if body[open..].starts_with("<!--") {
                let Some(end) = body[open + 4..].find("-->") else {
                    break;
                };
                pos = open + 4 + end + 3;
                out.push(' ');
                continue;
            }
            let Some(end) = body[open + 1..].find('>') else {
                break;
            };
            let end = open + 1 + end;
            let token = lower[open + 1..end].trim_start_matches(js_space);
            let closing = token.starts_with('/');
            let token = token
                .strip_prefix('/')
                .unwrap_or(token)
                .trim_start_matches(js_space);
            pos = end + 1;
            if !token
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_alphabetic)
            {
                out.push(' ');
                continue;
            }
            let len = token
                .bytes()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(*c, b':' | b'-'))
                .count();
            let tag = &token[..len];
            if !closing && SUPPRESS.contains(&tag) {
                let Some(close) = closing_tag(&lower[pos..], tag) else {
                    break;
                };
                let Some(end) = body[pos + close..].find('>') else {
                    break;
                };
                pos += close + end + 1;
                out.push(' ');
                continue;
            }
            out.push(if tag == "br" || closing && BLOCK.contains(&tag) {
                '\n'
            } else {
                ' '
            });
        }
        (title, clean(&entities(&out)))
    } else {
        ("null".into(), clean(body))
    };
    let (short, half) = prefix(&text, 24000);
    (
        title,
        quoted(short, half),
        half || short.len() != text.len(),
    )
}

#[cfg(test)]
mod title_boundary_tests {
    use super::extract;

    #[test]
    fn title_extraction_ignores_custom_element_prefixes() {
        let (title, _, _) = extract(
            "<title-card>Wrong</title-card><title lang='en'>Correct</title>", true,
        );
        assert_eq!(title, "\"Correct\"");
        let (title, _, _) = extract("<title:custom>Wrong</title:custom>", true);
        assert_eq!(title, "null");
        let (title, _, _) = extract("<TITLE>Normal</TITLE>", true);
        assert_eq!(title, "\"Normal\"");
    }
}
