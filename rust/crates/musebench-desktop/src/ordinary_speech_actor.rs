//! Finite priority speech controls and native-owned recovery transactions.
//! This child module never opens a microphone or accepts a filesystem path.
use super::*;
use musebench_platform::ordinary_profile::OrdinaryRecoveryRead;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::{Arc, Mutex}};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
pub struct SpeechBinding {
    pub project_id:String, pub task_id:Option<String>, pub view_id:String,
    pub focus_nonce:String, pub focus_epoch:u64, pub window_id:String,
}
impl SpeechBinding {
    fn valid(&self)->bool {
        let id=musebench_core::protocol::valid_identifier;
        id(&self.project_id)&&self.task_id.as_deref().is_none_or(id)&&id(&self.view_id)&&id(&self.focus_nonce)
            &&self.focus_epoch<=9_007_199_254_740_991&&self.window_id.parse::<u64>().is_ok_and(|v|v>0&&v.to_string()==self.window_id)
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SpeechMethod {Start, Stop, Revoke}
impl SpeechMethod {fn name(self)->&'static str{match self{Self::Start=>"start",Self::Stop=>"stop",Self::Revoke=>"revoke"}}}
pub struct SpeechReply {pub completed:bool, pub unknown:bool}
pub struct SpeechTicket(Receiver<Result<SpeechReply,HostError>>);
impl SpeechTicket {pub fn poll(&self)->Option<Result<SpeechReply,HostError>>{match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}}}
pub enum SpeechNotice {Retained{binding:SpeechBinding},Terminal{binding:SpeechBinding,failed:bool,retained:bool}}
pub(super) struct SpeechCommand {method:SpeechMethod,binding:SpeechBinding,reply:SyncSender<Result<SpeechReply,HostError>>,deadline:Instant}
pub(super) type Notices=Arc<Mutex<Option<SpeechNotice>>>;
struct PendingSpeech {method:SpeechMethod,reply:SyncSender<Result<SpeechReply,HostError>>,deadline:Instant}
pub(super) struct SpeechLane {
    receiver:Receiver<SpeechCommand>, notices:Notices, enabled:bool, sequence:u64,
    pending:BTreeMap<String,PendingSpeech>, binding:Option<SpeechBinding>, capture:Option<String>,
    read:Option<(String,OrdinaryRecoveryRead)>, committed:Option<(String,String)>, running:bool,
}
impl SpeechLane {
    pub(super) fn new(receiver:Receiver<SpeechCommand>,notices:Notices,enabled:bool)->Self{Self{receiver,notices,enabled,sequence:0,pending:BTreeMap::new(),binding:None,capture:None,read:None,committed:None,running:false}}
}
impl OrdinaryCodeActor {
    pub fn speech_available(&self)->bool{self.speech_enabled}
    pub fn speech(&self,method:SpeechMethod,binding:SpeechBinding)->Result<SpeechTicket,HostError>{
        if !self.speech_enabled||!binding.valid(){return Err(HostError::Rejected);}
        let(tx,rx)=mpsc::sync_channel(1);
        self.speech_tx.try_send(SpeechCommand{method,binding,reply:tx,deadline:Instant::now()+Duration::from_secs(20)}).map_err(|e|match e{TrySendError::Full(_)=>HostError::Rejected,TrySendError::Disconnected(_)=>HostError::UnknownOutcome})?;
        Ok(SpeechTicket(rx))
    }
    pub fn take_speech_notice(&self)->Option<SpeechNotice>{self.speech_notices.lock().ok()?.take()}
}
fn capture_room(text:Option<&str>)->bool{serde_json::to_vec(&text).is_ok_and(|bytes|bytes.len()<=131072)}
fn exact(value:&Value,keys:&[&str])->bool {value.as_object().is_some_and(|v|v.len()==keys.len()&&keys.iter().all(|key|v.contains_key(*key)))}
fn identifier(value:&Value)->Option<&str>{value.as_str().filter(|s|musebench_core::protocol::valid_identifier(s))}
impl Lane {
    pub(super) fn pump_speech(&mut self)->Result<(),HostError>{
        if self.speech.pending.values().any(|p|Instant::now()>=p.deadline){return Err(HostError::UnknownOutcome);}
        // One active capture and at most one pending start plus one stop/revoke.
        while let Ok(command)=self.speech.receiver.try_recv(){
            let admitted=self.speech.enabled&&Instant::now()<command.deadline&&self.speech.pending.len()<2&&command.binding.valid()
                &&if command.method==SpeechMethod::Start{!self.speech.running&&self.speech.pending.is_empty()&&!self.shutting_down}else{self.speech.running&&self.speech.binding.as_ref()==Some(&command.binding)&&!self.speech.pending.values().any(|p|p.method!=SpeechMethod::Start)};
            if !admitted{let _=command.reply.try_send(Err(HostError::Rejected));continue;}
            // Reserve worst-case JSON escaping for a complete 131072-unit capture.
            // Oversized existing recovery stays reviewable; capture is refused before spawn.
            if command.method==SpeechMethod::Start {
                let room=self.worker.read_recovery_transaction(&command.binding.project_id,command.binding.task_id.as_deref()).ok().is_some_and(|read|capture_room(read.text()));
                if !room{let _=command.reply.try_send(Err(HostError::Rejected));continue;}
            }
            self.speech.sequence=self.speech.sequence.checked_add(1).ok_or(HostError::UnknownOutcome)?;
            let request_id=format!("native-speech-{}",self.speech.sequence);
            if command.method==SpeechMethod::Start{self.speech.binding=Some(command.binding.clone());self.speech.capture=None;self.speech.read=None;self.speech.committed=None;self.speech.running=true;}
            let frame=Zeroizing::new(encode_frame(&json!({"kind":"speech-request","requestId":request_id,"generation":self.generation,"method":command.method.name(),"binding":command.binding}))?);
            self.worker.write_frame(&frame,command.deadline).map_err(|_|HostError::UnknownOutcome)?;
            self.speech.pending.insert(request_id,PendingSpeech{method:command.method,reply:command.reply,deadline:command.deadline});
        }
        Ok(())
    }
    /// Returns true only for one of this finite speech protocol's frames.
    pub(super) fn speech_frame(&mut self,value:&Value)->Result<bool,HostError>{
        let Some(kind)=value.get("kind").and_then(Value::as_str) else{return Ok(false);};
        if !kind.starts_with("speech-"){return Ok(false);}
        if !self.speech.enabled||value["generation"]!=self.generation{return Err(HostError::UnknownOutcome);}
        if kind=="speech-response"{
            if !exact(value,&["kind","requestId","generation","status","captureId","state"]){return Err(HostError::UnknownOutcome);}
            let id=identifier(&value["requestId"]).ok_or(HostError::UnknownOutcome)?;
            let pending=self.speech.pending.remove(id).ok_or(HostError::UnknownOutcome)?;
            let status=value["status"].as_str().ok_or(HostError::UnknownOutcome)?;
            if !["completed","denied","unknown"].contains(&status)||(!value["captureId"].is_null()&&identifier(&value["captureId"]).is_none()){return Err(HostError::UnknownOutcome);}
            if !value["state"].is_null()&&value["state"]["text"]!=""{return Err(HostError::UnknownOutcome);}
            if pending.method==SpeechMethod::Start&&status=="completed" {
                let capture=identifier(&value["captureId"]).ok_or(HostError::UnknownOutcome)?;
                if self.speech.capture.as_deref().is_some_and(|v|v!=capture){return Err(HostError::UnknownOutcome);}
                self.speech.capture=Some(capture.into());
            } else if status!="unknown"&&(pending.method!=SpeechMethod::Start||status=="denied"){self.speech.running=false;}
            let _=pending.reply.try_send(Ok(SpeechReply{completed:status=="completed",unknown:status=="unknown"}));
            if status=="unknown"{return Err(HostError::UnknownOutcome);}
            return Ok(true);
        }
        let binding:SpeechBinding=serde_json::from_value(value["binding"].clone()).map_err(|_|HostError::UnknownOutcome)?;
        if !binding.valid()||self.speech.binding.as_ref()!=Some(&binding){return Err(HostError::UnknownOutcome);}
        if kind=="speech-terminal" {
            if !exact(value,&["kind","generation","binding","captureId","outcome"]){return Err(HostError::UnknownOutcome);}
            let capture=identifier(&value["captureId"]).ok_or(HostError::UnknownOutcome)?;
            if self.speech.capture.as_deref().is_some_and(|v|v!=capture)||!self.speech.running{return Err(HostError::UnknownOutcome);}
            let failed=match value["outcome"].as_str(){Some("stopped")=>false,Some("failed")=>true,_=>return Err(HostError::UnknownOutcome)};
            self.speech.capture=Some(capture.into());
            if !failed{self.speech.running=false;}
            *self.speech.notices.lock().map_err(|_|HostError::UnknownOutcome)?=Some(SpeechNotice::Terminal{binding,failed,retained:self.speech.committed.is_some()});
            return Ok(true);
        }
        // The original target remains authorized for retention after GUI focus revocation.
        if kind=="speech-retained" {
            if !exact(value,&["kind","generation","binding","captureId","revision","text"]){return Err(HostError::UnknownOutcome);}
            let capture=identifier(&value["captureId"]).ok_or(HostError::UnknownOutcome)?;
            if self.speech.capture.as_deref().is_some_and(|v|v!=capture){return Err(HostError::UnknownOutcome);}
            let committed=self.speech.committed.as_ref().ok_or(HostError::UnknownOutcome)?;
            if value["revision"]!=committed.0||value["text"]!=committed.1{return Err(HostError::UnknownOutcome);}
            self.speech.capture=Some(capture.into());
            *self.speech.notices.lock().map_err(|_|HostError::UnknownOutcome)?=Some(SpeechNotice::Retained{binding});
            return Ok(true);
        }
        let request=identifier(&value["requestId"]).ok_or(HostError::UnknownOutcome)?;
        let mut reply=json!({"kind":"speech-storage-result","requestId":request,"generation":self.generation,"status":"unknown","readId":null,"text":null,"revision":null,"sha256":null});
        match kind {
            "speech-storage-read"=>{
                if !exact(value,&["kind","requestId","generation","binding"])||self.speech.read.is_some(){return Err(HostError::UnknownOutcome);}
                if let Ok(read)=self.worker.read_recovery_transaction(&binding.project_id,binding.task_id.as_deref()) {
                    self.speech.sequence=self.speech.sequence.checked_add(1).ok_or(HostError::UnknownOutcome)?;
                    let id=format!("native-read-{}",self.speech.sequence);reply["status"]=json!("completed");reply["readId"]=json!(id);reply["text"]=json!(read.text());self.speech.read=Some((id,read));
                }
            },
            "speech-storage-commit"=>{
                if !exact(value,&["kind","requestId","generation","binding","readId","text"]){return Err(HostError::UnknownOutcome);}
                let(id,read)=self.speech.read.take().ok_or(HostError::UnknownOutcome)?;
                let text=value["text"].as_str().ok_or(HostError::UnknownOutcome)?;
                if value["readId"]!=id||text.encode_utf16().count()>262144||!text.starts_with(read.text().unwrap_or("")){return Err(HostError::UnknownOutcome);}
                match self.worker.commit_recovery_transaction(&read,Some(text)){
                    Ok(receipt)=>{let revision=receipt.revision().to_string();reply["status"]=json!("completed");reply["revision"]=json!(revision);reply["sha256"]=json!(receipt.sha256().iter().map(|b|format!("{b:02x}")).collect::<String>());self.speech.committed=Some((revision,text.into()));},
                    Err(musebench_platform::ordinary_profile::OrdinaryRecoveryError::Conflict)=>reply["status"]=json!("conflict"),
                    Err(_)=>{},
                }
            },
            _=>return Err(HostError::UnknownOutcome),
        }
        let encoded=encode_frame(&reply).or_else(|_|{reply["status"]=json!("unknown");for key in ["readId","text","revision","sha256"]{reply[key]=Value::Null;}self.speech.read=None;encode_frame(&reply)})?;
        let frame=Zeroizing::new(encoded);
        self.worker.write_frame(&frame,Instant::now()+TIMEOUT).map_err(|_|HostError::UnknownOutcome)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escaped_recovery_requires_room_for_complete_capture_before_start() {
        assert!(!capture_room(Some(&"\u{1}".repeat(200_000))));
        let base="\u{1}".repeat(21_000);assert!(capture_room(Some(&base)));
        let text=format!("{base} {}","\u{1}".repeat(131_072));
        assert!(encode_frame(&json!({"kind":"speech-retained","generation":"g".repeat(128),"binding":{"projectId":"p".repeat(200),"taskId":"t".repeat(200),"viewId":"v","focusNonce":"n","focusEpoch":1,"windowId":"123"},"captureId":"capture","revision":"1","text":text})).is_ok());
    }
}
