//! Decode self-contained managed footage sequentially on the encoder's MTA.
use super::{container::{local_tracks, video_display, Rotation}, matroska::Movie};
use image::{Rgba, RgbaImage};
#[path = "work_video_stream.rs"]
pub(super) mod movies;
#[path = "work_waveform_stream.rs"]
pub(super) mod stream;
#[path = "work_video_async.rs"]
pub(super) mod asynchronous;
use std::time::Instant;
use windows::{
    core::{Interface, Result as WinResult, w},
    Win32::{
        Foundation::{E_ABORT, E_FAIL, E_INVALIDARG, REGDB_E_CLASSNOTREG},
        Media::MediaFoundation::*,
        UI::Shell::SHCreateMemStream,
    },
};
const MAX_BYTES: usize = 64 * 1024 * 1024;
const EBML: &[u8] = &[0x1a, 0x45, 0xdf, 0xa3];

fn err(e: windows::core::Error) -> String {
    format!("Windows could not decode the original movie ({})", e.code())
}

fn video_error(e: windows::core::Error, codec: &str) -> String {
    let code = e.code();
    if code == E_ABORT {
        "Movie decoding stopped".into()
    } else if code == MF_E_TOPO_CODEC_NOT_FOUND {
        format!("The Windows {codec} decoder is unavailable on this device ({code}).")
    } else if code == REGDB_E_CLASSNOTREG {
        format!("A required Windows media component for {codec} is unavailable on this device ({code}).")
    } else if code == MF_E_UNSUPPORTED_BYTESTREAM_TYPE {
        format!("Windows Media Foundation cannot open this movie container on this device ({code}).")
    } else if code == MF_E_INVALIDMEDIATYPE || code == MF_E_TOPO_CANNOT_CONNECT || code == MF_E_UNSUPPORTED_FORMAT {
        format!("Windows cannot decode this {codec} profile as NV12 video ({code}).")
    } else if code == MF_E_INVALID_FILE_FORMAT || code == MF_E_INVALID_STREAM_DATA {
        format!("The {codec} movie contains invalid or truncated data ({code}).")
    } else if code == E_INVALIDARG {
        format!("The {codec} stream format, dimensions or pixel layout do not match the supported movie header.")
    } else {
        err(e)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Geometry { Valid, Odd, Invalid }

fn geometry(w: usize, h: usize, expected: Option<(u32, u32)>) -> Geometry {
    if !(2..=8192).contains(&w) || !(2..=8192).contains(&h)
        || w * h > 16_777_216
        || expected.is_some_and(|size| size != (w as u32, h as u32))
    {
        Geometry::Invalid
    } else if w % 2 != 0 || h % 2 != 0 {
        Geometry::Odd
    } else {
        Geometry::Valid
    }
}

fn dimensions(w: usize, h: usize) -> bool {
    geometry(w, h, None) == Geometry::Valid
}

#[cfg(test)]
mod geometry_tests {
    use super::{geometry, Geometry};

    #[test]
    fn classifies_odd_and_mismatched_dimensions() {
        assert_eq!(geometry(1921, 1080, Some((1921, 1080))), Geometry::Odd);
        assert_eq!(geometry(1920, 1081, None), Geometry::Odd);
        assert_eq!(geometry(1921, 1080, Some((1920, 1080))), Geometry::Invalid);
        assert_eq!(geometry(1920, 1080, Some((1920, 1080))), Geometry::Valid);
        assert_eq!(geometry(8193, 1080, None), Geometry::Invalid);
    }
}

/// Bind the managed MIME to the actual self-contained header before any codec
/// sees the file. EBML is never a fallback for a rejected ISO movie or vice versa.
pub(super) fn inspect(bytes: &[u8], media: &str) -> Result<Option<Movie>, String> {
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err("Select a nonempty source movie up to 64 MiB.".into());
    }
    match media {
        "video/mp4" | "video/quicktime" => {
            let (video, _) = local_tracks(bytes)?;
            if !video { return Err("Video clip requires an original H.264 stream".into()); }
            Ok(None)
        }
        "video/webm" | "video/x-matroska" => {
            if !bytes.starts_with(EBML) {
                return Err("The selected WebM or MKV has no EBML header.".into());
            }
            let movie = super::matroska::movie(bytes)?;
            if movie.webm != (media == "video/webm") {
                return Err("The managed video type does not match the WebM or Matroska header.".into());
            }
            if !matches!(movie.video, "VP8" | "VP9" | "H264")
                || (movie.webm && movie.video == "H264")
                || !matches!(movie.audio, None | Some("Vorbis" | "Opus"))
                || !dimensions(movie.width as usize, movie.height as usize)
                || !movie.duration.is_finite() || movie.duration <= 0. || movie.duration > 7200.
            {
                return Err("The WebM or MKV declares unsupported tracks, dimensions or duration.".into());
            }
            Ok(Some(movie))
        }
        _ => Err("Choose a managed MP4, MOV, WebM or MKV video clip.".into()),
    }
}

/// A bounded in-memory copy of the held bytes. No source URL, filename,
/// application plugin, external decoder command or path participates.
fn movie_reader(bytes: &[u8], movie: &Movie, active: &impl Fn() -> bool, callback: &IMFSourceReaderCallback) -> Result<IMFSourceReader, String> {
    if !active() { return Err("Media preparation cancelled".into()); }
    let open = || -> WinResult<IMFSourceReader> {
        unsafe {
            let stream = SHCreateMemStream(Some(bytes)).ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            let source = MFCreateMFByteStreamOnStream(&stream)?;
            if source.GetLength()? != bytes.len() as u64 { return Err(MF_E_INVALID_STREAM_DATA.into()); }
            if !active() { return Err(E_ABORT.into()); }
            source.SetCurrentPosition(0)?;
            // Only static MIME hints derived from the validated DocType are allowed.
            if let Ok(attrs) = source.cast::<IMFAttributes>() {
                let mime = if movie.webm { w!("video/webm") } else { w!("video/x-matroska") };
                attrs.SetString(&MF_BYTESTREAM_CONTENT_TYPE, mime)?;
            }
            let mut options = None;
            MFCreateAttributes(&mut options, 3)?;
            let options = options.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            options.SetUINT32(&MF_DISABLE_LOCALLY_REGISTERED_PLUGINS, 1)?;
            options.SetUINT32(&MF_LOCAL_PLUGIN_CONTROL_POLICY, MF_PLUGIN_CONTROL_POLICY_USE_APPROVED_PLUGINS.0 as u32)?;
            options.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 0)?;
            options.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, callback)?;
            let reader = MFCreateSourceReaderFromByteStream(&source, &options)?;
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            if !active() { return Err(E_ABORT.into()); }
            Ok(reader)
        }
    };
    open().map_err(|e| video_error(e, movie.video))
}

