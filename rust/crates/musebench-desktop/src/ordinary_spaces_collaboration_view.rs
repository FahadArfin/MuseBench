use super::*;
mod work {
    include!("ordinary_spaces_work_view.rs");
}
use work::{SpacesWork, WorkPanel};
use musebench_core::history_find::js_lowercase;
use musebench_core::work::document::js_whitespace;

fn invitation_status(invite: &Value) -> &'static str {
    if invite["revoked"] == true { return "Revoked"; }
    if invite["used"] == true { return "Used"; }
    match invite["expiresAt"].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()) {
        Some(expiry) if expiry <= chrono::Utc::now() => "Expired",
        Some(_) => "Available",
        None => "Expiry unavailable",
    }
}

// Give actionable feedback before a review without echoing the pasted grant.
// The platform still performs the authoritative parse and owner/peer checks.
fn invitation_problem(input: &str) -> Option<&'static str> {
    let invalid = "Paste a complete MuseBench invitation, including the private part after #.";
    let local = "Use an HTTPS Spaces host or a local Spaces host on 127.0.0.1.";
    if input.encode_utf16().count() > 2200 { return Some(invalid); }
    let Ok(link) = url::Url::parse(input) else { return Some(invalid); };
    if link.scheme() != "musebench-space" || !matches!(link.host_str(), Some("join" | "owner"))
        || !link.username().is_empty() || link.password().is_some()
        || link.port().is_some() || !link.path().is_empty()
        || !link.fragment().is_some_and(|token| token.len() == 43
            && token.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
    {
        return Some(invalid);
    }
    let (mut host, mut space) = (false, false);
    for (key, value) in link.query_pairs() {
        match key.as_ref() {
            "server" if !host => {
                if spaces_guest_origin(&value).is_none() {
                    return Some(local);
                }
                host = true;
            }
            "space" if !space && value.len()==36 => space = true,
            _ => return Some(invalid),
        }
    }
    (!host || !space).then_some(invalid)
}

fn display_name(value: &str) -> Option<&str> {
    let value = value.trim_matches(js_whitespace);
    (!value.is_empty() && value.encode_utf16().count() <= 100
        && !value.chars().any(|c| matches!(c, '\0'..='\u{8}'|'\u{b}'|'\u{c}'|'\u{e}'..='\u{1f}')))
        .then_some(value)
}

