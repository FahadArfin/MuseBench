use crate::platform_runtime::{
    chosen::{Choice, Chooser, OpenChoice},
    FileGrantCapability, Pending, PlatformRuntime,
};
use musebench_platform::services::{FileFilter, FilePurpose, PlatformError};
use std::fs::File;

enum ProjectImage {}
impl OpenChoice for ProjectImage {
    type Target = File;
    const PURPOSE: FilePurpose = FilePurpose::CodeImage;
    const OWNER: &'static str = "ordinary-project-draft-image";
    fn filters() -> Vec<FileFilter> {
        vec![FileFilter {
            name: "PNG, JPEG or WebP screenshot".into(),
            extensions: ["png", "jpg", "jpeg", "webp"].into_iter().map(str::to_owned).collect(),
        }]
    }
    fn consume(
        runtime: &PlatformRuntime,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        runtime.consume_code_image(grant)
    }
}

impl OrdinaryStartupView {
    pub(super) fn project_shelf_images(
        &self, view: &OrdinarySavedShelf, disabled: bool, cx: &mut Context<Self>,
    ) -> Div {
        let images = view.draft.as_ref().map_or(&[][..], |draft| draft.images.as_slice());
        let mut panel = div().flex().flex_col().gap_2();
        if let Some((index, id, annotated)) = &self.shelf.image_remove {
            let index = *index;
            let id = id.clone();
            let marks = if *annotated { " and its markup" } else { "" };
            let name = images.get(index).map(String::as_str).unwrap_or("this screenshot");
            return panel
                .child(format!("Remove screenshot {} “{name}”{marks} from this draft? The original file stays in place.", index + 1))
                .child(Button::new("ordinary.saved.shelf-image-confirm").label("Remove screenshot")
                    .on_activate(disabled, cx.listener(move |this, _, w, cx| {
                        this.open_saved_shelf(true, Some(ShelfChange::RemoveProjectImage {
                            index, id: id.clone(),
                        }), w, cx);
                    })))
                .child(Button::new("ordinary.saved.shelf-image-keep").label("Keep screenshot")
                    .on_activate(self.busy(), cx.listener(|this, _, _, cx| {
                        this.shelf.image_remove = None;
                        cx.notify();
                    })));
        }
        panel = panel.child(Button::new("ordinary.saved.shelf-image-add")
            .label("Attach screenshot to new-chat draft…")
            .on_activate(disabled || images.len() >= 4,
                cx.listener(|this, _, w, cx| this.choose_project_screenshot(w, cx))))
            .child(format!("{} of 4 screenshots · PNG, JPEG or WebP up to 8 MB each", images.len()));
        for (index, name) in images.iter().enumerate() {
            if let Some((id, annotated)) = view.project_image_review(index) {
                let shown = self.shelf.image_preview.as_ref()
                    .filter(|(i, key, _, _)| *i == index && key == &id);
                if let Some((_, _, original, pixels)) = shown {
                    panel = panel.child(div().w_full().h(px(280.)).child(
                        img(pixels.clone()).size_full().object_fit(ObjectFit::Contain)
                    )).child(if *original { "Original screenshot" } else { "Saved screenshot" })
                    .child(Button::new(("ordinary.saved.shelf-image-hide", index))
                        .label("Hide screenshot").on_activate(false, cx.listener(|this, _, _, cx| {
                            this.shelf.image_preview = None;
                            cx.notify();
                        })));
                }
                if shown.is_none() || annotated {
                    let original = shown.is_some_and(|(_, _, original, _)| !*original);
                    panel = panel.child(Button::new(("ordinary.saved.shelf-image-show", index))
                        .label(if original { "Show original screenshot".to_owned() }
                            else { format!("Preview screenshot {}", index + 1) })
                        .on_activate(disabled, cx.listener(move |this, _, _, cx| {
                            this.preview_shelf_image(None, index, id.clone(), original, cx)
                        })));
                }
            }
            let expected = name.clone();
            panel = panel.child(Button::new(("ordinary.saved.shelf-image-remove", index))
                .label(format!("Remove screenshot {} · {}…", index + 1, name))
                .on_activate(disabled, cx.listener(move |this, _, _, cx| {
                    let Some(view) = &this.shelf.current else { return };
                    if this.busy() || !this.shelf.new_owner || this.shelf.edit.is_some()
                        || this.shelf.selected != this.selected || this.saved.sidebar.active != this.selected
                        || view.draft.as_ref().and_then(|d| d.images.get(index)) != Some(&expected)
                    {
                        return;
                    }
                    if let Some((id, annotated)) = view.project_image_review(index) {
                        this.shelf.image_remove = Some((index, id, annotated));
                        this.shelf.image_preview = None;
                        cx.notify();
                    }
                })));
        }
        panel
    }

