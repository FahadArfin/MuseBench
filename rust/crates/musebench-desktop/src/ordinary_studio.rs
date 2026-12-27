use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};
const INSPIRATION: [(&str, &str); 24] = [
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
    ("Poolside", "Frame an orange swim ring and its shadow from above a turquoise pool."),
    ("Cobalt", "Style a portrait with sculptural white hair and cobalt eyeliner."),
    ("Citrus", "Backlight a fresh orange slice in extreme macro."),
    ("Museum", "Photograph a pink concrete museum at golden hour."),
    ("Embroidery", "Embroider a blue whale on natural linen."),
    ("Espresso", "Light a black lacquer espresso machine against lemon yellow."),
    ("Sailing", "Photograph a sailboat between emerald cliffs from above."),
    ("Glow", "Illuminate a night forest with amber mushrooms."),
    ("Ink", "Capture pink ink suspended in crystal blue water."),
    ("Clay", "Sculpt a little green frog with a red umbrella in clay."),
    ("Risograph", "Print bold lemon wildflowers in two inks on textured paper."),
    ("Orbit", "Frame a red-suited astronaut under a giant dusty rose moon."),
];

fn art_cell(scene: usize, mode: usize) -> (usize, usize, usize) {
    if scene < 5 { (5, scene, mode) } else { (4, (scene-5)%4, ((scene-5)/4)%3) }
}

fn scene_image(atlas: &Arc<Image>, scene: usize, mode: usize) -> impl IntoElement {
    static EXTRA: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    static EDITORIAL: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    let source = if scene < 5 { atlas } else if scene >= 17 {
        EDITORIAL.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("studio-editorial.png").to_vec())))
    } else {
        EXTRA.get_or_init(|| Arc::new(Image::from_bytes(ImageFormat::Png, include_bytes!("studio-inspiration.png").to_vec())))
    };
    let (cols, x, y) = art_cell(scene, mode);
    img(source.clone()).object_fit(ObjectFit::Fill).absolute()
        .w(relative(cols as f32)).h(relative(3.))
        .left(relative(-(x as f32))).top(relative(-(y as f32)))
}

const CARDS: [&[(&str, &str)]; 3] = [
    &[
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
    &[
        ("Pipeline", "Track inside a sunlit turquoise wave."),
        ("After hours", "Follow a red rally car through neon rain."),
        ("Above the lake", "Fly over the ridge toward a glacier lake."),
        ("Felt fox", "Animate a felt fox leaping through a mossy forest."),
        ("Silk", "Capture crimson silk billowing in slow motion."),
        ("Abyss", "Follow a glowing jellyfish through violet water."),
        ("Crema", "Film milk swirling into espresso in macro."),
        ("Mercury", "Transform a chrome sphere into a metallic flower."),
    ],
    &[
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
    inputs: [Entity<TextareaState>; 3],
    selected_scene: Option<usize>,
    rotation: usize,
    pause_previews: bool,
    pub object: Option<usize>,
    tools: bool,
    props: bool,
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
            tools: false,
            props: false,
            scene: 1,
            scale: 1,
            position: 2,
            shots: Vec::new(),
            mesh: Default::default(),
            video: Default::default(),
            cutout: cutout::CutoutState::new(),
            copy_note: "",
            selected_scene: None,
            rotation: 0,
            pause_previews: false,
            inputs: std::array::from_fn(|i| cx.new(|cx| {
                TextareaState::new(w, cx)
                    .auto_grow(2, 5)
                    .placeholder(["Describe an image…", "Describe a camera move…", "Describe a 3D model…"][i])
            })),
        }
    }
}
// Reserve a two-column feature and two rows of smaller squares without
// cropping atlas cells. Portrait templates stay together on the next row.
fn image_order(rotation: usize) -> Vec<usize> {
    let squares = (0..INSPIRATION.len()).map(|n| 5 + (n + rotation % INSPIRATION.len()) % INSPIRATION.len());
    squares.clone().take(7).chain(0..5).chain(squares.skip(7)).collect()
}

