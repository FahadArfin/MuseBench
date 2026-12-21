// A confirmed MSP peer stays bound to the same controller row and Windows workspace
// while another chat becomes selected. The shared transaction gate accounts for
// the app-wide database stamp. This second check protects the per-chat preimage.
use super::chat_leases::ChatLease;
use super::chat_transactions::{ChatTransaction, SavedChatNavigation, SavedNavigationBinding};

fn retained_projection(
    app: &Value,
    project: &Value,
    task: &Value,
    summary: &Value,
) -> Result<String> {
    let key = format!(
        "{}:{}",
        project["id"].as_str().ok_or(Stale)?,
        task["id"].as_str().ok_or(Stale)?
    );
    let mut fields = app.as_object().ok_or(Unsupported)?.clone();
    for selected in [
        "task",
        "tasks",
        "activeProject",
        "projects",
        "drafts",
        "runtime",
        "busy",
        "error",
    ] {
        fields.remove(selected);
    }
    Ok(digest(
        &json!([project, summary, app["drafts"].get(key), fields]).to_string(),
    ))
}

impl Basis {
    fn same_chat(&self, other: &Self) -> bool {
        self.task == other.task
            && self.projection == other.projection
            && self.root == other.root
            && self.prior == other.prior
            && self.retained == other.retained
            && self.unacknowledged == other.unacknowledged
    }
}

impl Source {
    fn acquire_chat(&self) -> Result<ChatLease> {
        ChatLease::acquire(
            &self.roots,
            self.workspace.clone(),
            &self.project,
            &self.task,
        )
    }

    fn attach_chat(&mut self, deadline: Instant) -> Result<()> {
        let lease = self.acquire_chat()?;
        self.transaction = Some(Arc::new(ChatTransaction::attach(
            &self.roots,
            lease,
            &self.basis.root,
            deadline,
        )?));
        Ok(())
    }

    fn read_owned<T>(
        &self,
        deadline: Instant,
        read: impl FnOnce(&Connection) -> Result<T>,
    ) -> Result<T> {
        self.transaction
            .as_ref()
            .ok_or(Stale)?
            .with_read(&self.roots, deadline, |owners| {
                self.checked_state(deadline, owners)?;
                let (file, _, _, value) = read_closed_db(&self.roots, deadline, read)?;
                if file != self.file {
                    return Err(Stale);
                }
                Ok(value)
            })
    }

    fn checked_state(
        &self,
        deadline: Instant,
        owners: &[SavedNavigationBinding],
    ) -> Result<(DatabaseStamp, u64, Basis)> {
        self.roots.check_project_workspace(&self.workspace)?;
        let (file, stamp, epoch, current) = read_closed_db(&self.roots, deadline, |db| {
            snapshot_for(db, &self.project, &self.task, self.kind, owners)
        })?;
        let matches = match self.kind {
            SessionKind::RetainedMsp | SessionKind::OpeningMsp | SessionKind::RestrictedExec => {
                self.basis.same_chat(&current)
            }
            _ => stamp == self.stamp && epoch == self.epoch && current == self.basis,
        };
        if file != self.file || !matches {
            return Err(Stale);
        }
        Ok((stamp, epoch, current))
    }

    fn current(&self, deadline: Instant) -> Result<()> {
        let read =
            |owners: &[SavedNavigationBinding]| self.checked_state(deadline, owners).map(|_| ());
        if let Some(tx) = &self.transaction {
            tx.with_read(&self.roots, deadline, read)
        } else if matches!(self.kind, SessionKind::RestrictedExec) {
            ChatTransaction::inspect_reviewed(
                &self.roots,
                self.file,
                &self.stamp,
                self.epoch,
                deadline,
                read,
            )
        } else if matches!(self.kind, SessionKind::Msp) {
            ChatTransaction::inspect(&self.roots, deadline, read)
        } else {
            read(&[])
        }
    }

    // Some older readers require a selected chat (notably native fork, which
    // selects its new child). Give them a current, conditional snapshot only
    // while their original selection still exists.
    fn selected_at(&self, deadline: Instant, owners: &[SavedNavigationBinding]) -> Result<Source> {
        let (stamp, epoch, basis) = self.checked_state(deadline, owners)?;
        let app: Value = serde_json::from_str(&basis.app).map_err(|_| Unsupported)?;
        if app["task"]["id"] != self.task || app["activeProject"]["id"] != self.project {
            return Err(Stale);
        }
        Ok(Self {
            kind: self.kind,
            roots: self.roots.clone(),
            workspace: self.workspace.clone(),
            project: self.project.clone(),
            task: self.task.clone(),
            file: self.file,
            stamp,
            epoch,
            basis,
            transaction: self.transaction.clone(),
        })
    }
}

