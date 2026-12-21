use super::*;
use crate::{
    ordinary_code_view::sites_preview::SitesPreviewUi,
    retained_site_preview::html::{Document, FolderOwner, HtmlFile},
};

pub(super) struct Page {
    pub(super) file: Arc<HtmlFile>,
    pub(super) source: text_view::Document,
}
impl Page {
    pub(super) fn new(name: String, held: File, bytes: Arc<[u8]>) -> Self {
        let excerpt = &bytes[..bytes.len().min(DOCUMENT_SOURCE_EXCERPT)];
        let source = text_view::Document::new(excerpt, None);
        Self { source, file: Arc::new(HtmlFile { name, held, bytes }) }
    }
}

fn cleanup_notice(result: Result<bool, ()>) -> Option<&'static str> {
    match result {
        Ok(true) => None,
        Ok(false) => Some("HTML preview cleanup is pending. Retry cleanup and keep this window open."),
        Err(()) => Some("HTML preview cleanup is unconfirmed. Retry cleanup and keep this window open."),
    }
}

#[::core::prelude::v1::test]
fn html_cleanup_refuses_release_until_retirement_is_confirmed() {
    assert!(cleanup_notice(Ok(false)).unwrap().contains("pending"));
    assert!(cleanup_notice(Err(())).unwrap().contains("unconfirmed"));
    assert!(cleanup_notice(Ok(true)).is_none());
}

#[::core::prelude::v1::test]
fn html_page_retains_original_bytes_and_inert_source_excerpt() {
    use std::io::Write;

    let mut bytes = b"<html><script src=\"https://example.invalid/a.js\"></script>".to_vec();
    bytes.resize(DOCUMENT_SOURCE_EXCERPT + 17, b'x');
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
    let path = std::env::temp_dir().join(format!("musebench-html-source-{}-{unique}.html", std::process::id()));
    let mut held = std::fs::OpenOptions::new().read(true).write(true)
        .create_new(true).open(&path).unwrap();
    held.write_all(&bytes).unwrap();
    let page = Page::new("fixture.html".into(), held, bytes.clone().into());
    assert_eq!(page.file.bytes.as_ref(), bytes.as_slice());
    assert_eq!(page.source.excerpt.as_ref(), std::str::from_utf8(&bytes[..DOCUMENT_SOURCE_EXCERPT]).unwrap());
    assert!(page.source.excerpt.contains("https://example.invalid/a.js"));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    drop(page);
    std::fs::remove_file(path).unwrap();
}

// Keep the HTML owner until the WebView controller and any environment
// creation have settled. A close action explicitly retries uncertain cleanup.
pub(super) fn retire(v: &mut Viewer, cx: &App) -> bool {
    let Some(ui)=v.html.as_mut() else {v.html_cleanup=false;return true;};
    if let Some(notice)=cleanup_notice(ui.retire_document(cx)) {
        v.html_cleanup=true;v.pending=true;v.notice=notice.into();return false;
    }
    v.html=None;v.html_cleanup=false;v.pending=false;true
}

// The stored source is an inert, byte-bounded snapshot. No DOM, network,
// scripting or new file grant is involved in source navigation.
pub(super) fn source_mode(v: &mut Viewer, source: bool, cx: &mut App) -> bool {
    let Some(doc) = &v.snapshot else { return false };
    if !matches!(doc.content, Content::Html(_)) || v.pending || v.saving
        || v.comments.active || v.comments.capturing || v.comments.writing || v.comments.speech_busy()
    {
        return false;
    }
    if v.show_source == source { return true; }
    if source && v.html.as_mut().is_some_and(|ui| ui.hide_document(cx).is_err()) {
        v.notice = "Could not switch the document display.".into();
        return false;
    }
    v.show_source = source;
    v.selection = Default::default();
    v.reading = Default::default();
    v.reading.moving(doc, 0, source);
    true
}

