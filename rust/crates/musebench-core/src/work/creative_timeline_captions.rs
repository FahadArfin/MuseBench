//! Caption timing covers the entire saved video, including other inspector pages.
use super::{Change, Timeline, Value, WorkContext};
use crate::work::{captions, json::js_round};
use serde_json::json;
use std::sync::Arc;
use std::collections::{BTreeMap, BTreeSet};
#[path = "creative_caption_replace.rs"]
mod replace;
pub use replace::{CaptionReplacement, CaptionSearch};

#[derive(Clone, Debug)]
pub struct CaptionTimes {
    search: Option<CaptionSearch>,
    ranges: Arc<[(u32, u32)]>,
    starts: Arc<[u32]>,
    styles: Arc<BTreeMap<String, (usize, Appearance)>>,
    first: u32,
    last: u32,
}

// Keep only the five formatting fields for cross-page comparisons. Copy the
// original JSON style at save time so a fractional inset or alpha is never
// rounded through the inspector's display values.
#[derive(Debug, PartialEq)]
struct Appearance {
    size: f64,
    safe: f64,
    position: String,
    color: String,
    background: String,
}

impl Appearance {
    fn read(style: &Value) -> Option<Self> {
        Some(Self {
            size: style["fontSize"].as_f64()?,
            safe: style["safeArea"].as_f64()?,
            position: style["position"].as_str()?.into(),
            color: style["color"].as_str()?.into(),
            background: style["background"].as_str()?.into(),
        })
    }
}

#[derive(Debug)]
pub struct CaptionStyleCopy {
    item: String,
    revision: u64,
    source: String,
    targets: BTreeSet<String>,
    before: Arc<BTreeMap<String, (usize, Appearance)>>,
}

impl Timeline {
    /// The first selection supplies the style. Only the explicitly named
    /// recipients are targeted unless the user chooses the all-pages action.
    pub fn copy_caption_style(&self, selected: &[String], all_pages: bool) -> Option<Change> {
        let (item, revision) = self.saved.as_ref()?;
        let (source, others) = selected.split_first()?;
        let before = &self.captions.styles;
        let (_, style) = before.get(source)?;
        let targets = if all_pages {
            if !others.is_empty() { return None; }
            before.iter().filter(|(_, (_, s))| s != style).map(|(id, _)| id.clone()).collect()
        } else {
            if others.len() >= before.len() { return None; }
            let mut ids = BTreeSet::new();
            for id in others {
                if id == source || !ids.insert(id.clone()) { return None; }
                before.get(id)?;
            }
            ids.retain(|id| before.get(id).is_some_and(|(_, s)| s != style));
            ids
        };
        if targets.is_empty() { return None; }
        Some(Change::CopyCaptionStyle(CaptionStyleCopy {
            item: item.clone(), revision: *revision, source: source.clone(),
            targets, before: before.clone(),
        }))
    }

    pub fn caption_styles_differ(&self, selected: &[String], all_pages: bool) -> bool {
        let Some((source, others)) = selected.split_first() else { return false; };
        let styles = &self.captions.styles;
        let Some((_, first)) = styles.get(source) else { return false; };
        if all_pages {
            others.is_empty() && styles.values().any(|(_, style)| style != first)
        } else {
            others.iter().any(|id| styles.get(id).is_some_and(|(_, style)| style != first))
        }
    }
}

impl CaptionStyleCopy {
    pub(super) fn permitted(&self, timeline: &Timeline) -> bool {
        timeline.saved.as_ref().is_some_and(|(id, rev)| *id == self.item && *rev == self.revision)
            && (Arc::ptr_eq(&self.before, &timeline.captions.styles)
                || self.before == timeline.captions.styles)
    }

