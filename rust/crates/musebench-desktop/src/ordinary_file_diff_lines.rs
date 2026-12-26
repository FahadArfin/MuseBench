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
    let mut next = 0;
    while colorize && ranges.len() < 240 && next < line.len() {
        let Some(s) = line.get(next..) else { break };
        let Some(ch) = s.chars().next() else { break };
        let start = next;
        next += ch.len_utf8();
        let colors = if s.starts_with("//") || s.starts_with("/*") || s.starts_with("<!--")
            || (ch == '#' && (start==0 || line[..start].ends_with(char::is_whitespace))) {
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

// Display code and its line numbers separately so wrapping can never put
// a continuation underneath the gutter. Non-row messages remain literal.
fn split_diff_row(line:&str)->Option<(&str,&str,&str,&str)> {
    let prefix=line.get(..18)?;
    if !prefix.as_bytes()[..16].iter().all(|c|c.is_ascii_digit() || *c==b' ')
        || prefix.as_bytes()[7]!=b' ' || prefix.as_bytes()[15]!=b' '
        || !matches!(prefix.as_bytes()[16],b'+'|b'-'|b' ') || prefix.as_bytes()[17]!=b' ' {
        return None;
    }
    Some((prefix[..7].trim(),prefix[8..15].trim(),&prefix[16..17],&line[18..]))
}

pub(super) fn comparison_text_with_whitespace(
    id: &'static str, path: &str, text: &str, changed: bool, show_whitespace: bool, cx: &App,
) -> Stateful<Div> {
    let mut body = div().id(id).role(Role::Group).aria_label(text.to_owned())
        .font_family("Consolas").max_h(px(390.)).overflow_y_scroll();
    if !changed || !text.lines().any(|line| split_diff_row(line).is_some()) {
        return body.child(div().px_3().py_2().child(text.to_owned()));
    }
    let dark=cx.theme().is_dark();
    let muted=cx.theme().muted_foreground;
    let number=|value:&str|div().w(px(50.)).flex_none().text_right().text_size(px(12.))
        .text_color(muted).child(value.to_owned());
    let band=if dark {rgba(0x8fa6bf12)}else{rgba(0x3752710b)};
    body=body.child(div().w_full().flex().items_center().bg(band).py_1()
        .child(number("Old")).child(number("New"))
        .child(div().pl(px(24.)).text_size(px(12.)).text_color(muted).child("Source")));
    let extension = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let code = matches!(extension.as_str(), "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "json"
        | "jsonc" | "css" | "scss" | "html" | "htm" | "xml" | "svg" | "py" | "rs" | "go"
        | "java" | "c" | "cpp" | "h" | "sh" | "ps1" | "yml" | "yaml" | "toml");
    for line in text.lines() {
        let Some((old,new,sign,code_line))=split_diff_row(line) else {
            body=body.child(div().w_full().px_2().text_color(muted).bg(band).text_size(px(12.))
                .child(line.trim_start().to_owned()));
            continue;
        };
        let markers = if show_whitespace { mark_changed_row(line) } else { None };
        let source = if let Some((marked, spans)) = markers {
            let style = HighlightStyle {
                color: Some(rgb(if dark { 0x9bdcff } else { 0x075781 }).into()),
                background_color: Some(rgb(if dark { 0x193851 } else { 0xd9efff }).into()),
                ..Default::default()
            };
            StyledText::new(marked[18..].to_owned()).with_highlights(spans.into_iter()
                .map(|r| (r.start-18..r.end-18, style.clone())))
        } else {
            review_line(code_line, code, dark)
        };
        let row=div().flex().items_start().w_full().min_w_0().pr_2();
        let (row,color)=match sign {
            "+"=>(row.bg(rgba(0x22a76526)),if dark {0x63ddb2}else{0x006341}),
            "-"=>(row.bg(rgba(0xe24c5526)),if dark {0xff928d}else{0xb4232b}),
            _=>(row,0),
        };
        body=body.child(row.child(number(old)).child(number(new))
            .child(div().flex_none().w(px(24.)).text_center().text_color(rgb(color)).child(sign.to_owned()))
            .child(div().flex_1().min_w_0().child(source)));
    }
    body
}

#[cfg(test)]
mod whitespace_review_tests {
    use super::{mark_changed_row,split_diff_row};
    #[test]
    fn gutters_preserve_code_indentation_unicode_and_literal_markers(){
        assert_eq!(split_diff_row("     27      28   猫"),Some(("27","28"," ","猫")));
        assert_eq!(split_diff_row("             41 +    +b"),Some(("","41","+","   +b")));
        assert!(split_diff_row("                ⋯ 2 unchanged lines").is_none());
        assert!(split_diff_row("invalid row  🟢").is_none());
    }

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
