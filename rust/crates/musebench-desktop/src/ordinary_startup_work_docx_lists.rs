//! Resolve Word abstract numbering and concrete list instances separately.
//! Work has one-level lists starting at 1. Preserve other visible counters
//! in editable text rather than silently restarting or renumbering them.
use super::{attr, child, compat, on, tag, value, xml, styles::Paragraph, Parts, Node, Notes, Result, BAD, LIMIT};
use std::collections::BTreeMap;

#[derive(Clone, Default)]
struct Level {
    start: Option<u32>,
    format: Option<String>,
    pattern: Option<String>,
    suffix: Option<String>,
    restart: Option<u8>,
    style: Option<String>,
    legal: bool,
    font: Option<String>,
    concealed: bool,
}
fn integer(raw: &str) -> Result<u32> {
    raw.parse::<u32>().map_err(|_| BAD)
}
fn level(n: Node<'_, '_>) -> Result<u8> {
    let i = integer(attr(n, "ilvl").unwrap_or("0"))?;
    if i > 8 { return Err(BAD); }
    Ok(i as u8)
}
impl Level {
    fn read(&mut self, n: Node<'_, '_>) -> Result<()> {
        if let Some(start) = value(n, "start") { self.start = Some(integer(start)?); }
        if let Some(at) = value(n, "lvlRestart") {
            let at = integer(at)?;
            if at > 9 { return Err(BAD); }
            self.restart = Some(at as u8);
        }
        if let Some(legal) = child(n, "isLgl") { self.legal = on(legal); }
        if let Some(props) = child(n, "rPr") {
            if let Some(font) = child(props, "rFonts").and_then(|fonts|
                attr(fonts,"ascii").or_else(|| attr(fonts,"hAnsi"))) {
                if font.len() > 128 { return Err(LIMIT); }
                self.font = Some(font.to_ascii_lowercase());
            }
            if ["vanish", "webHidden", "specVanish"].iter().any(|key| child(props,key).is_some_and(on)) {
                self.concealed = true;
            }
        }
        if let Some(text) = child(n, "lvlText") {
            if attr(text,"val").is_none() && attr(text,"null").is_some_and(|v| matches!(v, "1" | "on" | "true")) {
                self.pattern = Some(String::new());
            }
        }
        for (key, field) in [
            ("numFmt", &mut self.format),
            ("lvlText", &mut self.pattern),
            ("suff", &mut self.suffix),
            ("pStyle", &mut self.style),
        ] {
            if let Some(s) = value(n, key) {
                if s.len() > 256 { return Err(LIMIT); }
                *field = Some(s.into());
            }
        }
        Ok(())
    }
    fn format(&self) -> &str {
        self.format.as_deref().unwrap_or("decimal")
    }
}

type Levels = BTreeMap<u8, Level>;
#[derive(Default)]
pub(super) struct Story(BTreeMap<u32, [Option<u32>; 9]>);
pub(super) struct Item {
    pub id: u32,
    pub ordered: bool,
    pub native: bool,
    pub marker: String,
}

#[derive(Default)]
pub(super) struct Lists {
    instances: BTreeMap<u32, Levels>,
    story: Story,
    styles: BTreeMap<String, Option<(u32, u8)>>,
}

fn formatted(value: u32, kind: &str, notes: &mut Notes) -> String {
    match kind {
        "decimal" => value.to_string(),
        "decimalZero" => format!("{value:02}"),
        "upperRoman" | "lowerRoman" if (1..=3999).contains(&value) => {
            let mut result = String::new();
            let mut left = value;
            for (count, letter) in [
                (1000,"M"), (900,"CM"), (500,"D"), (400,"CD"), (100,"C"),
                (90,"XC"), (50,"L"), (40,"XL"), (10,"X"), (9,"IX"), (5,"V"), (4,"IV"), (1,"I"),
            ] {
                while left >= count { result.push_str(letter); left -= count; }
            }
            if kind == "lowerRoman" { result.make_ascii_lowercase(); }
            result
        }
        "upperLetter" | "lowerLetter" if (1..=676).contains(&value) => {
            let base = if kind == "upperLetter" { b'A' } else { b'a' };
            let letter = char::from(base + ((value - 1) % 26) as u8);
            letter.to_string().repeat(((value - 1) / 26 + 1) as usize)
        }
        _ => {
            notes.insert("Unsupported numbering formats use decimal labels.");
            value.to_string()
        }
    }
}

