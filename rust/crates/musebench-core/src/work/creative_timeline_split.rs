//! A playhead cut uses the full saved clip index, including clips on other
//! inspector pages. A linked group always contributes either all its clips or none.
use super::{index::ClipEntry, video, Change, Timeline};
use crate::work::{
    json::{check_json_budget, js_json_utf8_len, js_stringify},
    limits::MAX_DOCUMENT_BYTES,
    ValidationContext,
};
use serde_json::Value;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Default)]
pub struct SplitSummary {
    pub frame: u32,
    pub clips: usize,
    pub tracks: usize,
    pub skipped: usize,
    pub exceeds_limit: bool,
    pub exceeds_link_limit: bool,
    groups: usize,
}

impl SplitSummary {
    pub fn available(&self) -> bool {
        self.clips > 0 && !self.exceeds_limit && !self.exceeds_link_limit
    }
}

#[derive(Debug, PartialEq)]
struct Target {
    id: String,
    track: usize,
    start: u32,
    duration: u32,
    source_in: u32,
    speed: f64,
    linked_group: Option<String>,
    slot: usize,
    primary: bool,
}

#[derive(Debug, PartialEq)]
pub struct SplitAll {
    tick: u32,
    frame: u32,
    timebase: u64,
    targets: Vec<Target>,
    groups: usize,
}

impl Timeline {
    fn plan_split(
        &self, tick: u32, tb: u64, mut visit: impl FnMut(&ClipEntry, usize, bool),
    ) -> SplitSummary {
        let mut summary = SplitSummary::default();
        if tb == 0 || tick > self.end { return summary; }
        let frame = self.frame_at(tick, tb);
        summary.frame = frame;
        if frame == 0 || frame >= self.end { return summary; }
        let clips = self.index.entries();
        let inside = |c: &ClipEntry| c.start < frame && frame < c.start.saturating_add(c.duration);
        let locked = |c: &ClipEntry| self.tracks.get(c.track).is_none_or(|t| t.locked);
        // An offset companion may be on a different track or outside this cut.
        // Discover blocked groups before counting or allocating any new IDs.
        let blocked: HashSet<&str> = clips.iter()
            .filter(|c| !inside(c) || locked(c))
            .filter_map(|c| c.linked_group.as_deref())
            .collect();
        let mut slots = HashMap::new();
        let mut last_track = None;
        for c in clips.iter().filter(|c| inside(c)) {
            if locked(c) || c.linked_group.as_deref().is_some_and(|id| blocked.contains(id)) {
                summary.skipped += 1;
                continue;
            }
            // The first member receives the fresh ID. Other members derive
            // theirs from the same ID exactly as in the original split operation.
            let slot = match c.linked_group.as_deref() {
                Some(id) => *slots.entry(id).or_insert(summary.groups),
                None => summary.groups,
            };
            let primary = slot == summary.groups;
            // Native saves allocate canonical 36-character UUIDs. A repeatedly
            // split linked group can reach the original schema's ID limit.
            const UUID_LEN: usize = 36;
            if let Some(link) = &c.linked_group {
                summary.exceeds_link_limit |=
                    link.encode_utf16().count() + ":split:".len() + UUID_LEN > video::MAX_VIDEO_ID
                    || (!primary && UUID_LEN + 1 + c.id.encode_utf16().count() > video::MAX_VIDEO_ID);
            }
            if primary { summary.groups += 1; }
            if last_track != Some(c.track) {
                summary.tracks += 1;
                last_track = Some(c.track);
            }
            summary.clips += 1;
            visit(c, slot, primary);
        }
        summary.exceeds_limit = summary.clips > video::MAX_CLIPS.saturating_sub(clips.len());
        summary
    }

    pub fn split_summary(&self, tick: u32, tb: u64) -> SplitSummary {
        self.plan_split(tick, tb, |_, _, _| {})
    }

    pub fn split_all(&self, tick: u32, tb: u64) -> Option<Change> {
        let mut targets = Vec::new();
        let summary = self.plan_split(tick, tb, |c, slot, primary| {
            targets.push(Target {
                id: c.id.clone(), track: c.track, start: c.start, duration: c.duration,
                source_in: c.source_in, speed: c.speed, linked_group: c.linked_group.clone(),
                slot, primary,
            });
        });
        summary.available().then_some(Change::SplitAll(SplitAll {
            tick, frame: summary.frame, timebase: tb, targets, groups: summary.groups,
        }))
    }
}

