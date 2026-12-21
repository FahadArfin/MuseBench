//! Project-only native folder selection. Directory ownership outlives source dispatch.
use crate::{host_service::HostHandle,native_file_io::FileIoError,native_file_service::NativeFileHandle,platform_runtime::{FileGrantCapability,NativeModalUi,Pending,PlatformRuntime,RuntimeReply}};
use gpui_kit::{App,Window};
use musebench_core::code_protocol::{CodeOutcome,Target};
use musebench_platform::{services::{FilePurpose,PlatformError,PlatformOutcome,PlatformRequest},windows_services::ProjectDirectory};
use raw_window_handle::{HasWindowHandle,RawWindowHandle};
use std::thread::{self,JoinHandle};

#[derive(Clone)] pub(super) struct Binding {pub target:Option<Target>,pub selection:String}
impl Binding {fn same(&self,b:&Self)->bool{musebench_core::code_state::same_target(&self.target,&b.target)&&self.selection==b.selection}}
enum Phase {Idle,Modal(Binding,NativeModalUi),Consume(Binding,Pending<Result<ProjectDirectory,PlatformError>>,FileGrantCapability),Register(Binding,JoinHandle<(ProjectDirectory,Result<String,FileIoError>)>),Ready(Binding,ProjectDirectory,String),Dispatched(ProjectDirectory,String),Unknown(Option<ProjectDirectory>)}
pub(super) struct ProjectFolder {runtime:PlatformRuntime,file:NativeFileHandle,phase:Phase,epoch:u64,closing:bool,visible:bool,invalidated:bool,pub status:String}
impl ProjectFolder {
 pub fn new(host:&HostHandle,window:&Window)->Result<Self,&'static str>{
  let hwnd=match HasWindowHandle::window_handle(window).map_err(|_|"Project picker window unavailable")?.as_raw(){RawWindowHandle::Win32(h)=>h.hwnd.get() as usize,_=>return Err("Project picker requires Windows")};
  let generation=crate::app_control::now_ms().max(1);let owner=format!("native-project-window-{generation}");
  Ok(Self{runtime:PlatformRuntime::new(hwnd,generation,owner).map_err(|_|"Project picker unavailable")?,file:host.new_file_channel().map_err(|_|"Project source channel unavailable")?,phase:Phase::Idle,epoch:0,closing:false,visible:true,invalidated:false,status:String::new()})
 }
 pub fn ready(&self)->bool{!self.closing&&self.visible&&matches!(self.phase,Phase::Idle)&&!self.file.unknown()}
 pub fn begin(&mut self,binding:Binding,window:&mut Window,cx:&mut App)->bool{
  if !self.ready(){return false;} self.invalidated=false; let Some(epoch)=self.epoch.checked_add(1) else{return false};self.epoch=epoch;
  let request=PlatformRequest::PickOpen{purpose:FilePurpose::ProjectOpen,filters:vec![]};
  match NativeModalUi::begin(&mut self.runtime,request,epoch,window,cx,None){Ok(modal)=>{self.phase=Phase::Modal(binding,modal);self.status="Choose a project folder.".into();true},Err(_)=>{self.status="Folder picker unavailable.".into();false}}
 }
 pub fn poll(&mut self,current:&Binding,window:&mut Window,cx:&mut App)->Option<(Binding,String)>{
  let phase=std::mem::replace(&mut self.phase,Phase::Idle);
  match phase {
   Phase::Idle=>{},
   Phase::Modal(binding,modal)=>match modal.request.reply.poll(){
    Ok(None)=>self.phase=Phase::Modal(binding,modal),
    result=>{let restored=modal.finish(&mut self.runtime,self.epoch,window,cx).is_ok_and(|v|v.current);if !restored||!binding.same(current)||self.closing||!self.visible||self.invalidated {self.status="Project selection changed; no folder opened.".into();return None;}
     match result {Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant)))) if grant.is_current()&&grant.purpose()==FilePurpose::ProjectOpen=>match self.runtime.consume_code_project_directory(grant.clone()){Ok(pending)=>self.phase=Phase::Consume(binding,pending,grant),Err(_)=>self.status="Folder grant unavailable.".into()},Ok(Some(PlatformOutcome::Unknown(_)))=>{self.status="Folder picker outcome unknown.".into();self.phase=Phase::Unknown(None)},_=>self.status="No folder selected.".into()}
    }
   },
   Phase::Consume(binding,pending,grant)=>match pending.poll(){Ok(None)=>self.phase=Phase::Consume(binding,pending,grant),Ok(Some(Ok(directory))) if binding.same(current)&&grant.is_current()&&!self.closing&&self.visible&&!self.invalidated=>{
    let host=self.file.clone();let captured=binding.clone();
    match thread::Builder::new().name("code-project-capability".into()).spawn(move||{
     let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||{let path=directory.source_path().map_err(|_|FileIoError::Rejected)?.to_str().ok_or(FileIoError::Rejected)?.to_owned();let (volume,index)=directory.identity();let value=host.call("projectDirectory",serde_json::json!({"target":captured.target,"selection":captured.selection,"path":path,"volume":volume.to_string(),"index":index.to_string()}))?;directory.revalidate().map_err(|_|FileIoError::Unknown)?;Ok(value["capability"].as_str().ok_or(FileIoError::Unknown)?.to_owned())})).unwrap_or(Err(FileIoError::Unknown));(directory,result)
    }){Ok(task)=>self.phase=Phase::Register(binding,task),Err(_)=>self.status="Project capability unavailable.".into()}
   },Ok(Some(Ok(_)))=>self.status="Project selection changed; no folder opened.".into(),_=>self.status="Folder grant unavailable.".into()},
   Phase::Register(binding,task)=>{if !task.is_finished(){self.phase=Phase::Register(binding,task)}else{match task.join(){Ok((directory,Ok(cap))) if binding.same(current)&&!self.closing&&self.visible&&!self.invalidated&&directory.revalidate().is_ok()=>{self.phase=Phase::Ready(binding.clone(),directory,cap.clone());return Some((binding,cap));},Ok((directory,Err(FileIoError::Unknown)))=>{self.phase=Phase::Unknown(Some(directory));self.status="Project authorization outcome unknown.".into()},Ok((_directory,_))=>self.status="Project selection changed or unavailable.".into(),Err(_)=>{self.phase=Phase::Unknown(None);self.status="Project authorization outcome unknown.".into()}}}},
   other=>self.phase=other,
  } None
 }
 pub fn dispatched(&mut self,id:String)->bool{let phase=std::mem::replace(&mut self.phase,Phase::Idle);if let Phase::Ready(_,directory,_)=phase{self.phase=Phase::Dispatched(directory,id);true}else{self.phase=phase;false}}
 pub fn discard_ready(&mut self){if matches!(self.phase,Phase::Ready(..)){self.phase=Phase::Idle;}}
 pub fn receipt(&mut self,id:&str,outcome:Option<&CodeOutcome>){let phase=std::mem::replace(&mut self.phase,Phase::Idle);self.phase=match phase {Phase::Dispatched(directory,expected) if expected==id=>if matches!(outcome,Some(CodeOutcome::Applied|CodeOutcome::Rejected))&&directory.revalidate().is_ok(){Phase::Idle}else{Phase::Unknown(Some(directory))},other=>other};}
 pub fn set_visible(&mut self,visible:bool){
  if self.visible==visible{return;}self.visible=visible;
  if !visible {self.invalidated=true;self.epoch=self.epoch.saturating_add(1);let _=self.runtime.set_document_epoch(self.epoch);}
 }
 pub fn begin_close(&mut self){self.closing=true;self.epoch=self.epoch.saturating_add(1);self.runtime.revoke();}
 pub fn close_ready(&mut self)->bool{self.closing&&matches!(self.phase,Phase::Idle|Phase::Unknown(_))&&self.runtime.poll_closed().unwrap_or(false)}
 pub fn unknown(&self)->bool{matches!(self.phase,Phase::Unknown(_))||self.file.unknown()}
}
