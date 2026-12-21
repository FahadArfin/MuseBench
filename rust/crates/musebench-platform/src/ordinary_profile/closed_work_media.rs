use super::*;
#[path = "closed_work_asset_browser.rs"]
pub(super) mod browser;

use serde_json::{json, Value};
use std::io::Write;
use WorkSaveError::{Compatibility, Rejected, Unknown};
#[path = "closed_work_media_source.rs"]
mod source;
pub(super) use source::Source;
type Result<T> = std::result::Result<T, WorkSaveError>;

const CATALOG_LIMIT: usize = 8 * 1024 * 1024;
pub(super) const MOVIE_LIMIT: u64 = musebench_core::work::limits::MAX_ASSET_BYTES;
pub(super) type MovieFiles = std::collections::BTreeMap<String, std::sync::Arc<File>>;
fn safe_id(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}
fn valid_record(record: &Value) -> bool {
    let Some(id) = record["id"].as_str() else {
        return false;
    };
    let Some(hash) = record["hash"].as_str() else {
        return false;
    };
    let Some(reference) = record["storageRef"].as_str() else {
        return false;
    };
    let Some(ext) = reference.strip_prefix(&format!("originals/{hash}.")) else {
        return false;
    };
    safe_id(id)
        && hash.len() == 64
        && hash
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        && (2..=5).contains(&ext.len())
        && ext
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && matches!(
            record["mediaType"].as_str(),
            Some(
                "image/png"
                    | "image/jpeg"
                    | "image/webp"
                    | "video/mp4"
                    | "video/quicktime"
                    | "video/webm"
                    | "video/x-matroska"
                    | "audio/mpeg"
                    | "audio/wav"
                    | "audio/mp4"
                    | "audio/ogg"
                    | "audio/aac"
                    | "application/zip"
                    | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
                    | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
                    | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
            )
        )
        && record["bytes"]
            .as_u64()
            .is_some_and(|n| (1..=2 * 1024 * 1024 * 1024).contains(&n))
}

