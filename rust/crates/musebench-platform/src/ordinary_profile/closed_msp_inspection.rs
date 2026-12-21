use super::content::RetainedContent;
use super::retained_grant::{self,envelope,error,new_id,rejected,reply,Exchange};
use super::*;
use crate::process::{InteractiveMspSession,ProcessError,ReviewedInteractiveChild};
use musebench_core::msp_handshake::ChildInspectionView;
use musebench_core::ordinary_code_protocol::{MutationReceipt,OrdinaryCodeChildInspection,OrdinaryCodeResponse};
use std::collections::VecDeque;

const GRANT:&str="code.ordinary.retained.child-inspect.v1";
const METHOD:&str="code.child.inspect";
const CONTENT:&str="messageText.read";
const METHODS:[&str;3]=["hello",METHOD,CONTENT];

#[derive(Default)]
pub(super) struct InspectionState {
    seen:BTreeSet<String>,
    revision:u64,
    entries:VecDeque<Inspection>,
}
struct Inspection {
    item:String,
    revision:u64,
    child:String,
    source_epoch:u64,
    value:Value,
    pages:Vec<RetainedContent>,
}
/// The saved owner serializes child reads. A grant authorizes one selected child revision.
pub struct RetainedChildInspection<'a>{
    saved:&'a mut OrdinaryMspSession,
    peer:&'a InteractiveMspSession,
    target:ReviewedInteractiveChild,
    negotiated:bool,
    used:bool,
    view:Option<ChildInspectionView>,
    #[cfg(test)] original_read: Option<Value>,
}
impl OrdinaryMspSession{
    pub fn retained_child_inspection<'a>(&'a mut self,peer:&'a InteractiveMspSession,item:&str,rev:u64,until:Instant)->Exchange<RetainedChildInspection<'a>>{
        retained_grant::current(self,peer,until)?;
        let target=peer.reviewed_child(item,rev,until)?;
        if target.project()!=self.project_id()||target.task()!=self.task_id()||target.target().parent_session!=self.session_id()||target.target().role!="subagent"||target.target().child_session.is_none(){return Err(ProcessError::Rejected);}
        Ok(RetainedChildInspection{saved:self,peer,target,negotiated:false,used:false,view:None,#[cfg(test)]original_read:None})
    }
}

// Muse timestamps with an explicit time zone have deterministic ECMAScript Date.parse semantics.
// SQLite formats UTC for the same checked source read. Never interpret local or ambiguous strings.
fn recorded_time(db:&Connection,input:&str)->Option<String>{
    let b=input.as_bytes();
    if !input.is_ascii()||b.len()<20||![(4,b'-'),(7,b'-'),(10,b'T'),(13,b':'),(16,b':')].iter().all(|(i,x)|b[*i]==*x)
        ||!b[..19].iter().enumerate().all(|(i,x)|matches!(i,4|7|10|13|16)||x.is_ascii_digit()){return None;}
    let tail=&input[19..];
    let (fraction,zone)=if let Some(frac)=tail.strip_prefix('.') {
        let digits=frac.bytes().take_while(u8::is_ascii_digit).count();
        if digits==0{return None;}
        (&frac[..digits],&frac[digits..])
    }else{("",tail)};
    if zone!="Z" && !(zone.len()==6&&matches!(zone.as_bytes()[0],b'+'|b'-')&&zone.as_bytes()[3]==b':'&&zone[1..3].bytes().all(|b|b.is_ascii_digit())&&zone[4..6].bytes().all(|b|b.is_ascii_digit())){return None;}
    let part=|s:&str|s.parse::<u32>().ok();
    if !(1..=12).contains(&part(&input[5..7])?)||!(1..=31).contains(&part(&input[8..10])?)||part(&input[11..13])?>23||part(&input[14..16])?>59||part(&input[17..19])?>59{return None;}
    let ms=format!("{:0<3}",&fraction[..fraction.len().min(3)]);
    let normalized=format!("{}.{ms}{zone}",&input[..19]);
    db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?, '+0 seconds')",[normalized],|r|r.get::<_,Option<String>>(0)).ok().flatten()
}
fn bounded_data(value:&Value)->Exchange<(Value,Vec<RetainedContent>)>{
    let mut data=value.clone();
    let rows=data["history"]["items"].as_array_mut().ok_or(ProcessError::Rejected)?;
    let mut pages=Vec::new();
    if rows.len()>100||serde_json::to_vec(rows).map_err(rejected)?.len()>500*1024 {
        let (page,reference)=RetainedContent::new(serde_json::to_string(rows).map_err(rejected)?,"json",Some(rows.len()))?;
        pages.push(page);
        data["history"]["items"]=reference;
    }else{
        for row in rows{
            let text=row["text"].as_str().ok_or(ProcessError::Rejected)?;
            if text.len()>16384 {
                let (page,reference)=RetainedContent::new(text.to_owned(),"utf8",None)?;
                pages.push(page);
                row["text"]=reference;
            }
        }
    }
    Ok((data,pages))
}
impl RetainedChildInspection<'_>{
    pub fn generation(&self)->&str{&self.saved.opening_command}
    pub fn selection(&self)->String{format!("{}:0",self.generation())}
    fn params(&self)->Value{
        let t=self.target.target();
        json!({"target":{"projectId":self.saved.project_id(),"taskId":self.saved.task_id()},"expected":{"selection":self.selection()},"taskId":self.saved.task_id(),"sessionId":t.parent_session,"itemId":t.item_id,"revision":t.revision})
    }
    fn current(&self,until:Instant)->Exchange<()>{
        retained_grant::current(self.saved,self.peer,until)?;
        let t=self.target.target();
        if self.peer.reviewed_child(&t.item_id,t.revision,until)?.target()!=t{return Err(ProcessError::Rejected);}
        Ok(())
    }
    fn result(&self,wire:&Value,rev:u64,outcome:&str,value:Option<&Value>,reason:Option<(&str,&str)>)->Exchange<Value>{
        let mut v=json!({"operationId":wire["requestId"],"method":METHOD,"target":wire["params"]["target"],"stateRevision":rev.to_string(),"outcome":outcome});
        if let Some(data)=value{v["value"]=data.clone();}
        if let Some((code,msg))=reason{v["error"]=json!({"code":code,"message":msg});}
        if serde_json::to_vec(&v).map_err(rejected)?.len()>512*1024{return Err(ProcessError::Rejected);}
        serde_json::from_value::<MutationReceipt<OrdinaryCodeChildInspection>>(v.clone()).map_err(rejected)?;
        Ok(reply(wire,v))
    }
    pub fn request(&mut self,wire:&Value,until:Instant)->Exchange<Value>{
        let m=retained_grant::begin(&self.saved.opening_command,&mut self.saved.inspection_state.seen,wire)?;
        if m=="hello"{
            self.current(until)?;
            self.negotiated=wire["params"]==json!({"capabilities":[GRANT]});
            return if self.negotiated{Ok(reply(wire,retained_grant::hello(self.generation(),GRANT,&METHODS,false)))}else{Ok(error(wire,"unavailable","This child inspection grant was not negotiated."))};
        }
        if !self.negotiated||!METHODS.contains(&m){return Ok(error(wire,"unavailable","This request is outside the selected child inspection grant."));}
        let t=self.target.target();
        if m==CONTENT{
            let entry=self.saved.inspection_state.entries.iter().find(|e|e.item==t.item_id&&e.revision==t.revision&&Some(&e.child)==t.child_session.as_ref()&&e.source_epoch==self.saved.source.epoch);
            if self.current(until).is_ok(){
                if let Some(chunk)=entry.and_then(|e|e.pages.iter().find_map(|p|p.chunk(&wire["params"]))) {
                    let out=reply(wire,chunk);
                    OrdinaryCodeResponse::from_value(out.clone()).map_err(rejected)?;
                    return Ok(out);
                }
            }
            return Ok(error(wire,"stale","This child activity page expired."));
        }
        let rev=self.saved.inspection_state.revision;
        if self.used||wire["params"]!=self.params()||self.current(until).is_err(){
            return self.result(wire,rev,"rejected",None,Some(("stale","The selected child revision changed.")));
        }
        self.used=true;
        self.saved.inspection_state.entries.retain(|e|e.item!=t.item_id);
        let read=match self.peer.inspect(&t.item_id,t.revision,until){
            Ok(r) if r.target==*t=>r,
            _=>return self.result(wire,rev,"rejected",None,Some(("unavailable","Muse did not return the selected child activity."))),
        };
        if self.current(until).is_err(){return self.result(wire,rev,"rejected",None,Some(("stale","The selected child changed during its read.")));}
        #[cfg(test)] { self.original_read=Some(read.original_read.clone()); }
        let (data,now)=self.saved.source.read_owned(until,|db| {
            let data=read.public_data(|s|recorded_time(db,s));
            let now:String=db.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')",[],|row|row.get(0))?;
            Ok((data,now))
        }).map_err(rejected)?;
        let epoch=self.saved.source.epoch;
        if self.current(until).is_err(){return self.result(wire,rev,"rejected",None,Some(("stale","The selected session changed during its read.")));}
        let Some((view,data))=data else{
            self.view=Some(read.display());
            return self.result(wire,rev,"rejected",None,Some(("unavailable","This child history includes a timestamp or text that cannot be represented by the public reader.")));
        };
        let (projected,pages)=bounded_data(&data)?;
        let value=json!({"sessionId":t.parent_session,"itemId":t.item_id,"revision":t.revision,"childSessionId":t.child_session,"status":"ready","readAt":now,"data":projected});
        let next=rev.checked_add(1).ok_or(ProcessError::Rejected)?;
        let response=self.result(wire,next,"applied",Some(&value),None)?;
        let state=&mut self.saved.inspection_state;
        if state.entries.len()>=8{state.entries.pop_front();}
        state.entries.push_back(Inspection{item:t.item_id.clone(),revision:t.revision,child:t.child_session.clone().ok_or(ProcessError::Rejected)?,source_epoch:epoch,value,pages});
        state.revision=next;
        self.view=Some(view);
        Ok(response)
    }
    pub fn inspect(mut self,until:Instant)->Exchange<ChildInspectionView>{
        self.request(&envelope(self.generation(),&new_id()?,"hello",json!({"capabilities":[GRANT]})),until)?;
        self.request(&envelope(self.generation(),&new_id()?,METHOD,self.params()),until)?;
        self.current(until)?;
        self.view.take().ok_or(ProcessError::Rejected)
    }
}

