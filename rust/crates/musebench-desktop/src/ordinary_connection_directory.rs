// Preserve the provider's original APPS index when filtering or reordering.
fn connection_details(name: &str) -> (&'static str, &'static str) {
    match name {
        "Google Drive" => ("Google", "Find documents and files"),
        "Gmail" => ("Google", "Find emails and follow up"),
        "Google Calendar" => ("Google", "Check events and availability"),
        "Google Contacts" => ("Google", "Look up contact details"),
        "Outlook Calendar" => ("Microsoft", "Review meetings and events"),
        "Outlook People" => ("Microsoft", "Find people in your address book"),
        "Outlook Email" => ("Microsoft", "Search your Outlook inbox"),
        "OpenTable" => ("OpenTable", "Find restaurants and reservations"),
        _ => ("Other", "Review app permissions"),
    }
}

use crate::ordinary_startup_view::connection_mark;

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn settings_connections_controls(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let blocked = busy || !self.settings_apps_ready();
        let (toolbar, query, filter) = self.connection_filters(busy, cx);
        let muted = cx.theme().muted_foreground;
        let mut apps = div().flex().flex_wrap().gap_x_4().min_w_0();
        let mut count = 0;
        for (index, name) in super::apps_document::APPS.iter().copied().enumerate() {
            let (provider, description) = connection_details(name);
            if filter != "All"
                && filter != provider
                && !(filter == "Other" && !matches!(provider, "Google" | "Microsoft"))
            {
                continue;
            }
            let terms = format!("{name} {description} {provider}").to_lowercase();
            if !query.split_whitespace().all(|word| terms.contains(word)) {
                continue;
            }
            count += 1;
            let content = div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap_3()
                .child(connection_mark(name))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .id(("settings.connections.app", index))
                                .role(Role::Label)
                                .aria_value(name)
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(name),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(muted)
                                .truncate()
                                .child(description),
                        )
                        .child(div().text_xs().text_color(muted).child(provider)),
                );
            apps = apps.child(
                div()
                    .w(relative(0.48))
                    .flex_grow(1.)
                    .min_w(px(256.))
                    .max_w_full()
                    .py_1()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        Button::new(("settings.connections.connect", index))
                            .ghost()
                            .w_full()
                            .h(px(86.))
                            .accessibility_label(format!("Review {name}"))
                            .tooltip(format!("Review {name} in Meta AI"))
                            .child(content)
                            .on_activate(
                                blocked,
                                cx.listener(move |v, _, w, cx| {
                                    v.open_settings_apps_action(
                                        Action::ReviewApp(index, None),
                                        w,
                                        cx,
                                    )
                                }),
                            ),
                    ),
            );
        }
        if count == 0 {
            apps = apps.child(
                div()
                    .py_4()
                    .text_sm()
                    .text_color(muted)
                    .child("No matching apps. Try another name or provider."),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap_3()
            .min_w_0()
            .child(toolbar)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Meta AI apps"),
                    )
                    .child(
                        Button::new("settings.connections.meta")
                            .ghost()
                            .label("Manage apps")
                            .on_activate(
                                blocked,
                                cx.listener(|v, _, w, cx| v.open_settings_connections(w, cx)),
                            ),
                    ),
            )
            .child(div().text_sm().text_color(muted).child(if blocked {
                "Finish the current browser or account action to review apps."
            } else {
                "Choose an app to review its permissions in Meta AI."
            }))
            .child(apps)
            .child(
                div()
                    .pt_3()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Muse & Code"),
            )
            .child(self.muse_connector_shortcuts(busy, cx))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("settings.connections.code")
                            .ghost()
                            .icon(ShellIcon::Terminal)
                            .label("Code connectors")
                            .on_activate(
                                busy,
                                cx.listener(|v, _, w, cx| {
                                    v.select_settings_category("connectors", w, cx);
                                }),
                            ),
                    )
                    .child(
                        Button::new("settings.connections.plan")
                            .ghost()
                            .icon(ShellIcon::Globe)
                            .label("Meta AI settings and plan")
                            .on_activate(
                                blocked,
                                cx.listener(|v, _, w, cx| {
                                    v.open_settings_apps_action(
                                        Action::Shortcut(MetaTool::General),
                                        w,
                                        cx,
                                    );
                                }),
                            ),
                    ),
            )
            .child(div().pt_3().font_weight(FontWeight::SEMIBOLD).child("Execution environments"))
            .child(div().text_sm().text_color(muted).child(if self.local_cli.connected_muse() {
                "Local Muse Code · A session is open. Review its project access and pending approvals in Code."
            }else{"Local Muse Code · No open session. Select a project chat to check the local CLI and review access."}))
            .child(Button::new("settings.connections.local-review")
                .label("Review local connection and project access")
                .on_activate(busy || self.cli_target().is_none(), cx.listener(|v, _, w, cx| {
                    if v.cli_target().is_some() && v.navigate_local_section(Section::Code, w, cx) {
                        v.local_cli.show_connection();
                        cx.notify();
                    }
                })))
            .child(div().text_sm().text_color(muted).child("The Code panel offers a local CLI check, sign-in and billing diagnostics, and connection and disconnect reviews for the selected project."))
            .child(div().text_sm().text_color(muted).child("Google Cloud · Unavailable: no verified execution adapter. Project scope, payer selection, uploads and revocation are not available here."))
            .child(div().text_sm().text_color(muted).child("Azure · Unavailable: no verified execution adapter. Project scope, payer selection, uploads and revocation are not available here."))
    }
}
