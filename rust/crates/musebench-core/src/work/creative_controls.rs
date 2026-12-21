use super::super::{WorkContext, captions};
use super::surfaces;
use serde_json::{Value, json};
#[path = "creative_layout.rs"]
pub mod layout;
#[path="creative_caption_style.rs"]
pub mod caption_style;
#[path = "creative_image_adjustments.rs"]
pub mod image_adjustments;
#[path="creative_timeline.rs"]
pub mod timeline;
#[path="creative_storyboard.rs"]
pub mod storyboard;
#[path="creative_motion_controls.rs"]
pub mod animation;
#[path="document_controls.rs"]
pub mod document;
use layout::{BoardChange, Boards, Geometry};

#[derive(Clone, Debug)]
pub struct Layer {
    pub curve: Option<Vec<(f64,f64)>>,
    pub scene_fields: Option<document::fields::Fields>,
    pub slide_data_actions: Vec<SlideDataChange>,
    pub image: Option<image_adjustments::Settings>,
    pub geometry: Option<Geometry>,
    pub surface: String,
    pub id: String,
    pub label: String,
    pub hidden: bool,
    pub locked: bool,
    pub can_raise: bool,
    pub can_lower: bool,
    pub artboard: bool,
}
#[derive(Clone, Debug)]
pub struct Cue {
    pub style:Value,
    pub id: String,
    pub text: String,
    pub start: u32,
    pub end: u32,
}
#[derive(Clone, Default, Debug)]
pub struct Controls {
    pub document:Option<document::Document>,
    pub animation:Option<animation::Page>,
    pub motion_scene_ranges: Vec<(u64,u64)>,
    pub motion_clock:Option<(u64,u64)>,
    pub timeline:Option<timeline::Timeline>,
    pub storyboard:Option<storyboard::Page>,
    pub boards: Option<Boards>,
    /// Current slide canvas only; artboard-management commands continue to use `boards`.
    pub slide_canvas: Option<Boards>,
    rate: (f64, f64),
    duration: f64,
    pub reviewed_cues: std::collections::BTreeSet<String>,
    pub layers: Vec<Layer>,
    pub cues: Vec<Cue>,
    pub timebase: u64,
    pub slide: Option<Slide>,
    pub more: bool,
}
impl Controls {
    pub fn canvas(&self) -> Option<&Boards> {
        self.boards.as_ref().or(self.slide_canvas.as_ref())
    }
    /// (ticks per second, last visible tick); the saved Motion editor permits its end tick.
    pub fn preview_clock(&self)->Option<(u64,u64)>{self.motion_clock.or_else(||Some((self.timebase,u64::from(self.timeline.as_ref()?.end).checked_sub(1)?)))}
    pub fn video_frame_rate(&self) -> Option<f64> { self.timeline.as_ref().map(|_|self.rate.0/self.rate.1) }
    pub fn video_extent_ticks(&self)->u64{ self.duration as u64 }
    fn playhead(&self, tick: u32) -> u32 {
        super::super::video::frame_time(tick.into(), self.timebase as f64, self.rate.0, self.rate.1)
            .min(self.duration) as u32
    }
}
#[derive(Clone, Debug)]
pub struct SlideEntry {
    pub id: String,
    pub title: String,
    pub hidden: bool,
}

#[derive(Clone, Debug)]
pub struct Slide {
    pub order: std::sync::Arc<[SlideEntry]>,
    pub id: String,
    pub position: usize,
    pub count: usize,
    pub nodes: usize,
    pub hidden: bool,
}
#[path = "creative_slide_objects.rs"]
mod slide_objects;
pub use slide_objects::{SlideDataChange, SlideObject, ThemePreset};

