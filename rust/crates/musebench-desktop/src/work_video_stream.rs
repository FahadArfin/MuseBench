//! Validated ISO movie headers with independent bounded readers over a pinned file.
//! Only metadata enters memory. The decoder always reads the original handle.
use super::super::container;
use musebench_core::work::document_print::source::{Media, Saved};
use std::{
    collections::BTreeMap,
    fs::File,
    os::windows::fs::FileExt,
    sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering}},
};
use windows::{
    core::{Interface, Result as WinResult, w},
    Win32::{Foundation::{E_ABORT, E_FAIL}, Media::MediaFoundation::*},
};

pub(crate) type Files = BTreeMap<String, Arc<File>>;
pub(crate) type Movies = BTreeMap<String, Arc<Original>>;
const MAX_SIZE: u64 = musebench_core::work::limits::MAX_ASSET_BYTES;

// Preserve order and boundaries for the existing local-track validator. Replace
// payloads with inert atom headers only in this temporary parsing view.
pub(in super::super) fn iso_header(
    len: u64, read: impl Fn(u64, usize) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    iso_header_with_offset(len, read).map(|(header, _)| header)
}

// The compressed metadata view omits mdat payloads. Translate offsets back
// to the original byte stream before applying the audio-only edit overlay.
pub(in super::super) fn iso_header_with_offset(
    len: u64, read: impl Fn(u64, usize) -> Result<Vec<u8>, String>,
) -> Result<(Vec<u8>, u64), String> {
    let mut at = 0u64;
    let mut moov_delta = None;
    let mut metadata = Vec::new();
    let mut count = 0;
    while at < len {
        count += 1;
        if count > 4096 || len - at < 8 {
            return Err("Invalid movie atom list".into());
        }
        let h: [u8; 8] = read(at, 8)?.try_into().map_err(|_| "Truncated movie atom")?;
        let size = u32::from_be_bytes([h[0], h[1], h[2], h[3]]);
        let (header, n) = match size {
            0 => (8, len - at),
            1 => {
                if len - at < 16 { return Err("Truncated movie atom".into()); }
                let extended = read(at + 8, 8)?.try_into().map_err(|_| "Truncated movie atom")?;
                (16, u64::from_be_bytes(extended))
            },
            n => (8, u64::from(n)),
        };
        if n < header || n > len - at {
            return Err("Truncated movie atom".into());
        }
        match &h[4..] {
            b"ftyp" | b"moov" => {
                if n > 16 * 1024 * 1024 || metadata.len() as u64 + n > 17 * 1024 * 1024 {
                    return Err("Movie metadata limit exceeded".into());
                }
                if &h[4..] == b"moov" {
                    let delta = at.checked_sub(metadata.len() as u64).ok_or("Invalid movie offset")?;
                    if moov_delta.replace(delta).is_some() { return Err("Ambiguous movie header".into()); }
                }
                let atom = read(at, n as usize)?;
                if atom.len() != n as usize { return Err("Truncated movie atom".into()); }
                metadata.extend(atom);
            }
            b"mdat" | b"wide" | b"free" | b"skip" => {
                metadata.extend_from_slice(&8u32.to_be_bytes());
                metadata.extend_from_slice(&h[4..]);
            }
            _ => return Err("Only self-contained unfragmented ISO movies are supported".into()),
        };
        at += n;
    }
    Ok((metadata, moov_delta.unwrap_or(0)))
}

#[cfg(test)]
mod header_tests {
    use super::iso_header;

    #[::core::prelude::v1::test]
    fn audio_edit_offset_accounts_for_payloads_only_before_movie() {
        let mut bytes = Vec::new();
        for (name, size) in [(b"ftyp", 16u32), (b"mdat", 37), (b"free", 12), (b"moov", 20), (b"mdat", 44)] {
            bytes.extend(size.to_be_bytes());
            bytes.extend_from_slice(name);
            bytes.resize(bytes.len()+size as usize-8, 0);
        }
        let (header, delta) = super::iso_header_with_offset(bytes.len() as u64,
            |at, n| Ok(bytes[at as usize..at as usize+n].to_vec())).unwrap();
        assert_eq!(delta, 33);
        let pos = header.windows(4).position(|w| w == b"moov").unwrap() + delta as usize;
        assert_eq!(&bytes[pos..pos+4], b"moov");
    }

    #[::core::prelude::v1::test]
    fn movie_header_rejects_short_reads_and_truncated_extended_size() {
        assert!(iso_header(8, |_, _| Ok(vec![0; 7])).is_err());
        let mut extended = vec![0; 8];
        extended[3] = 1;
        assert!(iso_header(8, |_, _| Ok(extended.clone())).is_err());
        assert!(iso_header(16, |at, _| Ok(if at == 0 { extended.clone() } else { vec![0; 7] })).is_err());
        let atom = [0, 0, 0, 8, b'f', b't', b'y', b'p'];
        assert!(iso_header(8, |_, n| Ok(if n == 8 { atom.to_vec() } else { vec![] })).is_ok());
    }

    #[::core::prelude::v1::test]
    fn movie_header_checks_full_metadata_read_and_accepts_extended_atom() {
        let header = [0, 0, 0, 12, b'f', b't', b'y', b'p'];
        assert!(iso_header(12, |_, _| Ok(header.to_vec())).is_err());
        let atom = [0, 0, 0, 1, b'f', b't', b'y', b'p', 0, 0, 0, 0, 0, 0, 0, 16];
        assert_eq!(iso_header(16, |at, n| Ok(atom[at as usize..at as usize + n].to_vec())).unwrap(), atom);
    }
}

