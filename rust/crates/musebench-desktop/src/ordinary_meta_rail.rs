use super::*;
use base64::Engine as _;
use collection_document::{meta_location, source_url};
use gpui_kit::prelude::FluentBuilder;
use meta_document::Chat;
use musebench_platform::ordinary_profile::SavedMetaChatPins;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Default)]
pub(super) struct Rail {
    snapshot: Option<Snapshot>,
    pending: bool,
    next: Option<Instant>,
    original: bool,
    pins_closed: bool,
    recent_closed: bool,
    action: Option<(String, String)>,
    pin_error: bool,
}
#[derive(Deserialize, PartialEq)]
struct Row {
    title: String,
    path: String,
    pinned: bool,
}
#[derive(Deserialize, PartialEq)]
struct Page {
    handle: String,
    history: Vec<Row>,
    current: String,
    tools: Vec<String>,
    photo: Option<String>,
}
pub(super) struct Snapshot {
    tab: Rc<RefCell<TabState>>,
    epoch: (u64, u64),
    page: Page,
    rows: Vec<Chat>,
    basis: Option<String>,
    photo: Option<Arc<Image>>,
}
fn owner(handle: &str) -> String {
    format!(
        "meta:{:x}",
        Sha256::digest(handle.to_ascii_lowercase().as_bytes())
    )
}
fn rows(page: &Page, pins: Option<&Value>) -> Result<Vec<Chat>, ()> {
    if page.handle.is_empty()
        || page.handle.len() > 100
        || !page
            .handle
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
        || page.history.len() > 120
    {
        return Err(());
    }
    let key = owner(&page.handle);
    let mut rows = Vec::new();
    for r in &page.history {
        let chat = Chat::new(
            &key,
            r.title.clone(),
            r.title.clone(),
            Some(r.path.clone()),
            r.pinned,
        )
        .ok_or(())?;
        if !rows.iter().any(|c: &Chat| c.id == chat.id) {
            rows.push(chat);
        }
    }
    if let Some(store) = pins {
        rows = Chat::merge_local(&key, rows, store)?;
    }
    rows.retain(|c| c.path.is_some());
    Ok(rows)
}
fn eligible(s: &TabState) -> bool {
    s.visible
        && s.committed_site
        && !s.loading
        && !s.auth
        && !s.expired
        && !s.failed
        && !s.closed
        && !s.account_boundary
        && !s.process_failed
}
impl Pane {
    fn rail_tab(&self) -> Option<&Tab> {
        if !self.visible
            || self.closing
            || self.unknown
            || self.tab(Kind::Account).is_some()
            || self.signals.borrow().popup.is_some()
            || self.signals.borrow().invalidate.is_some()
            || self.selected != Some(Kind::Destination(PersonalDestination::Chat))
        {
            return None;
        }
        self.tab(self.selected?)
            .filter(|t| eligible(&t.state.borrow()))
    }
    pub(super) fn snapshot(&self) -> Option<&Snapshot> {
        let tab = self.rail_tab()?;
        let s = tab.state.borrow();
        self.rail.snapshot.as_ref().filter(|p| {
            Rc::ptr_eq(&p.tab, &tab.state) && p.epoch == (s.navigation, s.history_epoch)
        })
    }
}