pub(super) fn show(
    this: &mut OrdinaryStartupView,
    file: Arc<HtmlFile>,
    folder: Option<FolderOwner>,
    cx: &mut Context<OrdinaryStartupView>,
) {
    let Some(v) = &mut this.document_viewer else {
        return;
    };
    if let Some(ui) = v.html.as_mut() {
        if ui.document_zoom(ZOOM[v.zoom]).is_err() {
            v.notice = "Could not change the HTML zoom.".into();
        }
        cx.notify();
        return;
    }
    let selected = this
        .selected
        .as_ref()
        .filter(|s| Some(*s) == this.saved.sidebar.active.as_ref())
        .and_then(|s| {
            s.task_id
                .as_ref()
                .map(|t| (s.project_id.clone(), t.clone()))
        });
    let profile = this.saved.profile.clone();
    let serial = v.serial;
    let live = v.live.clone();
    v.pending = true;
    v.notice = "Opening local HTML preview…".into();
    let job = cx
        .background_executor()
        .spawn(async move { Document::prepare(profile, file, folder, selected, live) });
    cx.spawn(async move |this, cx| {
        let result = job.await;
        let _ = this.update(cx, |this, cx| {
            let Some(v) = this.document_viewer.as_mut().filter(|v| v.serial == serial) else {
                return;
            };
            match result.and_then(|spec| {
                SitesPreviewUi::local_document(spec)
                    .map_err(|_| "The isolated HTML preview could not open.")
            }) {
                Ok(ui) => {
                    v.html = Some(ui);
                }
                Err(reason) => {
                    v.pending = false;
                    // The retained snapshot remains available without starting a WebView.
                    v.show_source = true;
                    v.notice = format!("{reason} Showing the retained HTML source.");
                }
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}
impl OrdinaryStartupView {
    pub(in super::super) fn poll_document_html(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.document_viewer.as_mut() else {
            return;
        };
        let Some(ui) = &mut v.html else {
            return;
        };
        // Source find and project verification own their own pending flag.
        if !v.pending || v.refreshing || v.show_source || v.html_cleanup {
            return;
        }
        match ui.poll_document(w, cx) {
            Ok(true) => {
                if v.pending {
                    v.pending = false;
                    if !v.saving {v.notice.clear();}
                }
            }
            Ok(false) => {
                let entity = cx.entity().downgrade();
                w.on_next_frame(move |_, cx| {
                    let _ = entity.update(cx, |_, cx| cx.notify());
                });
            }
            Err(()) => {
                if retire(v,cx) {
                    v.show_source = true;
                    v.notice = "The isolated HTML preview stopped. Showing the retained HTML source.".into();
                }
            }
        }
    }
}
pub(super) fn render(
    this: &OrdinaryStartupView,
    mut panel: Stateful<Div>,
    page: &Page,
    cx: &mut Context<OrdinaryStartupView>,
) -> AnyElement {
    let v = this.document_viewer.as_ref().unwrap();
    let doc = v.snapshot.as_ref().unwrap();
    let file = &page.file;
    panel = panel.child(
        div()
            .id("ordinary.document.html.name")
            .role(Role::Heading)
            .aria_label(file.name.clone())
            .child(file.name.clone()),
    );
    let mut controls = div().flex().flex_wrap().gap_2();
    if v.html_cleanup {
        let serial=v.serial;
        controls=controls.child(Button::new("ordinary.document.html.retry-cleanup")
            .label("Retry preview cleanup")
            .on_activate(false,cx.listener(move |this,_,w,cx| {
                if !w.is_visible() || !w.is_window_active() {return;}
                let Some(view)=this.document_viewer.as_mut().filter(|v|v.serial==serial && v.html_cleanup) else {return;};
                if retire(view,cx) {
                    if source_mode(view,true,cx) {
                        view.notice="The isolated HTML preview stopped. Showing the retained HTML source.".into();
                    } else {
                        view.notice="Preview cleanup completed. Close the document or return to project documents.".into();
                    }
                }
                cx.notify();
            })));
    }
    if v.project.is_some() {
        controls = controls.child(
            Button::new("ordinary.document.browse-again")
                .label("Back to project documents")
                .on_activate(
                    v.pending || v.saving || v.comments.writing || v.comments.capturing || v.comments.speech_busy(),
                    cx.listener(|this, _, w, cx| this.return_to_project_documents(w, cx)),
                ),
        );
    }
    controls=this.comment_controls(controls,cx);
    let zoom = v.zoom;
    let fixed=v.saving||v.comments.active||v.comments.capturing||v.comments.writing||v.comments.speech_busy();
    controls = controls.child(
        Button::new("ordinary.document.html.source")
            .label(if v.show_source {
                "Show HTML page"
            } else {
                "Show HTML source"
            })
            .on_activate(
                v.pending || fixed,
                cx.listener(|this, _, _, cx| {
                    if let Some(view) = &mut this.document_viewer {
                        let next = !view.show_source;
                        if source_mode(view, next, cx) {
                            let zoom = view.zoom;
                            this.show_document_page(0, zoom, cx);
                        }
                        cx.notify();
                    }
                }),
            ),
    );
    controls = controls
        .child(
            Button::new("ordinary.document.html.zoom-out")
                .label("Zoom out")
                .on_activate(
                    v.pending || fixed || zoom == 0,
                    cx.listener(move |this, _, _, cx| {
                        this.show_document_page(0, zoom.saturating_sub(1), cx)
                    }),
                ),
        )
        .child(format!("{}%", ZOOM[zoom]))
        .child(
            Button::new("ordinary.document.html.zoom-in")
                .label("Zoom in")
                .on_activate(
                    v.pending || fixed || zoom + 1 == ZOOM.len(),
                    cx.listener(move |this, _, _, cx| this.show_document_page(0, zoom + 1, cx)),
                ),
        );
    controls = this.reading_controls(controls, v, doc, v.pending || fixed, cx);
    if v.show_source && !(v.pending && v.project.is_some()) {
        let excerpt = page.source.excerpt.clone();
        controls = controls.child(Button::new("ordinary.document.html.copy")
            .label(if file.bytes.len() > DOCUMENT_SOURCE_EXCERPT { "Copy HTML excerpt" } else { "Copy HTML source" })
            .on_activate(v.pending || fixed, cx.listener(move |_, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(excerpt.to_string()));
            })));
    }
    let surface = if v.reading.visible(v, doc) {
        div().id(("ordinary.document.html.reading", v.reading.fragment_id()))
    } else { div().id("ordinary.document.html.surface") };
    let mut body = surface
        .role(Role::Group)
        .aria_label(if v.show_source { "HTML source" } else { "Local HTML preview" })
        .flex_1()
        .min_h_0()
        .min_w_0();
    if v.show_source {
        if !(v.pending && v.project.is_some()) {
            let field = if v.reading.visible(v, doc) {
                v.reading.field(v, doc, ZOOM[zoom])
            } else {
                page.source.render(doc.stamp, true, ZOOM[zoom], &v.selection)
            };
            let source = div().id("ordinary.document.html.excerpt").w_full().child(field);
            body = body.overflow_y_scroll().child(this.comment_layer(source, cx));
        }
        if DOCUMENT_SOURCE_EXCERPT < file.bytes.len() {
            body = body.child("Showing the first 256 KiB of HTML source.");
        }
    } else if let Some((frame,width,height))=&v.comments.html_image {
        let page=div().id("ordinary.document.html.captured").w(px(*width)).h(px(*height)).child(img(frame.clone()).size_full());
        body=body.overflow_scroll().child(this.comment_layer(page,cx));
    } else if let Some(ui) = v.html.as_ref().filter(|_| !v.html_cleanup) {
        if let Some(child) =
            ui.document_element(cx, |this| this.document_viewer.as_mut()?.html.as_mut())
        {
            body = body.child(child);
        }
    }
    if !v.notice.is_empty() {
        panel = panel.child(
            div()
                .id("ordinary.document.html.status")
                .role(Role::Status)
                .aria_label(v.notice.clone())
                .child(v.notice.clone()),
        );
    }
    panel = panel.child(controls);
    if let Some(bar) = this.source_preview_bar(v, doc, v.pending || fixed, cx) {
        panel = panel.child(bar);
    }
    if let Some(bar) = this.reading_bar(v, doc, v.pending || fixed, cx) {
        panel = panel.child(bar);
    }
    panel.child(body).child(this.comment_panel(cx)).into_any_element()
}
