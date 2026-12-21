use super::*;
use musebench_core::work::document_create::BlankKind;

// All six buttons share one decoded image. Each window clips a single
// square of the 3 × 2 atlas, independent of the current screen scale.
fn tile_art(kind: BlankKind) -> Div {
    static SHEET: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    let sheet = SHEET.get_or_init(|| Arc::new(Image::from_bytes(
        ImageFormat::Png, include_bytes!("../assets/work/tiles.png").to_vec(),
    )));
    let (column, row) = match kind {
        BlankKind::Document => (0., 0.),
        BlankKind::Slides => (1., 0.),
        BlankKind::Image => (2., 0.),
        BlankKind::Design => (0., 1.),
        BlankKind::Motion => (1., 1.),
        BlankKind::Video => (2., 1.),
    };
    let size = 62.;
    div().relative().flex_none().size(px(size)).rounded(px(14.)).overflow_hidden()
        .child(img(sheet.clone()).absolute().left(px(-column * size)).top(px(-row * size))
            .w(px(3. * size)).h(px(2. * size)).object_fit(ObjectFit::Fill))
}

fn tile_copy(kind: BlankKind) -> (&'static str, &'static str) {
    match kind {
        BlankKind::Document => ("Document", "Draft a report or brief"),
        BlankKind::Slides => ("Presentation", "Build a pitch or slide deck"),
        BlankKind::Image => ("Image", "Start with a blank canvas"),
        BlankKind::Design => ("Design", "Lay out a poster or graphic"),
        BlankKind::Motion => ("Motion", "Animate a sequence"),
        BlankKind::Video => ("Video", "Edit a video timeline"),
    }
}

impl WorkBrowse {
    pub(super) fn home_tiles(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut grid = div().w_full().flex().flex_wrap().gap_2();
        for (index, kind) in BlankKind::ALL.into_iter().enumerate() {
            let (title, detail) = tile_copy(kind);
            let card = div().w_full().min_w_0().flex().flex_col().items_center().gap_2()
                .child(tile_art(kind))
                .child(div().text_sm().font_weight(FontWeight::MEDIUM)
                    .text_color(cx.theme().foreground).child(title));
            grid = grid.child(div().flex_basis(px(110.)).flex_grow_1().min_w_0()
                .rounded(px(14.)).bg(cx.theme().muted.opacity(0.38))
                .child(Button::new(("startup.work.new", index)).ghost().w_full().h(px(110.))
                .rounded(px(14.)).p_1()
                .accessibility_label(format!("New {}", kind.noun())).tooltip(detail).child(card)
                .on_activate(self.busy || self.fenced,
                    cx.listener(move |view, _, w, cx| view.work.start_new(kind, w, cx)))));
        }
        grid
    }

    pub(super) fn home_actions(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let expanded = self.show_home_tools;
        div().flex().flex_wrap().items_center().gap_2()
            .child(Button::new("work.home.tools").ghost().toggled(expanded)
                .icon(WorkIcon::Upload).label("Import & export")
                .on_activate(self.library_transfer_open(), cx.listener(move |view, _, _, cx| {
                    if view.work.library_transfer_open() {return;}
                    view.work.show_home_tools = !expanded;
                    cx.notify();
                })))
            .child(Button::new("work.templates.open").ghost().outline()
                .icon(WorkIcon::Sparkles).label("Templates").accessibility_label("Creative templates")
                .on_activate(self.busy || self.fenced, cx.listener(|view, _, w, cx| view.work.start_templates(w, cx))))
    }

    pub(super) fn home_tools(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut imports = div().flex().flex_wrap().items_center().gap_2()
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Office files"));
        for (id, label, kind) in [
            ("startup.work.import.docx", "Import Word (.docx)", media::OfficeKind::Word),
            ("startup.work.import.xlsx", "Import Excel (.xlsx)", media::OfficeKind::Workbook),
            ("startup.work.import.pptx", "Import PowerPoint (.pptx)", media::OfficeKind::PowerPoint),
        ] {
            imports = imports.child(Button::new(id).ghost().icon(WorkIcon::Upload).label(label)
                .on_activate(self.busy || self.fenced,
                    cx.listener(move |view, _, w, cx| view.pick_office_work(kind, w, cx))));
        }
        let management = div().flex().flex_wrap().items_center().gap_2()
            .child(Button::new("startup.work.jobs").ghost().icon(WorkIcon::ListChecks).label("Saved jobs")
                .on_activate(self.busy || self.fenced || !self.query_ready || self.has_unsaved(),
                    cx.listener(|view, _, _, cx| view.work.request(Request::Jobs, cx))))
            .child(Button::new("work.business.open").ghost().icon(WorkIcon::BookOpen).label("Team templates and samples")
                .on_activate(self.busy || self.fenced, cx.listener(|view, _, w, cx| {
                    view.work.business = Some(business::Panel::new(w, cx)); cx.notify();
                })))
            .child(Button::new("startup.work.import.project").ghost().icon(WorkIcon::Upload).label("Import Work project")
                .on_activate(self.busy || self.fenced, cx.listener(|view, _, w, cx| view.pick_portable_work(w, cx))));
        div().rounded_xl().border_1().border_color(cx.theme().border).p_3()
            .flex().flex_col().gap_2().child(imports).child(management)
    }
}
