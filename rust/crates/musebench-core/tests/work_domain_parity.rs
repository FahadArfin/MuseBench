use musebench_core::work::{
    json::{check_json_budget, js_json_utf16_len, js_json_utf8_len, js_stringify, utf16_len},
    WorkContext, WorkError,
};
use serde_json::{json, Value};

#[test]
fn document_envelope_assets_and_generated_origin_differential() {
    use musebench_core::work::{self, compat::NoCompatibility};
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-migration/work-domain/cases.json"
    ))
    .unwrap();
    let mut checked = 0;
    for case in fixture["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["id"].as_str().unwrap().starts_with("document-"))
    {
        let request = &case["request"];
        let before = request.clone();
        let mut context = WorkContext {
            now: request["now"].as_str().unwrap().into(),
            ids: vec![],
            next_id: 0,
        };
        let result = work::call(
            request["module"].as_str().unwrap(),
            request["export"].as_str().unwrap(),
            request["args"].as_array().unwrap(),
            &mut context,
            &mut NoCompatibility,
        );
        assert_eq!(
            work::envelope(result, &context),
            case["expected"],
            "case {}",
            case["id"]
        );
        assert_eq!(request, &before, "caller input changed");
        checked += 1;
    }
    assert!(checked > 100, "document differential fixture missing");
}

#[test]
fn document_all_six_envelopes_factories_and_immutable_batches() {
    check_scene_image_cases("envelope-");
}

#[test]
fn json_budget_utf16_depth_values_and_bytes() {
    assert_eq!(utf16_len("a😀"), 3);
    let mut value = Value::Null;
    for _ in 0..48 {
        value = json!([value]);
    }
    assert!(check_json_budget(&value).is_ok());
    assert!(check_json_budget(&json!([value]))
        .unwrap_err()
        .message
        .ends_with("document structural limit exceeded"));
    assert!(check_json_budget(&Value::Array(vec![Value::Null; 249999])).is_ok());
    assert_eq!(
        check_json_budget(&Value::Array(vec![Value::Null; 250000]))
            .unwrap_err()
            .path
            .as_deref(),
        Some("document.249999")
    );
    assert!(check_json_budget(&json!("a".repeat(16 * 1024 * 1024 - 2))).is_ok());
    assert!(check_json_budget(&json!("a".repeat(16 * 1024 * 1024 - 1)))
        .unwrap_err()
        .message
        .ends_with("document byte limit exceeded"));
    assert_eq!(js_json_utf8_len(&json!("😀")).unwrap(), 6);
    assert_eq!(js_json_utf16_len(&json!("😀")).unwrap(), 4);
    let escaped = "\n".repeat((16 * 1024 * 1024 - 2) / 2);
    assert!(check_json_budget(&json!(escaped)).is_ok());
    assert_eq!(
        check_json_budget(&json!(escaped + "a"))
            .unwrap_err()
            .path
            .as_deref(),
        Some("document")
    );
    assert_eq!(js_stringify(&json!(-0.0)).unwrap(), "0");
}

#[test]
fn errors_preserve_order_and_bounded_fields() {
    for (input, path) in [
        (
            r#"{"10":{"prototype":0},"2":{"constructor":0}}"#,
            "document.2",
        ),
        (
            r#"{"z":{"prototype":0},"a":{"constructor":0}}"#,
            "document.z",
        ),
    ] {
        assert_eq!(
            check_json_budget(&serde_json::from_str::<Value>(input).unwrap()).unwrap_err(),
            WorkError::document(path, "unsafe field", None)
        );
    }
    let error = WorkError::document(&"😀".repeat(300), &"😀".repeat(600), None);
    assert_eq!(utf16_len(error.path.as_deref().unwrap()), 512);
    assert_eq!(utf16_len(&error.message), 1514);
    assert_eq!(error.code.as_deref(), Some("INVALID_DOCUMENT"));
    // A JS slice splitting a surrogate pair cannot become a Rust UTF-8 String losslessly.
    assert_eq!(
        WorkError::document(&format!("{}😀", "a".repeat(511)), "x", None)
            .code
            .as_deref(),
        Some("UNSUPPORTED_UTF16")
    );
}

