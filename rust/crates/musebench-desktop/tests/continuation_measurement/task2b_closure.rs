// Real source import/deferred payloads. Faults below are explicitly injected
// after real transport delivery, never claimed to be provider/source behavior.
use super::*;
use crate::continuation_measurement_code::CodeSaveAttachment;
use std::collections::BTreeSet;

#[derive(Clone)]
struct ReadTrace {
    ticket: CodeTicket,
    serial: u64,
    parent: Option<CodeSaveReadParent>,
    snapshot_before: Option<String>,
}
#[derive(Clone)]
struct ChunkTrace {
    ticket: CodeTicket,
    original: CodeTicket,
    parent: Option<CodeSaveReadParent>,
    body_ref: String,
    hash: String,
    offset: u64,
    characters: u64,
    next: bool,
}
#[derive(Clone)]
struct Resolved {
    ticket: CodeTicket,
    result: CodeResult,
    parent: Option<CodeSaveReadParent>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RefreshCompletionFault {
    SourceFailure,
    ReportedError,
    MissingResult,
    WrongResult,
    StateApply,
}
impl RefreshCompletionFault {
    fn expected(self) -> &'static str {
        match self {
            Self::SourceFailure => "refresh source request failed",
            Self::ReportedError => "refresh source returned an error",
            Self::MissingResult | Self::WrongResult => "refresh snapshot missing or invalid",
            Self::StateApply => "refresh response state tracking failed",
        }
    }
}
#[derive(Default)]
pub(crate) struct ClosureGate {
    hold_original: Option<String>,
    hold_measured_shelf: bool,
    held: Vec<CodeEvent>,
    released: Vec<CodeEvent>,
    corrupt_shelf_offset: bool,
    corrupt_fired: bool,
    reject_content_original_method: Option<CodeMethod>,
    reject_fired: bool,
    fault_before: Option<serde_json::Value>,
    reject_refresh_snapshot: bool,
    refresh_refused_after_applied: bool,
    snapshots_admitted: Vec<CodeTicket>,
    snapshots_delivered: Vec<CodeTicket>,
    reject_snapshot_tracking: bool,
    tracking_fault_ticket: Option<CodeTicket>,
    tracking_fault_before: Option<serde_json::Value>,
    tracking_fault_source_pending: bool,
    tracking_fault_completed: bool,
    refresh_completion_fault: Option<RefreshCompletionFault>,
    refresh_completion_ticket: Option<CodeTicket>,
    refresh_completion_before: Option<serde_json::Value>,
    refresh_completion_valid_tracked: bool,
    refresh_completion_recovery: Option<CodeEvent>,
    held_service_snapshot: Option<String>,
    held_snapshot_ticket: Option<CodeTicket>,
    held_snapshot_invalidation: Option<musebench_core::protocol::Revision>,
    held_snapshot_source_revision: Option<musebench_core::protocol::Revision>,
    actual_invalidations: Vec<musebench_core::protocol::Revision>,
    actual_snapshot_revisions: Vec<musebench_core::protocol::Revision>,
    ack_tickets: Vec<CodeTicket>,
    ack_requests: Vec<(CodeTicket, musebench_core::protocol::Revision)>,
    acked: Vec<(CodeTicket, musebench_core::protocol::Revision)>,
    ack_max_pending: usize,
    hold_first_ack: bool,
    held_service_ack: Option<String>,
    reject_first_ack: bool,
    rejected_ack: Option<CodeTicket>,
    deferred: BTreeSet<String>,
    reads: Vec<ReadTrace>,
    chunks: Vec<ChunkTrace>,
    resolved: BTreeMap<String, Resolved>,
}
fn parent(meta: Option<&ReadMeta>) -> Option<CodeSaveReadParent> {
    match meta {
        Some(ReadMeta::Shelf(s)) => s.parent.clone(),
        _ => None,
    }
}
fn contains_ref(result: &CodeResult, generation: &str) -> bool {
    serde_json::to_value(result)
        .ok()
        .and_then(|v| CodeContentDocument::new(generation.into(), v).ok())
        .is_some_and(|mut d| d.next_reference().is_some())
}
impl CodeContextView {
    pub(in crate::code_context) fn closure_trace_ack_admission(
        &mut self,
        ticket: &CodeTicket,
        revision: Option<musebench_core::protocol::Revision>,
    ) {
        if let (Some(g), Some(revision)) = (&mut self.measurement_closure, revision) {
            assert_eq!(ticket.method, CodeMethod::StateAck);
            assert!(
                g.ack_requests.len() < 32,
                "bounded actual admitted ACK request metadata"
            );
            g.ack_requests.push((ticket.clone(), revision));
        }
    }
    pub(in crate::code_context) fn closure_refresh_diagnostic(
        &self,
        phase: &str,
        ticket: Option<&CodeTicket>,
        note: Option<&str>,
    ) {
        let Some(g) = &self.measurement_closure else {
            return;
        };
        let refresh = match &self.refresh {
            CodeRefresh::Idle | CodeRefresh::Blocked => None,
            CodeRefresh::Admitted { ticket, .. } => Some(ticket.id.as_str()),
        };
        eprintln!(
            "code-refresh {}",
            serde_json::json!({"phase":phase,"ticket":ticket.map(|t| &t.id),"note":note,
            "needed":self.refresh_needed,"refresh":refresh,"sourceRevision":self.state.revision.0,
            "snapshotRevision":self.state.snapshot.as_ref().map(|s|s.revision.0),
            "lastRead":g.reads.last().map(|r|serde_json::json!({"id":r.ticket.id,"serial":r.serial,"parent":r.parent.as_ref().map(|p|&p.ticket_id)})),
            "serials":self.shelf_serial,"draft":self.measurement_draft.as_ref().map(|m|m.persistence.task2b_diagnostic()),
            "save":self.measurement_save.as_ref().map(CodeSaveMeasurement::task2b_diagnostic)})
        );
    }
    pub(in crate::code_context) fn closure_held_service_snapshot(&self) -> Option<String> {
        self.measurement_closure.as_ref().and_then(|g| {
            assert!(
                g.held_service_snapshot.is_none() || g.held_service_ack.is_none(),
                "one exact service hold only"
            );
            g.held_service_snapshot
                .clone()
                .or_else(|| g.held_service_ack.clone())
        })
    }
    pub(in crate::code_context) fn closure_reject_snapshot_tracking(
        &mut self,
        ticket: &CodeTicket,
    ) -> bool {
        let Some(g) = &mut self.measurement_closure else {
            return false;
        };
        if !g.reject_snapshot_tracking
            || g.tracking_fault_ticket.is_some()
            || ticket.method != CodeMethod::CodeSnapshot
        {
            return false;
        }
        let applied = self
            .measurement_draft
            .as_ref()
            .and_then(|m| m.persistence.admission())
            .is_some_and(|a| {
                self.state.receipts.iter().any(|r| {
                    r.id == a.ticket.id
                        && r.method == CodeMethod::CodeDraftSave
                        && r.outcome == ReceiptOutcome::Applied
                        && same_target(&r.target, &a.ticket.target)
                })
            });
        if !applied {
            return false;
        }
        assert!(
            !self.state.contains_pending(&ticket.id),
            "fault is before actual owner tracking"
        );
        g.tracking_fault_source_pending = self.service.pending_tickets().any(|t| {
            t.id == ticket.id
                && t.generation == ticket.generation
                && t.method == ticket.method
                && t.selection_epoch == ticket.selection_epoch
                && same_target(&t.target, &ticket.target)
        });
        g.tracking_fault_before = self
            .measurement_draft
            .as_ref()
            .map(|m| m.persistence.task2b_diagnostic());
        g.tracking_fault_ticket = Some(ticket.clone());
        true // Explicit bookkeeping refusal after actual unique service admission.
    }
    pub(in crate::code_context) fn closure_trace_send(
        &mut self,
        ticket: &CodeTicket,
        meta: Option<&ReadMeta>,
    ) {
        let Some(g) = &mut self.measurement_closure else {
            return;
        };
        if ticket.method == CodeMethod::StateAck {
            assert!(
                g.ack_tickets.len() < 32,
                "bounded actual acknowledgment admission trace"
            );
            g.ack_tickets.push(ticket.clone());
            g.ack_max_pending = g.ack_max_pending.max(
                self.service
                    .pending_tickets()
                    .filter(|t| t.method == CodeMethod::StateAck)
                    .count(),
            );
            if g.hold_first_ack && g.ack_tickets.len() == 1 {
                g.held_service_ack = Some(ticket.id.clone());
            }
        }
        if ticket.method == CodeMethod::CodeSnapshot {
            assert!(
                g.snapshots_admitted.len() < 16,
                "bounded actual snapshot admission trace"
            );
            g.snapshots_admitted.push(ticket.clone());
        }
        if let Some(ReadMeta::Shelf(s)) = meta {
            assert!(g.reads.len() < 64, "bounded closure read trace");
            g.reads.push(ReadTrace {
                ticket: ticket.clone(),
                serial: s.serial,
                parent: s.parent.clone(),
                snapshot_before: g.snapshots_delivered.last().map(|t| t.id.clone()),
            });
        }
        if ticket.method == CodeMethod::CodePromptsRead {
            self.closure_refresh_diagnostic("shelf-admitted", Some(ticket), None);
        }
    }
    pub(in crate::code_context) fn closure_reject_content_send(
        &mut self,
        method: CodeMethod,
        meta: Option<&ReadMeta>,
    ) -> bool {
        let Some(g) = &mut self.measurement_closure else {
            return false;
        };
        if method == CodeMethod::CodeSnapshot && g.reject_refresh_snapshot {
            let admitted = self
                .measurement_draft
                .as_ref()
                .and_then(|m| m.persistence.admission());
            g.refresh_refused_after_applied |= admitted.is_some_and(|a| {
                self.state.receipts.iter().any(|r| {
                    r.id == a.ticket.id
                        && r.method == CodeMethod::CodeDraftSave
                        && r.outcome == ReceiptOutcome::Applied
                        && same_target(&r.target, &a.ticket.target)
                })
            });
            return true; // Explicit actual owner admission refusal; no fake source response/ticket.
        }
        let Some(ReadMeta::Content(c)) = meta else {
            return false;
        };
        if !g.reject_fired
            && method == CodeMethod::MessageTextRead
            && g.reject_content_original_method == Some(c.ticket.method)
        {
            g.fault_before = self
                .measurement_draft
                .as_ref()
                .map(|m| m.persistence.task2b_diagnostic());
            g.reject_fired = true;
            return true; // Explicit owner-admission fault; no fake source reply.
        }
        false
    }
    pub(in crate::code_context) fn closure_gate_events(
        &mut self,
        events: Vec<CodeEvent>,
    ) -> Vec<CodeEvent> {
        let current_target = self.target();
        let Some(g) = &mut self.measurement_closure else {
            return events;
        };
        // Releases are exact retained events, delivered once through the same
        // normal state.apply/deliver path. They are not re-observed as new wire.
        let mut out = std::mem::take(&mut g.released);
        for mut event in events {
            if let CodeEvent::Invalidated {
                generation,
                revision,
            } = &event
            {
                if generation == &self.state.generation {
                    assert!(
                        g.actual_invalidations.len() < 64,
                        "bounded actual source invalidation trace"
                    );
                    g.actual_invalidations.push(*revision);
                }
                if generation == &self.state.generation
                    && g.held_service_snapshot.as_ref().is_some_and(|id| {
                        self.service
                            .pending_tickets()
                            .any(|t| t.id == *id && self.state.contains_pending(id))
                    })
                {
                    g.held_snapshot_invalidation = Some(*revision);
                }
            }
            if let CodeEvent::Completed {
                ticket,
                result: Ok(response),
            } = &event
            {
                if g.held_snapshot_ticket
                    .as_ref()
                    .is_some_and(|t| same_shelf_applied(t, ticket))
                {
                    if let Some(CodeResult::CodeSnapshot(CodeData::Inline(snapshot))) =
                        &response.result
                    {
                        g.held_snapshot_source_revision = Some(snapshot.revision);
                    }
                }
            }
            if let CodeEvent::Completed { ticket, result } = &mut event {
                if g.reject_first_ack
                    && g.rejected_ack.is_none()
                    && ticket.method == CodeMethod::StateAck
                    && matches!(result, Ok(response) if matches!(response.result, Some(CodeResult::StateAck(CodeData::Inline(_)))))
                {
                    g.rejected_ack = Some(ticket.clone());
                    *result = Err(CodeFailure::Stale); // Explicit post-transport stale ACK fault; not source behavior.
                }
            }
            let fault = match &event {
                CodeEvent::Completed {
                    ticket,
                    result: Ok(response),
                } if ticket.method == CodeMethod::CodeSnapshot
                    && g.refresh_completion_ticket.is_none()
                    && self
                        .measurement_draft
                        .as_ref()
                        .is_some_and(|m| m.persistence.waiting_read().is_some())
                    && matches!(
                        response.result,
                        Some(CodeResult::CodeSnapshot(CodeData::Inline(_)))
                    ) =>
                {
                    g.refresh_completion_fault
                }
                _ => None,
            };
            if let Some(fault) = fault {
                let original = event.clone();
                let CodeEvent::Completed { ticket, result } = &mut event else {
                    unreachable!();
                };
                let response = result.as_mut().unwrap();
                let Some(CodeResult::CodeSnapshot(CodeData::Inline(snapshot))) = &response.result
                else {
                    unreachable!();
                };
                g.refresh_completion_valid_tracked = self.state.contains_pending(&ticket.id)
                    && g.snapshots_admitted
                        .iter()
                        .any(|t| same_shelf_applied(t, ticket))
                    && response.error.is_none()
                    && response.request_id == ticket.id
                    && response.generation == ticket.generation
                    && response.method == ticket.method
                    && ticket.selection_epoch == self.state.selection_epoch
                    && snapshot.revision >= self.state.revision
                    && same_target(&snapshot.active, &current_target);
                g.refresh_completion_ticket = Some(ticket.clone());
                g.refresh_completion_before = self
                    .measurement_draft
                    .as_ref()
                    .map(|m| m.persistence.task2b_diagnostic());
                // Explicit post-transport fault to a real tracked response. Never
                // presented as source behavior, successful receipt or new wire.
                match fault {
                    RefreshCompletionFault::SourceFailure => *result = Err(CodeFailure::Rejected),
                    RefreshCompletionFault::ReportedError => {
                        response.result = None;
                        response.error = Some(CodeError {
                            code: CodeErrorCode::Unavailable,
                            message: "injected fixture refresh error".into(),
                        });
                    }
                    RefreshCompletionFault::MissingResult => response.result = None,
                    RefreshCompletionFault::WrongResult => {
                        response.result = Some(CodeResult::CodeProjectsPage(CodeData::Inline(
                            snapshot.projects.clone(),
                        )));
                    }
                    RefreshCompletionFault::StateApply => {
                        response.request_id.push_str("-injected-mismatch");
                        // The strict state correctly retains its actual pending
                        // ticket on malformed identity. Restore the unchanged
                        // real event once after observation, for cleanup only.
                        g.refresh_completion_recovery = Some(original);
                    }
                }
            }
            let mut hold = false;
            if let CodeEvent::Completed {
                ticket,
                result: Ok(response),
            } = &mut event
            {
                if g.tracking_fault_ticket
                    .as_ref()
                    .is_some_and(|t| t.id == ticket.id && t.generation == ticket.generation)
                    && matches!(
                        response.result,
                        Some(CodeResult::CodeSnapshot(CodeData::Inline(_)))
                    )
                {
                    g.tracking_fault_completed = true;
                }
                if let Some(result) = &response.result {
                    if contains_ref(result, &ticket.generation) {
                        assert!(g.deferred.len() < 64 || g.deferred.contains(&ticket.id));
                        g.deferred.insert(ticket.id.clone());
                    }
                }
                if let (
                    Some(ReadMeta::Content(c)),
                    Some(CodeResult::MessageTextRead(CodeData::Inline(CodeTextChunk::Content(
                        chunk,
                    )))),
                ) = (self.meta.get(&ticket.id), &mut response.result)
                {
                    let actual_parent = parent(c.meta.as_ref());
                    assert!(g.chunks.len() < 128, "bounded closure chunk trace");
                    g.chunks.push(ChunkTrace {
                        ticket: ticket.clone(),
                        original: c.ticket.clone(),
                        parent: actual_parent.clone(),
                        body_ref: chunk.body_ref.clone(),
                        hash: chunk.hash.clone(),
                        offset: chunk.offset,
                        characters: chunk.total_characters,
                        next: chunk.next_cursor.is_some(),
                    });
                    if g.corrupt_shelf_offset
                        && !g.corrupt_fired
                        && c.ticket.method == CodeMethod::CodePromptsRead
                        && actual_parent.is_some()
                    {
                        g.fault_before = self
                            .measurement_draft
                            .as_ref()
                            .map(|m| m.persistence.task2b_diagnostic());
                        chunk.offset = chunk.offset.saturating_add(1);
                        g.corrupt_fired = true; // One labeled post-transport fault.
                    }
                    if g.hold_measured_shelf
                        && c.ticket.method == CodeMethod::CodePromptsRead
                        && actual_parent.is_some()
                    {
                        g.hold_original = Some(c.ticket.id.clone());
                        g.hold_measured_shelf = false;
                    }
                    hold = g.hold_original.as_deref() == Some(c.ticket.id.as_str());
                }
            }
            if hold {
                assert!(g.held.len() < 4);
                g.held.push(event);
            } else {
                out.push(event);
            }
        }
        out
    }
    pub(in crate::code_context) fn closure_trace_resolved(
        &mut self,
        ticket: &CodeTicket,
        result: Option<&CodeResult>,
        meta: Option<&ReadMeta>,
    ) {
        let Some(result) = result else {
            return;
        };
        self.closure_refresh_diagnostic(
            "result-resolved",
            Some(ticket),
            Some(ticket.method.as_str()),
        );
        if let CodeResult::StateAck(CodeData::Inline(receipt)) = result {
            if let Some(g) = &mut self.measurement_closure {
                assert!(g.acked.len() < 32, "bounded actual ACK receipt trace");
                g.acked
                    .push((ticket.clone(), receipt.acknowledged_revision));
            }
            return;
        }
        if let CodeResult::CodeSnapshot(CodeData::Inline(snapshot)) = result {
            if let Some(g) = &mut self.measurement_closure {
                g.actual_snapshot_revisions.push(snapshot.revision);
                assert!(
                    g.snapshots_delivered.len() < 16,
                    "bounded actual snapshot delivery trace"
                );
                g.snapshots_delivered.push(ticket.clone());
            }
            return;
        }
        if !matches!(
            ticket.method,
            CodeMethod::CodeDraftSave | CodeMethod::CodePromptsRead
        ) || contains_ref(result, &ticket.generation)
        {
            return;
        }
        if let Some(g) = &mut self.measurement_closure {
            assert!(g.resolved.len() < 64 || g.resolved.contains_key(&ticket.id));
            g.resolved.insert(
                ticket.id.clone(),
                Resolved {
                    ticket: ticket.clone(),
                    result: result.clone(),
                    parent: parent(meta),
                },
            );
        }
    }
}
fn poll_until(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    reason: &str,
    done: impl Fn(&CodeContextView) -> bool,
) {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        cx.update(|window, cx| panel.update(cx, |p, cx| p.poll(window, cx)));
        if panel.read_with(cx, |p, _| done(p)) {
            return;
        }
        if Instant::now() >= until {
            panel.read_with(cx, |p, _| {
                p.closure_refresh_diagnostic("fixture-wait-timeout", None, Some(reason))
            });
        }
        assert!(
            Instant::now() < until,
            "actual closure source did not reach {reason}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn drain(cx: &mut VisualTestContext, panel: &Entity<CodeContextView>) {
    // A valid hydrated source whose ordinary model decoder fails is a feature
    // boundary here, not an invented invalid-payload setup timeout.
    poll_until(cx, panel, "actual requests drained", |p| {
        p.service.pending_count() == 0
            && p.state.pending_count() == 0
            && !p.refresh_needed
            && p.measurement_closure
                .as_ref()
                .is_none_or(|g| g.held.is_empty() && g.released.is_empty())
    });
}
fn release(cx: &mut VisualTestContext, panel: &Entity<CodeContextView>) {
    cx.update(|_, cx| {
        panel.update(cx, |p, _| {
            let g = p.measurement_closure.as_mut().unwrap();
            g.hold_original = None;
            g.released.append(&mut g.held);
        })
    });
}
fn imported_image(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    fixture: &std::path::Path,
    host: &crate::host_service::HostHandle,
) -> Box<dyn Fn()> {
    draw(cx);
    let keep = stage_native_platform(cx, panel, host, fixture, CodeAssetKind::Image);
    let admitted = cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.attach_image(cx);
            p.service
                .pending_tickets()
                .find(|t| t.method == CodeMethod::CodeImageImport)
                .expect("real fixture image must be admitted through its staged native capability")
                .id
                .clone()
        })
    });
    poll_view(cx, panel);
    let bytes = std::fs::read(fixture.join("platform.png")).unwrap();
    panel.read_with(cx, |p, cx| {
        assert!(p.state.receipts.iter().any(|r| r.id == admitted
            && r.method == CodeMethod::CodeImageImport
            && r.outcome == ReceiptOutcome::Applied));
        let composer = p.composer().unwrap();
        let c = composer.read(cx);
        assert_eq!(c.model.draft.images.len(), 1);
        let image = &c.model.draft.images[0];
        assert_eq!(image.id, digest(&bytes));
        assert_eq!(image.bytes, bytes.len() as u64);
        assert_eq!(image.name, "platform.png");
        assert!(image.annotation.is_none());
    });
    keep
}
fn annotate_imported(cx: &mut VisualTestContext, panel: &Entity<CodeContextView>) {
    cx.update(|_, cx| {
        panel.update(cx, |p, cx| {
            p.composer().unwrap().update(cx, |c, _| {
                let mut draft = c.model.draft.clone();
                let mut source = draft.images[0].clone();
                source.annotation = None;
                let points: Vec<_> = (0..500)
                    .map(|i| {
                        if i % 2 == 0 {
                            serde_json::json!({"x":0.1234567890123456,"y":0.8765432109876543})
                        } else {
                            serde_json::json!({"x":0.2345678901234567,"y":0.7654321098765432})
                        }
                    })
                    .collect();
                assert!(serde_json::to_vec(&points).unwrap().len() > 16384);
                let annotation = serde_json::json!({"source":source,"marks":[
            {"kind":"pen","color":"#3b82f6","points":points},
            {"kind":"comment","x":0.25,"y":0.5,"text":"Actual image café 漢字 🧭"}]});
                draft.images[0].annotation = Some(serde_json::from_value(annotation).unwrap());
                c.model.edit_payload(draft).unwrap(); // Fixture payload setup, no forged source IDs.
            })
        })
    });
}
fn source(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    ticket: CodeTicket,
    request: CodeDraftSaveParams,
) -> Source {
    panel.read_with(cx, |p, _| {
        let g = p.measurement_closure.as_ref().unwrap();
        let Some(CodeResult::CodeDraftSave(applied)) =
            g.resolved.get(&ticket.id).map(|v| &v.result)
        else {
            panic!("actual original Applied must finish deferred hydration");
        };
        assert!(matches!(applied.outcome, CodeOutcome::Applied));
        let read = g
            .resolved
            .values()
            .find(|r| {
                r.ticket.method == CodeMethod::CodePromptsRead
                    && r.parent.as_ref().is_some_and(|v| v.ticket_id == ticket.id)
            })
            .expect("actual new causal shelf must finish deferred hydration");
        let CodeResult::CodePromptsRead(CodeData::Inline(shelf)) = &read.result else {
            panic!("actual hydrated shelf type");
        };
        assert_eq!(text(&shelf.draft.as_ref().unwrap().text), request.text);
        assert!(g.deferred.contains(&ticket.id) && g.deferred.contains(&read.ticket.id));
        Source {
            ticket,
            request,
            applied: applied.clone(),
            shelf: shelf.clone(),
            reads: g
                .reads
                .iter()
                .map(|r| (r.ticket.id.clone(), (r.ticket.clone(), r.parent.clone())))
                .collect(),
        }
    })
}
fn assert_chunks(traces: &[ChunkTrace], original: &str) {
    let chunks: Vec<_> = traces
        .iter()
        .filter(|c| c.original.id == original)
        .collect();
    assert!(
        chunks.len() >= 3,
        "actual >16384-character original must use multiple real chunks"
    );
    assert_eq!(chunks[0].offset, 0);
    assert!(chunks.last().unwrap().characters > 16384);
    assert!(!chunks.last().unwrap().next);
    let mut previous = None;
    let mut ids = BTreeSet::new();
    for c in chunks {
        assert!(ids.insert(c.ticket.id.clone()));
        assert_ne!(c.ticket.id, original);
        assert_eq!(
            c.body_ref,
            traces
                .iter()
                .find(|v| v.original.id == original)
                .unwrap()
                .body_ref
        );
        assert_eq!(
            c.hash,
            traces
                .iter()
                .find(|v| v.original.id == original)
                .unwrap()
                .hash
        );
        if let Some(offset) = previous {
            assert!(c.offset > offset);
        }
        previous = Some(c.offset);
    }
}
fn setup(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    bootstrap: &mut CodeServiceHandle,
    fixture: &std::path::Path,
    host: &crate::host_service::HostHandle,
) -> ([Target; 5], Box<dyn Fn()>) {
    let targets = prepare(cx, panel, bootstrap, 0);
    let keep = imported_image(cx, panel, fixture, host);
    (targets, keep)
}

