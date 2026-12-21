//! Read-only saved schedules in the currently reviewed ordinary project.
use super::*;
#[derive(Clone, serde::Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRead {
    pub project_id: String,
    pub selection: String,
    pub revision: musebench_core::protocol::Revision,
}
#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchedulePage {
    pub project_id: String,
    pub selection: String,
    pub revision: musebench_core::protocol::Revision,
    pub schedule_revision: u64,
    pub timezone: String,
    pub rows: Vec<SavedSchedule>,
    pub withheld: u64,
    pub read_only: bool,
}
#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedSchedule {
    pub title: String,
    pub status: String,
    pub interval_minutes: u32,
    pub max_runs: u32,
    pub attempts: u32,
    pub next_at_local: Option<String>,
    pub recent: Vec<ScheduleOutcome>,
    pub more_history: bool,
}
#[derive(Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleOutcome {
    pub status: String,
    pub due_at_local: Option<String>,
}
pub struct ScheduleTicket(Receiver<Result<Option<SchedulePage>, HostError>>);
impl ScheduleTicket {
    pub fn poll(&self) -> Option<Result<Option<SchedulePage>, HostError>> {
        match self.0.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}
impl OrdinaryCodeActor {
    pub fn read_schedules(&self, request: ScheduleRead) -> Result<ScheduleTicket, HostError> {
        if !musebench_core::protocol::valid_identifier(&request.project_id)
            || request.selection.is_empty()
            || request.selection.len() > 200
        {
            return Err(HostError::Rejected);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::SchedulesRead(request, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(ScheduleTicket(rx))
    }
}
fn safe(value: &str, max: usize) -> bool {
    value.len() <= max && !value.chars().any(|c| c.is_control())
}
impl Lane {
    pub(super) fn read_schedules(
        &mut self,
        request: ScheduleRead,
        deadline: Instant,
    ) -> Result<Option<SchedulePage>, HostError> {
        if self.late_work.is_some()
            || self.shutting_down
            || self
                .last_revision
                .is_some_and(|revision| revision > request.revision)
        {
            return Ok(None);
        }
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let request_id = format!("ordinary-schedules-{}", self.sequence);
        let before = self.last_revision;
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":"ordinary-schedules-read","generation":self.generation,"requestId":request_id,"params":request}),
        )?);
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = self.receive(deadline)?;
        if raw["protocol"] != 1
            || raw["kind"] != "ordinary-schedules-response"
            || raw["generation"] != self.generation
            || raw["requestId"] != request_id
            || raw.as_object().is_none_or(|v| v.len() != 5)
        {
            return Err(HostError::UnknownOutcome);
        }
        if raw.get("error").is_some() || self.last_revision != before {
            return Ok(None);
        }
        if serde_json::to_vec(&raw["result"])
            .map_err(|_| HostError::UnknownOutcome)?
            .len()
            > 65536
        {
            return Err(HostError::UnknownOutcome);
        }
        let page: SchedulePage =
            serde_json::from_value(raw["result"].clone()).map_err(|_| HostError::UnknownOutcome)?;
        if !page.read_only
            || page.project_id != request.project_id
            || page.selection != request.selection
            || page.revision != request.revision
            || page.schedule_revision == 0
            || page.schedule_revision > 9007199254740991
            || !safe(&page.timezone, 128)
            || page.rows.len() > 50
            || page.withheld > 50
            || page.rows.len() as u64 + page.withheld > 50
            || page.rows.iter().any(|r| {
                !safe(&r.title, 400)
                    || (r.interval_minutes != 0 && !(15..=43200).contains(&r.interval_minutes))
                    || !(1..=100).contains(&r.max_runs)
                    || r.attempts > 100
                    || !matches!(
                        r.status.as_str(),
                        "enabled" | "paused" | "starting" | "running" | "waiting"
                    )
                    || r.next_at_local.as_ref().is_some_and(|s| !safe(s, 256))
                    || r.recent.len() > 3
                    || r.recent.iter().any(|o| {
                        !matches!(
                            o.status.as_str(),
                            "completed"
                                | "failed"
                                | "stopped"
                                | "uncertain"
                                | "timed-out"
                                | "skipped"
                        ) || o.due_at_local.as_ref().is_some_and(|s| !safe(s, 256))
                    })
            })
        {
            return Err(HostError::UnknownOutcome);
        }
        Ok(Some(page))
    }
}
