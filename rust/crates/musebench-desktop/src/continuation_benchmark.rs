//! Continuation-only bounded instrumentation. The owner wires real UI callbacks;
//! bridge acknowledgements never enter the input-update or presentation series.
//! Publication uses the existing marked PilotProfile fixed-file boundary.
use musebench_platform::profile::{ObservationFile, PilotProfile};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{
        mpsc::{self, SyncSender},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Instant,
};

pub struct ContinuationBenchmark {
    profile: Arc<PilotProfile>,
    writer: SyncSender<Vec<u8>>,
    worker: JoinHandle<Result<(), String>>,
    plan: Value,
    plan_sha256: String,
    began: Instant,
    phase_started: Option<Instant>,
    events: Vec<Value>,
    #[allow(
        dead_code,
        reason = "Retained handler-to-update measurement state; current v2 workloads use their own frame callbacks"
    )]
    inputs: BTreeMap<String, Instant>,
    finished: bool,
}

pub fn validate_plan(value: &Value) -> Result<(), &'static str> {
    if value["schemaVersion"] == 2 {
        return crate::continuation_workloads::validate_v2(value);
    }
    if value["schemaVersion"] != 1
        || value["scope"] != "current-continuation"
        || value["providers"] != false
        || value["target"] != "native"
        || !value["sessionId"]
            .as_str()
            .is_some_and(|s| s.len() == 36 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
        || !value["sourceSha256"].as_str().is_some_and(valid_hash)
        || !value["artifactSha256"].as_str().is_some_and(valid_hash)
        || !value["corpusSha256"].as_str().is_some_and(valid_hash)
        || !value["workload"].as_str().is_some_and(|s| {
            [
                "code",
                "work-library",
                "work-editor",
                "work-encoding",
                "finance",
                "personal",
            ]
            .contains(&s)
        })
        || !value["durationMs"]
            .as_u64()
            .is_some_and(|n| n == 0 || n == 30_000)
    {
        return Err("invalid continuation measurement plan");
    }
    Ok(())
}
fn valid_hash(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
impl ContinuationBenchmark {
    pub fn read(profile: Arc<PilotProfile>, path: &Path) -> Result<Self, String> {
        if std::fs::canonicalize(path).map_err(|e| e.to_string())?
            != profile.data_dir.join("benchmark-plan.json")
        {
            return Err("fixed direct profile continuation plan required".into());
        }
        let bytes = profile
            .read_benchmark_plan(path)
            .map_err(|e| e.to_string())?;
        if bytes.len() > 16_384 {
            return Err("continuation plan exceeds byte bound".into());
        }
        let plan: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        validate_plan(&plan)?;
        if plan["schemaVersion"] == 2 {
            let preparation = profile
                .read_continuation_preparation()
                .map_err(|e| e.to_string())?;
            if plan["preparationSha256"] != format!("{:x}", Sha256::digest(&preparation)) {
                return Err("prelaunch preparation hash changed".into());
            }
            let receipt: Value = serde_json::from_slice(&preparation).map_err(|e| e.to_string())?;
            let prepared_profile = std::fs::canonicalize(
                receipt["profile"]
                    .as_str()
                    .ok_or("prepared profile missing")?,
            )
            .map_err(|e| e.to_string())?;
            if receipt["closed"] != true
                || prepared_profile != profile.data_dir
                || !receipt["ownerReceipts"]
                    .as_array()
                    .is_some_and(|a| a.len() >= 2 && a.iter().all(|r| r["status"] == "closed"))
            {
                return Err("source preparation owners not closed".into());
            }
            let files = receipt["files"]
                .as_array()
                .filter(|a| !a.is_empty() && a.len() <= 4096)
                .ok_or("prepared source inventory missing")?;
            let mut members = Vec::with_capacity(files.len());
            for file in files {
                let relative = file["relative"].as_str().ok_or("prepared file missing")?;
                let hash = file["sha256"].as_str().ok_or("prepared file hash missing")?;
                members.push((relative, hash));
            }
            profile.verify_continuation_files(&members).map_err(|e| e.to_string())?;
        }
        // File syncs run off the GUI thread. Queue overflow invalidates the
        // sample instead of blocking input or silently losing observations.
        let (writer, receiver) = mpsc::sync_channel::<Vec<u8>>(16);
        let writer_profile = profile.clone();
        let worker = thread::spawn(move || {
            for bytes in receiver {
                writer_profile
                    .write_observation(ObservationFile::BenchmarkReceipt, &bytes)
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        });
        Ok(Self {
            profile,
            writer,
            worker,
            plan,
            plan_sha256: format!("{:x}", Sha256::digest(&bytes)),
            began: Instant::now(),
            phase_started: None,
            events: vec![],
            inputs: BTreeMap::new(),
            finished: false,
        })
    }
    pub fn workload(&self) -> &str {
        self.plan["workload"].as_str().unwrap_or("")
    }
    pub fn media_observation(&self) -> Result<Option<Value>, String> {
        let Some(bytes) = self
            .profile
            .read_continuation_media_observation()
            .map_err(|e| e.to_string())?
        else {
            return Ok(None);
        };
        let receipt: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        if receipt["schemaVersion"] != 1
            || receipt["scope"] != "current-continuation-actual-source-media"
            || receipt["sessionId"] != self.plan["sessionId"]
            || receipt["planSha256"] != self.plan_sha256
        {
            return Err("actual source media observation binding mismatch".into());
        }
        if receipt["status"] != "complete" {
            return Err(format!(
                "actual source media observation failed: {}",
                receipt["error"]
            ));
        }
        Ok(Some(receipt["semantic"].clone()))
    }
    pub fn plan(&self) -> Value {
        self.plan.clone()
    }
    pub fn launch_binding(&self, path: &Path) -> musebench_platform::process::ContinuationLaunch {
        musebench_platform::process::ContinuationLaunch {
            plan: path.to_owned(),
            plan_sha256: self.plan_sha256.clone(),
            source_sha256: self.plan["sourceSha256"].as_str().unwrap_or("").into(),
        }
    }
    pub fn duration_ms(&self) -> u64 {
        self.plan["durationMs"].as_u64().unwrap_or(0)
    }
    pub fn elapsed_ms(&self) -> f64 {
        self.began.elapsed().as_secs_f64() * 1000.0
    }
    pub fn phase_elapsed_ms(&self) -> Option<f64> {
        self.phase_started
            .map(|start| start.elapsed().as_secs_f64() * 1000.0)
    }
    pub fn visible_ready_v2(
        &mut self,
        input: &crate::continuation_workloads::ArmedInput,
    ) -> Result<(), String> {
        if self.plan["schemaVersion"] != 2 || self.phase_started.is_some() || input.id != "startup"
        {
            return Err("invalid native v2 readiness".into());
        }
        self.phase_started = Some(Instant::now());
        self.event("visible-ready",json!({"visible":true,"focused":true,"editable":true,"trusted":true,"actionId":"startup","viewId":input.view_id,"epoch":input.epoch,"inputEchoSha256":format!("{:x}",Sha256::digest(input.text.as_bytes()))}))
    }
    pub(crate) fn event(&mut self, kind: &str, payload: Value) -> Result<(), String> {
        if self.finished || self.events.len() >= 512 {
            return Err("closed or full continuation observation".into());
        }
        self.events.push(json!({"sequence":self.events.len()+1,"monotonicMs":self.elapsed_ms(),"kind":kind,"payload":payload}));
        self.publish()
    }
    fn publish(&self) -> Result<(), String> {
        let receipt = json!({"schemaVersion":self.plan["schemaVersion"],"scope":"current-continuation","sessionId":self.plan["sessionId"],"planSha256":self.plan_sha256,"sourceSha256":self.plan["sourceSha256"],"artifactSha256":self.plan["artifactSha256"],"corpusSha256":self.plan["corpusSha256"],"preparationSha256":self.plan["preparationSha256"],"pid":std::process::id(),"events":self.events,"missingCapabilities":["compositor input presentation"]});
        let bytes = serde_json::to_vec(&receipt).map_err(|e| e.to_string())?;
        self.writer
            .try_send(bytes)
            .map_err(|e| format!("continuation observation writer unavailable: {e}"))
    }
    /// Call only once real foreground/visible state and the view's echoed input
    /// have been observed. The caller supplies view state, never command success.
    #[allow(
        dead_code,
        reason = "Retained schema-v1 readiness API; current registered continuation requires v2 readiness"
    )]
    pub fn visible_ready(
        &mut self,
        visible: bool,
        focused: bool,
        echoed: &str,
        expected: &str,
    ) -> Result<(), String> {
        if self.phase_started.is_some()
            || !visible
            || !focused
            || echoed != expected
            || expected.is_empty()
            || self.plan["startupText"] != expected
        {
            return Err("visible editable echo not proven".into());
        }
        self.phase_started = Some(Instant::now());
        self.event("visible-ready", json!({"visible":visible,"focused":focused,"inputEchoSha256":format!("{:x}",Sha256::digest(echoed.as_bytes()))}))
    }
    /// Timestamp at the real native input handler. Includes no IPC round trip.
    #[allow(
        dead_code,
        reason = "Retained handler-to-update API; no compositor timing or active v2 integration is claimed"
    )]
    pub fn input_started(&mut self, id: &str) -> Result<(), String> {
        if self.finished
            || id.is_empty()
            || id.len() > 128
            || self.inputs.len() >= 32
            || self.inputs.contains_key(id)
        {
            return Err("invalid input identity".into());
        }
        self.inputs.insert(id.into(), Instant::now());
        Ok(())
    }
    /// Call after a matching actual view update/prepaint. Explicitly NOT present.
    #[allow(
        dead_code,
        reason = "Retained handler-to-update API; no compositor timing or active v2 integration is claimed"
    )]
    pub fn input_updated(&mut self, id: &str, rendered_text: &str) -> Result<(), String> {
        let start = self
            .inputs
            .remove(id)
            .ok_or("input update without real input start")?;
        self.event("input-update",json!({"id":id,"latencyMs":start.elapsed().as_secs_f64()*1000.0,"renderedSha256":format!("{:x}",Sha256::digest(rendered_text.as_bytes())),"scope":"native-input-handler-to-view-update-not-compositor"}))
    }
    /// Supply actual selected IDs/content and durable revision from the surface.
    pub fn workload_receipt(
        &mut self,
        semantic: Value,
        provider_requests: u64,
    ) -> Result<(), String> {
        if provider_requests != 0
            || !semantic.is_object()
            || semantic.as_object().is_none_or(|o| o.is_empty())
        {
            return Err("synthetic actual semantic workload required".into());
        }
        self.event(
            "workload-receipt",
            json!({"workload":self.workload(),"semantic":semantic,"providerRequests":0}),
        )
    }
    pub fn phase_complete(&mut self) -> Result<(), String> {
        let actual = self
            .phase_elapsed_ms()
            .ok_or("actual visible readiness missing")?;
        if actual < self.duration_ms() as f64 {
            return Err("workload duration incomplete".into());
        }
        self.event(
            "phase-complete",
            json!({"workload":self.workload(),"actualDurationMs":actual}),
        )
    }
    /// Invoke after the owner's real drain, then retain the final receipt even
    /// when cleanup is unknown. The driver separately inventories child PIDs.
    pub fn finish(&mut self, cleanup_confirmed: bool, owner_receipts: Value) -> Result<(), String> {
        self.event(
            "shutdown-complete",
            json!({"cleanupConfirmed":cleanup_confirmed,"ownerReceipts":owner_receipts}),
        )?;
        self.finished = true;
        Ok(())
    }
    /// Drain only after the GPUI loop/owning background service has stopped.
    /// This joins the writer, so do not call it from an input or paint callback.
    pub fn drain(self) -> Result<(), String> {
        let Self { writer, worker, .. } = self;
        drop(writer);
        worker
            .join()
            .map_err(|_| "continuation observation writer panicked".to_string())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_p1_and_provider_enabled_plans() {
        assert!(validate_plan(
            &json!({"schemaVersion":2,"id":"code-history-streams-benchmark-v2"})
        )
        .is_err());
        let mut p = json!({"schemaVersion":1,"scope":"current-continuation","providers":false,"target":"native","sessionId":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa","sourceSha256":"a".repeat(64),"artifactSha256":"b".repeat(64),"corpusSha256":"c".repeat(64),"workload":"work-editor","durationMs":30000});
        assert!(validate_plan(&p).is_ok());
        p["providers"] = json!(true);
        assert!(validate_plan(&p).is_err());
    }
}
