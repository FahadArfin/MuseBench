use super::*;
use gpui_kit::component::input::{Input, InputState};
use musebench_core::work::document_create::{BlankKind, valid_title};
use musebench_platform::ordinary_profile::WorkSaveError;

fn creation_lock<'a, T>(owner: &'a std::sync::Mutex<T>, active: &std::sync::atomic::AtomicBool,
    deadline: std::time::Instant) -> Result<std::sync::MutexGuard<'a, T>, WorkSaveError> {
    loop {
        if !active.load(std::sync::atomic::Ordering::Acquire) || std::time::Instant::now() >= deadline {
            return Err(WorkSaveError::Rejected);
        }
        match owner.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(WorkSaveError::Unknown),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    }
}

#[cfg(test)]
mod creation_lock_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn work_creation_lock_rejects_stopped_or_expired_waits() {
        use std::sync::{atomic::{AtomicBool, Ordering}, Mutex};
        use std::time::{Duration, Instant};
        let owner = Mutex::new(());
        let active = AtomicBool::new(true);
        assert!(creation_lock(&owner, &active, Instant::now() + Duration::from_secs(1)).is_ok());
        let _held = owner.lock().unwrap();
        active.store(false, Ordering::Release);
        assert!(matches!(creation_lock(&owner, &active, Instant::now() + Duration::from_secs(1)), Err(WorkSaveError::Rejected)));
        active.store(true, Ordering::Release);
        assert!(matches!(creation_lock(&owner, &active, Instant::now()), Err(WorkSaveError::Rejected)));
    }
}

