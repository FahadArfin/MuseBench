fn valid_join_record(p: &Value) -> bool {
    let id = |v: &Value| {
        v.as_str()
            .is_some_and(|s| s.len() == 36 && s.bytes().enumerate().all(|(i, c)| {
                if matches!(i, 8 | 13 | 18 | 23) { c == b'-' } else { c.is_ascii_hexdigit() }
            }))
    };
    p.as_object().is_some_and(|o| {
        o.keys().all(|k| {
            matches!(
                k.as_str(),
                "receiptId"
                    | "origin"
                    | "spaceId"
                    | "displayName"
                    | "phase"
                    | "owner"
                    | "reviewId"
                    | "peer"
                    | "unconfirmed"
            )
        })
    }) && id(&p["receiptId"])
        && id(&p["spaceId"])
        && p["owner"].is_boolean()
        && p["displayName"]
            .as_str()
            .is_some_and(|s| !s.is_empty() && s.encode_utf16().count() <= 100)
        && p["origin"]
            .as_str()
            .is_some_and(canonical_spaces_origin)
        && matches!(p["phase"].as_str(), Some("received" | "uncertain"))
        && match (p.get("reviewId"), p.get("peer"), p.get("unconfirmed")) {
            (None, None, None) => true,
            (None, None, Some(flag)) => p["phase"] == "uncertain" && flag.as_bool() == Some(true),
            (Some(review), Some(peer), None) if id(review) => {
                if p["phase"] == "received" { peer.is_null() }
                else { peer.as_str().is_some_and(|s| {
                    if p["origin"].as_str().is_some_and(|o| o.starts_with("https://")) {
                        s == HTTPS_SPACES_PEER
                    } else {
                        !s.is_empty() && s.len() <= 640 && !s.chars().any(char::is_control)
                    }
                }) }
            }
            _ => false,
        }
}

impl SpacesUi {
    fn clear_recovery_review(&mut self) {
        // Review IDs are consumed on the first confirmation, even if the
        // host was unreachable. Keep the receipt and request a fresh review.
        if let Some(record) = self.state.as_mut().and_then(|s| s.get_mut("pendingJoin"))
            .and_then(Value::as_object_mut)
        {
            record.remove("reviewId");
            record.remove("peer");
        }
        self.forget_receipt = None;
    }
}

fn recovery_banner<T: SpacesScreen>(
    this: &T, mut panel: Stateful<Div>, busy: bool, cx: &mut Context<T>,
) -> Stateful<Div> {
    let ui = this.spaces_ui();
    let blocked = busy || ui.dirty(cx);
    if ui.deferred_receipt.is_some() {
        panel = panel.child(Button::new("ordinary.spaces.recovery.show")
            .label("Return to the library to review the interrupted join")
            .on_activate(blocked, cx.listener(|this,_,w,cx| {
                if this.spaces_ui().dirty(cx) || this.spaces_ui().composing(w,cx) { return; }
                this.start_spaces(json!({"operation":"list"}), Purpose::List);
                cx.notify();
            })));
    }
    if let (Some(id), Some(state)) = (ui.recovered_membership.as_ref(), ui.state.as_ref()) {
        if let Some(row) = state["spaces"].as_array().and_then(|rows| rows.iter()
            .find(|row| row["guest"] == true && row["id"].as_str() == Some(id.as_str())))
        {
            let name = row["name"].as_str().unwrap_or("shared space");
            let id = id.clone();
            let serial = state["serial"].clone();
            panel = panel.child(Button::new("ordinary.spaces.recovery.reconnect")
                .label(format!("Review the host for {name}"))
                .on_activate(blocked || ui.membership_stale, cx.listener(move |this,_,w,cx| {
                    let ui = this.spaces_ui();
                    if ui.recovered_membership.as_ref() != Some(&id) || ui.dirty(cx)
                        || ui.composing(w,cx) || ui.membership_stale
                        || !ui.state.as_ref().is_some_and(|s| s["serial"] == serial)
                    { return; }
                    this.start_spaces(json!({"operation":"reviewGuest","serial":serial,"id":id}), Purpose::ReviewGuest);
                    cx.notify();
                })));
        }
    }
    panel
}

