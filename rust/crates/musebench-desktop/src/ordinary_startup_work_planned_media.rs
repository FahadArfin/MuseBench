use super::*;
use gpui_kit::component::Disableable;

const IMAGE_TOOLS: &[(&str, &str)] = &[
    ("work.media.planned.mask", "Edit selected area (mask)"),
    ("work.media.planned.remove-background", "Remove background"),
    ("work.media.planned.remove-object", "Remove object"),
    ("work.media.planned.replace-background", "Replace background"),
    ("work.media.planned.outpainting", "Expand image (outpainting)"),
];

const VIDEO_TOOLS: &[(&str, &str)] = &[
    ("work.media.planned.video", "Generate a video clip"),
];

impl WorkBrowse {
    pub(super) fn planned_media_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Option<Stateful<Div>> {
        let (item, revision, document) = self.selected.as_ref()?;
        let (title, tools, status) = match document.kind.as_str() {
            "image" | "design" | "slides" => (
                "More AI image tools",
                IMAGE_TOOLS,
                "These image-editing actions require provider capabilities that are unavailable in this build.",
            ),
            "video" => (
                "AI footage",
                VIDEO_TOOLS,
                "Video generation requires a supported provider.",
            ),
            _ => return None,
        };
        let binding = (item.clone(), *revision);
        let expanded = self.planned_media.as_ref() == Some(&binding);
        let mut panel = div().id("work.media.planned").role(Role::Group)
            .aria_label(title).flex().flex_col().gap_1()
            .child(Button::new("work.media.planned.toggle")
                .label(if expanded { format!("Hide {title} · Coming soon") } else { format!("{title} · Coming soon") })
                .on_activate(false, cx.listener(move |view, _, _, cx| {
                    if view.section != super::super::Section::Work || view.closing
                        || !view.work.selected.as_ref().is_some_and(|(id, rev, _)|
                            id == &binding.0 && *rev == binding.1) { return; }
                    if view.work.planned_media.as_ref() == Some(&binding) {
                        view.work.planned_media = None;
                    } else {
                        view.work.planned_media = Some(binding.clone());
                    }
                    cx.notify();
                })));
        if document.kind == "video" {
            let item = item.clone();
            let revision = *revision;
            panel = panel.child(Button::new("work.media.narration.open")
                .when_some(self.narration_opener.as_ref(), |button, focus| button.track_focus(focus))
                .label("Create voiceover with Windows voice")
                .on_activate(self.busy || self.fenced || self.has_unsaved(), cx.listener(move |view, _, w, cx| {
                    view.open_narration(&item, revision, w, cx);
                })));
        }
        if expanded {
            let mut list = div().flex().flex_wrap().gap_1();
            for (id, label) in tools {
                list = list.child(Button::new(*id).label(format!("{label} · Coming soon")).disabled(true));
            }
            panel = panel.child(div().id("work.media.planned.status").role(Role::Status).text_sm().child(status)).child(list);
        }
        Some(panel)
    }
}
