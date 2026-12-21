use super::*;
use std::time::{Duration, Instant};
#[path = "closed_work_paper_images.rs"]
mod paper_images;

#[derive(Clone, Debug)]
pub struct WorkAssetRow {
    pub id: String,
    pub hash: String,
    pub name: String,
    pub media_type: String,
    pub bytes: u64,
    pub size: Option<(u32, u32)>,
    pub insert_first_document_image: bool,
    pub favorite: bool,
    pub recent: String,
    pub uses: u32,
    pub missing: bool,
}
impl WorkAssetRow {
    pub fn original_office_extension(&self) -> Option<&'static str> {
        if self.missing || self.bytes == 0 || self.bytes > 32 * 1024 * 1024 { return None; }
        match self.media_type.as_str() {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Some("docx"),
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some("xlsx"),
            "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Some("pptx"),
            _ => None,
        }
    }
}

// None means the named file exists but does not match the catalog size. Keep
// it out of the reviewed set without hiding other independently usable rows.
fn asset_presence(result: std::result::Result<Option<bool>, ProfileError>) -> Result<Option<bool>> {
    match result {
        Ok(present) => Ok(present),
        Err(ProfileError::MissingEntry) => Ok(Some(false)),
        Err(error) => Err(error.into()),
    }
}

#[cfg(test)]
mod asset_presence_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn presence_distinguishes_missing_mismatch_and_failure() {
        assert_eq!(asset_presence(Ok(Some(true))).unwrap(), Some(true));
        assert_eq!(asset_presence(Ok(None)).unwrap(), None);
        assert_eq!(asset_presence(Err(ProfileError::MissingEntry)).unwrap(), Some(false));
        assert!(asset_presence(Err(ProfileError::IdentityChanged)).is_err());
    }
}
pub enum WorkAssetAction {
    Rename(String),
    Favorite(bool),
    Remove,
}

// A catalog thumbnail is a derivative with no digest of its own. Rebuild
// raster previews from the reviewed original using the importer’s limits.
fn verified_raster_thumbnail(record: &Value, hash: &str, bytes: Vec<u8>) -> Result<Vec<u8>> {
    let media = record["mediaType"].as_str().ok_or(Rejected)?;
    if !matches!(media, "image/png" | "image/jpeg" | "image/webp")
        || bytes.len() > 25 * 1024 * 1024
        || Some(bytes.len() as u64) != record["bytes"].as_u64()
        || format!("{:x}", Sha256::digest(&bytes)) != hash
    {
        return Err(Rejected);
    }
    let source = Source::from_package(String::new(), media, bytes, |_, _| Err(Rejected))?;
    source.thumbnail.ok_or(Rejected)
}

#[cfg(test)]
#[test]
fn work_asset_thumbnail_uses_original_pixels_and_rejects_hash_or_type_mismatch() {
    let source = image::RgbaImage::from_pixel(512, 256, image::Rgba([22, 44, 66, 255]));
    let mut encoded = std::io::Cursor::new(Vec::new());
    source.write_to(&mut encoded, image::ImageFormat::Png).unwrap();
    let bytes = encoded.into_inner();
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let mut record = json!({"mediaType":"image/png","bytes":bytes.len()});
    let thumbnail = verified_raster_thumbnail(&record, &hash, bytes.clone()).unwrap();
    let result = image::load_from_memory(&thumbnail).unwrap().to_rgba8();
    assert_eq!(result.dimensions(), (256, 128));
    assert_eq!(result.get_pixel(80, 40).0, [22, 44, 66, 255]);
    assert!(verified_raster_thumbnail(&record, &"0".repeat(64), bytes.clone()).is_err());
    record["bytes"] = 1.into();
    assert!(verified_raster_thumbnail(&record, &hash, bytes.clone()).is_err());
    record["bytes"] = bytes.len().into();
    record["mediaType"] = "image/jpeg".into();
    assert!(verified_raster_thumbnail(&record, &hash, bytes).is_err());
}

struct Scope {
    _source: super::super::revision::CurrentRevision,
    old: Option<HeldBytes>,
    index: Value,
    first_document_image: Option<String>,
    uses: BTreeMap<String, u32>,
}

