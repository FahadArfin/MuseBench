use super::*;
#[path = "ordinary_profile_activity.rs"]
mod model;
#[path="ordinary_profile_card.rs"]
mod card;
#[cfg(test)]
#[path = "ordinary_profile_activity_test.rs"]
mod tests;
use model::Review;

#[derive(Clone, Copy, Default, Eq, PartialEq)]
enum Period {
    #[default]
    Daily,
    Weekly,
    Cumulative,
}
#[derive(Default)]
pub(super) struct Pane {
    generation: u64,
    card: card::State,
    review: Option<Review>,
    loading: bool,
    period: Period,
    selected: usize,
    chart_focus: Option<FocusHandle>,
}

impl OrdinaryStartupView {
    pub(super) fn profile_button(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new("ordinary.profile.show")
            .ghost().icon(ShellIcon::UserRound).tooltip("Profile")
            .selected(self.section == Section::Profile)
            .accessibility_label(if self.section == Section::Profile {
                "Hide profile"
            } else {
                "Show profile"
            })
            .on_activate(
                busy,
                cx.listener(|this, _, window, cx| {
                    if !this.allow_native_navigation(window, cx) {
                        return;
                    }
                    if this.section == Section::Profile {
                        this.section = Section::Code;
                        cx.notify();
                    } else {
                        this.section = Section::Profile;
                        this.read_profile_activity(window, cx);
                    }
                }),
            )
    }
    pub(super) fn read_profile_activity(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(generation) = self.profile_activity.generation.checked_add(1) else {
            return;
        };
        self.profile_activity.generation = generation;
        self.profile_activity.review = None;
        self.profile_activity.loading = true;
        self.profile_activity.selected = 0;
        self.profile_activity.chart_focus = Some(cx.focus_handle());
        let profile = self.saved.profile.clone();
        self.load_profile_card(true, cx);
        let read_profile = profile.clone();
        let read = cx.background_executor().spawn(async move {
            let raw = OrdinaryWorker::read_profile_activity(read_profile, Instant::now() + Duration::from_secs(20))
                .ok()??;
            Review::from_source(serde_json::from_value(raw).ok()?, chrono::Local::now())
        });
        cx.spawn_in(window, async move |this, cx| {
            let review = read.await;
            let _ = this.update_in(cx, |this, _, cx| {
                if this.profile_activity.generation != generation {
                    return;
                }
                this.profile_activity.loading = false;
                if !std::sync::Arc::ptr_eq(&profile, &this.saved.profile) {
                    this.profile_activity.review = None;
                    cx.notify();
                    return;
                }
                if let Some(data) = &review {
                    this.profile_activity.selected = layout::initial_selection(this.profile_activity.period, data);
                }
                this.profile_activity.review = review;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

}

#[path = "ordinary_startup_profile_layout.rs"]
mod layout;