impl Lists {
    pub(super) fn take_story(&mut self) -> Story {
        std::mem::take(&mut self.story)
    }

    pub(super) fn restore_story(&mut self, previous: Story) {
        self.story = previous;
    }

    pub(super) fn reset(&mut self) {
        self.story.0.clear();
    }

    pub(super) fn read(parts: &Parts, styles: &super::Styles, notes: &mut Notes) -> Result<Self> {
        let mut lists = Self::default();
        if !parts.contains_key("word/numbering.xml") { return Ok(lists); }
        let doc = xml(parts, "word/numbering.xml")?;
        let root = doc.root_element();
        if tag(root) != "numbering" { return Err(BAD); }
        compat::check(root, notes)?;
        let mut definitions = BTreeMap::new();
        let mut links = BTreeMap::new();
        for n in compat::children(root).filter(|n| tag(*n) == "abstractNum") {
            let id = integer(attr(n, "abstractNumId").ok_or(BAD)?)?;
            if let Some(name) = value(n, "numStyleLink") {
                if name.len() > 512 { return Err(LIMIT); }
                if let Some(target) = styles.numbering_id(name) {
                    links.insert(id, target);
                } else {
                    notes.insert("A missing numbering style could not supply its list labels.");
                }
            }
            let mut levels = BTreeMap::new();
            for def in compat::children(n).filter(|n| tag(*n) == "lvl") {
                let mut entry = Level::default();
                entry.read(def)?;
                if levels.insert(level(def)?, entry).is_some() { return Err(BAD); }
            }
            if definitions.insert(id, levels).is_some() || definitions.len() > 5000 { return Err(BAD); }
        }
        let mut instances = BTreeMap::new();
        for n in compat::children(root).filter(|n| tag(*n) == "num") {
            let id = integer(attr(n, "numId").ok_or(BAD)?)?;
            let abstract_id = integer(value(n, "abstractNumId").ok_or(BAD)?)?;
            if instances.insert(id, (abstract_id,n)).is_some() || instances.len() > 5000 {
                return Err(BAD);
            }
        }
        // A numStyleLink can point forward to a numbering style whose numId
        // supplies another instance's levels. Resolve definitions once, then
        // apply each instance's overrides from the innermost to the outermost.
        // Counters remain keyed by the original numId, never by this alias.
        for &requested in instances.keys() {
            if lists.instances.contains_key(&requested) { continue; }
            let mut chain = Vec::new();
            let mut cursor = requested;
            let mut levels = loop {
                if let Some(cached) = lists.instances.get(&cursor) {
                    break cached.clone();
                }
                if chain.len() >= 32 || chain.contains(&cursor) {
                    return Err(BAD);
                }
                let Some(&(abstract_id,_)) = instances.get(&cursor) else {
                    notes.insert("A missing numbering instance could not supply its list labels.");
                    break Levels::new();
                };
                chain.push(cursor);
                let Some(&linked) = links.get(&abstract_id) else { break Levels::new(); };
                cursor = linked;
            };
            for id in chain.into_iter().rev() {
                let (abstract_id,n) = instances[&id];
                if let Some(local) = definitions.get(&abstract_id) {
                    levels.extend(local.clone());
                }
                let mut seen = [false; 9];
                for entry in compat::children(n).filter(|n| tag(*n) == "lvlOverride") {
                    let index = level(entry)?;
                    if std::mem::replace(&mut seen[index as usize], true) { return Err(BAD); }
                    let rule = levels.entry(index).or_default();
                    if let Some(lvl) = child(entry, "lvl") { rule.read(lvl)?; }
                    if let Some(start) = value(entry, "startOverride") { rule.start = Some(integer(start)?); }
                }
                lists.instances.insert(id,levels.clone());
            }
        }
        for (&id, levels) in &lists.instances {
            for (&index, rule) in levels {
                if let Some(style) = &rule.style {
                    // Several numbering instances can share a paragraph style.
                    // Without a concrete numId, only a unique mapping is safe.
                    lists.styles.entry(style.clone()).and_modify(|v| *v = None).or_insert(Some((id, index)));
                }
            }
        }
        Ok(lists)
    }