pub(crate) struct Original {
    file: Arc<File>,
    len: u64,
    revoked: Arc<AtomicBool>,
    moov_delta: u64,
    pub(in super::super) header: Media,
    pub(in super::super) duration: f64,
    pub(in super::super) audio: bool,
}
impl Drop for Original {
    fn drop(&mut self) {
        self.revoked.store(true, Ordering::Release);
    }
}
impl Original {
    pub(in super::super) fn open(
        file: Arc<File>, media: &str, len: u64, current: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        if !current() || !(1..=MAX_SIZE).contains(&len)
            || !matches!(media, "video/mp4" | "video/quicktime")
            || file.metadata().map_err(|_| "Unavailable original movie")?.len() != len {
            return Err("Invalid size or format for a managed movie".into());
        }
        let (bytes, moov_delta) = iso_header_with_offset(len, |at, n| {
            if !current() || n > 16 * 1024 * 1024
                || at.checked_add(n as u64).is_none_or(|end| end > len) {
                return Err("Invalid movie atom or read cancelled".into());
            }
            let mut data = vec![0u8; n];
            let mut offset = 0;
            while offset < n {
                if !current() { return Err("Movie preparation stopped".into()); }
                let end = (offset + 32768).min(n);
                let read = file.seek_read(&mut data[offset..end], at + offset as u64)
                    .map_err(|_| "Cannot read the original movie")?;
                if read == 0 { return Err("Truncated movie metadata".into()); }
                offset += read;
            }
            Ok(data)
        })?;
        let (video, audio) = container::local_tracks(&bytes)?;
        let duration = container::duration(&bytes)?;
        if !video || !duration.is_finite() || duration <= 0. || duration > 7200. || !current() {
            return Err("Choose a self-contained H.264 movie up to two hours long.".into());
        }
        container::video_display(&bytes)?;
        Ok(Self {
            file, len, duration, audio, moov_delta, revoked: Arc::new(AtomicBool::new(false)),
            header: Media { name: String::new(), media_type: media.into(), bytes },
        })
    }
    // Called only on the private Media Foundation MTA, whose guard must
    // outlive this reader and its callback cleanup. The byte stream retains
    // an Arc to the pinned file; dropping Original revokes subsequent reads.
    // The caller owns the callback and must flush/retire the reader before
    // leaving the apartment. Currentness is checked on both sides of creation.
    pub(in super::super) fn open_reader(
        &self, current: &impl Fn() -> bool, callback: &IMFSourceReaderCallback,
    ) -> Result<IMFSourceReader, String> {
        self.open_audio_reader(current, callback, None)
    }

    pub(in super::super) fn audio_offset(&self) -> u64 { self.moov_delta }

    pub(in super::super) fn open_audio_reader(
        &self, current: &impl Fn() -> bool, callback: &IMFSourceReaderCallback, hide: Option<u64>,
    ) -> Result<IMFSourceReader, String> {
        if !current() || self.revoked.load(Ordering::Acquire) {
            return Err("Movie preparation stopped".into());
        }
        let cursor = super::stream::make_audio(self.file.clone(), 0, self.len,
            self.revoked.clone(), Arc::new(AtomicU64::new(0)), hide);
        let open = || -> WinResult<IMFSourceReader> {
            unsafe {
                let source = MFCreateMFByteStreamOnStream(&cursor)?;
                if source.GetLength()? != self.len { return Err(MF_E_INVALID_STREAM_DATA.into()); }
                source.SetCurrentPosition(0)?;
                if let Ok(attrs) = source.cast::<IMFAttributes>() {
                    let mime = if self.header.media_type == "video/quicktime" {
                        w!("video/quicktime")
                    } else { w!("video/mp4") };
                    attrs.SetString(&MF_BYTESTREAM_CONTENT_TYPE, mime)?;
                }
                let mut options = None;
                MFCreateAttributes(&mut options, 3)?;
                let options = options.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
                options.SetUINT32(&MF_DISABLE_LOCALLY_REGISTERED_PLUGINS, 1)?;
                options.SetUINT32(&MF_LOCAL_PLUGIN_CONTROL_POLICY,
                    MF_PLUGIN_CONTROL_POLICY_USE_APPROVED_PLUGINS.0 as u32)?;
                options.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 0)?;
                options.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, callback)?;
                if !current() { return Err(E_ABORT.into()); }
                let reader = MFCreateSourceReaderFromByteStream(&source, &options)?;
                reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
                if !current() { return Err(E_ABORT.into()); }
                Ok(reader)
            }
        };
        open().map_err(|e| super::video_error(e, "H264/AAC"))
    }
}

pub(in super::super) fn capture(
    saved: &Saved, files: &Files, current: &impl Fn() -> bool,
) -> Result<Movies, String> {
    let mut movies = Movies::new();
    let mut budget = 64usize * 1024 * 1024;
    for (id, file) in files {
        let meta = saved.document["assets"].as_array()
            .and_then(|a| a.iter().find(|a| a["id"] == *id))
            .ok_or("Missing retained movie identity")?;
        let len = meta["bytes"].as_u64().ok_or("Missing movie length")?;
        let media = meta["mediaType"].as_str().ok_or("Missing movie type")?;
        if saved.assets.contains_key(id) { return Err("Ambiguous managed movie".into()); }
        let source = Original::open(file.clone(), media, len, current)?;
        budget = budget.checked_sub(source.header.bytes.capacity())
            .ok_or("Selected movies exceed the metadata budget")?;
        movies.insert(id.clone(), Arc::new(source));
    }
    Ok(movies)
}
