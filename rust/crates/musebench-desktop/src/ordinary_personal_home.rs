//! Native Personal landing. Drafts stay in memory and never enter a provider
//! without the user explicitly copying and pasting them into Muse.
use super::*;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::component::{input::{InputEvent, Textarea, TextareaState}};

const MAX_PAUSED: usize = 8;

pub(super) struct Draft {
    owner: Arc<OrdinaryProfile>,
    input: Entity<TextareaState>,
    copied: bool,
    paused: std::collections::VecDeque<String>,
    _change: Subscription,
}

impl Pane {
    #[cfg(all(test, feature = "standalone", debug_assertions))]
    pub(in crate::ordinary_startup_view) fn fixture_home_text(&self, text: &str, w: &mut Window, cx: &mut App) {
        self.home_draft.as_ref().unwrap().input.update(cx, |field, cx| field.set_value(text.to_owned(), w, cx));
    }

    pub(super) fn has_copied_home_draft(&self, cx: &App) -> bool {
        self.selected == Some(Kind::Destination(PersonalDestination::Bot))
            && self.home_draft.as_ref().is_some_and(|d| d.copied && !d.input.read(cx).value().trim().is_empty())
    }

    pub(in crate::ordinary_startup_view) fn home_draft_private(&self, cx: &App) -> bool {
        self.selected.is_none() && self.home_draft.as_ref()
            .is_some_and(|draft| !draft.input.read(cx).value().trim().is_empty())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DraftAction { Open, Copy, CopyAndOpen }

impl DraftAction {
    fn allowed(self, text: &str) -> bool {
        match self {
            Self::Open => true,
            Self::Copy | Self::CopyAndOpen => !text.trim().is_empty() && !text.contains('\0'),
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_draft_action_guards() {
    for text in ["", "  \n", "private\0truncated"] {
        assert!(!DraftAction::Copy.allowed(text));
        assert!(!DraftAction::CopyAndOpen.allowed(text));
        assert!(DraftAction::Open.allowed(text));
    }
    assert!(DraftAction::CopyAndOpen.allowed("First line\n東京"));
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn personal_destination(&self) -> Option<PersonalDestination> {
        self.personal_browser.selected.and_then(Kind::destination)
    }

    pub(in crate::ordinary_startup_view) fn personal_switch_blocked(&self) -> bool {
        let pane = &self.personal_browser;
        self.busy() || self.closing || self.opening || self.document_viewer.is_some()
            || pane.unknown || pane.closing || pane.preparing || pane.creating.is_some()
            || pane.tab(Kind::Account).is_some() || pane.account_opener.is_some()
            || pane.settings_request.is_some() || pane.service.is_some() || pane.profile_private()
            || pane.close_chat.is_some() || pane.signals.borrow().popup.is_some()
            || pane.signals.borrow().invalidate.is_some() || pane.timeline_working()
            || !pane.meta.timeline_ready() || !pane.collections.timeline_ready()
    }

    pub(in crate::ordinary_startup_view) fn personal_home(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.section != Section::Personal || self.personal_switch_blocked()
            || !w.is_visible() || !w.is_window_active()
            || crate::ordinary_startup_view::shortcuts::native_composition()
            || self.saved.profile.revalidate().is_err()
            || !self.personal_browser.same_personal_profile(&self.saved.profile)
        { return false; }
        let pane = &mut self.personal_browser;
        pane.browser_focus = false;
        pane.timeline = None;
        pane.meta.reset();
        pane.collections.hide();
        pane.recovery = None;
        pane.selected = None;
        pane.message.clear();
        pane.signals.borrow_mut().notice = "";
        pane.place(cx);
        cx.notify();
        !self.personal_browser.unknown
    }

    pub(in crate::ordinary_startup_view) fn cycle_home_draft(
        &mut self, restore: bool, w: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let pane = &self.personal_browser;
        if self.section != Section::Personal || pane.selected.is_some() || pane.recovery.is_some()
            || self.personal_switch_blocked() || !w.is_window_active() || !w.is_visible()
            || crate::ordinary_startup_view::shortcuts::native_composition()
            || !pane.same_personal_profile(&self.saved.profile) || self.saved.profile.revalidate().is_err()
        { return false; }
        let Some(draft) = self.personal_browser.home_draft.as_mut()
            .filter(|d| Arc::ptr_eq(&d.owner, &self.saved.profile)) else { return false; };
        let current = draft.input.read(cx).value().to_string();
        let next = if restore {
            let Some(next) = draft.paused.pop_front() else { return false; };
            if !current.is_empty() { draft.paused.push_back(current); }
            next
        } else if current.is_empty() || draft.paused.len() == MAX_PAUSED {
            draft.input.update(cx, |field, cx| field.focus(w, cx));
            return true;
        } else {
            draft.paused.push_front(current);
            String::new()
        };
        draft.copied = false;
        draft.input.update(cx, |field, cx| {
            field.set_value(next, w, cx);
            field.focus(w, cx);
        });
        cx.notify();
        true
    }

    pub(super) fn recopy_home_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let pane = &self.personal_browser;
        if !pane.has_copied_home_draft(cx) { return None; }
        let input = pane.home_draft.as_ref()?.input.clone();
        Some(Button::new("ordinary.personal.home.recopy").ghost().label("Copy draft again")
            .on_activate(self.personal_switch_blocked(), cx.listener(move |view, _, w, cx| {
                view.activate_home_draft(&input, DraftAction::Copy, w, cx);
            })))
    }

    fn activate_home_draft(
        &mut self,
        input: &Entity<TextareaState>,
        action: DraftAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pane = &self.personal_browser;
        let copying_from_bot = action == DraftAction::Copy && pane.has_copied_home_draft(cx);
        if self.section != Section::Personal || (pane.selected.is_some() && !copying_from_bot)
            || self.personal_switch_blocked() || !w.is_window_active() || !w.is_visible()
            || crate::ordinary_startup_view::shortcuts::native_composition()
            || !pane.same_personal_profile(&self.saved.profile)
            || self.saved.profile.revalidate().is_err()
        { return; }
        let Some(draft) = self.personal_browser.home_draft.as_mut().filter(|draft|
            draft.input == *input && Arc::ptr_eq(&draft.owner, &self.saved.profile)) else { return; };
        let text = draft.input.read(cx).value().to_string();
        if !action.allowed(&text) || draft.input.update(cx, |field, cx| field.marked_text_range(w,cx).is_some()) {
            return;
        }
        // A keystroke can change the meaning of the arrow between render and activation.
        if action != DraftAction::Copy
            && (action == DraftAction::CopyAndOpen) != (!text.trim().is_empty() && !draft.copied)
        { return; }
        if action != DraftAction::Open {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            draft.copied = true;
            cx.notify();
        }
        if action != DraftAction::Copy {
            self.select_personal(PersonalDestination::Bot, w, cx);
        }
    }

    pub(super) fn render_personal_home(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let owner = self.saved.profile.clone();
        if self.personal_browser.home_draft.as_ref().is_none_or(|draft| !Arc::ptr_eq(&draft.owner, &owner)) {
            let input = cx.new(|cx| TextareaState::new(w, cx).auto_grow(1, 6).placeholder("Ask Muse AI anything…"));
            let change = cx.subscribe_in(&input, w, |view, input, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(draft) = view.personal_browser.home_draft.as_mut().filter(|d| d.input == *input) {
                        draft.copied = false;
                    }
                    cx.notify();
                }
            });
            self.personal_browser.home_draft = Some(Draft { owner, input, copied: false, paused: Default::default(), _change: change });
        }
        let draft = self.personal_browser.home_draft.as_ref().unwrap();
        let input = draft.input.clone();
        let has_text = !input.read(cx).value().trim().is_empty();
        let copied = draft.copied;
        let paused = draft.paused.len();
        let blocked = self.personal_switch_blocked();
        let primary_input = input.clone();
        let primary = if has_text && !copied { DraftAction::CopyAndOpen } else { DraftAction::Open };
        let can_copy = DraftAction::Copy.allowed(&input.read(cx).value());
        let action_label = match primary {
            DraftAction::CopyAndOpen => "Copy draft and open Muse AI",
            _ => "Open Muse AI",
        };
        let composer = div().w_full().rounded(px(24.)).border_1().border_color(cx.theme().border)
            .bg(cx.theme().muted).p_2().flex().flex_col().gap_1()
            .when(paused > 0, |panel| panel.child(div().flex().flex_wrap().items_center().gap_2()
                .child(Button::new("ordinary.personal.home.restore").ghost()
                    .label(if has_text { "Switch draft" } else { "Restore draft" })
                    .on_activate(blocked, cx.listener(|view, _, w, cx| {
                        view.cycle_home_draft(true, w, cx);
                    })))
                .child(div().text_xs().text_color(cx.theme().muted_foreground)
                    .child(if paused == MAX_PAUSED && has_text {
                        "8 drafts paused. Clear this field before starting another.".to_owned()
                    } else { format!("{paused} paused in this window") }))))
            .child(div().flex().items_end().gap_2().w_full()
                .child(div().flex_1().min_w_0().pl_1().flex().flex_col().gap_1()
                    .child(Textarea::new(&input).appearance(false).bordered(false)
                        .aria_label("Muse AI draft"))
                    .when(has_text && !can_copy, |column| column.child(div().px_2().pb_1().text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Remove null characters to copy this draft."))))
                .child(Button::new("ordinary.personal.home.open").primary()
                    .w(px(36.)).h(px(36.)).rounded(px(18.)).flex_none()
                    .icon(if has_text { ShellIcon::ArrowUp } else { ShellIcon::ArrowRight })
                    .accessibility_label(action_label).tooltip(action_label)
                    .on_activate(blocked || (primary == DraftAction::CopyAndOpen && !can_copy),
                        cx.listener(move |view, _, w, cx| {
                            view.activate_home_draft(&primary_input, primary, w, cx);
                        }))));
        let mut links = div().flex().flex_wrap().items_center().justify_center().gap_1();
        for (id, label, destination) in [
            ("ordinary.personal.home.ideas", "Ideas", PersonalDestination::Ideas),
            ("ordinary.personal.home.goals", "Goals", PersonalDestination::Goals),
            ("ordinary.personal.home.meta", "Meta AI", PersonalDestination::Chat),
        ] {
            links = links.child(Button::new(id).ghost().label(label).on_activate(blocked,
                cx.listener(move |view, _, w, cx| { view.select_personal(destination, w, cx); })));
        }
        div().id("ordinary.personal.home").role(Role::Group).aria_label("Muse AI")
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, w, cx| {
                let m = &event.keystroke.modifiers;
                if m.control && !m.shift && !m.alt && !m.platform && !event.is_held
                    && !event.prefer_character_input && event.keystroke.key == "n"
                    && view.cycle_home_draft(false, w, cx)
                {
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .flex_1().min_h_0().flex().items_center().justify_center().px_4()
            .child(div().w_full().max_w(px(680.)).flex().flex_col().items_center().gap_4()
                .child(self.launch_mark())
                .child(div().id("ordinary.personal.destinations.heading").role(Role::Heading)
                    .text_size(px(30.)).font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground)
                    .child("What can I help you with?"))
                .child(composer).child(links)
                .children((!has_text && f32::from(w.viewport_size().height) > 440.).then(|| {
                    let visited = !self.personal_browser.tabs.is_empty();
                    div().w_full().mt_3().flex().flex_wrap().items_center().gap_3()
                        .rounded(px(18.)).border_1().border_color(rgba(0x438dff35)).bg(rgba(0x438dff10)).p_4()
                        .child(div().size(px(38.)).rounded_full().bg(rgba(0x438dff24)).flex().items_center().justify_center()
                            .child(gpui_kit::component::Icon::new(ShellIcon::LockKeyhole).size(px(18.)).text_color(rgb(0x529fff))))
                        .child(div().flex().flex_col().flex_1().min_w(px(180.)).gap_1()
                            .child(div().text_sm().font_weight(FontWeight::SEMIBOLD)
                                .child(if visited { "Continue on Muse" } else { "Sign in to Muse" }))
                            .child(div().text_xs().text_color(cx.theme().muted_foreground)
                                .child("Choose your sign-in method on Meta’s own page.")))
                        .child(Button::new("personal.home.signin").primary().rounded_full()
                            .label(if visited { "Open Muse" } else { "Continue to Muse" }).icon(ShellIcon::ArrowRight)
                            .on_activate(blocked,cx.listener(|view,_,w,cx|view.select_personal(PersonalDestination::Bot,w,cx))))
                })))
    }
}
