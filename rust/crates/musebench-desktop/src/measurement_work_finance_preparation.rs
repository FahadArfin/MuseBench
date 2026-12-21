//! Cooperative consistency of the existing v3 source-preparation chain.
//! The runner must pin the FINAL finance confirmation after its original Job
//! verifier returns. These files do not independently prove process closure,
//! DPAPI protection, runtime readiness, input, or a completed measurement.
use crate::continuation_measurement_contract::{digest, valid_hash, ValidatedMeasurementPlan};
use crate::continuation_measurement_work::WorkPreparationEvidence;
use musebench_platform::profile::{PilotProfile, PinnedMeasurementInput};
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::Arc};

const RECIPE: &str = "59bf35ab0974e1fdeba37670c11813a95b918eac303c303dcf736509f0d57abc";
const WORK: &str = "f4194e415f3db531f1c303caa024c764ab1ac9bb68ec05e2a4beaf55ca432e57";
const FINANCE: &str = "267a4923ab6ba7fdf3f562666ede58a29048e50753e6287ad973e2959dc06928";
const SUMMARY: &str = "d49e9185091c2c14f9b6a2e5211e51d5e91e685458865f87e35ae67ec0ffff2a";
const BATCHES: &str = "1a5c763d5dd3ecda7f363bba60b7fcab83707ffe6e48b3749f93a35262498790";
const PHASES: [&str; 3] = ["writer", "reader", "finance"];
const OUTPUTS: [&str; 3] = [
    "continuation-v3-work-writer.json",
    "continuation-v3-work-observation.json",
    "continuation-v3-finance-observation.json",
];
fn need(ok: bool, message: &'static str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(message.into())
    }
}
fn hash(value: &Value) -> String {
    // musebench-core enables preserve_order for the workspace. The JS source
    // recipe sorts every object recursively, so insertion order is not authority.
    fn sort(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                for child in fields.values_mut() {
                    sort(child);
                }
                fields.sort_keys();
            }
            Value::Array(values) => {
                for child in values {
                    sort(child);
                }
            }
            _ => {}
        }
    }
    let mut canonical = value.clone();
    sort(&mut canonical);
    digest(&serde_json::to_vec(&canonical).expect("JSON value"))
}
fn exact(value: &Value, fields: &[&str]) -> bool {
    value
        .as_object()
        .is_some_and(|o| o.len() == fields.len() && fields.iter().all(|f| o.contains_key(*f)))
}
fn named(phase: &str, suffix: &str) -> String {
    format!("continuation-v3-{phase}-{suffix}.json")
}
fn slots() -> Vec<String> {
    let mut names = vec![
        "continuation-preparation-v3-plan.json".into(),
        "continuation-v3-attempt.json".into(),
    ];
    names.extend(OUTPUTS.map(str::to_owned));
    for phase in PHASES {
        for suffix in ["permit", "entered", "closed", "confirmed"] {
            names.push(named(phase, suffix));
        }
    }
    names
}
struct Checked {
    profile: String,
    reader_nonce: String,
    inventory: Vec<(String, String, u64)>,
}
fn check(
    files: &BTreeMap<String, Vec<u8>>,
    session: &str,
    source: &str,
    final_sha: &str,
) -> Result<Checked, String> {
    check_chain(files, session, source, final_sha, check_observation)
}
// Private pure validator seam: tests exercise the real chain independently of
// large corpus data. No runtime request can replace the observation validator.
fn check_chain(
    files: &BTreeMap<String, Vec<u8>>,
    session: &str,
    source: &str,
    final_sha: &str,
    check_observation: fn(usize, &Value) -> Result<(), String>,
) -> Result<Checked, String> {
    need(files.len() == slots().len(), "v3 control set differs")?;
    let raw = |name: &str| {
        files
            .get(name)
            .ok_or_else(|| "v3 fixed control missing".to_owned())
    };
    let read = |name: &str| -> Result<Value, String> {
        let bytes = raw(name)?;
        need(bytes.len() <= 16 * 1024 * 1024, "v3 control exceeds bound")?;
        serde_json::from_slice(bytes).map_err(|_| "v3 control must be UTF-8 JSON".into())
    };
    let plan = read("continuation-preparation-v3-plan.json")?;
    need(
        exact(
            &plan,
            &[
                "schemaVersion",
                "scope",
                "sessionId",
                "target",
                "sourceSha256",
                "recipeSha256",
                "profile",
                "profileId",
                "providers",
                "batches",
            ],
        ) && plan["schemaVersion"] == 3
            && plan["scope"] == "continuation-source-preparation-v3"
            && plan["sessionId"] == session
            && plan["target"] == "native"
            && plan["sourceSha256"] == source
            && plan["recipeSha256"] == RECIPE
            && plan["profileId"] == "work-finance-active120"
            && plan["providers"] == false
            && hash(&plan["batches"]) == BATCHES,
        "v3 preparation plan differs",
    )?;
    let binding = json!({"sessionId":session,"target":"native","sourceSha256":source,"recipeSha256":RECIPE,"planSha256":digest(raw("continuation-preparation-v3-plan.json")?)});
    let attempt = read("continuation-v3-attempt.json")?;
    need(
        exact(
            &attempt,
            &["schemaVersion", "scope", "attemptId", "binding"],
        ) && attempt["schemaVersion"] == 3
            && attempt["scope"] == "continuation-v3-exclusive-attempt"
            && attempt["binding"] == binding
            && attempt["attemptId"]
                .as_str()
                .is_some_and(|s| !s.is_empty() && s.len() <= 128),
        "v3 attempt differs",
    )?;
    need(
        digest(raw("continuation-v3-finance-confirmed.json")?) == final_sha,
        "v3 final confirmation digest differs",
    )?;
    let mut previous = Value::Null;
    let mut reader_nonce = String::new();
    let mut final_inventory = Value::Null;
    for (index, phase) in PHASES.iter().enumerate() {
        let permit = read(&named(phase, "permit"))?;
        let entered = read(&named(phase, "entered"))?;
        let closed = read(&named(phase, "closed"))?;
        let confirmed = read(&named(phase, "confirmed"))?;
        let output = read(OUTPUTS[index])?;
        need(
            exact(
                &permit,
                &[
                    "schemaVersion",
                    "scope",
                    "phase",
                    "nonce",
                    "attemptId",
                    "attemptSha256",
                    "binding",
                    "previousClosedSha256",
                ],
            ) && permit["schemaVersion"] == 3
                && permit["scope"] == "continuation-v3-parent-phase-permit"
                && permit["phase"] == *phase
                && permit["binding"] == binding
                && permit["attemptId"] == attempt["attemptId"]
                && permit["attemptSha256"] == digest(raw("continuation-v3-attempt.json")?)
                && permit["previousClosedSha256"] == previous
                && permit["nonce"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 128),
            "v3 permit lineage differs",
        )?;
        need(
            exact(
                &entered,
                &["schemaVersion", "owner", "binding", "permitSha256"],
            ) && entered["schemaVersion"] == 3
                && entered["binding"] == binding
                && entered["permitSha256"] == digest(raw(&named(phase, "permit"))?),
            "v3 entered lineage differs",
        )?;
        let owner = &entered["owner"];
        need(
            owner["phase"] == *phase
                && owner["attemptId"] == attempt["attemptId"]
                && owner["nonce"] == permit["nonce"]
                && owner["pid"]
                    .as_u64()
                    .is_some_and(|p| p > 0 && p <= u32::MAX as u64),
            "v3 source owner differs",
        )?;
        need(
            exact(
                &closed,
                &[
                    "schemaVersion",
                    "scope",
                    "binding",
                    "attemptId",
                    "owner",
                    "receipt",
                    "inventory",
                    "runtimeAuthority",
                ],
            ) && closed["schemaVersion"] == 3
                && closed["scope"] == "continuation-v3-local-close-only"
                && closed["binding"] == binding
                && closed["attemptId"] == attempt["attemptId"]
                && closed["owner"] == *owner
                && closed["runtimeAuthority"] == false,
            "v3 local close differs",
        )?;
        need(
            exact(
                &confirmed,
                &[
                    "schemaVersion",
                    "scope",
                    "attemptId",
                    "binding",
                    "closedSha256",
                    "runtimeAuthority",
                ],
            ) && confirmed["schemaVersion"] == 3
                && confirmed["scope"] == "continuation-v3-parent-confirmed-local-phase"
                && confirmed["binding"] == binding
                && confirmed["attemptId"] == attempt["attemptId"]
                && confirmed["closedSha256"] == digest(raw(&named(phase, "closed"))?)
                && confirmed["runtimeAuthority"] == false,
            "v3 parent confirmation differs",
        )?;
        let receipt = &closed["receipt"];
        need(
            exact(
                receipt,
                &[
                    "schemaVersion",
                    "scope",
                    "binding",
                    "attemptId",
                    "phase",
                    "nonce",
                    "kind",
                    "identity",
                    "bytes",
                    "sha256",
                ],
            ) && receipt["schemaVersion"] == 3
                && receipt["scope"] == "continuation-v3-file-receipt"
                && receipt["binding"] == binding
                && receipt["attemptId"] == attempt["attemptId"]
                && receipt["phase"] == *phase
                && receipt["nonce"] == permit["nonce"]
                && receipt["kind"] == ["work-writer", "work-reopened", "finance-reopened"][index]
                && receipt["bytes"].as_u64() == Some(raw(OUTPUTS[index])?.len() as u64)
                && receipt["sha256"] == digest(raw(OUTPUTS[index])?),
            "v3 observation digest differs",
        )?;
        need(
            exact(
                &output,
                &[
                    "schemaVersion",
                    "scope",
                    "binding",
                    "attemptId",
                    "phase",
                    "owner",
                    "observed",
                ],
            ) && output["schemaVersion"] == 3
                && output["scope"] == "continuation-v3-source-file-observation"
                && output["binding"] == binding
                && output["attemptId"] == attempt["attemptId"]
                && output["phase"] == *phase
                && output["owner"] == *owner,
            "v3 observation owner differs",
        )?;
        check_observation(index, &output["observed"])?;
        if index == 1 {
            reader_nonce = permit["nonce"].as_str().ok_or("v3 permit nonce missing")?.into();
        }
        previous = Value::String(digest(raw(&named(phase, "closed"))?));
        if index == 2 {
            final_inventory = closed["inventory"].clone();
        }
    }
    let rows = final_inventory.as_array().ok_or("v3 inventory absent")?;
    need(
        !rows.is_empty() && rows.len() <= 100_000,
        "v3 inventory count bound",
    )?;
    let mut inventory = Vec::new();
    let mut bytes = 0u64;
    for row in rows {
        let name = row["relative"].as_str().ok_or("v3 inventory path absent")?;
        let sha = row["sha256"].as_str().ok_or("v3 inventory hash absent")?;
        let size = row["bytes"].as_u64().ok_or("v3 inventory size absent")?;
        bytes = bytes
            .checked_add(size)
            .ok_or("v3 inventory size overflow")?;
        need(
            valid_hash(sha) && size <= 64 * 1024 * 1024 && bytes <= 2 * 1024 * 1024 * 1024,
            "v3 inventory byte/hash bound",
        )?;
        inventory.push((name.to_owned(), sha.to_owned(), size));
    }
    Ok(Checked {
        profile: plan["profile"].as_str().ok_or("v3 profile absent")?.into(),
        reader_nonce,
        inventory,
    })
}
fn check_observation(index: usize, value: &Value) -> Result<(), String> {
    need(
        value["factoryOrigin"] == "existing-source"
            && value["sourceAuthenticated"] == false
            && value["protectedStoreVerified"] == false
            && value["runtimeAcceptance"] == false,
        "v3 observation authority differs",
    )?;
    if index < 2 {
        need(
            value["declared"] == 1000 && hash(&value["items"]) == WORK,
            "v3 Work corpus differs",
        )?;
        if index == 0 {
            need(
                value["imported"] == 1000 && value["reopened"] == false,
                "v3 Work import differs",
            )?;
        } else {
            need(
                value["reopened"] == 1000 && value["libraryPages"] == 10,
                "v3 Work reopened pages differ",
            )?;
        }
    } else {
        need(
            value["rows"].as_array().is_some_and(|r| r.len() == 25000)
                && hash(&value["rows"]) == FINANCE
                && hash(&value["summary"]) == SUMMARY
                && value["revision"] == 3
                && value["budgets"] == json!({})
                && value["protectionApi"]["kind"] == "native-dpapi-key-transport-api"
                && value["protectionApi"]["available"] == true
                && value["protectionApi"]["encryptions"]
                    .as_u64()
                    .is_some_and(|n| n > 0)
                && value["protectionApi"]["decryptions"]
                    .as_u64()
                    .is_some_and(|n| n > 0)
                && value["protectionApi"]["independentOsProtectionProof"] == false,
            "v3 Finance reopened corpus differs",
        )?;
    }
    Ok(())
}

