use super::*;
use gpui_kit::component::input::{Input, InputState};
use musebench_platform::ordinary_profile::{
    OrdinaryLocalSites, OrdinarySitesStorage, OrdinaryWorkLibrary, SavedMuseCard,
};
use sha2::{Digest, Sha256};

const BANNERS: [(&str, &str, &str, &str); 6] = [
    ("Blue hour", "144baf", "52baff", "Always available"),
    ("Orchid", "55267f", "ef93af", "Always available"),
    ("Summit", "233278", "9191ff", "Create a project"),
    ("Lagoon", "005f62", "4edaaa", "Save a Work item"),
    ("Sunrise", "8c3548", "ffaf60", "Create a site"),
    ("Aurora", "342275", "29d9b5", "Reach 10,000 reported tokens"),
];

#[derive(Clone, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pin {
    key: String,
    shared: bool,
    link: String,
}

#[derive(Clone, serde::Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Identity {
    version: u8,
    name: String,
    pub(super) avatar: u8,
    banner: usize,
    unlocked: [bool; 6],
    pins: Vec<Pin>,
}
impl Default for Identity {
    fn default() -> Self {
        Self {
            version: 1,
            name: String::new(),
            avatar: 6,
            banner: 0,
            unlocked: [false; 6],
            pins: vec![],
        }
    }
}
fn safe_link(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    if s.len() > 512
        || !s.starts_with("https://")
        || s.contains('\\')
        || s.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    url::Url::parse(s).is_ok_and(|url| {
        url.scheme() == "https"
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && url
                .domain()
                .is_some_and(|d| d.contains('.') && !d.ends_with(".local"))
    })
}
fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(120)
        .collect::<String>()
        .trim()
        .to_owned()
}
impl Identity {
    pub(super) fn title(&self, fallback: &str) -> String {
        if self.name.is_empty() {
            fallback.to_owned()
        } else {
            self.name.clone()
        }
    }
    fn valid(&self) -> bool {
        self.version == 1
            && self.avatar < 12
            && self.banner < BANNERS.len()
            && (self.banner < 2 || self.unlocked[self.banner])
            && self.name.chars().count() <= 40
            && clean(&self.name) == self.name
            && self.pins.len() <= 6
            && self.pins.iter().all(|p| {
                p.key.len() == 64
                    && p.key.bytes().all(|b| b.is_ascii_hexdigit())
                    && safe_link(&p.link)
            })
    }
    fn share_text(&self, items: &[Item]) -> Option<String> {
        let mut lines = vec![format!("{} · MuseBench", self.title("My showcase"))];
        for pin in self.pins.iter().filter(|p| p.shared) {
            let Some(item) = items.iter().find(|i| i.key == pin.key) else {
                continue;
            };
            lines.push(format!("{} · {}", item.kind, item.name));
            if !pin.link.is_empty() {
                lines.push(pin.link.clone());
            }
        }
        (lines.len() > 1).then(|| lines.join("\n"))
    }
}
#[derive(Clone)]
struct Item {
    key: String,
    kind: &'static str,
    name: String,
}
impl Item {
    fn new(kind: &'static str, id: &str, name: &str) -> Self {
        Self {
            key: format!("{:x}", Sha256::digest(format!("{kind}:{id}"))),
            kind,
            name: clean(name),
        }
    }
}
fn library(profile: Arc<OrdinaryProfile>) -> (Vec<Item>, bool) {
    let mut items = Vec::new();
    let mut limited = false;
    if let Some(list) = OrdinaryLocalSites::open(profile.clone())
        .ok()
        .and_then(|s| s.sites_library().ok())
        .and_then(|bytes| crate::ordinary_code_actor::profile_site_list(bytes.as_deref()))
    {
        for site in list["items"].as_array().into_iter().flatten() {
            if let (Some(id), Some(title)) = (site["id"].as_str(), site["title"].as_str()) {
                items.push(Item::new("Site", id, title));
            }
        }
    } else {
        limited = true;
    }
    if let Ok(page) =
        OrdinaryWorkLibrary::open(profile).and_then(|mut lib| lib.list("", None, None))
    {
        limited |= page.next_cursor.is_some();
        for w in page.items.into_iter().filter(|w| !w.demo) {
            items.push(Item::new("Work", &w.id, &w.title));
        }
    } else {
        limited = true;
    }
    (items, limited)
}
struct Editor {
    draft: Identity,
    name: Entity<InputState>,
    links: std::collections::BTreeMap<String, Entity<InputState>>,
    page: usize,
}
#[derive(Default)]
pub(super) struct State {
    generation: u64,
    owner: Option<Arc<SavedMuseCard>>,
    identity: Identity,
    items: Vec<Item>,
    limited: bool,
    editing: Option<Editor>,
    preview: bool,
    saving: bool,
    message: String,
}
impl State {
    pub(super) fn saved(&self) -> &Identity {
        &self.identity
    }
    pub(super) fn preview_avatar(&self) -> u8 {
        self.editing
            .as_ref()
            .map_or(self.identity.avatar, |e| e.draft.avatar)
    }
    fn unlocks(&self, review: Option<&Review>) -> [bool; 6] {
        let mut flags = self.identity.unlocked;
        flags[0] = true;
        flags[1] = true;
        flags[2] |= review.is_some_and(|r| r.project_count > 0);
        flags[3] |= self.items.iter().any(|i| i.kind == "Work");
        flags[4] |= self.items.iter().any(|i| i.kind == "Site");
        flags[5] |= review.and_then(|r| r.tokens).is_some_and(|n| n >= 10000);
        flags
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn profile_title(&self) -> String {
        self.profile_activity.card.identity.title("My profile")
    }
    pub(in crate::ordinary_startup_view) fn load_profile_card(
        &mut self,
        full: bool,
        cx: &mut Context<Self>,
    ) {
        let s = &mut self.profile_activity.card;
        if s.saving {
            return;
        }
        s.generation = s.generation.wrapping_add(1);
        let generation = s.generation;
        s.owner = None;
        s.editing = None;
        s.preview = false;
        s.message.clear();
        s.items.clear();
        let profile = self.saved.profile.clone();
        let read = profile.clone();
        let task = cx.background_executor().spawn(async move {
            let saved = SavedMuseCard::read(read.clone()).ok().and_then(|owner| {
                let identity: Identity = match &owner.value {
                    Some(v) => serde_json::from_value(v.clone()).ok()?,
                    None => Identity::default(),
                };
                identity.valid().then_some((owner, identity))
            });
            let list = if full {
                library(read)
            } else {
                Default::default()
            };
            (saved, list)
        });
        cx.spawn(async move |this, cx| {
            let (saved, (items, limited)) = task.await;
            let _ = this.update(cx, |v, cx| {
                let s = &mut v.profile_activity.card;
                if s.generation != generation || !Arc::ptr_eq(&v.saved.profile, &profile) {
                    return;
                }
                s.items = items;
                s.limited = limited;
                if let Some((owner, identity)) = saved {
                    s.owner = Some(Arc::new(owner));
                    s.identity = identity;
                } else {
                    s.identity = Identity::default();
                    s.message = "Profile preferences unavailable. Reopen Profile to retry.".into();
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn edit_card(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let s = &mut self.profile_activity.card;
        if s.saving || s.owner.is_none() {
            return;
        }
        let draft = s.identity.clone();
        let name = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Display name")
                .default_value(draft.name.clone())
                .validate(|s, _| s.chars().count() <= 40)
        });
        let links = draft
            .pins
            .iter()
            .map(|p| (p.key.clone(), link_input(&p.link, w, cx)))
            .collect();
        s.editing = Some(Editor {
            draft,
            name,
            links,
            page: 0,
        });
        s.preview = false;
        s.message.clear();
        cx.notify();
    }
    fn save_card(&mut self, cx: &mut Context<Self>) {
        let flags = self
            .profile_activity
            .card
            .unlocks(self.profile_activity.review.as_ref());
        let s = &mut self.profile_activity.card;
        let (Some(owner), Some(editor)) = (s.owner.clone(), &s.editing) else {
            return;
        };
        if s.saving {
            return;
        }
        let mut next = editor.draft.clone();
        next.name = clean(&editor.name.read(cx).value());
        next.unlocked = flags;
        for p in &mut next.pins {
            if let Some(field) = editor.links.get(&p.key) {
                p.link = field.read(cx).value().trim().to_owned();
            }
            if !p.shared {
                p.link.clear();
            }
        }
        if !next.valid() {
            s.message = "Use a public HTTPS link without a login, query or fragment.".into();
            cx.notify();
            return;
        }
        s.saving = true;
        s.message.clear();
        let task = cx.background_executor().spawn(async move {
            let value = serde_json::to_value(&next).ok()?;
            Some((owner.save(&value).ok()?, next))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |v, cx| {
                let s = &mut v.profile_activity.card;
                s.saving = false;
                if let Some((owner, next)) = result {
                    s.owner = Some(Arc::new(owner));
                    s.identity = next;
                    s.editing = None;
                    s.message = "Profile saved on this device.".into();
                } else {
                    s.message =
                        "Could not confirm the save. Reopen Profile before trying again.".into();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
fn link_input(
    value: &str,
    w: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) -> Entity<InputState> {
    cx.new(|cx| {
        InputState::new(w, cx)
            .placeholder("Public HTTPS link (optional)")
            .default_value(value.to_owned())
            .validate(|s, _| s.len() <= 512)
    })
}
fn note(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
fn row() -> Div {
    div().w_full().flex().items_center().gap_2().min_w_0()
}
fn title(text: impl Into<SharedString>) -> Div {
    div()
        .text_base()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.into())
}
fn cover(i: usize) -> Arc<Image> {
    static ART: [std::sync::OnceLock<Arc<Image>>; 6] = [const { std::sync::OnceLock::new() }; 6];
    ART[i].get_or_init(||{
        let (_,a,b,_)=BANNERS[i];
        let x=[580,170,420,660,320,530][i];
        let svg=format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="1520" height="160" viewBox="0 0 760 80">
<defs><linearGradient id="g" x2="1" y2=".35"><stop stop-color="#{a}"/><stop offset="1" stop-color="#{b}"/></linearGradient></defs>
<path fill="url(#g)" d="M0 0h760v80H0z"/>
<circle cx="{x}" cy="38" r="37" fill="white" opacity=".12"/><circle cx="{x}" cy="38" r="21" fill="#fff4d4"/>
<path d="M0 54Q84 14 200 52T421 42T640 54T800 32V80H0Z" fill="#{a}" opacity=".55"/>
<path d="M0 62Q150 89 270 56T510 62T760 41V80H0Z" fill="#101a43" opacity=".42"/>
<path fill="#fff" d="m100 17 1-4 1 4 4 1-4 1-1 4-1-4-4-1zM214 19h2v2h-2zM510 12h2v2h-2zM683 22h3v3h-3zM307 25h2v2h-2z"/>
</svg>"##);
        Arc::new(Image::from_bytes(ImageFormat::Svg,svg.into_bytes()))
    }).clone()
}
impl OrdinaryStartupView {
    pub(super) fn profile_header(&self, hero: Div, busy: bool, cx: &mut Context<Self>) -> Div {
        let s = &self.profile_activity.card;
        let id = s.editing.as_ref().map_or(&s.identity, |e| &e.draft);
        let mut top = div()
            .w_full()
            .rounded_xl()
            .overflow_hidden()
            .bg(cx.theme().primary.opacity(0.07))
            .child(
                img(cover(id.banner))
                    .w_full()
                    .h(px(72.))
                    .object_fit(ObjectFit::Cover),
            );
        let mut hero = hero;
        if s.editing.is_none() {
            hero = hero.child(
                Button::new("profile.edit")
                    .outline()
                    .compact()
                    .label("Edit profile")
                    .on_activate(
                        busy || s.owner.is_none(),
                        cx.listener(|v, _, w, cx| v.edit_card(w, cx)),
                    ),
            );
        }
        top = top.child(hero);
        if let Some(e) = &s.editing {
            let mut avatars = div().flex().flex_wrap().gap_2();
            for i in 0..12usize {
                avatars = avatars.child(
                    Button::new(("profile.mascot", i))
                        .ghost()
                        .rounded_full()
                        .size(px(44.))
                        .selected(i == e.draft.avatar as usize)
                        .accessibility_label(format!("Muse avatar {}", i + 1))
                        .child(img(layout::mascot::avatar(i as u8)).size(px(36.)))
                        .on_activate(
                            s.saving,
                            cx.listener(move |v, _, _, cx| {
                                if let Some(e) = &mut v.profile_activity.card.editing {
                                    e.draft.avatar = i as u8;
                                    cx.notify();
                                }
                            }),
                        ),
                );
            }
            let flags = s.unlocks(self.profile_activity.review.as_ref());
            let mut banners = div().flex().flex_wrap().gap_2();
            for (i, (label, _, _, hint)) in BANNERS.iter().copied().enumerate() {
                let locked = !flags[i];
                let mut btn = Button::new(("profile.banner", i))
                    .outline()
                    .selected(i == id.banner)
                    .tooltip(hint)
                    .label(label);
                if locked {
                    btn = btn.icon(ShellIcon::LockKeyhole);
                }
                banners = banners.child(btn.on_activate(
                    locked || s.saving,
                    cx.listener(move |v, _, _, cx| {
                        if let Some(e) = &mut v.profile_activity.card.editing {
                            e.draft.banner = i;
                            cx.notify();
                        }
                    }),
                ));
            }
            let hints = BANNERS
                .iter()
                .enumerate()
                .filter(|(i, _)| !flags[*i])
                .map(|(_, b)| format!("{} · {}", b.0, b.3))
                .collect::<Vec<_>>();
            let mut form = div()
                .px_3()
                .pb_3()
                .flex()
                .flex_col()
                .gap_2()
                .child(Input::new(&e.name).aria_label("Muse display name"))
                .child(title("Choose your Muse"))
                .child(avatars)
                .child(title("Banner"))
                .child(banners);
            for hint in hints {
                form = form.child(note(hint, cx));
            }
            top = top.child(form);
        }
        top
    }
    pub(super) fn profile_showcase(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let pane = &self.profile_activity;
        let s = &pane.card;
        let mut items = Vec::new();
        if let Some(r) = &pane.review {
            items.extend(
                r.ranked
                    .iter()
                    .map(|p| Item::new("Project", &p.id, &p.name)),
            );
        }
        items.extend(s.items.iter().cloned());
        let mut panel = div().w_full().flex().flex_col().gap_2();
        if let Some(review) = &pane.review {
            let label = review.tokens.map_or_else(
                || "No saved token reports".into(),
                |n| format!("{n} tokens reported across {} saved chats", review.reports),
            );
            panel = panel.child(note(label, cx));
        }
        let mut header = row().justify_between().flex_wrap().child(title("Showcase"));
        if let Some(editor) = &s.editing {
            let draft = &editor.draft;
            header = header.child(note(format!("{} of 6 featured", draft.pins.len()), cx));
            panel=panel.child(header).child(note("Feature a project, site or Work item. Choose Include to add its title and optional link to your share preview.",cx));
            for (i, pin) in draft.pins.iter().enumerate() {
                let item = items.iter().find(|a| a.key == pin.key);
                let name = item.map_or_else(
                    || "Unavailable item".to_owned(),
                    |a| format!("{} · {}", a.kind, a.name),
                );
                let mut controls = row()
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(
                        Button::new(("profile.pin.share", i))
                            .compact()
                            .outline()
                            .label(if pin.shared {
                                "Make private"
                            } else {
                                "Include"
                            })
                            .on_activate(
                                s.saving || item.is_none(),
                                cx.listener(move |v, _, _, cx| {
                                    if let Some(p) = v
                                        .profile_activity
                                        .card
                                        .editing
                                        .as_mut()
                                        .and_then(|e| e.draft.pins.get_mut(i))
                                    {
                                        p.shared = !p.shared;
                                        cx.notify();
                                    }
                                }),
                            ),
                    );
                controls = controls.child(
                    Button::new(("profile.pin.remove", i))
                        .ghost()
                        .compact()
                        .icon(ShellIcon::X)
                        .accessibility_label("Remove from showcase")
                        .on_activate(
                            s.saving,
                            cx.listener(move |v, _, _, cx| {
                                if let Some(e) = &mut v.profile_activity.card.editing {
                                    if i < e.draft.pins.len() {
                                        let p = e.draft.pins.remove(i);
                                        e.links.remove(&p.key);
                                        cx.notify();
                                    }
                                }
                            }),
                        ),
                );
                panel = panel.child(controls);
                if pin.shared {
                    if let Some(input) = editor.links.get(&pin.key) {
                        panel = panel.child(Input::new(input).aria_label("Optional public link"));
                    }
                }
            }
            let start = editor.page * 6;
            for (i, item) in items.iter().enumerate().skip(start).take(6) {
                let key = item.key.clone();
                let pinned = draft.pins.iter().any(|p| p.key == key);
                let mut line = row()
                    .child(note(item.kind, cx).w(px(65.)))
                    .child(div().flex_1().min_w_0().truncate().child(item.name.clone()));
                line = line.child(
                    Button::new(("profile.add", i))
                        .compact()
                        .ghost()
                        .label(if pinned { "Featured" } else { "+ Feature" })
                        .on_activate(
                            s.saving || pinned || draft.pins.len() >= 6,
                            cx.listener(move |v, _, w, cx| {
                                if let Some(e) = &mut v.profile_activity.card.editing {
                                    if e.draft.pins.len() < 6
                                        && !e.draft.pins.iter().any(|p| p.key == key)
                                    {
                                        e.links.insert(key.clone(), link_input("", w, cx));
                                        e.draft.pins.push(Pin {
                                            key: key.clone(),
                                            shared: false,
                                            link: String::new(),
                                        });
                                        cx.notify();
                                    }
                                }
                            }),
                        ),
                );
                panel = panel.child(line);
            }
            if items.is_empty() {
                panel = panel.child(note(
                    "Save a site, Work item or project to feature it here.",
                    cx,
                ));
            }
            if s.limited
                || pane
                    .review
                    .as_ref()
                    .is_some_and(|r| r.project_count > r.ranked.len())
            {
                panel = panel.child(note(
                    "Showing available projects and recent library items only.",
                    cx,
                ));
            }
            if items.len() > 6 {
                let mut pages = row();
                for (id, text, target) in [
                    ("profile.prev", "Previous", editor.page.checked_sub(1)),
                    (
                        "profile.next",
                        "Next",
                        (start + 6 < items.len()).then_some(editor.page + 1),
                    ),
                ] {
                    pages = pages.child(Button::new(id).ghost().compact().label(text).on_activate(
                        target.is_none(),
                        cx.listener(move |v, _, _, cx| {
                            if let (Some(e), Some(n)) =
                                (&mut v.profile_activity.card.editing, target)
                            {
                                e.page = n;
                                cx.notify();
                            }
                        }),
                    ));
                }
                panel = panel.child(pages);
            }
            panel = panel.child(
                row()
                    .justify_end()
                    .child(
                        Button::new("profile.cancel")
                            .ghost()
                            .label("Cancel")
                            .on_activate(
                                s.saving,
                                cx.listener(|v, _, _, cx| {
                                    let s = &mut v.profile_activity.card;
                                    s.editing = None;
                                    s.message.clear();
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        Button::new("profile.save")
                            .primary()
                            .label(if s.saving {
                                "Saving…"
                            } else {
                                "Save profile"
                            })
                            .on_activate(
                                s.saving || busy,
                                cx.listener(|v, _, _, cx| v.save_card(cx)),
                            ),
                    ),
            );
        } else {
            let text = s.identity.share_text(&items);
            if text.is_some() {
                header = header.child(
                    Button::new("profile.preview")
                        .compact()
                        .outline()
                        .label(if s.preview {
                            "Close preview"
                        } else {
                            "Share preview"
                        })
                        .on_activate(
                            false,
                            cx.listener(|v, _, _, cx| {
                                let s = &mut v.profile_activity.card;
                                s.preview = !s.preview;
                                s.message.clear();
                                cx.notify();
                            }),
                        ),
                );
            }
            panel = panel.child(header);
            if s.identity.pins.is_empty() {
                panel=panel.child(note("Use Edit profile to feature your projects, sites and Work. Everything starts private.",cx));
            }
            for pin in &s.identity.pins {
                let item = items.iter().find(|i| i.key == pin.key);
                if let Some(item) = item {
                    panel = panel.child(
                        row()
                            .child(note(item.kind, cx).w(px(65.)))
                            .child(div().flex_1().min_w_0().truncate().child(item.name.clone()))
                            .child(note(if pin.shared { "In preview" } else { "Private" }, cx)),
                    );
                } else {
                    panel = panel.child(note("Unavailable item · excluded from sharing", cx));
                }
            }
            if let Some(text) = text.filter(|_| s.preview) {
                panel=panel.child(div().p_3().rounded_lg().bg(cx.theme().muted).child(text.clone()))
                    .child(note("Only the text above will be copied. Files stay private. Changing visibility won’t recall earlier copies.",cx))
                    .child(Button::new("profile.copy").primary().label("Copy showcase").on_activate(busy,cx.listener(move|v,_,_,cx|{
                        if v.profile_activity.card.preview&&v.section==Section::Profile{
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            v.profile_activity.card.message="Showcase copied. Paste it where you want to share it.".into();cx.notify();
                        }
                    })));
            }
        }
        if !s.message.is_empty() {
            panel = panel.child(note(s.message.clone(), cx));
        }
        panel
    }
}

#[cfg(test)]
mod card_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn copy_only_explicitly_included_available_items() {
        let site = Item::new("Site", "1", "Studio");
        let project = Item::new("Project", "1", "Private project");
        let missing = Item::new("Work", "2", "Deleted");
        let mut profile = Identity::default();
        for i in [&site, &project, &missing] {
            profile.pins.push(Pin {
                key: i.key.clone(),
                shared: false,
                link: String::new(),
            });
        }
        let list = [site, project];
        assert_eq!(profile.share_text(&list), None);
        profile.pins[0].shared = true;
        profile.pins[0].link = "https://example.org/studio".into();
        profile.pins[2].shared = true;
        profile.pins[2].link = "https://example.org/deleted".into();
        assert!(profile.valid());
        assert_eq!(
            profile.share_text(&list).unwrap(),
            "My showcase · MuseBench\nSite · Studio\nhttps://example.org/studio"
        );
        profile.pins[0].shared = false;
        assert!(profile.share_text(&list).is_none());
    }
    #[::core::prelude::v1::test]
    fn rejects_unsafe_links_and_unknown_presets() {
        for bad in [
            "file:///C:/secret",
            "https://user:pw@example.org/",
            "https://example.org/?token=test",
            "http://example.org",
            "https://localhost/",
            "https://example.org/#secret",
        ] {
            assert!(!safe_link(bad));
        }
        let mut profile = Identity {
            banner: 5,
            ..Default::default()
        };
        assert!(!profile.valid());
        profile.unlocked[5] = true;
        assert!(profile.valid());
        profile.avatar = 12;
        assert!(!profile.valid());
    }
}
