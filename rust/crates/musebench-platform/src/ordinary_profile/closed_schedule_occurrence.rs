use super::*;

// Observe overlapping due times while the process is actually awake. Publish
// them with settlement so they do not invalidate the running child's database fence.
pub(super) struct Overlaps {
    next: std::sync::atomic::AtomicI64,
    step: i64,
    paused: Arc<std::sync::atomic::AtomicBool>,
    observed: std::sync::Mutex<Vec<(i64, i64)>>,
}
impl Overlaps {
    pub(super) fn new(
        next: Option<i64>,
        interval: u32,
        paused: Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        Self {
            next: std::sync::atomic::AtomicI64::new(next.unwrap_or(0)),
            step: i64::from(interval) * 60_000,
            paused,
            observed: std::sync::Mutex::new(Vec::new()),
        }
    }
    fn observe(&self, now: i64) {
        let due = self.next.load(Ordering::Acquire);
        if due == 0 || self.step <= 0 || now < due || self.paused.load(Ordering::Acquire) {
            return;
        }
        // A busy observer retries on the next tick without advancing the deadline.
        let Ok(mut observed) = self.observed.try_lock() else {
            return;
        };
        if self.next.load(Ordering::Acquire) != due || self.paused.load(Ordering::Acquire) {
            return;
        }
        // Do the coalescing math in a wider type: persisted dates and clock
        // readings can span more than i64::MAX milliseconds. An unrepresentable
        // next deadline disables observation instead of wrapping or repeating.
        let due_wide = i128::from(due);
        let step = i128::from(self.step);
        let next_wide = due_wide + ((i128::from(now) - due_wide) / step + 1) * step;
        let next = i64::try_from(next_wide).unwrap_or(0);
        // The largest supported run budget is 45 minutes and the smallest interval is 15.
        if observed.len() < 3 {
            observed.push((due, now));
        }
        self.next.store(next, Ordering::Release);
    }
    pub(super) fn observations(&self) -> Result<Vec<(i64, i64)>> {
        self.observed.lock().map(|v| v.clone()).map_err(|_| Unknown)
    }
}

#[cfg(test)]
#[test]
fn scheduled_overlaps_coalesce_sleep_and_respect_pause() {
    use std::sync::atomic::AtomicBool;
    let paused = Arc::new(AtomicBool::new(false));
    let start = 1_000;
    let step = 15 * 60_000;
    let clock = Overlaps::new(Some(start), 15, paused.clone());
    clock.observe(start - 1);
    clock.observe(start);
    clock.observe(start);
    clock.observe(start + step * 2 + 45);
    paused.store(true, Ordering::Release);
    clock.observe(start + step * 3);
    assert_eq!(
        clock.observations().unwrap(),
        [(start, start), (start + step, start + step * 2 + 45)]
    );
}

#[cfg(test)]
#[test]
fn scheduled_overlap_clock_arithmetic_does_not_wrap() {
    use std::sync::atomic::AtomicBool;
    let clock = Overlaps::new(Some(i64::MIN), 15, Arc::new(AtomicBool::new(false)));
    clock.observe(i64::MAX - 1);
    assert_eq!(clock.observations().unwrap(), [(i64::MIN, i64::MAX - 1)]);
    assert_eq!(clock.next.load(Ordering::Acquire), 0);
    clock.observe(i64::MAX);
    assert_eq!(clock.observations().unwrap().len(), 1);
}

