use super::*;
use musebench_core::work::creative_edit::controls::layout::{
    BoardChange, Boards, Geometry, Shape, StyleChange, FIELDS,
};
use std::{collections::BTreeSet, rc::Rc};

type Binding = (String, u64, String);
const SHAPES: [(Shape, &str); 7] = [
    (Shape::Rectangle, "rectangle"),
    (Shape::Ellipse, "ellipse"),
    (Shape::Line, "line"),
    (Shape::Diamond, "diamond"),
    (Shape::Hexagon, "hexagon"),
    (Shape::Octagon, "octagon"),
    (Shape::RoundRect, "rounded rectangle"),
];

#[derive(Clone, Copy)]
enum Kind {
    Color,
    FontSize,
    NumberStart,
    Geometry(usize),
}
impl Kind {
    fn label(self) -> &'static str {
        match self {
            Self::Color => "Layer color (#RRGGBB)",
            Self::FontSize => "Font size (1–2000)",
            Self::NumberStart => "First number (1–32767)",
            Self::Geometry(i) => FIELDS[i],
        }
    }
    fn guidance(self) -> &'static str {
        match self {
            Self::Color => "Enter a six-digit hex color such as #7554e8.",
            Self::FontSize => "Enter a font size from 1 to 2000.",
            Self::NumberStart => "Enter a whole number from 1 to 32767.",
            Self::Geometry(0 | 1) => "Enter a position from −100000 to 100000.",
            Self::Geometry(2 | 3) => "Enter a positive dimension up to 32768.",
            Self::Geometry(4) => "Enter a rotation from −360000° to 360000°.",
            Self::Geometry(_) => "Enter an opacity from 0 to 1.",
        }
    }
}
pub(super) struct Field {
    kind: Kind,
    input: Entity<InputState>,
}
impl Field {
    fn change(&self, cx: &App) -> Option<SelectionAction> {
        let raw = self.input.read(cx).value();
        let raw = raw.trim();
        match self.kind {
            Kind::NumberStart => {
                let start = raw.parse::<u32>().ok()?;
                (1..=32767).contains(&start).then_some(SelectionAction::Style(StyleChange::NumberStart(start)))
            }
            Kind::FontSize => {
                let size = raw.parse::<f64>().ok()?;
                (1.0..=2000.0)
                    .contains(&size)
                    .then_some(SelectionAction::Style(StyleChange::Size(size)))
            }
            Kind::Color => {
                let hex = raw.strip_prefix('#').unwrap_or(raw);
                if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return None;
                }
                Some(SelectionAction::Style(StyleChange::Color(
                    u32::from_str_radix(hex, 16).ok()?,
                )))
            }
            Kind::Geometry(field) => {
                let value = raw.parse::<f64>().ok()?;
                Geometry::valid_field(field, value)
                    .then_some(SelectionAction::Property { field, value })
            }
        }
    }
}

fn still_selected(work: &WorkBrowse, binding: &Binding, ids: &[String]) -> bool {
    current(work, binding)
        && work
            .objects
            .as_ref()
            .is_some_and(|panel| panel.alignment.matches(binding) && panel.alignment.ids == ids)
}

fn apply(
    view: &mut OrdinaryStartupView,
    binding: &Binding,
    ids: &[String],
    operation: SelectionAction,
    cx: &mut Context<OrdinaryStartupView>,
) {
    if !still_selected(&view.work, binding, ids) {
        return;
    }
    let command = Action::Selected(SelectedLayers {
        surface: binding.2.clone(),
        ids: ids.to_vec(),
        operation,
    });
    if view
        .work
        .selected
        .as_ref()
        .is_none_or(|(_, _, doc)| !command.permitted(&doc.controls))
    {
        view.work.notice = Some("Choose a different setting for the selected layers.".into());
        cx.notify();
        return;
    }
    view.work.apply_direct(
        view.saved.inputs.work_package(),
        DirectEdit::Manage(command),
        "Layer properties saved",
        cx,
    );
}