#[gpui_kit::test]
fn task2b_closure_actual_imported_image_multichunk_autosave_then_equal_save(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let (targets, _keep) = setup(cx, panel, bootstrap, fixture, host);
        annotate_imported(cx, panel);
        let (clock, action, baseline) = attach_and_arm(cx, panel, targets.clone(), 0, true);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure = Some(ClosureGate::default())
            })
        });
        let input = engine_input(cx, panel, &action, false);
        let (ticket, request) = wait_autosave(cx, panel);
        drain(cx, panel);
        let actual = source(cx, panel, ticket, request);
        draw(cx);
        let facts = take(cx, panel);
        let mut explicit = None;
        if matches!(&facts, Ok(Some(_))) {
            let save_action = plan().actions()[3].clone();
            clock.advance_for_test(save_action.at_ms - action.at_ms);
            let (ticket, baseline) = cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.measurement_attach_save(
                        CodeSaveAttachment {
                            plan: plan(),
                            owner: input.owner.clone(),
                            targets,
                            clock: clock.clone(),
                            origin_ms: 0,
                        },
                        cx,
                    )
                    .unwrap();
                    let c = p.composer().unwrap();
                    let baseline = c.read(cx).model.draft.expected_draft_revision.0;
                    let floor = c.read(cx).measurement_layout_epoch();
                    assert!(p.measurement_arm_save(&save_action, baseline, floor, window, cx)
                        .unwrap(), "measured save was not admitted");
                    let id = p.measurement_save_admission().unwrap().ticket;
                    (id, baseline)
                })
            });
            drain(cx, panel);
            draw(cx);
            let saved =
                cx.update(|_, cx| panel.update(cx, |p, cx| p.measurement_take_save_facts(cx)));
            explicit = Some((ticket, baseline, saved));
        }
        let traces = panel.read_with(cx, |p, _| {
            p.measurement_closure.as_ref().unwrap().chunks.clone()
        });
        captured = Some((action, input, baseline, actual, facts, explicit, traces));
    });
    let (action, input, baseline, actual, facts, explicit, traces) = captured.unwrap();
    assert_chunks(&traces, &actual.ticket.id);
    let facts = facts
        .expect("valid real annotated source must remain model-compatible")
        .expect("actual deferred autosave/shelf/container join missing");
    assert_chunks(&traces, &facts.persistence.read_ticket.id);
    assert_durable(&action, &input, baseline, &actual, &facts);
    let (ticket, baseline, saved) =
        explicit.expect("after actual autosave completion, execute the real explicit save");
    let saved = saved
        .unwrap()
        .expect("deferred explicit same-payload save must complete");
    assert_eq!(saved.admission.ticket.id, ticket.id);
    assert_eq!(saved.shelf.draft_revision.0, baseline);
    assert_chunks(&traces, &ticket.id);
    assert_chunks(&traces, &saved.read_ticket.id);
    assert_eq!(
        serde_json::to_value(&saved.admission.request.images).unwrap(),
        serde_json::to_value(&actual.request.images).unwrap()
    );
}