impl OrdinaryStartupView {
    fn studio_pick(&mut self, mode: usize, props: bool, i: usize, brief: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        if self.studio.mode != mode || (mode == 2 && self.studio.props != props) { return; }
        self.studio.copy_note = "";
        match mode {
            1 => {
                if !self.studio.video.can_append(self.studio.shots.len()) { return; }
                self.studio.shots.push((i, 4));
                self.studio.video.select(self.studio.shots.len()-1);
            }
            2 if props => {
                self.studio.props = false;
                self.studio.object = Some(i);
                self.studio.mode = 0;
            }
            2 => {
                self.studio.mesh.open_example(i);
                self.studio.tools = true;
            }
            _ => {
                self.studio.scene = i;
                self.studio.selected_scene = Some(i);
                self.studio.inputs[0].update(cx, |field, cx| {
                    let old = field.value();
                    let sample = CARDS[0].iter().chain(INSPIRATION.iter())
                        .any(|(_, sample)| *sample == old.as_ref());
                    if !sample && old.lines().any(|line| line == brief) { return; }
                    let value = if old.trim().is_empty() || sample {
                        brief.to_owned()
                    } else {
                        format!("{old}\n{brief}")
                    };
                    field.set_value(value, w, cx);
                });
                self.studio.inputs[0].read(cx).focus_handle(cx).focus(w, cx);
            }
        }
        cx.notify();
    }

