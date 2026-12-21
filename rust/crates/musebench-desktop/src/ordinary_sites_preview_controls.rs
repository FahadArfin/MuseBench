//! Controls for sealed, saved Sites previews. The independent project and
//! document viewers use only the placement primitive from the parent module.
use super::*;
use std::sync::Arc;
use crate::ordinary_code_view::sites::visible_source_path;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Width {
    #[default]
    Desktop,
    Tablet,
    Mobile,
}
impl Width {
    fn limit(self) -> Option<f32> {
        match self {
            Self::Desktop => None,
            Self::Tablet => Some(768.),
            Self::Mobile => Some(390.),
        }
    }

    fn caption(self, measured: Option<u32>) -> String {
        let name = match self {
            Self::Desktop => "Desktop",
            Self::Tablet => "Tablet",
            Self::Mobile => "Mobile",
        };
        match measured {
            Some(value) => format!("{name} · {value} px"),
            None => name.into(),
        }
    }
}

const PAGE_FINDER_SIZE: usize = 8;
fn page_matches(path: &str, query: &str) -> bool {
    path.to_lowercase().contains(&query.to_lowercase())
}
fn page_range(offset: usize, count: usize) -> std::ops::Range<usize> {
    let last = count.saturating_sub(1) / PAGE_FINDER_SIZE * PAGE_FINDER_SIZE;
    let start = (offset / PAGE_FINDER_SIZE * PAGE_FINDER_SIZE).min(last);
    start..start.saturating_add(PAGE_FINDER_SIZE).min(count)
}

// Navigation wraps through the currently matching original indices.
fn next_page_result(rows: &[usize], current: Option<usize>, reverse: bool) -> Option<(usize,usize)> {
    if rows.is_empty() { return None; }
    let position = match current.and_then(|index|rows.iter().position(|&i|i==index)) {
        Some(i) if reverse => (i + rows.len() - 1) % rows.len(),
        Some(i) => (i + 1) % rows.len(),
        None if reverse => rows.len() - 1,
        None => 0,
    };
    Some((rows[position], position / PAGE_FINDER_SIZE * PAGE_FINDER_SIZE))
}

#[cfg(test)]
mod page_finder_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn matches_paths_without_changing_original_indices() {
        let paths = ["index.html", "pages/About.html", "pages/help.html"];
        let hits: Vec<_> = paths.iter().enumerate().filter(|(_,p)|page_matches(p,"PAGES/")).map(|(i,_)|i).collect();
        assert_eq!(hits, vec![1,2]);
        assert!(page_matches("pages/été.html", "ÉTÉ"));
        assert!(!page_matches("index.html", "missing"));
        assert_eq!(page_range(0, 0), 0..0);
        assert_eq!(page_range(99, 17), 16..17);
        assert_eq!(page_range(10, 9), 8..9);
        assert_eq!(page_range(8, 3), 0..3);
        assert_eq!(next_page_result(&[1,4,9],None,false),Some((1,0)));
        assert_eq!(next_page_result(&[1,4,9],Some(1),true),Some((9,0)));
        assert_eq!(next_page_result(&[1,4,9],Some(9),false),Some((1,0)));
        assert_eq!(next_page_result(&[],None,false),None);
        assert_eq!(next_page_result(&(0..10).collect::<Vec<_>>(),None,true),Some((9,8)));
    }
}

