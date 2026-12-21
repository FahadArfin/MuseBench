use super::*;
use crate::process::{ChildControlInput as Input, InteractiveChildAction as Action};

pub(crate) fn fixture(profile: Arc<OrdinaryProfile>, project: &str, task: &str) {
    let until = || Instant::now() + Duration::from_secs(10);
    let admission = OrdinaryMspReview::load(profile, project, task, until())
        .unwrap()
        .prepare(until())
        .unwrap();
    let command = admission.command_id().to_owned();
    crate::process::with_inert_interactive(project, task, "child-work", &command, |peer| {
        let mut saved = admission.confirm(peer.opened(), until()).unwrap();
        assert_eq!(saved.owned_active_turn_id(), Some("owned-turn"));
        let send = |action: Action, body: &str| Input::Message {
            action,
            body: body.into(),
        };
        let step = |action: Action, id: &str, attempt| Input::WorkflowAttempt {
            action,
            child_id: id.into(),
            attempt,
        };
        let inputs = [
            (
                "chat-item",
                send(Action::SendMessage, "  Ordered 🟣 message  "),
            ),
            (
                "result-item",
                send(Action::FollowupTask, "  Reviewed follow-up  "),
            ),
            ("closed-item", Input::Action(Action::Reopen)),
            ("workflow-item", step(Action::Retry, "step-one", 2)),
            ("workflow-item", step(Action::Skip, "step-two", 1)),
            ("chat-item", send(Action::SendMessage, "lose this receipt")),
        ];
        assert!(saved
            .begin_child_submission(
                peer,
                "workflow-item",
                7,
                step(Action::Retry, "step-one", 1),
                until()
            )
            .is_err());
        assert!(saved
            .begin_child_submission(
                peer,
                "chat-item",
                6,
                send(Action::SendMessage, "old revision"),
                until()
            )
            .is_err());
        for (item, input) in inputs {
            let retry = input.action() == Action::Retry;
            let lost = input.body() == Some("lose this receipt");
            super::public_child::fixture(&mut saved, peer, item, input.clone());
            if retry || lost {
                assert!(saved
                    .begin_child_submission(peer, item, 7, input, until())
                    .is_err());
            }
        }
    })
}
