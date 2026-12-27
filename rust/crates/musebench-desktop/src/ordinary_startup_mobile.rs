use super::*;
#[path = "ordinary_startup_mobile_ops.rs"]
mod ops;
#[path = "ordinary_mobile_pairing_controls.rs"]
mod pairing;
#[path = "ordinary_startup_mobile_state.rs"]
mod state;
use musebench_platform::ordinary_profile::MobileCodeRequest;
pub(in crate::ordinary_startup_view) use musebench_platform::ordinary_profile::MobileCommandReceipt as MobileReceipt;
use musebench_platform::ordinary_profile::{MobileDevicesError, SavedMobileDevices};

#[derive(Default)]
pub(super) struct MobilePane {
    owner: Option<SavedMobileDevices>,
    pairing: pairing::PairingPane,
    generation: u64,
    last_applied: Option<chrono::DateTime<chrono::Local>>,
    reading: bool,
    pub(super) writing: bool,
    status: String,
    revocation_notice: String,
}

impl MobilePane {
    pub(super) fn secret_visible(&self) -> bool {
        self.pairing.secret_visible()
    }
    pub(super) fn leave(&mut self) {
        if self.writing {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.reading = false;
        self.pairing.hide_invitation();
        self.owner = None;
        self.last_applied = None;
        self.status.clear();
        self.revocation_notice.clear();
    }
}

impl OrdinaryStartupView {
    // This binding stays on the desktop. A replacement run or changed prompt kind must
    // not inherit the action intended for the previously displayed activity.
    fn mobile_activity_stamp(&self) -> String {
        let selected = self.cli_target();
        let held = self.held_chat_activity().into_iter().find(|row| row["selected"] == true);
        serde_json::json!([
            selected.as_ref().map(|s| (&s.project_id, &s.task_id)),
            self.local_cli.control_runtime(selected.as_ref()),
            held
        ]).to_string()
    }

    fn handle_companion(
        &mut self,
        request: MobileCodeRequest,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing || self.opening || self.has_full_view() {
            return;
        }
        let (kind, task, project, updated, text, receipt) = match request {
            MobileCodeRequest::State { inventory, reply } => {
                reply.reply_with_activity(
                    self.mobile_code_state(inventory),
                    Some(self.mobile_activity_stamp()),
                );
                return;
            }
            MobileCodeRequest::Chat { page, reply } => {
                reply.reply(self.mobile_code_page(page));
                return;
            }
            MobileCodeRequest::Command {
                kind,
                task,
                project,
                updated,
                text,
                receipt,
            } => (kind, task, project, updated, text, receipt),
        };
        if !receipt.owns_profile(&self.saved.profile)
            || !receipt.permits(&kind, &project, &task, text.as_deref())
            || self.temporary_chat.open()
            || self.settings_routes.policy_writing()
            || self.customize.pending
            || self.navigation.writing
            || self.settings_routes.private_input_visible()
            || self.hosted_voice_pending()
            || self.chat_library.deleting()
        {
            receipt.failed("Finish the current desktop operation first.");
            return;
        }
        if !receipt.snapshot_matches(&self.mobile_activity_stamp()) {
            receipt.failed("Desktop activity changed. Refresh chats on the phone before trying again.");
            return;
        }
        if kind == "select" {
            self.navigate_saved(
                navigation::Action::Mobile(project, task, updated, receipt),
                w,
                cx,
            );
            return;
        }
        if self.selected != self.saved.sidebar.active
            || !self.selected.as_ref().is_some_and(|s| {
                s.project_id == project && s.task_id.as_deref() == Some(task.as_str())
            })
        {
            receipt.failed("The selected desktop chat changed. Select the chat again.");
            return;
        }
        let result = match (kind.as_str(), text) {
            ("stop", None) => self.mobile_stop(receipt.clone(), w, cx),
            ("send", Some(text)) => self.mobile_send(receipt.clone(), text, w, cx),
            _ => Err("Invalid companion request."),
        };
        if let Err(message) = result {
            receipt.failed(message);
        }
        cx.notify();
    }

