use super::*;
use musebench_core::work::{json::js_stringify, legacy_artifact::Artifact, legacy_export::Format};
use serde_json::Value;
use sha2::{Digest, Sha256};
#[path = "ordinary_startup_work_legacy_picker.rs"]
mod picker;

#[path="ordinary_startup_work_legacy_conversion.rs"]
mod conversion;
pub(super) struct LegacyPreview {
    pub(super) artifact: Option<Artifact>,
    pub(super) stale:bool,
    editable: conversion::Editable,
    id: String,
    digest: [u8; 32],
    title: String,
    pages: Vec<String>,
    page: usize,
    format: Format,
    csv:bool,
    motion:bool,
}
impl LegacyPreview {
    pub(super) fn new(id: String, artifact: Artifact) -> Self {
        let v = artifact.value();
        let mut blocks = Vec::new();
        let value = |v: &Value| match v.as_str() {
            Some(s) => s.to_owned(),
            None if v.is_number() => js_stringify(v).unwrap_or_default(),
            _ => String::new(),
        };
        let fields = |v: &Value, keys: &[&str]| {
            keys.iter()
                .map(|k| value(&v[k]))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        };
        let items = |key: &str| v[key].as_array().unwrap().iter();
        blocks.push(value(&v["summary"]));
        for m in items("metrics") {
            blocks.push(fields(m, &["label", "value", "change", "detail"]));
        }
        for s in items("sections") {
            blocks.push(fields(s, &["heading", "body"]));
        }
        for (i, s) in items("scenes").enumerate() {
            blocks.push(format!(
                "Scene {} · {} s\n{}",
                i + 1,
                value(&s["duration"]),
                fields(s, &["kicker", "title", "body"])
            ));
        }
        for s in items("sources") {
            blocks.push(fields(s, &["name", "detail"]));
        }
        let text = blocks
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut rest = text.as_str();
        let mut pages = Vec::new();
        while rest.len() > 6000 {
            let mut end = 6000;
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            if let Some(i) = rest[..end].rfind('\n').filter(|i| *i > 3000) {
                end = i + 1;
            }
            pages.push(rest[..end].to_string());
            rest = &rest[end..];
        }
        pages.push(rest.to_string());
        Self {
            id,
            digest: Sha256::digest(js_stringify(v).expect("validated Work artifact")).into(),
            editable: conversion::Editable::new(&artifact),
            title: artifact.title().to_string(),
            pages,
            page: 0,
            csv:v["table"]["columns"].as_array().is_some_and(|c|!c.is_empty()),
            motion:artifact.kind()=="motion",
            format: Format::Markdown,
            artifact:Some(artifact),
            stale:false,
        }
    }
    pub(super) fn render(&self, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut actions = div().flex().flex_wrap().gap_2().child(
            Button::new("startup.work.legacy.back")
                .label("Back to library")
                .on_activate(
                    busy,
                    cx.listener(|this, _, _, cx| this.work.request(Request::Library(None), cx)),
                ),
        );
        for (key, label, page, available) in [
            (
                "previous",
                "Previous page",
                self.page.saturating_sub(1),
                self.page > 0,
            ),
            (
                "next",
                "Next page",
                self.page + 1,
                self.page + 1 < self.pages.len(),
            ),
        ] {
            if available {
                actions = actions.child(
                    Button::new(SharedString::from(format!("startup.work.legacy.{key}")))
                        .label(label)
                        .on_activate(
                            false,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(view) = &mut this.work.legacy {
                                    if page < view.pages.len() {
                                        view.page = page;
                                        cx.notify();
                                    }
                                }
                            }),
                        ),
                );
            }
        }
        let text = self.pages[self.page].clone();
        for format in Format::ALL {
            if format==Format::Csv&&!self.csv{continue;}
            let label = format.name();
            actions = actions.child(
                Button::new(SharedString::from(format!(
                    "startup.work.legacy.export.{}",
                    format.extension()
                )))
                .label(label)
                .on_activate(
                    busy || format == self.format,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(preview) = &mut this.work.legacy {
                            preview.format = format;
                            cx.notify();
                        }
                    }),
                ),
            );
        }
        let id=self.id.clone();
        actions=actions.child(Button::new("work.legacy.refresh").label("Refresh artifact").on_activate(busy,cx.listener(move|v,_,_,cx|v.work.request(Request::Legacy(id.clone()),cx))));
        let id=self.id.clone();
        actions=actions.child(Button::new("work.sources.current").label("Sources and request").on_activate(busy,cx.listener(move|v,_,_,cx|v.work.request(Request::Sources(id.clone()),cx))));
        use musebench_core::work::legacy_output::Format as Rendered;
        for (format,id,label) in [(Rendered::Html,"work.legacy.save-html","Save interactive HTML as…"),(Rendered::Pdf,"work.legacy.save-pdf","Save PDF as…"),(Rendered::Mp4,"work.legacy.save-mp4","Save motion MP4 as…")]{
            if format==Rendered::Mp4&&!self.motion{continue;}
            actions=actions.child(Button::new(id).label(label).on_activate(busy,cx.listener(move|v,_,w,cx|v.save_rendered_legacy(format,w,cx))));
        }
        let format = self.format;
        let busy=busy || self.stale;
        actions = actions
            .child(
                Button::new("startup.work.legacy.save-as")
                    .label(format!("Save {} as…", format.name()))
                    .on_activate(
                        busy,
                        cx.listener(|this, _, window, cx| {
                            this.save_selected_work_export(window, cx)
                        }),
                    ),
            )
            .child(
                Button::new("startup.work.legacy.workspace")
                    .label("Save to workspace")
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, _, cx| {
                            this.work
                                .export_legacy(format, this.saved.inputs.work_package(), cx)
                        }),
                    ),
            );
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(actions)
            .child(self.editable.render(busy,cx))
            .child(
                div()
                    .id("startup.work.legacy.title")
                    .role(Role::Heading)
                    .aria_label(self.title.clone())
                    .text_lg()
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .id("startup.work.legacy.body")
                    .role(Role::Group)
                    .aria_label(text.clone())
                    .child(text),
            )
    }
}

impl WorkBrowse {
    fn export_legacy(
        &mut self,
        format: Format,
        package: WorkPackage,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced {
            return;
        }
        let Some(preview) = self.legacy.as_ref() else {
            return;
        };
        let id = preview.id.clone();
        let hash = preview.digest;
        let owner = self.owner.clone();
        let generation = self.generation;
        self.busy = true;
        self.notice = Some(format!("Saving {}…", format.name()));
        let task = cx.background_executor().spawn(async move {
            use musebench_platform::ordinary_profile::WorkSaveError;
            // Export may publish a file once started, so retain the owner
            // through completion. Bound only the wait before publication.
            let g = super::templates::lock_template_owner(
                &owner,
                std::time::Instant::now() + std::time::Duration::from_secs(15),
                || true,
            )?;
            g.as_ref()
                .ok_or(WorkSaveError::Rejected)?
                .export_legacy(&id, hash, format, &package)
        });
        cx.spawn(async move|this,cx|{
            let result=task.await;
            let _=this.update(cx,|this,cx|{
                let work=&mut this.work;if generation!=work.generation{return;}
                work.busy=false;
                work.notice=Some(match result{
                    Ok((path,n))=>format!("Saved {n} bytes to {}.",musebench_platform::process::normal_path(&path)),
                    Err(musebench_platform::ordinary_profile::WorkSaveError::Unknown)=>"The export could not be confirmed. Review the workspace files before exporting again.".into(),
                    Err(_)=>"This Work item changed or could not be read. Reopen it before exporting.".into()
                });cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
