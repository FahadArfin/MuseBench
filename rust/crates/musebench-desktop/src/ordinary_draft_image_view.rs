use super::*;
use crate::ordinary_code_actor::{DraftImageRead, DraftImageTicket};
use std::sync::Arc;
use crate::code_context::image_annotation_editor::{Editor,ImageBounds,Tool};
use crate::ordinary_code_actor::DraftImageAttachOutcome;
use std::{cell::RefCell,rc::Rc};

pub(super) struct Preview {
    read: DraftImageRead,
    state: State,
    edit: Option<Annotation>,
}
struct Annotation { editor:Editor, loading:Option<DraftImageTicket>, source:Option<Arc<RenderImage>>, failed:bool }
enum State {
    Loading(DraftImageTicket),
    Ready(Arc<RenderImage>),
    Unavailable,
}

impl OrdinaryCodeView {
    pub(super) fn image_annotation_active(&self)->bool{self.draft_image.as_ref().is_some_and(|preview|preview.edit.is_some())}
    fn current_image(&self, read: &DraftImageRead) -> bool {
        if self.closing || self.stale || self.actor_stopped || self.attachment_detail.is_some() {
            return false;
        }
        let Some(shelf) = self.attachment_shelf() else {
            return false;
        };
        if !self
            .attachment_review
            .as_ref()
            .is_some_and(|review| draft_attachments::matches(review, shelf))
            || shelf.0.project_id != read.owner.project_id
            || shelf.0.task_id != read.owner.task_id
            || shelf.1 != read.selection
            || shelf.2.draft_revision != read.revision
        {
            return false;
        }
        let Some(draft) = shelf.2.draft.as_ref() else {
            return false;
        };
        let OrdinaryCodeData::Inline(images) = &draft.images else {
            return false;
        };
        images.get(read.index).is_some_and(|image| {
            image.id == read.id && image.name == read.name && image.mime == read.mime && image.bytes == read.bytes
        })
    }

    fn show_draft_image(&mut self, read: DraftImageRead) {
        if !self.current_image(&read) {
            return;
        }
        self.draft_image = None;
        let state = match self.actor.read_draft_image(read.clone()) {
            Ok(ticket) => State::Loading(ticket),
            Err(_) => State::Unavailable,
        };
        self.draft_image = Some(Preview { read, state, edit:None });
    }
    fn begin_image_annotation(&mut self, read:DraftImageRead) {
        if !self.current_image(&read)||self.dirty()||self.pending.is_some(){return;}
        let Some((_,_,shelf))=self.attachment_shelf() else{return;};
        let Some(draft)=&shelf.draft else{return;};let OrdinaryCodeData::Inline(images)=&draft.images else{return;};
        let Some(image)=images.get(read.index) else{return;};
        let (original,marks)=match &image.annotation {
            Some(annotation)=>{let OrdinaryCodeData::Inline(marks)=&annotation.marks else{self.status="Saved image marks are too large to edit here.".into();return;};let Ok(mut value)=serde_json::to_value(marks) else{self.status="Saved image marks are unavailable.".into();return;};if let Some(rows)=value.as_array_mut(){for row in rows{if let Some(fields)=row.as_object_mut(){fields.retain(|_,value|!value.is_null());}}}let Ok(marks)=serde_json::from_value(value) else{self.status="Some saved image marks are unsupported; the original is retained.".into();return;};(annotation.source.clone(),marks)},
            None=>(OrdinaryCodeImageBase{id:image.id.clone(),name:image.name.clone(),mime:image.mime.clone(),bytes:image.bytes},vec![]),
        };
        let mut source=read.clone();source.source=Some(original);
        let Ok(ticket)=self.actor.read_draft_image(source) else{self.status="The original image could not be loaded for annotation. Review the draft and try again.".into();return;};
        if let Some(preview)=self.draft_image.as_mut(){preview.edit=Some(Annotation{editor:Editor::new(marks),loading:Some(ticket),source:None,failed:false});}
    }

    pub(super) fn poll_draft_image(&mut self) -> bool {
        let mut completed=false;
        if let Some(result)=self.draft_annotation_ticket.as_ref().and_then(|ticket|ticket.poll()){
            self.draft_annotation_ticket=None;completed=true;
            match result{Ok(DraftImageAttachOutcome::Attached)=>{self.status="Image annotations applied. Reloading the saved draft…".into();self.stale=true;},Ok(DraftImageAttachOutcome::Rejected(message))=>self.status=message.into(),Err(_)=>{self.status="Image annotation outcome is unknown. Reopen and review the draft before retrying.".into();self.stale=true;}}
        }
        let Some(preview) = self.draft_image.as_ref() else {
            return completed;
        };
        if !self.current_image(&preview.read) {
            self.draft_image = None;
            return true;
        }
        let preview = self.draft_image.as_mut().expect("current image");let mut changed=completed;
        if let State::Loading(ticket)=&preview.state {if let Some(result)=ticket.poll(){preview.state=match result{Ok(Some(image))=>State::Ready(image),_=>State::Unavailable};changed=true;}}
        if let Some(edit)=preview.edit.as_mut(){
            if let Some(result)=edit.loading.as_ref().and_then(|ticket|ticket.poll()){edit.loading=None;match result{Ok(Some(source))=>edit.source=Some(source),_=>edit.failed=true};changed=true;}
        }
        changed
    }

