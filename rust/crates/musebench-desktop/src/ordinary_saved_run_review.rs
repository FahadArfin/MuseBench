use gpui_kit::component::{
    input::{Textarea, TextareaState},

};
use musebench_platform::ordinary_profile::ColdComposerError;

const CHECKING_REVIEW: &str = "Verifying the run and current project files…";

struct RunNote {
    target: (String, String, String, View, String),
    comments: Vec<RunComment>,
}

struct RunComment {
    included: bool,
    first: Entity<InputState>,
    last: Entity<InputState>,
    note: Entity<TextareaState>,
}

#[derive(PartialEq, Eq)]
struct NoteValues {
    start: usize,
    end: usize,
    text: String,
}

impl RunComment {
    fn new(line: usize, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let mut number = || {
            cx.new(|cx| {
                let mut field = InputState::new(w, cx)
                    .validate(|s, _| s.len() <= 7 && s.bytes().all(|b| b.is_ascii_digit()));
                field.set_value(line.to_string(), w, cx);
                field
            })
        };
        let first = number();
        let last = number();
        let note = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(2, 6)
                .placeholder("Describe the issue or suggested change")
        });
        Self {
            included: true,
            first,
            last,
            note,
        }
    }

    fn values(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Option<NoteValues> {
        if [&self.first, &self.last]
            .iter()
            .any(|f| f.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()))
            || self
                .note
                .update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
        {
            return None;
        }
        let start = self.first.read(cx).value().parse::<usize>().ok()?;
        let end = self.last.read(cx).value().parse::<usize>().ok()?;
        let text = self.note.read(cx).value().to_string();
        (start > 0
            && end >= start
            && end - start <= 500
            && !text.contains('\0')
            && !text.trim().is_empty()
            && text.encode_utf16().count() <= 4000)
            .then_some(NoteValues { start, end, text })
    }
}

