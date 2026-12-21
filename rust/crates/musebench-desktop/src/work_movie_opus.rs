//! Opus fallback for a held WebM or MKV selection. The platform keeps the
//! identity and read lease alive. Never resolve a path or reopen the asset.
use super::{aac, footage, h264, matroska::Movie};
use std::{
    fs::File,
    os::windows::fs::FileExt,
    time::{Instant, SystemTime},
};

const MAX_MOVIE: u64 = 64 * 1024 * 1024;
const MAX_PCM: usize = 64 * 1024 * 1024 - 44;

pub(super) fn eligible(media: &str, len: u64) -> bool {
    matches!(media, "video/webm" | "video/x-matroska") && (1..=MAX_MOVIE).contains(&len)
}

fn stamp(file: &File, len: u64) -> Result<SystemTime, String> {
    let meta = file.metadata().map_err(|_| "Movie source unavailable")?;
    if !meta.is_file() || meta.len() != len {
        return Err("Movie source changed".into());
    }
    meta.modified().map_err(|_| "Movie modification time unavailable".into())
}

pub(super) struct Track<'a> {
    file: &'a File,
    modified: SystemTime,
    bytes: Vec<u8>,
    pub(super) movie: Movie,
}

impl<'a> Track<'a> {
    pub(super) fn fallback(
        file: &'a File,
        len: u64,
        media: &str,
        current: &impl Fn() -> bool,
        vorbis_error: String,
    ) -> Result<Self, String> {
        if !eligible(media, len) || !current() {
            return Err("Opus movie exceeds 64 MiB or read was cancelled".into());
        }
        let modified = stamp(file, len)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len as usize).map_err(|_| "Movie allocation failed")?;
        let mut block = [0; 32768];
        // Duplicate file handles can share a cursor with the preceding Vorbis
        // reader. Start from byte zero and use explicit offsets throughout.
        while bytes.len() < len as usize {
            if !current() {
                return Err("Movie read cancelled".into());
            }
            let n = block.len().min(len as usize - bytes.len());
            let read = file.seek_read(&mut block[..n], bytes.len() as u64)
                .map_err(|_| "Movie read failed")?;
            if read == 0 {
                return Err("Truncated movie selection".into());
            }
            bytes.extend_from_slice(&block[..read]);
        }
        if !current() || modified != stamp(file, len)? {
            return Err("Movie changed or read was cancelled".into());
        }
        let inspected = footage::inspect(&bytes, media);
        if !current() {
            return Err("Movie inspection cancelled".into());
        }
        // The original decoder may have rejected an otherwise valid Vorbis
        // movie, for example when a WAV would exceed its size limit.
        let Ok(Some(movie)) = inspected else { return Err(vorbis_error) };
        if movie.audio != Some("Opus") {
            return Err(vorbis_error);
        }
        if movie.audio_rate != 48_000 || !(1..=2).contains(&movie.audio_channels) {
            return Err("Choose a supported mono or stereo Opus movie".into());
        }
        Ok(Self { file, modified, bytes, movie })
    }

    /// Called only on a dedicated worker. Both waveform and soundtrack use the
    /// same video clock, gaps, codec delay and discard padding as movie export.
    pub(super) fn visit(
        &self,
        deadline: Instant,
        current: &impl Fn() -> bool,
        push: impl FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        if !current() || Instant::now() >= deadline {
            return Err("Opus read cancelled".into());
        }
        {
            let _mta = h264::Mta::open()?;
            aac::visit_matroska(&self.bytes, &self.movie, deadline, current, push)?;
        }
        if !current() || Instant::now() >= deadline
            || stamp(self.file, self.bytes.len() as u64)? != self.modified
        {
            return Err("Movie changed or Opus read was cancelled".into());
        }
        Ok(())
    }
}

pub(super) fn extract(
    file: &File,
    len: u64,
    media: &str,
    deadline: Instant,
    current: &(impl Fn() -> bool + Sync),
    vorbis_error: String,
) -> Result<(Vec<u8>, u32, u16), String> {
    std::thread::scope(|scope| {
        std::thread::Builder::new()
            .name("Work Opus soundtrack".into())
            .spawn_scoped(scope, || {
                let track = Track::fallback(file, len, media, current, vorbis_error)?;
                let mut pcm = Vec::new();
                track.visit(deadline, current, |block| {
                    let end = pcm.len().checked_add(block.len())
                        .filter(|&n| n <= MAX_PCM)
                        .ok_or("Decoded WAV exceeds 64 MiB")?;
                    if end > pcm.capacity() {
                        let capacity = end.max(pcm.capacity().saturating_mul(2))
                            .clamp(65_536, MAX_PCM);
                        pcm.try_reserve_exact(capacity - pcm.len())
                            .map_err(|_| "Soundtrack allocation failed")?;
                    }
                    pcm.extend_from_slice(block);
                    Ok(())
                })?;
                if pcm.is_empty() || !current() {
                    return Err("No usable Opus soundtrack".into());
                }
                Ok((pcm, track.movie.audio_rate, track.movie.audio_channels as u16))
            })
            .map_err(|_| "Windows soundtrack reader could not start")?
            .join()
            .map_err(|_| "Windows soundtrack reader stopped")?
    })
}
