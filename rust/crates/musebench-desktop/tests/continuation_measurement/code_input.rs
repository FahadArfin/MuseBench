//! Pure supplied-rule fixtures, not editing-engine, external input or runtime proof.
mod code_input_task2a {
    use crate::continuation_measurement_code::*;
    use crate::continuation_measurement_contract::*;
    use crate::continuation_measurement_ledger::{InputRequest, ViewIdentity};
    use serde_json::Value;
    use sha2::{Digest, Sha256};
    fn digest(b: impl AsRef<[u8]>) -> String {
        format!("{:x}", Sha256::digest(b.as_ref()))
    }
    fn plan() -> ValidatedMeasurementPlan {
        let v: Value = serde_json::from_str(include_str!(
            "../fixtures/continuation_measurement_contract2.json"
        ))
        .unwrap();
        let raw = v["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["id"] == "full120s-code-active120")
            .unwrap()["canonicalPlan"]
            .as_str()
            .unwrap();
        let b = TrustedMeasurementBinding {
            session_id: "20261109-0000-4000-8000-000000000001".into(),
            target: "native".into(),
            source_sha256: "a".repeat(64),
            artifact_sha256: "b".repeat(64),
            corpus_sha256: "c".repeat(64),
            preparation_sha256: "d".repeat(64),
            plan_sha256: digest(raw),
        };
        ValidatedMeasurementPlan::parse(raw.as_bytes(), &b).unwrap()
    }
    fn owner() -> CodeInputOwner {
        CodeInputOwner {
            id: "full-draft-owner".into(),
            generation: "g".into(),
            view: ViewIdentity {
                id: "code-history-composer".into(),
                epoch: 7,
            },
            source_id: "code-history-draft".into(),
            selection_epoch: 4,
        }
    }
    fn context() -> CodeInputContext {
        CodeInputContext {
            owner: owner(),
            window_active: true,
            window_visible: true,
            focused: true,
            enabled: true,
            shelf_loaded: true,
            composing: false,
            closing: false,
            has_error: false,
        }
    }
    fn layout(
        text: &str,
        event_serial: u64,
        layout_epoch: u64,
        elapsed_ms: u64,
    ) -> CodeLayoutSnapshot {
        CodeLayoutSnapshot {
            context: context(),
            event_serial,
            render_event_serial: event_serial,
            capture_serial: event_serial,
            render_arm_serial: 1,
            engine_sha256: digest(text),
            model_sha256: digest(text),
            layout_epoch: if layout_epoch > 1 {
                layout_epoch + 1
            } else {
                layout_epoch
            },
            elapsed_ms,
            child_bounds: [10., 10., 200., 60.],
            viewport_bounds: [0., 0., 1200., 850.],
            mask_bounds: [0., 0., 1000., 800.],
        }
    }
    fn edit(text: &str, event_serial: u64, elapsed_ms: u64) -> CodeEditSnapshot {
        CodeEditSnapshot {
            context: context(),
            event_serial,
            text: text.into(),
            elapsed_ms,
        }
    }
    fn fresh() -> CodeInputState {
        let mut s = CodeInputState::new(plan(), owner(), 0)
            .expect("Task2A production-capable input leaf unavailable");
        s.observe_layout(layout("old", 0, 1, 1)).unwrap();
        assert!(s.ready());
        s
    }
    fn request(action_id: &str, input_serial: u64, layout_epoch: u64) -> InputRequest {
        let o = owner();
        InputRequest {
            action_id: action_id.into(),
            view: o.view,
            source_id: o.source_id,
            baseline_revision: 7,
            input_serial,
            layout_epoch,
        }
    }
    fn ack(s: &mut CodeInputState, now: u64) {
        let mut l = layout("old", 0, 1, now);
        l.layout_epoch = s.layout_epoch() + 1;
        s.observe_layout(l).unwrap();
        assert_eq!(s.status(now).unwrap(), CodeArmStatus::Armed);
    }
    fn startup() -> CodeInputState {
        let mut s = fresh();
        s.arm_startup(request("startup", 1, 1), 2).unwrap();
        ack(&mut s, 2);
        s
    }
    fn draft(cycle: u8) -> MeasurementAction {
        plan()
            .actions()
            .iter()
            .find(|a| a.cycle == cycle && matches!(a.operation, MeasurementOperation::CodeDraft(_)))
            .unwrap()
            .clone()
    }
    #[test]
    fn exact_committed_event_and_later_child_update_emit_once_without_inventing_source_revision() {
        let mut s = startup();
        assert!(s.take_evidence(2).unwrap().is_none());
        s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
        assert!(s.take_evidence(3).unwrap().is_none());
        s.observe_layout(layout(STARTUP_INPUT, 1, 2, 4)).unwrap();
        let e = s.take_evidence(4).unwrap().unwrap();
        assert_eq!(e.action_id, "startup");
        assert_eq!(e.owner, owner());
        assert_eq!(e.baseline_revision, 7);
        assert_eq!(e.input_serial, 1);
        assert_eq!(e.event_serial, 1);
        assert_eq!(e.text_sha256, digest(STARTUP_INPUT.as_bytes()));
        assert_ne!(
            e.text_sha256,
            digest(serde_json::to_string(STARTUP_INPUT).unwrap())
        );
        assert_eq!(
            (e.handler_elapsed_ms, e.update_elapsed_ms, e.layout_epoch),
            (3, 4, 3)
        );
        assert_eq!(e.visible_bounds, [10., 10., 200., 60.]);
        assert!(s.take_evidence(4).unwrap().is_none());
    }
    #[test]
    fn partial_keystrokes_remain_pending_until_exact_target_and_are_not_retained_as_history() {
        let mut s = startup();
        for serial in 1..=2000 {
            s.observe_edit(edit("partial", serial, 3)).unwrap();
        }
        assert!(s.take_evidence(3).unwrap().is_none());
        s.observe_edit(edit(STARTUP_INPUT, 2001, 4)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 2001, 2, 5)).unwrap();
        let e = s.take_evidence(5).unwrap().unwrap();
        assert_eq!(e.event_serial, 2001);
        assert_eq!(e.handler_elapsed_ms, 4);
    }
    #[test]
    fn target_followed_by_extra_edit_before_layout_revokes_the_candidate() {
        let mut s = startup();
        s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
        s.observe_edit(edit("extra", 2, 4)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 1, 2, 5)).unwrap();
        assert!(s.take_evidence(5).unwrap().is_none());
        s.observe_layout(layout("extra", 2, 3, 6)).unwrap();
        assert!(s.take_evidence(6).unwrap().is_none());
        s.observe_edit(edit(STARTUP_INPUT, 3, 7)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 3, 4, 8)).unwrap();
        assert_eq!(s.take_evidence(8).unwrap().unwrap().handler_elapsed_ms, 7);
    }
    #[test]
    fn immutable_event_snapshot_is_not_replaced_by_later_engine_or_model_text() {
        for engine in [false, true] {
            let mut s = startup();
            s.observe_edit(edit("earlier event", 1, 3)).unwrap();
            let mut l = layout(STARTUP_INPUT, 1, 2, 4);
            if engine {
                l.model_sha256 = digest("earlier event");
            }
            s.observe_layout(l).unwrap();
            assert!(s.take_evidence(4).unwrap().is_none());
        }
        let mut s = startup();
        s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
        let mut l = layout(STARTUP_INPUT, 1, 2, 4);
        l.model_sha256 = digest("later model");
        s.observe_layout(l).unwrap();
        assert!(s.take_evidence(4).unwrap().is_none());
    }
    #[test]
    fn marked_ime_text_withholds_completion_until_a_new_committed_event() {
        let mut s = startup();
        let mut e = edit(STARTUP_INPUT, 1, 3);
        e.context.composing = true;
        s.observe_edit(e).unwrap();
        let mut l = layout(STARTUP_INPUT, 1, 2, 4);
        l.context.composing = true;
        s.observe_layout(l).unwrap();
        assert!(s.take_evidence(4).unwrap().is_none());
        s.observe_layout(layout(STARTUP_INPUT, 1, 3, 5)).unwrap();
        assert!(
            s.take_evidence(5).unwrap().is_none(),
            "unmark/layout alone is not a committed edit"
        );
        s.observe_edit(edit(STARTUP_INPUT, 2, 6)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 2, 4, 7)).unwrap();
        assert!(s.take_evidence(7).unwrap().is_some());
    }
    #[test]
    fn no_arm_final_value_or_programmatic_sync_is_not_input_evidence() {
        let mut s = fresh();
        s.observe_edit(edit(STARTUP_INPUT, 1, 2)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 1, 2, 3)).unwrap();
        assert!(s.take_evidence(3).unwrap().is_none());
        let mut s = startup();
        s.observe_layout(layout(STARTUP_INPUT, 0, 2, 3)).unwrap();
        assert!(s.take_evidence(3).unwrap().is_none());
        assert!(s
            .invalidate("ordinary programmatic synchronization while input armed")
            .is_err());
        assert!(s.observe_edit(edit(STARTUP_INPUT, 1, 4)).is_err());
    }
    #[test]
    fn ordinary_programmatic_sync_before_an_arm_remains_usable_but_fences_pending_input() {
        let mut s = fresh();
        s.programmatic_sync(2).unwrap();
        assert!(!s.ready());
        s.observe_layout(layout("remote source", 0, 2, 3)).unwrap();
        assert!(s.ready());
        s.arm_startup(request("startup", 1, 3), 4).unwrap();
        assert!(s.programmatic_sync(5).is_err());
        assert!(s.observe_edit(edit(STARTUP_INPUT, 1, 6)).is_err());
    }
    #[test]
    fn actual_focus_visibility_enabled_shelf_and_composition_are_required_at_handler_and_update() {
        for at_handler in [false, true] {
            for bit in 0..6 {
                let mut s = startup();
                let mut c = context();
                match bit {
                    0 => c.window_active = false,
                    1 => c.window_visible = false,
                    2 => c.focused = false,
                    3 => c.enabled = false,
                    4 => c.shelf_loaded = false,
                    _ => c.composing = true,
                }
                let mut e = edit(STARTUP_INPUT, 1, 3);
                if at_handler {
                    e.context = c.clone();
                }
                s.observe_edit(e).unwrap();
                let mut l = layout(STARTUP_INPUT, 1, 2, 4);
                if !at_handler {
                    l.context = c;
                }
                s.observe_layout(l).unwrap();
                assert!(
                    s.take_evidence(4).unwrap().is_none(),
                    "handler={at_handler} bit={bit}"
                );
            }
        }
    }
    #[test]
    fn owner_generation_selection_source_view_and_close_error_fences_are_sticky() {
        for bit in 0..9 {
            let mut s = startup();
            let mut e = edit(STARTUP_INPUT, 1, 3);
            match bit {
                0 => e.context.owner.id.push('x'),
                1 => e.context.owner.generation.push('x'),
                2 => e.context.owner.view.id.push('x'),
                3 => e.context.owner.view.epoch += 1,
                4 => e.context.owner.source_id.push('x'),
                5 => e.context.owner.selection_epoch += 1,
                6 => e.context.closing = true,
                7 => e.context.has_error = true,
                _ => {
                    s.invalidate("unknown source owner").unwrap_err();
                }
            }
            assert!(s.observe_edit(e).is_err());
            let f = s.failure().map(str::to_owned);
            assert!(f.is_some());
            assert!(s.observe_edit(edit(STARTUP_INPUT, 2, 4)).is_err());
            assert_eq!(s.failure().map(str::to_owned), f);
        }
    }
    #[test]
    fn child_bounds_require_positive_common_viewport_and_content_mask_intersection() {
        for bit in 0..5 {
            let mut s = startup();
            s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
            let mut l = layout(STARTUP_INPUT, 1, 2, 4);
            match bit {
                0 => l.child_bounds = [1300., 10., 200., 60.],
                1 => l.mask_bounds = [300., 300., 10., 10.],
                2 => l.child_bounds = [10., 10., 0., 60.],
                3 => {
                    l.child_bounds = [0., 0., 20., 20.];
                    l.viewport_bounds = [0., 0., 10., 20.];
                    l.mask_bounds = [10., 0., 10., 20.];
                }
                _ => l.viewport_bounds = [0., 0., 0., 0.],
            }
            s.observe_layout(l).unwrap();
            assert!(s.take_evidence(4).unwrap().is_none());
        }
        let mut s = startup();
        s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
        let mut l = layout(STARTUP_INPUT, 1, 2, 4);
        l.mask_bounds = [20., 20., 20., 20.];
        s.observe_layout(l).unwrap();
        assert_eq!(
            s.take_evidence(4).unwrap().unwrap().visible_bounds,
            [20., 20., 20., 20.]
        );
    }
    #[test]
    fn layout_must_follow_event_and_arm_with_finite_current_epoch() {
        for bit in 0..5 {
            let mut s = startup();
            s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
            let mut l = layout(STARTUP_INPUT, 1, 2, 4);
            match bit {
                0 => l.layout_epoch = 1,
                1 => {
                    l.event_serial = 0;
                    l.render_event_serial = 0;
                    l.capture_serial = 0;
                }
                2 => l.elapsed_ms = 2,
                3 => l.child_bounds[0] = f32::NAN,
                _ => l.engine_sha256 = "F".repeat(64),
            }
            let result = s.observe_layout(l);
            if bit >= 2 {
                assert!(result.is_err());
            } else {
                result.unwrap();
                assert!(s.take_evidence(4).unwrap().is_none());
            }
        }
    }
    #[test]
    fn canonical_code_draft_arm_uses_existing_fixed_values_and_one_ui_origin() {
        let mut s = fresh();
        let a = draft(0);
        s.arm_action(&a, request(&a.id, 1, 1), 1000, 9000).unwrap();
        ack(&mut s, 9000);
        let text = a.operation.input_text().unwrap();
        s.observe_edit(edit(text, 1, 9001)).unwrap();
        s.observe_layout(layout(text, 1, 2, 9002)).unwrap();
        let e = s.take_evidence(9002).unwrap().unwrap();
        assert_eq!(e.action_id, a.id);
        assert_eq!(e.text_sha256, digest(text));
        assert_eq!(e.baseline_revision, 7);
        let next = draft(1);
        assert!(
            s.arm_action(&next, request(&next.id, 2, 2), 1001, 29000)
                .is_err(),
            "new origin must not repair schedule"
        );
    }
    #[test]
    fn wrong_operation_unreviewed_value_request_identity_and_duplicate_arm_reject() {
        for bit in 0..8 {
            let mut s = fresh();
            let mut a = draft(0);
            let mut q = request(&a.id, 1, 1);
            match bit {
                0 => a.operation = MeasurementOperation::CodeSave,
                1 => a.operation = MeasurementOperation::CodeDraft("caller text".into()),
                2 => q.action_id.push('x'),
                3 => q.source_id.push('x'),
                4 => q.view.epoch += 1,
                5 => q.input_serial = 0,
                6 => q.layout_epoch = 0,
                _ => a.deadline_ms += 1,
            }
            assert!(s.arm_action(&a, q, 1000, 9000).is_err(), "case {bit}");
        }
        let mut s = startup();
        assert!(s.arm_startup(request("startup", 2, 1), 2).is_err());
    }
    #[test]
    fn original_startup_and_action_deadlines_admit_exact_boundary_but_not_one_ms_late() {
        for late in [false, true] {
            let mut s = fresh();
            s.arm_startup(request("startup", 1, 1), 59998).unwrap();
            ack(&mut s, 59998);
            s.observe_edit(edit(STARTUP_INPUT, 1, 59999)).unwrap();
            let result = s.observe_layout(layout(STARTUP_INPUT, 1, 2, 60000 + u64::from(late)));
            if late {
                assert!(result.is_err());
            } else {
                result.unwrap();
                assert!(s.take_evidence(60000).unwrap().is_some());
            }
        }
        for late in [false, true] {
            let mut s = fresh();
            let a = draft(0);
            s.arm_action(&a, request(&a.id, 1, 1), 1000, 9000).unwrap();
            ack(&mut s, 9000);
            let text = a.operation.input_text().unwrap();
            s.observe_edit(edit(text, 1, 19000)).unwrap();
            let result = s.observe_layout(layout(text, 1, 2, 19000 + u64::from(late)));
            if late {
                assert!(result.is_err());
            } else {
                result.unwrap();
                assert!(s.take_evidence(19000).unwrap().is_some());
            }
        }
    }
    #[test]
    fn serial_clock_replay_and_completed_action_rearm_do_not_create_new_input() {
        let mut s = startup();
        s.observe_edit(edit("partial", 1, 3)).unwrap();
        assert!(s.observe_edit(edit(STARTUP_INPUT, 1, 4)).is_err());
        let mut s = startup();
        assert!(s.observe_edit(edit(STARTUP_INPUT, 1, 1)).is_err());
        let mut s = fresh();
        let a = draft(0);
        s.arm_action(&a, request(&a.id, 1, 1), 1000, 9000).unwrap();
        ack(&mut s, 9000);
        let text = a.operation.input_text().unwrap();
        s.observe_edit(edit(text, 1, 9001)).unwrap();
        s.observe_layout(layout(text, 1, 2, 9002)).unwrap();
        s.take_evidence(9002).unwrap().unwrap();
        assert!(s.arm_action(&a, request(&a.id, 2, 2), 1000, 9003).is_err());
    }
    #[test]
    fn stale_render_or_missing_ordinary_capture_cannot_certify_event() {
        for bit in 0..2 {
            let mut s = startup();
            s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
            let mut l = layout(STARTUP_INPUT, 1, 2, 4);
            if bit == 0 {
                l.render_event_serial = 0;
            } else {
                l.capture_serial = 0;
            }
            s.observe_layout(l).unwrap();
            assert!(s.take_evidence(4).unwrap().is_none());
        }
    }
    #[test]
    fn stale_visible_layout_cannot_replace_newer_clipped_layout() {
        let mut s = startup();
        s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
        let mut clipped = layout(STARTUP_INPUT, 1, 3, 4);
        clipped.mask_bounds = [500., 500., 10., 10.];
        s.observe_layout(clipped).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 1, 2, 5)).unwrap();
        assert!(s.take_evidence(5).unwrap().is_none());
    }
    #[test]
    fn current_state_revokes_armed_readiness_but_preserves_completed_fact() {
        let mut s = startup();
        let mut c = context();
        c.focused = false;
        assert!(!s
            .validate_current(&c, &digest("old"), &digest("old"), 2)
            .unwrap());
        assert_eq!(s.status(2).unwrap(), CodeArmStatus::Pending);
        let mut s = startup();
        s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 1, 2, 4)).unwrap();
        assert!(!s
            .validate_current(&c, &digest(STARTUP_INPUT), &digest(STARTUP_INPUT), 5)
            .unwrap());
        let e = s.take_evidence(5).unwrap().unwrap();
        assert_eq!((e.handler_elapsed_ms, e.update_elapsed_ms), (3, 4));
    }
    #[test]
    fn timely_update_can_be_retrieved_after_deadline() {
        let mut s = fresh();
        s.arm_startup(request("startup", 1, 1), 59998).unwrap();
        ack(&mut s, 59998);
        s.observe_edit(edit(STARTUP_INPUT, 1, 59999)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 1, 2, 60000))
            .unwrap();
        let e = s.take_evidence(70000).unwrap().unwrap();
        assert_eq!((e.handler_elapsed_ms, e.update_elapsed_ms), (59999, 60000));
    }

    #[test]
    fn later_clipped_layout_preserves_completed_historical_fact_but_not_readiness() {
        let mut s = startup();
        s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 1, 2, 4)).unwrap();
        let mut l = layout(STARTUP_INPUT, 1, 3, 5);
        l.mask_bounds = [500., 500., 10., 10.];
        s.observe_layout(l).unwrap();
        assert!(!s.ready());
        let e = s.take_evidence(5).unwrap().unwrap();
        assert_eq!((e.handler_elapsed_ms, e.update_elapsed_ms), (3, 4));
    }
    #[test]
    fn pending_arm_requires_new_matching_paint_and_pre_ack_edits_cannot_replay() {
        let mut s = fresh();
        s.arm_startup(request("startup", 1, 1), 2).unwrap();
        assert_eq!(s.status(2).unwrap(), CodeArmStatus::Pending);
        s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
        let mut stale = layout(STARTUP_INPUT, 1, 2, 4);
        stale.render_arm_serial = 0;
        s.observe_layout(stale).unwrap();
        assert_eq!(s.status(4).unwrap(), CodeArmStatus::Pending);
        ack(&mut s, 5);
        let mut l = layout(STARTUP_INPUT, 1, 4, 6);
        l.render_arm_serial = 1;
        s.observe_layout(l).unwrap();
        assert!(s.take_evidence(6).unwrap().is_none());
        s.observe_edit(edit(STARTUP_INPUT, 2, 7)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 2, 5, 8)).unwrap();
        assert_eq!(s.take_evidence(8).unwrap().unwrap().handler_elapsed_ms, 7);
    }
    #[test]
    fn pending_clipped_tiny_and_expired_arms_do_not_ack() {
        for b in [[10., 10., 1., 1.], [0., 0., 0., 0.]] {
            let mut s = fresh();
            s.arm_startup(request("startup", 1, 1), 2).unwrap();
            let mut l = layout("old", 0, 2, 3);
            l.child_bounds = b;
            s.observe_layout(l).unwrap();
            assert_eq!(s.status(3).unwrap(), CodeArmStatus::Pending);
        }
        let mut s = fresh();
        s.arm_startup(request("startup", 1, 1), 59999).unwrap();
        assert!(s.status(60001).is_err());
    }
    #[test]
    fn completed_fact_is_fenced_by_owner_or_close() {
        for close in [false, true] {
            let mut s = startup();
            s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
            s.observe_layout(layout(STARTUP_INPUT, 1, 2, 4)).unwrap();
            let mut c = context();
            if close {
                c.closing = true
            } else {
                c.owner.selection_epoch += 1
            }
            assert!(s.validate_identity(&c, 5).is_err());
            assert!(s.take_evidence(5).is_err());
        }
    }

    #[test]
    fn tiny_positive_child_is_not_ready_and_cannot_certify_input() {
        let mut s = CodeInputState::new(plan(), owner(), 0).unwrap();
        let mut tiny = layout("old", 0, 1, 1);
        tiny.child_bounds = [10., 10., 1., 1.];
        s.observe_layout(tiny).unwrap();
        assert!(!s.ready());
        s.arm_startup(request("startup", 1, 1), 2).unwrap();
        let mut tiny = layout("old", 0, 2, 3);
        tiny.child_bounds = [10., 10., 1., 1.];
        s.observe_layout(tiny).unwrap();
        assert_eq!(s.status(3).unwrap(), CodeArmStatus::Pending);
        let mut s = startup();
        s.observe_edit(edit(STARTUP_INPUT, 1, 3)).unwrap();
        let mut tiny = layout(STARTUP_INPUT, 1, 2, 4);
        tiny.child_bounds = [10., 10., 1., 1.];
        s.observe_layout(tiny).unwrap();
        assert!(s.take_evidence(4).unwrap().is_none());
    }
    #[test]
    fn resized_viewport_does_not_ack_an_offscreen_child() {
        let mut s = fresh();
        s.arm_startup(request("startup", 1, 1), 2).unwrap();
        let mut l = layout("old", 0, 2, 3);
        l.viewport_bounds = [0., 0., 5., 5.];
        s.observe_layout(l).unwrap();
        assert_eq!(s.status(3).unwrap(), CodeArmStatus::Pending);
    }

    #[test]
    fn composition_keeps_ack_but_requires_fresh_committed_event_and_later_paint() {
        let mut s = startup();
        let mut marked = edit(STARTUP_INPUT, 1, 3);
        marked.context.composing = true;
        s.observe_edit(marked).unwrap();
        let mut l = layout(STARTUP_INPUT, 1, 2, 4);
        l.context.composing = true;
        s.observe_layout(l).unwrap();
        assert_eq!(s.status(4).unwrap(), CodeArmStatus::Pending);
        assert!(s.take_evidence(4).unwrap().is_none());
        let mut c = context();
        c.composing = true;
        assert!(!s
            .validate_current(&c, &digest(STARTUP_INPUT), &digest("old"), 5)
            .unwrap());
        s.observe_edit(edit(STARTUP_INPUT, 2, 6)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 2, 3, 7)).unwrap();
        let e = s.take_evidence(7).unwrap().unwrap();
        assert_eq!(
            (e.event_serial, e.handler_elapsed_ms, e.update_elapsed_ms),
            (2, 6, 7)
        );
    }
    #[test]
    fn real_focus_loss_during_composition_requires_new_paint_ack() {
        let mut s = startup();
        let mut l = layout("marked", 0, 2, 3);
        l.context.composing = true;
        l.context.focused = false;
        s.observe_layout(l).unwrap();
        assert_eq!(s.status(3).unwrap(), CodeArmStatus::Pending);
        s.observe_edit(edit(STARTUP_INPUT, 1, 4)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 1, 3, 5)).unwrap();
        assert_eq!(s.status(5).unwrap(), CodeArmStatus::Armed);
        assert!(s.take_evidence(5).unwrap().is_none());
        s.observe_edit(edit(STARTUP_INPUT, 2, 6)).unwrap();
        s.observe_layout(layout(STARTUP_INPUT, 2, 4, 7)).unwrap();
        assert_eq!(s.take_evidence(7).unwrap().unwrap().event_serial, 2);
    }
}