impl OrdinaryStartupView {
    pub(super) fn watch_meta_rail(&mut self, cx: &mut Context<Self>) {
        let pane = &mut self.personal_browser;
        if pane.rail.pending {
            return;
        }
        let Some(tab) = pane.rail_tab() else {
            if pane.rail.snapshot.take().is_some() {
                cx.notify();
            }
            pane.rail.action = None;
            return;
        };
        let restore = pane.rail.original || pane.browser_focus || self.appearance.collapsed();
        if restore && pane.rail.snapshot.is_none() {
            return;
        }
        if !restore
            && pane.rail.action.is_none()
            && pane.rail.next.is_some_and(|t| Instant::now() < t)
        {
            return;
        }
        let web = tab.view.read(cx).raw().webview();
        let state = tab.state.clone();
        let epoch = {
            let s = state.borrow();
            (s.navigation, s.history_epoch)
        };
        let Ok(url) = source_url(&web) else { return };
        if meta_location(&Routes::Official, &url).is_none() {
            return;
        }
        let profile = self.saved.profile.clone();
        if !pane.same_personal_profile(&profile) {
            return;
        }
        let action = pane.rail.action.take();
        let signals = pane.signals.clone();
        let executor = cx.background_executor().clone();
        pane.rail.pending = true;
        cx.spawn(async move |this,cx|{
            let deadline=Instant::now()+Duration::from_secs(2);
            let current=||{
                let s=state.borrow();
                let events=signals.borrow();
                if eligible(&s) && epoch==(s.navigation,s.history_epoch) && events.invalidate.is_none() && events.popup.is_none() && Instant::now()<deadline && source_url(&web)?==url {Ok(())}else{Err(())}
            };
            let result:Result<Value,()>=async {
                let frame=tool_driver::bounded_document_call(&web,&executor,"Page.getFrameTree",json!({}),current).await?;
                let id=frame["frameTree"]["frame"]["id"].as_str().ok_or(())?;
                let world=tool_driver::bounded_document_call(&web,&executor,"Page.createIsolatedWorld",json!({"frameId":id,"worldName":"MuseBenchSidebar"}),current).await?;
                let context=world["executionContextId"].as_u64().ok_or(())?;
                let (op,handle,arg)=if restore {("restore","","")} else if let Some((h,a))=&action {("click",h.as_str(),a.as_str())} else {("read","","")};
                let value=tool_driver::bounded_document_call(&web,&executor,"Runtime.callFunctionOn",json!({
                    "executionContextId":context,"functionDeclaration":include_str!("ordinary_meta_rail.js").trim_start_matches('\u{feff}'),
                    "arguments":[{"value":op},{"value":handle},{"value":arg}],"returnByValue":true
                }),current).await?;
                Ok(value["result"]["value"].clone())
            }.await;
            let clicked=result==Ok(Value::Bool(true));
            let mut page=result.ok().and_then(|v|serde_json::from_value::<Page>(v).ok());
            let unchanged=this.read_with(cx,|v,_| v.personal_browser.snapshot().is_some_and(|s|Some(&s.page)==page.as_ref())).unwrap_or(false);
            let mut snapshot=None;
            if !unchanged {
                if let Some(data)=page.take(){
                    let key=owner(&data.handle);
                    let target=profile.clone();
                    let stored=executor.spawn(async move {SavedMetaChatPins::open(target).ok()?.read(&key).ok()}).await;
                    if let Ok(chats)=rows(&data,stored.as_ref()){
                        let photo=data.photo.as_deref().and_then(|src|src.strip_prefix("data:image/png;base64,"))
                            .and_then(|s|base64::engine::general_purpose::STANDARD.decode(s).ok())
                            .map(|bytes|Arc::new(Image::from_bytes(ImageFormat::Png,bytes)));
                        snapshot=Some(Snapshot{tab:state.clone(),epoch,page:data,rows:chats,photo,basis:stored.and_then(|s|s["basis"].as_str().map(str::to_owned))});
                    }
                }
            }
            let _=this.update(cx,|view,cx|{
                let pane=&mut view.personal_browser;
                pane.rail.pending=false;
                pane.rail.next=Some(Instant::now()+Duration::from_millis(if clicked{180}else{1400}));
                if !clicked && !unchanged {
                    let valid=pane.rail_tab().is_some_and(|t|Rc::ptr_eq(&t.state,&state)) && current().is_ok() && Arc::ptr_eq(&profile,&view.saved.profile);
                    let old=pane.rail.snapshot.take();
                    if valid && !restore {pane.rail.snapshot=snapshot;}
                    if old.is_some() || pane.rail.snapshot.is_some(){cx.notify();}
                }
            });
        }).detach();
    }

    pub(in crate::ordinary_startup_view) fn meta_identity(
        &self,
    ) -> Option<(String, Option<Arc<Image>>)> {
        let s = self.personal_browser.snapshot()?;
        Some((s.page.handle.clone(), s.photo.clone()))
    }

