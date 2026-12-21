// Inventory literal ES module edges only. The caller resolves each spelling
// against its importer and owns the resource allowlist and revision checks.

type Check<T> = Result<T, ()>;

fn newline(c: char) -> bool {
    matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}')
}

fn start(c: char) -> bool {
    matches!(c, '_' | '$') || c.is_alphabetic()
}

fn part(c: char) -> bool {
    start(c) || c.is_numeric() || matches!(c, '\u{200c}' | '\u{200d}' | '\u{0300}'..='\u{036f}')
}

struct Cursor<'a>(&'a str);

impl<'a> Cursor<'a> {
    fn next(&mut self) -> Check<char> {
        let c = self.0.chars().next().ok_or(())?;
        self.0 = &self.0[c.len_utf8()..];
        Ok(c)
    }

    fn eat(&mut self, prefix: &str) -> bool {
        let Some(rest) = self.0.strip_prefix(prefix) else { return false };
        self.0 = rest;
        true
    }

    // A line break inside a block comment also permits semicolon insertion.
    fn trivia(&mut self) -> Check<bool> {
        let before = self.0;
        loop {
            self.0 = self.0.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
            if self.eat("//") {
                self.0 = self.0.trim_start_matches(|c| !newline(c));
            } else if self.eat("/*") {
                self.0 = self.0.split_once("*/").ok_or(())?.1;
            } else {
                return Ok(before[..before.len() - self.0.len()].contains(newline));
            }
        }
    }

