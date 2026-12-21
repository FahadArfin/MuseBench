use gpui_kit::component::input::{Input, InputState};
use musebench_platform::ordinary_profile::{DraftFileRow, PrimaryFilePage};

struct FilesUi {
    query: Entity<InputState>,
    page: Option<Arc<PrimaryFilePage>>,
    page_query: String,
}
impl OrdinaryStartupView {
    fn primary_file_controls(&self, mut out: Div, disabled: bool, cx: &mut Context<Self>) -> Div {
        let Some(editor) = &self.local_cli.live.primary.editor else {
            return out;
        };
        let disabled = disabled || editor.input.read(cx).value().as_ref() != editor.saved.text();
        let Ok(selected) = editor.saved.selected_files() else {
            return out;
        };
        for (index, row) in selected.iter().enumerate() {
            let row = row.clone();
            out = out.child(
                Button::new(SharedString::from(format!(
                    "ordinary.primary.file.remove.{index}"
                )))
                .label(format!("Remove {} from follow-up", row.path))
                .on_activate(
                    disabled,
                    cx.listener(move |v, _, w, cx| {
                        v.change_primary_file(PrimaryFileChange::Remove(index, row.clone()), w, cx);
                    }),
                ),
            );
        }
        if selected.len() >= 8 {
            return out;
        }
        let Some(ui) = &editor.files else {
            return out.child(
                Button::new("ordinary.primary.file.open")
                    .label("Choose project context files")
                    .on_activate(
                        disabled,
                        cx.listener(|v, _, w, cx| v.browse_primary_files(0, w, cx)),
                    ),
            );
        };
        out = out
            .child(Input::new(&ui.query).aria_label("Find project context files"))
            .child(
                Button::new("ordinary.primary.file.search")
                    .label("Search project files")
                    .on_activate(
                        disabled,
                        cx.listener(|v, _, w, cx| v.browse_primary_files(0, w, cx)),
                    ),
            )
            .child(
                Button::new("ordinary.primary.file.close")
                    .label("Close project file list")
                    .on_activate(
                        disabled,
                        cx.listener(|v, _, _, cx| {
                            if let Some(e) = &mut v.local_cli.live.primary.editor {
                                e.files = None;
                            }
                            cx.notify();
                        }),
                    ),
            );
        if let Some(page) = ui.page.as_ref().filter(|_| ui.query.read(cx).value().as_ref() == ui.page_query.as_str()) {
            if page.rows().is_empty() {
                out = out.child("No matching project files.");
            }
            for (i, row) in page.rows().iter().enumerate() {
                let held = page.clone();
                out = out.child(
                    Button::new(SharedString::from(format!("ordinary.primary.file.add.{i}")))
                        .label(format!("Attach {}", row.path))
                        .on_activate(
                            disabled,
                            cx.listener(move |v, _, w, cx| {
                                v.change_primary_file(
                                    PrimaryFileChange::Attach(held.clone(), i),
                                    w,
                                    cx,
                                );
                            }),
                        ),
                );
            }
            if page.offset > 0 {
                let offset = page.offset.saturating_sub(16);
                out = out.child(
                    Button::new("ordinary.primary.file.prev")
                        .label("Previous project files")
                        .on_activate(
                            disabled,
                            cx.listener(move |v, _, w, cx| v.browse_primary_files(offset, w, cx)),
                        ),
                );
            }
            if page.has_more {
                let offset = page.offset + 16;
                out = out.child(
                    Button::new("ordinary.primary.file.next")
                        .label("More project files")
                        .on_activate(
                            disabled,
                            cx.listener(move |v, _, w, cx| v.browse_primary_files(offset, w, cx)),
                        ),
                );
            }
        }
        out
    }
    fn browse_primary_files(&mut self, offset: usize, w: &mut Window, cx: &mut Context<Self>) {
        let Some((owner, review, attempt)) = self.primary_media_owner(w, cx) else {
            return;
        };
        let Some(editor) = self.local_cli.live.primary.editor.as_mut() else {
            return;
        };
        let ui = editor.files.get_or_insert_with(|| FilesUi {
            query: cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("File name")
                    .validate(|s, _| s.encode_utf16().count() <= 200)
            }),
            page: None,
            page_query: String::new(),
        });
        let query = ui.query.read(cx).value().to_string();
        let query_id = ui.query.entity_id();
        let requested_query = query.clone();
        let expected_review = review.clone();
        self.local_cli.running = true;
        let until = Instant::now() + Duration::from_secs(12);
        let job = cx.background_executor().spawn(async move {
            let session = owner.saved_until(until)?;
            session.primary_file_page(
                &owner.peer,
                &review,
                &query,
                offset,
                until,
            )
        });
        cx.spawn(async move|this,cx|{let result=job.await;let _=this.update(cx,|v,cx|{
            let Some(cli)=v.connection_runtime_mut(attempt)else{return;};
            cli.running=false;
            if !cli.live.primary.editor.as_ref().is_some_and(|e| Arc::ptr_eq(&expected_review, &e.saved)) {
                cli.notice="The file list belongs to an earlier follow-up. Search again.".into();
                cx.notify();
                return;
            }
            if let Some(ui)=cli.live.primary.editor.as_mut().and_then(|e|e.files.as_mut()){
                if ui.query.entity_id()!=query_id { cx.notify(); return; }
                if ui.query.read(cx).value().as_ref()!=requested_query.as_str() {
                    ui.page=None;
                    cli.notice="The search text changed. Search project files again.".into();
                    cx.notify();
                    return;
                }
                match result{Ok(page)=>{ui.page=Some(Arc::new(page));ui.page_query=requested_query;cli.notice.clear();},Err(_)=>{ui.page=None;cli.notice="The selected project’s current source files could not be verified.".into();}}
            }
            cx.notify();
        });}).detach();
        cx.notify();
    }
    fn change_primary_file(
        &mut self,
        change: PrimaryFileChange,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((owner, review, attempt)) = self.primary_media_owner(w, cx) else {
            return;
        };
        let expected_review = review.clone();
        self.local_cli.running = true;
        let until = Instant::now() + Duration::from_secs(20);
        let job = cx.background_executor().spawn(async move {
            let mut session = owner.saved_until(until)?;
            match change {
                PrimaryFileChange::Attach(page, index) => {
                    session.attach_primary_file(&owner.peer, &page, index, until)
                }
                PrimaryFileChange::Remove(index, row) => {
                    session.remove_primary_file(&owner.peer, &review, index, &row, until)
                }
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                let Some(cli) = v.connection_runtime_mut(attempt) else {
                    return;
                };
                cli.running = false;
                if !cli.live.primary.editor.as_ref().is_some_and(|e| Arc::ptr_eq(&expected_review, &e.saved)) {
                    if matches!(&result, Err(ColdComposerError::Unknown)) {
                        cli.live.primary.uncertain = true;
                        cli.notice = "The earlier file change could not be confirmed. Reopen the chat to check its context files.".into();
                    } else {
                        cli.notice = "The file change belongs to an earlier follow-up. Reopen it to check its context files.".into();
                    }
                    cx.notify();
                    return;
                }
                if let Some(e) = &mut cli.live.primary.editor {
                    e.files = None;
                }
                match result {
                    Ok(next) => {
                        if let Some(e) = &mut cli.live.primary.editor {
                            e.saved = Arc::new(next);
                        }
                        cli.notice = "Saved project context files updated.".into();
                    }
                    Err(ColdComposerError::Unknown) => {
                        cli.live.primary.uncertain = true;
                        cli.notice =
                            "The file change could not be confirmed. Reopen the chat.".into();
                    }
                    Err(_) => cli.notice =
                        "The reviewed project file or draft changed. Read the project files again."
                            .into(),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
enum PrimaryFileChange {
    Attach(Arc<PrimaryFilePage>, usize),
    Remove(usize, DraftFileRow),
}
