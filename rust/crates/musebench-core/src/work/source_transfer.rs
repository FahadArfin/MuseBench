//! Pure validation for explicitly captured, owned Work text inputs.
//! This contract grants no filesystem or workspace authority.
use serde_json::Value;
use sha2::{Digest,Sha256};
use std::collections::{BTreeMap,BTreeSet};

// Check all object keys before serde_json::Value can collapse duplicates.
struct UniqueJson;
impl<'de> serde::Deserialize<'de> for UniqueJson {
 fn deserialize<D:serde::Deserializer<'de>>(d:D)->Result<Self,D::Error> {
  use serde::de::{Error,MapAccess,SeqAccess,Visitor};
  struct V;
  impl<'de> Visitor<'de> for V {
   type Value=UniqueJson;
   fn expecting(&self,f:&mut std::fmt::Formatter)->std::fmt::Result {f.write_str("JSON without duplicate object keys")}
   fn visit_bool<E:Error>(self,_:bool)->Result<UniqueJson,E>{Ok(UniqueJson)}
   fn visit_i64<E:Error>(self,_:i64)->Result<UniqueJson,E>{Ok(UniqueJson)}
   fn visit_u64<E:Error>(self,_:u64)->Result<UniqueJson,E>{Ok(UniqueJson)}
   fn visit_f64<E:Error>(self,_:f64)->Result<UniqueJson,E>{Ok(UniqueJson)}
   fn visit_str<E:Error>(self,_:&str)->Result<UniqueJson,E>{Ok(UniqueJson)}
   fn visit_unit<E:Error>(self)->Result<UniqueJson,E>{Ok(UniqueJson)}
   fn visit_seq<A:SeqAccess<'de>>(self,mut seq:A)->Result<UniqueJson,A::Error>{while seq.next_element::<UniqueJson>()?.is_some(){} Ok(UniqueJson)}
   fn visit_map<A:MapAccess<'de>>(self,mut map:A)->Result<UniqueJson,A::Error>{
    let mut keys=BTreeSet::new();while let Some(key)=map.next_key::<String>()? {
     if !keys.insert(key){return Err(A::Error::custom("duplicate JSON key"));}
     map.next_value::<UniqueJson>()?;
    } Ok(UniqueJson)
   }
  }
  d.deserialize_any(V)
 }
}
/// Parse one UTF-8 JSON value only if every object has unique decoded keys.
/// Callers must enforce their own source-byte and semantic schema limits.
pub fn parse_unique_json(raw:&[u8])->Option<Value> {
 serde_json::from_slice::<UniqueJson>(raw).ok()?;
 serde_json::from_slice(raw).ok()
}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum OwnedSourceKind { Text, Png, Jpeg, Webp }