fn encode(value: &Value, limit: usize) -> Result<Vec<u8>> {
    let bytes = musebench_core::work::json::js_stringify(value)
        .map_err(|_| Compatibility)?
        .into_bytes();
    if bytes.len() > limit || serde_json::from_slice::<Value>(&bytes).ok().as_ref() != Some(value) {
        return Err(Compatibility);
    }
    Ok(bytes)
}
pub(super) fn open_or_create_chain(root: &DirectoryLease, parts: &[&str]) -> Result<Vec<DirectoryLease>> {
    let mut held = Vec::new();
    for part in parts {
        let parent = held.last().unwrap_or(root);
        let child = match open_relative(&parent.file, part, false, false) {
            Err(ProfileError::MissingEntry) => {
                DirectoryLease::from_file(open_relative(&parent.file, part, true, false)?)?
            }
            other => DirectoryLease::from_file(other?)?,
        };
        check_parent(&parent.facts, &child.facts)?;
        held.push(child);
    }
    Ok(held)
}
fn stage(dir: &File, bytes: &[u8]) -> Result<File> {
    let leaf = format!(".work-asset-{}.tmp", save::random_uuid()?);
    let mut file = nt_open_shared_inner(Some(dir), &leaf, true, true, Some(1), true)?;
    check_regular(&file, file_identity(&file)?)?;
    if file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .is_err()
    {
        let _ = mark_delete_on_close(&file);
        return Err(Rejected);
    }
    Ok(file)
}
pub(super) fn digest_file(f: &File, size: u64) -> Result<[u8; 32]> {
    if f.metadata().map_err(|_| Rejected)?.len() != size {
        return Err(Rejected);
    }
    let mut h = Sha256::new();
    let mut off = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    while off < size {
        let n = (size - off).min(buffer.len() as u64) as usize;
        let read = f.seek_read(&mut buffer[..n], off).map_err(|_| Rejected)?;
        if read == 0 {
            return Err(Rejected);
        }
        h.update(&buffer[..read]);
        off += read as u64;
    }
    Ok(h.finalize().into())
}
pub(super) fn immutable(dir: &File, name: &str, bytes: &[u8]) -> Result<File> {
    let verify = |f: &File| -> Result<()> {
        check_regular(f, file_identity(f)?)?;
        if f.metadata().map_err(|_| Rejected)?.len() != bytes.len() as u64
            || digest_file(f, bytes.len() as u64)? != <[u8; 32]>::from(Sha256::digest(bytes))
        {
            return Err(Rejected);
        }
        Ok(())
    };
    match nt_open_shared(Some(dir), name, false, true, Some(1)) {
        Ok(f) => {
            verify(&f)?;
            return Ok(f);
        }
        Err(ProfileError::MissingEntry) => (),
        Err(e) => return Err(e.into()),
    }
    let staged = stage(dir, bytes)?;
    if super::super::fresh_controller::rename_new(&staged, name).is_err() {
        let _ = mark_delete_on_close(&staged);
        return Err(Rejected);
    }
    drop(staged);
    let pinned = nt_open_shared(Some(dir), name, false, true, Some(1))?;
    verify(&pinned)?;
    Ok(pinned)
}
// Never materialize the original in memory. Read from the same selected
// handle that was probed, checking both cancellation and the content hash.
fn walk_movie(
    file: &File, size: u64, current: &dyn Fn() -> bool,
    mut consume: impl FnMut(&[u8]) -> Result<()>,
) -> Result<[u8; 32]> {
    let identity = file_identity(file)?;
    check_regular(file, identity)?;
    if !(1..=MOVIE_LIMIT).contains(&size)
        || file.metadata().map_err(|_| Rejected)?.len() != size {
        return Err(Rejected);
    }
    let mut digest = Sha256::new();
    let mut scratch = vec![0; 1024 * 1024];
    let mut pos = 0;
    while pos < size {
        if !current() { return Err(Rejected); }
        let len = (size - pos).min(scratch.len() as u64) as usize;
        let n = file.seek_read(&mut scratch[..len], pos).map_err(|_| Rejected)?;
        if n == 0 { return Err(Rejected); }
        digest.update(&scratch[..n]);
        consume(&scratch[..n])?;
        pos += n as u64;
    }
    if !current() || file_identity(file)? != identity
        || file.metadata().map_err(|_| Rejected)?.len() != size {
        return Err(Rejected);
    }
    Ok(digest.finalize().into())
}
pub(super) fn hold_movie(
    library: &OrdinaryWorkLibrary, relative: &str, size: u64, digest: &str,
    current: &dyn Fn() -> bool,
) -> Result<(File, Vec<DirectoryLease>)> {
    let (parent, dirs, leaf) = library.roots.migration_parent(MigrationRoot::Data, relative, false)?;
    let file = nt_open_shared(Some(&parent), &leaf, false, true, Some(1))?;
    if hex(&walk_movie(&file, size, current, |_| Ok(()))?) != digest {
        return Err(Rejected);
    }
    library.roots.revalidate()?;
    Ok((file, dirs))
}
fn immutable_movie(
    dir: &File, name: &str, source: &File, size: u64, digest: &str,
    current: &dyn Fn() -> bool,
) -> Result<File> {
    let checked = |file: File| {
        if hex(&walk_movie(&file, size, current, |_| Ok(()))?) != digest {
            return Err(Rejected);
        }
        Ok(file)
    };
    match nt_open_shared(Some(dir), name, false, true, Some(1)) {
        Ok(file) => return checked(file),
        Err(ProfileError::MissingEntry) => (),
        Err(e) => return Err(e.into()),
    }
    let leaf = format!(".work-asset-{}.tmp", save::random_uuid()?);
    let mut staged = nt_open_shared_inner(Some(dir), &leaf, true, true, Some(1), true)?;
    let copy = (|| -> Result<_> {
        let identity = file_identity(&staged)?;
        check_regular(&staged, identity)?;
        let hash = walk_movie(source, size, current, |chunk| {
            staged.write_all(chunk).map_err(|_| Rejected)
        })?;
        if hex(&hash) != digest { return Err(Rejected); }
        staged.sync_all().map_err(|_| Rejected)?;
        if !current() { return Err(Rejected); }
        super::super::fresh_controller::rename_new(&staged, name).map_err(|_| Rejected)?;
        Ok(identity)
    })();
    if copy.is_err() { let _ = mark_delete_on_close(&staged); }
    let identity = copy?;
    drop(staged);
    let file = nt_open_shared(Some(dir), name, false, true, Some(1))?;
    if file_identity(&file)? != identity { return Err(Rejected); }
    checked(file)
}
impl OrdinaryWorkLibrary {
    pub(super) fn asset_index(&self, id: &str) -> Result<(Option<HeldBytes>, Value)> {
        if !safe_id(id) {
            return Err(Rejected);
        }
        let path = format!("work/studio/assets/{id}/assets/catalog.json");
        let old = match self.file(&path, CATALOG_LIMIT) {
            Ok(f) => Some(f),
            Err(ProfileError::MissingEntry) => None,
            Err(e) => return Err(e.into()),
        };
        let mut index = match &old {
            Some(f) => serde_json::from_slice::<Value>(&f.bytes).map_err(|_| Compatibility)?,
            None => json!({"version":1,"assets":[],"history":[],"library":{}}),
        };
        if index["version"] != 1 {
            return Err(Compatibility);
        }
        if index["history"].is_null() {
            index["history"] = json!([]);
        }
        if index["library"].is_null() {
            index["library"] = json!({});
        }
        let live = index["assets"]
            .as_array()
            .filter(|v| v.len() <= 4096)
            .ok_or(Compatibility)?;
        let history = index["history"]
            .as_array()
            .filter(|v| v.len() <= 4096)
            .ok_or(Compatibility)?;
        if !index["library"].is_object() || !live.iter().chain(history).all(valid_record) {
            return Err(Compatibility);
        }
        Ok((old, index))
    }

}
// The journal may carry richer original-compatible provenance. Its immutable
// asset identity must agree with the live generated catalog record; the
// journal's other fields do not determine a managed path.
fn generated_metadata_matches(record: &Value, reviewed: &Value) -> bool {
    valid_record(record) && record["origin"] == "generated" && record["mediaType"] == "image/png"
        && record["deletedAt"].is_null()
        && ["id","hash","bytes","mediaType","storageRef","width","height"].iter()
            .all(|key| record.get(*key).is_some() && record[*key] == reviewed[*key])
        && record["width"].as_u64().is_some() && record["height"].as_u64().is_some()
        && record["storageRef"] == format!("originals/{}.png", record["hash"].as_str().unwrap_or(""))
}

