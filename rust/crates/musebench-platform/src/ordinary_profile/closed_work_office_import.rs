// Office review produces a frozen in-memory snapshot. Feed it through the
// portable project installer so IDs, asset validation, history and controller
// state are committed under the same library and write-lease checks.
use super::*;
use musebench_core::work::creative_edit::controls::document::fields::table::workbook;
use musebench_core::work::limits::MAX_PPTX_REFERENCE_SLIDES;
use serde_json::json;
use std::collections::BTreeMap;

// Before the installer decodes source images for thumbnails, cap the total
// raster work across distinct payloads. Encoded-size limits alone do not bound
// PNG/JPEG expansion; unchanged pictures need the same accounting as converted.
#[derive(Default)]
struct OfficeRasterBudget {
    seen: std::collections::BTreeSet<[u8; 32]>,
    pixels: u64,
}
impl OfficeRasterBudget {
    fn charge_dimensions(&mut self, hash: [u8; 32], width: u32, height: u32) -> Result<()> {
        if self.seen.contains(&hash) { return Ok(()); }
        let pixels = u64::from(width) * u64::from(height);
        if width == 0 || height == 0 || width > 12_000 || height > 12_000 || pixels > 24_000_000 {
            return Err(Compatibility);
        }
        let total = self.pixels.checked_add(pixels).filter(|n| *n <= 64_000_000).ok_or(Compatibility)?;
        self.seen.insert(hash);
        self.pixels = total;
        Ok(())
    }
    fn charge(&mut self, bytes: &[u8], format: image::ImageFormat) -> Result<()> {
        if image::guess_format(bytes).ok() != Some(format) { return Err(Compatibility); }
        let hash = Sha256::digest(bytes).into();
        if self.seen.contains(&hash) { return Ok(()); }
        let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(12_000);
        limits.max_image_height = Some(12_000);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        let (width, height) = reader.into_dimensions().map_err(|_| Compatibility)?;
        self.charge_dimensions(hash, width, height)
    }
}

impl OrdinaryWorkLibrary {
    #[allow(clippy::too_many_arguments)]
    pub fn import_reviewed_office(
        &mut self,
        _package: &WorkPackage,
        title: &str,
        name: &str,
        original: &[u8],
        content: &Value,
        images: &[(String, Vec<u8>)],
        summary: &str,
        table_grids: &[musebench_core::work::slide_layout::TableGrid],
        visual_reference: bool,
        current: impl Fn() -> bool,
    ) -> Result<WorkSaveReceipt> {
        self.import_reviewed_office_inner(title, name, original, content, images, summary, table_grids, visual_reference, current)
    }

    #[cfg(test)]
    pub(in crate::ordinary_profile::native) fn fixture_import_reviewed_office(
        &mut self, title: &str, original: &[u8], content: &Value,
        table_grids: &[musebench_core::work::slide_layout::TableGrid],
    ) -> Result<WorkSaveReceipt> {
        self.import_reviewed_office_inner(title, "fixture.pptx", original, content, &[], "Synthetic retained layout", table_grids, false, || true)
    }

