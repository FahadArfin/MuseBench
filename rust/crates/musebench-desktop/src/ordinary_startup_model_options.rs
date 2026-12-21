fn saved_model_compatibility(models: &[Model], saved: Option<&str>, effort: &str) -> String {
    let mut matches = models.iter().filter(|model| match saved {
        Some(id) => model.id == id,
        None => model.is_default,
    });
    let choice = matches.next();
    let guidance = if models.iter().any(|model| !model.efforts.is_empty()) {
        "Choose a listed model and effort below to change the saved choice."
    } else {
        "This catalog lists no selectable efforts."
    };
    let model = match (choice, matches.next()) {
        (Some(model), None) => model,
        (None, _) if saved.is_some() => {
            return format!("The saved model is missing from this catalog. {guidance}");
        }
        _ if saved.is_none() => {
            return format!("The catalog does not identify a unique default model. Effort compatibility is unknown. {guidance}");
        }
        _ => return format!("Multiple catalog entries match the saved model. Effort compatibility is unknown. {guidance}"),
    };
    let id = &model.id;
    if model.efforts.iter().any(|value| value == effort) {
        format!("The catalog lists {effort} effort for {id}.")
    } else if model.efforts.is_empty() {
        format!("The catalog lists no reasoning efforts for {id}. {guidance}")
    } else {
        format!("{effort} effort is unavailable for {id} in this catalog. Available efforts include {}. {guidance}",
            model.efforts.join(", "))
    }
}

#[cfg(test)]
mod saved_model_tests {
    use super::*;

    fn model(id: &str, is_default: bool, efforts: &[&str]) -> Model {
        Model {
            id: id.into(),
            label: id.into(),
            description: String::new(),
            efforts: efforts.iter().map(|s| s.to_string()).collect(),
            context_limit: None,
            default_effort: None,
            is_default,
        }
    }

    #[::core::prelude::v1::test]
    fn explicit_model_never_falls_back_to_the_default() {
        let rows = [model("main", true, &["high"]), model("other", false, &["xhigh"])];
        let status = |id, effort| saved_model_compatibility(&rows, Some(id), effort);
        assert!(status("gone", "high").contains("missing"));
        assert!(status("other", "high").contains("unavailable"));
        assert!(status("other", "high").contains("xhigh"));
        assert!(status("other", "xhigh").contains("lists xhigh effort for other"));
    }

    #[::core::prelude::v1::test]
    fn implicit_model_requires_a_unique_default_and_reported_effort() {
        let mut rows = [model("first", false, &["high"]), model("second", false, &[])];
        assert!(saved_model_compatibility(&rows, None, "high").contains("unknown"));
        rows[1].is_default = true;
        assert!(saved_model_compatibility(&rows, None, "high").contains("no reasoning efforts for second"));
        rows[1].efforts.push("high".into());
        assert!(saved_model_compatibility(&rows, None, "high").contains("lists high effort for second"));
        rows[0].is_default = true;
        assert!(saved_model_compatibility(&rows, None, "high").contains("unknown"));
        assert!(saved_model_compatibility(&[], None, "high").contains("no selectable efforts"));
    }
}

impl OrdinaryStartupView {
    fn model_metadata_owner_current(&self)->bool {
        self.section==Section::Code && !self.closing && !self.opening && !self.has_full_view()
            && !self.local_cli.uncertain
            && self.selected==self.saved.sidebar.active && self.local_cli.owner==self.selected
            && self.local_cli.live.owners.as_ref().is_some_and(|owner|!owner.needs_recovery && owner.peer.terminal().is_none()
                && self.selected.as_ref().is_some_and(|s|s.project_id==owner.peer.opened().project
                    && s.task_id.as_deref()==Some(owner.peer.opened().task.as_str())))
    }

    fn model_catalog_current(&self,attempt:u64,token:&Arc<()>)->bool {
        self.model_metadata_owner_current() && self.local_cli.attempt==attempt && !self.local_cli.running
            && !self.local_cli.uncertain && !self.navigation.writing
            && self.local_cli.live.models.as_ref().is_some_and(|c|Arc::ptr_eq(&c.token,token))
            && self.local_cli.live.owners.as_ref().is_some_and(|owner|!owner.needs_recovery && owner.owned_turn.is_none())
    }