    pub(super) fn preview_shelf_image(&mut self, slot: Option<String>, index: usize, id: String, original: bool, cx: &mut Context<Self>) {
        if self.busy() || self.closing || self.section != Section::PromptShelf
            || (slot.is_none() && !self.shelf.new_owner) || self.shelf.unknown || self.shelf.edit.is_some()
            || self.shelf.selected != self.selected || self.saved.sidebar.active != self.selected
            || self.shelf.image_remove.is_some() || self.shelf.file_picker { return; }
        let Some(view) = self.shelf.current.take() else { return };
        let owner = self.selected.clone();
        let project_owner = self.shelf.new_owner;
        self.shelf.saved_preview = None;
        self.shelf.image_preview = None;
        self.loading = true;
        self.shelf.status = "Reading the saved screenshot…".into();
        let task = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(15);
            let pixels = match &slot {
                Some(key) => view.preview_saved_image(key, index, original, deadline),
                None => view.preview_project_image(index, &id, original, deadline).map(|image| (image, false)),
            }.map(|(mut pixels, annotated)| {
                    for pixel in pixels.pixels_mut() { pixel.0.swap(0, 2); }
                    (std::sync::Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])), annotated)
                });
            (view, slot, id, pixels)
        });
        cx.spawn(async move |this, cx| {
            let (view, slot, id, pixels) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                if this.section == Section::PromptShelf && this.shelf.new_owner == project_owner
                    && this.selected == owner && this.shelf.selected == owner
                    && this.saved.sidebar.active == owner && this.shelf.current.is_none()
                {
                    this.shelf.current = Some(view);
                    match pixels {
                        Ok((image, annotated)) => {
                            if let Some(key) = slot {
                                this.shelf.saved_preview = Some((key, index, original, annotated, image));
                            } else {
                                this.shelf.image_preview = Some((index, id, original, image));
                            }
                            this.shelf.status.clear();
                        }
                        Err(_) => this.shelf.status = "Screenshot unavailable. Reload the shelf.".into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn choose_project_screenshot(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.closing || self.section != Section::PromptShelf
            || !self.shelf.new_owner || self.shelf.unknown || self.shelf.edit.is_some()
            || self.shelf.file_picker || self.shelf.image_remove.is_some()
            || self.shelf.remove.is_some() || self.shelf.move_review.is_some()
            || self.shelf.selected != self.selected || self.saved.sidebar.active != self.selected
            || !self.allow_native_navigation(w, cx)
        {
            return;
        }
        let Some(selected) = self.selected.clone() else { return };
        let Some(view) = self.shelf.current.as_ref() else { return };
        if view.project_draft_files().is_none() || view.draft.as_ref().is_some_and(|d| d.images.len() >= 4) {
            return;
        }
        let Ok(mut chooser) = Chooser::<ProjectImage>::open(w, cx) else {
            self.shelf.status = "The Windows image chooser could not open.".into();
            cx.notify();
            return;
        };
        let profile = self.saved.profile.clone();
        let mut reviewed = self.shelf.current.take();
        self.shelf.image_preview = None;
        self.loading = true;
        self.shelf.writing = true;
        self.shelf.status = "Choose a screenshot for the new-chat draft.".into();
        cx.spawn_in(w, async move |this, cx| {
            let mut result = Ok(None);
            loop {
                let step = this.update_in(cx, |v, window, cx| {
                    let active = !v.closing && v.section == Section::PromptShelf
                        && v.shelf.new_owner && v.shelf.writing && v.shelf.edit.is_none()
                        && v.selected.as_ref() == Some(&selected)
                        && v.saved.sidebar.active == v.selected && v.shelf.selected == v.selected;
                    chooser.poll(active, window, cx)
                });
                match step {
                    Ok(Choice::Selected(file, grant)) => {
                        let owner = selected.clone();
                        let profile = profile.clone();
                        let view = reviewed.take();
                        let (previous, outcome) = cx.background_executor().spawn(async move {
                            let save = || {
                                let shelf = view.as_ref().ok_or(ColdComposerError::Stale)?;
                                let name = crate::native_file_name::import_file_name(&file, "codeImage")
                                    .map_err(|_| ColdComposerError::Unsupported)?;
                                shelf.attach_project_image(
                                    file, &name, || grant.is_current(),
                                    Instant::now() + Duration::from_secs(20),
                                )?;
                                OrdinarySavedShelf::open(
                                    profile, &owner.project_id, owner.task_id.as_deref(), None,
                                    Instant::now() + Duration::from_secs(6),
                                ).map(Some).map_err(|_| ColdComposerError::Unknown)
                            };
                            let outcome = save();
                            (view, outcome)
                        }).await;
                        reviewed = previous;
                        result = outcome;
                        chooser.finish();
                    }
                    Ok(Choice::Closed) | Err(_) => break,
                    Ok(Choice::Cancelled) if chooser.failed() => {
                        result = Err(ColdComposerError::Unsupported);
                    }
                    Ok(Choice::Pending | Choice::Cancelled) => {}
                }
                cx.background_executor().timer(Duration::from_millis(30)).await;
            }
            let _ = this.update(cx, |v, cx| {
                v.loading = false;
                v.shelf.writing = false;
                if matches!(result, Ok(Some(_)) | Err(ColdComposerError::Unknown)) {
                    v.composer.detach();
                    v.prompt_queue.dismiss();
                }
                if v.selected.as_ref() != Some(&selected) || v.saved.sidebar.active != v.selected
                    || v.shelf.selected != v.selected || !v.shelf.new_owner
                {
                    v.shelf.current = None;
                    v.shelf.status = "The project changed. Refresh saved prompts.".into();
                    cx.notify();
                    return;
                }
                match result {
                    Ok(Some(view)) => {
                        v.shelf.current = Some(view);
                        v.shelf.status = "Screenshot attached to the new-chat draft.".into();
                    }
                    Ok(None) => {
                        v.shelf.current = reviewed;
                        v.shelf.status = "Image selection cancelled.".into();
                    }
                    Err(ColdComposerError::Unsupported) => {
                        v.shelf.current = reviewed;
                        v.shelf.status = "Could not attach the image. Choose a distinct PNG, JPEG or WebP up to 8 MB.".into();
                    }
                    Err(ColdComposerError::Stale) => {
                        v.shelf.status = "The project or draft changed. Refresh saved prompts.".into();
                    }
                    Err(ColdComposerError::Unknown) => {
                        v.shelf.unknown = true;
                        v.shelf.status = "The image change could not be confirmed. Refresh saved prompts before retrying.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
