use super::*;
include!("ordinary_chat_dispatch.rs");

#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Active,
    Results,
    Failed,
    Other,
}

fn classify(status: &str, control: Option<&str>, readable: bool) -> Option<Group> {
    if matches!(status, "failed" | "error") {
        Some(Group::Failed)
    } else if readable {
        Some(Group::Results)
    } else if status == "inProgress" && matches!(control, Some("accepted" | "starting" | "running"))
    {
        Some(Group::Active)
    } else {
        None
    }
}

fn group(target: &ChildReadTarget) -> Option<Group> {
    if target.role != "subagent" {
        return None;
    }
    classify(
        &target.status,
        target.control_status.as_deref(),
        target.allows(InteractiveChildAction::ReadResult),
    )
    .or(Some(Group::Other))
}

// Navigate among pages with a match without changing the order of the
// provider's rows or reassigning the selected child or any pending action.
fn next_page(pages: impl Iterator<Item = usize>, current: usize) -> Option<usize> {
    let mut first = None;
    for page in pages {
        if page > current {
            return Some(page);
        }
        first.get_or_insert(page);
    }
    first
}

const DEPTS: [(&str, u32); 7] = [
    ("General", 0x99bfff),
    ("Physics", 0x50d3fa),
    ("Art", 0xf099cc),
    ("Sound", 0x53dfb1),
    ("Animation", 0xffb477),
    ("Math", 0xc3a0ff),
    ("UI/UX", 0x93aaff),
];
const POS: [(f32, f32); 8] = [
    (0.245, 0.41),
    (0.415, 0.41),
    (0.585, 0.41),
    (0.755, 0.41),
    (0.245, 0.665),
    (0.415, 0.665),
    (0.585, 0.665),
    (0.755, 0.665),
];
type Key = (String, String);
fn key(t: &ChildReadTarget) -> Key {
    (t.parent_session.clone(), t.item_id.clone())
}
// In-memory observations only: these are local receipt times, not provider event times.
// Keep both the number of children and the number of snapshots per child bounded.
#[derive(Default)]
pub(in crate::ordinary_startup_view::local_cli) struct ObservedHistory {
    rows: std::collections::BTreeMap<Key, ObservedChild>,
}
struct ObservedChild {
    session: Option<String>,
    snapshots: std::collections::VecDeque<ObservedSnapshot>,
}
struct ObservedSnapshot {
    revision: u64,
    state: String,
    observed_epoch_seconds: Option<u64>,
}
impl ObservedHistory {
    fn record(&mut self, id: Key, session: Option<String>, revision: u64, state: String, when: Option<u64>) {
        if !self.rows.contains_key(&id) && self.rows.len() >= 100 { return; }
        let child = self.rows.entry(id).or_insert_with(|| ObservedChild {
            session: session.clone(), snapshots: std::collections::VecDeque::new(),
        });
        if child.session != session {
            child.session = session;
            child.snapshots.clear();
        }
        if child.snapshots.back().is_some_and(|s| s.revision == revision && s.state == state) { return; }
        if child.snapshots.len() == 16 { child.snapshots.pop_front(); }
        child.snapshots.push_back(ObservedSnapshot { revision, state, observed_epoch_seconds: when });
    }
    pub(in crate::ordinary_startup_view::local_cli) fn observe(&mut self, children: &[ChildReadTarget]) {
        self.rows.retain(|id, _| children.iter().any(|t| t.role == "subagent" && key(t) == *id));
        let when = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok().map(|d| d.as_secs());
        for child in children.iter().filter(|t| t.role == "subagent") {
            self.record(key(child), child.child_session.clone(), child.revision, status(child).to_owned(), when);
        }
    }
    fn recent(&self, target: &ChildReadTarget) -> Vec<String> {
        self.rows.get(&key(target)).filter(|row| row.session == target.child_session)
            .map(|row| row.snapshots.iter().rev().take(4).rev().map(|s| {
                let time = s.observed_epoch_seconds
                    .and_then(|t| i64::try_from(t).ok())
                    .and_then(|t| chrono::DateTime::<chrono::Utc>::from_timestamp(t, 0))
                    .map(|t| t.with_timezone(&chrono::Local).format("%H:%M:%S").to_string())
                    .unwrap_or_else(|| "—".into());
                format!("{time}   {}  ·  v{}", s.state, s.revision)
            }).collect()).unwrap_or_default()
    }
}
pub(in crate::ordinary_startup_view::local_cli) struct Floor {
    pub dept: usize,
    pub indices: Vec<usize>,
}
pub(in crate::ordinary_startup_view::local_cli) fn floors(live: &Live) -> Vec<Floor> {
    let mut buckets = vec![Vec::new(); 8];
    for (index, t) in live.children.iter().enumerate() {
        let dept = if t.role == "subagent" {
            live.departments.get(&key(t)).copied().unwrap_or_default()
        } else {
            7
        };
        buckets[dept].push(index);
    }
    partition_floors(&buckets)
}
fn partition_floors(buckets: &[Vec<usize>]) -> Vec<Floor> {
    let mut out = Vec::new();
    for (dept, indices) in buckets.iter().enumerate() {
        for chunk in indices.chunks(POS.len()) {
            out.push(Floor {
                dept,
                indices: chunk.to_vec(),
            });
        }
    }
    out
}
pub(super) fn status(t: &ChildReadTarget) -> &str {
    let control = t.control_status.as_deref().unwrap_or("");
    if matches!(t.status.as_str(), "failed" | "error") {
        return "Failed";
    }
    if matches!(
        t.status.as_str(),
        "stopped" | "cancelled" | "canceled" | "interrupted"
    ) || matches!(control, "stopped" | "interrupted")
    {
        return "Stopped";
    }
    if t.status == "completed" || control == "resultReady" {
        return "Done";
    }
    if control == "closed" || t.workflow_ended {
        return "Stopped";
    }
    if matches!(control, "idle" | "waiting" | "paused") {
        return match control {
            "idle" => "Idle",
            "waiting" => "Waiting",
            _ => "Paused",
        };
    }
    if t.status == "inProgress" && control == "running" {
        return "Working";
    }
    if matches!(control, "accepted" | "starting") {
        return "Starting";
    }
    &t.status
}
pub(super) fn overview(
    view: &OrdinaryStartupView,
    pages: &[Floor],
    current: usize,
    cx: &mut Context<OrdinaryStartupView>,
) -> Option<Div> {
    let live = &view.local_cli.live;
    pages.get(current)?;
    let count = live
        .children
        .iter()
        .filter(|c| c.role == "subagent")
        .count();
    if count == 0 {
        return None;
    }
    let mut modes = div().flex().items_center().gap_1().rounded_full().p_1().bg(cx.theme().secondary);
    for (office, name, icon) in [(true, "Office", ShellIcon::Monitor), (false, "List", ShellIcon::List)] {
        modes = modes.child(
            Button::new(("ordinary.agent.layout", office as usize))
                .ghost().compact().rounded_full().icon(icon).label(name)
                .selected(live.office == office).toggled(live.office == office)
                .on_activate(false, cx.listener(move |s, _, _, cx| {
                    if s.local_cli.live.office != office {
                        s.local_cli.live.office = office;
                        cx.notify();
                    }
                })),
        );
    }
    let mut panel = div().flex().flex_shrink_0().flex_wrap().gap_2().items_center()
        .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child("Agent room"))
        .child(div().text_color(cx.theme().muted_foreground).text_sm().child(format!("{count}")))
        .child(div().flex_1());
    for (kind, label) in [
        (Group::Active, "Active"),
        (Group::Results, "Results"),
        (Group::Failed, "Failed"),
    ] {
        let count = live.children.iter().filter(|t| group(t) == Some(kind)).count();
        let matches = pages.iter().enumerate().filter_map(|(i, p)| {
            p.indices.iter().any(|&j| group(&live.children[j]) == Some(kind)).then_some(i)
        });
        if let Some(next) = next_page(matches, current) {
            let first = pages[next].indices.iter().copied()
                .find(|&j| group(&live.children[j]) == Some(kind))?;
            let id = key(&live.children[first]);
            panel = panel.child(
                Button::new(SharedString::from(format!("agent.filter.{label}")))
                    .ghost().compact().rounded_full()
                    .tooltip("Jump to the next matching floor")
                    .label(format!("{count} {label}"))
                    .on_activate(false, cx.listener(move |v, _, _, cx| {
                        let l = &mut v.local_cli.live;
                        if let Some(page) = floors(l).iter().position(|floor|
                            floor.indices.iter().any(|&i| key(&l.children[i]) == id
                                && group(&l.children[i]) == Some(kind))) {
                            l.page = page;
                            l.office_selection = Some(id.clone());
                            l.inspection = None;
                            l.history_page = 0;
                            cx.notify();
                        }
                    })),
            );
        }
    }
    panel = panel.child(modes);
    if live.office {
        panel = panel.child(
            Button::new("room.zoom").ghost().compact().rounded_full()
                .label(["100%", "125%", "150%"][live.zoom])
                .tooltip("Change office zoom")
                .on_activate(false, cx.listener(|s, _, _, cx| {
                    let l = &mut s.local_cli.live;
                    l.zoom = (l.zoom + 1) % 3;
                    cx.notify();
                })),
        );
    }
    if pages.len() == 1 { return Some(panel); }
    let mut tabs = div().id("agent.floors").flex().gap_2().overflow_x_scroll().w_full();
    for (i, f) in pages.iter().enumerate() {
        let (name, color) = DEPTS
            .get(f.dept)
            .copied()
            .unwrap_or(("Workflows", 0xa7aabe));
        let first = key(&live.children[f.indices[0]]);
        tabs = tabs.child(
            div()
                .flex().flex_shrink_0()
                .items_center()
                .gap_1()
                .child(div().rounded_full().size(px(8.)).bg(rgb(color)))
                .child(
                    Button::new(SharedString::from(format!("agent.floor.{i}")))
                        .ghost().compact().rounded_full()
                        .label(format!("{:02}  {name} · {}", i + 1, f.indices.len()))
                        .selected(i == current).toggled(i == current)
                        .on_activate(
                            false,
                            cx.listener(move |v, _, _, cx| {
                                let l = &mut v.local_cli.live;
                                if let Some(n) = floors(l).iter().position(|p| {
                                    p.indices.iter().any(|&j| key(&l.children[j]) == first)
                                }) {
                                    l.page = n;
                                    l.office_selection = Some(first.clone());
                                    l.inspection = None;
                                    l.history_page = 0;
                                    cx.notify();
                                }
                            }),
                        ),
                ),
        );
    }
    Some(div().flex().flex_col().flex_shrink_0().gap_1().child(panel).child(tabs))
}
pub(super) fn assignment(target: &ChildReadTarget, cx: &mut Context<OrdinaryStartupView>) -> Div {
    let mut panel = div()
        .flex()
        .flex_wrap()
        .gap_1()
        .items_center()
        .flex_shrink_0()
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child("Move desk"));
    for (i, (name, _)) in DEPTS.iter().enumerate() {
        let id = key(target);
        panel = panel.child(
            Button::new(SharedString::from(format!("agent.move.{i}")))
                .ghost().compact().rounded_full()
                .tooltip("Group this agent locally")
                .label(*name)
                .on_activate(
                    false,
                    cx.listener(move |v, _, _, cx| {
                        let live = &mut v.local_cli.live;
                        if let Some(j) = live
                            .children
                            .iter()
                            .position(|t| t.role == "subagent" && key(t) == id)
                        {
                            live.departments.insert(id.clone(), i);
                            live.office_selection = Some(id.clone());
                            live.page = floors(live)
                                .iter()
                                .position(|p| p.indices.contains(&j))
                                .unwrap_or(0);
                            cx.notify();
                        }
                    }),
                ),
        );
    }
    panel
}
// One cached texture, cropped at layout time into four columns and two rows.
fn worker(seat: usize) -> Div {
    static TEXTURE: std::sync::OnceLock<Arc<Image>> = std::sync::OnceLock::new();
    let atlas = TEXTURE.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("agent-workers.png").to_vec(),
        ))
    });
    div().relative().size_full().overflow_hidden().child(
        img(atlas.clone())
            .absolute()
            .w(relative(4.))
            .h(relative(2.))
            .left(relative(-((seat % 4) as f32)))
            .top(relative(-((seat / 4) as f32))),
    )
}

