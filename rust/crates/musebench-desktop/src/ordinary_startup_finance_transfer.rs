use super::{finance_text, FinanceBrowse, OrdinaryStartupView};
use crate::{
    accessibility::DirectButtonActivation,
    platform_runtime::chosen::{Choice, Chooser, FinanceExportFolder},
};
use gpui_kit::{component::button::Button, *};
use musebench_platform::ordinary_profile::FinanceTransferReview;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Local,
    CurrentBanks,
    Archive,
}

fn offered(state: &serde_json::Value, scope: Scope) -> bool {
    if state["hasTransferData"] != true {
        return false;
    }
    let flag = match scope {
        Scope::Local => "hasLocalTransferData",
        Scope::CurrentBanks => "hasSavedBankStatements",
        Scope::Archive => "hasArchivedStatements",
    };
    state[flag] == true
}

// Read-only display can omit unsupported legacy fields. Transfer performs
// separate validation against the original records before offering a copy.
pub(super) fn read_only_guidance(state: &serde_json::Value) -> &'static str {
    if state["readOnlyReason"] == "legacyProviderProjection" {
        if [Scope::Local, Scope::CurrentBanks, Scope::Archive]
            .into_iter()
            .any(|scope| offered(state, scope))
        {
            "Some saved Finance fields use an unsupported format. Compatible history is read-only, so editing, bank actions and sharing with Muse are unavailable. You can review an encrypted export below. Incomplete records may prevent export."
        } else {
            "Some saved Finance fields use an unsupported format. Compatible history is read-only, so editing, bank actions and sharing with Muse are unavailable. No records are currently eligible for export here. Keep the original data and open the full workspace to review compatibility."
        }
    } else {
        "Finance history is read-only. Editing, bank actions and sharing with Muse are unavailable. Review any available encrypted export options below."
    }
}

#[derive(Default)]
pub(super) struct Transfer {
    review: Option<Arc<FinanceTransferReview>>,
    fence: Option<Arc<AtomicBool>>,
    choosing: bool,
    message: String,
    message_dismissible: bool,
}
impl Transfer {
    pub(super) fn has_review(&self) -> bool {
        self.review.is_some()
    }
    pub(super) fn choosing(&self) -> bool {
        self.choosing
    }
    fn revoke(&mut self) {
        if let Some(fence) = self.fence.take() {
            fence.store(false, Ordering::Release);
        }
        self.review = None;
    }
}
impl Drop for Transfer {
    fn drop(&mut self) {
        self.revoke();
    }
}

