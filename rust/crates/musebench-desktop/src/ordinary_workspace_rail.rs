use super::*;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::Icon;

pub(super) fn section_label(name: &'static str, expanded: bool, cx: &App) -> Div {
    div().w_full().text_size(px(12.))
        .font_weight(if expanded { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .text_color(if expanded { cx.theme().foreground } else { cx.theme().muted_foreground })
        .child(name)
}

fn workspace_disclosure(id: &'static str, expanded: bool, cx: &App) -> Button {
    Button::new(id).ghost().w_full().h(px(30.)).px_2().rounded(px(10.))
        .child(section_label("Workspace", expanded, cx))
        .toggled(expanded)
        .accessibility_label(if expanded { "Collapse workspace" } else { "Expand workspace" })
}

// Reserve the marker column in both products. Selection changes must not
// move the title or change the available width for its ellipsis.
pub(super) fn chat_line(active: bool, age: Option<Duration>, cx: &App) -> Div {
    div().w_full().min_w_0().flex().items_center().gap_2()
        .child(interaction_motion::chat_marker(active, age, cx))
}

pub(super) fn row(icon: ShellIcon, name: impl Into<SharedString>) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(Icon::new(icon).size(px(16.)))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .child(name.into()),
        )
}

fn item(id: &'static str, icon: ShellIcon, title: &'static str) -> Button {
    Button::new(id)
        .ghost()
        .w_full()
        .h(px(34.))
        .px_2()
        .rounded(px(11.))
        .accessibility_label(title)
        .child(row(icon, title))
}

// Reuse the original MetaIcon.tsx silhouette (Simple Icons, Meta) at native DPI.
pub(super) fn meta_mark(size: f32) -> impl IntoElement {
    tinted_mark(size, MarkTone::Brand)
}

enum MarkTone { Brand, Active, Inactive, InactiveLight }

fn tinted_mark(size: f32, tone: MarkTone) -> impl IntoElement {
    type Cached = std::sync::OnceLock<Arc<Image>>;
    static BRAND: Cached = Cached::new();
    static ACTIVE: Cached = Cached::new();
    static INACTIVE: Cached = Cached::new();
    static INACTIVE_LIGHT: Cached = Cached::new();
    let (cache, tint) = match tone {
        MarkTone::Brand => (&BRAND, "#0081fb"),
        MarkTone::Active => (&ACTIVE, "#61bdff"),
        MarkTone::Inactive => (&INACTIVE, "#a4abb6"),
        MarkTone::InactiveLight => (&INACTIVE_LIGHT, "#576270"),
    };
    const SVG: &str = include_str!("../assets/meta.svg");
    let mark = cache.get_or_init(|| Arc::new(Image::from_bytes(
        ImageFormat::Svg, SVG.replace("#0081fb", tint).into_bytes(),
    )));
    img(mark.clone()).size(px(size)).flex_none()
}

fn product_icon(personal:bool, size:f32, color:Hsla) -> AnyElement {
    if personal { meta_mark(size).into_any_element() }
    else { Icon::new(ShellIcon::Terminal).size(px(size)).text_color(color).into_any_element() }
}

impl OrdinaryStartupView {
    pub(super) fn switch_product(&mut self, personal:bool, w:&mut Window, cx:&mut Context<Self>) {
        if self.busy() || self.opening || self.closing || self.saved.inputs.worker().is_some()
            || shortcuts::native_composition() || self.navigation.outcome_unknown() { return; }
        #[cfg(feature="standalone")]
        if self.section == Section::Personal && self.personal_switch_blocked() { return; }
        let previous = self.section;
        let same = self.personal_product == personal;
        let target = match (personal, same) {
            (true, true) => Section::Personal,
            (false, true) => Section::Code,
            (true, false) => self.muse_return,
            (false, false) => self.code_return,
        };
        if !self.navigate_local_section(target,w,cx) {return;}
        if !same {
            match previous {
                Section::Code | Section::Home => self.code_return=previous,
                Section::Personal => self.muse_return=previous,
                Section::Finance | Section::Sites | Section::Spaces | Section::Work => {
                    if self.personal_product { self.muse_return=previous; }
                    else { self.code_return=previous; }
                }
                _ => {}
            }
        }
        self.personal_product=personal;
        self.account_open=false;
        self.chat_focus=false;
        self.keyboard.sidebar_scroll.set_offset(point(px(0.),px(0.)));
        #[cfg(feature="standalone")]
        if same && personal {self.personal_home(w,cx);}
        if target==Section::Code && !self.navigation.reviewing_navigation()
            && (self.selected.is_none() || self.welcome_open) {
            self.navigation.request.read(cx).focus_handle(cx).focus(w,cx);
        } else {
            self.keyboard.sidebar.focus(w,cx);
        }
        cx.notify();
    }

