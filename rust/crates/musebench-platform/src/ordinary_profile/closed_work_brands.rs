use super::*;
use musebench_core::work::brand_editor::{self,Scope};
use serde_json::{json,Value};
use WorkSaveError::{Rejected,Compatibility,Unknown};
type Result<T>=std::result::Result<T,WorkSaveError>;
#[path="closed_work_brand_media.rs"]
mod logo;
const FILE:&str="work/studio/brands/brand-kits.json";
pub struct WorkBrands{digest:Option<[u8;32]>,raw:Value,kits:Vec<Value>,pub project_logos:Vec<(String,String)>}
impl WorkBrands{
    pub fn kits(&self)->&[Value]{&self.kits}
    pub fn kit(&self,id:&str)->Option<&Value>{self.kits.iter().find(|r|r["id"]==id)}
}
pub struct WorkBrandPreview{
    pub changes:usize,pub name:String,pub item:String,pub revision:u64,doc:Value,source:String,
    surface:Option<String>,kit_hash:Option<[u8;32]>,logos:Vec<Value>,pub before:Vec<String>,pub after:Vec<String>,
}
impl WorkBrandPreview{
    pub(super) fn authored(&self,old:&[u8],rev:u64,at:&str)->Option<Vec<u8>>{
        if format!("{:x}",Sha256::digest(old))!=self.source{return None;}
        let mut doc=self.doc.clone();doc["revision"]=rev.into();doc["updatedAt"]=at.into();
        musebench_core::work::validate_work_document(&doc).ok()?;
        encode(&doc,16*1024*1024).ok()
    }
}
pub enum BrandChange<'a>{Save(&'a Value),Remove(&'a str)}
fn encode(v:&Value,limit:usize)->Result<Vec<u8>>{
    let bytes=musebench_core::work::json::js_stringify(v).map_err(|_|Compatibility)?.into_bytes();
    if bytes.len()>limit||serde_json::from_slice::<Value>(&bytes).ok().as_ref()!=Some(v){return Err(Compatibility);}Ok(bytes)
}
fn description(doc:&Value,scope:&Scope)->Vec<String>{
    let mut out=vec![];
    if let Some(boards)=musebench_core::work::creative_edit::surfaces(doc["kind"].as_str().unwrap_or("")).and_then(|k|doc["data"][k].as_array()){
        for board in boards{
            if matches!(scope,Scope::Surface(s)|Scope::Node{surface:s,..} if board["id"]!=s.as_str()){continue;}
            for n in board["nodes"].as_array().into_iter().flatten(){
                if matches!(scope,Scope::Node{id,..} if n["id"]!=id.as_str()){continue;}
                if out.len()>=20{return out;}
                let s=&n["style"];
                let label=match n["type"].as_str(){
                    Some("text")=>format!("{} · {} · {} · {}",n["text"].as_str().unwrap_or("").chars().take(60).collect::<String>(),s["fontFamily"].as_str().unwrap_or("Default font"),s["fontSize"],s["color"].as_str().unwrap_or("Default color")),
                    Some("shape")=>format!("Shape · {}",s["fill"].as_str().unwrap_or("Default fill")),
                    Some("image")=>format!("Image · {}",n["assetId"].as_str().unwrap_or("")),_=>continue
                };out.push(label);
            }
        }
    }out
}
impl OrdinaryWorkLibrary{
    fn brand_snapshot(&self)->Result<(Option<HeldBytes>,WorkBrands)>{
        let held=match self.file(FILE,2*1024*1024){Ok(f)=>Some(f),Err(ProfileError::MissingEntry)=>None,Err(e)=>return Err(e.into())};
        let raw=match &held{None=>json!({"version":1,"kits":[]}),Some(f)=>serde_json::from_slice(&f.bytes).map_err(|_|Compatibility)?};
        if raw["version"]!=1{return Err(Compatibility);}
        let list=raw["kits"].as_array().filter(|v|v.len()<=500).ok_or(Compatibility)?;
        let mut ids=BTreeSet::new();let mut kits=Vec::new();
        for row in list{let kit=brand_editor::normalize(row).map_err(|_|Compatibility)?;if !ids.insert(kit["id"].as_str().unwrap().to_owned()){return Err(Compatibility);}kits.push(kit);}
        let digest=held.as_ref().map(|h|Sha256::digest(&h.bytes).into());
        Ok((held,WorkBrands{digest,raw,kits,project_logos:Vec::new()}))
    }
    pub fn new_brand_kit()->Result<Value>{Ok(brand_editor::default_kit(&save::random_uuid()?))}
    pub fn work_brands(&self,project:Option<(&str,u64)>)->Result<WorkBrands>{
        let (_,mut review)=self.brand_snapshot()?;
        if let Some((id,rev))=project{
            let source=self.current_revision(id,rev)?;let d:Value=serde_json::from_slice(&source.snapshot.bytes).map_err(|_|Compatibility)?;
            for a in d["assets"].as_array().into_iter().flatten().filter(|a|matches!(a["mediaType"].as_str(),Some("image/png"|"image/jpeg"|"image/webp"))){
                review.project_logos.push((a["id"].as_str().ok_or(Rejected)?.into(),a["name"].as_str().ok_or(Rejected)?.into()));
            }
        }Ok(review)
    }
    pub fn modify_brand(&mut self,_package:&WorkPackage,review:&WorkBrands,project:Option<(&str,u64)>,change:BrandChange,current:impl Fn()->bool)->Result<WorkBrands>{self.brand_change(review,project,change,&current)}
    pub(in super::super) fn brand_change(&mut self,review:&WorkBrands,project:Option<(&str,u64)>,change:BrandChange,current:&dyn Fn()->bool)->Result<WorkBrands>{
        if self.write_unknown||!current(){return Err(Rejected);}
        let (old,mut state)=self.brand_snapshot()?;if review.digest!=state.digest{return Err(Rejected);}
        let source=project.map(|(i,r)|self.current_revision(i,r)).transpose()?;
        let doc:Option<Value>=source.as_ref().map(|r|serde_json::from_slice(&r.snapshot.bytes)).transpose().map_err(|_|Compatibility)?;
        let mut lease=self.roots.acquire_work_destinations(&save::random_uuid()?,true,false)?;
        let result=(||{
            let (id,kit)=match change{
                BrandChange::Remove(id)=>{review.kit(id).ok_or(Rejected)?;(id.to_owned(),None)},
                BrandChange::Save(v)=>{let k=brand_editor::normalize(v).map_err(|_|Rejected)?;let id=k["id"].as_str().ok_or(Rejected)?.to_owned();
                    if review.kit(&id).is_none()&&(!work_item_uuid(&id)||state.kits.len()>=500){return Err(Rejected);}
                    let copied=self.copy_brand_logos(&mut lease,&k,review.kit(&id),doc.as_ref(),true,current)?;
                    (id,Some(copied))}
            };
            let rows=state.raw["kits"].as_array_mut().ok_or(Compatibility)?;rows.retain(|a|a["id"]!=id);if let Some(kit)=kit{rows.push(kit);}
            let bytes=encode(&state.raw,2*1024*1024)?;let dirs=media::open_or_create_chain(&lease.held[0],&["studio","brands"])?;
            media::publish_reviewed_catalog(&mut lease,&dirs,old,&bytes,current,super::super::work_publication::CatalogSlot::Brands)?;
            lease.confirm_verified_publication().map_err(|_|Unknown)?;
            self.work_brands(project)
        })();
        if result.is_err()&&lease.dispatched{lease.fence_unknown();self.write_unknown=true;return Err(Unknown);}
        result
    }
    pub fn preview_brand(&mut self,_package:&WorkPackage,review:&WorkBrands,id:&str,rev:u64,kit:&Value,scope:&Scope,logos:bool,current:impl Fn()->bool)->Result<WorkBrandPreview>{
        self.prepare_brand(review,id,rev,kit,scope,logos,&current)
    }
    pub(in super::super) fn prepare_brand(&mut self,review:&WorkBrands,id:&str,rev:u64,input:&Value,scope:&Scope,logos:bool,current:&dyn Fn()->bool)->Result<WorkBrandPreview>{
        if self.write_unknown||!current(){return Err(Rejected);}
        let (brand_file,state)=self.brand_snapshot()?;if state.digest!=review.digest{return Err(Rejected);}
        let source=self.current_revision(id,rev)?;let doc:Value=serde_json::from_slice(&source.snapshot.bytes).map_err(|_|Compatibility)?;
        let viewed=self.viewed.as_ref().ok_or(Rejected)?;
        match scope{
            Scope::Project=>(),
            Scope::Surface(s) if viewed.insert_targets.iter().any(|r|r.id==*s)||viewed.controls.layers.iter().any(|r|r.surface==*s)=>(),
            Scope::Node{surface,id} if viewed.controls.layers.iter().any(|r|r.id==*id&&r.surface==*surface)=>(),_=>return Err(Rejected)
        }
        let input=brand_editor::normalize(input).map_err(|_|Rejected)?;
        let kit_id=input["id"].as_str().ok_or(Rejected)?;
        if review.kit(kit_id).is_none()&&!work_item_uuid(kit_id){return Err(Rejected);}
        let mut lease=self.roots.acquire_work_destinations(&save::random_uuid()?,true,false)?;
        let prepared=self.copy_brand_logos(&mut lease,&input,review.kit(kit_id),Some(&doc),false,current);
        if prepared.is_err()&&lease.dispatched{lease.fence_unknown();self.write_unknown=true;return Err(Unknown);}
        let prepared=prepared?;
        let assets=prepared["logoAssets"].as_array().ok_or(Compatibility)?;
        let (next,changes)=brand_editor::apply(&doc,&prepared,assets,scope,logos,||save::random_uuid().ok()).map_err(|e|match e{brand_editor::BrandError::ScopeMismatch=>Rejected,brand_editor::BrandError::IdUnavailable=>Unknown,_=>Compatibility})?;
        let first=description(&doc,scope);let last=description(&next,scope);
        drop(brand_file);
        Ok(WorkBrandPreview{changes,name:input["name"].as_str().unwrap_or("").into(),item:id.into(),revision:rev,source:format!("{:x}",Sha256::digest(&source.snapshot.bytes)),doc:next,surface:match scope{Scope::Project=>None,Scope::Surface(s)|Scope::Node{surface:s,..}=>Some(s.clone())},kit_hash:review.digest,logos:assets.clone(),before:first,after:last})
    }
    pub fn paint_brand_preview(&self,preview:&WorkBrandPreview,current:impl Fn()->bool,paint:impl FnOnce(&musebench_core::work::document_print::source::Saved,&Value)->Result<Vec<u8>>)->Result<Vec<u8>>{
        use musebench_core::work::{creative_edit::surfaces,document_print::source::{Saved,Format}};
        let source=self.current_revision(&preview.item,preview.revision)?;
        if format!("{:x}",Sha256::digest(&source.snapshot.bytes))!=preview.source{return Err(Rejected);}
        let doc=&preview.doc;let data=&doc["data"];let slot=surfaces(doc["kind"].as_str().ok_or(Rejected)?).ok_or(Rejected)?;
        let bs=data[slot].as_array().ok_or(Rejected)?;
        let scene=(if let Some(s)=&preview.surface{bs.iter().find(|v|v["id"]==s.as_str())}else{bs.first()}).ok_or(Rejected)?;
        let board=if slot=="artboards"{scene.clone()}else{json!({"id":scene["id"],"name":scene["name"],"background":scene["background"],"width":data["width"],"height":data["height"],"nodes":scene["nodes"]})};
        let image_ids=board["nodes"].as_array().ok_or(Rejected)?.iter().filter(|n|n["type"]=="image").filter_map(|n|n["assetId"].as_str()).collect();
        let (assets,_pins)=self.held_scene_media(&preview.item,doc,image_ids,Format::ArtboardPng,true,&current)?;
        self.checked_preview(paint(&Saved{document:doc.clone(),assets},&board)?,&current)
    }
    pub fn apply_brand(&mut self,_package:&WorkPackage,preview:&WorkBrandPreview)->Result<WorkSaveReceipt>{self.commit_brand(preview)}
    pub(in super::super) fn commit_brand(&mut self,preview:&WorkBrandPreview)->Result<WorkSaveReceipt>{
        let (brand_file,current)=self.brand_snapshot()?;if current.digest!=preview.kit_hash{return Err(Rejected);}
        let _media=self.pinned_brand_logos(&preview.item,&preview.logos)?;
        let receipt=self.save_brand_revision(preview);drop(brand_file);receipt
    }
}
