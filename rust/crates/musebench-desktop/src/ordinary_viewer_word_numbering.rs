//! Word list labels follow document numbering relationships and the original viewer's counters.
use super::*;

#[derive(Default)]
pub(super) struct Lists {
    levels: BTreeMap<(u32, u8), Level>,
    instances: BTreeMap<u32, u32>,
    counters: BTreeMap<(u32, u8), u32>,
}
struct Level {
    start: u32,
    format: String,
    pattern: String,
    suffix: String,
    paragraph: Format,
    run: Format,
    picture: bool,
}
fn val<'a, 'i>(node: Node<'a, 'i>, key: &str) -> Option<&'a str> {
    child(node, key).and_then(|v| attr(v, "val"))
}
impl Lists {
    pub(super) fn open(parts: &Parts, path: Option<&str>, budget: &Deadline) -> Result<Self> {
        let mut result = Self::default();
        let Some(path) = path else { return Ok(result) };
        let xml = child_xml(parts, path)?;
        if !is(xml.root_element(), W, "numbering") {
            return Err(super::super::BAD);
        }
        for node in xml.root_element().children().filter(|n| n.is_element()) {
            budget.check()?;
            if is(node, W, "num") {
                if let Some((id, abstract_id)) = attr(node, "numId")
                    .and_then(|v| v.parse().ok())
                    .zip(val(node, "abstractNumId").and_then(|v| v.parse().ok()))
                {
                    result.instances.insert(id, abstract_id);
                }
            } else if is(node, W, "abstractNum") {
                let Some(id) = attr(node, "abstractNumId").and_then(|v| v.parse::<u32>().ok())
                else {
                    continue;
                };
                for level in node.children().filter(|n| is(*n, W, "lvl")) {
                    let Some(depth) = attr(level, "ilvl")
                        .and_then(|s| s.parse::<u8>().ok())
                        .filter(|n| *n < 9)
                    else {
                        continue;
                    };
                    let pattern = val(level, "lvlText").unwrap_or("");
                    if pattern.len() > 256 {
                        return Err(LAYOUT_LIMIT);
                    }
                    result.levels.insert(
                        (id, depth),
                        Level {
                            start: val(level, "start")
                                .and_then(|v| v.parse::<u32>().ok())
                                .unwrap_or(1),
                            format: val(level, "numFmt").unwrap_or("decimal").to_owned(),
                            pattern: pattern.to_owned(),
                            suffix: val(level, "suff").unwrap_or("tab").to_owned(),
                            paragraph: Format::para(child(level, "pPr")),
                            run: Format::run(child(level, "rPr")),
                            picture: child(level, "lvlPicBulletId").is_some(),
                        },
                    );
                }
            }
            if result.levels.len() > 4096 || result.instances.len() > 4096 {
                return Err(LAYOUT_LIMIT);
            }
        }
        Ok(result)
    }
    pub(super) fn marker(
        &mut self,
        paragraph: &mut Format,
        base: &Format,
    ) -> Option<(String, Format)> {
        let id = paragraph.list_id?;
        let depth = paragraph.list_level.unwrap_or(0);
        let abstract_id = *self.instances.get(&id)?;
        let level = self.levels.get(&(abstract_id, depth))?;
        if level.picture {
            return None;
        }
        // Restart every subordinate level, including levels skipped by the
        // next paragraph. Preserve counters belonging to other lists.
        self.counters.retain(|&(list, level), _| list != id || level <= depth);
        let counter = self.counters.entry((id, depth)).or_insert(level.start);
        let value = *counter;
        *counter = value.checked_add(1)?;
        let mut out = String::new();
        let mut chars = level.pattern.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '%' && chars.peek().is_some_and(|c| ('1'..='9').contains(c)) {
                let index = chars.next()?.to_digit(10)? as u8 - 1;
                let referred = if index == depth {
                    value
                } else {
                    self.counters
                        .get(&(id, index))
                        .map(|v| v.saturating_sub(1))
                        .unwrap_or_else(|| {
                            self.levels
                                .get(&(abstract_id, index))
                                .map_or(0, |l| l.start.saturating_sub(1))
                        })
                };
                let format = self.levels.get(&(abstract_id, index))
                    .map_or(level.format.as_str(), |level| level.format.as_str());
                out.push_str(&number(referred, format).or_else(|| number(referred, &level.format))?);
            } else {
                out.push(c);
            }
        }
        if level.pattern.is_empty() {
            out = match level.format.as_str() {
                "bullet" => "•".into(),
                "none" => return Some((out, base.clone())),
                format => number(value, format)? + ".",
            };
        }
        out.push_str(match level.suffix.as_str() {
            "tab" => "\t",
            "space" => "\u{00a0}",
            _ => "",
        });
        paragraph.left = paragraph.left.or(level.paragraph.left);
        paragraph.first = paragraph.first.or(level.paragraph.first);
        let mut label_format = base.clone();
        label_format.overlay(&level.run);
        Some((out, label_format))
    }
}
fn number(mut value: u32, format: &str) -> Option<String> {
    match format {
        "decimal" => Some(value.to_string()),
        "decimalZero" => Some(format!("{value:02}")),
        "lowerLetter" | "upperLetter" if value > 0 => {
            let mut letters = Vec::new();
            while value != 0 {
                value -= 1;
                letters.push(b'a' + (value % 26) as u8);
                value /= 26;
            }
            letters.reverse();
            let text = String::from_utf8(letters).ok()?;
            Some(if format == "upperLetter" {
                text.to_ascii_uppercase()
            } else {
                text
            })
        }
        "upperRoman" | "lowerRoman" if (1..=3999).contains(&value) => {
            let mut text = String::new();
            for (size, glyph) in [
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
                while value >= size {
                    value -= size;
                    text.push_str(glyph);
                }
            }
            Some(if format == "lowerRoman" {
                text.to_ascii_lowercase()
            } else {
                text
            })
        }
        "lowerLetter" | "upperLetter" | "upperRoman" | "lowerRoman" => Some(value.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn level(format: &str, pattern: &str) -> Level {
        Level { start: 1, format: format.into(), pattern: pattern.into(), suffix: "nothing".into(),
            paragraph: Format::default(), run: Format::default(), picture: false }
    }

    #[::core::prelude::v1::test]
    fn nested_markers_use_each_level_format_and_restart_skipped_descendants() {
        let mut lists = Lists::default();
        lists.instances.insert(1, 7);
        lists.levels.insert((7, 0), level("upperRoman", "%1"));
        lists.levels.insert((7, 1), level("lowerLetter", "%1.%2"));
        lists.levels.insert((7, 2), level("decimal", "%1.%3"));
        let mut paragraph = Format { list_id: Some(1), ..Default::default() };
        let base = Format::default();
        let mut mark = |depth| {
            paragraph.list_level = Some(depth);
            lists.marker(&mut paragraph, &base).unwrap().0
        };
        assert_eq!(mark(0), "I");
        assert_eq!(mark(1), "I.a");
        assert_eq!(mark(2), "I.1");
        assert_eq!(mark(0), "II");
        assert_eq!(mark(2), "II.1");
    }
}
