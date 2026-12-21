// The hosting panel is a projection of the actor's current session, selection
// and one-use action review. Every action rechecks its owner in the parent.
use super::*;
use gpui_kit::component::input::Input;

impl OrdinaryStartupView {
    fn hosting_copy_control(&self,kind:HostingCopyKind,id:&'static str,label:&'static str,busy:bool,cx:&mut Context<Self>)->Div {
        let Some(summary)=self.sites.as_ref().and_then(|sites|sites.hosting.copy_summary(kind)) else{return div();};
        div().child(Button::new(id).label(label)
            .on_activate(busy,cx.listener(move |view,_,window,cx|view.hosting_copy_summary(&summary,window,cx))))
    }
    fn hosting_page_controls(&self,list:HostingList,page:HostingPage,busy:bool,cx:&mut Context<Self>)->Div {
        let mut controls=div().flex().flex_wrap().gap_2().items_center();
        if page.pages<=1{return controls;}
        let key=list.key();
        let Some(sites)=self.sites.as_ref() else{return controls;};
        let attempt=sites.hosting.attempt;
        controls=controls
            .child(Button::new(SharedString::from(format!("ordinary.sites.hosting.{key}.previous")))
                .label("Previous page")
                .on_activate(busy || page.page==0,cx.listener(move |v,_,w,cx|
                    v.hosting_change_page(list,attempt,page.page,false,w,cx))))
            .child(format!("{}–{} of {} · Page {} of {}",page.start+1,page.end,page.total,page.page+1,page.pages))
            .child(Button::new(SharedString::from(format!("ordinary.sites.hosting.{key}.next")))
                .label("Next page")
                .on_activate(busy || page.page+1>=page.pages,cx.listener(move |v,_,w,cx|
                    v.hosting_change_page(list,attempt,page.page,true,w,cx))));
        controls
    }
    fn hosting_publication_history(&self, hosting:&HostingUi, busy:bool, cx:&mut Context<Self>) -> Div {
        let mut panel=div().flex().flex_col().gap_1()
            .child(div().id("ordinary.sites.hosting.publication-history.heading").role(Role::Heading)
                .child("Local publication history"))
            .child("Recorded publication attempts for this local site and connected account. These are historical receipt observations; refresh the provider's deployment list for the current live state.");
        let Some(view)=&hosting.publication_history else {
            return panel.child("Local publication history could not be verified. Refresh hosting to read it again.");
        };
        let history=&view.history;
        if history.entries.is_empty() {return panel.child("No local publication attempts recorded for this site and account.");}
        let page=HostingPage::new(history.total,view.page);
        panel=panel.child(format!("Receipts {}–{} of {} · Newest first · Page {} of {}",
            page.start+1,page.end,history.total,page.page+1,page.pages));
        let mut list=div().id("ordinary.sites.hosting.publication-history.rows").role(Role::Group)
            .aria_label("Recorded publication receipts").flex().flex_col().gap_2()
            .max_h(px(280.)).overflow_y_scroll();
        for receipt in &history.entries {
            let source=match (&receipt.local_version_id,&receipt.local_version_hash,&receipt.local_revision) {
                (Some(version),Some(hash),_)=>format!("Retained saved version {version} · Bundle SHA-256 {hash}"),
                (None,None,Some(revision))=>format!("Saved draft · Reviewed revision {revision}"),
                _=>"Original local source unavailable".into(),
            };
            let deployment=receipt.remote_id.as_ref().map_or_else(||"No verified deployment ID recorded".to_owned(),
                |id|format!("Deployment {id}"));
            list=list.child(div().id(("ordinary.sites.hosting.publication-history.row",usize::from(receipt.sequence)))
                .role(Role::Group).flex().flex_col().gap_1()
                .child(format!("Receipt {} · {}",receipt.sequence,receipt.status))
                .child(source)
                .child(format!("Netlify site {} · {deployment}",receipt.remote_site_id))
                .child(format!("Reviewed content digest: {}",receipt.content_sha256)));
        }
        panel=panel.child(list);
        if let Some(head)=view.head.filter(|_|page.pages>1) {
            let attempt=hosting.attempt;
            let total=history.total;
            panel=panel.child(div().flex().flex_wrap().gap_2()
                .child(Button::new("ordinary.sites.hosting.publication-history.previous")
                    .label("Previous history page")
                    .on_activate(busy || page.page==0,cx.listener(move|v,_,w,cx|{
                        if let Some(next)=page.page.checked_sub(1) {
                            v.hosting_history_page(attempt,page.page,head,total,next,w,cx);
                        }
                    })))
                .child(Button::new("ordinary.sites.hosting.publication-history.next")
                    .label("Next history page")
                    .on_activate(busy || page.page+1>=page.pages,cx.listener(move|v,_,w,cx|
                        v.hosting_history_page(attempt,page.page,head,total,page.page+1,w,cx)))));
        }
        panel
    }

