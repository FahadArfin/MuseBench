use super::*;

pub(crate) fn fixture(profile: Arc<OrdinaryProfile>, project: &str, task: &str, wire: &str) {
    let until = || Instant::now() + Duration::from_secs(9);
    let admission = OrdinaryMspReview::load(profile, project, task, until())
        .unwrap()
        .prepare(until())
        .unwrap();
    let command = admission.command_id().to_owned();
    crate::process::with_inert_interactive(project, task, "steering", &command, |peer| {
        let mut session = admission.confirm(peer.opened(), until()).unwrap();
        let root = session.owned_active_turn_id().unwrap().to_owned();
        session.queue_connected_text(peer, Some(&root), "Queue ordering probe", "chat", until()).unwrap();
        let (view, ready) = session.live_prompt_queue(peer, &root, until()).unwrap();
        let index = view.rows.len() - 1;
        assert!(ready[index]);
        let temp = view.rows[index].id.clone();
        let movement = view.move_to_position(index, 0).unwrap();
        let (next, _) = session.change_live_prompt_queue(peer, &root, &view, movement, until()).unwrap();
        assert_eq!(next.rows[0].id, temp);
        let delete = crate::ordinary_profile::SavedQueueChange::Remove(temp);
        assert!(matches!(session.change_live_prompt_queue(peer, &root, &view, delete.clone(), until()), Err(Stale)));
        let (restored, _) = session.change_live_prompt_queue(peer, &root, &next, delete, until()).unwrap();
        assert_eq!(restored.rows.len(), index);
        let stale = session.review_steering(peer, until()).unwrap();
        assert_eq!(stale.queue_head.as_ref().unwrap().files, vec!["note.md"]);
        assert_eq!(stale.queue_head.as_ref().unwrap().prepared, wire);
        assert_eq!(
            stale
                .queue_head
                .as_ref()
                .unwrap()
                .source_revision
                .as_deref()
                .map(str::len),
            Some(64)
        );
        let mut altered = session.review_steering(peer, until()).unwrap();
        altered.queue_head.as_mut().unwrap().prepared.push('!');
        assert!(matches!(
            session.begin_steering(peer, &altered, SteeringSource::QueueHead, until()),
            Err(Stale)
        ));
        let inputs = [
            (
                SteeringSource::Correction("reject this correction".into()),
                InteractiveReadStatus::Rejected,
            ),
            (
                SteeringSource::Correction("Make the title purple 🟣".into()),
                InteractiveReadStatus::Accepted,
            ),
            (SteeringSource::QueueHead, InteractiveReadStatus::Accepted),
            (
                SteeringSource::QueueHead,
                InteractiveReadStatus::Unconfirmed,
            ),
        ];
        for (n, (input, status)) in inputs.into_iter().enumerate() {
            if n > 0 {
                assert!(matches!(
                    session.begin_steering(peer, &stale, SteeringSource::QueueHead, until()),
                    Err(Stale)
                ));
            }
            let review = session.review_steering(peer, until()).unwrap();
            assert!(review.can_steer);
            if n>0{super::super::public_steering::fixture(&mut session,peer,&review,input,status);continue;}
            let pending = session
                .begin_steering(peer, &review, input, until())
                .unwrap();
            let ack = peer.steer_admitted(&pending, until()).unwrap();
            assert_eq!(ack.status(), status);
            session.finish_steering(&pending, &ack, until()).unwrap();
            session.finish_steering(&pending, &ack, until()).unwrap();
            assert!(peer.steer_admitted(&pending, until()).is_err());
        }
        assert_eq!(
            session
                .saved_steering_receipts(until())
                .unwrap()
                .last()
                .unwrap()
                .status,
            "unknown"
        );
    })
}
