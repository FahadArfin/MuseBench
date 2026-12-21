use super::*;
use musebench_platform::ordinary_profile::NewChatDefaults;
use gpui_kit::component::{Disableable, Icon, menu::{DropdownMenu, PopupMenuItem}};

fn choice_label(value: &str) -> &'static str {
    match value {
        "ask" => "Ask for approval",
        "auto" => "Auto-review",
        "never" => "No prompts",
        "none" => "None",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra high",
        "max" => "Max",
        "ultra" => "Ultra",
        _ => unreachable!(),
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn cli_execution_summary(&self)->Div {
        let runtime=self.local_cli.control_runtime(self.selected.as_ref());
        let version=runtime["hostVersion"].as_str();
        let status=match runtime["status"].as_str(){
            Some("running")=>"Running",
            Some("connected")=>"Connected",
            _=>"Disconnected",
        };
        let sandbox=if version.is_some() && runtime["restrictedAccess"]==true {
            "Restricted connection · sandbox readiness verified at connection"
        }else if version.is_some() && runtime["sessionInitialized"]==true {
            "Interactive connection · current sandbox status is not reported here"
        }else{
            "Sandbox status unavailable without a reviewed connection"
        };
        let location=if version.is_some(){
            "Verified local executable · exact executable path is restricted to the native picker and launch owner"
        }else{
            "No executable verified for the selected chat · open Muse connection to choose one"
        };
        div().flex().flex_col().gap_1()
            .child(format!("Official Muse CLI · {status}"))
            .child(div().id("ordinary.settings.cli.version").child(format!("Verified CLI release (host executable) · {}",version.unwrap_or("Unavailable"))))
            .child(div().id("ordinary.settings.cli.path").child(location))
            .child(div().id("ordinary.settings.cli.sandbox").child(sandbox))
            .child("Use the Muse connection panel to review command access or check the host. Approval prompts and sandbox access are configured separately.")
    }

    pub(in crate::ordinary_startup_view) fn render_new_chat_defaults(
        &self,
        defaults: &NewChatDefaults,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mut panel = div()
            .id("ordinary.settings.new-chat-defaults")
            .role(Role::Group)
            .aria_label("New chat defaults")
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("ordinary.settings.new-chat-defaults.heading")
                    .role(Role::Heading)
                    .font_weight(FontWeight::SEMIBOLD).child("New chats"),
            );
        for (key, label, options, current) in [
            (
                "defaultReasoning",
                "Reasoning",
                NewChatDefaults::REASONING.as_slice(),
                defaults.reasoning.as_str(),
            ),
            (
                "defaultApproval",
                "Approvals",
                NewChatDefaults::APPROVAL.as_slice(),
                defaults.approval.as_str(),
            ),
        ] {
            let Some(reviewed) = self.appearance.review.clone() else { continue };
            let selected = options.iter().copied().find(|&v| v == current);
            let Some(selected) = selected else { continue };
            let title = choice_label(selected);
            let id = SharedString::from(format!("ordinary.settings.{key}"));
            let trigger = Button::new(id.clone()).accessibility_id(id)
                .outline().w(px(184.)).h(px(32.)).rounded(px(8.))
                .accessibility_label(format!("{label}, {title}"))
                .child(div().w_full().flex().items_center().justify_between().gap_2()
                    .child(title)
                    .child(Icon::new(ShellIcon::ChevronDown).size(px(15.))
                        .text_color(cx.theme().muted_foreground)));
            let group = div().w_full().flex().flex_wrap().items_center()
                .justify_between().gap_2().py_1().child(div().text_sm().child(label));
            let group = if busy || self.appearance.writing {
                group.child(trigger.disabled(true))
            } else {
                let view = cx.entity().downgrade();
                group.child(trigger.dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                    let mut menu = menu.min_w(px(184.));
                    for &value in options {
                        let owner = view.clone();
                        let review = reviewed.clone();
                        menu = menu.item(PopupMenuItem::new(choice_label(value))
                            .checked(value == selected)
                            .on_click(move |_, window, cx| {
                                if value == selected { return; }
                                let _ = owner.update(cx, |this, cx| {
                                    if !this.busy() {
                                        this.save_reviewed_preference(&review, key, value, window, cx);
                                    }
                                });
                            }));
                    }
                    menu
                }))
            };
            panel = panel.child(group);
        }
        let approval = match defaults.approval.as_str() {
            "ask" => "Requests that need approval pause for review.",
            "auto" => "Muse reviews eligible requests. Unresolved approvals still need your attention.",
            "never" => "Commands can run without approval prompts. Sandbox access is configured separately.",
            _ => "Review command access when starting a chat.",
        };
        panel.child(div().text_sm().text_color(cx.theme().muted_foreground).child(approval))
    }
}
