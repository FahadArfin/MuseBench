// Image inspection pins one layer and a single backing file. A missing image
// elsewhere on the artboard must not prevent repairing this layer.
use super::super::{OrdinaryWorkLibrary, WorkAssetRow, WorkPackage, WorkSaveError, revision::CurrentRevision};
use musebench_core::work::{
    creative_edit::controls::image_adjustments::preview::{self, Frame},
    document_print::source::{Format, Saved},
};
use serde_json::Value;
use std::{collections::BTreeSet, path::PathBuf};
use WorkSaveError::{Compatibility, Rejected, Unknown};

impl OrdinaryWorkLibrary {
    fn checked_photo_layer(
        &self, item: &str, revision: u64, surface: &str, layer: &str,
    ) -> Result<(CurrentRevision, Value, String), WorkSaveError> {
        if self.write_unknown {
            return Err(Unknown);
        }
        let view = self.viewed.as_ref().filter(|v| v.id == item && v.revision == revision).ok_or(Rejected)?;
        if !view.controls.layers.iter().any(|l| {
            l.surface == surface && l.id == layer && l.artboard && l.image.is_some() && !l.locked && !l.hidden
        }) {
            return Err(Rejected);
        }
        let pinned = self.current_revision(item, revision)?;
        let doc: Value = serde_json::from_slice(&pinned.snapshot.bytes).map_err(|_| Compatibility)?;
        musebench_core::work::validate_work_document(&doc).map_err(|_| Compatibility)?;
        if doc["id"] != item || doc["revision"] != revision || doc["kind"] != pinned.kind {
            return Err(Rejected);
        }
        let original = Frame::selected(&doc, surface, layer).ok_or(Rejected)?.0.to_owned();
        Ok((pinned, doc, original))
    }

    /// Only project images present in both the current snapshot and the live
    /// managed catalog are eligible. The normal reviewed-media lease is reused.
    pub fn project_photo_sources(
        &mut self, item: &str, revision: u64, surface: &str, layer: &str,
    ) -> Result<Vec<WorkAssetRow>, WorkSaveError> {
        let (_pinned, doc, original) = self.checked_photo_layer(item, revision, surface, layer)?;
        let assets = doc["assets"].as_array().ok_or(Rejected)?;
        let mut rows = self.list_managed_assets(item, revision)?;
        rows.retain(|row| {
            row.id != original && !row.missing && row.bytes <= 25 * 1024 * 1024
                && matches!(row.media_type.as_str(), "image/jpeg" | "image/png" | "image/webp")
                && assets.iter().any(|a| a["id"] == row.id && a["hash"] == row.hash
                    && a["bytes"] == row.bytes && a["mediaType"] == row.media_type)
        });
        rows.sort_by(|a, b| b.favorite.cmp(&a.favorite).then_with(|| a.name.cmp(&b.name)).then_with(|| a.id.cmp(&b.id)));
        self.roots.revalidate()?;
        Ok(rows)
    }

    fn with_editor_photo<T>(
        &self, item: &str, revision: u64, surface: &str, layer: &str,
        replacement: Option<(&str, &str)>, current: &impl Fn() -> bool,
        use_source: impl FnOnce(&Saved, &str) -> Result<T, WorkSaveError>,
    ) -> Result<T, WorkSaveError> {
        if !current() {
            return Err(Rejected);
        }
        let (_pinned, mut doc, mut key) = self.checked_photo_layer(item, revision, surface, layer)?;
        let _reviewed = if let Some((asset, hash)) = replacement {
            let (catalog, mut file) = self.hold_reviewed_image(item, revision, asset, hash)?;
            preview::relink(&mut doc, surface, layer, asset, hash).ok_or(Rejected)?;
            key = asset.into();
            // Retain the handles while held_scene_media checks snapshot metadata
            // against the storage reference, length and digest of this exact file.
            drop(std::mem::take(&mut file.bytes));
            Some((catalog, file))
        } else {
            None
        };
        let (assets, _held) = self.held_scene_media(
            item, &doc, BTreeSet::from([key.as_str()]), Format::ArtboardPng, true, current,
        )?;
        self.roots.revalidate()?;
        if !current() {
            return Err(Rejected);
        }
        use_source(&Saved { document: doc, assets }, &key)
    }