    pub(super) fn product_switch(&self, busy:bool, compact:bool, cx:&mut Context<Self>) -> Div {
        let personal=self.personal_product;
        let accent=cx.theme().primary;
        let cell=if compact {26.} else {31.};
        let track = cx.theme().foreground.opacity(0.055);
        let selection = accent.opacity(0.16);
        let mut switch=div().relative().flex().items_center().gap(px(2.)).p(px(3.))
            .rounded_full().bg(track).flex_none()
            .child(div().absolute().top(px(3.)).left(px(3.+(cell+2.)*self.motion.position))
                .w(px(cell)).h(px(26.)).rounded_full().bg(selection)
                .border_1().border_color(accent.opacity(0.20)));
        for (id, label, ai) in [
            ("ordinary.product.muse","Muse AI",true),
            ("ordinary.product.code","Muse Code",false),
        ] {
            let active=personal==ai;
            let color=if active { accent } else {cx.theme().muted_foreground};
            let tab = div().flex().items_center().justify_center().w(px(cell)).h(px(26.)).rounded_full();
            let icon = if ai {
                let tone = match (active, cx.theme().is_dark()) {
                    (true, true) => MarkTone::Active,
                    (true, false) => MarkTone::Brand,
                    (false, true) => MarkTone::Inactive,
                    (false, false) => MarkTone::InactiveLight,
                };
                tinted_mark(17., tone).into_any_element()
            } else {
                product_icon(false, 17., color)
            };
            switch=switch.child(Button::new(id).ghost().p_0().w(px(cell)).h(px(26.)).rounded(px(13.))
                .accessibility_label(label).tooltip(if ai {"Muse AI · Chat, ideas and goals"} else {"Muse Code · Projects and coding"})
                .toggled(active).child(tab.child(icon))
                .on_activate(busy,cx.listener(move|v,_,w,cx| {
                    #[cfg(feature="standalone")]
                    if ai {
                        let previous = v.section;
                        if v.personal_switch_blocked() || shortcuts::native_composition() || v.navigation.outcome_unknown() || v.saved.inputs.worker().is_some() || !v.navigate_local_section(Section::Personal,w,cx) {return;}
                        if !v.personal_product && matches!(previous, Section::Code | Section::Home | Section::Sites | Section::Spaces) { v.code_return = previous; }
                        v.personal_product = true;
                        v.account_open = false;
                        v.chat_focus = false;
                        v.personal_home(w,cx);
                        cx.notify();
                        return;
                    }
                    v.switch_product(ai,w,cx)
                })));
        }
        switch
    }

