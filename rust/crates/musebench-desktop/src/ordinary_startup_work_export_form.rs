use super::*;
use gpui_kit::component::input::{Input, InputState};
use musebench_core::work::{
    artboard_settings::{Boards, Options},
    creative_edit::controls::layout::Boards as Issued,
};
const FIELDS: [(&str, &str, &str); 7] = [
    ("Width (pixels)", "Original width", ""),
    ("Height (pixels)", "Original height", ""),
    ("JPEG and WebP quality (%)", "10–100", "90"),
    ("JPEG background color", "#RRGGBB", "#ffffff"),
    ("PDF resolution (DPI)", "36–1200", "144"),
    ("PDF bleed (pixels)", "0–2048", "0"),
    ("PDF print margin (pixels)", "0–2048", "0"),
];
pub(crate) struct ArtboardForm {
    inputs: Vec<Entity<InputState>>,
    expanded: bool,
    which: usize,
    choices: Vec<(String, String)>,
    all_pdf: bool,
    transparent: bool,
    crop_marks: bool,
}
impl ArtboardForm {
    pub(crate) fn open(
        boards: Option<&Issued>,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Self {
        let visible = if boards.is_some() {
            &FIELDS[..]
        } else {
            &FIELDS[..2]
        };
        let inputs = visible
            .iter()
            .map(|(_, placeholder, v)| {
                let field = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(*placeholder)
                        .validate(|s, _| s.len() <= 16)
                });
                if !v.is_empty() {
                    field.update(cx, |i, cx| i.set_value(*v, window, cx));
                }
                field
            })
            .collect();
        Self {
            inputs,
            expanded: false,
            which: boards
                .and_then(|b| b.choices.iter().position(|(id, _)| *id == b.active))
                .unwrap_or(0),
            choices: boards.map(|b| b.choices.clone()).unwrap_or_default(),
            all_pdf: false,
            transparent: false,
            crop_marks: false,
        }
    }
    pub(crate) fn read(
        &self,
        pdf: bool,
        jpeg: bool,
        quality: bool,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<Options, &'static str> {
        for input in &self.inputs {
            if input.update(cx, |i, cx| i.marked_text_range(window, cx).is_some()) {
                return Err("Finish the current text entry before exporting");
            }
        }
        let field = |i: usize| self.inputs[i].read(cx).value().to_string();
        let source = if self.choices.is_empty() {
            Boards::Active
        } else if pdf && self.all_pdf {
            Boards::All
        } else {
            Boards::One(
                self.choices
                    .get(self.which)
                    .ok_or("Select a saved artboard")?
                    .0
                    .clone(),
            )
        };
        let dimension = |s: String| {
            if s.trim().is_empty() {
                Ok(None)
            } else {
                s.trim()
                    .parse::<u32>()
                    .ok()
                    .filter(|&n| n > 0 && n <= 12000)
                    .map(Some)
                    .ok_or("Choose a whole pixel dimension between 1 and 12000")
            }
        };
        let mut o = Options {
            boards: source,
            ..Options::default()
        };
        if !(pdf && self.all_pdf) {
            o.width = dimension(field(0))?;
            o.height = dimension(field(1))?;
        }
        if quality {
            o.quality = field(2)
                .trim()
                .parse()
                .map_err(|_| "Enter a quality between 10 and 100")?;
        }
        if jpeg {
            o.background = field(3).trim().to_owned();
        }
        if pdf && !self.choices.is_empty() {
            o.dpi = field(4)
                .trim()
                .parse()
                .map_err(|_| "Enter a PDF resolution between 36 and 1200")?;
            o.bleed = field(5)
                .trim()
                .parse()
                .map_err(|_| "Enter a PDF bleed between 0 and 2048")?;
            o.margin = field(6)
                .trim()
                .parse()
                .map_err(|_| "Enter a PDF margin between 0 and 2048")?;
            o.crop_marks = self.crop_marks;
        } else {
            o.transparent = self.transparent;
        }
        Ok(o)
    }
    pub(crate) fn render(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut p = div().flex().flex_col().gap_2().child(
            Button::new("startup.work.artboard.settings")
                .label(if self.expanded {
                    "Hide export settings"
                } else {
                    "Export settings"
                })
                .on_activate(
                    busy,
                    cx.listener(|this, _, _, cx| {
                        if let Some(f) = &mut this.work.artboard_form {
                            f.expanded = !f.expanded;
                            cx.notify();
                        }
                    }),
                ),
        );
        if !self.expanded {
            return p;
        }
        if self.choices.is_empty() {
            for (field, label) in self
                .inputs
                .iter()
                .zip(["Slide PDF width (pixels)", "Slide PDF height (pixels)"])
            {
                p = p.child(
                    div()
                        .flex()
                        .flex_col()
                        .child(label)
                        .child(Input::new(field).aria_label(label).disabled(busy)),
                );
            }
            return p;
        }
        if let Some((_, name)) = self.choices.get(self.which) {
            let title = format!(
                "Artboard {} of {} · {name}",
                self.which + 1,
                self.choices.len()
            );
            p = p.child(
                div()
                    .id("startup.work.export.surface")
                    .role(Role::Group)
                    .aria_label(title.clone())
                    .child(title),
            );
        }
        let mut navigation = div().flex().flex_wrap().gap_2();
        for (next, label, blocked) in [
            (false, "Previous artboard", self.which == 0),
            (true, "Next artboard", self.which + 1 >= self.choices.len()),
        ] {
            navigation = navigation.child(
                Button::new(("startup.work.export.surface.step", usize::from(next)))
                    .label(label)
                    .on_activate(
                        busy || blocked,
                        cx.listener(move |this, _, window, cx| {
                            if let Some(f) = &mut this.work.artboard_form {
                                f.which = if next {
                                    (f.which + 1).min(f.choices.len().saturating_sub(1))
                                } else {
                                    f.which.saturating_sub(1)
                                };
                                for i in &f.inputs[..2] {
                                    i.update(cx, |i, cx| i.set_value("", window, cx));
                                }
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        p = p.child(navigation);
        for (n, (label, _, _)) in FIELDS.iter().enumerate() {
            p = p.child(
                div().flex().flex_col().child(*label).child(
                    Input::new(&self.inputs[n])
                        .aria_label(*label)
                        .disabled(busy),
                ),
            );
        }
        for (i, label) in [
            if self.transparent {
                "Preserve artboard background"
            } else {
                "Make PNG and WebP background transparent"
            },
            if self.all_pdf {
                "Use selected artboard for PDF"
            } else {
                "Use all artboards at original sizes for PDF"
            },
            if self.crop_marks {
                "Remove PDF crop marks"
            } else {
                "Add PDF crop marks"
            },
        ]
        .into_iter()
        .enumerate()
        {
            p = p.child(
                Button::new(("startup.work.export.setting", i))
                    .label(label)
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, window, cx| {
                            if let Some(f) = &mut this.work.artboard_form {
                                match i {
                                    0 => f.transparent = !f.transparent,
                                    1 => f.all_pdf = !f.all_pdf,
                                    _ => {
                                        f.crop_marks = !f.crop_marks;
                                        if f.crop_marks
                                            && [5, 6].iter().all(|&idx| {
                                                f.inputs[idx]
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .parse::<u32>()
                                                    .ok()
                                                    == Some(0)
                                            })
                                        {
                                            f.inputs[6]
                                                .update(cx, |i, cx| i.set_value("12", window, cx));
                                        }
                                    }
                                }
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        p
    }
}