#[gpui_kit::test]
fn task2b_closure_old_hydrating_read_blocks_then_releases_new_child(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let (targets, _keep) = setup(cx, panel, bootstrap, fixture, host);
        // Valid ordinary long text supplies a genuinely deferred older shelf;
        // unlike point marks it is already supported by the ordinary decoder.
        cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.composer().unwrap().update(cx, |c, cx| {
                    c.input
                        .update(cx, |i, cx| i.set_value("漢".repeat(9000), window, cx));
                });
                p.save(window, cx);
            })
        });
        poll_view(cx, panel);
        annotate_imported(cx, panel);
        let (_, action, baseline) = attach_and_arm(cx, panel, targets, 0, true);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure = Some(ClosureGate::default())
            })
        });
        let input = engine_input(cx, panel, &action, false);
        let old = cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.read_shelf(p.target().unwrap());
                let id = p
                    .service
                    .pending_tickets()
                    .find(|t| t.method == CodeMethod::CodePromptsRead)
                    .unwrap()
                    .id
                    .clone();
                p.measurement_closure.as_mut().unwrap().hold_original = Some(id.clone());
                id
            })
        });
        let (ticket, request) = wait_autosave(cx, panel);
        poll_until(
            cx,
            panel,
            "fully Applied autosave waiting behind real old content",
            |p| {
                !p.measurement_closure.as_ref().unwrap().held.is_empty()
                    && p.measurement_draft
                        .as_ref()
                        .unwrap()
                        .persistence
                        .waiting_read()
                        .is_some()
            },
        );
        let premature = take(cx, panel).unwrap();
        let before_child = panel.read_with(cx, |p, _| {
            p.measurement_closure
                .as_ref()
                .unwrap()
                .reads
                .iter()
                .any(|r| r.parent.as_ref().is_some_and(|v| v.ticket_id == ticket.id))
        });
        release(cx, panel);
        drain(cx, panel);
        let actual = source(cx, panel, ticket, request);
        draw(cx);
        let facts = take(cx, panel);
        captured = Some((
            old,
            action,
            input,
            baseline,
            premature,
            before_child,
            actual,
            facts,
        ));
    });
    let (old, action, input, baseline, premature, before_child, actual, facts) = captured.unwrap();
    assert!(premature.is_none());
    assert!(
        !before_child,
        "old real content hydration must block new child admission"
    );
    let facts = facts
        .expect("old hydration may not discard the canonical buffer")
        .expect("new causal child must complete after old hydration");
    assert_ne!(facts.persistence.read_ticket.id, old);
    assert_durable(&action, &input, baseline, &actual, &facts);
}

