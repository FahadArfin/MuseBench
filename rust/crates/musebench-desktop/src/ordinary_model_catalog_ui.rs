use super::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use std::collections::BTreeSet;

const MAX_FAVORITES:usize=128;
const FAMILIES:[&str;3]=["muse-ember","muse-spark","muse-wonder"];
const EFFORTS:[&str;3]=["low","medium","high"];
const TASKS:[&str;4]=["General","Coding","Research","Writing"];

fn recommendation_hint(mode:usize,models:&[Model],visible:&[usize])->String {
    let family=["muse-ember","muse-spark","muse-wonder"][mode];
    match visible.first().map(|&i| &models[i]) {
        Some(model) if model.id.starts_with(family) =>
            format!("Suggested · {} · Select below to review. Payer and cost are not reported.",model.id),
        _ => format!("No matching {family} model is visible. Review and explicitly select an alternative below; payer and cost are not reported."),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all="camelCase")]
pub(super) struct Model {
    pub id:String,
    pub label:String,
    #[serde(default)]
    pub description:String,
    pub efforts:Vec<String>,
    pub is_default:bool,
    pub context_limit:Option<u64>,
    #[serde(default)]
    pub default_effort:Option<String>,
}

#[derive(Default)]
pub(super) struct Browse {
    source:String,
    favorites:BTreeSet<String>,
    comparison:Vec<String>,
    favorites_only:bool,
    preset:Option<usize>,
    task:usize,
    task_families:[usize;4],
    task_efforts:[usize;4],
    minimum_context:u64,
    high_effort:bool,
    search:Option<(Entity<InputState>,Subscription)>,
    pub offset:usize,
}
#[derive(Clone)]
pub(super) enum Action {
    Recommend(usize),
    Task,
    Family,
    Effort,
    ContextFloor,
    HighEffort,
    Search,
    SearchChanged,
    ClearSearch,
    FavoritesOnly,
    ClearFavorites,
    Favorite(String),
    Compare(String),
    RevealCompared { id:String,page_size:usize },
    ClearComparison,
    Page(usize),
}
impl Browse {
    pub(super) fn refresh(&mut self,source:&str) {
        if self.source!=source {
            self.favorites.clear();
            self.source=source.to_owned();
        }
        self.minimum_context=0;self.high_effort=false;
        self.search=None;
        self.comparison.clear();
        self.favorites_only=false;
        self.preset=None;
        self.offset=0;
    }
    pub(super) fn apply(&mut self,action:Action,models:&[Model],window:&mut Window,cx:&mut Context<OrdinaryStartupView>,
        changed:impl Fn(&mut OrdinaryStartupView,Action,&mut Window,&mut Context<OrdinaryStartupView>)+'static) {
        if matches!(&action,Action::Search) {
            if self.search.is_none(){
                let input=cx.new(|cx|InputState::new(window,cx).placeholder("Search model names or IDs")
                    .validate(|text,_|text.encode_utf16().count()<=120 && !text.chars().any(char::is_control)));
                let subscription=cx.subscribe_in(&input,window,move |v,_,event,w,cx|{
                    if matches!(event,InputEvent::Change){changed(v,Action::SearchChanged,w,cx);}
                });
                input.update(cx,|i,cx|i.focus(window,cx));
                self.search=Some((input,subscription));
            }
        }else{
            self.apply_local(action,models);
        }
    }
    fn apply_local(&mut self,action:Action,models:&[Model]){
        match action {
            Action::ContextFloor=>{self.minimum_context=match self.minimum_context{0=>32000,32000=>128000,_=>0};self.offset=0;}
            Action::HighEffort=>{self.high_effort=!self.high_effort;self.offset=0;}
            Action::Recommend(i)=>{
                self.preset=if i<3 || i==4 {Some(i)}else{None};
                self.offset=0;
            }
            Action::Task=>{self.task=(self.task+1)%TASKS.len();self.offset=0;}
            Action::Family=>{self.task_families[self.task]=(self.task_families[self.task]+1)%FAMILIES.len();self.offset=0;}
            Action::Effort=>{self.task_efforts[self.task]=(self.task_efforts[self.task]+1)%EFFORTS.len();self.offset=0;}
            Action::SearchChanged if self.search.is_some()=>self.offset=0,
            Action::ClearSearch=>{self.search=None;self.offset=0;}
            Action::FavoritesOnly=>{self.favorites_only=!self.favorites_only;self.offset=0;}
            Action::ClearFavorites=>{self.favorites.clear();self.favorites_only=false;self.offset=0;}
            Action::Favorite(id) if models.iter().filter(|m|m.id==id).count()==1=>{
                if !self.favorites.remove(&id) && self.favorites.len()<MAX_FAVORITES{self.favorites.insert(id);}
                if self.favorites_only{self.offset=0;}
            }
            Action::Compare(id) if models.iter().filter(|m|m.id==id).count()==1=>{
                if let Some(position)=self.comparison.iter().position(|v|v==&id){
                    self.comparison.remove(position);
                }else if self.comparison.len()<2{
                    self.comparison.push(id);
                }
            }
            Action::RevealCompared {id,page_size} if page_size>0 && self.comparison.contains(&id)=>{
                let mut matches=models.iter().enumerate().filter(|(_,model)|model.id==id);
                if let (Some((index,_)),None)=(matches.next(),matches.next()){
                    self.search=None;
                    self.favorites_only=false;
                    self.preset=None;
                    self.offset=index/page_size*page_size;
                }
            }
            Action::ClearComparison=>self.comparison.clear(),
            Action::Page(offset)=>self.offset=offset,
            _=>{}
        }
    }
    pub(super) fn visible(&self,models:&[Model],cx:&App)->Vec<usize> {
        let query=self.search.as_ref().map(|(input,_)|input.read(cx).value().to_string()).unwrap_or_default();
        self.visible_query(models,&query)
    }
    fn visible_query(&self,models:&[Model],query:&str)->Vec<usize>{
        let query=query.trim().to_lowercase();
        let mut matches:Vec<usize>=models.iter().enumerate().filter(|(_,m)|{
            (self.minimum_context==0 || m.context_limit.is_some_and(|n|n>=self.minimum_context)) &&
            (!self.high_effort || m.efforts.iter().any(|e|e=="high")) &&
            (!self.favorites_only || self.favorites.contains(&m.id)) &&
                (query.is_empty() || m.id.to_lowercase().contains(&query) || m.label.to_lowercase().contains(&query))
        }).map(|(i,_)|i).collect();
        if let Some(mode)=self.preset {
            let preferred=if mode==4 {FAMILIES[self.task_families[self.task]]} else {FAMILIES[mode]};
            let effort=if mode==4 {Some(EFFORTS[self.task_efforts[self.task]])} else {None};
            matches.sort_by_key(|&i|{
                let m=&models[i];
                (!(m.id.starts_with(preferred) && effort.is_none_or(|e|m.efforts.iter().any(|v|v==e))), !m.is_default)
            });
        }
        matches
    }
    pub(super) fn header<F>(&self,models:&[Model],prefix:&'static str,disabled:bool,
        page_size:usize,dispatch:F,cx:&mut Context<OrdinaryStartupView>)->Div
    where F: Fn(&mut OrdinaryStartupView,Action,&mut Window,&mut Context<OrdinaryStartupView>)+Clone+'static {
        let button=|id:&str,label:&str,action:Action,blocked:bool,cx:&mut Context<OrdinaryStartupView>| {
            let handler=dispatch.clone();
            let id=SharedString::from(format!("{prefix}.{id}"));
            let mut control=Button::new(id.clone()).accessibility_id(id).label(label.to_owned());
            if matches!(&action,Action::FavoritesOnly){control=control.toggled(self.favorites_only);}
            control.on_activate(disabled||blocked,cx.listener(move |v,_,w,cx|handler(v,action.clone(),w,cx)))
        };
        let visible=self.visible(models,cx);
        let offset=self.offset.min(visible.len().saturating_sub(1)/page_size*page_size);
        let count=visible.len();
        let missing=self.favorites.iter().filter(|id|!models.iter().any(|m|&m.id==*id)).count();
        let mut choices=div().flex().items_center().flex_wrap().gap_1().child("Suggestions");
        for (i,label) in ["Economy","Balanced","Quality","Manual","Custom"].into_iter().enumerate(){
            choices=choices.child(button(&format!("pick-{i}"),label,Action::Recommend(i),false,cx)
                .toggled(self.preset.unwrap_or(3)==i));
        }
        choices=choices.child(button("context-filter",match self.minimum_context{0=>"Any context",32000=>"32k+ context",_=>"128k+ context"},Action::ContextFloor,false,cx))
            .child(button("effort-filter","Supports high effort",Action::HighEffort,false,cx).toggled(self.high_effort));
        let mut body=div().flex().flex_col().gap_2().child(choices);
        if self.preset==Some(4) {
            let family=FAMILIES[self.task_families[self.task]];
            let effort=EFFORTS[self.task_efforts[self.task]];
            body=body.child(div().flex().flex_wrap().gap_1()
                .child(button("task",&format!("Task: {}",TASKS[self.task]),Action::Task,false,cx))
                .child(button("family",&format!("Family: {family}"),Action::Family,false,cx))
                .child(button("effort",&format!("Effort: {effort}"),Action::Effort,false,cx)));
            let suggestion=visible.first().map(|&i|&models[i]).filter(|m|m.id.starts_with(family) && m.efforts.iter().any(|e|e==effort));
            let hint=match suggestion {
                Some(m)=>format!("Suggested for {}: {} with {effort} effort. Select below to review; payer and cost are not reported.",TASKS[self.task],m.id),
                None=>format!("No visible {family} model reports {effort} effort for {}. Review and explicitly select an alternative; payer and cost are not reported.",TASKS[self.task]),
            };
            body=body.child(div().text_sm().child(hint));
        } else if let Some(mode)=self.preset {
            body=body.child(div().text_sm().child(recommendation_hint(mode,models,&visible)));
        }
        body=body.child(div().text_sm().child("Suggestions only reorder the catalog. Subscription access, payer, price and modality are not verified here; automatic routing and spending limits are unavailable."));
        body=body
            .child(div().flex().flex_wrap().gap_2()
                .child(button("search","Search models",Action::Search,self.search.is_some(),cx))
                .child(button("favorites",if self.favorites_only{"Show all models"}else{"Show session favorites"},Action::FavoritesOnly,false,cx))
                .child(button("clear-favorites","Clear session favorites",Action::ClearFavorites,self.favorites.is_empty(),cx))
                .child(button("clear-compare","Clear comparison",Action::ClearComparison,self.comparison.is_empty(),cx)));
        if let Some((input,_))=&self.search {
            body=body.child(div().flex().gap_2().child(Input::new(input).accessibility_id(format!("{prefix}.search.input")).aria_label("Search model names or IDs").disabled(disabled))
                .child(button("clear-search","Clear search",Action::ClearSearch,false,cx)));
        }
        let mut status=format!("{count} of {} models match. {} session favorites.",models.len(),self.favorites.len());
        if missing>0 {status.push_str(&format!(" {missing} favorites are unavailable in this catalog."));}
        if self.favorites.len()>=MAX_FAVORITES{status.push_str(" Session favorites are full. Remove a favorite to add another.");}
        if count==0{status.push_str(" No matching models.");}
        else{status.push_str(&format!(" Showing models {} to {}.",offset+1,(offset+page_size).min(count)));}
        let status_id=SharedString::from(format!("{prefix}.status"));
        body=body.child(div().id(status_id.clone()).accessibility_id(status_id).role(Role::Status)
            .aria_label(status.clone()).child(status));
        body=body.child(div().flex().gap_2()
            .child(button("previous","Previous models",Action::Page(offset.saturating_sub(page_size)),offset==0,cx))
            .child(button("next","More models",Action::Page(offset+page_size),offset+page_size>=count,cx)));
        let group_id=SharedString::from(format!("{prefix}.browser"));
        div().child(body.id(group_id.clone()).accessibility_id(group_id).role(Role::Group).aria_label("Model catalog filters and comparison")
            .child(self.comparison_panel(models,prefix,disabled,page_size,dispatch.clone(),cx)))
    }
    pub(super) fn row_actions<F>(&self,model:&Model,prefix:&'static str,disabled:bool,
        dispatch:F,cx:&mut Context<OrdinaryStartupView>)->Div
    where F: Fn(&mut OrdinaryStartupView,Action,&mut Window,&mut Context<OrdinaryStartupView>)+Clone+'static {
        let favorite=self.favorites.contains(&model.id);
        let compared=self.comparison.contains(&model.id);
        let id=model.id.clone();
        let compare_id=id.clone();
        let handler=dispatch.clone();
        let favorite_id=SharedString::from(format!("{prefix}.favorite.{}",model.id));
        let compare_button=SharedString::from(format!("{prefix}.compare.{}",model.id));
        div().flex().flex_wrap().gap_2()
            .child(Button::new(favorite_id.clone()).accessibility_id(favorite_id)
                .label(if favorite{"Remove favorite"}else{"Favorite for this session"}).toggled(favorite)
                .accessibility_label(format!("{} {} ({})",if favorite{"Remove favorite"}else{"Favorite"},model.label,model.id))
                .on_activate(disabled||!favorite&&self.favorites.len()>=MAX_FAVORITES,cx.listener(move |v,_,w,cx|handler(v,Action::Favorite(id.clone()),w,cx))))
            .child(Button::new(compare_button.clone()).accessibility_id(compare_button)
                .label(if compared{"Remove from comparison"}else{"Compare model"}).toggled(compared)
                .accessibility_label(format!("{} {} ({})",if compared{"Remove comparison"}else{"Compare"},model.label,model.id))
                .on_activate(disabled||!compared&&self.comparison.len()>=2,
                    cx.listener(move |v,_,w,cx|dispatch(v,Action::Compare(compare_id.clone()),w,cx))))
    }
    fn comparison_panel<F>(&self,models:&[Model],prefix:&str,disabled:bool,page_size:usize,
        dispatch:F,cx:&mut Context<OrdinaryStartupView>)->Div
    where F:Fn(&mut OrdinaryStartupView,Action,&mut Window,&mut Context<OrdinaryStartupView>)+Clone+'static {
        if self.comparison.is_empty(){return div().child("Compare up to two catalog models without sending a request.");}
        let mut columns=div().flex().flex_wrap().gap_2();
        for id in &self.comparison {
            let Some(model)=models.iter().find(|m|&m.id==id) else{continue;};
            let context=model.context_limit.map(|n|format!("{n} tokens")).unwrap_or_else(||"Unknown".into());
            let efforts=if model.efforts.is_empty(){"Not reported".into()}else{model.efforts.join(", ")};
            let default_effort=model.default_effort.as_deref().filter(|effort|model.efforts.iter().any(|e|e==*effort)).unwrap_or("Unknown");
            let id=SharedString::from(format!("{prefix}.comparison.model.{}",model.id));
            let mut column=div().id(id.clone()).accessibility_id(id).role(Role::Group)
                .aria_label(format!("Model {} ({})",model.label,model.id))
                .flex_1().min_w(px(180.)).flex().flex_col().gap_1()
                .p_2().border_1()
                .child(div().id(SharedString::from(format!("{prefix}.comparison.name.{}",model.id))).role(Role::Heading).child(model.label.clone()))
                .child(model.id.clone());
            for (key,value) in [
                ("default",format!("Catalog default - {}",if model.is_default{"Yes"}else{"No"})),
                ("context",format!("Context limit - {context}")),
                ("efforts",format!("Reported reasoning efforts - {efforts}")),
                ("effort-default",format!("Default reasoning effort - {default_effort}")),
            ] {
                let id=SharedString::from(format!("{prefix}.comparison.model.{}.{key}",model.id));
                column=column.child(div().id(id.clone()).accessibility_id(id).role(Role::Label).aria_value(value.clone()).child(value));
            }
            let reveal_id=SharedString::from(format!("{prefix}.comparison.model.{}.reveal",model.id));
            let model_id=model.id.clone();
            let handler=dispatch.clone();
            column=column.child(Button::new(reveal_id.clone()).accessibility_id(reveal_id)
                .label("Show in catalog").accessibility_label(format!("Show {} ({}) in catalog",model.label,model.id))
                .on_activate(disabled,cx.listener(move|view,_,window,cx|{
                    handler(view,Action::RevealCompared{id:model_id.clone(),page_size},window,cx);
                })));
            columns=columns.child(column);
        }
        let group_id=SharedString::from(format!("{prefix}.comparison"));
        let heading_id=SharedString::from(format!("{prefix}.comparison.heading"));
        div().child(div().id(group_id.clone()).accessibility_id(group_id).role(Role::Group)
            .aria_label("Catalog metadata comparison").flex().flex_col().gap_2()
            .child(div().id(heading_id.clone()).accessibility_id(heading_id).role(Role::Heading).child("Catalog metadata comparison"))
            .child(columns)
            .child("Output limits, model quality, latency, tool and image capabilities are unknown in this catalog. No comparison request is sent."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id:&str,label:&str)->Model{
        Model{id:id.into(),label:label.into(),description:String::new(),efforts:vec!["high".into()],
            is_default:false,context_limit:Some(4096),default_effort:Some("high".into())}
    }

    #[::core::prelude::v1::test]
    fn suggestions_disclose_unknown_payer_and_require_an_explicit_alternative() {
        let models=[model("muse-ember-1","Ember"),model("other","Other")];
        assert!(recommendation_hint(0,&models,&[0,1]).contains("Payer and cost are not reported"));
        let missing=recommendation_hint(2,&models,&[1]);
        assert!(missing.contains("No matching muse-wonder"));
        assert!(missing.contains("explicitly select an alternative"));
        assert!(recommendation_hint(2,&models,&[]).contains("No matching"));
    }

    #[::core::prelude::v1::test]
    fn custom_task_mapping_requires_the_reported_effort_and_preserves_other_tasks() {
        let mut ember=model("muse-ember-1","Ember");
        ember.efforts=vec!["low".into()];
        let spark=model("muse-spark-1","Spark");
        let models=[spark,ember];
        let mut state=Browse::default();
        state.apply_local(Action::Recommend(4),&models);
        assert_eq!(state.visible_query(&models,""),vec![1,0]);
        state.apply_local(Action::Task,&models);
        state.apply_local(Action::Family,&models);
        state.apply_local(Action::Effort,&models);
        state.apply_local(Action::Effort,&models);
        assert_eq!(state.visible_query(&models,""),vec![0,1]);
        state.apply_local(Action::Task,&models);
        state.apply_local(Action::Task,&models);
        state.apply_local(Action::Task,&models);
        assert_eq!(state.visible_query(&models,""),vec![1,0]);
        assert_eq!(state.task_families[1],1);
        assert_eq!(state.task_efforts[1],2);
    }

    #[::core::prelude::v1::test]
    fn filtering_and_favorites_leave_the_same_catalog_order_and_scope() {
        let models=[model("meta-a","First Model"),model("meta-b","Second Model"),model("other-c","First Other")];
        let mut state=Browse::default();
        state.refresh("providerCatalog");
        assert_eq!(state.visible_query(&models," FIRST "),vec![0,2]);
        assert_eq!(state.visible_query(&models,"META-"),vec![0,1]);
        state.apply_local(Action::Favorite("other-c".into()),&models);
        state.apply_local(Action::Favorite("meta-a".into()),&models);
        state.apply_local(Action::Favorite("missing".into()),&models);
        state.apply_local(Action::FavoritesOnly,&models);
        assert_eq!(state.visible_query(&models,""),vec![0,2]);
        assert_eq!(state.visible_query(&models,"meta"),vec![0]);
        state.apply_local(Action::Compare("meta-a".into()),&models);
        state.refresh("providerCatalog");
        assert_eq!(state.favorites.len(),2);
        assert!(state.comparison.is_empty());
        assert!(!state.favorites_only);
        state.refresh("configCatalog");
        assert!(state.favorites.is_empty());
    }

    #[::core::prelude::v1::test]
    fn comparison_requires_unique_model_ids_and_never_replaces_either_pick_implicitly() {
        let models=[model("a","A"),model("b","B"),model("c","C"),model("duplicate","D"),model("duplicate","Other D")];
        let mut state=Browse::default();
        for id in ["a","b","c","duplicate","missing"] {
            state.apply_local(Action::Compare(id.into()),&models);
        }
        assert_eq!(state.comparison,vec!["a".to_owned(),"b".to_owned()]);
        state.apply_local(Action::Compare("a".into()),&models);
        state.apply_local(Action::Compare("duplicate".into()),&models);
        assert_eq!(state.comparison,vec!["b".to_owned()]);
        state.apply_local(Action::Compare("c".into()),&models);
        assert_eq!(state.comparison,vec!["b".to_owned(),"c".to_owned()]);
        state.apply_local(Action::ClearComparison,&models);
        assert!(state.comparison.is_empty());
    }

    #[::core::prelude::v1::test]
    fn revealing_a_compared_model_navigates_its_page_without_changing_the_picks(){
        let models=(0..20).map(|n|model(&format!("m{n}"),"Model")).collect::<Vec<_>>();
        let mut state=Browse::default();
        state.apply_local(Action::Compare("m2".into()),&models);
        state.apply_local(Action::Compare("m17".into()),&models);
        state.apply_local(Action::Favorite("m2".into()),&models);
        state.apply_local(Action::FavoritesOnly,&models);
        assert_eq!(state.visible_query(&models,""),vec![2]);
        // The second compared model is hidden by the favorites filter.
        state.apply_local(Action::RevealCompared{id:"m17".into(),page_size:6},&models);
        assert!(!state.favorites_only);
        assert_eq!(state.offset,12);
        assert_eq!(state.comparison,vec!["m2".to_owned(),"m17".to_owned()]);
        assert!(state.favorites.contains("m2"));
        assert_eq!(&state.visible_query(&models,"")[state.offset..state.offset+6], &[12,13,14,15,16,17]);
        state.apply_local(Action::SearchChanged,&models);
        assert_eq!(state.offset,12,"an event from the cleared search cannot move the revealed page");
        state.apply_local(Action::RevealCompared{id:"m2".into(),page_size:8},&models);
        assert_eq!(state.offset,0);
        // A stale action for an unreviewed model cannot change the page.
        state.apply_local(Action::RevealCompared{id:"m19".into(),page_size:8},&models);
        assert_eq!(state.offset,0);
    }

    #[::core::prelude::v1::test]
    fn session_favorites_at_capacity_require_an_explicit_removal(){
        let models=(0..=MAX_FAVORITES).map(|n|model(&format!("m{n}"),"Model")).collect::<Vec<_>>();
        let mut state=Browse::default();
        for row in &models{state.apply_local(Action::Favorite(row.id.clone()),&models);}
        assert_eq!(state.favorites.len(),MAX_FAVORITES);
        assert!(!state.favorites.contains(&models[MAX_FAVORITES].id));
        state.apply_local(Action::Favorite(models[0].id.clone()),&models);
        state.apply_local(Action::Favorite(models[MAX_FAVORITES].id.clone()),&models);
        assert!(state.favorites.contains(&models[MAX_FAVORITES].id));
        assert!(!state.favorites.contains(&models[0].id));
        state.apply_local(Action::ClearFavorites,&models);
        assert!(state.favorites.is_empty());
    }

    #[::core::prelude::v1::test]
    fn catalog_metadata_preserves_default_effort_and_unknown_fields() {
        let row:Model=serde_json::from_value(serde_json::json!({
            "id":"model","label":"Model","isDefault":true,"efforts":["high"],"defaultEffort":"high","contextLimit":null
        })).unwrap();
        assert_eq!(row.default_effort.as_deref(),Some("high"));
        assert_eq!(row.efforts,vec!["high".to_owned()]);
        assert!(row.is_default);
        assert_eq!(row.context_limit,None);
        let unknown:Model=serde_json::from_value(serde_json::json!({
            "id":"unknown","label":"Other","isDefault":false,"efforts":[],"contextLimit":null
        })).unwrap();
        assert_eq!(unknown.default_effort,None);
        assert!(unknown.efforts.is_empty());
    }
}