#[derive(Debug)]
pub(crate) enum ImageReferenceHoldError {
    Unavailable,
    TooLarge,
}
impl Scope {
    fn digest(&self) -> Option<[u8; 32]> {
        self.old.as_ref().map(|f| Sha256::digest(&f.bytes).into())
    }
    fn live(&self, key: &str, hash: &str) -> Result<&Value> {
        self.index["assets"]
            .as_array()
            .ok_or(Compatibility)?
            .iter()
            .find(|r| r["id"] == key && r["hash"] == hash && r["deletedAt"].is_null())
            .ok_or(Rejected)
    }
}

fn usage(v: &Value, depth: usize, counts: &mut BTreeMap<String, u32>) {
    if depth > 64 {
        return;
    }
    match v {
        Value::Object(object) => {
            if let Some(id) = object.get("assetId").and_then(Value::as_str) {
                *counts.entry(id.into()).or_default() += 1;
            }
            for value in object.values() {
                usage(value, depth + 1, counts);
            }
        }
        Value::Array(values) => {
            for child in values {
                usage(child, depth + 1, counts);
            }
        }
        _ => (),
    }
}
impl OrdinaryWorkLibrary {
    fn current_asset_scope(&self, id: &str, revision: u64) -> Result<Scope> {
        let source = self.current_revision(id, revision)?;
        let doc: Value =
            serde_json::from_slice(&source.snapshot.bytes).map_err(|_| Compatibility)?;
        musebench_core::work::validate_work_document(&doc).map_err(|_| Compatibility)?;
        let mut uses = BTreeMap::new();
        usage(&doc["data"], 0, &mut uses);
        let (old, index) = self.asset_index(id)?;
        let first_document_image=doc["assets"].as_array().and_then(|rows|rows.iter().find(|a|a["mediaType"].as_str().is_some_and(|m|m.starts_with("image/")))).and_then(|a|a["id"].as_str()).map(str::to_owned);
        Ok(Scope {
            first_document_image,
            _source: source,
            old,
            index,
            uses,
        })
    }
    fn original_exists(&self, id: &str, record: &Value) -> Result<Option<bool>> {
        let reference = record["storageRef"].as_str().ok_or(Compatibility)?;
        let path = format!("work/studio/assets/{id}/assets/{reference}");
        let result = (|| -> std::result::Result<_, ProfileError> {
            let (dir, _held, leaf) =
                self.roots
                    .migration_parent(MigrationRoot::Data, &path, false)?;
            let f = nt_open_shared(Some(&dir), &leaf, false, true, Some(1))?;
            check_regular(&f, file_identity(&f)?)?;
            let bytes = f
                .metadata()
                .map_err(|_| ProfileError::IdentityChanged)?
                .len();
            if Some(bytes) != record["bytes"].as_u64() {
                return Ok(None);
            }
            Ok(Some(true))
        })();
        asset_presence(result)
    }
    pub fn list_managed_assets(&mut self, id: &str, rev: u64) -> Result<Vec<WorkAssetRow>> {
        let scope = self.current_asset_scope(id, rev)?;
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut rows = Vec::new();
        for r in scope.index["assets"]
            .as_array()
            .ok_or(Compatibility)?
            .iter()
            .filter(|r| r["deletedAt"].is_null())
        {
            if rows.len() >= 256 || Instant::now() > deadline {
                return Err(Compatibility);
            }
            let key = r["id"].as_str().ok_or(Compatibility)?;
            let metadata = &scope.index["library"][key];
            let name = r["name"]
                .as_str()
                .filter(|v| v.encode_utf16().count() <= 200 && !v.chars().any(char::is_control))
                .ok_or(Compatibility)?;
            let Some(present) = self.original_exists(id, r)? else { continue; };
            rows.push(WorkAssetRow {
                id: key.into(),
                hash: r["hash"].as_str().ok_or(Compatibility)?.into(),
                name: name.into(),
                bytes: r["bytes"].as_u64().ok_or(Compatibility)?,
                media_type: r["mediaType"].as_str().ok_or(Compatibility)?.into(),
                size: r["width"]
                    .as_u64()
                    .zip(r["height"].as_u64())
                    .and_then(|(w, h)| Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?))),
                insert_first_document_image:scope.first_document_image.as_deref()==Some(key),
                favorite: metadata["favorite"].as_bool().unwrap_or(false),
                recent: metadata["lastUsedAt"]
                    .as_str()
                    .or(metadata["addedAt"].as_str())
                    .unwrap_or("")
                    .into(),
                uses: scope.uses.get(key).copied().unwrap_or(0),
                missing: !present,
            });
        }
        let v = self.viewed.as_mut().ok_or(Rejected)?;
        v.reviewed_media = rows
            .iter()
            .map(|r| (r.id.clone(), r.hash.clone()))
            .collect();
        v.media_index = scope.digest();
        Ok(rows)
    }
    fn reviewed_asset_scope(&self, id: &str, rev: u64, key: &str, hash: &str) -> Result<Scope> {
        let selected = self.viewed.as_ref().ok_or(Rejected)?;
        if !selected.reviewed_media.contains(&(key.into(), hash.into())) {
            return Err(Rejected);
        }
        let scope = self.current_asset_scope(id, rev)?;
        if scope.digest().is_none() || selected.media_index != scope.digest() {
            return Err(Rejected);
        }
        scope.live(key, hash)?;
        Ok(scope)
    }
    pub(in super::super) fn hold_reviewed_image(&self,id:&str,rev:u64,key:&str,hash:&str)->Result<(HeldBytes,HeldBytes)> {
        self.hold_reviewed_image_bounded(id, rev, key, hash, 25 * 1024 * 1024)
            .map_err(|_| Rejected)
    }

    pub(crate) fn hold_reviewed_image_bounded(
        &self, id: &str, rev: u64, key: &str, hash: &str, limit: usize,
    ) -> std::result::Result<(HeldBytes, HeldBytes), ImageReferenceHoldError> {
        use ImageReferenceHoldError::{TooLarge, Unavailable};
        let scope = self.reviewed_asset_scope(id, rev, key, hash).map_err(|_| Unavailable)?;
        let record = scope.live(key, hash).map_err(|_| Unavailable)?;
        if !matches!(record["mediaType"].as_str(), Some("image/png" | "image/jpeg" | "image/webp")) {
            return Err(Unavailable);
        }
        let storage = record["storageRef"].as_str().ok_or(Unavailable)?;
        let path = format!("work/studio/assets/{id}/assets/{storage}");
        // Check the actual length on the same pinned, regular file used for
        // reading. Catalog sizes alone cannot establish the input limit.
        let open = || -> std::result::Result<Option<HeldBytes>, ProfileError> {
            let (parent, dirs, name) = self.roots.migration_parent(MigrationRoot::Data, &path, false)?;
            let mut file = nt_open_shared(Some(&parent), &name, false, true, Some(1))?;
            check_regular(&file, file_identity(&file)?)?;
            let len = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
            if len > limit as u64 { return Ok(None); }
            let mut bytes = vec![0; len as usize];
            file.read_exact(&mut bytes).map_err(|_| ProfileError::IdentityChanged)?;
            Ok(Some(HeldBytes { bytes, _file: file, _dirs: dirs }))
        };
        let file = open().map_err(|_| Unavailable)?.ok_or(TooLarge)?;
        if Some(file.bytes.len() as u64) != record["bytes"].as_u64()
            || format!("{:x}", Sha256::digest(&file.bytes)) != hash {
            return Err(Unavailable);
        }
        Ok((scope.old.ok_or(Unavailable)?, file))
    }
    fn checked_original_office(
        &self, item: &str, revision: u64, shown: &WorkAssetRow,
        current: &impl Fn() -> bool,
    ) -> Result<(Scope, Value, HeldBytes)> {
        if self.write_unknown || !current() || shown.original_office_extension().is_none() {
            return Err(Rejected);
        }
        let scope = self.reviewed_asset_scope(item, revision, &shown.id, &shown.hash)?;
        let record = scope.live(&shown.id, &shown.hash)?;
        if record["name"] != shown.name || record["mediaType"] != shown.media_type
            || record["bytes"].as_u64() != Some(shown.bytes) || record["origin"] != "import" {
            return Err(Rejected);
        }
        let saved: Value = serde_json::from_slice(&scope._source.snapshot.bytes)
            .map_err(|_| Compatibility)?;
        if !saved["assets"].as_array().is_some_and(|rows| rows.iter().any(|asset|
            ["id", "hash", "mediaType", "bytes", "storageRef", "origin"].iter()
                .all(|key| asset[*key] == record[*key]))) {
            return Err(Rejected);
        }
        let storage = record["storageRef"].as_str().ok_or(Rejected)?;
        let held = self.file(&format!("work/studio/assets/{item}/assets/{storage}"), 32 * 1024 * 1024)?;
        if held.bytes.len() as u64 != shown.bytes || !held.bytes.starts_with(b"PK\x03\x04")
            || format!("{:x}", Sha256::digest(&held.bytes)) != shown.hash || !current() {
            return Err(Rejected);
        }
        self.roots.revalidate()?;
        Ok((scope, saved, held))
    }

    /// Copies only a reviewed, immutable Office original through the held
    /// create-new destination grant. No renderer or document mutation runs.
    pub fn save_original_office_asset(
        &self, item: &str, revision: u64, shown: &WorkAssetRow,
        destination: &mut File, current: impl Fn() -> bool,
    ) -> Result<usize> {
        if destination.metadata().map_err(|_| Rejected)?.len() != 0 { return Err(Rejected); }
        let (_scope, _saved, held) = self.checked_original_office(item, revision, shown, &current)?;
        self.publish_selected_bytes(&held.bytes, destination, &current)
    }

    /// Read the inert conversion report attached to this exact original. A
    /// portable duplicate retains the same source hash and report bytes.
    pub fn review_office_conversion_report(
        &self, item: &str, revision: u64, shown: &WorkAssetRow,
    ) -> Result<Option<String>> {
        use musebench_core::work::office_conversion_report as report;
        let until = Instant::now() + Duration::from_secs(8);
        let current = || Instant::now() < until;
        let (scope, saved, _original) = self.checked_original_office(item, revision, shown, &current)?;
        let mut selected = None;
        for asset in saved["assets"].as_array().ok_or(Compatibility)? {
            if !current() { return Err(Rejected); }
            if asset["mediaType"] != "application/zip" || asset["origin"] != "import"
                || asset["bytes"].as_u64().is_none_or(|n| n > report::MAX_ARCHIVE as u64) {
                continue;
            }
            let key = asset["id"].as_str().ok_or(Rejected)?;
            let hash = asset["hash"].as_str().ok_or(Rejected)?;
            let named_report = asset["name"] == report::NAME;
            let record = match scope.live(key, hash) {
                Ok(record) => record,
                Err(_) if !named_report => continue,
                Err(error) => return Err(error),
            };
            if !["id", "hash", "mediaType", "bytes", "storageRef", "origin"].iter()
                .all(|field| asset[*field] == record[*field]) {
                if named_report { return Err(Rejected); }
                continue;
            }
            let storage = record["storageRef"].as_str().ok_or(Rejected)?;
            let held = match self.file(&format!("work/studio/assets/{item}/assets/{storage}"), report::MAX_ARCHIVE) {
                Ok(held) => held,
                Err(_) if !named_report => continue,
                Err(error) => return Err(error.into()),
            };
            if Some(held.bytes.len() as u64) != record["bytes"].as_u64()
                || format!("{:x}", Sha256::digest(&held.bytes)) != hash {
                if named_report { return Err(Rejected); }
                continue;
            }
            let parsed = match report::Report::decode(&held.bytes) {
                Ok(parsed) => parsed,
                Err(_) if !named_report => continue,
                Err(_) => return Err(Rejected),
            };
            if parsed.original_sha256 == shown.hash && parsed.original_media_type == shown.media_type {
                if selected.replace(parsed.summary).is_some() { return Err(Rejected); }
            }
        }
        if !current() { return Err(Rejected); }
        self.roots.revalidate()?;
        Ok(selected)
    }

    pub fn managed_asset_thumbnail(
        &self,
        id: &str,
        rev: u64,
        key: &str,
        hash: &str,
    ) -> Result<Vec<u8>> {
        let scope = self.reviewed_asset_scope(id, rev, key, hash)?;
        let record = scope.live(key, hash)?;
        if record["mediaType"].as_str().is_some_and(|m| m.starts_with("image/")) {
            let reference = record["storageRef"].as_str().ok_or(Rejected)?;
            let file = self.file(&format!("work/studio/assets/{id}/assets/{reference}"), 25 * 1024 * 1024)?;
            return verified_raster_thumbnail(record, hash, file.bytes);
        }
        if !record["mediaType"]
            .as_str()
            .is_some_and(|k| k.starts_with("video/"))
            || self.original_exists(id, record)? != Some(true)
        {
            return Err(Rejected);
        }
        let thumb = self.file(
            &format!("work/studio/assets/{id}/assets/thumbnails/{hash}.png"),
            2 * 1024 * 1024,
        )?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(256);
        limits.max_image_height = Some(256);
        limits.max_alloc = Some(4 * 1024 * 1024);
        let mut reader = image::ImageReader::with_format(
            std::io::Cursor::new(&thumb.bytes),
            image::ImageFormat::Png,
        );
        reader.limits(limits);
        let decoded = reader.decode().map_err(|_| Compatibility)?;
        if decoded.width() == 0 || decoded.height() == 0 {
            return Err(Rejected);
        }
        Ok(thumb.bytes)
    }
    pub fn change_managed_asset(
        &mut self,
        _package: &WorkPackage,
        id: &str,
        rev: u64,
        key: &str,
        hash: &str,
        op: WorkAssetAction,
    ) -> Result<()> {
        self.modify_asset(id, rev, key, hash, op)
    }
    #[cfg(test)]
    pub(in super::super::super) fn fixture_asset_change(
        &mut self,
        id: &str,
        rev: u64,
        key: &str,
        hash: &str,
        op: WorkAssetAction,
    ) -> Result<()> {
        self.modify_asset(id, rev, key, hash, op)
    }
    fn modify_asset(
        &mut self,
        id: &str,
        rev: u64,
        key: &str,
        hash: &str,
        op: WorkAssetAction,
    ) -> Result<()> {
        if self.write_unknown {
            return Err(Unknown);
        }
        let mut lease = self.roots.acquire_work_write(id)?;
        let mut scope = self.reviewed_asset_scope(id, rev, key, hash)?;
        let at = scope.index["assets"]
            .as_array()
            .ok_or(Compatibility)?
            .iter()
            .position(|r| r["id"] == key && r["hash"] == hash && r["deletedAt"].is_null())
            .ok_or(Rejected)?;
        match op {
            WorkAssetAction::Rename(text) => {
                let name=text.trim_matches(musebench_core::work::document::js_whitespace);
                if name.is_empty()
                    || text.encode_utf16().count() > 200
                    || text.chars().any(|c| c <= '\u{1f}')
                {
                    return Err(Rejected);
                }
                scope.index["assets"][at]["name"] = name.into();
            }
            WorkAssetAction::Favorite(f) => scope.index["library"][key]["favorite"] = f.into(),
            WorkAssetAction::Remove => {
                if scope.uses.get(key).copied().unwrap_or(0) > 0 {
                    return Err(Rejected);
                }
                scope.index["assets"][at]["deletedAt"] = save::utc().into();
            }
        }
        let bytes = encode(&scope.index, CATALOG_LIMIT)?;
        let dirs = open_or_create_chain(&lease.held[0], &["studio", "assets", id, "assets"])?;
        let done = publish_catalog(&mut lease, &dirs, scope.old.take(), &bytes, &|| true);
        if done.is_err() && lease.dispatched {
            lease.fence_unknown();
            self.write_unknown = true;
            self.viewed = None;
            self.catalog = None;
            return Err(Unknown);
        }
        let _pinned = done?;
        if lease.finish_after_verified_readback().is_err() {
            self.write_unknown = true;
            self.viewed = None;
            self.catalog = None;
            return Err(Unknown);
        }
        if let Some(viewed) = self.viewed.as_mut() {
            viewed.reviewed_media.clear();
            viewed.media_index = None;
        }
        Ok(())
    }
}
