use super::*;
use musebench_core::work::brand_editor::{self,Scope};
use musebench_platform::ordinary_profile::{BrandChange,WorkBrands,WorkBrandPreview,WorkSaveError};
use serde_json::{json,Value};
use std::sync::atomic::{AtomicBool,Ordering};
#[path="ordinary_startup_work_brand_form.rs"]
mod fields;
pub(super) struct Panel{
    review:Option<Arc<WorkBrands>>,project:Option<(String,u64,String,String)>,scopes:Vec<(String,Scope)>,scope:usize,scope_open:bool,
    pub(super) dirty:bool,form:Option<fields::Form>,next:Option<Value>,preview:Option<(Arc<WorkBrandPreview>,Option<Arc<Image>>)>,logos:bool,confirm:bool,
    page:usize,logo_page:usize,
}
enum Action{Open,Save(Value),Remove(String),Preview(Value,Scope,bool),Apply(Arc<WorkBrandPreview>)}
enum Done{Open(WorkBrands,Option<Value>),Preview(WorkBrandPreview,Option<Vec<u8>>),Applied(String,u64,WorkDocumentRead)}
impl Panel{
    fn new(selected:Option<&(String,u64,WorkDocumentRead)>)->Self{
        let project=selected.map(|(i,r,d)|(i.clone(),*r,d.title.clone(),d.kind.clone()));let mut scopes=vec![("Entire project".into(),Scope::Project)];
        if let Some((_,_,d))=selected{
            let mut boards=std::collections::BTreeSet::new();
            for b in &d.insert_targets{if boards.insert(b.id.clone()){scopes.push((format!("Surface · {}",b.id),Scope::Surface(b.id.clone())));}}
            for l in &d.controls.layers{
                if boards.insert(l.surface.clone()){scopes.push((format!("Surface · {}",l.surface),Scope::Surface(l.surface.clone())));}
                scopes.push((l.label.clone(),Scope::Node{surface:l.surface.clone(),id:l.id.clone()}));
            }
        }
        Self{review:None,project,scopes,scope:0,scope_open:false,dirty:false,form:None,next:None,preview:None,logos:false,confirm:false,page:0,logo_page:0}
    }
    fn select(v:&mut OrdinaryStartupView,value:Value,cx:&mut Context<OrdinaryStartupView>){
        if let Some(p)=&mut v.work.brands{p.next=Some(value);p.dirty=false;p.preview=None;p.confirm=false;p.logo_page=0;cx.notify();}
    }
    pub(super) fn render(&mut self,busy:bool,window:&mut Window,cx:&mut Context<OrdinaryStartupView>)->Div{
        if let Some(kit)=self.next.take(){self.form=Some(fields::Form::new(kit,window,cx));}
        let mut body=div().flex().flex_col().gap_2().child(div().id("work.brand.title").role(Role::Heading).aria_label("Brand kits").child("Brand kits"))
            .child(Button::new("work.brand.close").label(if self.dirty{"Discard brand edits and close"}else{"Close brand kits"}).on_activate(busy,cx.listener(|v,_,_,cx|{v.work.brands=None;cx.notify();})));
        let Some(review)=&self.review else{return body;};
        let mut kits=div().flex().flex_wrap().gap_1().child(Button::new("work.brand.new").label("New brand").on_activate(busy||self.dirty,cx.listener(|v,_,_,cx|match OrdinaryWorkLibrary::new_brand_kit(){Ok(k)=>Self::select(v,k,cx),Err(_)=>{v.work.notice=Some("Could not create a new brand kit. Please try again.".into());cx.notify();}})));
        for (i,k) in review.kits().iter().skip(self.page*10).take(10).enumerate(){
            let k=k.clone();kits=kits.child(Button::new(("work.brand.select",i)).label(k["name"].as_str().unwrap().to_owned()).on_activate(busy||self.dirty,cx.listener(move|v,_,_,cx|Self::select(v,k.clone(),cx))));
        }
        for(id,label,to,show)in [("work.brand.page.prev","Previous brands",self.page.saturating_sub(1),self.page>0),("work.brand.page.next","More brands",self.page+1,(self.page+1)*10<review.kits().len())]{if show{kits=kits.child(Button::new(id).label(label).on_activate(busy,cx.listener(move|v,_,_,cx|if let Some(p)=&mut v.work.brands{p.page=to;cx.notify();})));}}
        body=body.child(kits);let Some(form)=&self.form else{return body;};
        body=body.child(form.render(busy,cx));let picked=form.kit(cx);
        let original=picked.as_ref().and_then(|k|k["id"].as_str()).and_then(|id|review.kit(id));
        let mut choices=review.project_logos.clone();
        if let Some(k)=original{for a in k["logoAssets"].as_array().into_iter().flatten(){if let(Some(id),Some(name))=(a["id"].as_str(),a["name"].as_str()){
            if !choices.iter().any(|r|r.0==id){choices.push((id.into(),name.into()));}
        }}}
        let mut logos=div().flex().flex_wrap().gap_1();
        for (i,(id,name))in choices.iter().skip(self.logo_page*8).take(8).enumerate(){
            let id=id.clone();let on=form.logos.contains(&id);
            logos=logos.child(Button::new(("work.brand.logo",i)).label(format!("{} logo · {name}",if on{"Remove"}else{"Use"})).on_activate(busy||!on&&form.logos.len()>=12,cx.listener(move|v,_,_,cx|if let Some(p)=&mut v.work.brands{if let Some(f)=&mut p.form{if on{f.logos.retain(|i|i!=&id);}else{f.logos.push(id.clone());}p.dirty=true;p.preview=None;cx.notify();}})));
        }
        for(key,label,page,show) in [("work.brand.logo.prev","Previous logos",self.logo_page.saturating_sub(1),self.logo_page>0),("work.brand.logo.next","More logos",self.logo_page+1,(self.logo_page+1)*8<choices.len())]{if show{logos=logos.child(Button::new(key).label(label).on_activate(busy,cx.listener(move|v,_,_,cx|if let Some(p)=&mut v.work.brands{p.logo_page=page;cx.notify();})));}}
        body=body.child(logos);
        if let Some(kit)=picked{
            let save=kit.clone();body=body.child(Button::new("work.brand.save").label("Save brand kit").on_activate(busy,cx.listener(move|v,_,_,cx|v.work.brand_action(Action::Save(save.clone()),v.saved.inputs.work_package(),cx))));
            if let Some(stored)=original{
                let id=stored["id"].as_str().unwrap().to_owned();
                body=body.child(Button::new("work.brand.delete").label(if self.confirm{"Confirm removal"}else{"Remove saved brand"}).on_activate(busy,cx.listener(move|v,_,_,cx|{
                    let Some(p)=&mut v.work.brands else{return;};if !p.confirm{p.confirm=true;cx.notify();return;}
                    v.work.brand_action(Action::Remove(id.clone()),v.saved.inputs.work_package(),cx);
                })));
            }
            if self.project.as_ref().is_some_and(|p|matches!(p.3.as_str(),"slides"|"design"|"image"|"motion")){
                let current=self.scopes[self.scope].clone();
                body=body.child(Button::new("work.brand.scope").label(format!("Apply to · {}",current.0)).on_activate(busy,cx.listener(|v,_,_,cx|if let Some(p)=&mut v.work.brands{p.scope_open=!p.scope_open;cx.notify();})));
                if self.scope_open{
                    let mut rows=div().flex().flex_wrap().gap_1();
                    for(i,(label,_))in self.scopes.iter().enumerate(){rows=rows.child(Button::new(("work.brand.extent",i)).label(label.clone()).on_activate(busy,cx.listener(move|v,_,_,cx|if let Some(p)=&mut v.work.brands{p.scope=i;p.scope_open=false;p.preview=None;cx.notify();})));}
                    body=body.child(rows);
                }
                let logos=self.logos;
                body=body.child(Button::new("work.brand.include-logos").label(if logos{"Logo placement on"}else{"Logo placement off"}).on_activate(busy,cx.listener(|v,_,_,cx|if let Some(p)=&mut v.work.brands{p.logos=!p.logos;p.preview=None;cx.notify();})))
                    .child(Button::new("work.brand.preview").label("Preview brand changes").on_activate(busy,cx.listener(move|v,_,_,cx|v.work.brand_action(Action::Preview(kit.clone(),current.1.clone(),logos),v.saved.inputs.work_package(),cx))));
            }
        }else{body=body.child(div().id("work.brand.invalid").role(Role::Status).aria_label("Check the brand name, colors and text styles.").child("Check the brand name, colors and text styles."));}
        if let Some((review,image))=&self.preview{
            let desc=format!("{} · {} changed objects",review.name,review.changes);
            body=body.child(div().id("work.brand.preview.summary").role(Role::Status).aria_label(desc.clone()).child(desc));
            if let Some(image)=image{body=body.child(img(image.clone()).max_w(px(680.)).max_h(px(400.)).object_fit(ObjectFit::Contain));}
            else{body=body.child(div().id("work.brand.preview.image-unavailable").role(Role::Status).child("Visual preview is unavailable. Review the listed changes before applying."));}
            for(i,change)in review.after.iter().enumerate(){let text=format!("{} → {}",review.before.get(i).map(String::as_str).unwrap_or("New logo"),change);body=body.child(div().id(("work.brand.preview.result",i)).role(Role::Group).aria_label(text.clone()).child(text));}
            let review=review.clone();body=body.child(Button::new("work.brand.apply").label("Apply to project").on_activate(busy,cx.listener(move|v,_,_,cx|v.work.brand_action(Action::Apply(review.clone()),v.saved.inputs.work_package(),cx))));
        }
        body
    }
}
impl WorkBrowse{
    pub(super) fn start_brands(&mut self,pkg:WorkPackage,cx:&mut Context<OrdinaryStartupView>){if self.busy||self.fenced||self.has_unsaved(){return;}self.brands=Some(Panel::new(self.selected.as_ref()));self.brand_action(Action::Open,pkg,cx);}
    fn brand_action(&mut self,action:Action,pkg:WorkPackage,cx:&mut Context<OrdinaryStartupView>){
        if self.busy||self.fenced{return;}let Some(panel)=&self.brands else{return;};
        let review=panel.review.clone();let project=panel.project.clone();let owner=self.owner.clone();let gen=self.generation;
        let token=Arc::new(AtomicBool::new(true));self.media_active=Some(token.clone());self.busy=true;self.notice=None;cx.notify();
        let task=cx.background_executor().spawn(async move{
            let active=||token.load(Ordering::Acquire);let mut slot=owner.try_lock().map_err(|_|WorkSaveError::Rejected)?;let lib=slot.as_mut().ok_or(WorkSaveError::Rejected)?;
            let project=project.as_ref().map(|p|(p.0.as_str(),p.1,p.2.as_str(),p.3.as_str()));let target=project.map(|(i,r,_,_)|(i,r));
            if matches!(action,Action::Open){let state=lib.work_brands(target)?;let k=state.kits().first().cloned().or_else(||OrdinaryWorkLibrary::new_brand_kit().ok());return Ok(Done::Open(state,k));}
            let review=review.ok_or(WorkSaveError::Rejected)?;
            match action{
                Action::Open=>unreachable!(),
                Action::Save(k)=>{let next=lib.modify_brand(&pkg,&review,target,BrandChange::Save(&k),active)?;let row=k["id"].as_str().and_then(|id|next.kit(id)).cloned();Ok(Done::Open(next,row))},
                Action::Remove(id)=>{let next=lib.modify_brand(&pkg,&review,target,BrandChange::Remove(&id),active)?;let k=next.kits().first().cloned().or_else(||OrdinaryWorkLibrary::new_brand_kit().ok());Ok(Done::Open(next,k))},
                Action::Preview(k,scope,logos)=>{let(id,rev,_,_)=project.ok_or(WorkSaveError::Rejected)?;let p=lib.preview_brand(&pkg,&review,id,rev,&k,&scope,logos,active)?;
                    let image=lib.paint_brand_preview(&p,active,|s,b|crate::work_document_export::template_preview(s,b,&active).map_err(|_|WorkSaveError::Compatibility)).ok();Ok(Done::Preview(p,image))},
                Action::Apply(p)=>{let(_,_,title,kind)=project.ok_or(WorkSaveError::Rejected)?;let saved=lib.apply_brand(&pkg,&p)?;let document=lib.open_written(&saved,title,kind).map_err(|_|WorkSaveError::Unknown)?;Ok(Done::Applied(saved.item_id,saved.revision,document))}
            }
        });
        cx.spawn(async move|v,cx|{let result:Result<_,WorkSaveError>=task.await;let _=v.update(cx,|v,cx|{let w=&mut v.work;if gen!=w.generation{return;}
            w.busy=false;w.media_active=None;
            if let Some(p)=&mut w.brands{match result{
                Ok(Done::Open(state,kit))=>{p.review=Some(Arc::new(state));p.next=kit;p.dirty=false;p.confirm=false;p.preview=None;p.logo_page=0;p.page=0;},
                Ok(Done::Preview(review,image))=>{p.preview=Some((Arc::new(review),image.map(|png|Arc::new(Image::from_bytes(ImageFormat::Png,png)))));},
                Ok(Done::Applied(id,rev,doc))=>{w.selected=Some((id,rev,doc));w.brands=None;w.notice=Some(format!("Applied brand as revision {rev}."));},
                Err(WorkSaveError::Unknown)=>{w.fenced=true;w.notice=Some("The brand change could not be confirmed. Reopen the library before retrying.".into());},
                Err(_)=>w.notice=Some("The brand library is busy or the brand, project or selected logo changed. Reopen Brand kits to review the current files.".into())
            }}cx.notify();
        });}).detach();
    }
}