fn generated_origin(asset: &Value, item: &str, revision: u64) -> Result<Value> {
    let origin = musebench_core::work::document::validate_work_asset_origin(&asset["origin"], "asset.origin")
        .map_err(|_| Rejected)?;
    if origin.is_object() && origin["type"] == "generated"
        && origin["sourceItemId"] == item && origin["sourceRevision"] == revision {
        Ok(origin)
    } else {
        Err(Rejected)
    }
}

pub(super) fn generated_source(bytes: Vec<u8>) -> Result<Source> {
    Source::from_package("Generated image.png".to_owned(), "image/png", bytes, |_, _| Err(Rejected))
}

impl OrdinaryWorkLibrary {
    /// Verify the exact current item and immutable catalog asset and re-decode
    /// the original PNG. Never accept a path supplied by a journal.
    pub(super) fn reviewed_generated_source(&self, item: &str, revision: u64, asset: &Value) -> Result<Source> {
        // Public preview and insertion require the revision-bound provenance
        // issued by the completed provider journal, not the bare catalog row.
        generated_origin(asset, item, revision)?;
        if !self.reviewed_image_job_asset(item, revision, asset)? {
            return Err(Rejected);
        }
        self.checked_generated_source(item, revision, asset)
    }

    fn checked_generated_source(&self, item: &str, revision: u64, asset: &Value) -> Result<Source> {
        if self.write_unknown { return Err(Unknown); }
        let _pinned = self.current_revision(item, revision)?;
        let (_catalog, index) = self.asset_index(item)?;
        let mut matched = index["assets"].as_array().ok_or(Compatibility)?.iter()
            .filter(|record| record["id"] == asset["id"] && record["deletedAt"].is_null());
        let record = matched.next().ok_or(Rejected)?;
        if matched.next().is_some() || !generated_metadata_matches(record, asset) {
            return Err(Rejected);
        }
        let reference = record["storageRef"].as_str().ok_or(Rejected)?;
        let original = self.file(&format!("work/studio/assets/{item}/assets/{reference}"),25 * 1024 * 1024)?;
        if record["bytes"].as_u64() != Some(original.bytes.len() as u64)
            || format!("{:x}", Sha256::digest(&original.bytes)) != record["hash"].as_str().ok_or(Rejected)? {
            return Err(Rejected);
        }
        // Keep the original file and catalog held during decoding.
        let source = generated_source(original.bytes.clone())?;
        let (width, height) = source.size.ok_or(Rejected)?;
        if record["width"] != width || record["height"] != height {
            return Err(Rejected);
        }
        self.roots.revalidate()?;
        Ok(source)
    }