    pub(in crate::ordinary_startup_view) fn meta_controls(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let pane = &self.personal_browser;
        if pane.rail.original && pane.rail_tab().is_some() {
            return Some(
                div().child(
                    Button::new("meta.integrate")
                        .ghost()
                        .label("Use MuseBench sidebar")
                        .on_activate(
                            false,
                            cx.listener(|v, _, _, cx| {
                                v.personal_browser.rail.original = false;
                                v.personal_browser.rail.next = None;
                                cx.notify();
                            }),
                        ),
                ),
            );
        }
        let s = pane.snapshot()?;
        let mut bar = div().w_full().flex().flex_col().gap(px(2.));
        let action = |id: &'static str,
                      title: &'static str,
                      icon,
                      path: &'static str,
                      cx: &mut Context<Self>| {
            let handle = s.page.handle.clone();
            let b = Button::new(id)
                .ghost()
                .rounded(px(11.))
                .h(px(34.))
                .accessibility_label(title)
                .on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        v.personal_browser.rail.action = Some((handle.clone(), path.to_owned()));
                        cx.notify();
                    }),
                );
            if path == "search" {
                b.w(px(34.)).rounded(px(17.)).icon(icon).tooltip("Search Meta AI")
            } else {
                b.w_full()
                    .px_2()
                    .selected(s.page.current == path)
                    .child(workspace_rail::row(icon, title))
            }
        };
        bar = bar.child(
            div()
                .flex()
                .items_center()
                .gap_1()
                .child(div().flex_1().min_w_0().child(action(
                    "meta.new",
                    "New chat",
                    ShellIcon::MessageSquarePlus,
                    "new",
                    cx,
                )))
                .child(action(
                    "meta.find",
                    "Search",
                    ShellIcon::Search,
                    "search",
                    cx,
                ))
                .child(
                    Button::new("meta.original")
                        .ghost()
                        .w(px(34.)).h(px(34.)).rounded(px(17.))
                        .icon(ShellIcon::PanelLeft)
                        .tooltip("Show Meta’s original sidebar")
                        .accessibility_label("Show Meta’s original sidebar")
                        .on_activate(
                            false,
                            cx.listener(|v, _, _, cx| {
                                v.personal_browser.rail.original = true;
                                cx.notify();
                            }),
                        ),
                ),
        );
        for (id, name, icon, path) in [
            ("meta.media", "Media", ShellIcon::ImagePlus, "/create"),
            ("meta.art", "Artifacts", ShellIcon::Layers, "/artifacts"),
            (
                "meta.scheduled",
                "Scheduled",
                ShellIcon::Clock,
                "/scheduled",
            ),
            ("meta.vibes", "Vibes", ShellIcon::Sparkles, "/vibes"),
        ] {
            if s.page.tools.iter().any(|p| p == path) {
                bar = bar.child(action(id, name, icon, path, cx));
            }
        }
        Some(bar)
    }
    pub(in crate::ordinary_startup_view) fn meta_chats(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let rail = &self.personal_browser.rail;
        let s = self.personal_browser.snapshot()?;
        let mut list = div().w_full().flex().flex_col().flex_shrink_0().gap(px(1.));
        if rail.pin_error {
            list = list.child(div().text_xs().px_2().child("Couldn’t save pin"));
        }
        for (pinned, label, closed) in [
            (true, "Pinned", rail.pins_closed),
            (false, "Recents", rail.recent_closed),
        ] {
            let mut chats = s
                .rows
                .iter()
                .filter(|r| (r.provider_pin || r.local_pin) == pinned)
                .peekable();
            if chats.peek().is_none() {
                continue;
            }
            list = list.child(
                Button::new(if pinned {
                    "meta.pin.toggle"
                } else {
                    "meta.recent.toggle"
                })
                .ghost()
                .w_full()
                .h(px(30.))
                .rounded(px(10.))
                .px_2()
                .mt_2()
                .accessibility_label(format!("{} {label}", if closed { "Expand" } else { "Collapse" }))
                .toggled(!closed)
                .child(workspace_rail::section_label(label, !closed, cx))
                .on_activate(
                    false,
                    cx.listener(move |v, _, _, cx| {
                        let r = &mut v.personal_browser.rail;
                        if pinned {
                            r.pins_closed = !r.pins_closed;
                        } else {
                            r.recent_closed = !r.recent_closed;
                        }
                        cx.notify();
                    }),
                ),
            );
            for chat in chats.take(if closed { 0 } else { 240 }) {
                let Some(path) = chat.path.clone() else {
                    continue;
                };
                let active = s.page.current == path;
                let handle = s.page.handle.clone();
                let group = SharedString::from(format!("meta-row-{}", chat.id));
                let title = chat.title.clone();
                let mut row = div()
                    .group(group.clone())
                    .flex()
                    .items_center()
                    .rounded(px(16.))
                    .child(
                        div().flex_1().min_w_0().child(
                            Button::new(group.clone())
                                .ghost()
                                .w_full()
                                .h(px(32.))
                                .rounded(px(16.))
                                .px_2()
                                .accessibility_label(if active { format!("{title} (selected)") } else { title.clone() })
                                .tooltip(title.clone())
                                .child(
                                    workspace_rail::chat_line(active, None, cx)
                                        .child(div().min_w_0().flex_1().truncate().text_size(px(13.))
                                            .when(active, |text| text.text_color(cx.theme().foreground)
                                                .font_weight(FontWeight::SEMIBOLD))
                                            .child(title)),
                                )
                                .on_activate(
                                    busy,
                                    cx.listener(move |v, _, _, cx| {
                                        v.personal_browser.rail.action =
                                            Some((handle.clone(), path.clone()));
                                        cx.notify();
                                    }),
                                ),
                        ),
                    );
                if !chat.provider_pin && s.basis.is_some() {
                    let id = chat.id.clone();
                    let label = if chat.local_pin {
                        "Unpin locally"
                    } else {
                        "Pin locally"
                    };
                    row = row.child(
                        div()
                            .when(!pinned && !active, |el| {
                                el.opacity(0.62).group_hover(group, |e| e.opacity(1.))
                            })
                            .child(
                                Button::new(SharedString::from(format!("meta-pin-{id}")))
                                    .ghost()
                                    .compact()
                                    .icon(ShellIcon::Pin)
                                    .tooltip(label)
                                    .accessibility_label(label)
                                    .on_activate(
                                        busy,
                                        cx.listener(move |v, _, _, cx| v.pin_meta_chat(&id, cx)),
                                    ),
                            ),
                    );
                }
                list = list.child(row);
            }
        }
        Some(list)
    }
    fn pin_meta_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(s) = self.personal_browser.snapshot() else {
            return;
        };
        let Some(chat) = s
            .rows
            .iter()
            .find(|c| c.id == id && !c.provider_pin)
            .cloned()
        else {
            return;
        };
        let Some(basis) = s.basis.clone() else { return };
        let key = owner(&s.page.handle);
        let target = self.saved.profile.clone();
        let job = cx.background_executor().spawn(async move {
            let store = SavedMetaChatPins::open(target).ok()?;
            store
                .set_reviewed_checked(&key, &basis, &chat.pin_value(), &chat.id, !chat.local_pin)
                .ok()?;
            store.read(&key).ok()
        });
        let handle = s.page.handle.clone();
        cx.spawn(async move |this, cx| {
            let saved = job.await;
            let _ = this.update(cx, |v, cx| {
                let rail = &mut v.personal_browser.rail;
                if let Some(s) = rail.snapshot.as_mut().filter(|s| s.page.handle == handle) {
                    rail.pin_error = saved.is_none();
                    if let Some(data) = saved {
                        if let Ok(chats) = rows(&s.page, Some(&data)) {
                            s.rows = chats;
                            s.basis = data["basis"].as_str().map(str::to_owned);
                        }
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Page {
        let row = |path: &str| Row {
            path: path.into(),
            title: "Same title".into(),
            pinned: false,
        };
        Page {
            handle: "test_user".into(),
            history: vec![row("/c/123"), row("/c/234"), row("/c/123")],
            current: "/".into(),
            tools: vec![],
            photo: None,
        }
    }
    #[::core::prelude::v1::test]
    fn meta_rail_deduplicates_by_conversation_not_title() {
        let page = sample();
        let chats = rows(&page, None).unwrap();
        assert_eq!(chats.len(), 2);
        assert_ne!(chats[0].id, chats[1].id);
        let pins = json!({"rows":[{"id":chats[1].id,"title":"Same title","label":"Same title","path":"/c/234"}]});
        let pinned = rows(&page, Some(&pins)).unwrap();
        assert!(pinned[1].local_pin && !pinned[0].local_pin);
        let mut other = page;
        other.handle = "other".into();
        assert!(rows(&other, Some(&pins)).is_err());
    }
    #[::core::prelude::v1::test]
    fn meta_rail_rejects_foreign_and_ambiguous_links() {
        for path in [
            "//example.com",
            "/c/abc?redirect=x",
            "/c/../other",
            "/settings",
            "https://www.meta.ai/c/abc",
        ] {
            let mut page = sample();
            page.history[0].path = path.into();
            assert!(rows(&page, None).is_err());
        }
    }
}
