use super::*;
use musebench_platform::ordinary_profile::{MobilePairingHost, MobilePairingInvitation};
use std::time::Duration;
use std::net::Ipv4Addr;

#[path = "ordinary_mobile_pairing_qr.rs"]
mod qr;

#[derive(Default)]
pub(super) struct PairingPane {
    host: Option<MobilePairingHost>,
    invitation: Option<MobilePairingInvitation>,
    reveal: bool,
    epoch: u64,
    starting: bool,
    changes: u64,
    selected: Option<Ipv4Addr>,
    addresses: Vec<Ipv4Addr>,
    countdown: Option<u64>,
    code: Option<Arc<RenderImage>>,
    notice: String,
    updates: Vec<Option<(u64, bool)>>,
}
impl PairingPane {
    pub(super) fn list_changed(&self) -> bool {
        // Receipt journal updates do not change device membership. A
        // revocation reads a fresh protected row before performing its write.
        self.host.as_ref().is_some_and(|host| host.changes() != self.changes)
    }

    pub(super) fn snapshot_label(&self, device: &str) -> Option<String> {
        let host = self.host.as_ref().filter(|h| h.sharing_code())?;
        let Some((stamp, fresh)) = host.mobile_snapshot_status(device) else {
            return Some("Waiting for a Code update · Open Code on the phone and refresh chats.".into());
        };
        let when = i64::try_from(stamp).ok()
            .and_then(chrono::DateTime::from_timestamp_millis)
            .map(|time| time.with_timezone(&chrono::Local).format("%b %d · %H:%M:%S").to_string())
            .unwrap_or_else(|| "Time unavailable".into());
        let stage = if fresh { "Recent update" } else { "Actions paused · Refresh chats on the phone" };
        Some(format!("{stage} · Last desktop update sent {when}"))
    }
    pub(super) fn hide_invitation(&mut self) {
        self.reveal = false;
        self.code = None;
        if self.host.is_none() { self.selected = None; }
    }
    pub(super) fn update_addresses(&mut self, addresses: Vec<Ipv4Addr>) {
        if self.host.is_none() && self.selected.is_some_and(|ip| !addresses.contains(&ip)) {
            self.selected = None;
            self.notice = "That address is no longer available. Choose a desktop address again.".into();
        }
        self.addresses = addresses;
    }
    fn clear_invitation(&mut self) {
        self.invitation = None;
        self.countdown = None;
        self.hide_invitation();
    }
    fn finish_start(&mut self, epoch: u64) -> bool {
        if self.epoch != epoch || !self.starting { return false; }
        self.starting = false;
        true
    }
    pub(super) fn secret_visible(&self) -> bool {
        self.reveal && self.invitation.is_some()
    }
}
impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn mobile_sharing_control(&self,cx:&mut Context<Self>)->Option<Button>{
        let pane=&self.settings_routes.mobile.pairing;
        if !pane.host.as_ref().is_some_and(MobilePairingHost::sharing_code){return None;}
        let epoch=pane.epoch;
        Some(Button::new("ordinary.mobile.sharing.stop").label("Code shared · Turn off")
            .on_activate(false,cx.listener(move|this,_,_,cx|{
                let state=&mut this.settings_routes.mobile;
                if state.pairing.epoch==epoch {
                    if let Some(host)=&state.pairing.host {
                        host.set_code_sharing(false);
                        state.status="Code access is off.".into();
                        this.status="Code access is off for all paired devices.".into();
                        cx.notify();
                    }
                }
            })))
    }
    pub(crate) fn close_mobile_listener(&mut self) {
        let pane = &mut self.settings_routes.mobile.pairing;
        pane.epoch = pane.epoch.wrapping_add(1);
        if pane.starting {
            pane.starting = false;
            self.settings_routes.mobile.writing = false;
        }
        let pane = &mut self.settings_routes.mobile.pairing;
        pane.clear_invitation();
        pane.selected = None;
        // Drop shuts down the active socket and joins an in-flight local publication.
        drop(pane.host.take());
    }
    fn start_mobile_pairing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.selected_settings_category() != Some("mobile") || self.busy() {
            return;
        }
        let state = &mut self.settings_routes.mobile;
        if state.writing || state.reading || state.owner.is_none() || state.pairing.host.is_some() {
            return;
        }
        let ip = state.pairing.selected.unwrap_or(Ipv4Addr::LOCALHOST);
        if !state.pairing.addresses.contains(&ip) { return; }
        state.pairing.notice.clear();
        let epoch = state.pairing.epoch;
        state.pairing.starting = true;
        state.writing = true;
        state.status = "Starting local device pairing…".into();
        let profile = self.saved.profile.clone();
        let owner_profile = profile.clone();
        let job = cx
            .background_executor()
            .spawn(async move { MobilePairingHost::start_at(profile, ip) });
        cx.spawn_in(w,async move|this,cx|{
            let result=job.await;
            let _=this.update_in(cx,|this,w,cx|{
                if !Arc::ptr_eq(&this.saved.profile, &owner_profile) { return; }
                let state=&mut this.settings_routes.mobile;
                if !state.pairing.finish_start(epoch) { return; }
                state.writing=false;
                match result {
                    Ok(host)=>{
                        state.pairing.epoch=state.pairing.epoch.wrapping_add(1);
                        let epoch=state.pairing.epoch;
                        state.pairing.changes=host.changes();
                        state.pairing.host=Some(host);
                        this.load_mobile_devices(w,cx);
                        this.track_local_pairing(epoch,w,cx);
                    }
                    Err(MobileDevicesError::Unknown) => {
                        state.owner = None;
                        state.status = "The saved desktop identity could not be confirmed. Reopen the workspace before pairing.".into();
                    }
                    Err(_)=>state.status="Could not start pairing. Refresh the device list and check that the address and local port are available.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn track_local_pairing(&self, epoch: u64, w: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(125)).await;
                let active = this
                    .update_in(cx, |this, w, cx| {
                        let selected = this.selected_settings_category() == Some("mobile");
                        if let Some(request)=this.settings_routes.mobile.pairing.host.as_ref()
                            .filter(|_|this.settings_routes.mobile.pairing.epoch==epoch)
                            .and_then(MobilePairingHost::next_code_request) {
                            this.handle_companion(request,w,cx);
                        }
                        let state = &mut this.settings_routes.mobile;
                        let pane = &mut state.pairing;
                        let Some(host) = &pane.host else { return false };
                        if pane.epoch != epoch {
                            return false;
                        }
                        let failed = host.take_delivery_failure();
                        if failed {
                            pane.notice = "A pairing was saved but delivery to the device failed. Disconnect that entry before pairing the device again.".into();
                            cx.notify();
                        }
                        if !host.is_running() {
                            pane.host = None;
                            pane.clear_invitation();
                            if !failed {
                                pane.notice = "The companion stopped. Check the desktop address, paired devices and recent chat activity before restarting.".into();
                            }
                            if selected && !state.writing { this.load_mobile_devices(w, cx); }
                            cx.notify();
                            return false;
                        }
                        if selected && host.sharing_code() {
                            if let Some(owner) = &state.owner {
                                let updates: Vec<_> = owner.devices().iter()
                                    .map(|d| host.mobile_snapshot_status(d.display_id())).collect();
                                if pane.updates != updates {
                                    pane.updates = updates;
                                    cx.notify();
                                }
                            }
                        }
                        let changes = host.changes();
                        let remaining = pane.invitation.as_ref().and_then(|i| host.remaining_seconds(i));
                        if pane.invitation.is_some() && remaining.is_none() {
                            pane.clear_invitation();
                            if !failed && changes == pane.changes {
                                pane.notice = "This pairing link has expired or been used. Create a new link if needed.".into();
                            }
                            if !state.writing && !state.reading { state.status.clear(); }
                            cx.notify();
                        } else if pane.countdown != remaining {
                            pane.countdown = remaining;
                            if selected { cx.notify(); }
                        }
                        if changes != pane.changes && !failed && pane.notice.is_empty() {
                            pane.notice = "The desktop saved a new pairing. Check that the device received it.".into();
                            cx.notify();
                        }
                        if selected && changes != pane.changes && !state.writing && !state.reading {
                            pane.changes = changes;
                            this.load_mobile_devices(w, cx);
                        }
                        true
                    })
                    .unwrap_or(false);
                if !active {
                    break;
                }
            }
        })
        .detach();
    }
    fn stop_mobile_pairing(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.selected_settings_category() != Some("mobile") || self.closing || self.opening || self.has_full_view() {
            return;
        }
        let state = &mut self.settings_routes.mobile;
        if state.writing {
            return;
        }
        let Some(host) = state.pairing.host.take() else {
            return;
        };
        // Invalidate the enable interval before yielding to the background
        // shutdown worker. Already dispatched commands retain their outcome.
        host.set_code_sharing(false);
        state.pairing.epoch = state.pairing.epoch.wrapping_add(1);
        let epoch = state.pairing.epoch;
        let profile = self.saved.profile.clone();
        state.pairing.clear_invitation();
        state.generation = state.generation.wrapping_add(1);
        state.reading = false;
        state.writing = true;
        state.status = "Stopping local device pairing…".into();
        let job = cx.background_executor().spawn(async move { host.stop_and_check_delivery() });
        cx.spawn_in(w, async move |this, cx| {
            let failed = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                if this.settings_routes.mobile.pairing.epoch != epoch || !Arc::ptr_eq(&this.saved.profile, &profile) {
                    return;
                }
                this.settings_routes.mobile.writing = false;
                if failed {
                    this.settings_routes.mobile.pairing.notice = "A device was saved as pairing stopped. Check the list and disconnect it if the device did not receive the response.".into();
                }
                this.load_mobile_devices(w, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn issue_mobile_invitation(&mut self, cx: &mut Context<Self>) {
        if self.selected_settings_category() != Some("mobile") {
            return;
        }
        let state = &mut self.settings_routes.mobile;
        if state.writing || state.reading || state.pairing.list_changed() || state.owner.as_ref().is_none_or(|o| o.devices().len() >= 20) {
            return;
        }
        if state.pairing.invitation.is_some() { return; }
        state.pairing.hide_invitation();
        let Some(host) = state.pairing.host.as_ref() else { return; };
        match host.invite() {
            Ok(invite) => {
                state.pairing.countdown = host.remaining_seconds(&invite);
                state.pairing.notice.clear();
                state.pairing.invitation = Some(invite);
                state.status = "Pairing link created. It expires in ten minutes.".into();
            }
            Err(_) => {
                state.status = "Could not create a new pairing link. Cancel any existing invitation before trying again.".into();
            }
        }
        cx.notify();
    }
    fn mobile_link(&mut self, copy: bool, cx: &mut Context<Self>) {
        if self.selected_settings_category() != Some("mobile") {
            return;
        }
        let state = &mut self.settings_routes.mobile;
        let pane = &mut state.pairing;
        if state.writing {
            return;
        }
        let (Some(host), Some(invite)) = (&pane.host, &pane.invitation) else {
            return;
        };
        if !host.is_current(invite) {
            pane.clear_invitation();
            state.status = "The pairing link is no longer valid.".into();
            cx.notify();
            return;
        }
        if copy {
            cx.write_to_clipboard(ClipboardItem::new_string(invite.link().to_owned()));
            state.status = "Pairing link copied.".into();
        } else {
            self.app_control.suspend_document_frame();
            pane.reveal = !pane.reveal;
            pane.code = if pane.reveal { qr::render(invite.link()) } else { None };
        }
        cx.notify();
    }
    pub(super) fn pairing_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.settings_routes.mobile;
        let pane = &state.pairing;
        let mut row = div().flex().flex_col().items_start().w_full().gap_3()
            .child(div().id("ordinary.mobile.stage").role(Role::Status).child(
                if pane.host.as_ref().is_some_and(MobilePairingHost::sharing_code) { "Listening · Code access on" }
                else if pane.host.is_some() { "Listening · Pairing only" }
                else if state.reading { "Checking saved pairings" }
                else if state.writing { "Updating local pairing" }
                else { "Local connection off" }
            ))
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Pairing saves this device. Optional Code access lets it read and switch chats, send messages and stop sessions. Approvals stay on this PC."));
        if !pane.notice.is_empty() {
            row = row.child(div().id("ordinary.mobile.notice").role(Role::Status).child(pane.notice.clone()));
        }
        let blocked = busy || state.writing || state.reading || state.owner.is_none() || pane.list_changed();
        let Some(host) = &pane.host else {
            let chosen = pane.selected.unwrap_or(Ipv4Addr::LOCALHOST);
            let generation = state.generation;
            row = row.child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Desktop address"));
            let mut addresses = div().w_full().flex().flex_wrap().gap_2();
            for (index, &address) in pane.addresses.iter().enumerate() {
                let name = if address.is_loopback() { "This PC only" } else { "Private network" };
                let flag = if chosen == address { "Selected · " } else { "" };
                addresses = addresses.child(Button::new(("ordinary.mobile.address", index)).rounded_full()
                    .label(format!("{flag}{name} · {address}"))
                    .on_activate(blocked || chosen == address, cx.listener(move |this,_,_,cx| {
                        if this.selected_settings_category() != Some("mobile") || this.busy() { return; }
                        let state = &mut this.settings_routes.mobile;
                        let pane = &mut state.pairing;
                        if generation != state.generation || state.writing || state.reading
                            || pane.host.is_some() || !pane.addresses.contains(&address)
                        { return; }
                        pane.selected = Some(address);
                        pane.notice.clear();
                        cx.notify();
                    })));
            }
            row = row.child(addresses);
            if !chosen.is_loopback() {
                row = row.child(format!("Turning on pairing lets devices reach {chosen}. Use only a trusted network or private VPN. Pairing turns off when this workspace closes."));
            }
            return row
                .child(
                    Button::new("ordinary.mobile.start").primary().rounded_full()
                        .label(if chosen.is_loopback() { "Turn on local pairing".to_owned() }
                            else { format!("Turn on pairing at {chosen}") })
                        .on_activate(
                            blocked || !pane.addresses.contains(&chosen),
                            cx.listener(move |this, _, w, cx| {
                                let state = &this.settings_routes.mobile;
                                if state.generation == generation && state.pairing.selected.unwrap_or(Ipv4Addr::LOCALHOST) == chosen {
                                    this.start_mobile_pairing(w, cx);
                                }
                            }),
                        ),
                );
        };
        let full = state.owner.as_ref().is_some_and(|o| o.devices().len() >= 20);
        let sharing=host.sharing_code();
        let epoch=pane.epoch;
        row=row.child(if sharing {"Code access is on for paired devices until you turn it off or close this workspace."}
            else {"Code access is off."})
            .child(Button::new("ordinary.mobile.code").label(if sharing{"Turn off Code access"}else{"Allow paired devices to use Code"})
                .on_activate(!sharing && (blocked || pane.secret_visible()),cx.listener(move|this,_,_,cx|{
                    if this.selected_settings_category()!=Some("mobile"){return;}
                    let state=&mut this.settings_routes.mobile;
                    if state.pairing.epoch!=epoch || (!sharing && (state.writing || state.reading || state.owner.is_none() || state.pairing.list_changed() || state.pairing.secret_visible())) {return;}
                    if let Some(host)=state.pairing.host.as_ref().filter(|h|h.sharing_code()==sharing) {
                        host.set_code_sharing(!sharing);
                        state.status=if host.sharing_code() {"Paired devices can now use Code.".into()}else{"Code access is off.".into()};
                        cx.notify();
                    }
                })));
        if full { row = row.child("All 20 device slots are in use. Disconnect a device before pairing another."); }
        row = row.child(format!("Pairing is on at {}. Turn it off to change the address.", host.authority())).child(
            div()
                .flex()
                .gap_2()
                .child(
                    Button::new("ordinary.mobile.invite")
                        .label("Pair a device")
                        .on_activate(
                            blocked || full || pane.invitation.is_some(),
                            cx.listener(|this, _, _, cx| this.issue_mobile_invitation(cx)),
                        ),
                )
                .child(
                    Button::new("ordinary.mobile.stop")
                        .label("Turn off local pairing")
                        .on_activate(
                            self.closing || self.opening || self.has_full_view() || state.writing,
                            cx.listener(|this, _, w, cx| this.stop_mobile_pairing(w, cx)),
                        ),
                ),
        );
        if let Some(invite) = &pane.invitation {
            let Some(seconds) = pane.countdown else { return row; };
            row = row.child(format!("One use · expires in {}:{:02}", seconds / 60, seconds % 60))
                .child(if pane.selected.is_some_and(|address| !address.is_loopback()) {
                    "Choose Show pairing link to reveal the QR code. In Code on Android, scan the code or paste the link. Keep this invitation private."
                } else {
                    "This link works only on this PC. For a phone, turn off pairing and choose a private network address."
                });
            row = row.child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("ordinary.mobile.copy")
                            .label("Copy pairing link")
                            .on_activate(
                                busy,
                                cx.listener(|this, _, _, cx| this.mobile_link(true, cx)),
                            ),
                    )
                    .child(
                        Button::new("ordinary.mobile.reveal")
                            .label(if pane.reveal {
                                "Hide pairing link"
                            } else {
                                "Show pairing link"
                            })
                            .on_activate(
                                busy,
                                cx.listener(|this, _, _, cx| this.mobile_link(false, cx)),
                            ),
                    )
                    .child(
                        Button::new("ordinary.mobile.cancel").label("Cancel link")
                            .on_activate(busy || state.writing, cx.listener(|this,_,_,cx| {
                                if this.selected_settings_category() != Some("mobile") { return; }
                                let state = &mut this.settings_routes.mobile;
                                let pane = &mut state.pairing;
                                let (Some(host), Some(invite)) = (&pane.host, &pane.invitation) else { return; };
                                let canceled = host.cancel(invite);
                                pane.clear_invitation();
                                state.status = if canceled { "Pairing link canceled." }
                                    else { "This link is no longer active. Check paired devices." }.into();
                                cx.notify();
                            })),
                    ),
            );
            if pane.reveal {
                if let Some(code) = &pane.code {
                    row = row.child(div().id("ordinary.mobile.qr").role(Role::Image)
                        .aria_label("Scan to pair this desktop")
                        .child(img(code.clone()).w(px(243.)).h(px(243.))));
                }
                row = row.child(
                    div()
                        .id("ordinary.mobile.invitation")
                        .role(Role::Group)
                        .aria_label(invite.link().to_owned())
                        .child(invite.link().to_owned()),
                );
            }
        }
        row
    }
}


#[cfg(test)]
mod pairing_start_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn stale_pairing_start_cannot_finish_a_new_attempt() {
        let mut pane = PairingPane::default();
        pane.epoch = 9;
        pane.starting = true;
        assert!(!pane.finish_start(8));
        assert!(pane.starting);
        assert!(pane.finish_start(9));
        assert!(!pane.finish_start(9));
        pane.epoch = 10;
        pane.starting = true;
        assert!(!pane.finish_start(9));
        assert!(pane.finish_start(10));
    }
}
