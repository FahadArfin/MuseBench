//! Idle-only scheduling on the existing shell, Code entity and retained host.
use super::*;
impl ContinuationShell {
    pub(super) fn measurement_idle_tick(
        &mut self,
        now: std::time::Instant,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let Some(root) = self.bindings.measurement_root.clone() else {
            return Ok(false);
        };
        let Some(owner) = root
            .try_borrow()
            .map_err(|_| "measurement root busy")?
            .retained()
        else {
            return Ok(false);
        };
        if !owner
            .try_borrow()
            .map_err(|_| "measurement owner busy")?
            .measurement_is_idle()
        {
            return Ok(false);
        }
        if self.measurement_failure_reason.is_some() {
            return Err("idle scheduler fenced".into());
        }
        if let Some(existing) = &self.measurement_owner {
            if !Rc::ptr_eq(existing, &owner) {
                return Err("idle owner changed".into());
            }
        } else {
            self.measurement_owner = Some(owner.clone());
        }
        if self.measurement_idle_stage == 0 {
            owner
                .try_borrow_mut()
                .map_err(|_| "measurement owner busy")?
                .check_startup(now)
                .map_err(str::to_owned)?;
            if !self.host.is_ready() {
                return Ok(true);
            }
            if self.route != "code" {
                self.route("code", window, cx).map_err(str::to_owned)?;
            }
            let Ok(workspace) = self.measurement_workspace() else {
                return Ok(true);
            };
            if !workspace.update(cx, |w, cx| w.measurement_show_chat(window, cx)) {
                return Ok(true);
            }
            self.measurement_idle_stage = 1;
        }
        if self.measurement_idle_stage == 1 {
            owner
                .try_borrow_mut()
                .map_err(|_| "measurement owner busy")?
                .check_startup(now)
                .map_err(str::to_owned)?;
            let Some(binding) = &self.measurement_mixed_startup else {
                return Ok(true);
            };
            if binding.request.is_none() {
                return Ok(true);
            }
            let chat = binding.chat.upgrade().ok_or("idle Chat retired")?;
            let workspace = self.measurement_workspace().map_err(str::to_owned)?;
            if binding
                .workspace
                .upgrade()
                .is_none_or(|w| w.entity_id() != workspace.entity_id())
                || workspace
                    .read(cx)
                    .measurement_chat()
                    .map_err(str::to_owned)?
                    .entity_id()
                    != chat.entity_id()
            {
                return Err("idle retained route changed".into());
            }
            if self.measurement_idle_view.is_none() {
                let (plan, started) = owner
                    .try_borrow_mut()
                    .map_err(|_| "measurement owner busy")?
                    .measurement_startup_configuration(now)
                    .map_err(str::to_owned)?;
                let leaf =
                    crate::code_context::measurement_idle::IdleCodeViewOwner::adopt_attached(
                        plan,
                        chat,
                        crate::continuation_measurement_code::CodeInputClock::from_origin(started),
                        cx,
                    )
                    .map_err(|e| e.to_string())?;
                let leaf = Rc::new(RefCell::new(leaf));
                owner
                    .try_borrow_mut()
                    .map_err(|_| "measurement owner busy")?
                    .retain_idle_view(leaf.clone())?;
                self.measurement_idle_view = Some(leaf);
            }
            let mut leaf = self
                .measurement_idle_view
                .as_ref()
                .unwrap()
                .try_borrow_mut()
                .map_err(|_| "idle view busy")?;
            if !leaf.try_prepare(window, cx).map_err(|e| e.to_string())? {
                return Ok(true);
            }
            owner
                .try_borrow_mut()
                .map_err(|_| "measurement owner busy")?
                .idle_ready(
                    std::time::Instant::now(),
                    leaf.startup_proof().ok_or("idle startup proof absent")?,
                    leaf.diagnostic(),
                )?;
            self.measurement_idle_stage = 2;
            return Ok(true);
        }
        if self.measurement_idle_stage == 2 {
            let leaf = self
                .measurement_idle_view
                .as_ref()
                .ok_or("idle view absent")?
                .try_borrow()
                .map_err(|_| "idle view busy")?;
            let (history, ids, content) = leaf.prepared_history().ok_or("idle history absent")?;
            let params = serde_json::json!({"target":{"projectId":history.project_id,"taskId":history.task_id},"expectedHistoryRevision":history.revision,
                "expectedCodeRevision":history.code_revision.ok_or("idle Code watermark absent")?.to_string(),"loadedIdsSha256":ids,"loadedContentSha256":content});
            if !owner
                .try_borrow_mut()
                .map_err(|_| "measurement owner busy")?
                .idle_source_start(now, &self.host, params)?
            {
                return Ok(true);
            }
            self.measurement_idle_stage = 3;
        }
        if self.measurement_idle_stage == 3 {
            let mut leaf = self
                .measurement_idle_view
                .as_ref()
                .ok_or("idle view absent")?
                .try_borrow_mut()
                .map_err(|_| "idle view busy")?;
            let origin = leaf
                .start_ui_window(window, cx)
                .map_err(|e| e.to_string())?;
            owner
                .try_borrow_mut()
                .map_err(|_| "measurement owner busy")?
                .idle_start_ui(origin, leaf.diagnostic())?;
            self.measurement_idle_stage = 4;
            return Ok(true);
        }
        if self.measurement_idle_stage == 4 {
            let binding = self
                .measurement_mixed_startup
                .as_ref()
                .ok_or("idle route absent")?;
            let workspace = self.measurement_workspace().map_err(str::to_owned)?;
            let chat = binding.chat.upgrade().ok_or("idle Chat retired")?;
            if binding
                .workspace
                .upgrade()
                .is_none_or(|w| w.entity_id() != workspace.entity_id())
                || workspace
                    .read(cx)
                    .measurement_chat()
                    .map_err(str::to_owned)?
                    .entity_id()
                    != chat.entity_id()
            {
                return Err("idle retained route changed".into());
            }
            let (complete, diagnostic) = {
                let mut leaf = self
                    .measurement_idle_view
                    .as_ref()
                    .ok_or("idle view absent")?
                    .try_borrow_mut()
                    .map_err(|_| "idle view busy")?;
                let complete = leaf.observe(window, cx).map_err(|e| e.to_string())?;
                (complete, leaf.diagnostic())
            };
            if complete
                && !chat
                    .update(cx, |chat, _| chat.retire_finished_history_guard())
                    .map_err(|e| e.to_string())?
            {
                return Ok(true);
            }
            if owner
                .try_borrow_mut()
                .map_err(|_| "measurement owner busy")?
                .idle_progress(std::time::Instant::now(), &self.host, diagnostic, complete)?
            {
                self.measurement_idle_stage = 5;
            }
        }
        if self.measurement_idle_stage == 5 {
            owner.try_borrow().map_err(|_| "measurement owner busy")?
                .idle_check_close_admission(std::time::Instant::now())?;
            self.measurement_idle_close_handoff(window, cx);
        }
        Ok(true)
    }
    // END/publication is not close admission. A conservative deferral must
    // remain retryable on this same shell/owner; only an admitted gate advances.
    pub(super) fn measurement_idle_close_handoff(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.measurement_idle_stage != 5 { return; }
        self.begin_close(window, cx);
        if self.closing.is_some() { self.measurement_idle_stage = 6; }
    }
}
