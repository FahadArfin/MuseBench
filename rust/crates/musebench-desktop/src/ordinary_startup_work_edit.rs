use super::*;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use musebench_core::work::{
    creative_edit::{multiline_text, simple_text, CreativeChange},
    document_create::valid_title,
};
use musebench_platform::ordinary_profile::WorkSaveError;
use musebench_core::work::creative_edit::controls::layout::PasteError;
use musebench_core::work::creative_edit::controls::caption_style::Field as CaptionStyle;
use musebench_core::work::creative_edit::controls::{
    Action as DocumentAction, document::{Change as DocumentChange, fields::{Field as DocumentField, Mark, Replacement}}
};
#[path = "ordinary_startup_work_insert.rs"]
mod inserting;
pub(super) use inserting::DirectEdit;
#[path="ordinary_startup_work_plain_recovery.rs"] mod plain_recovery;

pub(super) struct Edit {
    from_canvas: bool,
    item: String,
    revision: u64,
    target: Target,
    original: String,
    input: DraftInput,
    review_required: bool,
    token: Arc<()>,
    recovery: plain_recovery::Recovery,
    _changes: Option<Subscription>,
}
enum DraftInput {
    Single(Entity<InputState>),
    Multi(Entity<TextareaState>),
}
impl DraftInput {
    fn value(&self, cx: &App) -> String {
        match self {
            Self::Single(i) => i.read(cx).value().to_string(),
            Self::Multi(i) => i.read(cx).value().to_string(),
        }
    }
    fn set_value(&self, text:&str, window:&mut Window, cx:&mut Context<OrdinaryStartupView>) {
        match self {
            Self::Single(i)=>i.update(cx,|s,cx|s.set_value(text.to_owned(),window,cx)),
            Self::Multi(i)=>i.update(cx,|s,cx|s.set_value(text.to_owned(),window,cx)),
        }
    }
    fn focus(&self,window:&mut Window,cx:&mut Context<OrdinaryStartupView>) {
        match self {
            Self::Single(i)=>i.read(cx).focus_handle(cx).focus(window,cx),
            Self::Multi(i)=>i.read(cx).focus_handle(cx).focus(window,cx),
        }
    }
    fn changes(&self, token:&Arc<()>, window:&mut Window, cx:&mut Context<OrdinaryStartupView>) -> Subscription {
        let token=token.clone();
        match self {
            Self::Single(input)=>cx.subscribe_in(input,window,move|view,_,event,window,cx|{
                if !matches!(event, InputEvent::Change){return;}
                if let Some(edit)=view.work.edit.as_mut().filter(|e|Arc::ptr_eq(&token,&e.token)){
                    edit.schedule_plain_recovery(window,cx);
                    cx.notify();
                }
            }),
            Self::Multi(input)=>cx.subscribe_in(input,window,move|view,_,event,window,cx|{
                if !matches!(event, InputEvent::Change){return;}
                if let Some(edit)=view.work.edit.as_mut().filter(|e|Arc::ptr_eq(&token,&e.token)){
                    edit.schedule_plain_recovery(window,cx);
                    cx.notify();
                }
            }),
        }
    }
    fn composing(&self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        match self {
            Self::Single(i) => i.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()),
            Self::Multi(i) => i.update(cx, |s, cx| s.marked_text_range(window, cx).is_some()),
        }
    }
    fn render(&self, label: &'static str, busy: bool) -> AnyElement {
        match self {
            Self::Single(i) => Input::new(i)
                .aria_label(label)
                .disabled(busy)
                .into_any_element(),
            Self::Multi(i) => Textarea::new(i)
                .aria_label(label)
                .disabled(busy)
                .into_any_element(),
        }
    }
}
use musebench_core::work::creative_edit::controls::storyboard::{Change as StoryChange, Edit as StoryEdit, Scene as StoryScene};

