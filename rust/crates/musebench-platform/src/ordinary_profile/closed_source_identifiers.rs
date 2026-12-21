// Lexical JS/TS matches in the original UTF-8 buffer. A declaration flag
// describes the surrounding syntax. It does not resolve symbols or scopes.
use std::time::Instant;

fn start(c: char) -> bool {
    matches!(c, '_' | '$') || c.is_alphabetic()
}

fn part(c: char) -> bool {
    start(c) || c.is_numeric() || matches!(c,
        '\u{0300}'..='\u{036f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}'
        | '\u{200c}' | '\u{200d}' | '\u{203f}' | '\u{2040}' | '\u{20d0}'..='\u{20ff}'
        | '\u{fe20}'..='\u{fe2f}'
    )
}

fn newline(c: char) -> bool {
    matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}')
}

struct Cursor<'a> {
    rest: &'a str,
    deadline: Instant,
    budget: usize,
}

impl Cursor<'_> {
    // Check inside even a single very long comment, literal or identifier.
    fn next(&mut self) -> Option<char> {
        if self.budget == 0 {
            if Instant::now() >= self.deadline { return None; }
            self.budget = 1024;
        }
        self.budget -= 1;
        let c = self.rest.chars().next()?;
        self.rest = &self.rest[c.len_utf8()..];
        Some(c)
    }

    fn eat(&mut self, prefix: &str) -> bool {
        let Some(rest) = self.rest.strip_prefix(prefix) else { return false };
        self.rest = rest;
        true
    }

    fn line(&mut self) {
        while let Some(c) = self.next() {
            if newline(c) { break; }
        }
    }

    fn quoted(&mut self, quote: char, jsx: bool) {
        while let Some(c) = self.next() {
            if c == quote || (!jsx && newline(c)) { break; }
            if !jsx && c == '\\' && self.next() == Some('\r') { self.eat("\n"); }
        }
    }

    fn regex(&mut self) {
        let mut class = false;
        while let Some(c) = self.next() {
            if newline(c) { break; }
            match c {
                '\\' => if self.next().is_none_or(newline) { break; },
                '[' => class = true,
                ']' => class = false,
                '/' if !class => {
                    while self.rest.starts_with(part) && self.next().is_some() {}
                    break;
                }
                _ => {}
            }
        }
    }

    fn word(&mut self, jsx: bool) {
        // Consume escaped identifier segments with the enclosing word. A
        // literal source query should not match either side of an escape.
        loop {
            if self.rest.starts_with(part) || (jsx && self.rest.starts_with(['-', ':'])) {
                if self.next().is_none() { break; }
            } else if self.rest.starts_with("\\u") {
                if self.next().is_none() { break; }
                self.eat("u");
                if self.eat("{") {
                    while self.rest.starts_with(|c: char| c.is_ascii_hexdigit())
                        && self.next().is_some() {}
                    self.eat("}");
                }
            } else {
                break;
            }
        }
    }
}

// Keep speculative lookahead bounded even for malformed and minified files.
fn nearby(s: &str) -> &str {
    let mut end = s.len().min(192);
    while !s.is_char_boundary(end) { end -= 1; }
    s[..end].trim_start()
}

fn signature(s: &str) -> bool {
    let Some(args) = nearby(s).strip_prefix('(') else { return false };
    let Some((_, tail)) = args.split_once(')') else { return false };
    let tail = tail.trim_start();
    tail.starts_with("=>") || tail.starts_with(['{', ':'])
}

fn jsx_start(s: &str) -> bool {
    if s.starts_with('>') { return true; } // Fragment
    if !s.starts_with(start) { return false; }
    let rest = nearby(s).trim_start_matches(|c| part(c) || matches!(c, '.' | '-' | ':'));
    if let Some(body) = rest.strip_prefix('>') {
        // Prefer TS generic arrows and common type assertions over treating
        // the rest of the source file as JSX child text.
        if s.len() <= 192 && !body.contains("</") { return false; }
        if body.trim_start().starts_with('(') && (signature(body) || !body.contains("</")) {
            return false;
        }
        return !body.starts_with(start) || body.contains(['<', '{']) || !body.contains(';');
    }
    if rest.starts_with("/>") { return true; }
    if !rest.starts_with(char::is_whitespace) { return false; }
    let attrs = rest.trim_start();
    !attrs.starts_with("extends ") && !attrs.starts_with([',', '=', '|', '&'])
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode { Code, Template, Tag, ClosingTag, Children }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group { Normal, Block, Control, Parameters, Pattern, Imports, Members, Embedded(Mode) }

struct Context<'a> {
    group: Group,
    last: &'a str,
    expression: bool,
    variables: bool,
    members: bool,
}