    pub(super) fn product_wordmark(&self, compact: bool, cx: &App) -> Div {
        let personal = self.personal_product;
        let accent = cx.theme().primary;
        div().flex().items_center().gap_2().min_w_0().py_1().px_2()
                .child(div().flex_none().flex().items_center().justify_center()
                    .size(px(if compact {28.} else {32.})).rounded(px(10.))
                    .bg(accent.opacity(0.10))
                    .child(product_icon(personal,if compact {18.} else {21.},accent)))
                .child(div().whitespace_nowrap().text_size(px(if compact {16.} else {18.}))
                    .font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground)
                    .child(if personal {"Muse AI"} else {"Muse Code"}))
    }

    #[cfg(feature="standalone")]
    fn muse_navigation(&self,busy:bool,cx:&mut Context<Self>) -> Div {
        use musebench_core::personal::PersonalDestination as Destination;
        let current = self.personal_destination();
        let blocked = busy || self.personal_switch_blocked();
        let mut nav = div().flex().flex_col().w_full().gap(px(2.));
        let controls = self.meta_controls(blocked,cx);
        let integrated = self.meta_identity().is_some();
        nav=nav.children(controls);
        let expanded = self.workspace_expanded;
        let mut extra=div().flex().flex_col().gap(px(2.));
        for (id,label,icon,dest) in [
            ("ordinary.muse.chat","Meta AI Chat",ShellIcon::MessagesSquare,Destination::Chat),
            ("ordinary.muse.bot","Muse AI",ShellIcon::Sparkles,Destination::Bot),
            ("ordinary.muse.ideas","Ideas",ShellIcon::Lightbulb,Destination::Ideas),
            ("ordinary.muse.goals","Goals",ShellIcon::Target,Destination::Goals),
        ] {
            if integrated && dest==Destination::Chat {continue;}
            extra=extra.child(item(id,icon,label).selected(self.section==Section::Personal && current==Some(dest) && !self.muse_spaces_active())
                .on_activate(blocked,cx.listener(move|v,_,w,cx|{
                    if !v.personal_switch_blocked() && v.navigate_local_section(Section::Personal,w,cx) {
                        v.account_open=false;
                        v.select_personal(dest,w,cx);
                    }
                })));
        }
        let mut extra=Some(extra);
        if !integrated {nav=nav.children(extra.take());}
        nav = nav.child(div().mt_2().child(
            workspace_disclosure("ordinary.workspace.disclosure", expanded, cx)
                .on_activate(false, cx.listener(|v,_,_,cx| {
                    v.workspace_expanded = !v.workspace_expanded;
                    cx.notify();
                }))
        ));
        if !expanded { return nav; }
        nav=nav.children(extra);
        nav=nav.child(item("ordinary.studio",ShellIcon::ImagePlus,"Creative Studio").selected(self.section==Section::Work && self.studio.open)
            .on_activate(blocked,cx.listener(|v,_,w,cx|{if v.navigate_local_section(Section::Work,w,cx){v.studio.open=true;v.account_open=false;cx.notify();}})));
        for (section,id,icon,label) in [
            (Section::Work,"ordinary.tools.work",ShellIcon::BriefcaseBusiness,"Work library"),
            (Section::Finance,"ordinary.tools.finance",ShellIcon::ChartNoAxesCombined,"Finance"),

            (Section::Sites,"ordinary.tools.sites",ShellIcon::Globe,"Sites"),
        ] {
            nav=nav.child(item(id,icon,label).selected(self.section==section && !(section==Section::Work && self.studio.open))
                .on_activate(blocked,cx.listener(move|v,_,w,cx|{
                    if v.navigate_local_section(section,w,cx) {v.studio.open=false;v.account_open=false;}
                })));
        }
        nav=nav.child(self.muse_spaces_item(blocked,cx));
        nav.child(item("ordinary.sidebar.plugins",ShellIcon::Boxes,"Plugins")
            .on_activate(blocked,cx.listener(|v,_,w,cx|{ v.select_customize_tab("plugins",w,cx); })))
    }

    #[cfg(feature="standalone")]
    fn muse_spaces_item(&self, blocked: bool, cx: &mut Context<Self>) -> Button {
        item("ordinary.muse.spaces", ShellIcon::Layers, "Shared spaces")
            .selected(self.muse_spaces_active())
            .on_activate(blocked, cx.listener(|v,_,w,cx| v.open_muse_spaces(w,cx)))
    }

    pub(super) fn sidebar_visibility_button(&self, cx: &mut Context<Self>) -> Button {
        let collapsed = self.appearance.collapsed();
        let action = if collapsed {
            "Show sidebar"
        } else {
            "Hide sidebar"
        };
        Button::new("ordinary.sidebar.toggle")
            .ghost()
            .icon(ShellIcon::PanelLeft)
            .accessibility_label(action)
            .tooltip(format!("{action} · Ctrl+B"))
            .when(self.steady_chat(), |b| b.text_color(cx.theme().foreground))
            .on_activate(
                self.appearance.review.is_none() || self.busy(),
                cx.listener(move |v, _, w, cx| {
                    v.save_saved_appearance(
                        "sidebar",
                        if collapsed { "show" } else { "hide" },
                        w,
                        cx,
                    );
                }),
            )
    }

    pub(super) fn workspace_rail(
        &self,
        frame: &read_control::Frame,
        busy: bool,
        welcome: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        #[cfg(feature="standalone")]
        if self.personal_product { return self.muse_navigation(busy,cx); }
        let actions = div().w_full().flex().items_center().gap_1().child(div().min_w_0().flex_1().child(
            item(
                "ordinary.sidebar.create",
                ShellIcon::MessageSquarePlus,
                "New chat",
            )
            .selected(welcome && !self.chat_library.is_open())
            .when(self.steady_chat(), |b| b.text_color(cx.theme().foreground))
            .on_activate(
                busy || self.navigation.outcome_unknown(),
                cx.listener(|v, _, w, cx| {
                    if v.navigation.reviewing_navigation() && !v.navigation.creation_open() { return; }
                    if v.navigate_local_section(Section::Code, w, cx) && v.navigation.leave_creation(w,cx) {
                        v.chat_library.dismiss();
                        if v.chat_library.is_open() { return; }
                        v.chat_focus = false;
                        v.welcome_open = true;
                        v.navigation.request.read(cx).focus_handle(cx).focus(w,cx);
                        v.account_open = false;
                        cx.notify();
                    }
                }),
            ),
        )).child(
            Button::new("ordinary.sidebar.search-chats").ghost().icon(ShellIcon::Search)
                .w(px(34.)).h(px(34.)).rounded(px(17.)).accessibility_label("Search chats")
                .tooltip("Search saved chats · Ctrl+K")
                .when(self.steady_chat(), |b| b.text_color(cx.theme().foreground))
                .selected(self.section == Section::Code && self.chat_library.is_open())
                .on_activate(
                    busy || self.navigation.reviewing_navigation(),
                    cx.listener(|v, _, w, cx| {
                        if v.navigation.reviewing_navigation() || !v.navigate_local_section(Section::Code,w,cx) {
                            return;
                        }
                        v.account_open = false;
                        v.chat_focus = false;
                        if !v.chat_library.is_open() {
                            v.search_project_chats(w,cx);
                        }
                        v.chat_library.focus_search(w,cx);
                        cx.notify();
                    }),
                ),
        );
        let expanded = self.code_workspace_expanded;
        let mut nav = div().w_full().flex().flex_col().gap(px(2.)).child(actions)
            .child(workspace_disclosure("ordinary.code.workspace", expanded, cx)
                .on_activate(false,cx.listener(|v,_,_,cx| {
                    v.code_workspace_expanded = !v.code_workspace_expanded;
                    cx.notify();
                })));
        if !expanded { return nav; }
        for (section, id, title, icon) in [
            (
                Section::Home,
                "ordinary.home.toggle",
                "Home",
                ShellIcon::House,
            ),
            #[cfg(not(feature="standalone"))]
            (Section::Spaces,"ordinary.tools.spaces","Spaces",ShellIcon::Layers),
            (Section::Sites,"ordinary.tools.sites","Sites",ShellIcon::Globe),
        ] {
            let active = self.section == section;
            let target = if active { Section::Code } else { section };
            let label = format!("{} {title}", if active { "Hide" } else { "Show" });
            let button = item(id, icon, title).selected(active).on_activate(
                busy,
                cx.listener(move |v, _, w, cx| {
                    if v.navigate_local_section(target, w, cx) {
                        v.account_open = false;
                        cx.notify();
                    }
                }),
            );
            nav = nav.child(frame.button(button, id, label, busy, active));
        }
        #[cfg(feature="standalone")]
        { nav=nav.child(self.muse_spaces_item(busy || self.personal_switch_blocked(),cx)); }
        nav.child(
            item("ordinary.sidebar.plugins", ShellIcon::Boxes, "Plugins").on_activate(
                busy,
                cx.listener(|v, _, w, cx| {
                    v.select_customize_tab("plugins", w, cx);
                }),
            ),
        )
    }
}
