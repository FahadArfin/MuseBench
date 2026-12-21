use super::{OrdinaryCodeActor, Selection};
use musebench_core::ordinary_code_protocol::*;
use std::time::{Duration, Instant};

// Selection is the only mutation accepted here. Every request uses the target
// and selection token returned by the authenticated source in its latest snapshot.
fn request(
    actor: &OrdinaryCodeActor,
    operation: OrdinaryCodeOperation,
    deadline: Instant,
) -> Option<OrdinaryCodeResult> {
    // Never queue a selection mutation after the shared handoff deadline.
    if Instant::now() >= deadline {
        return None;
    }
    let ticket = actor.submit(operation).ok()?;
    while Instant::now() < deadline {
        if let Some(outcome) = ticket.poll() {
            return outcome.ok()?.result;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}
fn snapshot(actor: &OrdinaryCodeActor, deadline: Instant) -> Option<OrdinaryCodeSnapshot> {
    match request(
        actor,
        OrdinaryCodeOperation::CodeSnapshot(OrdinaryCodeSnapshotParams {}),
        deadline,
    )? {
        OrdinaryCodeResult::CodeSnapshot(OrdinaryCodeData::Inline(snapshot)) => Some(snapshot),
        _ => None,
    }
}
fn selected(snapshot: &OrdinaryCodeSnapshot) -> Option<Selection> {
    snapshot.active.as_ref().map(|a| Selection {
        project_id: a.project_id.clone(),
        task_id: a.task_id.clone(),
    })
}
fn applied(actor: &OrdinaryCodeActor, operation: OrdinaryCodeOperation, deadline: Instant) -> bool {
    request(actor, operation, deadline).and_then(|r| {
        r.mutation_identity()
            .map(|m| matches!(m.outcome, OrdinaryCodeOutcome::Applied))
    }) == Some(true)
}
pub(super) fn align_selection(
    actor: &OrdinaryCodeActor,
    original: Option<&Selection>,
    desired: Option<&Selection>,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(10);
    let Some(mut source) = snapshot(actor, deadline) else {
        return false;
    };
    if selected(&source).as_ref() == desired {
        return true;
    }
    if selected(&source).as_ref() != original {
        return false;
    }
    let Some(desired) = desired else { return false };
    if source
        .active
        .as_ref()
        .is_none_or(|a| a.project_id != desired.project_id)
    {
        let op = OrdinaryCodeOperation::CodeProjectSelect(OrdinaryCodeProjectSelectParams {
            target: source
                .active
                .map(|a| OrdinaryCodeProjectSelectParamsTarget {
                    project_id: a.project_id,
                    task_id: a.task_id,
                }),
            expected: OrdinaryCodeProjectSelectParamsExpected {
                selection: source.selection,
            },
            id: desired.project_id.clone(),
        });
        if !applied(actor, op, deadline) {
            return false;
        }
        let Some(fresh) = snapshot(actor, deadline) else {
            return false;
        };
        source = fresh;
    }
    let Some(owner) = source.active else {
        return false;
    };
    if owner.project_id != desired.project_id {
        return false;
    }
    if owner.task_id == desired.task_id {
        return true;
    }
    let Some(id) = &desired.task_id else {
        return false;
    };
    let op = OrdinaryCodeOperation::CodeTaskSelect(OrdinaryCodeTaskSelectParams {
        target: Some(OrdinaryCodeTaskSelectParamsTarget {
            project_id: owner.project_id,
            task_id: owner.task_id,
        }),
        expected: OrdinaryCodeTaskSelectParamsExpected {
            selection: source.selection,
        },
        id: id.clone(),
        search_project_id: None,
        search_archived: None,
    });
    applied(actor, op, deadline)
        && snapshot(actor, deadline).is_some_and(|s| selected(&s).as_ref() == Some(desired))
}
