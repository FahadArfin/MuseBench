//! Retained native Code UI half of prepared-ui-local code-idle120.
//!
//! This owner cannot launch, authenticate a source receipt, release a lease, or
//! accept a comparison. The original source owner, whole-wrapper ledger, phase
//! publication, collector and positive close remain mandatory integration joins.
//! In particular a qualified history observation does not prove zero streams.

use super::*;
use crate::continuation_measurement_code::{CodeInputClock, CodeStartupProof};
use crate::continuation_measurement_contract::{PhaseSource, ValidatedMeasurementPlan, digest};

#[path = "idle_window.rs"]
mod idle_window;
use idle_window::IdleWindow;

struct RetainedIdleView {
    generation: String,
    selection_epoch: u64,
    code_revision: u64,
    composer: Entity<FullDraftComposer>,
    draft_revision: u64,
    rows: Vec<Arc<MessageModel>>,
    history: crate::host_service::MeasurementHistorySnapshot,
    history_paint: u64,
    composer_layout: u64,
    loaded_ids_sha256: String,
    loaded_content_sha256: String,
}

/// No deserialization or caller-supplied readiness facts. Holding this value
/// retains the real Code entity; failure never requests its destruction/close.
pub(crate) struct IdleCodeViewOwner {
    view: Entity<CodeContextView>,
    plan: ValidatedMeasurementPlan,
    clock: CodeInputClock,
    attached_ms: u64,
    startup: Option<CodeStartupProof>,
    retained: Option<RetainedIdleView>,
    phase: Option<IdleWindow>,
    failure: Option<&'static str>,
}

impl IdleCodeViewOwner {
    /// Call after the existing real selection/history preparation has settled.
    /// Attaches the existing actual-input observer to this exact validated plan.
    pub(crate) fn attach(
        plan: ValidatedMeasurementPlan,
        view: Entity<CodeContextView>,
        clock: CodeInputClock,
        cx: &mut App,
    ) -> Result<Self, MeasurementError> {
        if plan.profile_id() != "code-idle120"
            || plan.duration_ms() != 120000
            || plan.phase_source() != PhaseSource::PreparedLocal
            || !plan.actions().is_empty()
            || plan.bucket_count() != 0
        {
            return Err(MeasurementError(
                "not the full prepared-local Code idle plan",
            ));
        }
        view.update(cx, |v, cx| {
            v.measurement_attach_startup(plan.clone(), clock.clone(), cx)
        })?;
        Self::adopt_attached(plan, view, clock, cx)
    }
    /// Called only by the same shell startup route after it attached this plan.
    pub(crate) fn adopt_attached(
        plan: ValidatedMeasurementPlan,
        view: Entity<CodeContextView>,
        clock: CodeInputClock,
        cx: &App,
    ) -> Result<Self, MeasurementError> {
        if plan.profile_id() != "code-idle120"
            || plan.duration_ms() != 120000
            || plan.phase_source() != PhaseSource::PreparedLocal
            || !plan.actions().is_empty()
            || plan.bucket_count() != 0
            || view
                .read(cx)
                .measurement_startup
                .as_ref()
                .is_none_or(|r| r.plan_sha256 != plan.plan_sha256())
        {
            return Err(MeasurementError("idle attached plan mismatch"));
        }
        let attached_ms = clock.elapsed_ms();
        Ok(Self {
            view,
            plan,
            clock,
            attached_ms,
            startup: None,
            retained: None,
            phase: None,
            failure: None,
        })
    }

    fn reject<T>(&mut self, reason: &'static str) -> Result<T, MeasurementError> {
        let first = *self.failure.get_or_insert(reason);
        if let Some(phase) = &mut self.phase {
            phase.fail(first);
        }
        Err(MeasurementError(first))
    }

    fn preparing(&mut self) -> Result<(), MeasurementError> {
        if let Some(reason) = self.failure {
            return Err(MeasurementError(reason));
        }
        if self.phase.is_some() {
            return self.reject("idle phase already started");
        }
        let now = self.clock.elapsed_ms();
        if now < self.attached_ms || now - self.attached_ms > 60000 {
            return self.reject("idle readiness deadline exceeded");
        }
        Ok(())
    }