pub(super) struct ShareUi {
    pub(super) input: Entity<InputState>,
    pub(super) join: Option<Value>,
    people: Option<Value>,
    invitation: Option<String>,
    copied_invitation: bool,
    revealed:Option<(std::rc::Rc<()>,crate::ordinary_message_text::SourceReader)>,
    artifact_lines: Vec<String>,
    data:Option<Entity<crate::ordinary_artifact_data::ArtifactData>>,
    offset: usize,
    confirm: Option<(String, String)>,
    work: WorkPanel,
}
impl ShareUi {
    pub(super) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            input: cx
                .new(|cx| InputState::new(window, cx).placeholder("MuseBench invitation link")),
            join: None,
            people: None,
            invitation: None,
            copied_invitation: false,
            revealed:None,
            artifact_lines: vec![],
            data:None,
            offset: 0,
            confirm: None,
            work: Default::default(),
        }
    }
    pub(super) fn hide_invitation(&mut self){ self.revealed=None; }
    pub(super) fn reset_directory_page(&mut self) {
        if self.people.is_some() {
            self.offset = 0;
            self.confirm = None;
        }
    }
    fn live_invitation(&self) -> Option<&str> {
        let newest = self.people.as_ref()?["invites"].as_array()?.first()?;
        self.invitation.as_deref().filter(|_| invitation_status(newest) == "Available")
    }
    pub(super) fn secret_visible(&self,cx:&App)->bool{
        self.revealed.is_some() || !self.input.read(cx).value().is_empty()
    }
    fn toggle_invitation(&mut self,w:&mut Window,cx:&mut App){
        if self.revealed.take().is_some(){return;}
        let Some(link)=self.live_invitation().map(str::to_owned) else{return;};
        let state=cx.new(|cx|{
            let mut field=TextareaState::new(w,cx).auto_grow(2,5);
            field.set_value(link.clone(),w,cx);
            field.set_readonly(true,cx);
            field
        });
        let scope=std::rc::Rc::new(());
        let alive=std::rc::Rc::downgrade(&scope);
        let id=state.entity_id();
        let reader=crate::ordinary_message_text::SourceReader::new(state,&link,move |field,_|field==id && alive.upgrade().is_some());
        self.revealed=Some((scope,reader));
    }
    pub(super) fn reviewing(&self)->bool {
        self.join.is_some() || self.invitation.is_some() || self.people.is_some() || self.confirm.is_some()
            || !self.artifact_lines.is_empty() || self.work.reviewing()
    }
    pub(super) fn showing_work_catalog(&self)->bool{ self.work.is_listed() }
    pub(super) fn clear_invitation(&mut self){
        self.revealed=None;
        self.invitation=None;
        self.copied_invitation=false;
    }
    pub(super) fn close_directory(&mut self) -> bool {
        let open = self.people.take().is_some() || self.invitation.is_some();
        self.clear_invitation();
        self.confirm = None;
        self.offset = 0;
        open
    }
    pub(super) fn reset(&mut self) {
        self.join = None;
        self.people = None;
        self.clear_invitation();
        self.artifact_lines.clear();
        self.data=None;
        self.offset = 0;
        self.confirm = None;
        self.work = Default::default();
    }
    pub(super) fn clear_join(&mut self, window: &mut Window, cx: &mut App) {
        self.join = None;
        self.input.update(cx, |v, cx| v.set_value("", window, cx));
    }
    pub(super) fn receive(
        &mut self,
        mut reply: Value,
        purpose: Purpose,
        prior: Option<&Value>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Value, HostError> {
        let view = reply["view"].take();
        if !valid_state(&view) || prior.is_none_or(|s| s["activeId"] != view["activeId"]) {
            return Err(
                if matches!(
                    purpose,
                    Purpose::ChangePeople | Purpose::PublishWork | Purpose::CopyToWork
                ) {
                    HostError::UnknownOutcome
                } else {
                    HostError::Rejected
                },
            );
        }
        if matches!(
            purpose,
            Purpose::WorkList
                | Purpose::WorkReview
                | Purpose::PublishWork
                | Purpose::CopyToWork
                | Purpose::Artifact
        ) {
            if prior.is_none_or(|s| {
                s["snapshot"]["space"]["id"] != view["snapshot"]["space"]["id"]
                    || s["snapshot"]["self"]["id"] != view["snapshot"]["self"]["id"]
            }) {
                return Err(
                    if matches!(purpose, Purpose::PublishWork | Purpose::CopyToWork) {
                        HostError::UnknownOutcome
                    } else {
                        HostError::Rejected
                    },
                );
            }
            self.work_receive(purpose, &reply, &view,window,cx)?;
            return Ok(view);
        }
        if matches!(purpose, Purpose::ReviewJoin | Purpose::ReviewGuest) {
            let saved = purpose == Purpose::ReviewGuest;
            let j = reply[if saved { "guest" } else { "join" }].take();
            if !j.as_object().is_some_and(|o| o.len() == 5)
                || !j["origin"].as_str().is_some_and(canonical_spaces_origin) || !j["spaceId"].as_str().is_some_and(|s| s.len() == 36)
                || if saved {
                    !j["id"].as_str().is_some_and(|id| {
                        view["spaces"].as_array().is_some_and(|rows| {
                            rows.iter().any(|r| r["id"] == id && r["guest"] == true)
                        })
                    })
                } else {
                    !j["owner"].is_boolean()
                }
                || !j["peer"]
                    .as_str()
                    .is_some_and(|s| spaces_review_peer(j["origin"].as_str().unwrap_or(""), s))
                || !j["reviewId"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && s.len() <= 128)
            {
                return Err(HostError::Rejected);
            }
            self.reset();
            self.input.update(cx, |v, cx| v.set_value("", window, cx));
            self.join = Some(j);
            return Ok(view);
        }
        let error = || {
            if purpose == Purpose::ChangePeople {
                HostError::UnknownOutcome
            } else {
                HostError::Rejected
            }
        };
        if view["snapshot"]["space"]["id"].as_str().is_none()
            || view["snapshot"]["space"]["id"] != prior.unwrap()["snapshot"]["space"]["id"]
            || view["snapshot"]["self"] != prior.unwrap()["snapshot"]["self"]
        {
            return Err(error());
        }
        self.reset();
        {
            let people = reply["people"].take();
            let owner = view["snapshot"]["self"]["role"] == "owner";
            if !people["members"].as_array().is_some_and(|m| {
                m.len() <= 100
                    && m.contains(&view["snapshot"]["self"])
                    && m.iter().all(|v| {
                        v["id"].as_str().is_some_and(|s| s.len() == 36)
                            && v["name"].as_str().is_some_and(|s| s.len() <= 400)
                            && matches!(
                                v["role"].as_str(),
                                Some("owner" | "editor" | "commenter" | "viewer")
                            )
                    })
            }) || !people["invites"].as_array().is_some_and(|m| {
                m.len() <= 200
                    && (owner || m.is_empty())
                    && m.iter().all(|v| {
                        v["id"].as_str().is_some_and(|s| s.len() == 36)
                            && v["revoked"].is_boolean()
                            && v["used"].is_boolean()
                            && matches!(v["role"].as_str(), Some("editor" | "commenter" | "viewer"))
                    })
            }) {
                return Err(error());
            }
            if let Some(link) = reply["invitation"].as_str() {
                if purpose != Purpose::ChangePeople || !owner || link.len() > 2200
                    || !link.starts_with("musebench-space://join?")
                    || !people["invites"].as_array().and_then(|v| v.first())
                        .is_some_and(|r| r["revoked"] == false && r["used"] == false) {
                    return Err(error());
                }
                self.invitation = Some(link.to_owned());
            }
            self.people = Some(people);
        }
        Ok(view)
    }
}

