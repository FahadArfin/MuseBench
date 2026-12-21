use super::*;
impl Lane {
    fn brand_authority(&mut self, deadline: Instant) -> Result<bool, HostError> {
        if self.late_work.is_some() || self.shutting_down || Instant::now() >= deadline {
            return Ok(false);
        }
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let id = format!("ordinary-work-{}", self.sequence);
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":"ordinary-work-request",
            "generation":self.generation,"requestId":id,"params":{"operation":"brand-authority"}}),
        )?);
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = match self.receive(deadline) {
            Ok(raw) => raw,
            Err(_) if Instant::now() >= deadline => {
                self.late_work = Some((id, false));
                return Ok(false);
            }
            Err(error) => return Err(error),
        };
        if raw["protocol"] != 1
            || raw["kind"] != "ordinary-work-response"
            || raw["generation"] != self.generation
            || raw["requestId"] != id
            || raw.as_object().is_none_or(|o| o.len() != 5)
        {
            return Err(HostError::UnknownOutcome);
        }
        Ok(raw["result"] == json!({"current":true}))
    }
    pub(super) fn brands(
        &mut self,
        params: Value,
        deadline: Instant,
    ) -> Result<Option<BrandPage>, HostError> {
        let Some(read) = self.brand_browse.admit(&params) else {
            return Ok(None);
        };
        if !self.brand_authority(deadline)? {
            return Ok(None);
        }
        let snapshot = match self.worker.work_brand_snapshot_until(deadline) {
            Ok(snapshot) => snapshot,
            Err(musebench_platform::process::ProcessError::CleanupUnknown | musebench_platform::process::ProcessError::Disconnected) => return Err(HostError::UnknownOutcome),
            Err(_) => return Ok(None),
        };
        if !self.brand_authority(deadline)? {
            return Ok(None);
        }
        Ok(self.brand_browse.page(read, snapshot, || {
            let mut entropy = [0u8; 16];
            getrandom::fill(&mut entropy).ok()?;
            Some(entropy.iter().map(|byte| format!("{byte:02x}")).collect())
        }))
    }
}