#[test]
fn json_native_stringify_matches_javascript_fixture() {
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-migration/work-domain/cases.json"
    ))
    .unwrap();
    for case in fixture["serialization"].as_array().unwrap() {
        let value = &case["value"];
        assert_eq!(
            js_stringify(value).unwrap(),
            case["text"].as_str().unwrap(),
            "{}",
            case["id"]
        );
        assert_eq!(
            js_json_utf8_len(value).unwrap(),
            case["utf8"].as_u64().unwrap() as usize
        );
        assert_eq!(
            js_json_utf16_len(value).unwrap(),
            case["utf16"].as_u64().unwrap() as usize
        );
    }
}

#[test]
fn deterministic_ids_do_not_fall_back_to_randomness() {
    let mut context = WorkContext {
        now: "fixed".into(),
        ids: vec!["first".into(), "second".into()],
        next_id: 0,
    };
    assert_eq!(context.take_id().unwrap(), "first");
    assert_eq!(context.take_id().unwrap(), "second");
    assert!(context.take_id().is_err());
    assert_eq!(context.next_id, 2);
}

#[test]
fn javascript_rounding_retains_tie_and_negative_zero_semantics() {
    use musebench_core::work::json::js_round;
    for (value, expected) in [
        (-1.5, -1.0f64),
        (-0.5, -0.0),
        (-0.1, -0.0),
        (0.5, 1.0),
        (1.5, 2.0),
        (4503599627370496.0, 4503599627370496.0),
    ] {
        assert_eq!(js_round(value).to_bits(), expected.to_bits());
    }
}

fn check_scene_image_cases(prefix: &str) {
    use musebench_core::work::{self, compat::NoCompatibility};
    let mut fixture: Value = serde_json::from_str(include_str!(
        "../../../../test/fixtures/rust-migration/work-domain/cases.json"
    ))
    .unwrap();
    let mut checked = 0;
    for case in fixture["cases"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|c| c["id"].as_str().unwrap().starts_with(prefix))
    {
        // The archived validator predates horizontal bars. Pin both messages
        // and keep the full envelope and property-order comparisons below.
        if matches!(
            case["id"].as_str().unwrap(),
            "motion-review-array-like-charts-11"
                | "motion-review-utf16-pair"
                | "motion-review-utf16-both-units"
                | "motion-review-utf16-prefix-and-both-units"
                | "motion-review-utf16-bmp-control"
                | "motion-review-utf16-document"
        ) {
            let message = &mut case["expected"]["error"]["message"];
            assert_eq!(*message, "motion.scenes[0].nodes.2.chart.type: expected bar|line");
            *message = json!("motion.scenes[0].nodes.2.chart.type: expected bar|horizontalBar|line");
        }
        let request = &case["request"];
        let before = request.clone();
        let mut context = WorkContext {
            now: request["now"].as_str().unwrap().into(),
            ids: request["ids"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().into())
                .collect(),
            next_id: 0,
        };
        let result = work::call(
            request["module"].as_str().unwrap(),
            request["export"].as_str().unwrap(),
            request["args"].as_array().unwrap(),
            &mut context,
            &mut NoCompatibility,
        );
        let mut actual: Value =
            serde_json::from_str(&js_stringify(&work::envelope(result, &context)).unwrap())
                .unwrap();
        if let Some(tolerance) = case.get("numericTolerance") {
            for path in tolerance["paths"].as_array().unwrap() {
                let pointer = format!("/{}", path.as_str().unwrap().replace('.', "/"));
                let expected = case["expected"]
                    .pointer(&pointer)
                    .unwrap()
                    .as_f64()
                    .unwrap();
                let observed = actual.pointer(&pointer).unwrap().as_f64().unwrap();
                assert!(
                    (observed - expected).abs() <= tolerance["absolute"].as_f64().unwrap(),
                    "{} at {pointer}",
                    case["id"]
                );
                *actual.pointer_mut(&pointer).unwrap() =
                    case["expected"].pointer(&pointer).unwrap().clone();
            }
        }
        assert_eq!(actual, case["expected"], "case {}", case["id"]);
        if [
            "slides-",
            "blocks-",
            "slice-runs-",
            "video-",
            "captions-",
            "motion-",
            "envelope-",
        ]
        .iter()
        .any(|p| prefix.starts_with(p))
        {
            assert_eq!(
                js_stringify(&actual).unwrap(),
                js_stringify(&case["expected"]).unwrap(),
                "property order {}",
                case["id"]
            );
        }
        assert_eq!(request, &before, "caller input changed");
        checked += 1;
    }
    assert!(checked > 0, "missing scene/image cases");
}
#[test]
fn scene_operations_all_variants_and_locks() {
    check_scene_image_cases("scene-op-");
}
#[test]
fn scene_global_ids_styles_and_references() {
    check_scene_image_cases("scene-schema-");
    check_scene_image_cases("scene-envelope-");
    check_scene_image_cases("scene-factory-");
}
#[test]
fn image_original_asset_and_crop_bounds() {
    check_scene_image_cases("image-");
}