    /// Publish a generated PNG as an app-managed asset, without changing the
    /// document head. The existing content-addressed original, thumbnail and
    /// catalog publication are retained for original-reader compatibility.
    pub fn store_generated_png(&self, item: &str, revision: u64, bytes: Vec<u8>) -> Result<Value> {
        if self.write_unknown { return Err(Unknown); }
        let source = generated_source(bytes)?;
        self.publish_generated_png(item, revision, &source, None)
    }

    pub(super) fn publish_generated_png(&self, item: &str, revision: u64, source: &Source,
        expected_head: Option<[u8; 32]>) -> Result<Value> {
        if self.write_unknown { return Err(Unknown); }
        let mut lease = self.roots.acquire_work_write(item)?;
        let pinned = self.current_revision(item, revision)?;
        if expected_head.is_some_and(|sha| sha != pinned.sha) { return Err(Rejected); }
        let stamp = save::utc();
        let plan = Plan::prepare_generated(self,item,revision,&pinned.snapshot.bytes,source,None,&stamp)?;
        let metadata = plan.records.first().cloned().ok_or(Rejected)?;
        let result = plan.publish(&mut lease,std::slice::from_ref(source),&||true);
        let _held = match result {
            Ok(held) => held,
            Err(_) if lease.dispatched => { lease.fence_unknown(); return Err(Unknown); }
            Err(error) => return Err(error),
        };
        // The journal enriches the bare generated catalog record only after
        // this immutable publication has completed.
        let verified = self.checked_generated_source(item,revision,&metadata);
        if verified.is_err() {
            if lease.dispatched { lease.fence_unknown(); return Err(Unknown); }
            return Err(Rejected);
        }
        lease.finish_after_verified_readback().map_err(|_| Unknown)?;
        Ok(metadata)
    }

    /// Catalog thumbnails have no stored digest. Rebuild from the checked PNG
    /// rather than trusting a replacement derivative.
    pub fn generated_png_preview(&self,item:&str,revision:u64,asset:&Value) -> Result<Vec<u8>> {
        self.reviewed_generated_source(item,revision,asset)?.thumbnail.ok_or(Rejected)
    }
}

