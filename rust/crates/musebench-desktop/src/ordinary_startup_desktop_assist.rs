use super::*;
use musebench_platform::ordinary_profile::{AppearanceError, SavedDesktopAssist};

#[derive(Default)]
pub(super) struct DesktopAssistPane {
    owner: Option<SavedDesktopAssist>,
    generation: u64,
    reading: bool,
    pub(super) writing: bool,
    message: String,
}
impl DesktopAssistPane {
    pub(super) fn leave(&mut self) {
        if !self.writing {
            self.generation = self.generation.wrapping_add(1);
            self.reading = false;
            self.owner = None;
            self.message.clear();
        }
    }
}

#[derive(Clone, Copy)]
enum Action {
    Refresh,
    Enable,
    Disable,
    Revoke(usize),
}

impl OrdinaryStartupView {
    pub(super) fn load_desktop_assist(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.run_desktop_assist(
            Action::Refresh,
            self.settings_routes.desktop.generation,
            w,
            cx,
        );
    }

    fn run_desktop_assist(
        &mut self,
        action: Action,
        generation: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_settings_category() != Some("desktop") || self.busy() {
            return;
        }
        let state = &mut self.settings_routes.desktop;
        if generation != state.generation || state.writing {
            return;
        }
        let profile = self.saved.profile.clone();
        let previous = state.owner.take();
        if !matches!(action, Action::Refresh) && previous.is_none() {
            return;
        }
        state.generation = state.generation.wrapping_add(1);
        let request = state.generation;
        state.reading = matches!(action, Action::Refresh);
        state.writing = !state.reading;
        state.message = if state.reading {
            "Reading saved app permissions…"
        } else {
            "Saving the change…"
        }
        .into();
        let work = cx.background_executor().spawn(async move {
            match action {
                Action::Refresh => SavedDesktopAssist::read(profile),
                Action::Enable => previous.ok_or(AppearanceError::Conflict)?.enable_review(),
                Action::Disable => previous.ok_or(AppearanceError::Conflict)?.disable(),
                Action::Revoke(index) => previous.ok_or(AppearanceError::Conflict)?.revoke(index),
            }
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = work.await;
            let _ = view.update_in(cx, |view, _, cx| {
                let state = &mut view.settings_routes.desktop;
                if request != state.generation {
                    return;
                }
                state.reading = false;
                state.writing = false;
                state.message = match result {
                    Ok(owner) => {
                        state.owner = Some(owner);
                        match action {
                            Action::Refresh => "",
                            Action::Enable => "Desktop Assist is available for reviewed requests on new connections.",
                            Action::Disable => "Desktop Assist is off.",
                            Action::Revoke(_) => "Saved app permission revoked.",
                        }
                    }
                    Err(AppearanceError::Conflict) => {
                        "The saved permissions changed. Refresh before choosing an app."
                    }
                    Err(AppearanceError::Unknown) => {
                        "Reopen the workspace to verify the last change."
                    }
                    Err(_) => "The saved Desktop Assist policy could not be read or changed.",
                }
                .into();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn render_desktop_assist(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = &self.settings_routes.desktop;
        let generation = state.generation;
        let disabled = busy || state.reading || state.writing;
        let mut panel=div().flex().flex_col().gap_2()
            .child("On a new Muse connection you can review requests for running apps, controls and screenshots. Launch, focus, button, keyboard and pointer requests have separate switches and need your approval each time. Ctrl+Alt+Esc stops a request.")
            .child("Saved app permissions apply to the original app. The native workspace asks each time, including for saved apps.")
            .child(Button::new("ordinary.desktop-assist.refresh").label("Refresh app permissions")
                .on_activate(disabled,cx.listener(move|view,_,w,cx|view.run_desktop_assist(Action::Refresh,generation,w,cx))));
        if !state.message.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.desktop-assist.status")
                    .role(Role::Status)
                    .aria_label(state.message.clone())
                    .child(state.message.clone()),
            );
        }
        let Some(policy) = &state.owner else {
            return panel;
        };
        let setting = if policy.enabled {
            "Saved Desktop Assist preference: On"
        } else {
            "Saved Desktop Assist preference: Off"
        };
        panel = panel.child(
            div()
                .id("ordinary.desktop-assist.preference")
                .role(Role::Label)
                .aria_label(setting)
                .child(setting),
        );
        if policy.enabled {
            panel = panel.child(
                Button::new("ordinary.desktop-assist.disable")
                    .label("Turn off Desktop Assist")
                    .on_activate(
                        disabled,
                        cx.listener(move |view, _, w, cx| {
                            view.run_desktop_assist(Action::Disable, generation, w, cx)
                        }),
                    ),
            );
        } else if policy.apps().is_empty() {
            panel = panel.child(Button::new("ordinary.desktop-assist.enable")
                .label("Enable reviewed Desktop Assist")
                .on_activate(disabled, cx.listener(move |view, _, w, cx| {
                    view.run_desktop_assist(Action::Enable, generation, w, cx)
                })));
        } else {
            panel = panel.child("Re-enabling would also reactivate saved permissions in the original app. Revoke them below first if you want to turn this on here.");
        }
        let mut apps = div()
            .id("ordinary.desktop-assist.apps")
            .role(Role::Group)
            .aria_label("Always allowed apps")
            .flex()
            .flex_col()
            .gap_2();
        if policy.apps().is_empty() {
            apps = apps.child("No apps are always allowed.");
        }
        for (index, app) in policy.apps().iter().enumerate() {
            apps = apps.child(
                div()
                    .id(("ordinary.desktop-assist.app", index))
                    .role(Role::Group)
                    .aria_label(app.path.clone())
                    .flex()
                    .flex_col()
                    .child(app.name.clone())
                    .child(app.path.clone())
                    .child(
                        Button::new(("ordinary.desktop-assist.revoke", index))
                            .label(format!("Revoke {}", app.name))
                            .on_activate(
                                disabled,
                                cx.listener(move |view, _, w, cx| {
                                    view.run_desktop_assist(
                                        Action::Revoke(index),
                                        generation,
                                        w,
                                        cx,
                                    )
                                }),
                            ),
                    ),
            );
        }
        panel.child(apps)
    }
}