impl RunNote {
    fn selected(
        &self,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Vec<(usize, NoteValues)>> {
        self.comments
            .iter()
            .enumerate()
            .filter(|(_, n)| n.included)
            .map(|(index, n)| Some((index, n.values(w, cx)?)))
            .collect()
    }

    fn matches(&self, request: &Request, token: &str) -> bool {
        let Request::File {
            run,
            revision,
            path,
            view,
            ..
        } = request
        else {
            return false;
        };
        let (r, rev, p, side, hash) = &self.target;
        r == run && rev == revision && p == path && side == view && hash == token
    }
}

enum RunResult {
    Marks(Vec<String>),
    Feedback(Vec<String>),
}

impl OrdinaryStartupView {
    fn run_feedback_controls(
        &self,
        browser: &ChangeBrowser,
        i: usize,
        item: &SavedReportFile,
        view: View,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap_1();
        let Some((run, revision)) = browser.capture.as_ref() else {
            return panel;
        };
        if let Some(reason) = item.review_block {
            return panel.child(reason);
        }
        let Some(token) = item.review_token.as_ref() else {
            return panel.child(
                "This file has no retained review record. Marks and line feedback are unavailable.",
            );
        };
        let Some((first, last)) = item.feedback_lines else {
            return if view == View::Changes && !item.binary {
                panel.child("Choose Before or After to add feedback on retained text.")
            } else {
                panel.child("Line feedback requires a nonempty captured text side.")
            };
        };
        let key = browser.key;
        let version = browser.version;
        let target = (
            run.clone(),
            revision.clone(),
            item.path.clone(),
            view,
            token.clone(),
        );
        let side = if view == View::Before {
            "Before"
        } else {
            "After"
        };
        panel = panel.child(format!(
            "{side} · This page starts at line {first} of {last}."
        ));
        let locked = busy || self.busy();
        let Some(edit) = self.reports.run_note.as_ref() else {
            return panel.child(
                Button::new("ordinary.run.feedback.open")
                    .label("Add line feedback")
                    .on_activate(
                        locked,
                        cx.listener(move |v, _, w, cx| {
                            if v.busy()
                                || v.reports.run_note.is_some()
                                || !v
                                    .current_changes_mut(key)
                                    .is_some_and(|b| b.version == version && b.is_selected(i))
                            {
                                return;
                            }
                            let edit = RunComment::new(first, w, cx);
                            edit.note.read(cx).focus_handle(cx).focus(w, cx);
                            v.reports.run_note = Some(RunNote {
                                target: target.clone(),
                                comments: vec![edit],
                            });
                            cx.notify();
                        }),
                    ),
            );
        };
        let Some(head) = edit.comments.first() else {
            return panel;
        };
        if edit.target != target {
            let (run, _, path, view, _) = &edit.target;
            let side = if *view == View::Before {
                "Before"
            } else {
                "After"
            };
            let field = head.note.clone();
            return panel.child(format!("Feedback is open for {path} · {side} · run {run}. Return there to finish editing."))
                .child(Button::new("ordinary.run.feedback.discard").label("Discard all open comments")
                    .on_activate(locked, cx.listener(move |v, _, _, cx| {
                        if !v.busy() && v.reports.run_note.as_ref().and_then(|n| n.comments.first()).is_some_and(|n| n.note == field) {
                            v.reports.run_note = None;
                            v.reports.notice.clear();
                            cx.notify();
                        }
                    })));
        }
        let count = edit.comments.len();
        let selected = edit.comments.iter().filter(|n| n.included).count();
        for (index, comment) in edit.comments.iter().enumerate() {
            let id = |action: &str| {
                SharedString::from(format!("ordinary.run.feedback.{action}.{index}"))
            };
            let field = comment.note.clone();
            let remove = field.clone();
            let included = comment.included;
            let number = index + 1;
            panel = panel
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(format!("Comment {number}"))
                        .child("First line")
                        .child(
                            div().w(px(100.)).child(
                                Input::new(&comment.first)
                                    .aria_label(format!("First captured line for comment {number}"))
                                    .disabled(locked),
                            ),
                        )
                        .child("Last line")
                        .child(
                            div().w(px(100.)).child(
                                Input::new(&comment.last)
                                    .aria_label(format!("Last captured line for comment {number}"))
                                    .disabled(locked),
                            ),
                        ),
                )
                .child(
                    Textarea::new(&comment.note)
                        .aria_label(format!("Run feedback {number}"))
                        .readonly(locked)
                        .disabled(locked),
                )
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new(id("include"))
                                .label(if included {
                                    "Exclude from draft"
                                } else {
                                    "Include in draft"
                                })
                                .on_activate(
                                    locked,
                                    cx.listener(move |v, _, _, cx| {
                                        if v.busy()
                                            || !v.current_changes_mut(key).is_some_and(|b| {
                                                b.version == version && b.is_selected(i)
                                            })
                                        {
                                            return;
                                        }
                                        if let Some(n) = v
                                            .reports
                                            .run_note
                                            .as_mut()
                                            .and_then(|n| n.comments.get_mut(index))
                                            .filter(|n| n.note == field)
                                        {
                                            n.included = !included;
                                            v.reports.notice.clear();
                                            cx.notify();
                                        }
                                    }),
                                ),
                        )
                        .child(
                            Button::new(id("discard"))
                                .label("Discard comment")
                                .on_activate(
                                    locked,
                                    cx.listener(move |v, _, _, cx| {
                                        if v.busy()
                                            || !v.current_changes_mut(key).is_some_and(|b| {
                                                b.version == version && b.is_selected(i)
                                            })
                                        {
                                            return;
                                        }
                                        let Some(n) = v.reports.run_note.as_mut().filter(|n| {
                                            n.comments.get(index).is_some_and(|c| c.note == remove)
                                        }) else {
                                            return;
                                        };
                                        n.comments.remove(index);
                                        if n.comments.is_empty() {
                                            v.reports.run_note = None;
                                        }
                                        v.reports.notice.clear();
                                        cx.notify();
                                    }),
                                ),
                        ),
                );
        }
        let field = head.note.clone();
        let append = field.clone();
        panel.child(format!("{selected} of {count} selected. Excluded comments stay open here. Nothing is sent."))
            .child(div().flex().flex_wrap().gap_2()
                .child(Button::new("ordinary.run.feedback.another").label("Add another comment")
                    .on_activate(locked, cx.listener(move |v, _, w, cx| {
                        if v.busy() || !v.current_changes_mut(key).is_some_and(|b| b.version == version && b.is_selected(i)) {return;}
                        let Some(edit) = v.reports.run_note.as_mut().filter(|n| n.comments.len() == count && n.comments.first().is_some_and(|c| c.note == field)) else {return};
                        let comment = RunComment::new(first, w, cx);
                        comment.note.read(cx).focus_handle(cx).focus(w, cx);
                        edit.comments.push(comment);
                        v.reports.notice.clear();
                        cx.notify();
                    })))
                .child(Button::new("ordinary.run.feedback.add").label(if count == 1 { "Append feedback to draft" } else { "Append selected comments to draft" })
                    .on_activate(locked || selected == 0, cx.listener(move |v, _, w, cx| {
                        if v.busy() || !v.current_changes_mut(key).is_some_and(|b| b.version == version && b.is_selected(i)) { return; }
                        let Some(edit) = v.reports.run_note.as_ref().filter(|n| n.comments.first().is_some_and(|c| c.note == append)) else { return };
                        let Some(values) = edit.selected(w, cx).filter(|notes| !notes.is_empty() && notes.iter().all(|(_,n)| n.end <= last)) else {
                            v.reports.notice = format!("For each selected comment, choose up to 501 lines within 1–{last} and enter 1–4,000 characters.");
                            cx.notify();
                            return;
                        };
                        v.apply_run_review(key, i, Some(values), w, cx);
                    }))))
    }

    fn apply_run_review(
        &mut self,
        key: ChangeKey,
        i: usize,
        note: Option<Vec<(usize, NoteValues)>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !key.capture || self.busy() || self.closing || self.section != Section::Code {
            return;
        }
        let Some(owner) = self.report_owner() else {
            return;
        };
        let Some(browser) = self
            .reports
            .browser
            .as_ref()
            .filter(|b| b.owner == owner && b.key == key && b.is_selected(i))
        else {
            return;
        };
        let Some(request @ Request::File { .. }) = self.reports.request.clone() else {
            return;
        };
        let Request::File {
            run,
            revision,
            path,
            ..
        } = &request
        else {
            return;
        };
        let Some(Page::File { item, .. }) = &self.reports.page else {
            return;
        };
        let Some(token) = item.review_token.clone() else {
            return;
        };
        if item.path != *path
            || item.path != browser.index.files[i].path
            || !browser
                .capture
                .as_ref()
                .is_some_and(|(r, rev)| r == run && rev == revision)
            || note.is_some()
                && !self
                    .reports
                    .run_note
                    .as_ref()
                    .is_some_and(|n| n.matches(&request, &token))
        {
            return;
        }
        let reviewed = !browser.reviewed.contains(&i);
        let Some((mut composer, draft, mode)) = self.begin_run_review(w, cx) else {
            self.reports.notice =
                "Finish the other edit or reopen the active draft before reviewing this file."
                    .into();
            cx.notify();
            return;
        };
        self.loading = true;
        self.reports.notice = CHECKING_REVIEW.into();
        let profile = self.saved.profile.clone();
        let reply = self.reports.reply.clone();
        let task = owner.task_id.clone().unwrap_or_default();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(25);
            let result = if reply.is_some_and(|target| !target.matches(profile, &task, deadline)) {
                Err(ColdComposerError::Stale)
            } else if let Some(n) = &note {
                n.iter()
                    .map(|(_, comment)| {
                        composer.prepare_run_feedback(
                            &request,
                            &token,
                            comment.start,
                            comment.end,
                            &comment.text,
                            deadline,
                        )
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map(RunResult::Feedback)
            } else {
                composer
                    .set_run_file_reviewed(&request, &token, reviewed, deadline)
                    .map(RunResult::Marks)
            };
            (composer, request, token, note, result)
        });
        cx.spawn_in(w, async move |this, cx| {
            let (composer, request, token, note, result) = job.await;
            let _ = this.update_in(cx, |v, w, cx| {
                v.loading = false;
                let current = v.report_owner().as_ref() == Some(&owner)
                    && v.reports.browser.as_ref().is_some_and(|b| b.key == key && b.is_selected(i))
                    && v.reports.request.as_ref() == Some(&request)
                    && matches!(&v.reports.page, Some(Page::File {item, ..}) if item.review_token.as_ref() == Some(&token));
                let mut duplicate = false;
                let feedback = match &result {
                    Ok(RunResult::Feedback(body)) if current && v.reports.run_note.as_ref().is_some_and(|n|
                        n.matches(&request, &token) && n.selected(w, cx) == note) => {
                            duplicate = duplicate_feedback(&draft, body);
                            (!duplicate).then(|| body.join("\n\n"))
                        },
                    _ => None,
                };
                let added = v.finish_run_review(composer, &owner, &draft, &mode, feedback.as_deref(),
                    matches!(result, Err(ColdComposerError::Unknown)), w, cx) && feedback.is_some();
                if !current { cx.notify(); return; }
                v.reports.notice = match result {
                    Ok(RunResult::Marks(paths)) => {
                        let marks: BTreeSet<_> = paths.into_iter().collect();
                        if let Some(b) = &mut v.reports.browser {
                            b.reviewed = b.index.files.iter().enumerate().filter_map(|(j, entry)|
                                marks.contains(&entry.path).then_some(j)).collect();
                            b.rebuild(true);
                        }
                        if reviewed { MARKED_REVIEWED } else { "Review mark removed." }
                    }
                    Ok(RunResult::Feedback(_)) if added => {
                        if let Some(edit) = &mut v.reports.run_note {
                            edit.comments.retain(|n| !n.included);
                            if edit.comments.is_empty() { v.reports.run_note = None; }
                        }
                        "Feedback added to the draft. Nothing was sent."
                    }
                    Ok(RunResult::Feedback(_)) if duplicate => {
                        "A selected comment repeats another or is already in the draft. Exclude the duplicate and try again. Nothing was added."
                    }
                    Ok(RunResult::Feedback(_)) => "The note or draft changed, or the draft would exceed 16,000 characters. Review both before trying again.",
                    Err(ColdComposerError::Unknown) => "The review mark could not be confirmed. Reopen the workspace before retrying.",
                    Err(_) => "The file, run or workspace could not be verified. Finish any active session and refresh the capture.",
                }.into();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

fn duplicate_feedback(draft: &str, comments: &[String]) -> bool {
    let mut seen = BTreeSet::new();
    comments.iter().any(|body| {
        !seen.insert(body)
            || draft.match_indices(body.as_str()).any(|(offset, _)| {
                let rest = &draft[offset + body.len()..];
                (offset == 0 || draft[..offset].ends_with('\n'))
                    && (rest.is_empty() || rest.starts_with("\n\n"))
            })
    })
}

#[cfg(test)]
mod feedback_tests {
    use super::duplicate_feedback;

    #[::core::prelude::v1::test]
    fn repeated_comments_are_blocked_without_rejecting_note_prefixes() {
        let a = "Review feedback for run A\n\nfix".to_owned();
        let b = format!("{a} typo");
        assert!(!duplicate_feedback(&b, std::slice::from_ref(&a)));
        assert!(!duplicate_feedback("intro", &[a.clone(), b.clone()]));
        assert!(duplicate_feedback("", &[a.clone(), a.clone()]));
        assert!(duplicate_feedback(&format!("intro\n\n{a}\n\n{b}"), &[a]));
        assert!(duplicate_feedback(&b, std::slice::from_ref(&b)));
    }
}