    pub fn preview_editor_photo(
        &self, _package: &WorkPackage, item: &str, revision: u64, surface: &str, layer: &str,
        replacement: Option<(&str, &str)>, current: impl Fn() -> bool,
        paint: impl FnOnce(&Saved) -> Result<Vec<u8>, WorkSaveError>,
    ) -> Result<Vec<u8>, WorkSaveError> {
        self.with_editor_photo(item, revision, surface, layer, replacement, &current, |saved, _| {
            self.checked_preview(paint(saved)?, &current)
        })
    }

    pub fn export_editor_photo(
        &self, _package: &WorkPackage, item: &str, revision: u64, surface: &str, layer: &str,
        replacement: Option<(&str, &str)>, current: impl Fn() -> bool,
    ) -> Result<(PathBuf, usize), WorkSaveError> {
        self.with_editor_photo(item, revision, surface, layer, replacement, &current, |saved, key| {
            let media = saved.assets.get(key).ok_or(Rejected)?;
            let (format, extension) = match media.media_type.as_str() {
                "image/png" => (image::ImageFormat::Png, "png"),
                "image/jpeg" => (image::ImageFormat::Jpeg, "jpeg"),
                "image/webp" => (image::ImageFormat::WebP, "webp"),
                _ => return Err(Compatibility),
            };
            if image::guess_format(&media.bytes).ok() != Some(format) || !current() {
                return Err(Rejected);
            }
            // Use the original byte sequence, including metadata and transparency.
            self.publish_workspace_bytes(extension, &media.bytes)
        })
    }

    /// Export only the selected pixels of this revision's verified source.
    /// No bitmap, filename or output path is accepted from the editor.
    pub fn export_editor_cutout(
        &self, item: &str, revision: u64, surface: &str, layer: &str,
        replacement: Option<(&str, &str)>,
        selection: &musebench_core::work::creative_edit::controls::image_adjustments::selection::Selection,
        current: impl Fn() -> bool,
    ) -> Result<(PathBuf, usize), WorkSaveError> {
        use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
        use musebench_core::work::creative_edit::controls::image_adjustments::selection::MAX_PIXELS;
        use std::io::Cursor;
        self.with_editor_photo(item, revision, surface, layer, replacement, &current, |saved, key| {
            let media = saved.assets.get(key).ok_or(Rejected)?;
            let format = match media.media_type.as_str() {
                "image/png" => ImageFormat::Png,
                "image/jpeg" => ImageFormat::Jpeg,
                "image/webp" => ImageFormat::WebP,
                _ => return Err(Compatibility),
            };
            if image::guess_format(&media.bytes).ok() != Some(format) || !current() {
                return Err(Rejected);
            }
            let mut limits = image::Limits::default();
            limits.max_image_width = Some(16384);
            limits.max_image_height = Some(16384);
            limits.max_alloc = Some(128 * 1024 * 1024);
            let mut reader = ImageReader::with_format(Cursor::new(&media.bytes), format);
            reader.limits(limits);
            let mut decoder = reader.into_decoder().map_err(|_| Compatibility)?;
            let (w, h) = decoder.dimensions();
            if u64::from(w) * u64::from(h) > MAX_PIXELS as u64
                || decoder.total_bytes() > 128 * 1024 * 1024
            {
                return Err(Compatibility);
            }
            let orientation = decoder.orientation().map_err(|_| Compatibility)?;
            let mut source = DynamicImage::from_decoder(decoder).map_err(|_| Compatibility)?;
            source.apply_orientation(orientation);
            let (width, height) = (source.width(), source.height());
            if !selection.matches(key, width, height) || !current() { return Err(Rejected); }
            let mut rgba = source.into_rgba8();
            let alpha = selection.raster(width, height, &current).ok_or(Compatibility)?;
            let mut visible = false;
            for (i, (pixel, coverage)) in rgba.pixels_mut().zip(alpha).enumerate() {
                if i % 16384 == 0 && !current() { return Err(Rejected); }
                pixel[3] = ((u16::from(pixel[3]) * u16::from(coverage) + 127) / 255) as u8;
                if pixel[3] == 0 {
                    // Do not retain removed RGB data behind transparent pixels.
                    pixel.0 = [0; 4];
                } else {
                    visible = true;
                }
            }
            if !visible || !current() { return Err(Rejected); }
            let mut output = Cursor::new(Vec::new());
            DynamicImage::ImageRgba8(rgba).write_to(&mut output, ImageFormat::Png)
                .map_err(|_| Compatibility)?;
            if !current() { return Err(Rejected); }
            self.publish_workspace_bytes("png", output.get_ref())
        })
    }
}