    pub(super) fn apply(&self, doc: &mut Value) -> Option<()> {
        if doc["id"] != self.item || doc["revision"].as_u64()? != self.revision
            || CaptionTimes::read(&doc["data"])?.styles != self.before { return None; }
        let mut cues = doc["data"]["captions"].clone();
        let list = cues.as_array_mut()?;
        let style = list.iter().find(|cue| cue["id"] == self.source)?["style"].clone();
        let mut changed = 0;
        for cue in list {
            if self.targets.contains(cue["id"].as_str()?) {
                cue["style"] = style.clone();
                changed += 1;
            }
        }
        if changed == 0 || changed != self.targets.len() { return None; }
        doc["data"]["captions"] = super::video::validate_captions(&cues).ok()?;
        Some(())
    }
}

#[cfg(test)]
#[test]
fn indexed_caption_navigation_preserves_order_and_identity() {
    let width = super::super::PAGE;
    let cue = |id: usize, tick: u32| json!({
        "id":format!("cue-{id}"),"start":tick,"end":tick+5,
        "style":{"fontSize":32,"safeArea":0.1,"position":"bottom","color":"#ffffff","background":"#000000"}
    });
    let mut cues = (0..width*3).map(|i| cue(i, if i == 0 { 3 } else { 20 })).collect::<Vec<_>>();
    let before = CaptionTimes::read(&json!({"captions":cues})).unwrap();
    assert_eq!(before.page_count(), 3);
    cues.push(cue(width*3, 3));
    let after = CaptionTimes::read(&json!({"captions":cues})).unwrap();
    let id = after.inserted_since(&before).unwrap();
    assert_eq!(after.page_count(), 4);
    assert_eq!(after.page_of(&id), Some(3));
    assert_eq!(after.active_at(4, 0), (2, Some(3)));
    assert_eq!(after.active_at(4, 3), (2, Some(0)));
    assert_eq!(after.active_at(8, 3), (0, None));
    cues[0] = cue(width*4, 3);
    let different = CaptionTimes::read(&json!({"captions":cues})).unwrap();
    assert!(different.inserted_since(&before).is_none());
}

#[cfg(test)]
#[test]
fn caption_index_rejects_more_than_document_limit() {
    let mut cues = (0..10_000).map(|id| json!({"id":format!("cue-{id}"), "start":0, "end":1,
        "style":{"fontSize":32,"safeArea":0.1,"position":"bottom","color":"#ffffff","background":"#000000"}})).collect::<Vec<_>>();
    assert!(CaptionTimes::read(&json!({"captions":cues})).is_some());
    cues.push(json!({"id":"cue-extra", "start":0, "end":1,
        "style":{"fontSize":32,"safeArea":0.1,"position":"bottom","color":"#ffffff","background":"#000000"}}));
    assert!(CaptionTimes::read(&json!({"captions":cues})).is_none());
}

impl CaptionTimes {
    pub(super) fn for_document(doc: &Value) -> Option<Self> {
        let mut times = Self::read(&doc["data"])?;
        if !times.ranges.is_empty() {
            times.search = CaptionSearch::read(doc);
        }
        Some(times)
    }

    pub fn search(&self) -> Option<&CaptionSearch> {
        self.search.as_ref()
    }

    pub(super) fn read(data: &Value) -> Option<Self> {
        let cues = data["captions"].as_array()?;
        // Match the saved video contract before allocating the navigation index.
        if cues.len() > 10_000 { return None; }
        let mut first = u32::MAX;
        let mut last = 0;
        let mut ranges = Vec::with_capacity(cues.len());
        let mut styles = BTreeMap::new();
        for (pos, cue) in cues.iter().enumerate() {
            let id = cue["id"].as_str()?.to_owned();
            let entry = (pos / super::super::PAGE, Appearance::read(&cue["style"])?);
            if styles.insert(id, entry).is_some() { return None; }
            let start = u32::try_from(cue["start"].as_u64()?).ok()?;
            let end = u32::try_from(cue["end"].as_u64()?).ok()?;
            if start >= end || end > i32::MAX as u32 { return None; }
            first = first.min(start);
            last = last.max(end);
            ranges.push((start, end));
        }
        // Captions retain insertion order on disk. Keep a separate index for
        // playback so simultaneous or out-of-order cues cannot stall a seek.
        let mut starts = ranges.iter().map(|&(start, _)| start).collect::<Vec<_>>();
        starts.sort_unstable();
        starts.dedup();
        Some(Self { search: None, ranges: ranges.into(), starts: starts.into(), styles: Arc::new(styles), first, last })
    }

