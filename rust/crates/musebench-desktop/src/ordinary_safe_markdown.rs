//! Untrusted Markdown from shared pages and saved messages. Media loading and
//! navigation require separate, explicitly approved controls in the host.
use gpui_kit::base::text::{
    MarkdownNode, MarkdownParseContext, MarkdownPlugin, TextView, markdown_ast::Node,
};
use gpui_kit::*;
use std::sync::Arc;

struct SafeMarkup {
    block: bool,
}
impl MarkdownPlugin for SafeMarkup {
    fn name(&self) -> &str {
        if self.block {
            "safe-block"
        } else {
            "safe-inline"
        }
    }
    fn is_block(&self) -> bool {
        self.block
    }
    fn parse(&self, node: &Node, _: &MarkdownParseContext<'_>) -> Option<MarkdownNode> {
        let label = match node {
            Node::Html(_) => {
                return Some(MarkdownNode::new(self.name().to_owned(), false).text("\u{2060}"));
            }
            Node::Image(image) if !self.block => &image.alt,
            Node::ImageReference(image) if !self.block => &image.alt,
            _ => return None,
        };
        let label = if label.is_empty() {
            "Image reference".to_owned()
        } else {
            format!("Image reference: {label}")
        };
        Some(
            MarkdownNode::new(self.name().to_owned(), true)
                .text(label.clone())
                .accessibility_label(label),
        )
    }
    fn render(&self, node: &MarkdownNode, _: &mut Window, _: &mut App) -> impl IntoElement {
        if node.data::<bool>() == Some(&true) {
            div().child(node.as_text().to_owned())
        } else {
            div()
        }
    }
}

pub(crate) fn view(id: SharedString, text: SharedString) -> TextView {
    TextView::markdown(id, text)
        .plugin(SafeMarkup { block: true })
        .plugin(SafeMarkup { block: false })
        .selectable(true)
        .scrollable(false)
        .on_link_click(|_, _, _, _| {})
        .image_source(|_| ImageSource::Custom(Arc::new(|_, _| None)))
}