    /// Arms only the existing physical-input observer. It injects no text/focus.
    pub(crate) fn arm_startup(
        &mut self,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<crate::continuation_measurement_ledger::InputRequest, MeasurementError> {
        self.preparing()?;
        match self
            .view
            .update(cx, |v, cx| v.measurement_arm_startup(window, cx))
        {
            Ok(request) => Ok(request),
            Err(error) => self.reject(error.0),
        }
    }

    /// Pending history, hydration, layout or draft persistence never starts time.
    /// The proof is consumed from the actual retained input observer, then kept
    /// through normal autosave; no fabricated revision bump or save suppression.
    pub(crate) fn try_prepare(
        &mut self,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<bool, MeasurementError> {
        self.preparing()?;
        if let (Some(retained), Some(proof)) = (&self.retained, &self.startup) {
            return if still_current(self.view.read(cx), retained, proof, window, cx, true) {
                Ok(true)
            } else {
                self.reject("prepared idle view changed")
            };
        }
        if self.startup.is_none() {
            match self
                .view
                .update(cx, |v, cx| v.measurement_take_startup_input(window, cx))
            {
                Ok(Some(proof)) => self.startup = Some(proof),
                Ok(None) => return Ok(false),
                Err(error) => return self.reject(error.0),
            }
        }
        let proof = self.startup.as_ref().unwrap();
        if proof.origin() != self.clock.origin() {
            return self.reject("idle startup clock mismatch");
        }
        let captured = self.view.update(cx, |v, cx| {
            if !v.measurement_prepare_history(cx)? {
                return Ok(None);
            }
            if !v
                .measurement_startup_proof_current(proof, cx)?
                .is_some_and(|c| c.matches(proof))
            {
                return Err(MeasurementError("idle startup continuity changed"));
            }
            capture(v, window, cx)
        });
        match captured {
            Ok(Some(retained)) => {
                let now = self.clock.elapsed_ms();
                if now < self.attached_ms || now - self.attached_ms > 60000 {
                    return self.reject("idle readiness deadline exceeded");
                }
                self.retained = Some(retained);
                Ok(true)
            }
            Ok(None) => Ok(false),
            Err(error) => self.reject(error.0),
        }
    }

    /// In-process observations for the original source owner join. Neither the
    /// hashes nor the H3 snapshot alone are zero-stream/lease authority. The
    /// caller must authenticate that source before starting its measured run.
    pub(crate) fn prepared_history(
        &self,
    ) -> Option<(&crate::host_service::MeasurementHistorySnapshot, &str, &str)> {
        if self.failure.is_some() {
            return None;
        }
        self.retained.as_ref().map(|r| {
            (
                &r.history,
                r.loaded_ids_sha256.as_str(),
                r.loaded_content_sha256.as_str(),
            )
        })
    }

    pub(crate) fn startup_proof(&self) -> Option<&CodeStartupProof> {
        if self.failure.is_some() {
            None
        } else {
            self.startup.as_ref()
        }
    }

    /// Starts only the UI observation interval, after an immediate real recheck.
    /// Kept separate from preparation so the caller can join the original source
    /// receipt without including that wait in the active window. No admission
    /// boolean can turn this method into execution/lease authority.
    pub(crate) fn start_ui_window(
        &mut self,
        window: &Window,
        cx: &App,
    ) -> Result<u64, MeasurementError> {
        self.preparing()?;
        let (Some(retained), Some(proof)) = (&self.retained, &self.startup) else {
            return self.reject("idle view not prepared");
        };
        if !still_current(self.view.read(cx), retained, proof, window, cx, true) {
            return self.reject("prepared idle view changed before start");
        }
        let now = self.clock.elapsed_ms();
        if now < self.attached_ms || now - self.attached_ms > 60000 {
            return self.reject("idle readiness deadline exceeded");
        }
        self.phase = Some(IdleWindow::new(now).map_err(MeasurementError)?);
        Ok(now)
    }

    /// Read-only observation of the retained UI. No forced redraw, phase action,
    /// history read, mutation or stream is started here. A pending ordinary H3
    /// refresh leaves this UI interval unavailable; it is not papered over.
    pub(crate) fn observe(&mut self, window: &Window, cx: &App) -> Result<bool, MeasurementError> {
        if let Some(reason) = self.failure {
            return Err(MeasurementError(reason));
        }
        let Some(phase) = &mut self.phase else {
            return self.reject("idle phase not started");
        };
        if phase.end_observation_ms.is_some() {
            return Ok(true);
        }
        let retained = self.retained.as_ref().unwrap();
        let current = still_current(
            self.view.read(cx),
            retained,
            self.startup.as_ref().unwrap(),
            window,
            cx,
            false,
        );
        match phase.observe(self.clock.elapsed_ms(), current) {
            Ok(complete) => Ok(complete),
            Err(reason) => self.reject(reason),
        }
    }

    /// Bounded diagnostic, deliberately not a source receipt or close permit.
    /// The tuple hashes are the source fixture's exact JSON tuple recipe.
    pub(crate) fn diagnostic(&self) -> serde_json::Value {
        let retained = self.retained.as_ref();
        let phase = self.phase.as_ref();
        serde_json::json!({
            "scope":"retained-native-idle-ui-only", "runtimeAdmission":false,
            "comparisonAcceptance":false, "sourceZeroStreams":"unconfirmed",
            "sourceLeaseJoin":"pending", "collectorJoin":"pending", "closeOutcome":"pending",
            "planSha256":self.plan.plan_sha256(), "preparationSha256":self.plan.preparation_sha256(),
            "viewId":format!("code-context-{}",self.view.entity_id()),
            "composerViewId":retained.map(|r|format!("code-composer-{}",r.composer.entity_id())),
            "selectionEpoch":retained.map(|r|r.selection_epoch),
            "generation":retained.map(|r|&r.generation),
            "failure":self.failure,
            "activeWindowDurationMs":120000,
            "originMs":phase.map(|p|p.start_ms),
            "endObservationElapsedMs":phase.and_then(|p|p.end_observation_ms.map(|end|end-p.start_ms)),
            "maximumObservationGapMs":phase.map(|p|p.maximum_gap_ms),
            "observations":phase.map(|p|p.observations),
            "observationLimit":2048, "maximumAllowedGapMs":5000,
            "observationScope":"sampled-retained-model-and-local-layout-not-continuous-display",
            "loadedIdsSha256":retained.map(|r|&r.loaded_ids_sha256),
            "loadedContentSha256":retained.map(|r|&r.loaded_content_sha256),
            "historySourceOwnerId":retained.map(|r|&r.history.source_owner_id),
            "historySourceGeneration":retained.map(|r|&r.history.source_generation),
            "historyLeaseId":retained.map(|r|&r.history.lease_id),
            "historyBarrier":retained.map(|r|r.history.barrier),
            "historyPaintSerial":retained.map(|r|r.history_paint),
            "composerLayoutEpoch":retained.map(|r|r.composer_layout),
        })
    }
}

fn settled(v: &CodeContextView, window: &Window, cx: &App) -> bool {
    window.is_visible()
        && window.is_window_active()
        && v.tab == "history"
        && v.close_request.is_none()
        && !v.state.is_closing()
        && !v.state.has_unknown()
        && v.service.is_ready()
        && v.service.pending_count() == 0
        && v.meta.is_empty()
        && v.draft_due.is_empty()
        && !v.refresh_needed
        && !v.history_refresh_needed
        && v.measurement_draft.is_none()
        && v.measurement_save.is_none()
        && v.measurement_select.is_none()
        && v.measurement_history.is_none()
        && v.measurement_history_return.is_none()
        && !v.measurement_history_guard_failed
        && v.measurement_history_refresh.is_none()
        && v.measurement_history_checked == Some(v.measurement_history_generation)
        && v.measurement_preparation_final_generation == Some(v.measurement_history_generation)
        && v.target().is_some_and(|t| {
            t.project_id == "fixture-project-history"
                && t.task_id.as_deref() == Some("fixture-history")
        })
        && v.cache.active_task_id() == Some("fixture-history")
        && v.composer().is_some_and(|entity| {
            let c = entity.read(cx);
            let input = c.input.read(cx);
            c.model.shelf.is_some()
                && !c.closing
                && c.error.is_none()
                && !c.model.is_pending()
                && !c.model.is_unknown()
                && !c.model.is_dirty()
                && !c.has_unsaved_buffer(cx)
                && c.model.generation == v.state.generation
                && c.measurement_layout_epoch() > 0
                && input.is_editable()
                && input.focus_handle(cx).is_focused(window)
        })
}

fn capture(
    v: &CodeContextView,
    window: &Window,
    cx: &App,
) -> Result<Option<RetainedIdleView>, MeasurementError> {
    if !settled(v, window, cx) {
        return Ok(None);
    }
    let Some(history) = v.measurement_history_snapshot()? else {
        return Ok(None);
    };
    if !history
        .code_revision
        .is_some_and(|r| r >= v.state.revision.0)
    {
        return Ok(None);
    }
    let Some((paint_view, paint_source, serial)) = &v.measurement_activity_history else {
        return Ok(None);
    };
    let owner = v.measurement_owner(false)?;
    if *serial == 0 || *paint_view != owner.view || *paint_source != owner.source_id {
        return Ok(None);
    }
    let chat = v
        .cache
        .active()
        .ok_or(MeasurementError("idle history absent"))?;
    if chat.total != 10000 || chat.messages.len() != 600 {
        return Err(MeasurementError("idle history window mismatch"));
    }
    let mut bytes = 0usize;
    for (index, row) in chat.messages.iter().enumerate() {
        if row.key.task_id != "fixture-history"
            || row.key.message_id != format!("message-{:05}", 9400 + index)
            || row.preview.id != row.key.message_id
            || row.preview.capture_truncated
            || row
                .body
                .as_ref()
                .is_some_and(|b| b.next_cursor.is_some() || b.capture_truncated)
            || row.preview.preview_incomplete && row.body.is_none()
        {
            return Err(MeasurementError(
                "idle history identity or hydration mismatch",
            ));
        }
        bytes = bytes
            .checked_add(row.text().len())
            .ok_or(MeasurementError("idle body byte overflow"))?;
        if bytes > 8 * 1024 * 1024 {
            return Err(MeasurementError("idle body byte bound"));
        }
    }
    let ids: Vec<_> = chat.messages.iter().map(|m| &m.key.message_id).collect();
    let rows: Vec<_> = chat
        .messages
        .iter()
        .map(|m| (&m.key.message_id, &m.preview.role, &m.preview.at, m.text()))
        .collect();
    let composer = v
        .composer()
        .ok_or(MeasurementError("idle composer absent"))?;
    let c = composer.read(cx);
    Ok(Some(RetainedIdleView {
        generation: v.state.generation.clone(),
        selection_epoch: v.state.selection_epoch,
        code_revision: v.state.revision.0,
        draft_revision: c.model.draft.expected_draft_revision.0,
        composer_layout: c.measurement_layout_epoch(),
        composer: composer.clone(),
        rows: chat.messages.clone(),
        history,
        history_paint: *serial,
        loaded_ids_sha256: digest(
            &serde_json::to_vec(&ids).map_err(|_| MeasurementError("idle ids encoding"))?,
        ),
        loaded_content_sha256: digest(
            &serde_json::to_vec(&rows).map_err(|_| MeasurementError("idle body encoding"))?,
        ),
    }))
}

fn still_current(
    v: &CodeContextView,
    retained: &RetainedIdleView,
    proof: &CodeStartupProof,
    window: &Window,
    cx: &App,
    check_history: bool,
) -> bool {
    if !settled(v, window, cx)
        || v.state.generation != retained.generation
        || v.state.selection_epoch != retained.selection_epoch
        || v.state.revision.0 != retained.code_revision
        || !v
            .measurement_startup_proof_current(proof, cx)
            .ok()
            .flatten()
            .is_some_and(|c| c.matches(proof))
        || check_history
            && !v
                .measurement_history_snapshot()
                .ok()
                .flatten()
                .is_some_and(|s| {
                    CodeContextView::measurement_same_history_source(&retained.history, &s)
                        && s.code_revision.is_some_and(|r| r >= v.state.revision.0)
                })
    {
        return false;
    }
    let Some(chat) = v.cache.active() else {
        return false;
    };
    let Some(composer) = v.composer() else {
        return false;
    };
    chat.total == 10000
        && chat.messages.len() == 600
        && chat
            .messages
            .iter()
            .zip(&retained.rows)
            .all(|(a, b)| Arc::ptr_eq(a, b))
        && composer.entity_id() == retained.composer.entity_id()
        && composer.read(cx).model.draft.expected_draft_revision.0 == retained.draft_revision
        && composer.read(cx).measurement_layout_epoch() >= retained.composer_layout
        && v.measurement_select_paint >= retained.history_paint
}
