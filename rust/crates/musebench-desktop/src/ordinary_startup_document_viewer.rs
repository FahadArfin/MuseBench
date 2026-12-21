//! Preview and reviewed text editing of an explicitly selected project document.
use super::*;
use musebench_platform::services::{document_preview_kind, DocumentPreviewKind, DOCUMENT_TEXT_LIMIT, DOCUMENT_SNAPSHOT_LIMIT, DOCUMENT_SOURCE_EXCERPT};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::Read,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};

#[path = "ordinary_viewer_archive.rs"]
mod archive;
#[path = "ordinary_viewer_office.rs"]
mod office;
#[path = "ordinary_viewer_markdown_assets.rs"] mod markdown_assets;
#[path = "ordinary_viewer_text.rs"]
mod text_view;
#[path = "ordinary_viewer_reading.rs"]
mod reading;
#[path="ordinary_viewer_save.rs"] mod save;
#[path="ordinary_viewer_reload.rs"] mod reload;
#[path = "ordinary_viewer_pdf_tools.rs"]
mod pdf_tools;
#[path = "ordinary_viewer_pdf.rs"]
mod pdf;
#[path = "ordinary_viewer_project.rs"]
mod project;
#[path = "ordinary_viewer_project_edit.rs"]
mod project_edit;

static NEXT_DOCUMENT_VIEW: AtomicU64 = AtomicU64::new(1);
const MAX_FILE: usize = 40 * 1024 * 1024;
const ZOOM: [u32; 6] = [50, 75, 100, 125, 150, 200];
struct Deadline {
    codec_profile: Option<Arc<musebench_platform::ordinary_profile::OrdinaryProfile>>,
    live: Arc<AtomicBool>,
    until: Instant,
}
impl Deadline {
    fn new(live: Arc<AtomicBool>) -> Self {
        Self {
            codec_profile:None,
            live,
            until: Instant::now() + Duration::from_secs(25),
        }
    }
    fn with_profile(mut self,profile:Arc<musebench_platform::ordinary_profile::OrdinaryProfile>)->Self {
        self.codec_profile=Some(profile);
        self
    }
    fn check(&self) -> Result<(), &'static str> {
        if !self.live.load(Ordering::Acquire) {
            Err("Preview closed.")
        } else if Instant::now() >= self.until {
            Err("This document exceeded the preview time limit.")
        } else {
            Ok(())
        }
    }
}
#[path="ordinary_viewer_html.rs"] mod html_view;
#[path = "ordinary_viewer_avif.rs"] mod avif;
#[path = "ordinary_viewer_images.rs"] mod pictures;
#[path = "ordinary_viewer_vector.rs"] mod vector;
enum Content {
    Picture(Arc<pictures::Picture>),
    Html(html_view::Page),
    Pdf(pdf::Pdf),
    Office(office::Office),
    Text(text_view::Document),
}
#[cfg(all(test, feature = "standalone", debug_assertions))]
impl Viewer {
    pub(super) fn private_fixture_document_state(&self)->serde_json::Value{
        serde_json::json!({"pending": self.pending, "notice":self.notice, "snapshot":self.snapshot.as_ref().map(|d|(&d.name,d.bytes)), "fromMessage":self.project.as_ref().is_some_and(|p|p.from_message),"owner":self.project.as_ref().is_some_and(|p|p.owner.is_some())})
    }
    pub(super) fn displayed_message_file(&self, expected: &str) -> bool {
        !self.pending && self.project.as_ref().is_some_and(|p|p.from_message && p.owner.is_some())
            && self.snapshot.as_ref().is_some_and(|s|s.name == expected && s.bytes > 0)
    }
}
#[path="ordinary_viewer_comments.rs"] mod comments;
struct Snapshot {
    stamp: u64,
    comment_source:Option<Arc<musebench_platform::ordinary_profile::DocumentCommentSource>>,
    original: Arc<[u8]>,
    name: String,
    sha: String,
    bytes: usize,
    content: Content,
}
impl Snapshot {
    fn from_held(file: File, budget: &Deadline) -> Result<Self, &'static str> {
        let name = crate::native_file_name::import_file_name(&file, "documentPreview")
            .map_err(|_| "Choose a supported document or text file.")?;
        let len = file
            .metadata()
            .map_err(|_| "The selected file is unavailable.")?
            .len();
        let ext = name.rsplit_once('.').ok_or("The file has no supported extension.")?.1.to_ascii_lowercase();
        let kind = document_preview_kind(&ext).ok_or("Unsupported document format.")?;
        let text = matches!(kind, DocumentPreviewKind::Text | DocumentPreviewKind::Markdown);
        if text && len > DOCUMENT_SNAPSHOT_LIMIT {
            return Err("This file exceeds the 100 MiB snapshot limit.");
        }
        if !text && (len > MAX_FILE as u64 || kind != DocumentPreviewKind::Html && len == 0) {
            return Err("Choose a nonempty document up to 40 MiB.");
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len as usize).map_err(|_| "There is not enough memory to preview this file.")?;
        let mut reader = (&file).take(len + 1);
        let mut chunk = [0; 65536];
        loop {
            budget.check()?;
            let n = reader
                .read(&mut chunk)
                .map_err(|_| "The selected document could not be read.")?;
            if n == 0 {
                break;
            }
            if bytes.len() + n > len as usize {
                return Err("The selected document changed during the read.");
            }
            bytes.extend_from_slice(&chunk[..n]);
        }
        if bytes.len() != len as usize {
            return Err("The selected document changed during the read.");
        }
        if (text || kind == DocumentPreviewKind::Html)
            && bytes[..bytes.len().min(DOCUMENT_SOURCE_EXCERPT)].contains(&0) {
            return Err("This file contains binary data and cannot be shown as text.");
        }
        let bytes:Arc<[u8]>=bytes.into();
        let sha = format!("{:x}", Sha256::digest(&bytes));
        let comment_source=musebench_platform::ordinary_profile::DocumentCommentSource::capture(&file).ok().map(Arc::new);
        let content = match ext.as_str() {
            _ if kind == DocumentPreviewKind::Image => Content::Picture(Arc::new(pictures::Picture::open(&bytes,&ext,budget)?)),
            "html"|"htm"=>{
                Content::Html(html_view::Page::new(name.clone(), file, bytes.clone()))
            },
            _ if text => Content::Text(text_view::Document::new(&bytes, (kind == DocumentPreviewKind::Markdown).then_some(file))),
            "pdf" => Content::Pdf(pdf::Pdf::open(bytes.clone(), budget)?),
            "docx" => Content::Office(office::Office::open(&bytes, false, budget)?),
            "pptx" => Content::Office(office::Office::open(&bytes, true, budget)?),
            _ => return Err("Choose a supported document or text file."),
        };
        Ok(Self {
            stamp: NEXT_DOCUMENT_VIEW.fetch_add(1, Ordering::Relaxed),
            comment_source,
            name,
            sha,
            bytes: len as usize,
            original:bytes,
            content,
        })
    }
    fn count(&self) -> usize {
        match &self.content {
            Content::Pdf(p) => p.count,
            Content::Office(o) => o.pages.len(),
            Content::Picture(_) | Content::Text(_) | Content::Html(_) => 1,
        }
    }
    fn unit(&self) -> &'static str {
        match &self.content {
            Content::Pdf(_) | Content::Picture(_) | Content::Text(_) | Content::Html(_) => "Page",
            Content::Office(o) if o.slides => "Slide",
            Content::Office(_) => "Reading section",
        }
    }
}

