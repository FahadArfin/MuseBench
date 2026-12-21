use super::*;
use crate::process::InteractiveMspSession;
use super::super::recent_context as model;

/// An exact, selected saved-session review; it carries no independent write authority.
#[derive(Clone)]
pub struct SavedRecentContextReview {
    session: String,
    opening: String,
    epoch: u64,
    raw: Value,
    section: Option<String>,
    expired: bool,
}
impl SavedRecentContextReview {
    pub fn staged(&self) -> bool { !self.raw["stagedDigest"].is_null() }
    pub fn auto_prepare(&self) -> bool { self.raw["autoPrepare"] == true }
    pub fn count(&self) -> usize { self.raw["count"].as_u64().filter(|n| matches!(*n, 2 | 4 | 8)).unwrap_or(4) as usize }
    pub fn section(&self) -> Option<&str> { self.section.as_deref() }
    pub fn expired(&self) -> bool { self.expired }
}

#[derive(Clone, Copy)]
pub enum SavedRecentContextChange {
    Prepare(usize),
    Stage,
    Remove,
    AutoPrepare(bool),
}

fn read_recent_app(db: &Connection) -> Result<Value> {
    let raw: String = db.query_row(
        "SELECT json FROM app WHERE id=1 AND length(CAST(json AS BLOB))<=?1",
        [MEMBERS_LIMIT], |r| r.get(0),
    ).optional()?.ok_or(Stale)?;
    serde_json::from_str(&raw).map_err(|_| Unsupported)
}

#[cfg(test)]
mod recent_app_limit_tests {
    use super::*;

