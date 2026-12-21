use super::*;
use crate::platform_runtime::{
    chosen::{Choice, Chooser, OpenChoice},
    FileGrantCapability, Pending, PlatformRuntime,
};
use musebench_platform::services::{FileFilter, FilePurpose, PlatformError};
use std::fs::File;

#[path = "ordinary_startup_connected_prompt_text.rs"]
mod text;

enum AnswerText {}
impl OpenChoice for AnswerText {
    type Target = File;
    const PURPOSE: FilePurpose = FilePurpose::ProjectContext;
    const OWNER: &'static str = "ordinary-question-text";
    fn filters() -> Vec<FileFilter> {
        vec![FileFilter {
            name: "Local UTF-8 text or Markdown (up to 8,000 bytes)".into(),
            extensions: vec!["txt".into(), "md".into()],
        }]
    }
    fn consume(
        runtime: &PlatformRuntime,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        runtime.consume_project_context(grant)
    }
}

pub(super) struct Import {
    index: usize,
    editor: EntityId,
    original: String,
    preview: Option<Result<String, &'static str>>,
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn reviewing_question_text(&self) -> bool {
        self.section == Section::Code
            && self
                .local_cli
                .live
                .prompts
                .form
                .as_ref()
                .is_some_and(|form| {
                    form.import.is_some() || form.questions.iter().any(|q| q.free_text)
                })
    }

    fn answer_import_current(&self, slot: &Arc<Import>, cx: &App) -> bool {
        let cli = &self.local_cli;
        let live = &cli.live;
        let Some(form) = &live.prompts.form else {
            return false;
        };
        let target = &form.target;
        !self.closing
            && !self.opening
            && !self.navigation.writing
            && self.section == Section::Code
            && self.selected == self.saved.sidebar.active
            && self.selected == cli.owner
            && self.selected.as_ref().is_some_and(|s| {
                s.project_id == target.project() && s.task_id.as_deref() == Some(target.task())
            })
            && !cli.uncertain
            && !live.close_requested
            && live.stopped.is_none()
            && live
                .owners
                .as_ref()
                .is_some_and(|owner| owner.can_respond(target))
            && live.prompts.available(target)
            && form.confirm.is_none()
            && !form.collapsed
            && form
                .import
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, slot))
            && form.questions.get(slot.index).is_some_and(|q| {
                q.free_text
                    && q.input.entity_id() == slot.editor
                    && q.input.read(cx).value().as_ref() == slot.original.as_str()
            })
    }

    pub(super) fn choose_answer_text(
        &mut self,
        index: usize,
        editor: EntityId,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cli = &mut self.local_cli;
        if cli.running
            || !w.is_window_active()
            || crate::ordinary_startup_view::native_composition()
            || cli.live.prompts.composing(w, cx)
        {
            return;
        }
        let Some(form) = &mut cli.live.prompts.form else {
            return;
        };
        let Some(field) = form.questions.get(index) else {
            return;
        };
        if form.import.is_some() || !field.free_text || field.input.entity_id() != editor {
            return;
        }
        let original = field.input.read(cx).value();
        if original.encode_utf16().take(500).count() >= 500 {
            return;
        }
        let slot = Arc::new(Import {
            index,
            editor,
            original: original.to_string(),
            preview: None,
        });
        form.import = Some(slot.clone());
        if !self.answer_import_current(&slot, cx) {
            self.clear_answer_import(&slot, cx);
            return;
        }
        let Ok(mut chooser) = Chooser::<AnswerText>::open(w, cx) else {
            self.clear_answer_import(&slot, cx);
            self.local_cli.notice = "The text chooser could not open.".into();
            return;
        };
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let mut preview = None;
            loop {
                let step = this.update_in(cx, |v, w, cx| {
                    chooser.poll(v.answer_import_current(&slot, cx), w, cx)
                });
                match step {
                    Ok(Choice::Selected(file, grant)) => {
                        let content = cx
                            .background_executor()
                            .spawn(async move { OrdinaryProfile::read_project_context(file) })
                            .await;
                        if grant.is_current() {
                            preview = Some(
                                content
                                    .map_err(|_| "Choose a readable UTF-8 .txt or .md file of at most 8,000 bytes and 2,000 UTF-16 units. The combined answer must fit 500 UTF-16 units.")
                                    .and_then(|value| text::combine(&slot.original, &value)),
                            );
                        }
                        chooser.finish();
                    }
                    Ok(Choice::Cancelled) if chooser.failed() => {
                        preview = Some(Err("The selected file is unavailable."))
                    }
                    Ok(Choice::Pending | Choice::Cancelled) => {}
                    Ok(Choice::Closed) | Err(_) => break,
                }
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
            }
            let _ = this.update(cx, |v, cx| {
                if preview.is_none() || !v.answer_import_current(&slot, cx) {
                    v.clear_answer_import(&slot, cx);
                    return;
                }
                if let Some(form) = &mut v.local_cli.live.prompts.form {
                    form.import = Some(Arc::new(Import {
                        index,
                        editor,
                        original: slot.original.clone(),
                        preview,
                    }));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn clear_answer_import(&mut self, slot: &Arc<Import>, cx: &mut Context<Self>) {
        if let Some(form) = &mut self.local_cli.live.prompts.form {
            if form
                .import
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, slot))
            {
                form.import = None;
                cx.notify();
            }
        }
    }

    pub(super) fn answer_import_panel(
        &self,
        mut panel: Stateful<Div>,
        slot: &Arc<Import>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let current = self.answer_import_current(slot, cx);
        if let Some(Ok(value)) = slot.preview.as_ref().filter(|_| current) {
            let accept = slot.clone();
            panel = panel.child(format!("Question {} · Answer preview · {} / 500",slot.index + 1,value.encode_utf16().count()))
                .child(value.clone())
                .child("Check the complete answer for private information. Use this preview to insert its text into the answer. The selected file, filename and path stay local. Review and confirm the answers separately to send their text to Muse.")
                .child(Button::new("pending.answer.import.accept").label("Use this answer text")
                    .on_activate(self.local_cli.running, cx.listener(move |v,_,w,cx| {
                        if v.local_cli.running || !w.is_window_active() || !v.answer_import_current(&accept,cx)
                            || crate::ordinary_startup_view::native_composition() || v.local_cli.live.prompts.composing(w,cx) {return;}
                        let Some(Ok(value)) = &accept.preview else {return};
                        let Some(form) = &mut v.local_cli.live.prompts.form else {return};
                        form.questions[accept.index].input.update(cx, |i,cx| {
                            i.set_value(value.clone(),w,cx);
                            i.focus_handle(cx).focus(w,cx);
                        });
                        v.clear_answer_import(&accept,cx);
                    })));
        } else {
            panel = panel.child(if !current {
                "The question changed. Discard this preview."
            } else if let Some(Err(reason)) = &slot.preview {
                *reason
            } else {
                "Reading answer text…"
            });
        }
        let cancel = slot.clone();
        panel.child(
            Button::new("pending.answer.import.cancel")
                .label("Return without inserting")
                .on_activate(
                    false,
                    cx.listener(move |v, _, _, cx| v.clear_answer_import(&cancel, cx)),
                ),
        )
    }
}
