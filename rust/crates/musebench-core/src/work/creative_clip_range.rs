//! Frame navigation and marked edits. Split, source timing, fades, grouping
//! and ripple are delegated to the same operations as the original editor.
use super::*;
use super::index::ClipEntry;

fn fits_source(clip: &ClipEntry, left: u32, keep: u32) -> bool {
    let source = (f64::from(clip.source_in) + f64::from(left) * clip.speed).round();
    source + f64::from(keep) * clip.speed <= f64::from(i32::MAX)
}

impl Timeline {
    /// Predict the selected clip's new length using the exact source interval
    /// and frame rounding used by the saved speed operation.
    pub fn retimed_duration(&self, clip: &Clip, speed: f64, tb: u64) -> Option<u32> {
        if !(0.25..=4.).contains(&speed) || tb == 0 { return None; }
        let mut selected = None;
        for entry in self.group(&clip.id)? {
            let length = video::frame_time(f64::from(entry.duration) * entry.speed / speed,
                tb as f64, f64::from(self.frame_rate.0), f64::from(self.frame_rate.1)).max(1.);
            if length + f64::from(entry.start) > f64::from(i32::MAX)
                || length * speed + f64::from(entry.source_in) > f64::from(i32::MAX) {
                return None;
            }
            if entry.id == clip.id { selected = Some(length as u32); }
        }
        selected
    }

    /// Stretch the original source interval to a requested length without
    /// trimming either edge. Linked clips and ripple use the usual speed edit.
    pub fn speed_for_duration(&self, id: &str, length: u32, tb: u64, ripple: bool) -> Option<Edit> {
        let c = self.clip(id)?;
        if !matches!(c.kind.as_str(), "video" | "audio") || length == 0 || length == c.duration {
            return None;
        }
        let speed = f64::from(c.duration) * c.speed / f64::from(length);
        if self.retimed_duration(c, speed, tb)? != length { return None; }
        Some(Edit::Speed { speed, ripple })
    }

    pub fn frame_at(&self, tick: u32, tb: u64) -> u32 {
        // The legacy navigation API returns zero for an invalid clock and
        // saturates at u32::MAX for a rounded time outside its storage width.
        if tb == 0 || self.frame_rate.0 == 0 || self.frame_rate.1 == 0 { return 0; }
        let rounded = video::frame_time(f64::from(tick), tb as f64, f64::from(self.frame_rate.0),
            f64::from(self.frame_rate.1));
        if !rounded.is_finite() || rounded <= 0.0 { 0 }
        else if rounded >= f64::from(u32::MAX) { u32::MAX }
        else { rounded as u32 }
    }

    pub fn adjacent_frame(&self, tick: u32, tb: u64, forward: bool) -> Option<u32> {
        self.adjacent_edit_frame(tick, tb, forward).filter(|&next| next <= self.end)
    }

    /// Moving a clip can extend a project. Use the same absolute frame grid
    /// as the playhead, but enforce the storage bound instead of the old end.
    pub fn adjacent_edit_frame(&self, tick: u32, tb: u64, forward: bool) -> Option<u32> {
        // Calculate from an absolute frame number. Repeatedly adding the rounded
        // frame length drifts on fractional frame rates.
        let unit = u128::from(tb) * u128::from(self.frame_rate.1);
        let fps = u128::from(self.frame_rate.0);
        if unit == 0 || fps == 0 { return None; }
        let number = (u128::from(tick) * fps + unit / 2) / unit;
        let time = |n: u128| u32::try_from((n * unit + fps / 2) / fps).ok();
        let at = time(number)?;
        let next = if forward {
            if at > tick { at } else { time(number + 1)? }
        } else if at < tick { at } else { time(number.checked_sub(1)?)? };
        (next <= i32::MAX as u32 && next != tick).then_some(next)
    }

    pub fn adjacent_cut(&self, tick: u32, forward: bool) -> Option<u32> {
        let edges = self.index.entries().iter()
            .flat_map(|c| [c.start, c.start.saturating_add(c.duration)])
            .chain([0, self.end]);
        if forward { edges.filter(|t| *t > tick).min() }
        else { edges.filter(|t| *t < tick).max() }
    }

