use super::*;

fn highlight(fmt: &Format) -> HighlightStyle {
    HighlightStyle {
        color: fmt.color.map(|v| rgb(v).into()),
        background_color: fmt.marker.flatten().or(fmt.shading.flatten()).map(|v| rgb(v).into()),
        strikethrough: fmt.strike.filter(|b| *b).map(|_| StrikethroughStyle {
            thickness: px(1.),
            color: None,
        }),
        font_weight: fmt.bold.filter(|b| *b).map(|_| FontWeight::BOLD),
        font_style: fmt.italic.filter(|b| *b).map(|_| FontStyle::Italic),
        underline: fmt.underline.filter(|b| *b).map(|_| UnderlineStyle {
            thickness: px(1.),
            ..Default::default()
        }),
        ..Default::default()
    }
}
impl Paragraph {
    fn view(&self, z: f32, space: f32) -> Div {
        let f = &self.format;
        let mut line = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_baseline()
            .flex_shrink_0()
            .min_h(px(f.spacing.map_or(16., |s| s.height(16.)) * z))
            .mt(px(f.before.unwrap_or(0.).clamp(0., 1200.) * z))
            .mb(px(f.after.unwrap_or(0.).clamp(0., 1200.) * z))
            .pl(px(f.left.unwrap_or(0.).clamp(0., 2400.) * z))
            .pr(px(f.right.unwrap_or(0.).clamp(0., 2400.) * z));
        if let Some(color) = f.shading.flatten() {
            line = line.bg(rgb(color));
        }
        line = match f.align.as_deref() {
            Some("center") => line.justify_center(),
            Some("right" | "end") => line.justify_end(),
            _ => line,
        };
        let mut pos = 0;
        if let Some(first) = f.first.filter(|v| *v > 0.) {
            line = line.child(div().w(px(first.min(2400.) * z)));
        }
        while pos < self.items.len() {
            match &self.items[pos] {
                Item::Note { end, number, .. } => {
                    line = line.child(
                        div()
                            .id(("word-note-reference", pos))
                            .role(Role::Group)
                            .aria_label(format!(
                                "{} {number}",
                                if *end { "Endnote" } else { "Footnote" }
                            ))
                            .text_size(px(11. * z))
                            .child(number.to_string()),
                    );
                    pos += 1;
                }
                Item::Picture(pic) => {
                    let label = pic.label.clone();
                    let room = (space - f.left.unwrap_or(0.).max(0.) - f.right.unwrap_or(0.).max(0.)).max(0.);
                    let scale = z * (room / pic.width.max(1.)).min(1.);
                    line = line.child(
                        div()
                            .id(("word-inline-picture", pos))
                            .role(Role::Image)
                            .aria_label(label)
                            .w(px(pic.width * scale))
                            .h(px(pic.height * scale))
                            .child(img(pic.image.clone()).size_full()),
                    );
                    pos += 1;
                }
                Item::Anchored(pic, align) => {
                    let room = (space - f.left.unwrap_or(0.).max(0.) - f.right.unwrap_or(0.).max(0.)).max(0.);
                    let scale = z * (room / pic.width.max(1.)).min(1.);
                    let image=div().id(("word-anchored-picture",pos)).role(Role::Image)
                        .aria_label(pic.label.clone()).w(px(pic.width * scale)).h(px(pic.height * scale))
                        .child(img(pic.image.clone()).size_full());
                    let row=div().w_full().flex();
                    let row=match align {AnchorAlign::Left=>row.justify_start(),AnchorAlign::Center=>row.justify_center(),AnchorAlign::Right=>row.justify_end()};
                    line=line.child(row.child(image));
                    pos+=1;
                }
                Item::Text(_, fmt) => {
                    let mut t = String::new();
                    let mut ranges = Vec::new();
                    while let Some(Item::Text(run, style)) = self.items.get(pos) {
                        if style.size != fmt.size || style.font != fmt.font || style.baseline != fmt.baseline {
                            break;
                        }
                        let start = t.len();
                        t.push_str(run);
                        ranges.push((start..t.len(), highlight(style)));
                        pos += 1;
                    }
                    let normal = fmt.size.unwrap_or(16.);
                    let baseline = fmt.baseline.unwrap_or(0);
                    let size = if baseline == 0 { normal } else { normal * 0.7 };
                    let mut span = div()
                        .max_w_full()
                        .text_size(px(size * z))
                        .line_height(px(f.spacing.map_or(normal * 1.15, |s| s.height(normal)) * z));
                    if baseline != 0 {
                        let shift = if baseline > 0 { -0.3 } else { 0.2 };
                        span = span.relative().top(px(shift * normal * z));
                    }
                    if let Some(font) = &fmt.font {
                        span = span.font_family(font.clone())
                    }
                    line = line.child(span.child(StyledText::new(t).with_highlights(ranges)));
                }
            }
        }
        line
    }
}
impl Block {
    fn view(&self, z: f32, space: f32, index: usize) -> AnyElement {
        match self {
            Self::Text(p) => div()
                .id(("word-paragraph", index))
                .flex_shrink_0()
                .child(p.view(z, space))
                .into_any_element(),
            Self::Table {
                geometry,
                rows,
                top_border,
            } => {
                let edges = geometry.positions(space);
                let mut table = div()
                    .id(("word-table", index))
                    .role(Role::Table)
                    .aria_label("Document table")
                    .flex()
                    .flex_col()
                    .max_w_full()
                    .flex_shrink_0();
                for (i, cells) in rows.iter().enumerate() {
                    let mut row = div()
                        .id(("word-table-row", i))
                        .role(Role::Row)
                        .pl(px(edges[cells[0].column] * z))
                        .flex_shrink_0()
                        .flex();
                    for (j, c) in cells.iter().enumerate() {
                        let width = (edges[c.column + c.columns] - edges[c.column]).max(0.);
                        use table::Placement;
                        if matches!(c.appearance.placement, Placement::Spacer) {
                            row = row.child(div().flex_shrink_0().w(px(width * z))
                                .h(px(c.appearance.row_height() * z)));
                            continue;
                        }
                        let mut cell = div()
                            .id(("word-table-cell", j))
                            .flex()
                            .flex_col()
                            .w(px(width * z))
                            .flex_shrink_0();
                        if !matches!(c.appearance.placement, Placement::Continuation) {
                            cell = cell.role(Role::Cell);
                        }
                        cell = c.appearance.apply(cell, z, if i == 0 { *top_border } else { None });
                        let inner = c.appearance.content_width(width);
                        for (k, block) in c.blocks.iter().enumerate() {
                            cell = cell.child(block.view(z, inner, k));
                        }
                        if let Placement::FixedAnchor { first } = c.appearance.placement {
                            row = row.child(div().relative().flex_shrink_0()
                                .w(px(width * z)).h(px(first * z))
                                .child(cell.absolute().left_0().top_0()));
                        } else {
                            row = row.child(cell);
                        }
                    }
                    table = table.child(row);
                }
                table.into_any_element()
            }
        }
    }
}
impl Layout {
    pub fn label(&self, index: usize, percent: u32) -> String {
        let z = percent as f32 / 100.;
        format!(
            "Word page {} layout, {} by {} pixels at {percent}%",
            index + 1,
            (self.paper(index, true).width * z).round() as u32,
            (self.paper(index, true).height * z).round() as u32
        )
    }
    pub fn omissions(&self) -> String {
        self.omissions
            .iter()
            .copied()
            .collect::<Vec<_>>()
            .join(", ")
    }
    pub fn view(&self, index: usize, percent: u32) -> AnyElement {
        let z = percent as f32 / 100.;
        let p = self.paper(index, true);
        let space = p.width - p.left - p.right;
        let mut page = div()
            .id(("word-page", index))
            .role(Role::Group)
            .aria_label(self.label(index, percent))
            .relative()
            .flex_shrink_0()
            .w(px(p.width * z))
            .min_h(px(p.height * z))
            .bg(rgb(0xffffff))
            .text_color(rgb(0))
            .font_family("Times New Roman")
            .text_size(px(16. * z))
            .pl(px(p.left * z))
            .pr(px(p.right * z))
            .pt(px(p.top * z))
            .pb(px(p.bottom * z));
        for header in [true, false] {
            if let Some(text) = self.running(header, index).filter(|t| !t.is_empty()) {
                let mut line = div().absolute().left(px(p.left * z)).w(px(space * z));
                line = if header {
                    line.top(px(p.header * z))
                } else {
                    let end = self.paper(index, false);
                    line.bottom(px((p.bottom - end.bottom + end.footer) * z))
                };
                page = page.child(line.child(text.to_owned()));
            }
        }
        let mut body = div().w_full().flex().flex_col();
        for (i, b) in self.pages[index].iter().enumerate() {
            body = body.child(b.view(z, space, i))
        }
        for (idx, (end, num, text)) in self.notes[index].iter().enumerate() {
            let kind = if *end { "Endnote" } else { "Footnote" };
            body = body.child(
                div()
                    .id(("word-note", idx))
                    .role(Role::Group)
                    .aria_label(format!("{kind} {num} text"))
                    .text_size(px(12. * z))
                    .child(format!("{num}. {text}")),
            );
        }
        page.child(body).into_any_element()
    }
}