#[test]
fn scene_structural_maxima_and_global_node_count() {
    use musebench_core::work::{self, compat::NoCompatibility};
    let invoke = |name: &str, value: Value| {
        work::call(
            "work-documents",
            name,
            &[value],
            &mut WorkContext {
                now: String::new(),
                ids: vec![],
                next_id: 0,
            },
            &mut NoCompatibility,
        )
    };
    let nodes:Vec<Value>=(0..2001).map(|i|json!({"id":format!("node-{i}"),"type":"shape","x":0,"y":0,"width":1,"height":1,"rotation":0,"opacity":1,"locked":false,"hidden":false})).collect();
    assert!(invoke("validateSceneNodes", json!(&nodes[..2000])).is_ok());
    assert_eq!(
        invoke("validateSceneNodes", json!(nodes))
            .unwrap_err()
            .message,
        "nodes: expected array within limit 2000"
    );
    let mut boards:Vec<Value>=(0..101).map(|i|json!({"id":format!("board-{i}"),"name":"Board","width":1,"height":1,"background":"white","nodes":[]})).collect();
    assert!(invoke("validateDesignData", json!({"artboards":&boards[..100]})).is_ok());
    assert_eq!(
        invoke("validateDesignData", json!({"artboards":boards}))
            .unwrap_err()
            .message,
        "data.artboards: expected array within limit 100"
    );
    boards.truncate(6);
    for (i, board) in boards.iter_mut().take(5).enumerate() {
        board["nodes"] = json!((0..2000)
            .map(|j| {
                let mut n = nodes[j].clone();
                n["id"] = json!(format!("n-{i}-{j}"));
                n
            })
            .collect::<Vec<_>>());
    }
    assert!(invoke("validateDesignData", json!({"artboards":boards})).is_ok());
    boards[5]["nodes"] = json!([nodes[2000].clone()]);
    assert_eq!(
        invoke("validateDesignData", json!({"artboards":boards}))
            .unwrap_err()
            .message,
        "data.artboards: artboard/node limit exceeded"
    );
}

#[test]
fn scene_resize_nonfinite_output_is_boundary_only() {
    use musebench_core::work::{self, compat::NoCompatibility};
    let result = work::call(
        "work-scene-operations",
        "resizeArtboard",
        &[
            json!({"nodes":[],"margin":"not a number"}),
            json!(100),
            json!(100),
        ],
        &mut WorkContext {
            now: String::new(),
            ids: vec![],
            next_id: 0,
        },
        &mut NoCompatibility,
    );
    assert_eq!(result.unwrap_err().name, "UnsupportedWorkBoundary");
}

#[test]
fn scene_review_error_evaluation_order() {
    check_scene_image_cases("scene-review-");
}

