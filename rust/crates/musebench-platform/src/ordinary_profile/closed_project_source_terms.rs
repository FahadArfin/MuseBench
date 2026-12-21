// Literal matches are always positioned in the original bytes. In particular,
// lowercasing can change a Unicode scalar's byte length or expand it to several
// scalars. Never use an offset in the folded string as a source offset.
struct Query {
    needle: String,
    mode: ProjectSourceMode,
    case_sensitive: bool,
}
fn identifier(ch: char) -> bool { ch == '_' || ch == '$' || ch.is_alphanumeric() }

impl Query {
    fn new(text: &str, mode: ProjectSourceMode, case_sensitive: bool) -> Result<Self> {
        if text.encode_utf16().take(101).count() > 100 || text.trim().is_empty()
            || text.chars().any(char::is_control)
            || (mode == ProjectSourceMode::Definition || mode.script()) && (!text.chars().all(identifier)
                || text.chars().next().is_some_and(char::is_numeric))
        {
            return Err(Unsupported);
        }
        let needle = if case_sensitive { text.to_owned() }
            else { text.chars().flat_map(char::to_lowercase).collect() };
        Ok(Self { needle, mode, case_sensitive })
    }

    fn visit(&self, line: &str, definitions: &[usize], mut accept: impl FnMut(usize, usize, bool) -> bool) {
        if line.is_empty() || self.mode == ProjectSourceMode::Definition && definitions.is_empty() { return; }
        let mut offsets = Vec::new();
        let folded;
        let search = if self.case_sensitive {
            line
        } else if line.is_ascii() {
            folded = line.to_ascii_lowercase();
            folded.as_str()
        } else {
            let mut lower = String::with_capacity(line.len());
            for (byte, ch) in line.char_indices() {
                offsets.push((lower.len(), byte));
                lower.extend(ch.to_lowercase());
            }
            offsets.push((lower.len(), line.len()));
            folded = lower;
            folded.as_str()
        };
        let byte = |at: usize| -> Option<usize> {
            if offsets.is_empty() { return Some(at); }
            let index = offsets.binary_search_by_key(&at, |&(normalized, _)| normalized).ok()?;
            Some(offsets[index].1)
        };
        for (offset, found) in search.match_indices(self.needle.as_str()) {
            let (Some(start), Some(end)) = (byte(offset), byte(offset + found.len())) else { continue; };
            let complete = !line[..start].chars().next_back().is_some_and(identifier)
                && !line[end..].chars().next().is_some_and(identifier);
            if !complete && self.mode != ProjectSourceMode::Literal { continue; }
            let definition = complete && definitions.binary_search(&start).is_ok();
            if !definition && self.mode == ProjectSourceMode::Definition { continue; }
            if !accept(start, end, definition) { break; }
        }
    }
}

fn excerpt(line: &str, start: usize, end: usize) -> String {
    let left = line[..start].char_indices().rev().nth(69).map_or(0, |(at, _)| at);
    let right = line[end..].char_indices().nth(90).map_or(line.len(), |(at, _)| end + at);
    let mut text = String::new();
    if left > 0 { text.push('…'); }
    text.extend(line[left..right].chars().map(|c| if c.is_control() { ' ' } else { c }));
    if right < line.len() { text.push('…'); }
    text
}

