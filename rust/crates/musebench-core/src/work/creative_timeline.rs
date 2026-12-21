//! Reviewed original timeline IDs, source references and native actions for a saved video.
use super::super::super::{json::js_stringify, video, WorkContext};
use serde_json::{json, Value};
#[path="creative_clip_inspector.rs"]
pub mod inspector;
#[path="creative_clip_index.rs"]
pub mod index;
#[path="creative_clip_range.rs"]
mod range;
#[path = "creative_timeline_split.rs"]
mod split;
pub use split::{SplitAll, SplitSummary};
#[path = "creative_timeline_crossfade.rs"]
mod crossfade;
pub use crossfade::{AudioPair, FadeMode};
#[path = "creative_timeline_captions.rs"]
mod caption_times;
pub use caption_times::{CaptionReplacement, CaptionSearch, CaptionStyleCopy, CaptionTimes};
#[derive(Clone, Debug)]
pub struct Track {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub locked: bool,
    pub muted: bool,
    pub gain: f64,
}
#[derive(Clone, Debug)]
pub struct Clip {
    pub scale: f64,
    pub rotation: f64,
    pub crossfade: Option<u32>,
    pub crop:[f64;4], // left, top, right, bottom
    pub gain:f64,
    pub x:f64, pub y:f64, pub fade_in:u32, pub fade_out:u32, pub duck:Option<inspector::Duck>,
    pub id: String,
    pub track: String,
    pub kind: String,
    pub label: String,
    pub text: Option<String>,
    pub start: u32,
    pub duration: u32,
    pub source_in: u32,
    pub speed: f64,
    pub muted: bool,
    pub cover: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Reference {
    pub id: String,
    pub hash: String,
}
#[derive(Clone, Debug)]
pub struct Asset {
    pub reference: Reference,
    pub wav: bool,
    pub name: String,
    pub kind: String,
    pub duration: Option<f64>,
}
#[derive(Clone, Debug)]
pub struct Timeline {
    saved: Option<(String, u64)>,
    pub captions: CaptionTimes,
    pub size: (u32, u32),
    pub frame_rate: (u32, u32),
    pub index:std::sync::Arc<index::ClipIndex>,
    envelope_tracks:std::sync::Arc<Value>,
    pub tracks: Vec<Track>,
    pub clips: Vec<Clip>,
    pub assets: Vec<Asset>,
    pub more: bool,
    pub end: u32,
}
fn str_at(v: &Value, k: &str) -> Option<String> {
    Some(v[k].as_str()?.into())
}
fn source(a: &Value) -> Option<Asset> {
    let (kind, _) = a["mediaType"].as_str()?.split_once('/')?;
    if !matches!(kind, "image" | "video" | "audio") {
        return None;
    }
    Some(Asset {
        wav: a["mediaType"] == "audio/wav",
        reference: Reference {
            id: str_at(a, "id")?,
            hash: str_at(a, "hash")?,
        },
        kind: kind.into(),
        name: str_at(a, "name")?,
        duration: a["duration"].as_f64(),
    })
}
pub(super) fn media_assets(doc:&Value)->Option<Vec<Asset>>{
    Some(doc["assets"].as_array()?.iter().filter_map(source).collect())
}
impl Track {
    pub fn accepts(&self, kind: &str) -> bool {
        !self.locked
            && match self.kind.as_str() {
                "text" => kind == "text",
                "audio" => kind == "audio",
                _ => true,
            }
    }
}
fn has_next_page(count: usize, page: usize) -> bool {
    count.saturating_sub(page.saturating_mul(10)) > 10
}
fn checked_timeline_end(end: f64) -> Option<u32> {
    (end.is_finite() && (0.0..=f64::from(i32::MAX)).contains(&end) && end.fract() == 0.0)
        .then_some(end as u32)
}
impl Timeline {
    pub fn read(doc: &Value, page: usize) -> Option<Self> {
        let data = &doc["data"];
        let assets=media_assets(doc)?;
        let mut tracks = Vec::new();
        let mut clips = Vec::new();
        let mut count = 0;
        for t in data["tracks"].as_array()? {
            let track = Track {
                id: str_at(t, "id")?,
                name: str_at(t, "name")?,
                kind: str_at(t, "type")?,
                locked: t["locked"].as_bool()?,
                muted: t["muted"].as_bool()?,
                gain: t["gain"].as_f64()?,
            };
            for c in t["clips"].as_array()? {
                if count / 10 == page {
                    let kind = str_at(c, "kind")?;
                    let label = c["text"]
                        .as_str()
                        .or_else(|| {
                            assets
                                .iter()
                                .find(|a| c["assetId"] == a.reference.id)
                                .map(|a| a.name.as_str())
                        })
                        .unwrap_or(&kind)
                        .chars()
                        .take(80)
                        .collect();
                    clips.push(Clip {
                        scale:c["transform"]["scale"].as_f64()?,
                        rotation:c["transform"]["rotation"].as_f64()?,
                        crossfade:match c["transition"]["type"].as_str()? {
                            "crossfade"=>Some(c["transition"]["duration"].as_u64()?.try_into().ok()?),
                            _=>None,
                        },
                        id: str_at(c, "id")?,
                        track: track.id.clone(),
                        kind,
                        label,
                        text: c["text"].as_str().map(str::to_owned),
                        start: c["start"].as_u64()?.try_into().ok()?,
                        duration: c["duration"].as_u64()?.try_into().ok()?,
                        source_in: c["sourceIn"].as_u64()?.try_into().ok()?,
                        speed: c["speed"].as_f64()?,
                        gain: c["audio"]["gain"].as_f64()?,
                        muted: c["audio"]["muted"].as_bool()?,
                        crop:[c["transform"]["crop"]["left"].as_f64()?,c["transform"]["crop"]["top"].as_f64()?,
                            c["transform"]["crop"]["right"].as_f64()?,c["transform"]["crop"]["bottom"].as_f64()?],
                        x:c["transform"]["x"].as_f64()?, y:c["transform"]["y"].as_f64()?,
                        fade_in:c["audio"]["fadeIn"].as_u64()?.try_into().ok()?,fade_out:c["audio"]["fadeOut"].as_u64()?.try_into().ok()?,
                        duck:inspector::Duck::read(&c["audio"]).ok()?,
                        cover: c["transform"]["fit"] == "cover",
                    });
                }
                count += 1;
            }
            tracks.push(track);
        }
        // A sidechain can contain clips outside the current inspector page.
        let sources:std::collections::HashSet<_>=clips.iter().filter_map(|clip|clip.duck.as_ref().map(|d|d.track.as_str())).collect();
        let envelope_tracks=data["tracks"].as_array()?.iter()
            .filter(|track|track["id"].as_str().is_some_and(|id|sources.contains(id)))
            .map(|track|{
                let clips=track["clips"].as_array()?.iter()
                    .filter(|c| matches!(c["kind"].as_str(), Some("audio" | "video")))
                    .map(|c|json!({"start":c["start"],"duration":c["duration"],
                    "audio":{"gain":c["audio"]["gain"],"muted":c["audio"]["muted"]}})).collect::<Vec<_>>();
                Some(json!({"id":track["id"],"gain":track["gain"],"muted":track["muted"],"clips":clips}))
            }).collect::<Option<Vec<_>>>()?;
        Some(Self {
            saved: doc["id"].as_str().zip(doc["revision"].as_u64()).map(|(id, rev)| (id.to_owned(), rev)),
            captions: CaptionTimes::for_document(doc)?,
            size: (data["width"].as_u64()?.try_into().ok()?, data["height"].as_u64()?.try_into().ok()?),
            frame_rate: (data["frameRate"]["numerator"].as_u64()?.try_into().ok()?, data["frameRate"]["denominator"].as_u64()?.try_into().ok()?),
            index:std::sync::Arc::new(index::ClipIndex::read(data,&assets)?),
            envelope_tracks:std::sync::Arc::new(json!({"tracks":envelope_tracks})),
            tracks,
            clips,
            assets,
            more: has_next_page(count, page),
            end: checked_timeline_end(video::duration(data))?,
        })
    }
    /// Source peaks may be drawn on multiple cuts of the same verified
    /// asset, but never on another revision or a replacement asset.
    pub fn accepts_waveform(&self, frame: &crate::work::waveform::Waveform) -> bool {
        self.saved.as_ref().is_some_and(|(id, rev)| *id == frame.item && *rev == frame.revision)
            && self.assets.iter().any(|a| a.reference.id == frame.asset_id
                && a.reference.hash == frame.hash && matches!(a.kind.as_str(), "audio" | "video"))
            && self.index.entries().iter().any(|c| c.id == frame.clip_id
                && c.asset.as_ref() == Some(&frame.asset_id) && matches!(c.kind.as_str(), "audio" | "video"))
    }
    pub fn gain_at(&self, clip:&Clip, tick:u32)->Option<f64>{
        let track=self.track(&clip.track)?;
        let mut audio=json!({"muted":clip.muted,"gain":clip.gain,"fadeIn":clip.fade_in,"fadeOut":clip.fade_out});
        if let Some(duck)=&clip.duck{audio["ducking"]=duck.json();}
        video::gain(Some(&self.envelope_tracks),&json!({"gain":track.gain,"muted":track.muted}),
            &json!({"start":clip.start,"duration":clip.duration,"audio":audio}),f64::from(tick)).ok()
    }
    fn asset(&self, r: &Reference) -> Option<&Asset> {
        self.assets.iter().find(|a| a.reference == *r)
    }
    pub fn track(&self, id: &str) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }
    pub fn clip(&self, id: &str) -> Option<&Clip> {
        self.clips.iter().find(|c| c.id == id)
    }
}
#[derive(Debug)]
pub enum TrackSetting {
    Name(String),
    Muted(bool),
    Locked(bool),
    Gain(f64),
}
#[derive(Debug)]
pub enum Edit {
    Inspector(inspector::Setting),
    Move { at: u32, track: String },
    Trim { start: u32, end: u32, ripple: bool },
    RemoveRange { start: u32, end: u32, ripple: bool },
    SourceIn { source_ticks: f64, ripple: bool },
    Split(u32),
    Duplicate,
    Delete { ripple: bool },
    Speed { speed: f64, ripple: bool },
    Title(String),
    Duration(u32),
    Replace(Reference),
    Muted(bool),
    Gain(f64),
    Fit(bool),
    Rotation(f64),
    Scale(f64),
    Crossfade(u32),
    Cut,
}
#[derive(Debug)]
pub enum Change {
    Project {
        width: u32,
        height: u32,
        numerator: u32,
        denominator: u32,
        timebase: u32,
    },
    AddTrack(String),
    Track {
        id: String,
        setting: TrackSetting,
    },
    AddTitle {
        track: String,
        at: u32,
    },
    Insert {
        asset: Reference,
        track: String,
        at: u32,
    },
    Clip {
        id: String,
        edit: Edit,
    },
    SplitAll(SplitAll),
    OffsetCaptions { ticks: i32 },
    CopyCaptionStyle(CaptionStyleCopy),
    ReplaceCaptionText(CaptionReplacement),
    AppendTranscript(std::sync::Arc<crate::work::transcription::CaptionImport>),
    AudioCrossfade { pair: AudioPair, mode: FadeMode },
}
// Match ClipInspector's source-time to timeline-time conversion. The original
// trim operation performs frame snapping and linked/ripple updates afterwards.
fn source_trim_start(
    start: u32,
    duration: u32,
    source_in: u32,
    speed: f64,
    source_ticks: f64,
) -> Option<u32> {
    if !source_ticks.is_finite()
        || !speed.is_finite()
        || speed <= 0.0
        || source_ticks <= f64::from(source_in)
        || source_ticks > f64::from(i32::MAX)
    {
        return None;
    }
    let left = ((source_ticks - f64::from(source_in)) / speed).round();
    if left < 1.0 || left >= f64::from(duration) {
        return None;
    }
    start
        .checked_add(left as u32)
        .filter(|n| *n <= i32::MAX as u32)
}
impl Change {
    pub fn ids(&self) -> usize {
        if let Self::SplitAll(plan) = self {
            return plan.id_count();
        }
        if matches!(self, Self::Clip { edit: Edit::RemoveRange { .. }, .. }) {
            return 2;
        }
        usize::from(matches!(
            self,
            Self::AddTrack(_)
                | Self::AddTitle { .. }
                | Self::Insert { .. }
                | Self::Clip {
                    edit: Edit::Split(_) | Edit::Duplicate,
                    ..
                }
        ))
    }
    pub fn permitted(&self, view: &Timeline, tb: u64) -> bool {
        let ok_tick = |n: u32| n <= i32::MAX as u32;
        match self {
            Self::OffsetCaptions { ticks } => tb > 0 && view.captions.allows(*ticks),
            Self::CopyCaptionStyle(copy) => copy.permitted(view),
            Self::ReplaceCaptionText(plan) => plan.permitted(view),
            Self::AppendTranscript(plan) => view.saved.as_ref().is_some_and(|(id,rev)| {
                plan.item == *id && plan.revision == *rev && plan.offset <= i32::MAX as u64 &&
                !plan.turns.is_empty() && view.assets.iter().any(|a| a.wav && a.reference.id == plan.asset)
            }),
            Self::SplitAll(plan) => plan.permitted(view, tb),
            Self::AudioCrossfade { pair, mode } => pair.permitted(view, *mode),
            Self::Project { width, height, numerator, denominator, timebase } => {
                (16..=8192).contains(width) && (16..=8192).contains(height)
                    && (1..=120000).contains(numerator) && (1..=1001).contains(denominator)
                    && (1..=1000000).contains(timebase)
                    && numerator >= denominator && *numerator <= 120 * denominator
                    && *numerator <= timebase * denominator
                    && (u64::from(*timebase) == tb || view.end == 0)
                    && (view.size != (*width, *height) || view.frame_rate != (*numerator, *denominator)
                        || tb != u64::from(*timebase))
            }
            Self::AddTrack(kind) => {
                view.tracks.len() < 64
                    && matches!(kind.as_str(), "video" | "audio" | "text" | "overlay")
            }
            Self::Track { id, setting } => view.track(id).is_some_and(|t| match setting {
                TrackSetting::Name(s) => s != &t.name && !s.trim().is_empty()
                    && s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control),
                TrackSetting::Locked(x) => *x != t.locked,
                TrackSetting::Muted(x) => *x != t.muted,
                TrackSetting::Gain(n) => n.is_finite() && (0.0..=4.0).contains(n) && *n != t.gain,
            }),
            Self::AddTitle { track, at } => {
                *at <= view.end
                    && view
                        .track(track)
                        .is_some_and(|t| !t.locked && t.kind == "text")
            }
            Self::Insert { asset, track, at } => {
                *at <= view.end
                    && view
                        .asset(asset)
                        .is_some_and(|a| view.track(track).is_some_and(|t| t.accepts(&a.kind)))
            }
            Self::Clip { id, edit } => {
                let Some(c) = view.clip(id) else {
                    return false;
                };
                if !view.track(&c.track).is_some_and(|t| !t.locked) {
                    return false;
                }
                let Some(old_end) = c.start.checked_add(c.duration) else { return false; };
                if !view.group_editable(&c.id) { return false; }
                match edit {
                    Edit::RemoveRange { start, end, .. } => view.can_remove_range(id, *start, *end, tb),
                    Edit::Move { at, track } => {
                        view.move_target(id, *at, track, tb).is_some()
                    }
                    Edit::Trim { start, end, .. } => {
                        view.trim_target(id, *start, *end, tb).is_some()
                    }
                    Edit::SourceIn { source_ticks, .. } => {
                        matches!(c.kind.as_str(), "audio" | "video")
                            && source_trim_start(
                                c.start,
                                c.duration,
                                c.source_in,
                                c.speed,
                                *source_ticks,
                            )
                            .and_then(|start| view.trim_target(id, start, old_end, tb))
                            .is_some()
                    }
                    Edit::Split(t) => view.can_split(id, *t, tb),
                    Edit::Duplicate => view.can_duplicate(id),
                    Edit::Delete { .. } => true,
                    Edit::Speed { speed, .. } => {
                        matches!(c.kind.as_str(), "video" | "audio")
                            && view.retimed_duration(c, *speed, tb).is_some()
                            && *speed != c.speed
                    }
                    Edit::Title(s) => matches!(c.kind.as_str(),"text"|"placeholder") && super::super::caption_text(s),
                    Edit::Duration(ticks) => {
                        matches!(c.kind.as_str(), "image" | "text" | "placeholder")
                            && *ticks > 0
                            && *ticks != c.duration
                            && c.start.checked_add(*ticks).is_some_and(ok_tick)
                            && f64::from(c.source_in) + f64::from(*ticks) * c.speed
                                <= f64::from(i32::MAX)
                    }
                    Edit::Replace(r) => view.asset(r).is_some_and(|a| {
                        view.track(&c.track).is_some_and(|t| t.accepts(&a.kind))
                            && a.duration
                                .is_none_or(|v| v * tb as f64 >= f64::from(c.duration))
                    }),
                    Edit::Muted(v) => matches!(c.kind.as_str(), "audio" | "video") && *v != c.muted,
                    Edit::Gain(v) => {
                        matches!(c.kind.as_str(), "audio" | "video") && (0.0..=4.0).contains(v) && c.gain!=*v
                    }
                    Edit::Fit(v) => c.kind != "audio" && *v != c.cover,
                    Edit::Inspector(setting)=>setting.permitted(c,view),
                    Edit::Rotation(v) => c.kind != "audio" && (-3600.0..=3600.).contains(v) && c.rotation!=*v,
                    Edit::Scale(v) => c.kind != "audio" && (0.01..=20.0).contains(v) && c.scale!=*v,
                    Edit::Crossfade(v) => c.kind != "audio" && *v <= c.duration && c.crossfade!=Some(*v),
                    Edit::Cut => c.kind!="audio" && c.crossfade.is_some(),
                }
            }
        }
    }
    pub fn apply(&self, doc: &mut Value, ids: Vec<String>) -> Option<()> {
        if doc["kind"] != "video" {
            return None;
        }
        let data = &doc["data"];
        let tb = data["timebase"].as_u64()?;
        let frame = |t: f64| {
            video::frame_time(
                t,
                tb as f64,
                data["frameRate"]["numerator"].as_f64().unwrap_or(0.),
                data["frameRate"]["denominator"].as_f64().unwrap_or(0.),
            ) as u64
        };
        let asset = |r: &Reference| {
            doc["assets"]
                .as_array()?
                .iter()
                .find(|a| a["id"] == r.id && a["hash"] == r.hash)
                .and_then(source)
        };
        let mut ctx = WorkContext {
            now: String::new(),
            ids,
            next_id: 0,
        };
        // The original clears ducking by setting an optional property to undefined.
        // JSON has no such value, so remove just that key before schema validation.
        if let Self::Clip{id,edit:Edit::Inspector(inspector::Setting::Duck(None))}=self {
            let mut next=data.clone();
            let target=next["tracks"].as_array_mut()?.iter_mut().filter(|t|t["locked"]==false)
                .filter_map(|t|t["clips"].as_array_mut()).flatten().find(|c|c["id"]==*id)?;
            target["audio"].as_object_mut()?.remove("ducking")?;
            doc["data"]=video::call("validateVideoData",&[next],&mut ctx).ok()?;
            return Some(());
        }
        let op = match self {
            Self::OffsetCaptions { ticks } => {
                let next = caption_times::shifted(data, *ticks, &mut ctx)?;
                doc["data"]["captions"] = next;
                return Some(());
            }
            Self::CopyCaptionStyle(copy) => return copy.apply(doc),
            Self::ReplaceCaptionText(plan) => return plan.apply(doc),
            Self::AppendTranscript(plan) => {
                if doc["id"] != plan.item || doc["revision"] != plan.revision {return None;}
                return crate::work::transcription::apply_job(doc, &plan.turns, &plan.job, plan.offset).ok();
            }
            Self::AudioCrossfade { pair, mode } => {
                let next = pair.apply(doc, *mode)?;
                doc["data"] = next;
                return Some(());
            }
            Self::SplitAll(plan) => {
                let next = plan.apply(doc, ctx.ids)?;
                doc["data"] = next;
                return Some(());
            }
            Self::Project { width, height, numerator, denominator, timebase } =>
                json!({"type":"project","patch":{"width":width,"height":height,"timebase":timebase,
                    "frameRate":{"numerator":numerator,"denominator":denominator}}}),
            Self::AddTrack(kind) => {
                let n = data["tracks"]
                    .as_array()?
                    .iter()
                    .filter(|t| t["type"] == *kind)
                    .count()
                    + 1;
                json!({"type":"addTrack","track":{"id":ctx.take_id().ok()?,"name":format!("{kind} {n}"),"type":kind,"muted":false,"locked":false,"gain":1,"clips":[]}})
            }
            Self::Track { id, setting } => {
                let patch = match setting {
                    TrackSetting::Name(name) => json!({"name":name}),
                    TrackSetting::Muted(x) => json!({"muted":x}),
                    TrackSetting::Locked(x) => json!({"locked":x}),
                    TrackSetting::Gain(x) => json!({"gain":x}),
                };
                json!({"type":"track","trackId":id,"patch":patch})
            }
            Self::AddTitle { track, at } | Self::Insert { track, at, .. } => {
                let start = frame(f64::from(*at)).min(video::duration(data) as u64);
                let input = if let Self::Insert { asset: r, .. } = self {
                    let a = asset(r)?;
                    json!({"assetId":r.id,"kind":a.kind,"start":start,"duration":frame(a.duration.unwrap_or(3.).max(0.1)*tb as f64)})
                } else {
                    json!({"kind":"text","start":start,"duration":tb*3,"text":"Your title"})
                };
                let clip = video::call("createVideoClip", &[input], &mut ctx).ok()?;
                json!({"type":"addClip","trackId":track,"clip":clip})
            }
            Self::Clip { id, edit } => match edit {
                Edit::RemoveRange { start, end, ripple } => {
                    let next = range::remove(data, id, *start, *end, *ripple, &mut ctx)?;
                    doc["data"] = serde_json::from_str(&js_stringify(&next).ok()?).ok()?;
                    return Some(());
                }
                Edit::Move { at, track } => {
                    json!({"type":"move","clipId":id,"start":at,"trackId":track})
                }
                Edit::Trim { start, end, ripple } => {
                    json!({"type":"trim","clipId":id,"start":start,"end":end,"ripple":ripple})
                }
                Edit::SourceIn {
                    source_ticks,
                    ripple,
                } => {
                    let c = data["tracks"]
                        .as_array()?
                        .iter()
                        .flat_map(|t| t["clips"].as_array().into_iter().flatten())
                        .find(|c| c["id"] == *id)?;
                    if !matches!(c["kind"].as_str()?, "audio" | "video") {
                        return None;
                    }
                    let start: u32 = c["start"].as_u64()?.try_into().ok()?;
                    let duration: u32 = c["duration"].as_u64()?.try_into().ok()?;
                    let source_in: u32 = c["sourceIn"].as_u64()?.try_into().ok()?;
                    let trimmed = source_trim_start(
                        start,
                        duration,
                        source_in,
                        c["speed"].as_f64()?,
                        *source_ticks,
                    )?;
                    json!({"type":"trim","clipId":id,"start":trimmed,"end":start.checked_add(duration)?,"ripple":ripple})
                }
                Edit::Split(tick) => {
                    json!({"type":"split","clipId":id,"tick":tick,"id":ctx.take_id().ok()?})
                }
                Edit::Duplicate => json!({"type":"duplicate","clipId":id,"id":ctx.take_id().ok()?}),
                Edit::Delete { ripple } => json!({"type":"delete","clipId":id,"ripple":ripple}),
                Edit::Speed { speed, ripple } => {
                    json!({"type":"speed","clipId":id,"speed":speed,"ripple":ripple})
                }
                Edit::Replace(r) => {
                    json!({"type":"replaceMedia","clipId":id,"assetId":r.id,"kind":asset(r)?.kind})
                }
                _ => json!({"type":"update","clipId":id,"patch":match edit{
                    Edit::Inspector(setting)=>setting.patch()?,
                    Edit::Title(s)=>json!({"text":s}),
                    Edit::Duration(ticks)=>json!({"duration":ticks}),
                    Edit::Muted(v)=>json!({"audio":{"muted":v}}),
                    Edit::Gain(v)=>json!({"audio":{"gain":v}}),
                    Edit::Fit(v)=>json!({"transform":{"fit":if *v{"cover"}else{"contain"}}}),
                    Edit::Rotation(v)=>json!({"transform":{"rotation":v}}),
                    Edit::Scale(v)=>json!({"transform":{"scale":v}}),
                    Edit::Crossfade(n)=>json!({"transition":{"type":"crossfade","duration":n}}),
                    Edit::Cut=>json!({"transition":{"type":"cut","duration":0}}),
                    _=>return None}}),
            },
        };
        let next = video::call("applyVideoOperation", &[data.clone(), op], &mut ctx).ok()?;
        let canon: Value = serde_json::from_str(&js_stringify(&next).ok()?).ok()?;
        if canon == *data {
            return None;
        }
        doc["data"] = canon;
        Some(())
    }
}

#[cfg(test)]
#[test]
fn timeline_pagination_handles_extreme_page_indices() {
    assert!(has_next_page(11, 0));
    assert!(!has_next_page(10, 0));
    assert!(!has_next_page(11, 1));
    assert!(!has_next_page(11, usize::MAX));
}

#[cfg(test)]
#[test]
fn timeline_end_rejects_invalid_or_out_of_range_duration() {
    assert_eq!(checked_timeline_end(f64::from(i32::MAX)), Some(i32::MAX as u32));
    assert_eq!(checked_timeline_end(f64::from(i32::MAX) + 1.0), None);
    assert_eq!(checked_timeline_end(f64::NAN), None);
    assert_eq!(checked_timeline_end(1.5), None);
}