    #[test]
    fn recent_owner_rejects_oversized_and_malformed_app_json() {
        let db = Connection::open_in_memory().unwrap();
        db.execute("CREATE TABLE app(id INTEGER PRIMARY KEY, json TEXT)", []).unwrap();
        db.execute("INSERT INTO app VALUES(1, ?1)", [r#"{"activeProject":{"id":"p"}}"#]).unwrap();
        assert_eq!(read_recent_app(&db).unwrap()["activeProject"]["id"], "p");
        db.execute("UPDATE app SET json=?1", ["not json"]).unwrap();
        let oversized = " ".repeat(MEMBERS_LIMIT as usize + 1);
        assert!(read_recent_app(&db).is_err());
        db.execute("UPDATE app SET json=?1", [&oversized]).unwrap();
        assert!(read_recent_app(&db).is_err());
    }
}
impl OrdinaryMspSession {
    fn recent_owner(&self, peer: &InteractiveMspSession, deadline: Instant) -> Result<()> {
        self.assert_current(deadline)?;
        let opened = peer.opened();
        if self.needs_recovery() || peer.terminal().is_some() || !opened.verified_binding()
            || opened.command_id != self.opening_command || opened.session_id != self.id
            || opened.project != self.source.project || opened.task != self.source.task {
            return Err(Stale);
        }
        self.source.read_owned(deadline, |db| {

            let app = read_recent_app(db)?;
            if app["activeProject"]["id"] != self.source.project || app["task"]["id"] != self.source.task {
                return Err(Stale);
            }
            Ok(())
        })?;
        Ok(())
    }

    pub fn review_recent_context(&self, peer: &InteractiveMspSession, deadline: Instant) -> Result<SavedRecentContextReview> {
        self.recent_owner(peer, deadline)?;
        let task = self.task_record()?;
        if task["mode"] != "muse" || task["archived"] == true { return Err(Unsupported); }
        let raw = match task.get("recentContext") {
            None | Some(Value::Null) => json!({"count":4,"autoPrepare":false,"prepared":null,"stagedDigest":null}),
            Some(v) if v.is_object() => v.clone(),
            _ => return Err(Unsupported),
        };
        let prepared = &raw["prepared"];
        let valid = !prepared.is_null() && model::validate(&task, &self.id, prepared).is_ok();
        let section = valid.then(|| prepared["section"].as_str().map(str::to_owned)).flatten();
        Ok(SavedRecentContextReview {
            session:self.id.clone(), opening:self.opening_command.clone(), epoch:self.source.epoch,
            expired:!prepared.is_null() && !valid, raw, section,
        })
    }

    pub fn change_recent_context(&mut self, peer: &InteractiveMspSession, review: &SavedRecentContextReview,
        change: SavedRecentContextChange, deadline: Instant) -> Result<()> {
        self.recent_owner(peer, deadline)?;
        let current = self.review_recent_context(peer, deadline)?;
        if review.session != self.id || review.opening != self.opening_command
            || review.epoch != self.source.epoch || review.raw != current.raw { return Err(Stale); }
        let session = self.id.clone();
        let project = self.source.project.clone();
        let task_id = self.source.task.clone();
        self.source.edit_with_app(deadline, |_, task, app| {
            if app["activeProject"]["id"] != project || app["task"]["id"] != task_id
                || task["mode"] != "muse" || task["archived"] == true { return Err(Stale); }
            let mut recent = if task["recentContext"].is_null() {
                json!({"count":4,"autoPrepare":false,"prepared":null,"stagedDigest":null})
            } else { task["recentContext"].clone() };
            if recent != review.raw || !recent.is_object() { return Err(Stale); }
            match change {
                SavedRecentContextChange::Prepare(count) => {
                    if !recent["stagedDigest"].is_null() { return Err(Stale); }
                    let capsule = model::prepare(task, &session, count)?;
                    recent["count"] = json!(count);
                    recent["prepared"] = capsule;
                }
                SavedRecentContextChange::Stage => {
                    recent["prepared"] = model::normalized(task, &session, &recent["prepared"])?;
                    recent["stagedDigest"] = recent["prepared"]["digest"].clone();
                }
                SavedRecentContextChange::Remove => recent["stagedDigest"] = Value::Null,
                SavedRecentContextChange::AutoPrepare(enabled) => recent["autoPrepare"] = json!(enabled),
            }
            task["recentContext"] = recent;
            Ok(())
        }, |_| Ok(()))
    }
}

/// A disconnected, exclusive review for clearing an old staged capsule or
/// disabling its preference when the original session cannot be resumed.
pub struct SavedOfflineRecentContext {
    source: Source,
    _slot: File,
    before: Value,
    section: Option<String>,
    uncertain: bool,
}
fn offline_section(source: &Source, before: &Value) -> Option<String> {
    let task: Value = serde_json::from_str(&source.basis.task).ok()?;
    let session = source.basis.prior.as_ref()?.id.as_str();
    model::validate(&task, session, &before["prepared"]).ok()?;
    before["prepared"]["section"].as_str().map(str::to_owned)
}
impl SavedOfflineRecentContext {
    pub fn open(profile: Arc<OrdinaryProfile>, project: &str, task: &str, deadline: Instant) -> Result<Self> {
        let mut source = Source::load(profile, project, task, deadline)?;
        let slot = session_slot(&source.roots, true)?;
        source.attach_chat(deadline)?;
        source.current(deadline)?;
        if source.pending()?.is_some() { return Err(Unknown); }
        let record: Value = serde_json::from_str(&source.basis.task).map_err(|_| Unsupported)?;
        if record["mode"] != "muse" || record["archived"] == true { return Err(Unsupported); }
        let before = record["recentContext"].clone();
        if !before.is_null() && !before.is_object() { return Err(Unsupported); }
        let section = offline_section(&source, &before);
        Ok(Self { source, _slot:slot, before, section, uncertain:false })
    }
    pub fn staged(&self) -> bool { !self.before["stagedDigest"].is_null() }
    pub fn auto_prepare(&self) -> bool { self.before["autoPrepare"] == true }
    pub fn section(&self) -> Option<&str> { self.section.as_deref() }
    pub fn has_saved_session(&self) -> bool { self.source.basis.prior.is_some() }
    pub fn change(&mut self, change: SavedRecentContextChange, deadline: Instant) -> Result<()> {
        if self.uncertain { return Err(Unknown); }
        let before = self.before.clone();
        let project = self.source.project.clone();
        let task_id = self.source.task.clone();
        let session = self.source.basis.prior.as_ref().map(|p| p.id.clone());
        let result = self.source.edit_with_app(deadline, |_, task, app| {
            if app["activeProject"]["id"] != project || app["task"]["id"] != task_id
                || task["recentContext"] != before { return Err(Stale); }
            let mut recent = if before.is_null() {
                json!({"count":4,"autoPrepare":false,"prepared":null,"stagedDigest":null})
            } else if before.is_object() { before.clone() } else { return Err(Unsupported); };
            match change {
                SavedRecentContextChange::Prepare(count) => {
                    if !recent["stagedDigest"].is_null() { return Err(Stale); }
                    let capsule = model::prepare(task, session.as_deref().ok_or(Unsupported)?, count)?;
                    recent["count"] = json!(count);
                    recent["prepared"] = capsule;
                }
                SavedRecentContextChange::Stage => {
                    recent["prepared"] = model::normalized(task, session.as_deref().ok_or(Unsupported)?, &recent["prepared"])?;
                    recent["stagedDigest"] = recent["prepared"]["digest"].clone();
                }
                SavedRecentContextChange::Remove => recent["stagedDigest"] = Value::Null,
                SavedRecentContextChange::AutoPrepare(enabled) => recent["autoPrepare"] = json!(enabled),
            }
            task["recentContext"] = recent;
            Ok(())
        }, |_| Ok(()));
        if matches!(result, Err(Unknown)) { self.uncertain = true; }
        result?;
        self.uncertain = true;
        self.before = serde_json::from_str::<Value>(&self.source.basis.task).map_err(|_| Unknown)?["recentContext"].clone();
        self.section = offline_section(&self.source, &self.before);
        self.uncertain = false;
        Ok(())
    }
    pub fn clear(&mut self, staged: bool, automatic: bool, deadline: Instant) -> Result<()> {
        if self.uncertain { return Err(Unknown); }
        if !staged && !automatic { return Err(Unsupported); }
        let before = self.before.clone();
        let project = self.source.project.clone();
        let task_id = self.source.task.clone();
        let result = self.source.edit_with_app(deadline, |_, task, app| {
            if app["activeProject"]["id"] != project || app["task"]["id"] != task_id
                || task["recentContext"] != before || !task["recentContext"].is_object() { return Err(Stale); }
            if staged { task["recentContext"]["stagedDigest"] = Value::Null; }
            if automatic { task["recentContext"]["autoPrepare"] = json!(false); }
            Ok(())
        }, |_| Ok(()));
        if matches!(result, Err(Unknown)) { self.uncertain = true; }
        result?;
        self.uncertain = true;
        self.before = serde_json::from_str::<Value>(&self.source.basis.task).map_err(|_| Unknown)?["recentContext"].clone();
        self.section = offline_section(&self.source, &self.before);
        self.uncertain = false;
        Ok(())
    }
}

#[cfg(test)]
pub(crate) fn fixture(profile: Arc<OrdinaryProfile>, project: &str, task: &str) {
    use crate::process::InteractiveMspEvent;
    let until = || Instant::now() + Duration::from_secs(7);
    let admission = OrdinaryMspReview::load(profile, project, task, until()).unwrap().prepare(until()).unwrap();
    let opening = admission.command_id().to_owned();
    crate::process::with_inert_interactive(project, task, "compaction", &opening, |peer| {
        let mut saved = admission.confirm(peer.opened(), until()).unwrap();
        let end = until();
        let target = loop {
            assert!(Instant::now() < end, "no compaction observation");
            if let Some(InteractiveMspEvent::Compaction(event)) = peer.try_event() {
                saved.observe_compaction(peer, &event, until()).unwrap();
                if event.view().eligible { break event; }
            }
            std::thread::sleep(Duration::from_millis(12));
        };
        super::public_compaction::fixture(&mut saved, peer, &target, "compacted");
        let first = saved.review_recent_context(peer, until()).unwrap();
        saved.change_recent_context(peer, &first, SavedRecentContextChange::Prepare(2), until()).unwrap();
        assert!(saved.change_recent_context(peer, &first, SavedRecentContextChange::Stage, until()).is_err());
        let prepared = saved.review_recent_context(peer, until()).unwrap();
        assert!(prepared.section().is_some());
        saved.change_recent_context(peer, &prepared, SavedRecentContextChange::Stage, until()).unwrap();
        let included = saved.review_recent_context(peer, until()).unwrap();
        assert!(included.staged());
        saved.change_recent_context(peer, &included, SavedRecentContextChange::AutoPrepare(true), until()).unwrap();
        saved.stop_compaction(until()).unwrap();
    });
}

#[cfg(test)]
pub(crate) fn queue_fixture(profile: Arc<OrdinaryProfile>, project: &str, task: &str) {
    use crate::process::InteractiveMspEvent;
    let until = || Instant::now() + Duration::from_secs(7);
    let admission = OrdinaryMspReview::load(profile, project, task, until()).unwrap().prepare(until()).unwrap();
    let opening = admission.command_id().to_owned();
    crate::process::with_inert_interactive(project, task, "compaction", &opening, |peer| {
        let mut saved = admission.confirm(peer.opened(), until()).unwrap();
        let end = until();
        let target = loop {
            assert!(Instant::now() < end, "no compaction observation");
            if let Some(InteractiveMspEvent::Compaction(event)) = peer.try_event() {
                saved.observe_compaction(peer, &event, until()).unwrap();
                if event.view().eligible { break event; }
            }
            std::thread::sleep(Duration::from_millis(12));
        };
        super::public_compaction::fixture(&mut saved, peer, &target, "compacted");
        let review = saved.review_recent_context(peer, until()).unwrap();
        saved.change_recent_context(peer, &review, SavedRecentContextChange::Prepare(2), until()).unwrap();
        let review = saved.review_recent_context(peer, until()).unwrap();
        saved.change_recent_context(peer, &review, SavedRecentContextChange::Stage, until()).unwrap();
        let queue = saved.review_primary_queue_add(peer, until()).unwrap();
        assert!(queue.includes_recent());
        let recent = saved.review_recent_context(peer, until()).unwrap();
        saved.change_recent_context(peer, &recent, SavedRecentContextChange::AutoPrepare(true), until()).unwrap();
        assert!(saved.enqueue_primary_draft(peer, queue, until()).is_err());
        let queue = saved.review_primary_queue_add(peer, until()).unwrap();
        saved.enqueue_primary_draft(peer, queue, until()).unwrap();
        saved.stop_compaction(until()).unwrap();
    });
}