    fn group<'a>(&'a self, id: &str) -> Option<impl Iterator<Item = &'a ClipEntry>> {
        let selected = self.index.entries().iter().find(|c| c.id == id)?;
        Some(self.index.entries().iter().filter(move |c| {
            c.id == selected.id || selected.linked_group.is_some() && c.linked_group == selected.linked_group
        }))
    }

    pub fn group_editable(&self, id: &str) -> bool {
        self.group(id).is_some_and(|mut linked| linked.all(|c| {
            self.tracks.get(c.track).is_some_and(|t| !t.locked)
        }))
    }

    /// Match the saved move operation, including frame rounding before
    /// applying the selected clip's delta to linked clips on other pages.
    pub fn move_target(&self, id: &str, at: u32, track: &str, tb: u64) -> Option<u32> {
        let selected = self.index.entries().iter().find(|c| c.id == id)?;
        if tb == 0 || at > i32::MAX as u32 || !self.track(track)?.accepts(&selected.kind) {
            return None;
        }
        let start = self.frame_at(at, tb);
        let delta = i64::from(start) - i64::from(selected.start);
        if (at == selected.start || delta == 0) && self.tracks.get(selected.track)?.id == track {
            return None;
        }
        self.group(id)?.all(|clip| {
            let new_start = i64::from(clip.start) + delta;
            self.tracks.get(clip.track).is_some_and(|track| !track.locked) && new_start >= 0
                && new_start + i64::from(clip.duration) <= i64::from(i32::MAX)
        }).then_some(start)
    }

    /// A trim removes the same number of ticks at each edge of every
    /// linked clip, even when those clips have different starts or speeds.
    pub fn trim_target(&self, id: &str, start: u32, end: u32, tb: u64) -> Option<(u32, u32)> {
        let selected = self.index.entries().iter().find(|c| c.id == id)?;
        let old_end = selected.start.checked_add(selected.duration)?;
        if tb == 0 || start < selected.start || end > old_end || start >= end
            || (start == selected.start && end == old_end)
        {
            return None;
        }
        let (start, end) = (self.frame_at(start, tb), self.frame_at(end, tb));
        let left = start.checked_sub(selected.start)?;
        let right = old_end.checked_sub(end)?;
        if start >= end || (left == 0 && right == 0) { return None; }
        let removed = left + right;
        self.group(id)?.all(|clip| {
            if self.tracks.get(clip.track).is_none_or(|track| track.locked)
                || clip.duration <= removed { return false; }
            fits_source(clip, left, clip.duration - removed)
        }).then_some((start, end))
    }

    // Both operations derive companion IDs from a native UUID. Count the
    // intermediate splits too, before a marked cut removes its middle piece.
    fn can_expand_group(&self, id: &str, copies: usize, separator: &str) -> bool {
        const UUID_LEN: usize = 36;
        let Some(group) = self.group(id) else { return false; };
        let mut available = video::MAX_CLIPS.saturating_sub(self.index.entries().len());
        for clip in group {
            if available < copies { return false; }
            available -= copies;
            if let Some(link) = &clip.linked_group {
                if link.encode_utf16().count() + separator.len() + UUID_LEN > video::MAX_VIDEO_ID
                    || (clip.id != id && UUID_LEN + 1 + clip.id.encode_utf16().count() > video::MAX_VIDEO_ID)
                {
                    return false;
                }
            }
        }
        true
    }

    pub(super) fn can_duplicate(&self, id: &str) -> bool {
        self.can_expand_group(id, 1, ":copy:") && self.group(id).is_some_and(|mut group| {
            group.all(|clip| clip.duration <= (i32::MAX as u32).saturating_sub(clip.start) / 2)
        })
    }

    pub fn can_split(&self, id: &str, tick: u32, tb: u64) -> bool {
        let at = self.frame_at(tick, tb);
        self.group_editable(id) && self.can_expand_group(id, 1, ":split:")
            && self.group(id).is_some_and(|mut linked| {
            linked.all(|c| {
                let end = c.start.saturating_add(c.duration);
                at > c.start && at < end && fits_source(c, at - c.start, end - at)
            })
        })
    }

    pub fn can_remove_range(&self, id: &str, start: u32, end: u32, tb: u64) -> bool {
        let Some(c) = self.clip(id) else { return false; };
        let last = c.start.saturating_add(c.duration);
        if !self.group_editable(id) || start >= end || start < c.start || end > last
            || start == c.start && end == last { return false; }
        if start != c.start && self.frame_at(start, tb) != start
            || end != last && self.frame_at(end, tb) != end { return false; }
        let cuts = usize::from(start != c.start) + usize::from(end != last);
        if !self.can_expand_group(id, cuts, ":split:") { return false; }
        self.group(id).is_some_and(|mut linked| linked.all(|other| {
            let other_end = other.start.saturating_add(other.duration);
            start >= other.start && end <= other_end
                && (start == c.start) == (start == other.start)
                && (end == last) == (end == other_end)
                && (end == last || fits_source(other, end - other.start, other_end - end))
                && (start == c.start || fits_source(other, start - other.start, end - start))
        }))
    }

    /// Slide the selected clip over empty space up to the adjacent cut. Never
    /// overlap a neighbour or conceal an existing overlap as a gap.
    pub fn close_gap(&self, id: &str, before: bool, tb: u64) -> Option<u32> {
        let c = self.index.entries().iter().find(|c| c.id == id)?;
        if !self.group_editable(id) { return None; }
        let end = c.start.checked_add(c.duration)?;
        let others = self.index.entries().iter().filter(|n| n.track == c.track && n.id != id);
        if others.clone().any(|n| n.start < end && n.start.saturating_add(n.duration) > c.start) {
            return None;
        }
        let target = if before {
            others.map(|n| n.start + n.duration).filter(|t| *t < c.start).max().unwrap_or(0)
        } else {
            others.map(|n| n.start).filter(|t| *t > end).min()?.checked_sub(c.duration)?
        };
        if target == c.start || self.frame_at(target, tb) != target { return None; }
        let delta = i64::from(target) - i64::from(c.start);
        let mut checked_tracks = std::collections::BTreeSet::new();
        for piece in self.group(id)? {
            // A compound edit containing several clips on the same track
            // needs an explicit move, not automatic neighbour selection.
            if !checked_tracks.insert(piece.track) { return None; }
            let at = i64::from(piece.start) + delta;
            let until = at + i64::from(piece.duration);
            if at < 0 || until > i64::from(i32::MAX) { return None; }
            let lo = i64::from(piece.start).min(at);
            let hi = i64::from(piece.start + piece.duration).max(until);
            if self.index.entries().iter().any(|n| n.track == piece.track && n.id != piece.id
                && i64::from(n.start) < hi && i64::from(n.start + n.duration) > lo) { return None; }
        }
        Some(target)
    }
}