#[gpui_kit::test]
fn task2b_closure_actual_post_read_superseding_serial_is_terminal(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let (targets, _keep) = setup(cx, panel, bootstrap, fixture, host);
        // Plain imported image isolates superseding serial from mark decoding.
        let (_, action, _) = attach_and_arm(cx, panel, targets, 0, true);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure = Some(ClosureGate::default())
            })
        });
        let _ = engine_input(cx, panel, &action, false);
        // Retain the actual active input fact, then process GPUI's real
        // deactivation callback before the source join. Source drainage may
        // schedule paints; none may qualify while this window is inactive.
        cx.deactivate_window();
        cx.cx.run_until_parked();
        cx.update(|window, _| assert!(!window.is_window_active()));
        let (ticket, _) = wait_autosave(cx, panel);
        drain(cx, panel);
        cx.update(|window, cx| {
            assert!(!window.is_window_active());
            window.refresh();
            window.draw(cx).clear(cx);
        });
        cx.cx.run_until_parked();
        let (child, no_paint) = panel.read_with(cx, |p, _| {
            let m = &p.measurement_draft.as_ref().unwrap().persistence;
            (
                m.paint_binding()
                    .expect("actual causal shelf delivery required")
                    .1,
                m.task2b_diagnostic()["layout"].is_null(),
            )
        });
        let prior = take(cx, panel);
        cx.update(|_, cx| panel.update(cx, |p, _| p.read_shelf(p.target().unwrap())));
        drain(cx, panel);
        let superseded = panel.read_with(cx, |p, _| {
            let g = p.measurement_closure.as_ref().unwrap();
            let original = g.reads.iter().find(|r| r.ticket.id == child).unwrap();
            g.reads.iter().any(|r| {
                r.serial > original.serial
                    && r.parent.is_none()
                    && g.resolved.contains_key(&r.ticket.id)
            })
        });
        draw(cx);
        let result = take(cx, panel);
        let again = take(cx, panel);
        captured = Some((ticket.id, no_paint, prior, superseded, result, again));
    });
    let (_, no_paint, prior, superseded, result, again) = captured.unwrap();
    assert!(prior
        .expect(
            "actual causal shelf must be pending and not already failed before superseding read"
        )
        .is_none());
    assert!(
        no_paint,
        "this case must supersede the read before a qualifying real paint"
    );
    assert!(
        superseded,
        "actual newer generic shelf serial/result required"
    );
    let error = result
        .err()
        .expect("RED: superseded causal read must be terminal, not completed by later paint")
        .0;
    assert_eq!(
        error, "save shelf serial superseded",
        "an unrelated failure cannot satisfy superseding-read rejection"
    );
    assert_eq!(again.err().map(|e| e.0), Some(error));
}

