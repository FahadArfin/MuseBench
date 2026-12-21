use super::*;
use crate::ordinary_message_text::SourceReader;
use gpui_kit::base::text::TextViewState;
use gpui_kit::component::input::TextareaState;
use std::{cell::RefCell, rc::Rc};

enum SelectionOwner {
    Plain(WeakEntity<TextareaState>),
    Formatted(WeakEntity<TextViewState>),
}
#[derive(Clone, Default)]
pub(super) struct Selection(Rc<RefCell<Option<(u64, bool, SelectionOwner)>>>);
impl Selection {
    pub(super) fn focused(&self, stamp: u64, w: &Window, cx: &App) -> bool {
        let active = self.0.borrow();
        let Some((id, _, SelectionOwner::Plain(field))) = active.as_ref() else {
            return false;
        };
        *id == stamp && field.upgrade().is_some_and(|e| e.read(cx).focus_handle(cx).is_focused(w))
    }
    pub(super) fn quote(&self, view: u64, source: bool, cx: &App) -> Option<String> {
        let active = self.0.borrow();
        let (id, mode, owner) = active.as_ref()?;
        if view != *id || source != *mode {
            return None;
        }
        let text = match owner {
            SelectionOwner::Plain(field) => field.upgrade()?.read(cx).selected_text().to_string(),
            SelectionOwner::Formatted(field) => field.upgrade()?.read(cx).selected_text(),
        };
        (!text.is_empty()).then_some(text)
    }
}

// Key the text field by document contents so redraw and zoom preserve the native selection.
#[derive(IntoElement)]
struct SourceField {
    selection: Selection,
    stamp: u64,
    raw: bool,
    id: SharedString,
    source: SharedString,
    initial: Option<std::ops::Range<usize>>,
    zoom: u32,
}
pub(super) fn reading_field(
    stamp: u64,
    text: &str,
    selection: &Selection,
    initial: Option<std::ops::Range<usize>>,
    zoom: u32,
) -> AnyElement {
    SourceField {
        selection: selection.clone(),
        stamp,
        raw: false,
        id: SharedString::from(format!("ordinary.document.reading.{stamp}")),
        source: SharedString::from(text.to_owned()),
        initial,
        zoom,
    }.into_any_element()
}
impl RenderOnce for SourceField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let stamp = self.stamp;
        let raw = self.raw;
        let selection = Rc::downgrade(&self.selection.0);
        let reader=window.use_keyed_state(self.id,cx,|w,cx| {
            let state=cx.new(|cx| {
                let mut field=TextareaState::new(w,cx).auto_grow(1,30);
                field.set_value(self.source.clone(),w,cx);
                field.set_readonly(true,cx);
                if let Some(range) = self.initial {
                    field.set_selected_range(range, cx);
                }
                field
            });
            SourceReader::new(state,&self.source,move |id,_| {
                selection.upgrade().is_some_and(|s| {
                    matches!(s.borrow().as_ref(),Some((view,mode,SelectionOwner::Plain(field))) if *view==stamp && *mode==raw && field.entity_id()==id)
                })
            })
        });
        let reader = reader.read(cx);
        *self.selection.0.borrow_mut() = Some((
            stamp,
            raw,
            SelectionOwner::Plain(reader.field().downgrade()),
        ));
        reader.document(self.zoom)
    }
}

use gpui_kit::base::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextView, markdown_ast::Node,
};

pub(super) struct Document {
    pub(super) source: SharedString,
    pub(super) markdown: bool,
    pub(super) too_large: bool,
    pub(super) excerpt: SharedString,
    truncated: bool,
    pub(super) held: Option<File>,
    pub(super) images: std::sync::OnceLock<Arc<markdown_assets::Gallery>>,
    source_lines: Vec<u32>,
    excerpt_lines: Option<Vec<u32>>,
}

// Both decoded strings are bounded. Source may retain a BOM and end inside
// a code point, so its offsets cannot be inferred by slicing the full text.
fn starts(text: &str) -> Vec<u32> {
    let mut starts = vec![0];
    let bytes = text.as_bytes();
    for (i, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' || byte == b'\r' && bytes.get(i + 1) != Some(&b'\n') {
            starts.push((i + 1) as u32);
        }
    }
    starts
}

// Render local images supplied by the retained project owner. Raw HTML and
// navigations remain inert in the native reading surface.
struct PreviewMarkup {
    block: bool,
    assets: Option<Arc<markdown_assets::Gallery>>,
    zoom: u32,
}