impl<'a> Context<'a> {
    fn new(group: Group) -> Self {
        Self { group, last: "", expression: true, variables: false, members: false }
    }

    fn token(&mut self, token: &'a str, expression: bool) {
        self.last = token;
        self.expression = expression;
    }

    fn binding(&self) -> bool {
        let list = matches!(self.group, Group::Parameters | Group::Pattern);
        matches!(self.last, "const" | "var" | "let" | "using")
            || (self.last == "," && (list || self.variables))
            || (list && matches!(self.last, "" | "..."))
            || (self.group == Group::Pattern && self.last == ":")
    }

    fn declaration(&self, suffix: &str) -> bool {
        let tail = nearby(suffix);
        if self.last == "." { return false; }
        if self.group == Group::Imports {
            return self.last == "as" || (matches!(self.last, "" | "," | "type")
                && !tail.starts_with("as "));
        }
        if self.binding() {
            return self.group != Group::Pattern || !tail.starts_with(':');
        }
        let member = matches!(self.last, "" | "," | ";" | "}" | "*" | "get" | "set" | "async"
            | "static" | "public" | "private" | "protected" | "override" | "readonly" | "abstract");
        matches!(self.last, "function" | "function*" | "class" | "enum" | "interface"
            | "type" | "namespace" | "module" | "import" | "import-as")
            || tail.starts_with("=>")
            || (member && (signature(tail) || (self.group == Group::Members
                && tail.starts_with([':', '?', '=', ';', '!', '(', ',', '}']))))
    }

    fn word(&mut self, word: &'a str) {
        if self.last == "." { self.token("@property", false); return; }
        if matches!(self.last, "function" | "function*") { self.token("@function", false); return; }
        if self.last == "import" && word == "type" { self.token("import", false); return; }
        if self.last == "import*" && word == "as" { self.token("import-as", false); return; }
        if matches!(word, "class" | "interface" | "enum") { self.members = true; }
        if matches!(word, "const" | "var" | "let" | "using") { self.variables = true; }
        self.token(word, matches!(word, "return" | "throw" | "case" | "delete" | "typeof" | "void"
            | "new" | "in" | "of" | "instanceof" | "yield" | "await" | "default" | "else" | "do"));
    }

    fn open(&self, c: char, suffix: &str) -> Group {
        match c {
            '(' if matches!(self.last, "if" | "while" | "for" | "with" | "switch") => Group::Control,
            '(' if matches!(self.last, "function" | "function*" | "@function" | "catch")
                || signature(suffix) => Group::Parameters,
            '{' if self.last == "import" => Group::Imports,
            '{' if self.members => Group::Members,
            '[' | '{' if self.binding() => Group::Pattern,
            '{' if matches!(self.last, "" | ")" | "}" | ";" | "@control" | "else"
                | "do" | "try" | "finally") => Group::Block,
            _ => Group::Normal,
        }
    }
}

/// Visit exact identifier spellings in increasing byte order. Iterative
/// nesting keeps deeply nested templates, JSX and delimiters off the call stack.
pub(super) fn visit(
    text: &str,
    query: &str,
    deadline: Instant,
    hit: &mut dyn FnMut(usize, usize, bool) -> bool,
) -> bool {
    walk(text, Some(query), deadline, &mut |a, b, _, declaration| {
        hit(a, b, declaration.unwrap_or(false))
    })
}