/// The audio reader uses a separate cursor over the same checked movie bytes.
pub(super) fn reader_for_movie(
    bytes: &[u8], webm: bool, active: &impl Fn() -> bool, callback: &IMFSourceReaderCallback,
) -> Result<IMFSourceReader, String> {
    if !active() { return Err("Media preparation cancelled".into()); }
    let media = if webm { "video/webm" } else { "video/x-matroska" };
    let movie = inspect(bytes, media)?.ok_or("Missing Matroska video header")?;
    movie_reader(bytes, &movie, active, callback)
}

pub(super) fn byte_reader(bytes: &[u8], active: &impl Fn() -> bool, callback: &IMFSourceReaderCallback) -> Result<IMFSourceReader, String> {
    audio_byte_reader(bytes, active, callback, None)
}

pub(super) fn audio_byte_reader(
    bytes: &[u8], active: &impl Fn() -> bool, callback: &IMFSourceReaderCallback, hide: Option<u64>,
) -> Result<IMFSourceReader, String> {
    if !active() { return Err("Media preparation cancelled".into()); }
    let parts: [&[u8]; 3] = if let Some(at) = hide {
        let index = usize::try_from(at).map_err(|_| "Invalid audio edit offset")?;
        let end = index.checked_add(4).ok_or("Invalid audio edit offset")?;
        if bytes.get(index..end) != Some(b"edts") { return Err("Invalid audio edit offset".into()); }
        [&bytes[..index], b"free", &bytes[end..]]
    } else { [bytes, &[], &[]] };
    if bytes.starts_with(EBML) {
        return Err("WebM and MKV require a checked Matroska movie reader.".into());
    }
    let open = || -> WinResult<_> {
        unsafe {
            let temp = MFCreateTempFile(
                MF_ACCESSMODE_READWRITE,
                MF_OPENMODE_DELETE_IF_EXIST,
                MF_FILEFLAGS_NONE,
            )?;
            for piece in parts.into_iter().flat_map(|part| part.chunks(1024 * 1024)) {
                if !active() { return Err(windows::Win32::Foundation::E_ABORT.into()); }
                if temp.Write(piece)? as usize != piece.len() {
                    return Err(windows::Win32::Foundation::E_FAIL.into());
                }
            }
            temp.SetCurrentPosition(0)?;
            let wrapper = MFCreateMFByteStreamWrapper(&temp)?;
            // Request coded frames. The native display transform is applied
            // once while unpacking NV12, including when a decoder drops its tag.
            let mut options = None;
            MFCreateAttributes(&mut options, 1)?;
            let options = options.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            options.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 0)?;
            options.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, callback)?;
            let r = MFCreateSourceReaderFromByteStream(&wrapper, &options)?;
            r.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            Ok(r)
        }
    };
    open().map_err(err)
}