pub(super) fn remove(
    data: &Value, id: &str, start: u32, end: u32, ripple: bool, ctx: &mut WorkContext,
) -> Option<Value> {
    // Re-read the exact reviewed clip in the authority's source data. No
    // intermediate split is visible in the document or its history.
    if data["timebase"].as_u64()? == 0 { return None; }
    let ordinal = data["tracks"].as_array()?.iter()
        .flat_map(|t| t["clips"].as_array().into_iter().flatten())
        .position(|c| c["id"] == id)?;
    let snapshot = json!({"data":data,"assets":[]});
    let view = Timeline::read(&snapshot, ordinal / 10)?;
    let clip = view.clip(id)?;
    if !view.can_remove_range(id, start, end, data["timebase"].as_u64()?) { return None; }
    let mut next = data.clone();
    let mut target = id.to_owned();
    // Cutting the end first keeps the original source clock for both sides.
    // In particular, fractional-speed clips avoid a second rounded offset.
    if end < clip.start.checked_add(clip.duration)? {
        let tail = ctx.take_id().ok()?;
        let op = json!({"type":"split","clipId":id,"tick":end,"id":tail});
        next = video::call("applyVideoOperation", &[next, op], ctx).ok()?;
    }
    if start > clip.start {
        target = ctx.take_id().ok()?;
        let op = json!({"type":"split","clipId":id,"tick":start,"id":target});
        next = video::call("applyVideoOperation", &[next, op], ctx).ok()?;
    }
    let op = json!({"type":"delete","clipId":target,"ripple":ripple});
    video::call("applyVideoOperation", &[next, op], ctx).ok()
}


#[cfg(test)]
mod nudge_tests {
    use super::*;

    fn timeline(fps: (u32, u32)) -> Timeline {
        let mut data = video::default_data();
        data["timebase"] = json!(1000);
        data["frameRate"] = json!({"numerator": fps.0, "denominator": fps.1});
        Timeline::read(&json!({"assets": [], "data": data}), 0).unwrap()
    }

    #[test]
    fn frame_at_handles_invalid_clocks_and_upper_bound() {
        let mut t = timeline((30, 1));
        assert_eq!(t.frame_at(0, 1000), 0);
        assert_eq!(t.frame_at(17, 1000), 33);
        assert_eq!(t.frame_at(17, 0), 0);
        t.frame_rate = (1, 1);
        assert_eq!(t.frame_at(u32::MAX, 10), u32::MAX);
        t.frame_rate = (0, 1);
        assert_eq!(t.frame_at(17, 1000), 0);
        t.frame_rate = (30, 0);
        assert_eq!(t.frame_at(17, 1000), 0);
    }

    #[test]
    fn timeline_nudge_off_grid_uses_the_immediately_adjacent_frame() {
        let mut t = timeline((30, 1));
        t.end = 67;
        // Adding a rounded 33 ticks to 17 gives 50, which snaps to 67
        // and skips the real adjacent boundary at 33.
        assert_eq!(t.adjacent_edit_frame(17, 1000, true), Some(33));
        assert_eq!(t.adjacent_edit_frame(49, 1000, false), Some(33));
        assert_eq!(t.adjacent_frame(67, 1000, true), None);
        assert_eq!(t.adjacent_edit_frame(67, 1000, true), Some(100));
        assert_eq!(t.adjacent_edit_frame(0, 1000, false), None);
        assert_eq!(t.adjacent_edit_frame(i32::MAX as u32, 1000, true), None);
        assert_eq!(t.adjacent_edit_frame(17, 0, true), None);
    }

    #[test]
    fn timeline_nudge_fractional_rate_round_trips_without_drift() {
        let t = timeline((30000, 1001));
        let mut at = 0;
        for _ in 0..300 {
            let next = t.adjacent_edit_frame(at, 1000, true).unwrap();
            assert_eq!(t.frame_at(next, 1000), next);
            assert_eq!(t.adjacent_edit_frame(next, 1000, false), Some(at));
            at = next;
        }
        assert_eq!(at, 10010);
    }
}
