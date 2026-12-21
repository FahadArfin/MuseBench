//! Read-only controls for a single saved document preview.
use super::*;
use musebench_core::work::document_preview::paper::{PaperAlignment, PaperPage};

// Layout IDs bind the exact document, source digest and imported block. Only
// center and right are rendered here; justified text remains unsupported.
pub(super) fn apply_word_alignment(
    page: &mut PaperPage, document: &str, digest: &str,
    layouts: &std::collections::BTreeMap<usize, crate::work_docx::Layout>,
) {
    use musebench_core::work::word_layout::binding;
    for block in &mut page.blocks {
        block.alignment = block.source_id.as_deref()
            .and_then(|id| binding(id, document, digest))
            .and_then(|source| {
                let layout = layouts.get(&source.ordinal)?;
                let heading = !source.continuation && layout.heading;
                (heading == block.heading.is_some()).then_some(layout)
            })
            .and_then(|layout| match layout.jc {
                Some("center") => Some(PaperAlignment::Center),
                Some("right") => Some(PaperAlignment::Right),
                _ => None,
            });
    }
}

const PER_PAGE: usize = 8;

#[derive(Default)]
pub(super) struct View {
    zoom: Option<u16>,
    offset: Option<usize>,
    target: Option<(usize, usize)>,
}

impl View {
    pub(super) fn scale(&self, width: f64, height: f64) -> f64 {
        self.zoom.map_or_else(
            || (4.0 / 3.0_f64).min(800.0 / width).min(1100.0 / height),
            |percent| f64::from(percent) / 75.0,
        )
    }

    pub(super) fn manual(&self) -> bool {
        self.zoom.is_some()
    }

    pub(super) fn highlighted(&self, page: usize, block: usize) -> bool {
        self.target == Some((page, block))
    }
}

