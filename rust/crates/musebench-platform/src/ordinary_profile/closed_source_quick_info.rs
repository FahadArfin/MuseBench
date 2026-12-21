// Work only with the authenticated module already in the link index. The
// identifier walker skips comments and handles quoted delimiters and nesting.
fn declaration_info(
    text: &str,
    at: usize,
    symbol: &str,
    cancel: &AtomicBool,
    deadline: Instant,
) -> std::result::Result<(String, Option<String>), &'static str> {
    const UNAVAILABLE: &str = "No supported declaration header could be verified for this name";
    let mut tokens: Vec<Token<'_>> = Vec::new();
    let mut conflict = false;
    let complete = identifiers::walk(text, None, deadline, &mut |a, b, depth, declaration| {
        if depth > 1 {
            return true;
        }
        let word = &text[a..b];
        if a != at
            && depth == 0
            && declaration == Some(true)
            && word == symbol
            && tokens.last().is_some_and(|t| {
                matches!(
                    t.word,
                    "const"
                        | "let"
                        | "var"
                        | "using"
                        | "function"
                        | "class"
                        | "interface"
                        | "type"
                        | "enum"
                        | "namespace"
                        | "module"
                        | "*"
                        | ","
                )
            })
        {
            conflict = true;
            return false;
        }
        tokens.push(Token {
            word,
            at: a,
            depth,
            ident: declaration.is_some(),
        });
        tokens.len() <= 50_000 && !cancel.load(MemoryOrder::Acquire)
    });
    if conflict {
        return Err(
            "This name has multiple declarations or overloads. Open the source to compare them",
        );
    }
    if !complete {
        return Err("The declaration scan did not finish");
    }
    let index = tokens
        .iter()
        .position(|t| t.at == at && t.depth == 0 && t.word == symbol)
        .ok_or(UNAVAILABLE)?;
    let mut first = index.checked_sub(1).ok_or(UNAVAILABLE)?;
    if tokens[first].word == "*" {
        first = first.checked_sub(1).ok_or(UNAVAILABLE)?;
    }
    let kind = tokens[first].word;
    let variable = matches!(kind, "const" | "let" | "var" | "using");
    if !variable
        && !matches!(
            kind,
            "function" | "class" | "interface" | "type" | "enum" | "namespace" | "module"
        )
    {
        return Err(UNAVAILABLE);
    }
    while first > 0
        && tokens[first - 1].depth == 0
        && matches!(
            tokens[first - 1].word,
            "export" | "default" | "declare" | "abstract" | "async"
        )
    {
        first -= 1;
    }
    let start = tokens[first].at;
    let mut end = at + symbol.len();
    let mut previous = symbol;
    let mut angles = 0usize;
    // An arrow assigned to a name can declare typed parameters without
    // annotating the binding itself. Never include its expression or body.
    let mut rhs = &tokens[index + 1..];
    if variable && rhs.first().is_some_and(|t| t.word == "=") {
        rhs = &rhs[1..];
        if rhs.first().is_some_and(|t| t.word == "async") { rhs = &rhs[1..]; }
        if rhs.first().is_some_and(|t| t.word == "(") {
            if let Some(arrow) = rhs.iter().take_while(|t| t.at - start < 4096
                && !(t.depth == 0 && matches!(t.word, ";" | "," | "=" | "{")))
                .find(|t| t.depth == 0 && t.word == "=>")
            {
                let header = text[start..arrow.at + 2].trim();
                if !header.chars().any(|c| c.is_control() && !c.is_whitespace()) {
                    return Ok((header.to_owned(), adjacent_jsdoc(&text[..start])));
                }
            }
        }
    }
    for t in &tokens[index + 1..] {
        if t.depth == 0 {
            if t.word == ";" || angles == 0 && variable && matches!(t.word, "=" | ",") {
                break;
            }
            // An object return type can start with a brace. Stop before a
            // function, class, interface or namespace implementation body.
            if t.word == "{"
                && angles == 0
                && !variable
                && kind != "type"
                && !matches!(previous, ":" | "=>" | "|" | "&")
            {
                break;
            }
            if angles == 0
                && text[end..t.at].contains(['\n', '\r'])
                && !matches!(
                    previous,
                    ":" | "=" | "=>" | "|" | "&" | "extends" | "implements"
                )
                && !matches!(
                    t.word,
                    ":" | "=" | "(" | "<" | "|" | "&" | "extends" | "implements"
                )
            {
                break;
            }
            match t.word {
                "<" => angles += 1,
                ">" => angles = angles.saturating_sub(1),
                _ => {}
            }
        }
        end = t.at + t.word.len();
        if end - start > 4096 {
            return Err("The declaration header is too long. Open the source to read it");
        }
        previous = t.word;
    }
    let header = text[start..end].trim();
    if header.chars().any(|c| c.is_control() && !c.is_whitespace()) {
        return Err(UNAVAILABLE);
    }
    Ok((header.to_owned(), adjacent_jsdoc(&text[..start])))
}

fn adjacent_jsdoc(before: &str) -> Option<String> {
    let prefix = before.trim_end();
    if before[prefix.len()..].matches('\n').count() > 1 {
        return None;
    }
    let body = prefix.strip_suffix("*/")?;
    let begin = body.rfind("/*")?;
    let line = body[..begin].rsplit(['\n', '\r']).next()?;
    if !line.trim().is_empty() {
        return None;
    }
    let body = body[begin..].strip_prefix("/**")?;
    if body.contains("*/") || body.chars().any(|c| c.is_control() && !c.is_whitespace()) {
        return None;
    }
    let mut doc = String::new();
    for line in body.lines() {
        let line = line.trim();
        let line = line.strip_prefix('*').unwrap_or(line).trim_start();
        if !doc.is_empty() {
            doc.push('\n');
        }
        for ch in line.chars() {
            if doc.len() + ch.len_utf8() > 1600 {
                doc.push('…');
                return Some(doc.trim().to_owned());
            }
            doc.push(ch);
        }
        if doc.len() >= 1600 {
            doc.push('…');
            break;
        }
    }
    (!doc.trim().is_empty()).then(|| doc.trim().to_owned())
}

#[cfg(test)]
#[test]
fn adjacent_jsdoc_bounds_multibyte_text() {
    let input = format!("/** {} */\n", "界".repeat(1000));
    let doc = adjacent_jsdoc(&input).unwrap();
    assert!(doc.ends_with('…'));
    assert!(doc.trim_end_matches('…').len() <= 1600);
    assert!(doc.is_char_boundary(doc.len()));
}
