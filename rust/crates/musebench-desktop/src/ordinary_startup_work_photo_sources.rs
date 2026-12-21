//! Source selection stays inside the image draft until the normal Apply action.
//! A successful preview is required before replacing the source of a layer.
use super::*;
use musebench_platform::ordinary_profile::WorkSaveError;

const PAGE: usize = 6;
pub(super) struct Picker {
    pub rows: Option<Vec<WorkAssetRow>>,
    pub message: Option<String>,
    page: usize,
    pub(super) loading: bool,
    query: Entity<InputState>,
    _search: Subscription,
}

impl Picker {
    pub fn new(token: &Token, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx)
            .placeholder("Find a project image")
            .validate(|s, _| s.len() <= 512 && !s.chars().any(char::is_control)));
        let token = token.clone();
        let search = cx.subscribe_in(&query, window, move |v, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(editor) = current(v, &token).and_then(|d| d.photo.as_mut()) {
                    editor.sources.page = 0;
                    cx.notify();
                }
            }
        });
        Self { rows: None, message: None, page: 0, loading: false, query, _search: search }
    }
}

fn toggle(view: &mut OrdinaryStartupView, token: &Token, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
    let Some(draft) = current(view, token) else { return };
    let Target::Image { surface, id, .. } = &draft.target else { return };
    let Some(editor) = &mut draft.photo else { return };
    if editor.loading || editor.sources.loading { return; }
    if editor.sources.rows.take().is_some() {
        cx.notify();
        return;
    }
    let (item, revision) = (editor.item.clone(), editor.revision);
    let (surface, id) = (surface.clone(), id.clone());
    editor.sources.loading = true;
    editor.sources.page = 0;
    editor.sources.message = None;
    editor.sources.query.update(cx, |q, cx| q.set_value("", w, cx));
    let token = token.clone();
    let active = token.clone();
    let owner = view.work.owner.clone();
    let pending = surface_preview::VisualJob::from_counter(view.work.visual_jobs.clone());
    let job = cx.background_executor().spawn(async move {
        let _pending = pending;
        // The visual job may outlive its editor. Never queue behind a
        // different workspace operation while retaining the visual lease.
        if !active.load(Ordering::Acquire) { return None; }
        let mut slot = owner.try_lock().ok()?;
        if !active.load(Ordering::Acquire) { return None; }
        slot.as_mut()?.project_photo_sources(&item, revision, &surface, &id).ok()
    });
    cx.spawn(async move |this, cx| {
        let rows = job.await;
        let _ = this.update(cx, |v, cx| {
            let Some(editor) = current(v, &token).and_then(|d| d.photo.as_mut()) else { return };
            editor.sources.loading = false;
            if rows.is_none() {
                editor.sources.message = Some("The project images could not be verified. Reopen this revision to try again.".into());
            }
            editor.sources.rows = rows;
            cx.notify();
        });
    }).detach();
    cx.notify();
}