#[test]
fn slides_all_operations_preserve_identity_and_bounds() {
    check_scene_image_cases("slides-");
}
#[test]
fn video_all_operations_linked_tracks_and_locks() {
    check_scene_image_cases("video-op-");
    check_scene_image_cases("video-locked-");
    check_scene_image_cases("video-error-");
}
#[test]
fn motion_all_operations_keyframe_guards() {
    check_scene_image_cases("motion-op-");
    check_scene_image_cases("motion-schema-");
    check_scene_image_cases("motion-signature-");
    check_scene_image_cases("motion-envelope-");
}
#[test]
fn motion_sampling_easing_loop_and_frames() {
    check_scene_image_cases("motion-sample-");
}
#[test]
fn motion_conversions_keep_editable_sources_and_ids() {
    check_scene_image_cases("motion-convert-");
}
#[test]
fn motion_review_raw_coercion_nonfinite_and_array_like_charts() {
    check_scene_image_cases("motion-review-");
}
#[test]
fn motion_structural_maxima_and_byte_budget() {
    use musebench_core::work::{motion, ValidationContext};
    let valid = |v: &Value| motion::validate(v, &mut ValidationContext::default());
    let mut ctx = WorkContext {
        now: String::new(),
        ids: vec!["scene".into()],
        next_id: 0,
    };
    let fresh = motion::create(&mut ctx).unwrap();
    let node = |i: usize| json!({"id":format!("n{i}"),"type":"text","x":0,"y":0,"width":100,"height":100,"rotation":0,"opacity":1,"locked":false,"hidden":false,"text":""});
    let mut d = fresh.clone();
    d["durationTicks"] = json!(120000);
    let mut scenes = vec![];
    for i in 0..120 {
        let mut s = fresh["scenes"][0].clone();
        s["id"] = json!(format!("s{i}"));
        s["startTicks"] = json!(i * 1000);
        s["durationTicks"] = json!(1000);
        scenes.push(s);
    }
    d["scenes"] = json!(scenes);
    assert!(valid(&d).is_ok());
    d["scenes"]
        .as_array_mut()
        .unwrap()
        .push(fresh["scenes"][0].clone());
    assert_eq!(
        valid(&d).unwrap_err().message,
        "motion.scenes must be an array of at most 120 entries."
    );
    d = fresh.clone();
    d["scenes"][0]["nodes"] = json!((0..2000).map(node).collect::<Vec<_>>());
    assert!(valid(&d).is_ok());
    d["scenes"][0]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(node(2000));
    assert_eq!(
        valid(&d).unwrap_err().message,
        "motion.scenes[0].nodes must be an array of at most 2000 entries."
    );
    d = fresh.clone();
    d["scenes"][0]["nodes"] = json!([node(0)]);
    d["scenes"][0]["tracks"] = json!([{"id":"track","nodeId":"n0","property":"x","keyframes":(0..2000).map(|i|json!({"id":format!("k{i}"),"tick":i,"value":1,"easing":"linear"})).collect::<Vec<_>>()}]);
    assert!(valid(&d).is_ok());
    d["scenes"][0]["tracks"][0]["keyframes"]
        .as_array_mut()
        .unwrap()
        .push(json!({}));
    assert_eq!(
        valid(&d).unwrap_err().message,
        "motion.scenes[0].tracks[0].keyframes must be an array of at most 2000 entries."
    );
    d = fresh.clone();
    d["scenes"][0]["nodes"] = json!((0..500).map(node).collect::<Vec<_>>());
    d["scenes"][0]["tracks"]=json!((0..500).flat_map(|i|["x","y","scaleX","scaleY","rotation","opacity"].map(move|p|json!({"id":format!("t{i}-{p}"),"nodeId":format!("n{i}"),"property":p,"keyframes":[]}))).collect::<Vec<_>>());
    assert!(valid(&d).is_ok());
    d["scenes"][0]["tracks"]
        .as_array_mut()
        .unwrap()
        .push(json!({}));
    assert_eq!(
        valid(&d).unwrap_err().message,
        "motion.scenes[0].tracks must be an array of at most 3000 entries."
    );
    d = fresh.clone();
    let make_text = |i| {
        let mut n = node(i);
        n["text"] = json!("a".repeat(100000));
        n
    };
    d["scenes"][0]["nodes"] = json!((0..80).map(make_text).collect::<Vec<_>>());
    assert!(valid(&d).is_ok());
    d["scenes"][0]["nodes"] = json!((0..84).map(make_text).collect::<Vec<_>>());
    assert_eq!(
        valid(&d).unwrap_err().message,
        "motion.data exceeds motion byte limit."
    );
    d = fresh.clone();
    d["durationTicks"] = json!(6000);
    let mut scenes = vec![];
    for i in 0..6 {
        let mut s = fresh["scenes"][0].clone();
        s["id"] = json!(format!("s{i}"));
        s["startTicks"] = json!(i * 1000);
        s["durationTicks"] = json!(1000);
        s["nodes"] = json!((0..2000).map(|j| node(i * 2000 + j)).collect::<Vec<_>>());
        scenes.push(s);
    }
    d["scenes"] = json!(&scenes[..5]);
    assert!(valid(&d).is_ok());
    d["scenes"] = json!(scenes);
    assert_eq!(
        valid(&d).unwrap_err().message,
        "motion.nodes exceeds total node limit."
    );
}
#[test]
fn video_frame_rounding_sampling_and_audio() {
    check_scene_image_cases("video-");
}
#[test]
fn captions_operations_subtitles_unicode_and_limits() {
    check_scene_image_cases("captions-");
}
#[test]
fn video_structural_max_plus_one_guards() {
    use musebench_core::work::{video, ValidationContext};
    let validate = |v: &Value| video::validate(v, &mut ValidationContext::default());
    let mut d = video::default_data();
    let track = d["tracks"][0].clone();
    d["tracks"] = json!((0..64)
        .map(|i| {
            let mut t = track.clone();
            t["id"] = json!(format!("t{i}"));
            t
        })
        .collect::<Vec<_>>());
    assert!(validate(&d).is_ok());
    let mut extra = track.clone();
    extra["id"] = json!("extra");
    d["tracks"].as_array_mut().unwrap().push(extra);
    assert_eq!(
        validate(&d).unwrap_err().message,
        "Invalid video tracks: expected array with at most 64 entries"
    );
    let mut ctx = WorkContext {
        now: String::new(),
        ids: vec![],
        next_id: 0,
    };
    let clip = video::call(
        "createVideoClip",
        &[json!({"id":"c","kind":"placeholder","duration":1})],
        &mut ctx,
    )
    .unwrap();
    d["tracks"] = json!([track]);
    d["tracks"][0]["clips"] = json!((0..10000)
        .map(|i| {
            let mut c = clip.clone();
            c["id"] = json!(format!("c{i}"));
            c
        })
        .collect::<Vec<_>>());
    assert!(validate(&d).is_ok());
    let mut extra = clip.clone();
    extra["id"] = json!("extra");
    d["tracks"][0]["clips"]
        .as_array_mut()
        .unwrap()
        .push(extra.clone());
    assert_eq!(
        validate(&d).unwrap_err().message,
        "Invalid video track.clips: expected array with at most 10000 entries"
    );
    d["tracks"][0]["clips"].as_array_mut().unwrap().pop();
    let mut t = d["tracks"][0].clone();
    t["id"] = json!("another");
    t["clips"] = json!([extra]);
    d["tracks"].as_array_mut().unwrap().push(t);
    assert_eq!(
        validate(&d).unwrap_err().message,
        "Invalid video clips: too many clips"
    );
    let caption = json!({"id":"c","start":0,"end":1,"text":"A","style":{"fontSize":48,"color":"#ffffff","background":"#000000","position":"bottom","safeArea":0.1}});
    let mut captions = (0..10000)
        .map(|i| {
            let mut c = caption.clone();
            c["id"] = json!(format!("c{i}"));
            c
        })
        .collect::<Vec<_>>();
    assert!(video::call("validateVideoCaptions", &[json!(captions)], &mut ctx).is_ok());
    captions.push(caption);
    assert_eq!(
        video::call("validateVideoCaptions", &[json!(captions)], &mut ctx)
            .unwrap_err()
            .message,
        "Invalid video captions: expected array with at most 10000 entries"
    );
    let scene = json!({"id":"s","title":"","duration":1,"narration":"","transition":"cut"});
    let mut scenes = (0..1000)
        .map(|i| {
            let mut c = scene.clone();
            c["id"] = json!(format!("s{i}"));
            c
        })
        .collect::<Vec<_>>();
    assert!(video::call("validateVideoStoryboard", &[json!(scenes)], &mut ctx).is_ok());
    scenes.push(scene);
    assert_eq!(
        video::call("validateVideoStoryboard", &[json!(scenes)], &mut ctx)
            .unwrap_err()
            .message,
        "Invalid video storyboard: expected array with at most 1000 entries"
    );
}
#[test]
fn captions_utf16_input_and_import_count_bounds() {
    use musebench_core::work::captions;
    let mut ctx = WorkContext {
        now: String::new(),
        ids: vec![],
        next_id: 0,
    };
    let text = format!("NOTE {}x", "😀".repeat((5 * 1024 * 1024 - 6) / 2));
    assert_eq!(utf16_len(&text), 5 * 1024 * 1024);
    assert_eq!(
        captions::call("importSubtitles", &[json!(text)], &mut ctx).unwrap(),
        json!([])
    );
    assert_eq!(
        captions::call("importSubtitles", &[json!(text + "x")], &mut ctx)
            .unwrap_err()
            .message,
        "Subtitle file too large"
    );
    let source = vec!["00:00.000 --> 00:00.001\na"; 10000].join("\n\n");
    assert_eq!(
        captions::call("importSubtitles", &[json!(source)], &mut ctx)
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        10000
    );
    assert_eq!(
        captions::call(
            "importSubtitles",
            &[json!(source + "\n\n00:00.000 --> 00:00.001\na")],
            &mut ctx
        )
        .unwrap_err()
        .message,
        "Invalid video captions: expected array with at most 10000 entries"
    );
}
#[test]
fn blocks_all_operations_page_and_content_limits() {
    check_scene_image_cases("blocks-");
}
#[test]
fn slice_runs_utf16_and_style() {
    check_scene_image_cases("slice-runs-");
}

