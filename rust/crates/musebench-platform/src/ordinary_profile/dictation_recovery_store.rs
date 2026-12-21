// Private Windows owner; no D0 transport or microphone admission.
use super::*;
use serde::de::{self, MapAccess, Visitor};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fmt};
use zeroize::Zeroizing;

const SLOT: &str = "dictation-recovery-v1.json";
const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_CONTEXT: usize = 262_144;
const MAX_TOTAL: usize = 1_048_576;

#[derive(Debug)]
pub enum RecoveryError { Unavailable, Invalid, Conflict, Unknown }
struct Records(BTreeMap<String, String>);
impl<'de> Deserialize<'de> for Records {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self,D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value=Records;
            fn expecting(&self,f:&mut fmt::Formatter)->fmt::Result {f.write_str("bounded recovery records")}
            fn visit_map<M:MapAccess<'de>>(self,mut map:M)->Result<Records,M::Error> {
                let mut entries=BTreeMap::new();let mut total=0usize;
                while let Some(key)=map.next_key::<String>()? {
                    if key.is_empty()||key.encode_utf16().count()>512||entries.len()>=128||entries.contains_key(&key) {return Err(de::Error::custom("invalid context"));}
                    let value=map.next_value::<String>()?;let units=value.encode_utf16().count();
                    total=total.checked_add(units).ok_or_else(||de::Error::custom("overflow"))?;
                    if units>MAX_CONTEXT||total>MAX_TOTAL{return Err(de::Error::custom("recovery limit"));}
                    entries.insert(key,value);
                }
                Ok(Records(entries))
            }
        }
        d.deserialize_map(V)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {version:u8,records:Records}

