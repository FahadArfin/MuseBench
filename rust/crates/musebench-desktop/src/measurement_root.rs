use crate::{continuation_measurement_runtime,host_service,measurement_runner_admission};

// Dormant root lifetime holder. No ordinary runtime path can construct an owner.
#[derive(Default)]
pub(crate) struct MeasurementRoot {
    owner: Option<
        std::rc::Rc<std::cell::RefCell<continuation_measurement_runtime::MeasurementRunOwner>>,
    >,
    source_close_deadline: Option<std::time::Instant>,
    source_close_started: bool,
    failure_report: Option<std::thread::JoinHandle<Result<(), String>>>,
    failure_report_done: bool,
    failure_report_failed: bool,
    failure_report_required: bool,
    failure_report_deadline: Option<std::time::Instant>,
    pub(crate) shell_close_confirmed: bool,
    pub(crate) joined: bool,
    pub(crate) admission: Option<measurement_runner_admission::FixedRunnerAdmission>,
}
impl MeasurementRoot {
    pub(crate) fn retain(
        &mut self,
        owner: std::rc::Rc<
            std::cell::RefCell<continuation_measurement_runtime::MeasurementRunOwner>,
        >,
    ) -> Result<(), &'static str> {
        if self.owner.is_some() {
            return Err("measurement owner already retained");
        }
        self.owner = Some(owner);
        self.joined = false;
        self.shell_close_confirmed = false;
        Ok(())
    }
    pub(crate) fn retained(
        &self,
    ) -> Option<
        std::rc::Rc<std::cell::RefCell<continuation_measurement_runtime::MeasurementRunOwner>>,
    > {
        self.owner.clone()
    }
    pub(crate) fn begin_failure_report(&mut self) {
        self.failure_report_required=true;
        self.failure_report_deadline.get_or_insert_with(||std::time::Instant::now()+std::time::Duration::from_secs(5));
        if self.failure_report.is_some() || self.failure_report_done || self.failure_report_failed { return; }
        let Some(owner)=self.owner.as_ref() else { return; };
        let Ok(owner)=owner.try_borrow() else { return; };
        let Some((profile,bytes))=owner.guarded_failure_report() else { return; };
        self.failure_report=Some(std::thread::spawn(move || profile.write_observation(
            musebench_platform::profile::ObservationFile::BenchmarkReceipt,&bytes).map_err(|error|error.to_string())));
    }
    pub(crate) fn poll_failure_report(&mut self) -> Result<bool, &'static str> {
        if self.failure_report_failed { return Err("failure receipt write unconfirmed"); }
        if self.failure_report_done { return Ok(true); }
        let finished=self.failure_report.as_ref().is_some_and(|worker|worker.is_finished());
        if !finished && self.failure_report_deadline.is_some_and(|deadline|std::time::Instant::now()>deadline) {
            self.failure_report_failed=true;
            eprintln!("measurement-root: stage=failure-report wait=publication-deadline");
            return Err("failure receipt publication deadline");
        }
        let Some(worker)=self.failure_report.as_ref() else { return Ok(!self.failure_report_required); };
        if !worker.is_finished() { return Ok(false); }
        let worker=self.failure_report.take().ok_or("failure receipt writer missing")?;
        match worker.join() { Ok(Ok(())) => { self.failure_report_done=true; Ok(true) }, _ => { self.failure_report_failed=true; Err("failure receipt write unconfirmed") } }
    }
    pub(crate) fn poll_idle_retirement(&mut self,now:std::time::Instant,cleanup:&host_service::Cleanup)->Result<bool,&'static str>{
        if self.joined{return Ok(true);}
        let owner=self.owner.as_ref().ok_or("measurement owner unavailable")?;
        let joined=owner.try_borrow_mut().map_err(|_|"measurement owner busy")?.idle_retire_after_host_drain(now,cleanup.fully_confirmed())?;
        if joined{self.joined=true;}Ok(joined)
    }
    pub(crate) fn poll_prepared_workspace_retirement(&mut self,now:std::time::Instant,cleanup:&host_service::Cleanup)->Result<bool,&'static str>{
        if self.joined{return Ok(true);}
        let owner=self.owner.as_ref().ok_or("measurement owner unavailable")?;
        let joined=owner.try_borrow_mut().map_err(|_|"measurement owner busy")?.retire_prepared_workspace_after_host_drain(now,cleanup)?;
        if joined{self.joined=true;}Ok(joined)
    }
    pub(crate) fn poll_failed_guarded_retirement(&mut self, now:std::time::Instant, cleanup:&host_service::Cleanup) -> Result<bool, &'static str> {
        if self.joined { return Ok(true); }
        let owner=self.owner.as_ref().ok_or("measurement owner unavailable")?;
        let joined=owner.try_borrow_mut().map_err(|_| "measurement owner busy")?.retire_failed_guarded_after_host_drain(now,cleanup.fully_confirmed())?;
        if joined { self.joined=true; }
        Ok(joined)
    }
    // Called only after the actual shell final-close gate succeeds.
    pub(crate) fn record_shell_close_confirmed(&mut self) {
        self.shell_close_confirmed = true;
    }
    // A production producer must come from the separately reviewed sealed lifecycle.
    pub(crate) fn bind_source_close_deadline(
        &mut self,
        deadline: std::time::Instant,
    ) -> Result<(), &'static str> {
        if self.owner.is_none() || self.joined || self.source_close_deadline.is_some() {
            return Err("root source close deadline unavailable");
        }
        self.source_close_deadline = Some(deadline);
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn seed_source_close_deadline_fixture(
        &mut self,
        deadline: std::time::Instant,
    ) -> Result<(), &'static str> {
        self.bind_source_close_deadline(deadline)
    }
    #[cfg(test)]
    pub(crate) fn source_close_deadline_fixture(&self) -> Option<std::time::Instant> {
        self.source_close_deadline
    }
    pub(crate) fn poll_source_close_progress(
        &mut self,
        now: std::time::Instant,
    ) -> Result<bool, &'static str> {
        if self.joined { return Ok(true); }
        if self.retire()? {
            return Ok(true);
        }
        if self.owner.as_ref().is_some_and(|owner|owner.try_borrow().ok().is_some_and(|owner|owner.measurement_is_work_finance())) {
            // Prepared Work/Finance closes through the same actual HostOwner,
            // never through guarded source-slot reads or a fixture transport.
            return Ok(false);
        }
        let Some(deadline) = self.source_close_deadline else {
            return Ok(false);
        };
        let owner = self
            .owner
            .as_ref()
            .ok_or("measurement owner unavailable")?
            .clone();
        {
            let mut owner = owner
                .try_borrow_mut()
                .map_err(|_| "measurement owner busy")?;
            if !self.source_close_started {
                if !source_close_started(owner.begin_source_close_observation(now, deadline))? {
                    return Ok(false);
                }
                self.source_close_started = true;
            }
            owner.poll_source_close_observation(now)?;
        }
        self.retire()
    }
    pub(crate) fn retire(&mut self) -> Result<bool, &'static str> {
        let result = match &self.owner {
            Some(owner) => owner
                .try_borrow_mut()
                .map_err(|_| "measurement owner busy")?
                .retire_after_source_drain(std::time::Instant::now()),
            None => Ok(true),
        };
        if matches!(result, Ok(true)) {
            self.joined = true;
        }
        result
    }
}
impl Drop for MeasurementRoot {
    fn drop(&mut self) {
        if !self.joined || self.failure_report.is_some() || self.failure_report_failed {
            if let Some(writer)=self.failure_report.take(){std::mem::forget(writer);}
            // A pending or unknown worker must keep its exact owner and profile
            // until process exit; dropping its JoinHandle is not cleanup.
            if let Some(owner) = self.owner.take() {
                std::mem::forget(owner);
            }
            if let Some(admission) = self.admission.take() { std::mem::forget(admission); }
        }
    }
}
#[cfg(test)]
pub(crate) type MeasurementRootFixture = MeasurementRoot;
// Owns the same root and original host after GPUI returns. A pending bundle is
// quarantined on drop; no production bootstrap or trusted binding is created here.
pub(crate) struct MeasurementPostGuiBundle {
    root: std::rc::Rc<std::cell::RefCell<MeasurementRoot>>,
    host: Option<host_service::HostOwner>,
    deadline: Option<std::time::Instant>,
    last_poll: Option<std::time::Instant>,
    pub(crate) host_cleanup: Option<host_service::Cleanup>,
    complete: bool,
    failed: bool,
}
impl MeasurementPostGuiBundle {
    pub(crate) fn new(
        root: std::rc::Rc<std::cell::RefCell<MeasurementRoot>>,
        host: host_service::HostOwner,
    ) -> Self {
        Self {
            root,
            host: Some(host),
            deadline: None,
            last_poll: None,
            host_cleanup: None,
            complete: false,
            failed: false,
        }
    }
    pub(crate) fn poll(&mut self, now: std::time::Instant) -> Result<bool, &'static str> {
        if self.failed {
            return Err("post-GPUI outcome unresolved");
        }
        let result = self.poll_inner(now);
        if result.is_err() {
            self.failed = true;
        }
        result
    }
    fn poll_inner(&mut self, now: std::time::Instant) -> Result<bool, &'static str> {
        if self.complete {
            return Ok(true);
        }
        if self.last_poll.is_some_and(|last| now < last) {
            return Err("post-GPUI clock rollback");
        }
        self.last_poll = Some(now);
        let deadline = match self.deadline {
            Some(deadline) => deadline,
            None => {
                let local = now
                    .checked_add(std::time::Duration::from_secs(30))
                    .ok_or("post-GPUI deadline overflow")?;
                let earlier = self
                    .root
                    .try_borrow()
                    .map_err(|_| "measurement root busy")?
                    .source_close_deadline;
                let deadline = earlier.map_or(local, |bound| bound.min(local));
                self.deadline = Some(deadline);
                deadline
            }
        };
        if now > deadline {
            return Err("post-GPUI close deadline");
        }
        if !self
            .root
            .try_borrow()
            .map_err(|_| "measurement root busy")?
            .shell_close_confirmed
        {
            return Err("shell close gates unconfirmed");
        }
        let host = self.host.as_mut().ok_or("host owner unavailable")?;
        if self.host_cleanup.is_none() {
            self.host_cleanup = host.try_join_final()?;
        }
        let idle=self.root.try_borrow().map_err(|_|"measurement root busy")?.retained().is_some_and(|owner|owner.try_borrow().ok().is_some_and(|o|o.measurement_is_idle()));
        let workspace=self.root.try_borrow().map_err(|_|"measurement root busy")?.retained().is_some_and(|owner|owner.try_borrow().ok().is_some_and(|o|o.measurement_is_work_finance()));
        let worker_joined=if workspace {
            match &self.host_cleanup {Some(cleanup)=>self.root.try_borrow_mut().map_err(|_|"measurement root busy")?.poll_prepared_workspace_retirement(now,cleanup)?,None=>false}
        }else if idle {
            match &self.host_cleanup {Some(cleanup)=>self.root.try_borrow_mut().map_err(|_|"measurement root busy")?.poll_idle_retirement(now,cleanup)?,None=>false}
        }else{self.root.try_borrow_mut().map_err(|_|"measurement root busy")?.poll_source_close_progress(now)?};
        if worker_joined
            && self
                .host_cleanup
                .as_ref()
                .is_some_and(|cleanup| cleanup.fully_confirmed())
        {
            if !self
                .root
                .try_borrow()
                .map_err(|_| "measurement root busy")?
                .shell_close_confirmed
            {
                return Err("shell close gates unconfirmed");
            }
            self.complete = true;
        }
        Ok(self.complete)
    }
}
impl Drop for MeasurementPostGuiBundle {
    fn drop(&mut self) {
        if !self.complete {
            // Keep the exact original host and measurement root until process exit.
            if let Some(host) = self.host.take() {
                std::mem::forget(host);
            }
            std::mem::forget(self.root.clone());
        }
    }
}
#[cfg(test)]
pub(crate) type MeasurementPostGuiFixture = MeasurementPostGuiBundle;

// An unavailable observation can become ready on a later poll. Clock and
// deadline errors fence the owner and must reach the post-GUI failure path.
fn source_close_started(result: Result<(), &'static str>) -> Result<bool, &'static str> {
    match result {
        Ok(()) => Ok(true),
        Err("source close observation unavailable") => Ok(false),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod source_close_start_tests {
    use super::source_close_started;

    #[::core::prelude::v1::test]
    fn source_close_start_preserves_fenced_failures() {
        assert_eq!(source_close_started(Ok(())), Ok(true));
        assert_eq!(source_close_started(Err("source close observation unavailable")), Ok(false));
        assert_eq!(source_close_started(Err("source close clock rollback")), Err("source close clock rollback"));
        assert_eq!(source_close_started(Err("source close deadline")), Err("source close deadline"));
    }
}
