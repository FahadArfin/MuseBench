#[derive(Clone)]
pub(super) struct RestoredTarget {
    actor: Arc<()>,
    project: String,
    task: String,
    session: String,
    opening: String,
    root: String,
    handoff_until: Instant,
}

/// Observation from a previously running session. It never represents a new submission.
#[derive(Clone)]
pub struct InteractiveResumedUpdate {
    target: RestoredTarget,
    sequence: u64,
    status: &'static str,
    foreground: String,
    roots: Vec<String>,
    watch: bool,
    late: bool,
    waiting: bool,
    pub finish_notice: Option<&'static str>,
    reason: Option<String>,
    items: Vec<(String, String)>,
    tools:ObservedTools,
}
impl std::fmt::Debug for InteractiveResumedUpdate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InteractiveResumedUpdate")
            .field("status", &self.status)
            .field("sequence", &self.sequence)
            .finish_non_exhaustive()
    }
}
impl InteractiveResumedUpdate {
    pub fn sequence(&self) -> u64 {
        self.sequence
    }
    pub fn status(&self) -> &'static str {
        self.status
    }
    pub fn root_turn_id(&self) -> &str {
        &self.target.root
    }
    pub fn foreground_turn_id(&self) -> &str {
        &self.foreground
    }
    pub fn may_report_late(&self) -> bool {
        self.watch
    }
    pub fn follows_completed_turn(&self) -> bool {
        self.late
    }
    pub fn waiting_for_input(&self) -> bool {
        self.waiting
    }
    pub fn owned_turn_ids(&self) -> &[String] {
        &self.roots
    }
    pub fn reason(&self) -> Option<&str> {
        self.reason.as_deref()
    }
    /// Changes only when the projected tool activity for this root changes.
    pub fn tool_activity_version(&self)->u64 {self.tools.version}
    /// Only the existing bounded public projection, never raw tool arguments.
    pub fn visible_commands(&self) -> impl Iterator<Item = &Value> {
        self.tools.rows().filter(|row| row["title"] == "Run command")
    }
    pub fn activity_clipped(&self) -> bool { self.tools.truncated }
    pub(crate) fn tool_rows(&self)->impl Iterator<Item=&Value>{self.tools.rows()}
    pub(crate) fn tools_truncated(&self)->bool{self.tools.truncated}
    pub fn assistant_items(&self) -> &[(String, String)] {
        &self.items
    }
    pub(crate) fn matches(
        &self,
        peer: &InteractiveMspSession,
        project: &str,
        task: &str,
        session: &str,
        opening: &str,
    ) -> bool {
        peer.turn_owner().matches_actor(&self.target.actor)
            && peer.opened().verified_binding()
            && peer.opened().active_turn_id() == Some(self.target.root.as_str())
            && peer.opened().command_id == opening
            && self.target.opening == opening
            && self.target.project == project
            && self.target.task == task
            && self.target.session == session
    }
}
impl PrimaryTracker {
    pub(super) fn waiting_for_restore_confirmation(&self) -> bool {
        self.publication == 0
            && self
                .resumed
                .as_ref()
                .is_some_and(|r| Instant::now() < r.handoff_until)
    }
    pub(super) fn sync_resumed_pause(&mut self, waiting: bool) {
        if self.resumed.is_some() && !self.terminal && self.resumed_waiting != waiting {
            self.resumed_waiting = waiting;
            self.status = Some("running");
        }
    }
    pub(super) fn restored_active(
        &mut self,
        snapshot: &musebench_core::msp_restore::RestoredSession,
        shared: &Shared,
        project: &str,
        task: &str,
        session: &str,
        opening: &str,
        events: &EventSender,
    ) -> Result<(), ProcessError> {
        let Some(root) = &snapshot.active_turn else {
            return Ok(());
        };
        self.report.root(root);
        self.turns.insert(root.clone());
        self.events = Some(events.clone());
        self.resumed = Some(RestoredTarget {
            actor: shared.actor.clone(),
            project: project.into(),
            task: task.into(),
            session: session.into(),
            opening: opening.into(),
            root: root.clone(),
            handoff_until: Instant::now() + std::time::Duration::from_secs(10),
        });
        for item in &snapshot.tools { self.tools.observe(item,&self.report.owned); }
        for message in snapshot.messages.iter().filter(|m| &m.turn_id == root) {
            if self.items.iter().any(|item| item.id == message.id) || self.items.len() >= 150 {
                return Err(ProcessError::Rejected);
            }
            self.items.push(Item {
                id: message.id.clone(),
                text: message.text.clone(),
                revision: message.revision,
                complete: message.status == "completed",
                assistant: message.kind == "agentMessage",
            });
        }
        self.status = Some("running");
        Ok(())
    }
}
