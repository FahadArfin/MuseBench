use super::*;
#[path = "ordinary_startup_work_photo.rs"]
mod photo;
#[path = "ordinary_startup_work_layout_recovery.rs"]
mod recovery;
use musebench_core::work::creative_edit::controls::{
    Layer,
    image_adjustments::{FIELDS as IMAGE_FIELDS, Settings as ImageSettings},
    layout::{BoardChange, Boards, FIELDS, Geometry},
};

#[derive(Clone)]
enum Target {
    Curve { surface: String, id: String, point: usize },
    Layer {
        surface: String,
        id: String,
    },
    Board {
        surface: String,
        original: [f64; 2],
        locked_aspect: bool,
    },
    BoardProperty(String, BoardField),
    Image {
        surface: String,
        id: String,
        settings: ImageSettings,
    },
}
#[derive(Clone, Copy)]
enum BoardField {
    Name,
    Background,
    SafeArea,
}
impl BoardField {
    fn change(self, text: &str) -> Option<BoardChange> {
        Some(match self {
            Self::Name => BoardChange::Rename(if text.is_empty() {
                "Artboard".into()
            } else {
                text.into()
            }),
            Self::Background => BoardChange::Background(text.to_ascii_lowercase()),
            Self::SafeArea => BoardChange::SafeArea(text.parse().ok()?),
        })
    }
}
pub(super) struct Draft {
    pub(super) review: bool,
    token: Arc<()>,
    photo: Option<photo::Editor>,
    recovery: Option<recovery::Recovery>,
    target: Target,
    inputs: Vec<Entity<InputState>>,
    labels: &'static [&'static str],
}
impl Draft {
    fn open(
        target: Target,
        values: &[f64],
        labels: &'static [&'static str],
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Self {
        let inputs = values
            .iter()
            .map(|v| {
                let state = cx.new(|cx| {
                    InputState::new(window, cx).validate(|s, _| {
                        s.len() <= 32
                            && s.bytes().all(|b| {
                                b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E')
                            })
                    })
                });
                state.update(cx, |i, cx| i.set_value(v.to_string(), window, cx));
                state
            })
            .collect();
        Self {
            review: false,
            token: Arc::new(()),
            photo: None,
            recovery: None,
            target,
            inputs,
            labels,
        }
    }
    pub(super) fn render(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let title = match &self.target {
            Target::Curve { .. } => "Curve point",
            Target::Layer { .. } => "Object geometry",
            Target::Board { .. } => "Artboard dimensions",
            Target::BoardProperty(_, _) => "Artboard settings",
            Target::Image { .. } => "Image adjustments",
        };
        let mut form = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().text_lg().child(title));
        form = form.child(self.recovery_controls(busy, cx));
        let blocked = !self.editing();
        if let Some(editor) = &self.photo {
            form = form.child(editor.render(self, busy || self.review || blocked, cx));
        }
        for (label, input) in self.labels.iter().zip(&self.inputs) {
            form = form.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().child(*label))
                    .child(
                        Input::new(input)
                            .aria_label(format!("{title} {label}"))
                            .disabled(busy || blocked),
                    ),
            );
        }
        if let Target::Board { locked_aspect, .. } = &self.target {
            let token=self.token.clone();
            form = form.child(
                Button::new("startup.work.artboard.lock-aspect")
                    .label(if *locked_aspect {
                        "Unlock aspect ratio"
                    } else {
                        "Lock aspect ratio"
                    })
                    .on_activate(
                        busy || self.review || blocked,
                        cx.listener(move |this, _, _, cx| {
                            if this.work.busy || this.work.fenced || this.work.objects.as_ref().and_then(|p|p.layout.as_ref()).is_none_or(|d|!d.editing() || !Arc::ptr_eq(&d.token,&token)) {return;}
                            if let Some(Draft {
                                target: Target::Board { locked_aspect, .. },
                                ..
                            }) = this.work.objects.as_mut().and_then(|p| p.layout.as_mut())
                            {
                                *locked_aspect = !*locked_aspect;
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        if let Target::Image { settings, .. } = &self.target
        {
            let mut choices = div().flex().flex_wrap().gap_2();
            for (n, label) in [
                if settings.flip_x {
                    "Unflip horizontal"
                } else {
                    "Flip horizontal"
                },
                if settings.flip_y {
                    "Unflip vertical"
                } else {
                    "Flip vertical"
                },
                if settings.cover {
                    "Fit image"
                } else {
                    "Fill image"
                },
                "No image mask",
                "Ellipse image mask",
                "Rounded image mask",
            ]
            .into_iter()
            .enumerate()
            {
                let token=self.token.clone();
                choices = choices.child(
                    Button::new(("startup.work.image.choice", n))
                        .label(label)
                        .on_activate(
                            busy || self.review || blocked,
                            cx.listener(move |this, _, _, cx| {
                                if this.work.busy || this.work.fenced {return;}
                                if let Some(d) =
                                    this.work.objects.as_mut().and_then(|p| p.layout.as_mut()).filter(|d|d.editing() && Arc::ptr_eq(&d.token,&token))
                                {
                                    if let Target::Image { settings, .. } = &mut d.target {
                                        match n {
                                            0 => settings.flip_x = !settings.flip_x,
                                            1 => settings.flip_y = !settings.flip_y,
                                            2 => settings.cover = !settings.cover,
                                            _ => settings.mask = (n - 3) as u8,
                                        };
                                    }
                                }
                                photo::refresh(this, cx);
                                cx.notify();
                            }),
                        ),
                );
            }
            form = form
                .child(format!(
                    "Current draft: {} · {} mask · horizontal flip {} · vertical flip {}",
                    if settings.cover { "Fill" } else { "Fit" },
                    ["none", "ellipse", "rounded"][settings.mask as usize],
                    settings.flip_x,
                    settings.flip_y
                ))
                .child(choices);
            let token=self.token.clone();
            form = form.child(
                Button::new("startup.work.image.reset")
                    .label("Reset image adjustments")
                    .on_activate(
                        busy || self.review || blocked,
                        cx.listener(move |this, _, w, cx| {
                            if this.work.objects.as_ref().and_then(|p|p.layout.as_ref()).is_some_and(|d|Arc::ptr_eq(&d.token,&token)){photo::reset(this,w,cx);}
                        }),
                    ),
            );
        }
        let apply_token=self.token.clone();
        let cancel_token=self.token.clone();
        form.child(div().flex().gap_2()
            .child(Button::new("startup.work.layout.apply").label("Apply changes").on_activate(busy||self.review||blocked||photo::waiting(self, cx),cx.listener(move |this,_,window,cx|{
                if this.work.busy || this.work.fenced { return; }
                let Some(draft)=this.work.objects.as_ref().and_then(|p|p.layout.as_ref()) else{return;};
                if !Arc::ptr_eq(&draft.token,&apply_token) || !draft.editing() || draft.review || photo::waiting(draft, cx) { return; }
                let mut values=Vec::new();
                for input in &draft.inputs{
                    if input.update(cx,|i,cx|i.marked_text_range(window,cx).is_some()){return;}
                    let s=input.read(cx).value();
                    if matches!(draft.target,Target::BoardProperty(..)){continue;}
                    let Some(n)=s.parse::<f64>().ok().filter(|n|n.is_finite())else{
                        this.work.notice=Some("Enter a finite number for each field.".into());cx.notify();return;
                    };values.push(n);
                }
                let action=match &draft.target{
                    Target::Curve{surface,id,point}=>Action::CurvePoint {
                        surface:surface.clone(),id:id.clone(),point:*point,x:values[0],y:values[1]
                    },
                    Target::Layer{surface,id}=>Action::Geometry{surface:surface.clone(),id:id.clone(),values:Geometry(values.try_into().unwrap())},
                    Target::Image{surface,id,settings}=>{
                        let mut settings=settings.clone();settings.numbers=values.try_into().unwrap();
                        Action::Image{surface:surface.clone(),id:id.clone(),change:photo::change(draft,settings)}
                    }
                    Target::BoardProperty(surface,field)=>{
                        let text=draft.inputs[0].read(cx).value();
                        let Some(change)=field.change(&text) else {
                            this.work.notice=Some("Enter a numeric safe margin.".into());cx.notify();return;
                        };
                        Action::Board{surface:surface.clone(),change}
                    }
                    Target::Board{surface,original,locked_aspect}=>{
                        if *locked_aspect {
                            match (values[0]!=original[0],values[1]!=original[1]) {
                                (true,false)=>values[1]=(values[0]*original[1]/original[0]).round(),
                                (false,true)=>values[0]=(values[1]*original[0]/original[1]).round(),
                                (true,true) if (values[0]*original[1]/original[0]).round()!=values[1] && (values[1]*original[0]/original[1]).round()!=values[0] => {
                                    this.work.notice=Some("Change one dimension or unlock the aspect ratio.".into());cx.notify();return;
                                }
                                _=>{}
                            }
                        }
                        if values.iter().any(|v|v.fract()!=0.||!(1.0..=16384.0).contains(v)){
                            this.work.notice=Some("Use whole artboard dimensions from 1 to 16,384.".into());cx.notify();return;
                        }
                        Action::Board{surface:surface.clone(),change:BoardChange::Resize(values[0] as u32,values[1] as u32)}
                    }
                };
                if this.work.selected.as_ref().is_none_or(|(_,_,d)|!action.permitted(&d.controls)){
                    this.work.notice=Some(if matches!(draft.target,Target::BoardProperty(_,BoardField::Background)){"Use a six-digit hex color such as #127ba4 or transparent."}else if matches!(draft.target,Target::BoardProperty(_,BoardField::SafeArea)){"Use a margin between zero and half the shorter artboard dimension."}else if matches!(draft.target,Target::Curve{..}){"Enter different X and Y coordinates between 0 and 1."}else if matches!(draft.target,Target::Image{..}){"Keep the crop inside the original image, brightness between -1 and 1, and contrast/saturation between 0 and 2."}else{"Enter a change within the supported dimensions, position, rotation and opacity limits."}.into());cx.notify();return;
                }
                let label=if draft.photo.is_some(){"Image layer saved"}else{"Layout saved"};
                let p=this.work.objects.as_mut().unwrap();p.saving_layout=p.layout.take();
                this.work.apply_direct(this.saved.inputs.work_package(),DirectEdit::Manage(action),label,cx);
                // A synchronous admission rejection must not strand the form
                // in saving_layout. No write started, so restore its exact draft.
                if !this.work.busy {
                    if let Some(panel) = &mut this.work.objects {
                        panel.layout = panel.saving_layout.take();
                    }
                    this.work.notice = Some("Finish other Work drafts before applying this layout.".into());
                    cx.notify();
                }
            })))
            .child(Button::new("startup.work.layout.cancel").label(if self.recovery.is_some() {"Discard layout draft"} else {"Cancel"}).on_activate(busy || blocked,cx.listener(move |this,_,window,cx|{
                if this.work.objects.as_ref().and_then(|p|p.layout.as_ref()).is_some_and(|d|Arc::ptr_eq(&d.token,&cancel_token)){recovery::cancel(this,window,cx);}
            }))))
    }
}
pub(super) fn image_button(
    layer: &Layer,
    settings: &ImageSettings,
    binding: (String,u64),
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Button {
    let target = Target::Image {
        surface: layer.surface.clone(),
        id: layer.id.clone(),
        settings: settings.clone(),
    };
    let numbers = settings.numbers;
    Button::new("startup.work.image.adjustments")
        .label("Edit image crop and appearance")
        .on_activate(
            busy,
            cx.listener(move |this, _, w, cx| {
                if this.work.busy || this.work.fenced || this.work.has_unsaved() { return; }
                if this.work.selected.as_ref().is_none_or(|(id,rev,_)|id!=&binding.0 || *rev!=binding.1){return;}
                if let Some(p) = &mut this.work.objects {
                    let mut draft=Draft::open(target.clone(), &numbers, &IMAGE_FIELDS, w, cx);
                    draft.begin_recovery(&binding,cx);
                    p.layout=Some(draft);
                }
                recovery::check(this,w,cx);
                cx.notify();
            }),
        )
}
pub(super) fn geometry_button(
    layer: &Layer,
    geometry: &Geometry,
    binding: (String,u64),
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Button {
    let target = Target::Layer {
        surface: layer.surface.clone(),
        id: layer.id.clone(),
    };
    let values = geometry.0;
    Button::new("startup.work.layout.geometry")
        .label("Edit object geometry")
        .on_activate(
            busy,
            cx.listener(move |this, _, window, cx| {
                if this.work.busy || this.work.fenced || this.work.has_unsaved() { return; }
                if this.work.selected.as_ref().is_none_or(|(id,rev,_)|id!=&binding.0 || *rev!=binding.1){return;}
                if let Some(p) = &mut this.work.objects {
                    let mut draft = Draft::open(target.clone(), &values, &FIELDS, window, cx);
                    draft.begin_recovery(&binding,cx);
                    p.layout = Some(draft);
                }
                recovery::check(this,window,cx);
                cx.notify();
            }),
        )
}
pub(super) fn boards(boards: &Boards, binding: (String,u64), busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
    let mut panel = div().flex().flex_col().gap_2();
    let mut rows = div().flex().flex_wrap().gap_2();
    let mut actions = vec![
        (BoardChange::Add, "Add artboard".to_string()),
        (BoardChange::Duplicate, "Duplicate variation".into()),
        (BoardChange::Remove, "Delete artboard".into()),
    ];
    actions.push((
        BoardChange::Background("transparent".into()),
        "Transparent background".into(),
    ));
    for (label, width, height) in [
        ("Landscape", 1200, 800),
        ("Portrait", 800, 1200),
        ("Square", 1080, 1080),
        ("A4 at 96 dpi", 794, 1123),
        ("Social banner", 1500, 500),
    ] {
        actions.push((
            BoardChange::Resize(width, height),
            format!("Artboard preset · {label}"),
        ));
    }
    for (id, name) in &boards.choices {
        let current = id == &boards.active;
        if current {
            panel = panel.child(
                div()
                    .id("startup.work.artboard.active")
                    .role(Role::Group)
                    .aria_label(name.clone())
                    .child(name.clone()),
            );
        } else {
            actions.push((BoardChange::Select(id.clone()), format!("Select {name}")));
        }
    }
    for (i, (change, label)) in actions.into_iter().enumerate() {
        let permitted = boards.permits(&boards.active, &change);
        let surface = boards.active.clone();
        rows = rows.child(
            Button::new(("startup.work.artboard.action", i))
                .label(label)
                .on_activate(
                    busy || !permitted,
                    cx.listener(move |this, _, _, cx| {
                        this.work.apply_direct(
                            this.saved.inputs.work_package(),
                            DirectEdit::Manage(Action::Board {
                                surface: surface.clone(),
                                change: change.clone(),
                            }),
                            "Artboard saved",
                            cx,
                        );
                    }),
                ),
        );
    }
    let surface = boards.active.clone();
    let active_name = boards
        .choices
        .iter()
        .find(|(id, _)| id == &boards.active)
        .map(|(_, name)| name.as_str())
        .unwrap_or("Artboard");
    for (index, (field, label, initial)) in [
        (BoardField::Name, "Name", active_name.to_owned()),
        (
            BoardField::Background,
            "Background color",
            boards.background.clone(),
        ),
        (
            BoardField::SafeArea,
            "Safe margin",
            boards
                .safe_area
                .filter(|v| *v > 0.)
                .unwrap_or(24.)
                .to_string(),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let id = surface.clone();
        let binding=binding.clone();
        rows = rows.child(
            Button::new(("startup.work.artboard.property", index))
                .label(format!("Edit artboard {}", label.to_lowercase()))
                .on_activate(
                    busy,
                    cx.listener(move |this, _, window, cx| {
                        if this.work.busy || this.work.fenced || this.work.has_unsaved() { return; }
                        if this.work.selected.as_ref().is_none_or(|(id,rev,_)|id!=&binding.0 || *rev!=binding.1){return;}
                        if let Some(p) = &mut this.work.objects {
                            let value = cx.new(|cx| {
                                InputState::new(window, cx)
                                    .validate(|s, _| s.encode_utf16().count() <= 240)
                            });
                            value.update(cx, |v, cx| v.set_value(initial.clone(), window, cx));
                            let mut draft = Draft {
                                review: false,
                                token: Arc::new(()),
                                photo: None,
                                recovery: None,
                                target: Target::BoardProperty(id.clone(), field),
                                inputs: vec![value],
                                labels: match field {
                                    BoardField::Name => &["Name"],
                                    BoardField::Background => &["Background color"],
                                    BoardField::SafeArea => &["Safe margin"],
                                },
                            };
                            draft.begin_recovery(&binding,cx);
                            p.layout=Some(draft);
                        }
                        recovery::check(this,window,cx);
                        cx.notify();
                    }),
                ),
        );
    }
    let dims = [boards.width, boards.height];
    panel.child(
        rows.child(
            Button::new("startup.work.artboard.dimensions")
                .label("Resize artboard")
                .on_activate(
                    busy,
                    cx.listener(move |this, _, window, cx| {
                        if this.work.busy || this.work.fenced || this.work.has_unsaved() { return; }
                        if this.work.selected.as_ref().is_none_or(|(id,rev,_)|id!=&binding.0 || *rev!=binding.1){return;}
                        if let Some(p) = &mut this.work.objects {
                            let mut draft = Draft::open(
                                Target::Board {
                                    surface: surface.clone(),
                                    original: dims,
                                    locked_aspect: false,
                                },
                                &dims,
                                &["Width", "Height"],
                                window,
                                cx,
                            );
                            draft.begin_recovery(&binding,cx);
                            p.layout=Some(draft);
                        }
                        recovery::check(this,window,cx);
                        cx.notify();
                    }),
                ),
        ),
    )
}

/// Keyboard-focusable point controls share the layout draft, recovery and save flow.
pub(super) fn curve_buttons(
    layer: &Layer, points: &[(f64,f64)], binding: (String,u64), busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut row = div().flex().flex_wrap().gap_2();
    for (point, &(x,y)) in points.iter().enumerate() {
        let target = Target::Curve {surface:layer.surface.clone(),id:layer.id.clone(),point};
        let binding = binding.clone();
        let label = if point == 0 { "Start".to_owned() } else if point % 3 == 0 {
            format!("Segment {} end",point/3)
        } else {
            format!("Segment {} control {}",point/3+1,(point-1)%3+1)
        };
        row = row.child(Button::new(("startup.work.curve.point",point))
            .label(format!("{label} · {x:.3}, {y:.3}"))
            .on_activate(busy,cx.listener(move |this,_,window,cx| {
                if this.work.busy || this.work.fenced || this.work.has_unsaved() { return; }
                if this.work.selected.as_ref().is_none_or(|(id,rev,_)|id!=&binding.0 || *rev!=binding.1){return;}
                if let Some(panel)=&mut this.work.objects {
                    let mut draft=Draft::open(target.clone(),&[x,y],&["X (0–1)","Y (0–1)"],window,cx);
                    draft.begin_recovery(&binding,cx);
                    panel.layout=Some(draft);
                }
                recovery::check(this,window,cx);
                cx.notify();
            })));
    }
    row
}