impl FinanceBrowse {
    fn can_review_transfer(&self) -> bool {
        !self.busy
            && !self.requires_reopen
            && !self.muse.active()
            && !self.csv.active()
            && !self.settings.active()
            && !self.banks.active()
            && !self.sources.active_review()
            && self.owner.is_some()
            && self
                .state
                .as_ref()
                .is_some_and(|v| v["hasTransferData"] == true)
    }
    fn review_transfer(&mut self, scope: Scope, cx: &mut Context<OrdinaryStartupView>) {
        if !self.can_review_transfer()
            || !self
                .state
                .as_ref()
                .is_some_and(|state| offered(state, scope))
        {
            return;
        }
        let Some(revision) = self.state.as_ref().and_then(|v| v["revision"].as_i64()) else {
            return;
        };
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        self.busy = true;
        self.transfer.message.clear();
        self.transfer.message_dismissible = false;
        let generation = self.generation;
        let job = cx.background_executor().spawn(async move {
            let result = match scope {
                Scope::Local => owner.review_transfer(revision, false),
                Scope::CurrentBanks => owner.review_transfer(revision, true),
                Scope::Archive => owner.review_archived_transfer(revision),
            };
            (owner, result)
        });
        cx.spawn(async move |this,cx|{
            let (owner,result)=job.await;
            let _=this.update(cx,|this,cx|{
                let f=&mut this.finance;
                if f.generation!=generation{return;}
                f.owner=Some(owner);
                match result {
                    Ok(review)=>{
                        f.transfer.review=Some(Arc::new(review));
                        f.transfer.fence=Some(Arc::new(AtomicBool::new(true)));
                    },
                    Err(musebench_platform::ordinary_profile::FinancePublicationError::Stale) => {
                        f.busy = false;
                        f.transfer.message = "The saved records changed. Refresh Finance and review the export again.".into();
                    }
                    Err(_) => {
                        f.busy = false;
                        f.transfer.message = if f.read_only() {
                            "The full selection could not be verified for encrypted transfer. No records were exported."
                        } else {
                            "This Finance selection could not be reviewed. Refresh and check the saved data."
                        }.into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn cancel_transfer(&mut self, cx: &mut Context<OrdinaryStartupView>) {
        if self.transfer.choosing {
            return;
        }
        self.transfer.revoke();
        self.busy = false;
        self.transfer.message = "Export review cancelled.".into();
        self.transfer.message_dismissible = true;
        cx.notify();
    }
    fn choose_transfer(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.transfer.choosing || self.requires_reopen {
            return;
        }
        let Some(review) = self.transfer.review.clone() else {
            return;
        };
        let Some(fence) = self.transfer.fence.clone() else {
            return;
        };
        let Some(mut owner) = self.owner.take() else {
            return;
        };
        let Ok(mut picker) = Chooser::<FinanceExportFolder>::open(window, cx) else {
            self.owner = Some(owner);
            self.transfer.message = "The export folder dialog could not open.".into();
            cx.notify();
            return;
        };
        self.transfer.choosing = true;
        self.writing = true;
        let generation = self.generation;
        self.transfer.message = "Choose a folder for a new Finance transfer.".into();
        self.transfer.message_dismissible = false;
        cx.spawn_in(window,async move |this,cx| {
            let mut result=("Finance export cancelled.".to_owned(), true);
            loop {
                let step=this.update_in(cx,|this,window,cx|{
                    let f=&this.finance;
                    let current=!this.closing && f.generation==generation && fence.load(Ordering::Acquire)
                        && f.transfer.review.as_ref().is_some_and(|held|Arc::ptr_eq(held,&review));
                    picker.poll(current,window,cx)
                });
                match step {
                    Ok(Choice::Selected(folder,grant))=>{
                        let selected=review.clone();let current=fence.clone();
                        let done=cx.background_executor().spawn(async move {
                            let result=owner.export_transfer(&selected,&folder,||current.load(Ordering::Acquire)&&grant.is_current());
                            (owner,result)
                        }).await;
                        owner=done.0;
                        result=match done.1 {
                            Ok(name)=>(format!("Finance transfer created: {name}."), true),
                            Err(musebench_platform::ordinary_profile::FinancePublicationError::Stale)=>
                                ("The saved records or export selection changed. Review the export again; an incomplete folder may remain in the chosen location.".into(), false),
                            Err(musebench_platform::ordinary_profile::FinancePublicationError::Rejected)=>
                                ("The Finance export could not be prepared. Check the chosen folder for an incomplete transfer before trying again.".into(), false),
                            Err(musebench_platform::ordinary_profile::FinancePublicationError::Unknown)=>
                                ("The Finance export could not be confirmed. Check the chosen folder before trying again.".into(), false),
                        };
                        picker.finish();
                    },
                    Ok(Choice::Cancelled) if picker.failed()=>{
                        result=("The selected export folder could not be verified. Choose a folder and review the export again.".into(), false);
                    },
                    Ok(Choice::Closed)|Err(_)=>break,
                    Ok(Choice::Pending|Choice::Cancelled)=>{}
                }
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            fence.store(false,Ordering::Release);
            let _=this.update(cx,|this,cx|{
                let f=&mut this.finance;
                if f.generation==generation {
                    f.owner=Some(owner);f.transfer.revoke();f.transfer.choosing=false;
                    f.busy=false;f.writing=false;f.transfer.message=result.0;f.transfer.message_dismissible=result.1;
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn transfer_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div().flex().flex_col().gap_2();
        if !self.transfer.message.is_empty() {
            panel = panel.child(self.finance_notice(
                "startup.finance.export.message",
                &self.transfer.message, self.transfer.message_dismissible, |f| &mut f.transfer.message, cx,
            ));
        }
        if !self.can_review_transfer() {
            return panel;
        }
        let state = self.state.as_ref().unwrap();
        if self.read_only() {
            panel = panel.child(finance_text(
                "startup.finance.export.history",
                Role::Group,
                "Export checks the original fields for every selected record. Incomplete records can prevent a transfer. Your saved history stays unchanged.",
            ));
        }
        if offered(state, Scope::Local) {
            panel = panel.child(
                Button::new("startup.finance.export.local")
                    .label("Review CSV and budgets export")
                    .on_activate(
                        false,
                        cx.listener(|this, _, _, cx| {
                            if !this.busy() {
                                this.finance.review_transfer(Scope::Local, cx);
                            }
                        }),
                    ),
            );
        }
        if offered(state, Scope::CurrentBanks) {
            panel = panel.child(
                Button::new("startup.finance.export.bank")
                    .label("Review export with disconnected bank statements")
                    .on_activate(
                        false,
                        cx.listener(|this, _, _, cx| {
                            if !this.busy() {
                                this.finance.review_transfer(Scope::CurrentBanks, cx);
                            }
                        }),
                    ),
            );
        }
        if offered(state, Scope::Archive) {
            panel = panel.child(
                Button::new("startup.finance.export.archive")
                    .label("Review previously imported statements export")
                    .on_activate(
                        false,
                        cx.listener(|this, _, _, cx| {
                            if !this.busy() {
                                this.finance.review_transfer(Scope::Archive, cx);
                            }
                        }),
                    ),
            );
        }
        panel
    }
    pub(super) fn transfer_review_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let Some(review) = &self.transfer.review else {
            return div();
        };
        div().flex().flex_col().gap_2()
            .child(finance_text("startup.finance.export.review",Role::Group,review.summary().to_owned()))
            .child("The encrypted transfer is saved in a new folder for this Windows account. Any included bank statements remain disconnected from their provider.")
            .child(finance_text("startup.finance.export.status",Role::Group,self.transfer.message.clone()))
            .child(Button::new("startup.finance.export.choose").label("Choose folder and export").on_activate(self.transfer.choosing,cx.listener(|this,_,w,cx|this.finance.choose_transfer(w,cx))))
            .child(Button::new("startup.finance.export.cancel").label("Cancel export").on_activate(self.transfer.choosing,cx.listener(|this,_,_,cx|this.finance.cancel_transfer(cx))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[::core::prelude::v1::test]
    fn legacy_read_only_guidance_tracks_eligible_transfer_choices() {
        let mut state = json!({
            "readOnly": true,
            "readOnlyReason": "legacyProviderProjection",
            "hasTransferData": false,
            "hasLocalTransferData": true
        });
        assert!(read_only_guidance(&state).contains("No records are currently eligible"));
        state["hasTransferData"] = json!(true);
        assert!(read_only_guidance(&state).contains("review an encrypted export"));
        state["hasLocalTransferData"] = json!(false);
        state["hasArchivedStatements"] = json!(true);
        assert!(read_only_guidance(&state).contains("review an encrypted export"));
        state["readOnlyReason"] = json!("unknown");
        assert!(read_only_guidance(&state).starts_with("Finance history is read-only"));
    }

    #[::core::prelude::v1::test]
    fn archived_statements_are_a_separate_explicit_choice() {
        let empty = json!({"hasTransferData":false,"hasArchivedStatements":true});
        assert!(!offered(&empty, Scope::Archive));
        let archived = json!({"hasTransferData":true,"hasArchivedStatements":true,"hasSavedBankStatements":false,"hasLocalTransferData":false});
        assert!(offered(&archived, Scope::Archive));
        assert!(!offered(&archived, Scope::CurrentBanks));
        assert!(!offered(&archived, Scope::Local));
    }
}
