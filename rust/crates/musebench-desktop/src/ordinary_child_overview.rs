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
