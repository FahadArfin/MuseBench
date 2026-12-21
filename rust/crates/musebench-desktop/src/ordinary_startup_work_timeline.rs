use super::*;
use musebench_core::work::creative_edit::controls::timeline::{
    Change, Edit, Reference, Timeline, TrackSetting,
};
use musebench_core::work::creative_edit::controls::timeline::inspector::{Duck,Setting};
#[path="ordinary_startup_clip_properties.rs"]
mod properties;
use properties::Property;
#[path="ordinary_startup_work_waveform.rs"]
mod waveform;
#[path="ordinary_startup_work_speech.rs"]
mod speech;
#[path = "ordinary_startup_timeline_rail.rs"]
mod rail;
#[path = "ordinary_startup_timeline_settings.rs"]
mod settings;
#[path = "ordinary_startup_timeline_range.rs"]
mod range;
#[path = "ordinary_startup_timeline_scrub.rs"]
mod scrub;
#[path = "ordinary_startup_clip_mixer.rs"]
mod mixer;
#[path = "ordinary_startup_clip_proxy.rs"]
mod proxy;
#[path = "ordinary_startup_video_canvas.rs"]
mod video_canvas;
pub(super) use video_canvas::video_input;
pub(super) struct Form {
    speech: speech::State,
    proxy: Option<proxy::State>,
    mixer: mixer::Mixer,
    overlay_clip: Option<String>,
    gesture: Option<video_canvas::Gesture>,
    marks: [Option<u32>; 2],
    settings: settings::Fields,
    rail: gpui_kit::ScrollHandle,
    rail_focus: FocusHandle,
    revealed: Option<(String, u32, usize, f32)>,
    zoom: f32,
    snap: bool,
    transcript_search: Entity<InputState>,
    _transcript_search_subscription: gpui_kit::Subscription,
    search:Entity<InputState>,
    search_page: usize,
    _search_subscription:gpui_kit::Subscription,
    waveform:Option<waveform::State>,
    waveform_focus: FocusHandle,
    waveform_drag: Option<waveform::Drag>,
    waveform_index: std::sync::Weak<musebench_core::work::creative_edit::controls::timeline::index::ClipIndex>,
    rail_peaks:std::collections::VecDeque<Arc<musebench_core::work::waveform::Waveform>>,
    _playhead_subscription: gpui_kit::Subscription,
    properties:[Entity<InputState>;Property::ALL.len()],
    track: Option<String>,
    pub(super) clip: Option<String>,
    asset: Option<Reference>,
    asset_page: usize,
    ripple: bool,
    seconds: Entity<InputState>,
    observed_frame: Option<u32>,
    last_end: u32,
    scrub: Option<scrub::Drag>,
    scrub_focus: FocusHandle,
    start: Entity<InputState>,
    duration: Entity<InputState>,
    source_in: Entity<InputState>,
    speed: Entity<InputState>,
    rotation: Entity<InputState>,
    scale: Entity<InputState>,
    fade: Entity<InputState>,
    gain: Entity<InputState>,
    track_gain: Entity<InputState>,
    displayed_track: Option<(String, f64)>,
    restore_clip: Option<String>,
}
impl Form {
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let mut field = |value: &str| {
            let e = cx.new(|cx| InputState::new(window, cx).validate(|s, _| s.len() <= 32));
            e.update(cx, |i, cx| i.set_value(value.to_owned(), window, cx));
            e
        };
        let properties=std::array::from_fn(|_|field("0"));
        let seconds=field("0");
        let start=field("0");
        let duration=field("3");
        let source_in=field("0");
        let speed=field("1");
        let rotation=field("0");
        let scale=field("1");
        let fade=field("0");
        let gain=field("100");
        let track_gain=field("100");
        let transcript_search = cx.new(|cx| InputState::new(window, cx)
            .placeholder("Find in saved transcript")
            .validate(|s, _| s.encode_utf16().count() <= 200));
        let transcript_search_subscription = cx.subscribe_in(&transcript_search, window, |v, _, event, _, cx| {
            if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                if let Some(form) = active(v) { form.speech.clear_search(); }
                cx.notify();
            }
        });
        let search=cx.new(|cx|InputState::new(window,cx).placeholder("Find timeline clip"));
        let search_subscription=cx.subscribe_in(&search,window,|v,_,event,_,cx|{
            if matches!(event,gpui_kit::component::input::InputEvent::Change) {
                if let Some(form) = active(v) { form.search_page = 0; }
                cx.notify();
            }
        });
        let subscription=cx.subscribe_in(&seconds,window,|_,_,event,_,cx|{
            if matches!(event,gpui_kit::component::input::InputEvent::Change){cx.notify();}
        });
        Self {
            speech: Default::default(),
            proxy: None,
            mixer: mixer::Mixer::new(cx),
            overlay_clip: None,
            gesture: None,
            marks: [None, None],
            settings: settings::Fields::new(window, cx),
            rail: gpui_kit::ScrollHandle::new(),
            rail_focus: cx.focus_handle(),
            revealed: None,
            zoom: 75.0,
            snap: true,
            transcript_search,
            _transcript_search_subscription: transcript_search_subscription,
            search,
            search_page: 0,
            _search_subscription:search_subscription,
            _playhead_subscription:subscription,
            waveform:None,
            waveform_focus: cx.focus_handle(),
            waveform_drag: None,
            waveform_index: std::sync::Weak::new(),
            rail_peaks:Default::default(),
            properties,
            track: None,
            clip: None,
            asset: None,
            asset_page: 0,
            ripple: false,
            seconds,
            observed_frame: None,
            last_end: 0,
            scrub: None,
            scrub_focus: cx.focus_handle(),
            start,
            duration,
            source_in,
            speed,
            rotation, scale, fade, gain, track_gain,
            displayed_track:None,
            restore_clip:None,
        }
    }
    fn select(&mut self,c:&musebench_core::work::creative_edit::controls::timeline::Clip,tb:u64,w:&mut Window,cx:&mut Context<OrdinaryStartupView>){
        if self.proxy.as_ref().is_some_and(|state| !state.accepts(Some(&c.id))) { self.proxy = None; }
        self.mixer.select(&c.id);
        self.gesture = None;
        if self.overlay_clip.as_deref() != Some(c.id.as_str()) { self.overlay_clip = None; }
        if self.clip.as_deref() != Some(c.id.as_str()) { self.marks = [None, None]; }
        self.waveform=None;
        self.waveform_drag=None;
        self.clip=Some(c.id.clone());
        self.track=Some(c.track.clone());
        for (input,p) in self.properties.iter().zip(Property::ALL){input.update(cx,|i,cx|i.set_value(p.value(c,tb as f64).to_string(),w,cx));}
        for (input,value) in [(&self.start,seconds(c.start,tb)),(&self.duration,(f64::from(c.duration)/tb as f64).to_string()),
            (&self.source_in,(f64::from(c.source_in)/tb as f64).to_string()),(&self.speed,c.speed.to_string()),
            (&self.rotation,c.rotation.to_string()),(&self.scale,c.scale.to_string()),
            (&self.fade,seconds(c.crossfade.unwrap_or(0),tb)),(&self.gain,(c.gain*100.).to_string())]{
            input.update(cx,|i,cx|i.set_value(value,w,cx));
        }
        cx.notify();
    }
    pub(super) fn restore(&mut self, id:String) {
        self.restore_clip=Some(id);
    }
    pub(super) fn reveal_insert(&mut self, t: &Timeline, tb: u64, added_track: Option<usize>) {
        if let Some(row) = added_track {
            if let Some(track) = t.tracks.get(row).filter(|_| t.tracks.len() == row + 1) {
                self.track = Some(track.id.clone());
                rail::reveal(self, 0, row, tb);
            }
        } else if let Some(entry) = t.index.entries().iter().find(|e| Some(&e.id) == self.restore_clip.as_ref()) {
            rail::reveal(self, entry.start, entry.track, tb);
        }
    }
    pub(super) fn sync(&mut self, timeline:&Timeline, tb:u64, preview:Option<u32>, window:&mut Window, cx:&mut Context<OrdinaryStartupView>){
        self.sync_playhead(timeline, tb, preview, window, cx);
        waveform::sync(self, timeline, window);
        if let Some(id)=self.restore_clip.take(){
            if let Some(clip)=timeline.clip(&id) {
                self.select(clip,tb,window,cx);
            }
        }
        if self.proxy.as_ref().is_some_and(|p| !p.current(timeline, self.clip.as_deref())) {
            self.proxy = None;
        }
        self.mixer.sync(timeline, self.clip.as_deref());
        rail::follow_selection(self, timeline, tb);
        let track=self.track.as_deref().and_then(|id|timeline.track(id)).or_else(||timeline.tracks.first());
        self.settings.sync(timeline, tb, track, window, cx);
        if let Some(track)=track{
            if self.displayed_track.as_ref().is_none_or(|(id,g)|*id!=track.id || *g!=track.gain){
                self.track_gain.update(cx,|i,cx|i.set_value((track.gain*100.).to_string(),window,cx));
                self.displayed_track=Some((track.id.clone(),track.gain));
            }
        }
    }
    pub(super) fn proxy_link(&self, item: &str, revision: u64)
        -> Option<std::sync::Weak<crate::work_document_export::video_playback::Proxy>>
    {
        self.proxy.as_ref()?.link(item, revision)
    }
    pub(super) fn reset(&mut self) {
        self.scrub = None;
        self.proxy = None;
        self.mixer.reset();
        self.gesture = None;
        self.marks = [None, None];
        self.restore_clip=None;
        self.speech=Default::default();
        self.rail_peaks.clear();
        self.waveform_drag=None;
        self.waveform_index=std::sync::Weak::new();
        self.waveform=None;
        self.clip = None;
    }
}
fn active(view: &mut OrdinaryStartupView) -> Option<&mut Form> {
    view.work.objects.as_mut()?.timeline.as_mut()
}
fn jump(v:&mut OrdinaryStartupView,id:&str,page:usize,window:&mut Window,cx:&mut Context<OrdinaryStartupView>){
    jump_and_edit(v,id,page,None,window,cx);
}
fn apply_rail_edit(v:&mut OrdinaryStartupView,id:&str,edit:Option<Edit>,cx:&mut Context<OrdinaryStartupView>) {
    let Some(edit)=edit else{return;};
    let Some((_,_,doc))=&v.work.selected else{return;};
    let change=Change::Clip{id:id.into(),edit};
    if !doc.controls.timeline.as_ref().is_some_and(|t|change.permitted(t,doc.controls.timebase)){
        v.work.notice=Some("The selected track or clip cannot accept that timeline edit.".into());
        cx.notify();
        return;
    }
    v.work.apply_direct(v.saved.inputs.work_package(),DirectEdit::Manage(Action::Timeline(change)),"Timeline change saved",cx);
}
fn jump_and_edit(v:&mut OrdinaryStartupView,id:&str,page:usize,edit:Option<Edit>,window:&mut Window,cx:&mut Context<OrdinaryStartupView>){
    if v.work.busy || v.work.fenced || v.work.has_unsaved(){return;}
    let Some((item,revision,doc))=&v.work.selected else{return;};
    let Some(t)=doc.controls.timeline.as_ref() else{return;};
    let tb=doc.controls.timebase;
    if let Some(clip)=t.clip(id).cloned(){
        if let Some(f)=active(v){
            f.select(&clip,tb,window,cx);
            if edit.is_none() { f.rail_focus.focus(window, cx); }
        }
        apply_rail_edit(v,id,edit,cx);
        return;
    }
    if !t.index.entries().iter().any(|entry| entry.id == id && entry.page == page) { return; }
    let (item,revision,id)=(item.clone(),*revision,id.to_owned());
    let owner=v.work.owner.clone();
    let generation=v.work.generation;
    v.work.busy=true;
    let task=cx.background_executor().spawn(async move{
        let mut guard=owner.lock().map_err(|_| "The Work editor is unavailable. Reopen it before editing the clip.")?;
        let editor=guard.as_mut().ok_or("The Work editor is closed. Reopen it before editing the clip.")?;
        let doc=editor.clip_page(&item,revision,&id).map_err(|error| {
            use musebench_platform::ordinary_profile::ProfileError;
            match error {
                ProfileError::InvalidRequest | ProfileError::IdentityChanged =>
                    "The selected clip changed. Reopen the timeline to find it.",
                _ => "The clip could not be read. Retry after reopening the Work editor.",
            }
        })?;
        let clip=doc.controls.timeline.as_ref().and_then(|timeline| timeline.clip(&id))
            .ok_or("The selected clip changed. Reopen the timeline to find it.")?.clone();
        Ok::<_, &'static str>((item,revision,doc,clip))
    });
    cx.spawn_in(window,async move |view,cx|{
        let result=task.await;
        let _=view.update_in(cx,|v,w,cx|{
            if v.work.generation!=generation{return;}
            v.work.busy=false;
            if let Ok((item,rev,doc,clip))=result{
                if v.work.selected.as_ref().is_some_and(|(old,r,_)|old==&item && *r==rev){
                    v.work.selected=Some((item,rev,doc));
                    if let Some(f)=active(v){
                        f.select(&clip,tb,w,cx);
                        if edit.is_none() { f.rail_focus.focus(w, cx); }
                    }
                    apply_rail_edit(v,&clip.id,edit,cx);
                }
            }else if let Err(message)=result{v.work.notice=Some(message.into());}
            cx.notify();
        });
    }).detach();
    cx.notify();
}
#[derive(Clone, Copy)]
enum Command {
    Project,
    RenameTrack,
    Property(Property),
    AddTrack(&'static str),
    MuteTrack,
    LockTrack,
    TrackGain,
    AddTitle,
    Insert,
    Replace,
    Move,
    Start,
    Split,
    TrimIn,
    TrimOut,
    Duration,
    Retime,
    SourceIn,
    Duplicate,
    Delete,
    Speed,
    ClipGain,
    MuteClip,
    Fit,
    Rotation,
    Scale,
    Fade,
    Transition,
}
impl Command {
    fn build(
        self,
        form: &Form,
        t: &Timeline,
        tb: u64,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<Change, &'static str> {
        let track = form
            .track
            .as_deref()
            .and_then(|s| t.track(s))
            .or_else(|| t.tracks.first());
        let clip = form.clip.as_deref().and_then(|s| t.clip(s));
        let source = || form.asset.clone().ok_or("Select a saved media asset");
        let numeric =
            |i: &Entity<InputState>, window: &mut Window, cx: &mut Context<OrdinaryStartupView>| {
                if i.update(cx, |i, cx| i.marked_text_range(window, cx).is_some()) {
                    return Err("Finish entering the value first");
                }
                i.read(cx)
                    .value()
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .ok_or("Enter a finite number")
            };
        let seconds = |window: &mut Window, cx: &mut Context<OrdinaryStartupView>| {
            let n = (numeric(&form.seconds, window, cx)? * tb as f64).round();
            if !(0.0..=f64::from(i32::MAX)).contains(&n) {
                return Err("Enter a timeline time of zero or later");
            }
            Ok(n as u32)
        };
        let track = || track.ok_or("Select a destination track");
        let change = match self {
            Self::Project => form.settings.project(t, tb, window, cx)?,
            Self::RenameTrack => form.settings.rename(track()?, window, cx)?,
            Self::AddTrack(kind) => Change::AddTrack(kind.into()),
            Self::MuteTrack | Self::LockTrack | Self::TrackGain => {
                let t = track()?;
                Change::Track {
                    id: t.id.clone(),
                    setting: match self {
                        Self::MuteTrack => TrackSetting::Muted(!t.muted),
                        Self::LockTrack => TrackSetting::Locked(!t.locked),
                        _ => TrackSetting::Gain(numeric(&form.track_gain, window, cx)?/100.),
                    },
                }
            }
            Self::AddTitle => Change::AddTitle {
                track: t
                    .tracks
                    .iter()
                    .find(|tr| tr.kind == "text" && !tr.locked)
                    .ok_or("Add an unlocked text track first")?
                    .id
                    .clone(),
                at: seconds(window, cx)?,
            },
            Self::Insert => Change::Insert {
                asset: source()?,
                track: track()?.id.clone(),
                at: seconds(window, cx)?,
            },
            _ => {
                let c = clip.ok_or("Select a saved clip")?;
                let edit = match self {
                    Self::Replace => Edit::Replace(source()?),
                    Self::Move => Edit::Move {
                        at: seconds(window, cx)?,
                        track: track()?.id.clone(),
                    },
                    Self::Start => {
                        let start = (numeric(&form.start, window, cx)? * tb as f64).round();
                        if !(0.0..=f64::from(i32::MAX)).contains(&start) {
                            return Err("Enter a clip start within the timeline limit");
                        }
                        Edit::Move { at: start as u32, track: c.track.clone() }
                    }
                    Self::Split => Edit::Split(seconds(window, cx)?),
                    Self::TrimIn | Self::TrimOut => {
                        let edge = if matches!(self, Self::TrimIn) {
                            range::TrimEdge::Start
                        } else {
                            range::TrimEdge::End
                        };
                        edge.edit(c.start, c.duration, seconds(window, cx)?, form.ripple)
                            .ok_or("Place the playhead inside the selected clip")?
                    }
                    Self::Duration | Self::Retime => {
                        let ticks = (numeric(&form.duration, window, cx)? * tb as f64).round();
                        if !(1.0..=f64::from(i32::MAX)).contains(&ticks) {
                            return Err("Enter a positive clip duration within the timeline limit");
                        }
                        if matches!(self, Self::Retime) {
                            let length = t.frame_at(ticks as u32, tb);
                            t.speed_for_duration(&c.id, length, tb, form.ripple)
                                .ok_or("Choose a different duration that fits a speed between 0.25× and 4×")?
                        } else if matches!(c.kind.as_str(),"audio"|"video"){
                            Edit::Trim{start:c.start,end:c.start.checked_add(ticks as u32).ok_or("Duration exceeds the timeline")?,ripple:form.ripple}
                        }else{
                            Edit::Duration(ticks as u32)
                        }
                    }
                    Self::SourceIn => Edit::SourceIn {
                        source_ticks: numeric(&form.source_in, window, cx)? * tb as f64,
                        ripple: form.ripple,
                    },
                    Self::Duplicate => Edit::Duplicate,
                    Self::Delete => Edit::Delete {
                        ripple: form.ripple,
                    },
                    Self::Speed => Edit::Speed {
                        speed: numeric(&form.speed, window, cx)?,
                        ripple: form.ripple,
                    },
                    Self::Property(p)=>Edit::Inspector(p.setting(numeric(&form.properties[p as usize],window,cx)?,tb,c)?),
                    Self::ClipGain => Edit::Gain(numeric(&form.gain, window, cx)?/100.),
                    Self::MuteClip => Edit::Muted(!c.muted),
                    Self::Fit => Edit::Fit(!c.cover),
                    Self::Rotation => Edit::Rotation(numeric(&form.rotation, window, cx)?),
                    Self::Scale => Edit::Scale(numeric(&form.scale, window, cx)?),
                    Self::Transition => if c.crossfade.is_some(){ Edit::Cut }else{
                        Edit::Crossfade(((tb as f64/2.).round() as u32).min(c.duration))
                    },
                    Self::Fade => {
                        let seconds = numeric(&form.fade, window, cx)?;
                        let ticks = (seconds * tb as f64).round();
                        if !(0.0..=f64::from(c.duration)).contains(&ticks) {
                            return Err("Choose a crossfade from zero to this clip's duration");
                        }
                        Edit::Crossfade(ticks as u32)
                    }
                    _ => return Err("Select a clip action"),
                };
                Change::Clip {
                    id: c.id.clone(),
                    edit,
                }
            }
        };
        if !change.permitted(t, tb) {
            return Err("Check the selected track, media, clip bounds and value");
        }
        Ok(change)
    }
}
fn button(
    label: &'static str,
    cmd: Command,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Button {
    Button::new(SharedString::from(format!("startup.work.timeline.{label}")))
        .label(label)
        .on_activate(
            busy,
            cx.listener(move |this, _, window, cx| {
                let Some(form) = this.work.objects.as_ref().and_then(|p| p.timeline.as_ref())
                else {
                    return;
                };
                let Some((_, _, doc)) = &this.work.selected else {
                    return;
                };
                let Some(view) = &doc.controls.timeline else {
                    return;
                };
                match cmd.build(form, view, doc.controls.timebase, window, cx) {
                    Ok(change) => this.work.apply_direct(
                        this.saved.inputs.work_package(),
                        DirectEdit::Manage(Action::Timeline(change)),
                        "Timeline change saved",
                        cx,
                    ),
                    Err(e) => {
                        this.work.notice = Some(e.into());
                        cx.notify();
                    }
                }
            }),
        )
}
pub(super) fn render(
    form: &Form,
    t: &Timeline,
    tb: u64,
    preview_tick: Option<u32>,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut panel = div().flex().flex_col().gap_2()
        .child(form.settings.controls(t, tb, busy, cx)).child("Tracks");
    let mut tracks = div().flex().flex_wrap().gap_2();
    let selected = form
        .track
        .as_deref()
        .and_then(|id| t.track(id))
        .or_else(|| t.tracks.first());
    for item in &t.tracks {
        let id = item.id.clone();
        let on = selected.is_some_and(|v| v.id == id);
        let label = format!(
            "{} {}{}{}",
            if on { "Selected track" } else { "Select track" },
            item.name,
            if item.muted { " · muted" } else { "" },
            if item.locked { " · locked" } else { "" }
        );
        tracks = tracks.child(
            Button::new(SharedString::from(format!("work.video.track.{id}")))
                .label(label)
                .on_activate(
                    busy || on,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(f) = active(this) {
                            f.track = Some(id.clone());
                            cx.notify();
                        }
                    }),
                ),
        );
    }
    panel = panel.child(rail::render(form,t,tb,preview_tick,busy,cx));
    if let Some(clip) = form.clip.as_deref().and_then(|id| t.clip(id)) {
        panel = panel.child(mixer::controls(form, t, clip, tb, busy, cx));
    }
    if t.end > 0 { panel = panel.child(proxy::controls(form, t, tb, busy, cx)); }
    panel = panel.child(range::controls(form, t, tb, preview_tick, busy, cx)).child(tracks);
    let mut tools = div().flex().flex_wrap().gap_2();
    for (label, k) in [
        ("Add video track", "video"),
        ("Add overlay track", "overlay"),
        ("Add audio track", "audio"),
        ("Add text track", "text"),
    ] {
        tools = tools.child(button(
            label,
            Command::AddTrack(k),
            busy || t.tracks.len() >= 64,
            cx,
        ));
    }
    if let Some(track) = selected {
        tools = tools
            .child(button(
                if track.muted {
                    "Unmute track"
                } else {
                    "Mute track"
                },
                Command::MuteTrack,
                busy,
                cx,
            ))
            .child(button(
                if track.locked {
                    "Unlock track"
                } else {
                    "Lock track"
                },
                Command::LockTrack,
                busy,
                cx,
            ));
    }
    panel = panel
        .child(tools)
        .child("Playhead time (seconds)")
        .child(
            Input::new(&form.seconds)
                .aria_label("Timeline playhead in seconds")
                .disabled(busy),
        )
        .child(button("Add title at playhead", Command::AddTitle, busy, cx));
    panel=panel.child(Input::new(&form.search).aria_label("Find timeline clip").disabled(busy));
    let query=form.search.read(cx).value();
    let (matches, first, count) = t.index.search_page(&query, form.search_page);
    if count > 30 {
        let page = first / 30;
        let mut pages = div().flex().flex_wrap().gap_2()
            .child(format!("Clips {}–{} of {count}", first + 1, first + matches.len()));
        for (key, label, target, disabled) in [
            ("work.video.search.back", "Previous clip matches", page.saturating_sub(1), first == 0),
            ("work.video.search.next", "Next clip matches", page + 1, first + matches.len() >= count),
        ] {
            let search = form.search.clone();
            let expected = query.clone();
            pages = pages.child(Button::new(key).label(label).on_activate(busy || disabled,
                cx.listener(move |v, _, _, cx| {
                    if let Some(f) = active(v) {
                        if f.search == search && f.search.read(cx).value() == expected {
                            f.search_page = target;
                            cx.notify();
                        }
                    }
                })));
        }
        panel = panel.child(pages);
    }
    if !query.trim().is_empty() && matches.is_empty(){panel=panel.child("No matching clips");}
    for entry in matches {
        let id=entry.id.clone();
        let index=t.index.clone();
        let page=entry.page;
        let (start,track)=(entry.start,entry.track);
        panel=panel.child(Button::new(SharedString::from(format!("work.video.find.{id}")))
            .label(format!("Jump to {}",entry.label)).on_activate(busy,cx.listener(move|v,_,window,cx|{
                if v.work.busy || v.work.fenced || v.work.has_unsaved()
                    || v.work.selected.as_ref().and_then(|(_, _, doc)| doc.controls.timeline.as_ref())
                        .is_none_or(|t| !Arc::ptr_eq(&index, &t.index)) { return; }
                if let Some(f)=active(v){
                    f.search.update(cx,|i,cx|i.set_value("",window,cx));
                    rail::reveal(f,start,track,tb);
                }
                jump(v,&id,page,window,cx);
            })));
    }
    let mut clips = div().flex().flex_wrap().gap_2();
    for c in &t.clips {
        let id = c.id.clone();
        let at=seconds(c.start,tb);
        let clip=c.clone();
        let selected = form.clip.as_deref() == Some(&id);
        let label = format!(
            "{} {} · {} to {} s · {}",
            if selected {
                "Selected clip"
            } else {
                "Select clip"
            },
            c.kind,
            at,
            seconds(c.start + c.duration, tb),
            c.label
        );
        clips = clips.child(
            Button::new(SharedString::from(format!("work.video.clip.{id}")))
                .label(label)
                .on_activate(
                    busy || selected,
                    cx.listener(move |this, _, window, cx| {
                        if let Some(f) = active(this) {
                            f.select(&clip,tb,window,cx);
                        }
                    }),
                ),
        );
    }
    panel = panel.child(clips);
    if !t.assets.is_empty() {
        panel = panel.child("Saved media");
        let mut assets = div().flex().flex_wrap().gap_2();
        let page = form.asset_page.min((t.assets.len() - 1) / 8);
        for a in t.assets.iter().skip(page * 8).take(8) {
            let r = a.reference.clone();
            let on = form.asset.as_ref() == Some(&r);
            assets = assets.child(
                Button::new(SharedString::from(format!("work.video.asset.{}", r.id)))
                    .label(format!(
                        "{} {} · {}",
                        if on { "Selected" } else { "Select" },
                        a.kind,
                        a.name
                    ))
                    .on_activate(
                        busy || on,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(f) = active(this) {
                                f.speech = Default::default();
                                f.asset = Some(r.clone());
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        for (direction, target, valid) in [
            ("Previous saved media", page.saturating_sub(1), page > 0),
            (
                "More saved media",
                page + 1,
                (page + 1) * 8 < t.assets.len(),
            ),
        ] {
            if valid {
                assets = assets.child(Button::new(direction).label(direction).on_activate(
                    busy,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(f) = active(this) {
                            f.asset_page = target;
                            cx.notify();
                        }
                    }),
                ));
            }
        }
        panel = panel.child(assets).child(button(
            "Insert selected media at playhead",
            Command::Insert,
            busy || form.asset.is_none(),
            cx,
        ));
    }
    if form.asset.as_ref().is_some_and(|r|t.assets.iter().any(|a|a.wav && &a.reference == r)) {
        panel=panel.child(speech::render(form,busy,preview_tick,cx));
    }
    panel=panel.child("Track gain (%)")
        .child(Input::new(&form.track_gain).aria_label("Track gain (%)").disabled(busy || selected.is_none()))
        .child(button(
        "Set track gain",
        Command::TrackGain,
        busy || selected.is_none(),
        cx,
    ));
    if let Some(c) = form.clip.as_deref().and_then(|id| t.clip(id)) {
        let locked = !t.group_editable(&c.id);
        if c.kind != "audio" {
            panel = panel.child(video_canvas::tools(form, t, c, preview_tick, busy || locked, cx));
        }
        {
            panel = panel
                .child("Selected clip start (seconds)")
                .child(Input::new(&form.start)
                    .aria_label("Selected clip start in seconds")
                    .disabled(busy || locked))
                .child(button("Set start on current track", Command::Start, busy || locked, cx))
                .child("Selected clip duration (seconds)")
                .child(
                    Input::new(&form.duration)
                        .aria_label("Selected clip duration in seconds")
                        .disabled(busy || locked),
                )
                .child(button(
                    "Set selected clip duration",
                    Command::Duration,
                    busy || locked,
                    cx,
                ));
            if matches!(c.kind.as_str(), "audio" | "video") {
                panel = panel.child(button("Fit full source interval to duration", Command::Retime, busy || locked, cx))
                    .child("Set duration trims the end. Fit changes playback speed to reach the nearest frame.");
            }
        }
        let mut edits = div().flex().flex_wrap().gap_2();
        for (label, cmd) in [
            ("Move clip to playhead on selected track", Command::Move),
            ("Split clip at playhead", Command::Split),
            ("Trim clip start to playhead", Command::TrimIn),
            ("Trim clip end to playhead", Command::TrimOut),
            ("Duplicate clip", Command::Duplicate),
            ("Delete selected clip", Command::Delete),
        ] {
            edits = edits.child(button(label, cmd, busy || locked, cx));
        }
        if form.asset.is_some() {
            edits = edits.child(button(
                "Replace clip with selected media",
                Command::Replace,
                busy || locked,
                cx,
            ));
        }
        if matches!(c.kind.as_str(), "text" | "placeholder") {
            let id = c.id.clone();
            edits = edits.child(
                Button::new("work.video.clip.title")
                    .label("Edit selected clip title")
                    .on_activate(
                        busy || locked,
                        cx.listener(move |this, _, window, cx| {
                            this.work.edit_timeline_title(&id, window, cx)
                        }),
                    ),
            );
        }
        if c.kind == "audio" || c.kind == "video" {
            panel = panel
                .child(format!(
                    "Saved source in: {} s · Playback speed: {}×",
                    seconds(c.source_in, tb),
                    c.speed
                ))
                .child("Trim source in (seconds; later than the saved source in)")
                .child(
                    Input::new(&form.source_in)
                        .aria_label("Trim source in seconds")
                        .disabled(busy || locked),
                )
                .child(button(
                    "Trim selected clip source in",
                    Command::SourceIn,
                    busy || locked,
                    cx,
                ))
                .child("Playback speed (0.25–4×)")
                .child(
                    Input::new(&form.speed)
                        .aria_label("Selected clip playback speed")
                        .disabled(busy || locked),
                )
                .child(button(
                    "Set playback speed",
                    Command::Speed,
                    busy || locked,
                    cx,
                ));
            edits = edits.child(button(
                if c.muted { "Unmute clip" } else { "Mute clip" },
                Command::MuteClip,
                busy || locked,
                cx,
            ));
            panel = panel.child("Clip gain (%)")
                .child(Input::new(&form.gain).aria_label("Clip gain (%)").disabled(busy || locked))
                .child(button(
                "Set clip gain",
                Command::ClipGain,
                busy || locked,
                cx,
            ));
        }
        if c.kind != "audio" {
            edits = edits.child(button(
                if c.cover {
                    "Contain clip"
                } else {
                    "Cover frame"
                },
                Command::Fit,
                busy || locked,
                cx,
            ));
            for (name,field,save,command) in [
                ("Rotation (degrees)", &form.rotation,"Set rotation in degrees",Command::Rotation),
                ("Clip scale",&form.scale,"Set clip scale",Command::Scale),
            ]{
                panel=panel.child(name).child(Input::new(field).aria_label(name).disabled(busy||locked))
                    .child(button(save,command,busy||locked,cx));
            }
            panel=panel.child(button(if c.crossfade.is_some(){"Switch to cut"}else{"Switch to crossfade"},Command::Transition,busy||locked,cx));
            if c.crossfade.is_some(){
                panel=panel.child("Crossfade (seconds)")
                    .child(Input::new(&form.fade).aria_label("Crossfade (seconds)").disabled(busy||locked))
                    .child(button("Set crossfade in seconds",Command::Fade,busy||locked,cx));
            }
        }
        let audio=matches!(c.kind.as_str(),"audio"|"video");
        for property in Property::ALL {
            let visible=match property {
                Property::X|Property::Y|Property::CropLeft|Property::CropTop|Property::CropRight|Property::CropBottom=>c.kind!="audio",
                Property::FadeIn|Property::FadeOut=>audio,
                _=>audio && c.duck.is_some()
            };
            if visible {
                let (name,save)=property.labels();
                panel=panel.child(name).child(Input::new(&form.properties[property as usize]).aria_label(name).disabled(busy||locked))
                    .child(button(save,Command::Property(property),busy||locked,cx));
            }
        }
        if audio {
            let tick=range::clock(form, tb, t.end, cx);
            if let Some(gain)=tick.and_then(|at|t.gain_at(c,at)){
                let label=format!("Current envelope: {:.0}%{}",(gain*100.).round(),if gain>1. {" · Clipping possible"}else{""});
                panel=panel.child(div().id("work.audio.envelope").role(Role::Group).aria_label(label.clone()).child(label));
            }
            panel=panel.child(waveform::controls(form, t, c, tb, busy, cx));
            let current=c.duck.as_ref().map(|d|d.track.as_str());
            for (label,track) in std::iter::once(("Turn off ducking".to_owned(),None))
                .chain(t.tracks.iter().filter(|track|track.id!=c.track).map(|track|(format!("Duck under {}",track.name),Some(track.id.clone())))){
                let id=c.id.clone();
                let same=current==track.as_deref();
                let key=format!("work.clip.duck.{track:?}");
                edits=edits.child(Button::new(SharedString::from(key)).label(label).on_activate(busy||locked||same,cx.listener(move|v,_,_,cx|{
                    let duck=track.as_ref().map(|track|Duck{track:track.clone(),amount:0.3,attack:(tb as f64*0.1).round() as u32,release:(tb as f64*0.2).round() as u32});
                    v.work.apply_direct(v.saved.inputs.work_package(),DirectEdit::Manage(Action::Timeline(Change::Clip{id:id.clone(),edit:Edit::Inspector(Setting::Duck(duck))})),
                        "Clip ducking updated",cx);
                })));
            }
        }
        panel = panel.child(edits);
    }
    panel
        .child(
            Button::new("work.video.ripple")
                .label(if form.ripple {
                    "Turn off ripple edits"
                } else {
                    "Turn on ripple edits"
                })
                .on_activate(
                    busy,
                    cx.listener(|this, _, _, cx| {
                        if let Some(f) = active(this) {
                            f.ripple = !f.ripple;
                            cx.notify();
                        }
                    }),
                ),
        )
}