pub(super) fn export(view: &mut OrdinaryStartupView, token: &Token, cutout: bool, cx: &mut Context<OrdinaryStartupView>) {
    let Some(draft) = current(view, token) else { return };
    let Target::Image { surface, id, .. } = &draft.target else { return };
    let Some(editor) = &mut draft.photo else { return };
    if editor.loading || editor.sources.loading || editor.preview.as_ref()
        .is_some_and(|p| p.rendering || p.cutout.as_ref().is_some_and(|c| c.rendering))
    {
        return;
    }
    let selection = if cutout {
        let Some(selection) = editor.preview.as_ref().and_then(|p| p.cutout.as_ref())
            .and_then(|tool| tool.exportable()) else { return; };
        Some(selection.clone())
    } else { None };
    let (surface, id) = (surface.clone(), id.clone());
    let (item, revision) = (editor.item.clone(), editor.revision);
    let choice = editor.replacement.clone();
    editor.sources.message = Some(if cutout { "Saving the transparent PNG to the workspace…" }
        else { "Saving the source file to the workspace…" }.into());
    let active = token.clone();
    let token = token.clone();
    let package = view.saved.inputs.work_package();
    let generation = view.work.generation;
    let owner = view.work.owner.clone();
    let pending = surface_preview::VisualJob::from_counter(view.work.visual_jobs.clone());
    view.work.busy = true;
    let job = cx.background_executor().spawn(async move {
        let _pending = pending;
        if !active.load(Ordering::Acquire) { return Err(WorkSaveError::Rejected); }
        // A busy workspace can be retried before any export is started.
        let guard = owner.try_lock().map_err(|_| WorkSaveError::Rejected)?;
        if !active.load(Ordering::Acquire) { return Err(WorkSaveError::Rejected); }
        let library = guard.as_ref().ok_or(WorkSaveError::Rejected)?;
        if let Some(selection) = selection {
            return library.export_editor_cutout(
                &item, revision, &surface, &id,
                choice.as_ref().map(|row| (row.id.as_str(), row.hash.as_str())),
                &selection, || active.load(Ordering::Acquire),
            );
        }
        library.export_editor_photo(
            &package, &item, revision, &surface, &id,
            choice.as_ref().map(|row| (row.id.as_str(), row.hash.as_str())),
            || active.load(Ordering::Acquire),
        )
    });
    cx.spawn(async move |this, cx| {
        let result = job.await;
        let _ = this.update(cx, |v, cx| {
            if v.work.generation != generation { return; }
            v.work.busy = false;
            if let Some(editor) = current(v, &token).and_then(|d| d.photo.as_mut()) {
                editor.sources.message = Some(match result {
                    Ok((path, bytes)) if cutout => format!("Saved a transparent PNG ({bytes} bytes) to {}.", musebench_platform::process::normal_path(&path)),
                    Ok((path, bytes)) => format!("Saved {bytes} original bytes to {}.", musebench_platform::process::normal_path(&path)),
                    Err(WorkSaveError::Unknown) => "Check the workspace before trying again. The export could not be confirmed.".into(),
                    Err(WorkSaveError::Rejected) => "The workspace was busy or the source could not be verified. Reopen the project before trying again.".into(),
                    Err(WorkSaveError::Compatibility) if cutout => "The selection is too complex for full resolution. Undo strokes or reduce feathering before exporting.".into(),
                    Err(_) if cutout => "Could not verify the source or find selected, visible pixels. Check the selection and project revision.".into(),
                    Err(_) => "The source file or project revision could not be verified. Reopen the project before exporting.".into(),
                });
            }
            cx.notify();
        });
    }).detach();
    cx.notify();
}

