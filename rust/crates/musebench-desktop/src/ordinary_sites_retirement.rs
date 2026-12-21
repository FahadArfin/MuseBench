// Retiring a version is a distinct, owner-bound local review. The saved
// bundle remains on disk, and the current draft, newest recovery version
// and any publication dependency are protected by the actor.
use super::*;

#[derive(Clone)]
pub(super) struct Request {
    pub(super) owner: SourceOwner,
    version: Version,
    previous: Vec<Version>,
}
#[derive(Clone)]
pub(super) struct Review {
    pub(super) request: Request,
    digest: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    revision: String,
    item: Item,
    version: Version,
    digest: String,
}

impl Review {
    pub(super) fn includes(&self, version: &Version) -> bool { &self.request.version == version }
}

impl Request {
    fn eligible(&self, site: &SitesUi, cx: &App) -> bool {
        site.local_editor && !site.busy() && !site.unknown && site.history_compare.is_none() && !site.selected_dirty(cx)
            && site.source_owner().as_ref() == Some(&self.owner)
            && self.version.hash != self.owner.draft_hash
            && self.version.status.as_deref() == Some("saved")
            && self.previous.first().is_some_and(|latest| latest.id != self.version.id)
            && self.previous.iter().any(|row| row == &self.version)
            && site.versions.as_ref().is_some_and(|(r, rows)| r == &self.owner.revision && rows == &self.previous)
            && site.items.iter().any(|row| row.id == self.owner.id && row.saved_status == Some(SavedStatus::Draft))
    }
    fn params(&self, operation: &str) -> Value {
        json!({"operation":operation,"revision":self.owner.revision,
            "id":self.owner.id,"draftHash":self.owner.draft_hash,
            "versionId":self.version.id,"versionHash":self.version.hash})
    }
    pub(super) fn matches_postimage(&self, site: &SitesUi, result: &Versions) -> bool {
        result.revision != self.owner.revision && site.source_owner().as_ref() == Some(&self.owner)
            && result.item.id == self.owner.id && result.item.draft_hash == self.owner.draft_hash
            && site.selected.as_ref().is_some_and(|item|
                item.title == result.item.title && item.description == result.item.description)
            && result.versions.len() + 1 == self.previous.len()
            && self.previous.iter().filter(|row| row.id != self.version.id).eq(result.versions.iter())
    }
}

pub(super) fn accept_review(site: &mut SitesUi, request: Request, value: Value, cx: &App) {
    let result = serde_json::from_value::<Receipt>(value).ok().filter(|v|
        request.eligible(site,cx) && v.revision == request.owner.revision
        && v.item.id == request.owner.id && v.item.draft_hash == request.owner.draft_hash
        && site.selected.as_ref().is_some_and(|item| item.title==v.item.title && item.description==v.item.description)
        && v.version == request.version && valid_hash(&v.digest));
    if let Some(result) = result {
        site.retirement = Some(Review {request,digest:result.digest});
        site.message = "Review the exact saved version before retiring it.".into();
    } else {
        site.retirement = None;
        site.message = "The saved version could not be verified for retirement. Reload saved versions.".into();
    }
}

pub(super) fn controls<T: SitesScreen>(
    this: &T, mut panel: Stateful<Div>, index: usize, version: &Version,
    blocked: bool, cx: &mut Context<T>,
) -> Stateful<Div> {
    let site = this.site_state();
    let Some(owner) = site.source_owner() else { return panel; };
    let Some((_,previous))=site.versions.as_ref() else {return panel;};
    let request = Request{owner,version:version.clone(),previous:previous.clone()};
    let eligible = request.eligible(site,cx);

    if let Some(review) = site.retirement.as_ref().filter(|r|
        r.request.owner == request.owner && r.request.version == request.version
        && r.request.previous == request.previous)
    {
        let confirmed = review.clone();
        let cancelled = review.clone();
        let retained = request.previous.iter().filter(|row| row.id != request.version.id).cloned().collect::<Vec<_>>();
        let older_number = retained.len() as u64 + 1;
        let numbering = next_version_number(&retained).map_or_else(||
            "Existing version numbers remain unchanged. Native version numbering is exhausted.".to_owned(),
            |next| format!("Existing version numbers remain unchanged. The next native version number will be {next}."));
        let older_warning = if retained.iter().any(|row| row.number == older_number) {
            format!("Older MuseBench apps may try to create Version {older_number} from the remaining count, which already exists. A duplicate number can prevent later import. Create new versions in the current native app.")
        } else {
            "Older MuseBench apps may number from the remaining count and eventually reuse a retained version number. Duplicate numbers can prevent later import. Create new versions in the current native app.".into()
        };
        panel = panel.child(div().id("ordinary.sites.version.retire.review").role(Role::Group)
            .flex().flex_col().gap_1()
            .child(format!("Retire Version {} · {}",version.number,version.label.as_deref().unwrap_or("Unnamed")))
            .child("Retiring removes this version from the saved version list and frees one slot. The saved file bundle remains on disk, but this version will no longer be available through the list. The current draft and newest saved version stay available.")
            .child(numbering)
            .child(older_warning)
            .child(Button::new("ordinary.sites.version.retire.confirm")
                .label("Retire this reviewed version")
                .on_activate(blocked || !eligible || this.preview_active(), cx.listener(move |view,_,w,cx| {
                    let site = view.site_state();
                    if view.site_actions_blocked() || view.preview_active()
                        || site.composing(w,cx) || !confirmed.request.eligible(site,cx)
                        || !site.retirement.as_ref().is_some_and(|live|
                            live.digest == confirmed.digest && live.request.owner == confirmed.request.owner
                                && live.request.version == confirmed.request.version
                                && live.request.previous == confirmed.request.previous)
                    { return; }
                    let mut params = confirmed.request.params("retireVersion");
                    params["digest"]=json!(confirmed.digest);
                    view.start_site(params,Purpose::VersionRetire{request:confirmed.request.clone()});
                    cx.notify();
                })))
            .child(Button::new("ordinary.sites.version.retire.cancel").label("Cancel retirement")
                .on_activate(blocked,cx.listener(move |view,_,_,cx|{
                    let site = view.site_state_mut();
                    if site.retirement.as_ref().is_some_and(|live| live.digest == cancelled.digest
                        && live.request.owner == cancelled.request.owner && live.request.version == cancelled.request.version) {
                        site.retirement = None;
                        cx.notify();
                    }
                }))));
    } else if eligible {
        panel = panel.child(Button::new(SharedString::from(format!("ordinary.sites.version.{index}.retire")))
            .label(format!("Review retiring version {}",version.number))
            .on_activate(blocked || this.preview_active(),cx.listener(move |view,_,w,cx| {
                let site = view.site_state();
                if view.site_actions_blocked() || view.preview_active() || site.composing(w,cx)
                    || !request.eligible(site,cx) { return; }
                view.start_site(request.params("reviewRetireVersion"),Purpose::RetireReview{request:request.clone()});
                cx.notify();
            })));
    }
    panel
}
