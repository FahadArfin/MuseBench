//! Private preparation only: actual current-process and plan retention.
//! It does not mint broker, source, UI or H3 authority.
#[cfg(windows)]
mod windows {
 use crate::{continuation_measurement_ledger::{LedgerStatus,MeasurementLedger,ReceiptBinding},measurement_source_plan::SourcePlanAdmission};
 use base64::{engine::general_purpose::{STANDARD,URL_SAFE_NO_PAD},Engine};
 use std::{ffi::c_void,os::windows::io::{AsRawHandle,FromRawHandle,OwnedHandle},time::{Duration,Instant}};
 use zeroize::Zeroizing;
 #[repr(C)] #[derive(Default)] struct SystemTime {year:u16,month:u16,weekday:u16,day:u16,hour:u16,minute:u16,second:u16,millis:u16}
 #[link(name="kernel32")] unsafe extern "system" {
  fn GetCurrentProcess()->*mut c_void; fn GetCurrentProcessId()->u32;
  fn DuplicateHandle(source:*mut c_void,handle:*mut c_void,target:*mut c_void,out:*mut *mut c_void,access:u32,inherit:i32,options:u32)->i32;
  fn GetProcessId(handle:*mut c_void)->u32; fn GetProcessTimes(handle:*mut c_void,creation:*mut u64,exit:*mut u64,kernel:*mut u64,user:*mut u64)->i32;
  fn WaitForSingleObject(handle:*mut c_void,timeout:u32)->u32; fn FileTimeToSystemTime(file:*const u64,system:*mut SystemTime)->i32;
 }
 struct CurrentApplication {handle:OwnedHandle,pid:u32,created:u64,iso:String}
 impl CurrentApplication {
  fn capture()->Result<Self,&'static str>{
   let current=unsafe{GetCurrentProcess()};let mut duplicated=std::ptr::null_mut();
   if unsafe{DuplicateHandle(current,current,current,&mut duplicated,0,0,2)}==0||duplicated.is_null(){return Err("current process handle unavailable");}
   // The duplicated real handle is uniquely owned until this value is dropped.
   let handle=unsafe{OwnedHandle::from_raw_handle(duplicated)};let pid=unsafe{GetCurrentProcessId()};
   let mut value=Self{handle,pid,created:0,iso:String::new()};let created=value.query()?;let mut system=SystemTime::default();
   if unsafe{FileTimeToSystemTime(&created,&mut system)}==0||system.year<1||system.year>9999{return Err("current process creation time unavailable");}
   value.created=created;value.iso=format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",system.year,system.month,system.day,system.hour,system.minute,system.second,system.millis);Ok(value)
  }
  fn query(&self)->Result<u64,&'static str>{
   let handle=self.handle.as_raw_handle();let (mut created,mut exit,mut kernel,mut user)=(0u64,0u64,0u64,0u64);
   if self.pid==0||unsafe{GetCurrentProcessId()}!=self.pid||unsafe{GetProcessId(handle)}!=self.pid||unsafe{WaitForSingleObject(handle,0)}!=258||unsafe{GetProcessTimes(handle,&mut created,&mut exit,&mut kernel,&mut user)}==0||created==0{return Err("current process identity changed");}Ok(created)
  }
  fn revalidate(&self)->Result<(),&'static str>{if self.query()?!=self.created{return Err("current process identity changed");}Ok(())}
 }
 pub(crate) struct PreparedSourceOwner {plan:SourcePlanAdmission,ledger:Option<MeasurementLedger>,binding:ReceiptBinding,application:CurrentApplication,started:Instant,deadline:Instant,sent:bool,failed:bool,#[cfg(test)] expire_on_encode:bool,#[cfg(test)] expire_during_final_plan:bool,#[cfg(test)] arm_final_plan:bool}
 impl PreparedSourceOwner {
  pub(crate) fn prepare(mut plan:SourcePlanAdmission,ledger:MeasurementLedger,started:Instant)->Result<Self,&'static str>{
   let deadline=started.checked_add(Duration::from_secs(60)).ok_or("startup deadline unavailable")?;
   if Instant::now()<started||Instant::now()>=deadline||ledger.snapshot().status!=LedgerStatus::Waiting{return Err("startup owner unavailable");}
   plan.revalidate()?;let binding=ledger.binding();let validated=plan.validated_plan();
   if binding.plan_sha256!=plan.canonical_sha256()||binding.session_id!=validated.binding.session_id||binding.target!=validated.binding.target||binding.owner.id.is_empty()||binding.owner.generation.is_empty()||binding.owner.phase_id.is_empty(){return Err("ledger plan binding mismatch");}
   let application=CurrentApplication::capture()?;Ok(Self{plan,ledger:Some(ledger),binding,application,started,deadline,sent:false,failed:false,#[cfg(test)] expire_on_encode:false,#[cfg(test)] expire_during_final_plan:false,#[cfg(test)] arm_final_plan:false})
  }
  pub(crate) fn deadline(&self)->Instant {self.deadline}
  pub(crate) fn started(&self)->Instant {self.started}
  pub(crate) fn application_pid(&self)->u32 {self.application.pid}
  pub(crate) fn application_created_at(&self)->&str {&self.application.iso}
  #[cfg(test)] pub(crate) fn expire_on_encode_fixture(&mut self){self.expire_on_encode=true;}
  #[cfg(test)] pub(crate) fn expire_during_final_plan_fixture(&mut self){self.expire_during_final_plan=true;}
  #[cfg(test)] pub(crate) fn restore_deadline_fixture(&mut self){self.deadline=self.started+Duration::from_secs(60);self.expire_on_encode=false;self.expire_during_final_plan=false;self.arm_final_plan=false;}
  pub(crate) fn revalidate(&mut self)->Result<(),&'static str>{
   if self.failed {return Err("startup owner fenced");}
   let result=(||{
    if Instant::now()<self.started||Instant::now()>=self.deadline||self.ledger.as_ref().is_none_or(|ledger| ledger.snapshot().status!=LedgerStatus::Waiting||ledger.binding()!=self.binding){return Err("startup owner changed");}
    self.application.revalidate()?;self.plan.revalidate()?;
    #[cfg(test)] if self.arm_final_plan {self.deadline=self.started;self.arm_final_plan=false;}
    if Instant::now()>=self.deadline {return Err("startup owner deadline exceeded");}
    Ok(())
   })();
   if result.is_err(){self.failed=true;}result
  }
  // Transfer only after the one-time H3 exchange has returned its accepted source identity.
  // Keep this owner itself alive beside the run, preserving its plan and process handles.
  pub(crate) fn guarded_binding(&mut self, profile:&std::sync::Arc<musebench_platform::profile::PilotProfile>, source_owner_id:&str, source_generation:&str, source_pid:u32, plan_sha256:&str, phase_id:&str) -> Result<(crate::continuation_measurement_contract::ValidatedMeasurementPlan,crate::continuation_measurement_transport::PhaseBinding), &'static str> {
   self.revalidate()?;
   if !self.sent || !std::sync::Arc::ptr_eq(self.plan.profile(),profile) || plan_sha256!=self.plan.raw_sha256() || phase_id!=self.binding.owner.phase_id || source_owner_id.is_empty() || source_generation.is_empty() || source_pid==0 {self.failed=true;return Err("H3 source binding mismatch");}
   let binding=crate::continuation_measurement_transport::PhaseBinding {
    contract_id:"continuation-measurement-v3-contract-2".into(), contract_sha256:"8990826feec9b51da304b315a2e71b606e6d56dd9e2bcfbdacb64f98f141ec1e".into(),
    source_policy_id:"code-source-v3-guard4-cadence250-policy-1".into(), source_policy_sha256:"f179b320c2c24052d9c7e3067499f7e7c5393dcf3874b994082372ccf377ebe3".into(),
    session_id:self.binding.session_id.clone(),target:self.binding.target.clone(),phase_id:self.binding.owner.phase_id.clone(),plan_sha256:self.binding.plan_sha256.clone(),plan_file_sha256:self.plan.raw_sha256().into(),
    source_owner_id:source_owner_id.into(),source_generation:source_generation.into(),source_pid:u64::from(source_pid),app_owner_id:self.binding.owner.id.clone(),app_generation:self.binding.owner.generation.clone(),app_pid:u64::from(self.application.pid),app_created_at:self.application.iso.clone(),
   };
   Ok((self.plan.validated_plan().clone(),binding))
  }
  pub(crate) fn take_run_ledger(&mut self)->Result<MeasurementLedger,&'static str>{
   self.revalidate()?;if !self.sent{return Err("bootstrap unavailable");}self.ledger.take().ok_or("ledger already transferred")
  }
  pub(crate) fn restore_run_ledger(&mut self, ledger:MeasurementLedger){ debug_assert!(self.ledger.is_none()); self.ledger=Some(ledger); }
  // Fresh exact DTO is consumed by the separate fixed exchange; this method
  // does not attach an H3 lane or attest the child/Job/channel.
  pub(crate) fn take_bootstrap(&mut self)->Result<Zeroizing<Vec<u8>>,&'static str>{
   if self.sent||self.failed{return Err("bootstrap unavailable");}
   let result=(||{
   self.revalidate()?;
   let mut nonce=Zeroizing::new([0u8;32]);getrandom::fill(&mut *nonce).map_err(|_|"nonce unavailable")?;
   let encoded_nonce=Zeroizing::new(URL_SAFE_NO_PAD.encode(&*nonce));let plan=Zeroizing::new(STANDARD.encode(self.plan.raw_bytes()));
   #[derive(serde::Serialize)] #[serde(rename_all="camelCase")]
   struct Application<'a>{id:&'a str,generation:&'a str,pid:u32,created_at:&'a str}
   #[derive(serde::Serialize)] #[serde(rename_all="camelCase")]
   struct Bootstrap<'a>{kind:&'static str,version:u8,nonce:&'a str,plan_base64:&'a str,plan_sha256:&'a str,phase_id:&'a str,application_owner:Application<'a>}
   let value=Bootstrap{kind:"measurement.bootstrap",version:1,nonce:&encoded_nonce,plan_base64:&plan,plan_sha256:self.plan.raw_sha256(),phase_id:&self.binding.owner.phase_id,application_owner:Application{id:&self.binding.owner.id,generation:&self.binding.owner.generation,pid:self.application.pid,created_at:&self.application.iso}};
   let output=Zeroizing::new(serde_json::to_vec(&value).map_err(|_|"bootstrap unavailable")?);if output.len()>24576{return Err("bootstrap too large");}
   drop(value);drop(plan);drop(encoded_nonce);drop(nonce);
   #[cfg(test)] if self.expire_on_encode {self.deadline=self.started;}
   #[cfg(test)] if self.expire_during_final_plan {self.arm_final_plan=true;}
   self.revalidate()?;
   Ok(output)
   })();
   match result {Ok(output)=>{self.sent=true;Ok(output)},Err(error)=>{self.failed=true;Err(error)}}
  }
 }
}
#[cfg(windows)] pub(crate) use windows::PreparedSourceOwner;
