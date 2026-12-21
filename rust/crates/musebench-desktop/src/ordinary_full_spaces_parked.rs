use super::*;

impl OrdinaryCodeView {
    // This guard belongs to owner release. Ordinary navigation keeps all
    // parked drafts in the window and must not ask the user to discard them.
    pub(super) fn review_parked_spaces_release(&mut self, cx: &mut Context<Self>) -> bool {
        if self.spaces.parked_draft_counts() == (0, 0) { return false; }
        self.tools_group = Some(ToolGroup::Spaces);
        self.status = "Parked Spaces drafts are only retained in this window. Revisit their pages or review discarding them before closing.".into();
        cx.notify();
        true
    }

    fn parked_spaces_controls_ready(&self) -> bool {
        self.tools_group == Some(ToolGroup::Spaces) && !self.closing && !self.spaces.busy()
    }

    pub(super) fn parked_spaces_controls(
        &self, mut panel: Stateful<Div>, cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (notes, comments) = self.spaces.parked_draft_counts();
        if notes == 0 && comments == 0 { return panel; }
        // Parked drafts are local to this window. Review/discard is available
        // even after the source stopped and never calls the Spaces actor.
        let disabled = !self.parked_spaces_controls_ready();
        panel = panel.child(div().id("ordinary.spaces.parked.warning").role(Role::Status).child(format!(
            "Parked private drafts: {notes} notes and {comments} comments. These drafts are kept only in this window and will be lost if it closes."
        )));
        if let Some(review) = self.parked_spaces_review {
            panel.child("Discard all parked Spaces drafts? Revisit their original rooms and pages first if you can and want to finish them.")
                .child(Button::new("ordinary.spaces.parked.cancel").label("Keep parked drafts")
                    .on_activate(disabled, cx.listener(move |this, _, _, cx| {
                        if this.parked_spaces_controls_ready() && this.parked_spaces_review == Some(review) {
                            this.parked_spaces_review = None;
                            cx.notify();
                        }
                    })))
                .child(Button::new("ordinary.spaces.parked.discard").label("Confirm discard parked drafts")
                    .on_activate(disabled, cx.listener(move |this, _, w, cx| {
                        if !this.parked_spaces_controls_ready()
                            || this.spaces.composing(w, cx)
                            || this.parked_spaces_review != Some(review)
                        {
                            return;
                        }
                        this.parked_spaces_review = None;
                        this.status = if this.spaces.discard_reviewed_parked_drafts(review) {
                            "Parked Spaces drafts discarded.".into()
                        } else {
                            "Parked drafts changed. Review them again before discarding.".into()
                        };
                        cx.notify();
                    })))
        } else {
            panel.child(Button::new("ordinary.spaces.parked.review").label("Review discarding parked drafts")
                .on_activate(disabled, cx.listener(|this, _, w, cx| {
                    if this.parked_spaces_controls_ready() && !this.spaces.composing(w, cx) {
                        this.parked_spaces_review = this.spaces.parked_draft_review();
                        cx.notify();
                    }
                })))
        }
    }
}
