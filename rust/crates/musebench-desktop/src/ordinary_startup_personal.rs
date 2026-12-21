use super::*;
use musebench_core::personal::PersonalDestination;
#[cfg(not(feature="standalone"))]
use musebench_platform::services::PlatformOutcome;
#[cfg(not(feature="standalone"))]
use gpui_kit::component::{button::ButtonVariants as _, Icon};
#[cfg(feature="standalone")]
#[path="ordinary_personal_browser.rs"]
mod browser;
#[cfg(feature="standalone")]
pub(super) use browser::{Pane, SessionBrowser};

#[cfg(not(feature="standalone"))]
impl OrdinaryStartupView {
    pub(super) fn session_browser_open(&self)->bool { false }
    pub(super) fn session_browser_button(&self,_:&mut Context<Self>)->Option<AnyElement> { None }
}

#[cfg(not(feature="standalone"))]
impl OrdinaryStartupView {
    pub(super) fn render_personal_destinations(&self, _window:&mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div()
            .id("ordinary.personal.destinations")
            .role(Role::Group)
            .aria_label("Personal")
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .id("ordinary.personal.destinations.heading")
                    .role(Role::Heading)
                    .text_xl().font_weight(FontWeight::BOLD).text_color(cx.theme().foreground)
                    .child("Personal"),
            )
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Open a Muse or Meta AI destination in your default browser."));
        for (id, label, destination, icon) in [
            (
                "ordinary.personal.external.muse",
                "Open Muse in browser",
                PersonalDestination::Bot,
                ShellIcon::Sparkles,
            ),
            (
                "ordinary.personal.external.meta",
                "Open Meta AI in browser",
                PersonalDestination::Chat,
                ShellIcon::Globe,
            ),
            (
                "ordinary.personal.external.ideas",
                "Open Muse Ideas in browser",
                PersonalDestination::Ideas,
                ShellIcon::Lightbulb,
            ),
            (
                "ordinary.personal.external.goals",
                "Open Muse Goals in browser",
                PersonalDestination::Goals,
                ShellIcon::Target,
            ),
        ] {
            panel = panel.child(div().border_b_1().border_color(cx.theme().border)
                .child(Button::new(id).ghost().w_full().h(px(46.)).px_3().rounded(px(7.))
                .accessibility_label(label).child(div().w_full().flex().items_center().gap_3()
                    .child(Icon::new(icon).size(px(18.)).text_color(cx.theme().muted_foreground))
                    .child(div().flex_1().min_w_0().text_sm().child(label))
                    .child(Icon::new(ShellIcon::ArrowUpRight).size(px(16.)).text_color(cx.theme().muted_foreground)))
                .on_activate(
                self.busy(),
                cx.listener(move |this, _, _, cx| {
                    if this.busy() || this.section != Section::Personal {
                        return;
                    }
                    let outcome = musebench_platform::windows_services::open_personal_destination(
                        &this.saved.profile,
                        destination,
                    );
                    this.status = if matches!(outcome, PlatformOutcome::Completed(())) {
                        "Windows accepted the browser request."
                    } else {
                        "Windows could not open the provider in your browser."
                    }
                    .into();
                    cx.notify();
                }),
            )));
        }
        div().w_full().flex().justify_center().py_4().child(div().w_full().max_w(px(780.)).child(panel))
    }
}
