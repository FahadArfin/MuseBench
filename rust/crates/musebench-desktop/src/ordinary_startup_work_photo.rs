//! Draft-only photo editor. All interactions feed the existing numeric inputs and
//! image target, so Apply remains a single normal, revision-checked Work action.
use super::*;
use musebench_core::work::creative_edit::controls::image_adjustments::Change as ImageChange;
use musebench_core::work::creative_edit::controls::image_adjustments::selection::{
    MAX_PIXELS, Selection as BrushSelection,
};
use musebench_platform::ordinary_profile::WorkAssetRow;
use musebench_core::work::creative_edit::controls::image_adjustments::preview::{
    Crop, Frame, Projection,
};
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "ordinary_startup_work_photo_controls.rs"]
mod controls;
#[path = "ordinary_startup_work_photo_pixels.rs"]
mod pixels;
#[path = "ordinary_startup_work_photo_sources.rs"]
mod sources;
#[path = "ordinary_startup_work_photo_cutout.rs"]
mod cutout;

type Texture = Entity<Arc<RenderImage>>;
type Token = Arc<AtomicBool>;

struct Preview {
    source: Arc<pixels::Source>,
    cutout: Option<cutout::Tool>,
    original: Texture,
    adjusted: Option<(ImageSettings, Texture)>,
    rendering: bool,
}

pub(super) struct Editor {
    item: String,
    revision: u64,
    active: Token,
    _subscriptions: Vec<Subscription>,
    focus: [FocusHandle; 4],
    gesture: Option<controls::Gesture>,
    saved: ImageSettings,
    saved_layer: Option<Texture>,
    comparing: bool,
    sources: sources::Picker,
    replacement: Option<WorkAssetRow>,
    loading: bool,
    preview: Option<Preview>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
    }
}

fn texture(image: Arc<RenderImage>, cx: &mut Context<OrdinaryStartupView>) -> Texture {
    cx.new(|cx: &mut Context<Arc<RenderImage>>| {
        cx.on_release(|image, cx| cx.drop_image(image.clone(), None)).detach();
        image
    })
}

fn current<'a>(view: &'a mut OrdinaryStartupView, token: &Token) -> Option<&'a mut Draft> {
    let work = &mut view.work;
    if work.busy || work.fenced || !token.load(Ordering::Acquire) {
        return None;
    }
    let (item, revision, _) = work.selected.as_ref()?;
    let draft = work.objects.as_mut()?.layout.as_mut()?;
    let editor = draft.photo.as_ref()?;
    if draft.review || !draft.editing() || !Arc::ptr_eq(&editor.active, token)
        || editor.item != *item || editor.revision != *revision
    {
        return None;
    }
    Some(draft)
}

fn settings(draft: &Draft, cx: &Context<OrdinaryStartupView>) -> Option<ImageSettings> {
    let Target::Image { settings, .. } = &draft.target else { return None };
    let mut result = settings.clone();
    for (value, input) in result.numbers.iter_mut().zip(&draft.inputs) {
        *value = input.read(cx).value().parse().ok()?;
    }
    result.valid().then_some(result)
}

fn rotate_image_180(view:&mut OrdinaryStartupView, token:&Token, window:&mut Window, cx:&mut Context<OrdinaryStartupView>) {
    let Some(draft)=current(view,token) else {return};
    if draft.photo.as_ref().is_none_or(|e|e.loading || e.sources.loading || e.preview.as_ref().and_then(|p|p.cutout.as_ref()).is_some_and(|c|c.open)) {return;}
    if draft.inputs.iter().any(|input|input.update(cx,|i,cx|i.marked_text_range(window,cx).is_some())) {return;}
    let Target::Image {settings,..}=&mut draft.target else {return};
    settings.rotate_image_180();
    if let Some(editor)=&mut draft.photo {editor.gesture=None;editor.comparing=false;}
    refresh(view,cx);
    cx.notify();
}