#[gpui_kit::test]
fn task2b_closure_injected_real_shelf_chunk_offset_fails_sticky(cx: &mut TestAppContext) {
    fault_case(cx, false);
}
#[gpui_kit::test]
fn task2b_closure_injected_actual_content_admission_refusal_fails_sticky(cx: &mut TestAppContext) {
    fault_case(cx, true);
}
fn fault_case(cx: &mut TestAppContext, refuse_send: bool) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let (targets, _keep) = setup(cx, panel, bootstrap, fixture, host);
        annotate_imported(cx, panel);
        let (_, action, _) = attach_and_arm(cx, panel, targets, 0, true);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure = Some(ClosureGate {
                    corrupt_shelf_offset: !refuse_send,
                    reject_content_original_method: refuse_send
                        .then_some(CodeMethod::CodeDraftSave),
                    ..Default::default()
                })
            })
        });
        let input = engine_input(cx, panel, &action, false);
        let (ticket, _) = wait_autosave(cx, panel);
        drain(cx, panel);
        let result = take(cx, panel);
        let again = take(cx, panel);
        let (fired, raw_deferred, buffer, fault_before) = panel.read_with(cx, |p, cx| {
            let g = p.measurement_closure.as_ref().unwrap();
            (
                if refuse_send {
                    g.reject_fired
                } else {
                    g.corrupt_fired
                },
                g.deferred.contains(&ticket.id),
                p.composer()
                    .unwrap()
                    .read(cx)
                    .input
                    .read(cx)
                    .value()
                    .to_string(),
                g.fault_before.clone(),
            )
        });
        captured = Some((
            ticket.id,
            input,
            fired,
            raw_deferred,
            buffer,
            fault_before,
            result,
            again,
        ));
    });
    let (ticket, input, fired, raw_deferred, buffer, fault_before, result, again) =
        captured.unwrap();
    assert!(
        fired && raw_deferred,
        "fault must occur on the actual deferred source producer path"
    );
    let before = fault_before.expect("capture actual leaf immediately before the injected fault");
    assert!(
        before["failure"].is_null(),
        "unrelated earlier failure cannot satisfy a content fault: {before}"
    );
    assert_eq!(
        before["save"].as_str(),
        Some(ticket.as_str()),
        "fault must follow the original real admission"
    );
    assert!(before["layout"].is_null());
    assert_eq!(before["taken"].as_bool(), Some(false));
    assert!(
        before["now"].as_u64().unwrap() <= before["arm"]["deadline"].as_u64().unwrap(),
        "fault must precede original expiry"
    );
    assert_eq!(
        digest(buffer.as_bytes()),
        input.text_sha256,
        "failed hydration must retain the user's actual buffer"
    );
    let error = result
        .err()
        .expect("actual injected hydration/admission failure must be terminal")
        .0;
    assert_eq!(
        error,
        if refuse_send {
            "save content request admission failed"
        } else {
            "save content hydration failed"
        },
        "an unrelated error cannot satisfy the content fault boundary"
    );
    assert_eq!(again.err().map(|e| e.0), Some(error));
}

#[gpui_kit::test]
fn task2b_closure_original_deadline_survives_held_actual_shelf_chunk(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let (targets, _keep) = setup(cx, panel, bootstrap, fixture, host);
        annotate_imported(cx, panel);
        let (clock, action, _) = attach_and_arm(cx, panel, targets, 0, true);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure = Some(ClosureGate {
                    hold_measured_shelf: true,
                    ..Default::default()
                })
            })
        });
        let _ = engine_input(cx, panel, &action, false);
        let (ticket, _) = wait_autosave(cx, panel);
        poll_until(cx, panel, "actual measured shelf chunk retained", |p| {
            !p.measurement_closure.as_ref().unwrap().held.is_empty()
        });
        let witnessed = panel.read_with(cx, |p, _| {
            p.measurement_closure
                .as_ref()
                .unwrap()
                .chunks
                .iter()
                .any(|c| {
                    c.original.method == CodeMethod::CodePromptsRead
                        && c.parent.as_ref().is_some_and(|v| v.ticket_id == ticket.id)
                })
        });
        let prior = take(cx, panel);
        let within_deadline = clock.elapsed_ms() <= action.deadline_ms;
        clock.advance_for_test(action.deadline_ms - action.at_ms + 1);
        let first = take(cx, panel).err().map(|e| e.0);
        release(cx, panel);
        drain(cx, panel);
        draw(cx);
        let late = take(cx, panel).err().map(|e| e.0);
        captured = Some((witnessed, prior, within_deadline, first, late));
    });
    let (witnessed, prior, within_deadline, first, late) = captured.unwrap();
    assert!(witnessed);
    assert!(prior
        .expect("held real causal shelf must be pending and not already failed before expiry")
        .is_none());
    assert!(
        within_deadline,
        "explicit advance must cross the unchanged original deadline"
    );
    let first =
        first.expect("deadline must become terminal while actual original shelf hydration waits");
    assert_eq!(
        first, "save deadline elapsed",
        "unrelated earlier errors cannot satisfy expiry"
    );
    assert_eq!(
        late,
        Some(first),
        "unchanged late actual chunk may not revive the measurement"
    );
}

#[gpui_kit::test]
fn task2b_closure_refresh_admission_refusal_keeps_child_queued_until_actual_snapshot(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let (targets, _keep) = setup(cx, panel, bootstrap, fixture, host);
        let (_, action, baseline) = attach_and_arm(cx, panel, targets, 0, true);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure = Some(ClosureGate {
                    reject_refresh_snapshot: true,
                    ..Default::default()
                })
            })
        });
        let input = engine_input(cx, panel, &action, false);
        let (ticket, request) = wait_autosave(cx, panel);
        poll_until(
            cx,
            panel,
            "actual refresh admission refused after real Applied",
            |p| {
                let g = p.measurement_closure.as_ref().unwrap();
                g.refresh_refused_after_applied && g.resolved.contains_key(&ticket.id)
            },
        );
        let premature_child = panel.read_with(cx, |p, _| {
            p.measurement_closure
                .as_ref()
                .unwrap()
                .reads
                .iter()
                .any(|r| {
                    r.parent
                        .as_ref()
                        .is_some_and(|parent| parent.ticket_id == ticket.id)
                })
        });
        let premature = take(cx, panel);
        let no_snapshot_before_release = panel.read_with(cx, |p, _| {
            p.measurement_closure
                .as_ref()
                .unwrap()
                .snapshots_admitted
                .is_empty()
        });
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure
                    .as_mut()
                    .unwrap()
                    .reject_refresh_snapshot = false
            })
        });
        drain(cx, panel);
        let actual = settle(cx, panel, ticket, request);
        draw(cx);
        let facts = take(cx, panel);
        let (snapshots, delivered, child_snapshot) = panel.read_with(cx, |p, _| {
            let g = p.measurement_closure.as_ref().unwrap();
            (
                g.snapshots_admitted.clone(),
                g.snapshots_delivered.clone(),
                g.reads
                    .iter()
                    .find(|r| {
                        r.parent
                            .as_ref()
                            .is_some_and(|parent| parent.ticket_id == actual.ticket.id)
                    })
                    .and_then(|r| r.snapshot_before.clone()),
            )
        });
        captured = Some((
            action,
            baseline,
            input,
            premature_child,
            premature,
            no_snapshot_before_release,
            actual,
            facts,
            snapshots,
            delivered,
            child_snapshot,
        ));
    });
    let (
        action,
        baseline,
        input,
        premature_child,
        premature,
        no_snapshot_before_release,
        actual,
        facts,
        snapshots,
        delivered,
        child_snapshot,
    ) = captured.unwrap();
    assert!(
        no_snapshot_before_release,
        "fault must really refuse all attempted refresh snapshot admissions"
    );
    assert!(
        !premature_child,
        "RED: failed required refresh admission must not admit the causal child"
    );
    assert!(premature
        .expect("queued child must retain a healthy original measurement")
        .is_none());
    let before = child_snapshot
        .expect("actual successfully admitted and delivered snapshot must precede child admission");
    assert!(snapshots
        .iter()
        .any(|t| t.id == before && t.method == CodeMethod::CodeSnapshot));
    assert!(delivered
        .iter()
        .any(|t| t.id == before && t.generation == actual.ticket.generation));
    let facts = facts
        .expect("normal real refresh recovery must retain original input and deadline")
        .expect("actual refreshed causal shelf and later qualified paint must complete");
    assert_durable(&action, &input, baseline, &actual, &facts);
}

