use super::*;
#[derive(Default)]
pub(super) struct WorkPanel {
    items: Vec<Value>,
    listed: bool,
    query:String,
    next: Option<String>,
    candidate: Option<String>,
    source: Option<Value>,
    target: Option<Value>,
    confirm_replace: bool,
    copied: Option<Value>,
}
impl WorkPanel {
    pub(super) fn is_listed(&self)->bool { self.listed }
    pub(super) fn reviewing(&self)->bool {
        self.listed || self.source.is_some() || self.target.is_some() || self.copied.is_some()
    }
}
impl ShareUi {
    pub(super) fn work_receive(
        &mut self,
        purpose: Purpose,
        reply: &Value,
        view: &Value,
        window:&mut Window,
        cx:&mut App,
    ) -> Result<(), HostError> {
        let changed = matches!(purpose, Purpose::PublishWork | Purpose::CopyToWork);
        let error = || {
            if changed {
                HostError::UnknownOutcome
            } else {
                HostError::Rejected
            }
        };
        let target = self
            .work
            .source
            .clone()
            .or_else(|| self.work.target.clone())
            .or_else(|| {
                view["page"]["id"]
                    .is_string()
                    .then(|| json!({"id":view["page"]["id"],"revision":view["page"]["revision"]}))
            });
        if purpose == Purpose::WorkList {
            let items = reply["work"]["items"]
                .as_array()
                .filter(|rows| {
                    rows.len() <= 50
                        && rows.iter().all(|r| {
                            r["id"].as_str().is_some_and(|id| id.len() == 36)
                                && r["title"].as_str().is_some_and(|title| title.len() <= 640)
                                && matches!(
                                    r["kind"].as_str(),
                                    Some("document" | "slides" | "motion" | "dashboard")
                                )
                        })
                })
                .ok_or_else(error)?;
            let next = &reply["work"]["next"];
            if !next.is_null() && !next.as_str().is_some_and(|s| s.len() <= 256) {
                return Err(error());
            }
            self.reset();
            self.work = WorkPanel {
                items: items.clone(),
                listed: true,
                query:reply["work"]["query"].as_str().unwrap_or("").to_owned(),
                next: next.as_str().map(str::to_owned),
                target,
                ..Default::default()
            };
            return Ok(());
        }
        let a = &reply["artifact"];
        if !matches!(
            a["kind"].as_str(),
            Some("dashboard" | "motion" | "slides" | "document")
        ) || a["title"].as_str().is_none()
        {
            return Err(error());
        }
        let candidate = if purpose == Purpose::WorkReview {
            let id = reply["work"]["id"]
                .as_str()
                .filter(|id| self.work.items.iter().any(|r| r["id"] == *id))
                .ok_or_else(error)?;
            Some(id.to_owned())
        } else {
            None
        };
        let source = if candidate.is_none() {
            let source = &reply["source"];
            if view["page"]["id"] != source["id"]
                || view["page"]["revision"] != source["revision"]
                || view["page"]["type"] != "artifact"
                || !view["snapshot"]["pages"].as_array().is_some_and(|rows| {
                rows.iter().any(|r| {
                    r["id"] == source["id"]
                        && r["revision"] == source["revision"]
                        && r["type"] == "artifact"
                })
            }) {
                return Err(error());
            }
            Some(source.clone())
        } else {
            None
        };
        let copied = if purpose == Purpose::CopyToWork {
            let item = &reply["copied"];
            if !item["id"].as_str().is_some_and(|id| id.len() == 36)
                || item["title"] != a["title"]
                || !matches!(
                    item["team"].as_str(),
                    Some(
                        "finance"
                            | "marketing"
                            | "analytics"
                            | "sales"
                            | "operations"
                            | "engineering"
                    )
                )
            {
                return Err(error());
            }
            Some(item.clone())
        } else {
            None
        };
        let artifact=musebench_core::work::legacy_artifact::Artifact::from_value(a).map_err(|_|error())?;
        self.reset();
        self.data=crate::ordinary_artifact_data::ArtifactData::open(&artifact,window,cx);
        self.artifact_lines = artifact_lines(artifact.value());
        self.work = WorkPanel {
            candidate,
            target: if purpose == Purpose::WorkReview {
                target
            } else {
                None
            },
            source,
            copied,
            ..Default::default()
        };
        Ok(())
    }
}
pub(super) trait SpacesWork: SpacesScreen {
    fn spaces_work(
        &self,
        mut panel: Stateful<Div>,
        state: &Value,
        serial: u64,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let share = &self.spaces_ui().share;
        let work = &share.work;
        if matches!(
            state["snapshot"]["self"]["role"].as_str(),
            Some("owner" | "editor")
        ) {
            panel = panel.child(
                Button::new("ordinary.spaces.work.library")
                    .label("Choose Work artifact to publish")
                    .on_activate(
                        blocked,
                        cx.listener(move |this, _, w, cx| {
                            this.spaces_ui().work_search.update(cx, |input,cx| input.set_value("",w,cx));
                            this.spaces_ui_mut().scheduled_work_search=None;
                            this.start_spaces(
                                json!({"operation":"listWork","serial":serial,"cursor":null}),
                                Purpose::WorkList,
                            );
                            cx.notify();
                        }),
                    ),
            );
        }
        if work.listed {
            let input=&self.spaces_ui().work_search;
            let typed=input.read(cx).value();
            panel=panel.child(Input::new(input).aria_label("Search private Work to publish"));
            if typed.encode_utf16().count()>500 {
                return panel.child("Search supports up to 500 characters.");
            }
            if typed.as_ref()!=work.query {
                if self.spaces_ui().busy(){
                    return panel.child("Searching saved Work…");
                }
                let query=typed.to_string();
                return panel.child(Button::new("ordinary.spaces.work.search")
                    .label("Search private Work")
                    .on_activate(blocked,cx.listener(move|this,_,_,cx|{
                        this.spaces_ui_mut().scheduled_work_search=None;
                        this.start_spaces(json!({"operation":"listWork","serial":serial,"cursor":null,"query":query}),Purpose::WorkList);
                        cx.notify();
                    })));
            }
            if work.items.is_empty() {
                panel=panel.child(if typed.is_empty() { "No saved Work artifacts are available to publish." } else {"No saved work matches your search."});
            }
            for item in work.items.iter().skip(share.offset).take(8) {
                let id = item["id"].as_str().unwrap_or("").to_owned();
                let title = item["title"].as_str().unwrap_or("Work item");
                panel = panel.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.spaces.work.review.{id}"
                    )))
                    .label(format!("Review {title}"))
                    .on_activate(
                        blocked,
                        cx.listener(move |this, _, _, cx| {
                            this.start_spaces(
                                json!({"operation":"reviewWork","serial":serial,"workId":id}),
                                Purpose::WorkReview,
                            );
                            cx.notify();
                        }),
                    ),
                );
            }
            panel = self.share_pages(panel, work.items.len(), cx);
            if let Some(cursor) = work.next.clone() {
                let query=work.query.clone();
                panel = panel.child(
                    Button::new("ordinary.spaces.work.more")
                        .label("Next Work library page")
                        .on_activate(
                            blocked,
                            cx.listener(move |this, _, _, cx| {
                                this.start_spaces(
                                    json!({"operation":"listWork","serial":serial,"cursor":cursor,"query":query}),
                                    Purpose::WorkList,
                                );
                                cx.notify();
                            }),
                        ),
                );
            }
        }
        if let Some(id) = work.candidate.clone() {
            let new_id = id.clone();
            panel=panel.child(Button::new("ordinary.spaces.work.publish").label("Publish as new shared page").on_activate(blocked,cx.listener(move|this,_,_,cx|{
                this.start_spaces(json!({"operation":"publishWork","serial":serial,"workId":new_id,"pageId":null,"expectedRevision":null}),Purpose::PublishWork);cx.notify();
            })));
            if let Some(target) = &work.target {
                if let Some(page) = state["snapshot"]["pages"].as_array().and_then(|rows| {
                    rows.iter()
                        .find(|p| p["id"] == target["id"] && p["revision"] == target["revision"])
                }) {
                    let key = page["id"].clone();
                    let revision = page["revision"].clone();
                    let title = page["title"].as_str().unwrap_or("Page");
                    let confirmed = work.confirm_replace;
                    let label = if confirmed {
                        format!("Confirm replacement of {title}, revision {revision}")
                    } else {
                        format!("Replace {title}, revision {revision}")
                    };
                    panel=panel.child(Button::new("ordinary.spaces.work.replace").label(label).on_activate(blocked,cx.listener(move|this,_,_,cx|{
                        if confirmed{this.start_spaces(json!({"operation":"publishWork","serial":serial,"workId":id,"pageId":key,"expectedRevision":revision}),Purpose::PublishWork);}
                        else{this.spaces_ui_mut().share.work.confirm_replace=true;}cx.notify();
                    })));
                }
            }
        }
        if let Some(copy) = &work.copied {
            panel = panel.child(format!(
                "Private copy of {} saved in {}.",
                copy["title"].as_str().unwrap_or("artifact"),
                copy["team"].as_str().unwrap_or("Work")
            ));
        } else if let Some(source) = &work.source {
            for team in [
                "finance",
                "operations",
                "marketing",
                "sales",
                "analytics",
                "engineering",
            ] {
                let id = source["id"].clone();
                let rev = source["revision"].clone();
                panel=panel.child(Button::new(SharedString::from(format!("ordinary.spaces.copy.{team}"))).label(format!("Copy to {team} Work")).on_activate(blocked,cx.listener(move|this,_,_,cx|{
                    this.start_spaces(json!({"operation":"copyToWork","serial":serial,"pageId":id,"expectedRevision":rev,"team":team}),Purpose::CopyToWork);cx.notify();
                })));
            }
        }
        panel
    }
}
impl<T: SpacesScreen> SpacesWork for T {}
