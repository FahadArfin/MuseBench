use super::*;
use musebench_core::work::templates::Row;
use musebench_platform::ordinary_profile::{TemplateChange, WorkSaveError, WorkTemplates};
use std::sync::atomic::{AtomicBool, Ordering};
#[path="ordinary_startup_work_template_art.rs"]
mod art;
pub(super) struct Gallery {
    preview:Option<(String,art::Thumbnail)>,
    review: Option<Arc<WorkTemplates>>,
    input: Entity<InputState>,
    _changes: Subscription,
    query: String,
    favorites: bool,
    page: usize,
    matches: Vec<Row>,
    requested: u64,
}
// Only called on the background executor. Bound lock contention separately
// from the underlying operation, whose filesystem calls may still block.
pub(super) fn lock_template_owner<T>(
    owner: &std::sync::Mutex<T>,
    deadline: std::time::Instant,
    current: impl Fn() -> bool,
) -> Result<std::sync::MutexGuard<'_, T>, WorkSaveError> {
    loop {
        if !current() || std::time::Instant::now() >= deadline {
            return Err(WorkSaveError::Rejected);
        }
        match owner.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(WorkSaveError::Unknown),
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn template_owner_wait_stops_on_deadline_or_revocation() {
    let owner = std::sync::Mutex::new(());
    let _held = owner.lock().unwrap();
    assert!(matches!(lock_template_owner(&owner, std::time::Instant::now(), || true), Err(WorkSaveError::Rejected)));
    assert!(matches!(lock_template_owner(&owner, std::time::Instant::now() + std::time::Duration::from_secs(1), || false), Err(WorkSaveError::Rejected)));
}

enum Action {
    Star(String, bool),
    Remove(String),
    Create(String),
    Save(String, u64, String),
}
fn current_catalog_request<T>(current: Option<&Arc<T>>, expected: &Arc<T>, current_request: u64, wanted: u64) -> bool {
    current_request == wanted && current.is_some_and(|catalog| Arc::ptr_eq(catalog, expected))
}

#[cfg(test)]
#[core::prelude::v1::test]
fn catalog_search_rejects_results_from_replaced_gallery() {
    let original = Arc::new(());
    let replacement = Arc::new(());
    assert!(current_catalog_request(Some(&original), &original, 1, 1));
    assert!(!current_catalog_request(Some(&replacement), &original, 1, 1));
    assert!(!current_catalog_request(Some(&original), &original, 2, 1));
    assert!(!current_catalog_request(None, &original, 1, 1));
}

impl Gallery {
    fn changed(v: &mut OrdinaryStartupView, cx: &mut Context<OrdinaryStartupView>) {
        let Some(g) = &mut v.work.templates else {
            return;
        };
        let Some(review) = g.review.clone() else {
            return;
        };
        g.requested = g.requested.wrapping_add(1);
        let wanted = g.requested;
        let query = g.query.clone();
        let favorite = g.favorites;
        let gen = v.work.generation;
        let expected_review = review.clone();
        let task = cx
            .background_executor()
            .spawn(async move { review.rows(&query, None, None, favorite) });
        cx.spawn(async move |v, cx| {
            let rows = task.await;
            let _ = v.update(cx, |v, cx| {
                if gen != v.work.generation {
                    return;
                }
                if let Some(g) = &mut v.work.templates {
                    if current_catalog_request(g.review.as_ref(), &expected_review, g.requested, wanted) {
                        g.matches = rows;
                        g.page = 0;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
    pub(super) fn render(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("work.templates.heading")
                    .role(Role::Heading)
                    .aria_label("Creative templates")
                    .child("Creative templates"),
            )
            .child(
                Button::new("work.templates.back")
                    .label("Back to Work")
                    .on_activate(
                        busy,
                        cx.listener(|v, _, _, cx| {
                            v.work.templates = None;
                            cx.notify();
                        }),
                    ),
            )
            .child(
                Input::new(&self.input)
                    .aria_label("Search creative templates")
                    .disabled(busy),
            );
        body = body.child(
            Button::new("work.templates.starred")
                .label(if self.favorites {
                    "Show all templates"
                } else {
                    "Show favorites"
                })
                .on_activate(
                    busy,
                    cx.listener(|v, _, _, cx| {
                        if let Some(g) = &mut v.work.templates {
                            g.favorites = !g.favorites;
                            Self::changed(v, cx);
                            cx.notify();
                        }
                    }),
                ),
        );
        if self.review.is_none() {
            return body;
        }
        if self.matches.is_empty() {
            return body.child(
                div()
                    .id("work.templates.empty")
                    .role(Role::Status)
                    .aria_label("No templates match.")
                    .child("No templates match."),
            );
        }
        for (i, row) in self.matches.iter().skip(self.page * 8).take(8).enumerate() {
            let id = row.id.clone();
            let star = id.clone();
            let remove = id.clone();
            let fav = row.favorite;
            let detail = format!("{} · {}", row.kind, row.description);
            let mut card = div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    Button::new(("work.templates.make", i))
                        .label(row.title.clone())
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, _, cx| {
                                let pkg = v.saved.inputs.work_package();
                                v.work.template_action(Action::Create(id.clone()), pkg, cx);
                            }),
                        ),
                )
                .child(
                    div()
                        .id(("work.templates.details", i))
                        .role(Role::Group)
                        .aria_label(detail.clone())
                        .child(detail),
                )
                .child(
                    Button::new(("work.templates.star", i))
                        .label(format!(
                            "{} {}",
                            if fav { "Unfavorite" } else { "Favorite" },
                            row.title
                        ))
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, _, cx| {
                                let pkg = v.saved.inputs.work_package();
                                v.work
                                    .template_action(Action::Star(star.clone(), !fav), pkg, cx);
                            }),
                        ),
                );
            card=self.add_thumbnail(card,i,row,busy,cx);
            if !row.builtin {
                card = card.child(
                    Button::new(("work.templates.remove", i))
                        .label(format!("Delete template {}", row.title))
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, _, cx| {
                                let pkg = v.saved.inputs.work_package();
                                v.work
                                    .template_action(Action::Remove(remove.clone()), pkg, cx);
                            }),
                        ),
                );
            }
            body = body.child(card);
        }
        for (key, label, p, show) in [
            (
                "work.templates.previous",
                "Previous templates",
                self.page.saturating_sub(1),
                self.page > 0,
            ),
            (
                "work.templates.next",
                "Next templates",
                self.page + 1,
                (self.page + 1) * 8 < self.matches.len(),
            ),
        ] {
            if show {
                body = body.child(Button::new(key).label(label).on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        if let Some(g) = &mut v.work.templates {
                            g.page = p;
                            cx.notify();
                        }
                    }),
                ));
            }
        }
        body
    }
}
impl WorkBrowse {
    pub(super) fn start_templates(
        &mut self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let field = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Find a template")
                .validate(|s, _| s.encode_utf16().count() <= 500)
        });
        let changes = cx.subscribe_in(&field, window, |v, field, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(g) = &mut v.work.templates {
                    g.query = field.read(cx).value().to_string();
                    Gallery::changed(v, cx);
                }
            }
        });
        self.templates = Some(Gallery {
            preview:None,
            review: None,
            input: field,
            _changes: changes,
            query: String::new(),
            favorites: false,
            page: 0,
            matches: vec![],
            requested: 0,
        });
        self.busy = true;
        self.notice = None;
        let (owner, gen) = (self.owner.clone(), self.generation);
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let owner = lock_template_owner(&owner, std::time::Instant::now() + std::time::Duration::from_secs(15), || true)?;
            let review = owner
                .as_ref()
                .ok_or(WorkSaveError::Rejected)?
                .work_templates()?;
            let rows = review.rows("", None, None, false);
            Ok::<_, WorkSaveError>((Arc::new(review), rows))
        });
        cx.spawn(async move |v, cx| {
            let o = task.await;
            let _ = v.update(cx, |v, cx| {
                let w = &mut v.work;
                if gen != w.generation {
                    return;
                }
                w.busy = false;
                match o {
                    Ok((review, rows)) => {
                        if let Some(g) = &mut w.templates {
                            g.review = Some(review);
                            g.matches = rows;
                        }
                    }
                    Err(_) => {
                        w.notice = Some("The saved Studio templates could not be read.".into())
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn save_as_template(
        &mut self,
        package: WorkPackage,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if let Some((id, rev, doc)) = &self.selected {
            self.template_action(
                Action::Save(id.clone(), *rev, doc.title.clone()),
                package,
                cx,
            );
        }
    }
    fn template_action(
        &mut self,
        action: Action,
        package: WorkPackage,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let review = self.templates.as_ref().and_then(|g| g.review.clone());
        if review.is_none() && !matches!(action, Action::Save(..)) {
            return;
        }
        let (owner, gen) = (self.owner.clone(), self.generation);
        self.busy = true;
        self.notice = None;
        let current = Arc::new(AtomicBool::new(true));
        self.media_active = Some(current.clone());
        cx.notify();
        enum Outcome {
            Catalog(Arc<WorkTemplates>),
            Project(WorkDocumentRead, String, u64),
        }
        let task = cx.background_executor().spawn(async move {
            let mut guard = lock_template_owner(&owner, std::time::Instant::now() + std::time::Duration::from_secs(15), || current.load(Ordering::Acquire))?;
            let lib = guard.as_mut().ok_or(WorkSaveError::Rejected)?;
            let review = match review {
                Some(r) => r,
                None => Arc::new(lib.work_templates()?),
            };
            if let Action::Create(id) = &action {
                let (saved, title, kind) =
                    lib.create_from_work_template(&package, &review, id, None, || {
                        current.load(Ordering::Acquire)
                    })?;
                let d = lib
                    .open_written(&saved, &title, &kind)
                    .map_err(|_| WorkSaveError::Unknown)?;
                return Ok(Outcome::Project(d, saved.item_id, saved.revision));
            }
            let change = match &action {
                Action::Save(id, rev, title) => TemplateChange::Save {
                    item: id,
                    revision: *rev,
                    title,
                    category: "personal",
                },
                Action::Star(id, v) => TemplateChange::Favorite {
                    template: id,
                    value: *v,
                },
                Action::Remove(id) => TemplateChange::Remove { template: id },
                Action::Create(_) => unreachable!(),
            };
            if !current.load(Ordering::Acquire) {
                return Err(WorkSaveError::Rejected);
            }
            Ok(Outcome::Catalog(Arc::new(lib.modify_work_templates(
                &package,
                &review,
                change,
                || current.load(Ordering::Acquire),
            )?)))
        });
        cx.spawn(async move|v,cx|{let o=task.await;let _=v.update(cx,|v,cx|{let w=&mut v.work;if gen!=w.generation{return;}w.busy=false;w.media_active=None;
            match o{
                Ok(Outcome::Catalog(review))=>{if let Some(g)=&mut w.templates{g.review=Some(review);Gallery::changed(v,cx);}else{w.notice=Some("Saved to your reusable templates.".into());}},
                Ok(Outcome::Project(doc,id,rev))=>{w.selected=Some((id,rev,doc));w.templates=None;w.notice=Some("Created from template.".into());},
                Err(WorkSaveError::Unknown)=>{w.fenced=true;w.notice=Some("The template change could not be confirmed. Reopen the workspace to review it.".into());},
                Err(_)=>w.notice=Some("The template, source project or its managed media changed. Reopen the gallery for a fresh review.".into()),
            }cx.notify();
        });}).detach();
    }
}