#[gpui_kit::test]
fn task2b_closure_untracked_actual_refresh_cannot_release_child(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let (targets, _keep) = setup(cx, panel, bootstrap, fixture, host);
        let (_, action, _) = attach_and_arm(cx, panel, targets, 0, true);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure = Some(ClosureGate {
                    reject_snapshot_tracking: true,
                    ..Default::default()
                })
            })
        });
        let _input = engine_input(cx, panel, &action, false);
        let prior = take(cx, panel);
        let (save, _) = wait_autosave(cx, panel);
        poll_until(
            cx,
            panel,
            "real untracked snapshot completed after actual service admission",
            |p| {
                p.measurement_closure
                    .as_ref()
                    .unwrap()
                    .tracking_fault_completed
            },
        );
        drain(cx, panel);
        draw(cx);
        let result = take(cx, panel);
        let (fault, before, source_pending, completed, child, tracked_delivered) =
            panel.read_with(cx, |p, _| {
                let g = p.measurement_closure.as_ref().unwrap();
                let fault = g.tracking_fault_ticket.clone().unwrap();
                (
                    fault.clone(),
                    g.tracking_fault_before.clone().unwrap(),
                    g.tracking_fault_source_pending,
                    g.tracking_fault_completed,
                    g.reads.iter().any(|r| {
                        r.parent
                            .as_ref()
                            .is_some_and(|parent| parent.ticket_id == save.id)
                    }),
                    g.snapshots_delivered
                        .iter()
                        .any(|t| t.id == fault.id && t.generation == fault.generation),
                )
            });
        let late = take(cx, panel);
        captured = Some((
            prior,
            save,
            fault,
            before,
            source_pending,
            completed,
            child,
            tracked_delivered,
            result,
            late,
        ));
    });
    let (
        prior,
        save,
        fault,
        before,
        source_pending,
        completed,
        child,
        tracked_delivered,
        result,
        late,
    ) = captured.unwrap();
    assert!(prior
        .expect("real canonical input must be healthy before tracking fault")
        .is_none());
    assert!(
        source_pending && completed,
        "fault must follow real unique service admission and drain its actual response"
    );
    assert_eq!(fault.method, CodeMethod::CodeSnapshot);
    assert_eq!(fault.generation, save.generation);
    assert!(
        before["failure"].is_null() && before["applied"].is_object() && before["read"].is_null(),
        "actual Applied must precede fault, with healthy measurement and no causal child: {before}"
    );
    assert!(
        !tracked_delivered,
        "the refused tracking ticket cannot become an owner-delivered snapshot"
    );
    assert!(
        !child,
        "RED: untracked actual refresh ticket must not release the measured causal child"
    );
    let error = result
        .err()
        .expect("post-enqueue tracking failure must fail the original measurement closed")
        .0;
    assert_eq!(error, "refresh request tracking failed");
    assert_eq!(
        late.err().map(|e| e.0),
        Some(error),
        "late real source response cannot revive the failed measurement"
    );
}

fn refresh_completion_failure(cx: &mut TestAppContext, fault: RefreshCompletionFault) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let (targets, _keep) = setup(cx, panel, bootstrap, fixture, host);
        let (_, action, _) = attach_and_arm(cx, panel, targets, 0, true);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure = Some(ClosureGate {
                    refresh_completion_fault: Some(fault),
                    ..Default::default()
                })
            })
        });
        let _input = engine_input(cx, panel, &action, false);
        let prior = take(cx, panel);
        let (save, _) = wait_autosave(cx, panel);
        poll_until(
            cx,
            panel,
            "actual tracked required snapshot completion fault",
            |p| {
                p.measurement_closure
                    .as_ref()
                    .unwrap()
                    .refresh_completion_ticket
                    .is_some()
            },
        );
        let first = take(cx, panel);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                let g = p.measurement_closure.as_mut().unwrap();
                if let Some(actual) = g.refresh_completion_recovery.take() {
                    g.released.push(actual);
                }
            })
        });
        drain(cx, panel);
        draw(cx);
        let late = take(cx, panel);
        let (ticket, before, valid_tracked, child) = panel.read_with(cx, |p, _| {
            let g = p.measurement_closure.as_ref().unwrap();
            (
                g.refresh_completion_ticket.clone().unwrap(),
                g.refresh_completion_before.clone().unwrap(),
                g.refresh_completion_valid_tracked,
                g.reads.iter().any(|r| {
                    r.parent
                        .as_ref()
                        .is_some_and(|parent| parent.ticket_id == save.id)
                }),
            )
        });
        captured = Some((
            prior,
            save,
            ticket,
            before,
            valid_tracked,
            child,
            first,
            late,
        ));
    });
    let (prior, save, ticket, before, valid_tracked, child, first, late) = captured.unwrap();
    assert!(prior
        .expect("canonical input must be healthy before refresh completion fault")
        .is_none());
    assert!(
        valid_tracked,
        "fault must target a real tracked, otherwise valid current-owner snapshot: {fault:?}"
    );
    assert_eq!(ticket.method, CodeMethod::CodeSnapshot);
    assert_eq!(ticket.generation, save.generation);
    assert!(
        before["failure"].is_null() && before["applied"].is_object() && before["read"].is_null(),
        "real save Applied must precede healthy tracked refresh fault: {before}"
    );
    assert!(
        !child,
        "RED: failed tracked required refresh must not release measured causal child: {fault:?}"
    );
    assert_eq!(
        first.err().map(|e| e.0),
        Some(fault.expected()),
        "exact refresh failure must become terminal: {fault:?}"
    );
    assert_eq!(
        late.err().map(|e| e.0),
        Some(fault.expected()),
        "unchanged actual recovery/paint cannot revive failure: {fault:?}"
    );
}
#[gpui_kit::test]
fn task2b_closure_required_refresh_source_failure_is_terminal(cx: &mut TestAppContext) {
    refresh_completion_failure(cx, RefreshCompletionFault::SourceFailure);
}
#[gpui_kit::test]
fn task2b_closure_required_refresh_reported_error_is_terminal(cx: &mut TestAppContext) {
    refresh_completion_failure(cx, RefreshCompletionFault::ReportedError);
}
#[gpui_kit::test]
fn task2b_closure_required_refresh_missing_result_is_terminal(cx: &mut TestAppContext) {
    refresh_completion_failure(cx, RefreshCompletionFault::MissingResult);
}
#[gpui_kit::test]
fn task2b_closure_required_refresh_wrong_result_is_terminal(cx: &mut TestAppContext) {
    refresh_completion_failure(cx, RefreshCompletionFault::WrongResult);
}
#[gpui_kit::test]
fn task2b_closure_required_refresh_state_apply_failure_is_terminal(cx: &mut TestAppContext) {
    refresh_completion_failure(cx, RefreshCompletionFault::StateApply);
}