#[derive(Clone, Copy)]
pub(super) enum StoryField { Title, Duration, Narration, Caption }
impl StoryField {
    pub(super) fn label(self) -> &'static str {
        match self { Self::Title=>"storyboard title", Self::Duration=>"storyboard duration",
            Self::Narration=>"storyboard narration", Self::Caption=>"storyboard caption" }
    }
    fn input_label(self) -> &'static str {
        match self { Self::Title=>"Scene title", Self::Duration=>"Scene duration in seconds",
            Self::Narration=>"Narration script", Self::Caption=>"Scene caption" }
    }
    fn value(self, scene:&StoryScene, timebase:u32) -> String {
        match self { Self::Title=>scene.title.clone(), Self::Duration=>format!("{:.9}",f64::from(scene.duration)/f64::from(timebase)).trim_end_matches('0').trim_end_matches('.').to_owned(),
            Self::Narration=>scene.narration.clone(), Self::Caption=>scene.caption.clone().unwrap_or_default() }
    }
    fn edit(self, text:&str, timebase:u32) -> Option<StoryEdit> {
        Some(match self {
            Self::Duration=>{
                let ticks=(text.trim().parse::<f64>().ok()?*f64::from(timebase)).round();
                if !(1.0..=f64::from(i32::MAX)).contains(&ticks){return None;}
                StoryEdit::Duration(ticks as u32)
            }
            Self::Title=>StoryEdit::Title(text.into()), Self::Narration=>StoryEdit::Narration(text.into()), Self::Caption=>StoryEdit::Caption(text.into())
        })
    }
}
enum Field<'a> {
    Subtitles,
    CaptionStyle(&'a str, CaptionStyle),
    Story(&'a str, StoryField),
    ClipTitle(&'a str),
    Document(&'a str, usize),
    Title,
    Text(&'a str),
    CanvasText(&'a str),
    Notes,
}
#[derive(Clone)]
enum Target {
    Subtitles,
    CaptionStyle(String, CaptionStyle),
    Story(String, StoryField),
    ClipTitle(String),
    Document { slide:Option<String>, field:DocumentField, marks:Option<[bool;5]> },
    Paragraph(String),
    Title,
    Object {
        surface: String,
        node: String,
        slide: bool,
    },
    Notes(String),
    Caption(String),
}
fn document_recovery_marks(marks: Option<[bool; 5]>) -> Option<Vec<bool>> {
    marks.map(|marks| if marks[4] { marks.to_vec() } else { marks[..4].to_vec() })
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn document_recovery_mark_key_keeps_old_non_strike_shape() {
    assert_eq!(serde_json::to_string(&document_recovery_marks(Some([true, false, true, false, false]))).unwrap(), "[true,false,true,false]");
    assert_eq!(serde_json::to_string(&document_recovery_marks(Some([true, false, true, false, true]))).unwrap(), "[true,false,true,false,true]");
    assert_eq!(serde_json::to_string(&document_recovery_marks(None)).unwrap(), "null");
}

impl Target {
    // Stable field discriminant and source-local identifiers. Use the
    // original marks (not mutable draft styling) for the field binding.
    fn recovery_key(&self) -> Option<String> {
        use serde_json::json;
        let key=match self {
            Self::Subtitles=>return None,
            Self::CaptionStyle(id,field)=>json!(["caption-style",id,match field{
                CaptionStyle::FontSize=>"font-size",CaptionStyle::SafeArea=>"safe-area",
                CaptionStyle::Position=>"position",CaptionStyle::Color=>"color",CaptionStyle::Background=>"background"
            }]),
            Self::Story(id,field)=>json!(["story",id,match field{
                StoryField::Title=>"title",StoryField::Duration=>"duration",StoryField::Narration=>"narration",StoryField::Caption=>"caption"
            }]),
            Self::ClipTitle(id)=>json!(["clip-title",id]),
            Self::Document{slide,field,..}=>json!(["document-field",slide,field.block,field.offset,document_recovery_marks(field.run_marks())]),
            Self::Paragraph(id)=>json!(["paragraph",id]),
            Self::Title=>json!(["title"]),
            Self::Object{surface,node,slide}=>json!(["object",surface,node,slide]),
            Self::Notes(slide)=>json!(["notes",slide]),
            Self::Caption(id)=>json!(["caption",id]),
        };
        let encoded=serde_json::to_string(&key).ok()?;
        (encoded.len()<=4096).then_some(encoded)
    }
    fn formatting_changed(&self)->bool{
        matches!(self, Self::Document{field,marks,..} if *marks!=field.run_marks())
    }
    fn label(&self) -> &'static str {
        match self {
            Self::Subtitles=>"subtitle import",
            Self::CaptionStyle(_,field)=>field.label(),
            Self::Story(_,field)=>field.label(),
            Self::ClipTitle(_)=>"clip title",
            Self::Document{slide:Some(_),..}=>"slide field",
            Self::Document{..}=>"document field",
            Self::Title => "title",
            Self::Paragraph(_) => "paragraph",
            Self::Object { slide: true, .. } => "slide text",
            Self::Object { .. } => "layer text",
            Self::Notes(_) => "speaker notes",
            Self::Caption(_) => "caption",
        }
    }
    fn input_label(&self) -> &'static str {
        match self {
            Self::Subtitles=>"SRT or WebVTT text",
            Self::CaptionStyle(_,field)=>field.label(),
            Self::Story(_,field)=>field.input_label(),
            Self::ClipTitle(_)=>"Video clip title",
            Self::Document{slide:Some(_),..}=>"Slide field value",
            Self::Document{..}=>"Document field value",
            Self::Title => "Work item title",
            Self::Paragraph(_) => "Work paragraph text",
            Self::Object { slide: true, .. } => "Slide text",
            Self::Object { .. } => "Layer text",
            Self::Notes(_) => "Speaker notes",
            Self::Caption(_) => "Caption text",
        }
    }
}
impl WorkBrowse {
    pub(super) fn canvas_text_open(&self)->bool{
        self.visual.is_some() && self.edit.as_ref().is_some_and(|e|e.from_canvas)
    }
    fn begin_canvas_text(&mut self,node:&str,window:&mut Window,cx:&mut Context<OrdinaryStartupView>){
        self.begin_edit(Field::CanvasText(node),window,cx);
        if let Some(edit)=&mut self.edit{
            if let DraftInput::Multi(input)=&edit.input{
                input.read(cx).focus_handle(cx).focus(window,cx);
            }
        }
    }
    pub(super) fn edit_canvas_text(&mut self,node:&str,window:&mut Window,cx:&mut Context<OrdinaryStartupView>){
        if self.busy || self.fenced || self.has_unsaved(){return;}
        let Some((id,rev,doc))=&self.selected else{return;};
        let Some(board)=doc.controls.canvas() else{return;};
        if !board.hit_layers.iter().any(|l|l.id==node && l.text_page.is_some()){return;}
        if doc.editable.iter().any(|p|p.block_id==node && p.surface_id.as_deref()==Some(board.active.as_str())){
            self.begin_canvas_text(node,window,cx);return;
        }
        let (item,rev,node,surface)=(id.clone(),*rev,node.to_owned(),board.active.clone());
        let lookup=node.clone();
        let owner=self.owner.clone();
        let generation=self.generation;
        self.busy=true;
        let job=cx.background_executor().spawn(async move{
            let mut owner=owner.try_lock().map_err(|error| match error {
                std::sync::TryLockError::WouldBlock => "The workspace is busy. Try editing the layer again shortly.",
                std::sync::TryLockError::Poisoned(_) => "The workspace could not be accessed. Reopen it and try again.",
            })?;
            let owner=owner.as_mut().ok_or("The workspace is no longer open. Reopen it to edit the text layer.")?;
            let read=owner.canvas_text_layer(&item,rev,&lookup).map_err(|error| {
                if error == musebench_platform::ordinary_profile::ProfileError::InvalidRequest {
                    "The text layer changed. Reopen the canvas to edit it."
                } else {
                    "The text layer could not be read. Reopen the workspace and try again."
                }
            })?;
            Ok::<_, &'static str>((item,rev,read))
        });
        cx.spawn_in(window,async move|this,cx|{
            let result=job.await;
            let _=this.update_in(cx,|v,window,cx|{
                let work=&mut v.work;
                if work.generation!=generation{return;}
                work.busy=false;
                match result {
                    Ok((id,rev,doc)) => {
                        if work.selected.as_ref().is_some_and(|(s,r,current)|s==&id && *r==rev && current.controls.canvas().is_some_and(|b|b.active==surface)) && doc.controls.canvas().is_some_and(|b|b.active==surface){
                            work.selected=Some((id,rev,doc));
                            work.begin_canvas_text(&node,window,cx);
                        }
                    }
                    Err(message) => work.notice=Some(message.into()),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn edit_story_field(&mut self,id:&str,field:StoryField,window:&mut Window,cx:&mut Context<OrdinaryStartupView>){
        self.begin_edit(Field::Story(id,field),window,cx);
    }
    pub(super) fn edit_caption_style(&mut self,id:&str,field:CaptionStyle,window:&mut Window,cx:&mut Context<OrdinaryStartupView>){
        self.begin_edit(Field::CaptionStyle(id,field),window,cx);
    }
    pub(super) fn paste_subtitles(&mut self,window:&mut Window,cx:&mut Context<OrdinaryStartupView>){
        self.begin_edit(Field::Subtitles,window,cx);
    }
    pub(super) fn review_subtitle_file(&mut self,text:String,window:&mut Window,cx:&mut Context<OrdinaryStartupView>){
        if self.busy || self.fenced || self.has_unsaved() { return; }
        self.paste_subtitles(window,cx);
        if let Some(Edit{target:Target::Subtitles,input:DraftInput::Multi(input),..})=&self.edit{
            input.update(cx,|i,cx|i.set_value(text,window,cx));
        }
    }
    pub(super) fn edit_timeline_title(&mut self,id:&str,window:&mut Window,cx:&mut Context<OrdinaryStartupView>){self.begin_edit(Field::ClipTitle(id),window,cx);}
    pub(super) fn edit_document_field(&mut self, block:&str, offset:usize, window:&mut Window, cx:&mut Context<OrdinaryStartupView>) {
        self.begin_edit(Field::Document(block,offset),window,cx);
    }
    fn begin_edit(
        &mut self,
        field: Field<'_>,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let Some((item, revision, doc)) = &self.selected else {
            return;
        };
        let from_canvas=matches!(field,Field::CanvasText(_));
        let (target, original) = match field {
            Field::Subtitles if doc.kind=="video"=>(Target::Subtitles,String::new()),
            Field::Subtitles=>return,
            Field::CaptionStyle(id,field)=>{
                let Some(value)=doc.controls.cues.iter().find(|c|c.id==id).and_then(|c|field.current(&c.style)) else{return;};
                (Target::CaptionStyle(id.into(),field),value)
            }
            Field::Story(id,field)=>{
                let Some(page)=&doc.controls.storyboard else{return;};
                let Some(scene)=page.scenes.iter().find(|s|s.id==id) else{return;};
                (Target::Story(id.into(),field),field.value(scene,page.timebase))
            }
            Field::ClipTitle(id)=>{let Some(clip)=doc.controls.timeline.as_ref().and_then(|t|t.clip(id)).filter(|c|matches!(c.kind.as_str(),"text"|"placeholder"))else{return;};(Target::ClipTitle(id.into()),clip.text.clone().unwrap_or_default())},
            Field::Document(block,offset)=>{
                let (field, slide) = if let Some(layer) = doc.controls.layers.iter().find(|l| l.id == block && l.scene_fields.is_some()) {
                    let fields = layer.scene_fields.as_ref().unwrap();
                    if offset >= fields.count().saturating_sub(2) { return; }
                    (fields.at(offset), Some(layer.surface.clone()))
                } else {
                    (doc.controls.document.as_ref().and_then(|d|d.blocks.iter().find(|b| b.id==block)).and_then(|b|b.fields.at(offset)), None)
                };
                let Some(field) = field else {return;};
                let original=field.text.clone();
                (Target::Document{slide,marks:field.run_marks(),field},original)
            }
            Field::Text(block) | Field::CanvasText(block) => {
                let Some(p) = doc.editable.iter().find(|p| p.block_id == block) else {
                    return;
                };
                let target = match &p.surface_id {
                    Some(surface) => Target::Object {
                        surface: surface.clone(),
                        node: block.into(),
                        slide: doc.kind == "slides",
                    },
                    None if doc.kind == "video" => Target::Caption(block.into()),
                    None => Target::Paragraph(block.into()),
                };
                (target, p.text.clone())
            }
            Field::Title => (Target::Title, doc.title.clone()),
            Field::Notes => {
                let (Some(slide), Some(notes)) = (&doc.slide_id, &doc.notes) else {
                    return;
                };
                (Target::Notes(slide.clone()), notes.clone())
            }
        };
        let title = matches!(target, Target::Title);
        let input = if matches!(
            target,
            Target::Subtitles | Target::Story(..) | Target::Object { .. } | Target::Notes(_) | Target::Caption(_) | Target::ClipTitle(_) | Target::Document { .. }
        ) {
            let input = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(if from_canvas {1} else {3}, 9)
                    .placeholder(target.input_label())
            });
            input.update(cx, |input, cx| {
                input.set_value(original.clone(), window, cx)
            });
            DraftInput::Multi(input)
        } else {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(target.input_label())
                    .validate(move |s, _| {
                        if title {
                            s.encode_utf16().count() <= 240 && !s.bytes().any(|b| b < 32)
                        } else {
                            simple_text(s)
                        }
                    })
            });
            input.update(cx, |input, cx| {
                input.set_value(original.clone(), window, cx)
            });
            DraftInput::Single(input)
        };
        if input.value(cx) != original {
            self.notice = Some("The native text field cannot preserve this saved text.".into());
            cx.notify();
            return;
        }
        let recovery=plain_recovery::Recovery::new(target.recovery_key());
        let token=Arc::new(());
        let changes=recovery.needs_check().then(|| input.changes(&token,window,cx));
        let check=recovery.needs_check();
        self.edit = Some(Edit {
            from_canvas,
            item: item.clone(),
            revision: *revision,
            target,
            original,
            input,
            review_required: false,
            token,recovery,_changes:changes,
        });
        self.notice = None;
        if check{self.plain_recovery_action(plain_recovery::Choice::Check,window,cx);}
        cx.notify();
    }
    fn save(
        &mut self,
        package: WorkPackage,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced {
            return;
        }
        let Some(edit) = &self.edit else {
            return;
        };
        if edit.review_required || !edit.recovery.editing() {
            return;
        }
        if self.has_other_draft() {
            self.notice = Some("Finish the other Work draft before saving this edit.".into());
            cx.notify();
            return;
        }
        if edit.input.composing(window, cx) {
            return;
        }
        let text = edit.input.value(cx);
        if matches!(edit.target,Target::Subtitles) && (text.trim().is_empty() || text.encode_utf16().count()>5*1024*1024){
            self.notice=Some("Enter SRT or WebVTT text within the 5 MiB subtitle limit.".into());cx.notify();return;
        }
        if let Target::CaptionStyle(_,field)=edit.target {
            if field.parse(&text).is_none(){
                self.notice=Some(match field {
                    CaptionStyle::FontSize=>"Enter a font size between 8 and 300.",
                    CaptionStyle::SafeArea=>"Enter a percentage between 0 and 40.",
                    CaptionStyle::Position=>"Enter top, center, or bottom.",
                    _=>"Enter a hex color such as #ffffff or #ffffff80.",
                }.into());
                cx.notify();return;
            }
        }
        if matches!(edit.target, Target::Caption(_)|Target::ClipTitle(_))
            && !musebench_core::work::creative_edit::caption_text(&text)
        {
            self.notice = Some("Use plain text, line breaks, or tabs. Captions allow 10,000 characters. Most emoji count as two.".into());
            cx.notify();
            return;
        }
        if matches!(edit.target, Target::Object { .. } | Target::Notes(_)) && !multiline_text(&text)
        {
            self.notice = Some(
                "Use plain text, line breaks, or tabs. This field allows 100,000 characters. Most emoji count as two."
                    .into(),
            );
            cx.notify();
            return;
        }
        let label = edit.target.label();
        let canvas_text=match &edit.target {
            Target::Object{node,..} if edit.from_canvas && self.visual.is_some()=>Some(node.clone()),
            _=>None,
        };
        if matches!(edit.target, Target::Title) && !valid_title(&text) {
            self.notice = Some("Enter a title without leading or trailing spaces.".into());
            cx.notify();
            return;
        }
        let field_change=if let Target::Document{field,marks,slide}=&edit.target {
            if slide.is_some() && field.column_heading() && text.encode_utf16().count() > 1000 {
                self.notice = Some("Slide column headings allow at most 1,000 characters.".into());
                cx.notify();
                return;
            }
            if !field.permitted_text(&text){self.notice=Some(field.text_hint().into());cx.notify();return;}
            field.change(match marks {Some(marks)=>Replacement::Rich{text:text.clone(),marks:*marks},None=>Replacement::Text(text.clone())})
        } else {None};
        if (matches!(edit.target,Target::Document{..}) && field_change.is_none()) || (!matches!(edit.target,Target::Document{..}) && text==edit.original) {
            self.notice = Some(format!("The {label} is unchanged."));
            cx.notify();
            return;
        }
        let (item, revision, target, original) = (
            edit.item.clone(),
            edit.revision,
            edit.target.clone(),
            edit.original.clone(),
        );
        let Some((selected_id, selected_revision, document)) = &self.selected else { return; };
        if selected_id != &item || *selected_revision != revision { return; }
        let story_change=if let Target::Story(id,field)=&target {
            let Some(page)=&document.controls.storyboard else {return;};
            let change=field.edit(&text,page.timebase).map(|edit|StoryChange::Scene{id:id.clone(),edit});
            match change.filter(|c|c.permitted(page)){
                Some(change)=>Some(change),
                None=>{self.notice=Some("Check the scene field length or enter a positive duration within the remaining timeline.".into());cx.notify();return;}
            }
        }else{None};
        let story_edit=story_change.is_some();
        let table_edit = matches!(&target, Target::Document {field, ..}
            if self.objects.as_ref().is_some_and(|panel| panel.editing_table(&field.block)));
        let caption_style=matches!(target,Target::CaptionStyle(..));
        let caption_id = match &target {
            Target::Caption(id) | Target::CaptionStyle(id, _) => Some(id.clone()),
            _ => None,
        };
        let restore_cue = caption_id.clone();
        let subtitle_import=matches!(target,Target::Subtitles);
        let clip_title=if let Target::ClipTitle(id)=&target{Some(id.clone())}else{None};
        let restore_title = clip_title.clone();
        let retained_page=(story_edit && document.paragraph_page>0).then_some((document.text_page,document.paragraph_page));
        let timebase=document.controls.timebase;
        let title = if matches!(target, Target::Title) { text.clone() } else { document.title.clone() };
        let kind = document.kind.clone();
        let slide = document.slide_id.clone();
        let owner = self.owner.clone();
        let generation = self.generation;
        let Some(edit)=&mut self.edit else {return;};
        let ticket=edit.recovery.stop();
        let edit_token=edit.token.clone();
        let expected_item=item.clone();
        self.busy = true;
        self.notice = Some(format!("Saving {label}…"));
        let task = cx.background_executor().spawn(async move {
            let mut checkpointed=None;
            let result=(|| {
            let mut owner = owner.try_lock().map_err(|error| match error {
                std::sync::TryLockError::WouldBlock => WorkSaveError::Rejected,
                std::sync::TryLockError::Poisoned(_) => WorkSaveError::Unknown,
            })?;
            let owner = owner.as_mut().ok_or(WorkSaveError::Rejected)?;
            if ticket.is_some() {checkpointed=Some(plain_recovery::checkpoint(&ticket,owner,&text));}
            if table_edit {
                let edit = field_change.ok_or(WorkSaveError::Rejected)?;
                let action = match target {
                    Target::Document { slide: Some(slide), .. } => DocumentAction::SlideField {slide, edit},
                    Target::Document { slide: None, .. } => DocumentAction::Document(DocumentChange::Field(edit)),
                    _ => return Err(WorkSaveError::Rejected),
                };
                let (receipt,reopened)=owner.edit_reviewed_table(&package,&item,revision,&action)?;
                let cleared=plain_recovery::clear(&ticket,owner).is_ok();
                return Ok(Ok((receipt,reopened,cleared)));
            }
            let receipt = match target {
                Target::Subtitles=>{
                    let import=match musebench_core::work::captions::SubtitleImport::parse(text,timebase){
                        Ok(import)=>import, Err(e)=>return Ok(Err(e.message))
                    };
                    owner.edit_creative(&package,&item,revision,CreativeChange::Manage(&DocumentAction::ImportSubtitles(import)))
                }
                Target::CaptionStyle(id,field)=>owner.edit_creative(&package,&item,revision,CreativeChange::Manage(&DocumentAction::CaptionStyle{id,field,input:text})),
                Target::Story(..)=>owner.edit_creative(&package,&item,revision,CreativeChange::Manage(&DocumentAction::Storyboard(story_change.ok_or(WorkSaveError::Rejected)?))),
                Target::ClipTitle(id)=>{use musebench_core::work::creative_edit::controls::{Action,timeline::{Change,Edit}};owner.edit_creative(&package,&item,revision,CreativeChange::Manage(&Action::Timeline(Change::Clip{id,edit:Edit::Title(text)})))},
                Target::Document{slide:Some(slide),..}=>owner.edit_creative(&package,&item,revision,CreativeChange::Manage(&DocumentAction::SlideField{slide,edit:field_change.ok_or(WorkSaveError::Rejected)?})),
                Target::Document{..}=>owner.edit_creative(&package,&item,revision,CreativeChange::Manage(&DocumentAction::Document(DocumentChange::Field(field_change.ok_or(WorkSaveError::Rejected)?)))),
                Target::Paragraph(block) => {
                    owner.edit_paragraph(&package, &item, revision, &block, &original, &text)
                }
                Target::Object { surface, node, .. } => owner.edit_creative(
                    &package,
                    &item,
                    revision,
                    CreativeChange::ObjectText {
                        surface: &surface,
                        node: &node,
                        before: &original,
                        after: &text,
                    },
                ),
                Target::Caption(id) => owner.edit_creative(
                    &package,
                    &item,
                    revision,
                    CreativeChange::Caption {
                        id: &id,
                        before: &original,
                        after: &text,
                    },
                ),
                Target::Notes(slide) => owner.edit_creative(
                    &package,
                    &item,
                    revision,
                    CreativeChange::Notes {
                        slide: &slide,
                        before: &original,
                        after: &text,
                    },
                ),
                Target::Title => owner.edit_creative(
                    &package,
                    &item,
                    revision,
                    CreativeChange::Rename {
                        before: &original,
                        after: &text,
                    },
                ),
            }?;
            let cleared=plain_recovery::clear(&ticket,owner).is_ok();
            let reopened = owner.open_written_selection(&receipt, &title, &kind, slide.as_deref()).and_then(|doc|{
                if let Some(id) = caption_id.as_deref() {
                    if let Some(page) = doc.controls.timeline.as_ref().and_then(|t| t.captions.page_of(id))
                        .filter(|page| *page != doc.paragraph_page) {
                        return owner.caption_page(&receipt.item_id, receipt.revision, page);
                    }
                }
                if let Some(id) = restore_title.as_deref() {
                    if doc.controls.timeline.as_ref().is_some_and(|t| t.clip(id).is_none()) {
                        return owner.clip_page(&receipt.item_id, receipt.revision, id);
                    }
                }
                let Some((text, page)) = retained_page else { return Ok(doc); };
                owner.document(&receipt.item_id, receipt.revision, text, page)
            });
            Ok(Ok((receipt, reopened, cleared)))
            })();
            (result,checkpointed)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (result,checkpointed) = task.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let work = &mut this.work;
                if work.generation != generation {
                    return;
                }
                work.busy = false;
                if work.edit.as_ref().is_none_or(|edit| !Arc::ptr_eq(&edit.token,&edit_token)
                    || edit.item != expected_item || edit.revision != revision)
                    || work.selected.as_ref().is_none_or(|(id,rev,_)|id != &expected_item || *rev != revision) {return;}
                match result {
                    Ok(Err(message))=>{
                        let failure=work.edit.as_mut().and_then(|edit|edit.retry_failed_checkpoint(checkpointed,true,window,cx));
                        work.notice=Some(if let Some(reason)=failure {
                            format!("{message} The latest encrypted recovery was not confirmed. {reason} Copy the draft before closing.")
                        } else {message});
                    },
                    Ok(Ok((receipt, reopened, cleared))) => {
                        work.edit = None;
                        work.versions = None;
                        work.media_sources = None;
                        if table_edit {
                            if let Some(panel) = &mut work.objects { panel.refresh_table(reopened.as_ref().ok(), receipt.revision); }
                        } else if let Some(id)=clip_title {
                            if let Some(panel)=&mut work.objects{panel.reset_selection();panel.restore_clip(id);}
                        } else if let Some(id) = restore_cue {
                            if let (Some(panel), Ok(read)) = (&mut work.objects, &reopened) {
                                panel.reset_selection();
                                panel.restore_caption(read, id);
                            }
                        } else if canvas_text.is_none() && !story_edit {work.objects = None;}
                        let subject=match label{"paragraph"=>"Paragraph","slide text"=>"Slide text","layer text"=>"Layer text","speaker notes"=>"Speaker notes","caption"=>"Caption","document field"=>"Document field","slide field"=>"Slide field",_=>"Title"};
                        let subject=if story_edit {"Storyboard scene"}else if caption_style{"Caption style"}else if subtitle_import{"Subtitles"}else{subject};
                        work.notice = Some(if cleared {
                            format!("{subject} saved as revision {}.",receipt.revision)
                        } else {
                            format!("{subject} saved as revision {}. The earlier encrypted recovery copy could not be cleared.",receipt.revision)
                        });
                        match reopened {
                            Ok(document) => {
                                work.selected = Some((receipt.item_id, receipt.revision, document));
                                if let Some(node)=canvas_text{work.refresh_edited_canvas(this.saved.inputs.work_package(),&[node],cx);}
                            }
                            Err(_) => {
                                work.selected = None;
                                work.request(Request::Library(None), cx);
                            }
                        }
                    }
                    Err(error) => {
                        if let Some(edit) = &mut work.edit {
                            edit.review_required = true;
                            edit.recovery.status="Save failed or is uncertain. Copy the current draft before closing or keep the existing recovery copy.";
                        }
                        let message = match error {
                            WorkSaveError::Paste(reason) => match reason {
                                PasteError::DocumentMismatch => "Copy or cut layers again in this project before pasting.",
                                PasteError::InactiveSurface => "Select the destination artboard and paste again.",
                                PasteError::CapacityExceeded => "Pasting would exceed the artboard or project limit. Remove layers first.",
                                PasteError::InvalidIdCount | PasteError::DuplicateId => "Layer identities could not be allocated. Try pasting again.",
                                PasteError::InvalidBoard | PasteError::InvalidGeometry => "The saved layers could not be verified. Review the artboard and copy them again.",
                            },
                            WorkSaveError::Rejected =>
                                "The saved document changed or is busy. Your text is retained. Review the library before saving again.",
                            WorkSaveError::Compatibility if work.compatibility =>
                                "This item needs the full workspace to save. Your text is retained here.",
                            WorkSaveError::Compatibility =>
                                "The native editor cannot save this item. Your text is retained here.",
                            WorkSaveError::Unknown => {
                                work.fenced = true;
                                "The save could not be confirmed. Your text is retained. Reopen the workspace to review its saved revision."
                            }
                        };
                        let failure=work.edit.as_mut().and_then(|edit|
                            edit.retry_failed_checkpoint(checkpointed,error != WorkSaveError::Unknown,window,cx));
                        work.notice = Some(if let Some(reason)=failure {
                            format!("{message} The latest encrypted recovery was not confirmed. {reason} Copy the draft before closing.")
                        } else {message.into()});
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn canvas_editor_keys(body: Div, cx: &mut Context<OrdinaryStartupView>) -> Div {
        use gpui_kit::component::input::{Enter, Escape};
        body.capture_action(cx.listener(|this, action: &Enter, window, cx| {
            if !action.secondary || action.shift || this.work.busy || this.work.fenced
                || crate::ordinary_startup_view::native_composition() { return; }
            let Some(edit)=this.work.edit.as_ref().filter(|edit| edit.from_canvas && !edit.review_required && edit.recovery.editing()) else { return };
            if edit.input.composing(window,cx) {return;}
            this.work.save(this.saved.inputs.work_package(),window,cx);
            cx.stop_propagation();
        })).capture_action(cx.listener(|this, _: &Escape, window, cx| {
            if this.work.busy || crate::ordinary_startup_view::native_composition() {return;}
            let Some(edit)=this.work.edit.as_ref().filter(|edit| edit.from_canvas) else {return};
            if edit.input.composing(window,cx) {return;}
            if edit.review_required || this.work.fenced || edit.target.formatting_changed() || edit.input.value(cx) != edit.original {
                let label = edit.target.label();
                this.work.notice = Some(if edit.review_required || this.work.fenced {
                    "Your canvas text draft is retained. Copy the current draft or close while keeping its recovery copy.".into()
                } else {
                    format!("Your canvas text draft is retained. Save or choose Discard {label} draft to close it.")
                });
                cx.stop_propagation();
                cx.notify();
                return;
            }
            this.work.edit=None;
            this.work.focus_visual_canvas(window,cx);
            cx.stop_propagation();
            cx.notify();
        }))
    }

    pub(super) fn canvas_text_input(
        &self, boards: &musebench_core::work::creative_edit::controls::layout::Boards,
        zoom: f64, cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Div> {
        let edit=self.edit.as_ref().filter(|edit| edit.from_canvas)?;
        let Target::Object {surface,node,..}=&edit.target else {return None};
        if surface != &boards.active {return None;}
        let layer=boards.hit_layers.iter().find(|layer| layer.id==*node && layer.text_page.is_some())?;
        let (w,h)=(boards.width*zoom,boards.height*zoom);
        if w<80. || h<40. {return None;}
        let width=(layer.width*zoom).max(80.).min(w);
        let height=(layer.height*zoom).max(40.).min(h);
        let left=(layer.x*zoom).clamp(0.,w-width);
        let top=(layer.y*zoom).clamp(0.,h-height);
        let field=div().absolute().left(px(left as f32)).top(px(top as f32))
            .w(px(width as f32)).min_h(px(height as f32))
            .child(edit.input.render(edit.target.input_label(),self.busy||!edit.recovery.editing()));
        Some(Self::canvas_editor_keys(field,cx))
    }

    pub(super) fn edit_panel(&self,cx:&mut Context<OrdinaryStartupView>)->Div {
        self.edit_panel_with_input(true,cx)
    }
    pub(super) fn edit_panel_with_input(&self,include_input:bool,cx:&mut Context<OrdinaryStartupView>)->Div {
        let mut body=div().flex().flex_col().gap_2();
        if let Some(edit)=&self.edit {
            if edit.from_canvas {body=Self::canvas_editor_keys(body,cx);}
            if let Target::Document{field,marks,..}=&edit.target{
                body=body.child(div().child(field.label.clone()));
                if let Some(marks)=marks {
                    let mut style=div().flex().gap_2().flex_wrap();
                    for mark in Mark::ALL {
                        let i=mark as usize;
                        let label=format!("{} {}",if marks[i] {"Remove"}else{"Apply"},mark.label());
                        style=style.child(Button::new(("startup.work.field.mark",i)).label(label).on_activate(self.busy||self.fenced||edit.review_required||!edit.recovery.editing(),cx.listener(move |this,_,_,cx|{
                            if let Some(Edit{target:Target::Document{marks:Some(values),..},..})=&mut this.work.edit{values[i] = !values[i];}
                            cx.notify();
                        })));
                    }
                    body=body.child(style);
                }
            }
            if include_input {body=body.child(edit.input.render(edit.target.input_label(),self.busy||!edit.recovery.editing()));}
            body=body.child(self.plain_recovery_controls(edit,cx));
            return body.child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("startup.work.save")
                                .label(format!("Save {}", edit.target.label()))
                                .on_activate(
                                    self.busy || self.fenced || edit.review_required || !edit.recovery.editing() || self.has_other_draft(),
                                    cx.listener(|this, _, window, cx| {
                                        this.work.save(
                                            this.saved.inputs.work_package(),
                                            window,
                                            cx,
                                        );
                                    }),
                                ),
                        )
                        .child(
                            Button::new("startup.work.cancel")
                                .label(format!("Discard {} draft", edit.target.label()))
                                .on_activate(
                                    self.busy || !edit.recovery.editing(),
                                    cx.listener(|this, _, window, cx| {
                                        this.work.plain_recovery_action(plain_recovery::Choice::Discard,window,cx);
                                    }),
                                ),
                        ),
                );
        }
        if let Some(editor) = self.objects.as_ref().and_then(|panel| panel.rich_panel(self.busy, self.fenced, cx)) {
            return body.child(editor);
        }
        if let Some(grid) = self.objects.as_ref().and_then(|panel| panel.table_panel(self.busy, self.fenced, cx)) {
            return body.child(grid);
        }
        if self.fenced {
            return body;
        }
        let Some((item, revision, doc)) = &self.selected else {
            return body;
        };
        let busy = self.busy || self.fenced || self.has_unsaved();
        body = body.child(
            Button::new("startup.work.rename")
                .label("Rename item")
                .on_activate(
                    busy,
                    cx.listener(|this, _, window, cx| {
                        this.work.begin_edit(Field::Title, window, cx)
                    }),
                ),
        );
        if let Some(slide) = &doc.slide_id {
            let notes_visible = doc.notes.is_some();
            let prefix = item.clone();
            let rev = *revision;
            let page = doc.text_page;
            let objects = doc.paragraph_page;
            let slide = slide.clone();
            body = body.child(
                Button::new("startup.work.notes")
                    .label(if notes_visible {
                        "Hide speaker notes"
                    } else {
                        "Show speaker notes"
                    })
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            let request = if notes_visible {
                                Request::Document {
                                    item: prefix.clone(),
                                    revision: rev,
                                    text_page: page,
                                    paragraph_page: objects,
                                }
                            } else {
                                Request::Notes {
                                    item: prefix.clone(),
                                    revision: rev,
                                    slide: slide.clone(),
                                }
                            };
                            this.work.request(request, cx);
                        }),
                    ),
            );
            if let Some(notes) = &doc.notes {
                let label = if notes.is_empty() {
                    "No speaker notes".to_owned()
                } else {
                    notes.clone()
                };
                body = body
                    .child(
                        div()
                            .id("startup.work.notes.text")
                            .role(Role::Group)
                            .aria_label(label.clone())
                            .child(label),
                    )
                    .child(
                        Button::new("startup.work.notes.edit")
                            .label("Edit speaker notes")
                            .on_activate(
                                busy,
                                cx.listener(|this, _, window, cx| {
                                    this.work.begin_edit(Field::Notes, window, cx)
                                }),
                            ),
                    );
            }
        }
        let field = match doc.kind.as_str() {
            "video" => "caption",
            "slides" => "slide text",
            "document" => "paragraph",
            _ => "layer text",
        };
        body = self.addition_controls(body, doc, cx);
        body = self.object_controls(body, doc, cx);
        for p in &doc.editable {
            let block = p.block_id.clone();
            body = body.child(
                Button::new(SharedString::from(format!("startup.work.edit.{block}")))
                    .label(format!("Edit {field} {}", p.position))
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, window, cx| {
                            this.work.begin_edit(Field::Text(&block), window, cx)
                        }),
                    ),
            );
        }
        for (key, label, target, enabled) in [
            (
                "previous",
                if doc.kind == "motion" {
                    "Previous scenes and text objects"
                } else if doc.kind=="video" {
                    "Previous clips and captions"
                } else if doc.kind != "document" {
                    "Previous text objects"
                } else {
                    "Previous paragraphs"
                },
                doc.paragraph_page.saturating_sub(1),
                doc.paragraph_page > 0,
            ),
            (
                "next",
                if doc.kind == "motion" {
                    "More scenes and text objects"
                } else if doc.kind=="video" {
                    "More clips and captions"
                } else if doc.kind != "document" {
                    "More text objects"
                } else {
                    "More paragraphs"
                },
                doc.paragraph_page + 1,
                doc.more_paragraphs,
            ),
        ] {
            if !enabled {
                continue;
            }
            let item = item.clone();
            let revision = *revision;
            let text_page = doc.text_page;
            body = body.child(
                Button::new(SharedString::from(format!("startup.work.paragraph.{key}")))
                    .label(label)
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            this.work.request(
                                Request::Document {
                                    item: item.clone(),
                                    revision,
                                    text_page,
                                    paragraph_page: target,
                                },
                                cx,
                            )
                        }),
                    ),
            );
        }
        body
    }
}