fn check_rotation(ty: &IMFMediaType, rotation: Rotation) -> WinResult<()> {
    match unsafe { ty.GetUINT32(&MF_MT_VIDEO_ROTATION) } {
        // Some source readers expose only the unrotated storage type.
        Err(e) if e.code() == MF_E_ATTRIBUTENOTFOUND => Ok(()),
        Ok(0) => Ok(()),
        Ok(degrees) if degrees == rotation as u32 => Ok(()),
        _ => Err(E_INVALIDARG.into()),
    }
}

/// Use the presentation clock (100 ns). A successful seek only positions
/// the reader near a keyframe. Decoded timestamps still select the picture.
pub(super) fn seek(reader: &IMFSourceReader, absolute: i64) -> WinResult<()> {
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    let position = PROPVARIANT::from(absolute.max(0));
    unsafe { reader.SetCurrentPosition(&windows::core::GUID::zeroed(), &position) }
}

// A seek is only a hint to the container. Use the decoded presentation
// origin and reject a landing after the requested picture.
fn seek_position(origin: i64, target: i64) -> Result<i64, String> {
    origin.checked_add(target.checked_sub(10_000_000).ok_or("Invalid movie seek")?)
        .ok_or_else(|| "Invalid movie seek".into())
}

fn check_seek_landing(at: Option<i64>, target: i64) -> Result<(), String> {
    if at.is_none_or(|at| at > target) {
        Err("The original movie could not seek to the requested frame.".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod seek_tests {
    use super::{check_seek_landing, seek_position};

    #[::core::prelude::v1::test]
    fn long_gop_seek_preserves_origin_and_rejects_late_or_missing_picture() {
        // A long GOP may land well before the one-second preroll.
        let origin = 37_000_000;
        let target = 80_000_000;
        assert_eq!(seek_position(origin, target).unwrap(), 107_000_000);
        assert!(check_seek_landing(Some(10_000_000), target).is_ok());
        assert!(check_seek_landing(Some(target), target).is_ok());
        assert!(check_seek_landing(Some(target + 1), target).is_err());
        assert!(check_seek_landing(None, target).is_err());
        assert!(seek_position(i64::MAX, target).is_err());
    }
}

struct Frame {
    at: i64,
    duration: i64,
    pixels: RgbaImage,
}
// A decoder's timestamp tolerance is useful for validating container metadata,
// but must never extend the last decoded picture's presentation interval.
fn final_frame_contains(at: i64, duration: i64, target: i64) -> bool {
    duration >= 0 && target >= at
        && at.checked_add(duration.max(1)).is_some_and(|end| target < end)
}

#[cfg(test)]
mod frame_extent_tests {
    use super::final_frame_contains;

    #[::core::prelude::v1::test]
    fn variable_frame_durations_do_not_extend_final_picture() {
        // Presentation timestamps in 100 ns units, with different frame lengths.
        let frames = [(0, 100_000), (100_000, 350_000), (450_000, 70_000)];
        for (at, duration) in frames {
            assert!(final_frame_contains(at, duration, at));
            assert!(final_frame_contains(at, duration, at + duration - 1));
            assert!(!final_frame_contains(at, duration, at + duration));
        }
        let (at, duration) = frames[2];
        assert!(!final_frame_contains(at, duration, at + duration + 499_999));
        assert!(!final_frame_contains(i64::MAX, 1, i64::MAX));
        assert!(!final_frame_contains(0, -1, 0));
        assert!(final_frame_contains(10, 0, 10));
        assert!(!final_frame_contains(10, 0, 11));
    }
}

pub(super) struct Footage {
    encoded_bytes: usize,
    streamed: bool,
    seek_failed: bool,
    movie: Option<Movie>,
    reader: IMFSourceReader,
    requests: asynchronous::Requests,
    w: usize,
    h: usize,
    stride: usize,
    rotation: Rotation,
    wide: bool,
    full: bool,
    origin: Option<i64>,
    previous_time: Option<i64>,
    current: Option<Frame>,
    next: Option<Frame>,
    eof: bool,
}
impl Footage {
    pub(super) fn open(bytes: &[u8], active: &impl Fn() -> bool) -> Result<Self, String> {
        Self::open_managed(bytes, "video/mp4", active)
    }
    pub(super) fn open_managed(
        bytes: &[u8], media: &str, active: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        Self::open_original(bytes, media, None, active)
    }
    pub(super) fn open_file(
        source: &movies::Original, active: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        Self::open_original(&source.header.bytes, &source.header.media_type, Some(source), active)
    }
    fn open_original(
        bytes: &[u8], media: &str, source: Option<&movies::Original>,
        active: &impl Fn() -> bool,
    ) -> Result<Self, String> {
        if !active() { return Err("Media preparation cancelled".into()); }
        let movie = inspect(bytes, media)?;
        let (rotation, stored_size) = if movie.is_some() {
            (Rotation::None, None)
        } else {
            video_display(bytes)?
        };
        let codec = movie.as_ref().map_or("H264", |m| m.video);
        let expected = match codec {
            "H264" => MFVideoFormat_H264,
            "VP8" => MFVideoFormat_VP80,
            "VP9" => MFVideoFormat_VP90,
            _ => return Err("Unsupported video codec".into()),
        };
        let (requests, callback) = asynchronous::Requests::new()?;
        let reader = match &movie {
            Some(info) => movie_reader(bytes, info, active, &callback)?,
            None => match source {
                Some(original) => original.open_reader(active, &callback)?,
                None => byte_reader(bytes, active, &callback)?,
            },
        };
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let mut geometry_error = None;
        let mut open = || -> WinResult<_> {
            unsafe {
                reader.SetStreamSelection(stream, true)?;
                let native = reader.GetNativeMediaType(stream, 0)?;
                check_rotation(&native, rotation)?;
                if native.GetGUID(&MF_MT_MAJOR_TYPE)? != MFMediaType_Video
                    || native.GetGUID(&MF_MT_SUBTYPE)? != expected
                    || (movie.is_some() && !matches!(native.GetUINT32(&MF_MT_INTERLACE_MODE).unwrap_or(0), 0 | 2))
                {
                    return Err(E_INVALIDARG.into());
                }
                let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
                let w = (size >> 32) as usize;
                let h = size as u32 as usize;
                let expected_size = movie.as_ref().map(|m| (m.width, m.height)).or(stored_size);
                let classification = geometry(w, h, expected_size);
                if classification != Geometry::Valid {
                    geometry_error = Some(classification);
                    return Err(E_INVALIDARG.into());
                }
                if !active() { return Err(E_ABORT.into()); }
                let ty = MFCreateMediaType()?;
                ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                ty.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
                reader.SetCurrentMediaType(stream, None, &ty)?;
                let decoded = reader.GetCurrentMediaType(stream)?;
                check_rotation(&decoded, rotation)?;
                if decoded.GetGUID(&MF_MT_MAJOR_TYPE)? != MFMediaType_Video
                    || decoded.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_NV12
                    || decoded.GetUINT64(&MF_MT_FRAME_SIZE)? != size
                    || (movie.is_some() && !matches!(decoded.GetUINT32(&MF_MT_INTERLACE_MODE).unwrap_or(0), 0 | 2))
                {
                    return Err(E_INVALIDARG.into());
                }
                let par = native
                    .GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO)
                    .unwrap_or((1u64 << 32) | 1);
                let output_par = decoded.GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO).unwrap_or(par);
                if [par, output_par].iter().any(|v| *v == 0 || (*v >> 32) != u64::from(*v as u32)) {
                    return Err(E_INVALIDARG.into());
                }
                let stride = decoded.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(w as u32) as usize;
                if stride < w || stride > w + 8192 {
                    return Err(windows::Win32::Foundation::E_INVALIDARG.into());
                }
                let matrix = decoded
                    .GetUINT32(&MF_MT_YUV_MATRIX)
                    .or_else(|_| native.GetUINT32(&MF_MT_YUV_MATRIX))
                    .unwrap_or(0);
                let wide = matrix == MFVideoTransferMatrix_BT709.0 as u32;
                if !matches!(matrix, 0 | 1 | 2) {
                    return Err(windows::Win32::Foundation::E_INVALIDARG.into());
                }
                let range = decoded
                    .GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE)
                    .or_else(|_| native.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE))
                    .unwrap_or(0);
                if movie.is_some() && !matches!(range, 0..=2) {
                    return Err(E_INVALIDARG.into());
                }
                let full = range == MFNominalRange_0_255.0 as u32;
                Ok((w, h, stride, wide, full))
            }
        };
        let result = open();
        let (w, h, stride, wide, full) = result.map_err(|e| {
            if movie.is_none() && geometry_error == Some(Geometry::Odd) {
                "This video has an odd width or height. Windows video export currently requires both dimensions to be even.".into()
            } else {
                video_error(e, codec)
            }
        })?;
        if !active() { return Err("Media preparation cancelled".into()); }
        Ok(Self {
            encoded_bytes: bytes.len(),
            streamed: source.is_some(),
            seek_failed: false,
            movie,
            reader,
            requests,
            w,
            h,
            stride,
            rotation,
            wide,
            full,
            origin: None,
            previous_time: None,
            current: None,
            next: None,
            eof: false,
        })
    }
    pub(super) fn movie(&self) -> Option<&Movie> {
        self.movie.as_ref()
    }
    pub(super) fn origin_100ns(&self) -> Option<i64> {
        self.origin
    }
    pub(super) fn encoded_bytes(&self) -> usize {
        self.encoded_bytes
    }
    pub(super) fn source_pixels(&self) -> usize {
        self.w * self.h
    }
    fn read(&mut self, end: Instant, active: &impl Fn() -> bool) -> Result<Option<Frame>, String> {
        for _ in 0..128 {
            if self.eof {
                return Ok(None);
            }
            if Instant::now() > end || !active() {
                return Err("Video export stopped".into());
            }
            let asynchronous::Picture { flags, at, sample } = self.requests.read(
                &self.reader,
                asynchronous::Layout {
                    w: self.w, h: self.h, stride: self.stride,
                    codec: self.movie.as_ref().map_or("H264", |m| m.video),
                },
                end,
                active,
            )?;
            self.eof = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
            if let Some((duration, data)) = sample {
                // Use the first decoded picture, not the first compressed packet,
                // for both video playback and the soundtrack's origin.
                let first = self.origin.unwrap_or(at);
                let relative = at.checked_sub(first).ok_or("Movie frame timestamp overflow")?;
                if relative < 0 || duration < 0
                    || self.previous_time.is_some_and(|previous| relative < previous)
                    || relative.checked_add(duration.max(1)).and_then(|v| v.checked_add(500_000)).is_none()
                    || self.movie.as_ref().is_some_and(|m| {
                        let tolerance = (2. * m.tick_seconds).max(0.05);
                        let limit = ((m.duration - m.video_start + tolerance) * 10_000_000.).ceil() as i64;
                        relative.saturating_add(duration) > limit || self.previous_time == Some(relative)
                    })
                {
                    return Err("Movie contains inconsistent video timestamps or sample lengths.".into());
                }
                let (luma, chroma) = data.split_at(self.w * self.h);
                // Inverse-map display pixels directly into the two checked
                // coded planes. A quarter turn swaps dimensions, never the
                // luma stride or chroma indexing. No second RGBA frame is needed.
                let (width, height) = match self.rotation {
                    Rotation::Right | Rotation::Left => (self.h, self.w),
                    Rotation::None | Rotation::Half => (self.w, self.h),
                };
                let pixels = RgbaImage::from_fn(width as u32, height as u32, |x, y| {
                    let (x, y) = (x as usize, y as usize);
                    let (x, y) = match self.rotation {
                        Rotation::None => (x, y),
                        Rotation::Right => (y, self.h - 1 - x),
                        Rotation::Half => (self.w - 1 - x, self.h - 1 - y),
                        Rotation::Left => (self.w - 1 - y, x),
                    };
                    let j = y / 2 * self.w + (x & !1);
                    let (u, v) = (i32::from(chroma[j]) - 128, i32::from(chroma[j + 1]) - 128);
                    let l = i32::from(luma[y * self.w + x]);
                    let (l, rv, gu, gv, bu) = match (self.wide, self.full) {
                        (false, false) => (298 * (l - 16), 409, 100, 208, 516),
                        (true, false) => (298 * (l - 16), 459, 55, 136, 541),
                        (false, true) => (256 * l, 359, 88, 183, 454),
                        (true, true) => (256 * l, 403, 48, 120, 475),
                    };
                    let clamp = |c: i32| ((c + 128) >> 8).clamp(0, 255) as u8;
                    Rgba([
                        clamp(l + rv * v),
                        clamp(l - gu * u - gv * v),
                        clamp(l + bu * u),
                        255,
                    ])
                });
                if !active() || Instant::now() >= end { return Err("Movie decoding stopped".into()); }
                self.origin = Some(first);
                self.previous_time = Some(relative);
                return Ok(Some(Frame {
                    at: relative,
                    duration,
                    pixels,
                }));
            }
        }
        Err("Movie produced too many empty samples".into())
    }
    pub(super) fn at(
        &mut self,
        seconds: f64,
        end: Instant,
        active: &impl Fn() -> bool,
    ) -> Result<&RgbaImage, String> {
        if !seconds.is_finite() || seconds < 0.
            || self.movie.as_ref().is_some_and(|m| seconds > m.duration + 0.05)
        {
            return Err("Requested time is outside the source movie.".into());
        }
        if !active() || Instant::now() >= end { return Err("Movie decoding stopped".into()); }
        if self.seek_failed {
            return Err("Movie seek failed; open a fresh reader to continue.".into());
        }
        self.requests.ready()?;
        let target = (seconds * 10_000_000.).round() as i64;
        if self.current.is_none() {
            self.current = self.read(end, active)?;
        }
        // Proxy hits bypass this decoder. When playback returns to the
        // original, its last decoded picture can be on either side of the
        // requested source time, including after a loop or scrub.
        let needs_seek = self.current.as_ref().is_some_and(|frame|
            target < frame.at || (self.streamed && target.saturating_sub(frame.at) >= 20_000_000));
        if needs_seek {
            // Keep the real decoded origin when jumping within a trimmed movie.
            let origin = self.origin.ok_or("Missing movie presentation clock")?;
            let position = seek_position(origin, target)?.max(origin);
            // A failed seek or read may already have moved the underlying
            // decoder. Discard buffered pictures and fence further use until
            // the new position has been validated.
            self.seek_failed = true;
            self.current = None;
            self.next = None;
            seek(&self.reader, position).map_err(|e| video_error(e, "H264"))?;
            self.previous_time = None;
            self.eof = false;
            self.current = self.read(end, active)?;
            check_seek_landing(self.current.as_ref().map(|frame| frame.at), target)?;
            self.seek_failed = false;
        }
        loop {
            if self.next.is_none() {
                self.next = self.read(end, active)?;
            }
            if self.next.as_ref().is_some_and(|f| f.at <= target) {
                self.current = self.next.take();
            } else {
                break;
            }
        }
        let frame = self
            .current
            .as_ref()
            .ok_or("Original movie has no playable frames")?;
        if self.eof && self.next.is_none() && !final_frame_contains(frame.at, frame.duration, target) {
            return Err("Video clip extends beyond its original media".into());
        }
        Ok(&frame.pixels)
    }
}


