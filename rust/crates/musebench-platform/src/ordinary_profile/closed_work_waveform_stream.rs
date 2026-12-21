//! Streaming authority for immutable managed waveform sources; never opens a caller path.
use super::*;
use serde_json::Value;
use musebench_core::work::{
    artboard_settings::Options,
    document_print::source::Format,
    waveform::{Decoded, Recipe, Waveform, MAX_SOURCE_BYTES},
};
use std::{
    io::{Read, Seek, SeekFrom},
    time::{Duration, Instant},
};
impl OrdinaryWorkLibrary {
    pub fn read_video_waveform_stream(
        &self,
        id: &str,
        revision: u64,
        clip_id: &str,
        recipe: Recipe,
        current: impl Fn() -> bool,
        decode: impl FnOnce(&File, &str, u64, Recipe) -> Result<Decoded, WorkSaveError>,
    ) -> Result<Waveform, WorkSaveError> {
        use WorkSaveError::Rejected;
        let end = Instant::now() + Duration::from_secs(120);
        let live = || current() && Instant::now() < end;
        let view = self
            .viewed
            .as_ref()
            .filter(|v| v.id == id && v.revision == revision)
            .ok_or(Rejected)?;
        view.controls
            .timeline
            .as_ref()
            .and_then(|t| t.clip(clip_id))
            .filter(|c| matches!(c.kind.as_str(), "audio" | "video"))
            .ok_or(Rejected)?;
        self.with_saved_content(
            id,
            revision,
            Format::VideoMp4,
            &Options::default(),
            "waveform-metadata",
            true,
            &live,
            |saved| {
                let c = saved.document["data"]["tracks"]
                    .as_array()
                    .ok_or(Rejected)?
                    .iter()
                    .flat_map(|t| t["clips"].as_array().into_iter().flatten())
                    .find(|c| {
                        c["id"] == clip_id && matches!(c["kind"].as_str(), Some("audio" | "video"))
                    })
                    .ok_or(Rejected)?;
                let asset_id = c["assetId"].as_str().ok_or(Rejected)?;
                let meta = saved.document["assets"]
                    .as_array()
                    .ok_or(Rejected)?
                    .iter()
                    .find(|a| a["id"] == asset_id)
                    .ok_or(Rejected)?;
                let hash = meta["hash"].as_str().ok_or(Rejected)?;
                let media = meta["mediaType"].as_str().ok_or(Rejected)?;
                let ext = match media {
                    "audio/wav" => "wav",
                    "audio/mp4" => "m4a",
                    "video/mp4" => "mp4",
                    "video/quicktime" => "mov",
                    "audio/mpeg" => "mp3",
                    "audio/aac" => "aac",
                    "audio/ogg" => "ogg",
                    "video/webm" => "webm",
                    "video/x-matroska" => "mkv",
                    _ => return Err(WorkSaveError::Compatibility),
                };
                let size = meta["bytes"]
                    .as_u64()
                    .filter(|n| *n > 0 && *n <= 2 * 1024 * 1024 * 1024)
                    .ok_or(Rejected)?;
                if recipe == Recipe::SourceFirstChannel && size > MAX_SOURCE_BYTES as u64 {
                    return Err(Rejected);
                }
                if !musebench_core::protocol::valid_identifier(id)
                    || !musebench_core::protocol::valid_identifier(asset_id)
                    || hash.len() != 64
                    || !hash
                        .bytes()
                        .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
                {
                    return Err(Rejected);
                }
                let storage = format!("originals/{hash}.{ext}");
                if meta["storageRef"] != storage {
                    return Err(Rejected);
                }
                let base = format!("work/studio/assets/{id}/assets");
                let catalog = self.file(&format!("{base}/catalog.json"), 8 * 1024 * 1024)?;
                let index: Value = serde_json::from_slice(&catalog.bytes).map_err(|_| Rejected)?;
                if index["version"] != 1 {
                    return Err(Rejected);
                }
                let live_rows = index["assets"]
                    .as_array()
                    .filter(|a| a.len() <= 4096)
                    .ok_or(Rejected)?;
                let history = match index.get("history") {
                    None => &[][..],
                    Some(v) => v
                        .as_array()
                        .filter(|a| a.len() <= 4096)
                        .ok_or(Rejected)?
                        .as_slice(),
                };
                let row = live_rows
                    .iter()
                    .chain(history)
                    .find(|a| a["id"] == asset_id && a["hash"] == hash)
                    .ok_or(Rejected)?;
                if ["hash", "storageRef", "mediaType", "bytes"]
                    .iter()
                    .any(|k| row[*k] != meta[*k])
                {
                    return Err(Rejected);
                }
                let (parent, _dirs, name) = self.roots.migration_parent(
                    MigrationRoot::Data,
                    &format!("{base}/{storage}"),
                    false,
                )?;
                let mut file = nt_open_shared(Some(&parent), &name, false, true, Some(1))?;
                let identity = file_identity(&file)?;
                check_regular(&file, identity)?;
                if file.metadata().map_err(|_| Rejected)?.len() != size {
                    return Err(Rejected);
                }
                let mut digest = Sha256::new();
                let mut scratch = vec![0; 1024 * 1024];
                let mut left = size;
                while left > 0 {
                    if !live() {
                        return Err(Rejected);
                    }
                    let n = (left as usize).min(scratch.len());
                    file.read_exact(&mut scratch[..n]).map_err(|_| Rejected)?;
                    digest.update(&scratch[..n]);
                    left -= n as u64;
                }
                if format!("{:x}", digest.finalize()) != hash || !live() {
                    return Err(Rejected);
                }
                file.seek(SeekFrom::Start(0)).map_err(|_| Rejected)?;
                let decoded = decode(&file, media, size, recipe)?;
                if !live()
                    || !decoded.valid(recipe)
                    || file_identity(&file)? != identity
                    || file.metadata().map_err(|_| Rejected)?.len() != size
                {
                    return Err(Rejected);
                }
                self.roots.revalidate()?;
                Ok(Waveform {
                    item: id.into(),
                    revision,
                    clip_id: clip_id.into(),
                    asset_id: asset_id.into(),
                    hash: hash.into(),
                    decoded,
                })
            },
        )
    }
}