pub(super) fn controls(
    boards: &Boards,
    selection: &Selection,
    binding: &Binding,
    ids: &[String],
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut buttons = div().flex().flex_wrap().gap_2();
    for (index, (shape, name)) in SHAPES.into_iter().enumerate() {
        let binding = binding.clone();
        let change = BoardChange::AddShape(shape);
        buttons = buttons.child(
            Button::new(("work.canvas.add-shape", index))
                .label(format!("Add {name}"))
                .on_activate(
                    busy || !boards.permits(&binding.2, &change),
                    cx.listener(move |view, _, _, cx| {
                        if current(&view.work, &binding) {
                            view.work.apply_direct(
                                view.saved.inputs.work_package(),
                                DirectEdit::Manage(Action::Board {
                                    surface: binding.2.clone(),
                                    change: change.clone(),
                                }),
                                "Shape added",
                                cx,
                            );
                        }
                    }),
                ),
        );
    }
    let mut body = div().flex().flex_col().gap_2().child(buttons);
    let selected: BTreeSet<_> = ids.iter().collect();
    let editable: Vec<_> = boards
        .hit_layers
        .iter()
        .filter(|n| !n.locked && selected.contains(&n.id))
        .collect();
    let text = editable.iter().copied().find(|n| n.is_text);
    let Some(first) = editable.first() else {
        return body;
    };
    let ids = Rc::new(ids.to_vec());
    let mut choices = Vec::new();
    if editable.iter().any(|n| n.shape.is_some()) {
        for (kind, name) in SHAPES.into_iter().take(3) {
            choices.push((StyleChange::Shape(kind), format!("Change to {name}")));
        }
    }
    if editable.iter().any(|n| n.shape == Some(Shape::Line)) {
        for dash in StyleChange::DASHES {
            choices.push((StyleChange::StrokeDash(dash), format!("Line style · {dash}")));
        }
    }
    if let Some(text) = text {
        let weight = &text.style["fontWeight"];
        let bold = weight == "bold" || weight.as_f64().is_some_and(|w| w >= 700.);
        let italic = text.style["fontStyle"] == "italic";
        choices.push((
            StyleChange::Bold(!bold),
            if bold { "Remove bold" } else { "Bold" }.into(),
        ));
        choices.push((
            StyleChange::Italic(!italic),
            if italic { "Remove italic" } else { "Italic" }.into(),
        ));
        for font in StyleChange::FONTS {
            choices.push((StyleChange::Font(font), font.into()));
        }
        for (format, label) in [("none", "No numbering"), ("decimal", "Number 1."), ("decimalParen", "Number 1)"), ("decimalBoth", "Number (1)"),
            ("alphaLcPeriod", "Letter a."), ("alphaUcPeriod", "Letter A."),
            ("romanLcPeriod", "Roman i."), ("romanUcPeriod", "Roman I.")] {
            choices.push((StyleChange::Numbering(format), label.into()));
        }
        for align in StyleChange::ALIGNMENTS {
            choices.push((StyleChange::TextAlign(align), format!("Text {align}")));
        }
    }
    if editable.iter().any(|n| n.shape.is_some()) {
        for (kind, name) in SHAPES.into_iter().skip(3) {
            choices.push((StyleChange::Shape(kind), format!("Change to {name}")));
        }
    }
    let mut buttons = div().flex().flex_wrap().gap_2();
    for (index, (change, label)) in choices.into_iter().enumerate() {
        let binding = binding.clone();
        let ids = Rc::clone(&ids);
        buttons = buttons.child(
            Button::new(("work.canvas.style", index))
                .label(label)
                .on_activate(
                    busy || !editable.iter().any(|layer| change.changes(layer)),
                    cx.listener(move |view, _, _, cx| {
                        apply(view, &binding, &ids, SelectionAction::Style(change), cx)
                    }),
                ),
        );
    }
    let mut fields = Vec::new();
    if let Some(painted) = editable.iter().find(|n| n.is_text || n.shape.is_some()) {
        let color = if painted.is_text {
            painted.style["color"].as_str().unwrap_or("#172033")
        } else {
            painted.style["fill"].as_str().unwrap_or("#7554e8")
        };
        fields.push((Kind::Color, "Layer color", color.to_owned(), false));
    }
    if let Some(text) = text {
        let size = text.style["fontSize"].as_f64().unwrap_or(32.);
        fields.push((Kind::FontSize, "Font size", size.to_string(), false));
        if text.style["numbering"]["format"].as_str().is_some_and(|f| f != "none") {
            let start = text.style["numbering"]["start"].as_u64().unwrap_or(1);
            fields.push((Kind::NumberStart, "First number", start.to_string(), false));
        }
    }
    for (i, &name) in FIELDS.iter().enumerate() {
        let value = first.geometry().0[i];
        let mixed = editable.iter().any(|n| n.geometry().0[i] != value);
        fields.push((Kind::Geometry(i), name, value.to_string(), mixed));
    }
    for (kind, name, initial, mixed) in fields {
        let binding = binding.clone();
        let ids = Rc::clone(&ids);
        let id = match kind {
            Kind::Color => "work.canvas.color".to_string(),
            Kind::FontSize => "work.canvas.size".to_string(),
            Kind::NumberStart => "work.canvas.number-start".to_string(),
            Kind::Geometry(_) => format!("work.canvas.geometry.{name}"),
        };
        let label = if mixed {
            format!("{name} · mixed")
        } else {
            format!("{name} · {initial}")
        };
        buttons = buttons.child(
            Button::new(SharedString::from(id))
                .label(label)
                .on_activate(
                    busy,
                    cx.listener(move |view, _, window, cx| {
                        if !still_selected(&view.work, &binding, &ids) {
                            return;
                        }
                        if let Some(panel) = &mut view.work.objects {
                            let input = cx.new(|cx| {
                                InputState::new(window, cx).validate(|value, _| value.len() <= 32)
                            });
                            if !mixed {
                                input.update(cx, |state, cx| {
                                    state.set_value(initial.clone(), window, cx)
                                });
                            }
                            panel.alignment.paint = Some(Field { kind, input });
                            cx.notify();
                        }
                    }),
                ),
        );
    }
    body = body.child(buttons);
    if let Some(field) = selection
        .paint
        .as_ref()
        .filter(|_| selection.matches(binding))
    {
        let name = field.kind.label();
        let binding = binding.clone();
        let input = field.input.clone();
        body = body
            .child(div().child(name))
            .child(Input::new(&field.input).aria_label(name).disabled(busy))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("work.canvas.apply-style")
                            .label("Apply to selection")
                            .on_activate(
                                busy,
                                cx.listener(move |view, _, window, cx| {
                                    if !still_selected(&view.work, &binding, &ids)
                                        || input.update(cx, |state, cx| {
                                            state.marked_text_range(window, cx).is_some()
                                        })
                                    {
                                        return;
                                    }
                                    let Some(field) = view
                                        .work
                                        .objects
                                        .as_ref()
                                        .and_then(|p| p.alignment.paint.as_ref())
                                        .filter(|f| f.input.entity_id() == input.entity_id())
                                    else {
                                        return;
                                    };
                                    let Some(change) = field.change(cx) else {
                                        view.work.notice = Some(field.kind.guidance().into());
                                        cx.notify();
                                        return;
                                    };
                                    apply(view, &binding, &ids, change, cx);
                                }),
                            ),
                    )
                    .child(
                        Button::new("work.canvas.cancel-style")
                            .label("Cancel")
                            .on_activate(
                                busy,
                                cx.listener(|view, _, _, cx| {
                                    if let Some(panel) = &mut view.work.objects {
                                        panel.alignment.paint = None;
                                        cx.notify();
                                    }
                                }),
                            ),
                    ),
            );
    }
    body
}
