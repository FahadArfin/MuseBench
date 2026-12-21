use super::*;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SourceRow {
    pub id: String,
    pub title: String,
    pub kind: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct WorkPage {
    pub items: Vec<SourceRow>,
    pub next: Option<String>,
}
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Review {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub digest: String,
    pub sources: usize,
}
#[derive(Default)]
pub(super) struct WorkUi {
    pub page: Option<WorkPage>,
    pub review: Option<Review>,
    pub query: String,
}

fn query(site: &SitesUi, cx: &App) -> String {
    site_label(site.work_search.read(cx).value().as_ref()).to_owned()
}

fn load<T: SitesScreen>(this: &mut T, cursor: Option<&str>, w: &mut Window, cx: &mut Context<T>) {
    if !this.can_change_site_source(w,cx) || this.site_state().selected_dirty(cx) { return; }
    let site = this.site_state();
    let query = query(site,cx);
    if let Some(key) = cursor {
        if site.work.query != query || site.work.page.as_ref().and_then(|page|page.next.as_deref()) != Some(key) {
            return;
        }
    }
    this.start_site(json!({"operation":"workSources","cursor":cursor,"query":query}), Purpose::WorkPage{query});
    cx.notify();
}
pub(super) fn valid_row(id: &str, title: &str, kind: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
        && !title.trim().is_empty()
        && title.encode_utf16().count() <= 160
        && matches!(kind, "motion" | "dashboard" | "document" | "slides")
}
pub(super) fn button<T: SitesScreen>(blocked: bool, cx: &mut Context<T>) -> Button {
    Button::new("ordinary.sites.start-from-work")
        .label("Start from Work")
        .on_activate(blocked, cx.listener(|this, _, w, cx| load(this, None, w, cx)))
}

pub(super) fn controls<T: SitesScreen>(
    this: &T,
    mut panel: Stateful<Div>,
    blocked: bool,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let state = this.site_state();
    let Some(page) = &state.work.page else {
        return panel;
    };
    let Some(revision) = state.revision.clone() else {
        return panel;
    };
    panel=panel.child(div().child("Choose a saved dashboard, document, presentation, or motion artifact to copy into a local site."));
    panel = panel.child(Input::new(&state.work_search).aria_label("Search Work to make a site").disabled(blocked))
        .child(div().flex().flex_wrap().gap_1()
            .child(Button::new("sites.work.search").label("Search saved Work")
                .on_activate(blocked,cx.listener(|this,_,w,cx|load(this,None,w,cx))))
            .child(Button::new("sites.work.clear").label("Show all saved Work")
                .on_activate(blocked,cx.listener(|this,_,w,cx| {
                    if !this.can_change_site_source(w,cx) { return; }
                    this.site_state().work_search.update(cx,|f,cx|f.set_value("",w,cx));
                    load(this,None,w,cx);
                })))
            .child(Button::new("sites.work.cancel").label("Close Work selection")
                .on_activate(state.busy(),cx.listener(|this,_,w,cx| {
                    if this.site_state().busy() || this.site_state().composing(w,cx) { return; }
                    this.site_state_mut().work = WorkUi::default();
                    this.site_state().work_search.update(cx,|f,cx|f.set_value("",w,cx));
                    cx.notify();
                }))));
    if query(state,cx) != state.work.query {
        return panel.child("Search to refresh the results for this title.");
    }
    if page.items.is_empty() {
        panel = panel.child(div().child("No shareable artifacts on this page."));
    }
    for row in &page.items {
        let id = row.id.clone();
        let revision = revision.clone();
        panel = panel.child(
            Button::new(SharedString::from(format!("sites.work.item.{}", row.id)))
                .label(format!("{} · {}", row.title, row.kind))
                .on_activate(
                    blocked,
                    cx.listener(move |this, _, w, cx| {
                        if this.can_change_site_source(w, cx)
                            && this.site_state().revision.as_ref() == Some(&revision)
                            && query(this.site_state(),cx) == this.site_state().work.query
                            && this.site_state().work.page.as_ref().is_some_and(|p|p.items.iter().any(|row|row.id==id))
                        {
                            this.start_site(
                                json!({"operation":"workReview","id":id,"revision":revision}),
                                Purpose::WorkReview {
                                    id: id.clone(),
                                    revision: revision.clone(),
                                },
                            );
                            cx.notify();
                        }
                    }),
                ),
        );
    }
    if let Some(cursor) = page.next.clone() {
        panel = panel.child(
            Button::new("sites.work.more")
                .label("More saved Work artifacts")
                .on_activate(
                    blocked,
                    cx.listener(move |this, _, w, cx| {
                        load(this,Some(&cursor),w,cx)
                    }),
                ),
        );
    }
    if let Some(review) = state.work.review.clone() {
        panel=panel.child(div().child(format!("{} · {} source annotations. The new site will contain the artifact and its annotations.",review.title,review.sources)))
            .child(Button::new("sites.work.copy").label("Create site from this artifact")
            .on_activate(blocked,cx.listener(move |this,_,w,cx|{if this.can_change_site_source(w,cx)
                && !this.site_state().selected_dirty(cx) && query(this.site_state(),cx)==this.site_state().work.query
                && this.site_state().revision.as_ref()==Some(&revision) && this.site_state().work.review.as_ref().is_some_and(|r|r.id==review.id && r.digest==review.digest){
                this.start_site(json!({"operation":"workCopy","id":review.id,"digest":review.digest,"revision":revision}),
                    Purpose::WorkCopy{revision:revision.clone()});cx.notify();}})));
    }
    panel
}
