use super::{FinanceBrowse, OrdinaryStartupView, finance_text};
use crate::accessibility::DirectButtonActivation;
use gpui_kit::{component::button::Button, *};
use musebench_platform::ordinary_profile::FinancePublicationError;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Sources {
    listing: Option<Value>,
    selected: Option<Value>,
    clear: Option<Value>,
    message: String,
    message_dismissible: bool,
}
impl Sources {
    pub(super) fn active_review(&self) -> bool { self.selected.is_some() || self.clear.is_some() }
    pub(super) fn reset_reviews(&mut self) {
        self.listing = None;
        self.selected = None;
        self.clear = None;
    }
}
impl FinanceBrowse {
    // Accounts only supplies a source identity. Fetch the protected current
    // inventory for its removal counts before even offering confirmation.
    pub(super) fn review_csv_source(
        &mut self, revision: i64, id: &str, institution: &str,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen || self.modal_active() || self.read_only()
            || self.example.is_some() || self.activity.opened() || self.sources.active_review()
            || !self.table.as_ref().is_some_and(|t| t.shows_csv(revision, id, institution))
            || !self.state.as_ref().is_some_and(|s| {
                s["revision"].as_i64() == Some(revision) && s["linkPending"] != true
            })
        {
            return;
        }
        self.source_request_for(json!({"operation":"sources"}),
            Some((revision, id.to_owned(), institution.to_owned())), cx);
    }

    fn source_request(&mut self, p: Value, cx: &mut Context<OrdinaryStartupView>) {
        self.source_request_for(p, None, cx);
    }

