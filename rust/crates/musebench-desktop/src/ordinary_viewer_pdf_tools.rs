//! Optional native PDF text controls and a selection overlay anchored to the actual raster.
use super::*;
use crate::native_pdf_glyphs::Page;
use gpui_kit::component::input::{Input, InputState};
use std::{cell::RefCell, rc::Rc};

#[path="ordinary_pdf_text_accessibility.rs"]
mod accessibility;

pub(super) struct Tools {
    focus: FocusHandle,
    access: accessibility::AccessiblePage,
    pub field: Entity<InputState>,
    pub scroll: ScrollHandle,
    key: Option<(String, usize)>,
    pub page: Option<Arc<Page>>,
    pub selection: Option<(usize, usize)>,
    dragging: bool,
    query: String,
    pub enabled: bool,
    pub status: String,
}
impl Tools {
    pub fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        Self {
            focus:cx.focus_handle(),
            access:Default::default(),
            scroll: ScrollHandle::new(),
            field: cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("Find in this PDF")
                    .validate(|s, _| s.len() <= 1024)
            }),
            key: None,
            page: None,
            selection: None,
            dragging: false,
            query: String::new(),
            enabled: false,
            status: String::new(),
        }
    }
    pub fn moving(&mut self, sha: &str, index: usize) {
        if self
            .key
            .as_ref()
            .is_some_and(|(s, p)| s == sha && *p == index)
        {
            return;
        }
        if self.key.as_ref().is_none_or(|(s, _)| s != sha) {
            self.enabled = false;
            self.query.clear();
        }
        self.key = Some((sha.to_owned(), index));
        self.page = None;
        self.access.clear_selection();
        self.selection = None;
        self.dragging = false;
        self.status.clear();
    }
    pub fn reload(&self) -> bool {
        self.enabled && self.page.is_none() && self.status.is_empty()
    }
    pub(super) fn reveal(&self, w: f32, h: f32) {
        let Some((i, _)) = self.selection else { return };
        let Some(g) = self.page.as_ref().and_then(|p| p.glyphs.get(i)) else {
            return;
        };
        let viewport = self.scroll.bounds().size;
        let x = (g.bounds[0] * w - f32::from(viewport.width) * 0.2).max(0.);
        let y = (g.bounds[1] * h - f32::from(viewport.height) * 0.25).max(0.);
        self.scroll.set_offset(point(px(-x), px(-y)));
    }
    pub(super) fn selected(&self) -> Option<String> {
        let page=self.page.as_ref()?;
        if let Some(text)=self.access.selected(page){return (!text.is_empty()).then_some(text);}
        let (a,b)=self.selection?;
        Some(page.text(a.min(b)..=a.max(b)))
    }
}
impl OrdinaryStartupView {
    pub(super) fn request_pdf_text(&mut self, find: bool, cx: &mut Context<Self>) {
        let Some(v) = self.document_viewer.as_mut() else {
            return;
        };
        if v.pending || v.raster.is_none() {
            return;
        }
        let Some(doc) = v.snapshot.clone() else {
            return;
        };
        let Content::Pdf(pdf) = &doc.content else {
            return;
        };
        let query = if find {
            v.pdf_text.field.read(cx).value().to_string()
        } else {
            String::new()
        };
        if find && query.trim().is_empty() {
            v.pdf_text.status = "Enter text to find in this PDF.".into();
            cx.notify();
            return;
        }
        let after = if !query.is_empty() && v.pdf_text.query == query {
            v.pdf_text.selection.map(|(a, b)| a.max(b))
        } else {
            None
        };
        v.pdf_text.enabled = true;
        let page = v.page;
        let count = pdf.count;
        let input = pdf.source.clone();
        let serial = v.serial;
        let project = v.project.as_ref().and_then(|p| p.owner.clone());
        let package = self.saved.inputs.clone();
        let budget = Deadline::new(v.live.clone());
        v.pending = true;
        v.pdf_text.status = "Reading PDF text…".into();
        let task = cx.background_executor().spawn(async move {
            if let Some(owner) = &project {
                project::verify(owner, &budget)?;
            }
            let result = crate::native_pdf_text::request(
                &package,
                input,
                page,
                count,
                &query,
                after,
                || budget.check().is_ok(),
            )?;
            if let Some(owner) = &project {
                project::verify(owner, &budget)?;
            }
            Ok::<_, &'static str>((query, result))
        });
        cx.spawn(async move |this, cx| {
            let answer = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(v) = this.document_viewer.as_mut().filter(|v| {
                    v.serial == serial
                        && v.page == page
                        && v.snapshot.as_ref().is_some_and(|s| Arc::ptr_eq(s, &doc))
                }) else {
                    return;
                };
                v.pending = false;
                match answer {
                    Ok((query, Some(found)))
                        if found.index < count
                            && (found.index != page
                                || v.raster.as_ref().is_some_and(|(_, w, h)| {
                                    found.page.matches_raster(*w, *h)
                                }))
                            && found
                                .selection
                                .is_none_or(|(a, b)| a <= b && b < found.page.glyphs.len()) =>
                    {
                        let next = found.index;
                        v.pdf_text.moving(&doc.sha, next);
                        v.pdf_text.query = query;
                        v.pdf_text.access.clear_selection();
                        v.pdf_text.selection = found.selection;
                        v.pdf_text.status = if found.page.glyphs.is_empty() {
                            "This page has no selectable text.".into()
                        } else if found.selection.is_some() {
                            format!("Match on page {}.", next + 1)
                        } else {
                            String::new()
                        };
                        v.pdf_text.page = Some(Arc::new(found.page));
                        if next == page && v.pdf_text.selection.is_some() {
                            if let Some((_, w, h)) = v.raster.as_ref() {
                                v.pdf_text.reveal(*w, *h);
                            }
                        }
                        if page != next {
                            let zoom = v.zoom;
                            this.show_document_page(next, zoom, cx);
                            return;
                        }
                    }
                    Ok((_, None)) => {
                        v.pdf_text.status = "No matching text in this PDF.".into();
                    }
                    Err(reason) if reason == project::STALE => {
                        v.snapshot = None;
                        v.raster = None;
                        v.pdf_text.page = None;
                        if let Some(p) = &mut v.project {
                            p.invalidate();
                        }
                        v.notice = reason.into();
                    }
                    _ => {
                        v.pdf_text.status =
                            "PDF text could not be read within the preview limits.".into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn pdf_controls(&self, mut bar: Div, v: &Viewer, cx: &mut Context<Self>) -> Div {
        if !v.pdf_text.enabled {
            return bar.child(
                Button::new("ordinary.pdf.text.enable")
                    .label("Select or find PDF text")
                    .on_activate(
                        v.pending || v.raster.is_none(),
                        cx.listener(|s, _, _, cx| s.request_pdf_text(false, cx)),
                    ),
            );
        }
        let selected=v.pdf_text.selected();
        bar = bar
            .child(Input::new(&v.pdf_text.field).aria_label("Find in this PDF"))
            .child(
                Button::new("ordinary.pdf.find")
                    .label("Find next in PDF")
                    .on_activate(
                        v.pending,
                        cx.listener(|s, _, _, cx| s.request_pdf_text(true, cx)),
                    ),
            )
            .child(
                Button::new("ordinary.pdf.copy")
                    .label("Copy selected PDF text")
                    .on_activate(
                        v.pending || selected.is_none(),
                        cx.listener(|s, _, _, cx| {
                            if let Some(text) = s
                                .document_viewer
                                .as_ref()
                                .filter(|v|!v.pending && v.pdf_text.enabled).and_then(|v| v.pdf_text.selected())
                            {
                                cx.write_to_clipboard(ClipboardItem::new_string(text));
                            }
                        }),
                    ),
            );
        if let Some(text) = selected {
            let snippet: String = text.chars().take(84).collect();
            bar = bar.child(
                div()
                    .id("ordinary.pdf.selected")
                    .role(Role::Status)
                    .aria_label(format!("Selected PDF text: {snippet}"))
                    .child(snippet),
            );
        }
        if !v.pdf_text.status.is_empty() {
            bar = bar.child(
                div()
                    .id("ordinary.pdf.status")
                    .role(Role::Status)
                    .child(v.pdf_text.status.clone()),
            )
        }
        bar
    }
    pub(super) fn pdf_raster(
        &self,
        frame: Arc<RenderImage>,
        width: f32,
        height: f32,
        v: &Viewer,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let raster = div()
            .id("ordinary.pdf.raster")
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(height));
        let Some(page) = v
            .pdf_text
            .page
            .clone()
            .filter(|p| p.matches_raster(width, height))
        else {
            return raster.child(img(frame).size_full()).into_any_element();
        };
        let bounds = Rc::new(RefCell::new(None::<Bounds<Pixels>>));
        let capture = bounds.clone();
        let drag = bounds.clone();
        let selected = v.pdf_text.selection.map(|(a, b)| a.min(b)..=a.max(b));
        let paint_page = page.clone();
        let overlay = canvas(
            move |b, _, _| *capture.borrow_mut() = Some(b),
            move |b, _, w, _| {
                // The image is rendered by the normal image element below.
                // This measured canvas only paints the selection used for hit testing.
                if let Some(glyphs) = selected.clone().and_then(|r| paint_page.glyphs.get(r)) {
                    for g in glyphs {
                        let [l, t, r, bot] = g.bounds;
                        let area = Bounds::new(
                            point(
                                b.origin.x + b.size.width * l,
                                b.origin.y + b.size.height * t,
                            ),
                            size(b.size.width * (r - l), b.size.height * (bot - t)),
                        );
                        w.paint_quad(fill(area, rgba(0x4d96e066)));
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .w(px(width))
        .h(px(height));
        let hit = |b: Bounds<Pixels>, p: gpui_kit::Point<Pixels>, layer: &Page| {
            layer.hit(
                f32::from(p.x - b.origin.x) / f32::from(b.size.width),
                f32::from(p.y - b.origin.y) / f32::from(b.size.height),
            )
        };
        let start = page.clone();
        accessibility::decorate(raster,v,page.clone(),cx)
            .cursor_text()
            .child(img(frame).size_full())
            .child(overlay)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                    let Some(v) = s.document_viewer.as_mut() else {
                        return;
                    };
                    v.pdf_text.access.clear_selection();
                    v.pdf_text.focus.focus(w,cx);
                    let i = (*bounds.borrow()).and_then(|b| hit(b, e.position, &start));
                    v.pdf_text.selection = i.map(|n| (n, n));
                    v.pdf_text.dragging = i.is_some();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |s, e: &MouseMoveEvent, _, cx| {
                let Some(v) = s
                    .document_viewer
                    .as_mut()
                    .filter(|v| v.pdf_text.dragging && e.dragging())
                else {
                    return;
                };
                if let Some(i) = (*drag.borrow()).and_then(|b| hit(b, e.position, &page)) {
                    if let Some((_, end)) = v.pdf_text.selection.as_mut() {
                        *end = i;
                        cx.notify()
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, _| {
                    if let Some(v) = s.document_viewer.as_mut() {
                        v.pdf_text.dragging = false
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, _, _, _| {
                    if let Some(v) = s.document_viewer.as_mut() {
                        v.pdf_text.dragging = false
                    }
                }),
            )
            .into_any_element()
    }
}