pub(super) struct NewDocument {
    kind: BlankKind,
    input: Entity<InputState>,
    review_required: bool,
    office: Option<Arc<media::OfficeReview>>,
}
impl WorkBrowse {
    pub(super) fn review_office(
        &mut self,
        draft: Arc<media::OfficeReview>,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() || self.selected.is_some() { return; }
        self.start_new(draft.kind, window, cx);
        if let Some(new) = self.new_document.as_mut() {
            new.input.update(cx, |v, cx| v.set_value(draft.title.clone(), window, cx));
            new.office = Some(draft);
        }
    }
    pub(super) fn start_new(
        &mut self,
        kind: BlankKind,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(kind.default_title())
                .validate(|s, _| s.encode_utf16().count() <= 240 && !s.bytes().any(|b| b < 32))
        });
        self.new_document = Some(NewDocument {
            kind,
            input,
            review_required: false,
            office: None,
        });
        self.notice = None;
        cx.notify();
    }
    fn create(
        &mut self,
        package: WorkPackage,
        reference: Option<&Arc<media::OfficeReview>>,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let Some(new) = &self.new_document else {
            return;
        };
        if self.busy
            || self.fenced
            || new.review_required
            || reference.is_some_and(|expected| {
                !new.office.as_ref().is_some_and(|actual| Arc::ptr_eq(actual, expected))
                    || expected.reference_count().is_err()
            })
            || new.input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
        {
            return;
        }
        let kind = new.kind;
        let entered = new.input.read(cx).value();
        let title = if entered.is_empty() {
            kind.default_title()
        } else {
            entered.to_string()
        };
        if !valid_title(&title) {
            self.notice = Some(
                "Enter a title of up to 240 characters without leading or trailing spaces.".into(),
            );
            cx.notify();
            return;
        }
        let owner = self.owner.clone();
        let generation = self.generation;
        let office = new.office.clone();
        let importing = office.is_some();
        let flatten = reference.is_some();
        let active = Arc::new(std::sync::atomic::AtomicBool::new(true));
        self.media_active = Some(active.clone());
        self.busy = true;
        self.notice = Some(if flatten {
            "Rendering visible slides locally before creating the reference…".into()
        } else {
            format!("Creating {}…", kind.noun())
        });
        let operation = cx.background_executor().spawn(async move {
            // Complete the entire deck before taking the library lock or starting a write.
            let current = || active.load(std::sync::atomic::Ordering::Acquire);
            let rendered = match &office {
                Some(draft) if flatten => Some(draft.visual_reference(current)?),
                _ => None,
            };
            let mut slot = match creation_lock(&owner, &active,
                std::time::Instant::now() + std::time::Duration::from_secs(25)) {
                Ok(slot) => slot,
                Err(error) => return Ok::<_, &'static str>(Err((error, true))),
            };
            let mut write = || -> Result<_, WorkSaveError> {
                if !current() { return Err(WorkSaveError::Rejected); }
                let library = slot.as_mut().ok_or(WorkSaveError::Rejected)?;
                let created = if let Some(draft) = &office {
                    let (data, images) = match &rendered {
                        Some((data, images)) => (data, images),
                        None => (&draft.data, &draft.images),
                    };
                    library.import_reviewed_office(
                        &package, &title, &draft.name, &draft.original, data, images, &draft.summary,
                        if flatten { &[] } else { &draft.table_grids }, flatten, current,
                    )?
                } else {
                    library.create_blank(&package, kind, &title)?
                };
                let doc = library.open_written(&created, &title, kind.key());
                Ok((created, doc))
            };
            Ok::<_, &'static str>(write().map_err(|error| (error, false)))
        });
        cx.spawn(async move |this, cx| {
            let outcome = operation.await;
            let _ = this.update(cx, |this, cx| {
                let work = &mut this.work;
                if work.generation != generation {
                    return;
                }
                work.busy = false;
                work.media_active = None;
                let outcome = match outcome {
                    Ok(saved) => saved,
                    Err(reason) => {
                        work.notice = Some(reason.into());
                        cx.notify();
                        return;
                    }
                };
                match outcome {
                    Ok((created, doc)) => {
                        work.new_document = None;
                        if let Ok(doc) = doc {
                            work.selected = Some((created.item_id, created.revision, doc));
                            work.notice = Some(if flatten {
                                "Visual reference created from supported content. The original PPTX is stored with this project.".into()
                            } else if importing {
                                "Editable copy created. The original file is stored with this project.".into()
                            } else if kind == BlankKind::Document {
                                "Document created.".into()
                            } else {
                                format!("Created {}.", kind.noun())
                            });
                        } else {
                            work.notice = Some("Created. Refresh the library to open it.".into());
                            work.request(Request::Library(None), cx);
                        }
                    }
                    Err((error, before_write)) => {
                        if !before_write {
                            if let Some(new) = &mut work.new_document {
                                new.review_required = true;
                            }
                        }
                        let text = match error {
                            WorkSaveError::Rejected if before_write => "The library is busy. Try creating this work again.",
                            WorkSaveError::Rejected => "The library changed or is busy. Review it before creating new work.",
                            WorkSaveError::Compatibility if flatten => "The reference could not be saved in this library. Discard the draft and try an editable import.",
                            WorkSaveError::Compatibility if importing => "The selected content or one of its pictures could not be saved as editable Work. Discard the draft and choose a different file.",
                            WorkSaveError::Compatibility if work.compatibility => "This library needs the full workspace to create new work.",
                            WorkSaveError::Compatibility => "Native creation is unavailable for this saved library.",
                            WorkSaveError::Paste(_) => "The layer paste could not be completed. Review the artboard and try again.",
                            WorkSaveError::Unknown => {
                                work.fenced = true;
                                "Creation could not be confirmed. Reopen the workspace to review its library."
                            }
                        };
                        work.notice = Some(text.into());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn creation_panel(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let panel = div().flex().flex_wrap().items_center().gap_2();
        let Some(new) = &self.new_document else {
            return self.home_tiles(cx);
        };
        let noun = new.kind.noun();
        let panel = if let Some(draft) = &new.office {
            panel.child(div().w_full().flex().flex_col().gap_1()
                .child(format!("Review {} · {} bytes", draft.name, draft.original.len()))
                .child(draft.summary.clone())
                .when(draft.kind == BlankKind::Slides, |panel| panel.child(
                    "Editable slides keep imported speaker notes exactly as reviewed. Visual references save conversion warnings with the speaker notes for each visible slide."
                ))
                .child("Editable imports retain the reviewed conversion report. Reopen it from the original Office file in managed media.")
                .child("Each import keeps the original file, including any hidden content. External links are never fetched."))
        } else {
            panel
        };
        panel
            .child(
                Input::new(&new.input)
                    .aria_label(format!("New Work {noun} title"))
                    .disabled(self.busy),
            )
            .child(
                Button::new("startup.work.create")
                    .label(if new.office.is_some() { format!("Import as editable {noun}") } else { format!("Create {noun}") })
                    .on_activate(
                        self.busy || new.review_required || self.fenced,
                        cx.listener(|this, _, w, cx| {
                            this.work.create(this.saved.inputs.work_package(), None, w, cx)
                        }),
                    ),
            )
            .when_some(new.office.as_ref().filter(|draft| draft.kind == BlankKind::Slides), |panel, draft| {
                match draft.reference_count() {
                    Err(reason) => panel.child(reason),
                    Ok(count) => {
                        let expected = draft.clone();
                        panel.child(div().flex().flex_col().gap_1()
                            .child(format!("Visual reference · {count} visible slides · one locked PNG per slide, 1920 px on the long edge. Hidden slides and objects remain in the original PPTX only."))
                            .child("Only supported imported content is rendered. Objects may be missing and fonts may differ. Known conversion warnings and imported speaker notes are kept with each visible slide. Each PNG must fit the presenter (under 1.5 MiB), with 16 MiB total.")
                            .child(Button::new("startup.work.import.pptx.reference")
                                .label("Import as visual reference")
                                .on_activate(self.busy || new.review_required || self.fenced,
                                    cx.listener(move |this, _, w, cx| {
                                        this.work.create(this.saved.inputs.work_package(), Some(&expected), w, cx)
                                    }))))
                    }
                }
            })
            .child(
                Button::new("startup.work.cancel.new")
                    .label(format!("Discard new {noun}"))
                    .on_activate(
                        self.busy,
                        cx.listener(|this, _, _, cx| {
                            this.work.new_document = None;
                            cx.notify();
                        }),
                    ),
            )
    }
}
