//! Flatten only the reviewed Work projection. No paths, original package,
//! speaker notes or hidden layers are passed to the audience renderer.
use super::{BlankKind, Duration, Instant, Review};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use crate::work_artboard_capture::{Encoding, Job, inter_css};
use musebench_core::work::{
    artboard_export,
    artboard_settings::{Options, Target},
    document_print::source::{Media, Saved},
    limits::MAX_PPTX_REFERENCE_SLIDES,
    slide_presenter::Viewport,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const UNAVAILABLE: &str = "A reference requires 1 to 255 visible slides. Import editable slides instead.";
const FAILED: &str = "A slide could not be rendered as a reference. Nothing was imported. Try the editable copy.";
const SIZE: &str = "Reference images exceed 8 MiB per slide or 16 MiB overall. Try the editable copy.";
const REOPEN: &str = "A flattened slide exceeds the local presenter limit or could not be decoded. Nothing was imported. Try the editable copy.";
const STOPPED: &str = "Reference rendering stopped or timed out. Nothing was imported.";
const NOTE: &str = "Visual reference of imported content. Unsupported objects may be missing. Original PPTX retained.";
type Rendered = (Value, Vec<(String, Vec<u8>)>);

fn check_reopening(slide: &Value, width: f64, height: f64, dimensions: (u32, u32), png: &[u8]) -> Result<(), &'static str> {
    // The installer replaces node IDs with UUIDs. The raster renderer encodes
    // this ID into the clip path, so account for its final length.
    let mut node = slide["nodes"][0].clone();
    node["id"] = "00000000-0000-0000-0000-000000000000".into();
    let key = node["assetId"].as_str().ok_or(REOPEN)?;
    let (w, h) = dimensions;
    let board = json!({"width":width,"height":height,"background":slide["background"],"nodes":[node]});
    let saved = Saved {
        document: json!({"kind":"slides","assets":[{"id":key,"width":w,"height":h}]}),
        assets: BTreeMap::from([(key.to_owned(), Media {
            name: "Reference.png".into(), media_type: "image/png".into(), bytes: png.to_vec(),
        })]),
    };
    let options = Options { width: Some(w), height: Some(h), ..Default::default() };
    let prepared = artboard_export::prepare_board(
        &saved, &board, &options, Target::AlphaRaster, |b| STANDARD.encode(b), inter_css,
    ).map_err(|_| REOPEN)?;
    // Leave space for differing viewport dimensions and decimal scale strings.
    if prepared.html.len() + 128 > artboard_export::HTML_LIMIT { return Err(REOPEN); }
    Job::from_prepared(&saved, prepared, Encoding::Png, 90, 96).map_err(|_| REOPEN)?;
    Ok(())
}