#[derive(Clone, Copy, Debug)]
pub enum DeckAction {
    Theme(ThemePreset),
    Insert(SlideObject),
    /// Final zero-based position, counting hidden slides.
    MoveTo(usize),
    Earlier,
    Later,
    Duplicate,
    Remove,
    Hide,
    Show,
    AddTitle,
    AddContent,
    AddSection,
    AddBlank,
}
impl Slide {
    pub fn permits(&self, op: DeckAction) -> bool {
        match op {
            DeckAction::Theme(_) => true,
            DeckAction::Insert(_) => self.nodes < super::super::limits::MAX_NODES_PER_SURFACE,
            DeckAction::MoveTo(to) => to < self.count && to != self.position,
            DeckAction::Earlier => self.position > 0,
            DeckAction::Later => self.position + 1 < self.count,
            DeckAction::Remove => self.count > 1,
            DeckAction::Hide => !self.hidden,
            DeckAction::Show => self.hidden,
            _ => self.count < super::super::slides::MAX_SLIDES,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub enum LayerAction {
    Hide,
    Show,
    Lock,
    Unlock,
    Raise,
    Lower,
    Delete,
}
impl Layer {
    pub fn permits(&self, action: LayerAction) -> bool {
        match action {
            LayerAction::Hide => self.artboard && !self.hidden,
            LayerAction::Show => self.artboard && self.hidden,
            LayerAction::Lock => self.artboard && !self.locked,
            LayerAction::Unlock => self.artboard && self.locked,
            LayerAction::Raise => self.artboard && self.can_raise,
            LayerAction::Lower => self.artboard && self.can_lower,
            LayerAction::Delete => !self.locked && (self.artboard || !self.hidden),
        }
    }
}
#[derive(Debug)]
pub enum Action {
    ImportSubtitles(captions::SubtitleImport),
    CaptionStyle { id: String, field:caption_style::Field, input:String },
    SlideData { slide: String, node: String, change: SlideDataChange },
    SlideField { slide: String, edit: document::fields::Edit },
    CurvePoint { surface: String, id: String, point: usize, x: f64, y: f64 },
    Table(document::fields::table::Edit),
    Align(layout::Alignment),
    Selected(layout::SelectedLayers),
    Transform(layout::TransformSelection),
    Image {surface:String,id:String,change:image_adjustments::Change},
    Animation(animation::Change),
    Timeline(timeline::Change),
    Storyboard(storyboard::Change),
    Document(document::Change),
    Geometry {
        surface: String,
        id: String,
        values: Geometry,
    },
    Board {
        surface: String,
        change: BoardChange,
    },
    Deck {
        slide: String,
        action: DeckAction,
    },
    Layer {
        surface: String,
        id: String,
        action: LayerAction,
    },
    AddCaption {
        tick: u32,
    },
    Split {
        id: String,
        tick: u32,
    },
    Merge {
        ids: Vec<String>,
    },
    DeleteCue {
        id: String,
    },
    Start {
        id: String,
        tick: u32,
    },
    End {
        id: String,
        tick: u32,
    },
}
impl Action {
    pub fn id_count(&self, page: &Controls) -> usize {
        match self {
            Self::Selected(op)=>op.id_count(),
            Self::Animation(op)=>op.ids(),
            Self::Timeline(op)=>op.ids(),
            Self::Storyboard(op)=>op.ids(),
            Self::Document(op)=>op.ids(),
            Self::Board { change: BoardChange::Paste(clipboard), .. } => clipboard.id_count(),
            Self::Board {
                change: BoardChange::Add | BoardChange::AddShape(_),
                ..
            } => 1,
            Self::Board {
                change: BoardChange::Duplicate,
                ..
            } => page.boards.as_ref().map_or(0, |b| b.active_nodes + 1),
            Self::AddCaption { .. } | Self::Split { .. } => 1,
            Self::Deck {
                action: DeckAction::Duplicate,
                ..
            } => page.slide.as_ref().map_or(0, |s| s.nodes + 1),
            Self::Deck {
                action: DeckAction::AddBlank | DeckAction::Insert(_),
                ..
            } => 1,
            Self::Deck {
                action: DeckAction::AddTitle | DeckAction::AddSection,
                ..
            } => 2,
            Self::Deck {
                action: DeckAction::AddContent,
                ..
            } => 3,
            _ => 0,
        }
    }
    pub fn permitted(&self, page: &Controls) -> bool {
        let cue = |id: &str| page.cues.iter().find(|c| c.id == id);
        match self {
            Self::Table(edit) => edit.permitted(page),
            Self::SlideData {slide,node,change} => page.layers.iter().any(|l| &l.surface == slide && &l.id == node && l.slide_data_actions.contains(change)),
            Self::SlideField { slide, edit } => page.layers.iter().any(|layer| layer.surface == *slide
                && layer.id == edit.field.block && layer.scene_fields.as_ref().is_some_and(|fields|
                    edit.field.offset < fields.count().saturating_sub(2) && fields.permits(edit))),
            Self::Transform(op) => page.canvas().is_some_and(|b|op.permits(b)),
            Self::Selected(op) => page.boards.as_ref().is_some_and(|b|op.permits(b))
                || (matches!(op.operation, layout::SelectionAction::Delete)
                    && page.slide_canvas.as_ref().is_some_and(|b|op.permits(b))),
            Self::Align(op) => page.boards.as_ref().is_some_and(|b|op.permits(b)),
            Self::Image{surface,id,change}=>page.layers.iter().any(|l|l.artboard && !l.locked && !l.hidden && l.surface==*surface && l.id==*id && l.image.as_ref().is_some_and(|i|change.permitted(i))),
            Self::Animation(op)=>page.animation.as_ref().is_some_and(|p|op.permitted(p)),
            Self::Storyboard(op)=>page.storyboard.as_ref().is_some_and(|v|op.permitted(v)),
            Self::Timeline(op)=>page.timeline.as_ref().is_some_and(|v|op.permitted(v,page.timebase)),
            Self::Document(op)=>page.document.as_ref().is_some_and(|d|d.permits(op)),
            Self::Board { surface, change } => page
                .boards
                .as_ref()
                .is_some_and(|b| b.permits(surface, change)),
            Self::CurvePoint { surface,id,point,x,y } =>
                super::super::scene::curves::valid_point(*point,*x,*y) && page.layers.iter().any(|l|
                    l.surface == *surface && l.id == *id && !l.locked && !l.hidden
                    && l.curve.as_ref().and_then(|p|p.get(*point)).is_some_and(|p| *p != (*x,*y))),
            Self::Geometry {
                surface,
                id,
                values,
            } => {
                values.valid()
                    && page.layers.iter().any(|l| {
                        &l.id == id
                            && &l.surface == surface
                            && !l.locked
                            && l.geometry.as_ref().is_some_and(|g| g != values)
                    })
            }
            Self::Deck { slide, action } => page
                .slide
                .as_ref()
                .is_some_and(|s| s.id == *slide && s.permits(*action)),
            Self::Layer {
                surface,
                id,
                action,
            } => page
                .layers
                .iter()
                .any(|l| l.surface == *surface && l.id == *id && l.permits(*action)),
            Self::AddCaption { tick } => {
                page.timebase > 0
                    && u64::from(page.playhead(*tick))
                        .checked_add(page.timebase.saturating_mul(2))
                        .is_some_and(|end| end <= i32::MAX as u64)
            }
            Self::Split { id, tick } => cue(id).is_some_and(|c| {
                let p = page.playhead(*tick);
                c.start < p && p < c.end
            }),
            Self::DeleteCue { id } => cue(id).is_some(),
            Self::ImportSubtitles(import)=>page.timebase>0 && page.timebase==import.timebase,
            Self::CaptionStyle{id,field,input}=>cue(id).is_some_and(|c|field.parse(input).is_some_and(|v|{
                let old=&c.style[field.key()];
                if v.is_number(){old.as_f64()!=v.as_f64()}else{old!=&v}
            })),
            Self::Start { id, tick } => cue(id).is_some_and(|c| *tick < c.end && *tick != c.start),
            Self::End { id, tick } => cue(id)
                .is_some_and(|c| *tick > c.start && *tick != c.end && *tick <= i32::MAX as u32),
            Self::Merge { ids } => {
                ids.len() >= 2
                    && ids.len() <= page.reviewed_cues.len()
                    && ids.iter().all(|id| page.reviewed_cues.contains(id))
                    && ids.iter().collect::<std::collections::BTreeSet<_>>().len() == ids.len()
            }
        }
    }
}
const PAGE: usize = 10;
fn has_more(eligible: usize, index: usize) -> bool {
    eligible > index.saturating_add(1).saturating_mul(PAGE)
}
fn excerpt(s: &str) -> String {
    s.chars()
        .take(32)
        .collect::<String>()
        .replace(['\r', '\n', '\t'], " ")
}
pub fn page(kind: &str, data: &Value, slide: Option<&str>, index: usize) -> Option<Controls> {
    let mut page = Controls::default();
    let mut eligible = 0;
    if kind=="motion"{
        page.motion_clock=Some((data["timebase"].as_u64()?,data["durationTicks"].as_u64()?));
        for scene in data["scenes"].as_array()? {
            let start=scene["startTicks"].as_u64()?;
            page.motion_scene_ranges.push((start,start.checked_add(scene["durationTicks"].as_u64()?)?));
        }
    }
    if kind == "video" {
        page.timebase = data["timebase"].as_u64()?;
        page.rate = (
            data["frameRate"]["numerator"].as_f64()?,
            data["frameRate"]["denominator"].as_f64()?,
        );
        page.duration = super::super::video::duration(data);
        let cues = data["captions"].as_array()?;
        for c in cues.iter().skip(index.checked_mul(PAGE)?).take(PAGE) {
            page.cues.push(Cue {
                style:c["style"].clone(),
                id: c["id"].as_str()?.into(),
                text: excerpt(c["text"].as_str()?),
                start: c["start"].as_u64()?.try_into().ok()?,
                end: c["end"].as_u64()?.try_into().ok()?,
            });
        }
        page.reviewed_cues
            .extend(page.cues.iter().map(|c| c.id.clone()));
        eligible = cues.len();
    } else {
        let all = data[surfaces(kind)?].as_array()?;
        let active = data["activeArtboardId"]
            .as_str()
            .or_else(|| all.first()?.get("id")?.as_str());
        let artboard = matches!(kind, "design" | "image");
        if artboard {
            page.boards = Some(Boards::read(data)?);
        }
        for (number, surface) in all.iter().enumerate() {
            let sid = surface["id"].as_str()?;
            if artboard && active != Some(sid)
                || kind == "slides" && slide != Some(sid)
                || kind == "motion" && !surface["tracks"].as_array()?.is_empty()
            {
                continue;
            }
            let nodes = surface["nodes"].as_array()?;
            if kind == "slides" {
                page.slide_canvas=Some(Boards::read_slide(data,sid)?);
                let order = all.iter().map(|row| Some(SlideEntry {
                    id: row["id"].as_str()?.into(),
                    title: excerpt(row["name"].as_str()?),
                    hidden: row["hidden"] == true,
                })).collect::<Option<Vec<_>>>()?;
                page.slide = Some(Slide {
                    order: order.into(),
                    id: sid.into(),
                    position: number,
                    count: all.len(),
                    nodes: nodes.len(),
                    hidden: surface["hidden"] == true,
                });
            }
            for (position, node) in nodes.iter().enumerate().rev() {
                let hidden = node["hidden"] == true;
                let visible = !hidden && node["opacity"].as_f64() != Some(0.);
                let locked = node["locked"] == true;
                if !artboard && (!visible || locked) {
                    continue;
                }
                if eligible / PAGE == index {
                    let typ = node["type"].as_str()?;
                    let title = if typ == "text" && visible && !locked {
                        excerpt(node["text"].as_str()?)
                    } else {
                        String::new()
                    };
                    let label = format!(
                        "{} · {} {}{}",
                        surface["name"].as_str()?,
                        typ,
                        position + 1,
                        if title.is_empty() {
                            String::new()
                        } else {
                            format!(" · {title}")
                        }
                    );
                    page.layers.push(Layer {
                        curve: if !locked && !hidden && (kind == "slides" || artboard) {
                            super::super::scene::curves::points(&node["curve"])
                        } else { None },
                        slide_data_actions: if kind == "slides" {
                            [SlideDataChange::Bar,SlideDataChange::HorizontalBar,SlideDataChange::Line,SlideDataChange::Stack,SlideDataChange::Cluster,SlideDataChange::AddSeries,SlideDataChange::AddPoint,SlideDataChange::AddRow]
                                .into_iter().filter(|change| change.permitted(node)).collect()
                        } else { Vec::new() },
                        scene_fields: if kind == "slides" { document::fields::scene_fields(node) } else { None },
                        image:if artboard && !locked && !hidden {image_adjustments::Settings::read(node)}else{None},
                        geometry: if !locked && (artboard || kind == "slides") {
                            Geometry::read(node)
                        } else {
                            None
                        },
                        surface: sid.into(),
                        id: node["id"].as_str()?.into(),
                        label,
                        hidden,
                        locked,
                        can_raise: position + 1 < nodes.len(),
                        can_lower: position > 0,
                        artboard,
                    });
                }
                eligible += 1;
            }
        }
    }
    page.more = has_more(eligible, index);
    if kind=="motion"{let motion=animation::Page::from_data(data,index)?;page.more|=motion.more;page.animation=Some(motion);}
    Some(page)
}
pub fn apply(kind: &str, data: &mut Value, action: &Action, ids: Vec<String>) -> Option<()> {
    let mut ctx = WorkContext {
        now: String::new(),
        ids,
        next_id: 0,
    };
    if let Action::Transform(op)=action{return op.apply(kind,data,&mut ctx);}
    if let Action::Selected(op)=action{return op.apply(kind,data,&mut ctx);}
    if let Action::Align(op)=action{return op.apply(kind,data,&mut ctx);}
    if let Action::Image{surface,id,change}=action{return change.apply(kind,data,surface,id);}
    if let Action::Animation(op)=action{if kind!="motion"{return None;}return op.apply(data,&mut ctx);}
    if let Action::Document(op)=action {if kind!="document"{return None;}return document::apply(data,op,&mut ctx);}
    if let Action::Table(edit) = action { return edit.apply(kind, data, &mut ctx); }
    if let Action::Board { surface, change } = action {
        return layout::board(kind, data, surface, change, &mut ctx);
    }
    if let Action::CurvePoint { surface,id,point,x,y } = action {
        let key = match kind { "slides" => "slides", "design" | "image" => "artboards", _ => return None };
        let board = data[key].as_array_mut()?.iter_mut().find(|b| b["id"] == *surface)?;
        let node = board["nodes"].as_array_mut()?.iter_mut().find(|n| n["id"] == *id)?;
        return super::super::scene::curves::edit_point(node,*point,*x,*y);
    }
    if let Action::Geometry {
        surface,
        id,
        values,
    } = action
    {
        return values.apply(kind, data, surface, id);
    }
    if let Action::SlideData { slide, node, change } = action {
        if kind != "slides" { return None; }
        let surface = data["slides"].as_array_mut()?.iter_mut().find(|s| s["id"] == *slide)?;
        let layer = surface["nodes"].as_array_mut()?.iter_mut().find(|n| n["id"] == *node)?;
        if layer["locked"] == true || layer["hidden"] == true { return None; }
        return change.apply(layer);
    }
    if let Action::SlideField { slide, edit } = action {
        if kind != "slides" { return None; }
        let surface = data["slides"].as_array_mut()?.iter_mut().find(|s| s["id"] == *slide)?;
        let node = surface["nodes"].as_array_mut()?.iter_mut().find(|n| n["id"] == edit.field.block)?;
        if node["locked"] == true || node["hidden"] == true { return None; }
        return document::fields::replace_scene(node, edit);
    }
    if let Action::Deck { slide, action } = action {
        if kind != "slides" {
            return None;
        }
        let index = data["slides"]
            .as_array()?
            .iter()
            .position(|s| s["id"] == *slide)?;
        let op = match action {
            DeckAction::Theme(theme) => json!({"type":"setTheme","theme":theme.value()}),
            DeckAction::Insert(kind) => {
                let mut nodes = data["slides"][index]["nodes"].as_array()?.clone();
                if nodes.len() >= super::super::limits::MAX_NODES_PER_SURFACE { return None; }
                nodes.push(kind.node(ctx.ids.first()?, &data["theme"]));
                json!({"type":"replaceNodes","slideId":slide,"nodes":nodes})
            }
            DeckAction::MoveTo(to) => {
                if *to == index || *to >= data["slides"].as_array()?.len() {
                    return None;
                }
                json!({"type":"moveSlide","slideId":slide,"index":to})
            }
            DeckAction::Earlier | DeckAction::Later => {
                json!({"type":"moveSlide","slideId":slide,"index":if matches!(action,DeckAction::Earlier){index.checked_sub(1)?}else{index+1}})
            }
            DeckAction::Hide | DeckAction::Show => {
                json!({"type":"setSlideHidden","slideId":slide,"hidden":matches!(action,DeckAction::Hide)})
            }
            DeckAction::Duplicate => json!({"type":"duplicateSlide","slideId":slide}),
            DeckAction::Remove => json!({"type":"deleteSlide","slideId":slide}),
            DeckAction::AddTitle
            | DeckAction::AddContent
            | DeckAction::AddSection
            | DeckAction::AddBlank => {
                json!({"type":"addSlide","layout":match action{DeckAction::AddTitle=>"title",DeckAction::AddContent=>"content",DeckAction::AddSection=>"section",_=>"blank"}})
            }
        };
        let add = op["type"] == "addSlide";
        let result =
            super::super::slides::call("applySlideOperation", &[data.clone(), op], &mut ctx)
                .ok()?;
        if add {
            // Source layout arithmetic can produce an integral f64. Normalize just the new
            // slide to the original JSON.stringify representation before the archival comparison.
            let new_slide = result["slides"].as_array()?.last()?;
            let json = super::super::json::js_stringify(new_slide).ok()?;
            data["slides"]
                .as_array_mut()?
                .push(serde_json::from_str(&json).ok()?);
        } else {
            *data = result;
        }
        return Some(());
    }
    if let Action::Layer {
        surface,
        id,
        action,
    } = action
    {
        let target = data[surfaces(kind)?]
            .as_array_mut()?
            .iter_mut()
            .find(|s| s["id"] == *surface)?;
        let nodes = target["nodes"].as_array_mut()?;
        let i = nodes.iter().position(|node| node["id"] == *id)?;
        match action {
            LayerAction::Hide | LayerAction::Show => {
                nodes[i]["hidden"] = matches!(action, LayerAction::Hide).into()
            }
            LayerAction::Lock | LayerAction::Unlock => {
                nodes[i]["locked"] = matches!(action, LayerAction::Lock).into()
            }
            LayerAction::Raise if i + 1 < nodes.len() => nodes.swap(i, i + 1),
            LayerAction::Lower if i > 0 => nodes.swap(i, i - 1),
            LayerAction::Delete if nodes[i]["locked"] != true => {
                nodes.remove(i);
            }
            _ => return None,
        }
        return Some(());
    }
    if kind != "video" {
        return None;
    }
    let seek = |tick| super::super::video::playhead(data, tick);
    let op = match action {
        Action::ImportSubtitles(import)=>{
            if data["timebase"].as_u64()!=Some(import.timebase) {return None;}
            data["captions"]=import.cues.clone();
            return Some(());
        }
        Action::AddCaption { tick } => {
            let tick = seek(*tick);
            json!({"type":"add","caption":{"id":ctx.take_id().ok()?,"start":tick,"end":u64::from(tick).checked_add(data["timebase"].as_u64()?.checked_mul(2)?)?}})
        }
        Action::Split { id, tick } => {
            json!({"type":"split","id":id,"tick":seek(*tick),"newId":ctx.take_id().ok()?})
        }
        Action::Merge { ids } => json!({"type":"merge","ids":ids}),
        Action::DeleteCue { id } => json!({"type":"delete","id":id}),
        Action::CaptionStyle{id,field,input}=>json!({"type":"update","id":id,"patch":{"style":{(field.key()):field.parse(input)?}}}),
        Action::Start { id, tick } => json!({"type":"update","id":id,"patch":{"start":tick}}),
        Action::End { id, tick } => json!({"type":"update","id":id,"patch":{"end":tick}}),
        Action::Storyboard(..)|Action::Transform(..)|Action::Selected(..)|Action::Align(..)|Action::Image{..}|Action::Animation(..)|Action::Timeline(..) | Action::Document(..) |Action::SlideData { .. }|Action::SlideField { .. }|Action::Layer { .. }
        | Action::Table(_) | Action::Deck { .. }
        | Action::CurvePoint { .. }
        | Action::Geometry { .. }
        | Action::Board { .. } => return None,
    };
    data["captions"] = captions::apply(&data["captions"], Some(&op), &mut ctx).ok()?;
    Some(())
}

#[cfg(test)]
mod pagination_boundary_tests {
    use super::has_more;

    #[test]
    fn pagination_extreme_index_does_not_overflow() {
        assert!(!has_more(usize::MAX, usize::MAX));
        assert!(!has_more(10, 0));
        assert!(has_more(11, 0));
        assert!(!has_more(20, 1));
        assert!(has_more(21, 1));
    }
}
#[cfg(test)]
mod curve_action_tests {
    use super::*;
    #[test]
    fn curve_action_changes_only_requested_point_and_can_reverse_it() {
        let node=json!({"id":"line","type":"shape","shape":"line","locked":false,"hidden":false,
            "curve":[[0,0],[0,1],[1,0],[1,1]],"style":{"stroke":"#123456"}});
        for kind in ["slides","design","image"] {
            let key=if kind=="slides" {"slides"} else {"artboards"};
            let mut data=json!({(key):[{"id":"surface","nodes":[node.clone()]}]});
            let original=data.clone();
            let action=|x,y| Action::CurvePoint {surface:"surface".into(),id:"line".into(),point:1,x,y};
            assert!(apply(kind,&mut data,&action(0.25,0.75),vec![]).is_some());
            assert_eq!(data[key][0]["nodes"][0]["curve"][1],json!([0.25,0.75]));
            assert!(apply(kind,&mut data,&action(0.25,0.75),vec![]).is_none());
            let changed=data.clone();
            assert!(apply(kind,&mut data,&action(1.1,0.),vec![]).is_none());
            assert_eq!(data,changed);
            assert!(apply(kind,&mut data,&action(0.,1.),vec![]).is_some());
            // Numeric JSON representation may differ after the reverse edit.
            assert_eq!(super::super::super::scene::curves::points(&data[key][0]["nodes"][0]["curve"]),
                super::super::super::scene::curves::points(&original[key][0]["nodes"][0]["curve"]));
            data[key][0]["nodes"][0]["locked"]=json!(true);
            assert!(apply(kind,&mut data,&action(0.25,0.75),vec![]).is_none());
        }
    }
}
