//! Join two overlapping sound clips using the existing project fade fields.
//! No synthetic tracks, new source files or new saved effect type are needed.
use super::{Timeline, index::{Audio, ClipEntry}, video};
use crate::work::ValidationContext;
use serde_json::{Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FadeMode {
    Audio,
    AudioAndPicture,
    RemoveAudio,
    RemoveBoth,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Side {
    position: usize,
    track: String,
    clip: String,
    linked: Option<String>,
    start: u32,
    end: u32,
    audio: Audio,
    quiet: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioPair {
    left: Side,
    right: Side,
    locked: bool,
}

fn crosses(a: &ClipEntry, b: &ClipEntry) -> bool {
    let a_end = a.start.saturating_add(a.duration);
    let b_end = b.start.saturating_add(b.duration);
    a.audio.is_some() && b.audio.is_some()
        && a.start < b.start && b.start < a_end && a_end < b_end
}

impl Timeline {
    /// Return only index positions for the chooser. Materialize the reviewed
    /// pair and inspect its linked track locks only for the visible choice.
    pub fn audio_overlaps(&self, selected: &str) -> Vec<(usize, usize)> {
        let entries = self.index.entries();
        let Some(i) = entries.iter().position(|c| c.id == selected && c.audio.is_some()) else {
            return Vec::new();
        };
        let clip = &entries[i];
        let mut pairs = Vec::new();
        for (j, other) in entries.iter().enumerate() {
            if crosses(clip, other) { pairs.push((i, j)); }
            else if crosses(other, clip) { pairs.push((j, i)); }
        }
        pairs.sort_unstable_by_key(|&(a, b)| {
            (entries[a].track != entries[b].track, entries[b].start, a, b)
        });
        pairs
    }

    pub fn audio_pair(&self, outgoing: usize, incoming: usize) -> Option<AudioPair> {
        let entries = self.index.entries();
        if !crosses(entries.get(outgoing)?, entries.get(incoming)?) { return None; }
        let side = |position: usize| {
            let c = entries.get(position)?;
            let track = self.tracks.get(c.track)?;
            let audio = c.audio?;
            Some(Side {
                position,
                track: track.id.clone(),
                clip: c.id.clone(),
                linked: c.linked_group.clone(),
                start: c.start,
                end: c.start.checked_add(c.duration)?,
                audio,
                quiet: audio.silent || track.muted || track.gain == 0.,
            })
        };
        let left = side(outgoing)?;
        let right = side(incoming)?;
        let locked = !self.group_editable(&left.clip) || !self.group_editable(&right.clip);
        Some(AudioPair { left, right, locked })
    }
}

impl AudioPair {
    pub fn start(&self) -> u32 { self.right.start }
    pub fn end(&self) -> u32 { self.left.end }
    pub fn duration(&self) -> u32 { self.end() - self.start() }
    pub fn locked(&self) -> bool { self.locked }
    pub fn quiet(&self) -> bool { self.left.quiet || self.right.quiet }
    pub fn current_fades(&self) -> (u32, u32) {
        (self.left.audio.fade_out, self.right.audio.fade_in)
    }
    pub fn can_blend_picture(&self) -> bool {
        // The renderer draws later entries over earlier ones. Fading an
        // incoming layer underneath an opaque outgoing layer cannot dissolve it.
        self.left.audio.video && self.right.audio.video && self.left.position < self.right.position
    }
    pub fn enabled(&self, mode: FadeMode) -> bool {
        if self.locked { return false; }
        let length = self.duration();
        let joined = self.current_fades() == (length, length);
        let picture = self.right.audio.picture_fade == Some(length);
        match mode {
            FadeMode::Audio => !joined,
            FadeMode::AudioAndPicture => self.can_blend_picture() && !(joined && picture),
            FadeMode::RemoveAudio => joined,
            FadeMode::RemoveBoth => self.can_blend_picture() && joined && picture,
        }
    }

    pub(super) fn permitted(&self, timeline: &Timeline, mode: FadeMode) -> bool {
        self.enabled(mode)
            && timeline.audio_pair(self.left.position, self.right.position).as_ref() == Some(self)
    }

    pub(super) fn apply(&self, doc: &Value, mode: FadeMode) -> Option<Value> {
        if !self.permitted(&Timeline::read(doc, 0)?, mode) { return None; }
        let removing = matches!(mode, FadeMode::RemoveAudio | FadeMode::RemoveBoth);
        let length = if removing { 0 } else { self.duration() };
        let mut data = doc["data"].clone();
        for (side, edge) in [(&self.left, "fadeOut"), (&self.right, "fadeIn")] {
            let track = data["tracks"].as_array_mut()?.iter_mut()
                .find(|t| t["id"] == side.track && t["locked"] == false)?;
            let clip = track["clips"].as_array_mut()?.iter_mut().find(|c| c["id"] == side.clip)?;
            clip["audio"][edge] = json!(length);
            if edge == "fadeIn" && matches!(mode, FadeMode::AudioAndPicture | FadeMode::RemoveBoth) {
                clip["transition"] = json!({
                    "type": if removing { "cut" } else { "crossfade" },
                    "duration": length,
                });
            }
        }
        // Neither side of the edit enters history unless the entire pair is valid.
        video::validate(&data, &mut ValidationContext::default()).ok()
    }
}