impl Review {
    pub(crate) fn reference_count(&self) -> Result<usize, &'static str> {
        if self.kind != BlankKind::Slides { return Err(UNAVAILABLE); }
        let count = self.data["slides"].as_array().ok_or(UNAVAILABLE)?
            .iter().filter(|slide| slide["hidden"] != true).count();
        if !(1..=MAX_PPTX_REFERENCE_SLIDES).contains(&count) { return Err(UNAVAILABLE); }
        Ok(count)
    }

    fn reference_notes(&self, original_slide: usize, notes: &str) -> Result<String, &'static str> {
        let mut annotated = NOTE.to_owned();
        if let Some(warnings) = self.slide_warnings.get(&original_slide).filter(|rows| !rows.is_empty()) {
            annotated.push_str("\n\nKnown conversion limitations for original slide ");
            annotated.push_str(&original_slide.to_string());
            annotated.push('.');
            for warning in warnings {
                annotated.push_str("\n• ");
                annotated.push_str(warning);
            }
        }
        if !notes.is_empty() {
            annotated.push_str("\n\n");
            annotated.push_str(notes);
        }
        if annotated.encode_utf16().count() > 100_000 {
            return Err("The reference warning would exceed the speaker notes limit. Import editable slides to keep all notes.");
        }
        Ok(annotated)
    }

    pub(crate) fn visual_reference(&self, current: impl Fn() -> bool + Sync) -> Result<Rendered, &'static str> {
        let until = Instant::now() + Duration::from_secs(120);
        let live = || current() && Instant::now() < until;
        let layouts = musebench_core::work::slide_layout::Layouts::from_review(&self.data, &self.table_grids)
            .ok_or(FAILED)?;
        self.flatten(&live, |saved, id, viewport| {
            crate::work_document_export::presenter_with_layouts(saved, id, viewport, &layouts, &live)
                .map_err(|_| if live() { FAILED } else { STOPPED })
        })
    }

    fn flatten(
        &self,
        live: &impl Fn() -> bool,
        mut paint: impl FnMut(&Saved, &str, Viewport) -> Result<Vec<u8>, &'static str>,
    ) -> Result<Rendered, &'static str> {
        let count = self.reference_count()?;
        let width = self.data["width"].as_f64().ok_or(FAILED)?;
        let height = self.data["height"].as_f64().ok_or(FAILED)?;
        let viewport = Viewport::new(1920, 1920)?;
        let dimensions = viewport.fit(width, height)?;
        let mut slides = Vec::with_capacity(count);
        let mut images = Vec::with_capacity(count);
        let mut remaining = 16 * 1024 * 1024usize;
        for (source_index, source) in self.data["slides"].as_array().ok_or(FAILED)?
            .iter().enumerate().filter(|(_, slide)| slide["hidden"] != true)
        {
            if !live() { return Err(STOPPED); }
            let id = source["id"].as_str().ok_or(FAILED)?;
            let mut slide = source.clone();
            slide["notes"] = "".into();
            let nodes = slide["nodes"].as_array_mut().ok_or(FAILED)?;
            nodes.retain(|node| node["hidden"] != true);
            let mut assets = BTreeMap::new();
            let mut records = Vec::new();
            for node in nodes.iter().filter(|n| n["type"] == "image") {
                let key = node["assetId"].as_str().ok_or(FAILED)?;
                if assets.contains_key(key) { continue; }
                let i = key.strip_prefix("office-image-").and_then(|n| n.parse::<usize>().ok()).ok_or(FAILED)?;
                let (ext, bytes) = self.images.get(i).ok_or(FAILED)?;
                let (media, format) = match ext.as_str() {
                    "png" => ("image/png", image::ImageFormat::Png),
                    "jpg" | "jpeg" => ("image/jpeg", image::ImageFormat::Jpeg),
                    _ => return Err(FAILED),
                };
                let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
                    .into_dimensions().map_err(|_| FAILED)?;
                records.push(json!({"id":key, "width":w, "height":h}));
                assets.insert(key.to_owned(), Media {
                    name: format!("{key}.{ext}"), media_type: media.into(), bytes: bytes.clone(),
                });
            }
            let saved = Saved {
                document: json!({"kind":"slides","assets":records,
                    "data":{"width":width,"height":height,"slides":[slide]}}),
                assets,
            };
            let png = paint(&saved, id, viewport)?;
            if !live() { return Err(STOPPED); }
            if png.len() > 8 * 1024 * 1024 { return Err(SIZE); }
            remaining = remaining.checked_sub(png.len()).ok_or(SIZE)?;
            if image::ImageReader::with_format(std::io::Cursor::new(&png), image::ImageFormat::Png)
                .into_dimensions().map_err(|_| FAILED)? != dimensions
            {
                return Err(FAILED);
            }
            let index = images.len();
            let notes = source["notes"].as_str().ok_or(FAILED)?;
            let annotated = self.reference_notes(source_index + 1, notes)?;
            slide["notes"] = annotated.into();
            slide["nodes"] = json!([{
                "id":format!("reference-image-{index}"), "type":"image", "assetId":format!("office-image-{index}"),
                "x":0, "y":0, "width":width, "height":height, "rotation":0, "opacity":1,
                "locked":true, "hidden":false
            }]);
            check_reopening(&slide, width, height, dimensions, &png)?;
            images.push(("png".into(), png));
            slides.push(slide);
        }
        let mut validation = musebench_core::work::ValidationContext {
            asset_ids: Some((0..count).map(|i| format!("office-image-{i}")).collect()),
            ..Default::default()
        };
        let data = json!({"width":width, "height":height, "slides":slides});
        let data = musebench_core::work::slides::validate(&data, &mut validation).map_err(|_| FAILED)?;
        if !live() { return Err(STOPPED); }
        Ok((data, images))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> Review {
        Review {
            table_grids: Vec::new(),
            kind: BlankKind::Slides,
            title: "Deck".into(),
            name: "Deck.pptx".into(),
            original: b"PK\x03\x04reviewed bytes".to_vec(),
            summary: String::new(),
            slide_warnings: BTreeMap::from([(1, vec!["Hidden warning"]), (2, vec!["Visible warning"])]),
            images: vec![],
            data: json!({"width":320,"height":160,"slides":[
                {"id":"private","hidden":true,"name":"Hidden","notes":"private","background":"#ffffff","nodes":[]},
                {"id":"visible","name":"First","notes":"Talk 🌱","background":"#abcdef","nodes":[
                    {"type":"image","hidden":true,"assetId":"office-image-0"},
                    {"type":"shape","shape":"rect","x":0,"y":0,"width":160,"height":160,"style":{"fill":"#aa0011"}}
                ]}
            ]}),
        }
    }

    #[::core::prelude::v1::test]
    fn pptx_reference_notes_keep_original_slide_warning_and_refuse_truncation() {
        let review = draft();
        let notes = review.reference_notes(2, "Talk 🌱").unwrap();
        assert!(notes.contains("original slide 2"));
        assert!(notes.contains("Visible warning"));
        assert!(!notes.contains("Hidden warning"));
        assert!(notes.ends_with("Talk 🌱"));
        assert!(review.reference_notes(2, &"界".repeat(100_000)).is_err());
    }
    #[::core::prelude::v1::test]
    fn pptx_reference_renders_visible_shape_and_keeps_notes_and_original() {
        let review = draft();
        let (data, images) = review.visual_reference(|| true).unwrap();
        assert_eq!(review.original.as_slice(), b"PK\x03\x04reviewed bytes");
        assert_eq!(review.data["slides"][1]["nodes"].as_array().unwrap().len(), 2);
        assert_eq!(data["slides"].as_array().unwrap().len(), 1);
        let slide = &data["slides"][0];
        assert_eq!(slide["id"], "visible");
        assert!(slide["notes"].as_str().unwrap().ends_with("Talk 🌱"));
        assert!(slide["notes"].as_str().unwrap().contains("Visible warning"));
        assert!(!slide["notes"].as_str().unwrap().contains("Hidden warning"));
        assert_eq!(slide["nodes"].as_array().unwrap().len(), 1);
        assert_eq!(slide["nodes"][0]["assetId"], "office-image-0");
        assert_eq!(slide["nodes"][0]["locked"], true);
        assert_eq!(images.len(), 1);
        let frame = image::load_from_memory(&images[0].1).unwrap().to_rgba8();
        assert_eq!(frame.dimensions(), (1920, 960));
        assert_eq!(frame.get_pixel(10, 10).0, [0xaa, 0, 0x11, 255]);
        assert_eq!(frame.get_pixel(1910, 10).0, [0xab, 0xcd, 0xef, 255]);
    }

    #[::core::prelude::v1::test]
    fn pptx_reference_passes_only_visible_image_bytes_and_dimensions_to_renderer() {
        let mut review = draft();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(5, 7).write_to(&mut png, image::ImageFormat::Png).unwrap();
        review.images = vec![("png".into(), vec![0]), ("png".into(), png.into_inner())];
        review.data["slides"][1]["nodes"][1] = json!({"type":"image","assetId":"office-image-1"});
        let mut invoked = false;
        let result = review.flatten(&|| true, |saved, id, viewport| {
            viewport.board(&saved.document, id)?;
            assert_eq!(saved.assets.len(), 1);
            assert_eq!(saved.assets["office-image-1"].bytes, review.images[1].1);
            assert_eq!(saved.document["assets"][0]["width"], 5);
            assert_eq!(saved.document["assets"][0]["height"], 7);
            invoked = true;
            Err(FAILED)
        });
        assert!(invoked);
        assert_eq!(result.unwrap_err(), FAILED);
    }

    #[::core::prelude::v1::test]
    fn pptx_reference_fails_closed_on_partial_render_or_stale_review() {
        let mut review = draft();
        review.data["slides"][0]["hidden"] = false.into();
        let mut calls = 0;
        let result = review.flatten(&|| true, |saved, id, viewport| {
            calls += 1;
            assert!(saved.assets.is_empty());
            viewport.board(&saved.document, id)?;
            if calls == 2 { return Err(FAILED); }
            crate::work_document_export::presenter_audience_png(saved, id, viewport, &|| true)
                .map_err(|_| FAILED)
        });
        assert_eq!(calls, 2);
        assert_eq!(result.unwrap_err(), FAILED);
        assert_eq!(review.visual_reference(|| false).unwrap_err(), STOPPED);
        assert_eq!(review.flatten(&|| true, |_, _, _| Ok(vec![0; 8 * 1024 * 1024 + 1])).unwrap_err(), SIZE);
    }

    #[::core::prelude::v1::test]
    fn pptx_reference_rejects_png_that_overflows_presenter_html() {
        let review = draft();
        let result = review.flatten(&|| true, |saved, id, viewport| {
            let mut png = crate::work_document_export::presenter_audience_png(saved, id, viewport, &|| true)
                .map_err(|_| FAILED)?;
            // Keep a readable header at the raw limit. Base64 and markup exceed it.
            png.resize(artboard_export::HTML_LIMIT * 3 / 4, 0);
            Ok(png)
        });
        assert_eq!(result.unwrap_err(), REOPEN);
    }

    #[::core::prelude::v1::test]
    fn pptx_reference_requires_a_supported_visible_slide_count() {
        let mut review = draft();
        let visible = review.data["slides"][1].clone();
        review.data["slides"][1]["hidden"] = true.into();
        assert_eq!(review.reference_count(), Err(UNAVAILABLE));
        review.data["slides"] = Value::Array(vec![visible.clone(); MAX_PPTX_REFERENCE_SLIDES + 1]);
        assert_eq!(review.reference_count(), Err(UNAVAILABLE));
        // Count rejection must occur before a single image is rendered.
        assert_eq!(review.flatten(&|| true, |_, _, _| panic!("no rendering before count validation")).unwrap_err(), UNAVAILABLE);
        review.data["slides"].as_array_mut().unwrap().pop();
        assert_eq!(review.reference_count(), Ok(MAX_PPTX_REFERENCE_SLIDES));
        let mut hidden = visible;
        hidden["hidden"] = true.into();
        review.data["slides"].as_array_mut().unwrap().push(hidden);
        assert_eq!(review.reference_count(), Ok(MAX_PPTX_REFERENCE_SLIDES));
        review.kind = BlankKind::Document;
        assert_eq!(review.reference_count(), Err(UNAVAILABLE));
    }
}
