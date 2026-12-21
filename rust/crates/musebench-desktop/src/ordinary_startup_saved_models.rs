/// A sessionless CLI response is short-lived. It can supply requested options
/// for the reviewed idle chat only. Live sessions have their own grants.
struct OfflineCatalog {
    entries: Vec<AvailableModel>,
    source: String,
    source_key:String,
    review: Option<musebench_platform::ordinary_profile::SavedRunOptions>,
    expires: Instant,
    selected: Option<usize>,
}
type AvailableModel=catalog_ui::Model;

impl OfflineCatalog {
    fn new(
        mut projected: serde_json::Value,
        review: Option<musebench_platform::ordinary_profile::SavedRunOptions>,
    ) -> Option<Self> {
        let source_key=projected["source"].as_str()?.to_owned();
        let source = match source_key.as_str() {
            "providerCatalog" => "Provider",
            "configCatalog" => "Configured",
            "bundledCatalog" => "Bundled",
            _ => "Muse",
        }
        .to_owned();
        let mut entries: Vec<AvailableModel> =
            serde_json::from_value(projected["models"].take()).ok()?;
        entries.retain(|m| !m.label.chars().any(char::is_control) && !m.id.is_empty());
        if entries.is_empty() {
            return None;
        }
        Some(Self {
            entries,
            source,
            source_key,
            review,
            expires: Instant::now() + Duration::from_secs(120),
            selected: None,
        })
    }
}
impl OrdinaryStartupView {
    fn offline_catalog_action(&mut self,owner:&Selection,attempt:u64,expires:Instant,action:catalog_ui::Action,w:&mut Window,cx:&mut Context<Self>){
        if self.section!=Section::Code || self.closing || self.busy() || self.local_cli.uncertain || self.local_cli.attempt!=attempt || self.local_cli.owner.as_ref()!=Some(owner)
            || self.cli_target().as_ref()!=Some(owner) || self.local_cli.review.is_some() || self.local_cli.live.connected()
            || Instant::now()>=expires {return;}
        let Some(catalog)=self.local_cli.catalog.as_ref().filter(|c|c.expires==expires) else{return;};
        let target=owner.clone();
        self.local_cli.catalog_browse.apply(action,&catalog.entries,w,cx,move |v,a,w,cx|v.offline_catalog_action(&target,attempt,expires,a,w,cx));
        cx.notify();
    }
    fn offline_model_controls(
        &self,
        owner: &Selection,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut pane = div().flex().flex_col().gap_2().w_full();
        if self.section!=Section::Code || self.cli_target().as_ref()!=Some(owner)
            || self.local_cli.owner.as_ref()!=Some(owner){return pane;}
        let Some(list) = &self.local_cli.catalog else {
            return pane;
        };
        let expires = list.expires;
        let attempt = self.local_cli.attempt;
        if Instant::now() >= expires {
            return pane.child("Read the model list again to see current choices.");
        }
        let current=owner.clone();
        let target=owner.clone();
        let dispatch=move |v:&mut OrdinaryStartupView,action,w:&mut Window,cx:&mut Context<Self>|
            v.offline_catalog_action(&target,attempt,expires,action,w,cx);
        let browse=&self.local_cli.catalog_browse;
        let visible=browse.visible(&list.entries,cx);
        let offset=browse.offset.min(visible.len().saturating_sub(1)/6*6);
        pane=pane.child(format!("{} catalog",list.source))
            .child(browse.header(&list.entries,"ordinary.catalog",disabled,6,dispatch.clone(),cx))
            .child(Button::new("ordinary.catalog.dismiss").accessibility_id("ordinary.catalog.dismiss").label("Dismiss list").on_activate(false,
                cx.listener(move |this,_,_,cx|{
                    if this.local_cli.attempt==attempt && this.local_cli.owner.as_ref()==Some(&current)
                        && this.local_cli.catalog.as_ref().is_some_and(|c|c.expires==expires) {
                        this.local_cli.catalog=None;
                        cx.notify();
                    }
                })));
        if let Some(review)=&list.review {
            pane=pane.child(format!("Saved model for this chat - {} | {} effort",review.model.as_deref().unwrap_or("Muse provider default"),review.reasoning));
            if review.model.as_ref().is_some_and(|id|!list.entries.iter().any(|m|&m.id==id)) {
                pane=pane.child("The saved model is unavailable in this catalog. Your saved choice is unchanged.");
            }
        }
        if list.review.is_none() {
            pane = pane
                .child("Read-only catalog. This chat’s saved options cannot be changed right now.");
        }
        for index in visible.into_iter().skip(offset).take(6) {
            let model=&list.entries[index];
            let default = if model.is_default { " · Default" } else { "" };
            let tokens = model
                .context_limit
                .map(|n| format!(" · {n} tokens"))
                .unwrap_or_default();
            let pick_owner=owner.clone();
            let row_id=SharedString::from(format!("ordinary.catalog.pick.{}",model.id));
            pane = pane.child(
                Button::new(row_id.clone()).accessibility_id(row_id)
                    .label(format!("{} · {}{default}{tokens}", model.label, model.id))
                    .on_activate(
                        disabled,
                        cx.listener(move |this, _, _, cx| {
                            if this.section!=Section::Code || this.local_cli.uncertain || this.local_cli.attempt != attempt || this.closing || this.busy()
                                || this.local_cli.owner.as_ref()!=Some(&pick_owner) || this.cli_target().as_ref()!=Some(&pick_owner) {
                                return;
                            }
                            if let Some(panel) = this
                                .local_cli
                                .catalog
                                .as_mut()
                                .filter(|p| p.expires == expires && Instant::now() < expires)
                            {
                                panel.selected = Some(index);
                                cx.notify();
                            }
                        }),
                    ),
            );
            pane=pane.child(browse.row_actions(model,"ordinary.catalog",disabled,dispatch.clone(),cx));
            if list.selected != Some(index) {
                continue;
            }
            let Some(review) = list.review.as_ref() else {
                continue;
            };
            if model.efforts.is_empty() {
                pane = pane.child("No compatible reasoning choices were returned.");
                continue;
            }
            let mut options = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(format!(
                    "Save {} for this chat. Select reasoning to confirm.",
                    model.label
                ));
            for effort in &model.efforts {
                let choice = effort.clone();
                let target = owner.clone();
                let name = model.id.clone();
                let saved = review.clone();
                let effort_id=SharedString::from(format!("ordinary.catalog.effort.{}.{effort}",model.id));
                options=options.child(Button::new(effort_id.clone()).accessibility_id(effort_id).label(effort.clone())
                    .accessibility_label(format!("Use {} ({}) with {effort} effort",model.label,model.id))
                    .on_activate(disabled,cx.listener(move|this,_,window,cx|{
                        if this.busy() || this.closing || this.local_cli.uncertain
                            || this.cli_target().as_ref()!=Some(&target)
                            || this.local_cli.owner.as_ref()!=Some(&target) || this.local_cli.attempt!=attempt
                            || this.local_cli.review.is_some() || this.local_cli.live.connected(){return;}
                        let Some(panel)=this.local_cli.catalog.as_ref().filter(|p|p.expires==expires &&
                            p.selected==Some(index) && p.entries.get(index).is_some_and(|m|m.id==name && m.efforts.contains(&choice)))
                            else{return;};
                        if Instant::now()>=panel.expires{
                            this.local_cli.catalog=None;
                            this.local_cli.notice="The model list expired. Read it again before choosing a model.".into();
                            cx.notify();
                            return;
                        }
                        this.apply_catalog_choice(target.clone(),saved.clone(),name.clone(),choice.clone(),window,cx);
                        if this.options.pending{this.local_cli.catalog=None;}
                    })));
            }
            pane = pane.child(options);
        }
        pane
    }
}
