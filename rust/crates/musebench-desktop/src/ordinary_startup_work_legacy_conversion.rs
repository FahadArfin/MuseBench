use super::*;
use musebench_core::work::legacy_project_conversion::{Choice, Destination, Selection};
use musebench_platform::ordinary_profile::{WorkConversionReview, WorkSaveError};
pub(super) struct Editable {
    dashboard: bool,
    choices: Vec<(Selection, String)>,
    selected: usize,
    destination: Destination,
    open: bool,
    review: Option<Arc<WorkConversionReview>>,
    notes: report::Pages,
}
impl Editable {
    pub(super) fn new(artifact: &Artifact) -> Self {
        let a = artifact.value();
        let mut choices = vec![];
        if artifact.kind() == "dashboard" {
            for (i, chart) in a["charts"].as_array().unwrap().iter().enumerate() {
                choices.push((
                    Selection::Chart(i),
                    format!(
                        "Chart {} · {}",
                        i + 1,
                        chart["title"].as_str().unwrap_or("")
                    ),
                ));
            }
            if a.get("table").is_some() {
                choices.push((Selection::Table, "Data table".into()));
            }
        }
        Self {
            dashboard: artifact.kind() == "dashboard",
            choices,
            selected: 0,
            destination: Destination::Slides,
            open: false,
            review: None,
            notes: Default::default(),
        }
    }
    fn get(v: &mut OrdinaryStartupView) -> Option<&mut Self> {
        Some(&mut v.work.legacy.as_mut()?.editable)
    }
    fn choice(&self) -> Option<Choice> {
        if self.dashboard {
            Some(Choice::Figure(
                self.choices.get(self.selected)?.0,
                self.destination,
            ))
        } else {
            Some(Choice::Editable)
        }
    }
    pub(super) fn render(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut view = div().flex().flex_col().gap_2();
        if self.choice().is_none() {
            return view;
        }
        if !self.open {
            return view.child(
                Button::new("work.v1.convert.open")
                    .label(if self.dashboard {
                        "Copy chart or table"
                    } else {
                        "Make editable copy"
                    })
                    .on_activate(
                        busy,
                        cx.listener(|v, _, _, cx| {
                            if let Some(s) = Self::get(v) {
                                s.open = true;
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        if self.dashboard {
            for (i, (_, title)) in self.choices.iter().enumerate() {
                view = view.child(
                    Button::new(("work.v1.convert.select", i))
                        .label(if i == self.selected {
                            format!("✓ {title}")
                        } else {
                            title.clone()
                        })
                        .on_activate(
                            busy || i == self.selected,
                            cx.listener(move |v, _, _, cx| {
                                if let Some(s) = Self::get(v) {
                                    s.selected = i;
                                    s.review = None;
                                    cx.notify();
                                }
                            }),
                        ),
                );
            }
            let mut formats = div().flex().gap_2();
            for (i, (d, label)) in [
                (Destination::Slides, "Presentation"),
                (Destination::Document, "Document"),
                (Destination::Design, "Poster"),
            ]
            .into_iter()
            .enumerate()
            {
                formats = formats.child(
                    Button::new(("work.v1.convert.dest", i))
                        .label(if d == self.destination {
                            format!("✓ {label}")
                        } else {
                            label.into()
                        })
                        .on_activate(
                            busy || d == self.destination,
                            cx.listener(move |v, _, _, cx| {
                                if let Some(s) = Self::get(v) {
                                    s.destination = d;
                                    s.review = None;
                                    cx.notify();
                                }
                            }),
                        ),
                );
            }
            view = view.child(formats);
        }
        if let Some(r) = self.review.as_ref() {
            view = view
                .child(div().child(format!("{} · {}", r.title(), r.kind())))
                .child(self.notes.render(
                    "work.v1.convert.notes",
                    |v| Some(&mut Self::get(v)?.notes),
                    cx,
                ));
            view = view.child(
                Button::new("work.v1.convert.create")
                    .label("Create editable copy")
                    .on_activate(
                        busy,
                        cx.listener(|v, _, _, cx| {
                            let package = v.saved.inputs.work_package();
                            if let Some(review) = Self::get(v).and_then(|s| s.review.take()) {
                                v.work.commit_work_copy(review, package, cx);
                            }
                        }),
                    ),
            );
        } else {
            view = view.child(
                Button::new("work.v1.convert.review")
                    .label("Preview editable copy")
                    .on_activate(
                        busy,
                        cx.listener(|v, _, _, cx| v.work.review_legacy_copy(cx)),
                    ),
            );
        }
        view.child(
            Button::new("work.v1.convert.back")
                .label("Close conversion")
                .on_activate(
                    busy,
                    cx.listener(|v, _, _, cx| {
                        if let Some(s) = Self::get(v) {
                            s.open = false;
                            s.review = None;
                            cx.notify();
                        }
                    }),
                ),
        )
    }
}
impl WorkBrowse {
    fn review_legacy_copy(&mut self, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let Some(view) = &self.legacy else { return };
        let Some(choice) = view.editable.choice() else {
            return;
        };
        let (id, hash) = (view.id.clone(), view.digest);
        let (owner, generation) = (self.owner.clone(), self.generation);
        self.busy = true;
        self.notice = None;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            owner
                .try_lock()
                .map_err(|_| WorkSaveError::Rejected)?
                .as_ref()
                .ok_or(WorkSaveError::Rejected)?
                .review_legacy_conversion(&id, hash, choice)
        });
        cx.spawn(async move|v,cx|{let result=task.await;let _=v.update(cx,|v,cx|{
            if generation!=v.work.generation{return;}
            v.work.busy=false;
            match result{
                Ok(review)=>if let Some(s)=Editable::get(v){s.notes=report::Pages::new(review.report());s.review=Some(Arc::new(review));},
                Err(error)=>v.work.notice=Some(match error {
                    WorkSaveError::Compatibility => "This content cannot be converted within the editable format limits. Choose a different source or destination.",
                    WorkSaveError::Rejected => "The saved source could not be reviewed. Reopen it and try again.",
                    WorkSaveError::Paste(_) => "The layer paste could not be completed. Review the artboard and try again.",
                    WorkSaveError::Unknown => "The source review could not be confirmed. Reopen it before continuing.",
                }.into()),
            }
            cx.notify();
        });}).detach();
    }
}
