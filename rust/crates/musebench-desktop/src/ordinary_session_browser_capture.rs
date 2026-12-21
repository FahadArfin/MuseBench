// Decode only the single captured viewport. The preview and the outgoing
// image use the same PNG, with no subsequent WebView or screen capture.
impl OrdinaryStartupView {
    fn preview_page(&mut self, ticket: Arc<AtomicBool>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_browser(&ticket) || !self.review_valid(w, cx) { return; }
        let b = &mut self.session_browser;
        let Some(r) = b.request.as_mut() else { return };
        if !matches!(r.request.action(), Action::BrowserCapture) || r.preview.is_some() || r.capturing { return; }
        let Some(web) = b.web.clone() else { return };
        let Some(rect) = notes::geometry(web.read(cx)) else {
            self.finish_browser_review("Reduce the size of the browser before capturing.", cx);
            return;
        };
        let deadline = Instant::now() + Duration::from_secs(6);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if crate::retained_site_preview::pixels::capture_png(&web.read(cx).raw().webview(), deadline, move |bytes| {
            let _ = tx.try_send(bytes);
        }).is_none() {
            self.finish_browser_review("The browser could not capture the page.", cx);
            return;
        }
        r.capturing = true;
        let page = r.page.clone();
        let active = ticket.clone();
        let job = cx.background_executor().spawn(async move {
            let bytes = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()??;
            if !active.load(Ordering::Acquire) || bytes.len() > 8 * 1024 * 1024 { return None; }
            let mut pixels = musebench_platform::image_media::decode_raster(&bytes, "image/png")?.into_rgba8();
            let (width, height) = pixels.dimensions();
            if width != rect[2] as u32 || height != rect[3] as u32 { return None; }
            for pixel in pixels.pixels_mut() { pixel.0.swap(0, 2); }
            if !active.load(Ordering::Acquire) || Instant::now() >= deadline { return None; }
            let encoded = STANDARD.encode(bytes);
            Some(Preview {
                value: json!({"page":page,"width":width,"height":height,
                    "imageDataUrl":format!("data:image/png;base64,{encoded}")}),
                description: format!("Share this {width} × {height} page image and site with Muse?\n{page}\nReview all visible text and personal details first."),
                pixels: Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))),
            })
        });
        cx.spawn_in(w, async move |this, cx| {
            let preview = job.await;
            let _ = this.update_in(cx, |v, w, cx| {
                if !v.pending_browser(&ticket) { return; }
                let Some(preview) = preview.filter(|_| Instant::now() < deadline
                    && v.review_valid(w, cx) && v.session_browser.web.as_ref() == Some(&web)
                    && notes::geometry(web.read(cx)) == Some(rect)) else {
                    v.finish_browser_review("The capture changed, timed out or exceeded 8 MiB. Nothing was shared.", cx);
                    return;
                };
                if web.read(cx).set_visible(false).is_err() {
                    v.finish_browser_review("This preview could not be opened.", cx);
                    return;
                }
                if let Some(r) = &mut v.session_browser.request {
                    r.capturing = false;
                    r.preview = Some(preview);
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
