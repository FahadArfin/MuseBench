use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};
const INSPIRATION: [(&str, &str); 12] = [
    ("Bioluminescence", "Photograph a luminous cyan jellyfish in a midnight ocean."),
    ("Editorial", "Style an editorial portrait in vivid tangerine with oversized sunglasses."),
    ("Architecture", "Design a curved futuristic home in a mossy rainforest."),
    ("Character", "Render a fluffy lavender monster with tiny horns in a pastel studio."),
    ("Alpenglow", "Paint a rose sunrise over glacial peaks as a travel print."),
    ("Exploded view", "Render a cobalt running shoe with each sole layer suspended in air."),
    ("Gold leaf", "Illustrate a graceful white crane with gold leaf on black silk."),
    ("Film still", "Frame a red vintage race car under cherry blossoms on a rainy Tokyo street."),
    ("Food styling", "Photograph a strawberry cream cake on a blush pink set."),
    ("Miniature", "Sculpt a tiny terracotta bookshop filled with plants and books."),
    ("Liquid metal", "Create a luminous iridescent chrome flower against black."),
    ("Paper craft", "Layer cut paper into a bright toucan among mint leaves."),
];

fn art_cell(scene: usize, mode: usize) -> (usize, usize, usize) {
    if scene < 5 { (5, scene, mode) } else { (4, (scene-5)%4, (scene-5)/4) }
}

fn scene_image(atlas: &Arc<Image>, scene: usize, mode: usize) -> impl IntoElement {
    static EXTRA: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    let source = if scene < 5 { atlas } else {
        EXTRA.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("studio-inspiration.png").to_vec())))
    };
    let (cols, x, y) = art_cell(scene, mode);
    img(source.clone()).object_fit(ObjectFit::Fill).absolute()
        .w(relative(cols as f32)).h(relative(3.))
        .left(relative(-(x as f32))).top(relative(-(y as f32)))
}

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
#[path = "ordinary_studio_mesh.rs"]
mod ordinary_studio_mesh;
#[path = "ordinary_studio_video.rs"]
mod video;
#[path = "ordinary_studio_cutout.rs"]
mod cutout;

