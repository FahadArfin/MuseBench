use super::*;
use crate::history_find::js_lowercase;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Audio {
    pub(super) video: bool,
    pub(super) silent: bool,
    pub(super) fade_in: u32,
    pub(super) fade_out: u32,
    pub(super) picture_fade: Option<u32>,
}

#[derive(Clone, Debug)]
pub struct ClipEntry {
    pub id: String,
    pub kind: String,
    pub track: usize,
    pub page: usize,
    pub start: u32,
    pub duration: u32,
    pub asset: Option<String>,
    pub linked_group: Option<String>,
    pub source_in: u32,
    pub speed: f64,
    pub(super) audio: Option<Audio>,
    pub label: String,
    search: String,
}

#[derive(Clone, Debug)]
pub struct ClipIndex(Vec<ClipEntry>);

impl ClipIndex {
    pub fn entries(&self) -> &[ClipEntry] {
        &self.0
    }
    pub(super) fn read(data: &Value, assets: &[Asset]) -> Option<Self> {
        let names: HashMap<_, _> = assets
            .iter()
            .map(|a| (a.reference.id.as_str(), a.name.as_str()))
            .collect();
        let tb = data["timebase"].as_u64()? as f64;
        let mut entries = Vec::new();
        for (track_index, track) in data["tracks"].as_array()?.iter().enumerate() {
            let track_name = track["name"].as_str()?;
            for clip in track["clips"].as_array()? {
                let id = clip["id"].as_str()?;
                let start = u32::try_from(clip["start"].as_u64()?).ok()?;
                let text = clip["text"].as_str().unwrap_or("");
                let asset = clip["assetId"]
                    .as_str()
                    .and_then(|id| names.get(id))
                    .copied()
                    .unwrap_or("");
                let seconds = f64::from(start) / tb;
                // Exact binary halfway values for hundredths are odd multiples of 1/8.
                // JavaScript toFixed rounds these upward, including 0.125 -> 0.13.
                let eighths = seconds * 8.0;
                let timestamp = if eighths.fract() == 0.0 && eighths as u64 % 2 == 1 {
                    format!("{:.2}", (seconds * 100.0).round() / 100.0)
                } else {
                    format!("{seconds:.2}")
                };
                let name = if !text.is_empty() {
                    text
                } else if !asset.is_empty() {
                    asset
                } else {
                    id
                };
                let short: String = name.chars().take(90).collect();
                entries.push(ClipEntry {
                    id: id.into(),
                    kind: clip["kind"].as_str()?.into(),
                    track: track_index,
                    page: entries.len() / 10,
                    start,
                    duration: clip["duration"].as_u64()?.try_into().ok()?,
                    asset: clip["assetId"].as_str().map(str::to_owned),
                    linked_group: clip["linkedGroupId"].as_str().map(str::to_owned),
                    source_in: clip["sourceIn"].as_u64()?.try_into().ok()?,
                    speed: clip["speed"].as_f64()?,
                    audio: if matches!(clip["kind"].as_str(), Some("audio" | "video")) {
                        Some(Audio {
                            video: clip["kind"] == "video",
                            silent: clip["audio"]["muted"].as_bool()? || clip["audio"]["gain"].as_f64()? == 0.,
                            fade_in: clip["audio"]["fadeIn"].as_u64()?.try_into().ok()?,
                            fade_out: clip["audio"]["fadeOut"].as_u64()?.try_into().ok()?,
                            picture_fade: if clip["transition"]["type"] == "crossfade" {
                                Some(clip["transition"]["duration"].as_u64()?.try_into().ok()?)
                            } else { None },
                        })
                    } else { None },
                    label: format!("{track_name} · {timestamp} s · {short}"),
                    search: js_lowercase(&format!("{id} {text} {asset} {track_name} {timestamp}")),
                });
            }
        }
        Some(Self(entries))
    }
    pub fn find<'a>(&'a self, query: &str) -> Vec<&'a ClipEntry> {
        self.search_page(query, 0).0
    }
    /// Keep the rendered result set bounded while retaining access to later
    /// matches. The final page is clamped after a deletion or track rename.
    pub fn search_page(&self, query: &str, page: usize) -> (Vec<&ClipEntry>, usize, usize) {
        if query.trim().is_empty() { return (Vec::new(), 0, 0); }
        let q = js_lowercase(query);
        let matches = || self.0.iter().filter(|entry| entry.search.contains(&q));
        let count = matches().count();
        let first = page.min(count.saturating_sub(1) / 30) * 30;
        (matches().skip(first).take(30).collect(), first, count)
    }
}