fn publish_catalog(
    lease: &mut OrdinaryWorkWriteLease,
    dirs: &[DirectoryLease],
    old: Option<HeldBytes>,
    bytes: &[u8],
    current: &dyn Fn() -> bool,
) -> Result<File> {
    publish_reviewed_catalog(lease,dirs,old,bytes,current,super::super::work_publication::CatalogSlot::Assets)
}
pub(super) fn publish_reviewed_catalog(lease:&mut OrdinaryWorkWriteLease,dirs:&[DirectoryLease],mut old:Option<HeldBytes>,bytes:&[u8],current:&dyn Fn()->bool,slot:super::super::work_publication::CatalogSlot)->Result<File>{
    let leaf=slot.leaf(lease);
    let catalog = dirs.last().ok_or(Rejected)?;
    let tmp = stage(&catalog.file, bytes)?;
    let outcome = (|| {
        let old_id = old
            .as_ref()
            .map(|old| file_identity(&old._file))
            .transpose()?;
        let present =
            match nt_open_shared(Some(&catalog.file), &leaf, false, true, Some(1)) {
                Ok(file) if Some(file_identity(&file)?) == old_id => true,
                Err(ProfileError::MissingEntry) if old_id.is_none() => false,
                _ => return Err(Rejected),
            };
        for dir in dirs {
            dir.revalidate()?;
        }
        lease.revalidate()?;
        if !current() {
            return Err(Rejected);
        }
        lease.mark_dispatched()?;
        drop(old.take());
        if present {
            super::super::work_publication::replace_work_catalog(&tmp,slot,lease)?;
        } else {
            super::super::fresh_controller::rename_new(&tmp, &leaf)
                .map_err(|_| Unknown)?;
        }
        Ok(())
    })();
    if let Err(e) = outcome {
        if !lease.dispatched {
            let _ = mark_delete_on_close(&tmp);
        }
        return Err(e);
    }
    let id = file_identity(&tmp).map_err(|_| Unknown)?;
    drop(tmp);
    let confirmed = nt_open_shared(Some(&catalog.file), &leaf, false, true, Some(1))
        .map_err(|_| Unknown)?;
    if file_identity(&confirmed).ok() != Some(id)
        || digest_file(&confirmed, bytes.len() as u64).ok() != Some(Sha256::digest(bytes).into())
    {
        return Err(Unknown);
    }
    Ok(confirmed)
}
/// Keep the original handles through publication. Only the selection currently
/// being decoded needs a full in-memory buffer, even for a mixed batch.
pub(super) fn selected_batch(
    files: Vec<File>, video: bool, current: &impl Fn() -> bool,
    probe: impl Fn(&[u8], &str) -> Result<source::Probe>,
    probe_movie: impl Fn(&File, &str, u64) -> Result<source::Probe>,
) -> Result<(Vec<Source>,super::MediaBatchSummary)> {
    use crate::services::{WORK_MEDIA_EXTENSIONS, WORK_MEDIA_SELECTION_LIMIT};
    if !(1..=WORK_MEDIA_SELECTION_LIMIT).contains(&files.len()) { return Err(Compatibility); }
    let mut total = 0u64;
    let mut rasters = 0u64;
    let mut selected = Vec::with_capacity(files.len());
    let mut summary=super::MediaBatchSummary::default();
    for (index,file) in files.into_iter().enumerate() {
        if !current() { return Err(Rejected); }
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        let path = normalized_path(&file, 0)?;
        let ext = Path::new(&path).extension().and_then(|s| s.to_str())
            .ok_or(Compatibility)?.to_ascii_lowercase();
        let size = file.metadata().map_err(|_| Rejected)?.len();
        let stream = video && matches!(ext.as_str(), "mp4" | "mov");
        let limit = if stream { MOVIE_LIMIT } else { 64 * 1024 * 1024 };
        if !WORK_MEDIA_EXTENSIONS.contains(&ext.as_str()) {return Err(Rejected);}
        total = total.checked_add(size).filter(|n| *n <= 2 * MOVIE_LIMIT).ok_or(Compatibility)?;
        let raster=matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "webp");
        if raster {
            rasters = rasters.checked_add(size).filter(|n| *n <= 100 * 1024 * 1024).ok_or(Compatibility)?;
        }
        if !(1..=limit).contains(&size) || raster && size>25*1024*1024 {
            summary.skipped.push(index+1);
            continue;
        }
        selected.push((index,file, identity, size, ext));
    }
    let mut digests = std::collections::HashSet::new();
    let mut sources = Vec::with_capacity(selected.len());
    for (index,file, identity, size, ext) in selected {
        if !current() { return Err(Rejected); }
        let input = file.try_clone().map_err(|_| Rejected)?;
        let result = if video {
            Source::read_streaming(input, current, &probe, &probe_movie)
        } else {
            Source::read(input, &probe)
        };
        if !current() || file_identity(&file)? != identity
            || file.metadata().map_err(|_| Rejected)?.len() != size {
            return Err(Rejected);
        }
        // A format failure affects only this item. A lost grant, stale file
        // or uncertain read still aborts the entire publication.
        let mut source=match result {
            Ok(source)=>source,
            Err(Compatibility)=>{summary.skipped.push(index+1);continue;}
            Err(error)=>return Err(error),
        };
        if source.extension != ext && !(ext == "jpeg" && source.extension == "jpg") {
            return Err(Rejected);
        }
        if !digests.insert(source.digest.clone()) {summary.duplicates+=1; continue; }
        // Reuse the streaming copy, which rechecks size, identity and SHA-256
        // against this exact selection for each original it publishes.
        source.bytes = Vec::new();
        source.movie = Some((file, size));
        sources.push(source);
    }
    if sources.is_empty(){return Err(Compatibility);}
    summary.distinct=sources.len();
    summary.skipped.sort_unstable();
    Ok((sources,summary))
}