fn recovery_controls<T: SpacesScreen>(
    this: &T,
    mut panel: Stateful<Div>,
    record: Value,
    busy: bool,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let receipt = record["receiptId"].as_str().unwrap_or_default().to_owned();
    let received = record["phase"] == "received";
    let remote = record["origin"].as_str().is_some_and(|s| s.starts_with("https://"));
    let access = if record["owner"] == true { "Owner link" } else { "Member invitation" };
    panel=panel.child(div().id("ordinary.spaces.recovery.heading").role(Role::Heading).child("Interrupted Space join"))
        .child(div().child(format!("{access} · {}\nHost · {}\nSpace ID · {}",record["displayName"].as_str().unwrap_or_default(),record["origin"].as_str().unwrap_or_default(),record["spaceId"].as_str().unwrap_or_default())))
        .child(div().child(if received {"The hub issued your membership. Review the current local library to save it."}
            else if record["unconfirmed"]==true {"The hub could not confirm this membership. Ask the owner to check whether your invitation was consumed."}
            else {"The invitation may have been consumed. You can check the host for an existing membership."}));
    panel = panel.child(if received {
        "Saving uses the membership already issued to this computer. It does not contact the hub."
    } else if remote {
        "Confirm this exact HTTPS destination before checking for an existing membership. The invitation is not submitted again."
    } else {
        "Checking contacts only the reviewed local host. It does not submit the invitation again."
    });
    if received {
        if let Some(rows) = this
            .spaces_ui()
            .state
            .as_ref()
            .and_then(|s| s["spaces"].as_array())
        {
            panel = panel.child(div().child(format!(
                "Saved Spaces visible in this library ({})",
                rows.len()
            )));
            for row in rows {
                if let Some(name) = row["name"].as_str() {
                    panel = panel.child(div().child(name.to_owned()));
                }
            }
        }
    }
    if !this.spaces_ui().message.is_empty() {
        panel = panel.child(
            div()
                .id("ordinary.spaces.recovery.status")
                .role(Role::Status)
                .child(this.spaces_ui().message.clone()),
        );
    }
    if let Some(review) = record["reviewId"].as_str().map(str::to_owned) {
        if let Some(peer) = record["peer"].as_str() {
            let label = if remote { "Connection" } else { "Local hub process" };
            panel = panel.child(div().child(format!("{label} \u{b7} {peer}")));
        }
        let id = receipt.clone();
        let current_record = record.clone();
        panel=panel.child(Button::new("ordinary.spaces.recovery.resolve").label(if received {"Save membership to current library"}else if remote {"Confirm HTTPS membership recovery"}else{"Check existing membership"})
            .on_activate(busy,cx.listener(move|this,_,window,cx|{
                let ui = this.spaces_ui();
                if ui.busy() || ui.composing(window, cx)
                    || !ui.state.as_ref().is_some_and(|state| state["pendingJoin"] == current_record)
                { return; }
                this.start_spaces(json!({"operation":"resolveJoinRecovery","receiptId":id,"reviewId":review}),Purpose::ResolveRecovery);
                cx.notify();
            })))
            .child(Button::new("ordinary.spaces.recovery.renew")
                .label(if received { "Review the current library again" } else { "Review the host again" })
                .on_activate(busy, cx.listener(|this,_,_,cx| {
                    let Some(id) = this.spaces_ui().state.as_ref()
                        .and_then(|s| s["pendingJoin"]["receiptId"].as_str()).map(str::to_owned)
                    else { return; };
                    this.spaces_ui_mut().clear_recovery_review();
                    this.start_spaces(json!({"operation":"reviewJoinRecovery","receiptId":id}), Purpose::ReviewRecovery);
                    cx.notify();
                })));
    } else {
        let id = receipt.clone();
        panel = panel.child(
            Button::new("ordinary.spaces.recovery.review")
                .label(if received {
                    "Review local library"
                } else if remote {
                    "Review HTTPS host"
                } else {
                    "Review local hub"
                })
                .on_activate(
                    busy,
                    cx.listener(move |this, _, _, cx| {
                        this.start_spaces(
                            json!({"operation":"reviewJoinRecovery","receiptId":id}),
                            Purpose::ReviewRecovery,
                        );
                        cx.notify();
                    }),
                ),
        );
    }
    {
        let id = receipt.clone();
        let phase = if received { "received" } else { "uncertain" };
        if this.spaces_ui().forget_receipt.as_deref() == Some(&receipt) {
            panel=panel.child(div().child("Forgetting clears the local recovery record. The owner may still need to remove a membership or issue a fresh invitation."))
                .child(Button::new("ordinary.spaces.recovery.confirm-forget").label("Confirm forget local record")
                    .on_activate(busy,cx.listener(move|this,_,_,cx|{this.start_spaces(json!({"operation":"forgetJoinRecovery","receiptId":id,"phase":phase}),Purpose::ForgetRecovery);cx.notify();})))
                .child(Button::new("ordinary.spaces.recovery.cancel").label("Keep record").on_activate(busy,cx.listener(|this,_,_,cx|{
                    this.spaces_ui_mut().forget_receipt=None;cx.notify();})));
        } else {
            panel = panel.child(
                Button::new("ordinary.spaces.recovery.forget")
                    .label("Forget local join record")
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            this.spaces_ui_mut().forget_receipt = Some(id.clone());
                            cx.notify();
                        }),
                    ),
            );
        }
    }
    panel.child(
        Button::new("ordinary.spaces.recovery.later")
            .label("Continue to saved Spaces")
            .on_activate(
                busy,
                cx.listener(move |this, _, _, cx| {
                    this.spaces_ui_mut().clear_recovery_review();
                    this.spaces_ui_mut().deferred_receipt = Some(receipt.clone());
                    cx.notify();
                }),
            ),
    )
}

#[cfg(test)]
mod https_recovery_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn spaces_https_recovery_requires_exact_destination_and_peer() {
        let mut record = json!({
            "receiptId":"00000000-0000-0000-0000-000000000001",
            "spaceId":"00000000-0000-0000-0000-000000000002",
            "origin":"https://spaces.example.com",
            "displayName":"Member",
            "owner":false,
            "phase":"uncertain",
            "reviewId":"00000000-0000-0000-0000-000000000003",
            "peer":HTTPS_SPACES_PEER
        });
        assert!(valid_join_record(&record));
        record["peer"] = json!("Local hub process");
        assert!(!valid_join_record(&record));
        record["peer"] = json!(HTTPS_SPACES_PEER);
        record["origin"] = json!("https://spaces.example.com/path");
        assert!(!valid_join_record(&record));
    }
}