impl OrdinaryMspSession {
    pub fn navigation_grant(
        &self,
        peer: &crate::process::InteractiveMspSession,
        deadline: Instant,
    ) -> Result<SavedChatNavigation> {
        retained_grant::current(self, peer, deadline).map_err(|_| Stale)?;
        if self.recovery {
            return Err(Unknown);
        }
        Ok(self.source.transaction.as_ref().ok_or(Stale)?.navigation())
    }
}

impl OrdinaryMspAdmission {
    // The process captures only a weak capability for this admission. A new
    // connection to the same saved session cannot inherit an older process's authority.
    pub(crate) fn confirmed_fence(&self) -> impl Fn(&str, Instant) -> bool + Send + Sync + 'static {
        let tx = self.source.transaction.as_ref().map(Arc::downgrade);
        let roots = self.source.roots.clone();
        let file = self.source.file;
        let workspace = self.source.workspace.clone();
        let project = self.source.project.clone();
        let task = self.source.task.clone();
        let root = self.source.basis.root.clone();
        move |session, deadline| {
            let Some(tx) = tx.as_ref().and_then(std::sync::Weak::upgrade) else {
                return false;
            };
            tx.with_read(&roots, deadline, |owners| {
                if !owners.iter().any(|o| {
                    o.project == project
                        && o.task == task
                        && o.root == root
                        && o.session_id.as_deref() == Some(session)
                }) {
                    return Err(Stale);
                }
                roots.check_project_workspace(&workspace)?;
                let (id, _, _, basis) = read_closed_db(&roots, deadline, |db| {
                    snapshot_for(db, &project, &task, SessionKind::RetainedMsp, owners)
                })?;
                if id != file
                    || basis.root != root
                    || basis.prior.as_ref().is_none_or(|v| v.id != session)
                {
                    return Err(Stale);
                }
                Ok(())
            })
            .is_ok()
        }
    }
}

// A different, actively owned project can finish a receipt while another
// exact peer is opening. A surviving intent without its live owner stays fenced.
fn allow_other_open(
    roots: &OrdinarySourceRoots,
    project: &str,
    task: &str,
    owners: &[SavedNavigationBinding],
) -> Result<()> {
    let Some(marker) = marker(roots, PENDING)? else {
        return Ok(());
    };
    let issued=roots.handles.msp_open_intent.try_lock().map_err(|_|Unknown)?.upgrade().ok_or(Unknown)?;
    if marker.id != issued.id || marker.bytes != issued.bytes { return Err(Unknown); }
    let intent: Intent = serde_json::from_slice(&marker.bytes).map_err(|_| Unknown)?;
    if intent.version != 2
        || intent.project == project
        || intent.task == task
        || !owners
            .iter()
            .any(|o| o.project == intent.project && o.task == intent.task && o.root == intent.root)
    {
        return Err(Unknown);
    }
    Ok(())
}

#[cfg(all(debug_assertions,feature="private-window-tests"))]
impl OrdinaryMspReview {
    pub(crate) fn matches_private_project_fixture(&self)->bool {
        let basis=&self.source.basis;
        let Ok(task)=serde_json::from_str::<Value>(&basis.task) else {return false;};
        basis.retained.is_empty() && basis.unacknowledged.is_none() && basis.prior.is_none()
            && task["title"]=="Review the onboarding flow" && task["mode"]=="muse"
    }
    pub(crate) fn matches_private_primary_fixture(&self)->bool {
        let basis=&self.source.basis;
        let Ok(task)=serde_json::from_str::<Value>(&basis.task) else {return false;};
        basis.retained.is_empty() && basis.unacknowledged.is_none()
            && basis.prior.as_ref().is_some_and(|link| link.id=="owned-parent" && link.seeded && link.status=="ready")
            && task["title"]=="Connected composer fixture" && task["mode"]=="muse"
    }
    pub(crate) fn matches_private_pending_fixture(&self)->bool {
        let src=&self.source.basis;
        let [turn]=src.retained.as_slice() else { return false; };
        let Ok(receipt)=serde_json::from_str::<Value>(&turn.receipt) else { return false; };
        src.prior.as_ref().is_some_and(|s|s.id=="owned-parent" && s.seeded && s.status=="needs-recovery")
            && turn.turn=="owned-turn" && turn.prompt=="75a32058-cd31-4679-9787-2cae4b0b835b"
            && receipt["revision"]=="r109-fixture" && receipt["promptHash"]=="synthetic" && receipt["phase"]=="settled"
    }
}