fn page_list<T: PreviewHost>(ui: &SitesPreviewUi, viewer: &SitePreview, cx: &mut Context<T>) -> Stateful<Div> {
    let rows = viewer.site_pages().enumerate().filter(|(_,path)|page_matches(path,&ui.page_query)).collect::<Vec<_>>();
    let range = page_range(ui.page_offset, rows.len());
    let (start, end) = (range.start, range.end);
    let mut list = div().id("ordinary.sites.preview.pages.list")
        .role(Role::Group).aria_label("Saved site pages").flex_1().min_h_0().overflow_y_scroll()
        .child("Search and open saved pages. Site files and links stay unchanged.");
    if let Some(input) = &ui.page_search {
        let owner=ui.owner.clone(); let epoch=ui.page_epoch.clone();
        list = list.capture_key_down(cx.listener(move |this,event: &KeyDownEvent,window,cx| {
            let key=event.keystroke.key.as_str(); let mods=&event.keystroke.modifiers;
            if event.prefer_character_input || event.is_held || mods.alt || mods.platform || mods.control
                || !(key=="enter" || key=="escape" && !mods.shift) {return;}
            let state=this.sites_preview_ui_mut();
            if state.closing || !state.choosing || state.owner!=owner || !Arc::ptr_eq(&state.page_epoch,&epoch) {return;}
            let Some(input)=state.page_search.clone() else {return;};
            if !input.read(cx).focus_handle(cx).is_focused(window)
                || input.update(cx,|f,cx|f.marked_text_range(window,cx).is_some()) {return;}
            let Some(viewer)=state.preview.as_ref().filter(|v|v.owner_live() && !v.failed()) else {return;};
            let value=input.read(cx).value().to_string();
            if key=="escape" {
                if !value.is_empty() || !state.page_query.is_empty() {
                    input.update(cx,|f,cx|f.set_value("",window,cx));
                    state.page_query.clear();state.page_offset=0;state.page_focus=None;
                } else {
                    state.choosing=false;
                }
            } else {
                let changed=value!=state.page_query;
                let rows=viewer.site_pages().enumerate().filter(|(_,p)|page_matches(p,&value)).map(|(i,_)|i).collect::<Vec<_>>();
                let current=if changed {None} else {state.page_focus};
                let selected=next_page_result(&rows,current,mods.shift);
                state.page_query=value;
                state.page_focus=selected.map(|(index,_)|index);
                state.page_offset=selected.map_or(0,|(_,offset)|offset);
            }
            state.page_epoch=Arc::new(());cx.stop_propagation();cx.notify();
        }));
        let owner=ui.owner.clone(); let epoch=ui.page_epoch.clone();
        list = list.child(Input::new(input).aria_label("Find saved pages by path").disabled(ui.closing))
            .child(Button::new("ordinary.sites.preview.pages.search").label("Find pages").on_activate(ui.closing,
                cx.listener(move |this,_,window,cx| {
                    let state=this.sites_preview_ui_mut();
                    if state.closing || !state.choosing || state.owner!=owner || !Arc::ptr_eq(&state.page_epoch,&epoch) {return;}
                    let Some(input)=state.page_search.as_ref() else {return;};
                    if input.update(cx,|f,cx|f.marked_text_range(window,cx).is_some()) {return;}
                    let value=input.read(cx).value().to_string();
                    if !state.preview.as_ref().is_some_and(|viewer|viewer.owner_live() && !viewer.failed()) {return;}
                    state.page_query=value;state.page_offset=0;state.page_focus=None;state.page_epoch=Arc::new(());cx.notify();
                })));
        let owner=ui.owner.clone(); let epoch=ui.page_epoch.clone();
        list = list.child(Button::new("ordinary.sites.preview.pages.clear").label("Clear page search").on_activate(ui.closing,
            cx.listener(move |this,_,window,cx| {
                let state=this.sites_preview_ui_mut();
                if state.closing || !state.choosing || state.owner!=owner || !Arc::ptr_eq(&state.page_epoch,&epoch) {return;}
                if let Some(input)=&state.page_search {
                    if input.update(cx,|f,cx|f.marked_text_range(window,cx).is_some()) {return;}
                    input.update(cx,|f,cx|f.set_value("",window,cx));
                }
                state.page_query.clear();state.page_offset=0;state.page_focus=None;state.page_epoch=Arc::new(());cx.notify();
            })));
    }
    let summary=if rows.is_empty() {"No saved pages match.".to_owned()} else {format!("Pages {}–{} of {}",start+1,end,rows.len())};
    list=list.child(div().id("ordinary.sites.preview.pages.count").role(Role::Status).aria_label(summary.clone()).child(summary));
    list=list.child("In the search field, Enter selects the next matching result; Shift+Enter selects the previous. Escape clears the search, then returns to the preview.");
    if let Some(index)=ui.page_focus {
        if let Some((position,(_,path)))=rows.iter().enumerate().find(|(_, (i,_))| *i==index) {
            let status=format!("Selected result {} of {} · {}. Choose Open page to view it.",position+1,rows.len(),visible_source_path(path));
            list=list.child(div().id("ordinary.sites.preview.pages.focus").role(Role::Status).aria_label(status.clone()).child(status));
        }
    }
    if viewer.selected_site_page().is_some_and(|selected| !rows.iter().any(|(i,_)|*i==selected)) {
        list=list.child("The current page is hidden by this search.");
    }
    for &(index, path) in rows.iter().take(end).skip(start) {
        let owner=ui.owner.clone(); let epoch=ui.page_epoch.clone();
        let expected=path.to_owned(); let label=visible_source_path(path);
        let active=viewer.selected_site_page()==Some(index);
        let highlighted=ui.page_focus==Some(index);
        list=list.child(div().id(SharedString::from(format!("ordinary.sites.preview.row.{index}")))
            .role(Role::Group).aria_label(format!("{}Saved page {label}",if highlighted {"Selected result · "} else {""}))
            .flex().items_center().gap_2().py_1()
            .child(Button::new(SharedString::from(format!("ordinary.sites.preview.page.{index}")))
                .label(if active {"Return to page"} else {"Open page"})
                .on_activate(ui.closing,cx.listener(move |this,_,_,cx| {
                    let state=this.sites_preview_ui_mut();
                    if state.closing || !state.choosing || state.owner!=owner || !Arc::ptr_eq(&state.page_epoch,&epoch) {return;}
                    let Some(viewer)=state.preview.as_mut() else {return;};
                    if !viewer.owner_live() || viewer.failed() || viewer.site_pages().nth(index)!=Some(expected.as_str())
                        || !page_matches(&expected,&state.page_query) {return;}
                    viewer.refresh_site_page();
                    if viewer.selected_site_page()==Some(index) || viewer.open_site_page(index).is_ok() {
                        state.choosing=false;state.page_epoch=Arc::new(());state.message=READY.into();
                    } else {state.message="The saved page could not be opened. Close the preview and reopen the draft.".into();}
                    cx.notify();
                }))).child(div().flex_1().min_w_0().overflow_hidden().child(label)));
    }
    for (id,label,target,disabled) in [
        ("ordinary.sites.preview.pages.previous","Previous pages",start.saturating_sub(PAGE_FINDER_SIZE),start==0),
        ("ordinary.sites.preview.pages.next","Next pages",end,end>=rows.len()),
    ] {
        let owner=ui.owner.clone();let epoch=ui.page_epoch.clone();
        list=list.child(Button::new(id).label(label).on_activate(ui.closing || disabled,
            cx.listener(move |this,_,_,cx| {
                let state=this.sites_preview_ui_mut();
                if state.closing || !state.choosing || state.owner!=owner || !Arc::ptr_eq(&state.page_epoch,&epoch) {return;}
                if !state.preview.as_ref().is_some_and(|v|v.owner_live() && !v.failed()) {return;}
                state.page_offset=target;state.page_focus=None;state.page_epoch=Arc::new(());cx.notify();
            })));
    }
    list
}