// Wrap parsed keys and values immediately. Only matching protected records
// leave the inventory; unrelated values are erased when the parse is dropped.
struct InventoryRecords(Vec<(Zeroizing<String>, Zeroizing<String>)>);
impl<'de> Deserialize<'de> for InventoryRecords {
    fn deserialize<D: serde::Deserializer<'de>>(d:D)->Result<Self,D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value=InventoryRecords;
            fn expecting(&self,f:&mut fmt::Formatter)->fmt::Result {f.write_str("bounded recovery records")}
            fn visit_map<M:MapAccess<'de>>(self,mut map:M)->Result<Self::Value,M::Error> {
                let mut entries:Vec<(Zeroizing<String>,Zeroizing<String>)>=Vec::new();
                let mut total=0usize;
                while let Some(raw)=map.next_key::<String>()? {
                    let key=Zeroizing::new(raw);
                    if key.is_empty() || key.encode_utf16().count()>512 || entries.len()>=128
                        || entries.iter().any(|(existing,_)|existing.as_str()==key.as_str()) {
                        return Err(de::Error::custom("invalid context"));
                    }
                    let value=Zeroizing::new(map.next_value::<String>()?);
                    let units=value.encode_utf16().count();
                    total=total.checked_add(units).ok_or_else(||de::Error::custom("overflow"))?;
                    if units>MAX_CONTEXT || total>MAX_TOTAL {return Err(de::Error::custom("recovery limit"));}
                    entries.push((key,value));
                }
                Ok(InventoryRecords(entries))
            }
        }
        d.deserialize_map(V)
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InventoryEnvelope { version:u8, records:InventoryRecords }
fn collect_project_text_records(bytes:&[u8])->Result<Vec<([u8;32],Zeroizing<String>)>,RecoveryError> {
    if bytes.is_empty() || bytes.len()>MAX_BYTES {return Err(RecoveryError::Invalid);}
    let envelope:InventoryEnvelope=serde_json::from_slice(bytes).map_err(|_|RecoveryError::Invalid)?;
    if envelope.version!=1 {return Err(RecoveryError::Invalid);}
    let mut records=Vec::new();
    for (key,value) in envelope.records.0 {
        let Some(raw)=key.strip_prefix("native-project-text-v1:") else {continue};
        if raw.len()!=64 || !raw.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {continue;}
        let mut tag=[0u8;32];
        for (i,pair) in raw.as_bytes().chunks_exact(2).enumerate() {
            let nibble=|b:u8| if b.is_ascii_digit() {b-b'0'} else {b-b'a'+10};
            tag[i]=(nibble(pair[0])<<4)|nibble(pair[1]);
        }
        records.push((tag,value));
    }
    records.sort_unstable_by_key(|(tag,_)|*tag);
    Ok(records)
}
#[derive(serde::Serialize)]
struct ContextTarget<'a>{#[serde(rename="projectId")] project_id:&'a str,#[serde(rename="taskId")] task_id:Option<&'a str>}
#[derive(serde::Serialize)]
struct Context<'a>{domain:&'static str,target:ContextTarget<'a>}
fn context_key(project:&str,task:Option<&str>)->Result<String,RecoveryError>{
    if !musebench_core::protocol::valid_identifier(project)||task.is_some_and(|t|!musebench_core::protocol::valid_identifier(t)){return Err(RecoveryError::Invalid);}
    let data=serde_json::to_vec(&Context{domain:"code-draft",target:ContextTarget{project_id:project,task_id:task}}).map_err(|_|RecoveryError::Invalid)?;
    Ok(format!("native-dictation:{}",hex(&Sha256::digest(data))))
}
pub(super) fn parse_speech_records(bytes:&[u8])->Result<BTreeMap<String,String>,RecoveryError>{
    if bytes.is_empty()||bytes.len()>MAX_BYTES{return Err(RecoveryError::Invalid);}
    let envelope:Envelope=serde_json::from_slice(bytes).map_err(|_|RecoveryError::Invalid)?;
    if envelope.version!=1{return Err(RecoveryError::Invalid);}Ok(envelope.records.0)
}
fn validate(bytes:&[u8])->Result<(),RecoveryError>{parse_speech_records(bytes).map(|_|())}
fn read(file:&File)->Result<Vec<u8>,RecoveryError>{
    let size=file.metadata().map_err(|_|RecoveryError::Unavailable)?.len();
    if size>MAX_BYTES as u64{return Err(RecoveryError::Invalid);}
    let mut bytes=vec![0;size as usize];let mut pos=0;
    while pos<bytes.len(){let n=file.seek_read(&mut bytes[pos..],pos as u64).map_err(|_|RecoveryError::Unavailable)?;if n==0{return Err(RecoveryError::Unavailable);}pos+=n;}
    if file.metadata().map_err(|_|RecoveryError::Unavailable)?.len()!=size{return Err(RecoveryError::Unavailable);}
    Ok(bytes)
}
fn read_inventory(file:&File)->Result<Zeroizing<Vec<u8>>,RecoveryError>{
    let size=file.metadata().map_err(|_|RecoveryError::Unavailable)?.len();
    if size>MAX_BYTES as u64{return Err(RecoveryError::Invalid);}
    let mut bytes=Zeroizing::new(vec![0;size as usize]);let mut pos=0;
    while pos<bytes.len(){let n=file.seek_read(&mut bytes[pos..],pos as u64).map_err(|_|RecoveryError::Unavailable)?;if n==0{return Err(RecoveryError::Unavailable);}pos+=n;}
    if file.metadata().map_err(|_|RecoveryError::Unavailable)?.len()!=size{return Err(RecoveryError::Unavailable);}
    Ok(bytes)
}
// Recovery reads deny write and delete sharing for the whole bounded read.
// This is separate from the marker/lock opener, which must share writes.
fn open_slot(parent:&File)->Result<File,ProfileError>{
    let mut encoded:Vec<u16>=SLOT.encode_utf16().collect();
    let length=u16::try_from(encoded.len()*2).map_err(|_|ProfileError::InvalidRequest)?;
    let mut unicode=UnicodeString{length,maximum_length:length,buffer:encoded.as_mut_ptr()};
    let attributes=ObjectAttributes{length:std::mem::size_of::<ObjectAttributes>() as u32,root:parent.as_raw_handle(),name:&mut unicode,attributes:OBJ_CASE_INSENSITIVE|OBJ_DONT_REPARSE,security:std::ptr::null_mut(),qos:std::ptr::null_mut()};
    let mut handle=std::ptr::null_mut();let mut io=IoStatusBlock{status_or_pointer:0,information:0};
    let status=unsafe{NtCreateFile(&mut handle,1|READ_ATTRIBUTES|SYNCHRONIZE,&attributes,&mut io,std::ptr::null(),0x80,1,FILE_OPEN,SYNCHRONOUS_NONALERT|FILE_NON_DIRECTORY,std::ptr::null(),0)};
    let file=if !handle.is_null()&&handle as isize != -1 {Some(unsafe{File::from_raw_handle(handle)})}else{None};
    if status!=0||io.status_or_pointer as i32!=0 {
        return Err(if matches!(status as u32,0xc0000034|0xc000003a){ProfileError::MissingEntry}else{ProfileError::CreationFailed});
    }
    if io.information!=1{return Err(ProfileError::CreationFailed);}file.ok_or(ProfileError::CreationFailed)
}
// A fresh temporary is opened only under the original held source-data handle.
fn create_temp(parent:&File,name:&str)->Result<File,RecoveryError>{
    if !name.starts_with(".dictation-recovery-")||!name.ends_with(".tmp")||name.contains(['\\','/',':','\0']){return Err(RecoveryError::Invalid);}
    let mut encoded:Vec<u16>=name.encode_utf16().collect();let length=u16::try_from(encoded.len()*2).map_err(|_|RecoveryError::Invalid)?;
    let mut unicode=UnicodeString{length,maximum_length:length,buffer:encoded.as_mut_ptr()};
    let attributes=ObjectAttributes{length:std::mem::size_of::<ObjectAttributes>() as u32,root:parent.as_raw_handle(),name:&mut unicode,attributes:OBJ_CASE_INSENSITIVE|OBJ_DONT_REPARSE,security:std::ptr::null_mut(),qos:std::ptr::null_mut()};
    let mut handle=std::ptr::null_mut();let mut io=IoStatusBlock{status_or_pointer:0,information:0};
    // DELETE is needed for rename; FILE_SHARE_READ retains the exact temp handle.
    let status=unsafe{NtCreateFile(&mut handle,0x10000|1|2|READ_ATTRIBUTES|SYNCHRONIZE,&attributes,&mut io,std::ptr::null(),0x80,1,FILE_CREATE,SYNCHRONOUS_NONALERT|FILE_NON_DIRECTORY,std::ptr::null(),0)};
    let file=if !handle.is_null()&&handle as isize != -1 {Some(unsafe{File::from_raw_handle(handle)})}else{None};
    if status!=0||io.status_or_pointer as i32!=0||io.information!=2{return Err(RecoveryError::Unavailable);}file.ok_or(RecoveryError::Unavailable)
}
#[repr(C)]
struct Rename {replace:u8,root:*mut c_void,name_bytes:u32,name:[u16;26]}
fn replace(file:&File)->Result<(),RecoveryError>{
    let name:Vec<u16>=SLOT.encode_utf16().collect();if name.len()>26{return Err(RecoveryError::Invalid);}
    let mut info=Rename{replace:1,root:std::ptr::null_mut(),name_bytes:(name.len()*2) as u32,name:[0;26]};info.name[..name.len()].copy_from_slice(&name);
    let mut io=IoStatusBlock{status_or_pointer:0,information:0};
    // A simple filename and null RootDirectory preserve the same parent.
    let status=unsafe{NtSetInformationFile(file.as_raw_handle(),&mut io,&info as *const _ as *const c_void,std::mem::size_of::<Rename>() as u32,10)};
    if status!=0||io.status_or_pointer as i32!=0{return Err(RecoveryError::Unknown);}Ok(())
}
// Only for a verified fresh handle before any rename is attempted. Never use
// a pathname to delete a possibly replaced or previously published file.
fn delete_unpublished(file:&File)->Result<(),RecoveryError>{
    let mut io=IoStatusBlock{status_or_pointer:0,information:0};
    let disposition=FileDispositionInformation{delete_file:1};
    let status=unsafe{NtSetInformationFile(file.as_raw_handle(),&mut io,&disposition as *const _ as *const c_void,std::mem::size_of::<FileDispositionInformation>() as u32,13)};
    if status!=0||io.status_or_pointer as i32!=0{return Err(RecoveryError::Unavailable);}Ok(())
}
/// Not deserializable or constructible by a peer; success is bound to this owner.
pub struct RecoveryCommit {revision:u64,sha256:[u8;32]}
impl RecoveryCommit {pub fn revision(&self)->u64{self.revision} pub fn sha256(&self)->&[u8;32]{&self.sha256}}
/// Private native observation token. The target and owner are not caller-supplied on commit.
pub struct RecoveryRead { owner:[u8;16], revision:u64, slot_hash:Option<[u8;32]>, key:String, text:Option<String> }
impl RecoveryRead {pub fn text(&self)->Option<&str>{self.text.as_deref()}}
fn slot_hash(value:&Option<Vec<u8>>)->Option<[u8;32]>{value.as_ref().map(|bytes|Sha256::digest(bytes).into())}
pub(crate) struct DictationRecoveryStore { roots:Option<OrdinarySourceRoots>, owner:[u8;16], revision:u64, unknown:bool, evidence:Option<File> }
impl DictationRecoveryStore {
    fn discard_unpublished(&mut self,file:File){
        if delete_unpublished(&file).is_err(){self.evidence=Some(file);}
    }
    pub(crate) fn open(profile:Arc<OrdinaryProfile>)->Result<Self,RecoveryError>{Self::open_inner(profile,false)}
    #[cfg(test)]
    pub(crate) fn open_injected_read_failure(profile:Arc<OrdinaryProfile>)->Result<Self,RecoveryError>{Self::open_inner(profile,true)}
    // The mutex protects only the boolean reservation. Filesystem preparation
    // and load happen after releasing it. This synchronous API has no hard I/O
    // deadline; ownership remains held through completion or error cleanup.
    fn open_inner(profile:Arc<OrdinaryProfile>,injected_read_failure:bool)->Result<Self,RecoveryError>{
        let mut owner_id=[0u8;16];getrandom::fill(&mut owner_id).map_err(|_|RecoveryError::Unavailable)?;
        {let mut flag=profile.recovery_in_use.lock().map_err(|_|RecoveryError::Unavailable)?;if *flag{return Err(RecoveryError::Unavailable);}*flag=true;}
        let roots=match OrdinarySourceRoots::prepare(profile.clone()){Ok(v)=>v,Err(_)=>{if let Ok(mut flag)=profile.recovery_in_use.lock(){*flag=false;}return Err(RecoveryError::Unavailable);}};
        let owner=Self{roots:Some(roots),owner:owner_id,revision:0,unknown:false,evidence:None};
        // Read-only failure does not make a mutation uncertain or retain the owner.
        if injected_read_failure{return Err(RecoveryError::Unavailable);}
        owner.load()?;Ok(owner)
    }
    /// Reopened data is for review only: no prior operation receipt is restored.
    pub(crate) fn load(&self)->Result<Option<Vec<u8>>,RecoveryError>{
        if self.unknown{return Err(RecoveryError::Unknown);}let roots=self.roots.as_ref().ok_or(RecoveryError::Unavailable)?;
        roots.revalidate().map_err(|_|RecoveryError::Unavailable)?;let parent=&roots.handles.directories[0].file;
        let file=match open_slot(parent){Ok(v)=>v,Err(ProfileError::MissingEntry)=>return Ok(None),Err(_)=>return Err(RecoveryError::Unavailable)};
        let id=file_identity(&file).map_err(|_|RecoveryError::Unavailable)?;check_regular(&file,id).map_err(|_|RecoveryError::Unavailable)?;
        let bytes=read(&file)?;validate(&bytes)?;roots.revalidate().map_err(|_|RecoveryError::Unavailable)?;Ok(Some(bytes))
    }
    pub(crate) fn review_target(&mut self,project:&str,task:Option<&str>)->Result<Option<String>,RecoveryError>{
        let key=context_key(project,task)?;
        let Some(bytes)=self.load()? else{return Ok(None);};
        let envelope:Envelope=serde_json::from_slice(&bytes).map_err(|_|RecoveryError::Invalid)?;
        Ok(envelope.records.0.get(&key).cloned())
    }
    pub(crate) fn read_target(&self,project:&str,task:Option<&str>)->Result<RecoveryRead,RecoveryError>{
        let key=context_key(project,task)?;
        self.read_key(key)
    }
    pub(super) fn read_comment(&self,tag:&[u8;32])->Result<RecoveryRead,RecoveryError>{
        self.read_key(format!("native-file-comment:{}",hex(tag)))
    }
    pub(super) fn read_connected_text(&self,tag:&[u8;32])->Result<RecoveryRead,RecoveryError>{
        self.read_key(format!("native-connected-text-v1:{}",hex(tag)))
    }
    pub(super) fn read_connected_generation(&self)->Result<RecoveryRead,RecoveryError>{
        self.read_key("native-connected-text-generation-v1".into())
    }
    /// Remove the reviewed connected record and advance the shared opaque
    /// generation in one replacement. Existing recovery domains are preserved.
    pub(super) fn clear_connected_text(&mut self,read:&RecoveryRead)->Result<RecoveryCommit,RecoveryError>{
        if self.unknown {return Err(RecoveryError::Unknown);}
        if read.owner!=self.owner || read.revision!=self.revision || !read.key.starts_with("native-connected-text-v1:") {return Err(RecoveryError::Conflict);}
        let raw=self.load()?;
        if slot_hash(&raw)!=read.slot_hash {return Err(RecoveryError::Conflict);}
        let mut records=if let Some(bytes)=raw {let envelope:Envelope=serde_json::from_slice(&bytes).map_err(|_|RecoveryError::Invalid)?;envelope.records.0} else {BTreeMap::new()};
        if records.get(&read.key).map(String::as_str)!=read.text.as_deref() {return Err(RecoveryError::Conflict);}
        records.remove(&read.key);
        let marker="native-connected-text-generation-v1";
        let owner=read.key.strip_prefix("native-connected-text-v1:").ok_or(RecoveryError::Invalid)?;
        let history=super::connected_text_recovery::advance_connected_generation(records.get(marker).map(String::as_str),owner).map_err(|_|RecoveryError::Invalid)?;
        records.insert(marker.into(),history);
        let bytes=serde_json::to_vec(&serde_json::json!({"version":1,"records":records})).map_err(|_|RecoveryError::Invalid)?;
        self.commit_inner(&bytes,0,Some(read.slot_hash))
    }
    pub(super) fn read_project_text(&self,tag:&[u8;32])->Result<RecoveryRead,RecoveryError>{
        self.read_key(format!("native-project-text-v1:{}",hex(tag)))
    }
    /// Enumerate only validated project-text identifiers and protected records.
    pub(super) fn project_text_records(&self)->Result<Vec<([u8;32],Zeroizing<String>)>,RecoveryError>{
        if self.unknown {return Err(RecoveryError::Unknown);}
        let roots=self.roots.as_ref().ok_or(RecoveryError::Unavailable)?;
        roots.revalidate().map_err(|_|RecoveryError::Unavailable)?;
        let file=match open_slot(&roots.handles.directories[0].file) {
            Ok(file)=>file, Err(ProfileError::MissingEntry)=>{
                roots.revalidate().map_err(|_|RecoveryError::Unavailable)?;
                return Ok(Vec::new());
            },
            Err(_)=>return Err(RecoveryError::Unavailable),
        };
        let id=file_identity(&file).map_err(|_|RecoveryError::Unavailable)?;
        check_regular(&file,id).map_err(|_|RecoveryError::Unavailable)?;
        let bytes=read_inventory(&file)?;
        let records=collect_project_text_records(&bytes)?;
        roots.revalidate().map_err(|_|RecoveryError::Unavailable)?;
        Ok(records)
    }
    pub(super) fn read_guided_notes(&self,tag:&[u8;32])->Result<RecoveryRead,RecoveryError>{
        self.read_key(format!("native-guided-review-v1:{}",hex(tag)))
    }
    pub(super) fn read_work_rich(&self)->Result<RecoveryRead,RecoveryError>{
        self.read_key("native-work-rich-v1".into())
    }
    pub(super) fn read_work_plain(&self)->Result<RecoveryRead,RecoveryError>{
        self.read_key("native-work-plain-v1".into())
    }
    pub(super) fn read_work_layout(&self)->Result<RecoveryRead,RecoveryError>{
        self.read_key("native-work-layout-v1".into())
    }
    pub(super) fn read_work_image_prompt(&self)->Result<RecoveryRead,RecoveryError>{
        self.read_key("native-work-image-prompt-v1".into())
    }
    pub(super) fn read_spaces_parked(&self)->Result<RecoveryRead,RecoveryError>{
        self.read_key("native-spaces-parked-v1".into())
    }
    fn read_key(&self,key:String)->Result<RecoveryRead,RecoveryError>{
        let raw=self.load()?;
        let text=if let Some(bytes)=raw.as_ref(){let envelope:Envelope=serde_json::from_slice(bytes).map_err(|_|RecoveryError::Invalid)?;envelope.records.0.get(&key).cloned()}else{None};
        Ok(RecoveryRead{owner:self.owner,revision:self.revision,slot_hash:slot_hash(&raw),key,text})
    }
    pub(super) fn capture_room(&self,read:&RecoveryRead)->Result<bool,RecoveryError>{
        let raw=self.load()?;
        if self.unknown || self.owner!=read.owner || self.revision!=read.revision || slot_hash(&raw)!=read.slot_hash{return Ok(false);}
        let records=raw.as_deref().map(parse_speech_records).transpose()?.unwrap_or_default();
        let old=read.text().unwrap_or("").encode_utf16().count();
        let total:usize=records.values().map(|text|text.encode_utf16().count()).sum();
        // Reserve one complete bounded capture even when an existing record needs a separating space.
        let reserve=131072+usize::from(old>0);
        Ok((records.contains_key(&read.key)||records.len()<128)&&old+reserve<=MAX_CONTEXT&&total+reserve<=MAX_TOTAL)
    }
    pub(super) fn matches_read(&self, read:&RecoveryRead)->Result<bool,RecoveryError>{
        Ok(!self.unknown && read.owner==self.owner && read.revision==self.revision && read.slot_hash==slot_hash(&self.load()?))
    }
    pub(crate) fn commit_target(&mut self,read:&RecoveryRead,new_text:Option<&str>)->Result<RecoveryCommit,RecoveryError>{self.commit_target_inner(read,new_text,0)}
    #[cfg(test)]
    pub(crate) fn commit_target_injected(&mut self,read:&RecoveryRead,new_text:Option<&str>,injected:u8)->Result<RecoveryCommit,RecoveryError>{self.commit_target_inner(read,new_text,injected)}
    fn commit_target_inner(&mut self,read:&RecoveryRead,new_text:Option<&str>,injected:u8)->Result<RecoveryCommit,RecoveryError>{
        if self.unknown{return Err(RecoveryError::Unknown);}
        if read.owner!=self.owner||read.revision!=self.revision{return Err(RecoveryError::Conflict);}
        if new_text.is_some_and(|s|s.is_empty()||s.encode_utf16().count()>MAX_CONTEXT){return Err(RecoveryError::Invalid);}
        let raw=self.load()?;if slot_hash(&raw)!=read.slot_hash{return Err(RecoveryError::Conflict);}
        let mut records=if let Some(bytes)=raw{let envelope:Envelope=serde_json::from_slice(&bytes).map_err(|_|RecoveryError::Invalid)?;envelope.records.0}else{BTreeMap::new()};
        if records.get(&read.key).map(String::as_str)!=read.text.as_deref(){return Err(RecoveryError::Conflict);}
        match new_text{Some(text)=>{records.insert(read.key.clone(),text.to_owned());},None=>{records.remove(&read.key);}}
        let bytes=serde_json::to_vec(&serde_json::json!({"version":1,"records":records})).map_err(|_|RecoveryError::Invalid)?;
        self.commit_inner(&bytes,injected,Some(read.slot_hash))
    }
    #[cfg(test)]
    pub(crate) fn commit(&mut self,bytes:&[u8])->Result<RecoveryCommit,RecoveryError>{
        self.commit_inner(bytes,0,None)
    }
    #[cfg(test)]
    pub(crate) fn hold_read_for_test(&self)->Result<File,RecoveryError>{
        let roots=self.roots.as_ref().ok_or(RecoveryError::Unavailable)?;
        roots.revalidate().map_err(|_|RecoveryError::Unavailable)?;
        open_slot(&roots.handles.directories[0].file).map_err(|_|RecoveryError::Unavailable)
    }
    #[cfg(test)]
    pub(crate) fn commit_injected(&mut self,bytes:&[u8],injected:u8)->Result<RecoveryCommit,RecoveryError>{self.commit_inner(bytes,injected,None)}
    fn commit_inner(&mut self,bytes:&[u8],injected:u8,expected:Option<Option<[u8;32]>>)->Result<RecoveryCommit,RecoveryError>{
        if self.unknown{return Err(RecoveryError::Unknown);}validate(bytes)?;
        // Validate and close the old fixed-slot handle before replacement.
        let original=self.load()?;
        if expected.is_some_and(|hash|hash!=slot_hash(&original)){return Err(RecoveryError::Conflict);}
        let roots=self.roots.as_ref().ok_or(RecoveryError::Unavailable)?;roots.revalidate().map_err(|_|RecoveryError::Unavailable)?;
        let parent=&roots.handles.directories[0].file;let mut nonce=[0u8;16];getrandom::fill(&mut nonce).map_err(|_|RecoveryError::Unavailable)?;
        let name=format!(".dictation-recovery-{}.tmp",hex(&nonce));let mut temp=create_temp(parent,&name)?;
        let id=match file_identity(&temp){Ok(id)=>id,Err(_)=>{self.discard_unpublished(temp);return Err(RecoveryError::Unavailable);}};
        if check_regular(&temp,id).is_err(){self.discard_unpublished(temp);return Err(RecoveryError::Unavailable);}
        if temp.write_all(bytes).and_then(|_|temp.sync_all()).is_err(){self.discard_unpublished(temp);return Err(RecoveryError::Unavailable);}
        if injected==1 {self.discard_unpublished(temp);return Err(RecoveryError::Unavailable);}
        if let Some(hash)=expected {
            match self.load(){Ok(current) if slot_hash(&current)==hash=>{},Ok(_)=>{self.discard_unpublished(temp);return Err(RecoveryError::Conflict);},Err(error)=>{self.discard_unpublished(temp);return Err(error);}}
        }
        if roots.revalidate().is_err(){self.evidence=Some(temp);self.unknown=true;return Err(RecoveryError::Unknown);}
        if replace(&temp).is_err(){self.evidence=Some(temp);self.unknown=true;return Err(RecoveryError::Unknown);}
        if injected==2 {self.evidence=Some(temp);self.unknown=true;return Err(RecoveryError::Unknown);}
        drop(temp);
        let verified=(||{let file=open_slot(parent).map_err(|_|RecoveryError::Unknown)?;check_regular(&file,id).map_err(|_|RecoveryError::Unknown)?;if read(&file)?!=bytes{return Err(RecoveryError::Unknown);}roots.revalidate().map_err(|_|RecoveryError::Unknown)?;Ok(file)})();
        let verified_file=match verified{Ok(file)=>file,Err(_)=>{self.unknown=true;return Err(RecoveryError::Unknown);}};
        let Some(next)=self.revision.checked_add(1) else {self.unknown=true;self.evidence=Some(verified_file);return Err(RecoveryError::Unknown);};
        self.revision=next;
        let receipt=RecoveryCommit{revision:next,sha256:Sha256::digest(bytes).into()};
        drop(verified_file);
        Ok(receipt)
    }
}
impl Drop for DictationRecoveryStore {
    // Unknown publication retains the roots and evidence for reconciliation.
    // Otherwise the mutex is held only to clear the reservation. A poisoned
    // lock leaves the reservation set, so a new owner cannot enter unsafely.
    fn drop(&mut self){if self.unknown {if let Some(roots)=self.roots.take(){std::mem::forget(roots);}if let Some(file)=self.evidence.take(){std::mem::forget(file);}return;}if let Some(roots)=self.roots.as_ref(){if let Ok(mut flag)=roots.profile.recovery_in_use.lock(){*flag=false;}}}
}

