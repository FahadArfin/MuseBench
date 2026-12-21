use super::*;
#[path="ordinary_startup_work_export_form.rs"]
pub(super) mod form;
#[path="ordinary_startup_work_motion_export.rs"]
pub(super) mod motion;
use musebench_platform::ordinary_profile::WorkSaveError;

impl WorkBrowse {
    pub(super) fn document_export_controls(
        &self,
        mut controls: Div,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        use gpui_kit::component::input::{Input, InputState};
        use musebench_core::work::document_print::source::Format;
        let busy = self.busy || self.fenced || self.has_unsaved();
        let open = self.export_range.is_some();
        if open{
            controls=controls.child("Portable project files include referenced original media and may retain generation prompts, settings and provider identifiers. The history option also includes earlier revisions and their referenced media. Review before sharing.");
            for (label,history) in [("Save portable Work project",false),("Save project with version history",true)]{
                controls=controls.child(Button::new(SharedString::from(format!("work.portable.export.{history}"))).label(label).on_activate(busy,cx.listener(move|v,_,w,cx|v.save_portable_work(history,w,cx))));
            }
        }
        let slides = self
            .selected
            .as_ref()
            .is_some_and(|(_, _, d)| d.kind == "slides");
        let video=self.selected.as_ref().is_some_and(|(_,_,d)|d.kind=="video");
        let motion=self.selected.as_ref().is_some_and(|(_,_,d)|d.kind=="motion");
        let artboard=self.selected.as_ref().is_some_and(|(_,_,d)|matches!(d.kind.as_str(),"design"|"image"));
        controls = controls.child(
            Button::new("startup.work.document.export")
                .label(if open {
                    "Close export options"
                } else if video {"Export video"} else if motion {
                    "Export motion"
                } else if artboard {
                    "Export active artboard"
                } else if slides {
                    "Export presentation"
                } else {
                    "Export document"
                })
                .on_activate(
                    busy,
                    cx.listener(move |this, _, window, cx| {
                        this.work.motion_export=if !open&&video {this.work.selected.as_ref().map(|(_,_,doc)|motion::MotionForm::timeline(doc.controls.timebase,doc.controls.video_extent_ticks(),window,cx))}else if !open&&motion{Some(Default::default())}else{None};
                        this.work.artboard_form=if open || !(artboard || slides){None}else{
                            Some(form::ArtboardForm::open(this.work.selected.as_ref().and_then(|(_,_,d)|d.controls.boards.as_ref()), window,cx))
                        };
                        this.work.export_range = if open {
                            None
                        } else {
                            Some(cx.new(|cx| {
                                InputState::new(window, cx)
                                    .placeholder("All pages")
                                    .validate(|s, _| s.len() <= 20000)
                            }))
                        };
                        cx.notify();
                    }),
                ),
        );
        if let Some(range) = &self.export_range {
            let mut form = div().flex().flex_col().gap_2();
            if let Some(fields)=&self.artboard_form{form=form.child(fields.render(busy,cx));}
            if let Some(settings)=&self.motion_export{
                let clock = self.selected.as_ref().and_then(|(_, _, doc)| doc.controls.motion_clock);
                form=form.child(settings.render(busy, clock, cx));
                if let Some(active)=&self.active_motion{
                    form=form.child(Button::new("work.motion.cancel").label("Cancel media export").on_activate(!active.load(std::sync::atomic::Ordering::Acquire),cx.listener(|this,_,_,cx|{this.work.cancel_motion();cx.notify();})));
                }
            }
            let range_label = if slides {"Slide range, for example 1-3,5"} else {"PDF pages, for example 1-3,5"};
            if !motion && !video {form = form.child(div().child(if slides {"Slide range"} else if artboard {"PDF artboard range (optional)"} else {"PDF pages"}))
                .child(Input::new(range).aria_label(range_label).disabled(busy));}
            let formats: &[Format] = if video{&[Format::VideoMp4]}else if motion && self.motion_export.as_ref().is_some_and(|f|f.video()){&[Format::MotionMp4]}else if motion{&[Format::MotionGif]} else if artboard {
                &[Format::ArtboardPng,Format::ArtboardJpeg,Format::ArtboardWebp,Format::ArtboardPdf]
            } else if slides {
                &[Format::Pptx, Format::SlidePdf]
            } else if self.selected.as_ref().and_then(|(_, _, d)| d.controls.document.as_ref())
                .is_some_and(|doc| doc.has_tables)
            {
                if self.selected.as_ref().and_then(|(_, _, d)| d.controls.document.as_ref())
                    .is_some_and(|doc| doc.sheets.is_some())
                {
                    &[Format::Pdf, Format::Docx, Format::Xlsx, Format::XlsxFormulas, Format::XlsxEditedFormulas]
                } else {
                    &[Format::Pdf, Format::Docx, Format::Xlsx, Format::XlsxFormulas]
                }
            } else {
                &[Format::Pdf, Format::Docx]
            };
            for (index, fmt) in formats.iter().copied().enumerate() {
                if fmt == Format::Pdf {
                    form = form.child(div().child(
                        "Document PDF prepares the entire document, even for a page range. It supports up to 32 image placements and 2 MiB of prepared page content, including encoded images. Images must be PNG, JPEG or WebP, up to 12,000 pixels per side and 24 million pixels each. The PDF output limit is 64 MiB.",
                    ));
                } else if matches!(fmt, Format::SlidePdf | Format::ArtboardPdf) {
                    form = form.child(div().child(
                        "PDF for slides and artboards supports up to 100 rendered pages and 2 MiB of prepared content, including encoded images and fonts. Images must be PNG, JPEG or WebP, with up to 64 million decoded pixels across distinct images. Choose a smaller page range if needed. The PDF output limit is 64 MiB.",
                    ));
                } else if fmt == Format::Docx {
                    form = form.child(div().child(
                        "Word exports the full document. The page range applies to PDF only. For linked Word imports, DOCX can restore supported paragraph formatting and unchanged table merges from the verified original. Unsupported merges and merges in edited tables may export as separate cells. A restored vertical merge starting in the first row disables repeating that row in Word. Older imports without a verified original may also lose merges. Review tables in Word. Paper view and PDF use Work layout.",
                    ));
                } else if fmt == Format::Xlsx {
                    form = form.child(div().child(
                        "Excel (.xlsx) saves one sheet per table using the preceding heading. Standard export keeps formulas as text. Plain numbers become numeric cells. For imported tables of the original size, Excel export can restore unchanged text IDs, numbers, booleans, standard errors, dates and safe merges. Edited ISO dates stay text.",
                    ));
                } else if fmt == Format::XlsxFormulas {
                    form = form.child(div().child(
                        "Formula export can activate entries beginning with = in data rows. In imported workbooks only verified, unchanged formulas in their original cells qualify. References to other sheets require unique, visible source sheets with their original names and dimensions. Arithmetic, references, ranges, SUM, AVERAGE, COUNT, MIN, MAX, PRODUCT, ABS, INT, SIGN, SQRT, MOD and ROUND must calculate successfully. XLOOKUP and other unlisted functions remain text, as do formulas depending on them. Local calculation does not establish Excel compatibility. Excel may recalculate supported formulas differently.",
                    ));
                } else if fmt == Format::XlsxEditedFormulas {
                    form = form.child(div().child(
                        "Choose this separate formula export to allow newly written or edited numeric formulas in imported sheets that retain their verified original identity, name and dimensions. It accepts only unqualified A1 references on the same sheet, arithmetic, ranges and the numeric functions listed above. If the retained source or every exact sheet mapping is unavailable, use standard Excel export. Unsupported expressions, including XLOOKUP, conditionals, sheet-qualified references and formulas depending on them, stay as text. Local calculation does not establish Excel compatibility. Standard Excel export still keeps every formula as text. Excel may recalculate supported formulas differently.",
                    ));
                }
                let mut row = div().flex().flex_wrap().gap_2();
                for (i, chosen) in [true, false].into_iter().enumerate() {
                    let label = if chosen {
                        format!("Save {} as…", fmt.name())
                    } else {
                        format!("Save {} to workspace", fmt.name())
                    };
                    row = row.child(
                        Button::new(("startup.work.document.output", index * 2 + i))
                            .label(label)
                            .on_activate(
                                busy,
                                cx.listener(move |this, _, window, cx| {
                                    this.export_structured_work(fmt, chosen, window, cx)
                                }),
                            ),
                    );
                }
                form = form.child(row);
                if let (Format::Pptx, Some((id, revision, _))) = (fmt, &self.selected) {
                    let expected = (id.clone(), *revision);
                    form = form
                        .child("Both PPTX options keep selected hidden slides and speaker notes. Standard export omits hidden objects within slides. The copy below includes them. Recipients can reveal hidden content.")
                        .child(Button::new("startup.work.pptx.include-hidden")
                            .label("Save PPTX including hidden objects as…")
                            .on_activate(busy, cx.listener(move |this, _, window, cx| {
                                this.save_hidden_slides(&expected, window, cx);
                            })));
                }
            }
            controls = controls.child(form);
        }
        controls
    }
    pub(super) fn subtitle_controls(
        &self,
        mut controls: Div,
        has_captions: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        for (format, label, save_as) in [
            ("srt", "Export captions as SRT", "Save SRT as…"),
            ("vtt", "Export captions as WebVTT", "Save WebVTT as…"),
        ] {
            controls = controls.child(
                Button::new(SharedString::from(format!("startup.work.export.{format}")))
                    .label(label)
                    .on_activate(
                        !has_captions || self.busy || self.fenced || self.has_unsaved(),
                        cx.listener(move |this, _, _, cx| {
                            this.work.export_subtitles(
                                this.saved.inputs.work_package(),
                                format,
                                cx,
                            );
                        }),
                    ),
            ).child(
                Button::new(SharedString::from(format!("startup.work.export.{format}.choose")))
                    .label(save_as)
                    .on_activate(
                        !has_captions || self.busy || self.fenced || self.has_unsaved(),
                        cx.listener(move |view, _, window, cx| view.pick_caption_copy(format, window, cx)),
                    ),
            );
        }
        controls.child(Button::new("work.captions.import").label("Import SRT or WebVTT file")
            .on_activate(self.busy || self.fenced || self.has_unsaved(),cx.listener(|v,_,w,cx|v.pick_subtitles(w,cx))))
            .child(Button::new("work.captions.paste").label("Replace captions from SRT or WebVTT text")
            .on_activate(self.busy || self.fenced || self.has_unsaved(),cx.listener(|v,_,w,cx|v.work.paste_subtitles(w,cx))))
    }

