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
        let mut apps = div().flex().flex_wrap().gap_2().min_w_0();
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
                        ,
                ).child(gpui_kit::component::Icon::new(ShellIcon::ChevronRight).size(px(14.)).text_color(muted));
            apps = apps.child(
                div()
                    .w(relative(0.48))
                    .flex_grow(1.)
                    .min_w(px(256.))
                    .max_w_full()

                    .child(
                        Button::new(("settings.connections.connect", index))
                            .ghost()
                            .w_full()
                            .h(px(66.)).px_3().rounded(px(14.)).border_1().border_color(cx.theme().border).bg(cx.theme().sidebar)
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

                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Meta AI apps"),
                    )
                    .child(
                        Button::new("settings.connections.meta")
                            .ghost()
                            .rounded_full().label("Manage apps")
                            .on_activate(
                                blocked,
                                cx.listener(|v, _, w, cx| v.open_settings_connections(w, cx)),
                            ),
                    ),
            )
            .children(blocked.then(|| div().text_sm().text_color(muted)
                .child("Finish the current account or browser action to review apps.")))
            .child(apps)
            .child(crate::ordinary_startup_view::settings_routes::setting_group(ShellIcon::Plug, "Muse & Code", cx)
                .child(self.muse_connector_shortcuts(busy, cx))
                .child(div().flex().flex_wrap().gap_2()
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
                            .label("Meta AI settings")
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
                .child(div().flex().flex_wrap().items_center().gap_2().pt_3().border_t_1().border_color(cx.theme().border)
                    .child(div().flex_1().min_w(px(160.)).text_sm().text_color(muted).child(if self.local_cli.connected_muse() {
                        "Local Muse Code session active"
                    } else if self.cli_target().is_some() { "Local Muse Code session offline" }
                    else { "Select a Code chat to review access." }))
                    .child(Button::new("settings.connections.local-review").rounded_full()
                .label("Review access")
                .on_activate(busy || self.cli_target().is_none(), cx.listener(|v, _, w, cx| {
                    if v.cli_target().is_some() && v.navigate_local_section(Section::Code, w, cx) {
                        v.local_cli.show_connection();
                        cx.notify();
                    }
                })))))
    }
}
