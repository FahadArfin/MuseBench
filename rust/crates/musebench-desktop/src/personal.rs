//! Native Personal controls; remote documents occupy only the measured viewport.
//! The shell injects one native action owner and the retained-view bounds hook.
#[cfg(test)]
use ::core::prelude::v1::test;
use gpui_kit::{
    component::{button::Button, input::{Input, InputEvent, InputState}, Disableable},
    prelude::FluentBuilder,
    *,
};
use musebench_core::personal::PersonalDestination;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone, Copy, Debug)]
pub enum MuseAction {
    Search,
    Feed,
    Library,
    Settings,
    Connections,
    Whatsapp,
}
#[derive(Clone, Copy, Debug)]
pub enum MetaAction {
    NewChat,
    Search,
    Media,
    Artifacts,
    Scheduled,
    Vibes,
}
#[derive(Clone, Copy, Debug)]
pub enum SettingsSection {
    General,
    Apps,
}
#[derive(Clone, Copy, Debug)]
pub enum ScheduleAction {
    New,
    Edit,
    Options,
}
#[derive(Clone, Copy, Debug)]
pub enum MetaApp {
    GoogleDrive,
    Gmail,
    GoogleCalendar,
    GoogleContacts,
    OpenTable,
    OutlookCalendar,
    OutlookPeople,
    OutlookEmail,
}
impl MetaApp {
    pub fn id(self) -> &'static str {
        match self {
            Self::GoogleDrive => "google-drive",
            Self::Gmail => "gmail",
            Self::GoogleCalendar => "google-calendar",
            Self::GoogleContacts => "google-contacts",
            Self::OpenTable => "opentable",
            Self::OutlookCalendar => "outlook-calendar",
            Self::OutlookPeople => "outlook-people",
            Self::OutlookEmail => "outlook-email",
        }
    }
}
#[derive(Clone, Debug)]
pub enum PersonalCommand {
    Navigate(PersonalDestination),
    Back,
    Forward,
    Reload,
    OpenExternal,
    OpenNoticeExternal,
    DismissNotice,
    RefreshLibrary,
    NewMuseChat,
    SelectItem(String),
    Presentation(bool),
    Appearance {
        light: bool,
        size: TextSize,
        mono: bool,
        reduced_motion: bool,
    },
    ServiceAction(MuseAction),
    MetaAction(MetaAction),
    MetaSettings(SettingsSection),
    MetaAppsRefresh,
    MetaAppsConnect(MetaApp),
    MetaChatsRefresh,
    MetaChatOpen(String),
    MetaChatPin {
        id: String,
        pinned: bool,
    },
    Schedule {
        action: ScheduleAction,
        id: Option<String>,
    },
}
#[derive(Clone, Copy, Debug)]
pub enum TextSize {
    Small,
    Medium,
    Large,
}
impl PersonalCommand {
    pub fn wire(&self) -> Value {
        match self {
            Self::Navigate(d) => json!({"type":"navigate","destination":d.id()}),
            Self::Back => json!({"type":"back"}),
            Self::Forward => json!({"type":"forward"}),
            Self::Reload => json!({"type":"reload"}),
            Self::OpenExternal => json!({"type":"openExternal"}),
            Self::OpenNoticeExternal => json!({"type":"openNoticeExternal"}),
            Self::DismissNotice => json!({"type":"dismissNotice"}),
            Self::RefreshLibrary => json!({"type":"refreshLibrary"}),
            Self::NewMuseChat => json!({"type":"newMuseChat"}),
            Self::SelectItem(id) => json!({"type":"selectItem","id":id}),
            Self::Presentation(compact) => json!({"type":"presentation","compact":compact}),
            Self::Appearance {
                light,
                size,
                mono,
                reduced_motion,
            } => {
                json!({"type":"appearance","appearance":{"theme":if *light{"light"}else{"dark"},"textSize":match size{TextSize::Small=>"small",TextSize::Medium=>"medium",TextSize::Large=>"large"},"font":if *mono{"mono"}else{"system"},"reducedMotion":reduced_motion}})
            }
            Self::ServiceAction(action) => {
                json!({"type":"serviceAction","action":match action{MuseAction::Search=>"search",MuseAction::Feed=>"feed",MuseAction::Library=>"library",MuseAction::Settings=>"settings",MuseAction::Connections=>"connections",MuseAction::Whatsapp=>"whatsapp"}})
            }
            Self::MetaAction(action) => {
                json!({"type":"metaAction","action":match action{MetaAction::NewChat=>"newChat",MetaAction::Search=>"search",MetaAction::Media=>"media",MetaAction::Artifacts=>"artifacts",MetaAction::Scheduled=>"scheduled",MetaAction::Vibes=>"vibes"}})
            }
            Self::MetaSettings(section) => {
                json!({"type":"metaSettings","section":match section{SettingsSection::General=>"general",SettingsSection::Apps=>"apps"}})
            }
            Self::MetaAppsRefresh => json!({"type":"metaApps","action":"refresh"}),
            Self::MetaAppsConnect(app) => {
                json!({"type":"metaApps","action":"connect","appId":app.id()})
            }
            Self::MetaChatsRefresh => json!({"type":"metaChats","action":"refresh"}),
            Self::MetaChatOpen(id) => json!({"type":"metaChats","action":"open","id":id}),
            Self::MetaChatPin { id, pinned } => {
                json!({"type":"metaChats","action":"pin","id":id,"pinned":pinned})
            }
            Self::Schedule { action, id } => {
                let mut value = json!({"type":"scheduleAction","action":match action{ScheduleAction::New=>"new",ScheduleAction::Edit=>"edit",ScheduleAction::Options=>"options"}});
                if let Some(id) = id {
                    value["id"] = json!(id);
                }
                value
            }
        }
    }
}
#[derive(Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PersonalSnapshot {
    generation: String,
    window_id: String,
    account_generation: u64,
    destination: String,
    loading: bool,
    can_go_back: bool,
    can_go_forward: bool,
    compact: bool,
    error: Option<String>,
    notice: Option<String>,
    profile: Option<Profile>,
    library: Library,
    meta_chats: Rows,
    schedules: Option<Rows>,
    meta_apps: Apps,
}
#[derive(Default, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Profile {
    display_name: String,
}
#[derive(Default, Clone, Deserialize)]
#[serde(default)]
struct Library {
    chats: Rows,
    ideas: Rows,
    goals: Rows,
}
#[derive(Default, Clone, Deserialize)]
#[serde(default)]
struct Rows {
    status: String,
    items: Vec<Row>,
}
#[derive(Default, Clone, Deserialize)]
#[serde(default)]
struct Row {
    id: String,
    title: String,
    timing: String,
    pinned: bool,
    ambiguous: bool,
}
#[derive(Default, Clone, Deserialize)]
#[serde(default)]
struct Apps {
    items: Vec<AppRow>,
}
#[derive(Default, Clone, Deserialize)]
#[serde(default)]
struct AppRow {
    id: String,
    status: String,
}