// Animate only the keyboard region. Leave the surrounding desk stationary.
fn keystroke(seat: usize, up: bool) -> Div {
    div()
        .absolute()
        .left(relative(0.405))
        .top(relative(0.538))
        .w(relative(0.185))
        .h(relative(0.103))
        .overflow_hidden()
        .child(
            div()
                .absolute()
                .w(relative(1. / 0.185))
                .h(relative(1. / 0.103))
                .left(relative(-0.405 / 0.185))
                .top(relative(if up { -0.553 / 0.103 } else { -0.538 / 0.103 }))
                .child(worker(seat)),
        )
}
// Keep the room preview compact and make truncation visible. The full bounded
// snapshot remains available through View chat.
fn activity_summary(label: &str, text: &str, shortened: bool) -> String {
    let mut chars = text.chars();
    let preview: String = chars.by_ref().take(95).collect();
    let suffix = if shortened || chars.next().is_some() { "\u{2026}" } else { "" };
    format!("{label} \u{b7} {preview}{suffix}")
}
struct Member {
    id: Key,
    state: String,
    revision: u64,
    history: Vec<String>,
    inspection_details: Vec<String>,
    observed_history: Vec<String>,
}
fn color(state: &str) -> u32 {
    match state {
        "Working" => 0x50e1b5,
        "Failed" => 0xff868a,
        "Done" => 0x85baff,
        "Starting" | "Waiting" => 0xffc675,
        _ => 0xb0aeca,
    }
}
fn dot(state: &str) -> Div {
    div().size(px(8.)).rounded_full().bg(rgb(color(state)))
}
fn status_chip(state: &str) -> Div {
    div().flex().flex_shrink_0().items_center().gap_1().rounded_full()
        .px_2().py_1().text_size(px(12.)).bg(rgba((color(state) << 8) | 0x18))
        .text_color(rgb(color(state))).child(dot(state)).child(state.to_owned())
}
fn dashboard(
    members: &[Member],
    selected: usize,
    office: bool,
    dept: usize,
    page: usize,
    zoom: usize,
    animate: bool,
    actions: Option<Div>,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    use std::sync::OnceLock;
    static ART: OnceLock<Arc<Image>> = OnceLock::new();
    let (name, tint) = DEPTS[dept];
    let art = ART.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Png,
            include_bytes!("agent-floor.png").to_vec(),
        ))
    });
    let mut map = div()
        .relative()
        .w_full()
        .aspect_ratio(1.5)
        .rounded_xl()
        .overflow_hidden()
        .child(img(art.clone()).absolute().size_full());
    let mut list = div().flex().flex_col().gap_1().w_full();
    let mut pins = Vec::new();
    for (seat, m) in members.iter().enumerate() {
        let state = m.state.as_str();
        let (x, y) = POS[seat];
        let id = m.id.clone();
        let select = cx.listener(move |v: &mut OrdinaryStartupView, _: &ClickEvent, _, cx| {
            let l = &mut v.local_cli.live;
            if l.children.iter().any(|t| key(t) == id) && l.office_selection.as_ref() != Some(&id) {
                l.office_selection = Some(id.clone());
                l.inspection = None;
                l.history_page = 0;
                cx.notify();
            }
        });
        let active = seat == selected;
        let label = format!("Desk {:02}", seat + 1);
        let nameplate = if m.id.1.chars().count() <= 10 && !m.id.1.trim().is_empty() {
            m.id.1.clone()
        } else { label.clone() };
        let station = div()
            .absolute()
            .left(relative(x - 0.08))
            .top(relative(y - 0.206))
            .w(relative(0.16))
            .h(relative(0.24))
            .opacity(if matches!(state, "Stopped" | "Failed") {
                0.58
            } else {
                1.
            })
            .child(worker(seat));
        let station = if office && state == "Working" && animate {
            station
                .with_animation(
                    SharedString::from(format!("typing-{seat}")),
                    Animation::new(Duration::from_millis(290 + seat as u64 * 13)).repeat(),
                    move |el, t| el.child(keystroke(seat, t < 0.5)),
                )
                .into_any_element()
        } else {
            station.into_any_element()
        };
        if office { map = map.child(station); }
        let keyboard = m.id.clone();
        let target = div()
            .id(("desk", seat))
            .tab_stop(true)
            .focus_visible(|s| s.border_2().border_color(rgb(0xffffff)))
            .on_key_down(cx.listener(move |v, e: &KeyDownEvent, _, cx| {
                if !matches!(e.keystroke.key.as_str(), "enter" | "space") {
                    return;
                }
                let l = &mut v.local_cli.live;
                if l.children.iter().any(|t| key(t) == keyboard)
                    && l.office_selection.as_ref() != Some(&keyboard)
                {
                    l.office_selection = Some(keyboard.clone());
                    l.inspection = None;
                    l.history_page = 0;
                    cx.notify();
                }
                cx.stop_propagation();
            }))
            .role(Role::Button)
            .aria_label(format!("{label} · {} · {state}", m.id.1))
            .cursor_pointer()
            .on_click(select);
        if office {
            pins.push(
                target
                    .absolute()
                    .left(relative(x - 0.08))
                    .top(relative(y - 0.19))
                    .w(relative(0.16))
                    .h(relative(0.25))
                    .rounded_lg()
                    .hover(|s| s.bg(rgba(0xffffff12)))
                    .flex()
                    .items_end()
                    .justify_center()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .rounded_full()
                            .px_2()
                            .py_1()
                            .text_size(px(11.))
                            .bg(rgb(if active { 0x343161 } else { 0x141527 }))
                            .border_1()
                            .border_color(rgb(if active { tint } else { 0x413c62 }))
                            .child(dot(state))
                            .child(div().min_w_0().truncate().child(nameplate)),
                    ),
            );
        } else {
            list = list.child(
                target
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_3()
                    .py_2()
                    .rounded_xl()
                    .border_1()
                    .border_color(rgb(if active { tint } else { 0x33324c }))
                    .bg(rgb(if active { 0x333050 } else { 0x222137 }))
                    .hover(|s| s.bg(rgb(0x373452)))
                    .child(div().size(px(44.)).flex_shrink_0().child(worker(seat)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(m.id.1.clone()))
                            .child(div().text_size(px(12.)).truncate().text_color(rgb(0xb6b3d1))
                                .child(m.history.last().cloned().unwrap_or_else(|| format!("{label}    ·    v{}", m.revision)))),
                    )
                    .child(status_chip(state)) ,
            );
        }
    }
    let m = &members[selected];
    let mut details = div().flex().flex_col().min_w_0().w(px(254.)).p_3().gap_2()
        .rounded_xl().bg(rgb(0x1e2033)).border_1().border_color(rgb(0x303349))
        .child(div().flex().items_center().gap_2()
            .child(div().size(px(52.)).flex_shrink_0().rounded_lg().bg(rgb(0x2b2d47)).child(worker(selected)))
            .child(div().flex_1().min_w_0().flex().flex_col().gap_1()
                .child(div().truncate().font_weight(FontWeight::SEMIBOLD).text_size(px(16.)).child(m.id.1.clone()))
                .child(div().flex().gap_2().items_center()
                    .child(status_chip(&m.state))
                    .child(div().text_color(rgb(0xc0c5e1)).text_size(px(12.)).child(format!("Desk {:02}", selected+1))))))
        .children(actions)
        .child(div().w_full().h(px(1.)).bg(rgb(0x353853)))
        .child(div().font_weight(FontWeight::SEMIBOLD).child("Activity"));
    if !m.observed_history.is_empty() {
        details = details.child(div().text_size(px(12.)).text_color(rgb(0xacb6d8)).child("Observed locally"));
        for text in &m.observed_history {
            details = details.child(div().text_size(px(12.)).text_color(rgb(0xd0d6f0)).child(text.clone()));
        }
    }
    for text in &m.inspection_details {
        details = details.child(div().text_color(rgb(0xb6b3d1)).child(text.clone()));
    }
    if m.history.is_empty() && m.inspection_details.is_empty() && m.observed_history.is_empty() {
        details = details.child(
            div()
                .text_color(rgb(0xb6b3d1))
                .child("No activity recorded yet."),
        );
    }
    for text in &m.history {
        details = details.child(div().text_color(rgb(0xd1cfea)).child(text.clone()));
    }
    div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap_3()
        .rounded_xl()
        .p_3()
        .bg(rgb(0x121423))
        .text_color(rgb(0xf4f3ff))
        .text_size(px(14.))
        .child(div().flex().items_center().flex_wrap().gap_2()
            .child(div().size(px(8.)).rounded_full().bg(rgb(tint)))
            .child(div().text_color(rgb(tint)).font_weight(FontWeight::SEMIBOLD)
                .child(format!("Floor {:02}   /   {name}", page + 1)))
            .child(div().flex_1())
            .child(div().text_size(px(12.)).text_color(rgb(0xc0c5e1))
                .child(format!("{} working   ·   {} of 8 desks", members.iter().filter(|m| m.state == "Working").count(), members.len()))))
        .child(
            div()
                .flex()
                .gap_3()
                .flex_wrap()
                .child(div().min_w(px(300.)).flex_1().child(if office {
                    div()
                        .id("room.pan")
                        .w_full()
                        .overflow_x_scroll()
                        .child(map.w(relative([1., 1.25, 1.5][zoom])).children(pins))
                        .into_any_element()
                } else {
                    list.into_any_element()
                }))
                .child(details),
        )
}
pub(super) fn floor(
    view: &OrdinaryStartupView,
    floor: &Floor,
    cx: &mut Context<OrdinaryStartupView>,
) -> Option<(Div, usize)> {
    let live = &view.local_cli.live;
    DEPTS.get(floor.dept)?;
    let selected = floor
        .indices
        .iter()
        .position(|&j| live.office_selection.as_ref() == Some(&key(&live.children[j])))
        .unwrap_or(0);
    let members = floor
        .indices
        .iter()
        .map(|&i| {
            let t = &live.children[i];
            let inspection = live.inspection.as_ref().filter(|(id, rev, data)| {
                *id == t.item_id
                    && *rev == t.revision
                    && t.child_session.as_deref() == Some(&data.session_id)
            });
            let (history, inspection_details) = inspection
                .map(|(_, _, data)| {
                    let mut details = Vec::new();
                    if let Some(model) = &data.model {
                        details.push(format!("{model}"));
                    }
                    if let Some(provider) = &data.provider {
                        details.push(format!("{provider}"));
                    }
                    if let Some([prompt, output, total]) = data.tokens {
                        details.push(format!("{total} tokens · {prompt} in / {output} out"));
                    }
                    if !data.available {
                        details.push(data.reason.clone().unwrap_or_else(|| "Activity unavailable.".into()));
                    } else if data.omitted > 0 {
                        details.push(format!("{} older items omitted", data.omitted));
                    }
                    let history = data.items.iter().rev().take(2).rev().map(|item| {
                        activity_summary(item.tool.as_deref().unwrap_or(&item.kind), &item.text, item.shortened)
                    }).collect();
                    (history, details)
                })
                .unwrap_or_default();
            Member {
                id: key(t),
                state: status(t).into(),
                revision: t.revision,
                history,
                inspection_details,
                observed_history: live.observed_history.recent(t),
            }
        })
        .collect::<Vec<_>>();
    Some((
        dashboard(
            &members,
            selected,
            live.office,
            floor.dept,
            live.page,
            live.zoom,
            view.motion.animate_activity,
            Some(view.agent_actions(floor.indices[selected], true, view.local_cli.running, view.agent_inventory_visible(), cx)),
            cx,
        ),
        floor.indices[selected],
    ))
}
#[cfg(all(test, feature = "standalone", debug_assertions))]
impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn sample_room(
        &self,
        office: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let members = [
            "Working", "Idle", "Working", "Done", "Working", "Stopped", "Working", "Waiting",
        ]
        .iter()
        .enumerate()
        .map(|(i, state)| Member {
            id: ("fixture".into(), ["Layout", "Icons", "Motion", "Copy", "Contrast", "Spacing", "Input", "Review"][i].into()),
            state: state.to_string(),
            revision: 4,
            inspection_details: Vec::new(),
            observed_history: Vec::new(),
            history: vec![
                "Review the welcome screen at narrow widths.".into(),
                "Checking the project picker and keyboard navigation.".into(),
            ],
        })
        .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child("Sample session   /   Studio review")
                    .child(
                        Button::new("sample.toggle")
                            .label(if office { "List view" } else { "Office view" })
                            .on_activate(
                                false,
                                cx.listener(move |v, _, _, cx| {
                                    v.sample_office = Some(!office);
                                    cx.notify();
                                }),
                            ),
                    ),
            )
            .child(dashboard(&members, 2, office, 6, 0, 0, self.motion.animate_activity, None, cx))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn observed_history_is_bounded_deduplicated_and_resets_on_session_change() {
        let mut history = ObservedHistory::default();
        let id = ("parent".into(), "child".into());
        for revision in 1..=20 {
            history.record(id.clone(), Some("one".into()), revision, "Working".into(), Some(revision));
        }
        history.record(id.clone(), Some("one".into()), 20, "Working".into(), Some(30));
        let rows = &history.rows[&id].snapshots;
        assert_eq!(rows.len(), 16);
        assert_eq!(rows.front().unwrap().revision, 5);
        assert_eq!(rows.back().unwrap().observed_epoch_seconds, Some(20));
        history.record(id.clone(), Some("two".into()), 21, "Done".into(), None);
        assert_eq!(history.rows[&id].snapshots.len(), 1);
        for n in 0..120 {
            history.record(("parent".into(), n.to_string()), None, 1, "Working".into(), None);
        }
        assert_eq!(history.rows.len(), 100);
    }
    #[::core::prelude::v1::test]
    fn activity_preview_marks_both_local_and_provider_truncation() {
        assert_eq!(activity_summary("tool", "done", false), "tool \u{b7} done");
        assert_eq!(activity_summary("tool", "done", true), "tool \u{b7} done\u{2026}");
        assert!(activity_summary("event", &"\u{e9}".repeat(96), false).ends_with('\u{2026}'));
    }
    #[::core::prelude::v1::test]
    fn hundred_agents_have_unique_desks() {
        let floors = partition_floors(&[(0..100).collect()]);
        assert_eq!(floors.len(), 13);
        assert_eq!(floors.last().unwrap().indices.len(), 4);
        assert!(
            floors
                .iter()
                .flat_map(|p| p.indices.iter().copied())
                .eq(0..100)
        );
    }
    #[::core::prelude::v1::test]
    fn agent_overview_uses_provider_states_and_wraps_matching_pages() {
        assert!(classify("inProgress", Some("running"), false) == Some(Group::Active));
        assert!(classify("completed", Some("running"), false).is_none());
        assert!(classify("completed", Some("closed"), true) == Some(Group::Results));
        assert!(classify("failed", Some("closed"), true) == Some(Group::Failed));
        assert_eq!(next_page([0, 0, 3, 5].into_iter(), 0), Some(3));
        assert_eq!(next_page([1, 3].into_iter(), 3), Some(1));
        assert_eq!(next_page([].into_iter(), 3), None);
    }
}
