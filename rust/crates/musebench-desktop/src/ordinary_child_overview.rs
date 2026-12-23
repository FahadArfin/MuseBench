use super::*;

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
    } else if status == "inProgress" && matches!(control, Some("accepted" | "starting" | "running")) {
        Some(Group::Active)
    } else {
        None
    }
}

fn group(target: &ChildReadTarget) -> Option<Group> {
    if target.role != "subagent" { return None; }
    classify(&target.status, target.control_status.as_deref(),
        target.allows(InteractiveChildAction::ReadResult)).or(Some(Group::Other))
}

// Navigate among pages with a match without changing the order of the
// provider's rows or reassigning the selected child or any pending action.
fn next_page(pages: impl Iterator<Item = usize>, current: usize) -> Option<usize> {
    let mut first = None;
    for page in pages {
        if page > current { return Some(page); }
        first.get_or_insert(page);
    }
    first
}

pub(super) fn overview(view: &OrdinaryStartupView, cx: &mut Context<OrdinaryStartupView>) -> Option<Div> {
    let live = &view.local_cli.live;
    let total = live.children.iter().filter(|c| c.role == "subagent").count();
    if total == 0 { return None; }
    let mut panel = div().flex().flex_wrap().gap_2().items_center()
        .child(format!("Agents · {total} listed · Page {} of {}", live.page + 1, live.children.len().div_ceil(8)));
    for (kind, id, label) in [
        (Group::Active, "ordinary.agent.active", "Active"),
        (Group::Results, "ordinary.agent.results", "Results"),
        (Group::Failed, "ordinary.agent.failed", "Failed"),
        (Group::Other, "ordinary.agent.other", "Other"),
    ] {
        let count = live.children.iter().filter(|c| group(c) == Some(kind)).count();
        if kind == Group::Other && count == 0 { continue; }
        let page = next_page(live.children.iter().enumerate()
            .filter_map(|(i, c)| (group(c) == Some(kind)).then_some(i / 8)), live.page);
        if page.is_some_and(|p| p != live.page) {
            panel = panel.child(Button::new(id).label(format!("{label} {count} · Next page with matches"))
                .on_activate(false, cx.listener(move |this, _, _, cx| {
                    let live = &mut this.local_cli.live;
                    if let Some(p) = next_page(live.children.iter().enumerate()
                        .filter_map(|(i,c)| (group(c) == Some(kind)).then_some(i / 8)),live.page) {
                        live.page = p;
                        cx.notify();
                    }
                })));
        } else {
            panel = panel.child(format!("{label} {count}"));
        }
    }
    let office=live.office;
    Some(panel.child(Button::new("ordinary.agent.layout")
        .label(if office {"List view"} else {"Office view"})
        .on_activate(false,cx.listener(|s,_,_,cx|{
            let live=&mut s.local_cli.live;
            live.office=!live.office;
            cx.notify();
        }))))

}

// Keep the existing eight-item provider pages. Only the six visible desks
// occupy the illustration. Additional agents are selectable in the strip.
pub(super) fn floor(view: &OrdinaryStartupView, cx: &mut Context<OrdinaryStartupView>) -> Option<(Div,usize)> {
    use gpui_kit::{Image, ImageFormat, img};
    use std::sync::OnceLock;
    static ART: OnceLock<Arc<Image>> = OnceLock::new();
    let live=&view.local_cli.live;
    let agents=live.children.iter().enumerate().skip(live.page*8).take(8)
        .filter(|(_,t)|t.role=="subagent").collect::<Vec<_>>();
    let selected=agents.iter().find(|(_,t)|live.office_selection.as_ref()
        .is_some_and(|(p,id)|p==&t.parent_session && id==&t.item_id))
        .or_else(||agents.first())?.0;
    let art=ART.get_or_init(||Arc::new(Image::from_bytes(ImageFormat::Png,
        include_bytes!("agent-office.png").to_vec())));
    let mut map=div().relative().w_full().aspect_ratio(4./3.).rounded_lg().overflow_hidden()
        .child(img(art.clone()).absolute().size_full());
    let mut seats=div().flex().flex_wrap().gap_1();
    let anchors=[(0.40,0.36),(0.58,0.36),(0.30,0.545),(0.68,0.545),(0.30,0.80),(0.64,0.80)];
    for (seat,(index,target)) in agents.into_iter().enumerate() {
        let state=match group(target) {
            Some(Group::Active)=>"Working",
            Some(Group::Failed)=>"Failed",
            Some(Group::Results)=>"Result",
            _=>target.status.as_str(),
        };
        let button=|tag:&str,label:String,cx:&mut Context<OrdinaryStartupView>|{
            let key=(target.parent_session.clone(),target.item_id.clone());
            Button::new(SharedString::from(format!("agent.{tag}.{index}")))
                .label(label).toggled(index==selected)
                .accessibility_label(format!("Desk {} · {} · {}",index+1,target.item_id,state))
                .on_activate(false,cx.listener(move |s,_,_,cx|{
                    s.local_cli.live.office_selection=Some(key.clone());
                    cx.notify();
                }))
        };
        if let Some(&(x,y))=anchors.get(seat){
            map=map.child(div().absolute().left(relative(x-0.09)).top(relative(y))
                .w(relative(0.18)).flex().justify_center()
                .child(button("pin",format!("{:02}",index+1),cx)));
        }
        seats=seats.child(button("seat",format!("{:02} · {state}",index+1),cx));
    }
    Some((div().w_full().max_w(px(790.)).flex().flex_col().gap_2().child(map).child(seats),selected))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn agent_overview_uses_provider_states_and_wraps_matching_pages() {
        assert!(classify("inProgress", Some("running"), false) == Some(Group::Active));
        assert!(classify("completed", Some("running"), false).is_none());
        assert!(classify("completed", Some("closed"), true) == Some(Group::Results));
        assert!(classify("failed", Some("closed"), true) == Some(Group::Failed));
        assert_eq!(next_page([0,0,3,5].into_iter(), 0), Some(3));
        assert_eq!(next_page([1,3].into_iter(), 3), Some(1));
        assert_eq!(next_page([].into_iter(), 3), None);
    }
}