    pub fn page_count(&self) -> usize {
        self.ranges.len().div_ceil(super::super::PAGE)
    }

    /// A successful add or split introduces exactly one new cue. Never infer
    /// its identity from the displayed time or insertion order.
    pub fn inserted_since(&self, before: &Self) -> Option<String> {
        if self.styles.len() != before.styles.len().checked_add(1)? { return None; }
        let mut added = self.styles.keys().filter(|id| !before.styles.contains_key(*id));
        let first = added.next()?;
        added.next().is_none().then(|| first.clone())
    }

    pub fn page_of(&self, id: &str) -> Option<usize> {
        self.styles.get(id).map(|(page, _)| *page)
    }

    pub fn adjacent_start(&self, tick: u32, forward: bool) -> Option<u32> {
        let index = if forward {
            self.starts.partition_point(|start| *start <= tick)
        } else {
            self.starts.partition_point(|start| *start < tick).checked_sub(1)?
        };
        self.starts.get(index).copied()
    }

    /// A held caption can overlap the next cue. When seeking to a new start,
    /// show a page containing the onset itself. Prefer the open page on ties.
    pub fn page_starting_at(&self, tick: u32, current_page: usize) -> Option<usize> {
        let mut first = None;
        for (pos, &(start, _)) in self.ranges.iter().enumerate() {
            if start != tick { continue; }
            let page = pos / super::super::PAGE;
            if page == current_page { return Some(page); }
            first.get_or_insert(page);
        }
        first
    }

    pub fn span(&self) -> Option<(usize, u32, u32)> {
        (!self.ranges.is_empty()).then_some((self.ranges.len(), self.first, self.last))
    }

    pub fn can_add(&self) -> bool {
        self.ranges.len() < 10_000
    }

    /// Overlaps stay independently editable. Use original cue order for navigation.
    pub fn active_at(&self, tick: u32, current_page: usize) -> (usize, Option<usize>) {
        let mut first = None;
        let mut next = None;
        let mut count = 0;
        for (pos, &(start, end)) in self.ranges.iter().enumerate() {
            if start <= tick && tick < end {
                let page = pos / super::super::PAGE;
                first.get_or_insert(page);
                if page > current_page { next.get_or_insert(page); }
                count += 1;
            }
        }
        (count, next.or(first).filter(|p| *p != current_page))
    }

    pub(super) fn allows(&self, ticks: i32) -> bool {
        ticks != 0 && !self.ranges.is_empty()
            && i64::from(self.first) + i64::from(ticks) >= 0
            && i64::from(self.last) + i64::from(ticks) <= i64::from(i32::MAX)
    }

    pub fn offset(&self, seconds: f64, timebase: u64) -> Option<Change> {
        // Math.round(-1.5) is -1. Rust's f64::round would shift an extra tick.
        let ticks = js_round(seconds * timebase as f64);
        if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&ticks) { return None; }
        let ticks = ticks as i32;
        self.allows(ticks).then_some(Change::OffsetCaptions { ticks })
    }
}

pub(super) fn shifted(data: &Value, ticks: i32, ctx: &mut WorkContext) -> Option<Value> {
    if !CaptionTimes::read(data)?.allows(ticks) { return None; }
    let operation = json!({"type":"offset", "ticks":ticks});
    let mut result = captions::apply(&data["captions"], Some(&operation), ctx).ok()?;
    // The shared operation uses JavaScript numeric addition. Restore the integer
    // representation required by the native reader and canonical saved snapshot.
    for cue in result.as_array_mut()? {
        for key in ["start", "end"] {
            cue[key] = json!(cue[key].as_f64()? as u32);
        }
    }
    Some(result)
}