fn document_budget_data(non_bmp: bool) -> Value {
    let mut data = json!({"page":{"width":595.28,"height":841.89,"marginTop":54,"marginRight":54,"marginBottom":54,"marginLeft":54,"header":"","footer":"","pageNumbers":true},"blocks":[]});
    let blocks = data["blocks"].as_array_mut().unwrap();
    let mut remaining = 8 * 1024 * 1024;
    for i in 0..84 {
        let mut b = json!({"id":format!("b{i}"),"type":"paragraph","runs":[{"text":""}]});
        let overhead = js_json_utf16_len(&b).unwrap();
        // Reserve the next block's overhead when the remaining text exceeds its run limit.
        let count = if i == 83 {
            remaining - overhead
        } else {
            100000
        };
        let text = if non_bmp {
            format!("{}{}", "😀".repeat(count / 2), "x".repeat(count % 2))
        } else {
            "漢".repeat(count)
        };
        b["runs"][0]["text"] = json!(text);
        remaining -= js_json_utf16_len(&b).unwrap();
        blocks.push(b);
    }
    assert_eq!(remaining, 0);
    data
}
#[test]
fn blocks_exact_utf16_sum_and_structural_limits() {
    use musebench_core::work::{blocks, ValidationContext};
    for non_bmp in [false, true] {
        let mut data = document_budget_data(non_bmp);
        assert_eq!(
            data["blocks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| js_json_utf16_len(b).unwrap())
                .sum::<usize>(),
            8 * 1024 * 1024
        );
        assert!(blocks::validate(&data, &mut ValidationContext::default()).is_ok());
        data["page"]["header"] = json!("😀".repeat(1000));
        data["provenance"] = json!({"sourceItemId":"source","sourceRevision":0,"conversion":"convert","losses":["x".repeat(2000)]});
        assert!(
            blocks::validate(&data, &mut ValidationContext::default()).is_ok(),
            "page/provenance are outside the block sum"
        );
        let text = data["blocks"][83]["runs"][0]["text"]
            .as_str()
            .unwrap()
            .to_owned()
            + "x";
        data["blocks"][83]["runs"][0]["text"] = json!(text);
        assert_eq!(
            blocks::validate(&data, &mut ValidationContext::default())
                .unwrap_err()
                .message,
            "Document blocks: document text size exceeds 8 MiB"
        );
    }
    let mut data = document_budget_data(false);
    data["blocks"] = json!((0..5000)
        .map(|i| json!({"id":format!("b{i}"),"type":"pageBreak"}))
        .collect::<Vec<_>>());
    assert!(blocks::validate(&data, &mut ValidationContext::default()).is_ok());
    data["blocks"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"extra","type":"pageBreak"}));
    assert_eq!(
        blocks::validate(&data, &mut ValidationContext::default())
            .unwrap_err()
            .message,
        "Document blocks: expected up to 5000 blocks"
    );
}
#[test]
fn slice_runs_surrogate_boundary_and_error_precedence() {
    use musebench_core::work::blocks;
    let mut ctx = WorkContext {
        now: String::new(),
        ids: vec![],
        next_id: 0,
    };
    let result = blocks::call(
        "sliceRuns",
        &[json!([{"text":"😀","bold":true}]), json!(0), json!(1)],
        &mut ctx,
    )
    .unwrap_err();
    assert_eq!(result.name, "UnsupportedWorkBoundary");
    let error = blocks::call(
        "sliceRuns",
        &[json!([{"text":"😀"},null]), json!(0), json!(1)],
        &mut ctx,
    )
    .unwrap_err();
    assert_eq!(error.name, "TypeError");
    assert_eq!(
        error.message,
        "Cannot read properties of null (reading 'text')"
    );
}
#[test]
fn checks_all_original_legacy_cases_without_a_worker() {
    check_scene_image_cases("compat-");
}

