use super::*;
use musebench_platform::hosting::FailedPublicationReview;

#[derive(Clone)]
struct FailedIdentity {
    account: String,
    site: String,
    deployment: String,
    local_site: Option<String>,
    local_version: Option<String>,
    local_hash: Option<String>,
    local_revision: Option<String>,
}

impl FailedIdentity {
    fn matches(&self, session:&Session, pending:&PendingStatus) -> bool {
        session.account().id==self.account && pending.action=="Publish"
            && pending.site_id==self.site && pending.remote_id.as_ref()==Some(&self.deployment)
            && pending.local_site_id==self.local_site && pending.local_version_id==self.local_version
            && pending.local_version_hash==self.local_hash && pending.local_revision==self.local_revision
    }
}

pub(super) struct PendingFailure {
    review: FailedPublicationReview,
    identity: FailedIdentity,
    profile: Arc<OrdinaryProfile>,
    target: Selection,
    expires: Instant,
}

impl PendingFailure {
    fn current(&self, hosting:&HostingUi, profile:&Arc<OrdinaryProfile>, target:&Selection)->bool {
        Arc::ptr_eq(&self.profile,profile) && &self.target==target
            && Instant::now()<self.expires && hosting.pending_checked
            && hosting.review.is_none()
            && hosting.session.as_ref().zip(hosting.pending_status.as_ref())
                .is_some_and(|(session,pending)|self.identity.matches(session,pending))
            && self.review.matches(&self.identity.account,&self.identity.site,&self.identity.deployment)
    }
}

impl OrdinaryStartupView {
    pub(super) fn hosting_failed_prepare_control(
        &self, hosting:&HostingUi, pending:&PendingStatus, busy:bool, cx:&mut Context<Self>,
    )->Div {
        let Some(session)=hosting.session.as_ref() else{return div();};
        let Some(deployment)=pending.remote_id.as_ref() else{return div();};
        let identity=FailedIdentity { account:session.account().id.clone(),
            site:pending.site_id.clone(), deployment:deployment.clone(),
            local_site:pending.local_site_id.clone(),local_version:pending.local_version_id.clone(),
            local_hash:pending.local_version_hash.clone(),local_revision:pending.local_revision.clone() };
        let attempt=hosting.attempt;
        div().flex().flex_col().gap_1()
            .child("If Netlify reports this exact deployment failed, review the evidence before resolving its local receipt.")
            .child(Button::new("ordinary.sites.hosting.review-failed")
                .label("Review failed publication")
                .on_activate(busy || !hosting.pending_checked || hosting.review.is_some(),
                    cx.listener(move|view,_,w,cx|view.hosting_review_failed(identity.clone(),attempt,w,cx))))
    }

    fn hosting_review_failed(
        &mut self, identity:FailedIdentity, attempt:u64, w:&mut Window,cx:&mut Context<Self>,
    ) {
        let Some(target)=self.hosting_action_target(w,cx) else{return;};
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if !hosting.pending_checked || hosting.attempt!=attempt || hosting.review.is_some(){return;}
        let Some(session)=hosting.session.clone() else{return;};
        if !hosting.pending_status.as_ref().is_some_and(|pending|identity.matches(&session,pending)){return;}
        let profile=self.saved.profile.clone();
        let review_profile=profile.clone();
        let binding=target.clone();
        hosting.notice="Checking the exact pending deployment and live site without changing the receipt…".into();
        let work=cx.background_executor().spawn(async move{
            let pending=session.pending_status(&profile)?.ok_or("The pending publication changed. Refresh hosting.")?;
            if !identity.matches(&session,&pending){return Err("The pending publication changed. Refresh hosting.");}
            let expires=Instant::now()+Duration::from_secs(300);
            let review=session.review_failed_publication(&profile)?;
            if !review.matches(&identity.account,&identity.site,&identity.deployment)
                || !session.pending_status(&profile)?.is_some_and(|pending|identity.matches(&session,&pending))
            {
                return Err("The pending publication changed. Refresh hosting.");
            }
            Ok(PendingFailure{review,identity,profile:review_profile,target:binding,expires})
        });
        self.hosting_complete(target,work,w,cx,|hosting,result|match result{
            Ok(review)=>{
                hosting.failed_review=Some(review);
                hosting.notice="Review the verified failed publication before recording a local disposition.".into();
            }
            Err(error)=>{
                hosting.pending_checked=false;
                hosting.notice=error.into();
            }
        });
    }