    fn export_subtitles(
        &mut self,
        package: WorkPackage,
        format: &'static str,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let Some((item, revision, doc)) = &self.selected else {
            return;
        };
        if doc.kind != "video" || !doc.has_captions {
            return;
        }
        let item = item.clone();
        let revision = *revision;
        let owner = self.owner.clone();
        let generation = self.generation;
        self.busy = true;
        self.notice = Some("Exporting saved captions…".into());
        let operation = cx.background_executor().spawn(async move {
            // Admission is nonblocking. No export has started on contention.
            let slot = owner.try_lock().map_err(|_| WorkSaveError::Rejected)?;
            let library = slot.as_ref().ok_or(WorkSaveError::Rejected)?;
            library.export_subtitles(&package, &item, revision, format)
        });
        cx.spawn(async move |this,cx| {
            let result=operation.await;
            let _=this.update(cx, |this,cx| {
                let work=&mut this.work;
                if work.generation != generation { return; }
                work.busy=false;
                work.notice=Some(match result {
                    Ok((path, bytes, warnings)) => {
                        let mut message=format!("Saved {bytes} bytes to {}.",musebench_platform::process::normal_path(&path));
                        for warning in warnings { message.push(' '); message.push_str(&warning); }
                        message
                    }
                    Err(WorkSaveError::Unknown) => "The export could not be confirmed. Review the workspace files before exporting again.".into(),
                    Err(_) => "The Work library is busy or the saved video changed. Reopen it before exporting captions.".into(),
                });
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
