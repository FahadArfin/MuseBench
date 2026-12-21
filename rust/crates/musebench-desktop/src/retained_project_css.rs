//! Discover static dependencies, without interpreting CSS as a path or
//! decoding URLs. The preview resolves each result against the referring file.

const LIMIT: usize = 96;
const FUNCTIONS: &[&str] = &[
    "url", "src", "image", "image-set", "-webkit-image-set", "-webkit-image",
    "-webkit-canvas", "paint", "element", "-moz-element", "expression",
];
const AT_RULES: &[&str] = &["import", "charset", "namespace", "document", "-moz-document"];

fn whitespace(c: char) -> bool {
    matches!(c, ' ' | '\n' | '\r' | '\t' | '\x0c')
}

fn skip(mut rest: &str) -> Result<&str, ()> {
    loop {
        rest = rest.trim_start_matches(whitespace);
        let Some(comment) = rest.strip_prefix("/*") else { return Ok(rest) };
        rest = comment.split_once("*/").ok_or(())?.1;
    }
}

fn word(text: &str) -> (&str, &str) {
    let len = text.bytes().take_while(|b| {
        b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_') || !b.is_ascii()
    }).count();
    text.split_at(len)
}

// Never concatenate separated tokens to create a resource name. Also reject
// ambiguous spellings such as u/**/rl(...), @im port and url (...).
fn check_split(head: &str, mut rest: &str, reserved: &str, function: bool) -> Result<(), ()> {
    if head.len() > reserved.len() || !reserved[..head.len()].eq_ignore_ascii_case(head) {
        return Ok(());
    }
    let mut seen = head.len();
    while seen < reserved.len() {
        let (part, tail) = word(skip(rest)?);
        if part.is_empty() || seen + part.len() > reserved.len()
            || !reserved[seen..seen + part.len()].eq_ignore_ascii_case(part)
        {
            return Ok(());
        }
        seen += part.len();
        rest = tail;
    }
    if !function || skip(rest)?.starts_with('(') { return Err(()); }
    Ok(())
}

fn quoted(text: &str) -> Result<(&str, &str), ()> {
    let quote = text.chars().next().ok_or(())?;
    if !matches!(quote, '"' | '\'') { return Err(()); }
    let (value, rest) = text[1..].split_once(quote).ok_or(())?;
    if value.contains(['\n', '\r', '\x0c']) { return Err(()); }
    Ok((value, rest))
}

fn url(text: &str) -> Result<(&str, &str), ()> {
    // CSS tokenizes unquoted url() content differently from ordinary CSS.
    // In particular, do not strip comments out of unquoted path data.
    let body = text.strip_prefix('(').ok_or(())?.trim_start_matches(whitespace);
    if body.starts_with(['"', '\'']) {
        let (target, tail) = quoted(body)?;
        return Ok((target, skip(tail)?.strip_prefix(')').ok_or(())?));
    }
    let (target, rest) = body.split_once(')').ok_or(())?;
    let target = target.trim_end_matches(whitespace);
    if target.contains(whitespace) || target.contains('(') { return Err(()); }
    Ok((target, rest))
}

fn record(paths: &mut Vec<String>, target: &str, import: bool, site: bool) -> Result<(), ()> {
    if target.is_empty() || target.len() > 1000 { return Err(()); }
    if let Some(id) = target.strip_prefix('#') {
        return if !import && !id.is_empty()
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
        { Ok(()) } else { Err(()) };
    }
    // Query and fragment do not contribute to the resource path. Admit only
    // a bounded literal suffix for Sites; the project parser stays unchanged.
    let (path, suffix) = if site {
        target.find(['?', '#']).map_or((target, ""), |at| target.split_at(at))
    } else { (target, "") };
    if paths.len() >= LIMIT || path.is_empty()
        || path.split('/').any(|part| part.is_empty() || part.trim() != part)
        || !path.chars().all(|c| c.is_alphanumeric() || "._-/ ()~+@".contains(c)
            || site && c == '%')
        || !suffix.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~!$&*+,;=:@/?#%".contains(&b))
    {
        return Err(());
    }
    paths.push(target.to_owned());
    Ok(())
}

/// References are in source order, including duplicates. CSS escapes and
/// alternate encodings are outside this static, UTF-8-only subset.
pub(super) fn dependencies(text: &str) -> Result<Vec<String>, ()> {
    parse_dependencies(text, false)
}

// Saved Sites diagnostics use the existing preview path admission after
// parsing; project preview keeps its stricter dependency policy unchanged.
pub(super) fn site_dependencies(text: &str) -> Result<Vec<String>, ()> {
    parse_dependencies(text, true)
}

