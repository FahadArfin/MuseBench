//! File-backed waveform decode; source identity/leases are retained by the platform caller.
use super::*;
use std::{
    fs::File,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
};
#[path = "work_waveform_source.rs"]
mod source;
use super::super::footage::stream;
#[path = "work_waveform_vorbis.rs"]
mod vorbis;
pub(crate) fn decode_file(
    file: &File,
    media_type: &str,
    bytes: u64,
    recipe: Recipe,
    current: &(impl Fn() -> bool + Sync),
) -> Result<Decoded, String> {
    if bytes == 0
        || bytes > 2 * 1024 * 1024 * 1024
        || (recipe == Recipe::SourceFirstChannel && bytes > MAX_SOURCE_BYTES as u64)
        || !current()
    {
        return Err("Waveform source size limit or cancellation".into());
    }
    let deadline = Instant::now() + Duration::from_secs(45);
    let alive = || current() && Instant::now() < deadline;
    let ogg_or_matroska = matches!(media_type, "audio/ogg" | "video/webm" | "video/x-matroska");
    let timing = if ogg_or_matroska {
        None
    } else {
        Some(source::inspect(file, bytes, media_type, &alive)?)
    };
    if timing
        .as_ref()
        .is_some_and(|(duration, _)| !duration.is_finite() || *duration <= 0. || *duration > 7200.)
    {
        return Err("Waveform supports source media up to two hours".into());
    }
    // Preserve the exact PCM first-channel converter for this original inspector recipe.
    if media_type == "audio/wav" && recipe == Recipe::SourceFirstChannel {
        use std::os::windows::fs::FileExt;
        let mut buffer = vec![0; bytes as usize];
        let mut done = 0;
        while done < buffer.len() {
            if !alive() {
                return Err("Waveform read cancelled".into());
            }
            let end = (done + 32768).min(buffer.len());
            let n = file
                .seek_read(&mut buffer[done..end], done as u64)
                .map_err(|_| "Waveform source read failed")?;
            if n == 0 {
                return Err("Truncated waveform source".into());
            }
            done += n;
        }
        return super::decode(&buffer, media_type, recipe, &alive);
    }
    let file = Arc::new(
        file.try_clone()
            .map_err(|_| "Waveform source handle unavailable")?,
    );
    let revoked = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicBool::new(false));
    struct Finish(Arc<AtomicBool>, Arc<AtomicBool>);
    impl Drop for Finish {
        fn drop(&mut self) {
            self.1.store(true, Ordering::Release);
            self.0.store(true, Ordering::Release);
        }
    }
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::Acquire) {
                if !alive() {
                    revoked.store(true, Ordering::Release);
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        let _finish = Finish(done.clone(), revoked.clone());
        std::thread::Builder::new()
            .name("Work held waveform".into())
            .spawn_scoped(scope, || {
                let current = || !revoked.load(Ordering::Acquire) && alive();
                let Some((duration, trim)) = timing else {
                    return vorbis::decode(
                        file,
                        bytes,
                        media_type,
                        recipe,
                        revoked.clone(),
                        deadline,
                        &current,
                    );
                };
                // The scoped worker owns the COM/MF apartment guard. Reader,
                // callback and byte-stream locals are released on this worker
                // before the guard shuts down MF and uninitializes COM. The
                // stream retains the cloned file through Arc; cancellation
                // revokes reads and the caller joins this worker before return.
                let _mta = super::super::h264::Mta::open()?;
                let source = stream::make_audio(
                    file,
                    0,
                    bytes,
                    revoked.clone(),
                    Arc::new(AtomicU64::new(0)),
                    trim.hide,
                );
                let (requests, callback) = super::super::footage::asynchronous::Requests::new()?;
                let create = || -> windows::core::Result<IMFSourceReader> {
                    unsafe {
                        let bytes = MFCreateMFByteStreamOnStream(&source)?;
                        let mut attributes = None;
                        MFCreateAttributes(&mut attributes, 1)?;
                        let attributes =
                            attributes.ok_or(windows::core::Error::from(E_INVALIDARG))?;
                        attributes.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &callback)?;
                        let reader = MFCreateSourceReaderFromByteStream(&bytes, Some(&attributes))?;
                        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
                        Ok(reader)
                    }
                };
                let reader = create().map_err(|e| {
                    format!("Windows held waveform stream unavailable ({})", e.code())
                })?;
                super::read_reader(reader, requests, recipe, duration, trim, &current)
            })
            .map_err(|_| "Waveform decoder thread unavailable")?
            .join()
            .map_err(|_| "Waveform decoder stopped")?
    })
}
