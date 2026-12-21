//! Fixed-plan retention only. No application, child or source authority.
use crate::continuation_measurement_contract::{PhaseSource, TrustedMeasurementBinding, ValidatedMeasurementPlan};
use musebench_platform::profile::PilotProfile;
use sha2::{Digest, Sha256};
use std::{fs::File, io::{Read, Seek, SeekFrom}, sync::Arc};
use zeroize::Zeroizing;
const PLAN: &str = "continuation-measurement-plan-v3.json";
const LIMIT: u64 = 16_384;
fn hash(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }

#[cfg(windows)]
fn identity(file: &File) -> Result<(u32,u64), &'static str> {
 use std::{ffi::c_void, os::windows::io::AsRawHandle};
 #[link(name="kernel32")]
 unsafe extern "system" { fn GetFileInformationByHandle(handle:*mut c_void, info:*mut u32)->i32; }
 let mut info=[0u32;13];
 // The caller holds this exact file across the complete query.
 if unsafe { GetFileInformationByHandle(file.as_raw_handle(),info.as_mut_ptr()) } == 0 || info[0] & 0x400 != 0 || info[10] != 1 { return Err("source plan identity unavailable"); }
 let index=((info[11] as u64)<<32)|info[12] as u64;
 if index==0 { return Err("source plan identity unavailable"); }
 Ok((info[7],index))
}
#[cfg(windows)]
fn open_fixed(profile:&PilotProfile)->Result<File,&'static str>{
 use std::os::windows::fs::OpenOptionsExt;
 let name=profile.fixture_root.join(PLAN);
 let meta=std::fs::symlink_metadata(&name).map_err(|_|"source plan unavailable")?;
 if !meta.is_file() || meta.file_type().is_symlink() || meta.len()>LIMIT { return Err("invalid source plan"); }
 let mut options=std::fs::OpenOptions::new();options.read(true).share_mode(1).custom_flags(0x00200000);
 let file=options.open(name).map_err(|_|"source plan unavailable")?;
 identity(&file)?;Ok(file)
}
#[cfg(windows)]
fn read_bounded(file:&mut File)->Result<Zeroizing<Vec<u8>>,&'static str>{
 if file.metadata().map_err(|_|"source plan metadata unavailable")?.len()>LIMIT {return Err("source plan too large");}
 file.seek(SeekFrom::Start(0)).map_err(|_|"source plan read unavailable")?;
 let mut data=Zeroizing::new(Vec::new());file.take(LIMIT+1).read_to_end(&mut data).map_err(|_|"source plan read unavailable")?;
 if data.is_empty()||data.len() as u64>LIMIT {return Err("invalid source plan length");} Ok(data)
}

pub(crate) struct SourcePlanAdmission {
 #[cfg(windows)] profile: Arc<PilotProfile>,
 #[cfg(windows)] validated: ValidatedMeasurementPlan,
 #[cfg(windows)] canonical: Zeroizing<Vec<u8>>,
 #[cfg(windows)] file: File,
 #[cfg(windows)] raw: Zeroizing<Vec<u8>>,
 #[cfg(windows)] file_identity: (u32,u64),
 raw_sha: String,
 canonical_sha: String,
}
impl SourcePlanAdmission {
 pub(crate) fn capture(profile:Arc<PilotProfile>,canonical:&[u8],trusted:&TrustedMeasurementBinding)->Result<Self,&'static str>{
  Self::capture_bound(profile,canonical,trusted,None)
 }
 pub(crate) fn capture_bound(profile:Arc<PilotProfile>,canonical:&[u8],trusted:&TrustedMeasurementBinding,prepared_work_plan:Option<&str>)->Result<Self,&'static str>{
  #[cfg(not(windows))] {let _=(profile,canonical,trusted,prepared_work_plan);Err("source plan requires Windows held-file identity")}
  #[cfg(windows)] {
   profile.revalidate_owned_paths().map_err(|_|"profile lease unavailable")?;
   let plan=ValidatedMeasurementPlan::parse(canonical,trusted).map_err(|_|"invalid canonical plan")?;
   let prepared_work = plan.profile_id()=="work-finance-active120" && plan.duration_ms()==120000
       && plan.phase_source()==PhaseSource::PreparedLocal && prepared_work_plan==Some(plan.plan_sha256());
   if !prepared_work && !matches!(plan.phase_source(),PhaseSource::GuardedCode{..}) && !(plan.profile_id()=="code-idle120" && plan.duration_ms()==120000 && plan.phase_source()==PhaseSource::PreparedLocal && plan.actions().is_empty() && plan.bucket_count()==0) {return Err("guarded active or full prepared idle Code plan required");}
   let mut file=open_fixed(&profile)?;let file_identity=identity(&file)?;let raw=read_bounded(&mut file)?;
   let raw_sha=hash(&raw);let mut raw_binding=trusted.clone();raw_binding.plan_sha256=raw_sha.clone();
   ValidatedMeasurementPlan::parse(&raw,&raw_binding).map_err(|_|"invalid raw source plan")?;
   let canonical_value:serde_json::Value=serde_json::from_slice(canonical).map_err(|_|"invalid canonical plan")?;
   let raw_value:serde_json::Value=serde_json::from_slice(&raw).map_err(|_|"invalid raw source plan")?;
   if raw_value!=canonical_value {return Err("source plan mismatch");}
   profile.revalidate_owned_paths().map_err(|_|"profile lease unavailable")?;
   let current=open_fixed(&profile)?;if identity(&current)?!=file_identity {return Err("source plan identity changed");}
   Ok(Self{profile,validated:plan,canonical:Zeroizing::new(canonical.to_vec()),file,raw,file_identity,raw_sha,canonical_sha:hash(canonical)})
  }
 }
 #[cfg(windows)] pub(crate) fn profile(&self)->&Arc<PilotProfile> {&self.profile}
 #[cfg(windows)] pub(crate) fn validated_plan(&self)->&ValidatedMeasurementPlan {&self.validated}
 #[cfg(windows)] pub(crate) fn canonical_bytes(&self)->&[u8] {&self.canonical}
 #[cfg(windows)] pub(crate) fn raw_bytes(&self)->&[u8] {&self.raw}
 pub(crate) fn raw_sha256(&self)->&str {&self.raw_sha}
 pub(crate) fn canonical_sha256(&self)->&str {&self.canonical_sha}
 pub(crate) fn revalidate(&mut self)->Result<(),&'static str>{
  #[cfg(not(windows))] {Err("source plan requires Windows held-file identity")}
  #[cfg(windows)] {
   self.profile.revalidate_owned_paths().map_err(|_|"profile lease unavailable")?;
   if identity(&self.file)?!=self.file_identity {return Err("source plan identity changed");}
   let current=open_fixed(&self.profile)?;if identity(&current)?!=self.file_identity {return Err("source plan identity changed");}
   let observed=read_bounded(&mut self.file)?;if *observed!=*self.raw||hash(&observed)!=self.raw_sha {return Err("source plan bytes changed");}
   self.profile.revalidate_owned_paths().map_err(|_|"profile lease unavailable")?;Ok(())
  }
 }
}