pub(super) struct Plan {
    records: Vec<Value>,
    additions: Vec<usize>,
    catalog: Option<Vec<u8>>,
    old: Option<HeldBytes>,
    held: Vec<File>,
}
impl Plan {
    pub(super) fn prepare(
        library: &OrdinaryWorkLibrary,
        id: &str,
        snapshot: &[u8],
        sources: &[Source],
        replace: Option<(&str, &str)>,
        stamp: &str,
        current: &dyn Fn() -> bool,
    ) -> Result<Self> {
        Self::prepare_origin(library,id,snapshot,sources,replace,stamp,current,"import",None)
    }

    fn prepare_origin(
        library: &OrdinaryWorkLibrary,
        id: &str,
        snapshot: &[u8],
        sources: &[Source],
        replace: Option<(&str, &str)>,
        stamp: &str,
        current: &dyn Fn() -> bool,
        origin: &'static str,
        expected_id: Option<&str>,
    ) -> Result<Self> {
        let before: Value = serde_json::from_slice(snapshot).map_err(|_| Compatibility)?;
        musebench_core::work::validate_work_document(&before).map_err(|_| Compatibility)?;
        if !safe_id(id) || before["id"] != id
            || !(1..=crate::services::WORK_MEDIA_SELECTION_LIMIT).contains(&sources.len())
            || (replace.is_some() && sources.len() != 1) {
            return Err(Rejected);
        }
        let (old, mut index) = library.asset_index(id)?;
        let mut records = Vec::with_capacity(sources.len());
        let mut additions = Vec::new();
        let mut held = Vec::new();
        for (position, source) in sources.iter().enumerate() {
            if !current() { return Err(Rejected); }
            let (record, existing) = Self::prepare_entry(
                library, id, &mut index, source, replace, stamp, current, origin, expected_id,
            )?;
            if let Some((file, dirs)) = existing {
                held.push(file);
                held.extend(dirs.into_iter().map(|d| d.file));
            } else {
                additions.push(position);
            }
            records.push(record);
        }
        let catalog = if additions.is_empty() { None } else { Some(encode(&index, CATALOG_LIMIT)?) };
        Ok(Self { records, additions, catalog, old, held })
    }

    pub(super) fn prepare_generated(
        library: &OrdinaryWorkLibrary, id: &str, revision: u64, snapshot: &[u8],
        source: &Source, expected: Option<&Value>, stamp: &str,
    ) -> Result<Self> {
        if source.media != "image/png" || source.extension != "png" || source.movie.is_some() {
            return Err(Rejected);
        }
        let expected_id = expected.map(|asset| asset["id"].as_str().ok_or(Rejected)).transpose()?;
        let mut plan = Self::prepare_origin(library,id,snapshot,std::slice::from_ref(source),
            None,stamp,&||true,"generated",expected_id)?;
        if let Some(asset) = expected {
            // Insertion may use only the exact already published asset.
            // A new catalog addition during insertion would be a different grant.
            if plan.catalog.is_some() || plan.records.len() != 1
                || !generated_metadata_matches(&plan.records[0], asset)
                || !library.reviewed_image_job_asset(id, revision, asset)? {
                return Err(Rejected);
            }
            plan.records[0]["origin"] = generated_origin(asset, id, revision)?;
        }
        Ok(plan)
    }