    fn connected_catalog_action(&mut self,attempt:u64,token:&Arc<()>,action:catalog_ui::Action,w:&mut Window,cx:&mut Context<Self>){
        if !self.model_catalog_current(attempt,token){return;}
        let Some(catalog)=self.local_cli.live.models.as_ref() else{return;};
        let token=token.clone();
        self.local_cli.live.model_browse.apply(action,&catalog.models,w,cx,move |v,a,w,cx|v.connected_catalog_action(attempt,&token,a,w,cx));
        cx.notify();
    }

    fn choose_connected_model(
        &self,
        mut panel: gpui_kit::Stateful<Div>,
        row: &Model,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<Div> {
        let live = &self.local_cli.live;
        let Some(options) = &live.model_options else {
            return panel;
        };
        let id = row.id.clone();
        let Some(catalog)=&live.models else{return panel;};
        let token=catalog.token.clone();
        let attempt=self.local_cli.attempt;
        let disabled = busy
            || self.navigation.writing
            || self.closing
            || live
                .owners
                .as_ref()
                .is_none_or(|owner| owner.needs_recovery || owner.owned_turn.is_some());
        if live.model_choice.as_deref() != Some(id.as_str()) {
            let label = format!("Choose {}", row.label);
            let button_id=SharedString::from(format!("ordinary.model.choice.{id}"));
            return panel.child(
                Button::new(button_id.clone()).accessibility_id(button_id)
                    .label(label).accessibility_label(format!("Choose {} ({id})",row.label))
                    .on_activate(
                        disabled || row.efforts.is_empty(),
                        cx.listener(move |v, _, _, cx| {
                            if !v.model_catalog_current(attempt,&token) {return;}
                            v.local_cli.live.model_choice = Some(id.clone());
                            cx.notify();
                        }),
                    ),
            );
        }
        let mut efforts = div().flex().flex_wrap().gap_1();
        for effort in &row.efforts {
            let model = id.clone();
            let selected = effort.clone();
            let token=token.clone();
            let saved = options.model() == Some(id.as_str()) && options.reasoning() == effort;
            let button_id=SharedString::from(format!("ordinary.model.effort.{id}.{effort}"));
            efforts = efforts.child(
                Button::new(button_id.clone()).accessibility_id(button_id)
                .label(format!("Use {} with {effort} effort", row.label))
                .accessibility_label(format!("Use {} ({id}) with {effort} effort",row.label))
                .on_activate(
                    disabled || saved,
                    cx.listener(move |v, _, _, cx| {
                        if v.model_catalog_current(attempt,&token) && v.local_cli.live.model_choice.as_deref()==Some(model.as_str())
                            && v.local_cli.live.models.as_ref().is_some_and(|c|c.models.iter().any(|m|m.id==model && m.efforts.contains(&selected))) {
                            v.save_selected_model(model.clone(), selected.clone(), cx);
                        }
                    }),
                ),
            );
        }
        panel = panel.child(efforts);
        panel
    }
    fn save_selected_model(&mut self, model: String, effort: String, cx: &mut Context<Self>) {
        if self.local_cli.running
            || self.closing
            || self.navigation.writing
            || self.selected != self.saved.sidebar.active
        {
            return;
        }
        let cli = &mut self.local_cli;
        let Some(owner) = cli
            .live
            .owners
            .clone()
            .filter(|o| !o.needs_recovery && o.owned_turn.is_none())
        else {
            return;
        };
        let Some(review) = cli.live.model_options.clone() else {
            return;
        };
        let attempt = cli.attempt;
        cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let until = Instant::now() + Duration::from_secs(12);
            let mut session = owner.saved_until(until)?;
            let selection =
                session.save_primary_model_options(&owner.peer, &review, &model, &effort, until)?;
            let draft = session.review_primary_draft(&owner.peer, until).ok();
            Ok::<_, ColdComposerError>((selection, draft))
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                let Some(cli) = v.connection_runtime_mut(attempt) else {
                    return;
                };
                cli.running = false;
                cli.live.model_choice = None;
                match result {
                    Ok((saved, draft)) => {
                        cli.notice = format!(
                            "Next request · {} · {} effort",
                            saved.model().unwrap_or("Default model"),
                            saved.reasoning()
                        );
                        cli.live.primary.model_changed(draft);
                        cli.live.model_options = Some(Arc::new(saved));
                    }
                    Err(e) => {
                        cli.live.model_options = None;
                        cli.notice = if matches!(e, ColdComposerError::Unknown) {
                            "Reopen model choices to verify the saved option."
                        } else {
                            "The saved chat or model catalog changed. Read the model choices again."
                        }
                        .into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