    pub(in crate::ordinary_startup_view) fn site_hosting_panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut panel = div().id("ordinary.sites.hosting").size_full().overflow_y_scroll()
            .flex().flex_col().gap_2()
            .child(div().id("ordinary.sites.hosting.heading").role(Role::Heading).child("Netlify hosting"));
        let Some(sites) = self.sites.as_ref() else { return panel; };
        let hosting = &sites.hosting;
        let attempt=hosting.attempt;
        let busy = hosting.busy() || self.closing || self.opening;
        if !hosting.notice.is_empty() {
            panel = panel.child(div().id("ordinary.sites.hosting.notice").role(Role::Status)
                .child(hosting.notice.clone()));
        }
        panel = panel.child("Hosting credentials are used for this session only. Closing hosting discards the connection. Local launch preferences do not authorize a remote action.");
        if self.hosting_binding(cx).as_ref()!=hosting.target.as_ref() {
            return panel.child("The current saved site or planned version changed. Close hosting and reopen its saved launch setup.")
                .child(Button::new("ordinary.sites.hosting.close").label("Close hosting")
                    .on_activate(busy,cx.listener(move |v, _, w, cx|v.hosting_close(attempt,w,cx))));
        }
        if let Some(session) = hosting.session.as_ref() {
            let account = session.account();
            panel = panel.child(div().id("ordinary.sites.hosting.account").role(Role::Group).flex().flex_col().gap_1()
                .child(div().id("ordinary.sites.hosting.account.title").role(Role::Heading).child("Connected account"))
                .child(format!("{} ({})", account.label, account.id)))
                .child(Button::new("ordinary.sites.hosting.refresh")
                    .label(if hosting.review.is_some() { "Refresh hosting and discard review" } else { "Refresh hosting" })
                    .on_activate(busy || hosting.failed_review.is_some(), cx.listener(move |v, _, w, cx| v.hosting_refresh(attempt,w,cx))));
            if hosting.failed_review.is_some() {
                return panel.child(self.hosting_failed_review_controls(hosting,busy,cx))
                    .child(Button::new("ordinary.sites.hosting.close").label("Close hosting")
                        .on_activate(busy,cx.listener(move |v, _, w, cx|v.hosting_close(attempt,w,cx))));
            }
            if let Some(pending)=&hosting.pending_status {
                let heading=if hosting.pending_checked{"Unresolved hosting action"}else{"Last verified unresolved hosting action"};
                let creating=pending.action.eq_ignore_ascii_case("Create");
                let mut status=div().id("ordinary.sites.hosting.pending").role(Role::Group)
                    .flex().flex_col().gap_1()
                    .child(div().id("ordinary.sites.hosting.pending.heading").role(Role::Heading).child(heading))
                    .child(format!("Action: {}",pending.action));
                if !creating {
                    status=status.child(format!("Site ID: {}",pending.site_id));
                } else {
                    if let Some(team)=&pending.create_team_id{status=status.child(format!("Requested team ID: {team}"));}
                    if let Some(name)=&pending.create_name{status=status.child(format!("Requested site name: {name}"));}
                }
                if let Some(source)=pending_source_label(pending) {status=status.child(source);}
                if let Some(remote)=&pending.remote_id {
                    status=status.child(format!("{}: {remote}",if creating{"Netlify site ID"}else{"Deployment ID"}))
                        .child(if creating {
                            "Check this exact site ID in your Netlify dashboard."
                        } else {
                            "Refresh checks whether this exact deployment ID is ready and live."
                        });
                }else{
                    status=status.child(if creating {
                        "No verified site ID is recorded locally. Inspect the connected account and requested team in Netlify before taking further action."
                    }else{
                        "No verified deployment ID is recorded locally. Check this site ID in your dashboard before taking further action."
                    });
                }
                if pending.action=="Publish" && pending.remote_id.is_some() {
                    status=status.child(self.hosting_failed_prepare_control(hosting,pending,busy,cx));
                }
                if creating {
                    if let (Some(candidate),Some(team),Some(name))=(
                        pending.remote_id.as_ref().or(hosting.site.as_ref()).cloned(),
                        pending.create_team_id.clone(),pending.create_name.clone(),
                    ) {
                        let remote=pending.remote_id.clone();
                        status=status.child(format!("Site ID to verify: {candidate}"))
                            .child("Verification reads the exact site and checks the requested team and name. A matching site does not settle the original creation receipt.")
                            .child(Button::new("ordinary.sites.hosting.verify-create").label("Verify exact site ID")
                                .on_activate(busy || !hosting.pending_checked,cx.listener(move |view,_,window,cx|view.hosting_verify_pending_create(candidate.clone(),team.clone(),name.clone(),remote.clone(),attempt,window,cx))));
                    } else {
                        status=status.child("After inspecting Netlify, select the exact site from the list below to verify its identity against this receipt.");
                    }
                }
                panel=panel.child(status).child(self.hosting_copy_control(
                    HostingCopyKind::Pending,"ordinary.sites.hosting.copy-pending","Copy pending receipt summary",busy,cx));
            }else if !hosting.pending_checked{
                panel=panel.child("Hosting recovery status is unavailable. Refresh to check for an unresolved request before reviewing a new action.");
            }
            if hosting.last_receipt.is_some(){
                panel=panel.child(self.hosting_copy_control(
                    HostingCopyKind::Last,"ordinary.sites.hosting.copy-last","Copy last hosting receipt summary",busy,cx));
            }
            let remote_blocked=!hosting.can_review_remote();
            if let Some(review) = &hosting.review {
                let files=review.review.public_files();
                let mut reviewed=div().id("ordinary.sites.hosting.review").role(Role::Group)
                    .flex().flex_col().gap_2()
                    .child(div().id("ordinary.sites.hosting.review.title").role(Role::Heading).child("Review remote action"))
                    .child(review.review.summary());
                if let Some(source)=&review.publish_source {
                    reviewed=reviewed.child(format!("Local source: {}",source.label()));
                    if matches!(source,PublishSource::Version(_)) {
                        reviewed=reviewed.child("Publication sends the retained version's files. It does not restore or edit the current local draft.");
                    }
                }
                if !files.is_empty(){
                    let page=HostingPage::new(files.len(),review.file_page);
                    reviewed=reviewed.child(div().id("ordinary.sites.hosting.review.files").role(Role::Heading)
                        .child(format!("Reviewed public files · {}",files.len())))
                        .children(files[page.start..page.end].iter().enumerate().map(|(index,(name,bytes))|{
                            let text=format!("{name} · {bytes} bytes");
                            div().id(("ordinary.sites.hosting.review.file",page.start+index))
                                .role(Role::Label).aria_value(text.clone()).flex_none().w_full().min_w_0()
                                .overflow_x_scroll().whitespace_nowrap().child(text)
                        }))
                        .child(self.hosting_page_controls(HostingList::ReviewFiles,page,busy,cx));
                }
                panel = panel.child(reviewed
                    .child("Confirmation authorizes this reviewed Netlify action. An uncertain outcome blocks another submission. Refresh can verify a known deployment ID. If no verified ID is recorded locally, check the provider dashboard.")
                    .child(self.hosting_copy_control(
                        HostingCopyKind::Review,"ordinary.sites.hosting.copy-review","Copy review summary",busy,cx))
                    .child(Button::new("ordinary.sites.hosting.confirm").label("Confirm reviewed action")
                        .on_activate(busy || remote_blocked || review.publish_source.as_ref().is_some_and(|source|!source.current(hosting)),cx.listener(move|v, _, w, cx| v.hosting_confirm(attempt,w,cx))))
                    .child(Button::new("ordinary.sites.hosting.cancel-review").label("Discard review")
                        .on_activate(busy,cx.listener(move|v, _, w, cx| v.hosting_cancel_review(attempt,w,cx)))));
            } else {
                panel=panel.child(self.hosting_publication_history(hosting,busy,cx));
                let selected_team = hosting.team.as_deref();
                panel = panel.child(div().id("ordinary.sites.hosting.teams").role(Role::Heading).child("Netlify teams"));
                let teams=hosting.filtered_teams(cx);
                panel=panel.child(Input::new(&hosting.team_filter).aria_label("Filter Netlify teams").disabled(busy))
                    .child(format!("{} of {} teams match",teams.len(),session.teams().len()));
                if teams.is_empty() {
                    panel=panel.child(if session.teams().is_empty(){"No teams were returned for this account."}else{"No teams match the filter."});
                }
                let team_page=HostingPage::new(teams.len(),hosting.team_page);
                for team in &teams[team_page.start..team_page.end] {
                    let id = team.id.clone();
                    let selected = selected_team == Some(id.as_str());
                    panel = panel.child(Button::new(SharedString::from(format!("ordinary.sites.hosting.team.{id}")))
                        .label(format!("{} ({}){}", team.label, team.slug, if selected {" · Selected"} else {""}))
                        .on_activate(busy || selected,cx.listener(move |v, _, w, cx| v.hosting_select_team(id.clone(),attempt,w,cx))));
                }
                panel=panel.child(self.hosting_page_controls(HostingList::Team,team_page,busy,cx));
                if let Some(team)=session.teams().iter().find(|team|Some(team.id.as_str())==selected_team){
                    panel=panel.child(format!("Selected team: {} ({}) · {}",team.label,team.slug,team.id));
                }
                panel = panel.child(Input::new(&hosting.name).aria_label("New Netlify site name").disabled(busy))
                    .child(Button::new("ordinary.sites.hosting.review-create")
                        .label("Review creating an empty site")
                        .on_activate(busy || remote_blocked || selected_team.is_none(),cx.listener(move |v, _, w, cx|v.hosting_review_create(attempt,w,cx))));
                panel = panel.child(div().id("ordinary.sites.hosting.sites").role(Role::Heading).child("Netlify sites"));
                let filtered_sites=hosting.filtered_sites(cx);
                panel=panel.child(Input::new(&hosting.site_filter).aria_label("Search Netlify sites by name, domain or ID").disabled(busy))
                    .child(format!("{} of {} sites match",filtered_sites.len(),session.sites().len()));
                if filtered_sites.is_empty() {
                    panel=panel.child(if session.sites().is_empty(){"No sites were returned for this account."}else{"No sites match the search."});
                }
                let selected_site = hosting.site.as_deref();
                let chosen = session.sites().iter().find(|site| Some(site.id.as_str())==selected_site);
                let site_page=HostingPage::new(filtered_sites.len(),hosting.site_page);
                for site in &filtered_sites[site_page.start..site_page.end] {
                    let id = site.id.clone();
                    let selected = selected_site == Some(id.as_str());
                    panel = panel.child(Button::new(SharedString::from(format!("ordinary.sites.hosting.site.{id}")))
                        .label(format!("{} ({id}){}",site.name,if selected {" · Selected"} else {""}))
                        .on_activate(busy || selected,cx.listener(move |v, _, w, cx|v.hosting_select_site(id.clone(),attempt,w,cx))));
                }
                panel=panel.child(self.hosting_page_controls(HostingList::Site,site_page,busy,cx));
                if let Some(site) = chosen {
                    panel = panel.child(div().id("ordinary.sites.hosting.selection").role(Role::Group).flex().flex_col().gap_1()
                        .child(div().id("ordinary.sites.hosting.selection.title").role(Role::Heading).child(format!("Selected site: {} ({})",site.name,site.id)))
                        .child(site.url.as_ref().map_or_else(||"Public site URL unavailable".into(),|url|url.clone()))
                        .child(site.published_id.as_ref().map_or_else(||"Published deployment unavailable".into(),|id|format!("Published deployment: {id}"))));
                }
                panel = panel.child(div().id("ordinary.sites.hosting.publish-source").role(Role::Heading)
                    .child("Choose the saved local publication source"))
                    .child("The current saved draft and the planned retained version are separate publication sources.")
                    .child(Button::new("ordinary.sites.hosting.review-publish")
                        .label("Review publishing current saved draft")
                        .on_activate(busy || remote_blocked || chosen.is_none(),cx.listener(move |v, _, w, cx|
                            v.hosting_review_publish(PublishSource::Draft,attempt,w,cx))));
                if let Some(version)=hosting.planned_version.as_ref() {
                    let source=PublishSource::Version(version.clone());
                    panel=panel.child(format!("Planned local source: {}",source.label()))
                        .child("Publishing this retained version leaves the current local draft unchanged.")
                        .child(Button::new("ordinary.sites.hosting.review-publish-version")
                            .label(format!("Review publishing planned saved version {}",version.number))
                            .on_activate(busy || remote_blocked || chosen.is_none(),cx.listener(move |v, _, w, cx|
                                v.hosting_review_publish(source.clone(),attempt,w,cx))));
                }else{
                    panel=panel.child("No verified planned version is available. Close hosting, select a saved version in Launch preferences, check its files and save setup.");
                }
                panel = panel.child(Button::new("ordinary.sites.hosting.deployments")
                        .label("Read deployments for selected site")
                        .on_activate(busy || chosen.is_none(),cx.listener(move |v, _, w, cx|v.hosting_load_deployments(attempt,w,cx))));
                if let Some(site) = chosen.filter(|site| hosting.deploy_site.as_deref()==Some(site.id.as_str())) {
                    panel = panel.child(div().id("ordinary.sites.hosting.deployments.title").role(Role::Heading).child("Saved deployments"));
                    let deployments=hosting.filtered_deploys(cx);
                    let total=hosting.deployment_total();
                    panel=panel.child(Input::new(&hosting.deploy_filter).aria_label("Filter saved deployments").disabled(busy))
                        .child(format!("{} of {total} deployments match",deployments.len()));
                    let deploy_page=HostingPage::new(deployments.len(),hosting.deploy_page);
                    if deployments.is_empty() {
                        panel=panel.child(if total==0{"No deployments were returned for this site."}else{"No deployments match the filter."});
                    }
                    for deploy in &deployments[deploy_page.start..deploy_page.end] {
                        let id = deploy.id.clone();
                        let published = site.published_id.as_deref()==Some(id.as_str());
                        let ready = deploy.state=="ready";
                        let mut row = div().flex().flex_col().gap_1()
                            .child(format!("Deployment {id} · {}{}",deploy.state,if published {" · Published"} else {""}));
                        if let Some(url)=&deploy.url { row=row.child(url.clone()); }
                        row = row.child(Button::new(SharedString::from(format!("ordinary.sites.hosting.restore.{id}")))
                            .label("Review restoring deployment")
                            .on_activate(busy || remote_blocked || !ready || published,cx.listener(move |v, _, w, cx|v.hosting_review_restore(id.clone(),attempt,w,cx))));
                        panel = panel.child(row);
                    }
                    panel=panel.child(self.hosting_page_controls(HostingList::Deploy,deploy_page,busy,cx));
                }
            }
        } else {
            panel=panel.child("Available local source: Current saved draft.");
            if let Some(version)=hosting.planned_version.as_ref() {
                panel=panel.child(format!("Additional source: {}",PublishSource::Version(version.clone()).label()));
            }
            panel=panel.child("Connect an account to review a publication destination. Account, deployment and receipt details become available after connection.");
            panel = panel.child("Copy your Netlify personal access token from the official Netlify dashboard. Connect reads the current clipboard and clears it if it still matches the token. Nothing is pasted into a visible input or saved with your profile.")
                .child(Button::new("ordinary.sites.hosting.connect")
                    .label("Connect using token from clipboard")
                    .on_activate(busy,cx.listener(move |v, _, w, cx|v.hosting_connect(attempt,w,cx))));
        }
        panel.child(Button::new("ordinary.sites.hosting.close").label("Close hosting")
            .on_activate(busy,cx.listener(move |v, _, w, cx|v.hosting_close(attempt,w,cx))))
    }
}
