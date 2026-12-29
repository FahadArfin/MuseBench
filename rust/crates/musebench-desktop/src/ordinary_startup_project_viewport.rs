//! Responsive layout only. Neither the page nor its execution permissions change.
use super::*;
use gpui_kit::component::{Selectable as _, button::ButtonVariants as _};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Width {
    #[default]
    Full,
    Phone,
    Tablet,
}

impl Width {
    fn limit(self) -> Option<f32> {
        match self {
            Self::Full => None,
            Self::Phone => Some(390.),
            Self::Tablet => Some(768.),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Phone => "Phone",
            Self::Tablet => "Tablet",
        }
    }
}

#[derive(Default)]
pub(super) struct Viewport {
    width: Width,
    measured: Option<(f32, f32)>,
}

fn dimensions(width: f32, height: f32) -> Option<(f32, f32)> {
    (width.is_finite() && height.is_finite() && width > 0. && height > 0.)
        .then_some((width, height))
}

impl Viewport {
    fn label(&self) -> String {
        let name = self.width.name();
        match self.measured {
            Some((w, h)) => format!("{name} · {w} × {h} px"),
            None => format!("{name} · Measuring…"),
        }
    }

    pub(super) fn controls(&self, writing: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut row = div().flex().flex_wrap().items_center().gap_1();
        let mut presets = div().flex().items_center().rounded_full().p_1().bg(cx.theme().muted);
        for (width, id, label) in [
            (Width::Full, "ordinary.project.preview.full", "Full width"),
            (Width::Phone, "ordinary.project.preview.width", "Phone width"),
            (Width::Tablet, "ordinary.project.preview.tablet", "Tablet width"),
        ] {
            presets = presets.child(
                Button::new(id).ghost().compact().rounded_full()
                    .label(width.name()).accessibility_label(label).tooltip(label)
                    .selected(self.width == width).on_activate(
                    writing,
                    cx.listener(move |view, _, _, cx| {
                        if view.checkpoints.writing || !view.project_preview.active()
                            || view.project_preview.viewport.width == width {
                            return;
                        }
                        view.project_preview.viewport.width = width;
                        view.project_preview.viewport.measured = None;
                        cx.notify();
                    }),
                ),
            );
        }
        row = row.child(presets);
        let label = self.label();
        // Reserve the same space while measuring to avoid a wrapping feedback loop.
        row.child(
            div()
                .id("ordinary.project.preview.dimensions")
                .role(Role::Group)
                .aria_label(format!("Preview frame in logical pixels, {label}"))
                .w(px(122.)).text_sm().text_color(cx.theme().muted_foreground)
                .child(self.measured.map(|(w,h)| format!("{w:.0} × {h:.0} px")).unwrap_or_default()),
        )
    }

    pub(super) fn frame(&self, generation: u64, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut frame = div().relative().w_full().min_w_0().h_full().min_h_0();
        if let Some(limit) = self.width.limit() {
            frame = frame.max_w(px(limit));
        }
        // Measure the same logical rectangle occupied by the retained WebView2 child.
        // The container may be narrower than a preset or shrink as the toolbar wraps.
        let owner = cx.entity().downgrade();
        let previous = self.measured;
        let width = self.width;
        frame.child(
            canvas(
                move |bounds, window, _| {
                    let size = dimensions(bounds.size.width.into(), bounds.size.height.into());
                    if previous != size {
                        window.on_next_frame(move |_, cx| {
                            let _ = owner.update(cx, |view, cx| {
                                let pane = &mut view.project_preview;
                                if pane.active() && pane.generation == generation
                                    && pane.viewport.width == width && pane.viewport.measured != size
                                {
                                    pane.viewport.measured = size;
                                    cx.notify();
                                }
                            });
                        });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn project_preview_presets_only_cap_the_available_width() {
        assert_eq!(Width::default().limit(), None);
        assert_eq!(Width::Phone.limit(), Some(390.));
        assert_eq!(Width::Tablet.limit(), Some(768.));
    }

    #[::core::prelude::v1::test]
    fn project_preview_reports_the_clamped_frame_instead_of_the_preset() {
        let viewport = Viewport {
            width: Width::Tablet,
            measured: dimensions(346.5, 582.),
        };
        assert_eq!(viewport.label(), "Tablet · 346.5 × 582 px");
        for value in [0., -1., f32::INFINITY, f32::NAN] {
            assert_eq!(dimensions(value, 500.), None);
            assert_eq!(dimensions(500., value), None);
        }
    }
}
