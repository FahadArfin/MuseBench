use super::{OrdinaryProfile, ProfileError};
use super::portable_work_inventory::Capture;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::{BTreeMap, BTreeSet}, sync::Arc};

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str, ProfileError> {
    v.get(key).and_then(Value::as_str).ok_or(ProfileError::InvalidRequest)
}
fn hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn media(mime: &str, ext: &str) -> bool {
    matches!((mime,ext), ("image/png","png") | ("image/jpeg","jpg" | "jpeg") | ("image/webp","webp")
        | ("video/mp4","mp4") | ("video/quicktime","mov") | ("video/webm","webm")
        | ("video/x-matroska","mkv") | ("audio/mpeg","mp3") | ("audio/wav","wav")
        | ("audio/mp4","m4a") | ("audio/ogg","ogg") | ("audio/aac","aac")
        | ("application/vnd.openxmlformats-officedocument.presentationml.presentation","pptx")
        | ("application/vnd.openxmlformats-officedocument.wordprocessingml.document","docx")
        | ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet","xlsx") | ("application/zip","zip"))
}


// Reject duplicate keys recursively before Value can collapse hidden fields.
struct Unique;
impl<'de> serde::Deserialize<'de> for Unique {
 fn deserialize<D: serde::Deserializer<'de>>(d:D)->Result<Self,D::Error> {
  use serde::de::{Error,MapAccess,SeqAccess,Visitor};
  struct V;
  impl<'de> Visitor<'de> for V {
   type Value=Unique;
   fn expecting(&self,f:&mut std::fmt::Formatter)->std::fmt::Result {f.write_str("unambiguous JSON")}
   fn visit_bool<E:Error>(self,_:bool)->Result<Unique,E>{Ok(Unique)}
   fn visit_i64<E:Error>(self,_:i64)->Result<Unique,E>{Ok(Unique)}
   fn visit_u64<E:Error>(self,_:u64)->Result<Unique,E>{Ok(Unique)}
   fn visit_f64<E:Error>(self,_:f64)->Result<Unique,E>{Ok(Unique)}
   fn visit_str<E:Error>(self,_:&str)->Result<Unique,E>{Ok(Unique)}
   fn visit_unit<E:Error>(self)->Result<Unique,E>{Ok(Unique)}
   fn visit_seq<A:SeqAccess<'de>>(self,mut a:A)->Result<Unique,A::Error>{while a.next_element::<Unique>()?.is_some(){} Ok(Unique)}
   fn visit_map<A:MapAccess<'de>>(self,mut a:A)->Result<Unique,A::Error>{let mut keys=BTreeSet::new();while let Some(k)=a.next_key::<String>()? {if !keys.insert(k){return Err(A::Error::custom("duplicate key"));}a.next_value::<Unique>()?;}Ok(Unique)}
  }
  d.deserialize_any(V)
 }
}
fn valid_catalog_fields(catalog:&Value)->bool {
 let Some(obj)=catalog.as_object() else{return false};
 if obj.keys().any(|k|!matches!(k.as_str(),"version"|"assets"|"history"|"library")){return false;}
 for field in ["assets","history"] {
  let rows=match catalog.get(field) {None|Some(Value::Null) if field=="history"=>continue,Some(Value::Array(v))=>v,_=>return false};
  for row in rows {
   let Some(record)=row.as_object() else{return false};
   if record.keys().any(|k|!matches!(k.as_str(),"id"|"hash"|"name"|"mediaType"|"bytes"|"storageRef"|"width"|"height"|"duration"|"origin"|"deletedAt")){return false;}
   if row.get("name").and_then(Value::as_str).is_none_or(|v|v.trim().is_empty() || v.encode_utf16().count()>255 || v.chars().any(char::is_control)){return false;}
   if row.get("deletedAt").is_some_and(|v|!v.is_null() && !v.as_str().is_some_and(musebench_core::work::document::utc_timestamp)){return false;}
   let Some(origin)=row.get("origin") else{return false};
   if musebench_core::work::document::validate_work_asset_origin(origin,"origin").ok().as_ref()!=Some(origin){return false;}
   for key in ["width","height","duration"] {if row.get(key).is_some_and(|v|!v.as_f64().is_some_and(|n|n.is_finite() && n>0.0)){return false;}}
  }
 }
 if let Some(library)=catalog.get("library").filter(|v|!v.is_null()) {
  let Some(entries)=library.as_object() else{return false};
  for value in entries.values() {
   let Some(row)=value.as_object() else{return false};
   if row.keys().any(|k|!matches!(k.as_str(),"addedAt"|"favorite"|"lastUsedAt")){return false;}
   if row.get("favorite").is_some_and(|v|!v.is_boolean()){return false;}
   for key in ["addedAt","lastUsedAt"] {if row.get(key).is_some_and(|v|!v.as_str().is_some_and(musebench_core::work::document::utc_timestamp)){return false;}}
  }
 }
 true
}

