use super::*;
use gpui_kit::component::{Icon, ThemeStyled as _};

impl OrdinaryStartupView {
    pub(super) fn sidebar_account(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let mut footer = div()
            .id("ordinary.sidebar.account.footer")
            .role(Role::Group)
            .aria_label("Account")
            .flex().flex_col().gap_2().w_full().flex_shrink_0()
            .pt_2().border_t_1().border_color(theme.sidebar_border);

        if self.account_open {
            let mut menu = div()
                .id("ordinary.sidebar.account.menu")
                .role(Role::Group)
                .aria_label("Account menu")
                .flex().flex_col().gap_1().p_2().w_full()
                .popover_style(cx).rounded_xl().border_1().border_color(theme.border);
            for (section, id, label, icon, appearance) in [
                (Section::Profile, "ordinary.profile.show", "Profile", ShellIcon::UserRound, false),
                (Section::Appearance, "ordinary.sidebar.account.appearance", "Appearance", ShellIcon::Palette, true),
                (Section::Appearance, "ordinary.tools.appearance", "Settings", ShellIcon::Settings, false),
                (Section::Personal, "ordinary.sidebar.account.personal", "Go to Muse AI", ShellIcon::Sparkles, false),
            ] {
                if section == Section::Personal && (self.section == Section::Personal || self.saved.inputs.worker().is_some()) {
                    continue;
                }
                let blocked = busy && (appearance || section != Section::Appearance || self.billing_activity_blocks_navigation(cx));
                let selected = if appearance {
                    self.selected_settings_category() == Some("general")
                } else if section == Section::Appearance {
                    self.section == section && self.selected_settings_category().is_none()
                } else {
                    self.section == section
                };
                if section == Section::Personal {
                    menu=menu.child(div().w_full().border_t_1().border_color(theme.border).my_1());
                }
                menu = menu.child(Button::new(id).ghost().w_full().h(px(34.)).rounded_lg()
                    .accessibility_label(label).selected(selected)
                    .child(div().flex().items_center().gap_2().w_full()
                        .child(Icon::new(icon).size(px(16.)).text_color(if selected {theme.primary} else {theme.muted_foreground}))
                        .child(div().flex_1().child(label)))
                    .on_activate(blocked, cx.listener(move |view, _, window, cx| {
                        let opened = if appearance {
                            view.select_settings_category("general", window, cx)
                        } else if section == Section::Appearance {
                            view.settings_overview(window, cx)
                        } else if view.section == section {
                            true
                        } else {
                            let opened = view.navigate_local_section(section, window, cx);
                            if opened && section == Section::Profile {
                                view.read_profile_activity(window, cx);
                            }
                            opened
                        };
                        if opened {
                            view.account_open = false;
                            cx.notify();
                        }
                    })));
            }
            let duration = theme.motion.duration_normal;
            let menu = if duration.is_zero() {
                menu.into_any_element()
            } else {
                // The stable animation ID retains its clock across ordinary renders.
                menu.with_animation(
                    "ordinary.sidebar.account.enter",
                    Animation::new(duration).with_easing(|t| 1. - (1. - t).powi(3)),
                    |menu, progress| {
                        let ink = hsla(0., 0., 0., 0.28 * progress.powi(3));
                        menu.relative().top(px(5. * (1. - progress)))
                            .opacity(0.35 + 0.65 * progress)
                            .shadow(vec![
                                BoxShadow::new(px(0.), px(4.), ink).blur_radius(px(3.)).spread_radius(px(-1.)),
                                BoxShadow::new(px(0.), px(2.), ink).blur_radius(px(2.)).spread_radius(px(-2.)),
                            ])
                    },
                ).into_any_element()
            };
            footer = footer.child(menu);
        }

        let mut avatar = self.local_avatar(30.).into_any_element();
        let mut title=self.profile_title();
        #[cfg(feature="standalone")]
        if let Some((name,photo))=self.meta_identity(){
            title=name;
            if let Some(photo)=photo{avatar=img(photo).size(px(30.)).rounded_full().into_any_element();}
        }
        let trigger = Button::new("ordinary.sidebar.account.toggle")
            .ghost().w_full().h(px(42.)).rounded_lg().toggled(self.account_open)
            .accessibility_label(if self.account_open { "Close account menu" } else { "Open account menu" })
            .child(div().flex().items_center().gap_2().w_full()
                .child(avatar)
                .child(div().flex_1().min_w_0().text_ellipsis().whitespace_nowrap()
                    .font_weight(FontWeight::MEDIUM).child(title))
                .child(Icon::new(if self.account_open { ShellIcon::ChevronUp } else { ShellIcon::ChevronDown })
                    .size(px(16.)).text_color(theme.muted_foreground)))
            .on_activate(false, cx.listener(|view, _, _, cx| {
                view.account_open = !view.account_open;
                cx.notify();
            }));
        footer.child(trigger).on_mouse_down_out(cx.listener(|view, _, _, cx| {
            if view.account_open {
                view.account_open = false;
                cx.notify();
            }
        })).on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
            if view.account_open && event.keystroke.key == "escape" {
                view.account_open = false;
                cx.stop_propagation();
                cx.notify();
            }
        }))
    }
}
