use super::*;
use gpui_kit::component::ActiveTheme as _;

// Sketch the same ivory page, pine text and sections as the offline starter.
// Only native text is drawn here. A draft never executes in a web view.
pub(super) fn preview(kind: &str, draft: &str, cx: &App) -> Div {
    let (tint, example, sections) = match kind {
        "landing" => (
            0xb5d6cc,
            "Studio North",
            Some(["A clear idea.", "Room to grow."]),
        ),
        "portfolio" => (
            0xccc5ec,
            "My portfolio",
            Some(["Selected work", "About me"]),
        ),
        _ => (0xb8ceeb, "Your site title", None),
    };
    // A blank template is an action until a title has been supplied.
    // Keep the selected site preview faithful once typing starts.
    if kind == "blank" && draft.is_empty() {
        return div().w_full().min_w_0().h(px(116.)).rounded(px(9.))
            .bg(cx.theme().muted).flex().items_center().justify_center()
            .child(div().rounded_full().size(px(40.)).bg(cx.theme().background)
                .flex().items_center().justify_center().text_color(cx.theme().primary)
                .child(gpui_kit::component::Icon::new(gpui_kit::assets::IconName::Plus).size(px(22.))));
    }
    let ink = rgb(0x18372e);
    let chrome = div()
        .flex()
        .items_center()
        .gap_1()
        .h(px(14.))
        .px_2()
        .border_b_1()
        .border_color(rgb(0xdedfd6))
        .children((0..3).map(|_| div().size(px(3.)).rounded_full().bg(rgb(0x768b83))))
        .child(
            div()
                .ml_1()
                .w(px(38.))
                .h(px(3.))
                .rounded_full()
                .bg(rgb(0xd1d6cb)),
        );
    let mut page = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .justify_center()
        .px_3()
        .gap_1()
        .h(px(90.))
        .text_color(ink)
        .child(
            div()
                .text_size(px(8.))
                .line_height(px(10.))
                .child(if kind == "portfolio" {
                    "A COLLECTION OF IDEAS"
                } else {
                    "SOMETHING GOOD STARTS HERE"
                }),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(17.))
                .line_height(px(21.))
                .font_weight(FontWeight::BOLD)
                .child(if draft.is_empty() { example } else { draft }.to_owned()),
        );
    if let Some(labels) = sections {
        page = page
            .child(
                div().flex().child(
                    div()
                        .bg(ink)
                        .rounded_full()
                        .px_2()
                        .text_color(rgb(0xffffff))
                        .text_size(px(8.))
                        .line_height(px(13.))
                        .child("Explore  ↗"),
                ),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .children(labels.into_iter().map(|label| {
                        div()
                            .flex_1()
                            .min_w_0()
                            .rounded(px(3.))
                            .bg(rgb(0xe5e6da))
                            .px_1()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(8.))
                            .line_height(px(17.))
                            .child(label)
                    })),
            );
    }
    div()
        .w_full()
        .min_w_0()
        .rounded(px(9.))
        .overflow_hidden()
        .bg(rgb(tint))
        .pt_3()
        .px_3()
        .border_1()
        .border_color(cx.theme().border)
        .child(
            div()
                .w_full()
                .rounded(px(6.))
                .overflow_hidden()
                .bg(rgb(0xf3f1e8))
                .child(chrome)
                .child(page),
        )
}
