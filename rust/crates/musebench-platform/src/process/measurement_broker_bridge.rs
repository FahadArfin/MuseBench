//! Private same-owner gate and transport. No source admission by itself.
use super::{measurement_bootstrap::{self,Ready},measurement_owner_adapter::{self,RetainedMeasurementOwner},HostTransport,OwnedHost,ProcessError};
use std::{sync::Arc,time::{Duration,Instant}};
use zeroize::Zeroize;

fn check_original_owner(host:&mut OwnedHost,deadline:Instant)->Result<u32,ProcessError>{
 if host.cleanup.is_some()||host.replacement_fenced{return Err(ProcessError::CleanupUnknown);}
 let profile=&host.profile;
 let transport=match &mut host.transport {HostTransport::Broker(value)=>value,_=>return Err(ProcessError::CleanupUnknown)};
 let fixed=transport.started.checked_add(Duration::from_secs(60)).ok_or(ProcessError::CleanupUnknown)?;
 if deadline!=fixed||transport.pending.started()!=transport.started||Instant::now()>=deadline||transport.state.failed||transport.state.eof||transport.state.terminal.is_some(){return Err(ProcessError::CleanupUnknown);}
 let retained_profile=transport.pending.profile_arc();if !Arc::ptr_eq(profile,&retained_profile){return Err(ProcessError::CleanupUnknown);}
 let (pid,created)=transport.pending.check_root(&transport.root)?;
 if Some(pid)!=transport.state.root_pid||created!=transport.root_created||Instant::now()>=deadline{return Err(ProcessError::CleanupUnknown);}Ok(pid)
}
pub(super) fn verify_held_owner(host:&mut OwnedHost,ready:&Ready,deadline:Instant)->Result<(),ProcessError>{
 if ready.source_generation!=host.generation{return Err(ProcessError::CleanupUnknown);}
 if check_original_owner(host,deadline)?!=ready.child_pid||Instant::now()>=deadline{return Err(ProcessError::CleanupUnknown);}Ok(())
}
fn fence(host:&mut OwnedHost){host.replacement_fenced=true;if let HostTransport::Broker(t)=&mut host.transport {t.state.failed=true;}}
fn transport(host:&mut OwnedHost,deadline:Instant)->Result<&mut super::broker_transport::BrokerTransport,ProcessError>{
 if host.cleanup.is_some()||host.replacement_fenced{return Err(ProcessError::CleanupUnknown);}
 let t=match &mut host.transport {HostTransport::Broker(v)=>v,_=>return Err(ProcessError::CleanupUnknown)};
 if t.started.checked_add(Duration::from_secs(60))!=Some(deadline)||t.pending.started()!=t.started||Instant::now()>=deadline||t.state.failed{return Err(ProcessError::CleanupUnknown);}Ok(t)
}
pub(super) fn commit_worker_if_idle(host:&mut OwnedHost,bytes:&[u8],deadline:Instant)->Result<(),ProcessError>{
 let result=transport(host,deadline).and_then(|t|t.commit_worker_if_idle(bytes,deadline));
 if result.is_err(){fence(host);}result
}
struct SameOwner<'a>{host:&'a mut OwnedHost}
impl RetainedMeasurementOwner for SameOwner<'_>{
 fn write(&mut self,bytes:&[u8],deadline:Instant)->Result<(),ProcessError>{transport(self.host,deadline)?.write(bytes,deadline)}
 fn read(&mut self,deadline:Instant)->Result<Option<Vec<u8>>,ProcessError>{let result=transport(self.host,deadline)?.read_until(deadline)?;if Instant::now()>=deadline{if let Some(mut bytes)=result {bytes.zeroize();}return Err(ProcessError::CleanupUnknown);}Ok(result)}
 fn commit_if_idle(&mut self,bytes:&[u8],deadline:Instant)->Result<(),ProcessError>{commit_worker_if_idle(self.host,bytes,deadline)}
 fn verify_before_commit(&mut self,ready:&Ready,deadline:Instant)->Result<(),ProcessError>{verify_held_owner(self.host,ready,deadline)}
 fn fence(&mut self,_deadline:Instant)->Result<(),ProcessError>{fence(self.host);Ok(())}
}
// Private protocol operation on the exact retained owner. This does not create
// the independent plan/application/package/image admission required by caller.
pub(super) fn exchange(host:&mut OwnedHost,raw:&mut [u8],deadline:Instant)->Result<measurement_bootstrap::Ready,ProcessError>{
 let pid=match check_original_owner(host,deadline){Ok(pid)=>pid,Err(error)=>{raw.zeroize();fence(host);return Err(error)}};
 let generation=host.generation.clone();let mut owner=SameOwner{host};
 measurement_owner_adapter::exchange(&mut owner,raw,&generation,pid,deadline)
}