#[gpui_kit::test]
fn task2b_closure_preexisting_snapshot_cannot_fulfill_later_invalidation(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let (targets, _keep) = setup(cx, panel, bootstrap, fixture, host);
        let (_, action, baseline) = attach_and_arm(cx, panel, targets, 0, true);
        let old = cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure = Some(ClosureGate::default());
                let id = p
                    .send(
                        CodeOperation::CodeSnapshot(CodeSnapshotParams {}),
                        p.target(),
                        None,
                    )
                    .expect("independent real snapshot must be admitted before canonical edit");
                let ticket = p
                    .service
                    .pending_tickets()
                    .find(|t| t.id == id)
                    .unwrap()
                    .clone();
                assert!(p.state.contains_pending(&id));
                let g = p.measurement_closure.as_mut().unwrap();
                g.held_service_snapshot = Some(id);
                g.held_snapshot_ticket = Some(ticket.clone());
                ticket
            })
        });
        poll_until(
            cx,
            panel,
            "exact valid old snapshot materialized before canonical edit",
            |p| {
                host.completed_code_snapshot_for_test(&old.id).is_some()
                    && p.service
                        .pending_tickets()
                        .any(|t| same_shelf_applied(t, &old))
            },
        );
        let materialized = host.completed_code_snapshot_for_test(&old.id).unwrap();
        let ack = send_wait(
            bootstrap,
            CodeOperation::StateAck(StateAckParams {
                revision: materialized,
            }),
            None,
        );
        assert!(
            matches!(ack.result, Some(CodeResult::StateAck(CodeData::Inline(receipt))) if receipt.acknowledged_revision == materialized)
        );
        // Draft persistence advances its own revision but does not guarantee a
        // controller-state invalidation. Use a real separate local mutation.
        let before = snapshot(bootstrap);
        let target = before.active.unwrap();
        let changed = send_wait(
            bootstrap,
            CodeOperation::CodeTaskRename(CodeTaskRenameParams {
                target: target.clone(),
                expected: CodeProjectCreateParamsExpected {
                    selection: before.selection,
                },
                id: target.task_id.clone(),
                title: "Actual invalidation after held independent snapshot".into(),
            }),
            Some(target),
        );
        assert!(matches!(
            changed.result,
            Some(CodeResult::CodeTaskRename(MutationReceipt {
                outcome: CodeOutcome::Applied,
                ..
            }))
        ));
        let input = engine_input(cx, panel, &action, false);
        let (save, request) = wait_autosave(cx, panel);
        poll_until(cx, panel, "actual newer invalidation and Applied while independent snapshot stays service-pending", |p| {
            let g = p.measurement_closure.as_ref().unwrap();
            g.held_snapshot_invalidation.is_some() && g.resolved.contains_key(&save.id)
                && p.service.pending_tickets().any(|t| same_shelf_applied(t, &old)) && p.state.contains_pending(&old.id)
        });
        let (queued, only_old, before) = panel.read_with(cx, |p, _| {
            let g = p.measurement_closure.as_ref().unwrap();
            (
                p.refresh_needed,
                g.snapshots_admitted.len() == 1
                    && same_shelf_applied(&g.snapshots_admitted[0], &old),
                p.measurement_draft
                    .as_ref()
                    .unwrap()
                    .persistence
                    .task2b_diagnostic(),
            )
        });
        let prior = take(cx, panel);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure
                    .as_mut()
                    .unwrap()
                    .held_service_snapshot = None
            })
        });
        drain(cx, panel);
        draw(cx);
        let facts = take(cx, panel);
        let (invalidation, old_revision, newer_before_child) = panel.read_with(cx, |p, _| {
            let g = p.measurement_closure.as_ref().unwrap();
            let child = g.reads.iter().find(|r| {
                r.parent
                    .as_ref()
                    .is_some_and(|parent| parent.ticket_id == save.id)
            });
            let fresh = child
                .and_then(|r| r.snapshot_before.as_ref())
                .is_some_and(|id| {
                    id != &old.id
                        && g.snapshots_admitted.iter().any(|t| &t.id == id)
                        && g.snapshots_delivered
                            .iter()
                            .any(|t| &t.id == id && t.generation == save.generation)
                });
            (
                g.held_snapshot_invalidation.unwrap(),
                g.held_snapshot_source_revision.unwrap(),
                fresh,
            )
        });
        captured = Some((
            action,
            baseline,
            input,
            save,
            request,
            old,
            queued,
            only_old,
            before,
            prior,
            facts,
            invalidation,
            old_revision,
            newer_before_child,
        ));
    });
    let (
        action,
        baseline,
        input,
        save,
        request,
        old,
        queued,
        only_old,
        before,
        prior,
        facts,
        invalidation,
        old_revision,
        newer_before_child,
    ) = captured.unwrap();
    assert_eq!(old.method, CodeMethod::CodeSnapshot);
    assert!(
        invalidation > old_revision,
        "actual independent source snapshot must predate later real invalidation"
    );
    assert!(
        only_old,
        "a held actual pending request must not be duplicated"
    );
    assert!(
        before["failure"].is_null() && before["applied"].is_object() && before["read"].is_null()
    );
    assert!(prior
        .expect("older pending snapshot must retain healthy queued original measurement")
        .is_none());
    assert!(
        queued,
        "RED: preexisting independent snapshot cannot clear a later actual invalidation"
    );
    assert!(
        newer_before_child,
        "a new actually delivered refresh after old completion must precede measured child"
    );
    let facts = facts
        .expect("older unrelated snapshot rejection cannot fail required fresh refresh")
        .expect("fresh actual refresh, causal shelf and later real paint must complete");
    assert_eq!(facts.persistence.admission.ticket.id, save.id);
    assert_eq!(facts.persistence.admission.request.text, request.text);
    assert_eq!(facts.persistence.admission.baseline_revision, baseline);
    assert_eq!(facts.input.action_id, input.action_id);
    assert_eq!(facts.persistence.admission.deadline_ms, action.deadline_ms);
    assert_ne!(facts.persistence.read_ticket.id, old.id);
    assert!(facts.persistence.layout_epoch > facts.input.layout_epoch);
}