impl Editor {
    pub(super) fn source_controls(&self, disabled: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().gap_2().min_w_0();
        let busy = disabled || self.sources.loading;
        if let Some(replacement) = &self.replacement {
            panel = panel.child(format!("Pending replacement · {}. Apply changes to update this layer only.", replacement.name));
        } else if let Some(preview) = &self.preview {
            panel = panel.child(format!("Source file · {}", preview.source.name));
        }
        if self.preview.as_ref().and_then(|p| p.cutout.as_ref()).is_some_and(|c| c.open) {
            if let Some(message) = &self.sources.message {
                panel = panel.child(div().id("work.photo.source.status").role(Role::Status)
                    .aria_label(message.clone()).child(message.clone()));
            }
            return panel;
        }
        let picker_token = self.active.clone();
        let export_token = self.active.clone();
        let compare_token = self.active.clone();
        let restore_token = self.active.clone();
        let mut actions = div().flex().flex_wrap().gap_2()
            .child(Button::new("work.photo.replace")
                .label(if self.sources.rows.is_some() { "Close project images" } else { "Replace from project" })
                .on_activate(busy, cx.listener(move |v, _, w, cx| toggle(v, &picker_token, w, cx))))
            .child(Button::new("work.photo.original.export")
                .label("Save source file to workspace")
                .on_activate(busy || self.preview.as_ref().is_some_and(|p| p.rendering),
                    cx.listener(move |v, _, _, cx| export(v, &export_token, false, cx))))
            .child(Button::new("work.photo.compare")
                .label(if self.comparing { "Show draft layer" } else { "Compare saved layer" })
                .on_activate(busy || self.saved_layer.is_none(), cx.listener(move |v, _, _, cx| {
                    let Some(editor) = current(v, &compare_token).and_then(|d| d.photo.as_mut()) else { return };
                    editor.comparing = !editor.comparing;
                    cx.notify();
                })))
            .child(Button::new("work.photo.settings.restore").label("Restore saved adjustments")
                .on_activate(busy, cx.listener(move |v, _, w, cx| {
                    let Some(editor) = current(v, &restore_token).and_then(|d| d.photo.as_ref()) else { return };
                    let saved = editor.saved.clone();
                    restore(v, &restore_token, saved, w, cx);
                })));
        if self.replacement.is_some() {
            let token = self.active.clone();
            actions = actions.child(Button::new("work.photo.replace.undo").label("Keep saved source")
                .on_activate(busy, cx.listener(move |v, _, _, cx| {
                    if current(v, &token).is_some() { load_source(v, None, cx); }
                })));
        }
        panel = panel.child(actions)
            .child(div().text_sm().child("Source copies retain the original metadata. Use artboard export for the edited image."));
        if let Some(message) = &self.sources.message {
            panel = panel.child(div().id("work.photo.source.status").role(Role::Status)
                .aria_label(message.clone()).child(message.clone()));
        }
        if self.sources.loading {
            return panel.child("Checking project images…");
        }
        let Some(rows) = &self.sources.rows else { return panel };
        if rows.is_empty() {
            return panel.child("No other project image is available. Import a PNG, JPEG or WebP up to 25 MB to replace the layer.");
        }
        let query = self.sources.query.read(cx).value().trim().to_lowercase();
        let matching: Vec<_> = rows.iter().filter(|row| row.name.to_lowercase().contains(&query)).collect();
        panel = panel.child(Input::new(&self.sources.query).aria_label("Find a replacement image").disabled(busy));
        if matching.is_empty() {
            return panel.child("No project images match this name.");
        }
        let start = (self.sources.page * PAGE).min(matching.len() - 1);
        let end = (start + PAGE).min(matching.len());
        let mut navigate = div().flex().flex_wrap().items_center().gap_2()
            .child(format!("{}–{end} of {} images", start + 1, matching.len()));
        for (key, label, page, blocked) in [
            ("work.photo.prev", "Previous images", self.sources.page.saturating_sub(1), start == 0),
            ("work.photo.next", "Next images", self.sources.page + 1, end == matching.len()),
        ] {
            let token = self.active.clone();
            navigate = navigate.child(Button::new(key).label(label)
                .on_activate(busy || blocked, cx.listener(move |v, _, _, cx| {
                    if let Some(editor) = current(v, &token).and_then(|d| d.photo.as_mut()) {
                        editor.sources.page = page;
                        cx.notify();
                    }
                })));
        }
        panel = panel.child(navigate).child("Preview a replacement with the same crop, position and frame size.");
        for row in matching.into_iter().take(end).skip(start) {
            let size = row.size.map(|(w, h)| format!(" · {w} × {h}")).unwrap_or_default();
            let label = format!("Preview {}{size} · {} KB", row.name, row.bytes.div_ceil(1024));
            let selected = self.replacement.as_ref().is_some_and(|r| r.id == row.id);
            let chosen = row.clone();
            let token = self.active.clone();
            panel = panel.child(Button::new(SharedString::from(format!("work.photo.source.{}", row.id)))
                .label(label).on_activate(busy || selected, cx.listener(move |v, _, _, cx| {
                    let Some(editor) = current(v, &token).and_then(|d| d.photo.as_ref()) else { return };
                    if editor.sources.rows.as_ref().is_some_and(|rows| rows.iter().any(|r| r.id == chosen.id && r.hash == chosen.hash)) {
                        load_source(v, Some(chosen.clone()), cx);
                    }
                })));
        }
        panel
    }
}