pub(super) fn recovery_eligible(draft:&Draft)->bool {
    draft.photo.as_ref().is_none_or(|editor|editor.replacement.is_none() && !editor.loading && !editor.sources.loading
        && editor.preview.as_ref().and_then(|p|p.cutout.as_ref()).is_none_or(|c|!c.open))
}

pub(super) fn recovery_action_eligible(draft:&Draft)->bool {
    recovery_eligible(draft) && (draft.review || draft.photo.as_ref().and_then(|editor|editor.preview.as_ref()).is_none_or(|preview|!preview.rendering))
}

pub(super) fn waiting(draft: &Draft, cx: &Context<OrdinaryStartupView>) -> bool {
    draft.photo.as_ref().is_some_and(|editor| {
        editor.loading || editor.sources.loading || editor.preview.as_ref()
            .and_then(|p| p.cutout.as_ref()).is_some_and(|c| c.open)
            || settings(draft, cx).is_none_or(|s| {
                editor.replacement.is_none() && s == editor.saved
            })
    })
}

pub(super) fn change(draft: &Draft, settings: ImageSettings) -> ImageChange {
    if let Some(row) = draft.photo.as_ref().and_then(|e| e.replacement.as_ref()) {
        ImageChange::Relink { asset: row.id.clone(), hash: row.hash.clone(), settings }
    } else if settings == ImageSettings::default() {
        ImageChange::Reset
    } else {
        ImageChange::Set(settings)
    }
}

pub(super) fn reset(view: &mut OrdinaryStartupView, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
    let Some(token) = view.work.objects.as_ref().and_then(|p| p.layout.as_ref())
        .and_then(|d| d.photo.as_ref()).map(|e| e.active.clone()) else { return };
    restore(view, &token, ImageSettings::default(), window, cx);
}

fn restore(
    view: &mut OrdinaryStartupView, token: &Token, next: ImageSettings,
    window: &mut Window, cx: &mut Context<OrdinaryStartupView>,
) {
    let Some(draft) = current(view, token) else { return };
    let Target::Image { settings, .. } = &mut draft.target else { return };
    if draft.inputs.iter().any(|input| input.update(cx, |i, cx| i.marked_text_range(window, cx).is_some())) {
        return;
    }
    *settings = next.clone();
    if let Some(editor) = &mut draft.photo {
        editor.gesture = None;
        editor.comparing = false;
    }
    for (input, value) in draft.inputs.iter().zip(next.numbers) {
        input.update(cx, |i, cx| i.set_value(value.to_string(), window, cx));
    }
    refresh(view, cx);
    cx.notify();
}

pub(super) fn open(
    view: &mut OrdinaryStartupView,
    window: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    let Some((item, revision, doc)) = &view.work.selected else { return };
    let (item, revision) = (item.clone(), *revision);
    let Some(draft) = view.work.objects.as_mut().and_then(|p| p.layout.as_mut()) else { return };
    let Target::Image { surface,id,.. } = &draft.target else { return };
    let Some(saved)=doc.controls.layers.iter().find(|l|&l.surface==surface && &l.id==id).and_then(|l|l.image.clone()) else{return;};
    let active = Arc::new(AtomicBool::new(true));
    let subscriptions = draft.inputs.iter().map(|input| {
        let token = active.clone();
        cx.subscribe_in(input, window, move |view, _, event, _, cx| {
            if matches!(event, InputEvent::Change) && current(view, &token).is_some() {
                refresh(view, cx);
                cx.notify();
            }
        })
    }).collect();
    draft.photo = Some(Editor {
        item: item.clone(),
        revision,
        active: active.clone(),
        _subscriptions: subscriptions,
        focus: std::array::from_fn(|_| cx.focus_handle()),
        gesture: None,
        saved,
        saved_layer: None,
        comparing: false,
        sources: sources::Picker::new(&active, window, cx),
        replacement: None,
        loading: false,
        preview: None,
    });
    load_source(view, None, cx);
}

