use super::*;
use musebench_core::work::{
    artboard_settings::Options,
    document_print::source::Format,
    waveform::{Decoded, Recipe, Waveform, MAX_SOURCE_BYTES},
};
impl OrdinaryWorkLibrary {
    /// Background-only read. The caller retains its own cancellation/session check; no output device opens.
    pub fn read_video_waveform(
        &self,
        id: &str,
        revision: u64,
        clip_id: &str,
        recipe: Recipe,
        current: impl Fn() -> bool,
        decode: impl FnOnce(&[u8], &str, Recipe) -> Result<Decoded, WorkSaveError>,
    ) -> Result<Waveform, WorkSaveError> {
        use WorkSaveError::Rejected;
        let view = self
            .viewed
            .as_ref()
            .filter(|v| v.id == id && v.revision == revision)
            .ok_or(Rejected)?;
        let clip = view
            .controls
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
            &format!("waveform:{}", clip.id),
            true,
            &current,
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
                let media = saved.assets.get(asset_id).ok_or(Rejected)?;
                if !current() || media.bytes.len() > MAX_SOURCE_BYTES {
                    return Err(Rejected);
                }
                let decoded = decode(&media.bytes, &media.media_type, recipe)?;
                if !current() || !decoded.valid(recipe) {
                    return Err(Rejected);
                }
                self.roots.revalidate()?;
                Ok(Waveform {
                    item: id.into(),
                    revision,
                    clip_id: clip_id.into(),
                    asset_id: asset_id.into(),
                    hash: meta["hash"].as_str().ok_or(Rejected)?.into(),
                    decoded,
                })
            },
        )
    }
}
