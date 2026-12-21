use super::*;
use editing::DirectEdit;
use gpui_kit::component::input::{Input, InputState};
use musebench_core::work::creative_edit::controls::{Action, DeckAction, LayerAction};
#[path = "ordinary_startup_work_layout.rs"]
mod layout;
#[path="ordinary_startup_work_storyboard.rs"]
mod storyboard;
#[path="ordinary_startup_work_timeline.rs"]
mod timeline;
#[path="ordinary_startup_video_captions.rs"]
mod video_captions;
#[path="ordinary_startup_work_animation.rs"]
mod animation;
#[path="ordinary_startup_work_document.rs"]
mod document;
#[path = "ordinary_startup_work_table.rs"]
mod table;

#[path = "ordinary_startup_work_alignment.rs"]
mod alignment;

pub(super) struct Panel {
    rich: Option<document::Editor>,
    table: Option<table::Grid>,
    alignment: alignment::Selection,
    storyboard:Option<storyboard::Form>,
    timeline:Option<timeline::Form>,
    animation:Option<animation::Form>,
    layout: Option<layout::Draft>,
    saving_layout:Option<layout::Draft>,
    field_page: usize,
    field_number: Entity<InputState>,
    layer: Option<String>,
    cues: Vec<String>,
    caption_offset: Option<Entity<InputState>>,
    caption_page: Option<Entity<InputState>>,
    seconds: Entity<InputState>,
}
impl Panel {
    pub(super) fn sync_timeline(&mut self, doc:&WorkDocumentRead, preview_tick:Option<u32>, window:&mut Window, cx:&mut Context<OrdinaryStartupView>){
        if let (Some(form), Some(page)) = (&mut self.animation, &doc.controls.animation) {
            form.sync(page, window, cx);
        }
        if let (Some(form),Some(timeline))=(&mut self.timeline,&doc.controls.timeline){
            form.sync(timeline,doc.controls.timebase,preview_tick,window,cx);
        }
    }
    pub(super) fn restore_clip(&mut self,id:String){
        if let Some(form)=&mut self.timeline{form.restore(id);}
    }
    pub(super) fn reveal_timeline_insert(&mut self, doc: &WorkDocumentRead, added_track: Option<usize>) {
        if let (Some(form), Some(t)) = (&mut self.timeline, &doc.controls.timeline) {
            form.reveal_insert(t, doc.controls.timebase, added_track);
        }
    }
    pub(super) fn active_clip(&self)->Option<&str>{
        self.timeline.as_ref()?.clip.as_deref()
    }
    pub(super) fn video_proxy(&self, item: &str, revision: u64)
        -> Option<std::sync::Weak<crate::work_document_export::video_playback::Proxy>>
    {
        self.timeline.as_ref()?.proxy_link(item, revision)
    }
    pub(super) fn restore_story_scene(&mut self, doc: &WorkDocumentRead, index: usize) {
        if let (Some(panel), Some(story)) = (&mut self.storyboard, &doc.controls.storyboard) {
            panel.restore(story, index);
        }
    }
    pub(super) fn active_animation(&self) -> Option<&str> {
        self.animation.as_ref()?.selection()
    }
    pub(super) fn video_input(
        &self, board: Stateful<Div>, doc: &WorkDocumentRead, tick: u32,
        focus: FocusHandle, active: Arc<std::sync::atomic::AtomicBool>, cx: &mut Context<OrdinaryStartupView>,
    ) -> Stateful<Div> {
        let (Some(form), Some(timeline)) = (&self.timeline, &doc.controls.timeline) else { return board; };
        timeline::video_input(board, form, timeline, tick, focus, active, cx)
    }
    pub(super) fn motion_input(
        &self, board: Stateful<Div>, doc: &WorkDocumentRead, tick: u32, zoom: f64,
        focus: FocusHandle, active: Arc<std::sync::atomic::AtomicBool>, cx: &mut Context<OrdinaryStartupView>,
    ) -> Stateful<Div> {
        let (Some(form), Some(page)) = (&self.animation, &doc.controls.animation) else { return board; };
        animation::canvas_input(board, form, page, tick, zoom, focus, active, cx)
    }
    pub(super) fn open(timeline_mode:bool,window:&mut Window,cx:&mut Context<OrdinaryStartupView>)->Self{
        let seconds=cx.new(|cx|InputState::new(window,cx).placeholder("0").validate(|s,_|s.len()<=20&&s.bytes().all(|b|b.is_ascii_digit()||b==b'.')));
        let field_number=cx.new(|cx|InputState::new(window,cx).placeholder("Field number").validate(|s,_|s.len()<=8&&s.bytes().all(|b|b.is_ascii_digit())));
        Self{rich:None,table:None,alignment:Default::default(),storyboard:None,animation:None,timeline:timeline_mode.then(||timeline::Form::new(window,cx)),field_page:0,field_number,seconds,layout:None,saving_layout:None,layer:None,cues:vec![],caption_offset:None,caption_page:None}
    }
    pub(super) fn selected_layer_ids(&self,item:&str,revision:u64,surface:&str)->Vec<String>{
        self.alignment.selected_ids(item,revision,surface)
    }
    pub(super) fn pick_canvas_layer(&mut self,item:&str,revision:u64,doc:&WorkDocumentRead,hit:Option<&str>,extend:bool)->bool {
        self.alignment.pick(item,revision,doc,hit,extend)
    }
    pub(super) fn restore_canvas_selection(&mut self,item:&str,revision:u64,doc:&WorkDocumentRead,ids:&[String]) {
        self.alignment.restore(item,revision,doc,ids);
    }
    pub(super) fn selected_block(&self)->Option<&str>{self.layer.as_deref()}
    pub(super) fn stop_media_inspection(&mut self){if let Some(form)=&mut self.timeline {form.reset();}}
    pub(super) fn has_draft(&self) -> bool {
        self.rich.is_some() || self.layout.is_some() || self.table.as_ref().is_some_and(table::Grid::reviewing)
    }
    pub(super) fn align_page_changed(&mut self) {
        let retained=std::mem::take(&mut self.alignment);
        self.reset_selection();
        self.alignment=retained;
    }
    pub(super) fn sync_alignment(&mut self,item:&str,revision:u64,doc:&WorkDocumentRead) {
        self.alignment.sync(item,revision,doc);
    }
    pub(super) fn save_layout_recovery(&mut self,cx:&App)->Option<(Arc<Mutex<musebench_platform::ordinary_profile::WorkLayoutRecovery>>,String)> {
        self.saving_layout.as_mut()?.save_recovery(cx)
    }
    pub(super) fn reset_selection(&mut self) {
        self.rich = None;
        self.table = None;
        self.alignment=Default::default();
        if let Some(t)=&mut self.timeline{t.reset();}
        self.saving_layout=None;
        self.layout = None;
        self.field_page=0;
        self.layer = None;
        self.cues.clear();
    }
    pub(super) fn restore_layout(&mut self)->bool {
        if let Some(mut draft)=self.saving_layout.take(){draft.review=true;draft.recovery_after_failed_save();self.layout=Some(draft);true}else{false}
    }
}
#[derive(Clone, Copy)]
enum CaptionButton {
    Add,
    Split,
    Start,
    End,
    Merge,
    Delete,
}
fn seconds(ticks: u32, timebase: u64) -> String {
    let value = format!("{:.6}", f64::from(ticks) / timebase as f64);
    value.trim_end_matches('0').trim_end_matches('.').to_owned()
}
impl WorkBrowse {
    pub(super) fn object_controls(
        &self,
        mut body: Div,
        doc: &WorkDocumentRead,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let video = doc.kind == "video";
        if !video
            && doc.controls.layers.is_empty()
            && doc.controls.slide.is_none()
            && doc.controls.boards.is_none()
            && doc.controls.document.is_none()
            && doc.controls.animation.is_none()
        {
            return body;
        }
        let busy = self.busy || self.fenced || self.has_unsaved();
        let timeline_open=self.objects.as_ref().is_some_and(|p|p.timeline.is_some());
        let animation_open=self.objects.as_ref().is_some_and(|p|p.animation.is_some());
        let story_open=self.objects.as_ref().is_some_and(|p|p.storyboard.is_some());
        let open = self.objects.is_some()&&!timeline_open&&!animation_open&&!story_open;
        if let Some(draft) = self.objects.as_ref().and_then(|p| p.layout.as_ref()) {
            return body.child(draft.render(self.busy, cx));
        }
        let label = match (doc.kind.as_str(), open) {
            ("document",false)=>"Manage document blocks",
            ("document",true)=>"Close document controls",
            ("video", false) => "Manage captions",
            ("video", true) => "Close caption controls",
            ("slides", false) => "Manage slide and objects",
            ("slides", true) => "Close slide controls",
            (_, false) => "Manage layers",
            (_, true) => "Close layer controls",
        };
        body = body.child(
            Button::new("startup.work.objects")
                .label(label)
                .on_activate(
                    busy,
                    cx.listener(move |this, _, window, cx| {
                        if this.work.busy || this.work.fenced || this.work.has_unsaved() { return; }
                        this.work.objects = if open {
                            None
                        } else {
                            let mut panel = Panel::open(false,window,cx);
                            if video {
                                panel.caption_offset = Some(video_captions::offset_field(window, cx));
                                panel.caption_page = Some(cx.new(|cx| InputState::new(window, cx)
                                    .placeholder("Page number")
                                    .validate(|s, _| s.len() <= 5 && s.bytes().all(|b| b.is_ascii_digit()))));
                            }
                            Some(panel)
                        };
                        cx.notify();
                    }),
                ),
        );
        if video{body=body.child(Button::new("work.video.timeline").label(if timeline_open{"Close video timeline"}else{"Manage video timeline"}).on_activate(busy,cx.listener(move|this,_,window,cx|{if this.work.busy || this.work.fenced || this.work.has_unsaved() { return; } this.work.objects=if timeline_open{None}else{Some(Panel::open(true,window,cx))};cx.notify();})));}
        if doc.controls.storyboard.is_some(){
            body=body.child(Button::new("work.video.storyboard").label(if story_open{"Close storyboard"}else{"Edit storyboard"}).on_activate(busy,cx.listener(move|v,_,w,cx|{
                if v.work.busy || v.work.fenced || v.work.has_unsaved() { return; }
                v.work.objects=if story_open{None}else{let mut p=Panel::open(false,w,cx);p.storyboard=Some(storyboard::Form::default());Some(p)};cx.notify();
            })));
        }
        if let Some(animation)=&doc.controls.animation{
            let fps=animation.fps;
            body=body.child(Button::new("work.motion.animation").label(if animation_open{"Close animation controls"}else{"Edit motion animation"}).on_activate(busy,cx.listener(move|v,_,w,cx|{
                if v.work.busy || v.work.fenced || v.work.has_unsaved() { return; }
                v.work.objects=if animation_open{None}else{let mut p=Panel::open(false,w,cx);p.animation=Some(animation::Form::new(fps,w,cx));Some(p)};cx.notify();
            })));
        }
        let Some(panel) = &self.objects else {
            return body;
        };
        if let (Some(f),Some(page))=(&panel.storyboard,&doc.controls.storyboard){return body.child(storyboard::render(self,f,page,busy,cx));}
        if let (Some(f),Some(page))=(&panel.animation,&doc.controls.animation){return body.child(animation::render(f,page,busy,cx));}
        if let Some(document)=&doc.controls.document{return body.child(document::controls(document,panel,busy,cx));}
        if let (Some(form),Some(view))=(&panel.timeline,&doc.controls.timeline){return body.child(timeline::render(form,view,doc.controls.timebase,self.preview_tick(),busy,cx));}
        if video {
            let shown = self.preview_tick();
            let room = doc.controls.timeline.as_ref().is_some_and(|t| t.captions.can_add());
            body = video_captions::controls(body, panel, doc, shown, busy, cx);
            body = body.child(div().child("Time in seconds")).child(
                Input::new(&panel.seconds)
                    .aria_label("Caption time in seconds")
                    .disabled(busy),
            );
            for cue in &doc.controls.cues {
                let id = cue.id.clone();
                let selected = panel.cues.contains(&id);
                let active = shown.is_some_and(|tick| cue.start <= tick && tick < cue.end);
                let label = format!(
                    "{}{} caption · {} to {} s · {}",
                    if active { "Active · " } else { "" },
                    if selected { "Deselect" } else { "Select" },
                    seconds(cue.start, doc.controls.timebase),
                    seconds(cue.end, doc.controls.timebase),
                    cue.text
                );
                body = body.child(
                    Button::new(SharedString::from(format!("startup.work.cue.{id}")))
                        .label(label)
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(panel) = &mut this.work.objects {
                                    if panel.cues.contains(&id) {
                                        panel.cues.retain(|v| v != &id);
                                    } else {
                                        panel.cues.push(id.clone());
                                    }
                                }
                                cx.notify();
                            }),
                        ),
                );
            }
            if !panel.cues.is_empty() {
                body = body.child(div().child(format!("{} captions selected", panel.cues.len())));
            }
            let single_here = panel.cues.len() == 1
                && doc.controls.cues.iter().any(|cue| cue.id == panel.cues[0]);
            let mut tools = div().flex().flex_wrap().gap_2();
            for (index, (button, label, can)) in [
                (CaptionButton::Add, "Add caption at time", room),
                (
                    CaptionButton::Split,
                    "Split selected caption at time",
                    room && single_here,
                ),
                (
                    CaptionButton::Start,
                    "Set selected caption start",
                    single_here,
                ),
                (CaptionButton::End, "Set selected caption end", single_here),
                (
                    CaptionButton::Merge,
                    "Merge selected captions",
                    panel.cues.len() >= 2,
                ),
                (
                    CaptionButton::Delete,
                    "Delete selected caption",
                    single_here,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                tools = tools.child(
                    Button::new(("startup.work.cue.action", index))
                        .label(label)
                        .on_activate(
                            busy || !can,
                            cx.listener(move |this, _, w, cx| {
                                this.work.caption_action(
                                    this.saved.inputs.work_package(),
                                    button,
                                    w,
                                    cx,
                                );
                            }),
                        ),
                );
            }
            body=body.child(tools);
            if single_here {
                if let Some(cue)=doc.controls.cues.iter().find(|c|c.id==panel.cues[0]){
                    let tick=cue.start;
                    let time=seconds(tick,doc.controls.timebase);
                    body=body.child(Button::new("work.caption.seek").label("Seek to selected caption")
                        .on_activate(busy,cx.listener(move|view,_,w,cx|{
                            if let Some(panel)=&view.work.objects{panel.seconds.update(cx,|i,cx|i.set_value(time.clone(),w,cx));}
                            view.work.seek_video_frame(view.saved.inputs.work_package(),tick,w,cx);
                        })));
                    let mut styles=div().flex().flex_wrap().gap_2();
                    for field in musebench_core::work::creative_edit::controls::caption_style::Field::ALL {
                        let id=cue.id.clone();
                        let Some(value)=field.current(&cue.style) else{continue;};
                        styles=styles.child(Button::new(SharedString::from(format!("work.caption.style.{}",field.key())))
                            .label(format!("{} · {value}",field.label()))
                            .on_activate(busy,cx.listener(move|view,_,window,cx|view.work.edit_caption_style(&id,field,window,cx))));
                    }
                    body=body.child(styles);
                }
            }
            return body;
        }
        if let Some(slide) = &doc.controls.slide {
            use musebench_core::work::creative_edit::controls::{SlideObject, ThemePreset};
            let mut tools = div().flex().flex_wrap().gap_2();
            for (index, (op, label, done)) in [
                (DeckAction::Theme(ThemePreset::Classic), "Apply Classic theme", "Theme changed"),
                (DeckAction::Theme(ThemePreset::Midnight), "Apply Midnight theme", "Theme changed"),
                (DeckAction::Theme(ThemePreset::WarmPaper), "Apply Warm paper theme", "Theme changed"),
                (DeckAction::Insert(SlideObject::Shape), "Add slide shape", "Shape added"),
                (DeckAction::Insert(SlideObject::Chart), "Add slide chart", "Chart added"),
                (DeckAction::Insert(SlideObject::Table), "Add slide table", "Table added"),
                (DeckAction::Earlier, "Move slide earlier", "Slide moved"),
                (DeckAction::Later, "Move slide later", "Slide moved"),
                (
                    DeckAction::Hide,
                    "Hide slide from presentation",
                    "Slide hidden",
                ),
                (
                    DeckAction::Show,
                    "Show slide in presentation",
                    "Slide shown",
                ),
                (DeckAction::Duplicate, "Duplicate slide", "Slide duplicated"),
                (DeckAction::Remove, "Delete slide", "Slide deleted"),
                (DeckAction::AddTitle, "Add title slide", "Slide added"),
                (DeckAction::AddContent, "Add content slide", "Slide added"),
                (DeckAction::AddSection, "Add section slide", "Slide added"),
                (DeckAction::AddBlank, "Add blank slide", "Slide added"),
            ]
            .into_iter()
            .enumerate()
            {
                if !slide.permits(op) {
                    continue;
                }
                let id = slide.id.clone();
                tools = tools.child(
                    Button::new(("startup.work.slide.action", index))
                        .label(label)
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, _, cx| {
                                let action = Action::Deck {
                                    slide: id.clone(),
                                    action: op,
                                };
                                this.work.apply_direct(
                                    this.saved.inputs.work_package(),
                                    DirectEdit::Manage(action),
                                    done,
                                    cx,
                                );
                            }),
                        ),
                );
            }
            body = body.child(tools);
        }
        let Some((item,revision,_))=&self.selected else{return body;};
        let binding=(item.clone(),*revision);
        if let Some(boards) = &doc.controls.boards {
            body = body.child(layout::boards(boards, binding.clone(), busy, cx));
            body = body.child(alignment::controls(self, doc, busy, cx));
        }
        for layer in &doc.controls.layers {
            let id = layer.id.clone();
            let label = format!(
                "{} layer · {}{}{}",
                if panel.layer.as_deref() == Some(&id) {
                    "Selected"
                } else {
                    "Select"
                },
                layer.label,
                if layer.hidden { " · hidden" } else { "" },
                if layer.locked { " · locked" } else { "" }
            );
            body = body.child(
                Button::new(SharedString::from(format!("startup.work.layer.{id}")))
                    .label(label)
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(panel) = &mut this.work.objects {
                                panel.field_page = 0;
                                panel.layer = Some(id.clone());
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
        if let Some(layer) = doc
            .controls
            .layers
            .iter()
            .find(|l| Some(l.id.as_str()) == panel.layer.as_deref())
        {
            let mut tools = div().flex().flex_wrap().gap_2();
            for change in layer.slide_data_actions.iter().copied() {
                let slide = layer.surface.clone();
                let node = layer.id.clone();
                tools = tools.child(Button::new(("startup.work.slide.data", change as usize))
                    .label(change.label()).on_activate(busy, cx.listener(move |view, _, _, cx| {
                        view.work.apply_direct(view.saved.inputs.work_package(),
                            DirectEdit::Manage(Action::SlideData {slide:slide.clone(),node:node.clone(),change}),
                            "Slide object updated",cx);
                    })));
            }
            if let Some(fields) = &layer.scene_fields {
                body = body.child(document::field_controls(&layer.id, fields,
                    fields.count().saturating_sub(2), panel, busy, cx));
            }
            if let Some(geometry) = &layer.geometry {
                tools = tools.child(layout::geometry_button(layer, geometry, binding.clone(), busy, cx));
            }
            if let Some(points) = &layer.curve {
                body = body.child(layout::curve_buttons(layer, points, binding.clone(), busy, cx));
            }
            if let Some(image)=&layer.image {tools=tools.child(layout::image_button(layer,image,binding.clone(),busy,cx));}
            for (index, (action, label, done)) in [
                (LayerAction::Hide, "Hide layer", "Layer hidden"),
                (LayerAction::Show, "Show layer", "Layer shown"),
                (LayerAction::Lock, "Lock layer", "Layer locked"),
                (LayerAction::Unlock, "Unlock layer", "Layer unlocked"),
                (LayerAction::Raise, "Raise layer", "Layer raised"),
                (LayerAction::Lower, "Lower layer", "Layer lowered"),
                (
                    LayerAction::Delete,
                    "Delete selected layer",
                    "Layer deleted",
                ),
            ]
            .into_iter()
            .enumerate()
            {
                if !layer.permits(action) {
                    continue;
                }
                let surface = layer.surface.clone();
                let id = layer.id.clone();
                tools = tools.child(
                    Button::new(("startup.work.layer.action", index))
                        .label(label)
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, _, cx| {
                                let change = Action::Layer {
                                    surface: surface.clone(),
                                    id: id.clone(),
                                    action,
                                };
                                this.work.apply_direct(
                                    this.saved.inputs.work_package(),
                                    DirectEdit::Manage(change),
                                    done,
                                    cx,
                                );
                            }),
                        ),
                );
            }
            body = body.child(tools);
        }
        body
    }
    fn caption_action(
        &mut self,
        package: WorkPackage,
        button: CaptionButton,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let (Some(panel), Some((_, _, doc))) = (&self.objects, &self.selected) else {
            return;
        };
        if matches!(button, CaptionButton::Add | CaptionButton::Split)
            && doc.controls.timeline.as_ref().is_none_or(|t| !t.captions.can_add()) {
            return;
        }
        let action = match button {
            CaptionButton::Merge => Action::Merge {
                ids: panel.cues.clone(),
            },
            CaptionButton::Delete if panel.cues.len() == 1 => Action::DeleteCue {
                id: panel.cues[0].clone(),
            },
            CaptionButton::Delete => return,
            _ => {
                if panel.seconds.update(cx, |input, cx| {
                    input.marked_text_range(window, cx).is_some()
                }) {
                    return;
                }
                let value = panel.seconds.read(cx).value();
                let tick = if value.is_empty() {
                    Some(0.)
                } else {
                    value
                        .parse::<f64>()
                        .ok()
                        .map(|s| (s * doc.controls.timebase as f64).round())
                };
                let Some(tick) =
                    tick.filter(|v| v.is_finite() && *v >= 0. && *v <= i32::MAX as f64)
                else {
                    self.notice = Some("Enter a nonnegative time in seconds.".into());
                    cx.notify();
                    return;
                };
                let tick = tick as u32;
                if matches!(button, CaptionButton::Add) {
                    Action::AddCaption { tick }
                } else {
                    let [id] = panel.cues.as_slice() else {
                        return;
                    };
                    match button {
                        CaptionButton::Split => Action::Split {
                            id: id.clone(),
                            tick,
                        },
                        CaptionButton::Start => Action::Start {
                            id: id.clone(),
                            tick,
                        },
                        CaptionButton::End => Action::End {
                            id: id.clone(),
                            tick,
                        },
                        _ => return,
                    }
                }
            }
        };
        if !action.permitted(&doc.controls) {
            self.notice=Some("Choose a new time that keeps the caption end after its start. A split must fall inside the caption.".into());
            cx.notify();
            return;
        }
        let label = match button {
            CaptionButton::Add => "Caption added",
            CaptionButton::Delete => "Caption deleted",
            CaptionButton::Merge => "Captions merged",
            CaptionButton::Split => "Caption split",
            _ => "Caption timing saved",
        };
        self.apply_direct(package, DirectEdit::Manage(action), label, cx);
    }
}
