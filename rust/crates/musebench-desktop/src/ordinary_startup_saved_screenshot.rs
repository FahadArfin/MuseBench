//! User-initiated previews for the selected saved message. Keep at most one
//! decoded screenshot in the retained history window, including paged chats.
use super::*;

fn screenshot_profile_current<P>(requested: &Arc<P>, current: &Arc<P>) -> bool {
    Arc::ptr_eq(requested, current)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_screenshot_rejects_replaced_profile() {
    let original = Arc::new(());
    let replacement = Arc::new(());
    assert!(screenshot_profile_current(&original, &original.clone()));
    assert!(!screenshot_profile_current(&original, &replacement));
}

#[derive(Clone, PartialEq)]
struct Target {
    owner: Selection,
    message: String,
    revision: String,
    index: usize,
    digest: String,
    image_revision: String,
}

impl Target {
    fn matches(&self, row: &Message) -> bool {
        row.id == self.message && row.revision == self.revision
            && row.attachments.get(self.index).is_some_and(|a|
                a.kind == "image" && a.hash.as_ref() == Some(&self.digest)
                && a.image_revision.as_ref() == Some(&self.image_revision))
    }
    fn active(&self, view: &OrdinaryStartupView) -> bool {
        !view.closing && view.section == Section::Code && view.document_viewer.is_none()
            && view.selected.as_ref() == Some(&self.owner)
            && view.saved.sidebar.active.as_ref() == Some(&self.owner)
    }
    fn row(&self, view: &OrdinaryStartupView) -> Option<usize> {
        if !self.active(view) { return None; }
        view.messages.iter().position(|m| self.matches(m))
    }
}

pub(super) struct Preview {
    target: Target,
    image: Arc<RenderImage>,
    original: (u32, u32),
    display: (u32, u32),
    comments: Vec<String>,
    scale: Option<usize>,
    focus: FocusHandle,
}

const ZOOM: [u32; 7] = [25, 50, 75, 100, 150, 200, 400];
#[derive(Clone, Copy)]
enum Action {
    Close,
    Fit,
    Zoom(usize),
}

impl OrdinaryStartupView {
    fn load_saved_screenshot(&mut self, target: Target, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || target.row(self).is_none() { return; }
        let Some(task) = target.owner.task_id.clone() else { return };
        // Retire the old texture before starting a potentially large decode.
        for (i, row) in self.messages.iter_mut().enumerate() {
            if row.screenshot.take().is_some() {
                self.history_viewport.state.remeasure_items(i..i+1);
            }
        }
        self.loading = true;
        self.status = "Opening saved screenshot…".into();
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        let request = target.clone();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(12);
            let (mut pixels, comments) = profile.saved_message_image(
                &request.owner.project_id, &task, &request.message, &request.revision,
                &request.digest, &request.image_revision, deadline,
            ).ok()?;
            let original = pixels.dimensions();
            let longest = original.0.max(original.1);
            if longest > 4096 {
                let scaled = |n| (u64::from(n) * 4096 / u64::from(longest)).max(1) as u32;
                pixels = image::imageops::thumbnail(&pixels, scaled(original.0), scaled(original.1));
            }
            if Instant::now() >= deadline { return None; }
            for pixel in pixels.pixels_mut() { pixel.0.swap(0, 2); }
            let display = pixels.dimensions();
            let image = Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]));
            Some((image, original, display, comments))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                // A profile replacement can preserve the same chat identifiers.
                // Do not clear its loading state or attach an image from the old profile.
                if !screenshot_profile_current(&expected_profile, &view.saved.profile) { return; }
                view.loading = false;
                cx.notify();
                let Some(i) = target.row(view) else { return };
                let Some((image, original, display, comments)) = result else {
                    view.status = "This screenshot changed or could not be opened. Reopen the chat to refresh it.".into();
                    return;
                };
                let focus = cx.focus_handle();
                view.messages[i].screenshot = Some(Box::new(Preview {
                    target, image, original, display, comments, scale: None, focus: focus.clone(),
                }));
                view.status = "Saved screenshot".into();
                view.history_viewport.state.remeasure_items(i..i+1);
                view.history_viewport.state.scroll_to(ListOffset { item_ix: i, offset_in_item: px(0.) });
                focus.focus(w, cx);
            });
        }).detach();
        cx.notify();
    }

    fn saved_screenshot_action(
        &mut self, target: &Target, action: Action, w: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(i) = target.row(self) else { return };
        let Some(open) = self.messages[i].screenshot.as_mut().filter(|p| &p.target == target) else { return };
        match action {
            Action::Close => {
                self.messages[i].screenshot = None;
                self.status = "Saved messages".into();
                self.keyboard.history.focus(w, cx);
            }
            Action::Fit => open.scale = None,
            Action::Zoom(n) if n < ZOOM.len() => open.scale = Some(n),
            _ => return,
        }
        self.history_viewport.state.remeasure_items(i..i+1);
        cx.notify();
    }

    pub(super) fn saved_screenshot_button(
        &self, row: &Message, index: usize, busy: bool, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let item = row.attachments.get(index).filter(|a| a.kind == "image")?;
        let target = Target {
            owner: self.selected.clone()?,
            message: row.id.clone(),
            revision: row.revision.clone(),
            index,
            digest: item.hash.clone()?,
            image_revision: item.image_revision.clone()?,
        };
        if !target.active(self) || target.owner.task_id.is_none() { return None; }
        let current = row.screenshot.as_ref().is_some_and(|p| p.target == target);
        let id = SharedString::from(format!("ordinary.history.{}.image.{index}", row.id));
        let label = if current { format!("Hide {}", item.name) } else { format!("View {}", item.name) };
        Some(Button::new(id).label(label).on_activate(busy && !current,
            cx.listener(move |view, _, w, cx| {
                if current {
                    view.saved_screenshot_action(&target, Action::Close, w, cx);
                } else {
                    view.load_saved_screenshot(target.clone(), w, cx);
                }
            })).into_any_element())
    }

    pub(super) fn saved_screenshot(
        &self, row: &Message, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let open = row.screenshot.as_ref().filter(|p| p.target.active(self) && p.target.matches(row))?;
        let attachment = &row.attachments[open.target.index];
        let target = open.target.clone();
        let title = format!("{} · {} × {}", attachment.name, open.original.0, open.original.1);
        let zoom = open.scale.map_or_else(|| "Fit".to_string(), |n| format!("{}%", ZOOM[n]));
        let scope = format!("ordinary.history.{}.preview-image.{}", row.id, target.index);
        let mut tools = div().flex().flex_wrap().items_center().gap_1();
        let step = open.scale.unwrap_or(3);
        for (key, label, action, disabled) in [
            ("close", "Close screenshot", Action::Close, false),
            ("fit", "Fit screenshot", Action::Fit, open.scale.is_none()),
            ("actual", "Preview at 100%", Action::Zoom(3), open.scale == Some(3)),
            ("out", "Zoom screenshot out", Action::Zoom(step.saturating_sub(1)), step == 0),
            ("in", "Zoom screenshot in", Action::Zoom(step + 1), step + 1 >= ZOOM.len()),
        ] {
            let request = target.clone();
            tools = tools.child(Button::new(SharedString::from(format!("{scope}.{key}")))
                .label(label)
                .on_activate(disabled, cx.listener(move |view, _, w, cx| {
                    view.saved_screenshot_action(&request, action, w, cx)
                })));
        }
        let mut panel = div().id(SharedString::from(scope.clone()))
            .role(Role::Group).aria_label(title.clone())
            .track_focus(&crate::accessibility::tab_target(&open.focus, true))
            .flex().flex_col().gap_2().min_w_0().w_full()
            .child(title)
            .child(tools.child(div().id("saved.image.zoom").role(Role::Status).aria_label(zoom.clone()).child(zoom)))
            .capture_key_down(cx.listener(move |view, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    view.saved_screenshot_action(&target, Action::Close, w, cx);
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }));
        let mut picture = div().id(SharedString::from(format!("{scope}.picture")))
            .role(Role::Image).aria_label(attachment.name.clone())
            .flex_none();
        if let Some(n) = open.scale {
            let scale = ZOOM[n] as f32 / 100.;
            picture = picture.w(px(open.display.0 as f32 * scale))
                .h(px(open.display.1 as f32 * scale));
        } else {
            picture = picture.w_full().h(px((open.original.1 as f32).clamp(64., 380.)));
        }
        let picture = picture.child(img(open.image.clone()).size_full().object_fit(ObjectFit::Contain));
        panel = panel.child(div().id(SharedString::from(format!("{scope}.pan.{:?}", open.scale)))
            .w_full().min_w_0().max_h(px(390.)).overflow_scroll().child(picture));
        if open.original.0.max(open.original.1) > 4096 {
            panel = panel.child("The preview is downsampled to 4,096 pixels on its longest side.");
        }
        if !open.comments.is_empty() {
            let mut comments = div().id(SharedString::from(format!("{scope}.comments")))
                .role(Role::Group).aria_label("Screenshot comments")
                .flex().flex_col().gap_1().max_h(px(150.)).overflow_y_scroll();
            for (index, text) in open.comments.iter().enumerate() {
                let label = format!("{}. {text}", index + 1);
                comments = comments.child(div().id(("saved.image.comment", index))
                    .role(Role::Label).aria_value(label.clone()).child(label));
            }
            panel = panel.child(comments);
        }
        Some(panel.into_any_element())
    }
}