// Skip the whole source, not just the match line, when the source contains
// common credential material. The path policy also excludes credential stores.
fn protected_content(text: &str) -> bool {
    if text.chars().any(|c| (c.is_control() && !matches!(c, '\t' | '\r' | '\n'))
        || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) { return true; }
    let lower = text.to_ascii_lowercase();
    if lower.contains("private key-----") { return true; }
    // Scan once per marker for the whole bounded buffer. Handling each marker
    // separately for every tiny line made blank generated files expensive.
    for prefix in ["ghp_", "gho_", "ghs_", "github_pat_", "sk-proj-", "sk-live-", "sk_live_",
        "akia", "asia", "xoxb-", "xoxp-", "bearer ", "aiza"] {
        if lower.match_indices(prefix).any(|(offset, _)| {
            lower[offset + prefix.len()..].bytes().take_while(|b|
                b.is_ascii_alphanumeric() || b"-_.+/=".contains(b)).take(16).count() == 16
        }) { return true; }
    }
    if lower.split("://").skip(1).any(|tail|
        tail.split(['/', '?', '#', ' ', '"', '\'', '\t', '\n', '\r']).next()
            .and_then(|v| v.split_once('@')).is_some_and(|(auth, _)| auth.contains(':')))
    { return true; }
    for key in ["password", "passwd", "secret", "api_key", "api-key", "apikey", "token", "accesskey", "private_key", "authorization"] {
        for (offset, _) in lower.match_indices(key) {
            let rest = lower[offset + key.len()..].trim_start_matches(['\'', '"', ' ', '\t']);
            let Some(value) = rest.strip_prefix([':', '=']) else { continue; };
            let value = value.trim_start();
            if value.starts_with(['\'', '"', '`']) {
                let body = value.get(1..).unwrap_or_default();
                if !body.starts_with(['\'', '"', '`']) { return true; }
            } else if value.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
                && value.bytes().take_while(|b| b.is_ascii_alphanumeric() || b"-_./+".contains(b)).take(16).count() == 16
            { return true; }
        }
    }
    false
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Language { Script, Rust, Css, Text, Data }

// Lightweight declaration hints only. There is deliberately no symbol
// resolution, compiler invocation, module loading or evaluation of macros.
struct Lex {
    language: Language,
    blocks: usize,
    quote: Option<u8>,
    raw_hashes: Option<usize>,
    expect_name: bool,
}
impl Lex {
    fn new(language: Language) -> Self {
        Self { language, blocks: 0, quote: None, raw_hashes: None, expect_name: false }
    }
    fn declarations(&mut self, line: &str) -> Vec<usize> {
        let mut matches = Vec::new();
        if matches!(self.language, Language::Text | Language::Data) { return matches; }
        let bytes = line.as_bytes();
        let rust = self.language == Language::Rust;
        let script = self.language == Language::Script;
        let mut previous = None;
        let mut at = 0;
        while at < bytes.len() {
            let b = bytes[at];
            let next = bytes.get(at + 1).copied();
            if self.blocks > 0 {
                if b == b'*' && next == Some(b'/') { self.blocks -= 1; at += 2; }
                else if rust && b == b'/' && next == Some(b'*') { self.blocks += 1; at += 2; }
                else { at += 1; }
                continue;
            }
            if let Some(hashes) = self.raw_hashes {
                if b == b'"' && bytes[at + 1..].iter().take_while(|c| **c == b'#').take(hashes).count() == hashes {
                    self.raw_hashes = None;
                    at += hashes;
                }
                at += 1;
                continue;
            }
            if let Some(quote) = self.quote {
                if b == b'\\' { at += 2; continue; }
                if b == quote { self.quote = None; }
                at += 1;
                continue;
            }
            if b.is_ascii_whitespace() { at += 1; continue; }
            if b == b'/' && next == Some(b'/') && (rust || script) { break; }
            if b == b'/' && next == Some(b'*') { self.blocks = 1; at += 2; continue; }
            if rust && b == b'r' && matches!(next, Some(b'#' | b'"')) {
                let hashes = bytes[at + 1..].iter().take_while(|c| **c == b'#').count();
                if bytes.get(at + 1 + hashes) == Some(&b'"') {
                    self.raw_hashes = Some(hashes);
                    self.expect_name = false;
                    at += 2 + hashes;
                    continue;
                }
                if hashes == 1 { at += 2; continue; }
            }
            if rust && b == b'\'' && next.is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
                && bytes.get(at + 2) != Some(&b'\'') {
                // A lifetime can precede a later declaration on the same line.
                self.expect_name = false;
                at += 1;
                while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                    at += 1;
                }
                continue;
            }
            if matches!(b, b'"' | b'\'') || (script && b == b'`') {
                self.quote = Some(b);
                self.expect_name = false;
                at += 1;
                continue;
            }
            let Some(start) = line.get(at..).and_then(|s| s.chars().next()) else { at += 1; continue; };
            if !identifier(start) {
                if !matches!(b, b'*' | b'!') { self.expect_name = false; }
                previous = Some(b);
                at += start.len_utf8();
                continue;
            }
            let begin = at;
            for c in line[begin..].chars().take_while(|c| identifier(*c)) { at += c.len_utf8(); }
            let word = &line[begin..at];
            if self.language == Language::Css {
                if matches!(previous, Some(b'.' | b'#'))
                    && !matches!(line[at..].trim_start().as_bytes().first(), Some(b';' | b'}'))
                { matches.push(begin); }
            } else if rust && self.expect_name && matches!(word, "mut" | "fn" | "unsafe" | "extern") {
                // e.g. static mut COUNT, let mut next or const fn build.
                self.expect_name = true;
            } else if self.expect_name {
                matches.push(begin);
                self.expect_name = false;
            } else {
                let keyword = if rust {
                    matches!(word, "fn" | "struct" | "trait" | "enum" | "union" | "type" | "const" |
                        "static" | "mod" | "macro_rules" | "macro" | "let")
                } else {
                    matches!(word, "function" | "class" | "interface" | "type" | "enum" | "const" |
                        "var" | "let" | "namespace" | "module")
                };
                self.expect_name = keyword && previous != Some(b'.');
                if script && !keyword && !matches!(word, "if" | "for" | "while" | "switch" | "catch" | "with")
                    && matches!(previous, None | Some(b'{' | b',' | b';' | b'}' | b'*'))
                    && method_body(&line[at..])
                { matches.push(begin); }
            }
            previous = if script && matches!(word, "async" | "static" | "get" | "set" | "public" | "private" | "protected" | "override") {
                None
            } else { Some(b'_') };
        }
        if !rust && self.quote != Some(b'`') && !line.ends_with('\\') { self.quote = None; }
        matches
    }
}

fn method_body(suffix: &str) -> bool {
    // Keep method lookahead local even on malformed or minified input.
    let mut end = suffix.len().min(512);
    while !suffix.is_char_boundary(end) { end -= 1; }
    let suffix = suffix[..end].trim_start();
    let Some(args) = suffix.strip_prefix('(') else { return false; };
    let Some((_, tail)) = args.split_once(')') else { return false; };
    tail.trim_start().starts_with(['{', ':'])
}

#[cfg(test)]
#[test]
fn method_lookahead_retains_prefix_at_unicode_boundary() {
    // The 512-byte lookahead ends halfway through the final scalar.
    // Exercise declaration discovery rather than just its lookahead helper.
    let line = format!("render() {{}}{}é", " ".repeat(506));
    assert_eq!(Lex::new(Language::Script).declarations(&line), vec![0]);
    let negative = format!("render() + {}é", " ".repeat(505));
    assert!(Lex::new(Language::Script).declarations(&negative).is_empty());
}
