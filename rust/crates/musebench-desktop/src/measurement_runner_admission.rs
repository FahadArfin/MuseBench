//! Fixed-runner admission. Pinned bytes provide cooperative local consistency,
//! not an adversarial filesystem attestation or a physical-input claim.
use crate::continuation_measurement_contract::{digest, valid_hash, TrustedMeasurementBinding, ValidatedMeasurementPlan};
use musebench_platform::{artifact::ValidatedPackage, profile::{PilotProfile, PinnedMeasurementInput}};
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path, sync::Arc};

#[derive(Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
struct Binding { session_id:String, target:String, source_sha256:String, artifact_sha256:String, corpus_sha256:String, preparation_sha256:String, plan_sha256:String }
#[derive(Deserialize)]
#[serde(rename_all="camelCase", deny_unknown_fields)]
struct Receipt { schema_version:u32, scope:String, profile_relative:String, binding:Binding, raw_plan_sha256:String, candidate_file_sha256:String, artifact_file_sha256:String, executable_sha256:String, package_manifest_sha256:String, package_source_fingerprint:String, package_artifact_fingerprint:String }

/// Move-only admission must remain owned alongside the original profile and
/// already validated package throughout the owned run and its cleanup.
pub(crate) struct FixedRunnerAdmission {
    pub(crate) plan: ValidatedMeasurementPlan,
    pub(crate) binding: TrustedMeasurementBinding,
    pub(crate) profile: Arc<PilotProfile>,
    pub(crate) work_finance: Option<std::rc::Rc<crate::measurement_work_finance_preparation::WorkFinancePreparation>>,
    package: Option<ValidatedPackage>,
    canonical_plan: Vec<u8>,
    _inputs: Vec<PinnedMeasurementInput>,
}
impl FixedRunnerAdmission {
    /// Move the validated package once into the original broker owner. The
    /// caller must retain this admission and the resulting broker together.
    pub(crate) fn take_package(&mut self) -> Result<ValidatedPackage, String> {
        self.package.take().ok_or_else(|| "validated package already transferred".into())
    }
    /// Transfers the captured source plan while retaining every fixed input guard.
    pub(crate) fn capture_source(self) -> Result<(crate::measurement_source_plan::SourcePlanAdmission, Self), String> {
        let prepared_plan=self.work_finance.as_ref().filter(|p| p.owns_profile(&self.profile)).map(|p| p.plan_sha256());
        let source = crate::measurement_source_plan::SourcePlanAdmission::capture_bound(self.profile.clone(), &self.canonical_plan, &self.binding, prepared_plan).map_err(str::to_owned)?;
        Ok((source, self))
    }
}
fn pin(profile:&PilotProfile, name:&str, limit:u64) -> Result<PinnedMeasurementInput,String> {
    profile.pin_measurement_fixture_input(Path::new(name),limit).map_err(|e|e.to_string())
}
fn compact_line(bytes:&[u8]) -> Result<&[u8],String> {
    let body=bytes.strip_suffix(b"\n").ok_or("fixed JSON requires one LF")?;
    if body.is_empty() || body.ends_with(b"\n") || body.ends_with(b"\r") { return Err("fixed JSON line ending invalid".into()); }
    std::str::from_utf8(body).map_err(|_|"fixed JSON must be UTF-8")?;
    Ok(body)
}
fn check_hash(value:&str) -> Result<(),String> { if valid_hash(value) { Ok(()) } else { Err("invalid admission hash".into()) } }