    fn source_request_for(
        &mut self, p: Value, target: Option<(i64, String, String)>,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.requires_reopen || self.owner.is_none() {
            return;
        }
        let op = p["operation"].as_str().unwrap_or("").to_owned();
        if matches!(op.as_str(), "removeSource" | "clearLocal") {
            self.discard_import_review();
        }
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.writing = matches!(op.as_str(), "removeSource" | "clearLocal");
        self.busy = true;
        self.sources.message.clear();
        self.sources.message_dismissible = false;
        self.sources.selected = None;
        self.sources.clear = None;
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            let result = owner.source_action(&p);
            (owner, result)
        });
        cx.spawn(async move |this,cx|{
            let (owner,result)=task.await;
            let _=this.update(cx,|this,cx|{
                let f=&mut this.finance;
                if f.generation!=generation{return;}
                f.owner=Some(owner);f.busy=false;f.writing=false;
                match (op.as_str(),result){
                    ("sources",Ok(Some(v)))=>{
                        if let Some((revision, id, institution)) = target {
                            f.sources.reset_reviews();
                            let selected = v["sources"].as_array().and_then(|rows| {
                                rows.iter().find(|row| row["id"] == id && row["institution"] == institution
                                    && row["accountCount"].is_u64() && row["transactionCount"].is_u64())
                            });
                            if v["revision"] == revision
                                && f.table.as_ref().is_some_and(|t| t.shows_csv(revision, &id, &institution))
                                && !f.read_only() && f.state.as_ref().is_some_and(|s| {
                                    s["revision"] == revision && s["linkPending"] != true
                                })
                            {
                                f.sources.selected = selected.cloned();
                            }
                            if f.sources.selected.is_none() {
                                f.sources.message = "The CSV source changed. Refresh Finance before disconnecting it.".into();
                            } else {
                                f.sources.listing = Some(v);
                            }
                        } else {
                            f.sources.listing = Some(v);
                        }
                    },
                    ("clearReview",Ok(Some(v)))=>{f.sources.listing=None;f.sources.clear=Some(v);},
                    ("clearCancel",Ok(Some(_)))=>{f.sources.message="Clear cancelled.".into();f.sources.message_dismissible=true;},
                    ("removeSource"|"clearLocal",Ok(Some(v)))=>{
                        f.sources.reset_reviews();
                        f.sources.message=if op=="removeSource"{
                            format!("Removed {} and {} transactions.",v["removed"]["institution"].as_str().unwrap_or("the selected source"),v["removed"]["transactionCount"])
                        }else{"Cleared the reviewed local Finance data.".to_owned()};
                        f.sources.message_dismissible=true;
                        f.request(cx);
                    },
                    (_,Err(FinancePublicationError::Unknown))=>{
                        f.requires_reopen=true;f.sources.reset_reviews();f.state=None;f.overview=None;
                    },
                    (_,Ok(None))=>{
                        f.sources.reset_reviews();f.sources.message="Use the full workspace to review this saved ledger.".into();
                    },
                    _=>{f.sources.reset_reviews();f.sources.message="The source review changed or could not be completed. Refresh before trying again.".into();},
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn removal_confirmation(
        &self, selected: &Value, revision: i64, cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let generation = self.generation;
        let reviewed = selected.clone();
        let name = selected["institution"].as_str().filter(|s| !s.is_empty()).unwrap_or("this CSV import");
        let description = format!(
            "Disconnect {name}? This removes {} accounts and {} transactions from Finance. Any original CSV file remains unchanged.",
            selected["accountCount"], selected["transactionCount"]
        );
        div().flex().flex_col().gap_2()
            .child(finance_text("startup.finance.remove.description", Role::Group, description))
            .child(div().flex().gap_2()
                .child(Button::new("startup.finance.source.cancel").label("Cancel")
                    .on_activate(self.busy, cx.listener(|this, _, _, cx| {
                        this.finance.sources.selected = None;
                        cx.notify();
                    })))
                .child(Button::new("startup.finance.source.confirm").label("Remove reviewed source")
                    .on_activate(self.busy || self.modal_active(), cx.listener(move |this, _, _, cx| {
                        let f = &mut this.finance;
                        if f.generation != generation || f.busy || f.read_only() || f.requires_reopen
                            || f.modal_active() || f.example.is_some() || f.activity.opened()
                            || f.sources.selected.as_ref() != Some(&reviewed)
                            || !f.sources.listing.as_ref().is_some_and(|l| l["revision"] == revision)
                            || !f.state.as_ref().is_some_and(|s| s["revision"] == revision && s["linkPending"] != true) {
                            return;
                        }
                        f.source_request(json!({
                            "operation":"removeSource", "revision":revision, "itemId":reviewed["id"],
                            "accountCount":reviewed["accountCount"], "transactionCount":reviewed["transactionCount"]
                        }), cx);
                    }))))
    }

    pub(super) fn account_review(&self, cx: &mut Context<OrdinaryStartupView>) -> Option<Div> {
        let selected = self.sources.selected.as_ref()?;
        let revision = self.state.as_ref()?["revision"].as_i64()?;
        if self.sources.listing.as_ref()?["revision"] != revision {
            return None;
        }
        Some(self.removal_confirmation(selected, revision, cx))
    }

    pub(super) fn account_source_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_wrap().gap_2();
        let Some(revision) = self.state.as_ref().and_then(|s| s["revision"].as_i64()) else {
            return panel;
        };
        if !self.sources.message.is_empty() {
            panel = panel.child(self.finance_notice("startup.finance.accounts.source.notice", &self.sources.message,
                self.sources.message_dismissible, |f| &mut f.sources.message, cx));
        }
        let generation = self.generation;
        for (id, label, import) in [
            ("startup.finance.accounts.import", "Import CSV", true),
            ("startup.finance.accounts.sources", "Manage imported sources", false),
        ] {
            let ready = move |f: &FinanceBrowse| {
                !f.busy && !f.requires_reopen && !f.read_only() && !f.modal_active()
                    && f.generation == generation && f.example.is_none()
                    && f.table.as_ref().is_some_and(|t| t.accounts()) && !f.activity.opened()
                    && f.state.as_ref().is_some_and(|s| {
                        s["revision"].as_i64() == Some(revision) && (import || s["linkPending"] != true)
                    })
            };
            panel = panel.child(Button::new(id).label(label).on_activate(
                !ready(self),
                cx.listener(move |this, _, window, cx| {
                    let f = &mut this.finance;
                    if !ready(f) {
                        return;
                    }
                    if import {
                        f.show_import(window, cx);
                    } else {
                        f.table = None;
                        if f.sources.active_review() {
                            // Preserve a pending confirmation instead of replacing it.
                            cx.notify();
                        } else {
                            f.source_request(json!({"operation":"sources"}), cx);
                        }
                    }
                }),
            ));
        }
        panel
    }

    pub(super) fn source_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().gap_2();
        let Some(revision) = self.state.as_ref().and_then(|v| v["revision"].as_i64()) else {
            return panel;
        };
        let mut actions=div().flex().gap_2().child(
                    Button::new("startup.finance.sources")
                        .label("Manage imported sources")
                        .on_activate(
                            self.busy || self.state.as_ref().is_some_and(|v| v["linkPending"] == true),
                            cx.listener(|this, _, _, cx| {
                                this.finance
                                    .source_request(json!({"operation":"sources"}), cx)
                            }),
                        ),
                );
        if !self.saved_provider() || self.state.as_ref().is_some_and(|v| v["clearEligible"] == true) {
            actions=actions.child(Button::new("startup.finance.clear.review")
                        .label("Review clearing local data")
                        .on_activate(
                            self.busy,
                            cx.listener(move |this, _, _, cx| {
                                this.finance.source_request(
                                    json!({"operation":"clearReview","revision":revision}),
                                    cx,
                                )
                            }),
                        ),
                );
        }
        panel=panel.child(actions);
        if !self.sources.message.is_empty() {
            panel = panel.child(self.finance_notice(
                "startup.finance.sources.status",
                &self.sources.message, self.sources.message_dismissible, |f| &mut f.sources.message, cx,
            ));
        }
        if let Some(review) = &self.sources.clear {
            let id = review["reviewId"].clone();
            let mut clear = review.clone();
            clear["operation"] = json!("clearLocal");
            let archived = self.state.as_ref().is_some_and(|state| state["hasArchivedStatements"] == true);
            let description = format!("Clear all {} imported sources, {} accounts, {} transactions and {} budgets{}?{}",
                review["sourceCount"],review["accountCount"],review["transactionCount"],review["budgetCount"],
                if self.saved_provider() { ", along with saved provider settings" } else { "" },
                if archived { " Your separately imported bank statements will remain available." } else { "" });
            return panel.child(finance_text("startup.finance.clear.description",Role::Group,description))
                .child(div().flex().gap_2()
                    .child(Button::new("startup.finance.clear.cancel").label("Cancel").on_activate(self.busy,cx.listener(move |this,_,_,cx|this.finance.source_request(json!({"operation":"clearCancel","revision":revision,"reviewId":id}),cx))))
                    .child(Button::new("startup.finance.clear.confirm").label("Clear reviewed Finance data").on_activate(self.busy,cx.listener(move |this,_,_,cx|this.finance.source_request(clear.clone(),cx)))));
        }
        let Some(listing) = &self.sources.listing else {
            return panel;
        };
        let Some(rows) = listing["sources"].as_array() else {
            return panel;
        };
        if listing["revision"] != revision {
            return panel.child(finance_text(
                "startup.finance.sources.changed",
                Role::Group,
                "Refresh to review the current sources.",
            ));
        }
        if rows.is_empty() {
            return panel.child(finance_text(
                "startup.finance.sources.empty",
                Role::Group,
                "No imported sources.",
            ));
        }
        if let Some(value) = &self.sources.selected {
            return panel.child(self.removal_confirmation(value, revision, cx));
        }
        for (index, row) in rows.iter().enumerate() {
            let selected = row.clone();
            let name = row["institution"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("Imported source");
            panel = panel.child(
                Button::new(SharedString::from(format!(
                    "startup.finance.source.{index}"
                )))
                .label(format!(
                    "Review {name} · {} accounts · {} transactions",
                    row["accountCount"], row["transactionCount"]
                ))
                .on_activate(
                    self.busy,
                    cx.listener(move |this, _, _, cx| {
                        this.finance.sources.selected = Some(selected.clone());
                        cx.notify();
                    }),
                ),
            );
        }
        panel
    }
}
