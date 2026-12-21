use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Options {
    pub(super) kind: Option<&'static str>,
    pub(super) by_title: bool,
}

const TYPES: &[(Option<&str>, &str)] = &[
    (None, "All types"),
    (Some("document"), "Documents"),
    (Some("slides"), "Slides"),
    (Some("design"), "Designs"),
    (Some("image"), "Images"),
    (Some("video"), "Videos"),
    (Some("motion"), "Motion"),
    (Some("dashboard"), "Dashboards"),
];

impl WorkBrowse {
    // Poll only the digest while this window is in use. A changed catalog
    // must be reissued by the normal reader, never patched into a live editor.
    pub(super) fn watch_library(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.library_watch.is_some() { return; }
        self.library_watch = Some(cx.spawn_in(window, async move |view, cx| {
            loop {
                let check = view.update_in(cx, |v,w,_| {
                    if !w.is_visible() || !w.is_window_active() || !v.can_refresh_library() { return None; }
                    Some((v.work.owner.clone(), v.work.generation))
                });
                let Ok(check) = check else { break; };
                if let Some((owner, generation)) = check {
                    let probe = owner.clone();
                    let changed = cx.background_executor().spawn(async move {
                        let Ok(guard) = probe.try_lock() else { return false; };
                        guard.as_ref().is_some_and(|library| library.browse_manifest_changed().unwrap_or(true))
                    }).await;
                    if changed {
                        let _ = view.update_in(cx, |v,w,cx| {
                            if w.is_visible() && w.is_window_active() && v.can_refresh_library()
                                && generation == v.work.generation && Arc::ptr_eq(&owner, &v.work.owner)
                            {
                                v.work.request(Request::Library(None), cx);
                            }
                        });
                    }
                }
                cx.background_executor().timer(std::time::Duration::from_secs(10)).await;
            }
        }));
    }

    pub(super) fn library_filter_button(&self, cx: &mut Context<OrdinaryStartupView>) -> Button {
        let options = self.library_options;
        let expanded = self.show_filters;
        let disabled = self.busy || self.fenced || self.has_unsaved();
        let kind = TYPES.iter().find(|(kind, _)| *kind == options.kind)
            .map_or("All types", |(_, name)| *name);
        let sort = if options.by_title { "Title Aâ€“Z" } else { "Recently edited" };
        Button::new("startup.work.filters").ghost().icon(WorkIcon::SlidersHorizontal)
            .toggled(expanded || options != Options::default())
            .label(if options == Options::default() { "Filters" } else { "Filtered" })
            .tooltip(format!("{kind} Â· {sort}"))
            .accessibility_label(format!("Filter and sort Â· {kind} Â· {sort}"))
            .on_activate(disabled, cx.listener(move |view, _, _, cx| {
                if view.work.can_filter(view, options) {
                    view.work.show_filters = !expanded;
                    cx.notify();
                }
            }))
    }

    pub(super) fn library_controls(&self, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let options = self.library_options;
        let disabled = self.busy || self.fenced || self.has_unsaved();
        let mut controls = div().flex().flex_col().gap_2();
        if !self.show_filters { return controls; }
        let mut types = div().flex().flex_wrap().items_center().gap_1()
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Type"));
        for (index, &(kind, name)) in TYPES.iter().enumerate() {
            let current = kind == options.kind;
            types = types.child(Button::new(("startup.work.kind", index)).ghost()
                .toggled(current).label(name).accessibility_label(if current { format!("{name} (selected)") } else { name.to_owned() })
                .on_activate(disabled || current, cx.listener(move |view, _, w, cx| {
                    if view.work.can_filter(view, options) && view.work.show_filters {
                        view.work.set_library_options(Options { kind, ..options }, w, cx);
                    }
                })));
        }
        controls = controls.child(types);
        let mut order = div().flex().flex_wrap().items_center().gap_1()
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child("Sort by"));
        for (id, by_title, name) in [
            ("startup.work.recent", false, "Recently edited"),
            ("startup.work.title", true, "Title Aâ€“Z"),
        ] {
            let current = by_title == options.by_title;
            order = order.child(Button::new(id).ghost().toggled(current).label(name)
                .accessibility_label(if current { format!("{name} (selected)") } else { name.to_owned() })
                .on_activate(disabled || current, cx.listener(move |view, _, w, cx| {
                    if view.work.can_filter(view, options) && view.work.show_filters {
                        view.work.set_library_options(Options { by_title, ..options }, w, cx);
                    }
                })));
        }
        controls.child(order)
    }

    fn can_filter(&self, view: &OrdinaryStartupView, expected: Options) -> bool {
        !view.closing && matches!(view.section, crate::ordinary_startup_view::Section::Work)
            && self.library_options == expected && self.search.is_some()
            && !self.busy && !self.fenced && !self.has_unsaved() && !self.error
            && self.selected.is_none() && self.jobs.is_none() && self.legacy.is_none()
            && self.sources.is_none() && self.templates.is_none() && self.pending_brief.is_none()
            && self.versions.is_none()
    }

    fn set_library_options(&mut self, options: Options, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let Some((input, _)) = &self.search else { return };
        if input.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()) { return; }
        self.library_transition = None;
        self.library_return = None;
        self.search_timer = None;
        self.query = input.read(cx).value().to_string();
        self.library_options = options;
        self.next = None;
        self.rows.clear();
        self.query_ready = false;
        self.request(Request::Library(None), cx);
    }
}

impl OrdinaryStartupView {
    fn can_refresh_library(&self) -> bool {
        self.section == super::super::Section::Work && !self.closing && !self.opening
            && Arc::ptr_eq(&self.saved.profile, &self.work.profile)
            && self.work.query_ready && self.work.transfer_allowed()
            && !self.work.library_transfer_open()
            && self.work.library_transition.is_none()
    }
}
