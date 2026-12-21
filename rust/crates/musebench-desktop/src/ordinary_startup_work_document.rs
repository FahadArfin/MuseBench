use super::*;
use musebench_core::work::creative_edit::controls::document::{Change, Document, Insert};
use std::sync::Arc;
#[path = "ordinary_startup_work_rich_text.rs"]
mod rich;
#[path = "ordinary_startup_work_document_page.rs"]
mod page;

// Both document drafts participate in the same navigation and save guards.
pub(super) enum Editor {
    Text(Box<rich::TextEditor>),
    Page(Box<page::PageEditor>),
}

impl Panel {
    pub(in super::super) fn rich_panel(
        &self, busy: bool, fenced: bool, cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Div> {
        Some(match self.rich.as_ref()? {
            Editor::Text(editor) => editor.render(busy, fenced, cx),
            Editor::Page(editor) => editor.render(busy, fenced, cx),
        })
    }
}

pub(super) fn controls(
    doc: &Document,
    panel: &Panel,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut body = div().flex().flex_col().gap_2().child(page::open_button(&doc.page, busy, cx));
    let selected = doc
        .blocks
        .iter()
        .find(|b| Some(b.id.as_str()) == panel.layer.as_deref());
    let mut inserts = div().flex().flex_wrap().gap_2();
    for (i, kind) in Insert::ALL.into_iter().enumerate() {
        let after = selected.map(|b| b.id.clone());
        inserts = inserts.child(
            Button::new(("startup.work.document.insert", i))
                .label(format!("Insert {}", kind.label()))
                .on_activate(
                    busy,
                    cx.listener(move |this, _, _, cx| {
                        this.work.apply_direct(
                            this.saved.inputs.work_package(),
                            DirectEdit::Manage(Action::Document(Change::Insert {
                                after: after.clone(),
                                kind,
                            })),
                            "Block inserted",
                            cx,
                        );
                    }),
                ),
        );
    }
    body = body.child(inserts);
    for b in &doc.blocks {
        let id = b.id.clone();
        let chosen = selected.is_some_and(|s| s.id == id);
        let label = format!("{} {}", if chosen { "Selected" } else { "Select" }, b.label);
        body = body.child(
            Button::new(SharedString::from(format!(
                "startup.work.document.block.{id}"
            )))
            .label(label)
            .on_activate(
                busy,
                cx.listener(move |this, _, _, cx| {
                    if let Some(panel) = &mut this.work.objects {
                        panel.field_page = 0;
                        panel.layer = Some(id.clone());
                    }
                    cx.notify();
                }),
            ),
        );
    }
    if let Some(b) = selected {
        let id = &b.id;
        if matches!(b.kind.as_str(), "paragraph" | "heading" | "list") {
            body = body.child(rich::open_button(id, busy, cx));
        }
        let mut actions = vec![(Change::Delete(id.clone()), "Delete block".to_string())];
        match b.kind.as_str() {
            "heading" => {
                for n in 1..=6 {
                    actions.push((Change::Heading(id.clone(), n), format!("Heading level {n}")));
                }
            }
            "list" => {
                actions.push((
                    Change::Numbered(id.clone(), !b.ordered.unwrap_or(false)),
                    if b.ordered == Some(true) {
                        "Bulleted list"
                    } else {
                        "Numbered list"
                    }
                    .into(),
                ));
                actions.push((Change::ListItem(id.clone()), "Add list item".into()));
            }
            "table" => {
                actions.push((Change::TableRow(id.clone()), "Add table row".into()));
                actions.push((Change::TableColumn(id.clone()), "Add column".into()));
            }
            "image" => {
                body = body.child("Edit width and height independently in points. The original image stays unchanged.");
                if let Some(fit) = b.fields.fit_image(&doc.page) {
                    let [width, height] = fit.size();
                    actions.push((
                        Change::FitImage(fit),
                        format!("Shrink to fit page · {width:.2} × {height:.2} pt"),
                    ));
                }
            }
            "chart" => {
                if b.chart_series < 8 {
                    actions.push((Change::ChartAddSeries(id.clone()), "Add data series".into()));
                }
                if b.chart_line == Some(false) {
                    actions.push((Change::ChartHorizontal(id.clone(), !b.chart_horizontal),
                        if b.chart_horizontal { "Vertical columns" } else { "Horizontal bars" }.into()));
                    if b.chart_series > 1 || b.chart_stacked {
                        actions.push((Change::ChartStacked(id.clone(), !b.chart_stacked),
                            if b.chart_stacked { "Group side by side" } else { "Stack series" }.into()));
                    }
                }
                actions.push((
                    Change::ChartType(id.clone(), b.chart_line != Some(true)),
                    if b.chart_line == Some(true) {
                        "Bar chart"
                    } else {
                        "Line chart"
                    }
                    .into(),
                ));
            }
            _ => (),
        }
        let mut tools = div().flex().flex_wrap().gap_2();
        for (i, (change, label)) in actions.into_iter().enumerate() {
            if doc.permits(&change) {
                tools = tools.child(
                    Button::new(("startup.work.document.change", i))
                        .label(label)
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, _, cx| {
                                this.work.apply_direct(
                                    this.saved.inputs.work_package(),
                                    DirectEdit::Manage(Action::Document(change.clone())),
                                    "Document updated",
                                    cx,
                                )
                            }),
                        ),
                );
            }
        }
        body = body.child(tools).child(field_controls(&b.id, &b.fields, b.fields.count(), panel, busy, cx));
    }
    body
}
pub(super) fn field_controls(
    block_id: &str,
    projected: &musebench_core::work::creative_edit::controls::document::fields::Fields,
    count: usize,
    panel: &Panel,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    const PER_PAGE: usize = 8;
    if count == 0 { return div(); }
    let page = panel.field_page.min((count - 1) / PER_PAGE);
    let start = page * PER_PAGE;
    let end = (start + PER_PAGE).min(count);
    let mut fields = div().flex().flex_col().gap_2();
    if projected.is_table() {
        fields = fields.child(table::open_button(block_id, busy, cx));
    }
    for offset in start..end {
        let Some(field) = projected.at(offset) else {
            continue;
        };
        let id = block_id.to_owned();
        let snippet = field
            .text
            .chars()
            .take(45)
            .collect::<String>()
            .replace(['\n', '\r', '\t'], " ");
        let label = if snippet.is_empty() {
            format!("Edit {}", field.label)
        } else {
            format!("Edit {} · {snippet}", field.label)
        };
        fields = fields.child(
            Button::new(("startup.work.field.pick", offset))
                .label(label)
                .on_activate(
                    busy,
                    cx.listener(move |this, _, window, cx| {
                        this.work.edit_document_field(&id, offset, window, cx)
                    }),
                ),
        );
    }
    if count > PER_PAGE {
        let mut nav = div()
            .flex()
            .items_center()
            .gap_2()
            .flex_wrap()
            .child(div().child(format!("Fields {}–{} of {count}", start + 1, end)));
        for (i, (label, destination, enabled)) in [
            ("Previous fields", page.saturating_sub(1), page > 0),
            ("Next fields", page + 1, end < count),
        ]
        .into_iter()
        .enumerate()
        {
            nav = nav.child(
                Button::new(("startup.work.field.navigate", i))
                    .label(label)
                    .on_activate(
                        busy || !enabled,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(panel) = &mut this.work.objects {
                                panel.field_page = destination;
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
        nav = nav
            .child(
                Input::new(&panel.field_number)
                    .aria_label("Document field number")
                    .disabled(busy),
            )
            .child(
                Button::new("startup.work.field.jump")
                    .label("Go to field")
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, window, cx| {
                            let Some(panel) = &mut this.work.objects else {
                                return;
                            };
                            if panel.field_number.update(cx, |input, cx| {
                                input.marked_text_range(window, cx).is_some()
                            }) {
                                return;
                            }
                            let n = panel
                                .field_number
                                .read(cx)
                                .value()
                                .parse::<usize>()
                                .ok()
                                .filter(|n| (1..=count).contains(n));
                            if let Some(n) = n {
                                panel.field_page = (n - 1) / PER_PAGE;
                                this.work.notice = None;
                            } else {
                                this.work.notice =
                                    Some(format!("Enter a field number from 1 to {count}."));
                            }
                            cx.notify();
                        }),
                    ),
            );
        fields = fields.child(nav);
    }
    fields
}
impl WorkBrowse {
    pub(in super::super) fn document_paper_controls(
        &self,
        id: &str,
        revision: u64,
        page: &musebench_core::work::document_preview::paper::PaperPage,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        if let Some(editor) = self.objects.as_ref().and_then(|panel| panel.rich_panel(self.busy, self.fenced, cx)) {
            return editor;
        }
        let selected = self.selected.as_ref()
            .filter(|(item, rev, _)| item == id && *rev == revision);
        let (text_page, paragraph_page) = selected
            .map(|(_, _, read)| (read.text_page, read.paragraph_page))
            .unwrap_or_default();
        let settings = selected
            .and_then(|(_, _, read)| read.controls.document.as_ref())
            .map(|doc| &doc.page);
        let item = id.to_string();
        let mut buttons = div().flex().flex_wrap().gap_2().child(
            Button::new("startup.work.paper.back")
                .label("Back to document")
                .on_activate(
                    self.busy,
                    cx.listener(move |this, _, _, cx| {
                        this.work.request(
                            Request::Document {
                                item: item.clone(),
                                revision,
                                text_page,
                                paragraph_page,
                            },
                            cx,
                        )
                    }),
                ),
        );
        let versions_item = id.to_owned();
        let generation = self.generation;
        buttons = buttons.child(Button::new("work.versions.open")
            .label("Project versions")
            .on_activate(self.busy || self.fenced || self.has_unsaved() || selected.is_none(),
                cx.listener(move |v, _, _, cx| {
                    if v.section != super::super::super::Section::Work || v.closing || v.opening
                        || v.work.generation != generation || v.work.versions.is_some()
                        || v.work.selected.as_ref().is_none_or(|(item, head, doc)|
                            item != &versions_item || *head != revision || doc.paper.is_none()) {
                        return;
                    }
                    v.work.begin_versions(v.saved.inputs.work_package(), cx);
                })));
        if let Some(settings) = settings {
            buttons = buttons.child(page::open_button(settings, self.busy || self.fenced, cx));
        }
        for (key, label, number, allowed) in [
            ("first", "First page", 0, page.number > 2),
            ("back-ten", "Back 10 pages", page.number.saturating_sub(11), page.number > 11),
            (
                "prev",
                "Previous document page",
                page.number.saturating_sub(2),
                page.number > 1,
            ),
            (
                "next",
                "Next document page",
                page.number,
                page.number < page.pages,
            ),
            ("ahead-ten", "Forward 10 pages", page.number + 9, page.number + 10 < page.pages),
            ("last", "Last page", page.pages.saturating_sub(1), page.number + 1 < page.pages),
        ] {
            if allowed {
                let id = id.to_string();
                buttons = buttons.child(
                    Button::new(SharedString::from(format!("startup.work.paper.{key}")))
                        .label(label)
                        .on_activate(
                            self.busy,
                            cx.listener(move |this, _, _, cx| {
                                this.work.request(
                                    Request::Paper {
                                        item: id.clone(),
                                        revision,
                                        index: number,
                                    },
                                    cx,
                                )
                            }),
                        ),
                );
            }
        }
        let label = format!(
            "Page {} of {} · {} × {} pt",
            page.number, page.pages, page.width, page.height
        );
        let scale = self.paper_view.scale(page.width, page.height);
        let scaled = |points: f64| px((points * scale) as f32);
        let mut sheet = div()
            .id("startup.work.paper.sheet")
            .role(Role::Group)
            .aria_label(label.clone())
            .w_full()
            .min_h(scaled(page.height))
            .gap(scaled(12.))
            .text_size(scaled(11.))
            .line_height(relative(1.45))
            .flex()
            .flex_col()
            .bg(rgb(0xffffff))
            .text_color(rgb(0x202020));
        if let Some(settings) = settings {
            // Preserve the margin proportions when the inspector gets narrower.
            sheet = sheet
                .pt(scaled(settings.top)).pb(scaled(settings.bottom))
                .pl(relative((settings.left / page.width) as f32))
                .pr(relative((settings.right / page.width) as f32));
        } else {
            sheet = sheet.p_5();
        }
        if !page.header.is_empty() {
            sheet = sheet.child(
                div()
                    .id("startup.work.paper.header")
                    .role(Role::Group)
                    .aria_label(page.header.clone())
                    .text_size(scaled(10.))
                    .child(page.header.clone()),
            );
        }
        for (i, b) in page.blocks.iter().enumerate() {
            if b.chart_svg.is_some() || b.image.is_some() {
                let mut block = div()
                    .id(("startup.work.paper.block", i))
                    .role(Role::Image)
                    .aria_label(b.text.clone())
                    .flex()
                    .flex_col();
                if let Some(svg) = &b.chart_svg {
                    let chart = Arc::new(Image::from_bytes(ImageFormat::Svg, svg.as_bytes().to_vec()));
                    block = block.child(img(chart).w_full().h(scaled(220.)).object_fit(ObjectFit::Contain));
                } else if let Some(image) = &b.image {
                    let width = scaled(image.width);
                    let height = scaled(image.height);
                    let picture = self.paper_images.get(id, revision, page.number, &image.asset_id);
                    if let Some(picture) = picture {
                        block = block.child(img(picture).w(width).max_w_full().h(height).object_fit(ObjectFit::Contain));
                    } else {
                        // Keep the image's paginated space when an approved asset
                        // is missing, changed, unsupported or beyond the budget.
                        let description = b.source.as_ref().map_or(b.text.as_str(), |source| {
                            b.text.strip_suffix(source).unwrap_or(&b.text).trim_end()
                        });
                        block = block.child(div().w(width).max_w_full().min_h(height)
                            .border_1().border_color(rgb(0xb5b5b5)).p_2()
                            .child(format!("Image preview unavailable · {description}")));
                    }
                }
                if let Some(source) = &b.source {
                    block = block.child(div().text_size(scaled(9.)).child(source.clone()));
                }
                sheet = sheet.child(block);
                continue;
            }
            let text = StyledText::new(b.text.clone())
                .with_highlights(b.styles.iter().map(|s| {
                    (
                        s.bytes.clone(),
                        HighlightStyle {
                            color: s.colors.foreground.map(|v| rgb(v).into()),
                            background_color: s.colors.background().map(|v| rgb(v).into()),
                            font_weight: s.bold.then_some(FontWeight::BOLD),
                            font_style: s.italic.then_some(FontStyle::Italic),
                            strikethrough: s.strike.then_some(StrikethroughStyle { thickness: scaled(0.8), color: None }),
                            underline: s.underline.then_some(UnderlineStyle {
                                thickness: scaled(0.8),
                                ..Default::default()
                            }),
                            ..Default::default()
                        },
                    )
                }))
                .with_font_family_overrides(
                    b.styles
                        .iter()
                        .filter(|s| s.code)
                        .map(|s| (s.bytes.clone(), SharedString::from("Consolas"))),
                );
            let mut block = div()
                .id(("startup.work.paper.block", i))
                .role(if b.heading.is_some() {
                    Role::Heading
                } else {
                    Role::Group
                })
                .aria_label(b.text.clone())
                .child(text);
            block = match b.alignment {
                Some(musebench_core::work::document_preview::paper::PaperAlignment::Center) => block.text_center(),
                Some(musebench_core::work::document_preview::paper::PaperAlignment::Right) => block.text_right(),
                None => block,
            };
            if let Some(level) = b.heading {
                block = block.text_size(scaled(28. - f64::from(level) * 2.));
                if self.paper_view.highlighted(page.number - 1, i) {
                    block = block.bg(rgb(0xffedb5));
                }
            }
            sheet = sheet.child(block);
        }
        let footer = if page.numbers {
            format!("{}    {} / {}", page.footer, page.number, page.pages)
        } else {
            page.footer.clone()
        };
        if !footer.is_empty() {
            sheet = sheet.child(div().flex_1()).child(
                div()
                    .id("startup.work.paper.footer")
                    .role(Role::Group)
                    .aria_label(footer.clone())
                    .text_size(scaled(10.))
                    .child(footer),
            );
        }
        let paper = if self.paper_view.manual() {
            div().w_full().min_w_0().child(
                div().id("startup.work.paper.viewport").w_full().overflow_x_scroll()
                    .child(div().w(scaled(page.width)).flex_shrink_0().child(sheet)),
            )
        } else {
            div().w_full().max_w(scaled(page.width)).child(sheet)
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(buttons)
            .child(self.paper_toolbar(id, revision, page, cx))
            .child(
                div()
                    .id("startup.work.paper.index")
                    .role(Role::Group)
                    .aria_label(label.clone())
                    .child(label),
            )
            .child(paper)
    }
}
