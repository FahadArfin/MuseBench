//! Treat worksheet groups as coordinate constraints, never executable code.
//! Only visible masters can supply expression text to visible followers.
use super::{Cell, Deadline, Report, Result, Selection, child, column, element, positive, values};
use musebench_core::work::creative_edit::controls::document::fields::table::formula::SharedFormula;
use roxmltree::Node;
use std::collections::BTreeMap;

#[path = "work_xlsx_formula_text.rs"]
mod text;

// Index workbook tab metadata only. Never interpret formula text as a part
// name, relationship, path or URL. A hidden or chart tab cannot be a target,
// and its name still makes a duplicate visible tab ambiguous.
#[derive(Default)]
pub(super) struct TabNames(BTreeMap<String, bool>);

impl TabNames {
    // Workbook relationship indexing is bounded to 10,000 IDs. Even a
    // malformed sheet list repeating chart IDs cannot grow the index further.
    const MAX_NAMES: usize = 10_000;

    fn key(name: &str) -> Option<String> {
        if name.is_empty() || name.encode_utf16().count() > 31
            || name.starts_with('\'') || name.ends_with('\'')
            || name.chars().any(|c| c.is_control() || "[]:/\\?*".contains(c))
        {
            return None;
        }
        Some(name.to_lowercase())
    }

    pub(super) fn register(&mut self, name: &str, visible: bool) {
        if self.0.len() >= Self::MAX_NAMES { return; }
        if let Some(key) = Self::key(name) {
            self.0.entry(key).and_modify(|unique| *unique = false).or_insert(visible);
        }
    }

    pub(super) fn visible_key(&self, name: &str) -> Option<String> {
        if self.0.len() >= Self::MAX_NAMES { return None; }
        let key = Self::key(name)?;
        (self.0.get(&key) == Some(&true)).then_some(key)
    }
}

fn address(raw: &str) -> Option<Cell> {
    if raw.len() > 12 { return None; }
    let raw = raw.strip_prefix('$').unwrap_or(raw);
    let start = raw.find(|c: char| c.is_ascii_digit())?;
    let row = positive(&raw[start..], 2001).ok()?;
    let letters = raw[..start].strip_suffix('$').unwrap_or(&raw[..start]);
    let column = column(&format!("{letters}{row}"), row).ok()?;
    (column <= 30).then_some(Cell { row: row - 1, column: column - 1 })
}

fn range(raw: &str) -> Option<Selection> {
    let (first, last) = raw.split_once(':')?;
    let start = address(first)?;
    let end = address(last)?;
    (start.row <= end.row && start.column <= end.column && start != end)
        .then_some(Selection { start, end })
}

fn group_id(f: Node<'_, '_>) -> Option<u32> {
    let raw = f.attribute("si")?;
    if !raw.bytes().all(|b| b.is_ascii_digit()) { return None; }
    raw.parse().ok()
}

struct Master {
    area: Selection,
    formula: Expression,
}

enum Expression {
    Local(SharedFormula),
    Text(text::Template),
}

#[derive(Clone, Copy)]
pub(super) enum TextGroup {
    Local,
    Qualified,
}

#[derive(Default)]
pub(super) struct Shared {
    masters: BTreeMap<u32, Option<Master>>,
    source_bytes: usize,
    text_references: usize,
}

impl Shared {
    pub(super) fn add(&mut self, cell: Node<'_, '_>, at: Cell, tabs: Option<&TabNames>) -> Result<()> {
        let Some(f) = child(cell, "f")?.filter(|n| n.attribute("t") == Some("shared")) else {
            return Ok(());
        };
        let Some(id) = group_id(f) else { return Ok(()) };
        let source = values::contents(f)?;
        if source.trim().is_empty() { return Ok(()); }
        if self.masters.contains_key(&id) {
            // Two masters cannot unambiguously identify a follower.
            self.masters.insert(id, None);
            return Ok(());
        }
        // The compact XML can contain many dense reference sequences. Bound
        // their compiled token storage independently of cell expansion.
        self.source_bytes += source.len();
        if self.masters.len() >= 4096 || self.source_bytes > 1024 * 1024 { return Ok(()); }
        let master = f.attribute("ref").and_then(range).filter(|r| r.includes(at))
            .and_then(|area| {
                let formula = SharedFormula::read(&source, at).map(Expression::Local)
                    .or_else(|| {
                        text::Template::read(&source, at, &mut self.text_references, tabs?).map(Expression::Text)
                    })?;
                Some(Master { area, formula })
            });
        self.masters.insert(id, master);
        Ok(())
    }

    pub(super) fn text_group(&self, f: Node<'_, '_>) -> Option<TextGroup> {
        if f.attribute("t") != Some("shared") { return None; }
        match &self.masters.get(&group_id(f)?)?.as_ref()?.formula {
            Expression::Local(_) => None,
            Expression::Text(template) if template.qualified => Some(TextGroup::Qualified),
            Expression::Text(_) => Some(TextGroup::Local),
        }
    }

    pub(super) fn follower(&self, f: Node<'_, '_>, at: Cell) -> Option<String> {
        if f.attribute("t") != Some("shared") || f.attribute("ref").is_some() { return None; }
        let master = self.masters.get(&group_id(f)?)?.as_ref()?;
        if !master.area.includes(at) { return None; }
        match &master.formula {
            Expression::Local(template) => template.shifted(at),
            Expression::Text(template) => template.shifted(at),
        }
    }
}

pub(super) struct Visibility<'a> {
    pub rows: &'a [bool],
    pub columns: &'a [i32],
}

pub(super) fn merges(
    root: Node<'_, '_>, visibility: Visibility<'_>, cells: &[(usize, usize, String)],
    width: &mut usize, height: &mut usize, report: &mut Report, budget: &Deadline,
) -> Result<Vec<Selection>> {
    let Some(list) = child(root, "mergeCells")? else { return Ok(Vec::new()); };
    let mut ranges = Vec::new();
    let mut occupied = vec![false; 30 * 2001];
    for (r, c, value) in cells {
        if !value.is_empty() { occupied[*r * 30 + *c] = true; }
    }
    let mut marked = vec![false; 30 * 2001];
    let mut remaining = 120_060usize;
    for node in list.children().filter(|n| element(*n, "mergeCell")) {
        budget.check()?;
        report.merged += 1;
        let Some(area) = node.attribute("ref").and_then(range) else { continue };
        let a = area.start;
        let b = area.end;
        let count = (b.row - a.row + 1) * (b.column - a.column + 1);
        // Malformed overlapping rectangles cannot multiply the work budget.
        if count > remaining { continue; }
        remaining -= count;
        let w = (*width).max(b.column + 1);
        let h = (*height).max(b.row + 1);
        if report.cells + w * h > 100_000
            || visibility.rows[a.row..=b.row].iter().any(|v| *v)
            || visibility.columns[a.column + 1..=b.column + 1].iter().any(|v| *v != 0)
        {
            continue;
        }
        let offsets = || (a.row..=b.row).flat_map(move |r| {
            (a.column..=b.column).map(move |c| r * 30 + c)
        });
        if offsets().any(|i| marked[i] || (occupied[i] && i != a.row * 30 + a.column)) {
            continue;
        }
        for i in offsets() { marked[i] = true; }
        *width = w;
        *height = h;
        ranges.push(area);
    }
    report.restorable += ranges.len();
    Ok(ranges)
}