    #[cfg(test)]
    pub(in crate::ordinary_profile::native) fn fixture_standard_slide_export(
        &self, id: &str, revision: u64, range: &str, destination: &mut File,
        render: impl FnOnce(&musebench_core::work::document_print::source::Saved) -> Result<Vec<u8>>,
    ) -> Result<usize> {
        use musebench_core::work::{artboard_settings::Options, document_print::source::Format};
        self.with_saved_content(id, revision, Format::Pptx, &Options::default(), range, false, &|| true, |saved| {
            let bytes = render(saved)?;
            if !Format::Pptx.accepts(&bytes) { return Err(WorkSaveError::Rejected); }
            self.publish_selected_bytes(&bytes, destination, || true)
        })
    }
    #[cfg(test)]
    pub(in crate::ordinary_profile::native) fn fixture_import_slides_with_images(
        &mut self, content: &Value, images: &[(String, Vec<u8>)],
    ) -> Result<WorkSaveReceipt> {
        self.import_reviewed_office_inner("Hidden media fixture", "fixture.pptx",
            b"PK\x03\x04synthetic", content, images, "Synthetic slide media", &[], false, || true)
    }
    #[cfg(test)]
    pub(in crate::ordinary_profile::native) fn fixture_read_slide_grids(
        &self, id: &str, revision: u64,
    ) -> Result<(Vec<Option<musebench_core::work::slide_layout::TableGrid>>, bool)> {
        use musebench_core::work::{artboard_settings::Options, document_print::source::Format, slide_layout};
        self.with_saved_content(id, revision, Format::Pptx, &Options::default(), "", false, &|| true, |saved| {
            let layouts = slide_layout::Layouts::from_saved(saved);
            let nodes = saved.document["data"]["slides"].as_array().ok_or(Rejected)?
                .iter().flat_map(|slide| slide["nodes"].as_array().into_iter().flatten())
                .filter(|node| node["type"] == "table")
                .map(|node| layouts.for_node(node).cloned()).collect();
            let original_loaded = saved.assets.values().any(|asset| asset.media_type == slide_layout::MIME);
            Ok((nodes, original_loaded))
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn import_reviewed_office_inner(
        &mut self, title: &str, name: &str, original: &[u8], content: &Value,
        images: &[(String, Vec<u8>)], summary: &str,
        table_grids: &[musebench_core::work::slide_layout::TableGrid],
        visual_reference: bool, current: impl Fn() -> bool,
    ) -> Result<WorkSaveReceipt> {
        if self.write_unknown { return Err(Unknown); }
        if self.catalog.is_none() || !current()
            || !musebench_core::work::document_create::valid_title(title)
            || name.len() > 240 || name.starts_with('.') || name.ends_with(['.', ' '])
            || name.chars().any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
        {
            return Err(Rejected);
        }
        let (kind, media) = match name.rsplit_once('.').map(|(_, ext)| ext.to_ascii_lowercase()).as_deref() {
            Some("docx") => ("document", "application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
            Some("xlsx") => ("document", workbook::MIME),
            Some("pptx") => ("slides", "application/vnd.openxmlformats-officedocument.presentationml.presentation"),
            _ => return Err(Rejected),
        };
        if !table_grids.is_empty() && (kind != "slides" || visual_reference) {
            return Err(Compatibility);
        }
        if original.len() > data::MAX_ASSET || !original.starts_with(b"PK\x03\x04") {
            return Err(Compatibility);
        }
        if visual_reference {
            // One raster per visible slide plus the retained original fits
            // the document's existing 256-asset schema. Editable imports keep
            // their smaller source-image limit.
            let slides = content["slides"].as_array().ok_or(Compatibility)?;
            if kind != "slides" || !(1..=MAX_PPTX_REFERENCE_SLIDES).contains(&slides.len())
                || images.len() != slides.len()
            {
                return Err(Compatibility);
            }
            for (index, (slide, (ext, _))) in slides.iter().zip(images).enumerate() {
                if !current() { return Err(Rejected); }
                let nodes = slide["nodes"].as_array().ok_or(Compatibility)?;
                if ext != "png" || slide["hidden"] == true || nodes.len() != 1
                    || nodes[0]["type"] != "image" || nodes[0]["assetId"] != format!("office-image-{index}")
                    || nodes[0]["x"].as_f64() != Some(0.0) || nodes[0]["y"].as_f64() != Some(0.0)
                    || nodes[0]["width"].as_f64() != content["width"].as_f64()
                    || nodes[0]["height"].as_f64() != content["height"].as_f64()
                    || nodes[0]["rotation"].as_f64() != Some(0.0)
                    || nodes[0]["opacity"].as_f64() != Some(1.0)
                    || nodes[0]["locked"] != true || nodes[0]["hidden"] == true
                {
                    return Err(Compatibility);
                }
            }
        } else if images.len() > 64 {
            return Err(Compatibility);
        }
        if media == workbook::MIME && (original.len() > workbook::MAX_BYTES || !images.is_empty()) {
            return Err(Compatibility);
        }
        let mut assets = BTreeMap::new();
        let mut records = Vec::new();
        let mut include = |id: String, label: &str, media: &str, bytes: &[u8]| {
            let hash = format!("{:x}", Sha256::digest(bytes));
            records.push(json!({
                "id":id,"hash":hash,"name":label,"mediaType":media,"bytes":bytes.len(),
                "storageRef":format!("imports/{hash}"),"origin":"import"
            }));
            assets.entry(hash).or_insert_with(|| bytes.to_vec());
        };
        include("office-original".into(), name, media, original);
        if !visual_reference {
            use musebench_core::work::office_conversion_report as report;
            let original_hash = format!("{:x}", Sha256::digest(original));
            let bytes = report::Report::new(&original_hash, media, summary)
                .and_then(|report| report.with_table_grids(table_grids.to_vec()))
                .and_then(|report| report.encode()).map_err(|_| Compatibility)?;
            include("office-conversion-report".into(), report::NAME, "application/zip", &bytes);
        }
        let mut remaining = 16 * 1024 * 1024usize;
        let mut raster_budget = OfficeRasterBudget::default();
        for (i, (ext, bytes)) in images.iter().enumerate() {
            if !current() { return Err(Rejected); }
            if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 { return Err(Compatibility); }
            remaining = remaining.checked_sub(bytes.len()).ok_or(Compatibility)?;
            let media = match ext.as_str() {
                "png" => "image/png",
                "jpeg" | "jpg" => "image/jpeg",
                _ => return Err(Compatibility),
            };
            let format = if media == "image/png" { image::ImageFormat::Png } else { image::ImageFormat::Jpeg };
            raster_budget.charge(bytes, format)?;
            if !current() { return Err(Rejected); }
            include(format!("office-image-{i}"), &format!("Image {}.{ext}", i + 1), media, bytes);
        }
        let at = save::utc();
        let mut document = json!({
            "version":2,"id":"office-document","kind":kind,"title":title,"revision":0,
            "createdAt":at,"updatedAt":at,"assets":records
        });
        document["data"] = content.clone();
        let head = musebench_core::work::validate_work_document(&document).map_err(|_| Compatibility)?;
        if !current() { return Err(Rejected); }
        let bundle = data::Bundle { head, history: Vec::new(), assets };
        // Only PNG and JPEG are admitted here. No media player or external
        // decoder is available through this import path.
        let mut project = rebase::Project::from_package(bundle, |_, _| Err(Compatibility), &current)?;
        if !table_grids.is_empty() {
            let doc = project.versions.last_mut().ok_or(Rejected)?;
            if !musebench_core::work::slide_layout::bind_tables(doc, table_grids) {
                return Err(Compatibility);
            }
            *doc = musebench_core::work::validate_work_document(doc).map_err(|_| Compatibility)?;
        }
        if media == workbook::MIME {
            // The installer assigns new project and block IDs. Bind only this
            // freshly reviewed workbook's tables to its immutable original.
            let doc = project.versions.last_mut().ok_or(Rejected)?;
            let id = doc["id"].as_str().ok_or(Rejected)?.to_owned();
            let digest = doc["assets"][0]["hash"].as_str().ok_or(Rejected)?.to_owned();
            let mut ordinal = 0;
            for block in doc["data"]["blocks"].as_array_mut().ok_or(Rejected)? {
                if block["type"] != "table" { continue; }
                ordinal += 1;
                if ordinal > workbook::MAX_SHEETS { return Err(Compatibility); }
                block["id"] = workbook::table_id(&id, &digest, ordinal).into();
            }
            if ordinal == 0 { return Err(Compatibility); }
            *doc = musebench_core::work::validate_work_document(doc).map_err(|_| Compatibility)?;
        }
        if media == musebench_core::work::word_layout::MIME {
            let doc = project.versions.last_mut().ok_or(Rejected)?;
            let id = doc["id"].as_str().ok_or(Rejected)?.to_owned();
            let digest = doc["assets"][0]["hash"].as_str().ok_or(Rejected)?.to_owned();
            for (index, block) in doc["data"]["blocks"].as_array_mut().ok_or(Rejected)?.iter_mut().enumerate() {
                if matches!(block["type"].as_str(), Some("paragraph" | "heading")) {
                    block["id"] = musebench_core::work::word_layout::block_id(&id, &digest, index + 1).into();
                } else if block["type"] == "table" {
                    block["id"] = musebench_core::work::word_layout::table_id(&id, &digest, index + 1).into();
                }
            }
            *doc = musebench_core::work::validate_work_document(doc).map_err(|_| Compatibility)?;
        }
        if !current() { return Err(Rejected); }
        self.create_transferred(&project, &current).map(|(receipt, _, _)| receipt)
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn office_raster_budget_charges_distinct_images_before_decode() {
    let mut budget = OfficeRasterBudget::default();
    assert!(budget.charge_dimensions([1; 32], 6000, 4000).is_ok());
    assert!(budget.charge_dimensions([1; 32], 6000, 4000).is_ok());
    assert_eq!(budget.pixels, 24_000_000);
    assert!(budget.charge_dimensions([2; 32], 6000, 4000).is_ok());
    assert!(budget.charge_dimensions([3; 32], 4000, 4000).is_ok());
    assert_eq!(budget.pixels, 64_000_000);
    assert!(budget.charge_dimensions([4; 32], 1, 1).is_err());
    assert!(!budget.seen.contains(&[4; 32]));
    let mut encoded = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgba8(2, 3).write_to(&mut encoded, image::ImageFormat::Png).unwrap();
    let bytes = encoded.into_inner();
    let mut actual = OfficeRasterBudget::default();
    assert!(actual.charge(&bytes, image::ImageFormat::Png).is_ok());
    assert!(actual.charge(&bytes, image::ImageFormat::Png).is_ok());
    assert_eq!(actual.pixels, 6);
    assert!(actual.charge(&bytes, image::ImageFormat::Jpeg).is_err());
    assert!(actual.charge(b"not an image", image::ImageFormat::Png).is_err());
}
