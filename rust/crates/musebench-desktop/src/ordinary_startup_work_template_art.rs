use super::*;
use musebench_platform::ordinary_profile::TemplatePreview;
use std::{collections::BTreeMap, sync::LazyLock};
static BUILTINS: LazyLock<BTreeMap<&'static str, Arc<Image>>> = LazyLock::new(|| {
    [
        (
            "creative-poster",
            include_bytes!("../assets/creative-templates/creative-poster.png").as_slice(),
        ),
        (
            "creative-flyer",
            include_bytes!("../assets/creative-templates/creative-flyer.png").as_slice(),
        ),
        (
            "creative-thumbnail",
            include_bytes!("../assets/creative-templates/creative-thumbnail.png").as_slice(),
        ),
        (
            "creative-banner",
            include_bytes!("../assets/creative-templates/creative-banner.png").as_slice(),
        ),
        (
            "creative-social",
            include_bytes!("../assets/creative-templates/creative-social.png").as_slice(),
        ),
        (
            "creative-invitation",
            include_bytes!("../assets/creative-templates/creative-invitation.png").as_slice(),
        ),
        (
            "creative-deck",
            include_bytes!("../assets/creative-templates/creative-deck.png").as_slice(),
        ),
        (
            "creative-report",
            include_bytes!("../assets/creative-templates/creative-report.png").as_slice(),
        ),
        (
            "creative-proposal",
            include_bytes!("../assets/creative-templates/creative-proposal.png").as_slice(),
        ),
        (
            "creative-motion",
            include_bytes!("../assets/creative-templates/creative-motion.png").as_slice(),
        ),
        (
            "creative-image-starter",
            include_bytes!("../assets/creative-templates/creative-image-starter.png").as_slice(),
        ),
        (
            "creative-video-starter",
            include_bytes!("../assets/creative-templates/creative-video-starter.png").as_slice(),
        ),
    ]
    .into_iter()
    .map(|(k, png)| {
        (
            k,
            Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec())),
        )
    })
    .collect()
});

pub(super) enum Thumbnail {
    Image(Arc<Image>),
    Reading(Vec<(String, String)>),
    Video(Vec<usize>),
}
impl Thumbnail {
    fn render(&self) -> Div {
        match self {
            Self::Image(pixel) => div().child(
                img(pixel.clone())
                    .w(px(240.))
                    .h(px(150.))
                    .object_fit(ObjectFit::Contain),
            ),
            Self::Reading(blocks) => {
                let mut paper = div()
                    .flex()
                    .flex_col()
                    .w(px(180.))
                    .h(px(150.))
                    .overflow_hidden()
                    .bg(rgb(0xffffff))
                    .text_color(rgb(0x252525))
                    .p(px(10.));
                for (t, line) in blocks {
                    let mut b = div()
                        .text_size(px(if t == "heading" { 8. } else { 6. }))
                        .child(line.clone());
                    if t == "heading" {
                        b = b.font_weight(FontWeight::BOLD);
                    }
                    paper = paper.child(b);
                }
                paper
            }
            Self::Video(tracks) => {
                let mut mini = div()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap_1()
                    .w(px(240.))
                    .h(px(150.))
                    .p_6()
                    .bg(rgb(0x202735))
                    .text_color(rgb(0xe5d4b3))
                    .child("▶");
                for &n in tracks {
                    mini = mini.child(
                        div()
                            .h(px(8.))
                            .w(px(80. * ((25 + 15 * n).min(95) as f32) / 100.))
                            .bg(rgb(0x8b9b7c)),
                    );
                }
                mini
            }
        }
    }
}
impl Gallery {
    pub(super) fn add_thumbnail(
        &self,
        card: Div,
        i: usize,
        row: &Row,
        busy: bool,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        if row.builtin {
            if let Some(image) = BUILTINS.get(row.id.as_str()) {
                return card.child(Thumbnail::Image(image.clone()).render());
            }
        }
        if let Some((id, t)) = &self.preview {
            if id == &row.id {
                return card.child(t.render());
            }
        }
        let id = row.id.clone();
        card.child(
            Button::new(("work.templates.preview", i))
                .label(format!("Preview {}", row.title))
                .on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        let pkg = v.saved.inputs.work_package();
                        v.work.preview_template(id.clone(), pkg, cx);
                    }),
                ),
        )
    }
}
impl WorkBrowse {
    fn preview_template(
        &mut self,
        id: String,
        pkg: WorkPackage,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced {
            return;
        }
        let Some(review) = self.templates.as_ref().and_then(|g| g.review.clone()) else {
            return;
        };
        let owner = self.owner.clone();
        let gen = self.generation;
        let active = Arc::new(AtomicBool::new(true));
        self.media_active = Some(active.clone());
        self.busy = true;
        self.notice = None;
        cx.notify();
        let which = id.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || active.load(Ordering::Acquire);
            // A cancelled preview must not wait indefinitely behind another
            // owner operation. The existing completion offers retry guidance.
            let guard = owner.try_lock().map_err(|_| WorkSaveError::Rejected)?;
            guard
                .as_ref()
                .ok_or(WorkSaveError::Rejected)?
                .preview_work_template(&pkg, &review, &which, current, |s, b| {
                    crate::work_document_export::template_preview(s, b, &current)
                        .map_err(|_| WorkSaveError::Compatibility)
                })
        });
        cx.spawn(async move|v,cx|{let result=task.await;let _=v.update(cx,|v,cx|{let w=&mut v.work;if gen!=w.generation{return;}w.busy=false;w.media_active=None;
            if let Some(g)=&mut w.templates{match result{Ok(preview)=>g.preview=Some((id,match preview{TemplatePreview::Raster(png)=>Thumbnail::Image(Arc::new(Image::from_bytes(ImageFormat::Png,png))),TemplatePreview::Reading(b)=>Thumbnail::Reading(b),TemplatePreview::Video(t)=>Thumbnail::Video(t)})),Err(_)=>w.notice=Some("This template or its managed artwork could not be verified. Reopen the gallery to refresh it.".into())}}
            cx.notify();
        });}).detach();
    }
}