pub(crate) fn admit_fixed_runner(profile:Arc<PilotProfile>, package:ValidatedPackage, pinned_receipt_sha256:&str) -> Result<FixedRunnerAdmission,String> {
    check_hash(pinned_receipt_sha256)?;
    let mut held=Vec::new();
    let receipt=pin(&profile,"continuation-measurement-admission-v1.json",16*1024)?;
    if digest(&receipt.bytes)!=pinned_receipt_sha256 { return Err("admission receipt digest mismatch".into()); }
    let receipt_value:Receipt=serde_json::from_slice(compact_line(&receipt.bytes)?).map_err(|_|"invalid admission receipt")?;
    let r=&receipt_value;
    if r.schema_version!=1 || r.scope!="native-measurement-admission" || r.binding.target!="native" { return Err("unsupported admission receipt".into()); }
    for h in [&r.binding.source_sha256,&r.binding.artifact_sha256,&r.binding.corpus_sha256,&r.binding.preparation_sha256,&r.binding.plan_sha256,&r.raw_plan_sha256,&r.candidate_file_sha256,&r.artifact_file_sha256,&r.executable_sha256,&r.package_manifest_sha256,&r.package_source_fingerprint,&r.package_artifact_fingerprint] { check_hash(h)?; }
    let profile_name=profile.data_dir.file_name().and_then(|s|s.to_str()).ok_or("invalid owned profile")?;
    if r.profile_relative != format!("profiles/{profile_name}") { return Err("receipt does not identify owned profile".into()); }
    if r.package_manifest_sha256!=package.measurement_manifest_sha256() || r.package_source_fingerprint!=package.measurement_source_fingerprint() || r.package_artifact_fingerprint!=package.measurement_artifact_fingerprint() || r.executable_sha256!=package.measurement_executable_sha256() { return Err("receipt does not match held validated package".into()); }
    held.push(receipt);
    let candidate=pin(&profile,"continuation-measurement-candidate.json",16*1024*1024)?;
    let artifact=pin(&profile,"continuation-measurement-native-artifact.json",16*1024*1024)?;
    let plan=pin(&profile,"continuation-measurement-plan-v3.json",16*1024)?;
    if digest(&candidate.bytes)!=r.candidate_file_sha256 || digest(compact_line(&candidate.bytes)?)!=r.binding.source_sha256 || digest(&artifact.bytes)!=r.artifact_file_sha256 || digest(compact_line(&artifact.bytes)?)!=r.binding.artifact_sha256 || digest(&plan.bytes)!=r.raw_plan_sha256 || digest(compact_line(&plan.bytes)?)!=r.binding.plan_sha256 { return Err("fixed input raw or compact hash mismatch".into()); }
    let cv:serde_json::Value=serde_json::from_slice(compact_line(&candidate.bytes)?).map_err(|_|"candidate JSON invalid")?;
    let av:serde_json::Value=serde_json::from_slice(compact_line(&artifact.bytes)?).map_err(|_|"native artifact JSON invalid")?;
    if cv["targets"]["native"]!=av { return Err("candidate native artifact mismatch".into()); }
    let exe=av["executable"].as_str().ok_or("candidate executable absent")?;
    let files=av["files"].as_array().ok_or("candidate inventory absent")?;
    if files.is_empty() || files.len()>20_000 || !files.iter().any(|f| f["path"].as_str()==Some(exe) && f["sha256"].as_str()==Some(r.executable_sha256.as_str())) { return Err("candidate executable inventory mismatch".into()); }
    let inventory: Vec<(String,String)> = files.iter().map(|f| Some((f["path"].as_str()?.to_owned(), f["sha256"].as_str()?.to_owned()))).collect::<Option<_>>().ok_or("invalid candidate inventory")?;
    if !package.measurement_matches_inventory(&inventory) { return Err("candidate inventory differs from held package".into()); }
    let binding=TrustedMeasurementBinding { session_id:r.binding.session_id.clone(), target:r.binding.target.clone(), source_sha256:r.binding.source_sha256.clone(), artifact_sha256:r.binding.artifact_sha256.clone(), corpus_sha256:r.binding.corpus_sha256.clone(), preparation_sha256:r.binding.preparation_sha256.clone(), plan_sha256:r.binding.plan_sha256.clone() };
    let canonical_plan = compact_line(&plan.bytes)?.to_vec();
    let validated=ValidatedMeasurementPlan::parse(&canonical_plan,&binding).map_err(|e|e.to_string())?;
    held.extend([candidate,artifact,plan]);
    let corpus=pin(&profile,"work-golden/manifest.json",16*1024*1024)?;
    if digest(&corpus.bytes)!=binding.corpus_sha256 { return Err("corpus manifest mismatch".into()); }
    let c:serde_json::Value=serde_json::from_slice(&corpus.bytes).map_err(|_|"corpus manifest invalid")?;
    if c["schemaVersion"]!=1 || c["purpose"]!="synthetic-source-corpus-not-product-evidence" { return Err("unsupported corpus manifest".into()); }
    let mut members=BTreeMap::<String,String>::new();
    for group in ["assets","cases"] { for entry in c[group].as_array().ok_or("corpus inventory missing")? {
        let path=entry["path"].as_str().ok_or("corpus member path missing")?; let hash=entry["sha256"].as_str().ok_or("corpus member hash missing")?; check_hash(hash)?;
        if let Some(prior)=members.insert(path.to_owned(),hash.to_owned()) { if prior!=hash { return Err("inconsistent corpus member".into()); } }
    }}
    if members.is_empty() || members.len()>20_000 { return Err("corpus inventory bound".into()); }
    held.push(corpus); let mut total=0usize;
    for (path,hash) in members { let item=pin(&profile,&format!("work-golden/{path}"),64*1024*1024)?; total=total.checked_add(item.bytes.len()).ok_or("corpus size overflow")?; if total>256*1024*1024 || digest(&item.bytes)!=hash { return Err("corpus member changed or exceeds bound".into()); } held.push(item); }
    let work_finance = if validated.profile_id() == "work-finance-active120" {
        Some(std::rc::Rc::new(crate::measurement_work_finance_preparation::WorkFinancePreparation::admit(profile.clone(), &validated)?))
    } else { None };
    if work_finance.is_none() {
    let prep=profile.pin_measurement_preparation().map_err(|e|e.to_string())?;
    if digest(&prep.bytes)!=binding.preparation_sha256 { return Err("preparation receipt mismatch".into()); }
    let v:serde_json::Value=serde_json::from_slice(&prep.bytes).map_err(|_|"preparation receipt invalid")?;
    let expected_profile=v["profile"].as_str().ok_or("preparation profile absent")?;
    if std::fs::canonicalize(expected_profile).map_err(|_|"preparation profile invalid")?!=profile.data_dir || v["schemaVersion"]!=1 || v["scope"]!="source-backed-prelaunch-not-runtime-evidence" || v["closed"]!=true { return Err("preparation ownership mismatch".into()); }
    let owners=v["ownerReceipts"].as_array().ok_or("preparation owners absent")?;
    if owners.len()<2 || owners.len()>8 || owners.iter().any(|o|o["status"]!="closed") || !owners.iter().any(|o|o["name"]=="work") || !owners.iter().any(|o|o["name"]=="controller") { return Err("preparation owners not closed".into()); }
    let files=v["files"].as_array().ok_or("preparation inventory absent")?; if files.is_empty() || files.len()>4096 { return Err("preparation inventory bound".into()); }
    let mut paths = Vec::with_capacity(files.len());
    let mut members = Vec::with_capacity(files.len());
    for file in files {
        let path = file["relative"].as_str().ok_or("preparation path absent")?;
        let hash = file["sha256"].as_str().ok_or("preparation hash absent")?;
        check_hash(hash)?;
        paths.push(path.to_owned());
        members.push((path, hash));
    }
    profile.verify_continuation_files(&members).map_err(|e| e.to_string())?;
    profile.verify_continuation_inventory(&paths).map_err(|e|e.to_string())?; held.push(prep);
    }
    Ok(FixedRunnerAdmission { plan:validated,binding,profile,work_finance,package:Some(package),canonical_plan,_inputs:held })
}