/// Historical reopened data only. A live source ID/generation, protected-store
/// snapshot and current command ticket must be obtained from the actual panel.
pub(crate) struct FinancePreparedReadback {
    pub(crate) preparation_sha256: String,
    pub(crate) recipe_sha256: String,
    pub(crate) baseline_revision: u64,
    pub(crate) summary: Value,
    pub(crate) targets: Vec<crate::continuation_measurement_finance::FinanceTarget>,
}
fn finance_readback(
    value: &Value,
    preparation_sha256: &str,
) -> Result<FinancePreparedReadback, String> {
    use crate::continuation_measurement_finance::FinanceTarget;
    use std::collections::BTreeSet;
    check_observation(2, value)?;
    need(value["pages"] == 250, "v3 Finance page coverage differs")?;
    let imports = value["imports"]
        .as_array()
        .ok_or("v3 Finance imports absent")?;
    need(
        imports.len() == 3
            && imports.iter().enumerate().all(|(i, b)| {
                b["rows"] == [10000, 10000, 5000][i]
                    && b["added"] == b["rows"]
                    && b["duplicates"] == 0
                    && b["revision"] == i + 1
                    && b["total"] == [10000, 20000, 25000][i]
                    && b["id"] == format!("finance-{}", i + 1)
            }),
        "v3 Finance imports differ",
    )?;
    let rows = value["rows"].as_array().ok_or("v3 Finance rows absent")?;
    let queries = value["queries"]
        .as_array()
        .ok_or("v3 Finance queries absent")?;
    need(queries.len() == 6, "v3 Finance query coverage differs")?;
    let mut targets = Vec::new();
    for (i, q) in queries.iter().enumerate() {
        let cycle = (i * 2 + 1) as u8;
        let logical_index = u16::from(cycle) * 1000;
        let query = format!("Synthetic transaction {cycle}");
        let merchant = format!("Synthetic transaction {cycle} row {logical_index:05}");
        let row = rows
            .iter()
            .find(|r| r["merchant"] == merchant)
            .ok_or("v3 Finance target absent")?;
        let target_id = row["id"]
            .as_str()
            .ok_or("v3 Finance target ID absent")?
            .to_owned();
        let expected: BTreeSet<_> = rows
            .iter()
            .filter(|r| {
                format!(
                    "{} {}",
                    r["merchant"].as_str().unwrap_or(""),
                    r["category"].as_str().unwrap_or("")
                )
                .to_lowercase()
                .contains(&query.to_lowercase())
            })
            .filter_map(|r| r["id"].as_str())
            .collect();
        let observed = q["observedIds"]
            .as_array()
            .ok_or("v3 Finance query IDs absent")?;
        let ids: BTreeSet<_> = observed.iter().filter_map(Value::as_str).collect();
        need(
            q["cycle"] == cycle
                && q["query"] == query
                && q["targetId"] == target_id
                && ids == expected
                && observed.len() == ids.len()
                && ids.contains(target_id.as_str()),
            "v3 Finance query readback differs",
        )?;
        targets.push(FinanceTarget {
            cycle,
            query,
            logical_index,
            target_id,
            merchant,
            total: ids.len(),
        });
    }
    Ok(FinancePreparedReadback {
        preparation_sha256: preparation_sha256.into(),
        recipe_sha256: RECIPE.into(),
        baseline_revision: 3,
        summary: value["summary"].clone(),
        targets,
    })
}