pub(super) struct Viewer {
    selection: text_view::Selection,
    reading: reading::Reader,
    comments:comments::Comments,
    pdf_text: pdf_tools::Tools,
    html: Option<crate::ordinary_code_view::sites_preview::SitesPreviewUi>,
    html_cleanup: bool,
    project: Option<project::Browser>,
    text_target: Option<(u64, usize)>,
    text_edit: Option<project_edit::Editor>,
    slide_text: bool,
    show_source: bool,
    picture: Option<Entity<pictures::Player>>,
    live: Arc<AtomicBool>,
    serial: u64,
    focus: FocusHandle,
    snapshot: Option<Arc<Snapshot>>,
    page: usize,
    zoom: usize,
    raster: Option<(Arc<RenderImage>, f32, f32)>,
    pending: bool,
    refreshing: bool,
    saving: bool,
    notice: String,
}
impl Drop for Viewer {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}
impl OrdinaryStartupView {
    pub(super) fn document_viewer_button(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        Button::new("ordinary.document.open")
            .track_focus(&self.document_opener)
            .label("Open document preview")
            .on_activate(
                busy,
                cx.listener(|this, _, w, cx| this.pick_document(w, cx)),
            )
    }
    pub(super) fn stop_document_dictation(&self)->bool{self.document_viewer.as_ref().is_some_and(|v|v.comments.stop_speech() || v.comments.has_unsaved_voice())}
    pub(super) fn close_document(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.project_text_edit_blocks_close(cx) {return;}
        if self.document_viewer.as_ref().is_some_and(|v|v.comments.writing||v.comments.stop_speech()){return;}
        if let Some(view) = self.document_viewer.as_mut() {
            if view.comments.has_unsaved_voice() {
                view.notice = "Copy or discard the unsaved dictated words before closing this document.".into();
                cx.notify();
                return;
            }
        }
        if let Some(view)=self.document_viewer.as_mut() {
            if !html_view::retire(view,cx) {cx.notify();return;}
        }
        let Some(view) = self.document_viewer.take() else {
            return;
        };
        let focus = if view.project.as_ref().is_some_and(|b|b.from_message) {
            &self.keyboard.history
        } else if view.project.is_some() {
            &self.project_documents_opener
        } else {
            &self.document_opener
        };
        drop(view);
        focus.focus(w, cx);
        cx.notify();
    }
    pub(super) fn pick_document(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.document_viewer.is_some() || self.section != Section::Code {
            return;
        }
        let serial = NEXT_DOCUMENT_VIEW.fetch_add(1, Ordering::Relaxed);
        let live = Arc::new(AtomicBool::new(true));
        self.app_control.suspend_document_frame();
        self.document_viewer = Some(Viewer {
            selection: Default::default(),
            reading: Default::default(),
            comments:comments::Comments::new(w,cx),
            pdf_text: pdf_tools::Tools::new(w,cx),
            html: None,
            html_cleanup: false,
            project: None,
            text_target: None,
            text_edit: None,
            slide_text: false,
            show_source: false,
            picture: None,
            live: live.clone(),
            serial,
            focus: cx.focus_handle(),
            snapshot: None,
            raster: None,
            page: 0,
            zoom: 2,
            pending: true,
            refreshing:false,
            saving:false,
            notice: "Choose a document to preview.".into(),
        });
        self.choose_preview_file(w, cx);
    }

