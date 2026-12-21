#[path = "ordinary_output_locations.rs"]
mod output_locations;
include!("ordinary_output_source_review.rs");

use musebench_platform::ordinary_profile::{SavedCheckOutputs, SavedOutputEntry, SavedOutputPage};

// Make retained and received lengths visible before opening an output.
fn output_index_label(entry: &SavedOutputEntry) -> String {
    format!("{} · {} · up to {} available / {} received UTF-16 units{}{}",
        entry.label, entry.status, entry.length, entry.received,
        if entry.capture_truncated { " · capture truncated" } else { "" },
        if entry.source_truncated { " · source truncated" } else { "" })
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn output_index_discloses_lengths_and_both_truncation_flags() {
    let entry = SavedOutputEntry { id: "id".into(), label: "Check".into(), status: "complete".into(),
        received: 30, length: 12, capture_truncated: true, source_truncated: true };
    assert_eq!(output_index_label(&entry), "Check · complete · up to 12 available / 30 received UTF-16 units · capture truncated · source truncated");
}

const SESSION_EVIDENCE_LIMIT: usize = 5;
fn session_evidence_window(total: usize) -> (usize, usize) {
    let shown=total.min(SESSION_EVIDENCE_LIMIT);
    (shown,total-shown)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn session_evidence_window_is_bounded_without_hiding_remainder() {
    assert_eq!(session_evidence_window(0),(0,0));
    assert_eq!(session_evidence_window(5),(5,0));
    assert_eq!(session_evidence_window(usize::MAX),(5,usize::MAX-5));
}

// Page-local navigation only: never scan retained text beyond the issued page.
fn output_page_matches(text: &str, query: &str) -> Vec<usize> {
    if query.trim().is_empty() || query.len() > 256 || query.chars().any(char::is_control) { return Vec::new(); }
    let query=query.to_lowercase();
    text.lines().take(12_001).enumerate().filter_map(|(i,line)|
        line.to_lowercase().contains(&query).then_some(i)).collect()
}
fn output_page_line(text: &str, input: &str) -> Option<usize> {
    if input.is_empty() || input.len()>6 || !input.bytes().all(|b|b.is_ascii_digit()) {return None;}
    let line=input.parse::<usize>().ok()?.checked_sub(1)?;
    (line < text.lines().take(12_001).count()).then_some(line)
}
fn output_match_move(selected: Option<usize>, count: usize, previous: bool) -> Option<usize> {
    if count==0{return None;}
    let Some(index)=selected.filter(|n|*n<count) else {return Some(if previous {count-1}else{0});};
    Some(if previous {(index+count-1)%count}else{(index+1)%count})
}

struct OutputView {
    owner: Selection,
    source: Arc<SavedCheckOutputs>,
    page: Option<Arc<SavedOutputPage>>,
    action: Option<(usize, String)>,
    line_review: Option<OutputLineReview>,
    query: String,
    local_query: String,
    local_selected: Option<usize>,
    local_line: Option<usize>,
}

impl OrdinaryStartupView {
    fn load_check_outputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self
            .selected
            .clone()
            .filter(|v| Some(v) == self.saved.sidebar.active.as_ref() && v.task_id.is_some())
        else {
            return;
        };
        if self.busy() {
            return;
        }
        let profile = self.saved.profile.clone();
        let request = owner.clone();
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            SavedCheckOutputs::inspect(
                profile,
                &request.project_id,
                request.task_id.as_deref().unwrap(),
                Instant::now() + Duration::from_secs(15),
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let source = job.await;
            let _ = this.update(cx, |view, cx| {
                view.loading = false;
                if view.selected.as_ref() == Some(&owner)
                    && view.saved.sidebar.active.as_ref() == Some(&owner)
                {
                    view.navigation.setup.outputs = source.ok().map(|source| OutputView {
                        owner,
                        source: Arc::new(source),
                        page: None,
                        action: None,
                        line_review: None,
                        query: String::new(),
                        local_query: String::new(), local_selected: None, local_line: None,
                    });
                    if view.navigation.setup.outputs.is_none() {
                        view.status = "Saved output is unavailable for this chat.".into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn toggle_action_details(
        &mut self,
        source: &Arc<SavedCheckOutputs>,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        if self.busy() { return; }
        let Some(out) = self.navigation.setup.outputs.as_mut().filter(|out| {
            Arc::ptr_eq(&out.source, source)
                && self.selected.as_ref() == Some(&out.owner)
                && self.saved.sidebar.active.as_ref() == Some(&out.owner)
        }) else { return; };
        if out.action.take().is_some_and(|(at, _)| at == index) {
            cx.notify();
            return;
        }
        let source = source.clone();
        let request = source.clone();
        self.loading = true;
        let job = cx.background_executor().spawn(async move { request.action_details(index) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                v.loading = false;
                if let Some(out) = v.navigation.setup.outputs.as_mut().filter(|out| {
                    Arc::ptr_eq(&out.source, &source)
                        && v.selected.as_ref() == Some(&out.owner)
                        && v.saved.sidebar.active.as_ref() == Some(&out.owner)
                }) {
                    match result {
                        Ok(details) => {
                            out.page = None;
                            out.line_review = None;
                            out.action = Some((index, details));
                        }
                        Err(_) => {
                            v.navigation.setup.outputs = None;
                            v.status = "Saved action history changed. Open saved output again.".into();
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn read_check_output(
        &mut self,
        id: String,
        offset: usize,
        find: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() {
            return;
        }
        let Some(view) = self.navigation.setup.outputs.as_ref().filter(|out| {
            self.selected.as_ref() == Some(&out.owner)
                && self.saved.sidebar.active.as_ref() == Some(&out.owner)
        }) else {
            return;
        };
        let query = if find {
            if self
                .navigation
                .output_query
                .update(cx, |s, cx| s.marked_text_range(window, cx).is_some())
            {
                return;
            }
            self.navigation.output_query.read(cx).value().to_string()
        } else {
            String::new()
        };
        let source = view.source.clone();
        let requested = source.clone();
        let search = query.clone();
        self.loading = true;
        let job = cx.background_executor().spawn(async move {
            requested.read(
                &id,
                offset,
                &search,
                Instant::now() + Duration::from_secs(15),
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                v.loading = false;
                if let Some(out) = v.navigation.setup.outputs.as_mut().filter(|out| {
                    Arc::ptr_eq(&out.source, &source)
                        && v.selected.as_ref() == Some(&out.owner)
                        && v.saved.sidebar.active.as_ref() == Some(&out.owner)
                }) {
                    match result {
                        Ok(page) => {
                            out.action = None;
                            out.page = Some(Arc::new(page));
                            out.line_review = None;
                            out.query = query;
                            out.local_query.clear(); out.local_selected=None; out.local_line=None;
                        }
                        Err(_) => {
                            v.navigation.setup.outputs = None;
                            v.status =
                                "The saved output changed. Open it again to read the current copy."
                                    .into();
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    // Index only evidence already issued for this active chat. Opening an entry
    // uses the existing bounded output reader; it grants no command authority.
    pub(super) fn session_evidence_index(&self, mut area: Stateful<Div>, disabled: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        if self.section != Section::Code || self.closing {return area;}
        let Some(owner) = self.selected.as_ref().filter(|s| Some(*s) == self.saved.sidebar.active.as_ref() && s.task_id.is_some()) else {return area;};
        let Some(view) = self.navigation.setup.outputs.as_ref().filter(|v| &v.owner == owner) else {
            let expected=owner.clone();
            return area.child(Button::new("ordinary.session.evidence.outputs.load").label("Load saved command evidence")
                .on_activate(disabled,cx.listener(move|this,_,w,cx| {
                    if this.section==Section::Code && !this.closing && this.selected.as_ref()==Some(&expected) && this.saved.sidebar.active.as_ref()==Some(&expected) {
                        this.show_workspace_checks(true,w,cx);
                    }
                })));
        };
        let source=view.source.clone();
        let expected=owner.clone();
        let items=view.source.items();
        if items.is_empty() { area=area.child("No saved command output in this chat."); }
        let (shown, remaining)=session_evidence_window(items.len());
        for (index, entry) in items.iter().take(shown).enumerate() {
            let id=entry.id.clone(); let owner=expected.clone(); let issued=source.clone();
            area=area.child(Button::new(("ordinary.session.evidence.output",index))
                .label(format!("Saved command output · {} · {}",entry.label,entry.status))
                .on_activate(disabled || entry.status=="expired",cx.listener(move|this,_,w,cx| {
                    if this.section!=Section::Code || this.closing || this.selected.as_ref()!=Some(&owner) || this.saved.sidebar.active.as_ref()!=Some(&owner)
                        || this.navigation.setup.outputs.as_ref().is_none_or(|v|v.owner!=owner || !Arc::ptr_eq(&v.source,&issued)) {return;}
                    this.read_check_output(id.clone(),0,false,w,cx);
                })));
        }
        if remaining>0 {area=area.child(format!("{remaining} more outputs are available in Saved command output."));}
        area.child("Saved output may be truncated and can contain private information. Open Saved command output to read the selected record.")
    }

    fn saved_check_output_controls(
        &self,
        mut area: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        if self
            .selected
            .as_ref()
            .and_then(|s| s.task_id.as_ref())
            .is_none()
            || self.selected != self.saved.sidebar.active
        {
            return area;
        }
        let Some(view) = self
            .navigation
            .setup
            .outputs
            .as_ref()
            .filter(|out| self.selected.as_ref() == Some(&out.owner))
        else {
            return area.child(
                Button::new("ordinary.saved.outputs.open")
                    .label("Saved command output…")
                    .on_activate(
                        disabled,
                        cx.listener(|v, _, w, cx| v.load_check_outputs(w, cx)),
                    ),
            ).child("Includes recent named action runs for this chat.");
        };
        if view.source.action_history().len() > 0 {
            area = area.child("Recent named actions in this chat · Newest first")
                .child("Saved excerpts may contain private information. Named actions do not count toward validation.");
            for (index, label) in view.source.action_history().enumerate() {
                let source = view.source.clone();
                let opened = view.action.as_ref().filter(|(at, _)| *at == index);
                let verb = if opened.is_some() { "Hide" } else { "Review" };
                area = area.child(
                    Button::new(format!("ordinary.saved.outputs.action.{index}"))
                        .label(format!("{verb} · {label}"))
                        .on_activate(disabled, cx.listener(move |v, _, _, cx| {
                            v.toggle_action_details(&source, index, cx)
                        })),
                );
                if let Some((_, details)) = opened {
                    area = area.child(div().id("ordinary.saved.outputs.action.details")
                        .role(Role::Label).aria_value(details.clone()).child(details.clone()));
                }
            }
            area = area.child("Captured command output");
        }
        if view.source.items().is_empty() {
            area = area.child("No saved command output in this chat.");
        }
        for (i, entry) in view.source.items().iter().enumerate() {
            let id = entry.id.clone();
            area = area.child(
                Button::new(format!("ordinary.saved.outputs.select.{i}"))
                    .label(output_index_label(entry))
                    .on_activate(
                        disabled || entry.status == "expired",
                        cx.listener(move |v, _, w, cx| {
                            v.read_check_output(id.clone(), 0, false, w, cx)
                        }),
                    ),
            );
        }
        if let Some((page, entry)) = view.page.as_ref().and_then(|page| {
            view.source
                .items()
                .iter()
                .find(|entry| entry.id == page.id)
                .map(|entry| (page, entry))
        }) {
            let end = page.offset + page.units.len();
            area = area.child(format!(
                "{} · {}–{} of {}",
                entry.label, page.offset, end, entry.length
            ));
            if entry.length != page.readable_length {
                area = area.child(format!(
                    "The original output reader retained {} readable characters.",
                    page.readable_length
                ));
            }
            if entry.capture_truncated || entry.source_truncated {
                area = area.child("Only part of the original output was retained.");
            }
            area = area.child(div().id("ordinary.saved.outputs.body").role(Role::Label).aria_value(page.display_text.clone()).child(page.display_text.clone())).child(
                Input::new(&self.navigation.output_query).aria_label("Find text in saved output"),
            );
            // The same bounded field supports either page-local search text or a
            // 1-based line number. Neither operation reads another output page.
            let page_query=self.navigation.output_query.read(cx).value().to_string();
            let local_matches=output_page_matches(&page.display_text,&page_query);
            let local_index=if view.local_query==page_query {view.local_selected.filter(|i|*i<local_matches.len())} else {None};
            let source=view.source.clone(); let held_page=page.clone();
            let jump_query=page_query.clone();
            let jump=output_page_line(&page.display_text,&jump_query);
            area=area.child(format!("Loaded page: {} displayed lines · enter a 1-based line number to jump, or text to find within this page.",page.display_text.lines().take(12_001).count()))
                .child(Button::new("ordinary.saved.outputs.line.jump").label("Show line on this page")
                    .on_activate(disabled || jump.is_none(),cx.listener(move|v,_,w,cx|{
                        if v.busy() || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition()
                            || v.navigation.output_query.read(cx).value().as_ref()!=jump_query.as_str(){return;}
                        let Some(out)=v.navigation.setup.outputs.as_mut().filter(|out|Arc::ptr_eq(&out.source,&source)
                            && out.page.as_ref().is_some_and(|p|Arc::ptr_eq(p,&held_page))
                            && v.selected.as_ref()==Some(&out.owner) && v.saved.sidebar.active.as_ref()==Some(&out.owner)) else{return;};
                        out.local_line=jump; out.local_query.clear(); out.local_selected=None; cx.notify();
                    })));
            for (previous,id,label) in [(true,"ordinary.saved.outputs.local.previous","Previous match on page"),(false,"ordinary.saved.outputs.local.next","Next match on page")] {
                let source=view.source.clone(); let held_page=page.clone(); let expected=page_query.clone();
                area=area.child(Button::new(id).label(label).on_activate(disabled || local_matches.is_empty(),cx.listener(move|v,_,w,cx|{
                    if v.busy() || !w.is_visible() || !w.is_window_active() || shortcuts::native_composition()
                        || v.navigation.output_query.read(cx).value().as_ref()!=expected.as_str(){return;}
                    let Some(out)=v.navigation.setup.outputs.as_mut().filter(|out|Arc::ptr_eq(&out.source,&source)
                        && out.page.as_ref().is_some_and(|p|Arc::ptr_eq(p,&held_page))
                        && v.selected.as_ref()==Some(&out.owner) && v.saved.sidebar.active.as_ref()==Some(&out.owner)) else{return;};
                    let matches=output_page_matches(&held_page.display_text,&expected);
                    let selected=if out.local_query==expected {out.local_selected}else{None};
                    out.local_selected=output_match_move(selected,matches.len(),previous);
                    out.local_line=out.local_selected.and_then(|i|matches.get(i).copied());
                    out.local_query=expected.clone(); cx.notify();
                })));
            }
            area=area.child(if page_query.trim().is_empty(){"Enter text to search the loaded page.".to_owned()}
                else if local_matches.is_empty(){"No matching lines on this page.".to_owned()}
                else if let Some(i)=local_index {format!("Page match {} of {} · wraps",i+1,local_matches.len())}
                else {format!("{} matching lines on this page",local_matches.len())});
            if let Some(line)=view.local_line {
                if let Some(text)=page.display_text.lines().nth(line) {
                    area=area.child(div().id("ordinary.saved.outputs.local.line").role(Role::Status)
                        .aria_label(format!("Displayed page line {}",line+1))
                        .child(format!("Page line {}: {}",line+1,text)));
                }
            }
            area = self.output_location_controls(area, view, page, disabled, cx);
            let typed = self.navigation.output_query.read(cx).value().to_string();
            let next_match = if typed == view.query {
                page.found.map_or(0, |at| at + 1)
            } else {
                0
            };
            let id = entry.id.clone();
            area = area.child(
                Button::new("ordinary.saved.outputs.find")
                    .label("Find text")
                    .on_activate(
                        disabled || typed.is_empty(),
                        cx.listener(move |v, _, w, cx| {
                            v.read_check_output(id.clone(), next_match, true, w, cx)
                        }),
                    ),
            );
            if !view.query.is_empty() && typed == view.query {
                area = area.child(page.found.map_or_else(
                    || "No further match.".to_owned(),
                    |at| format!("Match at position {at}."),
                ));
            }
            for (key, label, offset, blocked) in [
                (
                    "previous",
                    "Previous output page",
                    page.offset.saturating_sub(12_000),
                    page.offset == 0,
                ),
                ("next", "Next output page", end, end >= page.readable_length),
            ] {
                let id = entry.id.clone();
                area = area.child(
                    Button::new(format!("ordinary.saved.outputs.{key}"))
                        .label(label)
                        .on_activate(
                            disabled || blocked,
                            cx.listener(move |v, _, w, cx| {
                                v.read_check_output(id.clone(), offset, false, w, cx)
                            }),
                        ),
                );
            }
        }
        area.child(
            Button::new("ordinary.saved.outputs.close")
                .label("Close saved output")
                .on_activate(
                    disabled,
                    cx.listener(|v, _, _, cx| {
                        v.navigation.setup.outputs = None;
                        cx.notify();
                    }),
                ),
        )
    }
}

#[cfg(test)]
mod output_page_navigation_tests {
    use super::*;
    #[::core::prelude::v1::test] fn line_and_search_are_bounded_to_loaded_page() {
        let text="First\nsecond first\nLast";
        assert_eq!(output_page_line(text,"1"),Some(0));
        assert_eq!(output_page_line(text,"3"),Some(2));
        assert_eq!(output_page_line(text,"0"),None);
        assert_eq!(output_page_line(text,"4"),None);
        assert_eq!(output_page_matches(text,"FIRST"),vec![0,1]);
        assert!(output_page_matches(text,"").is_empty());
        assert_eq!(output_match_move(None,2,false),Some(0));
        assert_eq!(output_match_move(Some(0),2,true),Some(1));
        assert_eq!(output_match_move(Some(1),2,false),Some(0));
        assert_eq!(output_match_move(None,0,false),None);
    }
}