/// Move-only preparation consistency witness. No constructor from caller evidence.
/// Root must still join the same profile's real Work/Finance service owners.
pub(crate) struct WorkFinancePreparation {
    profile: Arc<PilotProfile>,
    plan_sha: String,
    preparation_sha: String,
    source_sha: String,
    reader_nonce: String,
    finance: FinancePreparedReadback,
    _inputs: Vec<PinnedMeasurementInput>,
}
impl WorkFinancePreparation {
    pub(crate) fn admit(
        profile: Arc<PilotProfile>,
        plan: &ValidatedMeasurementPlan,
    ) -> Result<Self, String> {
        need(
            plan.profile_id() == "work-finance-active120" && plan.binding.target == "native",
            "v3 Work/Finance profile required",
        )?;
        let mut inputs = Vec::new();
        let mut files = BTreeMap::new();
        let mut total = 0usize;
        for name in slots() {
            let held = profile
                .pin_v3_preparation_input(&name)
                .map_err(|e| e.to_string())?;
            total += held.bytes.len();
            need(total <= 128 * 1024 * 1024, "v3 control aggregate bound")?;
            files.insert(name, held.bytes.clone());
            inputs.push(held);
        }
        let checked = check(
            &files,
            &plan.binding.session_id,
            &plan.binding.source_sha256,
            plan.preparation_sha256(),
        )?;
        need(
            std::fs::canonicalize(&checked.profile)
                .map_err(|_| "v3 preparation profile unavailable")?
                == profile.data_dir,
            "v3 preparation profile differs",
        )?;
        profile.verify_v3_preparation_files(&checked.inventory).map_err(|e| e.to_string())?;
        profile
            .verify_v3_preparation_inventory(
                &checked
                    .inventory
                    .into_iter()
                    .map(|(p, _, _)| p)
                    .collect::<Vec<_>>(),
            )
            .map_err(|e| e.to_string())?;
        let observation: Value = serde_json::from_slice(&files[OUTPUTS[2]])
            .map_err(|_| "v3 Finance observation invalid")?;
        let finance = finance_readback(&observation["observed"], plan.preparation_sha256())?;
        Ok(Self {
            profile,
            plan_sha: plan.plan_sha256().into(),
            preparation_sha: plan.preparation_sha256().into(),
            source_sha: plan.binding.source_sha256.clone(),
            reader_nonce: checked.reader_nonce,
            finance,
            _inputs: inputs,
        })
    }
    pub(crate) fn owns_profile(&self,profile:&Arc<PilotProfile>)->bool { Arc::ptr_eq(&self.profile,profile) }
    pub(crate) fn plan_sha256(&self) -> &str {
        &self.plan_sha
    }
    /// The ID must come from the caller's actual retained native Finance service.
    /// This projects prepared data; it does not authenticate that service or view.
    pub(crate) fn finance_binding(
        &self,
        source_id: String,
    ) -> crate::continuation_measurement_finance::FinanceSourceBinding {
        crate::continuation_measurement_finance::FinanceSourceBinding {
            source_id,
            preparation_sha256: self.finance.preparation_sha256.clone(),
            recipe_sha256: self.finance.recipe_sha256.clone(),
            baseline_revision: self.finance.baseline_revision,
            summary: self.finance.summary.clone(),
            targets: self.finance.targets.clone(),
        }
    }
    pub(crate) fn work_evidence(
        &self,
        plan: &ValidatedMeasurementPlan,
        actual_generation: &str,
    ) -> Result<WorkPreparationEvidence, String> {
        self.profile
            .revalidate_owned_paths()
            .map_err(|e| e.to_string())?;
        need(
            plan.plan_sha256() == self.plan_sha
                && plan.preparation_sha256() == self.preparation_sha
                && plan.binding.source_sha256 == self.source_sha,
            "v3 attached plan differs",
        )?;
        need(
            !actual_generation.is_empty() && actual_generation.len() <= 128,
            "actual Work generation unavailable",
        )?;
        Ok(WorkPreparationEvidence {
            plan_sha256: self.plan_sha.clone(),
            preparation_sha256: self.preparation_sha.clone(),
            source_sha256: self.source_sha.clone(),
            summary_sha256: crate::continuation_measurement_work::recipe_summary_sha(),
            count: 1000,
            reopened_owner_id: self.reader_nonce.clone(),
            source_id: "native-work-library".into(),
            source_generation: actual_generation.into(),
        })
    }
}
#[cfg(test)]
#[path = "measurement_work_finance_preparation_tests.rs"]
mod tests;
