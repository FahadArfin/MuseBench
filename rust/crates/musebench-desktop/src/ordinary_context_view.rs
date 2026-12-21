use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Section {
    #[default]
    Memories,
    Lessons(usize),
    Workflows(usize),
}

fn text(value: &OrdinaryCodeText) -> &str {
    match value {
        OrdinaryCodeData::Inline(value) => value,
        OrdinaryCodeData::Reference(_) => "The source did not return this text.",
    }
}

fn paragraph(panel: Stateful<Div>, id: &str, body: &str) -> Stateful<Div> {
    let mut panel = panel;
    for (index, part) in accessible_message_chunks(body).into_iter().enumerate() {
        let element_id = SharedString::from(format!("ordinary.context.{id}.{index}"));
        panel = panel.child(
            div()
                .id(element_id)
                .role(Role::Group)
                .aria_label(part.clone())
                .child(part),
        );
    }
    panel
}

fn section_button(
    id: &'static str,
    label: &'static str,
    section: Section,
    disabled: bool,
    cx: &mut Context<OrdinaryCodeView>,
) -> impl IntoElement {
    Button::new(id)
        .label(label)
        .disabled(disabled)
        .on_click(cx.listener(move |view, _, _, cx| {
            view.context_section = section;
            cx.notify();
        }))
}

fn browse(
    panel: Stateful<Div>,
    index: usize,
    count: usize,
    section: fn(usize) -> Section,
    label: &str,
    cx: &mut Context<OrdinaryCodeView>,
) -> Stateful<Div> {
    let caption = format!("{label} {} of {count}", index + 1);
    panel.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(section_button(
                "ordinary.context.previous",
                "Previous",
                section(index.saturating_sub(1)),
                index == 0,
                cx,
            ))
            .child(
                div()
                    .id("ordinary.context.position")
                    .role(Role::Status)
                    .aria_label(caption.clone())
                    .child(caption),
            )
            .child(section_button(
                "ordinary.context.next",
                "Next",
                section(index + 1),
                index + 1 >= count,
                cx,
            )),
    )
}

impl OrdinaryCodeView {
    pub(super) fn saved_context_controls(
        &self,
        panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut panel = panel.child(
            div()
                .flex()
                .flex_wrap()
                .gap_2()
                .child(section_button(
                    "ordinary.context.memories",
                    "Workspace memories",
                    Section::Memories,
                    matches!(self.context_section, Section::Memories),
                    cx,
                ))
                .child(section_button(
                    "ordinary.context.lessons",
                    "Project lessons",
                    Section::Lessons(0),
                    matches!(self.context_section, Section::Lessons(_)),
                    cx,
                ))
                .child(section_button(
                    "ordinary.context.workflows",
                    "Saved workflows",
                    Section::Workflows(0),
                    matches!(self.context_section, Section::Workflows(_)),
                    cx,
                )),
        );
        let Some(snapshot) = self.snapshot.as_ref().filter(|_| !self.stale) else {
            return paragraph(
                panel,
                "unavailable",
                "Waiting for current workspace context.",
            );
        };
        match self.context_section {
            Section::Memories => {
                let body = text(&snapshot.memories);
                paragraph(
                    panel,
                    "memory",
                    if body.is_empty() {
                        "No workspace memories saved."
                    } else {
                        body
                    },
                )
            }
            Section::Lessons(index) => {
                let project = snapshot.active.as_ref().and_then(|owner| {
                    self.projects
                        .iter()
                        .find(|project| project.id == owner.project_id)
                });
                let Some(project) = project else {
                    return paragraph(
                        panel,
                        "unavailable",
                        "Choose a loaded project to read its lessons.",
                    );
                };
                let OrdinaryCodeData::Inline(lessons) = &project.lessons else {
                    return paragraph(
                        panel,
                        "unavailable",
                        "The source did not return the project lessons.",
                    );
                };
                if lessons.is_empty() {
                    return paragraph(panel, "empty", "No lessons saved for this project.");
                }
                let index = index.min(lessons.len() - 1);
                let lesson = &lessons[index];
                panel = browse(panel, index, lessons.len(), Section::Lessons, "Lesson", cx);
                panel = paragraph(
                    panel,
                    "lesson.title",
                    &format!("{} · {}", text(&lesson.title), lesson.status),
                );
                panel = paragraph(panel, "lesson.text", text(&lesson.text));
                let applies = text(&lesson.applicability);
                if !applies.is_empty() {
                    panel = paragraph(panel, "lesson.applies", &format!("Applies to {applies}"));
                }
                panel
            }
            Section::Workflows(index) => {
                let OrdinaryCodeData::Inline(workflows) = &snapshot.workflows else {
                    return paragraph(
                        panel,
                        "unavailable",
                        "The source did not return the saved workflows.",
                    );
                };
                if workflows.is_empty() {
                    return paragraph(panel, "empty", "No workflows saved.");
                }
                let index = index.min(workflows.len() - 1);
                let workflow = &workflows[index];
                panel = browse(
                    panel,
                    index,
                    workflows.len(),
                    Section::Workflows,
                    "Workflow",
                    cx,
                );
                panel = paragraph(panel, "workflow.title", &workflow.title);
                if let OrdinaryCodeData::Inline(scope) = &workflow.scope {
                    if !scope.is_empty() {
                        panel = paragraph(
                            panel,
                            "workflow.scope",
                            &format!("Scope · {}", scope.join(", ")),
                        );
                    }
                }
                if let OrdinaryCodeData::Inline(checks) = &workflow.checks {
                    for (index, check) in checks.iter().enumerate() {
                        panel = paragraph(
                            panel,
                            &format!("workflow.check.{index}"),
                            &format!("Check · {}", text(check)),
                        );
                    }
                }
                let OrdinaryCodeData::Inline(phases) = &workflow.phases else {
                    return paragraph(
                        panel,
                        "unavailable",
                        "The source did not return these workflow phases.",
                    );
                };
                for (index, phase) in phases.iter().enumerate() {
                    let id = format!("workflow.phase.{index}");
                    panel = paragraph(
                        panel,
                        &id,
                        &format!("{}. {} · {}", index + 1, phase.title, phase.budget),
                    );
                    panel = paragraph(
                        panel,
                        &format!("{id}.instructions"),
                        text(&phase.instructions),
                    );
                    if let Some(OrdinaryCodeData::Inline(checks)) = &phase.required_checks {
                        if !checks.is_empty() {
                            panel = paragraph(
                                panel,
                                &format!("{id}.checks"),
                                &format!("Required checks · {}", checks.join(", ")),
                            );
                        }
                    }
                }
                panel
            }
        }
    }
}