    fn word(&mut self) -> Check<&'a str> {
        if !self.0.starts_with(start) { return Err(()); }
        let before = self.0;
        self.0 = before.trim_start_matches(part);
        Ok(&before[..before.len() - self.0.len()])
    }

    fn keyword(&mut self, word: &str) -> bool {
        let Some(rest) = self.0.strip_prefix(word) else { return false };
        if rest.starts_with(part) { return false; }
        self.0 = rest;
        true
    }

    fn number(&mut self, first: char) -> Check<()> {
        if first == '0' && self.0.starts_with(['x', 'X', 'o', 'O', 'b', 'B']) {
            self.0 = self.0.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_');
            return Ok(());
        }
        let digit = |c: char| c.is_ascii_digit() || c == '_';
        self.0 = self.0.trim_start_matches(digit);
        // In "1." the dot belongs to the number. An import on the next
        // line must not be scanned as a property named "import".
        if first != '.' && self.eat(".") {
            self.0 = self.0.trim_start_matches(digit);
        }
        if self.eat("e") || self.eat("E") {
            if !self.eat("+") { self.eat("-"); }
            if !self.0.starts_with(|c: char| c.is_ascii_digit()) { return Err(()); }
            self.0 = self.0.trim_start_matches(digit);
        }
        self.eat("n");
        Ok(())
    }

    fn quoted(&mut self) -> Check<&'a str> {
        let quote = self.next()?;
        if !matches!(quote, '\'' | '"') { return Err(()); }
        let body = self.0;
        loop {
            match self.next()? {
                c if c == quote => return Ok(&body[..body.len() - self.0.len() - 1]),
                '\r' | '\n' => return Err(()),
                '\\' => if self.next()? == '\r' { self.eat("\n"); },
                _ => {}
            }
        }
    }

    // Resume normal tokenization inside each interpolation, including nested
    // templates. Ignoring the entire template could miss an import() there.
    fn template_expression(&mut self) -> Check<bool> {
        loop {
            match self.next()? {
                '\u{60}' => return Ok(false),
                '$' if self.eat("{") => return Ok(true),
                '\\' => { self.next()?; }
                _ => {}
            }
        }
    }

    fn regex(&mut self) -> Check<()> {
        let mut class = false;
        loop {
            match self.next()? {
                c if newline(c) => return Err(()),
                '\\' => if newline(self.next()?) { return Err(()); },
                '[' => class = true,
                ']' => class = false,
                '/' if !class => break,
                _ => {}
            }
        }
        let mut flags = 0u32;
        while self.0.starts_with(part) {
            let bit = 1u32 << "dgimsuvy".find(self.next()?).ok_or(())?;
            if flags & bit != 0 { return Err(()); }
            flags |= bit;
        }
        if flags & 0b0110_0000 == 0b0110_0000 { return Err(()); } // u and v are exclusive.
        Ok(())
    }

    fn named(&mut self, importing: bool) -> Check<()> {
        loop {
            self.trivia()?;
            if self.eat("}") { return Ok(()); }
            let name = self.word()?;
            self.trivia()?;
            if self.keyword("as") {
                self.trivia()?;
                let alias = self.word()?;
                if importing && reserved(alias) { return Err(()); }
                self.trivia()?;
            } else if importing && reserved(name) {
                return Err(());
            }
            if self.eat("}") { return Ok(()); }
            if !self.eat(",") { return Err(()); }
        }
    }

    fn finish(&mut self) -> Check<()> {
        let line = self.trivia()?;
        if self.eat(";") || self.0.is_empty() { return Ok(()); }
        // No import attributes, assertions or computed suffixes.
        if !line || self.keyword("with") || self.keyword("assert")
            || self.0.starts_with(['+', '-', '.', '(', '[', '\u{60}'])
        {
            return Err(());
        }
        Ok(())
    }

    fn dependency(&mut self, paths: &mut Vec<String>) -> Check<()> {
        self.trivia()?;
        let path = self.quoted()?;
        if paths.len() >= 96 || path.len() > 1000 || path.trim() != path
            || !(path.starts_with("./") || path.starts_with("../"))
            || path.contains(['\\', ':', '#', '?', '%']) || path.contains("//")
            || path.chars().any(|c| c.is_control() || newline(c))
            || matches!(path.rsplit('/').next(), Some("" | "." | ".."))
        {
            return Err(());
        }
        self.finish()?;
        paths.push(path.to_owned());
        Ok(())
    }

    fn from(&mut self, paths: &mut Vec<String>) -> Check<()> {
        self.trivia()?;
        if !self.keyword("from") { return Err(()); }
        self.dependency(paths)
    }

    fn import(&mut self, paths: &mut Vec<String>) -> Check<()> {
        if self.0.starts_with(['\'', '"']) { return self.dependency(paths); }
        if self.0.starts_with(start) {
            if reserved(self.word()?) { return Err(()); }
            self.trivia()?;
            if !self.eat(",") { return self.from(paths); }
            self.trivia()?;
        }
        if self.eat("*") {
            self.trivia()?;
            if !self.keyword("as") { return Err(()); }
            self.trivia()?;
            if reserved(self.word()?) { return Err(()); }
        } else if self.eat("{") {
            self.named(true)?;
        } else {
            return Err(());
        }
        self.from(paths)
    }

    // A declaration body (including export default expressions) is scanned
    // normally. Return true only if the entire export clause was consumed.
    fn export(&mut self, paths: &mut Vec<String>) -> Check<bool> {
        self.trivia()?;
        if self.eat("{") {
            self.named(false)?;
            let after = self.0;
            self.trivia()?;
            if self.keyword("from") {
                self.dependency(paths)?;
            } else {
                self.0 = after;
                self.finish()?;
            }
        } else if self.eat("*") {
            self.trivia()?;
            if self.keyword("as") {
                self.trivia()?;
                self.word()?;
            }
            self.from(paths)?;
        } else {
            let head = self.word()?;
            if head == "async" {
                if self.trivia()? || !self.keyword("function") { return Err(()); }
            } else if !matches!(head, "const" | "let" | "var" | "class" | "function" | "default") {
                return Err(());
            }
            return Ok(false);
        }
        Ok(true)
    }
}

