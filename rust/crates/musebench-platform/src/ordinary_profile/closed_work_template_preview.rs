use super::*;
use musebench_core::work::document_print::source::{Format, Saved};
use serde_json::{json, Value};
pub enum TemplatePreview {
    Reading(Vec<(String, String)>),
    Video(Vec<usize>),
    Raster(Vec<u8>),
}
impl OrdinaryWorkLibrary {
    pub fn preview_work_template(
        &self,
        _package: &WorkPackage,
        review: &WorkTemplates,
        id: &str,
        current: impl Fn() -> bool,
        paint: impl FnOnce(&Saved, &Value) -> Result<Vec<u8>>,
    ) -> Result<TemplatePreview> {
        self.paint_template(review, id, current, paint)
    }
    pub(in super::super::super) fn paint_template(
        &self,
        review: &WorkTemplates,
        id: &str,
        current: impl Fn() -> bool,
        paint: impl FnOnce(&Saved, &Value) -> Result<Vec<u8>>,
    ) -> Result<TemplatePreview> {
        let (_template_file, now) = self.checked_templates(review)?;
        let tpl = now.catalog.row(id).ok_or(Rejected)?;
        let doc = musebench_core::work::validate_work_document(&tpl["document"])
            .map_err(|_| Compatibility)?;
        let data = &doc["data"];
        let board = match doc["kind"].as_str() {
            Some("design" | "image") => data["artboards"]
                .as_array()
                .and_then(|r| r.first())
                .ok_or(Rejected)?
                .clone(),
            Some("motion" | "slides") => {
                let slot = if doc["kind"] == "slides" {
                    "slides"
                } else {
                    "scenes"
                };
                let s = data[slot]
                    .as_array()
                    .and_then(|r| r.first())
                    .ok_or(Rejected)?;
                json!({"id":s["id"],"name":s["name"],"background":s["background"],"width":data["width"],"height":data["height"],"nodes":s["nodes"]})
            }
            Some("document") => {
                let text = data["blocks"]
                    .as_array()
                    .ok_or(Rejected)?
                    .iter()
                    .take(7)
                    .map(|b| {
                        let ty = b["type"].as_str().ok_or(Rejected)?;
                        let body = if let Some(r) = b["runs"].as_array() {
                            r.iter()
                                .filter_map(|i| i["text"].as_str())
                                .collect::<String>()
                        } else if ty == "table" {
                            let cols = b["columns"]
                                .as_array()
                                .ok_or(Rejected)?
                                .iter()
                                .filter_map(Value::as_str)
                                .collect::<Vec<_>>();
                            format!("▦ {}", cols.join(" · "))
                        } else {
                            String::new()
                        };
                        Ok((ty.into(), body.chars().take(1200).collect()))
                    })
                    .collect::<Result<_>>()?;
                return Ok(TemplatePreview::Reading(text));
            }
            Some("video") => {
                let tracks = data["tracks"]
                    .as_array()
                    .ok_or(Rejected)?
                    .iter()
                    .take(3)
                    .map(|t| t["clips"].as_array().map_or(0, Vec::len))
                    .collect();
                return Ok(TemplatePreview::Video(tracks));
            }
            _ => return Err(Compatibility),
        };
        let ids = board["nodes"]
            .as_array()
            .ok_or(Rejected)?
            .iter()
            .filter(|n| n["type"] == "image")
            .filter_map(|n| n["assetId"].as_str())
            .collect();
        let source_id = doc["id"].as_str().ok_or(Rejected)?;
        let (assets, _files) =
            self.held_scene_media(source_id, &doc, ids, Format::ArtboardPng, true, &current)?;
        if !current() {
            return Err(Rejected);
        }
        let result = paint(
            &Saved {
                document: doc,
                assets,
            },
            &board,
        )?;
        Ok(TemplatePreview::Raster(
            self.checked_preview(result, &current)?,
        ))
    }
}