impl WorkBrowse {
    pub(super) fn paper_toolbar(
        &self, item: &str, revision: u64, page: &PaperPage,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let view = &self.paper_view;
        let busy = self.busy || self.has_unsaved();
        let label = view.zoom.map_or_else(|| "Fit".to_owned(), |z| format!("{z}%"));
        let current = view.zoom.unwrap_or_else(|| (view.scale(page.width, page.height) * 75.).round() as u16);
        let mut row = div().flex().flex_wrap().items_center().gap_2()
            .child(format!("Page zoom · {label}"));
        for (key, title, to) in [
            ("out", "Zoom out", Some(((current.saturating_sub(1) / 25) * 25).max(25))),
            ("in", "Zoom in", Some(((current / 25 + 1) * 25).min(300))),
            ("actual", "100%", Some(100)),
            ("fit", "Fit page", None),
        ] {
            row = row.child(
                Button::new(SharedString::from(format!("startup.work.paper.zoom.{key}")))
                    .label(title)
                    .on_activate(busy || view.zoom == to, cx.listener(move |this, _, _, cx| {
                        this.work.paper_view.zoom = to;
                        cx.notify();
                    })),
            );
        }
        let count = page.outline.len();
        let mut toolbar = div().flex().flex_col().gap_2();
        if count == 0 {
            return toolbar.child(row);
        }
        let here = page.number - 1;
        let first = page.outline.partition_point(|h| h.page < here).min(count - 1);
        let start = view.offset.unwrap_or(first / PER_PAGE * PER_PAGE);
        let end = (start + PER_PAGE).min(count);
        row = row.child(Button::new("startup.work.paper.outline")
            .label(if view.offset.is_some() { "Hide outline" } else { "Show outline" })
            .on_activate(busy, cx.listener(move |this, _, _, cx| {
                let offset = &mut this.work.paper_view.offset;
                *offset = offset.is_none().then_some(start);
                cx.notify();
            })));
        toolbar = toolbar.child(row);
        if view.offset.is_none() {
            return toolbar;
        }
        let mut nav = div().flex().flex_wrap().items_center().gap_2()
            .child(format!("Headings {}–{end} of {count}", start + 1));
        if count > PER_PAGE {
            for (key, label, to, disabled) in [
                ("prev", "Earlier headings", start.saturating_sub(PER_PAGE), start == 0),
                ("next", "Later headings", end, end == count),
            ] {
                nav = nav.child(
                    Button::new(SharedString::from(format!("startup.work.outline.{key}")))
                        .label(label)
                        .on_activate(busy || disabled, cx.listener(move |this, _, _, cx| {
                            this.work.paper_view.offset = Some(to);
                            cx.notify();
                        })),
                );
            }
        }
        toolbar = toolbar.child(nav);
        for (index, heading) in page.outline.iter().enumerate().take(end).skip(start) {
            let item = item.to_owned();
            let (dest, block) = (heading.page, heading.block);
            let prefix = if view.highlighted(dest, block) && dest == here { "Selected · " } else { "" };
            let label = format!("{prefix}H{} · {} · p. {}", heading.level, heading.label, dest + 1);
            toolbar = toolbar.child(div().flex().pl(px(f32::from(heading.level - 1) * 12.))
                .child(Button::new(("startup.work.outline.heading", index)).label(label)
                    .on_activate(busy, cx.listener(move |this, _, _, cx| {
                        let work = &mut this.work;
                        if work.busy || work.has_unsaved() || !work.selected.as_ref()
                            .is_some_and(|(id, rev, read)| *id == item && *rev == revision
                                && read.paper.as_ref().is_some_and(|p| p.number == here + 1))
                        {
                            return;
                        }
                        work.paper_view.target = Some((dest, block));
                        if dest != here {
                            work.request(Request::Paper {
                                item: item.clone(), revision, index: dest,
                            }, cx);
                        }
                        cx.notify();
                    }))));
        }
        toolbar
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn paper_alignment_requires_exact_original_identity_and_block_kind() {
    use musebench_core::work::document_preview::paper::PaperBlock;
    use musebench_core::work::word_layout::block_id;
    let block = PaperBlock { source_id: Some(block_id("doc", "digest", 2)), alignment: None,
        styles: vec![], heading: None, text: "Editable".into(), chart_svg: None,
        image: None, source: None };
    let mut page = PaperPage { number: 1, pages: 1, width: 612., height: 792.,
        header: String::new(), footer: String::new(), numbers: false,
        blocks: vec![block], outline: vec![] };
    let layouts = std::collections::BTreeMap::from([(2, crate::work_docx::Layout {
        jc: Some("center"), ..Default::default()
    })]);
    apply_word_alignment(&mut page, "doc", "digest", &layouts);
    assert_eq!(page.blocks[0].alignment, Some(PaperAlignment::Center));
    apply_word_alignment(&mut page, "doc", "changed", &layouts);
    assert_eq!(page.blocks[0].alignment, None);
    apply_word_alignment(&mut page, "other", "digest", &layouts);
    assert_eq!(page.blocks[0].alignment, None);
    let right = std::collections::BTreeMap::from([(2, crate::work_docx::Layout {
        jc: Some("right"), ..Default::default()
    })]);
    apply_word_alignment(&mut page, "doc", "digest", &right);
    assert_eq!(page.blocks[0].alignment, Some(PaperAlignment::Right));
    apply_word_alignment(&mut page, "doc", "changed", &right);
    assert_eq!(page.blocks[0].alignment, None);
    page.blocks[0].heading = Some(1);
    apply_word_alignment(&mut page, "doc", "digest", &right);
    assert_eq!(page.blocks[0].alignment, None);
    page.blocks[0].heading = None;
    let justified = std::collections::BTreeMap::from([(2, crate::work_docx::Layout {
        jc: Some("both"), ..Default::default()
    })]);
    apply_word_alignment(&mut page, "doc", "digest", &justified);
    assert_eq!(page.blocks[0].alignment, None);
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn split_paragraph_alignment_survives_repeated_splits_only_for_bound_digest() {
    use musebench_core::work::document_preview::paper::PaperBlock;
    use musebench_core::work::word_layout::{block_id, continuation_id};
    let original = block_id("doc", "digest", 2);
    let first = continuation_id(
        &original,
        "doc",
        "digest",
        "11111111-1111-4111-8111-111111111111",
    )
    .unwrap();
    let second = continuation_id(
        &first,
        "doc",
        "digest",
        "22222222-2222-4222-8222-222222222222",
    )
    .unwrap();
    let block = |id: String, text: &str| PaperBlock {
        source_id: Some(id),
        alignment: None,
        styles: vec![],
        heading: None,
        text: text.into(),
        chart_svg: None,
        image: None,
        source: None,
    };
    let mut page = PaperPage {
        number: 1,
        pages: 1,
        width: 612.,
        height: 792.,
        header: String::new(),
        footer: String::new(),
        numbers: false,
        blocks: vec![
            block(original, "first"),
            block(first, "second"),
            block(second, "third"),
        ],
        outline: vec![],
    };
    let layouts = std::collections::BTreeMap::from([(
        2,
        crate::work_docx::Layout {
            jc: Some("center"),
            ..Default::default()
        },
    )]);
    apply_word_alignment(&mut page, "doc", "digest", &layouts);
    assert!(page
        .blocks
        .iter()
        .all(|b| b.alignment == Some(PaperAlignment::Center)));
    apply_word_alignment(&mut page, "doc", "wrong-digest", &layouts);
    assert!(page.blocks.iter().all(|b| b.alignment.is_none()));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn document_paper_zoom_scales_points_without_changing_heading_target() {
    let mut view = View { target: Some((1, 2)), ..View::default() };
    assert_eq!(view.scale(1600., 800.), 0.5);
    for (percent, pixels) in [(25, 24.), (100, 96.), (300, 288.)] {
        view.zoom = Some(percent);
        assert_eq!(view.scale(1600., 800.) * 72., pixels);
        assert!(view.highlighted(1, 2));
        assert!(!view.highlighted(0, 2));
    }
}
