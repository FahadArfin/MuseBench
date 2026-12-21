//! Word field codes are untrusted data. Recognize a small set of instructions
//! without evaluating them, fetching their targets, or importing field code.
use super::{attr, child, on, tag, value, page_field, Flow, Inline, Node, Notes, Result, BAD, FIELDS, LIMIT};
use serde_json::{Value, json};

const OMIT_LINK: &str = "Links without a supported public HTTP or HTTPS address keep their labels only.";
const LINKS: &str = "Web addresses appear as editable text after the link label.";

pub(super) fn address(raw: &str) -> Option<&str> {
    if raw.len() > 2048 || !raw.is_ascii() || raw.bytes().any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
        || raw.contains(['\\','<','>','"','?']) || !raw.split_once("://")
            .is_some_and(|(s, _)| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https"))
    {
        return None;
    }
    let parsed = url::Url::parse(raw).ok()?;
    if !parsed.has_host() || !parsed.username().is_empty() || parsed.password().is_some()
        || parsed.fragment().is_some_and(|v| v.len() > 128 || !v.bytes().all(|b|
            b.is_ascii_alphanumeric() || b"-_.:".contains(&b)))
    {
        return None;
    }
    Some(raw)
}

// An empty SYMBOL field with an explicit Unicode switch is a literal scalar,
// not a request to evaluate a document expression or access a resource.
pub(super) fn literal_symbol(code: &str) -> Option<char> {
    let mut words = code.split_whitespace();
    if !words.next()?.eq_ignore_ascii_case("SYMBOL") { return None; }
    let raw = words.next()?;
    if raw.is_empty() || raw.len() > 7 || !raw.bytes().all(|b| b.is_ascii_digit()) { return None; }
    if !words.next()?.eq_ignore_ascii_case(r"\u") || words.next().is_some() { return None; }
    let ch = char::from_u32(raw.parse().ok()?)?;
    if ch.is_control() || matches!(ch, '\u{fffe}' | '\u{ffff}') { return None; }
    Some(ch)
}

pub(super) fn hyperlink(code: &str) -> Option<&str> {
    let code = code.trim();
    let (name, target) = code.split_once(char::is_whitespace)?;
    if !name.eq_ignore_ascii_case("HYPERLINK") { return None; }
    let target = target.trim_start();
    let raw = if let Some(quoted) = target.strip_prefix('"') {
        quoted.split_once('"')?.0
    } else {
        target.split_whitespace().next()?
    };
    address(raw)
}

// Only recognize the dedicated, unstyled source paragraph produced by the
// Word exporter. Ordinary author paragraphs beginning with "Source" stay text.
pub(super) fn source(p: Node<'_, '_>, tokens: &[Inline], links: &super::Links) -> Option<Value> {
    let Inline::Run(run) = tokens.first()? else { return None; };
    let mut children = p.children().filter(|n| n.is_element());
    let r = children.next()?;
    if tag(r) != "r" { return None; }
    let props = child(r, "rPr")?;
    if value(props, "sz") != Some("16") || !child(props, "i").is_some_and(on)
        || !child(props, "iCs").is_some_and(on)
        || props.children().filter(|n| n.is_element()).count() != 3
    {
        return None;
    }
    let text = run["text"].as_str()?.strip_prefix("Source: ")?;
    let (label, url) = match (children.next(), tokens) {
        (None, [_]) => match text.rsplit_once(" — ") {
            Some((label, target)) if address(target).is_some() => (label, Some(target)),
            _ => (text, None),
        },
        (Some(link), [_, Inline::Run(visible)]) if tag(link) == "hyperlink" => {
            if children.next().is_some() || attr(link, "anchor").is_some()
                || link.children().filter(|n| n.is_element()).count() != 1
                || child(link, "r").is_none()
            {
                return None;
            }
            let id = super::relation(link, "id")?;
            let (kind, target) = links.get(id)?;
            let url = crate::work_docx::source_target(visible["text"].as_str()?)?;
            if !id.starts_with("rSource") || !matches!(kind.as_str(), "hyperlink" | "visible-source")
                || target.as_str() != url
            {
                return None;
            }
            (text.strip_suffix(" — ")?, Some(url))
        }
        _ => return None,
    };
    if label.encode_utf16().count() > 1000 { return None; }
    let mut source = json!({"label":label});
    if let Some(url) = url { source["url"] = url.into(); }
    Some(source)
}

#[derive(Default)]
struct Field {
    code: String,
    separated: bool,
    page: bool,
    url: Option<String>,
}

#[derive(Default)]
pub(super) struct Fields {
    stack: Vec<Field>,
}
impl Fields {
    pub(super) fn control(
        &mut self, n: Node<'_, '_>, flow: Flow, output: &mut Vec<Inline>, notes: &mut Notes,
    ) -> Result<()> {
        if tag(n) == "instrText" {
            if let Some(field) = self.stack.last_mut().filter(|f| !f.separated) {
                field.code.push_str(n.text().unwrap_or(""));
                if field.code.len() > 4096 { return Err(LIMIT); }
            } else { notes.insert(FIELDS); }
            return Ok(());
        }
        match attr(n, "fldCharType") {
            Some("begin") => {
                if self.stack.len() >= 16 { return Err(LIMIT); }
                self.stack.push(Field::default());
            }
            Some("separate" | "end") => {
                let nested_page = self.suppress();
                let Some(field) = self.stack.last_mut() else {
                    notes.insert(FIELDS);
                    return Ok(());
                };
                if !field.separated && !nested_page {
                    if let Some(total) = page_field(&field.code).filter(|_| flow == Flow::Margin) {
                        output.push(Inline::Page(total));
                        field.page = true;
                    } else if let Some(url) = hyperlink(&field.code) {
                        field.url = Some(url.into());
                    } else {
                        notes.insert(FIELDS);
                    }
                    field.separated = true;
                }
                if attr(n, "fldCharType") == Some("end") { self.stack.pop(); }
            }
            _ => { notes.insert(FIELDS); }
        }
        Ok(())
    }
    pub(super) fn suppress(&self) -> bool {
        self.stack.iter().any(|f| f.page)
    }
    pub(super) fn link(&self) -> Option<&str> {
        self.stack.iter().rev().find_map(|f| f.url.as_deref())
    }
}

struct Target {
    url: String,
    label: String,
    end: usize,
}

#[derive(Default)]
pub(super) struct Links {
    last: Option<Target>,
}
impl Links {
    pub(super) fn visible(
        &mut self, runs: &mut [Inline], from: usize, link: Option<&str>, notes: &mut Notes,
        remaining: &mut usize,
    ) -> Result<()> {
        if from == runs.len() { return Ok(()); }
        if self.last.as_ref().is_some_and(|item| Some(item.url.as_str()) != link) {
            self.finish(runs, notes, remaining)?;
        }
        let Some(url) = link else { return Ok(()); };
        for (offset, token) in runs[from..].iter().enumerate() {
            let Inline::Run(run) = token else { continue; };
            let text = run["text"].as_str().ok_or(BAD)?;
            if text.is_empty() { continue; }
            let item = self.last.get_or_insert_with(|| Target {
                url: url.into(), label: String::new(), end: from + offset,
            });
            if item.label.len() <= 2048 { item.label.push_str(text); }
            item.end = from + offset;
        }
        Ok(())
    }
    pub(super) fn finish(&mut self, runs: &mut [Inline], notes: &mut Notes, remaining: &mut usize) -> Result<()> {
        let Some(item) = self.last.take() else { return Ok(()); };
        if item.label.trim().is_empty() || item.label.trim() == item.url { return Ok(()); }
        let Some(Inline::Run(run)) = runs.get_mut(item.end) else { return Err(BAD); };
        let value = run["text"].as_str().ok_or(BAD)?;
        if item.url.len() + 3 > *remaining || value.encode_utf16().count() + item.url.len() + 3 > 100_000 {
            notes.insert(OMIT_LINK);
            return Ok(());
        }
        *remaining -= item.url.len() + 3;
        run["text"] = format!("{value} ({})", item.url).into();
        notes.insert(LINKS);
        Ok(())
    }
}