// Existing v2 callers continue to use this descriptor; v3 adds an explicit kind.
#[derive(Clone,Debug,PartialEq,Eq)]
pub struct OwnedTextSource {
    pub kind: OwnedSourceKind,
    pub item_id:String,
    pub id:String,
    pub name:String,
    pub path:String,
    pub added_at:String,
    pub bytes:u64,
    pub sha256:String,
    pub export_path:String,
}
fn uuid(s:&str)->bool {
    s.len()==36 && s.bytes().enumerate().all(|(i,b)|if matches!(i,8|13|18|23){b==b'-'}else{b.is_ascii_digit() || (b'a'..=b'f').contains(&b)})
}
fn safe_path(s:&str, allow_images:bool, allow_webp:bool)->bool {
    let Some(leaf)=s.strip_prefix("inputs/") else{return false};
    let Some((name,ext))=leaf.rsplit_once('.') else{return false};
    if leaf.len()>255 || name.is_empty() || name.ends_with('.') || !name.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'.'|b'_'|b'-')) || !(matches!(ext,"csv"|"json"|"md"|"txt") || allow_images && matches!(ext,"png"|"jpg"|"jpeg") || allow_webp && ext=="webp") {return false;}
    let device=name.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(device.as_str(),"CON"|"PRN"|"AUX"|"NUL"|"CONIN$"|"CONOUT$") {return false;}
    if device.len()==4 && (device.starts_with("COM") || device.starts_with("LPT")) && matches!(device.as_bytes()[3],b'1'..=b'9') {return false;}
    true
}
/// `files` contains exactly one bounded payload per descriptor, keyed by
/// work-inputs/<item-id>/<source-id>.txt. Caller retains and authorizes bytes.
pub fn validate_owned_sources<B:AsRef<[u8]>>(item_id:&str, rows:&Value, files:&BTreeMap<String,B>) -> Option<Vec<OwnedTextSource>> {
    if !uuid(item_id) {return None;}
    let rows=rows.as_array()?;
    if rows.len()>8 || rows.len()!=files.len(){return None;}
    let mut ids=BTreeSet::new();let mut paths=BTreeSet::new();let mut result=Vec::with_capacity(rows.len());
    for row in rows {
        let obj=row.as_object()?;
        if obj.len()!=5 || !["id","name","path","bytes","addedAt"].iter().all(|k|obj.contains_key(*k)){return None;}
        let id=row["id"].as_str()?;let name=row["name"].as_str()?;let path=row["path"].as_str()?;
        let at=row["addedAt"].as_str()?;let len=row["bytes"].as_u64()?;
        if !uuid(id) || !ids.insert(id) || !safe_path(path, false, false) || !paths.insert(path.to_ascii_lowercase()) || name.trim().is_empty() || name.encode_utf16().count()>120 || name.chars().any(char::is_control) || len>2*1024*1024 || !super::document::utc_timestamp(at) {return None;}
        let export_path=format!("work-inputs/{item_id}/{id}.txt");
        let bytes=files.get(&export_path)?.as_ref();
        if bytes.len() as u64!=len || bytes.contains(&0) || std::str::from_utf8(bytes).is_err(){return None;}
        result.push(OwnedTextSource{kind:OwnedSourceKind::Text,item_id:item_id.into(),id:id.into(),name:name.into(),path:path.into(),added_at:at.into(),bytes:len,sha256:format!("{:x}",Sha256::digest(bytes)),export_path});
    }
    Some(result)
}
/// V3 binds exactly one text, PNG or JPEG payload per source. Image bytes
/// require an additional caller-supplied bounded full decoder; signature alone
/// never proves integrity. No filesystem or source ownership is inferred here.
pub fn validate_owned_sources_v3<B:AsRef<[u8]>>(
    item_id:&str, rows:&Value, files:&BTreeMap<String,B>,
    validate_image:impl Fn(OwnedSourceKind,&[u8])->bool,
) -> Option<Vec<OwnedTextSource>> {
    validate_owned_sources_images(item_id, rows, files, false, validate_image)
}

/// V4 additionally admits static WebP after structural checks and the caller's
/// full bounded decoder. Earlier versions retain their existing file set.
pub fn validate_owned_sources_v4<B:AsRef<[u8]>>(
    item_id:&str, rows:&Value, files:&BTreeMap<String,B>,
    validate_image:impl Fn(OwnedSourceKind,&[u8])->bool,
) -> Option<Vec<OwnedTextSource>> {
    validate_owned_sources_images(item_id, rows, files, true, validate_image)
}

// Require exact RIFF framing, a still-image chunk and no animation feature or
// chunks. The platform callback additionally fully decodes and bounds pixels.
pub fn valid_static_webp_container(bytes:&[u8])->bool {
    if bytes.len()<20 || &bytes[..4]!=b"RIFF" || &bytes[8..12]!=b"WEBP" {return false;}
    let Some(total)=u32::from_le_bytes([bytes[4],bytes[5],bytes[6],bytes[7]]).checked_add(8) else{return false};
    if total as usize!=bytes.len(){return false;}
    let mut at=12usize; let mut image=false; let mut extended=false;
    while at<bytes.len() {
        let Some(header)=bytes.get(at..at+8) else{return false};
        let size=u32::from_le_bytes([header[4],header[5],header[6],header[7]]) as usize;
        let Some(end)=at.checked_add(8).and_then(|n|n.checked_add(size)) else{return false};
        let Some(next)=end.checked_add(size & 1) else{return false};
        if next>bytes.len(){return false;}
        match &header[..4] {
            b"ANIM"|b"ANMF"=>return false,
            b"VP8X"=>{
                if extended || at!=12 || size!=10 || bytes[at+8]&0x02!=0 {return false;}
                extended=true;
            },
            b"VP8 "|b"VP8L"=>{if image || size==0{return false;} image=true;},
            _=>{}
        }
        at=next;
    }
    image && at==bytes.len()
}

