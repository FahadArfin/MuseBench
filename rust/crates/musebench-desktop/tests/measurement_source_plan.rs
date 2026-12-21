//! Actual profile and plan file fixture; no process or runtime authority.
#[path="../src/continuation_measurement_contract.rs"] mod continuation_measurement_contract;
#[path="../src/measurement_source_plan.rs"] mod measurement_source_plan;
use continuation_measurement_contract::TrustedMeasurementBinding;
use measurement_source_plan::SourcePlanAdmission;
use musebench_platform::profile::PilotProfile;
use serde_json::Value;
use sha2::{Digest,Sha256};
use std::{fs,path::PathBuf,sync::Arc};
fn hash(x:&[u8])->String{format!("{:x}",Sha256::digest(x))}
fn fixture()->(PathBuf,Arc<PilotProfile>,Vec<u8>,TrustedMeasurementBinding){
 let root=std::env::temp_dir().join(format!("musebench-source-plan-{}-{:?}",std::process::id(),std::thread::current().id()).replace(['(',')'],""));
 fs::create_dir(&root).unwrap(); let root=fs::canonicalize(root).unwrap();let data=root.join("profiles/run");fs::create_dir_all(&data).unwrap();
 fs::write(root.join(".musebench-rust-pilot-fixture.json"),br#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
 eprintln!("Retained source-plan fixture: {}",root.display());
 let all:Value=serde_json::from_str(include_str!("fixtures/continuation_measurement_contract2.json")).unwrap();
 let canonical=all["runs"].as_array().unwrap().iter().find(|v|v["id"]=="full120s-code-active120").unwrap()["canonicalPlan"].as_str().unwrap().as_bytes().to_vec();
 let trusted=TrustedMeasurementBinding{session_id:"20261109-0000-4000-8000-000000000001".into(),target:"native".into(),source_sha256:"a".repeat(64),artifact_sha256:"b".repeat(64),corpus_sha256:"c".repeat(64),preparation_sha256:"d".repeat(64),plan_sha256:hash(&canonical)};
 let profile=Arc::new(PilotProfile::open(&root,&data).unwrap());(root,profile,canonical,trusted)
}
#[test]
#[cfg(windows)]
fn retains_actual_fixed_plan_and_distinguishes_raw_from_canonical(){
 let (root,profile,canonical,trusted)=fixture();let mut raw=canonical.clone();raw.push(b'\n');fs::write(root.join("continuation-measurement-plan-v3.json"),&raw).unwrap();
 let mut admission=SourcePlanAdmission::capture(profile.clone(),&canonical,&trusted).expect("actual fixed source plan retained");
 assert_eq!(admission.raw_sha256(),hash(&raw));assert_eq!(admission.canonical_sha256(),hash(&canonical));assert_ne!(admission.raw_sha256(),admission.canonical_sha256());assert!(admission.revalidate().is_ok());
 #[cfg(windows)] assert!(fs::OpenOptions::new().write(true).open(root.join("continuation-measurement-plan-v3.json")).is_err(),"retained original plan denies write");
 drop(profile);assert!(PilotProfile::open(&root,&root.join("profiles/run")).is_err(),"admission retains exact profile lease");
}
#[test]
fn rejects_wrong_trusted_digest_different_raw_plan_and_duplicate_keys(){
 let (root,profile,canonical,trusted)=fixture();let file=root.join("continuation-measurement-plan-v3.json");
 fs::write(&file,&canonical).unwrap();let mut wrong=trusted.clone();wrong.plan_sha256="0".repeat(64);assert!(SourcePlanAdmission::capture(profile.clone(),&canonical,&wrong).is_err());
 let changed=String::from_utf8(canonical.clone()).unwrap().replace("code-active120-2","code-active120-1");assert_ne!(changed.as_bytes(),canonical);fs::write(&file,changed).unwrap();assert!(SourcePlanAdmission::capture(profile.clone(),&canonical,&trusted).is_err());
 let duplicate=String::from_utf8(canonical.clone()).unwrap().replacen("{","{\"schemaVersion\":3,",1);fs::write(&file,duplicate).unwrap();assert!(SourcePlanAdmission::capture(profile,&canonical,&trusted).is_err());
}

#[test]
#[cfg(not(windows))]
fn unavailable_without_windows_held_file_identity(){
 let (root,profile,canonical,trusted)=fixture();
 fs::write(root.join("continuation-measurement-plan-v3.json"),&canonical).unwrap();
 assert!(SourcePlanAdmission::capture(profile,&canonical,&trusted).is_err());
}