// Recheck the validated revision and Work asset limits before growing the
// cross-revision reference map.
fn wanted_assets(versions: &[Value]) -> Result<BTreeMap<(String,String),Vec<&Value>>, ProfileError> {
    if versions.len() > 128 { return Err(ProfileError::InvalidRequest); }
    let mut wanted = BTreeMap::<(String,String),Vec<&Value>>::new();
    for doc in versions {
        let assets = doc.get("assets").and_then(Value::as_array)
            .filter(|a| a.len() <= musebench_core::work::limits::MAX_ASSETS)
            .ok_or(ProfileError::InvalidRequest)?;
        for asset in assets {
            let key = (text(asset,"id")?.to_owned(), text(asset,"hash")?.to_owned());
            wanted.entry(key).or_default().push(asset);
        }
    }
    Ok(wanted)
}

/// Holds the catalog and each managed member while the caller holds every revision.
/// Whole catalog preservation is required by the native history loader, which
/// validates even records not referenced by a selected revision.
pub(super) fn capture_media(_profile: &Arc<OrdinaryProfile>, item_id: &str, versions: &[Value], capture: &mut Capture) -> Result<(), ProfileError> {
    if item_id.is_empty() || item_id.len()>128 || !item_id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_')) { return Err(ProfileError::InvalidRequest); }
    let base=format!("studio/assets/{item_id}/assets");
    let wanted = wanted_assets(versions)?;
    let Some(bytes)=capture.read_optional(&format!("{base}/catalog.json"),"work-assets",8*1024*1024)? else {
        return if wanted.is_empty() {Ok(())} else {Err(ProfileError::MissingEntry)};
    };
    serde_json::from_slice::<Unique>(&bytes).map_err(|_|ProfileError::InvalidRequest)?;
    let catalog:Value=serde_json::from_slice(&bytes).map_err(|_|ProfileError::InvalidRequest)?;
    if !valid_catalog_fields(&catalog) {return Err(ProfileError::InvalidRequest);}
    let obj=catalog.as_object().ok_or(ProfileError::InvalidRequest)?;
    if catalog["version"]!=1 || obj.keys().any(|k| !matches!(k.as_str(),"version"|"assets"|"history"|"library")) {return Err(ProfileError::InvalidRequest);}
    let library=catalog.get("library").filter(|v| !v.is_null());
    if library.is_some_and(|v| !v.is_object()) {return Err(ProfileError::InvalidRequest);}
    let mut seen=BTreeMap::<(String,String),(bool,Value,bool)>::new();
    let mut live_ids=BTreeSet::new(); let mut count=0usize;
    for (kind,live) in [("assets",true),("history",false)] {
        let entries=match catalog.get(kind) {None|Some(Value::Null) if !live=>continue,Some(Value::Array(v))=>v,_=>return Err(ProfileError::InvalidRequest)};
        for asset in entries {
            count+=1;if count>256{return Err(ProfileError::InvalidRequest);}
            let id=text(asset,"id")?;let digest=text(asset,"hash")?;
            if id.is_empty() || id.len()>128 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b,b'-'|b'_')) || !hash(digest) || (live && !live_ids.insert(id.to_owned())) {return Err(ProfileError::InvalidRequest);}
            let key=(id.to_owned(),digest.to_owned());
            if let Some((was_live,record,duplicate))=seen.get_mut(&key) {
                if live || !*was_live || *duplicate || ["storageRef","mediaType","bytes"].iter().any(|k| asset.get(*k)!=record.get(*k)) {return Err(ProfileError::InvalidRequest);}
                *duplicate=true;
            } else {
                let storage=text(asset,"storageRef")?;
                let prefix=format!("originals/{digest}.");
                let ext=storage.strip_prefix(&prefix).ok_or(ProfileError::InvalidRequest)?;
                if !media(text(asset,"mediaType")?,ext) {return Err(ProfileError::InvalidRequest);}
                let payload=capture.read(&format!("{base}/{storage}"),"work-assets",8*1024*1024)?;
                if payload.is_empty() || format!("{:x}",Sha256::digest(&payload))!=digest || asset["bytes"].as_u64()!=Some(payload.len() as u64) {return Err(ProfileError::InvalidRequest);}
                let thumb=format!("{base}/thumbnails/{digest}.png");
                if let Some(bytes)=capture.read_optional(&thumb,"work-assets",2*1024*1024)? {if !bytes.starts_with(b"\x89PNG\r\n\x1a\n"){return Err(ProfileError::InvalidRequest);}}
                seen.insert(key.clone(),(live,asset.clone(),false));
            }

        }
    }
    if wanted.keys().any(|key| !seen.contains_key(key)) || library.and_then(Value::as_object).is_some_and(|m|m.keys().any(|id|!seen.keys().any(|(key,_)|key==id))) {return Err(ProfileError::InvalidRequest);}
    for (key,docs) in wanted {
        let fields=["id","hash","mediaType","bytes","storageRef","origin","width","height","duration"];
        let matching=catalog["assets"].as_array().into_iter().flatten().chain(catalog.get("history").and_then(Value::as_array).into_iter().flatten());
        let records:Vec<_>=matching.filter(|v|v["id"].as_str()==Some(key.0.as_str()) && v["hash"].as_str()==Some(key.1.as_str())).collect();
        if docs.iter().any(|doc| !records.iter().any(|r| fields.iter().all(|k|doc.get(*k)==r.get(*k)))) {return Err(ProfileError::InvalidRequest);}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
 use super::*;
 use serde_json::json;
 #[test]
 fn catalog_rejects_hidden_fields_and_ambiguous_keys() {
  let catalog=json!({"version":1,"assets":[{"id":"a","hash":"a".repeat(64),"name":"test.png","mediaType":"image/png","bytes":1,"storageRef":format!("originals/{}.png","a".repeat(64)),"origin":"import"}],"history":[],"library":{"a":{"addedAt":"2026-01-01T00:00:00.000Z","favorite":false}}});
  assert!(valid_catalog_fields(&catalog));
  let mut hidden=catalog.clone();hidden["assets"][0]["secret"]=json!("private");assert!(!valid_catalog_fields(&hidden));
  let mut hidden=catalog.clone();hidden["library"]["a"]["secret"]=json!("private");assert!(!valid_catalog_fields(&hidden));
  let mut hidden=catalog.clone();hidden["assets"][0]["origin"]=json!({"type":"generated","secret":"private"});assert!(!valid_catalog_fields(&hidden));
  assert!(serde_json::from_str::<Unique>(r#"{"assets":[],"assets":[]}"#).is_err());
 }
}


#[cfg(test)]
#[test]
fn portable_media_reference_bounds_precede_map_allocation() {
    use serde_json::json;
    let asset = json!({"id":"asset","hash":"a".repeat(64)});
    let valid = json!({"assets":vec![asset.clone(); musebench_core::work::limits::MAX_ASSETS]});
    assert_eq!(wanted_assets(&[valid.clone()]).unwrap().values().next().unwrap().len(),
        musebench_core::work::limits::MAX_ASSETS);
    let oversized = json!({"assets":vec![asset; musebench_core::work::limits::MAX_ASSETS + 1]});
    assert!(wanted_assets(&[oversized]).is_err());
    assert!(wanted_assets(&vec![valid; 129]).is_err());
    assert!(wanted_assets(&[json!({"assets":null})]).is_err());
}
