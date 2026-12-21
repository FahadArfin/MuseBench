//! Actual headless GPUI engine/layout tests. Dispatch is synthetic, not Sky/OS input.
mod code_input_task2a_gpui {
    use crate::composer::FullDraftComposer;
    use crate::continuation_measurement_code::*;
    use crate::continuation_measurement_contract::*;
    use crate::continuation_measurement_ledger::{InputRequest, ViewIdentity};
    use gpui_kit::{
        component, component::input::InputEditsEvent, div, prelude::*, px, AnyWindowHandle,
        AppContext, Context, Entity, EntityInputHandler, IntoElement, Render, TestAppContext,
        Window, WindowOptions,
    };
    use musebench_core::code_protocol::{CodeDraftSaveParams, CodeShelf};
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::{cell::RefCell, rc::Rc, time::Instant};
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
        ValidatedMeasurementPlan::parse(
            raw.as_bytes(),
            &TrustedMeasurementBinding {
                session_id: "20261109-0000-4000-8000-000000000001".into(),
                target: "native".into(),
                source_sha256: "a".repeat(64),
                artifact_sha256: "b".repeat(64),
                corpus_sha256: "c".repeat(64),
                preparation_sha256: "d".repeat(64),
                plan_sha256: digest(raw),
            },
        )
        .unwrap()
    }
    fn owner() -> CodeInputOwner {
        CodeInputOwner {
            id: "headless-FullDraft-owner".into(),
            generation: "g".into(),
            view: ViewIdentity {
                id: "headless-code-history".into(),
                epoch: 1,
            },
            source_id: "headless-code-draft".into(),
            selection_epoch: 1,
        }
    }
    struct Harness {
        composer: Entity<FullDraftComposer>,
        clipped: bool,
    }
    impl Render for Harness {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(if self.clipped {
                div()
                    .w(px(300.))
                    .h(px(20.))
                    .overflow_hidden()
                    .child(div().mt(px(300.)).child(self.composer.clone()))
                    .into_any_element()
            } else {
                self.composer.clone().into_any_element()
            })
        }
    }
    fn setup(
        cx: &mut TestAppContext,
        attach: bool,
    ) -> (AnyWindowHandle, Entity<FullDraftComposer>, Entity<Harness>) {
        cx.update(gpui_kit::init);
        let captured = Rc::new(RefCell::new(None));
        let out = captured.clone();
        let (handle,_)=cx.update(|cx|gpui_kit::open_window(WindowOptions::default(),cx,move|window,cx|{
   let payload:CodeDraftSaveParams=serde_json::from_value(json!({"owner":{"projectId":"p","taskId":"task"},"expectedDraftRevision":"1","text":"","mode":"chat","files":[],"images":[],"annotations":[]})).unwrap();
   let composer=cx.new(|cx|FullDraftComposer::new("g".into(),payload,window,cx));
   composer.update(cx,|c,cx|{let shelf:CodeShelf=serde_json::from_value(json!({"draftRevision":"1","draft":{"text":"","mode":"chat","files":[],"images":[],"annotations":[]},"entries":[]})).unwrap();c.model.load(shelf).unwrap();c.input.update(cx,|input,cx|{input.set_disabled(false,cx);input.focus(window,cx);});if attach{c.measurement_attach(plan(),owner(),CodeInputClock::from_origin(Instant::now())).expect("actual FullDraft Task2A observer unavailable");}});
   let harness=cx.new(|_|Harness{composer:composer.clone(),clipped:false});*out.borrow_mut()=Some((composer,harness.clone()));cx.new(|cx|component::Root::new(harness,window,cx))
  }).unwrap());
        cx.update_window(handle, |_, window, _| window.activate_window())
            .unwrap();
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        let (composer, harness) = captured.borrow_mut().take().unwrap();
        (handle, composer, harness)
    }
    fn arm(cx: &mut TestAppContext, handle: AnyWindowHandle, c: &Entity<FullDraftComposer>) {
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                let o = owner();
                let epoch = c.measurement_layout_epoch();
                assert!(epoch > 0, "actual child layout must precede input arm");
                c.measurement_arm_startup(
                    InputRequest {
                        action_id: "startup".into(),
                        view: o.view,
                        source_id: o.source_id,
                        baseline_revision: 1,
                        input_serial: 1,
                        layout_epoch: epoch,
                    },
                    window,
                    cx,
                )
                .unwrap();
                assert_eq!(
                    c.measurement_arm_status(window, cx).unwrap(),
                    CodeArmStatus::Pending
                );
            })
        })
        .unwrap();
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert_eq!(
                    c.measurement_arm_status(window, cx).unwrap(),
                    CodeArmStatus::Armed
                )
            })
        })
        .unwrap();
    }
    fn draw(cx: &mut TestAppContext, handle: AnyWindowHandle) {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
    }
    #[gpui_kit::test]
    fn actual_engine_emits_immutable_event_snapshots_before_later_buffer_is_read(
        cx: &mut TestAppContext,
    ) {
        let (handle, c, _) = setup(cx, false);
        assert_eq!(
            Some(STARTUP_INPUT),
            crate::continuation_workloads::expected_input("startup")
        );
        let seen = Rc::new(RefCell::new(vec![]));
        let s = seen.clone();
        let input = cx.update(|cx| c.read(cx).input.clone());
        let subscription = cx.update(|cx| {
            cx.subscribe(&input, move |_, event: &InputEditsEvent, _| {
                for (_, text) in event.edits() {
                    s.borrow_mut().push(digest(text.to_string()));
                }
            })
        });
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |input, cx| {
                input.replace_text_in_range(None, "first", window, cx);
                input.replace_text_in_range(None, " second", window, cx);
            })
        })
        .unwrap();
        draw(cx, handle);
        assert_eq!(
            *seen.borrow(),
            vec![digest("first"), digest("first second")]
        );
        cx.update(|cx| assert_eq!(c.read(cx).model.draft.text, "first second"));
        drop(subscription);
    }
    #[gpui_kit::test]
    fn actual_full_draft_event_model_and_child_layout_produce_one_application_fact(
        cx: &mut TestAppContext,
    ) {
        let (handle, c, _) = setup(cx, true);
        arm(cx, handle, &c);
        let input = cx.update(|cx| c.read(cx).input.clone());
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |input, cx| {
                input.replace_text_in_range(None, STARTUP_INPUT, window, cx)
            })
        })
        .unwrap();
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert_eq!(c.model.draft.text, STARTUP_INPUT);
                let e = c
                    .measurement_take_input(window, cx)
                    .unwrap()
                    .expect("actual child/layout evidence missing");
                assert_eq!(e.text_sha256, digest(STARTUP_INPUT));
                assert!(e.update_elapsed_ms >= e.handler_elapsed_ms);
                assert!(e.visible_bounds[2] > 0. && e.visible_bounds[3] > 0.);
                assert!(c.measurement_take_input(window, cx).unwrap().is_none());
            })
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn actual_marked_ime_withholds_fact_until_engine_commit_and_child_layout(
        cx: &mut TestAppContext,
    ) {
        let (handle, c, _) = setup(cx, true);
        arm(cx, handle, &c);
        let input = cx.update(|cx| c.read(cx).input.clone());
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |input, cx| {
                input.replace_and_mark_text_in_range(
                    Some(0..0),
                    STARTUP_INPUT,
                    Some(
                        STARTUP_INPUT.encode_utf16().count()..STARTUP_INPUT.encode_utf16().count(),
                    ),
                    window,
                    cx,
                )
            })
        })
        .unwrap();
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert!(c.measurement_take_input(window, cx).unwrap().is_none())
            })
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |input, cx| {
                input.replace_text_in_range(None, STARTUP_INPUT, window, cx)
            })
        })
        .unwrap();
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert!(c.measurement_take_input(window, cx).unwrap().is_some())
            })
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn queued_extra_edit_and_actual_parent_clipping_cannot_complete_target(
        cx: &mut TestAppContext,
    ) {
        let (handle, c, h) = setup(cx, true);
        arm(cx, handle, &c);
        let input = cx.update(|cx| c.read(cx).input.clone());
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |input, cx| {
                input.replace_text_in_range(None, STARTUP_INPUT, window, cx);
                input.replace_text_in_range(None, " extra", window, cx);
            })
        })
        .unwrap();
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert!(c.measurement_take_input(window, cx).unwrap().is_none())
            })
        })
        .unwrap();
        cx.update(|cx| {
            h.update(cx, |h, cx| {
                h.clipped = true;
                cx.notify();
            })
        });
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |input, cx| {
                let n = input.value().encode_utf16().count();
                input.replace_text_in_range(Some(0..n), STARTUP_INPUT, window, cx);
            })
        })
        .unwrap();
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert!(
                    c.measurement_take_input(window, cx).unwrap().is_none(),
                    "offscreen/clip-only render must not be evidence"
                )
            })
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn programmatic_engine_value_and_ordinary_sync_are_not_user_input_evidence(
        cx: &mut TestAppContext,
    ) {
        let (handle, c, _) = setup(cx, true);
        arm(cx, handle, &c);
        let input = cx.update(|cx| c.read(cx).input.clone());
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |input, cx| input.set_value(STARTUP_INPUT, window, cx))
        })
        .unwrap();
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert_eq!(c.model.draft.text, "");
                assert!(c.measurement_take_input(window, cx).unwrap().is_none());
            })
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| c.sync(window, cx))
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert_eq!(c.input.read(cx).value(), "");
                assert!(
                    c.measurement_take_input(window, cx).is_err(),
                    "actual sync must fence a pending input rather than emit evidence"
                );
            })
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn actual_disabled_engine_denies_arm_but_preserves_completed_fact(cx: &mut TestAppContext) {
        let (handle, c, _) = setup(cx, true);
        let input = cx.update(|cx| c.read(cx).input.clone());
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                let o = owner();
                let epoch = c.measurement_layout_epoch();
                input.update(cx, |i, cx| i.set_disabled(true, cx));
                assert!(c
                    .measurement_arm_startup(
                        InputRequest {
                            action_id: "startup".into(),
                            view: o.view,
                            source_id: o.source_id,
                            baseline_revision: 1,
                            input_serial: 1,
                            layout_epoch: epoch
                        },
                        window,
                        cx
                    )
                    .is_err());
            })
        })
        .unwrap();
        let (handle, c, _) = setup(cx, true);
        arm(cx, handle, &c);
        let input = cx.update(|cx| c.read(cx).input.clone());
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |i, cx| {
                i.replace_text_in_range(None, STARTUP_INPUT, window, cx)
            })
        })
        .unwrap();
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                input.update(cx, |i, cx| i.set_disabled(true, cx));
                assert!(c.measurement_take_input(window, cx).unwrap().is_some());
            })
        })
        .unwrap();
    }
    #[gpui_kit::test]
    fn actual_clipping_after_matching_update_preserves_historical_fact(cx: &mut TestAppContext) {
        let (handle, c, h) = setup(cx, true);
        arm(cx, handle, &c);
        let input = cx.update(|cx| c.read(cx).input.clone());
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |i, cx| {
                i.replace_text_in_range(None, STARTUP_INPUT, window, cx)
            })
        })
        .unwrap();
        draw(cx, handle);
        cx.update(|cx| {
            h.update(cx, |h, cx| {
                h.clipped = true;
                cx.notify();
            })
        });
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert!(c.measurement_take_input(window, cx).unwrap().is_some())
            })
        })
        .unwrap();
    }

    #[gpui_kit::test]
    fn dirty_clipped_parent_stays_pending_until_fresh_visible_paint_and_pre_ack_input_is_not_replayed(
        cx: &mut TestAppContext,
    ) {
        let (handle, c, h) = setup(cx, true);
        cx.update(|cx| {
            h.update(cx, |h, cx| {
                h.clipped = true;
                cx.notify();
            })
        });
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                let o = owner();
                let epoch = c.measurement_layout_epoch();
                c.measurement_arm_startup(
                    InputRequest {
                        action_id: "startup".into(),
                        view: o.view,
                        source_id: o.source_id,
                        baseline_revision: 1,
                        input_serial: 1,
                        layout_epoch: epoch,
                    },
                    window,
                    cx,
                )
                .unwrap();
                assert_eq!(
                    c.measurement_arm_status(window, cx).unwrap(),
                    CodeArmStatus::Pending
                );
            })
        })
        .unwrap();
        let input = cx.update(|cx| c.read(cx).input.clone());
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |i, cx| {
                i.replace_text_in_range(None, STARTUP_INPUT, window, cx)
            })
        })
        .unwrap();
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert_eq!(
                    c.measurement_arm_status(window, cx).unwrap(),
                    CodeArmStatus::Pending
                )
            })
        })
        .unwrap();
        cx.update(|cx| {
            h.update(cx, |h, cx| {
                h.clipped = false;
                cx.notify();
            })
        });
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert_eq!(
                    c.measurement_arm_status(window, cx).unwrap(),
                    CodeArmStatus::Armed
                );
                assert!(c.measurement_take_input(window, cx).unwrap().is_none());
            })
        })
        .unwrap();
        cx.update_window(handle, |_, window, cx| {
            input.update(cx, |i, cx| {
                let n = i.value().encode_utf16().count();
                i.replace_text_in_range(Some(0..n), "temporary", window, cx);
                let n = i.value().encode_utf16().count();
                i.replace_text_in_range(Some(0..n), STARTUP_INPUT, window, cx);
            })
        })
        .unwrap();
        draw(cx, handle);
        cx.update_window(handle, |_, window, cx| {
            c.update(cx, |c, cx| {
                assert!(c.measurement_take_input(window, cx).unwrap().is_some())
            })
        })
        .unwrap();
    }
}
