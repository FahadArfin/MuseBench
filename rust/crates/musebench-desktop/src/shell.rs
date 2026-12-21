use crate::{
    chat::ChatPanel,
    chat_service::ServiceHandle,
    semantics,
    webview::{BrowserConfig, BrowserPanel},
};
use gpui_kit::{
    component::{button::Button, ActiveTheme, Disableable},
    prelude::FluentBuilder,
    *,
};
use musebench_core::model::{AppModel, Route};
use musebench_platform::{profile::PilotProfile, worker::deliberate_stall};
use std::{sync::Arc, time::Duration};

pub struct Shell {
    pub model: AppModel,
    _profile: Arc<PilotProfile>,
    _subscriptions: Vec<Subscription>,
    revision: u64,
    stalled: bool,
    observer: semantics::Observer,
    browser: Entity<BrowserPanel>,
    chat: Entity<ChatPanel>,
}
pub struct ShellStart {
    pub profile: Arc<PilotProfile>,
    pub browser: Option<BrowserConfig>,
    pub service: ServiceHandle,
    pub generation: String,
    pub plan: Option<crate::benchmark::BenchmarkPlan>,
    pub observer: semantics::Observer,
}
impl Shell {
    pub fn new(start: ShellStart, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let ShellStart {
            profile,
            browser: browser_config,
            service,
            generation,
            plan,
            observer,
        } = start;
        let browser_start = browser_config.as_ref().is_some_and(|config| config.start);
        let browser = cx.new(|cx| BrowserPanel::new(profile.clone(), browser_config, window, cx));
        let browser_observer = cx.observe(&browser, |this, browser, cx| {
            let snapshot = browser.read(cx).snapshot();
            this.chat
                .update(cx, |chat, cx| chat.observe_browser(snapshot, cx));
            this.changed(cx);
        });
        let chat =
            cx.new(|cx| ChatPanel::new(service, generation, !browser_start, plan, window, cx));
        let close_chat = chat.downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            close_chat
                .update(cx, |chat, cx| chat.request_close(cx))
                .is_err()
        });
        let chat_observer = cx.observe(&chat, |this, _, cx| this.changed(cx));
        let browser_snapshot = browser.read(cx).snapshot();
        chat.update(cx, |chat, cx| chat.observe_browser(browser_snapshot, cx));
        let this = Self {
            model: AppModel {
                active_route: if browser_start {
                    Route::BrowserProbe
                } else {
                    Route::Code
                },
                ..AppModel::default()
            },
            _profile: profile,
            _subscriptions: vec![browser_observer, chat_observer],
            revision: 0,
            stalled: false,
            observer,
            browser,
            chat,
        };
        this.publish(cx);
        this
    }
    fn publish(&self, cx: &App) {
        let chat = self.chat.read(cx).observation(cx);
        let mut snapshot = semantics::snapshot(
            self.revision,
            self.model.active_route == Route::BrowserProbe,
            chat.composer.as_ref().map_or(0, |c| c.utf16_length),
            self.stalled,
        );
        snapshot.browser = Some(self.browser.read(cx).snapshot());
        snapshot.chat = Some(chat);
        self.observer.publish(snapshot);
    }
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.revision += 1;
        self.publish(cx);
        cx.notify();
    }
    fn route(&mut self, route: Route, window: &mut Window, cx: &mut Context<Self>) {
        self.model.active_route = route;
        self.browser.update(cx, |browser, cx| {
            browser.set_route_active(route == Route::BrowserProbe, cx)
        });
        if route == Route::Code {
            self.chat.update(cx, |chat, cx| {
                chat.ensure_started(cx);
                chat.focus(window, cx);
            });
        }
        self.changed(cx);
    }
    fn stall(&mut self, cx: &mut Context<Self>) {
        if self.stalled {
            return;
        }
        self.stalled = true;
        let completion = deliberate_stall(Duration::from_secs(30));
        self.changed(cx);
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            match completion.try_recv() {
                Ok(()) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    let _ = this.update(cx, |this, cx| {
                        this.stalled = false;
                        this.changed(cx);
                    });
                    break;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    // Stop polling if the owning view has been dropped.
                    if this.update(cx, |_, _| ()).is_err() {
                        break;
                    }
                }
            }
        })
        .detach();
    }
}
impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let code = self.model.active_route == Route::Code;
        div()
            .size_full()
            .flex()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .font_family("Segoe UI")
            .text_size(px(13.))
            .child(
                div()
                    .w(px(180.))
                    .h_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .border_r_1()
                    .border_color(cx.theme().border)
                    .child(div().text_size(px(18.)).child("MuseBench Pilot"))
                    .child("Disposable fixture")
                    .child(
                        Button::new(semantics::CODE)
                            .label("Code")
                            .accessibility_id(semantics::CODE)
                            .accessibility_label("Code")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.route(Route::Code, window, cx)
                            })),
                    )
                    .child(
                        Button::new(semantics::BROWSER)
                            .label("Browser probe")
                            .accessibility_id(semantics::BROWSER)
                            .accessibility_label("Browser probe")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.route(Route::BrowserProbe, window, cx)
                            })),
                    )
                    .child("Personal and Work are outside this pilot.")
                    .child(
                        Button::new(semantics::STALL)
                            .label("Stall worker for 30 seconds")
                            .accessibility_id(semantics::STALL)
                            .accessibility_label("Stall worker for 30 seconds")
                            .disabled(self.stalled)
                            .on_click(cx.listener(|this, _, _, cx| this.stall(cx))),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p_4()
                    .when(code, |view| view.child(self.chat.clone()))
                    .when(!code, |view| view.child(self.browser.clone())),
            )
    }
}