    pub(super) fn next(
        &mut self,
        properties: Paragraph,
        style: Option<&str>,
        previous: Option<u32>,
        notes: &mut Notes,
    ) -> Result<Option<Item>> {
        let mapped = style.and_then(|s| self.styles.get(s)).copied().flatten();
        let Some(id) = properties.num.or_else(|| mapped.map(|m| m.0)).filter(|n| *n != 0) else {
            return Ok(None);
        };
        let Some(levels) = self.instances.get(&id) else {
            notes.insert("A list without a numbering definition uses bullets.");
            let depth = properties.level.unwrap_or(0);
            let marker = format!("{}\u{2022}\t","    ".repeat(depth as usize));
            return Ok(Some(Item { id, ordered:false, native:depth==0, marker }));
        };
        let depth = properties.level.or_else(|| {
            let style = style?;
            levels.iter().find(|(_, rule)| rule.style.as_deref() == Some(style)).map(|(&i, _)| i)
        }).unwrap_or(0);
        let index = depth as usize;
        let Some(rule) = levels.get(&depth) else {
            notes.insert("A list without a numbering definition uses bullets.");
            let marker = format!("{}\u{2022}\t","    ".repeat(index));
            return Ok(Some(Item { id, ordered:false, native:depth == 0, marker }));
        };
        let values = self.story.0.entry(id).or_default();
        let num = match values[index] {
            None => rule.start.unwrap_or(1),
            Some(last) => last.checked_add(1).ok_or(LIMIT)?,
        };
        values[index] = Some(num);
        // lvlRestart is one-based. Zero disables automatic restarts.
        for (&sub, level) in levels {
            if sub > depth {
                let at = level.restart.filter(|v| *v <= sub).unwrap_or(sub);
                if at > 0 && depth < at { values[sub as usize] = None; }
            }
        }
        let mut marker = "    ".repeat(index);
        let ordered = rule.format() != "bullet";
        if rule.concealed || rule.pattern.as_deref() == Some("") {
            return Ok(Some(Item { id, ordered, native:false, marker }));
        }
        let native = depth == 0 && matches!(rule.suffix.as_deref(), None | Some("tab")) && match rule.format() {
            "bullet" => matches!(rule.pattern.as_deref(), None | Some("•" | "\u{f0b7}")),
            "decimal" => (num == 1 || previous == Some(id))
                && matches!(rule.pattern.as_deref(), None | Some("%1.")),
            _ => false,
        };
        match rule.format() {
            "none" => {}
            "bullet" => {
                let symbol = match rule.pattern.as_deref() {
                    None | Some("" | "\u{f0b7}") => "•",
                    Some("o" | "\u{f06f}") if rule.font.as_deref() == Some("courier new") => "\u{25cb}",
                    Some("\u{f0a7}") if rule.font.as_deref() == Some("wingdings") => "\u{25aa}",
                    Some("\u{f0fc}") if rule.font.as_deref() == Some("wingdings") => "\u{2713}",
                    Some("\u{f0d8}") if rule.font.as_deref() == Some("wingdings") => "\u{27a2}",
                    Some(v) if v.chars().any(|c| ('\u{e000}'..='\u{f8ff}').contains(&c)) => "•",
                    Some(v) => v,
                };
                marker.push_str(symbol);
            }
            _ => {
                let default = format!("%{}.", depth + 1);
                let mut pattern = rule.pattern.as_deref().unwrap_or(&default).chars().peekable();
                while let Some(c) = pattern.next() {
                    if c == '%' {
                        if let Some(next @ '1'..='9') = pattern.peek().copied() {
                            pattern.next();
                            let position = next as u8 - b'1';
                            if position <= depth {
                                let target = levels.get(&position);
                                if target.is_some_and(|r| r.concealed || r.format() == "none") { continue; }
                                let count = values[position as usize]
                                    .or_else(|| target.and_then(|r| r.start)).unwrap_or(1);
                                let style = if rule.legal { "decimal" } else {
                                    target.map(Level::format).unwrap_or("decimal")
                                };
                                marker.push_str(&formatted(count, style, notes));
                                if marker.len() > 1024 { return Err(LIMIT); }
                            }
                            continue;
                        }
                    }
                    marker.push(c);
                }
            }
        }
        if rule.format() != "none" {
            marker.push_str(match rule.suffix.as_deref() {
                Some("nothing") => "",
                Some("space") => " ",
                _ => "\t",
            });
        }
        Ok(Some(Item { id, ordered, native, marker }))
    }
}
