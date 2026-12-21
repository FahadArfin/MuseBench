//! Original Studio kit validation and selected-scene application.
use super::{brands,creative_edit::surfaces,validate_work_document,document::js_whitespace};
use serde_json::{json,Value};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrandError { InvalidBrand, InvalidAssets, ScopeMismatch, AssetConflict, InvalidDocument, IdUnavailable }
pub fn normalize(input:&Value)->Result<Value,BrandError>{
    let row=brands::project(input).ok_or(BrandError::InvalidBrand)?;
    let mut clean=json!({"id":row.id,"name":row.name,"colors":row.colors,"fonts":row.fonts,"logos":input.get("logos").cloned().unwrap_or_else(||json!([])),"textStyles":{}});
    if let Some(styles)=input["textStyles"].as_object(){for (role,style) in styles{
        clean["textStyles"][role]=if style.as_object().is_some(){style.clone()}else{json!({})};
    }}
    if let Some(assets)=input.get("logoAssets"){
        clean["logoAssets"]=validate_work_document(&json!({"version":2,"id":"brand-assets","kind":"image","title":"Brand assets","revision":0,"createdAt":"2026-01-01T00:00:00.000Z","updatedAt":"2026-01-01T00:00:00.000Z","assets":assets,"data":{"artboards":[{"id":"brand-board","name":"Assets","width":1,"height":1,"background":"#ffffff","nodes":[]}]}})).map_err(|_|BrandError::InvalidAssets)?["assets"].clone();
    }
    if let Some(s)=input["logoStorageId"].as_str(){clean["logoStorageId"]=s.into();}
    Ok(clean)
}
#[derive(Clone,Debug,PartialEq,Eq)]
pub enum Scope{Project,Surface(String),Node{surface:String,id:String}}
impl Scope{
    fn surface(&self)->Option<&str>{match self{Self::Project=>None,Self::Surface(s)|Self::Node{surface:s,..}=>Some(s)}}
}
pub fn apply(document:&Value,brand:&Value,assets:&[Value],scope:&Scope,include_logos:bool,mut new_id:impl FnMut()->Option<String>)->Result<(Value,usize),BrandError>{
    let kit=normalize(brand)?;let mut next=document.clone();
    let key=surfaces(next["kind"].as_str().ok_or(BrandError::InvalidDocument)?).ok_or(BrandError::InvalidDocument)?;
    let original_width=next["data"]["width"].as_f64();
    let original_height=next["data"]["height"].as_f64();
    let managed=next["assets"].as_array_mut().ok_or(BrandError::InvalidDocument)?;
    for a in assets{if let Some(prior)=managed.iter_mut().find(|r|r["id"]==a["id"]){
        if prior["hash"]!=a["hash"]{return Err(BrandError::AssetConflict);}*prior=a.clone();
    }else{managed.push(a.clone());}}
    let logos=kit["logos"].as_array().ok_or(BrandError::InvalidBrand)?.iter().map(|id|managed.iter().find(|r|r["id"]==*id).cloned()).collect::<Option<Vec<_>>>().ok_or(BrandError::InvalidAssets)?;
    let boards=next["data"][key].as_array_mut().ok_or(BrandError::InvalidDocument)?;if boards.is_empty(){return Err(BrandError::InvalidDocument);}
    let mut changes=0;let mut matched_surface=false;let mut matched_node=false;
    for board in boards{
        if scope.surface().is_some_and(|id|board["id"]!=id){continue;}
        matched_surface=true;let width=board["width"].as_f64().or(original_width);let height=board["height"].as_f64().or(original_height);
        let nodes=board["nodes"].as_array_mut().ok_or(BrandError::InvalidDocument)?;
        for node in &mut *nodes{
            if let Scope::Node{id,..}=scope{if node["id"]!=id.as_str(){continue;}matched_node=true;}
            let old=node["style"].clone();
            match node["type"].as_str().ok_or(BrandError::InvalidDocument)?{
                "text"=>{
                    let size=old["fontSize"].as_f64().unwrap_or(24.);
                    let role=if size>=32.{"heading"}else if size<=16.{"caption"}else{"body"};
                    if !node["style"].is_object(){node["style"]=json!({});}
                    if let Some(c)=kit["colors"].get(0){node["style"]["color"]=c.clone();}
                    if let Some(f)=kit["fonts"].get(0){node["style"]["fontFamily"]=f.clone();}
                    if let Some(style)=kit["textStyles"][role].as_object(){for(k,v)in style{node["style"][k]=v.clone();}}
                }
                "shape"=>if let Some(c)=kit["colors"].get(1).or_else(||kit["colors"].get(0)){node["style"]["fill"]=c.clone();},
                _=>(),
            }
            if node["style"]!=old{changes+=1;}
        }
        if include_logos&&!logos.is_empty(){
            let(w,h)=(width.ok_or(BrandError::InvalidDocument)?,height.ok_or(BrandError::InvalidDocument)?);let spacing=w/(logos.len()+1) as f64;
            for(i,a)in logos.iter().enumerate(){
                let lw=(w*0.2).min(spacing*0.7).min(a["width"].as_f64().unwrap_or(160.)).max(16.);
                let lh=(h*0.15).min(lw*a["height"].as_f64().unwrap_or(100.)/a["width"].as_f64().unwrap_or(160.)).max(8.);
                nodes.push(json!({"id":new_id().ok_or(BrandError::IdUnavailable)?,"type":"image","x":(spacing*(i+1)as f64-lw/2.).max(0.),"y":(h-lh-24.).max(0.),"width":lw,"height":lh,"rotation":0,"opacity":1,"locked":false,"hidden":false,"assetId":a["id"]}));changes+=1;
            }
        }
    }
    if !matched_surface||matches!(scope,Scope::Node{..})&&!matched_node{return Err(BrandError::ScopeMismatch);}
    validate_work_document(&next).map_err(|_|BrandError::InvalidDocument)?;
    Ok((next,changes))
}
pub fn default_kit(id:&str)->Value{json!({"id":id,"name":"My brand","colors":["#243e32","#e7eadd"],"fonts":["Arial"],"logos":[],"textStyles":{}})}
pub fn valid_name(value:&str)->bool{!value.trim_matches(js_whitespace).is_empty()&&value.encode_utf16().count()<=200}