    fn show_document_page(&mut self, page: usize, zoom: usize, cx: &mut Context<Self>) {
        let Some(view) = self.document_viewer.as_mut() else {
            return;
        };
        if view.comments.writing||view.comments.capturing||view.comments.speech_busy(){return;}
        let Some(doc) = view.snapshot.clone() else {
            return;
        };
        if view.text_edit.is_some() || view.saving || view.pending || page >= doc.count() || zoom >= ZOOM.len() {
            return;
        }
        view.pdf_text.moving(&doc.sha,page);
        view.reading.moving(&doc, page, view.show_source);
        if let Content::Picture(picture) = &doc.content {
            if view.picture.as_ref().is_none_or(|p|!Arc::ptr_eq(&p.read(cx).picture,picture)) {
                view.picture=Some(cx.new(|_| pictures::Player::new(picture.clone())));
            }
        } else {
            view.picture=None;
        }
        view.page = page;
        view.zoom = zoom;
        view.raster = None;
        view.notice.clear();
        let owner = view.project.as_ref().and_then(|p| p.owner.clone());
        if let Content::Html(html)=&doc.content {
            if !view.show_source {
                html_view::show(self,html.file.clone(),owner,cx);
                return;
            }
        }
        let prepare_markdown=matches!(&doc.content,Content::Text(text) if text.markdown && !text.too_large
            && !view.show_source && !view.reading.reading_text() && text.images.get().is_none());
        let profile=self.saved.profile.clone();
        let selection=self.selected.as_ref().filter(|s|Some(*s)==self.saved.sidebar.active.as_ref())
            .and_then(|s|s.task_id.as_ref().map(|t|(s.project_id.clone(),t.clone())));
        if !prepare_markdown && owner.is_none() && !matches!(doc.content, Content::Pdf(_)) {
            cx.notify();
            return;
        }
        let serial = view.serial;
        let budget = Deadline::new(view.live.clone()).with_profile(profile.clone());
        view.pending = true;
        view.notice = "Loading page…".into();
        let job = cx.background_executor().spawn(async move {
            if let Some(owner) = &owner {
                project::verify(owner, &budget)?;
            }
            if prepare_markdown {
                markdown_assets::prepare(&doc,profile,selection,owner.clone(),&budget)?;
                if let Some(owner) = &owner { project::verify(owner, &budget)?; }
            }
            let Content::Pdf(pdf) = &doc.content else {
                return Ok::<_, &'static str>(None);
            };
            let (mut pixels, width, height) = pdf.render(page, ZOOM[zoom], &budget)?;
            for p in pixels.pixels_mut() {
                p.0.swap(0, 2);
            }
            if let Some(owner) = &owner {
                project::verify(owner, &budget)?;
            }
            Ok(Some((
                Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])),
                width,
                height,
            )))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(v) = this.document_viewer.as_mut().filter(|v| v.serial == serial) else {
                    return;
                };
                v.pending = false;
                match result {
                    Ok(frame) => {
                        v.raster = frame;
                        v.notice.clear();
                        if let Some((_,w,h))=&v.raster {
                            if v.pdf_text.page.as_ref().is_some_and(|p|!p.matches_raster(*w,*h)){
                                v.pdf_text.page=None;v.pdf_text.selection=None;v.pdf_text.status="The PDF text geometry does not match the displayed page.".into();
                            } else if v.pdf_text.reload(){this.request_pdf_text(false,cx);return} else if v.pdf_text.selection.is_some(){v.pdf_text.reveal(*w,*h)}
                        }
                    }
                    Err(reason) => {
                        if reason == project::STALE {
                            v.snapshot = None;
                            v.picture = None;
                            v.html = None;
                            v.reading = Default::default();
                            if let Some(p) = &mut v.project {
                                p.invalidate();
                            }
                        }
                        v.notice = reason.into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn render_document_preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let v = self.document_viewer.as_ref().expect("active viewer");
        if let Some(edit) = &v.text_edit { return self.render_project_text_editor(v, edit, cx); }
        let mut panel = div()
            .id("ordinary.document.viewer")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .track_focus(&v.focus)
            .role(Role::Group)
            .aria_label("Document preview")
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                let Some(viewer) = this.document_viewer.as_ref() else { return };
                if !w.is_visible() || !w.is_window_active() || !viewer.focus.contains_focused(w,cx)
                    || e.prefer_character_input || super::shortcuts::native_composition() || viewer.reading.composing(w,cx)
                    || viewer.comments.focused_composing(w,cx)
                    || viewer.pdf_text.field.update(cx, |field,cx| field.marked_text_range(w,cx).is_some()) { return; }
                if this.source_search_key(&e.keystroke, w, cx) {
                    w.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                let Some(v) = this.document_viewer.as_ref() else {
                    return;
                };
                let page = v.page;
                let zoom = v.zoom;
                if v.comments.input_focused(w,cx){
                    if e.keystroke.key=="escape"{let v=this.document_viewer.as_mut().unwrap();v.comments.cancel_point();v.focus.focus(w,cx);cx.stop_propagation();cx.notify();}return;
                }
                if reading::handles(v) {
                    let reader_focus = v.focus.is_focused(w) || v.reading.input_focused(w,cx)
                        || v.reading.text_focused(v,w,cx);
                    if let Some(action) = v.reading.key(e, reader_focus, w, cx) {
                        this.reading_action(action, w, cx);
                        cx.stop_propagation();
                        return;
                    }
                    if v.reading.input_focused(w, cx)
                        || e.keystroke.key != "escape" && v.reading.text_focused(v, w, cx)
                    {
                        return;
                    }
                }
                let in_query=v.pdf_text.field.read(cx).focus_handle(cx).is_focused(w);
                if e.keystroke.key=="enter" && in_query{this.request_pdf_text(true,cx);cx.stop_propagation();return}
                if e.keystroke.key!="escape" && in_query{return}
                if e.keystroke.modifiers.control && !e.keystroke.modifiers.alt && !e.keystroke.modifiers.shift && matches!(v.snapshot.as_ref().map(|s|&s.content),Some(Content::Pdf(_))){
                    if e.keystroke.key=="c" && !v.pending {if let Some(value)=v.pdf_text.selected(){cx.write_to_clipboard(ClipboardItem::new_string(value));cx.stop_propagation();return}}
                    if e.keystroke.key=="f" {let field=v.pdf_text.field.clone();if !v.pdf_text.enabled{this.request_pdf_text(false,cx);}field.read(cx).focus_handle(cx).focus(w,cx);cx.stop_propagation();return}
                }
                match e.keystroke.key.as_str() {
                    "escape" => this.close_document(w, cx),
                    "pageup" | "left" if page>0 => this.show_document_page(page.saturating_sub(1), zoom, cx),
                    "pagedown" | "right" if v.snapshot.as_ref().is_some_and(|doc|page+1<doc.count()) => this.show_document_page(page + 1, zoom, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }));
        let close = Button::new("ordinary.document.close")
            .label(if v.html_cleanup { "Retry cleanup and close" } else { "Close document preview" })
            .on_activate(
                v.comments.writing,
                cx.listener(|this, _, w, cx| this.close_document(w, cx)),
            );
        let Some(doc) = &v.snapshot else {
            if let Some(browser) = &v.project {
                return self.render_project_document_list(panel.child(close), browser, cx);
            }
            return panel
                .child(close)
                .child(
                    div()
                        .id("ordinary.document.wait")
                        .role(Role::Status)
                        .child(v.notice.clone()),
                )
                .into_any_element();
        };
        let can_refresh = v.project.is_none() || v.project.as_ref().is_some_and(|p| p.owner.is_some()) && doc.comment_source.is_some();
        let refresh=Button::new("ordinary.document.refresh")
            .label(if v.project.is_some() {"Refresh preview"} else {"Choose document again…"})
            .on_activate(!can_refresh || v.pending || v.saving || v.comments.writing || v.comments.capturing || v.comments.speech_busy() || v.comments.has_unsaved_voice(),
                cx.listener(|this,_,w,cx|this.refresh_preview(w,cx)));
        let save_original=Button::new("ordinary.document.save-original").label("Save original file as…")
            .on_activate(v.pending||v.saving,cx.listener(|this,_,w,cx|this.save_document_copy(false,w,cx)));
        let replace_original = Button::new("ordinary.document.replace-original")
            .label("Replace file with profile recovery backup…")
            .on_activate(v.pending || v.saving || doc.bytes == 0 || doc.bytes > MAX_FILE,
                cx.listener(|this,_,w,cx|this.save_document_copy(true,w,cx)));
        if let Content::Html(file)=&doc.content {
            return html_view::render(self,panel.child(div().flex().flex_wrap().gap_2().child(close).child(refresh).child(save_original).child(replace_original)),file,cx);
        }
        let page = v.page;
        let zoom = v.zoom;
        let disabled = v.pending || v.saving || v.comments.writing || v.comments.speech_busy();
        let position = format!("{} {} of {}", doc.unit(), page + 1, doc.count());
        let mut controls = div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(close)
            .child(
                Button::new("ordinary.document.previous")
                    .label("Previous")
                    .on_activate(
                        disabled || page == 0,
                        cx.listener(move |this, _, _, cx| {
                            this.show_document_page(page.saturating_sub(1), zoom, cx)
                        }),
                    ),
            )
            .child(
                div()
                    .id("ordinary.document.position")
                    .role(Role::Status)
                    .aria_label(position.clone())
                    .child(position),
            )
            .child(
                Button::new("ordinary.document.next")
                    .label("Next")
                    .on_activate(
                        disabled || page + 1 >= doc.count(),
                        cx.listener(move |this, _, _, cx| {
                            this.show_document_page(page + 1, zoom, cx)
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.document.smaller")
                    .label("Zoom out")
                    .on_activate(
                        disabled || zoom == 0,
                        cx.listener(move |this, _, _, cx| {
                            this.show_document_page(page, zoom.saturating_sub(1), cx)
                        }),
                    ),
            )
            .child(
                div()
                    .id("ordinary.document.zoom")
                    .role(Role::Status)
                    .aria_label(format!("Zoom {}%", ZOOM[zoom]))
                    .child(format!("{}%", ZOOM[zoom])),
            )
            .child(
                Button::new("ordinary.document.larger")
                    .label("Zoom in")
                    .on_activate(
                        disabled || zoom + 1 >= ZOOM.len(),
                        cx.listener(move |this, _, _, cx| {
                            this.show_document_page(page, zoom + 1, cx)
                        }),
                    ),
            );
        controls=controls.child(refresh).child(save_original).child(replace_original);
        if v.text_target.is_some() { controls=controls.child(self.project_text_edit_button(v,doc,cx)); }
        if matches!(&doc.content,Content::Pdf(_)){controls=self.pdf_controls(controls,v,cx);}
        if reading::handles(v) {
            controls = self.reading_controls(controls, v, doc, disabled, cx);
        }
        if matches!(&doc.content,Content::Office(o) if o.layouts.get(page).and_then(Option::as_ref).is_some())
        {
            controls = controls.child(
                Button::new("ordinary.document.slide-text")
                    .label(if v.slide_text {
                        "Show slide layout"
                    } else {
                        "Read slide text"
                    })
                    .on_activate(
                        v.pending,
                        cx.listener(|this, _, _, cx| {
                            if let Some(v) = &mut this.document_viewer {
                                v.slide_text = !v.slide_text;
                                v.reading.clear_selection();
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        if matches!(&doc.content,Content::Office(o) if o.word_layout.is_some()){
            controls=controls.child(Button::new("ordinary.document.word-text")
                .label(if v.slide_text {"Show Word layout"}else{"Read document text"})
                .on_activate(v.pending,cx.listener(|this,_,_,cx| {
                    if let Some(view)=&mut this.document_viewer{
                        view.slide_text=!view.slide_text;
                        view.reading.clear_selection();
                        cx.notify();
                    }
                })));
        }
        if let Content::Text(document) = &doc.content {
            {
                let toggle = match (document.markdown, v.show_source) {
                    (true, true) => "Show formatted Markdown",
                    (true, false) => "Show Markdown source",
                    (false, true) => "Show text preview",
                    (false, false) => "Show text source",
                };
                controls = controls.child(Button::new("ordinary.document.markdown-source")
                    .label(toggle)
                    .on_activate(disabled, cx.listener(|this, _, _, cx| {
                        if let Some(view) = &mut this.document_viewer {
                            view.show_source = !view.show_source;
                            view.reading = Default::default();
                            let (page, zoom) = (view.page, view.zoom);
                            this.show_document_page(page, zoom, cx);
                        }
                    })));
            }
            let value = document.displayed_text(v.show_source);
            controls = controls.child(Button::new("ordinary.document.copy-source").label("Copy document text")
                .on_activate(disabled || document.too_large && !v.show_source, cx.listener(move |_, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(value.to_string()));
                })));
        }
        if v.project.is_some() {
            controls = controls.child(
                Button::new("ordinary.document.browse-again")
                    .label(if v.project.as_ref().is_some_and(|p| p.returning_to_results()) {
                        "Back to search results"
                    } else { "Back to project documents" })
                    .on_activate(
                        disabled || v.comments.capturing,
                        cx.listener(|this, _, w, cx| this.return_to_project_documents(w, cx)),
                    ),
            );
        }
        controls=self.comment_controls(controls,cx);
        panel = panel
            .child(
                div()
                    .id("ordinary.document.name")
                    .role(Role::Heading)
                    .aria_label(doc.name.clone())
                    .child(doc.name.clone()),
            )
            .child(controls);
        if let Some(bar) = self.source_preview_bar(v, doc, disabled, cx) {
            panel = panel.child(bar);
        }
        if let Some(bar) = self.reading_bar(v, doc, disabled, cx) {
            panel = panel.child(bar);
        }
        if let Some(outline) = self.markdown_outline(v, doc, disabled, cx) {
            panel = panel.child(outline);
        }
        // Each project hit opens a fresh text fragment on nominal page zero.
        // Its initial selection must not inherit the previous hit's scroll offset.
        let scroll_key = if v.reading.visible(v, doc) {
            v.reading.fragment_id()
        } else if v.project.as_ref().is_some_and(|p| p.returning_to_results()) {
            doc.stamp as usize
        } else { page };
        let mut scroll=div().id(("ordinary.document.content",scroll_key)).flex_1().min_h_0().min_w_0().overflow_scroll();
        if matches!(&doc.content,Content::Pdf(_)){scroll=scroll.track_scroll(&v.pdf_text.scroll);}
        let mut body=div().id(("ordinary.document.rendered-page",page)).relative();
        let scale=ZOOM[zoom] as f32/100.;
        body=match &doc.content {
            Content::Pdf(_) if v.raster.is_some()=> {let (_,w,h)=v.raster.as_ref().unwrap();body.w(px(*w)).h(px(*h))},
            Content::Picture(p)=>body.w(px(p.width as f32*scale)).h(px(p.height as f32*scale)),
            Content::Office(o) if !v.slide_text && o.layouts.get(page).and_then(Option::as_ref).is_some()=>{let layout=o.layouts[page].as_ref().unwrap();body.w(px(layout.width*scale)).h(px(layout.height*scale))},
            _=>body.w_full(),
        };
        match &doc.content {
            Content::Pdf(_) => {
                if let Some((frame, w, h)) = &v.raster {
                    body = body
                        .role(Role::Group)
                        .aria_label(format!(
                            "Rendered PDF page {} at {} by {} pixels",
                            page + 1,
                            *w as u32,
                            *h as u32
                        ))
                        .child(self.pdf_raster(frame.clone(),*w,*h,v,cx));
                }
            }
            Content::Office(office) if !(v.pending && v.project.is_some()) => {
                if let Some(layout) = office
                    .layouts
                    .get(page)
                    .and_then(Option::as_ref)
                    .filter(|_| !v.slide_text)
                {
                    let label = format!(
                        "Slide {} layout, {} by {} pixels at {}%",
                        page + 1,
                        (layout.width * ZOOM[zoom] as f32 / 100.).round() as u32,
                        (layout.height * ZOOM[zoom] as f32 / 100.).round() as u32,
                        ZOOM[zoom]
                    );
                    body = body
                        .role(Role::Group)
                        .aria_label(label)
                        .child(layout.view(ZOOM[zoom]));
                    if !layout.omissions.is_empty() {
                        panel = panel.child(format!(
                            "Some slide features are omitted: {}.",
                            layout
                                .omissions
                                .iter()
                                .copied()
                                .collect::<Vec<_>>()
                                .join(", ")
                        ));
                    }
                } else if let Some(layout)=office.word_layout.as_ref().filter(|_|!v.slide_text){
                    body=body.child(layout.view(page,ZOOM[zoom]));
                    let omissions=layout.omissions();
                    if !omissions.is_empty(){panel=panel.child(format!("Some Word features are omitted: {omissions}."));}
                } else {
                    panel=panel.child(if office.slides{"Slide text in authored order."}else{"Document text · Reading sections follow explicit page breaks and long passages. Images and print layout are omitted."});
                    body = body.child(v.reading.field(v, doc, ZOOM[zoom]));
                    for (kind, text) in &office.header_footer {
                        body =
                            body.child(div().mt_2().child(format!("Referenced {kind} · {text}")));
                    }
                }
            }
            Content::Picture(picture) if !(v.pending && v.project.is_some()) => {
                if let Some(player)=&v.picture {
                    let scale=ZOOM[zoom] as f32/100.;
                    let label=format!("Image {} by {} pixels, {} frames",picture.width,picture.height,picture.frame_count());
                    body=body.child(div().id("ordinary.document.picture").role(Role::Group).aria_label(label)
                        .w(px(picture.width as f32*scale)).h(px(picture.height as f32*scale)).child(player.clone()));
                }
            }
            Content::Picture(_) => {}
            Content::Text(document) if !(v.pending && v.project.is_some()) => {
                if v.reading.reading_text() {
                    body = body.child(v.reading.field(v, doc, ZOOM[zoom]));
                } else {
                    body = body.child(document.render(doc.stamp, v.show_source, ZOOM[zoom], &v.selection));
                }
            }
            Content::Office(_) | Content::Text(_) | Content::Html(_) => {}
        }
        if !v.notice.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.document.notice")
                    .role(Role::Status).aria_label(v.notice.clone())
                    .child(v.notice.clone()),
            );
        }
        panel
            .child(scroll.child(self.comment_layer(body,cx)))
            .child(self.comment_panel(cx))
            .child(
                div()
                    .text_xs()
                    .child(format!("{} bytes · SHA-256 {}", doc.bytes, doc.sha)),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    #[::core::prelude::v1::test]
    #[ignore = "requires original generated desktop renderer fixtures; run scripts/rust-migration/test-native-document-viewer.mjs"]
    fn original_document_viewer_files_and_windows_pdf() {
        let root = std::env::var_os("MUSEBENCH_DOCUMENT_VIEWER_FIXTURES")
            .expect("run the original fixture driver");
        let root = Path::new(&root);
        let budget = Deadline::new(Arc::new(AtomicBool::new(true)));
        let open = |name: &str| Snapshot::from_held(File::open(root.join(name)).unwrap(), &budget);
        save::check_fixture_copy(root,&budget);
        assert!(open("corrupt.pdf").is_err());
        assert!(open("corrupt.docx").is_err());
        assert!(open("inflated.docx").is_err());
        assert!(open("binary-control.txt").is_err());
        for name in ["large.txt", "boundary.md", "component.tsx"] {
            let document = open(name).unwrap();
            let Content::Text(text) = document.content else { panic!("text or source-only document") };
            let expected = std::fs::read(root.join(format!("{name}.original-excerpt"))).unwrap();
            assert_eq!(text.excerpt.as_str().as_bytes(), expected, "{name}");
            assert_eq!(text.too_large, name == "large.txt");
            if name == "boundary.md" {
                assert!(text.excerpt.starts_with('\u{feff}') && text.excerpt.ends_with('\u{fffd}'));
                assert!(text.source.starts_with('A') && text.source.ends_with("End of source"));
            }
        }
        for file in ["chart.png","chart.webp","chart.jpeg"] {
            let Content::Picture(picture) = open(file).unwrap().content else { panic!("expected a raster"); };
            pictures::assert_chart(&picture);
        }
        let svg = open("fixture.svg").unwrap();
        assert!(matches!(&svg.content, Content::Picture(p) if p.width==64 && p.height==48 && p.frame_count()==1));
        let svg_pixels = vector::decode(&std::fs::read(root.join("fixture.svg")).unwrap(),&budget).unwrap();
        assert_eq!(svg_pixels.get_pixel(20,20).0,[0x12,0x64,0xad,255]);
        for (name, markdown) in [("fixture.md",true),("fixture.txt",false),("component.tsx",false)] {
            let document = open(name).unwrap();
            assert_eq!(document.count(),1);
            let Content::Text(text) = document.content else {panic!("expected original text document");};
            assert_eq!(text.markdown,markdown);
            assert_eq!(text.source.as_str().as_bytes(),std::fs::read(root.join(name)).unwrap());
        }
        let Content::Office(notes)=open("notes-and-styles.docx").unwrap().content else{panic!("expected Word notes");};
        office::word_layout::assert_original_notes(notes.word_layout.as_ref().unwrap());
        let word = open("fixture.docx").unwrap();
        let Content::Office(word) = word.content else {
            panic!("expected Word")
        };
        assert_eq!(word.pages.len(), 2);
        office::word_layout::assert_original_page(word.word_layout.as_ref().expect("authored Word page"));
        assert!(
            word.pages[0].contains("Word fixture first page")
                && word.pages[0].contains("Authored table cell")
        );
        assert!(word.pages[1].contains("Word fixture second page"));
        assert!(
            word.header_footer
                .iter()
                .any(|v| v.0 == "Header" && v.1 == "Fixture header")
        );
        assert!(
            word.header_footer
                .iter()
                .any(|v| v.0 == "Footer" && v.1 == "Fixture footer")
        );
        for (file, order) in [("fixture.pptx", [1, 2]), ("reordered.pptx", [2, 1])] {
            let Content::Office(deck) = open(file).unwrap().content else {
                panic!("expected slides")
            };
            assert_eq!(deck.pages.len(), order.len());
            for (page, n) in deck.pages.iter().zip(order) {
                assert!(page.contains(&format!("Slide fixture {n}")));
            }
        }
        assert!(open("external-slide.pptx").is_err());
        let Content::Office(illustrated) = open("illustrated.pptx").unwrap().content else {
            panic!("expected slide layout")
        };
        let layout = illustrated.layouts[0]
            .as_ref()
            .expect("positioned original slide");
        assert_eq!(
            (layout.width, layout.height, layout.background),
            (960., 540., 0xe8f1fc)
        );
        assert_eq!(layout.objects.len(), 2);
        let office::slide_layout::Object::Shape {
            rect, paragraphs, ..
        } = &layout.objects[0]
        else {
            panic!("first object is text")
        };
        assert_eq!((rect.x, rect.y, rect.w, rect.h), (96., 96., 768., 192.));
        let run = &paragraphs[0].runs[0];
        assert_eq!(run.text, "Slide fixture 1");
        assert!(run.style.bold && (run.style.size - 42.6667).abs() < 0.001);
        assert_eq!(run.style.color, 0x183a68);
        let office::slide_layout::Object::Picture {
            rect,
            crop,
            description,
            ..
        } = &layout.objects[1]
        else {
            panic!("embedded image expected")
        };
        assert_eq!((rect.x, rect.y, rect.w, rect.h), (96., 192., 192., 96.));
        assert_eq!(*crop, [0.25, 0., 0., 0.]);
        assert_eq!(description, "Picture image99");
        assert!(layout.omissions.contains("unavailable images"));
        let Content::Office(inherited) = open("inherited.pptx").unwrap().content else {
            panic!("expected inherited design")
        };
        let design = inherited.layouts[0].as_ref().unwrap();
        assert_eq!(design.background, 0xf1e2d3);
        let office::slide_layout::Object::Shape {
            rect, paragraphs, ..
        } = &design.objects[0]
        else {
            panic!("expected inherited placeholder")
        };
        assert_eq!((rect.x, rect.y, rect.w, rect.h), (144., 96., 672., 96.));
        let heading = &paragraphs[0].runs[0];
        assert_eq!(heading.text, "Actual inherited heading");
        assert_eq!(
            (heading.style.size, heading.style.color, heading.style.bold),
            (40., 0x2266aa, true)
        );
        let doc = open("fixture.pdf").unwrap();
        let Content::Pdf(pdf) = doc.content else {
            panic!("expected PDF")
        };
        assert_eq!(pdf.count, 2);
        crate::native_pdf_glyphs::compare_pdfjs_fixtures(root);
        let (first, width, height) = pdf.render(0, 100, &budget).unwrap();
        let (second, _, _) = pdf.render(1, 100, &budget).unwrap();
        assert!((width - 816.).abs() < 2. && (height - 1056.).abs() < 2.);
        for page in [&first, &second] {
            let dark = page
                .pixels()
                .filter(|p| p.0[0] < 128 && p.0[1] < 128 && p.0[2] < 128)
                .count();
            assert!(
                dark > 150,
                "the original PDF glyphs should render on each page"
            );
        }
        assert!(
            first
                .pixels()
                .zip(second.pixels())
                .filter(|(a, b)| a != b)
                .count()
                > 15
        );
        let (_, zoomed_width, zoomed_height) = pdf.render(1, 150, &budget).unwrap();
        assert_eq!((zoomed_width, zoomed_height), (width * 1.5, height * 1.5));
        assert!(pdf.render(2, 100, &budget).is_err());
        budget.live.store(false, Ordering::Release);
        assert!(pdf.render(0, 100, &budget).is_err());
    }
}