    fn prepare_entry(
        library: &OrdinaryWorkLibrary, id: &str, index: &mut Value, source: &Source,
        replace: Option<(&str, &str)>, stamp: &str, current: &dyn Fn() -> bool,
        origin: &'static str,
        expected_id: Option<&str>,
    ) -> Result<(Value, Option<(File, Vec<DirectoryLease>)>)> {
        let live = index["assets"]
            .as_array()
            .filter(|v| v.len() <= 4096)
            .ok_or(Compatibility)?;
        let history = index["history"]
            .as_array()
            .filter(|v| v.len() <= 4096)
            .ok_or(Compatibility)?;
        // Original file bytes remain content-addressed. Generated jobs have
        // distinct asset identities even if the provider returned identical
        // pixels; insertion must reuse only the exact reviewed job asset.
        let duplicate = live.iter().find(|a| {
            a["hash"] == source.digest && a["origin"] == origin && a["deletedAt"].is_null()
                && (origin == "import" || expected_id.is_some_and(|id| a["id"] == id))
        });
        if let Some(record) = duplicate.filter(|_| replace.is_none()) {
            let storage = record["storageRef"].as_str().ok_or(Compatibility)?;
            let relative = format!("work/studio/assets/{id}/assets/{storage}");
            let stored = if let Some((_, size)) = &source.movie {
                if record["bytes"] != *size || record["mediaType"] != source.media
                    || storage != format!("originals/{}.{}", source.digest, source.extension) {
                    return Err(Rejected);
                }
                hold_movie(library, &relative, *size, &source.digest, current)?
            } else {
                let stored = library.file(&relative, source.bytes.len())?;
                if stored.bytes != source.bytes { return Err(Rejected); }
                (stored._file, stored._dirs)
            };
            return Ok((Self::plain(record), Some(stored)));
        }
        if replace.is_none() && (live.len() >= 4096 || live.iter().filter(|v| v["deletedAt"].is_null()).count() >= 256) {
            return Err(Rejected);
        }
        let (key, position) = match replace {
            Some((key, hash)) => {
                let pos = live
                    .iter()
                    .position(|r| r["id"] == key && r["hash"] == hash && r["deletedAt"].is_null())
                    .ok_or(Rejected)?;
                (key.to_owned(), Some(pos))
            }
            None => (save::random_uuid()?, None),
        };
        let size = source.movie.as_ref().map_or(source.bytes.len() as u64, |(_, len)| *len);
        let mut record = json!({"id":key,"hash":source.digest,"name":source.name,"mediaType":source.media,"bytes":size,"storageRef":format!("originals/{}.{}",source.digest,source.extension),"origin":origin});
        if let Some((w, h)) = source.size {
            record["width"] = w.into();
            record["height"] = h.into();
        }
        if let Some(duration) = source.duration {
            record["duration"] = serde_json::from_str(
                &musebench_core::work::json::js_stringify(&json!(duration))
                    .map_err(|_| Rejected)?,
            )
            .map_err(|_| Rejected)?;
        }
        if let Some(pos) = position {
            let prev = &live[pos];
            if prev["hash"] != record["hash"]
                && !history
                    .iter()
                    .any(|r| r["id"] == prev["id"] && r["hash"] == prev["hash"])
            {
                if history.len() >= 4096 {
                    return Err(Rejected);
                }
                let prev = prev.clone();
                index["history"].as_array_mut().unwrap().push(prev);
            }
            index["assets"][pos] = record.clone();
        } else {
            index["assets"].as_array_mut().unwrap().push(record.clone());
        }
        if index["library"][&key].is_null() {
            index["library"][&key] = json!({"addedAt":stamp,"favorite":false});
        }
        Ok((record, None))
    }
    fn plain(record: &Value) -> Value {
        let mut result = json!({});
        for k in [
            "id",
            "hash",
            "name",
            "mediaType",
            "bytes",
            "storageRef",
            "width",
            "height",
            "duration",
            "origin",
        ] {
            if let Some(v) = record.get(k) {
                result[k] = v.clone();
            }
        }
        result
    }
    pub(super) fn authored(
        &self,
        before: &[u8],
        id: &str,
        prev: u64,
        rev: u64,
        stamp: &str,
    ) -> Result<Vec<u8>> {
        let mut d: Value = serde_json::from_slice(before).map_err(|_| Compatibility)?;
        if d["id"] != id || d["revision"] != prev {
            return Err(Rejected);
        }
        let assets = d["assets"].as_array_mut().ok_or(Compatibility)?;
        for record in &self.records {
            if let Some(current) = assets.iter_mut().find(|r| r["id"] == record["id"]) {
                *current = record.clone();
            } else {
                assets.push(record.clone());
            }
        }
        d["revision"] = rev.into();
        d["updatedAt"] = stamp.into();
        musebench_core::work::validate_work_document(&d).map_err(|_| Compatibility)?;
        encode(&d, 16 * 1024 * 1024)
    }
    pub(super) fn publish(
        mut self,
        lease: &mut OrdinaryWorkWriteLease,
        sources: &[Source],
        current: &dyn Fn() -> bool,
    ) -> Result<Vec<File>> {
        if !current() || self.records.len() != sources.len() { return Err(Rejected); }
        let mut grants = std::mem::take(&mut self.held);
        let Some(bytes) = self.catalog.take() else {
            if let Some(existing) = self.old {
                grants.push(existing._file);
                grants.extend(existing._dirs.into_iter().map(|d| d.file));
            }
            return Ok(grants);
        };
        if !current() {
            return Err(Rejected);
        }
        lease.revalidate()?;
        let dirs = open_or_create_chain(
            &lease.held[0],
            &["studio", "assets", &lease.item_id, "assets"],
        )?;
        let catalog = dirs.last().ok_or(Rejected)?;
        for &position in &self.additions {
            if !current() { return Err(Rejected); }
            let source = sources.get(position).ok_or(Rejected)?;
            self.publish_original(catalog, source, current, &mut grants)?;
        }
        let confirmed = publish_catalog(lease, &dirs, self.old.take(), &bytes, current)?;
        grants.push(confirmed);
        grants.extend(dirs.into_iter().map(|d| d.file));
        Ok(grants)
    }

