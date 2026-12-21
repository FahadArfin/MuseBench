// Bound owner admission before starting a read or publication. Cancellation
// after publication starts remains governed by the library operation.
fn conversion_lock<T>(
    owner: &std::sync::Mutex<T>,
    current: impl Fn() -> bool,
    deadline: Instant,
) -> Result<std::sync::MutexGuard<'_, T>, WorkSaveError> {
    loop {
        if !current() || Instant::now() >= deadline {
            return Err(WorkSaveError::Rejected);
        }
        match owner.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(WorkSaveError::Unknown),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(10)),
        }
    }
}

use super::*;
use std::time::Duration;
use musebench_core::work::project_conversion::{Options, Target};
use musebench_platform::ordinary_profile::{WorkConversionReview, WorkSaveError};
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicBool, Ordering},
};

pub(super) struct Panel {
    item: String,
    rev: u64,
    kind: String,
    sources: Vec<(String, String)>,
    page: usize,
    options: Option<Options>,
    review: Option<Arc<WorkConversionReview>>,
    stored: Option<serde_json::Value>,
    stored_pages: report::Pages,
    reviewed_pages: report::Pages,
}
fn panel(v: &mut OrdinaryStartupView) -> Option<&mut Panel> {
    v.work.conversion.as_mut()
}
impl Panel {
    fn edit(&mut self, apply: impl FnOnce(&mut Options)) {
        if let Some(o) = &mut self.options {
            apply(o);
            self.review = None;
        }
    }
    fn render(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut body = div().flex().flex_col().gap_2().child(
            Button::new("work.convert.back")
                .label("Close conversion")
                .on_activate(
                    busy,
                    cx.listener(|v, _, _, cx| {
                        v.work.conversion = None;
                        cx.notify();
                    }),
                ),
        );
        if let Some(r) = &self.stored {
            body = body
                .child(div().child(format!(
                    "{} · source revision {}",
                    r["conversion"].as_str().unwrap_or("Conversion"),
                    r["sourceRevision"]
                )))
                .child(self.stored_pages.render(
                    "work.convert.stored",
                    |v| Some(&mut panel(v)?.stored_pages),
                    cx,
                ));
        }
        let Some(o) = &self.options else {
            return if self.stored.is_none() {
                body.child("No conversion report for this project.")
            } else {
                body
            };
        };
        let mut targets = div().flex().flex_wrap().gap_2();
        for (i, &target) in Target::allowed(&self.kind).iter().enumerate() {
            targets = targets.child(
                Button::new(("work.convert.format", i))
                    .label(if o.target == target {
                        format!("âÅ““ {}", target.title())
                    } else {
                        target.title().into()
                    })
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, _, cx| {
                            if let Some(p) = panel(v) {
                                p.edit(|o| o.target = target);
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        body = body.child(targets).child(
            Button::new("work.convert.media")
                .label(if o.copy_media {
                    "Omit media from copy"
                } else {
                    "Include eligible media"
                })
                .on_activate(
                    busy,
                    cx.listener(|v, _, _, cx| {
                        if let Some(p) = panel(v) {
                            p.edit(|o| o.copy_media = !o.copy_media);
                            cx.notify();
                        }
                    }),
                ),
        );
        if o.target == Target::Slides {
            body = body.child(
                Button::new("work.convert.classic")
                    .label(if o.classic {
                        "Use blank template"
                    } else {
                        "Use Classic template"
                    })
                    .on_activate(
                        busy,
                        cx.listener(|v, _, _, cx| {
                            if let Some(p) = panel(v) {
                                p.edit(|o| o.classic = !o.classic);
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        body = body.child(div().child(if o.selected.is_empty() {
            "Source content · all".into()
        } else {
            format!("Source content · {} selected", o.selected.len())
        }));
        for (i, (id, label)) in self
            .sources
            .iter()
            .skip(self.page * 10)
            .take(10)
            .enumerate()
        {
            let checked = o.selected.contains(id);
            let id = id.clone();
            body = body.child(
                Button::new(("work.convert.source", i))
                    .label(format!(
                        "{} {label}",
                        if checked { "Deselect" } else { "Select" }
                    ))
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, _, cx| {
                            if let Some(p) = panel(v) {
                                p.edit(|o| {
                                    if !o.selected.remove(&id) {
                                        o.selected.insert(id.clone());
                                    }
                                });
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        for (i, (name, dest, show)) in [
            (
                "Previous source page",
                self.page.saturating_sub(1),
                self.page > 0,
            ),
            (
                "Next source page",
                self.page + 1,
                (self.page + 1) * 10 < self.sources.len(),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if show {
                body = body.child(
                    Button::new(("work.convert.page", i))
                        .label(name)
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, _, cx| {
                                if let Some(p) = panel(v) {
                                    p.page = dest;
                                    cx.notify();
                                }
                            }),
                        ),
                );
            }
        }
        if let Some(r) = &self.review {
            let caption = format!(
                "{} · {} · {} media assets",
                r.title(),
                r.kind(),
                r.asset_count()
            );
            body = body
                .child(div().child(caption))
                .child(self.reviewed_pages.render(
                    "work.convert.reviewed",
                    |v| Some(&mut panel(v)?.reviewed_pages),
                    cx,
                ))
                .child(
                    Button::new("work.convert.create")
                        .label("Create editable copy")
                        .on_activate(
                            busy,
                            cx.listener(|v, _, _, cx| {
                                v.work.commit_conversion(v.saved.inputs.work_package(), cx)
                            }),
                        ),
                );
        } else {
            body = body.child(
                Button::new("work.convert.review")
                    .label("Preview conversion")
                    .on_activate(
                        busy,
                        cx.listener(|v, _, _, cx| v.work.review_conversion(cx)),
                    ),
            );
        }
        body
    }
}
impl WorkBrowse {
    pub(super) fn conversion_controls(
        &self,
        controls: Div,
        id: &str,
        revision: u64,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        if let Some(p) = &self.conversion {
            if p.item == id && p.rev == revision {
                return controls.child(p.render(self.busy || self.fenced, cx));
            }
        }
        controls.child(
            Button::new("work.convert.open")
                .label("Conversion options and report")
                .on_activate(
                    self.busy || self.fenced || self.has_unsaved(),
                    cx.listener(|v, _, _, cx| v.work.open_conversion(cx)),
                ),
        )
    }
    fn open_conversion(&mut self, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let Some((item, rev, doc)) = &self.selected else {
            return;
        };
        let (item, rev, kind) = (item.clone(), *rev, doc.kind.clone());
        let owner = self.owner.clone();
        let generation = self.generation;
        self.busy = true;
        self.notice = None;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let guard = conversion_lock(&owner, || true, Instant::now() + Duration::from_secs(20))?;
            let lib = guard.as_ref().ok_or(WorkSaveError::Rejected)?;
            let allowed = Target::allowed(&kind);
            let list = if allowed.is_empty() {
                vec![]
            } else {
                lib.conversion_sources(&item, rev)?
            };
            let stored = lib.conversion_report(&item, rev)?;
            let options = allowed.first().map(|t| Options {
                target: *t,
                classic: true,
                copy_media: true,
                selected: BTreeSet::new(),
            });
            Ok::<_, WorkSaveError>(Panel {
                item,
                rev,
                kind,
                sources: list,
                page: 0,
                options,
                review: None,
                stored_pages: stored.as_ref().map(report::Pages::new).unwrap_or_default(),
                reviewed_pages: Default::default(),
                stored,
            })
        });
        cx.spawn(async move|v,cx|{let out=task.await;let _=v.update(cx,|v,cx|{if v.work.generation==generation{v.work.busy=false;match out{Ok(p)=>v.work.conversion=Some(p),Err(_)=>v.work.notice=Some("The source project or conversion report could not be read. Refresh the library.".into())};cx.notify();}});}).detach();
    }
    fn review_conversion(&mut self, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let Some(p) = &self.conversion else {
            return;
        };
        let Some(opt) = p.options.clone() else {
            return;
        };
        let (item, rev) = (p.item.clone(), p.rev);
        let owner = self.owner.clone();
        let generation = self.generation;
        self.busy = true;
        self.notice = None;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            conversion_lock(&owner, || true, Instant::now() + Duration::from_secs(20))?
                .as_ref()
                .ok_or(WorkSaveError::Rejected)?
                .review_conversion(&item, rev, &opt)
        });
        cx.spawn(async move|v,cx|{let out=task.await;let _=v.update(cx,|v,cx|{if v.work.generation==generation{v.work.busy=false;if let Some(p)=v.work.conversion.as_mut(){match out{Ok(r)=>{p.reviewed_pages=report::Pages::new(r.report());p.review=Some(Arc::new(r));},Err(error)=>{v.work.notice=Some(match error {
                    WorkSaveError::Compatibility => "This selection could not be converted. Review its content, media and destination before trying again.",
                    WorkSaveError::Rejected => "The source changed or an identity could not be allocated. Refresh the library and try again.",
                    WorkSaveError::Paste(_) => "The layer paste could not be completed. Review the artboard and try again.",
                    WorkSaveError::Unknown => {v.work.fenced=true; "A previous Work change is unconfirmed. Reopen the workspace before trying again."},
                }.into());}}}cx.notify();}});}).detach();
    }
    fn commit_conversion(&mut self, package: WorkPackage, cx: &mut Context<OrdinaryStartupView>) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let Some(r) = self.conversion.as_mut().and_then(|p| p.review.take()) else {
            return;
        };
        self.commit_work_copy(r, package, cx);
    }
    pub(super) fn commit_work_copy(
        &mut self,
        r: Arc<WorkConversionReview>,
        package: WorkPackage,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() {
            return;
        }
        let owner = self.owner.clone();
        let generation = self.generation;
        let active = Arc::new(AtomicBool::new(true));
        self.media_active = Some(active.clone());
        self.busy = true;
        self.notice = Some("Creating editable copy…".into());
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let mut guard = conversion_lock(&owner, || active.load(Ordering::Acquire), Instant::now() + Duration::from_secs(25))?;
            let lib = guard.as_mut().ok_or(WorkSaveError::Rejected)?;
            let (receipt, title, kind) =
                lib.create_converted_project(&package, &r, || active.load(Ordering::Acquire))?;
            let doc = lib
                .open_written(&receipt, &title, &kind)
                .map_err(|_| WorkSaveError::Unknown)?;
            Ok((receipt, doc))
        });
        cx.spawn(async move|v,cx|{let out=task.await;let _=v.update(cx,|v,cx|{let w=&mut v.work;if w.generation==generation{w.media_active=None;w.busy=false;
            w.notice=Some(match out{
                Ok((r,doc))=>{w.selected=Some((r.item_id,r.revision,doc));w.legacy=None;w.legacy_data=None;w.conversion=None;w.versions=None;w.objects=None;w.media_sources=None;w.visual=None;w.export_range=None;w.motion_export=None;w.artboard_form=None;"Editable copy created.".into()},
                Err(WorkSaveError::Unknown)=>{w.fenced=true;"The copy is unconfirmed. Reopen the workspace to review the library.".into()},
                Err(_)=>"The source project, selected revision or media could not be copied. Refresh the library for a new review.".into(),
            });cx.notify();}});}).detach();
    }
}

#[cfg(test)]
mod conversion_lock_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn conversion_owner_wait_rejects_cancelled_or_expired_requests() {
        let owner = std::sync::Mutex::new(());
        let _held = owner.lock().unwrap();
        assert!(matches!(conversion_lock(&owner, || false, Instant::now() + Duration::from_secs(1)), Err(WorkSaveError::Rejected)));
        assert!(matches!(conversion_lock(&owner, || true, Instant::now()), Err(WorkSaveError::Rejected)));
    }
}