#[cfg(test)]
pub(super) fn fixture(saved:&mut OrdinaryMspSession,peer:&InteractiveMspSession){
    use std::{io::{BufRead,BufReader,Write},process::{Command,Stdio}};
    let until=||Instant::now()+std::time::Duration::from_secs(10);
    let mut service=saved.retained_child_inspection(peer,"parent-item",7,until()).unwrap();
    let mut child=Command::new("node").arg(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../test/fixtures/native-retained-child-inspection-client.mjs"))
        .args([service.generation(),service.target.target().child_session.as_deref().unwrap(),&service.params().to_string()])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin=child.stdin.take().unwrap();
    let mut frames=0;
    for line in BufReader::new(child.stdout.take().unwrap()).lines(){
        let line=line.unwrap();
        assert!(frames<32&&line.len()<8192);
        let wire:Value=serde_json::from_str(&line).unwrap();
        let response=if wire==json!({"fixture":"observed-child-read"}){
            let cached=service.saved.inspection_state.entries.back().unwrap();
            assert_eq!(cached.value["status"],"ready");
            service.original_read.clone().unwrap()
        }else{service.request(&wire,until()).unwrap()};
        serde_json::to_writer(&mut stdin,&response).unwrap();
        writeln!(stdin).unwrap();
        stdin.flush().unwrap();
        frames+=1;
    }
    assert!(child.wait().unwrap().success());
    assert!(frames>=6);
}