impl MarkdownPlugin for PreviewMarkup {
    fn name(&self) -> &str {
        if self.block {
            "file-preview-html"
        } else {
            "file-preview-inline"
        }
    }
    fn is_block(&self) -> bool {
        self.block
    }
    fn parse(&self, node: &Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        if matches!(node, Node::Html(_)) {
            // A nonempty invisible text representation prevents the view's
            // inline fallback from inserting the original raw tag in its place.
            return Some(
                MarkdownNode::new(self.name().to_owned(), ())
                    .text("\u{2060}")
                    .accessibility_label("Omitted markup"),
            );
        }
        let alt = match node {
            Node::Image(image) if !self.block => &image.alt,
            Node::ImageReference(image) if !self.block => &image.alt,
            _ => return None,
        };
        let picture = self.assets.as_ref().and_then(|a| a.picture(node)).cloned();
        let label = if alt.is_empty() {
            if picture.is_some() {
                "Image"
            } else {
                "External image omitted"
            }
        } else {
            alt
        };
        Some(
            MarkdownNode::new(self.name().to_owned(), picture)
                .text(label.to_owned())
                .accessibility_label(label.to_owned()),
        )
    }
    fn render(&self, node: &MarkdownNode, w: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(picture) = node.data::<Option<Arc<pictures::Picture>>>() else {
            return div().into_any_element();
        };
        let Some(picture) = picture else {
            return node.as_text().to_owned().into_any_element();
        };
        let key = SharedString::from(format!(
            "markdown-image-{:p}-{}",
            Arc::as_ptr(picture),
            node.source_range().map_or(0, |range| range.start)
        ));
        let state = w.use_keyed_state(key.clone(), cx, |_, _| {
            pictures::Player::new(picture.clone())
        });
        div()
            .id(key)
            .role(Role::Image)
            .aria_label(node.accessibility_name().to_owned())
            .w(px(picture.width as f32 * self.zoom as f32 / 100.))
            .max_w_full()
            .aspect_ratio(picture.width as f32 / picture.height as f32)
            .child(state)
            .into_any_element()
    }
}

#[derive(IntoElement)]
struct FormattedField {
    stamp: u64,
    selection: Selection,
    text: SharedString,
    assets: Option<Arc<markdown_assets::Gallery>>,
    zoom: u32,
}
impl RenderOnce for FormattedField {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = SharedString::from(format!(
            "ordinary.document.markdown.{}.{}",
            self.stamp,
            self.assets.is_some()
        ));
        let state =
            window.use_keyed_state(key, cx, |_, cx| TextViewState::markdown(&self.text, cx));
        *self.selection.0.borrow_mut() = Some((
            self.stamp,
            false,
            SelectionOwner::Formatted(state.downgrade()),
        ));
        TextView::new(&state)
            .plugin(PreviewMarkup {
                block: true,
                assets: None,
                zoom: self.zoom,
            })
            .plugin(PreviewMarkup {
                block: false,
                assets: self.assets,
                zoom: self.zoom,
            })
            .selectable(true)
            .scrollable(false)
            .on_link_click(|_, _, _, _| {})
            .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
    }
}

impl Document {
    pub(super) fn new(bytes: &[u8], markdown_file: Option<File>) -> Self {
        // Preview uses browser TextDecoder; the original source pane decodes a
        // byte-bounded Buffer, retains its BOM, and may end inside a code point.
        let shown = &bytes[..bytes.len().min(DOCUMENT_SOURCE_EXCERPT)];
        let excerpt: SharedString = String::from_utf8_lossy(shown).into_owned().into();
        let too_large = bytes.len() as u64 > DOCUMENT_TEXT_LIMIT;
        let truncated = bytes.len() > shown.len();
        let source: SharedString = if too_large {
            SharedString::default()
        } else if !truncated && !bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
            excerpt.clone()
        } else {
            let text = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
            String::from_utf8_lossy(text).into_owned().into()
        };
        let source_lines = starts(&source);
        let excerpt_lines = (source != excerpt).then(|| starts(&excerpt));
        Self {
            source,
            excerpt,
            source_lines,
            excerpt_lines,
            too_large,
            truncated,
            markdown: markdown_file.is_some(),
            held: markdown_file,
            images: Default::default(),
        }
    }

    pub(super) fn lines(&self, excerpt: bool) -> &[u32] {
        if excerpt { self.excerpt_lines.as_deref().unwrap_or(&self.source_lines) }
        else { &self.source_lines }
    }

    pub(super) fn displayed_text(&self, source: bool) -> SharedString {
        if source {
            self.excerpt.clone()
        } else {
            self.source.clone()
        }
    }

    pub(super) fn render(
        &self,
        stamp: u64,
        source: bool,
        zoom: u32,
        selection: &Selection,
    ) -> AnyElement {
        let size = px(16. * zoom as f32 / 100.);
        let label = if self.markdown && !source {
            "Formatted Markdown"
        } else {
            "Document source"
        };
        let container = div()
            .id("ordinary.document.text")
            .role(Role::Group)
            .aria_label(label)
            .w_full()
            .text_size(size);
        if self.too_large && !source {
            return container.child("This text exceeds the 2 MiB preview limit. Open the source excerpt or save the original file.").into_any_element();
        }
        if self.markdown && !source {
            let rich = FormattedField {
                stamp,
                selection: selection.clone(),
                text: self.source.clone(),
                assets: self.images.get().cloned(),
                zoom,
            };
            container.child(rich).into_any_element()
        } else {
            let field = container.child(SourceField {
                stamp,
                raw: source,
                selection: selection.clone(),
                id: SharedString::from(format!("ordinary.document.source.{stamp}.{source}")),
                source: self.displayed_text(source),
                initial: None,
                zoom,
            });
            if source && self.truncated {
                field.child("Showing the first 256 KiB of source. Save the original to keep the complete file.").into_any_element()
            } else {
                field.into_any_element()
            }
        }
    }
}
