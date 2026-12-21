//! Local storyboard authoring on a reviewed saved video; never generates media or narration.
use super::super::super::{captions, video, WorkContext};
use super::timeline::{media_assets, Asset, Reference};
use serde_json::{json, Value};

pub const PAGE_SIZE: usize = 10;
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transition {
    Cut,
    Crossfade,
}
impl Transition {
    fn name(self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::Crossfade => "crossfade",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Scene {
    pub id: String,
    pub index: usize,
    pub start: u32,
    pub overlap: u32,
    pub title: String,
    pub duration: u32,
    pub narration: String,
    pub caption: Option<String>,
    pub transition: Transition,
    pub asset_id: Option<String>,
    pub missing_media: bool,
}
#[derive(Clone, Debug)]
pub struct Page {
    pub scenes: Vec<Scene>,
    pub assets: Vec<Asset>,
    pub page: usize,
    pub count: usize,
    pub more: bool,
    pub duration_ticks: u32,
    pub missing_media: Vec<String>,
    pub replaced_tracks: usize,
    pub replaced_clips: usize,
    pub replaced_captions: usize,
    pub timebase: u32,
    total_ticks: u32,
}
impl Page {
    pub fn asset_page(&self, page: usize) -> &[Asset] {
        let start = page.saturating_mul(PAGE_SIZE).min(self.assets.len());
        &self.assets[start..start.saturating_add(PAGE_SIZE).min(self.assets.len())]
    }
    pub fn asset_page_count(&self) -> usize {
        self.assets.len().div_ceil(PAGE_SIZE)
    }

    pub fn read(doc: &Value, page: usize) -> Option<Self> {
        if doc["kind"] != "video" || page > 1000 {
            return None;
        }
        let data = &doc["data"];
        video::validate_storyboard(&data["storyboard"]).ok()?;
        let all = data["storyboard"].as_array()?;
        let assets = media_assets(doc)?
            .into_iter()
            .filter(|a| matches!(a.kind.as_str(), "image" | "video"))
            .collect::<Vec<_>>();
        let tb = u32::try_from(data["timebase"].as_u64()?).ok()?;
        let mut scenes = Vec::new();
        let mut missing_media = Vec::new();
        let mut total = 0u32;
        let mut duration = 0u32;
        let mut previous = 0u32;
        for (index, s) in all.iter().enumerate() {
            let id = s["id"].as_str()?.to_owned();
            let ticks = u32::try_from(s["duration"].as_u64()?).ok()?;
            let transition = if s["transition"] == "crossfade" {
                Transition::Crossfade
            } else {
                Transition::Cut
            };
            let asset_id = s["assetId"].as_str().map(str::to_owned);
            let missing = !assets
                .iter()
                .any(|a| Some(&a.reference.id) == asset_id.as_ref());
            if missing {
                missing_media.push(id.clone());
            }
            total = total.checked_add(ticks)?;
            let overlap = if index > 0 && transition == Transition::Crossfade {
                tb.div_ceil(2).min(ticks / 2).min(previous / 2)
            } else {
                0
            };
            duration = duration.checked_add(ticks)?.checked_sub(overlap)?;
            previous = ticks;
            if index / PAGE_SIZE == page {
                scenes.push(Scene {
                    id,
                    index,
                    start: duration.checked_sub(ticks)?,
                    overlap,
                    title: s["title"].as_str()?.into(),
                    duration: ticks,
                    narration: s["narration"].as_str()?.into(),
                    caption: s["caption"].as_str().map(str::to_owned),
                    transition,
                    asset_id,
                    missing_media: missing,
                });
            }
        }
        let tracks = data["tracks"].as_array()?;
        Some(Self {
            scenes,
            assets,
            page,
            count: all.len(),
            more: all.len() > (page + 1) * PAGE_SIZE,
            duration_ticks: duration,
            missing_media,
            replaced_tracks: tracks.len(),
            replaced_clips: tracks
                .iter()
                .map(|t| t["clips"].as_array().map_or(0, Vec::len))
                .sum(),
            replaced_captions: data["captions"].as_array()?.len(),
            timebase: tb,
            total_ticks: total,
        })
    }
}
#[derive(Clone, Debug)]
pub enum Edit {
    Title(String),
    Duration(u32),
    Narration(String),
    Caption(String),
    Transition(Transition),
    Media(Option<Reference>),
    Move(usize),
    Remove,
}
#[derive(Clone, Debug)]
pub enum Change {
    Add,
    Scene { id: String, edit: Edit },
    BuildTimeline { confirmed: bool },
}
fn text(v: &str, max: usize) -> bool {
    v.encode_utf16().count() <= max
}
impl Change {
    pub fn selected_index(&self, view: &Page) -> Option<usize> {
        match self {
            Self::Add => Some(view.count),
            Self::BuildTimeline { .. } => None,
            Self::Scene { id, edit } => {
                let at = view.scenes.iter().find(|s| s.id == *id)?.index;
                match edit {
                    Edit::Move(to) => Some(*to),
                    Edit::Remove => Some(at.min(view.count.checked_sub(2)?)),
                    _ => Some(at),
                }
            }
        }
    }
    pub fn ids(&self) -> usize {
        usize::from(matches!(self, Self::Add))
    }
    pub fn permitted(&self, view: &Page) -> bool {
        match self {
            Self::Add => {
                view.count < 1000
                    && view
                        .timebase
                        .checked_mul(3)
                        .and_then(|t| view.total_ticks.checked_add(t))
                        .is_some_and(|t| t <= i32::MAX as u32)
            }
            Self::BuildTimeline { confirmed } => *confirmed && view.count > 0,
            Self::Scene { id, edit } => {
                view.scenes
                    .iter()
                    .find(|s| s.id == *id)
                    .is_some_and(|s| match edit {
                        Edit::Title(v) => text(v, 1000),
                        Edit::Narration(v) | Edit::Caption(v) => text(v, 10000),
                        Edit::Duration(t) => {
                            *t > 0
                                && view
                                    .total_ticks
                                    .checked_sub(s.duration)
                                    .and_then(|n| n.checked_add(*t))
                                    .is_some_and(|n| n <= i32::MAX as u32)
                        }
                        Edit::Media(r) => r
                            .as_ref()
                            .is_none_or(|r| view.assets.iter().any(|a| a.reference == *r)),
                        Edit::Move(index) => *index < view.count,
                        Edit::Transition(_) | Edit::Remove => true,
                    })
            }
        }
    }
    pub fn apply(&self, doc: &mut Value, ids: Vec<String>) -> Option<()> {
        let index = match self {
            Self::Scene { id, .. } => doc["data"]["storyboard"]
                .as_array()?
                .iter()
                .position(|s| s["id"] == *id)?,
            _ => 0,
        };
        let view = Page::read(doc, index / PAGE_SIZE)?;
        if !self.permitted(&view) {
            return None;
        }
        let mut ctx = WorkContext {
            now: String::new(),
            ids,
            next_id: 0,
        };
        if matches!(self, Self::BuildTimeline { .. }) {
            return build(doc, &view, &mut ctx);
        }
        let scenes = doc["data"]["storyboard"].as_array_mut()?;
        match self {
            Self::Add=>scenes.push(json!({"id":ctx.take_id().ok()?,"title":format!("Scene {}",view.count+1),"duration":view.timebase*3,"narration":"","transition":"cut"})),
            Self::Scene{edit,..}=>match edit {
                Edit::Title(v)=>scenes[index]["title"]=v.clone().into(),
                Edit::Duration(v)=>scenes[index]["duration"]=(*v).into(),
                Edit::Narration(v)=>scenes[index]["narration"]=v.clone().into(),
                Edit::Caption(v)=>scenes[index]["caption"]=v.clone().into(),
                Edit::Transition(v)=>scenes[index]["transition"]=v.name().into(),
                Edit::Media(Some(r))=>scenes[index]["assetId"]=r.id.clone().into(),
                Edit::Media(None)=>{scenes[index].as_object_mut()?.remove("assetId");},
                Edit::Move(to)=>{let scene=scenes.remove(index);scenes.insert(*to,scene);},
                Edit::Remove=>{scenes.remove(index);},
            },
            Self::BuildTimeline{..}=>return None,
        }
        video::validate_storyboard(&doc["data"]["storyboard"]).ok()?;
        Some(())
    }
}
fn build(doc: &mut Value, view: &Page, ctx: &mut WorkContext) -> Option<()> {
    let mut visual = Vec::<Value>::new();
    let mut titles = Vec::<Value>::new();
    let mut cues = Vec::<Value>::new();
    let mut start = 0u32;
    for s in doc["data"]["storyboard"].as_array()? {
        let duration = u32::try_from(s["duration"].as_u64()?).ok()?;
        let overlap = if s["transition"] == "crossfade" {
            visual.last().map_or(0, |p| {
                view.timebase.div_ceil(2)
                    .min(duration / 2)
                    .min(p["duration"].as_u64().unwrap_or(0) as u32 / 2)
            })
        } else {
            0
        };
        start = start.checked_sub(overlap)?;
        if let Some(t) = titles.last_mut() {
            let at = t["start"].as_u64()? as u32;
            if at + t["duration"].as_u64()? as u32 > start {
                t["duration"] = (start - at).into();
            }
        }
        if let Some(c) = cues.last_mut() {
            if c["end"].as_u64()? > u64::from(start) {
                c["end"] = start.into();
            }
        }
        let id = s["id"].as_str()?;
        let title = s["title"].as_str()?;
        let asset = view.assets.iter().find(|a| s["assetId"] == a.reference.id);
        let mut input = json!({"id":format!("scene:{id}:media"),"kind":asset.map_or("placeholder",|a|a.kind.as_str()),"start":start,"duration":duration,"transition":{"type":s["transition"],"duration":overlap}});
        if let Some(a) = asset {
            input["assetId"] = a.reference.id.clone().into();
        } else {
            input["text"] = format!(
                "Missing media: {}",
                if title.is_empty() {
                    "Untitled scene"
                } else {
                    title
                }
            )
            .into();
        }
        visual.push(video::call("createVideoClip", &[input], ctx).ok()?);
        if !title.is_empty() {
            titles.push(video::call("createVideoClip",&[json!({"id":format!("scene:{id}:title"),"kind":"text","start":start,"duration":duration,"text":title})],ctx).ok()?);
        }
        if let Some(caption) = s["caption"].as_str().filter(|s| !s.is_empty()) {
            cues.push(captions::call("createCaption",&[json!({"id":format!("scene:{id}:caption"),"start":start,"end":start+duration,"text":caption})],ctx).ok()?);
        }
        start = start.checked_add(duration)?;
    }
    doc["data"]["tracks"] = json!([
        {"id":"storyboard-video","name":"Storyboard video","type":"video","muted":false,"locked":false,"gain":1,"clips":visual},
        {"id":"storyboard-audio","name":"Narration (add recorded audio)","type":"audio","muted":false,"locked":false,"gain":1,"clips":[]},
        {"id":"storyboard-titles","name":"Scene titles","type":"text","muted":false,"locked":false,"gain":1,"clips":titles}
    ]);
    doc["data"]["captions"] = cues.into();
    Some(())
}