pub(super) const READY: &str =
    "Saved site preview. External requests and form submissions are blocked.";

pub(super) fn render<T: PreviewHost>(this: &T, cx: &mut Context<T>) -> Stateful<Div> {
    let ui = this.sites_preview_ui();
    let mut panel = div()
        .id("ordinary.sites.preview.surface")
        .role(Role::Group)
        .aria_label("Saved site preview")
        .flex_1()
        .min_w_0()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .child(
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_2()
                .child(
                    div()
                        .id("ordinary.sites.preview.heading")
                        .role(Role::Heading)
                        .aria_label("Saved site preview")
                        .child("Saved site preview"),
                )
                .child(
                    Button::new("ordinary.sites.preview.close")
                        .label(if ui.closing && ui.preview.as_ref().is_some_and(|p| p.cleanup_unknown()) {
                            "Retry preview cleanup"
                        } else { "Close site preview" })
                        .on_activate(
                            false,
                            cx.listener(|this, _, _, cx| {
                                let state = this.sites_preview_ui_mut();
                                if state.closing && state.preview.as_ref().is_some_and(|p| p.cleanup_unknown()) {
                                    state.retry_uncertain_cleanup();
                                } else {
                                    state.request_close(false, cx);
                                }
                                cx.notify();
                            }),
                        ),
                ),
        )
        .child(
            div()
                .id("ordinary.sites.preview.status")
                .role(Role::Status)
                .aria_label(ui.message.clone())
                .text_sm()
                .child(ui.message.clone()),
        );
    let (Some(entity), Some(viewer)) = (ui.entity(), ui.preview.as_ref()) else {
        return panel;
    };
    if let Some(health) = viewer.site_health() {
        let summary = format!("Saved bundle preflight: {} resources · {} bytes · {} empty files",
            health.files, health.bytes, health.empty_count);
        let mut details = div().id("ordinary.sites.preview.health")
            .role(Role::Group).aria_label("Saved bundle preflight")
            .child(summary)
            .child("Empty files can be intentional. Link hints use saved bundle paths. Relative links in nested index pages with a slashless route, scripts, external URLs, dynamic and ambiguous references are not checked.");
        let links=&health.links;
        details=details.child(format!("Checked {} HTML files and {} stylesheets; {} possible missing local targets. {} files and {} references were not checked.",links.checked,links.checked_css,links.missing,links.skipped,links.unresolved));
        for (index,(source,target)) in links.details.iter().enumerate() {
            let label=format!("Possible missing target {} (from {})",visible_source_path(target),visible_source_path(source));
            details=details.child(div().id(SharedString::from(format!("ordinary.sites.preview.health.link.{index}")))
                .role(Role::Label).aria_value(label.clone()).child(label));
        }
        if links.missing>links.details.len() {details=details.child(format!("{} more possible missing targets not shown.",links.missing-links.details.len()));}
        for (index, path) in health.empty_paths.iter().enumerate() {
            let label = format!("Empty: {}", visible_source_path(path));
            details = details.child(div().id(SharedString::from(format!("ordinary.sites.preview.health.empty.{index}")))
                .role(Role::Label).aria_value(label.clone()).child(label));
        }
        if health.empty_count > health.empty_paths.len() {
            details = details.child(format!("{} more empty files not shown.", health.empty_count - health.empty_paths.len()));
        }
        panel = panel.child(details);
    }
    let owner=ui.owner.clone();let epoch=ui.page_epoch.clone();let showing=ui.show_events;
    panel=panel.child(Button::new("ordinary.sites.preview.events.toggle")
        .label(if showing {"Hide preview activity"} else {"Show preview activity"})
        .on_activate(ui.closing,cx.listener(move |this,_,_,cx| {
            let state=this.sites_preview_ui_mut();
            if state.closing || state.owner!=owner || state.show_events!=showing || !Arc::ptr_eq(&state.page_epoch,&epoch)
                || !state.preview.as_ref().is_some_and(|v|v.owner_live() && !v.failed()) {return;}
            state.show_events=!state.show_events;cx.notify();
        })));
    if ui.show_events {
        if let Some((_,dropped,events))=viewer.site_event_snapshot() {
            let mut history=div().id("ordinary.sites.preview.events").role(Role::Group).aria_label("Preview activity").max_h(px(140.)).overflow_y_scroll()
                .child("Recent navigation and resource response observations. No URLs or page content are recorded; this is not a complete network log.");
            if dropped>0 {history=history.child(format!("{dropped} older events omitted."));}
            if events.is_empty() {history=history.child("No events observed yet.");}
            for (index,event) in events.iter().enumerate() {
                history=history.child(div().id(SharedString::from(format!("ordinary.sites.preview.event.{index}")))
                    .role(Role::Label).child(*event));
            }
            panel=panel.child(history);
        }
    }
    let count = viewer.site_pages().len();
    let mut controls = div().flex().flex_wrap().gap_2().items_center();
    if count > 1 {
        let label = if ui.choosing {
            "Back to preview".to_owned()
        } else {
            format!("Site pages ({count})")
        };
        controls = controls.child(
            Button::new("ordinary.sites.preview.pages")
                .label(label)
                .on_activate(
                    ui.closing,
                    cx.listener(|this, _, _, cx| {
                        let state = this.sites_preview_ui_mut();
                        if state.closing || state.owner.is_none() {
                            return;
                        }
                        if !state.choosing && state.hide_document(cx).is_err() {
                            state.message = "Site preview visibility is unconfirmed.".into();
                            state.request_close(false, cx);
                        } else {
                            state.choosing = !state.choosing;
                            state.page_epoch = Arc::new(());
                        }
                        cx.notify();
                    }),
                ),
        );
    }
    if ui.choosing {
        return panel.child(controls).child(page_list(ui, viewer, cx));
    }
    for (id, label, width) in [
        (
            "ordinary.sites.preview.desktop",
            "Desktop preview",
            Width::Desktop,
        ),
        (
            "ordinary.sites.preview.tablet",
            "Tablet preview",
            Width::Tablet,
        ),
        (
            "ordinary.sites.preview.mobile",
            "Mobile preview",
            Width::Mobile,
        ),
    ] {
        controls = controls.child(Button::new(id).label(label).on_activate(
            ui.closing || ui.width == width,
            cx.listener(move |this, _, _, cx| {
                let state = this.sites_preview_ui_mut();
                if state.closing || state.owner.is_none() {
                    return;
                }
                state.width = width;
                state.measured = None;
                cx.notify();
            }),
        ));
    }
    controls = controls.child(
        Button::new("ordinary.sites.preview.reload")
            .label("Reload site preview")
            .on_activate(
                ui.closing,
                cx.listener(|this, _, _, cx| {
                    let state = this.sites_preview_ui_mut();
                    if state.closing || state.owner.is_none() {
                        return;
                    }
                    if let Some(viewer) = &state.preview {
                        let result = match viewer.selected_site_page() {
                            Some(index) => viewer.open_site_page(index),
                            None => viewer.reopen_start_page(),
                        };
                        state.message = if result.is_err() {
                            "The saved site preview could not reload."
                        } else {
                            READY
                        }
                        .into();
                        cx.notify();
                    }
                }),
            ),
    );
    if this.can_return_to_editor() {
        if let Some(owner) = &ui.owner {
            let page = viewer.selected_site_page().and_then(|i| viewer.site_pages().nth(i));
            for (id, label, destination) in [
                ("ordinary.sites.preview.source", "Edit this page", page.map(|p| EditorDestination::Source(p.to_owned()))),
                ("ordinary.sites.preview.versions", "Review and save version…", Some(EditorDestination::Versions)),
            ] {
                let owner = owner.clone();
                controls = controls.child(Button::new(id).label(label).on_activate(
                    ui.closing || destination.is_none(),
                    cx.listener(move |this, _, _, cx| {
                        if !this.can_return_to_editor() { return; }
                        let state = this.sites_preview_ui_mut();
                        if state.closing || state.choosing || state.owner.as_ref() != Some(&owner) { return; }
                        let Some(viewer) = &mut state.preview else { return };
                        if !viewer.owner_live() || viewer.failed() { return; }
                        let Some(target) = &destination else { return };
                        if let EditorDestination::Source(path) = target {
                            viewer.refresh_site_page();
                            if viewer.selected_site_page().and_then(|i| viewer.site_pages().nth(i)) != Some(path.as_str()) {
                                cx.notify();
                                return;
                            }
                        }
                        state.request_close(false, cx);
                        state.return_to_editor = Some((owner.clone(), target.clone()));
                        cx.notify();
                    }),
                ));
            }
        }
    }
    let mut caption = ui.width.caption(ui.measured);
    if let Some(path) = viewer
        .selected_site_page()
        .and_then(|i| viewer.site_pages().nth(i))
    {
        caption.push_str("  ·  ");
        caption.push_str(&visible_source_path(path));
    }
    panel = panel.child(controls).child(
        div()
            .id("ordinary.sites.preview.size")
            .role(Role::Status)
            .aria_label(caption.clone())
            .overflow_hidden()
            .text_sm()
            .child(caption),
    );
    let mut frame = div()
        .id("ordinary.sites.preview.host")
        .w_full()
        .h_full()
        .min_h_0();
    if let Some(width) = ui.width.limit() {
        frame = frame.max_w(px(width));
    }
    panel.child(
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .items_center()
            .child(frame.child(Placement {
                inner: entity.into_any_element(),
                owner: cx.entity().downgrade(),
                locate: |this| Some(this.sites_preview_ui_mut()),
            })),
    )
}
