#[test]
#[ignore = "Requires an explicitly selected and hash-pinned sealed compatibility package for Work write authority."]
fn saved_document_prints_real_pdf_and_editable_word_with_original_media() {
    verify_office("document");
}
#[test]
#[ignore = "Requires an explicitly selected and hash-pinned sealed compatibility package for Work write authority."]
fn saved_presentation_writes_editable_powerpoint_with_original_chart_data() {
    verify_office("slides");
}
#[test]
#[ignore = "Requires a hash-pinned Work package and the original isolated Electron artboard renderer."]
fn saved_artboards_render_on_windows_and_match_original_pixels() {
    for kind in ["design", "image"] {
        verify_office(kind);
    }
}
#[test]
#[ignore="Requires a pinned original Work media package and isolated Electron renderer."]
fn saved_motion_writes_verified_animated_gif_and_h264_movie() {
    verify_office("motion");
}
#[test]
#[ignore="Requires pinned original Work media and Windows H.264."]
fn saved_image_timeline_exports_ordered_cropped_video(){verify_office("video");}
#[test]
#[ignore="Requires pinned original Work media and Windows H.264/AAC."]
fn saved_footage_and_sound_export_both_verified_streams(){verify_office("footage");}
#[test]
#[ignore="Requires pinned original Work Unicode canvas and Windows H.264."]
fn saved_video_titles_and_stacked_unicode_captions_follow_original_glyphs(){verify_office("captions");}
#[test]
#[ignore="Verifies original local audio/video ingest with an explicitly pinned offline Work media package."]
fn selected_av_media_import_reopens_in_original_service(){verify_office("media-import");}
#[test]
#[ignore="Requires the explicit hash-pinned Work package and original isolated Windows artboard renderer."]
fn selected_canvas_returns_original_pixels_without_exporting(){verify_office("canvas");}
#[test]
#[ignore="Compare native timeline previews to the original Work motion compositor and video encoder."]
fn timed_motion_and_footage_previews_match_original_frames(){verify_office("motion-preview");verify_office("video-preview");}
#[test]
#[ignore="Requires a hash-pinned local Work package, script-disabled WebView2 and the original renderer."]
fn saved_legacy_artifacts_match_original_pdf_pages_html_and_motion_frames(){verify_office("legacy-outputs");}
fn verify_office(kind: &str) {
    let video=matches!(kind,"video"|"footage"|"captions"|"video-preview");
    let slides = kind == "slides";
    let artboard = matches!(kind, "design" | "image" | "canvas");
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use musebench_core::work::document_print::source::Format;
    use musebench_platform::{
        artifact::validate_ordinary_code_inputs,
        ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
        ordinary_profile::{OrdinaryProfile, OrdinaryWorkLibrary, WorkPackage, WorkSaveError},
        process::OrdinaryWorker,
    };
    use sha2::{Digest, Sha256};
    use std::{
        env,
        fs::{self, OpenOptions},
        io::Write,
        path::{Path, PathBuf},
        process::Command,
        sync::Arc,
    };
    let selected =
        env::var_os("MUSEBENCH_WORK_PRINT_PACKAGE").expect("Explicit test package required");
    let hash =
        env::var("MUSEBENCH_WORK_PRINT_MANIFEST").expect("Explicit manifest digest required");
    let binary = Path::new(&selected).join("MuseBenchPilot.exe");
    let authority =
        match musebench_platform::artifact::validate_native_only_if_present(&binary, Some(&hash))
            .unwrap()
        {
            Some(sealed) => WorkPackage::Native(Arc::new(sealed)),
            None => WorkPackage::Full(Arc::new(
                validate_ordinary_code_inputs(Path::new(&selected), &hash).unwrap(),
            )),
        };
    let target = fs::canonicalize(env::var_os("CARGO_TARGET_DIR").unwrap()).unwrap();
    let target = target.to_str().unwrap();
    let target = Path::new(target.strip_prefix(r"\\?\").unwrap_or(target));
    let mut token = [0u8; 16];
    getrandom::fill(&mut token).unwrap();
    let base = target.join(format!(
        "work-print-{}",
        token.iter().map(|v| format!("{v:02x}")).collect::<String>()
    ));
    fs::create_dir(&base).unwrap();
    let profile_path = base.join("profile");
    let intent = OrdinaryLaunchIntent::parse(
        &[
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            profile_path.to_str().unwrap().into(),
        ],
        UnverifiedOwnerClaim {
            generation: Some("work-print-test"),
            capability: Some(&"a".repeat(64)),
        },
    )
    .unwrap();
    let profile =
        Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
    OrdinaryWorker::initialize_new_workspace(profile.clone()).unwrap();
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(if kind=="legacy-outputs"{"../../../test/fixtures/native-work-legacy-outputs.mjs"}else if kind=="media-import" {
        "../../../test/fixtures/native-work-managed-av.mjs"
    }else if video {
        "../../../test/fixtures/native-work-cold-video.mjs"
    }else if matches!(kind,"motion"|"motion-preview") {
        "../../../test/fixtures/native-work-cold-motion-gif.mjs"
    }else if artboard {
        "../../../test/fixtures/native-work-cold-artboard.mjs"
    } else if slides {
        "../../../test/fixtures/native-work-cold-pptx.mjs"
    } else {
        "../../../test/fixtures/native-work-cold-print.mjs"
    });
    let original = |mode| {
        let result = Command::new("node")
            .arg(&script)
            .arg(&profile_path)
            .arg(mode)
            .arg(if kind=="canvas"{"image"}else{kind})
            .env("MUSEBENCH_WORK_COMPARE_ORIGINAL",if kind=="canvas"{"1"}else{"0"})
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        serde_json::from_slice::<serde_json::Value>(&result.stdout).unwrap()
    };
    let oracle = original("seed");
    let id = oracle["itemId"].as_str().unwrap();
    let mut library = OrdinaryWorkLibrary::open(profile).unwrap();
    library.list("", None, None).unwrap();
    if kind=="legacy-outputs"{
        use musebench_core::work::{legacy_output::Format as Legacy,json::js_stringify};
        for (kind,id) in oracle["items"].as_object().unwrap(){
            let id=id.as_str().unwrap();
            let artifact=library.legacy_artifact(id).unwrap();
            let digest=Sha256::digest(js_stringify(artifact.value()).unwrap()).into();
            for format in [Legacy::Html,Legacy::Pdf,Legacy::Mp4]{
                if format==Legacy::Mp4&&kind!="motion"{continue;}
                let mut file=OpenOptions::new().read(true).write(true).create_new(true).open(base.join(format!("{kind}.{}",format.extension()))).unwrap();
                library.export_legacy_rendered(&authority,id,digest,format,true,&mut file,||true,|job|super::legacy::render(job,&||true).map_err(|e|{eprintln!("Legacy output: {e}");WorkSaveError::Compatibility})).unwrap();
            }
        }
        drop(library);println!("Original Work output comparison at {}: {}",base.display(),original("verify"));return;
    }
    let opening=library.document(id, 0, 0, 0).unwrap();
    if matches!(kind,"motion-preview"|"video-preview"){
        let ticks:&[u64]=if kind=="motion-preview"{&[250,500,750]}else{&[3750,8750,13750]};
        assert!(library.preview_saved_frame(&authority,id,0,u64::MAX,||true,|_,_|panic!("Out-of-bounds playhead")).is_err());
        for &tick in ticks{
            let bytes=library.preview_saved_frame(&authority,id,0,tick,||true,|s,t|{
                if kind=="video-preview"{assert!(s.assets.values().all(|a|!a.media_type.starts_with("audio/")));}
                super::frame_preview(s,t,&||true).map_err(|e|{eprintln!("{e}");WorkSaveError::Compatibility})
            }).unwrap();
            fs::write(base.join(format!("preview-{tick}.png")),bytes).unwrap();
        }
        assert!(library.document(id,0,0,0).is_ok());drop(library);
        println!("{} {}",base.display(),original("verify-preview"));return;
    }
    if kind=="canvas" {
        let board=opening.controls.boards.as_ref().unwrap().active.clone();
        assert!(library.preview_saved_scene(&authority,id,0,oracle["otherBoard"].as_str().unwrap(),||true,|_,_|panic!("Unselected canvas reached renderer")).is_err());
        let image=library.preview_saved_scene(&authority,id,0,&board,||true,|saved,surface|super::scene_preview(saved,surface,false,&||true).map_err(|e|{eprintln!("{e}");WorkSaveError::Compatibility})).unwrap();
        let before=library.preview_saved_scene(&authority,id,0,&board,||true,|saved,surface|super::scene_preview(saved,surface,true,&||true).map_err(|e|{eprintln!("{e}");WorkSaveError::Compatibility})).unwrap();
        assert!(image!=before);fs::write(base.join("unadjusted.png"),before).unwrap();
        assert!(library.document(id,0,0,0).is_ok());drop(library);
        assert!(!base.join("selected.png").exists());fs::write(base.join("selected.png"),image).unwrap();
        let verified=original("verify");println!("{} {}",base.display(),verified);return;
    }
    if kind=="media-import"{
        for (i,name) in oracle["names"].as_array().unwrap().iter().enumerate(){
            let selected=std::fs::File::open(base.join(name.as_str().unwrap())).unwrap();
            let receipt=library.import_selected_media(&authority,id,i as u64,selected,None,||true,|b,ext|super::probe_selected_media(b,ext,&||true).map_err(|s|{eprintln!("Native media probe: {s}");WorkSaveError::Compatibility})).unwrap();
            library.open_written(&receipt,"Managed originals","video").unwrap();
        }
        drop(library);let verified=original("verify");assert_eq!(verified["evidence"].as_array().unwrap().len(),3);println!("{} {verified}",base.display());return;
    }
    let formats: &[(&str, Format, &str, bool)] = if video{&[("selected.mp4",Format::VideoMp4,"",true)]}else if kind=="motion"{
        &[("selected.gif",Format::MotionGif,"",true),("selected.mp4",Format::MotionMp4,"",false)]
    }else if kind == "image" {
        &[("selected.png", Format::ArtboardPng, "", true)]
    } else if artboard {
        &[
            ("selected.png", Format::ArtboardPng, "", true),
            ("workspace.jpeg", Format::ArtboardJpeg, "", false),
            ("selected.webp", Format::ArtboardWebp, "", true),
            ("resized.png", Format::ArtboardPng, "", true),
            ("selected.pdf", Format::ArtboardPdf, "", true),
            ("all.pdf", Format::ArtboardPdf, "", false),
            ("range.pdf", Format::ArtboardPdf, "2", true),
        ]
    } else if slides {
        &[
            ("selected.pptx", Format::Pptx, "", true),
            ("workspace.pptx", Format::Pptx, "", false),
            ("range.pptx", Format::Pptx, "3,2-3", true),
            ("slides.pdf", Format::SlidePdf, "", false),
            ("last-slide.pdf", Format::SlidePdf, "3,2-3", true),
        ]
    } else {
        &[
            ("selected.docx", Format::Docx, "", true),
            ("selected.pdf", Format::Pdf, "", true),
            ("range.pdf", Format::Pdf, "2", false),
        ]
    };
    for &(name, fmt, range, selected) in formats {
        use musebench_core::work::artboard_settings::{Boards, Options, Target};
        let mut options = Options::default();
        if video {options.width=Some(720);options.height=Some(720);options.motion_fps=Some(24);options.video=musebench_core::work::video_export::VideoOptions{start_tick:Some(3750),end_tick:Some(18750),omit_captions:kind!="captions",quality:musebench_core::work::video_export::Quality::High};}
        if kind=="motion" {options.width=Some(192);options.height=Some(128);options.motion_fps=Some(12);}
        if name == "last-slide.pdf" {
            options.width = Some(480);
            options.height = Some(256);
        }
        if artboard {
            match name {
                "resized.png" => {
                    options.boards = Boards::One(oracle["otherBoard"].as_str().unwrap().into());
                    options.width = Some(112);
                    options.height = Some(80);
                    options.transparent = true;
                }
                "all.pdf" | "range.pdf" => {
                    options.boards = Boards::All;
                    options.dpi = 192;
                    options.bleed = 3;
                    options.margin = 9;
                    options.crop_marks = true;
                }
                _ => {}
            }
        }
        let path = base.join(name);
        let mut file = selected.then(|| {
            OpenOptions::new()
                .create_new(true)
                .read(true)
                .write(true)
                .open(&path)
                .unwrap()
        });
        if let Some(file) = &mut file {
            file.write_all(b"Old reviewed output").unwrap();
        }
        let out = library
            .export_with_settings(
                &authority,
                id,
                0,
                fmt,
                &options,
                range,
                file.as_mut(),
                || true,
                |source| {
                    if fmt==Format::VideoMp4 {
                        let plan=musebench_core::work::video_export::Plan::from_saved(&source.document,&options.video,720,720,24).unwrap();
                        assert_eq!(serde_json::json!(plan.clips.iter().map(|c|&c["id"]).collect::<Vec<_>>()),oracle["clipIds"]);assert_eq!((plan.start,plan.end,plan.count),(3750,18750,12));
                    }else if matches!(fmt,Format::MotionGif|Format::MotionMp4) {
                        let plan=musebench_core::work::artboard_export::motion::Plan::new(source,192,128,12,|b|STANDARD.encode(b),crate::work_artboard_capture::inter_css).unwrap();
                        let frames=(0..plan.count).map(|i|format!("{:x}",Sha256::digest(plan.frame(i).unwrap()))).collect::<Vec<_>>();
                        assert_eq!(serde_json::json!(frames),oracle["frames"]);
                    }else if artboard {
                        let encode = |v: &[u8]| STANDARD.encode(v);
                        let html = if fmt == Format::ArtboardPdf {
                            musebench_core::work::artboard_pdf::prepare(
                                source,
                                &options,
                                range,
                                encode,
                                crate::work_artboard_capture::inter_css,
                            )
                        } else {
                            musebench_core::work::artboard_export::prepare_board(
                                source,
                                options.selection(&source.document["data"], false).unwrap()[0],
                                &options,
                                if fmt == Format::ArtboardJpeg {
                                    Target::OpaqueRaster
                                } else {
                                    Target::AlphaRaster
                                },
                                encode,
                                crate::work_artboard_capture::inter_css,
                            )
                        }
                        .unwrap()
                        .html;
                        assert_eq!(
                            format!("{:x}", Sha256::digest(html.as_bytes())),
                            oracle["html"][name]
                        );
                    } else if fmt == Format::SlidePdf {
                        let html = musebench_core::work::slide_export::prepare_pdf(
                            source,
                            &options,
                            range,
                            |v| STANDARD.encode(v),
                            crate::work_artboard_capture::inter_css,
                        )
                        .unwrap()
                        .html;
                        assert_eq!(
                            format!("{:x}", Sha256::digest(html.as_bytes())),
                            oracle["html"][name]
                        );
                    } else if slides {
                        assert_eq!(
                            serde_json::json!(crate::work_pptx::warnings(source, range).unwrap()),
                            oracle[if range.is_empty() {
                                "warnings"
                            } else {
                                "rangeWarnings"
                            }]
                        );
                    } else {
                        let html = source.html(|v| STANDARD.encode(v)).unwrap();
                        assert_eq!(
                            format!("{:x}", Sha256::digest(html.html.as_bytes())),
                            oracle["html"]
                        );
                        assert_eq!(html.pages as u64, oracle["pages"]);
                        eprintln!(
                            "Rendering {name} with {} pages, {} images and {} charts",
                            html.pages, html.images, html.charts
                        );
                    }
                    super::render_with_settings(source, fmt, range, &options).map_err(|e| {
                        eprintln!("{e}");
                        WorkSaveError::Rejected
                    })
                },
            )
            .unwrap();
        drop(file);
        if let Some(workspace) = out.0 {
            assert_eq!(fs::metadata(&workspace).unwrap().len(), out.1 as u64);
            fs::copy(&workspace, &path).unwrap();
        }
        assert_eq!(fs::metadata(&path).unwrap().len(), out.1 as u64);
        if matches!(fmt,Format::VideoMp4|Format::MotionGif|Format::MotionMp4) {
            // Exercise both output owners without repeating the same encoder work.
            let bytes=fs::read(&path).unwrap();
            let second=base.join(format!("other-{}",fmt.extension()));
            let mut opposite=(!selected).then(|| OpenOptions::new().create_new(true).read(true).write(true).open(&second).unwrap());
            let (workspace,size)=library.export_with_settings(&authority,id,0,fmt,&options,range,opposite.as_mut(),||true,|_|Ok(bytes.clone())).unwrap();
            drop(opposite);
            assert_eq!(size,bytes.len());
            assert_eq!(fs::read(workspace.unwrap_or(second)).unwrap(),bytes);
        }
    }
    if video {
        let original=base.join("unchanged.mp4");fs::write(&original,b"Retain the selected file").unwrap();
        let mut selected_file=OpenOptions::new().read(true).write(true).open(&original).unwrap();
        let mut invalid=musebench_core::work::artboard_settings::Options::default();invalid.video.start_tick=Some(u64::MAX);
        assert!(library.export_with_settings(&authority,id,0,Format::VideoMp4,&invalid,"",Some(&mut selected_file),||true,|_|panic!("Invalid range reached output")).is_err());
        assert!(library.export_with_settings(&authority,id,0,Format::VideoMp4,&Default::default(),"",Some(&mut selected_file),||false,|_|panic!("Cancelled video reached output")).is_err());
        drop(selected_file);assert_eq!(fs::read(original).unwrap(),b"Retain the selected file");
    }
    if slides {
        for (format, range) in [
            (Format::SlidePdf, "2"),
            (Format::Pptx, "01"),
            (Format::Pptx, "1-4"),
        ] {
            let dest = base.join("preserved.bin");
            fs::write(&dest, b"Reviewed original output").unwrap();
            let mut dest_file = OpenOptions::new()
                .read(true)
                .write(true)
                .open(&dest)
                .unwrap();
            assert!(
                library
                    .export_with_settings(
                        &authority,
                        id,
                        0,
                        format,
                        &Default::default(),
                        range,
                        Some(&mut dest_file),
                        || true,
                        |_| panic!("Invalid slide selection reached file rendering")
                    )
                    .is_err()
            );
            drop(dest_file);
            assert_eq!(fs::read(dest).unwrap(), b"Reviewed original output");
        }
    }
    drop(library);
    let checked = original("verify");
    println!(
        "Evidence {}. Independent original Office readback: {checked}",
        base.display()
    );
}

#[test]
#[ignore = "Runs the actual isolated Windows print renderer."]
fn real_print_layout_rejects_clipping_and_broken_images() {
    use musebench_core::work::document_print::PrintHtml;
    fn checked(body: &str, images: u32, charts: u32) -> String {
        let directory = super::PrivatePrint::create().unwrap();
        let html = format!(
            r#"<!doctype html><html><head><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:"><style>.page{{height:180px;width:300px;padding:20px;box-sizing:border-box;overflow:hidden}}</style></head><body><section class="page">{body}</section></body></html>"#
        );
        let request = PrintHtml {
            html,
            pages: 1,
            images,
            charts,
            width: 225.0,
            height: 135.0,
        };
        crate::work_pdf_render::print_document(&directory.path, request, String::new()).unwrap_err()
    }
    for (body, images, charts, expected) in [
        (
            r#"<p style="height:150px">Exceeds the page's bottom padding</p>"#,
            0,
            0,
            "PDF content extends below the print area",
        ),
        (
            r#"<p style="width:30px;white-space:nowrap">This line overflows a narrow paragraph</p>"#,
            0,
            0,
            "PDF content overflows its horizontal bounds",
        ),
        (
            r#"<img alt="bad" style="width:5px;height:5px" src="data:image/png;base64,YmFk">"#,
            1,
            0,
            "PDF image could not be decoded within its limits",
        ),
        (
            r#"<figure><svg width="10" height="10"></svg></figure>"#,
            0,
            1,
            "PDF chart has no visible geometry",
        ),
    ] {
        assert_eq!(checked(body, images, charts), expected);
    }
}

#[test]
#[ignore = "Starts the isolated Windows print renderer on a private desktop."]
fn native_word_spacing_renders_a_selected_page() {
    use musebench_core::work::document_print::source::{
        LineSpacing, ParagraphAlignment, ParagraphLayout, Saved,
    };
    use std::collections::BTreeMap;
    let saved = Saved {
        assets: BTreeMap::new(),
        document: serde_json::json!({"title":"Spacing fixture","data":{
            "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
                "marginLeft":50,"marginRight":50,"header":"","footer":"","pageNumbers":false},
            "blocks":[{"id":"intro","type":"paragraph","runs":[{"text":"Hello world. ".repeat(200)}]}]
        }}),
    };
    let layouts = BTreeMap::from([("intro".to_owned(), ParagraphLayout {
        before: Some(240), after: Some(180), alignment: Some(ParagraphAlignment::Justify),
        line: Some(LineSpacing::Exact(480)),
    })]);
    let html = saved.html_with_layout(|_| unreachable!(), Some(&layouts)).unwrap();
    assert!(html.pages > 2);
    let range = super::page_range("2", html.pages).unwrap();
    let directory = super::PrivatePrint::create().unwrap();
    let bytes = crate::work_pdf_render::print_document(&directory.path, html, range).unwrap();
    assert!(bytes.starts_with(b"%PDF-") && bytes.windows(5).any(|w| w == b"%%EOF"));
}

#[test]
#[ignore = "Starts the native Windows print renderer. Run on a private desktop."]
fn native_print_preserves_visible_running_text_across_pages() {
    use musebench_core::work::document_print::source::Saved;
    let saved = Saved {
        assets: Default::default(),
        document: serde_json::json!({"title":"Running text fixture","data":{
            "page":{"width":500,"height":700,"marginTop":50,"marginBottom":50,
                "marginLeft":50,"marginRight":50,"header":"HeaderExample",
                "footer":"FooterExample","pageNumbers":true},
            "blocks":[
                {"id":"intro","type":"paragraph","runs":[{"text":format!("FirstMarker {}", "Body text. ".repeat(300))}]},
                {"id":"end","type":"paragraph","runs":[{"text":"FinalMarker"}]}
            ]
        }}),
    };
    let html = saved.html(|_| unreachable!()).unwrap();
    let pages = html.pages;
    assert!(pages > 1);
    let directory = super::PrivatePrint::create().unwrap();
    let bytes = crate::work_pdf_render::print_document(&directory.path, html, String::new()).unwrap();
    assert!(bytes.starts_with(b"%PDF-") && bytes.windows(5).any(|w| w == b"%%EOF"));
    // Optional fixture-only output for independent PDF text and tag inspection.
    if std::env::var_os("MUSEBENCH_PRINT_FIXTURE_OUTPUT").is_some() {
        use base64::Engine;
        println!("PRINT_FIXTURE {pages} {}", base64::engine::general_purpose::STANDARD.encode(bytes));
    }
}