    fn studio_brief(&self, cx: &App) -> String {
        let mut prompt = self.studio.inputs[self.studio.mode].read(cx).value().to_string();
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

        if self.studio.mode == 2 && !self.studio.props {
            if let Some(i) = self.studio.mesh.example() {
                let object = ordinary_studio_mesh::EXAMPLES[i].1;
                prompt = format!("Model a {object} in 3D.\n{prompt}");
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
                                v.studio.copy_note = "";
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
        let motion = if cx.reduce_motion() { Duration::ZERO } else { cx.theme().motion.duration_normal };
        let mut tabs = div().flex().items_center().gap_1().rounded(px(24.)).bg(cx.theme().muted).p_1();
        for (i, (name, icon)) in [("Images",ShellIcon::ImagePlus), ("Video",ShellIcon::Clapperboard), ("3D modeling",ShellIcon::Boxes)].into_iter().enumerate() {
            let mut button = Button::new(("studio.mode", i)).ghost().rounded(px(20.)).h(px(40.))
                .accessibility_label(name).tooltip(name).selected(mode == i)
                .child(gpui_kit::component::Icon::new(icon).size(px(21.))
                    .text_color(if i == mode {cx.theme().primary} else {cx.theme().muted_foreground}));
            if mode == i {
                let label = div().overflow_hidden().whitespace_nowrap().font_weight(FontWeight::SEMIBOLD).child(name);
                let width = [56., 48., 98.][i];
                button = if motion.is_zero() {button.child(label)} else {
                    button.child(label.with_animation(("studio.mode.expand", i), Animation::new(motion)
                        .with_easing(|t| 1. - (1. - t).powi(3)), move |el,t| el.w(px(width*t)).opacity(t)))
                };
            }
            tabs = tabs.child(button.on_activate(false, cx.listener(move |v,_,_,cx| {
                if v.studio.mode != i || v.studio.props {
                    v.studio.mode = i; v.studio.props = false; v.studio.tools = false;
                }
                cx.notify();
            })));
        }
        let props = mode == 2 && self.studio.props;
        let modeling = mode == 2 && !props;
        let width = f32::from(w.viewport_size().width);
        let visible = if width < 800. { 2. } else if width < 1100. { 3. }
            else if mode == 1 { 4. } else if mode == 2 { 3. } else { 5. };
        let feature = mode == 0 && visible == 5. && !self.studio.tools && self.studio.object.is_none();
        let mut cards = if modeling { ordinary_studio_mesh::EXAMPLES.to_vec() } else { CARDS[mode].to_vec() };
        if mode == 0 { cards.extend(INSPIRATION); }
        let order = if mode == 0 { image_order(self.studio.rotation) } else { (0..cards.len()).collect() };
        let mut grid = div().flex().flex_wrap().w_full();
        let mut highlights = div().w(relative(0.6)).flex_none().flex().flex_wrap().min_w_0();
        let playing = !self.studio.pause_previews && !motion.is_zero() && w.is_window_active();
        let accent = cx.theme().primary;
        let ring = cx.theme().ring;
        for (slot, i) in order.into_iter().enumerate() {
            let (title, brief) = cards[i];
            let wide = feature && slot == 0;
            let inset = feature && (1..7).contains(&slot);
            let ratio = if mode == 1 { 4./3. } else if modeling || (mode == 0 && i >= 5) { 1. } else { 1.26 };
            let mut tile = div().relative().w_full().aspect_ratio(1. / ratio)
                .rounded(px(if wide {24.} else {16.})).overflow_hidden().bg(cx.theme().muted);
            if mode == 1 {
                tile = tile.child(video::preview(i, playing, w, cx));
            } else if modeling {
                tile = tile.child(ordinary_studio_mesh::thumbnail(i));
            } else {
                tile = tile.child(scene_image(atlas, i, mode));
            }
            let selected = match mode {
                0 => self.studio.selected_scene == Some(i),
                1 => self.studio.shots.iter().any(|(clip,_)| *clip == i),
                _ if props => self.studio.object == Some(i),
                _ => self.studio.mesh.example() == Some(i),
            };
            let caption = div().absolute().bottom(px(if wide {16.} else {9.})).left(px(if wide {16.} else {9.}))
                .flex().items_center().gap_1().px_2().py_1().rounded(px(12.)).bg(rgba(0x08101acc))
                .text_color(rgb(0xffffff)).text_size(px(if wide {16.} else {12.})).font_weight(FontWeight::MEDIUM)
                .when(mode != 0, |label| label.child(gpui_kit::component::Icon::new(
                    if mode == 1 {ShellIcon::Play} else {ShellIcon::Boxes}).size(px(13.))))
                .child(title);
            tile = tile.child(caption);
            if selected {
                tile = tile.child(div().absolute().top(px(9.)).right(px(9.)).size(px(24.))
                    .rounded_full().bg(accent).text_color(cx.theme().primary_foreground)
                    .flex().items_center().justify_center()
                    .child(gpui_kit::component::Icon::new(ShellIcon::Check).size(px(15.))));
            }
            let label = match mode {
                1 if self.studio.shots.len() >= 12 => format!("{title}, storyboard full"),
                1 => format!("Add {title} to storyboard"),
                2 if props => format!("Place {title} in image"),
                2 => format!("Inspect {title} wireframe"),
                _ => format!("Use {title} prompt"),
            };
            let card = div().w(relative(if wide {0.4} else if inset {1./3.} else {1./visible}))
                .flex_none().p_1().min_w_0().id(("studio.card", mode * 100 + i))
                .role(Role::Button).aria_label(label).focusable().tab_stop(true)
                .rounded(px(19.)).cursor_pointer().hover(move |s| s.bg(accent.opacity(0.30)))
                .focus_visible(move |s| s.bg(ring)).child(tile)
                .on_key_down(cx.listener(move |v,e: &KeyDownEvent,w,cx| {
                    if matches!(e.keystroke.key.as_str(), "enter"|"space") {
                        cx.stop_propagation();
                        v.studio_pick(mode,props,i,brief,w,cx);
                    }
                }))
                .on_click(cx.listener(move |v,_,w,cx| v.studio_pick(mode,props,i,brief,w,cx)));
            if inset {
                highlights = highlights.child(card);
                if slot == 6 { grid = grid.child(std::mem::replace(&mut highlights, div())); }
            } else {
                grid = grid.child(card);
            }
        }
        let gallery = if motion.is_zero() { grid.into_any_element() } else {
            grid.with_animation(("studio.reveal", mode * 100 + self.studio.rotation + props as usize * 32),
                Animation::new(motion).with_easing(|t| 1. - (1. - t).powi(3)),
                |el, t| el.opacity(0.64 + 0.36 * t)).into_any_element()
        };
        let mut header = div().flex().items_center().flex_wrap().gap_3()
            .child(div().text_size(px(26.)).font_weight(FontWeight::SEMIBOLD).child("Creative Studio"))
            .child(tabs).child(div().flex_1());
        if mode == 0 {
            header = header.child(Button::new("studio.remix").ghost().rounded_full()
                .icon(ShellIcon::RefreshCw).tooltip("Shuffle inspiration").accessibility_label("Shuffle inspiration")
                .on_activate(false,cx.listener(|v,_,_,cx| {
                    v.studio.rotation = (v.studio.rotation + 7) % INSPIRATION.len();
                    cx.notify();
                })));
        } else if mode == 1 && !motion.is_zero() {
            let label = if self.studio.pause_previews {"Play previews"} else {"Pause previews"};
            header = header.child(Button::new("studio.play").ghost().rounded_full()
                .icon(if self.studio.pause_previews {ShellIcon::Play} else {ShellIcon::Pause})
                .tooltip(label).accessibility_label(label).on_activate(false,cx.listener(|v,_,_,cx| {
                    v.studio.pause_previews = !v.studio.pause_previews;
                    cx.notify();
                })));
        }
        let mut actions = div().flex().items_center().gap_2().flex_wrap();
        if mode == 0 {
            actions = actions.child(
                Button::new("studio.object")
                    .ghost()
                    .icon(ShellIcon::Boxes)
                    .tooltip("Place an object").accessibility_label("Place an object").rounded_full()
                    .on_activate(
                        false,
                        cx.listener(|v, _, _, cx| {
                            v.studio.mode = 2; v.studio.props = true; v.studio.tools = false;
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
                        .icon(ShellIcon::FolderOpen).accessibility_label("Choose in Work").rounded_full()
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
        if mode == 0 || modeling {
            let label = if modeling { "Model viewer" } else { "Cutout" };
            actions = actions.child(Button::new("studio.options").ghost().rounded_full()
                .label(label).selected(self.studio.tools)
                .on_activate(false, cx.listener(|v, _, _, cx| {
                    v.studio.tools = !v.studio.tools;
                    cx.notify();
                })));
        }
        if props {
            actions = actions.child(Button::new("studio.return").ghost().rounded_full()
                .icon(ShellIcon::ArrowLeft).label("Back to image")
                .on_activate(false,cx.listener(|v,_,_,cx| {
                    v.studio.mode = 0;
                    v.studio.props = false;
                    cx.notify();
                })));
        }
        let blocked = self.busy()
            || self.navigation.reviewing_navigation()
            || !self.navigation.request.read(cx).value().is_empty();
        let handoff = cx.listener(|v: &mut Self, _, w, cx| {
            let prompt = v.studio_brief(cx);
            if prompt.trim().is_empty() {
                v.studio.inputs[v.studio.mode].read(cx).focus_handle(cx).focus(w, cx);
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
        if !props { actions = actions.child(div().flex_1()).child(
            Button::new("studio.continue")
                .primary()
                .icon(ShellIcon::ArrowUp).rounded_full().w(px(36.)).h(px(36.)).px_0()
                .accessibility_label("Continue in chat").tooltip(if blocked { "Finish your open draft" } else { "Continue in chat" })
                .on_activate(blocked, handoff),
        ); }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap_4()
            .p_5()
            .child(header)
            .child(
                div()
                    .id(("studio.gallery",mode * 100 + props as usize * 50 + self.studio.tools as usize * 24 + self.studio.rotation))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children((mode == 0 && self.studio.tools).then(|| self.studio_cutout_view(cx)))
                    .children((modeling && self.studio.tools).then(|| ordinary_studio_mesh::view(&self.studio.mesh, cx)))
                    .children(props.then(|| div().px_1().pb_2().child("Place in image")))
                    .children(if mode == 0 {
                        self.studio
                            .object
                            .map(|object| self.placement(atlas, object, cx))
                    } else {
                        None
                    })
                    .child(gallery),
            )
            .children((mode == 1 && !self.studio.shots.is_empty()).then(|| video::render(self,w,cx)))
            .child(
                div()
                    .self_center()
                    .w_full()
                    .max_w(px(800.))
                    .border_1().border_color(cx.theme().border)
                    .bg(cx.theme().muted)
                    .rounded(px(20.))
                    .p_3()
                    .children((!props).then(||
                        Textarea::new(&self.studio.inputs[mode])
                            .appearance(false)
                            .bordered(false)
                            .aria_label("Creative brief")
                    ))
                    .child(actions),
            )
    }
}

// Render the same atlas regions as the GPUI canvas. Never modify the originals.
fn compose_preview(
    (scene, object, scale, position): (usize, usize, usize, usize),
) -> Option<Vec<u8>> {
    use ::image::{ImageFormat, imageops, load_from_memory};
    let bytes: &[u8] = if scene < 5 {include_bytes!("studio-gallery.png")} else if scene < 17 {include_bytes!("studio-inspiration.png")} else {include_bytes!("studio-editorial.png")};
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

#[cfg(test)]
#[::core::prelude::v1::test]
fn studio_features_each_scene_once_and_preserves_posters() {
    let count = CARDS[0].len() + INSPIRATION.len();
    for rotation in 0..INSPIRATION.len() {
        let mut order = image_order(rotation);
        assert_eq!(&order[7..12], &[0,1,2,3,4]);
        assert_eq!(order[0], rotation+5);
        order.sort_unstable();
        assert_eq!(order, (0..count).collect::<Vec<_>>());
    }
}