    fn annotation_controls(&self,mut panel:Stateful<Div>,preview:&Preview,cx:&mut Context<Self>)->Stateful<Div>{
        let Some(edit)=&preview.edit else{
            let read=preview.read.clone();return panel.child(Button::new("ordinary.draft.image.annotate").label("Annotate image").disabled(self.dirty()||self.pending.is_some()||self.closing||self.stale).on_click(cx.listener(move|this,_,_,cx|{this.begin_image_annotation(read.clone());cx.notify();})));
        };
        if edit.failed||edit.source.is_none(){let text=if edit.failed{"The original image could not be loaded or the outcome is unknown. Review the draft again."}else{"Loading original image for annotation…"};return panel.child(text).child(Button::new("ordinary.draft.image.annotation.cancel").label("Cancel annotation").on_click(cx.listener(|this,_,_,cx|{if let Some(preview)=this.draft_image.as_mut(){preview.edit=None;}cx.notify();})));}
        let source=edit.source.clone().expect("source checked");
        let busy=self.draft_annotation_ticket.is_some();let marks=edit.editor.marks.clone();let pending=edit.editor.pending.clone();let selected=edit.editor.selected;
        let bounds=Rc::new(RefCell::new(None::<ImageBounds>));let paint=bounds.clone();let down=bounds.clone();let movement=bounds.clone();
        let size=source.size(0);let iw=(size.width.0.max(1)) as f32;let ih=(size.height.0.max(1)) as f32;let scale=(320.0/iw).min(180.0/ih).min(1.0);
        let overlay=canvas(move|b,_,_|{*paint.borrow_mut()=Some(ImageBounds{x:f32::from(b.origin.x),y:f32::from(b.origin.y),width:f32::from(b.size.width),height:f32::from(b.size.height)});},move|b,_,window,_|crate::code_context::image_annotation_editor::paint_marks(window,b,&marks,pending.as_ref(),selected)).absolute().size_full();
        panel=panel.child(div().id("ordinary.draft.image.annotation.canvas").relative().w(px(iw*scale)).h(px(ih*scale)).child(img(source.clone()).size_full()).child(overlay)
            .on_mouse_down(MouseButton::Left,cx.listener(move|this,event:&MouseDownEvent,_,cx|{if this.draft_annotation_ticket.is_some(){return;}let Some(bounds)=*down.borrow() else{return;};let Some(point)=bounds.normalize(f32::from(event.position.x),f32::from(event.position.y),false) else{return;};let note=this.image_note.read(cx).value().to_string();if let Some(edit)=this.draft_image.as_mut().and_then(|p|p.edit.as_mut()){match edit.editor.tool{Tool::Select=>edit.editor.selected=crate::code_context::image_annotation_editor::hit_test(&edit.editor.marks,bounds,f32::from(event.position.x),f32::from(event.position.y)),Tool::Comment=>{if !edit.editor.add_comment(point,&note){this.status="Enter a comment of up to 1,000 characters.".into();}},_=>{if !edit.editor.start_drawing(point){this.status="Drawing could not start. Finish the current stroke or remove an existing mark.".into();}}}cx.notify();}}))
            .on_mouse_move(cx.listener(move|this,event:&MouseMoveEvent,_,cx|{if !event.dragging()||this.draft_annotation_ticket.is_some(){return;}let Some(bounds)=*movement.borrow() else{return;};let Some(point)=bounds.normalize(f32::from(event.position.x),f32::from(event.position.y),true) else{return;};if let Some(edit)=this.draft_image.as_mut().and_then(|p|p.edit.as_mut()){edit.editor.move_drawing(point);cx.notify();}}))
            .on_mouse_up(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(edit)=this.draft_image.as_mut().and_then(|p|p.edit.as_mut()){edit.editor.finish_drawing();cx.notify();}}))
            .on_mouse_up_out(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(edit)=this.draft_image.as_mut().and_then(|p|p.edit.as_mut()){edit.editor.finish_drawing();cx.notify();}})));
        panel=panel.child(Input::new(&self.image_note).aria_label("Image annotation comment").disabled(busy));
        for (id,label,tool) in [("select","Select",Tool::Select),("comment","Comment",Tool::Comment),("pen","Pen",Tool::Pen),("arrow","Arrow",Tool::Arrow),("rectangle","Rectangle",Tool::Rectangle)] {
            panel=panel.child(Button::new(SharedString::from(format!("ordinary.draft.image.tool.{id}"))).label(label).disabled(busy).on_click(cx.listener(move|this,_,_,cx|{if let Some(edit)=this.draft_image.as_mut().and_then(|p|p.edit.as_mut()){edit.editor.pending=None;edit.editor.tool=tool;cx.notify();}})));
        }
        for (id,label) in [("delete","Delete selected mark"),("undo","Undo"),("redo","Redo")] {panel=panel.child(Button::new(SharedString::from(format!("ordinary.draft.image.{id}"))).label(label).disabled(busy).on_click(cx.listener(move|this,_,_,cx|{if let Some(edit)=this.draft_image.as_mut().and_then(|p|p.edit.as_mut()){match id{"delete"=>{edit.editor.delete_selected();},"undo"=>{edit.editor.undo();},_=>{edit.editor.redo();}}cx.notify();}})));}
        panel=panel.child(Button::new("ordinary.draft.image.annotation.cancel").label("Cancel annotation").disabled(busy).on_click(cx.listener(|this,_,_,cx|{if let Some(preview)=this.draft_image.as_mut(){preview.edit=None;}cx.notify();})));
        panel.child(Button::new("ordinary.draft.image.annotation.apply").label("Apply annotation to draft").disabled(busy||edit.editor.pending.is_some()||self.dirty()||self.stale||self.pending.is_some()).on_click(cx.listener(|this,_,window,cx|{
            if this.dirty()||this.stale||this.pending.is_some()||this.input.read(cx).value().as_ref()!=this.saved.as_str()||this.input.update(cx,|input,cx|input.marked_text_range(window,cx).is_some()){return;}
            let Some(preview)=this.draft_image.as_ref() else{return;};if !this.current_image(&preview.read)||this.draft_annotation_ticket.is_some(){return;}let Some(edit)=preview.edit.as_ref() else{return;};if edit.editor.pending.is_some(){return;}let Some(source)=edit.source.as_ref() else{return;};let size=source.size(0);if size.width.0<=0||size.height.0<=0{return;}let Some(pixels)=source.as_bytes(0) else{return;};let binding=crate::ordinary_code_actor::DraftFileBinding{owner:preview.read.owner.clone(),selection:preview.read.selection.clone(),revision:preview.read.revision};
            match this.actor.annotate_draft_image(binding,preview.read.index,preview.read.id.clone(),preview.read.name.clone(),size.width.0 as u32,size.height.0 as u32,pixels.to_vec(),edit.editor.marks.clone()){Ok(ticket)=>this.draft_annotation_ticket=Some(ticket),Err(_)=>this.status="Image annotation is unavailable; edits are retained.".into()}cx.notify();
        })))
    }
    pub(super) fn draft_image_controls(
        &self,
        mut review: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let Some((owner, selection, shelf)) = self.attachment_shelf() else {
            return review;
        };
        let Some(draft) = &shelf.draft else {
            return review;
        };
        let OrdinaryCodeData::Inline(images) = &draft.images else {
            return review;
        };
        for (index, image) in images.iter().take(4).enumerate() {
            let read = DraftImageRead {
                owner: owner.clone(),
                selection: selection.clone(),
                revision: shelf.draft_revision,
                index,
                id: image.id.clone(),
                name: image.name.clone(),
                mime: image.mime.clone(),
                bytes: image.bytes,
                source: None,
            };
            let current = self
                .draft_image
                .as_ref()
                .filter(|preview| preview.read.index == index && self.current_image(&preview.read));
            let label = if current.is_some() {
                format!("Hide saved image {}", index + 1)
            } else {
                format!("View saved image {}", index + 1)
            };
            let hide = current.is_some();
            review = review.child(
                Button::new(SharedString::from(format!(
                    "ordinary.draft.image.open.{index}"
                )))
                .label(label)
                .disabled(current.is_some_and(|preview|preview.edit.is_some())||self.draft_annotation_ticket.is_some())
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.current_image(&read) {
                        return;
                    }
                    if hide {
                        this.draft_image = None;
                    } else {
                        this.show_draft_image(read.clone());
                    }
                    cx.notify();
                })),
            );
            if let Some(preview) = current {
                let status = match &preview.state {
                    State::Loading(_) => "Loading saved image…",
                    State::Unavailable => "This saved image could not be previewed.",
                    State::Ready(image) => {
                        let label = format!("Saved draft image {}", index + 1);
                        if preview.edit.is_none(){review = review.child(
                            div()
                                .id("ordinary.draft.image.preview")
                                .role(Role::Image)
                                .aria_label(label)
                                .child(
                                    img(image.clone())
                                        .w_full()
                                        .h(px(320.))
                                        .object_fit(ObjectFit::Contain),
                                ),
                        );}
                        review=self.annotation_controls(review,preview,cx);
                        continue;
                    }
                };
                review = review.child(
                    div()
                        .id("ordinary.draft.image.status")
                        .role(Role::Status)
                        .aria_label(status)
                        .child(status),
                );
                if matches!(&preview.state, State::Unavailable) {
                    let retry = preview.read.clone();
                    review = review.child(Button::new(SharedString::from(format!(
                        "ordinary.draft.image.retry.{index}"
                    )))
                    .label("Retry image preview")
                    .disabled(self.closing || self.stale || self.actor_stopped)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.current_image(&retry) {
                            this.show_draft_image(retry.clone());
                            cx.notify();
                        }
                    })));
                }
            }
        }
        review
    }
}