    pub(super) fn hosting_failed_review_controls(&self,hosting:&HostingUi,busy:bool,cx:&mut Context<Self>)->Div {
        let Some(review)=hosting.failed_review.as_ref() else{return div();};
        let current=self.hosting_binding(cx).is_some_and(|target|review.current(hosting,&self.saved.profile,&target));
        let attempt=hosting.attempt;
        let mut panel=div().id("ordinary.sites.hosting.failed-review").role(Role::Group).flex().flex_col().gap_2()
            .child(div().id("ordinary.sites.hosting.failed-review.heading").role(Role::Heading)
                .child("Review failed deployment recovery"));
        if current {
            panel=panel.child(review.review.summary())
                .child("Confirmation checks the exact deployment and live site again. It records only the verified failure in this profile. A later publication needs its own separate review.");
            if let Some(source)=hosting.pending_status.as_ref().and_then(pending_source_label) {
                panel=panel.child(source);
            }
        } else {
            panel=panel.child("This review is no longer current. Discard it and refresh hosting.");
        }
        div().child(panel.child(Button::new("ordinary.sites.hosting.confirm-failed")
                .label("Record failed publication locally")
                .on_activate(busy || !current,cx.listener(move|view,_,w,cx|view.hosting_confirm_failed(attempt,w,cx))))
            .child(Button::new("ordinary.sites.hosting.cancel-failed")
                .label("Discard failed publication review")
                .on_activate(busy,cx.listener(move|view,_,w,cx|view.hosting_cancel_failed(attempt,w,cx)))))
    }

    fn hosting_cancel_failed(&mut self,attempt:u64,w:&mut Window,cx:&mut Context<Self>) {
        if self.hosting_recovery_target(w,cx).is_none(){return;}
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.attempt!=attempt || hosting.failed_review.take().is_none(){return;}
        hosting.attempt=next_hosting_attempt();
        hosting.notice="Failed publication review discarded. The pending receipt remains unresolved.".into();
        cx.notify();
    }

    fn hosting_confirm_failed(&mut self,attempt:u64,w:&mut Window,cx:&mut Context<Self>) {
        let Some(target)=self.hosting_recovery_target(w,cx) else{return;};
        let hosting=&mut self.sites.as_mut().unwrap().hosting;
        if hosting.attempt!=attempt || !hosting.failed_review.as_ref()
            .is_some_and(|review|review.current(hosting,&self.saved.profile,&target)){return;}
        let Some(session)=hosting.session.clone() else{return;};
        let Some(pending)=hosting.failed_review.take() else{return;};
        let summary=pending.review.summary();
        let profile=pending.profile;
        let local_site=target.0.clone();
        hosting.last_receipt=None;
        hosting.pending_checked=false;
        hosting.notice="Rechecking the failed deployment before updating the local receipt…".into();
        let work=cx.background_executor().spawn(async move{
            let result=pending.review.confirm(&profile);
            let status=session.pending_status(&profile);
            let history=session.publication_history(&profile,&local_site).ok();
            Ok((result,status,history))
        });
        self.hosting_complete(target,work,w,cx,move|hosting,result|match result{
            Ok((outcome,status,history))=>{
                hosting.set_publication_history(history);
                let status_error=hosting.update_pending(status);
                match outcome {
                    Ok(message)=>{
                        hosting.last_receipt=Some(format!("MuseBench Netlify hosting failure disposition\n{summary}\nResult: {message}"));
                        hosting.notice=if let Some(error)=status_error {format!("{message} {error}")}else{message};
                    }
                    Err(error)=>{
                        hosting.pending_checked=false;
                        hosting.notice=format!("{error} Refresh hosting to inspect the pending receipt before reviewing another action.");
                    }
                }
            }
            Err(error)=>{
                hosting.pending_checked=false;
                hosting.notice=error.into();
            }
        });
    }
}