fn lock_photo_owner<'a, T>(
    owner: &'a std::sync::Mutex<T>, token: &AtomicBool, until: std::time::Instant,
) -> Option<std::sync::MutexGuard<'a, T>> {
    loop {
        if !token.load(Ordering::Acquire) || std::time::Instant::now() >= until { return None; }
        match owner.try_lock() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return None,
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(
                std::time::Duration::from_millis(10).min(until.saturating_duration_since(std::time::Instant::now()))
            ),
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn photo_owner_wait_observes_cancellation_and_deadline() {
    let owner = std::sync::Mutex::new(());
    let _held = owner.lock().unwrap();
    let active = AtomicBool::new(true);
    assert!(lock_photo_owner(&owner, &active, std::time::Instant::now()).is_none());
    active.store(false, Ordering::Release);
    assert!(lock_photo_owner(&owner, &active, std::time::Instant::now() + std::time::Duration::from_secs(1)).is_none());
}

fn load_source(view: &mut OrdinaryStartupView, replacement: Option<WorkAssetRow>, cx: &mut Context<OrdinaryStartupView>) {
    let Some(draft) = view.work.objects.as_mut().and_then(|p| p.layout.as_mut()) else { return };
    let Target::Image { surface, id, .. } = &draft.target else { return };
    let Some(editor) = &mut draft.photo else { return };
    if editor.loading || draft.review { return; }
    editor.loading = true;
    editor.gesture = None;
    editor.sources.message = None;
    let (surface, id) = (surface.clone(), id.clone());
    let (item, revision) = (editor.item.clone(), editor.revision);
    let active = editor.active.clone();
    let saved = editor.saved.clone();
    let owner = view.work.owner.clone();
    let package = view.saved.inputs.work_package();
    let pending = surface_preview::VisualJob::from_counter(view.work.visual_jobs.clone());
    let token = active.clone();
    let job = cx.background_executor().spawn(async move {
        let _pending = pending;
        if !token.load(Ordering::Acquire) {
            return None;
        }
        let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
        let guard = lock_photo_owner(&owner, &token, until)?;
        let source = pixels::load(guard.as_ref()?, &package, &item, revision, &surface, &id,
            replacement.as_ref().map(|row| (row.id.as_str(), row.hash.as_str())),
            || token.load(Ordering::Acquire))?;
        drop(guard);
        let original = source.original();
        let baseline = if replacement.is_none() { source.adjusted(&saved, &token) } else { None };
        Some((Arc::new(source), original, baseline, replacement))
    });
    cx.spawn(async move |this, cx| {
        let result = job.await;
        let _ = this.update(cx, |view, cx| {
            let Some(editor) = current(view, &active).and_then(|d| d.photo.as_mut()) else { return };
            editor.loading = false;
            if let Some((source, original, baseline, replacement)) = result {
                let adjusted = baseline.map(|rendered| {
                    let image = texture(rendered, cx);
                    editor.saved_layer = Some(image.clone());
                    (editor.saved.clone(), image)
                });
                editor.replacement = replacement;
                editor.sources.rows = None;
                editor.comparing = false;
                editor.preview = Some(Preview {
                    source,
                    cutout: None,
                    original: texture(original, cx),
                    adjusted,
                    rendering: false,
                });
            } else {
                editor.sources.message = Some("The source could not be read. The layer and its current draft are unchanged.".into());
            }
            refresh(view, cx);
            cx.notify();
        });
    }).detach();
    cx.notify();
}

/// One active raster task per draft. While it runs, input events only update the
/// fields. Its completion samples the latest fields again, coalescing pointer moves.
pub(super) fn refresh(view: &mut OrdinaryStartupView, cx: &mut Context<OrdinaryStartupView>) {
    let Some(draft) = view.work.objects.as_mut().and_then(|p| p.layout.as_mut()) else { return };
    let Some(request) = settings(draft, cx) else { return };
    let Some(editor) = &mut draft.photo else { return };
    editor.comparing = false;
    let Some(preview) = &mut editor.preview else { return };
    if preview.rendering || preview.adjusted.as_ref().is_some_and(|(s, _)| s == &request) {
        return;
    }
    preview.rendering = true;
    let source = preview.source.clone();
    let token = editor.active.clone();
    let active = token.clone();
    let pending = surface_preview::VisualJob::from_counter(view.work.visual_jobs.clone());
    let job = cx.background_executor().spawn(async move {
        let _pending = pending;
        let rendered = source.adjusted(&request, &token);
        (source, request, rendered)
    });
    cx.spawn(async move |this, cx| {
        let (source, requested, rendered) = job.await;
        let _ = this.update(cx, |view, cx| {
            let Some(draft) = current(view, &active) else { return };
            let changed = settings(draft, cx).as_ref() != Some(&requested);
            let Some(preview) = draft.photo.as_mut().and_then(|e| e.preview.as_mut()) else { return };
            if !Arc::ptr_eq(&preview.source, &source) { return; }
            preview.rendering = false;
            if let Some(image) = rendered {
                preview.adjusted = Some((requested, texture(image, cx)));
            }
            if changed {
                refresh(view, cx);
            }
            cx.notify();
        });
    }).detach();
}

impl Editor {
    pub(super) fn render(
        &self,
        draft: &Draft,
        disabled: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap_2().min_w_0()
            .child(self.source_controls(disabled || self.loading, cx));
        let token=self.active.clone();
        panel=panel.child(Button::new("work.photo.rotate180").label("Rotate image 180°")
            .on_activate(disabled || self.loading || self.sources.loading || self.preview.as_ref().and_then(|p|p.cutout.as_ref()).is_some_and(|c|c.open),cx.listener(move |view,_,window,cx|rotate_image_180(view,&token,window,cx))));
        let values = settings(draft, cx);
        let mut crop = Crop::FULL;
        if let Some(s) = &values {
            crop.0.copy_from_slice(&s.numbers[..4]);
        }
        if let Some(preview) = &self.preview {
            panel = panel.child(cutout::tools(self, preview, disabled, cx));
            if preview.cutout.as_ref().is_some_and(|c| c.open) {
                return panel;
            }
            let source = &preview.source;
            let frame = source.frame;
            let original = div().flex().flex_col().gap_1().w(px(360.)).max_w_full()
                .child(format!("Source · {} × {} px", source.width, source.height))
                .child(self.crop_surface(preview, crop, disabled || values.is_none(), cx));
            let compared = self.saved_layer.as_ref().filter(|_| self.comparing);
            let label = if compared.is_some() { "Saved layer" } else { "Draft layer" };
            let mut after = div().flex().flex_col().gap_1().w(px(360.)).max_w_full()
                .child(format!("{label} · {} × {}", frame.width, frame.height));
            if let Some(image) = compared.or_else(|| preview.adjusted.as_ref().map(|(_, image)| image)) {
                after = after.child(controls::picture(image, cx));
            }
            panel = panel
                .child(div().flex().flex_wrap().gap_2().child(original).child(after))
                .child("Drag the crop edges or corners to resize. Drag inside to move the crop. Arrow keys move it by 1%, or 10% with Shift.")
                .child(self.crop_presets(source, crop, disabled, cx));
        } else if !self.loading {
            panel = panel.child("The source preview is unavailable. You can still adjust this layer with the fields below.");
        }
        if self.loading {
            panel = panel.child("Loading the source image…");
        } else if values.is_none() {
            panel = panel.child("Preview paused. Keep the crop within the image and each adjustment within its range.");
        }
        for i in 4..7 {
            let value = draft.inputs[i].read(cx).value().parse::<f64>().ok().filter(|v| v.is_finite());
            panel = panel.child(self.slider(i, value, disabled, cx));
        }
        panel.child(self.color_presets(disabled, cx))
            .child(div().text_sm().child("The preview shows the layer before rotation and opacity. Apply changes to save the adjustments and keep the original file unchanged."))
    }
}