fn validate_owned_sources_images<B:AsRef<[u8]>>(
    item_id:&str, rows:&Value, files:&BTreeMap<String,B>, allow_webp:bool,
    validate_image:impl Fn(OwnedSourceKind,&[u8])->bool,
) -> Option<Vec<OwnedTextSource>> {
    if !uuid(item_id) {return None;}
    let rows=rows.as_array()?;
    if rows.len()>8 || rows.len()!=files.len(){return None;}
    let mut ids=BTreeSet::new(); let mut paths=BTreeSet::new();
    let mut total=0u64; let mut result=Vec::with_capacity(rows.len());
    for row in rows {
        let obj=row.as_object()?;
        if obj.len()!=5 || !["id","name","path","bytes","addedAt"].iter().all(|k|obj.contains_key(*k)){return None;}
        let id=row["id"].as_str()?; let name=row["name"].as_str()?; let path=row["path"].as_str()?;
        let at=row["addedAt"].as_str()?; let len=row["bytes"].as_u64()?;
        if !uuid(id) || !ids.insert(id) || !safe_path(path,true,allow_webp) || !paths.insert(path.to_ascii_lowercase())
            || name.trim().is_empty() || name.encode_utf16().count()>120 || name.chars().any(char::is_control)
            || len>2*1024*1024 || !super::document::utc_timestamp(at) {return None;}
        total=total.checked_add(len).filter(|n|*n<=16*1024*1024)?;
        let kind=match path.rsplit_once('.')?.1 {"png"=>OwnedSourceKind::Png,"jpg"|"jpeg"=>OwnedSourceKind::Jpeg,"webp"=>OwnedSourceKind::Webp,_=>OwnedSourceKind::Text};
        let ext=match kind {OwnedSourceKind::Text=>"txt",OwnedSourceKind::Png=>"png",OwnedSourceKind::Jpeg=>"jpg",OwnedSourceKind::Webp=>"webp"};
        let export_path=format!("work-inputs/{item_id}/{id}.{ext}");
        let bytes=files.get(&export_path)?.as_ref();
        if bytes.len() as u64!=len {return None;}
        match kind {
            OwnedSourceKind::Text if bytes.contains(&0) || std::str::from_utf8(bytes).is_err()=>return None,
            OwnedSourceKind::Png if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || !validate_image(kind,bytes)=>return None,
            OwnedSourceKind::Jpeg if !bytes.starts_with(b"\xff\xd8\xff") || !validate_image(kind,bytes)=>return None,
            OwnedSourceKind::Webp if !valid_static_webp_container(bytes) || !validate_image(kind,bytes)=>return None,
            _=>{}
        }
        result.push(OwnedTextSource{kind,item_id:item_id.into(),id:id.into(),name:name.into(),path:path.into(),added_at:at.into(),bytes:len,sha256:format!("{:x}",Sha256::digest(bytes)),export_path});
    }
    Some(result)
}