#[derive(Clone)]
pub struct SavedScheduleOccurrence {
    pub(super) page: Arc<OrdinarySavedSchedules>,
    pub(super) index: usize,
    pub(super) run: String,
    pub(super) due: String,
    pub(super) deadline_ms: i64,
    pub(super) overlaps: Arc<Overlaps>,
}
fn stored(db: &Connection, id: &str) -> Result<(String, Value)> {
    let raw: String = db
        .query_row(
            "SELECT json FROM code_schedules WHERE id=?1 AND length(CAST(json AS BLOB))<=262144",
            [id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(Stale)?;
    let value = serde_json::from_str(&raw).map_err(|_| Unsupported)?;
    Ok((raw, value))
}
pub(super) fn current_row(
    page: &OrdinarySavedSchedules,
    index: usize,
    db: &Connection,
) -> Result<(String, Value)> {
    current_schema(db)?;
    let row = page.rows.get(index).ok_or(Stale)?;
    let (raw, v) = stored(db, &row.id)?;
    let folder = folder_identity(&page.roots, &page.workspace, &page.root)?;
    let qualified:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM projects p JOIN app a ON a.id=1 WHERE p.id=?1 AND length(CAST(p.json AS BLOB))<=524288
        AND length(CAST(a.json AS BLOB))<=?3 AND p.id=json_extract(p.json,'$.id') AND json_extract(p.json,'$.root')=?2
        AND 1=(SELECT count(*) FROM json_each(a.json,'$.projects') e WHERE json_extract(e.value,'$.id')=p.id AND json(e.value)=json(p.json)))",params![page.project,page.root,MEMBERS_LIMIT],|r|r.get(0))?;
    if !qualified
        || v["id"] != row.id
        || v["root"] != page.root
        || !folder.matches(&v["rootIdentity"])
        || v["spec"] != serde_json::to_value(&row.spec).map_err(|_| Unsupported)?
    {
        return Err(Stale);
    }
    Ok((raw, v))
}
pub(super) fn millis(db: &Connection, date: &str) -> Result<i64> {
    Ok(db.query_row("SELECT CAST(strftime('%s',?1) AS INTEGER)*1000 + CAST(substr(strftime('%f',?1),4,3) AS INTEGER)",[date],|r|r.get(0))?)
}
pub(super) fn iso(db: &Connection, ms: i64) -> Result<String> {
    Ok(db.query_row(
        "SELECT strftime('%Y-%m-%dT%H:%M:%fZ',?1/1000.0,'unixepoch')",
        [ms],
        |r| r.get(0),
    )?)
}
pub(super) fn update(db: &Connection, id: &str, old: &str, value: &Value) -> Result<String> {
    let new = value.to_string();
    if new.len() > 262144
        || db.execute(
            "UPDATE code_schedules SET json=?1 WHERE id=?2 AND json=?3",
            params![new, id, old],
        )? != 1
    {
        return Err(Stale);
    }
    Ok(new)
}

impl SavedScheduleOccurrence {
    pub(crate) fn observe_time(&self, now: i64) {
        if now < self.deadline_ms {
            self.overlaps.observe(now);
        }
    }
    pub fn id(&self) -> &str {
        &self.page.rows[self.index].id
    }
    pub fn run_id(&self) -> &str {
        &self.run
    }
    pub fn project_id(&self) -> &str {
        &self.page.project
    }
    pub fn root(&self) -> &str {
        &self.page.root
    }
    pub fn spec(&self) -> &ScheduleSpec {
        &self.page.rows[self.index].spec
    }
    pub fn profile(&self) -> Arc<OrdinaryProfile> {
        self.page.roots.profile.clone()
    }
    pub fn deadline_ms(&self) -> i64 {
        self.deadline_ms
    }
    pub(crate) fn deadline(&self) -> Instant {
        let remaining = std::time::UNIX_EPOCH
            .checked_add(Duration::from_millis(self.deadline_ms.max(0) as u64))
            .and_then(|until| until.duration_since(std::time::SystemTime::now()).ok())
            .unwrap_or_default();
        Instant::now() + remaining.min(Duration::from_secs(45 * 60))
    }
    pub(crate) fn verify(&self, db: &Connection, task: Option<&str>) -> Result<()> {
        if millis(db, "now")? >= self.deadline_ms {
            return Err(Stale);
        }
        self.verify_owner(db, task)
    }
    // Writing the terminal receipt after stopping still requires the same child and occurrence.
    pub(crate) fn verify_owner(&self, db: &Connection, task: Option<&str>) -> Result<()> {
        let (_, v) = current_row(&self.page, self.index, db)?;
        let a = &v["active"];
        if a["id"] != self.run
            || a["dueAt"] != self.due
            || a["spec"] != v["spec"]
            || a["deadlineAt"] != self.deadline_ms
            || a["taskId"] != json!(task)
            || !matches!(a["status"].as_str(), Some("starting" | "running"))
        {
            return Err(Stale);
        }
        Ok(())
    }
    pub(crate) fn attach(&self, db: &Connection, task: &str) -> Result<()> {
        if !valid_id(task) {
            return Err(Unsupported);
        }
        self.verify(db, None)?;
        let (old, mut v) = stored(db, self.id())?;
        v["active"]["taskId"] = json!(task);
        update(db, self.id(), &old, &v).map(|_| ())
    }
    pub(crate) fn running(&self, db: &Connection, task: &str) -> Result<()> {
        self.verify(db, Some(task))?;
        let (old, mut v) = stored(db, self.id())?;
        if v["active"]["status"] == "running" {
            return Ok(());
        }
        v["active"]["status"] = json!("running");
        update(db, self.id(), &old, &v).map(|_| ())
    }
}

#[cfg(test)]
#[test]
fn scheduled_overlap_retries_after_observer_contention() {
    use std::sync::atomic::AtomicBool;
    let clock = Overlaps::new(Some(1000), 15, Arc::new(AtomicBool::new(false)));
    let held = clock.observed.lock().unwrap();
    clock.observe(1000);
    assert_eq!(clock.next.load(Ordering::Acquire), 1000);
    drop(held);
    clock.observe(1001);
    assert_eq!(clock.observations().unwrap(), [(1000, 1001)]);
}