pub(super) struct Studio {
    mesh: ordinary_studio_mesh::MeshViewer,
    video: video::State,
    cutout: cutout::CutoutState,
    pub open: bool,
    pub mode: usize,
    input: Entity<TextareaState>,
    pub object: Option<usize>,
    scene: usize,
    scale: usize,
    position: usize,
    shots: Vec<(usize, u32)>,
    copy_note: &'static str,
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
            shots: Vec::new(),
            mesh: Default::default(),
            video: Default::default(),
            cutout: cutout::CutoutState::new(),
            copy_note: "",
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
                    prompt = CARDS[0].iter().chain(INSPIRATION.iter()).nth(self.studio.scene).unwrap().1.to_string();
                }
                let position = ["left", "center", "right"][self.studio.position];
                let size = ["small", "medium", "large"][self.studio.scale];
                prompt.push_str(&format!("\nPlace {} in the lower {position} of the image ({size} scale), matching the scene’s light and perspective.",CARDS[2][i].1));
            }
        }

        if self.studio.mode == 1 && !self.studio.shots.is_empty() {
            prompt.push_str("\nStoryboard in playback order");
            for (n, &(shot, secs)) in self.studio.shots.iter().enumerate() {
                prompt.push_str(&format!("\n{}. {secs}s · {}", n + 1, CARDS[1][shot].1));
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
            .h(px(if self.studio.scene < 5 {264.} else {200.}))
            .rounded_lg()
            .overflow_hidden()
            .child(
                scene_image(atlas, self.studio.scene, 0),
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
        controls = controls
            .child(
                Button::new("studio.copy")
                    .label("Copy composed image")
                    .on_activate(
                        false,
                        cx.listener(move |v, _, w, cx| {
                            let config =
                                (v.studio.scene, object, v.studio.scale, v.studio.position);
                            let job = cx
                                .background_executor()
                                .spawn(async move { compose_preview(config) });
                            cx.spawn_in(w, async move |this, cx| {
                                let result = job.await;
                                let _ = this.update_in(cx, |v, w, cx| {
                                    if !w.is_window_active()
                                        || v.section != Section::Work
                                        || !v.studio.open
                                        || v.studio.mode != 0
                                        || v.studio.object != Some(object)
                                        || (
                                            v.studio.scene,
                                            object,
                                            v.studio.scale,
                                            v.studio.position,
                                        ) != config
                                    {
                                        return;
                                    }
                                    v.studio.copy_note = if let Some(png) = result {
                                        cx.write_to_clipboard(ClipboardItem::new_image(
                                            &Image::from_bytes(ImageFormat::Png, png),
                                        ));
                                        "Copied to clipboard"
                                    } else {
                                        "Could not compose preview"
                                    };
                                    cx.notify();
                                });
                            })
                            .detach();
                        }),
                    ),
            )
            .child(self.studio.copy_note);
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
        let motion = cx.theme().motion.duration_normal;
        let mut tabs = div().flex().items_center().gap_1().rounded(px(24.)).bg(cx.theme().muted).p_1();
        for (i, (name, icon)) in [("Images",ShellIcon::ImagePlus), ("Video",ShellIcon::Clapperboard), ("3D objects",ShellIcon::Boxes)].into_iter().enumerate() {
            let mut button = Button::new(("studio.mode", i)).ghost().rounded(px(20.)).h(px(40.))
                .accessibility_label(name).tooltip(name).selected(mode == i)
                .child(gpui_kit::component::Icon::new(icon).size(px(21.))
                    .text_color(if i == mode {cx.theme().primary} else {cx.theme().muted_foreground}));
            if mode == i {
                let label = div().overflow_hidden().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).child(name);
                let width = [56., 48., 84.][i];
                button = if motion.is_zero() {button.child(label)} else {
                    button.child(label.with_animation(("studio.mode.expand", i), Animation::new(motion)
                        .with_easing(|t| 1. - (1. - t).powi(3)), move |el,t| el.w(px(width*t)).opacity(t)))
                };
            }
            tabs = tabs.child(button.on_activate(false, cx.listener(move |v,_,_,cx| {
                v.studio.mode = i;
                cx.notify();
            })));
        }
        let mut grid = div().flex().flex_col().gap_2().w_full().overflow_hidden();
        let mut strip = div().flex().items_center().w_full();
        let visible = if w.viewport_size().width < px(800.) {2.} else if w.viewport_size().width < px(1100.) {3.} else {5.};
        let mut cards = CARDS[mode].to_vec();
        if mode == 0 { cards.extend(INSPIRATION); }
        let mut travel = 0.;
        for (i, (title, brief)) in cards.iter().copied().enumerate() {
            let span = if mode == 0 { [1.16,0.85,1.04,0.91,1.04][i%5] } else {1.};
            let fraction = span / visible;
            travel += fraction;
            let tile = div()
                .relative()
                .w_full()
                .h(px(if mode == 0 { if i < 9 {174.} else {150.} } else {208.}))
                .rounded_xl()
                .overflow_hidden()
                .child(
                    scene_image(atlas, i, mode),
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
            strip = strip.child(
                div().w(relative(fraction)).flex_none().px_1().min_w_0()
                    .id(("studio.card", i))
                    .role(Role::Button)
                    .aria_label(title)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.88))
                    .child(tile)
                    .on_click(cx.listener(move |v, _, w, cx| {
                        v.studio.copy_note = "";
                        if mode == 1 {
                            if v.studio.shots.len() < 12 {
                                v.studio.shots.push((i, 5));
                            }
                        } else if mode == 2 {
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
                                        .chain(INSPIRATION.iter())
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
            if i + 1 == cards.len() || (mode == 0 && i == 8) {
                let distance = (travel - 1.0_f32).max(0.);
                let reverse = i > 8;
                let lane = div().w_full().overflow_hidden();
                if distance > 0.001 && !motion.is_zero() {
                    let shift = strip.relative().with_animation(("studio.drift", mode * 20 + i),
                        Animation::new(Duration::from_secs(90)).repeat(), move |el,t| {
                            let phase = (1. - (t * std::f32::consts::TAU).cos()) / 2.;
                            el.left(relative(-distance * if reverse {1. - phase} else {phase}))
                        });
                    grid = grid.child(lane.child(shift));
                } else {
                    grid = grid.child(lane.child(strip.flex_wrap()));
                }
                strip = div().flex().items_center().w_full();
                travel = 0.;
            }
        }
        let mut board = div().flex().flex_col().gap_1().mt_2();
        if mode == 1 {
            board = board.child(format!(
                "Storyboard · {} of 12 shots · {} seconds",
                self.studio.shots.len(),
                self.studio.shots.iter().map(|(_, t)| t).sum::<u32>()
            ));
            for (i, &(shot, seconds)) in self.studio.shots.iter().enumerate() {
                let mut row = div().flex().items_center().gap_1().flex_wrap().child(
                    div()
                        .flex_1()
                        .child(format!("{:02}    {}", i + 1, CARDS[1][shot].0)),
                );
                for (k, label) in [
                    format!("{seconds}s"),
                    "Earlier".into(),
                    "Later".into(),
                    "Remove".into(),
                ]
                .into_iter()
                .enumerate()
                {
                    row = row.child(
                        Button::new(("studio.shot", 4 * i + k))
                            .label(label)
                            .on_activate(
                                k == 1 && i == 0 || k == 2 && i + 1 == self.studio.shots.len(),
                                cx.listener(move |v, _, _, cx| {
                                    let shots = &mut v.studio.shots;
                                    if shots.get(i) != Some(&(shot, seconds)) {
                                        return;
                                    }
                                    match k {
                                        0 => {
                                            shots[i].1 = match seconds {
                                                5 => 10,
                                                10 => 15,
                                                _ => 5,
                                            }
                                        }
                                        1 if i > 0 => shots.swap(i, i - 1),
                                        2 if i + 1 < shots.len() => shots.swap(i, i + 1),
                                        3 => {
                                            shots.remove(i);
                                        }
                                        _ => {}
                                    }
                                    cx.notify();
                                }),
                            ),
                    );
                }
                board = board.child(row);
            }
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
            .child(div().flex().items_center().flex_wrap().gap_4()
                .child(div().text_size(px(28.)).font_weight(FontWeight::SEMIBOLD).child("Creative Studio"))
                .child(tabs))
            .child(
                div()
                    .id("studio.gallery")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(grid)
                    .child(board)
                    .children((mode == 0).then(|| self.studio_cutout_view(cx)))
                    .children((mode == 1).then(|| video::render(self, atlas, cx)))
                    .children((mode == 2).then(|| ordinary_studio_mesh::view(&self.studio.mesh, cx)))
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

// Render the same atlas regions as the GPUI canvas. Never modify the originals.
fn compose_preview(
    (scene, object, scale, position): (usize, usize, usize, usize),
) -> Option<Vec<u8>> {
    use ::image::{ImageFormat, imageops, load_from_memory};
    let bytes: &[u8] = if scene < 5 {include_bytes!("studio-gallery.png")} else {include_bytes!("studio-inspiration.png")};
    let base = load_from_memory(bytes).ok()?;
    let items = load_from_memory(include_bytes!("studio-objects.png")).ok()?;
    let (cols, x, y) = art_cell(scene, 0);
    let (w, h) = (base.width() / cols as u32, base.height() / 3);
    let mut out = base.crop_imm(x as u32 * w, y as u32 * h, w, h).to_rgba8();
    let cell = items.width() / 5;
    let cut = items.crop_imm(
        object as u32 * cell,
        (items.height() as f32 * 0.45 / 1.9).round() as u32,
        cell,
        (items.height() as f32 / 1.9).round() as u32,
    );
    let size = [0.24, 0.4, 0.58][scale];
    let x = [0.04, (1. - size) * 0.5, 0.96 - size][position];
    let layer = cut.resize_exact(
        (w as f32 * size).round() as u32,
        (h as f32 * size).round() as u32,
        imageops::FilterType::Lanczos3,
    );
    imageops::overlay(
        &mut out,
        &layer,
        (x * w as f32).round() as i64,
        ((0.93 - size) * h as f32).round() as i64,
    );
    let mut bytes = std::io::Cursor::new(Vec::new());
    out.write_to(&mut bytes, ImageFormat::Png).ok()?;
    Some(bytes.into_inner())
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn studio_composes_different_positions() {
    let a = compose_preview((1, 0, 1, 0)).unwrap();
    let b = compose_preview((1, 0, 1, 2)).unwrap();
    assert_ne!(a, b);
    assert!(::image::load_from_memory(&a).is_ok());
}