fn parse_dependencies(text: &str, site: bool) -> Result<Vec<String>, ()> {
    if text.chars().any(|c| c == '\\' || (c.is_control() && !whitespace(c))) {
        return Err(());
    }
    let mut paths = Vec::new();
    let mut nesting = Vec::new();
    let mut importing = false;
    let mut rest = text.strip_prefix('\u{feff}').unwrap_or(text);
    loop {
        rest = skip(rest)?;
        let Some(&first) = rest.as_bytes().first() else { break };
        if first == b'@' {
            let (name, tail) = word(&rest[1..]);
            if name.is_empty() || importing { return Err(()); }
            rest = tail;
            if name.eq_ignore_ascii_case("import") {
                if !nesting.is_empty() { return Err(()); }
                let body = skip(rest)?;
                let (target, tail) = if body.starts_with(['"', '\'']) {
                    quoted(body)?
                } else {
                    let (function, tail) = word(body);
                    if !function.eq_ignore_ascii_case("url") { return Err(()); }
                    url(tail)?
                };
                record(&mut paths, target, true, site)?;
                rest = tail;
                importing = true;
            } else {
                for reserved in AT_RULES { check_split(name, rest, reserved, false)?; }
            }
            continue;
        }
        let (name, tail) = word(rest);
        if !name.is_empty() {
            rest = tail;
            if name.eq_ignore_ascii_case("url") && rest.starts_with('(') {
                if importing { return Err(()); }
                let (target, tail) = url(rest)?;
                record(&mut paths, target, false, site)?;
                rest = tail;
            } else {
                for reserved in FUNCTIONS { check_split(name, rest, reserved, true)?; }
            }
            continue;
        }
        if matches!(first, b'"' | b'\'') {
            if importing && nesting.is_empty() { return Err(()); }
            rest = quoted(rest)?.1;
            continue;
        }
        rest = &rest[1..];
        match first {
            b'{' if importing => return Err(()),
            b'{' => nesting.push(b'}'),
            b'(' => nesting.push(b')'),
            b'[' => nesting.push(b']'),
            b'}' | b')' | b']' => {
                if nesting.pop() != Some(first) { return Err(()); }
            }
            b';' if nesting.is_empty() => importing = false,
            _ => {}
        }
        if nesting.len() > LIMIT { return Err(()); }
    }
    if importing || !nesting.is_empty() { return Err(()); }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn follows_stylesheets_and_nested_local_resources() {
        let css = r#"
            /* @import 'ignore.css'; */
            @IMPORT/**/'./base.css' layer(base);
            @import URL("../print.css") print;
            @font-face { src: local("Example"), url(../fonts/a.woff2) format("woff2"); }
            @media (width > 40em) {
              .hero { background: linear-gradient(red, blue), URL( 'img/a (2).jpg' ); }
              p::before { content: "url(ignored.png)"; filter: url(#mask); }
            }
        "#;
        assert_eq!(dependencies(css).unwrap(), ["./base.css", "../print.css", "../fonts/a.woff2", "img/a (2).jpg"]);
    }

    #[::core::prelude::v1::test]
    fn site_css_preserves_encoded_paths_and_suffixes_for_preview_resolution() {
        let text="@import 'theme%20base.css?v=1'; a{background:url(../img/Caf%C3%A9.png#part)}";
        assert_eq!(site_dependencies(text).unwrap(), ["theme%20base.css?v=1", "../img/Caf%C3%A9.png#part"]);
        assert!(dependencies(text).is_err());
        assert!(site_dependencies("url(https://example.test/a)").is_err());
        assert!(site_dependencies("url(var(--image))").is_err());
    }

    #[::core::prelude::v1::test]
    fn rejects_indirect_ambiguous_and_unbounded_references() {
        for css in [
            "@charset 'utf-8';", "@im/**/port 'x.css';", "@import url(//host.test/a);",
            "u r l(x.png)", r"u\72l(x.png)", "url(https://host.test/a)", "url/**/(x.png)",
            "@import 'app.css' { }", "@import 'https://host.test/theme.css';",
            "url(data:image/png;base64,x)", "url(/root.png)", "url(x%20y.png)",
            "url(x?y)", "url(x#id)", "url(var(--image))", "url('unterminated)",
            "url(x/**/y)", "image-set('x.png' 1x)", "a { /* open", "a { color: red",
        ] {
            assert!(dependencies(css).is_err(), "{css}");
        }
        assert!(dependencies(&"url(x.png) ".repeat(96)).is_ok());
        assert!(dependencies(&"url(x.png) ".repeat(97)).is_err());
    }
}
