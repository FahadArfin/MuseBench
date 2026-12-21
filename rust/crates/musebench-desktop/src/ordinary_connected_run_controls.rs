impl OrdinaryStartupView {
    fn connected_run_controls(&self, cx: &mut Context<Self>) -> Div {
        use gpui_kit::component::{
            button::ButtonVariants as _,
            menu::{DropdownMenu, PopupMenuItem},
        };
        let live = &self.local_cli.live;
        if !self.model_metadata_owner_current() || !live.initialized() {
            return div();
        }
        let attempt = self.local_cli.attempt;
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(self.restricted_switch_controls(cx))
            .child(div().flex_1());
        let busy = self.local_cli.running || self.navigation.writing || live.running_turn();
        let trigger = Button::new("ordinary.primary.reasoning")
            .ghost()
            .compact()
            .rounded(px(14.))
            .icon(ShellIcon::Brain);
        let options = live
            .model_options
            .as_ref()
            .zip(live.models.as_ref())
            .and_then(|(options, catalog)| {
                let mut matches = catalog
                    .models
                    .iter()
                    .filter(|m| options.model().map_or(m.is_default, |id| m.id == id));
                let model = matches.next()?;
                (matches.next().is_none() && !model.efforts.is_empty())
                    .then_some((options, catalog, model))
            });
        let Some((options, catalog, model)) = options else {
            return row.child(
                trigger
                    .label("Reasoning")
                    .tooltip("Read available models and reasoning levels")
                    .on_activate(
                        busy,
                        cx.listener(move |s, _, _, cx| {
                            if s.local_cli.attempt == attempt && s.model_metadata_owner_current() {
                                s.read_connected(ReadRequest::ModelOptions, cx);
                            }
                        }),
                    ),
            );
        };
        let id = model.id.clone();
        let title = model.label.clone();
        let levels = model.efforts.clone();
        let review = options.clone();
        let token = catalog.token.clone();
        let view = cx.entity().downgrade();
        let trigger = trigger
            .label(format!("{} · {}", title, options.reasoning()))
            .tooltip("Reasoning for the next request");
        if busy {
            use gpui_kit::component::Disableable as _;
            return row.child(trigger.disabled(true));
        }
        row =
            row.child(
                trigger.dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, _| {
                    let mut menu = menu.min_w(px(210.)).label(format!("Reasoning · {title}"));
                    for level in &levels {
                        let view = view.clone();
                        let token = token.clone();
                        let review = review.clone();
                        let id = id.clone();
                        let choice = level.clone();
                        let selected = review.reasoning() == level;
                        menu = menu.item(
                            PopupMenuItem::new(choice.clone())
                                .checked(selected)
                                .on_click(move |_, w, cx| {
                                    if selected || !w.is_window_active() {
                                        return;
                                    }
                                    let _ = view.update(cx, |s, cx| {
                                        if s.model_catalog_current(attempt, &token)
                                            && s.local_cli.live.model_options.as_ref().is_some_and(
                                                |current| Arc::ptr_eq(current, &review),
                                            )
                                            && !s.local_cli.composing(w, cx)
                                        {
                                            s.save_selected_model(id.clone(), choice.clone(), cx);
                                        }
                                    });
                                }),
                        );
                    }
                    menu
                }),
            );
        row
    }
}
