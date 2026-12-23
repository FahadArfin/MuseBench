use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};
const CARDS: [[(&str, &str); 5]; 3] = [
    [
        (
            "Botanical poster",
            "Design a botanical print with a scarlet poppy and vintage typography.",
        ),
        (
            "Interiors",
            "Create a sunlit miniature apartment on a pastel pink backdrop.",
        ),
        (
            "Illustration",
            "Paint a whimsical astronaut cat in gouache.",
        ),
        (
            "Portrait",
            "Create a natural studio portrait with soft daylight and neutral knitwear.",
        ),
        (
            "Product photo",
            "Photograph a perfume bottle on a lavender studio set.",
        ),
    ],
    [
        (
            "Surf film",
            "Storyboard a low tracking shot through a curling ocean wave.",
        ),
        (
            "Neon drive",
            "Plan a cinematic night drive through rain and neon reflections.",
        ),
        (
            "Travel",
            "Storyboard a sunset hike with a sweeping mountain reveal.",
        ),
        (
            "Stop motion",
            "Plan a stop-motion short about a handmade fox in a forest.",
        ),
        (
            "Fashion",
            "Direct a fashion film with flowing crimson fabric and slow camera movement.",
        ),
    ],
    [
        ("Robot", "a miniature retro toy robot"),
        ("Sky island", "a grassy floating island"),
        ("Lounge chair", "a sculpted cream lounge chair"),
        ("Sneaker", "a red athletic sneaker"),
        ("Cottage", "a stylized woodland cottage"),
    ],
];
pub(super) struct Studio {
    pub open: bool,
    pub mode: usize,
    input: Entity<TextareaState>,
    pub object: Option<usize>,
    scene: usize,
    scale: usize,
    position: usize,
}
impl Studio {
    pub fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        Self {
            open: false,
            mode: 0,
            object: None,
            scene: 1,
            scale: 1,
            position: 2,
            input: cx.new(|cx| {
                TextareaState::new(w, cx)
                    .auto_grow(2, 5)
                    .placeholder("Describe what you want to create…")
            }),
        }
    }
}
impl OrdinaryStartupView {
    fn studio_brief(&self, cx: &App) -> String {
        let mut prompt = self.studio.input.read(cx).value().to_string();
        if self.studio.mode == 0 {
            if let Some(i) = self.studio.object {
                if prompt.trim().is_empty() {
                    prompt = CARDS[0][self.studio.scene].1.to_string();
                }
                let position = ["left", "center", "right"][self.studio.position];
                let size = ["small", "medium", "large"][self.studio.scale];
                prompt.push_str(&format!("\nPlace {} in the lower {position} of the image ({size} scale), matching the scene’s light and perspective.",CARDS[2][i].1));
            }
        }

        prompt
    }
    fn placement(&self, atlas: &Arc<Image>, object: usize, cx: &mut Context<Self>) -> Div {
        static OBJECTS: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
        let art = OBJECTS.get_or_init(|| {
            Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!("studio-objects.png").to_vec(),
            ))
        });
        let size = [0.24, 0.4, 0.58][self.studio.scale];
        let horizontal = [0.04, (1. - size) * 0.5, 0.96 - size][self.studio.position];
        let canvas = div()
            .relative()
            .w(px(200.))
            .h(px(264.))
            .rounded_lg()
            .overflow_hidden()
            .child(
                img(atlas.clone())
                    .object_fit(ObjectFit::Fill)
                    .absolute()
                    .w(relative(5.))
                    .h(relative(3.))
                    .left(relative(-(self.studio.scene as f32)))
                    .top(px(0.)),
            )
            .child(
                div()
                    .absolute()
                    .left(relative(horizontal))
                    .bottom(relative(0.07))
                    .w(relative(size))
                    .h(relative(size))
                    .overflow_hidden()
                    .child(
                        img(art.clone())
                            .absolute()
                            .w(relative(5.))
                            .h(relative(1.9))
                            .top(relative(-0.45))
                            .left(relative(-(object as f32)))
                            .object_fit(ObjectFit::Fill),
                    ),
            );
        let mut controls = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Placement preview"),
            )
            .child(CARDS[2][object].0);
        for (row, labels) in [["Left", "Center", "Right"], ["Small", "Medium", "Large"]]
            .into_iter()
            .enumerate()
        {
            let mut buttons = div().flex().flex_wrap().gap_1();
            for (i, label) in labels.into_iter().enumerate() {
                buttons = buttons.child(
                    Button::new(("studio.placement", row * 3 + i))
                        .label(label)
                        .selected(if row == 0 {
                            self.studio.position == i
                        } else {
                            self.studio.scale == i
                        })
                        .on_activate(
                            false,
                            cx.listener(move |v, _, _, cx| {
                                if row == 0 {
                                    v.studio.position = i;
                                } else {
                                    v.studio.scale = i;
                                }
                                cx.notify();
                            }),
                        ),
                );
            }
            controls = controls.child(buttons);
        }
        div()
            .flex()
            .flex_wrap()
            .gap_4()
            .items_center()
            .mt_3()
            .child(canvas)
            .child(controls)
    }

    pub(super) fn studio_view(&self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        static ART: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
        let atlas = ART.get_or_init(|| {
            Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!("studio-gallery.png").to_vec(),
            ))
        });
        let mode = self.studio.mode;
        let mut tabs = div().flex().items_center().gap_2();
        for (i, name) in ["Images", "Video", "3D objects"].into_iter().enumerate() {
            tabs = tabs.child(
                Button::new(("studio.mode", i))
                    .ghost()
                    .label(name)
                    .selected(mode == i)
                    .on_activate(
                        false,
                        cx.listener(move |v, _, _, cx| {
                            v.studio.mode = i;
                            cx.notify();
                        }),
                    ),
            );
        }
        let mut grid = div().flex().flex_wrap().gap_2().w_full();
        let cols = if w.viewport_size().width < px(800.) {
            2.
        } else if w.viewport_size().width < px(1100.) {
            3.
        } else {
            5.
        };
        for (i, (title, brief)) in CARDS[mode].iter().copied().enumerate() {
            let tile = div()
                .relative()
                .w_full()
                .aspect_ratio(0.76)
                .rounded_xl()
                .overflow_hidden()
                .child(
                    img(atlas.clone())
                        .object_fit(ObjectFit::Fill)
                        .absolute()
                        .w(relative(5.))
                        .h(relative(3.))
                        .left(relative(-(i as f32)))
                        .top(relative(-(mode as f32))),
                )
                .child(
                    div()
                        .absolute()
                        .bottom(px(9.))
                        .left(px(8.))
                        .px_2()
                        .py_1()
                        .rounded_lg()
                        .bg(rgba(0x121421bb))
                        .text_color(rgb(0xffffff))
                        .text_size(px(13.))
                        .child(title),
                );
            grid = grid.child(
                div()
                    .w(relative(0.94 / cols))
                    .flex_grow(1.)
                    .min_w_0()
                    .id(("studio.card", i))
                    .role(Role::Button)
                    .aria_label(title)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.88))
                    .child(tile)
                    .on_click(cx.listener(move |v, _, w, cx| {
                        if mode == 2 {
                            v.studio.object = Some(i);
                            v.studio.mode = 0;
                        } else {
                            if mode == 0 {
                                v.studio.scene = i;
                            }
                            v.studio.input.update(cx, |field, cx| {
                                let old = field.value();
                                let value = if old.trim().is_empty()
                                    || CARDS
                                        .iter()
                                        .flatten()
                                        .any(|(_, sample)| *sample == old.as_ref())
                                {
                                    brief.to_owned()
                                } else {
                                    format!("{old}\n{brief}")
                                };
                                field.set_value(value, w, cx);
                            });
                        }
                        v.studio.input.read(cx).focus_handle(cx).focus(w, cx);
                        cx.notify();
                    })),
            );
        }
        let mut actions = div().flex().items_center().gap_2().flex_wrap();
        if mode == 0 {
            actions = actions.child(
                Button::new("studio.object")
                    .ghost()
                    .icon(ShellIcon::Boxes)
                    .label("Add object")
                    .on_activate(
                        false,
                        cx.listener(|v, _, _, cx| {
                            v.studio.mode = 2;
                            cx.notify();
                        }),
                    ),
            );
            if let Some(i) = self.studio.object {
                actions = actions.child(
                    Button::new("studio.clear")
                        .label(format!("{}  ×", CARDS[2][i].0))
                        .on_activate(
                            false,
                            cx.listener(|v, _, _, cx| {
                                v.studio.object = None;
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        if mode == 0 {
            if let Some(target) = self.studio_image_target() {
                actions = actions.child(
                    Button::new("studio.review")
                        .label("Review image job")
                        .on_activate(
                            self.busy(),
                            cx.listener(move |v, _, w, cx| {
                                let text = v.studio_brief(cx);
                                v.studio_review_image(&target, text, w, cx);
                            }),
                        ),
                );
            } else {
                actions = actions.child(
                    Button::new("studio.source")
                        .ghost()
                        .label("Choose in Work")
                        .tooltip("Open an image or design, then return to Studio")
                        .on_activate(
                            self.busy(),
                            cx.listener(|v, _, _, cx| {
                                v.studio.open = false;
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        let blocked = self.busy()
            || self.navigation.reviewing_navigation()
            || !self.navigation.request.read(cx).value().is_empty();
        let handoff = cx.listener(|v: &mut Self, _, w, cx| {
            let prompt = v.studio_brief(cx);
            if prompt.trim().is_empty() {
                v.studio.input.read(cx).focus_handle(cx).focus(w, cx);
                return;
            }
            if !v.navigation.request.read(cx).value().is_empty()
                || v.navigation.reviewing_navigation()
                || !v.navigate_local_section(Section::Code, w, cx)
            {
                return;
            }
            let kind = ["Image", "Video", "3D object"][v.studio.mode];
            v.navigation.request.update(cx, |f, cx| {
                f.set_value(format!("{kind} brief\n{}", prompt.trim()), w, cx)
            });
            v.welcome_open = true;
            v.personal_product = false;
            v.studio.open = false;
            v.navigation.request.read(cx).focus_handle(cx).focus(w, cx);
            cx.notify();
        });
        actions = actions.child(div().flex_1()).child(
            Button::new("studio.continue")
                .primary()
                .label(if blocked {
                    "Finish your open draft"
                } else {
                    "Continue in chat"
                })
                .on_activate(blocked, handoff),
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_5()
            .child(
                div()
                    .text_size(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Creative Studio"),
            )
            .child(tabs)
            .child(
                div()
                    .id("studio.gallery")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().mb_3().text_color(cx.theme().muted_foreground).child(
                        [
                            "Choose a starting point",
                            "Start a storyboard",
                            "Choose an object for your image",
                        ][mode],
                    ))
                    .child(grid)
                    .children(if mode == 0 {
                        self.studio
                            .object
                            .map(|object| self.placement(atlas, object, cx))
                    } else {
                        None
                    }),
            )
            .child(
                div()
                    .self_center()
                    .w_full()
                    .max_w(px(760.))
                    .bg(cx.theme().muted)
                    .rounded(px(20.))
                    .p_3()
                    .child(
                        Textarea::new(&self.studio.input)
                            .appearance(false)
                            .bordered(false)
                            .aria_label("Creative brief"),
                    )
                    .child(actions),
            )
    }
}
