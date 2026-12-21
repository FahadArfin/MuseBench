const DETAILS_PAGE: usize = 8;

fn saved_detail_label(section: &str) -> &'static str {
    match section {
        "summary" => "Summary records",
        "activity" => "Activity records",
        "review" => "Review records",
        "session" | "executions" | "executions_flagged" => "Receipts",
        "queue" => "Queued items",
        _ => "Runs",
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_detail_section_labels_cover_new_and_existing_pages() {
    assert_eq!(saved_detail_label("summary"), "Summary records");
    assert_eq!(saved_detail_label("activity"), "Activity records");
    assert_eq!(saved_detail_label("review"), "Review records");
    assert_eq!(saved_detail_label("executions_flagged"), "Receipts");
    assert_eq!(saved_detail_label("queue"), "Queued items");
    assert_eq!(saved_detail_label("runtime"), "Runs");
}

#[derive(Deserialize)]
struct TaskDetailsPage {
    project: String,
    task: String,
    updated: String,
    section: String,
    facts: Vec<String>,
    records: Vec<String>,
    total: usize,
    start: usize,
    revision: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct TaskDetailsTextPage {
    project: String, task: String, updated: String, field: String,
    criterion_index: Option<usize>, revision: String, state: String,
    offset: usize, text: Option<String>, next_offset: Option<usize>, total_bytes: Option<usize>,
    criteria_count: Option<usize>,
}
impl TaskDetailsTextPage {
    fn matches_request(&self, project:&str, task:&str, updated:&str, field:&str,
        criterion:Option<usize>, offset:usize, expected:Option<&str>) -> bool {
        if self.project != project || self.task != task || self.updated != updated
            || self.field != field || self.criterion_index != criterion || self.offset != offset
            || self.criteria_count.is_some_and(|n| n > 20)
            || self.revision.len() != 64 || !self.revision.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || expected.is_some_and(|r| r != self.revision) { return false; }
        match self.state.as_str() {
            "available" => match (&self.text,self.total_bytes) {
                (Some(text),Some(total)) if text.len() <= 4096 && offset <= total => {
                    let Some(end)=offset.checked_add(text.len()) else { return false; };
                    end <= total && self.next_offset == (end < total).then_some(end)
                        && (end == total || !text.is_empty())
                }
                _ => false,
            },
            "missing" | "reference" | "oversized" | "invalid" =>
                self.text.is_none() && self.total_bytes.is_none() && self.next_offset.is_none(),
            _ => false,
        }
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_text_reveal_rejects_wrong_owner_revision_and_invalid_offsets() {
    let raw=serde_json::json!({"project":"p","task":"t","updated":"u","field":"criterion",
        "criterionIndex":0,"revision":"a".repeat(64),"state":"available","offset":0,
        "text":"é","nextOffset":2,"totalBytes":4,"criteriaCount":2});
    let page:TaskDetailsTextPage=serde_json::from_value(raw.clone()).unwrap();
    assert!(page.matches_request("p","t","u","criterion",Some(0),0,None));
    assert!(!page.matches_request("p","other","u","criterion",Some(0),0,None));
    assert!(!page.matches_request("p","t","u","criterion",Some(1),0,None));
    assert!(!page.matches_request("p","t","u","criterion",Some(0),0,Some(&"b".repeat(64))));
    assert_eq!(display_saved_task_text("a\n\u{202e}b\u{1}"),"a\n\\u{202e}b\\u{0001}");
    let mut invalid=raw;invalid["nextOffset"]=serde_json::json!(1);
    let page:TaskDetailsTextPage=serde_json::from_value(invalid).unwrap();
    assert!(!page.matches_request("p","t","u","criterion",Some(0),0,None));
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_text_navigation_retains_exact_page_offsets_and_revision() {
    let page=|offset, text:&str, next| TaskDetailsTextPage {
        project:"p".into(),task:"t".into(),updated:"u".into(),field:"plan".into(),
        criterion_index:None,revision:"a".repeat(64),state:"available".into(),
        offset,text:Some(text.into()),next_offset:next,total_bytes:Some(6),criteria_count:None,
    };
    let mut reveal=TaskDetailsReveal {field:"plan",criterion:None,pending:false,
        page:Some(page(0,"é",Some(2))),offsets:vec![0]};
    assert!(reveal.adjacent_offsets(false).is_none());
    assert_eq!(reveal.adjacent_offsets(true),Some(vec![0,2]));
    reveal.offsets=vec![0,2];reveal.page=Some(page(2,"😀",None));
    assert_eq!(reveal.adjacent_offsets(false),Some(vec![0]));
    assert!(reveal.adjacent_offsets(true).is_none());
    assert!(!reveal.page.as_ref().unwrap().matches_request("p","t","u","plan",None,2,Some(&"b".repeat(64))));
    reveal.pending=true;assert!(reveal.adjacent_offsets(false).is_none());
    reveal.pending=false;reveal.offsets=vec![0,1];assert!(reveal.adjacent_offsets(false).is_none());
}
fn display_saved_task_text(text:&str) -> String {
    let mut out=String::with_capacity(text.len());
    for c in text.chars() {
        if (c.is_control() && !matches!(c,'\n'|'\t'))
            || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            out.push_str(&format!("\\u{{{:04x}}}",c as u32));
        } else { out.push(c); }
    }
    out
}
struct TaskDetailsReveal {
    field: &'static str, criterion: Option<usize>, pending: bool, page: Option<TaskDetailsTextPage>,
    offsets: Vec<usize>,
}
impl TaskDetailsReveal {
    fn adjacent_offsets(&self, forward:bool) -> Option<Vec<usize>> {
        let page=self.page.as_ref()?;
        if self.pending || page.state != "available" || self.offsets.first()!=Some(&0)
            || self.offsets.last()!=Some(&page.offset) || self.offsets.len()>64 {return None;}
        let mut offsets=self.offsets.clone();
        if forward {
            let next=page.next_offset?;
            if next<=page.offset || offsets.len()>=64 {return None;}
            offsets.push(next);
        } else {
            if offsets.len()<2 {return None;}
            offsets.pop();
        }
        Some(offsets)
    }
}
struct TaskDetails {
    window: String,
    index: usize,
    section: &'static str,
    pending: bool,
    page: Option<TaskDetailsPage>,
    reveal_serial: u64,
    reveal: Option<TaskDetailsReveal>,
}

impl OrdinaryStartupView {
    fn read_saved_details(
        &mut self, generation: u64, index: usize, section: &'static str,
        start: usize, expected: Option<String>, cx: &mut Context<Self>,
    ) {
        if self.closing || self.section != Section::Overview || self.overview.generation != generation {
            return;
        }
        let Some(entry) = self.overview.page.as_ref().and_then(|p| p.items.get(index)) else { return };
        let row = entry.row.clone();
        if row.project_id != self.overview.project { return; }
        let window = self.saved.generation.clone();
        self.overview.details_serial = self.overview.details_serial.wrapping_add(1);
        let serial = self.overview.details_serial;
        self.overview.details = Some(TaskDetails {
            window: window.clone(), index, section, pending: true, page: None, reveal_serial: 0, reveal: None,
        });
        let profile = self.saved.profile.clone();
        let job = cx.background_executor().spawn(async move {
            OrdinaryWorker::read_saved_task_details(
                profile, &row.project_id, &row.id, &row.updated_at, section, start, expected.as_deref(),
                Instant::now() + Duration::from_secs(6),
            ).ok().flatten().and_then(|v| serde_json::from_value::<TaskDetailsPage>(v).ok())
                .filter(|p| p.project == row.project_id && p.task == row.id && p.updated == row.updated_at
                    && p.section == section && p.start == start && p.total <= 100020
                    && start <= p.total && p.records.len() == (p.total - start).min(DETAILS_PAGE)
                    && expected.as_ref().is_none_or(|rev| rev == &p.revision))
        });
        cx.spawn(async move |view, cx| {
            let page = job.await;
            let _ = view.update(cx, |v, cx| {
                if v.closing || v.section != Section::Overview || v.saved.generation != window
                    || v.overview.generation != generation || v.overview.details_serial != serial {
                    return;
                }
                if let Some(details) = &mut v.overview.details {
                    details.page = page;
                    details.pending = false;
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    fn reveal_saved_task_text(&mut self, generation:u64, details_serial:u64,
        field:&'static str, criterion:Option<usize>, offsets:Vec<usize>, expected:Option<String>,
        cx:&mut Context<Self>) {
        if self.closing || self.section != Section::Overview || self.overview.generation != generation
            || self.overview.details_serial != details_serial { return; }
        let Some(details)=self.overview.details.as_mut().filter(|d|!d.pending) else { return; };
        let Some(page)=details.page.as_ref() else { return; };
        let Some(&offset)=offsets.last() else {return;};
        if let Some(revision)=expected.as_deref() {
            let Some(current)=details.reveal.as_ref().filter(|r|r.field==field && r.criterion==criterion) else {return;};
            if current.page.as_ref().is_none_or(|p|p.revision!=revision)
                || ![current.adjacent_offsets(false),current.adjacent_offsets(true)].into_iter().any(|v|v.as_ref()==Some(&offsets)) {return;}
        } else if offsets.as_slice()!=[0] {return;}
        let (project,task,updated)=(page.project.clone(),page.task.clone(),page.updated.clone());
        details.reveal_serial=details.reveal_serial.wrapping_add(1);
        let serial=details.reveal_serial;
        details.reveal=Some(TaskDetailsReveal { field, criterion, pending:true, page:None, offsets });
        let window=self.saved.generation.clone();
        let profile=self.saved.profile.clone();
        let job=cx.background_executor().spawn(async move {
            OrdinaryWorker::read_saved_task_text(profile,&project,&task,&updated,field,criterion,offset,
                expected.as_deref(),Instant::now()+Duration::from_secs(6)).ok().flatten()
                .and_then(|v|serde_json::from_value::<TaskDetailsTextPage>(v).ok())
                .filter(|p|p.matches_request(&project,&task,&updated,field,criterion,offset,expected.as_deref()))
        });
        cx.spawn(async move |view,cx| {
            let page=job.await;
            let _=view.update(cx,|v,cx| {
                if v.closing || v.section!=Section::Overview || v.saved.generation!=window
                    || v.overview.generation!=generation || v.overview.details_serial!=details_serial {return;}
                let Some(details)=v.overview.details.as_mut().filter(|d|d.reveal_serial==serial) else {return;};
                if let Some(reveal)=details.reveal.as_mut() {reveal.page=page;reveal.pending=false;cx.notify();}
            });
        }).detach();
        cx.notify();
    }

    fn render_saved_details(&self, details: &TaskDetails, cx: &mut Context<Self>) -> impl IntoElement {
        let generation = self.overview.generation;
        let serial = self.overview.details_serial;
        let index = details.index;
        let section = details.section;
        let busy = self.busy() || details.pending;
        let mut controls = div().flex().flex_wrap().gap_2();
        for (id, label, target) in [
            ("ordinary.details.summary", "Summary", "summary"),
            ("ordinary.details.activity", "Activity", "activity"),
            ("ordinary.details.review", "Review", "review"),
            ("ordinary.details.runtime", "Saved runtime", "runtime"),
            ("ordinary.details.session", "Session & receipts", "session"),
            ("ordinary.details.executions", "All saved execution receipts", "executions"),
            ("ordinary.details.executions.flagged", "Failed or unconfirmed receipts", "executions_flagged"),
            ("ordinary.details.queue", "Saved queue", "queue"),
        ] {
            controls = controls.child(Button::new(id).label(label)
                .on_activate(busy || section == target, cx.listener(move |v, _, _, cx| {
                    if v.overview.details_serial == serial {
                        v.read_saved_details(generation, index, target, 0, None, cx);
                    }
                })));
        }
        controls = controls.child(Button::new("ordinary.details.refresh").label("Refresh details")
            .on_activate(busy, cx.listener(move |v, _, _, cx| {
                if v.overview.details_serial == serial {
                    v.read_saved_details(generation, index, section, 0, None, cx);
                }
            })))
            .child(Button::new("ordinary.details.close").label("Close details")
                .on_activate(false, cx.listener(move |v, _, _, cx| {
                    if v.overview.generation == generation && v.overview.details_serial == serial {
                        v.overview.details = None;
                        v.overview.details_serial = serial.wrapping_add(1);
                        cx.notify();
                    }
                })));
        let mut panel = div().id("ordinary.overview.task-details").role(Role::Group)
            .aria_label("Saved chat details").flex_shrink_0().flex().flex_col().gap_2().p_3()
            .child(controls)
            .child(if details.reveal.is_some() { "Only the requested saved field is shown below. Current connection, permissions and shell access are unverified." } else { "This view shows saved metadata; saved request, plan and criteria remain hidden until you reveal one. Current connection, permissions and shell access are unverified." });
        let Some(page) = &details.page else {
            return panel.child(if details.pending { "Loading saved details…" } else {
                "Refresh the overview and reopen this chat’s details. If they remain unavailable, the record may exceed the size limit or require a newer reader."
            });
        };
        for fact in &page.facts {
            panel = panel.child(div().flex_shrink_0().child(fact.clone()));
        }
        if section == "summary" {
            let mut actions=div().flex().flex_wrap().gap_2();
            for (field,label,criterion) in [("request","Reveal saved request",None),
                ("plan","Reveal saved plan",None),("criterion","Reveal saved criteria",Some(0))] {
                actions=actions.child(Button::new(format!("ordinary.details.reveal.{field}")).label(label)
                    .on_activate(busy,cx.listener(move |v,_,_,cx| {
                        v.reveal_saved_task_text(generation,serial,field,criterion,vec![0],None,cx);
                    })));
            }
            if details.reveal.is_some() {
                actions=actions.child(Button::new("ordinary.details.reveal.hide").label("Hide revealed text")
                    .on_activate(false,cx.listener(move |v,_,_,cx| {
                        if v.overview.generation==generation && v.overview.details_serial==serial {
                            if let Some(d)=v.overview.details.as_mut() {d.reveal=None;d.reveal_serial=d.reveal_serial.wrapping_add(1);}
                            cx.notify();
                        }
                    })));
            }
            panel=panel.child(actions);
            if let Some(reveal)=&details.reveal {
                if reveal.pending { panel=panel.child("Reading selected saved text…"); }
                else if let Some(text)=&reveal.page {
                    let label=match reveal.field {"request"=>"Saved request","plan"=>"Saved plan",_=>"Saved criterion"};
                    panel=panel.child(format!("{label}{}",reveal.criterion.map(|i|format!(" {}",i+1)).unwrap_or_default()));
                    panel=panel.child(match text.state.as_str() {
                        "available"=>display_saved_task_text(text.text.as_deref().unwrap_or_default()),
                        "missing"=>"No saved text for this field.".into(),
                        "reference"=>"This saved field is a content reference and cannot be revealed here.".into(),
                        "oversized"=>"This saved field exceeds the read limit.".into(),
                        _=>"This saved field is unavailable or invalid.".into(),
                    });
                    if let (Some(body),Some(total))=(&text.text,text.total_bytes) {
                        let end=text.offset+body.len();
                        panel=panel.child(if total==0 {"Saved text is empty (0 bytes).".to_owned()}
                            else {format!("Bytes {}–{} of {}",text.offset+1,end,total)});
                    }
                    let reveal_serial=details.reveal_serial;
                    let mut nav=div().flex().flex_wrap().gap_2();
                    for (forward,id,label) in [(false,"ordinary.details.reveal.previous","Previous text part"),
                        (true,"ordinary.details.reveal.next","Next text part")] {
                        if let Some(offsets)=reveal.adjacent_offsets(forward) {
                            let revision=text.revision.clone();let field=reveal.field;let criterion=reveal.criterion;
                            nav=nav.child(Button::new(id).label(label)
                                .on_activate(busy,cx.listener(move |v,_,_,cx| {
                                    if v.overview.details.as_ref().is_some_and(|d|d.reveal_serial==reveal_serial) {
                                        v.reveal_saved_task_text(generation,serial,field,criterion,offsets.clone(),Some(revision.clone()),cx);
                                    }
                                })));
                        }
                    }
                    if let (Some(index),Some(count))=(reveal.criterion,text.criteria_count) {
                        for (name,label,next,disabled) in [("prev","Previous criterion",index.saturating_sub(1),index==0),
                            ("next","Next criterion",index.saturating_add(1),index+1>=count)] {
                            nav=nav.child(Button::new(format!("ordinary.details.criterion.{name}")).label(label)
                                .on_activate(busy||disabled,cx.listener(move |v,_,_,cx| {
                                    if v.overview.details.as_ref().is_some_and(|d|d.reveal_serial==reveal_serial) {
                                        v.reveal_saved_task_text(generation,serial,"criterion",Some(next),vec![0],None,cx);
                                    }
                                })));
                        }
                    }
                    panel=panel.child(nav);
                } else { panel=panel.child("Saved text changed or could not be verified. Refresh details to try again."); }
            }
        }
        let receipts = matches!(section, "session" | "executions" | "executions_flagged");
        if page.total == 0 {
            return panel.child(if section == "executions_flagged" { "No receipts with these explicit states." } else if receipts { "No matching receipts recorded." } else if section == "queue" { "No queue items available in this saved record." } else if matches!(section, "summary" | "activity" | "review") { "No saved metadata records available in this section." } else { "No saved runs recorded." });
        }
        let end = page.start + page.records.len();
        let label = saved_detail_label(section);
        let mut pager = div().flex().flex_wrap().gap_2()
            .child(format!("{label}  {}–{end} of {}", page.start + 1, page.total));
        if page.total > DETAILS_PAGE {
            for (id, text, offset, disabled) in [
                ("ordinary.details.prev", "Previous", page.start.saturating_sub(DETAILS_PAGE), page.start == 0),
                ("ordinary.details.next", "Next", end, end == page.total),
            ] {
                let revision = page.revision.clone();
                pager = pager.child(Button::new(id).label(format!("{text} {label}"))
                    .on_activate(busy || disabled, cx.listener(move |v, _, _, cx| {
                        if v.overview.details_serial == serial {
                            v.read_saved_details(generation, index, section, offset, Some(revision.clone()), cx);
                        }
                    })));
            }
        }
        panel = panel.child(pager);
        if section == "session" {
            panel = panel.child("Newest first within each type. Execution history includes up to 20 recent receipts.");
        }
        for record in &page.records {
            panel = panel.child(div().flex_shrink_0().child(record.clone()));
        }
        panel
    }
}
