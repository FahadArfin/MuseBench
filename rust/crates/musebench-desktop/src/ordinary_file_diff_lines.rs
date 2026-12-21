pub(super) fn summarize_diff(
    before: &str, after: &str, page: usize, full: bool,
) -> (String, usize, Option<DiffStats>) {
    let mut starts = Vec::new();
    let (body, pages, counts) = OrdinarySavedReports::diff_page_with_hunks(
        before, after, page, full, &mut starts,
    );
    (body, pages, counts.map(|counts| DiffStats { counts, page, starts }))
}

pub(super) struct DiffStats {
    counts: (u64, u64, bool, usize),
    page: usize,
    starts: Vec<(usize, usize)>,
}

// Highlight plain source only. Ranges are UTF-8 byte boundaries in the
// displayed row and never produce markup, links or executable content.
fn review_line(line: &str, colorize: bool, dark: bool) -> StyledText {
    let mut ranges = Vec::new();
    let mut next = 18;
    while colorize && ranges.len() < 240 && next < line.len() {
        let Some(s) = line.get(next..) else { break };
        let Some(ch) = s.chars().next() else { break };
        let start = next;
        next += ch.len_utf8();
        let colors = if s.starts_with("//") || s.starts_with("/*") || s.starts_with("<!--")
            || (ch == '#' && line[..start].ends_with(char::is_whitespace)) {
            next = line.len();
            (0x4c6857, 0x96c8a3)
        } else if matches!(ch, '"' | '\'' | '\u{60}') {
            let mut escape = false;
            for c in line[next..].chars() {
                next += c.len_utf8();
                if escape { escape = false; }
                else if c == '\\' { escape = true; }
                else if c == ch { break; }
            }
            if line[next..].trim_start().starts_with(':') { (0x175899, 0x9bcdff) } else { (0x864111, 0xffc38a) }
        } else if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '$') {
            next = start + s.bytes().take_while(|&b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$')).count();
            if ch.is_ascii_digit() {
                (0x136876, 0x76d8dc)
            } else if matches!(&line[start..next],
                "as" | "async" | "await" | "break" | "case" | "catch" | "class" | "const" | "continue"
                | "def" | "default" | "delete" | "do" | "elif" | "else" | "enum" | "except"
                | "export" | "extends" | "false" | "finally" | "fn" | "for" | "from" | "function"
                | "if" | "impl" | "import" | "in" | "interface" | "let" | "match" | "mod"
                | "mut" | "new" | "None" | "null" | "pub" | "return" | "self" | "static"
                | "struct" | "switch" | "throw" | "true" | "try" | "type" | "use" | "var" | "while"
                | "implements" | "instanceof" | "of" | "pass" | "private" | "protected" | "public"
                | "raise" | "readonly" | "super" | "this" | "typeof" | "undefined" | "void" | "with" | "yield"
            ) {
                (0x643c9b, 0xdab0ff)
            } else if line[next..].trim_start().starts_with('(') {
                (0x175899, 0x9bcdff)
            } else { continue; }
        } else if "{}()[]:,;=<>+*/!?&|%-".contains(ch) {
            (0x555869, 0xb3b9c9)
        } else { continue };
        ranges.push((start..next, HighlightStyle {
            color: Some(rgb(if dark { colors.1 } else { colors.0 }).into()), ..Default::default()
        }));
    }
    StyledText::new(line.to_owned()).with_highlights(ranges)
}

pub(super) fn comparison_text(id: &'static str, path: &str, text: &str, changed: bool, cx: &App) -> Stateful<Div> {
    comparison_text_with_whitespace(id, path, text, changed, false, cx)
}

// Pages may start mid-edit or even mid-line. Never pair or remove rows here.
// Leave the fixed-width old/new gutter, clipboard and accessibility text intact.
fn mark_changed_row(line: &str) -> Option<(String, Vec<std::ops::Range<usize>>)> {
    let gutter = line.get(..18)?;
    if !matches!(gutter.as_bytes()[16], b'+' | b'-') || gutter.as_bytes()[17] != b' '
        || !gutter.as_bytes()[..16].iter().all(|b| b.is_ascii_digit() || *b == b' ') {
        return None;
    }
    let mut result = gutter.to_owned();
    let mut spans = Vec::new();
    for c in line[18..].chars() {
        let mark = match c {
            ' ' => '·',
            '\t' => '→',
            c if c.is_whitespace() => '◇',
            c => { result.push(c); continue; }
        };
        let start = result.len();
        result.push(mark);
        spans.push(start..result.len());
    }
    (!spans.is_empty()).then_some((result, spans))
}

pub(super) fn comparison_text_with_whitespace(
    id: &'static str, path: &str, text: &str, changed: bool, show_whitespace: bool, cx: &App,
) -> Stateful<Div> {
    let mut body = div().id(id).role(Role::Group).aria_label(text.to_owned())
        .font_family("Consolas").max_h(px(390.)).overflow_y_scroll();
    if !changed || !text.lines().any(|line| line.get(..16).is_some_and(|n| n.bytes().all(|c| c == b' ' || c.is_ascii_digit())) && line.as_bytes().get(17) == Some(&b' ')) {
        return body.child(text.to_owned());
    }
    body = body.child(div().bg(cx.theme().border).child("    Old     New   Source"));
    let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let code = matches!(extension.as_str(), "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "json"
        | "jsonc" | "css" | "scss" | "html" | "htm" | "xml" | "svg" | "py" | "rs" | "go"
        | "java" | "c" | "cpp" | "h" | "sh" | "ps1" | "yml" | "yaml" | "toml");
    for line in text.lines() {
        let heading = line.starts_with("                ⋯");
        let dark = cx.theme().is_dark();
        let markers = if show_whitespace { mark_changed_row(line) } else { None };
        let source = if let Some((marked, spans)) = markers {
            let style = HighlightStyle {
                color: Some(rgb(if dark { 0x9bdcff } else { 0x075781 }).into()),
                background_color: Some(rgb(if dark { 0x193851 } else { 0xd9efff }).into()),
                ..Default::default()
            };
            StyledText::new(marked).with_highlights(spans.into_iter().map(|r| (r, style.clone())))
        } else {
            review_line(line, code && !heading, dark)
        };
        let row = div().w_full().child(source);
        let row = match line.as_bytes().get(16) {
            Some(b'+') => row.bg(rgba(0x22a76528)),
            Some(b'-') => row.bg(rgba(0xe24c5528)),
            _ if heading => row.bg(cx.theme().border),
            _ => row,
        };
        body = body.child(row);
    }
    body
}

#[cfg(test)]
mod whitespace_review_tests {
    use super::mark_changed_row;

    #[test]
    fn keeps_line_numbers_and_distinguishes_literal_symbols_from_markers() {
        let row = "             42 + \t  λ·→◇\u{a0} ";
        let (visible, spans) = mark_changed_row(row).unwrap();
        assert_eq!(visible, "             42 + →··λ·→◇◇·");
        assert_eq!(spans.into_iter().map(|r| &visible[r]).collect::<Vec<_>>(),
            ["→", "·", "·", "◇", "·"]);
    }

    #[test]
    fn keeps_continuations_and_line_endings_without_guessing_pairs() {
        let (visible, _) = mark_changed_row("      7         - ↳ x  ⟨CRLF⟩").unwrap();
        assert_eq!(visible, "      7         - ↳·x··⟨CRLF⟩");
        for line in ["      7       9   same line", "                ⋯ 10 unchanged lines",
            "             42 + code", "             42 + ", "Not a diff"] {
            assert!(mark_changed_row(line).is_none());
        }
    }
}