#[test]
fn compatibility_v1_is_read_only_and_future_is_preserved() {
    use musebench_core::work::{self, WorkCompatibility};
    struct Recording(Vec<(String, String, Vec<Value>)>);
    impl WorkCompatibility for Recording {
        fn call(&mut self, module: &str, export: &str, args: &[Value]) -> Result<Value, WorkError> {
            self.0.push((module.into(), export.into(), args.to_vec()));
            Ok(json!({"validated":true}))
        }
    }
    let mut adapter = Recording(vec![]);
    let mut context = WorkContext {
        now: String::new(),
        ids: vec![],
        next_id: 0,
    };
    let legacy = json!({"version":1,"kind":"slides","title":"Old","sections":[{"heading":"One","body":"Content"}],"opaque":true});
    let original = legacy.clone();
    assert_eq!(
        work::call(
            "work-documents",
            "readWorkDocumentValue",
            std::slice::from_ref(&legacy),
            &mut context,
            &mut adapter
        )
        .unwrap(),
        json!({"version":1,"kind":"slides","title":"Old","summary":"","sources":[],"metrics":[],"charts":[],
            "sections":[{"heading":"One","body":"Content"}],"scenes":[]})
    );
    assert_eq!(legacy, original);
    assert!(adapter.0.is_empty());
    let future = json!({"version":3,"kind":"design","data":{"sentinel":"preserve"}});
    let before = future.clone();
    let error = work::call(
        "work-documents",
        "readWorkDocumentValue",
        std::slice::from_ref(&future),
        &mut context,
        &mut adapter,
    )
    .unwrap_err();
    assert_eq!(error.code.as_deref(), Some("UNSUPPORTED_VERSION"));
    assert_eq!(future, before);
    assert!(adapter.0.is_empty());
}

