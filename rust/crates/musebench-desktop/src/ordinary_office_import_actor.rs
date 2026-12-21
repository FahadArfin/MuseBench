//! Native held-file owner for a bounded Office import review.
use super::*;
use crate::{native_file_io::CHUNK_BYTES,native_file_name::import_file_name,platform_runtime::FileGrantCapability};
use base64::{engine::general_purpose::STANDARD,Engine};
use musebench_platform::services::FilePurpose;
use sha2::{Digest,Sha256};
use std::{fs::File,io::{Read,Seek,SeekFrom}};

const LIMIT:u64=32*1024*1024;
pub(crate) enum OfficeImportAction { Prepare{file:File,grant:FileGrantCapability}, Cancel{review_token:String}, Confirm{review_token:String} }
pub(crate) struct OfficeImportTicket(Receiver<Result<Value,HostError>>);
impl OfficeImportTicket {pub(crate) fn poll(&self)->Option<Result<Value,HostError>>{match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}}}
impl OrdinaryCodeActor {
    pub(crate) fn office_import(&self,action:OfficeImportAction)->Result<OfficeImportTicket,HostError>{let(tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::OfficeImport(action,tx)).map_err(|_|HostError::Rejected)?;Ok(OfficeImportTicket(rx))}
}
pub(super) struct OfficeImportOwner { pub file:File,pub grant:FileGrantCapability,pub review_token:String,pub hash:String,pub length:u64 }
pub(super) fn checked_hash(file:&mut File,length:u64)->Result<String,HostError>{
    if file.metadata().map_err(|_|HostError::Rejected)?.len()!=length{return Err(HostError::Rejected);}
    file.seek(SeekFrom::Start(0)).map_err(|_|HostError::Rejected)?;let mut hash=Sha256::new();let mut count=0u64;let mut buffer=Zeroizing::new([0u8;CHUNK_BYTES]);
    loop{let n=file.read(&mut *buffer).map_err(|_|HostError::Rejected)?;if n==0{break;}count+=n as u64;if count>length{return Err(HostError::Rejected);}hash.update(&buffer[..n]);}
    if count!=length||file.metadata().map_err(|_|HostError::Rejected)?.len()!=length{return Err(HostError::Rejected);}Ok(format!("{:x}",hash.finalize()))
}
impl Lane {
    pub(super) fn office_import(&mut self,action:OfficeImportAction,owner:&mut Option<OfficeImportOwner>,deadline:Instant)->Result<Value,HostError>{
        match action {
            OfficeImportAction::Prepare{mut file,grant}=>{
                if owner.is_some()||grant.purpose()!=FilePurpose::WorkImport||!grant.is_current(){return Err(HostError::Rejected);}
                let name=import_file_name(&file,"workOffice").map_err(|_|HostError::Rejected)?;let length=file.metadata().map_err(|_|HostError::Rejected)?.len();
                if length==0||length>LIMIT{return Err(HostError::Rejected);}let hash=checked_hash(&mut file,length)?;if !grant.is_current(){return Err(HostError::Rejected);}
                let response=self.file_channel("ordinary-work-office-import",json!({"phase":"begin","fileName":name,"byteLength":length,"sha256":hash}),deadline)?;
                let transfer=response["transferId"].as_str().filter(|v|!v.is_empty()&&v.len()<=200).ok_or(HostError::UnknownOutcome)?.to_owned();
                let mut review_to_cancel=None;
                let operation=(||{
                    file.seek(SeekFrom::Start(0)).map_err(|_|HostError::Rejected)?;let mut offset=0u64;let mut digest=Sha256::new();let mut buffer=Zeroizing::new([0u8;CHUNK_BYTES]);
                    while offset<length{if !grant.is_current(){return Err(HostError::Rejected);}let n=file.read(&mut *buffer).map_err(|_|HostError::Rejected)?;if n==0||offset+n as u64>length{return Err(HostError::Rejected);}digest.update(&buffer[..n]);let part=self.file_channel("ordinary-work-office-import",json!({"phase":"chunk","transferId":transfer,"offset":offset,"data":STANDARD.encode(&buffer[..n])}),deadline)?;offset+=n as u64;if part["nextOffset"].as_u64()!=Some(offset){return Err(HostError::UnknownOutcome);}}
                    if format!("{:x}",digest.finalize())!=hash||!grant.is_current()||checked_hash(&mut file,length)?!=hash{return Err(HostError::Rejected);}
                    let review=self.file_channel("ordinary-work-office-import",json!({"phase":"finish","transferId":transfer}),deadline)?;
                    let token=review["reviewToken"].as_str().filter(|v|!v.is_empty()&&v.len()<=200).ok_or(HostError::UnknownOutcome)?.to_owned();
                    review_to_cancel=Some(token.clone());
                    let expected=if name.to_ascii_lowercase().ends_with(".docx"){"document"}else{"slides"};
                    if review["kind"]!=expected||review["fileName"]!=name||review["byteLength"].as_u64()!=Some(length)||review["sha256"]!=hash||review["title"].as_str().is_none_or(|v|v.is_empty()||v.len()>500)||review["warnings"].as_array().is_none_or(|v|v.len()>100||v.iter().any(|s|s.as_str().is_none_or(|s|s.len()>2000))){return Err(HostError::UnknownOutcome);}
                    if !grant.is_current()||checked_hash(&mut file,length)?!=hash{return Err(HostError::Rejected);}
                    Ok((review,token))
                })();
                match operation {Ok((review,review_token))=>{*owner=Some(OfficeImportOwner{file,grant,review_token,hash,length});Ok(review)},Err(error)=>{let params=if let Some(token)=review_to_cancel{json!({"phase":"cancel","reviewToken":token})}else{json!({"phase":"cancel","transferId":transfer})};let cancelled=self.file_channel("ordinary-work-office-import",params,deadline);if !cancelled.is_ok_and(|v|v==json!({"cancelled":true})){return Err(HostError::UnknownOutcome);}Err(error)}}
            }
            OfficeImportAction::Cancel{review_token}=>{if owner.as_ref().is_none_or(|o|o.review_token!=review_token){return Err(HostError::Rejected);}let value=self.file_channel("ordinary-work-office-import",json!({"phase":"cancel","reviewToken":review_token}),deadline)?;if value!=json!({"cancelled":true}){return Err(HostError::UnknownOutcome);}*owner=None;Ok(value)}
            OfficeImportAction::Confirm{review_token}=>{let Some(saved)=owner.as_mut() else{return Err(HostError::Rejected);};if saved.review_token!=review_token{return Err(HostError::Rejected);}let valid=saved.grant.is_current()&&checked_hash(&mut saved.file,saved.length).ok().as_ref()==Some(&saved.hash);if !valid{let cancelled=self.file_channel("ordinary-work-office-import",json!({"phase":"cancel","reviewToken":review_token}),deadline);if !cancelled.is_ok_and(|v|v==json!({"cancelled":true})){return Err(HostError::UnknownOutcome);}*owner=None;return Err(HostError::Rejected);}let mut saved=owner.take().expect("validated owner");let result=self.work_create_from_review(review_token,deadline).map_err(|_|HostError::UnknownOutcome)?;if !saved.grant.is_current()||checked_hash(&mut saved.file,saved.length).ok().as_ref()!=Some(&saved.hash){return Err(HostError::UnknownOutcome);}Ok(json!({"status":result.status,"itemId":result.item_id,"kind":result.kind,"title":result.title,"libraryRevision":result.library_revision,"documentRevision":result.document_revision}))}
        }
    }
}
