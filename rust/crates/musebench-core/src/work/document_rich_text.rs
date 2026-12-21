//! Draft editing for a single reviewed Work paragraph, heading or list.
//! Native selections are UTF-8 byte ranges. The v2 schema counts UTF-16 units.
use super::{Fields, Mark};
use crate::work::blocks::colors::RunColors;
use crate::work::{WorkContext, json::js_json_utf16_len};
use serde_json::{Value, json};
use std::{ops::Range, sync::Arc};

const MAX_RUN: usize = 100_000;
const MAX_RUNS: usize = 10_000;
const MAX_ITEMS: usize = 2_000;
const MAX_BLOCK: usize = 8 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;
type Style = [Option<bool>; 5];
#[path = "document_rich_recovery.rs"]
mod recovery;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Paragraph,
    Heading(u8),
    List(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListAction {
    Insert,
    Split,
    JoinPrevious,
    MoveUp,
    MoveDown,
    Duplicate,
    Delete,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
struct Run {
    text: String,
    style: Style,
    #[serde(default)]
    colors: RunColors,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
struct Line {
    id: Option<String>,
    runs: Vec<Run>,
}

#[derive(Clone, Debug)]
pub struct Span {
    pub bytes: Range<usize>,
    pub marks: [bool; 5],
    pub colors: RunColors,
}

fn flags(style: Style) -> [bool; 5] {
    style.map(|v| v == Some(true))
}

impl Line {
    fn read(value: &Value, id: Option<String>) -> Option<Self> {
        let runs = value["runs"].as_array()?.iter().map(|run| {
            Some(Run {
                text: run["text"].as_str()?.to_owned(),
                style: Mark::ALL.map(|mark| run[mark.key()].as_bool()),
                colors: RunColors::from_run(run),
            })
        }).collect::<Option<Vec<_>>>()?;
        Some(Self { id, runs })
    }

    fn blank() -> Self {
        Self { id: None, runs: Vec::new() }
    }

    fn text(&self) -> String {
        self.runs.iter().map(|run| run.text.as_str()).collect()
    }

    fn len(&self) -> usize {
        self.runs.iter().map(|run| run.text.len()).sum()
    }

    fn parts(&self) -> impl Iterator<Item = (Range<usize>, &Run)> {
        self.runs.iter().scan(0usize, |start, run| {
            let end = *start + run.text.len();
            let range = *start..end;
            *start = end;
            Some((range, run))
        })
    }

    fn style_at(&self, offset: usize) -> (Style, RunColors) {
        self.parts().find(|(bytes, _)| bytes.end > offset)
            .map(|(_, r)| r).or_else(|| self.runs.last())
            .map_or(([None; 5], RunColors::default()), |run| (run.style, run.colors))
    }

    // Combine adjoining equal marks without exceeding the per-run UTF-16 limit.
    fn push(&mut self, text: &str, style: Style, colors: RunColors) -> Result<()> {
        if text.is_empty() { return Ok(()); }
        if let Some(last) = self.runs.last_mut().filter(|r| r.style == style && r.colors == colors) {
            if last.text.len() + text.len() <= MAX_RUN {
                last.text.push_str(text);
                return Ok(());
            }
        }
        let mut rest = text;
        while !rest.is_empty() {
            if self.runs.len() >= MAX_RUNS {
                return Err("This edit would exceed 10,000 text runs.");
            }
            let mut end = rest.len();
            if end > MAX_RUN {
                let mut units = 0;
                for (i, c) in rest.char_indices() {
                    units += c.len_utf16();
                    if units > MAX_RUN { end = i; break; }
                }
            }
            self.runs.push(Run { text: rest[..end].to_owned(), style, colors });
            rest = &rest[end..];
        }
        Ok(())
    }

    fn append_slice(&mut self, source: &Line, range: Range<usize>, apply: impl Fn(Style, RunColors) -> (Style, RunColors)) -> Result<()> {
        for (bytes, run) in source.parts() {
            let from = range.start.max(bytes.start);
            let to = range.end.min(bytes.end);
            if from >= to { continue; }
            let slice = run.text.get(from - bytes.start..to - bytes.start)
                .ok_or("Choose a selection on character boundaries.")?;
            let (style, colors) = apply(run.style, run.colors);
            self.push(slice, style, colors)?;
        }
        Ok(())
    }

    fn slice(&self, range: Range<usize>) -> Result<Self> {
        let mut line = Self::blank();
        line.append_slice(self, range, |s, c| (s, c))?;
        Ok(line)
    }

    fn encoded(&self) -> Value {
        Value::Array(self.runs.iter().map(|run| {
            let mut value = json!({"text":run.text});
            for mark in Mark::ALL {
                if let Some(flag) = run.style[mark as usize] { value[mark.key()] = flag.into(); }
            }
            run.colors.write(&mut value);
            value
        }).collect())
    }
}

#[derive(Clone, Debug)]
pub struct Draft {
    before: Arc<Value>,
    kind: Kind,
    lines: Vec<Line>,
    active: usize,
    typing: Option<(usize, (Style, RunColors))>,
}

impl Draft {
    /// Heap retained by mutable draft data; the shared preimage is excluded.
    pub fn history_bytes(&self) -> usize {
        let mut bytes = self.lines.capacity().saturating_mul(std::mem::size_of::<Line>());
        for line in &self.lines {
            bytes = bytes.saturating_add(line.id.as_ref().map_or(0, String::capacity));
            bytes = bytes.saturating_add(line.runs.capacity().saturating_mul(std::mem::size_of::<Run>()));
            for run in &line.runs {
                bytes = bytes.saturating_add(run.text.capacity());
            }
        }
        bytes
    }

    pub fn open(fields: &Fields) -> Option<Self> {
        let block = &fields.block;
        let kind = match block["type"].as_str()? {
            "paragraph" => Kind::Paragraph,
            "heading" => {
                let level = block["level"].as_f64()?;
                if !(1.0..=6.0).contains(&level) || level.fract() != 0.0 { return None; }
                Kind::Heading(level as u8)
            },
            "list" => Kind::List(block["ordered"].as_bool()?),
            _ => return None,
        };
        let mut lines = if matches!(kind, Kind::List(_)) {
            block["items"].as_array()?.iter().map(|item| {
                Line::read(item, Some(item["id"].as_str()?.to_owned()))
            }).collect::<Option<Vec<_>>>()?
        } else {
            vec![Line::read(block, None)?]
        };
        if lines.is_empty() { lines.push(Line::blank()); }
        Some(Self { before: block.clone(), kind, lines, active: 0, typing: None })
    }

    pub fn id(&self) -> &str { self.before["id"].as_str().unwrap_or_default() }
    pub fn kind(&self) -> Kind { self.kind }
    pub fn index(&self) -> usize { self.active }
    pub fn count(&self) -> usize { self.lines.len() }
    pub fn text(&self) -> String { self.lines[self.active].text() }
    pub fn plain_text(&self, active_text: &str) -> String {
        let mut output = String::new();
        for (i, line) in self.lines.iter().enumerate() {
            if i > 0 { output.push('\n'); }
            match self.kind {
                Kind::List(true) => output.push_str(&format!("{}. ", i + 1)),
                Kind::List(false) => output.push_str("• "),
                _ => {}
            }
            if i == self.active { output.push_str(active_text); }
            else { for run in &line.runs { output.push_str(&run.text); } }
        }
        output
    }
    pub fn source(&self) -> (&str, &str) {
        let source = &self.before["source"];
        (source["label"].as_str().unwrap_or_default(), source["url"].as_str().unwrap_or_default())
    }

    pub fn spans(&self) -> Vec<Span> {
        self.lines[self.active].parts().filter(|(bytes, _)| !bytes.is_empty())
            .map(|(bytes, run)| Span { bytes, marks: flags(run.style), colors: run.colors }).collect()
    }

    fn insertion_style(&self, caret: usize) -> (Style, RunColors) {
        self.typing.filter(|(at, _)| *at == caret).map(|(_, style)| style)
            .unwrap_or_else(|| self.lines[self.active].style_at(caret.saturating_sub(1)))
    }

    pub fn marks(&self, range: Range<usize>) -> [bool; 5] {
        if range.is_empty() { return flags(self.insertion_style(range.start).0); }
        let mut common = [true; 5];
        for (bytes, run) in self.lines[self.active].parts() {
            if bytes.end <= range.start || bytes.start >= range.end || bytes.is_empty() { continue; }
            for (enabled, marked) in common.iter_mut().zip(flags(run.style)) { *enabled &= marked; }
        }
        common
    }

    /// Reconcile one native edit with surrounding styled runs. Anchor
    /// the suffix at the caret so repeated text keeps its own style.
    pub fn input(&mut self, next: &str, caret: usize) -> Result<()> {
        let old = self.text();
        if old == next { return Ok(()); }
        if next.len() > MAX_BLOCK * 3 || next.encode_utf16().count() > MAX_BLOCK {
            return Err("This text exceeds the document size limit.");
        }
        let mut suffix = old.bytes().rev().zip(next.bytes().rev())
            .take(next.len().saturating_sub(caret))
            .take_while(|(a, b)| a == b).count();
        while !old.is_char_boundary(old.len() - suffix) || !next.is_char_boundary(next.len() - suffix) {
            suffix -= 1;
        }
        let mut prefix = old.bytes().zip(next.bytes()).take(caret.min(old.len() - suffix))
            .take_while(|(a, b)| a == b).count();
        while !old.is_char_boundary(prefix) || !next.is_char_boundary(prefix) { prefix -= 1; }
        let source = &self.lines[self.active];
        let (style, colors) = if old.len() > prefix + suffix {
            source.style_at(prefix)
        } else {
            self.insertion_style(prefix)
        };
        let mut updated = source.slice(0..prefix)?;
        updated.id = source.id.clone();
        updated.push(&next[prefix..next.len() - suffix], style, colors)?;
        updated.append_slice(source, old.len() - suffix..old.len(), |s, c| (s, c))?;
        let rest: usize = self.lines.iter().enumerate().filter(|(i, _)| *i != self.active)
            .map(|(_, line)| line.len()).sum();
        if next.len() + rest > MAX_BLOCK * 3 { return Err("This block is too large."); }
        self.lines[self.active] = updated;
        self.typing = Some((caret, (style, colors)));
        Ok(())
    }

    /// A collapsed selection changes subsequent typing only. Otherwise
    /// toggle one mark across the entire selection, preserving all others.
    pub fn format(&mut self, selection: Range<usize>, mark: Option<Mark>) -> Result<()> {
        if self.text().get(selection.clone()).is_none() { return Err("Select text in the current block."); }
        let common = self.marks(selection.clone());
        let change = |mut style: Style, colors: RunColors| {
            if let Some(mark) = mark {
                let i = mark as usize;
                style[i] = (!common[i]).then_some(true);
                (style, colors)
            } else { ([None; 5], RunColors::default()) }
        };
        if selection.is_empty() {
            let (style, colors) = self.insertion_style(selection.start);
            self.typing = Some((selection.start, change(style, colors)));
        } else {
            let line = &self.lines[self.active];
            let mut result = line.slice(0..selection.start)?;
            result.id = line.id.clone();
            result.append_slice(line, selection.clone(), change)?;
            result.append_slice(line, selection.end..line.len(), |s, c| (s, c))?;
            self.lines[self.active] = result;
            self.typing = None;
        }
        Ok(())
    }

    pub fn set_color(&mut self, selection: Range<usize>, field: crate::work::blocks::colors::ColorField, value: Option<u32>) -> Result<()> {
        if self.text().get(selection.clone()).is_none() { return Err("Select text in the current block."); }
        let mut check = RunColors::default();
        if !check.set(field, value) { return Err("Invalid color."); }
        if selection.is_empty() {
            let (style, mut colors) = self.insertion_style(selection.start);
            colors.set(field, value);
            self.typing = Some((selection.start, (style, colors)));
        } else {
            let line = &self.lines[self.active];
            let mut result = line.slice(0..selection.start)?;
            result.id = line.id.clone();
            result.append_slice(line, selection.clone(), |s, mut c| { c.set(field, value); (s, c) })?;
            result.append_slice(line, selection.end..line.len(), |s, c| (s, c))?;
            self.lines[self.active] = result;
            self.typing = None;
        }
        Ok(())
    }

    pub fn choose(&mut self, index: usize) -> Result<()> {
        if index >= self.lines.len() { return Err("Choose a list item in this block."); }
        self.active = index;
        self.typing = None;
        Ok(())
    }

    pub fn set_kind(&mut self, kind: Kind) -> Result<()> {
        if matches!(kind, Kind::Heading(n) if !(1..=6).contains(&n)) { return Err("Choose heading level 1–6."); }
        if matches!(self.kind, Kind::List(_)) && !matches!(kind, Kind::List(_)) {
            let mut line = Line::blank();
            for (i, item) in self.lines.iter().enumerate() {
                if i != 0 { line.push("\n", [None; 5], RunColors::default())?; }
                line.append_slice(item, 0..item.len(), |s, c| (s, c))?;
            }
            self.lines = vec![line];
            self.active = 0;
        }
        self.kind = kind;
        self.typing = None;
        Ok(())
    }

    pub fn permits(&self, action: ListAction) -> bool {
        use ListAction::*;
        matches!(self.kind, Kind::List(_)) && match action {
            Insert | Split | Duplicate => self.lines.len() < MAX_ITEMS,
            MoveUp | JoinPrevious => self.active > 0,
            MoveDown => self.active + 1 < self.lines.len(),
            Delete => self.lines.len() > 1,
        }
    }

    pub fn list(&mut self, action: ListAction, caret: usize) -> Result<usize> {
        use ListAction::*;
        if !self.permits(action) { return Err("Choose another item or list action."); }
        let i = self.active;
        let mut next = 0;
        match action {
            Insert => {
                self.lines.insert(i + 1, Line::blank());
                self.active += 1;
            }
            Split => {
                let line = &self.lines[i];
                if !line.text().is_char_boundary(caret) { return Err("Place the caret where the item should split."); }
                let mut left = line.slice(0..caret)?;
                left.id = line.id.clone();
                let right = line.slice(caret..line.len())?;
                self.lines[i] = left;
                self.lines.insert(i + 1, right);
                self.active += 1;
            }
            JoinPrevious => {
                let mut merged = self.lines[i - 1].clone();
                next = merged.len();
                merged.append_slice(&self.lines[i], 0..self.lines[i].len(), |s, c| (s, c))?;
                self.lines[i - 1] = merged;
                self.lines.remove(i);
                self.active -= 1;
            }
            Duplicate => {
                let runs: usize = self.lines.iter().map(|line| line.runs.len()).sum();
                if runs + self.lines[i].runs.len() > crate::work::limits::MAX_VALUES / 2
                    || self.lines.iter().map(Line::len).sum::<usize>() + self.lines[i].len() > MAX_BLOCK * 3
                {
                    return Err("Duplicating this item would exceed the document size limit.");
                }
                let mut duplicate = self.lines[i].clone();
                duplicate.id = None;
                self.lines.insert(i + 1, duplicate);
                self.active += 1;
            }
            MoveUp => { self.lines.swap(i, i - 1); self.active -= 1; }
            MoveDown => { self.lines.swap(i, i + 1); self.active += 1; }
            Delete => {
                self.lines.remove(i);
                self.active = i.min(self.lines.len() - 1);
            }
        }
        self.typing = None;
        Ok(next)
    }

    /// Tabs are literal v2 run text. Do not attach unrecognized paragraph
    /// properties, or substitute padding for unsupported alignment metadata.
    pub fn tab(&mut self, remove: bool) -> Result<()> {
        let line = &self.lines[self.active];
        let mut updated = Line::blank();
        updated.id = line.id.clone();
        if remove {
            if !line.text().starts_with('\t') { return Err("This item has no leading tab."); }
        } else {
            if self.lines.iter().map(Line::len).sum::<usize>() >= MAX_BLOCK * 3 {
                return Err("The document text limit has been reached.");
            }
            let (style, colors) = line.style_at(0);
            updated.push("\t", style, colors)?;
        }
        updated.append_slice(line, usize::from(remove)..line.len(), |s, c| (s, c))?;
        self.lines[self.active] = updated;
        self.typing = None;
        Ok(())
    }

    pub fn edit(&self, label: &str, url: &str) -> Result<Edit> {
        self.prepare_edit(label, url, None)
    }

    /// Split the current draft, including unsaved marks and citation changes.
    /// A heading keeps its level on the left and starts body text on the right.
    pub fn split_paragraph(&self, caret: usize, label: &str, url: &str) -> Result<Edit> {
        if matches!(self.kind, Kind::List(_)) {
            return Err("Use Split at caret in the list tools.");
        }
        let line = &self.lines[0];
        if caret == 0 || caret >= line.len() || !line.text().is_char_boundary(caret) {
            return Err("Place the caret between characters to split this block.");
        }
        self.prepare_edit(label, url, Some(caret))
    }

    fn prepare_edit(&self, label: &str, url: &str, split: Option<usize>) -> Result<Edit> {
        let mut block = self.before.as_ref().clone();
        let map = block.as_object_mut().ok_or("The block is unavailable.")?;
        match self.kind {
            Kind::Paragraph | Kind::Heading(_) => {
                map.remove("items");
                map.remove("ordered");
                if let Kind::Heading(level) = self.kind {
                    block["type"] = "heading".into();
                    block["level"] = level.into();
                } else {
                    map.remove("level");
                    block["type"] = "paragraph".into();
                }
                block["runs"] = match split {
                    Some(at) => self.lines[0].slice(0..at)?.encoded(),
                    None => self.lines[0].encoded(),
                };
            }
            Kind::List(ordered) => {
                map.remove("level");
                map.remove("runs");
                block["type"] = "list".into();
                block["ordered"] = ordered.into();
                let placeholder = self.before["items"].as_array().is_some_and(Vec::is_empty)
                    && self.lines.len() == 1 && self.lines[0].runs.is_empty();
                if !placeholder {
                    block["items"] = Value::Array(self.lines.iter().map(|line| {
                        json!({"id":line.id,"runs":line.encoded()})
                    }).collect());
                }
            }
        }
        if self.source() != (label, url) {
            if label.encode_utf16().count() > 1000 { return Err("Source labels allow up to 1,000 characters."); }
            if self.source().1 != url && !url.is_empty() && (url.encode_utf16().count() > 2048
                || !["http://", "https://"].iter().any(|prefix| {
                    url.get(..prefix.len()).is_some_and(|s| s.eq_ignore_ascii_case(prefix))
                        && url.len() > prefix.len() && !url.chars().any(char::is_whitespace)
                }))
            {
                return Err("Use a complete HTTP or HTTPS source URL of up to 2,048 characters.");
            }
            if label.is_empty() && url.is_empty() {
                block.as_object_mut().ok_or("The block is unavailable.")?.remove("source");
            } else {
                block["source"] = if url.is_empty() { json!({"label":label}) } else { json!({"label":label,"url":url}) };
            }
        }
        let continuation = if let Some(at) = split {
            let line = &self.lines[0];
            let mut next = json!({"type":"paragraph","runs":line.slice(at..line.len())?.encoded()});
            if let Some(source) = block.get("source") {
                next["source"] = source.clone();
            }
            if !js_json_utf16_len(&next).is_ok_and(|n| n <= MAX_BLOCK) {
                return Err("The new paragraph exceeds the document text limit.");
            }
            Some(Arc::new(next))
        } else {
            if block == *self.before { return Err("This block is unchanged."); }
            None
        };
        if !js_json_utf16_len(&block).is_ok_and(|n| n <= MAX_BLOCK) {
            return Err("The edited block exceeds the document text limit.");
        }
        Ok(Edit { id: self.id().to_owned(), before: self.before.clone(), after: Arc::new(block), continuation })
    }
}

/// New list items and split paragraphs take IDs only from the revision author.
#[derive(Clone, Debug)]
pub struct Edit {
    id: String,
    before: Arc<Value>,
    after: Arc<Value>,
    continuation: Option<Arc<Value>>,
}

impl Edit {
    pub fn id(&self) -> &str { &self.id }
    pub(crate) fn is_split(&self) -> bool { self.continuation.is_some() }
    pub(crate) fn matches(&self, fields: &Fields) -> bool { self.before == fields.block }
    pub(crate) fn ids(&self) -> usize {
        usize::from(self.continuation.is_some())
            + self.after["items"].as_array().map_or(0, |items| items.iter().filter(|item| item["id"].is_null()).count())
    }
    pub(crate) fn apply(&self, block: &mut Value, ctx: &mut WorkContext, following: &mut Option<Value>) -> Option<()> {
        if block != self.before.as_ref() { return None; }
        let mut after = self.after.as_ref().clone();
        if let Some(items) = after.get_mut("items").and_then(Value::as_array_mut) {
            for item in items.iter_mut().filter(|item| item["id"].is_null()) {
                item["id"] = ctx.take_id().ok()?.into();
            }
        }
        if let Some(next) = &self.continuation {
            let mut paragraph = next.as_ref().clone();
            paragraph["id"] = ctx.take_id().ok()?.into();
            *following = Some(paragraph);
        }
        *block = after;
        Some(())
    }
}

#[cfg(test)]
mod paragraph_tests {
    use super::*;
    use crate::work::creative_edit::controls::{Action, apply, document::{Change, Document}};

    fn example() -> Value {
        json!({
            "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
                "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":true},
            "blocks":[
                {"id":"intro","type":"heading","level":2,
                 "source":{"label":"Original"},
                 "runs":[{"text":"A🧭B","bold":true},{"text":"界","italic":true}]},
                {"id":"rest","type":"paragraph","runs":[{"text":"Next"}]}
            ]
        })
    }

    #[test]
    fn colors_survive_edit_format_and_recovery() {
        use crate::work::blocks::colors::ColorField;
        let data = example();
        let doc = Document::read(&data, 0).unwrap();
        let fields = &doc.blocks[0].fields;
        let mut draft = Draft::open(fields).unwrap();
        draft.set_color(0..1, ColorField::Foreground, Some(0x123456)).unwrap();
        draft.set_color(0..1, ColorField::Highlight, Some(0xffff00)).unwrap();
        draft.format(0..1, Some(Mark::Underline)).unwrap();
        assert_eq!(draft.spans()[0].colors.foreground, Some(0x123456));
        let bytes = draft.recovery_bytes(fields, "Original", "").unwrap().unwrap();
        let (mut restored, _, _) = Draft::recover(fields, &bytes).unwrap();
        assert_eq!(restored.spans()[0].colors.highlight, Some(0xffff00));
        restored.format(0..1, None).unwrap();
        assert_eq!(restored.spans()[0].colors, RunColors::default());
    }

    #[test]
    fn heading_level_must_be_an_integral_supported_value() {
        let data = example();
        let doc = Document::read(&data, 0).unwrap();
        let mut fields = doc.blocks[0].fields.clone();
        for level in [json!(0), json!(7), json!(2.5), json!(256)] {
            let mut block = fields.block.as_ref().clone();
            block["level"] = level;
            fields.block = Arc::new(block);
            assert!(Draft::open(&fields).is_none());
        }
        let mut block = fields.block.as_ref().clone();
        block["level"] = json!(6.0);
        fields.block = Arc::new(block);
        assert_eq!(Draft::open(&fields).unwrap().kind(), Kind::Heading(6));
    }

    #[test]
    fn strike_selection_and_typing_preserve_other_marks_and_omit_false() {
        let data = example();
        let doc = Document::read(&data, 0).unwrap();
        let mut draft = Draft::open(&doc.blocks[0].fields).unwrap();
        let end = "A🧭".len();
        draft.format(1..end, Some(Mark::Strike)).unwrap();
        assert!(draft.marks(1..end)[Mark::Strike as usize]);
        assert_eq!(draft.lines[0].encoded(), json!([
            {"text":"A","bold":true}, {"text":"🧭","bold":true,"strike":true},
            {"text":"B","bold":true}, {"text":"界","italic":true}
        ]));
        draft.format(1..end, Some(Mark::Strike)).unwrap();
        assert_eq!(draft.lines[0].encoded(), data["blocks"][0]["runs"]);
        draft.format(1..1, Some(Mark::Strike)).unwrap();
        draft.input("Ax🧭B界", 2).unwrap();
        assert_eq!(draft.lines[0].encoded()[1], json!({"text":"x","bold":true,"strike":true}));
        draft.format(1..2, None).unwrap();
        assert_eq!(draft.lines[0].encoded()[1], json!({"text":"x"}));
    }

    #[test]
    fn word_layout_revision_keeps_source_after_repeated_split_and_reopen() {
        use crate::work::{
            creative_edit::{author, CreativeChange},
            word_layout,
        };
        let stamp = "2026-12-20T12:00:00.000Z";
        let hash = "a".repeat(64);
        let mut data = example();
        data["blocks"][1]["id"] = word_layout::block_id("item", &hash, 2).into();
        let mut doc = json!({
            "version":2, "id":"item", "kind":"document", "title":"Word import",
            "createdAt":stamp,"updatedAt":stamp,"revision":1,"data":data,
            "assets":[{"id":"original","mediaType":word_layout::MIME,"origin":"import",
                "name":"input.docx","bytes":321,"storageRef":"assets/input.docx","hash":hash}]
        });
        for previous in 1..=2 {
            let index = previous as usize;
            let controls = Document::read(&doc["data"], 0).unwrap();
            let draft = Draft::open(&controls.blocks[index].fields).unwrap();
            let action = Action::Document(Change::Rich(draft.split_paragraph(1, "", "").unwrap()));
            let fresh = format!("11111111-1111-4111-8111-{previous:012}");
            let bytes = author(
                &serde_json::to_vec(&doc).unwrap(),
                "item",
                "document",
                previous,
                previous + 1,
                stamp,
                &CreativeChange::Manage(&action),
                vec![fresh.clone()],
            )
            .unwrap();
            doc = serde_json::from_slice(&bytes).unwrap();
            let key = doc["data"]["blocks"][index + 1]["id"].as_str().unwrap();
            assert_eq!(word_layout::bound_block(key, "item", &hash), Some(2));
            assert_eq!(word_layout::bound_block(key, "other", &hash), None);
            assert_eq!(word_layout::bound_block(key, "item", &"b".repeat(64)), None);
            assert_eq!(
                word_layout::bound_block(
                    &key.replace(&fresh, "11111111-1111-4111-8111-999999999999"),
                    "item",
                    &hash
                ),
                None
            );
            assert!(key.len() <= 200);
        }
        assert_ne!(
            doc["data"]["blocks"][2]["id"],
            doc["data"]["blocks"][3]["id"]
        );
        assert_eq!(doc["data"]["blocks"][3]["runs"][0]["text"], "xt");
    }

    #[test]
    fn document_paragraph_split_preserves_marks_citation_and_block_order() {
        let mut data = example();
        let doc = Document::read(&data, 0).unwrap();
        let mut draft = Draft::open(&doc.blocks[0].fields).unwrap();
        draft.format("A".len().."A🧭B".len(), Some(Mark::Underline)).unwrap();
        let edit = draft.split_paragraph("A🧭".len(), "Updated", "https://example.org").unwrap();
        let change = Change::Rich(edit);
        assert_eq!(change.ids(), 1);
        assert!(doc.permits(&change));
        apply("document", &mut data, &Action::Document(change), vec!["new".into()]).unwrap();
        let blocks = data["blocks"].as_array().unwrap();
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0]["id"], "intro");
        assert_eq!(blocks[0]["level"], 2);
        assert_eq!(blocks[1]["id"], "new");
        assert_eq!(blocks[1]["type"], "paragraph");
        assert!(blocks[1].get("level").is_none());
        assert_eq!(blocks[1]["source"], json!({"label":"Updated","url":"https://example.org"}));
        assert_eq!(blocks[1]["source"], blocks[0]["source"]);
        assert_eq!(blocks[1]["runs"], json!([{"text":"B","bold":true,"underline":true},{"text":"界","italic":true}]));
        assert_eq!(blocks[2]["id"], "rest");
        let reopened = Document::read(&data, 0).unwrap();
        assert_eq!(Draft::open(&reopened.blocks[0].fields).unwrap().text(), "A🧭");
        assert_eq!(Draft::open(&reopened.blocks[1].fields).unwrap().text(), "B界");
    }

    #[test]
    fn document_paragraph_split_fails_atomically_on_stale_text_or_bad_ids() {
        let mut data = example();
        let doc = Document::read(&data, 0).unwrap();
        let draft = Draft::open(&doc.blocks[1].fields).unwrap();
        let action = Action::Document(Change::Rich(draft.split_paragraph(2, "", "").unwrap()));
        for ids in [vec![], vec!["intro".into()]] {
            assert!(apply("document", &mut data, &action, ids).is_none());
            assert_eq!(data, example());
        }
        data["blocks"][1]["runs"][0]["text"] = json!("Changed");
        let changed = data.clone();
        assert!(apply("document", &mut data, &action, vec!["new".into()]).is_none());
        assert_eq!(data, changed);
    }

    #[test]
    fn document_paragraph_split_requires_interior_character_boundary_and_non_list() {
        let doc = Document::read(&example(), 0).unwrap();
        let mut draft = Draft::open(&doc.blocks[0].fields).unwrap();
        for caret in [0, 2, draft.text().len(), usize::MAX] {
            assert!(draft.split_paragraph(caret, "", "").is_err());
        }
        assert!(draft.split_paragraph(1, "", "file:///invalid").is_err());
        draft.set_kind(Kind::List(false)).unwrap();
        assert!(draft.split_paragraph(1, "", "").is_err());
    }
}