#[test]
fn compatibility_allowlist_excludes_generic_execution() {
    use musebench_core::work::{self, compat::NoCompatibility};
    let mut context = WorkContext {
        now: String::new(),
        ids: vec![],
        next_id: 0,
    };
    for (module, export) in [
        ("work-artifacts", "constructor"),
        ("work-legacy-document", "eval"),
        ("node:fs", "readFileSync"),
        ("work-document-blocks", "escape"),
    ] {
        let error = work::call(
            module,
            export,
            &[json!("sentinel")],
            &mut context,
            &mut NoCompatibility,
        )
        .unwrap_err();
        assert_eq!(error.code.as_deref(), Some("UNSUPPORTED_EXPORT"));
    }
    for (export, kind) in [
        ("renderArtifactHtml", "Error"),
        ("demoArtifact", "Error"),
        ("artifactPrompt", "TypeError"),
    ] {
        assert!(!work::compat::is_retained_export("work-artifacts", export));
        let error = work::call(
            "work-artifacts",
            export,
            &[],
            &mut context,
            &mut NoCompatibility,
        )
        .unwrap_err();
        assert_eq!(error.name, kind);
    }
}

#[test]
fn slides_nonfinite_layout_is_explicit_boundary_after_id_consumption() {
    use musebench_core::work::slides;
    let mut context = WorkContext {
        now: String::new(),
        ids: vec!["s".into(), "n".into()],
        next_id: 0,
    };
    assert_eq!(
        slides::call(
            "slideLayout",
            &[json!("title"), json!("bad width")],
            &mut context
        )
        .unwrap_err()
        .name,
        "UnsupportedWorkBoundary"
    );
    assert_eq!(context.next_id, 2);
    context.next_id = 0;
    assert_eq!(
        slides::call(
            "createSlidesData",
            &[json!({"width":"bad width"})],
            &mut context
        )
        .unwrap_err()
        .message,
        "slides dimensions must be between 72 and 10000."
    );
    assert_eq!(context.next_id, 2);
    context.next_id = 0;
    assert!(slides::call(
        "slideLayout",
        &[json!("blank"), json!("bad width")],
        &mut context
    )
    .is_ok());
    assert_eq!(context.next_id, 1);
}