// With no query, also expose punctuation and quoted module specifiers at
// module level. Nested code can supply references but cannot invent imports.
pub(super) fn walk(
    text: &str,
    query: Option<&str>,
    deadline: Instant,
    emit: &mut dyn FnMut(usize, usize, usize, Option<bool>) -> bool,
) -> bool {
    let mut cursor = Cursor { rest: text, deadline, budget: 0 };
    let mut mode = Mode::Code;
    let mut elements = Vec::new();
    let mut stack = Vec::new();
    let mut context = Context::new(Group::Normal);
    while let Some(c) = cursor.next() {
        let begin = text.len() - cursor.rest.len() - c.len_utf8();
        match mode {
            Mode::Template => {
                if c == '\\' { let _ = cursor.next(); }
                else if c == '`' { mode = Mode::Code; }
                else if c == '$' && cursor.eat("{") {
                    stack.push(context);
                    context = Context::new(Group::Embedded(mode));
                    mode = Mode::Code;
                }
                continue;
            }
            Mode::Children | Mode::Tag | Mode::ClosingTag => {
                if c == '{' {
                    stack.push(context);
                    context = Context::new(Group::Embedded(mode));
                    mode = Mode::Code;
                } else if c == '<' {
                    if cursor.eat("/") {
                        mode = Mode::ClosingTag;
                    } else {
                        elements.push(mode);
                        mode = Mode::Tag;
                    }
                } else if mode == Mode::Children {
                    // JSX prose is not a sequence of JavaScript tokens.
                } else if (c == '>' && mode == Mode::ClosingTag) || (c == '/' && cursor.eat(">")) {
                    mode = elements.pop().unwrap_or(Mode::Code);
                } else if c == '>' {
                    mode = Mode::Children;
                } else if matches!(c, '\'' | '"') {
                    cursor.quoted(c, true);
                } else if start(c) {
                    cursor.word(true);
                    let end = text.len() - cursor.rest.len();
                    if query.is_none_or(|q| &text[begin..end] == q)
                        && (query.is_some() && Instant::now() >= deadline
                            || !emit(begin, end, usize::MAX, Some(false)))
                    {
                        return false;
                    }
                }
                continue;
            }
            Mode::Code => {}
        }

        let depth = stack.len();
        match c {
            c if c.is_whitespace() || c == '\u{feff}' => continue,
            '#' if begin == 0 && cursor.eat("!") => { cursor.line(); continue; }
            '/' if cursor.eat("/") => { cursor.line(); continue; }
            '/' if cursor.eat("*") => {
                while let Some(ch) = cursor.next() {
                    if ch == '*' && cursor.eat("/") { break; }
                }
                continue;
            }
            '/' if context.expression => {
                cursor.regex();
                context.token("@literal", false);
            }
            '"' | '\'' => {
                cursor.quoted(c, false);
                context.token("@literal", false);
            }
            '`' => {
                context.token("@literal", false);
                mode = Mode::Template;
            }
            '<' if context.expression && jsx_start(cursor.rest) => {
                context.token("@literal", false);
                elements.push(mode);
                mode = Mode::Tag;
            }
            '(' | '[' | '{' => {
                let group = context.open(c, &text[begin..]);
                if group == Group::Members { context.members = false; }
                stack.push(context);
                context = Context::new(group);
            }
            ')' | ']' | '}' => {
                let closed = context.group;
                if let Some(parent) = stack.pop() { context = parent; }
                match closed {
                    Group::Embedded(resume) => mode = resume,
                    Group::Control => context.token("@control", true),
                    _ => context.token(&text[begin..begin + 1], closed == Group::Block),
                }
            }
            c if start(c) || (c == '\\' && cursor.rest.starts_with('u')) => {
                if c == '\\' { cursor.rest = &text[begin..]; }
                cursor.word(false);
                let end = text.len() - cursor.rest.len();
                let word = &text[begin..end];
                if query.is_none_or(|q| word == q) && (query.is_some() && Instant::now() >= deadline
                    || !emit(begin, end, depth, Some(context.declaration(cursor.rest))))
                {
                    return false;
                }
                context.word(word);
                continue;
            }
            '0'..='9' => {
                // Keep hexadecimal digits, exponent markers and BigInt
                // suffixes from being interpreted as separate identifiers.
                cursor.word(false);
                context.token("@literal", false);
            }
            '.' if cursor.eat("..") => context.token("...", true),
            '.' => context.token(".", false),
            '+' | '-' if cursor.eat(&text[begin..begin + 1]) => {
                context.token("@update", context.expression);
            }
            '*' if context.last == "function" => context.token("function*", true),
            '*' if context.last == "import" => context.token("import*", true),
            '=' if cursor.eat(">") => context.token("=>", true),
            ';' => {
                context.variables = false;
                context.members = false;
                context.token(";", true);
            }
            _ => context.token(&text[begin..begin + c.len_utf8()], true),
        }
        if query.is_none() && depth <= 1 && !emit(begin, text.len() - cursor.rest.len(), depth, None) {
            return false;
        }
    }
    Instant::now() < deadline
}
