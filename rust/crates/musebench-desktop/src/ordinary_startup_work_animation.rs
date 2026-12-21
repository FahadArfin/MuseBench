use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};
use musebench_core::work::creative_edit::controls::animation::{
    Change, EASINGS, Entry, Index as MotionIndex, Key as MotionKey, Node as MotionNode, PROPERTIES, Page, Pose,
};
#[path = "ordinary_startup_motion_rail.rs"]
mod rail;
#[path = "ordinary_startup_motion_canvas.rs"]
mod motion_canvas;
pub(super) use motion_canvas::canvas_input;
pub(super) struct Form {
    gesture: Option<motion_canvas::Gesture>,
    snap: bool,
    observed: std::sync::Weak<MotionIndex>,
    rail: gpui_kit::ScrollHandle,
    zoom: f32,
    x: Entity<InputState>,
    y: Entity<InputState>,
    text: Entity<TextareaState>,
    selected: Option<String>,
    property: &'static str,
    easing: &'static str,
    seconds: Entity<InputState>,
    duration: Entity<InputState>,
    scene: Option<String>,
    _time_changes: Subscription,
    value: Entity<InputState>,
    fps: Entity<InputState>,
    labels: Entity<TextareaState>,
    values: Entity<TextareaState>,
}
fn field(
    text: &str,
    win: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) -> Entity<InputState> {
    let e = cx.new(|cx| InputState::new(win, cx).validate(|s, _| s.len() <= 24));
    e.update(cx, |v, cx| v.set_value(text.to_owned(), win, cx));
    e
}
impl Form {
    pub(super) fn new(fps: u32, win: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let seconds = field("0", win, cx);
        let time_changes = cx.subscribe_in(&seconds, win, |v, _, event, window, cx| {
            if matches!(event, gpui_kit::component::input::InputEvent::Change) {
                refresh_node_value(v, window, cx);
                cx.notify();
            }
        });
        Self {
            gesture: None,
            snap: true,
            observed: Default::default(),
            rail: gpui_kit::ScrollHandle::new(),
            zoom: 1.,
            x: field("0", win, cx),
            y: field("0", win, cx),
            text: cx.new(|cx| TextareaState::new(win, cx).auto_grow(1, 6)),
            selected: None,
            property: "x",
            easing: "linear",
            seconds,
            duration: field("0", win, cx),
            scene: None,
            _time_changes: time_changes,
            value: field("0", win, cx),
            fps: field(&fps.to_string(), win, cx),
            labels: cx.new(|cx| TextareaState::new(win, cx).auto_grow(1, 5)),
            values: cx.new(|cx| TextareaState::new(win, cx).auto_grow(1, 5)),
        }
    }
    pub(super) fn selection(&self) -> Option<&str> {
        self.selected.as_deref()
    }
    pub(super) fn sync(&mut self, page: &Page, win: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.observed.upgrade().is_some_and(|index| Arc::ptr_eq(&index, &page.index)) { return; }
        self.observed = Arc::downgrade(&page.index);
        self.gesture = None;
        self.fps.update(cx, |i, cx| i.set_value(page.fps.to_string(), win, cx));
        if let Some(row) = page.rows.iter().find(|r| Some(id(r)) == self.selection()) {
            self.select(row, win, cx);
        } else {
            self.selected = None;
        }
    }
    fn time(&self, cx: &Context<OrdinaryStartupView>, max: u32) -> Option<u32> {
        let secs = self.seconds.read(cx).value().trim().parse::<f64>().ok()?;
        let tick = (secs * 1000.).round();
        (0. ..=f64::from(max)).contains(&tick).then_some(tick as u32)
    }
    fn sample(&self, n: &MotionNode, win: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let Some(tick) = self.time(cx, n.duration) else { return; };
        for (field, property) in [(&self.value, self.property), (&self.x, "x"), (&self.y, "y")] {
            if let Some(value) = n.editor_value(property, tick) {
                field.update(cx, |i, cx| i.set_value(value.to_string(), win, cx));
            }
        }
    }
    fn select(&mut self, e: &Entry, win: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        self.gesture = None;
        self.selected = Some(id(e).into());
        let scene = match e {
            Entry::Node(n) => &n.scene,
            Entry::Scene(s) => &s.id,
            Entry::Key(k) => &k.scene,
        };
        if self.scene.as_ref() != Some(scene) {
            self.scene = Some(scene.clone());
            self.rail.set_offset(point(px(0.), px(0.)));
            self.seconds.update(cx, |i, cx| i.set_value("0", win, cx));
        }
        if let Entry::Key(k) = e {
            self.property = PROPERTIES
                .into_iter()
                .find(|p| *p == k.property)
                .unwrap_or("x");
            self.easing = EASINGS
                .into_iter()
                .find(|e| *e == k.easing)
                .unwrap_or("linear");
            self.seconds.update(cx, |s, cx| {
                s.set_value(format!("{}", k.tick as f64 / 1000.), win, cx)
            });
            self.value
                .update(cx, |s, cx| s.set_value(k.value.to_string(), win, cx));
        } else if let Entry::Node(n) = e {
            self.sample(n, win, cx);
            if let Some(text) = &n.text {
                self.text.update(cx, |i, cx| i.set_value(text.clone(), win, cx));
            }
            if let Some(chart) = &n.chart {
                self.labels
                    .update(cx, |i, cx| i.set_value(chart.labels.clone(), win, cx));
                self.values
                    .update(cx, |i, cx| i.set_value(chart.values.clone(), win, cx));
            }
        } else if let Entry::Scene(s) = e {
            if self.time(cx, s.duration).is_none() {
                self.seconds.update(cx, |i, cx| i.set_value((f64::from(s.duration) / 1000.).to_string(), win, cx));
            }
            self.duration.update(cx, |i, cx| {
                i.set_value(format!("{}", s.duration as f64 / 1000.), win, cx)
            });
        }
    }
}
fn refresh_node_value(
    v: &mut OrdinaryStartupView,
    window: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    let Some(f) = v.work.objects.as_ref().and_then(|o| o.animation.as_ref()) else {
        return;
    };
    let Some(page) = v
        .work
        .selected
        .as_ref()
        .and_then(|(_, _, d)| d.controls.animation.as_ref())
    else {
        return;
    };
    let Some(Entry::Node(node)) = page
        .rows
        .iter()
        .find(|r| Some(id(r)) == f.selected.as_deref())
    else {
        return;
    };
    f.sample(node, window, cx);
}
fn id(e: &Entry) -> &str {
    match e {
        Entry::Scene(s) => &s.id,
        Entry::Node(n) => &n.id,
        Entry::Key(k) => &k.id,
    }
}
#[derive(Clone, Copy)]
enum Command {
    Text,
    Position,
    Add(bool),
    Chart,
    Rate,
    Loop,
    Duration,
    Set,
    Preset(&'static str),
    Update,
    Move,
    Delete,
}
fn form(v: &mut OrdinaryStartupView) -> Option<&mut Form> {
    v.work.objects.as_mut()?.animation.as_mut()
}
impl Command {
    fn build(
        self,
        view: &Page,
        f: &Form,
        win: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Change> {
        let numeric =
            |e: &Entity<InputState>, win: &mut Window, cx: &mut Context<OrdinaryStartupView>| {
                if e.update(cx, |s, cx| s.marked_text_range(win, cx).is_some()) {
                    return None;
                }
                e.read(cx)
                    .value()
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
            };
        let tick = |win: &mut Window, cx: &mut Context<OrdinaryStartupView>| {
            let field = if matches!(self, Self::Duration) {
                &f.duration
            } else {
                &f.seconds
            };
            Some((numeric(field, win, cx)? * 1000.).round())
                .filter(|t| (0. ..=120000.).contains(t))
                .map(|t| t as u32)
        };
        if matches!(self, Self::Loop) {
            return Some(Change::Loop(!view.looping));
        }
        if matches!(self, Self::Rate) {
            return Some(Change::Rate(
                numeric(&f.fps, win, cx).filter(|v| v.fract() == 0. && (1. ..=60.).contains(v))?
                    as u32,
            ));
        }
        let chosen = view
            .rows
            .iter()
            .find(|r| Some(id(r)) == f.selected.as_deref())?;
        Some(match (self, chosen) {
            (Self::Text, Entry::Node(n)) if n.text.is_some() => {
                if f.text.update(cx, |s, cx| s.marked_text_range(win, cx).is_some()) { return None; }
                Change::Text { scene: n.scene.clone(), node: n.id.clone(), text: f.text.read(cx).value().to_string() }
            }
            (Self::Position, Entry::Node(n)) => Change::Transform {
                scene: n.scene.clone(), node: n.id.clone(), tick: tick(win, cx)?,
                pose: Pose::Position(numeric(&f.x, win, cx)?, numeric(&f.y, win, cx)?), easing: f.easing.into(),
            },
            (Self::Add(chart), Entry::Scene(s)) => Change::Add {
                scene: s.id.clone(),
                chart,
            },
            (Self::Chart, Entry::Node(n)) => {
                for input in [&f.labels, &f.values] {
                    if input.update(cx, |i, cx| i.marked_text_range(win, cx).is_some()) {
                        return None;
                    }
                }
                Change::Chart {
                    scene: n.scene.clone(),
                    node: n.id.clone(),
                    labels: f.labels.read(cx).value().to_string(),
                    values: f.values.read(cx).value().to_string(),
                }
            }
            (Self::Duration, Entry::Scene(s)) => Change::Duration {
                scene: s.id.clone(),
                ticks: tick(win, cx)?,
            },
            (Self::Set, Entry::Node(n)) => Change::Set {
                scene: n.scene.clone(),
                node: n.id.clone(),
                tick: tick(win, cx)?,
                value: numeric(&f.value, win, cx)?,
                property: f.property.into(),
                easing: f.easing.into(),
            },
            (Self::Preset(preset), Entry::Node(n)) => Change::Preset {
                scene: n.scene.clone(),
                node: n.id.clone(),
                preset: preset.into(),
            },
            (Self::Update, Entry::Key(k)) => Change::Update {
                scene: k.scene.clone(),
                track: k.track.clone(),
                key: k.id.clone(),
                value: numeric(&f.value, win, cx)?,
                easing: f.easing.into(),
            },
            (Self::Move, Entry::Key(k)) => Change::Move {
                scene: k.scene.clone(),
                track: k.track.clone(),
                key: k.id.clone(),
                tick: tick(win, cx)?,
            },
            (Self::Delete, Entry::Key(k)) => Change::Delete {
                scene: k.scene.clone(),
                track: k.track.clone(),
                key: k.id.clone(),
            },
            _ => return None,
        })
    }
}
fn button(
    cmd: Command,
    key: &'static str,
    label: impl Into<SharedString>,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Button {
    Button::new(key).label(label).on_activate(
        busy,
        cx.listener(move |v, _, win, cx| {
            let Some(f) = v.work.objects.as_ref().and_then(|p| p.animation.as_ref()) else {
                return;
            };
            let Some(p) = v
                .work
                .selected
                .as_ref()
                .and_then(|(_, _, d)| d.controls.animation.as_ref())
            else {
                return;
            };
            let Some(edit) = cmd.build(p, f, win, cx).filter(|e| e.permitted(p)) else {
                v.work.notice = Some(match cmd {
                    Command::Move => "Choose a different time within this scene. Each track can have only one keyframe at a time.",
                    Command::Chart => "Enter an equal number of labels and values, and change at least one entry.",
                    Command::Position => "Change X or Y at a valid time in this scene.",
                    Command::Text => "Change the layer text before saving.",
                    _ => "Check the selected value and scene range before saving a change.",
                }.into());
                cx.notify();
                return;
            };
            v.work.apply_direct(
                v.saved.inputs.work_package(),
                DirectEdit::Manage(Action::Animation(edit)),
                "Animation saved",
                cx,
            );
        }),
    )
}
fn easing_controls(f: &Form, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
    let mut easings = div().flex().flex_wrap().gap_2();
    for (i, p) in EASINGS.into_iter().enumerate() {
        easings = easings.child(
            Button::new(("work.anim.easing", i))
                .label(if f.easing == p {
                    format!("✓ {p}")
                } else {
                    p.into()
                })
                .on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        if let Some(f) = form(v) {
                            f.easing = p;
                            cx.notify();
                        }
                    }),
                ),
        );
    }
    easings
}
pub(super) fn render(
    f: &Form,
    page: &Page,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut panel = div().flex().flex_col().gap_2();
    panel = panel.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                Input::new(&f.fps)
                    .aria_label("Motion frame rate")
                    .disabled(busy),
            )
            .child(button(
                Command::Rate,
                "work.anim.rate",
                "Set frame rate",
                busy,
                cx,
            ))
            .child(button(
                Command::Loop,
                "work.anim.loop",
                if page.looping {
                    "Turn loop off"
                } else {
                    "Turn loop on"
                },
                busy,
                cx,
            )),
    );
    panel = panel.child(rail::render(f, page, busy, cx));
    for (i, row) in page.rows.iter().enumerate() {
        let label = match row {
            Entry::Scene(s) => format!("Scene {} · {:.3} s", s.name, s.duration as f64 / 1000.),
            Entry::Node(n) => format!("Select {} animation", n.name),
            Entry::Key(k) => format!(
                "{} keyframe · {:.3} s · {} · {}",
                k.property,
                k.tick as f64 / 1000.,
                k.value,
                k.easing
            ),
        };
        let row = row.clone();
        panel = panel.child(Button::new(("work.anim.item", i)).label(label).on_activate(
            busy,
            cx.listener(move |v, _, win, cx| {
                if let Some(f) = form(v) {
                    f.select(&row, win, cx);
                    cx.notify();
                }
            }),
        ));
    }
    let Some(selected) = page
        .rows
        .iter()
        .find(|e| Some(id(e)) == f.selected.as_deref())
    else {
        return panel;
    };
    panel = panel.child(
        Input::new(if matches!(selected, Entry::Scene(_)) {
            &f.duration
        } else {
            &f.seconds
        })
        .aria_label(if matches!(selected, Entry::Scene(_)) {
            "Scene duration in seconds"
        } else {
            "Keyframe time in seconds"
        })
        .disabled(busy),
    );
    match selected {
        Entry::Scene(s) => panel
            .child(button(
                Command::Duration,
                "work.anim.duration",
                "Set scene duration",
                busy,
                cx,
            ))
            .child(button(
                Command::Add(false),
                "work.anim.add-shape",
                "Add shape to scene",
                busy || !s.can_add,
                cx,
            ))
            .child(button(
                Command::Add(true),
                "work.anim.add-chart",
                "Add chart to scene",
                busy || !s.can_add,
                cx,
            )),
        Entry::Key(k) => panel
            .child(format!(
                "Selected {} value and easing (time stays unchanged)",
                k.property
            ))
            .child(
                Input::new(&f.value)
                    .aria_label("Selected keyframe value")
                    .disabled(busy),
            )
            .child(easing_controls(f, busy, cx))
            .child(button(
                Command::Update,
                "work.anim.update",
                "Update selected keyframe value and easing",
                busy,
                cx,
            ))
            .child(button(
                Command::Move,
                "work.anim.move",
                "Move keyframe to time",
                busy,
                cx,
            ))
            .child(button(
                Command::Delete,
                "work.anim.delete",
                "Delete keyframe",
                busy,
                cx,
            )),
        Entry::Node(n) => {
            if n.text.is_some() {
                panel = panel
                    .child(Textarea::new(&f.text).aria_label("Animated layer text").disabled(busy))
                    .child(button(Command::Text, "work.anim.text", "Save animated text", busy, cx));
            }
            panel = panel
                .child("Layer position at the playhead")
                .child(div().flex().gap_2()
                    .child(Input::new(&f.x).aria_label("Animated X position").disabled(busy))
                    .child(Input::new(&f.y).aria_label("Animated Y position").disabled(busy)))
                .child(button(Command::Position, "work.anim.position", "Keyframe position", busy, cx));
            if n.chart.is_some() {
                panel = panel
                    .child(
                        "Chart labels (comma separated; whitespace and empty labels are preserved)",
                    )
                    .child(
                        Textarea::new(&f.labels)
                            .aria_label("Motion chart labels")
                            .disabled(busy),
                    )
                    .child("Chart values (comma separated; blank cells become zero)")
                    .child(
                        Textarea::new(&f.values)
                            .aria_label("Motion chart values")
                            .disabled(busy),
                    )
                    .child(button(
                        Command::Chart,
                        "work.anim.chart",
                        "Save chart labels and values",
                        busy,
                        cx,
                    ));
            }
            let mut properties = div().flex().flex_wrap().gap_2();
            for (i, p) in PROPERTIES.into_iter().enumerate() {
                properties = properties.child(
                    Button::new(("work.anim.property", i))
                        .label(if f.property == p {
                            format!("✓ {p}")
                        } else {
                            p.into()
                        })
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, window, cx| {
                                if let Some(f) = form(v) {
                                    f.property = p;
                                    refresh_node_value(v, window, cx);
                                    cx.notify();
                                }
                            }),
                        ),
                );
            }
            panel
                .child(properties)
                .child(
                    Input::new(&f.value)
                        .aria_label("Keyframe value")
                        .disabled(busy),
                )
                .child(easing_controls(f, busy, cx))
                .child(button(
                    Command::Set,
                    "work.anim.set",
                    "Add or update keyframe",
                    busy,
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(button(
                            Command::Preset("fade"),
                            "work.anim.fade",
                            "Fade preset",
                            busy,
                            cx,
                        ))
                        .child(button(
                            Command::Preset("slide"),
                            "work.anim.slide",
                            "Slide preset",
                            busy,
                            cx,
                        ))
                        .child(button(
                            Command::Preset("scale"),
                            "work.anim.scale",
                            "Scale preset",
                            busy,
                            cx,
                        )),
                )
        }
    }
}