fn artifact_lines(a: &Value) -> Vec<String> {
    let mut lines = vec![format!(
        "{} · {}",
        a["title"].as_str().unwrap_or("Artifact"),
        a["kind"].as_str().unwrap_or("")
    )];
    if let Some(summary) = a["summary"].as_str().filter(|s| !s.is_empty()) {
        lines.push(summary.to_owned());
    }
    for (field, keys) in [
        ("metrics", &["label", "value", "change", "detail"][..]),
        ("sections", &["heading", "body"]),
        ("scenes", &["kicker", "title", "duration", "body"]),
        ("sources", &["name", "detail"]),
    ] {
        for row in a[field].as_array().into_iter().flatten() {
            lines.push(
                keys.iter()
                    .filter_map(|k| row.get(*k))
                    .map(|v| {
                        v.as_str()
                            .map(str::to_owned)
                            .unwrap_or_else(|| format!("{v} s"))
                    })
                    .collect::<Vec<_>>()
                    .join(" · "),
            );
        }
    }
    lines
}

pub(super) trait SpacesCollaboration: SpacesScreen {
    fn spaces_collaboration(
        &self,
        mut panel: Stateful<Div>,
        state: &Value,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let ui = self.spaces_ui();
        let share = &ui.share;
        let serial = state["serial"].as_u64().unwrap_or(0);
        let role = state["snapshot"]["self"]["role"].as_str();
        let editing = ui.title.read(cx).value().as_ref() != ui.saved_title
            || ui.body.read(cx).value().as_ref() != ui.saved_body
            || !ui.comment.read(cx).value().is_empty()
            || !ui.description.read(cx).value().is_empty()
            || !ui.name.read(cx).value().is_empty();
        let blocked = busy || editing || ui.membership_stale;
        if let Some(j) = &share.join {
            let origin = j["origin"].as_str().unwrap_or("");
            let space = j["spaceId"].as_str().unwrap_or("");
            let review = j["reviewId"].clone();
            let saved = j["id"].is_string();
            let remote = origin.starts_with("https://");
            let current_review = j.clone();
            let label = if saved {
                "Open saved membership"
            } else if j["owner"] == true {
                "Claim ownership"
            } else {
                "Join space"
            };
            let peer = j["peer"].as_str().unwrap_or("");
            let host_label = if remote { "Connection" } else { "Host application" };
            panel = panel.child(div().id("ordinary.spaces.join.details").role(Role::Group)
                .child(format!("{label} on {origin}\n{host_label} \u{b7} {peer}\nSpace ID \u{b7} {space}")));
            if remote {
                panel = panel.child(if saved {
                    "Confirm this exact HTTPS destination to send your saved membership credential."
                } else if j["owner"] == true {
                    "Confirm this exact HTTPS destination to send the one-time owner credential and claim ownership."
                } else {
                    "Confirm this exact HTTPS destination to send the one-time invitation credential and join."
                });
            }
            let name = ui.display.read(cx).value();
            if saved {
                let title = state["spaces"].as_array().and_then(|rows| rows.iter().find(|r| r["id"] == j["id"]))
                    .and_then(|r|r["name"].as_str()).unwrap_or("Shared space");
                panel = panel.child(format!("Use your saved membership for {title} with this host. The host will confirm your current access."));
            } else {
                panel = panel.child(if j["owner"] == true {
                    "This is a one-time owner link. Claiming it sets up the owner who manages access to this space."
                } else {
                    "Joining uses this invitation once. The host sets your role and confirms it after you join."
                });
                panel = panel.child(if let Some(display) = display_name(&name) {
                    format!("Other members will see you as {display}. MuseBench will save this membership on this computer.")
                } else {
                    "Enter a display name of 1–100 characters before continuing.".to_owned()
                });
            }
            let action = if remote {
                if saved { "Confirm HTTPS membership connection" }
                else if j["owner"] == true { "Confirm HTTPS ownership claim" }
                else { "Confirm HTTPS space join" }
            } else { label };
            panel = panel.child(Button::new("ordinary.spaces.join.confirm").label(action)
                .on_activate(blocked || (!saved && display_name(&name).is_none()), cx.listener(move |this, _, window, cx| {
                    let ui = this.spaces_ui();
                    if ui.busy() || ui.membership_stale || ui.composing(window, cx)
                        || ui.share.join.as_ref() != Some(&current_review)
                        || ui.state.as_ref().is_none_or(|s| s["serial"] != serial)
                        || ui.title.read(cx).value().as_ref() != ui.saved_title
                        || ui.body.read(cx).value().as_ref() != ui.saved_body
                        || !ui.comment.read(cx).value().is_empty()
                        || !ui.description.read(cx).value().is_empty()
                        || !ui.name.read(cx).value().is_empty()
                    { return; }
                    if saved {
                        this.start_spaces(json!({"operation":"openGuest","serial":serial,"reviewId":review}), Purpose::Select);
                    } else {
                        let name = this.spaces_ui().display.read(cx).value();
                        let Some(display) = display_name(&name) else { return; };
                        this.start_spaces(json!({"operation":"join","serial":serial,"reviewId":review,"displayName":display}), Purpose::Join);
                    }
                    cx.notify();
                })))
                .child(Button::new("ordinary.spaces.join.cancel").label("Cancel membership review")
                    .on_activate(busy, cx.listener(|this, _, w, cx| {
                        this.spaces_ui_mut().share.clear_join(w, cx);
                        this.spaces_ui_mut().message = "Membership review canceled.".into();
                        cx.notify();
                    })));
        } else if ui.deferred_receipt.is_some() {
            panel = panel.child("Finish or dismiss the interrupted join before using another invitation. Saved memberships remain available.");
        } else {
            let input = share.input.read(cx).value();
            let trimmed = input.trim_matches(js_whitespace);
            let problem = (!trimmed.is_empty()).then(|| invitation_problem(trimmed)).flatten();
            panel=panel.child(Input::new(&share.input).aria_label("Spaces invitation").disabled(busy));
            if let Some(problem) = problem {
                panel = panel.child(div().id("ordinary.spaces.join.problem").role(Role::Status).child(problem));
            }
            panel = panel.child(Button::new("ordinary.spaces.join.review").label("Review invitation").on_activate(blocked||trimmed.is_empty()||problem.is_some(),cx.listener(move|this,_,window,cx|{
                    if this.spaces_ui().composing(window,cx){return;}
                    let link=this.spaces_ui().share.input.read(cx).value().trim_matches(js_whitespace).to_owned();
                    this.start_spaces(json!({"operation":"reviewJoin","serial":serial,"invitation":link}),Purpose::ReviewJoin);cx.notify();
                })));
            if !input.is_empty() {
                panel = panel.child(Button::new("ordinary.spaces.join.clear").label("Clear invitation")
                    .on_activate(busy, cx.listener(|this, _, w, cx| {
                        if this.spaces_ui().composing(w,cx) {return;}
                        this.spaces_ui_mut().share.clear_join(w, cx);
                        cx.notify();
                    })));
            }
        }
        let blocked = busy || ui.dirty(cx) || ui.membership_stale;
        let manage = role == Some("owner");
        if role.is_some() {
            panel = panel.child(
                Button::new("ordinary.spaces.people")
                    .label(if manage {
                        "Share and manage members"
                    } else {
                        "Space members"
                    })
                    .on_activate(
                        blocked,
                        cx.listener(move |this, _, _, cx| {
                            this.start_spaces(
                                json!({"operation":"reviewPeople","serial":serial}),
                                Purpose::People,
                            );
                            cx.notify();
                        }),
                    ),
            );
        }
        if let Some(people) = &share.people {
            let members = people["members"].as_array().unwrap();
            let invites = people["invites"].as_array().unwrap();
            panel = panel.child(Button::new("ordinary.spaces.people.close")
                .label("Close people and access")
                .on_activate(busy, cx.listener(|this, _, w, cx| {
                    this.spaces_ui_mut().share.reset();
                    this.spaces_ui().people_search.update(cx, |input, cx| input.set_value("", w, cx));
                    cx.notify();
                })))
                .child(format!("{} / 100 members · All members can read every page. Display names are self-declared.", members.len()))
                .child("Owners manage access. Editors can publish and restore pages. Commenters can leave feedback. Viewers have read-only access.");
            if manage {
                let full = members.len() >= 100 || invites.len() >= 200;
                let scope = if guest_id(state).is_some() {
                    "Each link can be used once and expires after 48 hours."
                } else {
                    "Each link works once on this computer and expires after 48 hours."
                };
                panel = panel.child(format!("{} / 200 invitations \u{b7} {scope}", invites.len()));
                if full { panel = panel.child("This space has reached its member or invitation limit."); }
                for role in ["viewer", "commenter", "editor"] {
                    panel = panel.child(
                        Button::new(SharedString::from(format!("ordinary.spaces.invite.{role}")))
                            .label(format!("Invite {role}"))
                            .on_activate(
                                blocked || full,
                                cx.listener(move |this, _, _, cx| {
                                    this.start_spaces(
                                        json!({"operation":"invite","serial":serial,"role":role}),
                                        Purpose::ChangePeople,
                                    );
                                    cx.notify();
                                }),
                            ),
                    );
                }
            }
            if share.live_invitation().is_some() {
                let invite = &invites[0];
                let for_role = invite["role"].as_str().unwrap_or_default();
                panel = panel.child(format!("New {for_role} invitation · expires {}", local_time(&invite["expiresAt"])));
                panel=panel.child(Button::new("ordinary.spaces.invite.reveal")
                    .label(if share.revealed.is_some(){"Hide invitation link"}else{"Show invitation link"})
                    .on_activate(blocked,cx.listener(|this,_,w,cx|{
                        this.spaces_ui_mut().share.toggle_invitation(w,cx);cx.notify();
                    })));
                if let Some((_,reader))=&share.revealed{
                    panel=panel.child(reader.render("Generated space invitation".to_owned()));
                }
                panel = panel.child(
                    Button::new("ordinary.spaces.invite.copy")
                        .label(if share.copied_invitation { "Copy invitation link again" } else { "Copy invitation link" })
                        .on_activate(
                            blocked,
                            cx.listener(|this, _, _, cx| {
                                if let Some(link) = this.spaces_ui().share.live_invitation() {
                                    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                        link.to_owned(),
                                    ));
                                    this.spaces_ui_mut().share.copied_invitation = true;
                                    cx.notify();
                                }
                            }),
                        ),
                );
            }
            if share.invitation.is_some() {
                panel = panel.child(Button::new("ordinary.spaces.invite.dismiss")
                    .label("Dismiss link without revoking it")
                    .on_activate(false, cx.listener(|this, _, _, cx| {
                        this.spaces_ui_mut().share.clear_invitation();
                        cx.notify();
                    })));
            }
            let query = ui.people_search.read(cx).value();
            let search = js_lowercase(query.trim_matches(js_whitespace));
            panel = panel.child(Input::new(&ui.people_search).aria_label("Search members and invitations"));
            if !query.is_empty() {
                panel = panel.child(Button::new("ordinary.spaces.people.search.clear")
                    .label("Clear people search").on_activate(false, cx.listener(|this, _, w, cx| {
                        this.spaces_ui().people_search.update(cx, |field, cx| {
                            field.set_value("", w, cx);
                            field.focus(w, cx);
                        });
                        this.spaces_ui_mut().directory_query_changed();
                        cx.notify();
                    })));
            }
            let mut matches = 0;
            for i in 0..members.len() + invites.len() {
                let (entry, id, action, allowed, label) = if i < members.len() {
                    let r = &members[i];
                    (
                        r,
                        "memberId",
                        "removeMember",
                        manage && r["id"] != state["snapshot"]["self"]["id"],
                        format!("{}{} · {} · joined {} · {}",
                            r["name"].as_str().unwrap_or(""),
                            if r["id"] == state["snapshot"]["self"]["id"] { " (you)" } else { "" },
                            r["role"].as_str().unwrap_or(""),
                            local_time(&r["joinedAt"]),
                            r["id"].as_str().and_then(|s| s.get(..8)).unwrap_or_default()),
                    )
                } else {
                    let r = &invites[i - members.len()];
                    let status = invitation_status(r);
                    (
                        r,
                        "inviteId",
                        "revokeInvite",
                        manage && status == "Available",
                        format!(
                            "{} invitation · {status} · expires {} · {}",
                            r["role"].as_str().unwrap_or(""),
                            local_time(&r["expiresAt"]),
                            r["id"].as_str().and_then(|s| s.get(..8)).unwrap_or_default()
                        ),
                    )
                };
                if !search.is_empty() && !js_lowercase(&label).contains(&search) {continue;}
                matches += 1;
                if matches <= share.offset || matches > share.offset + 8 {continue;}
                panel = panel.child(label.clone());
                let key = entry["id"].as_str().unwrap().to_owned();
                if allowed {
                    let confirm = share
                        .confirm
                        .as_ref()
                        .is_some_and(|(a, k)| a == action && k == &key);
                    let verb = if action == "removeMember" {
                        "Remove member"
                    } else {
                        "Revoke invitation"
                    };
                    if confirm {
                        panel = panel.child(if action == "removeMember" {
                            "Removing this member ends future access. Copies they already saved stay with them."
                        } else {
                            "Revoking this invitation stops anyone from using the link."
                        }).child(Button::new("ordinary.spaces.people.cancel")
                            .label("Cancel access change")
                            .on_activate(busy, cx.listener(|this, _, _, cx| {
                                this.spaces_ui_mut().share.confirm = None;
                                cx.notify();
                            })));
                    }
                    panel = panel.child(
                        Button::new(SharedString::from(format!(
                            "ordinary.spaces.{action}.{key}"
                        )))
                        .label(if confirm {
                            format!("Confirm {verb}: {label}")
                        } else {
                            format!("{verb}: {label}")
                        })
                        .on_activate(
                            blocked,
                            cx.listener(move |this, _, _, cx| {
                                if confirm {
                                    let share = &this.spaces_ui().share;
                                    if !share.confirm.as_ref().is_some_and(|(op, target)| op == action && target == &key)
                                        || !this.spaces_ui().state.as_ref().is_some_and(|s| s["serial"] == serial)
                                    { return; }
                                    this.spaces_ui_mut().share.confirm = None;
                                    this.spaces_ui_mut().share.clear_invitation();
                                    this.start_spaces(
                                        json!({"operation":action,"serial":serial,(id):key}),
                                        Purpose::ChangePeople,
                                    );
                                } else {
                                    this.spaces_ui_mut().share.confirm =
                                        Some((action.into(), key.clone()));
                                }
                                cx.notify();
                            }),
                        ),
                    );
                }
            }
            if matches == 0 {panel = panel.child("No members or invitations match this search.");}
            panel = self.share_pages(panel, matches, cx);
        }
        if share.work.reviewing() || !share.artifact_lines.is_empty() {
            panel = panel.child(Button::new("ordinary.spaces.work.close")
                .label("Close Work preview and sharing controls")
                .on_activate(busy, cx.listener(|this, _, _, cx| {
                    this.spaces_ui_mut().share.reset();
                    this.spaces_ui_mut().scheduled_work_search = None;
                    cx.notify();
                })));
        }
        if let Some(data)=&share.data {panel=panel.child(data.clone());}
        if !share.artifact_lines.is_empty() {
            for line in share.artifact_lines.iter().skip(share.offset).take(8) {
                panel = panel.child(line.clone());
            }
            panel = self.share_pages(panel, share.artifact_lines.len(), cx);
        }
        self.spaces_work(panel, state, serial, blocked, cx)
    }
    fn share_pages(
        &self,
        mut panel: Stateful<Div>,
        count: usize,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let offset = self.spaces_ui().share.offset;
        for (id, label, to) in [
            (
                "ordinary.spaces.share.previous",
                "Previous entries",
                offset.checked_sub(8),
            ),
            (
                "ordinary.spaces.share.next",
                "More entries",
                (offset + 8 < count).then_some(offset + 8),
            ),
        ] {
            if let Some(to) = to {
                panel = panel.child(Button::new(id).label(label).on_activate(
                    false,
                    cx.listener(move |this, _, _, cx| {
                        this.spaces_ui_mut().share.offset = to;
                        this.spaces_ui_mut().share.confirm = None;
                        cx.notify();
                    }),
                ));
            }
        }
        panel
    }
}
impl<T: SpacesScreen> SpacesCollaboration for T {}