#[derive(Clone)]
pub(crate) struct PersonalMeasurementPaint {
    pub bounds: Bounds<Pixels>,
    pub clip: Bounds<Pixels>,
    pub viewport: Size<Pixels>,
}
type PersonalMeasurementPaintSink = Rc<dyn Fn(PersonalMeasurementPaint)>;

pub struct PersonalPanel {
    generation: String,
    window_id: String,
    snapshot: PersonalSnapshot,
    library_filter: Option<(Entity<InputState>, Subscription)>,
    send: Rc<dyn Fn(PersonalCommand)>,
    bounds: Rc<dyn Fn(Bounds<Pixels>)>,
    measurement_paint: Rc<RefCell<Option<PersonalMeasurementPaintSink>>>,
    #[allow(
        dead_code,
        reason = "Retained panel visibility callback; current retained controller lifecycle is owned by PersonalRuntime"
    )]
    visibility: Rc<dyn Fn(bool)>,
    light: bool,
    size: TextSize,
    mono: bool,
    reduced_motion: bool,
}
impl PersonalPanel {
    pub(crate) fn install_measurement_paint(
        &mut self,
        sink: impl Fn(PersonalMeasurementPaint) + 'static,
    ) -> Result<(), &'static str> {
        let mut current = self.measurement_paint.borrow_mut();
        if current.is_some() {
            return Err("Personal measurement paint sink already installed");
        }
        *current = Some(Rc::new(sink));
        Ok(())
    }
    pub fn new(
        generation: String,
        window_id: String,
        send: impl Fn(PersonalCommand) + 'static,
        bounds: impl Fn(Bounds<Pixels>) + 'static,
        visibility: impl Fn(bool) + 'static,
    ) -> Self {
        Self {
            generation,
            window_id,
            snapshot: PersonalSnapshot {
                destination: "chat".into(),
                compact: true,
                ..Default::default()
            },
            send: Rc::new(send),
            library_filter: None,
            bounds: Rc::new(bounds),
            measurement_paint: Rc::new(RefCell::new(None)),
            visibility: Rc::new(visibility),
            light: false,
            size: TextSize::Medium,
            mono: false,
            reduced_motion: false,
        }
    }
    /// Shell checks the host request sequence as well. Generation rejects a
    /// retired host; account generation rejects a pre-auth metadata response.
    pub fn apply_snapshot(&mut self, value: Value) -> bool {
        let Ok(next) = serde_json::from_value::<PersonalSnapshot>(value) else {
            return false;
        };
        if next.generation != self.generation
            || next.window_id != self.window_id
            || next.account_generation < self.snapshot.account_generation
            || PersonalDestination::from_id(&next.destination).is_none()
        {
            return false;
        }
        let groups = [
            &next.library.chats,
            &next.library.ideas,
            &next.library.goals,
            &next.meta_chats,
        ];
        if groups.iter().any(|g| {
            g.items.len() > 100
                || g.items
                    .iter()
                    .any(|r| r.id.len() > 128 || r.title.len() > 960)
        }) || next.schedules.as_ref().is_some_and(|g| g.items.len() > 100)
        {
            return false;
        }
        if self.snapshot.account_generation!=next.account_generation || self.snapshot.destination!=next.destination {
            self.library_filter=None;
        }
        self.snapshot = next;
        true
    }
    /// Parent calls on route changes and native menu/modal occlusion. Retained
    /// controllers must be hidden, not navigated or recreated, while occluded.
    #[allow(
        dead_code,
        reason = "Retained panel visibility API; current retained controller lifecycle is owned by PersonalRuntime"
    )]
    pub fn set_visible(&self, visible: bool) {
        (self.visibility)(visible);
    }
    fn appearance(&self) {
        (self.send)(PersonalCommand::Appearance {
            light: self.light,
            size: self.size,
            mono: self.mono,
            reduced_motion: self.reduced_motion,
        });
    }
    fn button(
        &self,
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        command: PersonalCommand,
        disabled: bool,
    ) -> Button {
        let id = id.into();
        let send = self.send.clone();
        Button::new(id.clone())
            .label(label)
            .accessibility_id(id)
            .disabled(disabled)
            .on_click(move |_, _, _| send(command.clone()))
    }
}
impl Render for PersonalPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_meta = self.snapshot.destination == "chat";
        let library = match self.snapshot.destination.as_str() {
            "ideas" => &self.snapshot.library.ideas,
            "goals" => &self.snapshot.library.goals,
            _ => &self.snapshot.library.chats,
        };
        let rows = if is_meta {
            &self.snapshot.meta_chats
        } else {
            library
        };
        if !rows.items.is_empty() && self.library_filter.is_none() {
            let field=cx.new(|cx|InputState::new(window,cx).placeholder("Filter saved titles").validate(|s,_|s.encode_utf16().count()<=240));
            let watch=cx.subscribe_in(&field,window,|_,_,event,_,cx|{if matches!(event,InputEvent::Change){cx.notify();}});
            self.library_filter=Some((field,watch));
        }
        let filter=self.library_filter.as_ref().map(|(field,_)|field.clone()).filter(|_|!rows.items.is_empty());
        let query=filter.as_ref().map(|field|field.read(cx).value().trim().to_lowercase()).unwrap_or_default();
        let filtered:Vec<_>=rows.items.iter().filter(|row|query.is_empty()||row.title.to_lowercase().contains(&query)).collect();
        let bounds = self.bounds.clone();
        let measurement_paint = self.measurement_paint.clone();
        let account = self
            .snapshot
            .profile
            .as_ref()
            .map(|p| p.display_name.as_str())
            .filter(|name| !name.is_empty())
            .unwrap_or("Personal account")
            .to_owned();
        div()
            .id("personal.panel")
            .role(Role::Group)
            .aria_label("Personal")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .child(
                div().flex().flex_wrap().gap_2().children(
                    [
                        (PersonalDestination::Bot, "Muse"),
                        (PersonalDestination::Chat, "Meta AI"),
                        (PersonalDestination::Ideas, "Ideas"),
                        (PersonalDestination::Goals, "Goals"),
                    ]
                    .into_iter()
                    .map(|(destination, label)| {
                        self.button(
                            format!("personal.destination.{}", destination.id()),
                            label,
                            PersonalCommand::Navigate(destination),
                            false,
                        )
                    }),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(self.button(
                        "personal.back",
                        "Back",
                        PersonalCommand::Back,
                        !self.snapshot.can_go_back,
                    ))
                    .child(self.button(
                        "personal.forward",
                        "Forward",
                        PersonalCommand::Forward,
                        !self.snapshot.can_go_forward,
                    ))
                    .child(self.button("personal.reload", "Reload", PersonalCommand::Reload, false))
                    .child(self.button(
                        "personal.external",
                        "Open in browser",
                        PersonalCommand::OpenExternal,
                        false,
                    ))
                    .child(self.button(
                        "personal.presentation",
                        if self.snapshot.compact {
                            "Original layout"
                        } else {
                            "Native layout"
                        },
                        PersonalCommand::Presentation(!self.snapshot.compact),
                        false,
                    ))
                    .child(account),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .when(is_meta, |bar| {
                        bar.children(
                            [
                                (MetaAction::NewChat, "New chat"),
                                (MetaAction::Search, "Search"),
                                (MetaAction::Media, "Media"),
                                (MetaAction::Artifacts, "Artifacts"),
                                (MetaAction::Scheduled, "Scheduled"),
                                (MetaAction::Vibes, "Vibes"),
                            ]
                            .into_iter()
                            .map(|(action, label)| {
                                self.button(
                                    format!("personal.meta.{label}"),
                                    label,
                                    PersonalCommand::MetaAction(action),
                                    false,
                                )
                            }),
                        )
                    })
                    .when(!is_meta, |bar| {
                        bar.child(self.button(
                            "personal.muse.new",
                            "New conversation",
                            PersonalCommand::NewMuseChat,
                            false,
                        ))
                        .children(
                            [
                                (MuseAction::Search, "Search"),
                                (MuseAction::Feed, "Feed"),
                                (MuseAction::Library, "Library"),
                                (MuseAction::Settings, "Settings"),
                                (MuseAction::Connections, "Connections"),
                                (MuseAction::Whatsapp, "WhatsApp"),
                            ]
                            .into_iter()
                            .map(|(action, label)| {
                                self.button(
                                    format!("personal.muse.{label}"),
                                    label,
                                    PersonalCommand::ServiceAction(action),
                                    false,
                                )
                            }),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        Button::new("personal.theme")
                            .label(if self.light {
                                "Dark theme"
                            } else {
                                "Light theme"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.light = !this.light;
                                this.appearance();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("personal.text-size")
                            .label("Text size")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.size = match this.size {
                                    TextSize::Small => TextSize::Medium,
                                    TextSize::Medium => TextSize::Large,
                                    TextSize::Large => TextSize::Small,
                                };
                                this.appearance();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("personal.font")
                            .label(if self.mono {
                                "System font"
                            } else {
                                "Mono font"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.mono = !this.mono;
                                this.appearance();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("personal.motion")
                            .label(if self.reduced_motion {
                                "Enable motion"
                            } else {
                                "Reduce motion"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reduced_motion = !this.reduced_motion;
                                this.appearance();
                                cx.notify();
                            })),
                    ),
            )
            .when(self.snapshot.loading, |view| view.child("Loading service…"))
            .when_some(self.snapshot.error.clone(), |view, error| view.child(error))
            .when_some(self.snapshot.notice.clone(), |view, notice| {
                view.child(
                    div()
                        .id("personal.notice")
                        .role(Role::Group)
                        .aria_label("Personal notice")
                        .child(notice)
                        .child(self.button(
                            "personal.notice.open",
                            "Open official service",
                            PersonalCommand::OpenNoticeExternal,
                            false,
                        ))
                        .child(self.button(
                            "personal.notice.dismiss",
                            "Dismiss",
                            PersonalCommand::DismissNotice,
                            false,
                        )),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .gap_2()
                    .child(
                        div()
                            .id("personal.library")
                            .role(Role::Group)
                            .aria_label("Personal library")
                            .w(px(240.))
                            .h_full()
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(self.button(
                                "personal.library.refresh",
                                "Refresh library",
                                if is_meta {
                                    PersonalCommand::MetaChatsRefresh
                                } else {
                                    PersonalCommand::RefreshLibrary
                                },
                                false,
                            ))
                            .child(rows.status.clone())
                            .when_some(filter,|view,field|view.child(Input::new(&field).aria_label("Filter saved Personal titles")))
                            .when(!query.is_empty() && filtered.is_empty(),|view|view.child("No matching titles."))
                            .children(filtered.iter().map(|row| {
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .child(self.button(
                                        format!("personal.item.{}", row.id),
                                        row.title.clone(),
                                        if is_meta {
                                            PersonalCommand::MetaChatOpen(row.id.clone())
                                        } else {
                                            PersonalCommand::SelectItem(row.id.clone())
                                        },
                                        false,
                                    ))
                                    .when(is_meta, |view| {
                                        view.child(self.button(
                                            format!("personal.pin.{}", row.id),
                                            if row.pinned { "Unpin" } else { "Pin" },
                                            PersonalCommand::MetaChatPin {
                                                id: row.id.clone(),
                                                pinned: !row.pinned,
                                            },
                                            self.snapshot.profile.is_none(),
                                        ))
                                    })
                            }))
                            .when(is_meta, |view| {
                                view.child(self.button(
                                    "personal.account.settings",
                                    "Account settings",
                                    PersonalCommand::MetaSettings(SettingsSection::General),
                                    false,
                                ))
                                .child(self.button(
                                    "personal.account.apps",
                                    "Connected apps",
                                    PersonalCommand::MetaSettings(SettingsSection::Apps),
                                    false,
                                ))
                                .child(self.button(
                                    "personal.apps.refresh",
                                    "Refresh app connections",
                                    PersonalCommand::MetaAppsRefresh,
                                    false,
                                ))
                                .children(
                                    [
                                        (MetaApp::GoogleDrive, "Google Drive"),
                                        (MetaApp::Gmail, "Gmail"),
                                        (MetaApp::GoogleCalendar, "Google Calendar"),
                                        (MetaApp::GoogleContacts, "Google Contacts"),
                                        (MetaApp::OpenTable, "OpenTable"),
                                        (MetaApp::OutlookCalendar, "Outlook Calendar"),
                                        (MetaApp::OutlookPeople, "Outlook People"),
                                        (MetaApp::OutlookEmail, "Outlook Email"),
                                    ]
                                    .into_iter()
                                    .map(|(app, label)| {
                                        let status = self
                                            .snapshot
                                            .meta_apps
                                            .items
                                            .iter()
                                            .find(|row| row.id == app.id())
                                            .map(|row| row.status.as_str())
                                            .unwrap_or("unknown");
                                        self.button(
                                            format!("personal.app.{}", app.id()),
                                            format!("{label} · {status}"),
                                            PersonalCommand::MetaAppsConnect(app),
                                            status != "unconnected",
                                        )
                                    }),
                                )
                            })
                            .when_some(self.snapshot.schedules.clone(), |view, schedules| {
                                view.child(self.button(
                                    "personal.schedule.new",
                                    "New reminder",
                                    PersonalCommand::Schedule {
                                        action: ScheduleAction::New,
                                        id: None,
                                    },
                                    false,
                                ))
                                .children(
                                    schedules.items.into_iter().map(|row| {
                                        div()
                                            .child(format!("{} · {}", row.title, row.timing))
                                            .child(self.button(
                                                format!("personal.schedule.edit.{}", row.id),
                                                "Edit",
                                                PersonalCommand::Schedule {
                                                    action: ScheduleAction::Edit,
                                                    id: Some(row.id.clone()),
                                                },
                                                row.ambiguous,
                                            ))
                                            .child(self.button(
                                                format!("personal.schedule.options.{}", row.id),
                                                "Options",
                                                PersonalCommand::Schedule {
                                                    action: ScheduleAction::Options,
                                                    id: Some(row.id),
                                                },
                                                row.ambiguous,
                                            ))
                                    }),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("personal.remote.viewport")
                            .role(Role::Group)
                            .aria_label("Personal service browser")
                            .flex_1()
                            .h_full()
                            .child(
                                canvas(
                                    move |bounds, _, _| bounds,
                                    move |_, measured, window, _| {
                                        bounds(measured);
                                        if let Some(sink) = measurement_paint.borrow().as_ref() {
                                            sink(PersonalMeasurementPaint {
                                                bounds: measured,
                                                clip: window.content_mask().bounds,
                                                viewport: window.viewport_size(),
                                            });
                                        }
                                    },
                                )
                                .size_full(),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::core::prelude::v1::test;
    #[gpui_kit::test]
    fn mixed_personal_actual_panel_paint_reports_window_clip_and_viewport(
        cx: &mut gpui_kit::TestAppContext,
    ) {
        use gpui_kit::{component::Root, AppContext, WindowOptions};
        use std::{cell::RefCell, rc::Rc};
        cx.update(gpui_kit::init);
        let out = Rc::new(RefCell::new(None));
        let setup = out.clone();
        let (handle, _) = cx.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                let panel = cx.new(|_| {
                    PersonalPanel::new("generation".into(), "window".into(), |_| {}, |_| {}, |_| {})
                });
                *setup.borrow_mut() = Some(panel.clone());
                cx.new(|cx| Root::new(panel, window, cx))
            })
            .unwrap()
        });
        let panel = out.borrow_mut().take().unwrap();
        let paints = Rc::new(RefCell::new(Vec::<PersonalMeasurementPaint>::new()));
        let captured = paints.clone();
        cx.update(|cx| {
            panel.update(cx, |panel, _| {
                panel
                    .install_measurement_paint(move |p| captured.borrow_mut().push(p))
                    .expect("actual viewport paint sink")
            })
        });
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })
        .unwrap();
        cx.run_until_parked();
        let paints = paints.borrow();
        let actual = paints
            .last()
            .expect("real Personal canvas paint must reach sink");
        assert!(
            f32::from(actual.bounds.size.width) > 0. && f32::from(actual.bounds.size.height) > 0.
        );
        assert!(f32::from(actual.clip.size.width) > 0. && f32::from(actual.clip.size.height) > 0.);
        assert!(f32::from(actual.viewport.width) > 0. && f32::from(actual.viewport.height) > 0.);
    }
    #[::core::prelude::v1::test]
    fn native_commands_preserve_source_ids_and_have_no_script_or_url_fields() {
        assert_eq!(
            PersonalCommand::Navigate(PersonalDestination::Goals).wire(),
            json!({"type":"navigate","destination":"goals"})
        );
        assert_eq!(
            PersonalCommand::MetaAppsConnect(MetaApp::GoogleDrive).wire(),
            json!({"type":"metaApps","action":"connect","appId":"google-drive"})
        );
        assert_eq!(
            PersonalCommand::Schedule {
                action: ScheduleAction::New,
                id: None
            }
            .wire(),
            json!({"type":"scheduleAction","action":"new"})
        );
    }
    #[::core::prelude::v1::test]
    fn stale_account_and_host_snapshots_cannot_replace_current_panel() {
        let mut panel = PersonalPanel::new("g".into(), "w".into(), |_| {}, |_| {}, |_| {});
        assert!(panel.apply_snapshot(
            json!({"generation":"g","windowId":"w","accountGeneration":3,"destination":"chat"})
        ));
        assert!(!panel.apply_snapshot(
            json!({"generation":"g","windowId":"w","accountGeneration":2,"destination":"chat"})
        ));
        assert!(!panel.apply_snapshot(
            json!({"generation":"other","windowId":"w","accountGeneration":4,"destination":"chat"})
        ));
        assert!(!panel.apply_snapshot(json!({"generation":"g","windowId":"w","accountGeneration":4,"destination":"arbitrary-url"})));
    }
}