    fn publish_original(
        &self, catalog: &DirectoryLease, source: &Source, current: &dyn Fn() -> bool,
        grants: &mut Vec<File>,
    ) -> Result<()> {
        let originals = open_or_create_chain(catalog, &["originals"])?;
        let leaf = format!("{}.{}", source.digest, source.extension);
        grants.push(if let Some((file, len)) = &source.movie {
            immutable_movie(&originals[0].file, &leaf, file, *len, &source.digest, current)?
        } else {
            immutable(&originals[0].file, &leaf, &source.bytes)?
        });
        grants.extend(originals.into_iter().map(|d| d.file));
        if let Some(thumbnail) = &source.thumbnail {
            let thumbs = open_or_create_chain(catalog, &["thumbnails"])?;
            // Preserve the original application's preview when a previously admitted original
            // is relinked. Windows and Chromium can encode identical pixels differently.
            let leaf = format!("{}.png", source.digest);
            let prior_verified = self
                .old
                .as_ref()
                .and_then(|f| serde_json::from_slice::<Value>(&f.bytes).ok())
                .is_some_and(|i| {
                    ["assets", "history"].iter().any(|k| {
                        i[*k]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|r| r["hash"] == source.digest))
                    })
                });
            let thumb = if !prior_verified {
                immutable(&thumbs[0].file, &leaf, thumbnail)?
            } else {
                match nt_open_shared(Some(&thumbs[0].file), &leaf, false, true, Some(1)) {
                    Ok(f) => {
                        check_regular(&f, file_identity(&f)?)?;
                        let len = f.metadata().map_err(|_| Rejected)?.len();
                        if len == 0 || len > 2 * 1024 * 1024 {
                            return Err(Rejected);
                        }
                        let mut data = Vec::with_capacity(len as usize);
                        // The file can change after metadata is sampled. Bound the read
                        // itself and reject a changed length before decoding.
                        (&f).take(2 * 1024 * 1024 + 1).read_to_end(&mut data).map_err(|_| Rejected)?;
                        if data.len() as u64 != len {
                            return Err(Rejected);
                        }
                        if image::ImageReader::with_format(
                            std::io::Cursor::new(data),
                            image::ImageFormat::Png,
                        )
                        .into_dimensions()
                        .ok()
                        .is_none_or(|(w, h)| w == 0 || w > 256 || h == 0 || h > 256)
                        {
                            return Err(Rejected);
                        }
                        f
                    }
                    Err(ProfileError::MissingEntry) => {
                        immutable(&thumbs[0].file, &leaf, thumbnail)?
                    }
                    Err(e) => return Err(e.into()),
                }
            };
            grants.push(thumb);
            grants.extend(thumbs.into_iter().map(|d| d.file));
        }
        Ok(())
    }
}