impl SplitAll {
    /// Resolve the right side only from the newly confirmed clip index. The
    /// authority owns the fresh IDs. Re-selecting the right clip also restores
    /// the exact cut time when its inspector page is opened.
    pub fn right_clip(&self, after: &Timeline, selected: Option<&str>) -> Option<String> {
        let entries = after.index.entries();
        let previous = selected.and_then(|id| entries.iter().find(|e| e.id == id));
        let target = previous.and_then(|c| self.targets.iter().find(|t| t.id == c.id)
            .or_else(|| self.targets.iter().find(|t| t.track == c.track)))
            .or_else(|| self.targets.first())?;
        let pair = entries.windows(2).find(|pair| pair[0].id == target.id)?;
        let (left, right) = (&pair[0], &pair[1]);
        (left.track == target.track && right.track == target.track
            && left.start == target.start && left.start.checked_add(left.duration)? == self.frame
            && right.start == self.frame
            && right.duration.checked_add(left.duration)? == target.duration)
            .then(|| right.id.clone())
    }

    pub(super) fn id_count(&self) -> usize {
        self.groups
    }

    pub(super) fn permitted(&self, view: &Timeline, tb: u64) -> bool {
        matches!(view.split_all(self.tick, tb), Some(Change::SplitAll(plan)) if &plan == self)
    }

    pub(super) fn apply(&self, doc: &Value, ids: Vec<String>) -> Option<Value> {
        if ids.len() != self.groups || ids.iter().any(|id| {
            id.is_empty() || id.encode_utf16().count() > video::MAX_VIDEO_ID
        }) {
            return None;
        }
        let data = &doc["data"];
        let mut remaining = MAX_DOCUMENT_BYTES.checked_sub(js_json_utf8_len(doc).ok()?)?;
        let mut next = video::validate(data, &mut ValidationContext::default()).ok()?;
        if !self.permitted(&Timeline::read(doc, 0)?, data["timebase"].as_u64()?) {
            return None;
        }

        let ids: Vec<Value> = ids.into_iter().map(Value::String).collect();
        let mut links: HashSet<String> = data["tracks"].as_array()?.iter()
            .flat_map(|track| track["clips"].as_array().into_iter().flatten())
            .filter_map(|c| c["linkedGroupId"].as_str().map(str::to_owned))
            .collect();
        // Rebuild each track in saved order, once. Keep the original document
        // untouched until every cut, generated ID and size check has succeeded.
        let mut targets = self.targets.as_slice();
        for (track_index, track) in next["tracks"].as_array_mut()?.iter_mut().enumerate() {
            let extra = targets.iter().take_while(|target| target.track == track_index).count();
            if extra == 0 { continue; }
            if track["locked"] != false { return None; }
            let clips = track["clips"].as_array_mut()?;
            let mut out = Vec::new();
            out.try_reserve_exact(clips.len().checked_add(extra)?).ok()?;
            let (cuts, rest) = targets.split_at(extra);
            let mut pending = cuts.iter().peekable();
            for mut left in clips.drain(..) {
                if pending.peek().is_none_or(|target| left["id"] != target.id) {
                    out.push(left);
                    continue;
                }
                let target = pending.next()?;
                let original_bytes = js_json_utf8_len(&left).ok()?;
                let right = video::split_clip(
                    &mut left, f64::from(self.frame), Some(ids.get(target.slot)?), target.primary,
                ).ok()?;
                if target.primary && right["linkedGroupId"].as_str().is_some_and(|id| !links.insert(id.to_owned())) {
                    return None;
                }
                // Charge for the two bounded clips and the separating comma.
                remaining = remaining.checked_add(original_bytes)?
                    .checked_sub(js_json_utf8_len(&left).ok()?)?
                    .checked_sub(js_json_utf8_len(&right).ok()?)?
                    .checked_sub(1)?;
                out.push(left);
                out.push(right);
            }
            if pending.next().is_some() { return None; }
            *clips = out;
            targets = rest;
        }
        if !targets.is_empty() { return None; }
        check_json_budget(&next).ok()?;
        video::validate(&next, &mut ValidationContext::default()).ok()?;
        // As for a single split, serialize JS integer-valued numbers back to
        // integer ticks for the saved document and the next inspector read.
        serde_json::from_str(&js_stringify(&next).ok()?).ok()
    }
}