    pub(super) fn load_mobile_devices(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.settings_routes.mobile;
        if state.writing || state.reading {
            return;
        }
        state.generation = state.generation.wrapping_add(1);
        let generation = state.generation;
        state.owner = None;
        state.reading = true;
        state.status = "Reading paired devices…".into();
        let profile = self.saved.profile.clone();
        let result = cx.background_executor().spawn(async move {
            let owner = SavedMobileDevices::open(profile);
            let addresses = musebench_platform::ordinary_profile::MobilePairingHost::addresses();
            (owner, addresses)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (result, addresses) = result.await;
            let _ = this.update_in(cx, |this, _, cx| {
                let state = &mut this.settings_routes.mobile;
                if state.generation != generation {
                    return;
                }
                state.reading = false;
                state.pairing.update_addresses(addresses);
                match result {
                    Ok(owner) => {
                        state.owner = Some(owner);
                        state.last_applied = Some(chrono::Local::now());
                        state.status.clear();
                    }
                    Err(MobileDevicesError::Unknown) => {
                        state.status =
                            "A device change could not be confirmed. Reopen this workspace and review paired devices before trying again.".into();
                        this.close_mobile_listener();
                    }
                    Err(_) => {
                        state.status = "The protected device list could not be opened.".into()
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn disconnect_mobile_device(
        &mut self,
        generation: u64,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_settings_category() != Some("mobile") || self.closing || self.opening || self.has_full_view() {
            return;
        }
        let state = &mut self.settings_routes.mobile;
        if generation != state.generation || state.reading || state.writing || state.pairing.list_changed() {
            return;
        }
        let Some(owner) = state.owner.take() else {
            return;
        };
        let Some(device) = owner.devices().get(index).cloned() else {
            state.owner = Some(owner);
            return;
        };
        let name = device.name.clone();
        let profile = self.saved.profile.clone();
        let reviewed_profile = profile.clone();
        state.writing = true;
        state.revocation_notice.clear();
        state.status = format!("Disconnecting {name}…");
        drop(owner);
        let result = cx
            .background_executor()
            .spawn(async move {
                // The device row was explicitly selected. Receipt updates
                // can change the protected file without changing that row.
                // Refresh its exact identity and retry only a known conflict.
                for _ in 0..3 {
                    let current = match SavedMobileDevices::open(reviewed_profile.clone()) {
                        Ok(current) => current,
                        Err(MobileDevicesError::Conflict) => continue,
                        Err(error) => return Err(error),
                    };
                    let selected = current.devices().iter().position(|row| row == &device)
                        .ok_or(MobileDevicesError::Conflict)?;
                    match current.disconnect(selected) {
                        Err(MobileDevicesError::Conflict) => continue,
                        outcome => return outcome,
                    }
                }
                Err(MobileDevicesError::Conflict)
            });
        cx.spawn_in(w, async move |this, cx| {
            let result = result.await;
            let _ = this.update_in(cx, |this, _, cx| {
                let state = &mut this.settings_routes.mobile;
                if state.generation != generation || !Arc::ptr_eq(&this.saved.profile, &profile) {
                    return;
                }
                state.writing = false;
                state.generation = state.generation.wrapping_add(1);
                state.status.clear();
                match result {
                    Ok(owner) => {
                        state.owner = Some(owner);
                        state.last_applied = Some(chrono::Local::now());
                        state.revocation_notice = format!("Disconnected {name}.");
                    }
                    Err(MobileDevicesError::Conflict) => {
                        state.revocation_notice =
                            "The device list changed. Refresh it before choosing a device.".into()
                    }
                    Err(MobileDevicesError::Unknown) => {
                        state.revocation_notice =
                            "Reopen this workspace to check whether the device was disconnected."
                                .into();
                        this.close_mobile_listener();
                    }
                    Err(_) => {
                        state.revocation_notice = "The protected device list could not be updated. Refresh it before trying again.".into()
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn render_mobile_devices(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.settings_routes.mobile;
        let mut panel = div()
            .flex()
            .flex_col().items_start()
            .gap_3()
            .child(self.pairing_controls(busy, cx));
        if let Some(at) = &state.last_applied {
            let label = format!("Updated {}", at.format("%b %d · %H:%M:%S"));
            panel = panel.child(div().id("ordinary.mobile.last-applied").text_sm().text_color(cx.theme().muted_foreground).role(Role::Status)
                .aria_label(label.clone()).child(label));
        }
        if !state.status.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.mobile.status")
                    .role(Role::Status)
                    .aria_label(state.status.clone())
                    .child(state.status.clone()),
            );
        }
        if !state.revocation_notice.is_empty() {
            panel = panel.child(div().id("ordinary.mobile.revocation.status").role(Role::Status)
                .aria_label(state.revocation_notice.clone()).child(state.revocation_notice.clone()));
        }
        if let Some(owner) = &state.owner {
            if owner.requires_legacy_pairing() {
                panel = panel.child("Manage previous pairings in the desktop app that paired those devices. They require pairing again to use this workspace.");
            }
            if owner.devices().is_empty() {
                panel = panel.child(
                    div()
                        .id("ordinary.mobile.empty")
                        .role(Role::Group)
                        .aria_label("No paired devices.")
                        .child("No paired devices."),
                );
            } else {
                panel = panel.child("Disconnect revokes the selected device’s access. A command already accepted by the desktop may continue.");
            }
            for (index, device) in owner.devices().iter().enumerate() {
                let generation = state.generation;
                let paired = i64::try_from(device.created_at)
                    .ok()
                    .and_then(chrono::DateTime::from_timestamp_millis)
                    .map(|time| {
                        time.with_timezone(&chrono::Local)
                            .format("%b %d, %Y · %H:%M:%S")
                            .to_string()
                    })
                    .unwrap_or_else(|| "Time unavailable".into());
                panel = panel.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(device.name.clone())
                                .child(format!("Paired {paired} · {}", device.display_id()))
                                .children(state.pairing.snapshot_label(device.display_id()).map(|label| {
                                    div().id(("ordinary.mobile.update", index)).role(Role::Status)
                                        .aria_label(label.clone()).child(label)
                                })),
                        )
                        .child(
                            Button::new(("ordinary.mobile.disconnect", index))
                                .label(format!("Disconnect {}", device.name))
                                .on_activate(
                                    self.closing || self.opening || self.has_full_view() || state.reading || state.writing || state.pairing.list_changed(),
                                    cx.listener(move |this, _, w, cx| {
                                        this.disconnect_mobile_device(generation, index, w, cx)
                                    }),
                                ),
                        ),
                );
            }
        }
        panel.child(
            Button::new("ordinary.mobile.refresh")
                .rounded_full().label("Refresh devices")
                .on_activate(
                    self.closing || self.opening || self.has_full_view() || state.reading || state.writing,
                    cx.listener(|this, _, w, cx| this.load_mobile_devices(w, cx)),
                ),
        )
    }
}