fn reserved(name: &str) -> bool {
    matches!(name,
        "await" | "break" | "case" | "catch" | "class" | "const" | "continue" | "debugger"
        | "default" | "delete" | "do" | "else" | "enum" | "export" | "extends" | "false"
        | "finally" | "for" | "function" | "if" | "implements" | "import" | "in" | "instanceof"
        | "interface" | "let" | "new" | "null" | "package" | "private" | "protected" | "public"
        | "return" | "static" | "super" | "switch" | "this" | "throw" | "true" | "try"
        | "typeof" | "var" | "void" | "while" | "with" | "yield" | "arguments" | "eval"
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group { Paren, Control, Bracket, Brace, Interpolation }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Goal { Statement, Expression, Value, Member, Control, Label, Ambiguous, AfterBrace }

pub(super) fn imports(text: &str) -> Result<Vec<String>, ()> {
    use Goal::*;
    if text.contains('\0') { return Err(()); }
    let mut source = Cursor(text);
    let mut groups = Vec::new();
    let mut paths = Vec::new();
    let mut goal = Statement;
    if source.eat("#!") { source.0 = source.0.trim_start_matches(|c| !newline(c)); }
    loop {
        let line = source.trivia()?;
        let Some(c) = source.0.chars().next() else { break };
        if groups.len() > 256 || source.0.starts_with("<!--")
            || ((line || goal == Statement) && source.0.starts_with("-->"))
        {
            return Err(());
        }
        let declaration = groups.is_empty()
            && (matches!(goal, Statement | AfterBrace) || line && matches!(goal, Value | Label | Ambiguous));
        if start(c) {
            let word = source.word()?;
            goal = match word {
                _ if goal == Member => Value,
                "import" => {
                    source.trivia()?;
                    if source.eat(".") {
                        source.trivia()?;
                        if !source.keyword("meta") { return Err(()); }
                        Value
                    } else {
                        if !declaration || source.0.starts_with('(') { return Err(()); }
                        source.import(&mut paths)?;
                        Statement
                    }
                }
                "export" => {
                    if !declaration { return Err(()); }
                    if source.export(&mut paths)? { Statement } else { Expression }
                }
                "if" | "for" | "while" | "switch" | "catch" | "with" => Control,
                "await" if goal == Control => Control,
                "return" | "throw" | "delete" | "typeof" | "void" | "new" | "in" | "instanceof"
                | "case" | "else" | "do" | "extends" => Expression,
                "break" | "continue" => Label,
                // Classic scripts can use await and yield as identifiers.
                "of" | "yield" | "await" | "debugger" => Ambiguous,
                _ if goal == Label && !line => Ambiguous,
                _ => Value,
            };
            continue;
        }
        if matches!(c, '\'' | '"') {
            source.quoted()?;
            goal = Value;
            continue;
        }
        source.next()?;
        goal = match c {
            ';' => Statement,
            '(' => {
                groups.push(if goal == Control { Group::Control } else { Group::Paren });
                Expression
            }
            '[' => { groups.push(Group::Bracket); Expression }
            '{' => { groups.push(Group::Brace); Expression }
            ')' => match groups.pop() {
                Some(Group::Paren) => Value,
                Some(Group::Control) => Expression,
                _ => return Err(()),
            },
            ']' if groups.pop() == Some(Group::Bracket) => Value,
            '}' => match groups.pop() {
                Some(Group::Brace) => AfterBrace,
                Some(Group::Interpolation) => {
                    if source.template_expression()? {
                        groups.push(Group::Interpolation);
                        Expression
                    } else { Value }
                }
                _ => return Err(()),
            },
            '\u{60}' => {
                if source.template_expression()? {
                    groups.push(Group::Interpolation);
                    Expression
                } else { Value }
            }
            // Only skip a regular expression in a known expression-start
            // context. In particular, a closing brace might end an object or
            // a statement block, so guessing here can hide a dependency.
            '/' => match goal {
                Expression | Statement => { source.regex()?; Value }
                Value => Expression,
                _ => return Err(()),
            },
            '0'..='9' => { source.number(c)?; Value }
            '.' if source.0.starts_with(|n: char| n.is_ascii_digit()) => { source.number(c)?; Value }
            '.' if source.eat("..") => Expression,
            '.' | '#' => Member,
            '+' if source.eat("+") => Ambiguous,
            '-' if source.eat("-") => Ambiguous,
            ',' | ':' | '?' | '!' | '~' | '+' | '-' | '*' | '%' | '&' | '|' | '^'
            | '=' | '<' | '>' => Expression,
            // Includes escaped identifiers and unmatched closing delimiters.
            _ => return Err(()),
        };
    }
    if groups.is_empty() { Ok(paths) } else { Err(()) }
}
