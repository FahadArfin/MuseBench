// Project previews use a separate WebView sandbox. Freeze a single verified
// frame and retire its controller before creating the chat-owned editor.
fn decode_note_viewport(
    bytes: Vec<u8>,
    rect: [i32; 4],
) -> Option<(Arc<Vec<u8>>, Arc<RenderImage>)> {
    let mut raster =
        musebench_platform::image_media::decode_raster(&bytes, "image/jpeg")?.into_rgba8();
    if raster.width() != rect[2] as u32 || raster.height() != rect[3] as u32 {
        return None;
    }
    for pixel in raster.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some((
        Arc::new(bytes),
        Arc::new(RenderImage::new(vec![image::Frame::new(raster)])),
    ))
}

fn note_input(
    w: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) -> (Entity<TextareaState>, gpui::Subscription) {
    let input = cx.new(|cx| {
        TextareaState::new(w, cx)
            .auto_grow(2, 5)
            .placeholder("What should change in this area?")
    });
    let subscription = cx.subscribe_in(&input, w, |_, _, event, _, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify();
        }
    });
    input.read(cx).focus_handle(cx).focus(w, cx);

    (input, subscription)
}

fn project_page_reference(relative: &str) -> Option<String> {
    // A non-resolving origin satisfies the annotation schema without sharing
    // drive letters, profile directories or the preview's session token.
    let mut page = url::Url::parse("https://project.invalid/").ok()?;
    {
        let mut segments = page.path_segments_mut().ok()?;
        for part in relative.split(['/', '\\']) {
            if matches!(part, "" | "." | "..")
                || part.contains(':')
                || part.chars().any(char::is_control)
            {
                return None;
            }
            segments.push(part);
        }
    }
    page_reference(page.as_str())
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn annotate_project_snapshot(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !w.is_window_active() || !w.is_visible() || self.session_browser.owner.is_some()
            || self.project_preview.capturing_note {
            return;
        }
        let Some((route, path)) = self.annotation_page(cx) else {
            return;
        };
        let Some(owner) = self.selected.clone() else {
            return;
        };
        let Some(page) = project_page_reference(&path) else {
            self.project_preview.capture_issue = Some("This page path cannot be shared. Try another HTML file.");
            cx.notify();
            return;
        };
        let Some(rect) = geometry(route.view.read(cx)) else {
            self.project_preview.capture_issue = Some("Wait for the preview to settle, then try Annotate again.");
            cx.notify();
            return;
        };
        let deadline = Instant::now() + Duration::from_secs(6);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if crate::retained_site_preview::pixels::capture(
            &route.view.read(cx).raw().webview(),
            deadline,
            move |bytes| {
                let _ = tx.try_send(bytes);
            },
        )
        .is_none()
        {
            self.project_preview.capture_issue = Some("Couldn’t capture this page. Reload the preview and retry.");
            cx.notify();
            return;
        }
        // Keep the toolbar geometry fixed until capture completes. A second
        // click must not start another editor for this same WebView.
        self.project_preview.capturing_note = true;
        cx.notify();
        let work = cx.background_executor().spawn(async move {
            let bytes = rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .ok()??;
            decode_note_viewport(bytes, rect)
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |s, w, cx| {
                if s.project_preview.generation_for_notes() != route.generation {
                    return;
                }
                s.project_preview.capturing_note = false;
                cx.notify();
                let Some((current, current_path)) = s.annotation_page(cx) else {
                    return;
                };
                if current.generation != route.generation
                    || current.navigation != route.navigation
                    || current.view != route.view
                    || current_path != path
                    || s.selected.as_ref() != Some(&owner)
                    || s.session_browser.owner.is_some()
                    || !w.is_visible()
                    || !w.is_window_active()
                    || geometry(current.view.read(cx)) != Some(rect)
                {
                    s.project_preview.capture_issue = Some("Preview changed. Choose Annotate to capture it again.");
                    return;
                }
                let Some((jpeg, image)) = result.filter(|_| Instant::now() < deadline) else {
                    s.project_preview.capture_issue = Some("Couldn’t capture the current frame. Try Annotate again.");
                    return;
                };
                s.stop_project_preview(w, cx);
                if s.project_preview.active() || s.selected.as_ref() != Some(&owner) {
                    return;
                }
                let (input, subscription) = note_input(w, cx);
                let mut browser = SessionBrowser {
                    owner: Some(owner.clone()),
                    focus_scope: Some(cx.focus_handle()),
                    ..Default::default()
                };
                browser.notes.ticket = Some(Arc::new(AtomicBool::new(true)));
                browser.notes.editor = Some(Editor {
                    owner,
                    web: None,
                    viewport: rect,
                    status: browser.status.clone(),
                    epoch: 0,
                    url: String::new(),
                    page,
                    jpeg,
                    image,
                    input,
                    elements: None,
                    element: None,
                    _subscription: subscription,
                    bounds: Rc::new(Cell::new(None)),
                    anchor: None,
                    selection: Area::FULL,
                    markup: Markup::new(w, cx),
                    rows: Vec::new(),
                    editing: None,
                    saving: false,
                });
                s.session_browser = browser;
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::project_page_reference;
    #[test]
    fn project_note_references_preserve_relative_paths_only() {
        assert_eq!(
            project_page_reference("demo/a #1.html").as_deref(),
            Some("https://project.invalid/demo/a%20%231.html")
        );
        for path in [
            "C:/private/a.html",
            "/private/a.html",
            "../a.html",
            "a/../b.html",
            r"\\host\share",
        ] {
            assert!(project_page_reference(path).is_none());
        }
    }
}
