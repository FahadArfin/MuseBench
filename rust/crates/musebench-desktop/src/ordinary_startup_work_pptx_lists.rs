//! Work stores a single editable string for a text box. Keep list markers as
//! text, independently for each DrawingML paragraph level. Never load bullet
//! artwork or fonts from the source package.
use super::*;

#[derive(Clone, Copy)]
enum Marker {
    None,
    Bullet(char),
    Number { scheme: Scheme, start: Option<u32>, editable: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Digits {
    Arabic,
    Upper,
    Lower,
    RomanUpper,
    RomanLower,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scheme {
    digits: Digits,
    before: &'static str,
    after: &'static str,
}

impl Scheme {
    fn parse(raw: &str) -> Self {
        let (digits, suffix) = [
            ("alphaLc", Digits::Lower),
            ("alphaUc", Digits::Upper),
            ("romanLc", Digits::RomanLower),
            ("romanUc", Digits::RomanUpper),
            ("arabic", Digits::Arabic),
        ]
        .into_iter()
        .find_map(|(prefix, kind)| raw.strip_prefix(prefix).map(|s| (kind, s)))
        .unwrap_or((Digits::Arabic, "Period"));
        let (before, after) = match suffix {
            "ParenBoth" => ("(", ")"),
            "ParenR" => ("", ")"),
            "Plain" => ("", ""),
            _ => ("", "."),
        };
        Self {
            digits,
            before,
            after,
        }
    }

    fn label(self, mut value: u32) -> String {
        let mut word = String::new();
        match self.digits {
            Digits::Upper | Digits::Lower => {
                while value != 0 {
                    value -= 1;
                    word.insert(0, (b'A' + (value % 26) as u8) as char);
                    value /= 26;
                }
            }
            Digits::RomanUpper | Digits::RomanLower if value <= 3999 => {
                for (n, s) in [
                    (1000, "M"),
                    (900, "CM"),
                    (500, "D"),
                    (400, "CD"),
                    (100, "C"),
                    (90, "XC"),
                    (50, "L"),
                    (40, "XL"),
                    (10, "X"),
                    (9, "IX"),
                    (5, "V"),
                    (4, "IV"),
                    (1, "I"),
                ] {
                    while value >= n {
                        value -= n;
                        word.push_str(s);
                    }
                }
            }
            _ => word = value.to_string(),
        }
        if matches!(self.digits, Digits::Lower | Digits::RomanLower) {
            word.make_ascii_lowercase();
        }
        format!("{}{}{}", self.before, word, self.after)
    }
}

fn marker(properties: Node<'_, '_>) -> Option<Marker> {
    for node in super::compat::elements(properties) {
        if is(node, A, "buNone") {
            return Some(Marker::None);
        }
        if is(node, A, "buChar") || is(node, A, "buBlip") {
            let glyph = node.attribute("char").and_then(|s| s.chars().next())
                .filter(|c| !c.is_control() && !c.is_whitespace()
                    && !matches!(*c, '\u{e000}'..='\u{f8ff}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
                .unwrap_or('•');
            return Some(Marker::Bullet(glyph));
        }
        if is(node, A, "buAutoNum") {
            let scheme = Scheme::parse(node.attribute("type").unwrap_or(""));
            let start = node
                .attribute("startAt")
                .and_then(|n| n.parse::<u32>().ok())
                .filter(|n| (1..=32767).contains(n));
            let editable = matches!(node.attribute("type"), Some("arabicPeriod" | "arabicParenR" | "arabicParenBoth"
                | "alphaLcPeriod" | "alphaUcPeriod" | "romanLcPeriod" | "romanUcPeriod"));
            return Some(Marker::Number { scheme, start, editable });
        }
    }
    None
}

#[derive(Clone, Copy, Default)]
pub(super) struct Defaults([Option<Marker>; 9]);

impl Defaults {
    pub(super) fn overlay(&mut self, styles: Node<'_, '_>) {
        let default = child(styles, A, "defPPr").and_then(marker);
        for (level, entry) in self.0.iter_mut().enumerate() {
            let name = format!("lvl{}pPr", level + 1);
            if let Some(value) = child(styles, A, &name).and_then(marker).or(default) {
                *entry = Some(value);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Lists {
    defaults: Defaults,
    counters: [Option<(Scheme, u32)>; 9],
}

impl Lists {
    pub(super) fn new(body: Node<'_, '_>, mut defaults: Defaults) -> Self {
        if let Some(local) = child(body, A, "lstStyle") {
            defaults.overlay(local);
        }
        Self {
            defaults,
            ..Default::default()
        }
    }

    /// Each level has a stable format and restarts when its parent changes.
    /// Irregular restarts, missing parents and unsupported markers remain labeled text.
    pub(super) fn editable_numbering(body: Node<'_, '_>, defaults: Defaults) -> Option<Value> {
        let list = Self::new(body, defaults);
        let mut styles = Vec::<(&str, u32)>::new();
        let mut counters = [0u32; 9];
        let mut depth = 0usize;
        let mut count = 0u32;
        for p in super::compat::elements(body).filter(|n| is(*n, A, "p")) {
            let props = child(p, A, "pPr");
            let level = props.and_then(|n| n.attribute("lvl")).unwrap_or("0").parse::<usize>().ok()?;
            if level > depth || level >= counters.len()
                || super::compat::descendants(p).any(|n| is(n, A, "br") || (is(n, A, "t") && n.text().is_some_and(|t| t.contains(['\n', '\r', '\t']))))
            {
                return None;
            }
            if props.and_then(|n| child(n, A, "buAutoNum"))
                .and_then(|n| n.attribute("startAt"))
                .is_some_and(|v| !v.parse::<u32>().is_ok_and(|n| (1..=32767).contains(&n)))
            {
                return None;
            }
            let direct = props.and_then(marker);
            let Marker::Number { scheme, start, editable: true } = direct.or(list.defaults.0[level])? else { return None };
            let kind = match (scheme.digits, scheme.before, scheme.after) {
                (Digits::Lower, "", ".") => "alphaLcPeriod",
                (Digits::Upper, "", ".") => "alphaUcPeriod",
                (Digits::RomanLower, "", ".") => "romanLcPeriod",
                (Digits::RomanUpper, "", ".") => "romanUcPeriod",
                (Digits::Arabic, "", ".") => "decimal",
                (Digits::Arabic, "", ")") => "decimalParen",
                (Digits::Arabic, "(", ")") => "decimalBoth",
                _ => return None,
            };
            depth = level + 1;
            counters[depth..].fill(0);
            if level == styles.len() {
                styles.push((kind, start.unwrap_or(1)));
            }
            let (format, first) = styles[level];
            let expected = first.checked_add(counters[level])?;
            if format != kind || (direct.is_some() && start.is_some_and(|n| n != expected))
                || (counters[level] == 0 && start.unwrap_or(1) != first)
            {
                return None;
            }
            counters[level] += 1;
            count = count.checked_add(1)?;
            if count > 100_000 { return None; }
        }
        let mut values = styles.into_iter().map(|(format, start)| json!({"format":format,"start":start}));
        let mut root = values.next()?;
        if values.len() > 0 { root["levels"] = Value::Array(values.collect()); }
        Some(root)
    }

    pub(super) fn prefix(&mut self, paragraph: Node<'_, '_>) -> Option<String> {
        let properties = child(paragraph, A, "pPr");
        let level = properties
            .and_then(|n| n.attribute("lvl"))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|n| *n < self.defaults.0.len())
            .unwrap_or(0);
        let specified = properties.and_then(marker);
        self.counters[(level + 1)..].fill(None);
        let current = &mut self.counters[level];
        let label = match specified.or(self.defaults.0[level]).unwrap_or(Marker::None) {
            Marker::None => {
                *current = None;
                return None;
            }
            Marker::Bullet(symbol) => {
                *current = None;
                symbol.to_string()
            }
            Marker::Number { scheme, start, .. } => {
                let next = (*current).filter(|(s, _)| *s == scheme).map(|(_, n)| n + 1);
                // A start value inherited from lstStyle initializes the stream.
                // An explicit start on a paragraph restarts it at that item.
                let number = if specified.is_some() {
                    start.or(next)
                } else {
                    next.or(start)
                }
                .unwrap_or(1);
                *current = Some((scheme, number));
                scheme.label(number)
            }
        };
        Some(format!("{}{label} ", "  ".repeat(level)))
    }
}
