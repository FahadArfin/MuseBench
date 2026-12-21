use super::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use musebench_platform::ordinary_profile::{WorkAssetAction, WorkAssetRow};

pub(in super::super) struct Sources {
    pub(super) rows: Vec<WorkAssetRow>,
    original_token: Arc<()>,
    office_report: Option<OfficeReport>,
    offset: usize,
    favorites: bool,
    recent: bool,
    grid: bool,
    query: Entity<InputState>,
    _change: Subscription,
    edit: Option<Editor>,
    preview: Option<((String, String), Arc<Image>)>,
    thumbnails: Thumbnails,
}

struct OfficeReport {
    item: String,
    revision: u64,
    source_name: String,
    summary: String,
}

#[path = "ordinary_startup_work_asset_thumbnails.rs"]
mod thumbnails;
use thumbnails::{Thumbnails, inline_image};
enum Editor {
    Name {
        key: String,
        sha: String,
        input: Entity<InputState>,
    },
    Remove {
        key: String,
        sha: String,
    },
}
impl Sources {
    pub(super) fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let query = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Search assets")
                .validate(|s, _| s.encode_utf16().count() <= 200)
        });
        let sub = cx.subscribe_in(&query, w, |v, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(s) = &mut v.work.media_sources {
                    s.offset = 0;
                    s.preview = None;
                    s.thumbnails.clear();
                }
                cx.notify();
            }
        });
        Self {
            rows: vec![],
            original_token: Arc::new(()),
            office_report: None,
            offset: 0,
            favorites: false,
            recent: false,
            grid: false,
            query,
            _change: sub,
            edit: None,
            preview: None,
            thumbnails: Thumbnails::default(),
        }
    }
    pub(in super::super) fn original_office_current(&self, shown: &WorkAssetRow, token: &Arc<()>) -> bool {
        Arc::ptr_eq(&self.original_token, token) && !self.editing() && self.office_report.is_none()
            && shown.original_office_extension().is_some()
            && self.rows.iter().any(|row| !row.missing && row.id == shown.id && row.hash == shown.hash
                && row.name == shown.name && row.media_type == shown.media_type && row.bytes == shown.bytes)
    }
    pub(in super::super) fn editing(&self) -> bool {
        self.edit.is_some()
    }
    fn filtered(&self, cx: &Context<OrdinaryStartupView>) -> Vec<(usize, &WorkAssetRow)> {
        let query = self.query.read(cx).value().to_string().to_lowercase();
        let mut rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                (!self.favorites || a.favorite) && a.name.to_lowercase().contains(&query)
            })
            .collect();
        if self.recent {
            rows.sort_by(|a, b| b.1.recent.cmp(&a.1.recent));
        }
        rows
    }
    pub(in super::super) fn visible(&self, id: &str, sha: &str, cx: &Context<OrdinaryStartupView>) -> bool {
        self.filtered(cx)
            .into_iter()
            .skip(self.offset)
            .take(8)
            .any(|(_, r)| r.id == id && r.hash == sha)
    }
    fn begin_rename(
        &mut self,
        r: &WorkAssetRow,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let field = cx.new(|cx| {
            InputState::new(window, cx).validate(|s, _| {
                s.encode_utf16().count() <= 200 && !s.chars().any(|c| c <= '\u{1f}')
            })
        });
        field.update(cx, |input, cx| input.set_value(r.name.clone(), window, cx));
        self.edit = Some(Editor::Name {
            key: r.id.clone(),
            sha: r.hash.clone(),
            input: field,
        });
        cx.notify();
    }
    pub(super) fn controls(&self, item: &str, revision: u64, doc:&WorkDocumentRead, selected:Option<&str>, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Stateful<Div> {
        let mut root = div()
            .id("work.assets.library")
            .role(Role::Group)
            .aria_label("Project assets")
            .flex()
            .flex_col()
            .gap_2();
        if let Some(report) = self.office_report.as_ref().filter(|report| report.item == item && report.revision == revision) {
            let token = self.original_token.clone();
            return root.child(Button::new("work.assets.office-report.back")
                .label("Back to managed media").on_activate(busy,
                    cx.listener(move |v, _, _, cx| {
                        if v.work.busy { return; }
                        if let Some(source) = v.work.media_sources.as_mut()
                            .filter(|source| Arc::ptr_eq(&source.original_token, &token)) {
                            source.office_report = None;
                            cx.notify();
                        }
                    })))
                .child(div().id("work.assets.office-report.title").role(Role::Heading)
                    .child("Saved Office conversion report"))
                .child(format!("{} · revision {}", report.source_name, report.revision))
                .child("This report records the reviewed import warnings. Later editing may change the document's fidelity.")
                .child(div().id("work.assets.office-report.summary").role(Role::Group)
                    .max_h(px(340.)).overflow_y_scroll().child(report.summary.clone()));
        }
        if let Some(editor) = &self.edit {
            match editor {
                Editor::Name { input, key, sha } => {
                    let field = input.clone();
                    let target = (key.clone(), sha.clone());
                    root = root
                        .child(Input::new(input).aria_label("Asset name").disabled(busy))
                        .child(
                            Button::new("work.assets.rename.save")
                                .label("Save name")
                                .on_activate(
                                    busy,
                                    cx.listener(move |v, _, w, cx| {
                                        if field.update(cx, |f, cx| {
                                            f.marked_text_range(w, cx).is_some()
                                        }) {
                                            return;
                                        }
                                        let text = field.read(cx).value().to_string();
                                        v.edit_work_asset(
                                            target.clone(),
                                            WorkAssetAction::Rename(text),
                                            cx,
                                        );
                                    }),
                                ),
                        );
                }
                Editor::Remove { key, sha } => {
                    let target = (key.clone(), sha.clone());
                    root=root.child(div().child("Remove this asset from the browser? Existing versions retain its original bytes."))
                    .child(Button::new("work.assets.remove.confirm").label("Remove from browser").on_activate(busy,cx.listener(move|v,_,_,cx|v.edit_work_asset(target.clone(),WorkAssetAction::Remove,cx))));
                }
            }
            return root.child(
                Button::new("work.assets.cancel")
                    .label("Cancel")
                    .on_activate(
                        busy,
                        cx.listener(|v, _, _, cx| {
                            if let Some(s) = &mut v.work.media_sources {
                                s.edit = None;
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
        if !busy {
            root = root
                .child(div().id("ordinary.work.assets.drop").role(Role::Status).child("Drop local media files here to import."))
                .on_drop(cx.listener(|v, paths: &gpui_kit::ExternalPaths, w, cx| {
                    v.drop_work_media(paths.paths().to_vec(), w, cx);
                }));
        }
        root = root.child(
            Input::new(&self.query)
                .aria_label("Search assets")
                .disabled(busy),
        ).child("Assets with originals that do not match their saved size are hidden. Restore the matching original from a backup, then reopen managed media.");
        let mut filters = div().flex().flex_wrap().gap_2();
        for (key, label, mode) in [
            (
                "work.assets.filter",
                if self.favorites {
                    "Show all assets"
                } else {
                    "Favorites"
                },
                0,
            ),
            (
                "work.assets.recent",
                if self.recent {
                    "Catalog order"
                } else {
                    "Recent"
                },
                1,
            ),
            (
                "work.assets.grid",
                if self.grid { "List" } else { "Grid" },
                2,
            ),
        ] {
            filters = filters.child(Button::new(key).label(label).on_activate(
                busy,
                cx.listener(move |v, _, _, cx| {
                    if let Some(s) = &mut v.work.media_sources {
                        match mode {
                            0 => s.favorites = !s.favorites,
                            1 => s.recent = !s.recent,
                            _ => s.grid = !s.grid,
                        };
                        s.offset = 0;
                        s.preview = None;
                        s.thumbnails.clear();
                        cx.notify();
                    }
                }),
            ));
        }
        root = root.child(filters);
        let ordered = self.filtered(cx);
        let page = &ordered[self.offset.min(ordered.len())..];
        if !busy {
            self.thumbnails.schedule(page, cx);
        }
        let mut list = if self.grid {
            div().flex().flex_wrap().gap_2()
        } else {
            div().flex().flex_col().gap_2()
        };
        for (i, r) in page.iter().take(8) {
            let (index, row) = (*i, (*r).clone());
            let dims = r
                .size
                .map(|(w, h)| format!("{w} × {h} · "))
                .unwrap_or_default();
            let text = format!(
                "{} · {dims}{} bytes · {} uses{}",
                r.name,
                r.bytes,
                r.uses,
                if r.missing { " · Missing file" } else { "" }
            );
            let mut el = div()
                .id(("work.assets.item", index))
                .role(Role::Group)
                .aria_label(text.clone())
                .flex()
                .flex_wrap()
                .gap_2()
                .child(text);
            let target = (r.id.clone(), r.hash.clone());
            if inline_image(r) {
                el = el.child(self.thumbnails.tile(&target, index, &r.name));
                el=placement_controls(el,r,doc,selected,busy,cx);
            }
            let fav = !r.favorite;
            el = el.child(
                Button::new(("work.assets.star", index))
                    .label(format!(
                        "{} {}",
                        if fav { "Favorite" } else { "Unfavorite" },
                        r.name
                    ))
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, _, cx| {
                            v.edit_work_asset(target.clone(), WorkAssetAction::Favorite(fav), cx)
                        }),
                    ),
            );
            el = el.child(
                Button::new(("work.assets.rename", index))
                    .label(format!("Rename {}", r.name))
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, w, cx| {
                            if let Some(s) = &mut v.work.media_sources {
                                s.begin_rename(&row, w, cx);
                            }
                        }),
                    ),
            );
            let target = (r.id.clone(), r.hash.clone());
            el = el.child(
                Button::new(("work.assets.relink", index))
                    .label(format!(
                        "{} {}",
                        if r.missing { "Relink" } else { "Replace" },
                        r.name
                    ))
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, w, cx| {
                            v.pick_work_media(Some(target.clone()), w, cx)
                        }),
                    ),
            );
            if r.original_office_extension().is_some() {
                let save_item = item.to_owned();
                let shown = (*r).clone();
                let token = self.original_token.clone();
                el = el.child(Button::new(("work.assets.office-original.save", index))
                    .label("Save original Office file")
                    .on_activate(busy, cx.listener(move |v, _, w, cx| {
                        if v.work.media_sources.as_ref().is_some_and(|source|
                            source.visible(&shown.id, &shown.hash, cx)
                            && source.original_office_current(&shown, &token)) {
                            v.save_original_office(save_item.clone(), revision, shown.clone(), token.clone(), w, cx);
                        }
                    })));
                let item = item.to_owned();
                let shown = (*r).clone();
                let token = self.original_token.clone();
                el = el.child(Button::new(("work.assets.office-report.review", index))
                    .label("Review Office conversion report")
                    .on_activate(busy, cx.listener(move |v, _, _, cx| {
                        v.review_office_report(item.clone(), revision, shown.clone(), token.clone(), cx);
                    })));
            }
            let target = (r.id.clone(), r.hash.clone());
            if inline_image(r) || (!r.missing && r.media_type.starts_with("video/"))
            {
                el = el.child(
                    Button::new(("work.assets.preview", index))
                        .label(format!("Preview {}", r.name))
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, _, cx| {
                                v.preview_work_asset(target.clone(), cx)
                            }),
                        ),
                );
            }
            let target = (r.id.clone(), r.hash.clone());
            el = el.child(
                Button::new(("work.assets.remove", index))
                    .label(format!("Remove {}", r.name))
                    .on_activate(
                        busy || r.uses > 0,
                        cx.listener(move |v, _, _, cx| {
                            if let Some(s) = &mut v.work.media_sources {
                                s.edit = Some(Editor::Remove {
                                    key: target.0.clone(),
                                    sha: target.1.clone(),
                                });
                                cx.notify();
                            }
                        }),
                    ),
            );
            if let Some(((id, hash), image)) = &self.preview {
                if id == &r.id && hash == &r.hash && !r.missing {
                    el = el.child(
                        img(image.clone())
                            .w(px(256.))
                            .h(px(160.))
                            .object_fit(ObjectFit::Contain),
                    );
                    if r.media_type == "image/png" && r.bytes <= 20 * 1024 * 1024
                        && matches!(doc.kind.as_str(), "image" | "design")
                    {
                        let item = item.to_owned();
                        let reviewed_image = image.clone();
                        let reference = super::super::image_jobs::Reference {
                            id: r.id.clone(), hash: r.hash.clone(), name: r.name.clone(), bytes: r.bytes,
                        };
                        el = el.child(Button::new(("work.assets.image.reference", index))
                            .label("Use this PNG as image reference")
                            .on_activate(busy, cx.listener(move |v, _, w, cx| {
                                let current = v.work.selected.as_ref().is_some_and(|(id, rev, _)| id == &item && *rev == revision)
                                    && v.work.media_sources.as_ref().is_some_and(|s|
                                    s.visible(&reference.id, &reference.hash, cx)
                                    && s.preview.as_ref().is_some_and(|((id, hash), image)| id == &reference.id && hash == &reference.hash
                                        && Arc::ptr_eq(image, &reviewed_image))
                                    && s.rows.iter().any(|row| row.id == reference.id && row.hash == reference.hash
                                        && row.media_type == "image/png" && !row.missing
                                        && row.name == reference.name && row.bytes == reference.bytes));
                                if current { v.open_work_image_job(Some(reference.clone()), w, cx); }
                            })));
                    }
                }
            }
            list = list.child(el);
        }
        if ordered.is_empty() {
            let label = if self.rows.is_empty() {
                "No managed media"
            } else {
                "No matching assets"
            };
            list = list.child(
                div()
                    .id("work.media.empty")
                    .role(Role::Status)
                    .aria_label(label)
                    .child(label),
            );
        }
        root = root.child(list);
        for (key, label, offset, enabled) in [
            (
                "work.assets.prev",
                "Previous media",
                self.offset.saturating_sub(8),
                self.offset > 0,
            ),
            (
                "work.assets.next",
                "More media",
                self.offset + 8,
                self.offset + 8 < ordered.len(),
            ),
        ] {
            if enabled {
                root = root.child(Button::new(key).label(label).on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        if let Some(s) = &mut v.work.media_sources {
                            s.offset = offset;
                            s.preview = None;
                            s.thumbnails.clear();
                            cx.notify();
                        }
                    }),
                ));
            }
        }
        root
    }
}
#[path="ordinary_startup_work_image_placement.rs"]
mod placement;
use placement::placement_controls;
impl OrdinaryStartupView {
    fn review_office_report(&mut self, item: String, revision: u64, row: WorkAssetRow,
        token: Arc<()>, cx: &mut Context<Self>) {
        if self.closing || self.opening || self.busy() || self.work.busy || self.work.fenced
            || self.work.has_unsaved() || !matches!(self.section, super::super::super::Section::Work)
            || self.work.selected.as_ref().is_none_or(|(id, head, _)| id != &item || *head != revision)
            || self.work.media_sources.as_ref().is_none_or(|source|
                !source.visible(&row.id, &row.hash, cx) || !source.original_office_current(&row, &token)) {
            return;
        }
        let generation = self.work.generation;
        let owner = self.work.owner.clone();
        let requested = row.clone();
        let original_item = item.clone();
        self.work.busy = true;
        self.work.notice = Some("Reading the saved Office conversion report…".into());
        let job = cx.background_executor().spawn(async move {
            let guard = owner.try_lock().map_err(|_| musebench_platform::ordinary_profile::WorkSaveError::Rejected)?;
            guard.as_ref().ok_or(musebench_platform::ordinary_profile::WorkSaveError::Rejected)?
                .review_office_conversion_report(&item, revision, &requested)
        });
        cx.spawn(async move |this, cx| {
            let outcome = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.work.generation != generation { return; }
                v.work.busy = false;
                if v.closing || v.opening || !matches!(v.section, super::super::super::Section::Work)
                    || v.work.selected.as_ref().is_none_or(|(id, head, _)| id != &original_item || *head != revision) {
                    cx.notify(); return;
                }
                let Some(source) = v.work.media_sources.as_mut()
                    .filter(|source| source.original_office_current(&row, &token)) else { cx.notify(); return; };
                v.work.notice = Some(match outcome {
                    Ok(Some(summary)) => {
                        source.office_report = Some(OfficeReport { item: original_item, revision,
                            source_name: row.name, summary });
                        "Saved conversion report opened locally."
                    }
                    Ok(None) => "No saved editable conversion report was found. Older imports may have only the retained original, and slide visual references retain warnings in their speaker notes.",
                    Err(_) => "The retained original or conversion report could not be verified. Reopen the saved project and inspect its managed media again.",
                }.into());
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn edit_work_asset(
        &mut self,
        target: (String, String),
        op: WorkAssetAction,
        cx: &mut Context<Self>,
    ) {
        if self.work.busy || self.work.fenced {
            return;
        }
        let Some((id, rev, _)) = &self.work.selected else {
            return;
        };
        let Some(s) = &self.work.media_sources else {
            return;
        };
        let reviewed = match (&s.edit, &op) {
            (Some(Editor::Name { key, sha, .. }), WorkAssetAction::Rename(_))
            | (Some(Editor::Remove { key, sha }), WorkAssetAction::Remove) => {
                key == &target.0 && sha == &target.1
            }
            (None, WorkAssetAction::Favorite(_)) => s.visible(&target.0, &target.1, cx),
            _ => false,
        };
        if !reviewed {
            return;
        }
        let (id, rev) = (id.clone(), *rev);
        let package = self.saved.inputs.work_package();
        let selected = (id.clone(), rev);
        let source_token = s.original_token.clone();
        let owner = self.work.owner.clone();
        let generation = self.work.generation;
        let message = match &op {
            WorkAssetAction::Rename(_) => "Asset renamed.",
            WorkAssetAction::Remove => "Asset removed from the browser.",
            _ => "Favorite updated.",
        };
        self.work.busy = true;
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            let mut guard = owner.try_lock().map_err(|_| WorkSaveError::Rejected)?;
            let library = guard.as_mut().ok_or(WorkSaveError::Rejected)?;
            library.change_managed_asset(&package, &id, rev, &target.0, &target.1, op)?;
            library
                .list_managed_assets(&id, rev)
                .map_err(|_| WorkSaveError::Unknown)
        });
        cx.spawn(async move|this,cx|{let result=job.await;let _=this.update(cx,|v,cx|{if v.work.generation!=generation{return;}
            v.work.busy=false;
            if v.closing || v.opening
                || v.work.selected.as_ref().is_none_or(|(id, rev, _)| id != &selected.0 || *rev != selected.1)
                || v.work.media_sources.as_ref().is_none_or(|s| !Arc::ptr_eq(&s.original_token, &source_token)) {
                cx.notify(); return;
            }
            v.work.notice=Some(match result{
                Ok(rows)=>{if let Some(s)=&mut v.work.media_sources{s.rows=rows;s.original_token=Arc::new(());s.office_report=None;s.edit=None;s.offset=0;s.preview=None;s.thumbnails=Thumbnails::default();}message.into()},
                Err(WorkSaveError::Unknown)=>{v.work.fenced=true;"The catalog change could not be confirmed. Reopen the workspace to inspect the result.".into()},
                Err(_)=>{if v.work.media_sources.as_ref().is_some_and(|s| matches!(&s.edit, Some(Editor::Name { .. }))) {"The asset name was not saved. Check the name, or copy your edit before reopening managed media to review the current catalog.".into()} else {"The asset change was not saved. Reopen managed media to review the current catalog.".into()}}
            });cx.notify();});}).detach();
    }
    fn preview_work_asset(&mut self, target: (String, String), cx: &mut Context<Self>) {
        if self.busy() || self.work.busy || self.work.fenced || self.work.has_unsaved() {
            return;
        }
        if self
            .work
            .media_sources
            .as_ref()
            .is_none_or(|s| !s.visible(&target.0, &target.1, cx))
        {
            return;
        }
        let Some((id, rev, _)) = &self.work.selected else {
            return;
        };
        let (id, rev) = (id.clone(), *rev);
        let owner = self.work.owner.clone();
        let g = self.work.generation;
        let selected = (id.clone(), rev);
        let source_token = self.work.media_sources.as_ref().unwrap().original_token.clone();
        let key = target.clone();
        if let Some(s) = &mut self.work.media_sources { s.preview = None; }
        self.work.busy = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            owner
                .try_lock()
                .map_err(|_| WorkSaveError::Rejected)?
                .as_ref()
                .ok_or(WorkSaveError::Rejected)?
                .managed_asset_thumbnail(&id, rev, &target.0, &target.1)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |v, cx| {
                if v.work.generation != g { return; }
                v.work.busy = false;
                if v.closing || v.opening
                    || v.work.selected.as_ref().is_none_or(|(id, rev, _)| id != &selected.0 || *rev != selected.1)
                    || v.work.media_sources.as_ref().is_none_or(|s| !Arc::ptr_eq(&s.original_token, &source_token)) {
                    cx.notify(); return;
                }
                if let Some(s) = &mut v.work.media_sources {
                    if s.visible(&key.0, &key.1, cx) {
                        match result {
                            Ok(bytes) => {
                                let image = Arc::new(Image::from_bytes(ImageFormat::Png, bytes));
                                s.thumbnails.refresh(&key, Some(image.clone()));
                                s.preview = Some((key, image));
                            }
                            Err(_) => {
                                s.thumbnails.refresh(&key, None);
                                v.work.notice = Some("Preview unavailable. Reopen managed media to check the original.".into());
                            }
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
    }
}
