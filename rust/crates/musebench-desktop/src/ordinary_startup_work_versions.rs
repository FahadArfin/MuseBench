use super::*;
use super::super::Section;
use gpui_kit::component::input::{Input, InputState};
use musebench_platform::ordinary_profile::{WorkHistoricalRecovery, WorkSaveError, WorkVersionText, WorkVersions};
use gpui_kit::ClipboardItem;

#[derive(Clone, PartialEq, Eq)]
struct VersionOwner {
    item: String,
    head: u64,
    generation: u64,
    kind: String,
}

#[derive(Clone, Copy)]
enum RecoveryField {
    Text,
    Label,
    Url,
}
impl RecoveryField {
    fn value(self, candidate: &WorkHistoricalRecovery) -> &str {
        match self {
            Self::Text => &candidate.text,
            Self::Label => &candidate.label,
            Self::Url => &candidate.url,
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum RecoveryRoute {
    Historical(u64),
    Retained,
    RetainedPlain,
}
impl RecoveryRoute {
    fn supports_kind(self, kind: &str) -> bool {
        matches!(self, Self::RetainedPlain) || kind == "document"
    }
    fn matches(self, candidate: &WorkHistoricalRecovery, head: u64) -> bool {
        candidate.revision < head && match self {
            Self::Historical(revision) => candidate.revision == revision,
            Self::Retained | Self::RetainedPlain => true,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct RecoveryReview {
    route: RecoveryRoute,
    candidate: WorkHistoricalRecovery,
}

pub(super) struct History {
    pub(super) versions: WorkVersions,
    name: Option<Entity<InputState>>,
    preview: Option<(u64, WorkVersionText)>,
    comparison: Option<(u64, String, bool)>,
    owner: VersionOwner,
    recovery: Option<RecoveryReview>,
}
impl History {
    pub(super) fn editing(&self) -> bool {
        self.name.is_some()
    }
    fn admits_recovery(&self, route: RecoveryRoute) -> bool {
        match route {
            RecoveryRoute::Historical(n) => self.versions.entries.iter().any(|r| r.revision == n && !r.current),
            RecoveryRoute::Retained | RecoveryRoute::RetainedPlain => true,
        }
    }
    pub(super) fn render(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Stateful<Div> {
        let mut body = div()
            .id("work.versions")
            .role(Role::Group)
            .aria_label("Project versions")
            .flex()
            .flex_col()
            .gap_2();
        body = body.child(
            Button::new("work.versions.exit")
                .label("Back to saved project")
                .on_activate(
                    busy || self.editing(),
                    cx.listener(|v, _, _, cx| {
                        v.work.versions = None;
                        cx.notify();
                    }),
                ),
        );
        if let Some((revision, summary, can_jump)) = &self.comparison {
            let revision = *revision;
            return body.child(format!("Revision {revision} compared with current revision {}", self.owner.head))
                .child(summary.clone())
                .child("Locations use positions in each revision. Preview opens the earlier revision at its first page.")
                .child(Button::new("work.versions.compare.preview").label("Preview earlier revision")
                    .on_activate(busy, cx.listener(move |v, _, _, cx| {
                        if let Some(history)=&mut v.work.versions {history.comparison=None;}
                        v.work.version_job(v.saved.inputs.work_package(), Job::Preview(revision,0), cx);
                    })))
                .when(*can_jump, |body| body.child(Button::new("work.versions.compare.jump").label(if self.owner.kind == "document" {"Preview first changed earlier block"} else {"Preview first changed earlier slide"})
                    .on_activate(busy, cx.listener(move |v, _, _, cx| {
                        if let Some(history)=&mut v.work.versions {history.comparison=None;}
                        v.work.version_job(v.saved.inputs.work_package(), Job::Jump(revision), cx);
                    }))))
                .child(Button::new("work.versions.compare.close").label("Back to project versions")
                    .on_activate(busy, cx.listener(|v, _, _, cx| {
                        if let Some(history) = &mut v.work.versions { history.comparison = None; cx.notify(); }
                    })));
        }
        if let Some(review) = &self.recovery {
            let candidate = &review.candidate;
            let (title, explanation) = match review.route {
                RecoveryRoute::Historical(_) => (
                    format!("Historical text recovery · revision {}", candidate.revision),
                    "This unsaved text belongs to an earlier revision. Review and copy what you need. The current document and recovery record will stay unchanged.",
                ),
                RecoveryRoute::RetainedPlain => (
                    format!("Retained field draft · revision {}", candidate.revision),
                    "This protected plain-text draft belongs to an earlier revision. Review its text and copy what you need.",
                ),
                RecoveryRoute::Retained => (
                    format!("Retained unsaved text · revision {}", candidate.revision),
                    "This protected recovery copy belongs to an earlier revision, which may no longer be listed. Review each field and copy what you need.",
                ),
            };
            body = body.child(div().id("work.versions.recovery.heading").role(Role::Heading).child(title))
                .child(explanation);
            for (key, copy_key, label, field) in [
                ("work.versions.recovery.text", "work.versions.recovery.copy_text", "Recovered text", RecoveryField::Text),
                ("work.versions.recovery.label", "work.versions.recovery.copy_label", "Recovered link label", RecoveryField::Label),
                ("work.versions.recovery.url", "work.versions.recovery.copy_url", "Recovered link address", RecoveryField::Url),
            ] {
                let text = field.value(candidate);
                let clipboard_safe = !text.contains('\0');
                if text.is_empty() { continue; }
                let owner = self.owner.clone();
                let reviewed = review.clone();
                body = body.child(div().id(format!("{key}.heading")).role(Role::Heading).child(label))
                    .child(div().id(key).role(Role::Group)
                        .max_h(px(200.)).overflow_y_scroll()
                        .child(text.replace('\0', "\\0")))
                    .child(Button::new(copy_key).label(format!("Copy {}", label.to_lowercase()))
                        .on_activate(busy || !clipboard_safe, cx.listener(move |v, _, _, cx| {
                            if v.section != Section::Work || v.closing || v.opening { return; }
                            v.work.version_job(v.saved.inputs.work_package(),
                                Job::CopyRecovery(owner.clone(), reviewed.clone(), field), cx);
                        })));
                if !clipboard_safe {
                    body = body.child("This field contains a zero character that the Windows text clipboard cannot preserve. The preview displays it as \\0.");
                }
            }
            return body.child(Button::new("work.versions.recovery.close").label("Back to project versions")
                .on_activate(busy, cx.listener(|v, _, _, cx| {
                    if v.work.busy { return; }
                    if let Some(history) = &mut v.work.versions { history.recovery = None; }
                    cx.notify();
                })));
        }
        if let Some((from, page)) = &self.preview {
            let label = format!("Revision {from} preview · {}", page.title);
            body = body.child(
                div()
                    .id("work.versions.preview.title")
                    .role(Role::Heading)
                    .aria_label(label.clone())
                    .child(label),
            );
            let text = if page.text.is_empty() {
                "No visible text on this page.".to_owned()
            } else {
                page.text.clone()
            };
            body = body.child(
                div()
                    .id("work.versions.preview.text")
                    .role(Role::Group)
                    .aria_label(text.clone())
                    .child(text),
            );
            for (key, label, index, available) in [
                (
                    "work.versions.text.prev",
                    "Previous text page",
                    page.index.saturating_sub(1),
                    page.index > 0,
                ),
                (
                    "work.versions.text.next",
                    "Next text page",
                    page.index + 1,
                    page.more,
                ),
            ] {
                if available {
                    let from = *from;
                    body = body.child(Button::new(key).label(label).on_activate(
                        busy,
                        cx.listener(move |v, _, _, cx| {
                            v.work.version_job(
                                v.saved.inputs.work_package(),
                                Job::Preview(from, index),
                                cx,
                            )
                        }),
                    ));
                }
            }
            return body.child(
                Button::new("work.versions.preview.close")
                    .label("Back to project versions")
                    .on_activate(
                        busy,
                        cx.listener(|v, _, _, cx| {
                            if let Some(h) = &mut v.work.versions {
                                h.preview = None;
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        if let Some(input) = &self.name {
            let entry = input.clone();
            return body
                .child(Input::new(input).aria_label("Version name").disabled(busy))
                .child(
                    Button::new("work.versions.name.save")
                        .label("Save version")
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, w, cx| {
                                if entry.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) {
                                    return;
                                }
                                v.work.version_job(
                                    v.saved.inputs.work_package(),
                                    Job::Name(entry.read(cx).value().to_string()),
                                    cx,
                                );
                            }),
                        ),
                )
                .child(
                    Button::new("work.versions.name.cancel")
                        .label("Cancel")
                        .on_activate(
                            busy,
                            cx.listener(|v, _, _, cx| {
                                if let Some(h) = &mut v.work.versions {
                                    h.name = None;
                                    cx.notify();
                                }
                            }),
                        ),
                );
        }
        body = body.child(
            Button::new("work.versions.name")
                .label("Name current version")
                .on_activate(
                    busy,
                    cx.listener(|v, _, w, cx| {
                        let field = cx.new(|cx| {
                            InputState::new(w, cx)
                                .placeholder("Name this version")
                                .validate(|s, _| {
                                    s.encode_utf16().count() <= 120 && !s.contains('\0')
                                })
                        });
                        if let Some(h) = &mut v.work.versions {
                            h.name = Some(field);
                            cx.notify();
                        }
                    }),
                ),
        );
        let overview = format!(
            "{} saved revisions · {} bytes{}",
            self.versions.total,
            self.versions.bytes,
            if self.versions.preserved_bytes > 64 * 1024 * 1024 {
                " · Named and current versions exceed the history budget"
            } else {
                ""
            }
        );
        body = body.child(
            div()
                .id("work.versions.storage")
                .role(Role::Group)
                .aria_label(overview.clone())
                .child(overview),
        );
        let mut recovery = div().id("work.versions.recovery.actions").role(Role::Group)
            .aria_label("Recover earlier drafts").flex().flex_col().gap_1()
            .child(div().id("work.versions.recovery.actions.heading").role(Role::Heading)
                .child("Recover earlier drafts"))
            .child("Review and copy retained text, including drafts from revisions no longer listed.");
        if self.owner.kind == "document" {
            let owner = self.owner.clone();
            recovery = recovery.child(Button::new("work.versions.recovery.retained")
                .label("Review retained unsaved text")
                .on_activate(busy, cx.listener(move |v, _, _, cx| {
                    if v.section != Section::Work || v.closing || v.opening { return; }
                    v.work.version_job(v.saved.inputs.work_package(),
                        Job::ReviewRecovery(owner.clone(), RecoveryRoute::Retained), cx);
                })));
        }
        let owner = self.owner.clone();
        recovery = recovery.child(Button::new("work.versions.recovery.retained_plain")
            .label("Review retained field draft")
            .on_activate(busy, cx.listener(move |v, _, _, cx| {
                if v.section != Section::Work || v.closing || v.opening { return; }
                v.work.version_job(v.saved.inputs.work_package(),
                    Job::ReviewRecovery(owner.clone(), RecoveryRoute::RetainedPlain), cx);
            })));
        body = body.child(recovery).child(div().id("work.versions.saved.heading").role(Role::Heading)
            .child("Saved revisions"));
        for (i, v) in self.versions.entries.iter().enumerate() {
            let n = v.revision;
            let title = v.title.clone();
            let label = format!(
                "{} · revision {n} · {} · {}{}",
                v.name.as_deref().unwrap_or(&v.title),
                v.saved_at,
                v.origin,
                if v.current { " · Current" } else { "" }
            );
            let mut row = div()
                .id(("work.version", i))
                .role(Role::Group)
                .aria_label(label.clone())
                .flex()
                .flex_wrap()
                .gap_2()
                .child(label);
            row = row.child(
                Button::new(("work.versions.preview", i))
                    .label(format!("Preview revision {n}"))
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, _, cx| {
                            v.work.version_job(
                                v.saved.inputs.work_package(),
                                Job::Preview(n, 0),
                                cx,
                            )
                        }),
                    ),
            );
            if !v.current {
                let owner = self.owner.clone();
                if matches!(owner.kind.as_str(), "document" | "slides" | "design" | "image" | "motion" | "video") {
                    row = row.child(Button::new(("work.versions.compare", i))
                        .label(format!("Compare revision {n} with current"))
                        .on_activate(busy, cx.listener(move |v, _, _, cx| {
                            v.work.version_job(v.saved.inputs.work_package(), Job::Compare(n), cx);
                        })));
                }
                if owner.kind == "document" {
                    row = row.child(Button::new(("work.versions.recovery.review", i))
                    .label(format!("Review unsaved text from revision {n}"))
                    .on_activate(busy, cx.listener(move |v, _, _, cx| {
                        if v.section != Section::Work || v.closing || v.opening { return; }
                        v.work.version_job(v.saved.inputs.work_package(), Job::ReviewRecovery(owner.clone(), RecoveryRoute::Historical(n)), cx);
                    })));
                }
                row = row.child(
                    Button::new(("work.versions.restore", i))
                        .label(format!("Restore revision {n}"))
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, _, cx| {
                                v.work.version_job(
                                    v.saved.inputs.work_package(),
                                    Job::Restore(n, title.clone()),
                                    cx,
                                )
                            }),
                        ),
                );
            }
            body = body.child(row);
        }
        for (key, label, offset, show) in [
            (
                "work.versions.prev",
                "Previous revisions",
                self.versions.offset.saturating_sub(20),
                self.versions.offset > 0,
            ),
            (
                "work.versions.next",
                "More revisions",
                self.versions.offset + 20,
                self.versions.offset + 20 < self.versions.total,
            ),
        ] {
            if show {
                body = body.child(Button::new(key).label(label).on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        v.work
                            .version_job(v.saved.inputs.work_package(), Job::List(offset), cx)
                    }),
                ));
            }
        }
        body
    }
}

enum Job {
    Session(bool),
    List(usize),
    Preview(u64, usize),
    Compare(u64),
    Jump(u64),
    Name(String),
    Restore(u64, String),
    ReviewRecovery(VersionOwner, RecoveryRoute),
    CopyRecovery(VersionOwner, RecoveryReview, RecoveryField),
}
enum Response {
    Session(bool, u64, WorkDocumentRead),
    List(WorkVersions, bool),
    Preview(u64, WorkVersionText),
    Compare(u64, String, bool),
    Restored(u64, u64, WorkDocumentRead),
    Recovery(RecoveryRoute, Option<WorkHistoricalRecovery>),
    RecoveryUnavailable(&'static str),
    RecoveryCopy(RecoveryReview, RecoveryField),
}
impl WorkBrowse {
    pub(super) fn studio_history_step(&mut self, package: WorkPackage, redo: bool, cx: &mut Context<OrdinaryStartupView>) {
        if !self.has_unsaved() { self.version_job(package, Job::Session(redo), cx); }
    }

    pub(super) fn begin_versions(
        &mut self,
        package: WorkPackage,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if !self.has_unsaved() {
            self.version_job(package, Job::List(0), cx);
        }
    }
    fn version_job(&mut self, pkg: WorkPackage, job: Job, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.fenced {
            return;
        }
        let Some((id, head, doc)) = &self.selected else {
            return;
        };
        let (id, head, kind) = (id.clone(), *head, doc.kind.clone());
        let current = VersionOwner { item:id.clone(), head, generation:self.generation, kind:kind.clone() };
        let recovery_route = match &job {
            Job::ReviewRecovery(_, route) => Some(*route),
            Job::CopyRecovery(_, review, _) => Some(review.route),
            _ => None,
        };
        let recovery_job = recovery_route.is_some();
        let compare_job = matches!(&job, Job::Compare(_) | Job::Jump(_));
        let naming_job = matches!(&job, Job::Name(_));
        if (recovery_job || compare_job) && self.has_unsaved() { return; }
        let valid = match &job {
            Job::Session(redo) => if *redo { doc.can_redo } else { doc.can_undo },
            Job::List(i) => {
                *i == 0
                    || self.versions.as_ref().is_some_and(|v| {
                        v.versions.offset.abs_diff(*i) == 20 && *i < v.versions.total
                    })
            }
            Job::Preview(n, _) | Job::Restore(n, _) | Job::Compare(n) | Job::Jump(n) => self
                .versions
                .as_ref()
                .is_some_and(|v| v.versions.entries.iter().any(|r| r.revision == *n)),
            Job::ReviewRecovery(owner, route) => owner == &current && route.supports_kind(&current.kind) && self.versions.as_ref().is_some_and(|h|
                &h.owner == owner && !h.editing() && h.preview.is_none() && h.recovery.is_none()
                    && h.admits_recovery(*route)),
            Job::CopyRecovery(owner, review, field) => owner == &current && review.route.supports_kind(&current.kind) && self.versions.as_ref().is_some_and(|h|
                &h.owner == owner && h.recovery.as_ref() == Some(review)
                    && review.route.matches(&review.candidate, head)
                    && h.admits_recovery(review.route)
                    && !field.value(&review.candidate).is_empty() && !field.value(&review.candidate).contains('\0')),
            Job::Name(name) => {
                self.versions.as_ref().is_some_and(History::editing) && !name.trim().is_empty()
            }
        };
        if !valid {
            return;
        }
        let generation = self.generation;
        let owner = self.owner.clone();
        let owner_review = owner.clone();
        self.busy = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            // Reject before starting any write if a previous operation
            // still owns the library.
            let mut guard = owner.try_lock().map_err(|_| WorkSaveError::Rejected)?;
            let l = guard.as_mut().ok_or(WorkSaveError::Rejected)?;
            match job {
                Job::Session(redo) => {
                    let (receipt, doc) = l.step_studio_history(&pkg, &id, head, redo)?;
                    Ok(Response::Session(redo, receipt.revision, doc))
                }
                Job::List(offset) => l
                    .saved_versions(&id, head, offset)
                    .map(|v| Response::List(v, false)),
                Job::Preview(n, index) => l
                    .preview_version(&id, head, n, index)
                    .map(|v| Response::Preview(n, v)),
                Job::Compare(n) => l.compare_document_version(&id, head, n).map(|(v,can_jump)| Response::Compare(n, v, can_jump)),
                Job::Jump(n) => l.preview_compared_slide(&id, head, n).map(|v| Response::Preview(n, v)),
                Job::ReviewRecovery(_, route) => {
                    let candidate = match route {
                        RecoveryRoute::Historical(n) => l.historical_recovery_text(&id, head, n),
                        RecoveryRoute::Retained => l.retained_recovery_text(&id, head),
                        RecoveryRoute::RetainedPlain => l.retained_plain_recovery_text(&id, head),
                    };
                    let candidate = match candidate {
                        Ok(candidate) => candidate,
                        Err(message) if route == RecoveryRoute::Retained =>
                            return Ok(Response::RecoveryUnavailable(message)),
                        Err(_) => return Err(WorkSaveError::Rejected),
                    };
                    if candidate.as_ref().is_some_and(|candidate| !route.matches(candidate, head)) {
                        return Err(WorkSaveError::Rejected);
                    }
                    Ok(Response::Recovery(route, candidate))
                }
                Job::CopyRecovery(_, reviewed, field) => {
                    // Re-read the same route before copying. For a retained
                    // review the original revision need not still exist.
                    let current = match reviewed.route {
                        RecoveryRoute::Historical(n) => l.historical_recovery_text(&id, head, n),
                        RecoveryRoute::Retained => l.retained_recovery_text(&id, head),
                        RecoveryRoute::RetainedPlain => l.retained_plain_recovery_text(&id, head),
                    }.map_err(|_| WorkSaveError::Rejected)?;
                    if current.as_ref() != Some(&reviewed.candidate) { return Err(WorkSaveError::Rejected); }
                    Ok(Response::RecoveryCopy(reviewed, field))
                }
                Job::Name(name) => {
                    l.name_current_version(&pkg, &id, head, &name)?;
                    l.saved_versions(&id, head, 0)
                        .map(|v| Response::List(v, true))
                        .map_err(|_| WorkSaveError::Unknown)
                }
                Job::Restore(n, title) => {
                    let s = l.restore_selected_version(&pkg, &id, head, n)?;
                    let d = l
                        .open_written(&s, &title, &kind)
                        .map_err(|_| WorkSaveError::Unknown)?;
                    Ok(Response::Restored(n, s.revision, d))
                }
            }
        });
        cx.spawn(async move|this,cx|{let result=task.await;let _=this.update(cx,|v,cx|{if v.work.generation!=generation{return;}
            let section_current = v.section == Section::Work && !v.closing && !v.opening;
            let w=&mut v.work;w.busy=false;
            if (recovery_job || compare_job) && (!section_current || !Arc::ptr_eq(&w.owner, &owner_review)
                || w.selected.as_ref().is_none_or(|(id,head,doc)| *id != current.item || *head != current.head || doc.kind != current.kind)
                || w.versions.as_ref().is_none_or(|h| h.owner != current)) {
                cx.notify(); return;
            }
            match result{
                Ok(Response::List(versions,named))=>{w.versions=Some(History{versions,name:None,preview:None,comparison:None,owner:current.clone(),recovery:None});if named{w.notice=Some("Current version named.".into());}},
                Ok(Response::Preview(n,text))=>{if let Some(h)=&mut w.versions{h.preview=Some((n,text));}},
                Ok(Response::Compare(n,text,can_jump))=>{if let Some(h)=&mut w.versions{if h.owner == current {h.comparison=Some((n,text,can_jump));}}},
                Ok(Response::Recovery(route,candidate))=>{
                    if let Some(h)=&mut w.versions {
                        h.recovery=candidate.map(|candidate| RecoveryReview {route,candidate});
                    }
                    if w.versions.as_ref().is_some_and(|h| h.recovery.is_none()) {
                        w.notice=Some(match route {
                            RecoveryRoute::Historical(_) => "No recoverable unsaved text was found for this revision.",
                            RecoveryRoute::Retained => "No retained unsaved text was found for this project.",
                            RecoveryRoute::RetainedPlain => "No retained earlier field draft was found for this project.",
                        }.into());
                    }
                },
                Ok(Response::RecoveryUnavailable(message))=>{
                    if let Some(h)=&mut w.versions { h.recovery=None; }
                    w.notice=Some(message.into());
                },
                Ok(Response::RecoveryCopy(reviewed,field))=>{
                    let text = field.value(&reviewed.candidate);
                    if w.versions.as_ref().and_then(|h|h.recovery.as_ref()) == Some(&reviewed)
                        && !text.is_empty() && !text.contains('\0') {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                        w.notice=Some(match reviewed.route {
                            RecoveryRoute::Historical(_) => "Historical text copied. The document and recovery record are unchanged.",
                            RecoveryRoute::Retained => "Retained recovery text copied.",
                            RecoveryRoute::RetainedPlain => "Retained field draft copied.",
                        }.into());
                    }
                },
                Err(_) if recovery_job=>{
                    if let Some(h)=&mut w.versions { h.recovery=None; }
                    w.notice=Some(if matches!(recovery_route,Some(RecoveryRoute::Retained | RecoveryRoute::RetainedPlain)) {
                        "The retained recovery text could not be verified. Review project versions again before copying."
                    } else {
                        "The historical text could not be verified. Review project versions again before copying."
                    }.into());
                },
                Ok(Response::Session(redo,revision,doc))=>{
                    let id=w.selected.as_ref().unwrap().0.clone(); w.selected=Some((id,revision,doc));
                    w.media_sources=None; w.objects=None; w.versions=None; w.visual=None;
                    w.notice=Some(if redo { "Edit redone." } else { "Edit undone." }.into());
                },
                Ok(Response::Restored(from,revision,doc))=>{let id=w.selected.as_ref().unwrap().0.clone();w.selected=Some((id,revision,doc));w.media_sources=None;w.objects=None;w.versions=None;w.notice=Some(format!("Restored revision {from} as revision {revision}."));},
                Err(WorkSaveError::Unknown)=>{w.fenced=true;w.versions=None;w.notice=Some("The version change could not be confirmed. Reopen the workspace to inspect it.".into());},
                Err(_) if naming_job && w.versions.as_ref().is_some_and(|h| h.owner == current && h.name.is_some())=>{
                    w.notice=Some("The version name was not saved. Copy your text, then cancel and reopen project versions before retrying.".into());
                },
                Err(_)=>{w.versions=None;w.notice=Some("The selected history changed or could not be read. Reopen project versions to review it.".into());}
            }
            cx.notify();
        });}).detach();
    }
}