#[cfg(test)]
mod review_key_tests {
    use super::*;
    #[test]
    fn recovery_unpublished_handle_cleanup_preserves_slot() {
        use std::{fs, os::windows::fs::OpenOptionsExt, path::PathBuf};
        let source=PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/ordinary_profile.rs").canonicalize().unwrap();
        let checkout=source.ancestors().find(|p|p.join("rust/Cargo.toml").is_file() && p.join("package.json").is_file() && p.join(".git").exists()).unwrap();
        let artifacts=checkout.join("artifacts/p3-ordinary-profile-tests");
        fs::create_dir_all(&artifacts).unwrap();
        let artifacts=artifacts.canonicalize().unwrap();
        assert!(artifacts.starts_with(checkout));
        let mut nonce=[0u8;16];getrandom::fill(&mut nonce).unwrap();
        let directory=artifacts.join(format!("recovery-cleanup-{}",hex(&nonce)));
        fs::create_dir(&directory).unwrap();
        let parent=fs::OpenOptions::new().read(true).custom_flags(0x02000000).open(&directory).unwrap();
        let slot=directory.join(SLOT);
        fs::write(&slot,b"original slot").unwrap();
        for suffix in ["partial","complete"] {
            let name=format!(".dictation-recovery-{suffix}.tmp");
            let mut file=create_temp(&parent,&name).unwrap();
            file.write_all(suffix.as_bytes()).unwrap();
            file.sync_all().unwrap();
            delete_unpublished(&file).unwrap();
            drop(file);
            assert!(!directory.join(name).exists());
            assert_eq!(fs::read(&slot).unwrap(),b"original slot");
        }
        drop(parent);
        fs::remove_file(slot).unwrap();
        fs::remove_dir(directory).unwrap();
    }
    #[test]
    fn project_text_inventory_is_bounded_exact_and_excludes_other_domains() {
        let key=format!("native-project-text-v1:{}", "ab".repeat(32));
        let upper=format!("native-project-text-v1:{}", "AB".repeat(32));
        let data=serde_json::to_vec(&serde_json::json!({"version":1,"records":{
            (key):"protected", (upper):"ignored", "native-project-text-v1:abcd":"ignored",
            "native-guided-review-v1:0000":"not returned"}})).unwrap();
        let records=collect_project_text_records(&data).unwrap();
        assert_eq!(records.len(),1);
        assert_eq!(records[0].0,[0xab;32]);
        assert_eq!(records[0].1.as_str(),"protected");
        assert!(collect_project_text_records(br#"{"version":1,"records":{"same":"a","same":"b"}}"#).is_err());
        assert!(collect_project_text_records(br#"{"version":1,"records":{},"future":true}"#).is_err());
        assert!(collect_project_text_records(&vec![b' ';MAX_BYTES+1]).is_err());
    }
    #[test]
    fn js_stringify_context_vectors_preserve_unicode_quotes_and_null() {
        assert_eq!(context_key("p",None).unwrap(),"native-dictation:35bccbfd8c7529380b278a84081eb482892904c5b43c327aa801526b57f9e358");
        assert_eq!(context_key("café\"漢字",Some("chat-🧭")).unwrap(),"native-dictation:21d597bae393715f0543d6543b0f14c1e56e22b103a2ecd9340e63ec2a00f0d2");
        assert_ne!(context_key("p",None).unwrap(),context_key("p",Some("other")).unwrap());
    }
}