#[cfg(test)]
mod tests {
 use super::*;use serde_json::json;
 #[test]
 fn v4_static_webp_requires_exact_container_and_decoder() {
  let item="11111111-1111-4111-8111-111111111111"; let id="22222222-2222-4222-8222-222222222222";
  // A structurally framed synthetic payload: the injected validator stands in
  // for the real bounded decoder and does not claim this is a decodable image.
  let image=b"RIFF\x0e\0\0\0WEBPVP8 \x02\0\0\0xy";
  let row=json!({"id":id,"name":"Image","path":"inputs/image.webp","bytes":image.len(),"addedAt":"2026-01-01T00:00:00.000Z"});
  let key=format!("work-inputs/{item}/{id}.webp"); let mut files=BTreeMap::new(); files.insert(key.clone(),image.to_vec());
  assert!(valid_static_webp_container(image));
  assert!(validate_owned_sources(item,&json!([row.clone()]),&files).is_none());
  assert!(validate_owned_sources_v3(item,&json!([row.clone()]),&files,|_,_|true).is_none());
  assert!(validate_owned_sources_v4(item,&json!([row.clone()]),&files,|_,_|false).is_none());
  let result=validate_owned_sources_v4(item,&json!([row.clone()]),&files,|kind,b|kind==OwnedSourceKind::Webp && b==image).unwrap();
  assert_eq!(result[0].kind,OwnedSourceKind::Webp); assert_eq!(result[0].export_path,key);
  let mut wrong=image.to_vec();wrong[4]=0; assert!(!valid_static_webp_container(&wrong));
  let mut truncated=image.to_vec();truncated.pop();assert!(!valid_static_webp_container(&truncated));
  let animated=b"RIFF\x20\0\0\0WEBPVP8X\x0a\0\0\0\x02\0\0\0\0\0\0\0\0\0VP8 \x02\0\0\0xy";
  assert!(!valid_static_webp_container(animated));
  let animation_chunk=b"RIFF\x0c\0\0\0WEBPANIM\0\0\0\0";
  assert!(!valid_static_webp_container(animation_chunk));
  let mut bad_size=image.to_vec();bad_size[16]=255;assert!(!valid_static_webp_container(&bad_size));
  let mut oversized=row.clone();oversized["bytes"]=json!(2*1024*1024+1);
  files.insert(key.clone(),vec![0;2*1024*1024+1]);
  assert!(validate_owned_sources_v4(item,&json!([oversized]),&files,|_,_|true).is_none());
  let mut unsafe_row=row.clone();unsafe_row["bytes"]=json!(animated.len());files.insert(key,animated.to_vec());
  assert!(validate_owned_sources_v4(item,&json!([unsafe_row]),&files,|_,_|true).is_none());
 }
 #[test]
 fn v3_requires_image_decoder_and_preserves_v2_text_boundary() {
  let item="11111111-1111-4111-8111-111111111111";let id="22222222-2222-4222-8222-222222222222";
  let png=b"\x89PNG\r\n\x1a\nsynthetic";
  let row=json!({"id":id,"name":"Image.png","path":"inputs/image.png","bytes":png.len(),"addedAt":"2026-01-01T00:00:00.000Z"});
  let mut files=BTreeMap::new();files.insert(format!("work-inputs/{item}/{id}.png"),png.to_vec());
  assert!(validate_owned_sources(item,&json!([row.clone()]),&files).is_none());
  assert!(validate_owned_sources_v3(item,&json!([row.clone()]),&files,|_,_|false).is_none());
  let admitted=validate_owned_sources_v3(item,&json!([row.clone()]),&files,|kind,b|kind==OwnedSourceKind::Png && b==png).unwrap();
  assert_eq!(admitted[0].kind,OwnedSourceKind::Png);
  let mut wrong=row.clone();wrong["path"]=json!("inputs/image.jpg");
  assert!(validate_owned_sources_v3(item,&json!([wrong]),&files,|_,_|true).is_none());
  files.insert(format!("work-inputs/{item}/{id}.png"),b"not png".to_vec());
  assert!(validate_owned_sources_v3(item,&json!([row]),&files,|_,_|true).is_none());
 }
 #[test]
 fn v3_binds_mixed_inputs_and_checks_jpeg_kind_and_alias() {
  let item="11111111-1111-4111-8111-111111111111";let a="22222222-2222-4222-8222-222222222222";let b="33333333-3333-4333-8333-333333333333";
  let text=json!({"id":a,"name":"Text","path":"inputs/notes.md","bytes":3,"addedAt":"2026-01-01T00:00:00.000Z"});
  let jpeg=b"\xff\xd8\xffsynthetic";
  let photo=json!({"id":b,"name":"Photo","path":"inputs/photo.jpeg","bytes":jpeg.len(),"addedAt":"2026-01-01T00:00:00.000Z"});
  let mut files=BTreeMap::new();files.insert(format!("work-inputs/{item}/{a}.txt"),b"abc".to_vec());files.insert(format!("work-inputs/{item}/{b}.jpg"),jpeg.to_vec());
  let rows=json!([text.clone(),photo.clone()]);
  let got=validate_owned_sources_v3(item,&rows,&files,|kind,bytes|kind==OwnedSourceKind::Jpeg && bytes==jpeg).unwrap();
  assert_eq!((got[0].kind,got[1].kind),(OwnedSourceKind::Text,OwnedSourceKind::Jpeg));
  assert!(validate_owned_sources_v3(item,&rows,&files,|kind,_|kind==OwnedSourceKind::Png).is_none());
  let mut alias=photo.clone();alias["path"]=json!("inputs/NOTES.md");
  assert!(validate_owned_sources_v3(item,&json!([text,alias]),&files,|_,_|true).is_none());
  files.insert(format!("work-inputs/{item}/extra.jpg"),vec![]);
  assert!(validate_owned_sources_v3(item,&rows,&files,|_,_|true).is_none());
 }
 #[test]
 fn validates_binding_and_rejects_hidden_or_ambiguous_inputs() {
  let item="11111111-1111-4111-8111-111111111111";let id="22222222-2222-4222-8222-222222222222";
  let row=json!({"id":id,"name":"test.txt","path":"inputs/example.txt","bytes":3,"addedAt":"2026-01-01T00:00:00.000Z"});
  let key=format!("work-inputs/{item}/{id}.txt");let mut files=BTreeMap::new();files.insert(key.clone(),b"abc".to_vec());
  assert!(validate_owned_sources(item,&json!([row.clone()]),&files).is_some());
  assert!(validate_owned_sources(item,&json!([row.clone(),row.clone()]),&files).is_none());
  let mut bad=row.clone();bad["private"]=json!(true);assert!(validate_owned_sources(item,&json!([bad]),&files).is_none());
  let mut bad=row.clone();bad["path"]=json!("inputs/../x.txt");assert!(validate_owned_sources(item,&json!([bad]),&files).is_none());
  files.insert(key,b"a\0c".to_vec());assert!(validate_owned_sources(item,&json!([row]),&files).is_none());
 }
 #[test]
 fn windows_collisions_reserved_names_unicode_and_extra_files() {
  let item="11111111-1111-4111-8111-111111111111";
  let first="22222222-2222-4222-8222-222222222222";let second="33333333-3333-4333-8333-333333333333";
  let row=json!({"id":first,"name":"Résumé 🧭.txt","path":"inputs/Report.txt","bytes":"café 🧭".len(),"addedAt":"2026-01-01T00:00:00.000Z"});
  let mut files=BTreeMap::new();files.insert(format!("work-inputs/{item}/{first}.txt"),"café 🧭".as_bytes().to_vec());
  assert!(validate_owned_sources(item,&json!([row.clone()]),&files).is_some());
  let mut other=row.clone();other["id"]=json!(second);other["path"]=json!("inputs/report.txt");
  files.insert(format!("work-inputs/{item}/{second}.txt"),"café 🧭".as_bytes().to_vec());
  assert!(validate_owned_sources(item,&json!([row.clone(),other]),&files).is_none());
  assert!(validate_owned_sources(item,&json!([row.clone()]),&files).is_none());
  files.insert(format!("work-inputs/{item}/{second}.txt"),Vec::new());
  assert!(validate_owned_sources(item,&json!([row.clone()]),&files).is_none());
  files.remove(&format!("work-inputs/{item}/{second}.txt"));
  for name in ["inputs/CON.txt","inputs/lpt1.json","inputs/Aux.backup.md","inputs/foo..txt","inputs/é.txt"] {
   let mut bad=row.clone();bad["path"]=json!(name);assert!(validate_owned_sources(item,&json!([bad]),&files).is_none());
  }
  let mut empty=row.clone();empty["name"]=json!("");assert!(validate_owned_sources(item,&json!([empty]),&files).is_none());
  let mut empty=row;empty["bytes"]=json!(0);files.insert(format!("work-inputs/{item}/{first}.txt"),Vec::new());
  assert!(validate_owned_sources(item,&json!([empty]),&files).is_some());
 }

 #[test]
 fn strict_json_detects_nested_and_escaped_duplicate_keys() {
  assert!(parse_unique_json(br#"{"a":[{"x":1,"x":2}]}"#).is_none());
  assert!(parse_unique_json(br#"{"name":1,"\u006eame":2}"#).is_none());
  assert!(parse_unique_json(br#"{"a":1} trailing"#).is_none());
  assert!(parse_unique_json(&[0xff]).is_none());
  assert_eq!(parse_unique_json(br#"{"a":[{"x":1},{"x":2}]}"#),Some(json!({"a":[{"x":1},{"x":2}]})));
 }

}
