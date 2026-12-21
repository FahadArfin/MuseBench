use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};
use musebench_core::work::business::{self, Choice, KINDS, TEAMS};
use musebench_platform::ordinary_profile::WorkSaveError;

pub(super) struct Panel {
    team: Option<&'static str>,
    kind: Option<&'static str>,
    query: Entity<InputState>,
    brief: Entity<TextareaState>,
    _changes: [Subscription; 2],
    pub dirty: bool,
    choice: Option<Choice>,
    page: usize,
}
pub(super) struct Pending {
    pub id: String,
    pub title: String,
    pub brief: String,
}
impl Pending {
    pub(super) fn render(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let id = self.id.clone();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("work.business.pending.title")
                    .role(Role::Heading)
                    .aria_label(self.title.clone())
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .id("work.business.pending.brief")
                    .role(Role::Group)
                    .aria_label(self.brief.clone())
                    .child(self.brief.clone()),
            )
            .child(
                Button::new("work.business.pending.sources")
                    .label("Sources and Work request")
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, _, cx| {
                            v.work.request(Request::Sources(id.clone()), cx)
                        }),
                    ),
            )
            .child(
                Button::new("work.business.pending.back")
                    .label("Back to Work library")
                    .on_activate(
                        busy,
                        cx.listener(|v, _, _, cx| v.work.request(Request::Library(None), cx)),
                    ),
            )
    }
}
impl Panel {
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let query = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search team templates")
                .validate(|s, _| s.encode_utf16().count() <= 500)
        });
        let brief = cx.new(|cx| TextareaState::new(window, cx).placeholder("Describe your work"));
        let filters = cx.subscribe_in(&query, window, |v, _, e, _, cx| {
            if matches!(e, InputEvent::Change) {
                if let Some(p) = &mut v.work.business {
                    p.page = 0;
                    cx.notify();
                }
            }
        });
        let typing = cx.subscribe_in(&brief, window, |v, i, e, _, cx| {
            if matches!(e, InputEvent::Change) {
                if let Some(p) = &mut v.work.business {
                    p.dirty = !i.read(cx).value().is_empty();
                    cx.notify();
                }
            }
        });
        Self {
            team: None,
            kind: None,
            query,
            brief,
            _changes: [filters, typing],
            dirty: false,
            choice: None,
            page: 0,
        }
    }
    fn choose(v: &mut OrdinaryStartupView, choice: Choice, cx: &mut Context<OrdinaryStartupView>) {
        if let Some(p) = &mut v.work.business {
            p.choice = Some(choice);
            cx.notify();
        }
    }
    pub(super) fn render(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut body = div().flex().flex_col().gap_2();
        if let Some(choice) = self.choice.as_ref() {
            if let Some(entry) = choice.resolve() {
                let picked = choice.clone();
                return body
                    .child(
                        div()
                            .id("work.business.review.title")
                            .role(Role::Heading)
                            .aria_label(entry.title.clone())
                            .child(entry.title),
                    )
                    .child(div().child(format!("{} · {}", entry.team, entry.kind)))
                    .child(
                        div()
                            .id("work.business.review.brief")
                            .role(Role::Group)
                            .aria_label(entry.brief.clone())
                            .child(entry.brief),
                    )
                    .child(
                        Button::new("work.business.create")
                            .label(if entry.sample {
                                "Open sample"
                            } else {
                                "Create draft"
                            })
                            .on_activate(
                                busy,
                                cx.listener(move |v, _, _, cx| {
                                    v.work.create_business(
                                        picked.clone(),
                                        v.saved.inputs.work_package(),
                                        cx,
                                    );
                                }),
                            ),
                    )
                    .child(
                        Button::new("work.business.review.back")
                            .label("Back to templates and samples")
                            .on_activate(
                                busy,
                                cx.listener(|v, _, _, cx| {
                                    if let Some(p) = &mut v.work.business {
                                        p.choice = None;
                                        cx.notify();
                                    }
                                }),
                            ),
                    );
            }
        }
        body = body
            .child(
                div()
                    .id("work.business.heading")
                    .role(Role::Heading)
                    .aria_label("Team templates and samples")
                    .child("Team templates and samples"),
            )
            .child(
                Button::new("work.business.back")
                    .label(if self.dirty {
                        "Discard brief and return to Work"
                    } else {
                        "Back to Work library"
                    })
                    .on_activate(
                        busy,
                        cx.listener(|v, _, _, cx| {
                            v.work.business = None;
                            cx.notify();
                        }),
                    ),
            )
            .child(
                Input::new(&self.query)
                    .aria_label("Search team templates")
                    .disabled(busy),
            );
        for (is_team, list, all) in [
            (true, TEAMS.as_slice(), "All teams"),
            (false, KINDS.as_slice(), "All output types"),
        ] {
            let mut filters = div().flex().flex_wrap().gap_1();
            for (i, filter) in std::iter::once(None)
                .chain(list.iter().copied().map(Some))
                .enumerate()
            {
                let label = filter.unwrap_or(all);
                let selected = if is_team { self.team } else { self.kind };
                filters = filters.child(
                    Button::new((
                        if is_team {
                            "work.business.team"
                        } else {
                            "work.business.kind"
                        },
                        i,
                    ))
                    .label(label)
                    .on_activate(
                        busy || selected == filter,
                        cx.listener(move |v, _, _, cx| {
                            if let Some(p) = &mut v.work.business {
                                if is_team {
                                    p.team = filter
                                } else {
                                    p.kind = filter
                                };
                                p.page = 0;
                                cx.notify();
                            }
                        }),
                    ),
                );
            }
            body = body.child(filters);
        }
        let custom = Choice::Custom {
            team: self.team.unwrap_or("analytics").into(),
            kind: self.kind.unwrap_or("dashboard").into(),
            brief: self.brief.read(cx).value().to_string(),
        };
        let invalid = custom.resolve().is_none();
        body = body
            .child(
                Textarea::new(&self.brief)
                    .aria_label("Describe your work")
                    .disabled(busy),
            )
            .child(
                Button::new("work.business.custom")
                    .label("Review custom brief")
                    .on_activate(
                        busy || invalid,
                        cx.listener(move |v, _, _, cx| Self::choose(v, custom.clone(), cx)),
                    ),
            );
        let rows = business::gallery(&self.query.read(cx).value(), self.team, self.kind);
        for (i, e) in rows.iter().skip(self.page * 8).take(8).enumerate() {
            let choice = Choice::Catalog {
                id: e.id.clone(),
                sample_team: if e.sample {
                    self.team.map(str::to_owned)
                } else {
                    None
                },
            };
            let label = if e.sample {
                format!("Sample · {}", e.title)
            } else {
                e.title.clone()
            };
            let mut card = div().flex().flex_col().gap_1();
            card = card
                .child(
                    Button::new(("work.business.entry", i))
                        .label(label)
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, _, cx| Self::choose(v, choice.clone(), cx)),
                        ),
                )
                .child(div().child(e.description.clone()));
            body = body.child(card);
        }
        for (id, label, page, enabled) in [
            (
                "work.business.prev",
                "Previous templates",
                self.page.saturating_sub(1),
                self.page > 0,
            ),
            (
                "work.business.next",
                "More templates",
                self.page + 1,
                (self.page + 1) * 8 < rows.len(),
            ),
        ] {
            if enabled {
                body = body.child(Button::new(id).label(label).on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        if let Some(p) = &mut v.work.business {
                            p.page = page;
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
    fn create_business(
        &mut self,
        choice: Choice,
        package: WorkPackage,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy
            || self.fenced
            || self
                .business
                .as_ref()
                .and_then(|v| v.choice.as_ref())
                .is_none()
        {
            return;
        }
        let (gen, owner) = (self.generation, self.owner.clone());
        self.busy = true;
        self.notice = None;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            let mut slot = owner.lock().map_err(|_| WorkSaveError::Rejected)?;
            let lib = slot.as_mut().ok_or(WorkSaveError::Rejected)?;
            let (id, title, kind) = lib.create_business_work(&package, &choice)?;
            let mut page = lib
                .list(&title, Some(&kind), None)
                .map_err(|_| WorkSaveError::Unknown)?;
            // Creation already occurred, so failed confirmation must fence retries.
            // Do not spin indefinitely if pagination repeats or cycles.
            let mut confirmation = ConfirmationPages::new(std::time::Instant::now());
            while !page.items.iter().any(|r| r.id == id) {
                let cursor = page.next_cursor.ok_or(WorkSaveError::Unknown)?;
                if !confirmation.accept(&cursor, std::time::Instant::now()) {
                    return Err(WorkSaveError::Unknown);
                }
                page = lib
                    .list(&title, Some(&kind), Some(&cursor))
                    .map_err(|_| WorkSaveError::Unknown)?;
            }
            Ok::<_, WorkSaveError>((id, title))
        });
        cx.spawn(async move|v,cx|{
            let out=task.await;
            let _=v.update(cx,|v,cx|{
                let w=&mut v.work;if w.generation!=gen{return;}w.busy=false;
                match out{
                    Ok((id,title))=>{w.business=None;w.notice=Some(format!("Created {title}"));w.request(Request::Legacy(id),cx);}
                    Err(WorkSaveError::Unknown)=>{w.fenced=true;w.notice=Some("Creation could not be confirmed. Reopen the library before trying again.".into());}
                    Err(_)=>w.notice=Some("The template or Work library could not be verified. Refresh the library before trying again.".into()),
                }
                cx.notify();
            });
        }).detach();
    }
}

// Bounds the confirmation walk after creation. A failure here is uncertain,
// never proof that creation failed; the caller must fence a retry.
struct ConfirmationPages {
    seen: std::collections::HashSet<String>,
    deadline: std::time::Instant,
}
impl ConfirmationPages {
    fn new(now: std::time::Instant) -> Self {
        Self { seen: std::collections::HashSet::new(), deadline: now + std::time::Duration::from_secs(30) }
    }
    fn accept(&mut self, cursor: &str, now: std::time::Instant) -> bool {
        now < self.deadline && self.seen.len() < 1024 && self.seen.insert(cursor.to_owned())
    }
}

#[cfg(test)]
mod confirmation_tests {
    use super::ConfirmationPages;
    use std::time::{Duration, Instant};

    #[::core::prelude::v1::test]
    fn confirmation_stops_cyclic_and_expired_pagination() {
        let now = Instant::now();
        let mut pages = ConfirmationPages::new(now);
        assert!(pages.accept("first", now));
        assert!(pages.accept("second", now));
        assert!(!pages.accept("first", now));
        assert!(!pages.accept("third", now + Duration::from_secs(30)));
        for n in 0..1022 { assert!(pages.accept(&format!("page-{n}"), now)); }
        assert!(!pages.accept("over-limit", now));
    }
}