#[cfg(test)]
mod native_seek_tests {
    use super::Footage;
    use std::time::{Duration, Instant};
    use windows::Win32::{
        Media::MediaFoundation::{MFShutdown, MFStartup, MFSTARTUP_FULL, MF_VERSION},
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
    };

    struct MediaRuntime;
    impl MediaRuntime {
        fn start() -> Self {
            unsafe {
                CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap();
                if let Err(error) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                    CoUninitialize();
                    panic!("Media Foundation startup failed: {error}");
                }
            }
            Self
        }
    }
    impl Drop for MediaRuntime {
        fn drop(&mut self) {
            unsafe {
                let _ = MFShutdown();
                CoUninitialize();
            }
        }
    }

    // The checked-in ten-picture fixture has one sync picture. Stretch its
    // media clock to ten seconds to exercise the actual streamed seek branch
    // within that GOP. Atom sizes and sample offsets remain unchanged.
    fn long_gop(nonzero_media_start: bool) -> Vec<u8> {
        let mut bytes = include_bytes!("../../../../test/fixtures/rust-work-golden/assets/timeline-fixture.mp4").to_vec();
        fn field(bytes: &mut [u8], atom: &[u8; 4], offset: usize, value: u32) {
            let positions: Vec<_> = bytes.windows(4).enumerate()
                .filter_map(|(i, w)| (w == atom).then_some(i)).collect();
            assert_eq!(positions.len(), 1, "fixture atom {:?}", atom);
            let start = positions[0] + offset;
            bytes[start..start + 4].copy_from_slice(&value.to_be_bytes());
        }
        field(&mut bytes, b"mdhd", 16, 1024);
        field(&mut bytes, b"mvhd", 20, 10000);
        field(&mut bytes, b"tkhd", 24, 10000);
        field(&mut bytes, b"elst", 12, 10000);
        if nonzero_media_start {
            // Leave the composition offset visible on the presentation clock.
            field(&mut bytes, b"elst", 16, 0);
        }
        bytes
    }

    #[::core::prelude::v1::test]
    fn streamed_long_gop_seek_matches_independent_sequential_reader() {
        let _runtime = MediaRuntime::start();
        for nonzero_media_start in [false, true] {
            let bytes = long_gop(nonzero_media_start);
            let end = Instant::now() + Duration::from_secs(30);
            let mut sequential = Footage::open(&bytes, &|| true).unwrap();
            let expected = sequential.at(4.5, end, &|| true).unwrap().clone();
            let mut streamed = Footage::open(&bytes, &|| true).unwrap();
            streamed.streamed = true;
            streamed.at(0., end, &|| true).unwrap();
            if nonzero_media_start {
                assert!(streamed.origin_100ns().unwrap() > 0, "fixture must expose a nonzero origin");
            }
            match streamed.at(4.5, end, &|| true) {
                Ok(actual) => assert_eq!(actual, &expected),
                Err(error) => {
                    assert!(error.contains("seek"), "{error}");
                    assert!(streamed.seek_failed);
                    assert!(streamed.at(0., end, &|| true).is_err());
                }
            }
        }
    }

    include!("work_video_footage_proxy_seek_test.rs");
}
