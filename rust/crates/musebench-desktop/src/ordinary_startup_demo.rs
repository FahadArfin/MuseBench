use super::*;

// Use the ordinary navigation owner so busy chats, drafts, uncertain writes
// and keyboard activation have the same behavior as other project actions.
impl OrdinaryStartupView {
    pub(super) fn demo_controls(
        &self,
        disabled: bool,
        creating_project: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let panel = div().flex().flex_col().gap_1();
        if creating_project {
            return panel.child(
                Button::new("ordinary.project.create-demo")
                    .label("Try the Willow & Leaf tutorial")
                    .on_activate(disabled, cx.listener(|view, _, window, cx| {
                        view.navigate_saved(navigation::Action::CreateDemo, window, cx);
                    })),
            ).child("Create a local tea shop sample and a guided chat. No account is needed.");
        }
        let Some(selected) = self.selected.as_ref().filter(|s| {
            self.saved.sidebar.active.as_ref() == Some(*s)
                && self.saved.sidebar.known_tasks().any(|row| {
                    row.project_id == s.project_id
                        && Some(&row.id) == s.task_id.as_ref()
                        && row.mode == "demo"
                })
        }) else {
            return div();
        };
        let Some(task) = selected.task_id.clone() else { return div() };
        let project = selected.project_id.clone();
        let apply = navigation::Action::ApplyDemo(project.clone(), task.clone());
        let check = navigation::Action::CheckDemo(project, task);
        panel
            .child("Approve the plan, then apply the caffeine filter and check the saved storefront. Try both choices in preview.")
            .child(Button::new("ordinary.project.apply-demo")
                .label("Apply tutorial edit")
                .on_activate(disabled, cx.listener(move |view, _, window, cx| {
                    view.navigate_saved(apply.clone(), window, cx);
                })))
            .child(Button::new("ordinary.project.check-demo")
                .label("Check tutorial")
                .on_activate(disabled, cx.listener(move |view, _, window, cx| {
                    view.navigate_saved(check.clone(), window, cx);
                })))
    }
}