#[cfg(test)]
mod https_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn spaces_https_invitation_review_accepts_member_and_owner_links() {
        for permission in ["join", "owner"] {
            let link = format!(
                "musebench-space://{permission}?server=https%3A%2F%2Fspaces.example.com%3A8443&space=00000000-0000-0000-0000-000000000001#{}",
                "A".repeat(43)
            );
            assert_eq!(invitation_problem(&link), None);
        }
    }

    #[::core::prelude::v1::test]
    fn spaces_https_invitation_review_rejects_insecure_destinations() {
        for server in ["http%3A%2F%2Fspaces.example.com", "https%3A%2F%2Fspaces.example.com%2Funexpected"] {
            let link = format!(
                "musebench-space://join?server={server}&space=00000000-0000-0000-0000-000000000001#{}",
                "A".repeat(43)
            );
            assert!(invitation_problem(&link).is_some());
        }
    }

    #[::core::prelude::v1::test]
    fn spaces_https_review_requires_canonical_origin_and_connection_identity() {
        assert!(canonical_spaces_origin("https://spaces.example.com:8443"));
        assert!(!canonical_spaces_origin("https://spaces.example.com:443/"));
        assert!(spaces_review_peer("https://spaces.example.com", HTTPS_SPACES_PEER));
        assert!(!spaces_review_peer("https://spaces.example.com", "Local hub process"));
        assert!(spaces_review_peer("http://127.0.0.1:54321", "Local hub process"));
    }
}