fn ack_fixture_start(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    bootstrap: &mut CodeServiceHandle,
    fixture: &std::path::Path,
    host: &crate::host_service::HostHandle,
    hold: bool,
    stale: bool,
) -> Box<dyn Fn()> {
    let (_, keep) = setup(cx, panel, bootstrap, fixture, host);
    let current = snapshot(bootstrap);
    let ack = send_wait(
        bootstrap,
        CodeOperation::StateAck(StateAckParams {
            revision: current.revision,
        }),
        None,
    );
    assert!(
        matches!(ack.result, Some(CodeResult::StateAck(CodeData::Inline(receipt))) if receipt.acknowledged_revision == current.revision)
    );
    poll_view(cx, panel);
    cx.update(|_, cx| {
        panel.update(cx, |p, _| {
            p.measurement_closure = Some(ClosureGate {
                hold_first_ack: hold,
                reject_first_ack: stale,
                ..Default::default()
            })
        })
    });
    keep
}
fn ack_source_change(
    bootstrap: &mut CodeServiceHandle,
    title: &str,
) -> musebench_core::protocol::Revision {
    let before = snapshot(bootstrap);
    let target = before.active.unwrap();
    let result = send_wait(
        bootstrap,
        CodeOperation::CodeTaskRename(CodeTaskRenameParams {
            target: target.clone(),
            expected: CodeProjectCreateParamsExpected {
                selection: before.selection,
            },
            id: target.task_id.clone(),
            title: title.into(),
        }),
        Some(target),
    );
    let Some(CodeResult::CodeTaskRename(receipt)) = result.result else {
        panic!("actual source rename receipt required");
    };
    assert!(matches!(receipt.outcome, CodeOutcome::Applied));
    receipt.state_revision
}
fn ack_poll_for(
    cx: &mut VisualTestContext,
    panel: &Entity<CodeContextView>,
    millis: u64,
    done: impl Fn(&CodeContextView) -> bool,
) -> bool {
    let until = Instant::now() + Duration::from_millis(millis);
    loop {
        cx.update(|window, cx| panel.update(cx, |p, cx| p.poll(window, cx)));
        if panel.read_with(cx, |p, _| done(p)) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
#[gpui_kit::test]
fn task2b_closure_state_ack_follows_actual_owner_delivery(cx: &mut TestAppContext) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let _keep = ack_fixture_start(cx, panel, bootstrap, fixture, host, false, false);
        let revision = ack_source_change(bootstrap, "ACK actual delivered revision");
        poll_until(cx, panel, "real fresh source invalidation delivered", |p| {
            p.measurement_closure
                .as_ref()
                .unwrap()
                .actual_invalidations
                .contains(&revision)
                && p.state.revision >= revision
        });
        let acknowledged = ack_poll_for(cx, panel, 500, |p| {
            p.measurement_closure
                .as_ref()
                .unwrap()
                .acked
                .iter()
                .any(|(_, r)| *r >= revision)
        });
        drain(cx, panel);
        let (admissions, receipts, max_pending, observed, snapshots) =
            panel.read_with(cx, |p, _| {
                let g = p.measurement_closure.as_ref().unwrap();
                (
                    g.ack_tickets.clone(),
                    g.acked.clone(),
                    g.ack_max_pending,
                    g.actual_invalidations.clone(),
                    g.actual_snapshot_revisions.clone(),
                )
            });
        captured = Some((
            revision,
            acknowledged,
            admissions,
            receipts,
            max_pending,
            observed,
            snapshots,
        ));
    });
    let (revision, acknowledged, admissions, receipts, max_pending, observed, snapshots) =
        captured.unwrap();
    assert!(
        observed.contains(&revision),
        "actual fresh delivery must precede missing-producer assertion"
    );
    assert!(
        !admissions.is_empty(),
        "RED: actual owner delivery requires an actual admitted StateAck"
    );
    assert!(
        acknowledged && receipts.iter().any(|(_, r)| *r >= revision),
        "actual source must accept the delivered revision ACK"
    );
    assert!(max_pending <= 1, "one actual owner ACK may be outstanding");
    assert!(
        receipts
            .iter()
            .all(|(t, r)| t.method == CodeMethod::StateAck
                && (observed.contains(r) || snapshots.contains(r))),
        "ACK cannot invent an unobserved revision or serve as source/persistence authority"
    );
}
#[gpui_kit::test]
fn task2b_closure_state_ack_queues_newest_actual_revision_behind_one_pending(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let _keep = ack_fixture_start(cx, panel, bootstrap, fixture, host, true, false);
        let first = ack_source_change(bootstrap, "ACK held first actual revision");
        poll_until(cx, panel, "first real source delivery", |p| {
            p.measurement_closure
                .as_ref()
                .unwrap()
                .actual_invalidations
                .contains(&first)
        });
        let admitted = ack_poll_for(cx, panel, 200, |p| {
            !p.measurement_closure
                .as_ref()
                .unwrap()
                .ack_tickets
                .is_empty()
        });
        let mut newest = None;
        let mut sole_held = false;
        if admitted {
            let second = ack_source_change(bootstrap, "ACK queued second actual revision");
            let third = ack_source_change(bootstrap, "ACK queued newest actual revision");
            newest = Some(third);
            assert!(
                third > second,
                "real source mutations must advance to a distinct newest revision"
            );
            // The source coalesces pending changes behind its in-flight event.
            // A middle receipt need not ever be published; require the actual
            // newest endpoint while the owner still holds its original ACK.
            poll_until(cx, panel, "newest coalesced source revision while original ACK remains actual service pending", |p|
                p.measurement_closure.as_ref().unwrap().actual_invalidations.iter().any(|r| *r >= third));
            sole_held = panel.read_with(cx, |p, _| {
                let g = p.measurement_closure.as_ref().unwrap();
                g.ack_tickets.len() == 1
                    && p.acknowledgments
                        .desired
                        .is_some_and(|revision| revision >= third)
                    && p.state.revision >= third
                    && g.held_service_ack.as_ref().is_some_and(|id| {
                        p.acknowledgments
                            .pending
                            .as_ref()
                            .is_some_and(|pending| pending.ticket.id == *id)
                            && p.service
                                .pending_tickets()
                                .any(|t| t.id == *id && t.method == CodeMethod::StateAck)
                            && p.state.contains_pending(id)
                    })
            });
        }
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.measurement_closure.as_mut().unwrap().held_service_ack = None
            })
        });
        let newest_accepted = newest.is_some_and(|revision| {
            ack_poll_for(cx, panel, 1500, |p| {
                p.measurement_closure
                    .as_ref()
                    .unwrap()
                    .acked
                    .iter()
                    .any(|(_, r)| *r >= revision)
            })
        });
        drain(cx, panel);
        let (max_pending, receipts) = panel.read_with(cx, |p, _| {
            let g = p.measurement_closure.as_ref().unwrap();
            (g.ack_max_pending, g.acked.clone())
        });
        captured = Some((
            admitted,
            newest,
            sole_held,
            newest_accepted,
            max_pending,
            receipts,
        ));
    });
    let (admitted, newest, sole_held, newest_accepted, max_pending, receipts) = captured.unwrap();
    assert!(admitted, "RED: actual owner delivery requires an actual admitted StateAck before pending-order assertions");
    assert!(
        sole_held && max_pending <= 1,
        "newest real revisions must queue behind exactly one actual ACK"
    );
    let newest = newest.expect("later actual source changes must execute once actual ACK exists");
    assert!(
        newest_accepted && receipts.iter().any(|(_, r)| *r >= newest),
        "actual newest delivered revision must eventually be acknowledged"
    );
}
#[gpui_kit::test]
fn task2b_closure_state_ack_stale_receipt_does_not_replay_or_supply_data_authority(
    cx: &mut TestAppContext,
) {
    let mut captured = None;
    native_fixture_host(cx, |cx, panel, bootstrap, fixture, host| {
        let _keep = ack_fixture_start(cx, panel, bootstrap, fixture, host, false, true);
        let first = ack_source_change(bootstrap, "ACK stale completion first actual revision");
        poll_until(
            cx,
            panel,
            "real source delivery before stale ACK fault",
            |p| {
                p.measurement_closure
                    .as_ref()
                    .unwrap()
                    .actual_invalidations
                    .contains(&first)
            },
        );
        let rejected = ack_poll_for(cx, panel, 500, |p| {
            p.measurement_closure
                .as_ref()
                .unwrap()
                .rejected_ack
                .is_some()
        });
        let mut next = None;
        let mut accepted = false;
        if rejected {
            let revision = ack_source_change(bootstrap, "ACK fresh revision after stale receipt");
            next = Some(revision);
            accepted = ack_poll_for(cx, panel, 1500, |p| {
                p.measurement_closure
                    .as_ref()
                    .unwrap()
                    .acked
                    .iter()
                    .any(|(_, r)| *r >= revision)
            });
        }
        drain(cx, panel);
        let (fault, admissions, requests, receipts, max_pending, owner_revision) =
            panel.read_with(cx, |p, _| {
                let g = p.measurement_closure.as_ref().unwrap();
                (
                    g.rejected_ack.clone(),
                    g.ack_tickets.clone(),
                    g.ack_requests.clone(),
                    g.acked.clone(),
                    g.ack_max_pending,
                    p.state.revision,
                )
            });
        captured = Some((
            first,
            rejected,
            next,
            accepted,
            fault,
            admissions,
            requests,
            receipts,
            max_pending,
            owner_revision,
        ));
    });
    let (
        first,
        rejected,
        next,
        accepted,
        fault,
        admissions,
        requests,
        receipts,
        max_pending,
        owner_revision,
    ) = captured.unwrap();
    assert!(!admissions.is_empty(), "RED: actual owner delivery requires an actual admitted StateAck before stale-boundary assertions");
    assert!(
        rejected,
        "fault must target actual source-accepted ACK completion"
    );
    let fault = fault.unwrap();
    assert_eq!(
        admissions
            .iter()
            .filter(|t| same_shelf_applied(t, &fault))
            .count(),
        1,
        "old ACK ticket must never replay"
    );
    let failed_revision = requests
        .iter()
        .find(|(t, _)| same_shelf_applied(t, &fault))
        .expect("actual admitted ACK request revision")
        .1;
    assert_eq!(requests.iter().filter(|(_, r)| *r == failed_revision).count(), 1,
        "a failed ACK revision must not be resubmitted with a new ticket before or after newer real delivery");
    assert!(
        receipts.iter().all(|(t, _)| t.id != fault.id),
        "rejected ACK is not a successful acknowledgment"
    );
    assert!(max_pending <= 1 && owner_revision >= first);
    let next = next.expect("real later revision must execute after actual stale ACK boundary");
    assert!(
        accepted && receipts.iter().any(|(_, r)| *r >= next),
        "fresh actual delivery can acknowledge after stale ACK without fabricated authority"
    );
}
