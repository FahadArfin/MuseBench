//! Windows Media Foundation H.264 writer. Only sampled private Work pixels enter the encoder.
use musebench_core::work::video_export::Quality;
use std::{ptr, time::Instant};
use windows::{
    core::{w, Result as WinResult, GUID},
    Win32::{
        Media::MediaFoundation::*,
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED},
    },
};

#[path = "work_motion_finalize.rs"]
mod finalize;

const MIB: u64 = 1024 * 1024;
const OUTPUT_LIMIT: u64 = 128 * MIB;
// Supports 4K frames while bounding each NV12 buffer to about 13 MiB.
const MAX_ENCODER_PIXELS: u64 = 4096 * 2160;

fn target_bitrate(w: u32, h: u32, fps: u32, quality: Quality) -> u32 {
    let factor = match quality {
        Quality::Draft => 0.65,
        Quality::Balanced => 1.,
        Quality::High => 1.5,
    };
    (f64::from(w) * f64::from(h) * f64::from(fps) / 5. * factor)
        .clamp(400_000., 18_000_000.) as u32
}

// The mix is known only after source inspection. Show both possibilities for a timeline.
pub(crate) fn mp4_size_review(
    w: u32, h: u32, fps: u32, clock: Option<(u64, u64)>, timeline: Option<Quality>,
) -> String {
    let cap = OUTPUT_LIMIT / MIB;
    let Some((base, ticks)) = clock.filter(|&(base, ticks)| base > 0 && ticks > 0 && fps > 0) else {
        return format!("MP4 limit {cap} MiB. A valid duration is needed to estimate size.");
    };
    let frames = (u128::from(ticks) * u128::from(fps)).div_ceil(u128::from(base));
    let seconds = frames as f64 / f64::from(fps);
    let video = f64::from(target_bitrate(w, h, fps, timeline.unwrap_or_default())) * seconds / 8.;
    let audio = if timeline.is_some() {
        f64::from(super::aac::AAC_BYTES_PER_SECOND) * seconds
    } else {
        0.
    };
    let mut label = format!("Estimated MP4 size {:.1} MiB", video / MIB as f64);
    if timeline.is_some() {
        label.push_str(&format!(" without audio, {:.1} MiB with audio", (video + audio) / MIB as f64));
    }
    label.push_str(&format!(". Limit {cap} MiB. Actual size varies."));
    if video + audio >= OUTPUT_LIMIT as f64 {
        label.push_str(if timeline.is_some() {
            " Export may exceed the limit. Try a shorter range, lower quality or smaller dimensions."
        } else {
            " Export may exceed the limit. Try smaller dimensions or a lower frame rate."
        });
    }
    label
}

fn checked_length(length: u64) -> Result<usize, String> {
    if length > OUTPUT_LIMIT {
        return Err(format!(
            "The finished MP4 is {length} bytes and exceeds the {} MiB limit. Try a shorter duration, smaller dimensions or a lower frame rate.",
            OUTPUT_LIMIT / MIB,
        ));
    }
    if length < 32 {
        return Err("Windows produced an incomplete MP4 file.".into());
    }
    Ok(length as usize)
}
pub(super) struct Mta;
impl Mta {
    pub(super) fn open() -> Result<Self, String> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|e| format!("Windows media apartment unavailable ({})", e.code()))?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_FULL) {
                CoUninitialize();
                return Err(format!(
                    "Windows Media Foundation unavailable ({})",
                    e.code()
                ));
            }
            Ok(Self)
        }
    }
}
impl Drop for Mta {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}
fn packed(a: u32, b: u32) -> u64 {
    (u64::from(a) << 32) | u64::from(b)
}
fn stamp(frame: usize, fps: u32) -> i64 {
    frame as i64 * 10_000_000 / i64::from(fps)
}
// Source readers may emit events without samples while a decoder drains. Bound
// those events independently of the frame count and require an exact EOS.
struct VideoVerification {
    expected: usize,
    frames: usize,
    events: usize,
    fps: u32,
    min_bytes: u32,
}

impl VideoVerification {
    fn new(expected: usize, fps: u32, min_bytes: u32) -> Self {
        Self { expected, frames: 0, events: 0, fps, min_bytes }
    }

    fn begin_event(&mut self) -> bool {
        if self.events >= self.expected.saturating_mul(2).saturating_add(32) {
            return false;
        }
        self.events += 1;
        true
    }

    fn accept(&mut self, error: bool, eos: bool, time: i64, sample: Option<(u32, i64)>) -> bool {
        if error {
            return false;
        }
        if let Some((length, _)) = sample {
            if self.frames >= self.expected
                || time.abs_diff(stamp(self.frames, self.fps)) > 20_000
                || length < self.min_bytes
            {
                return false;
            }
            self.frames += 1;
        }
        !eos || self.frames == self.expected
    }
}

fn valid_encoder_format(w: u32, h: u32, fps: u32) -> bool {
    w > 0 && h > 0 && w % 2 == 0 && h % 2 == 0 && fps > 0
        && u64::from(w) * u64::from(h) <= MAX_ENCODER_PIXELS
}
fn configure(subtype: &GUID, w: u32, h: u32, fps: u32) -> WinResult<IMFMediaType> {
    unsafe {
        let ty = MFCreateMediaType()?;
        ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        ty.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        ty.SetUINT64(&MF_MT_FRAME_SIZE, packed(w, h))?;
        ty.SetUINT64(&MF_MT_FRAME_RATE, packed(fps, 1))?;
        ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, packed(1, 1))?;
        Ok(ty)
    }
}
pub(crate) struct Encoder {
    writer: IMFSinkWriter,
    finalization: finalize::Finalization,
    stream: IMFByteStream,
    track: u32,
    w: u32,
    h: u32,
    fps: u32,
    count: usize,
    audio: Option<u32>,
    audio_frames: usize,
    _mta: Mta,
}
impl Encoder {
    // Construct, feed and finalize on the same privately owned MTA thread.
    pub(crate) fn new(w: u32, h: u32, fps: u32) -> Result<Self, String> {
        Self::with_audio(w, h, fps, Quality::Balanced, false)
    }
    pub(super) fn with_audio(
        w: u32,
        h: u32,
        fps: u32,
        quality: Quality,
        audible: bool,
    ) -> Result<Self, String> {
        if !valid_encoder_format(w, h, fps) {
            return Err("Invalid H.264 frame dimensions or frame rate".into());
        }
        let mta = Mta::open()?;
        let (finalization, callback) = finalize::Finalization::new()?;
        let open = || -> WinResult<_> {
            unsafe {
                let stream = MFCreateTempFile(
                    MF_ACCESSMODE_READWRITE,
                    MF_OPENMODE_DELETE_IF_EXIST,
                    MF_FILEFLAGS_NONE,
                )?;
                let wrapper = MFCreateMFByteStreamWrapper(&stream)?;
                let mut attributes = None;
                MFCreateAttributes(&mut attributes, 2)?;
                let attributes = attributes.ok_or_else(|| windows::core::Error::from(
                    windows::Win32::Foundation::E_FAIL,
                ))?;
                attributes.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
                attributes.SetUnknown(&MF_SINK_WRITER_ASYNC_CALLBACK, &callback)?;
                let writer = MFCreateSinkWriterFromURL(w!("motion.mp4"), &wrapper, &attributes)?;
                let target = configure(&MFVideoFormat_H264, w, h, fps)?;
                let bitrate = target_bitrate(w, h, fps, quality);
                target.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
                target.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
                let track = writer.AddStream(&target)?;
                writer.SetInputMediaType(
                    track,
                    &configure(&MFVideoFormat_NV12, w, h, fps)?,
                    None,
                )?;
                let audio = if audible {
                    Some(super::aac::add(&writer)?)
                } else {
                    None
                };
                writer.BeginWriting()?;
                Ok((writer, stream, track, audio))
            }
        };
        let (writer, stream, track, audio) =
            open().map_err(|e| format!("Windows H.264 encoder unavailable ({})", e.code()))?;
        Ok(Self {
            writer,
            finalization,
            stream,
            track,
            w,
            h,
            fps,
            count: 0,
            audio,
            audio_frames: 0,
            _mta: mta,
        })
    }
    pub(crate) fn push(&mut self, rgba: &image::RgbaImage) -> Result<(), String> {
        if rgba.dimensions() != (self.w, self.h) {
            return Err("Motion H.264 frame dimensions changed".into());
        }
        let bytes = to_nv12(rgba)?;
        let frame = self.count;
        let next_frame = frame.checked_add(1).ok_or("Motion MP4 contains too many frames")?;
        // stamp(next_frame) must fit the signed Media Foundation clock.
        if (frame as u64) >= i64::MAX as u64 / 10_000_000 {
            return Err("Motion MP4 contains too many frames".into());
        }
        let write = || -> WinResult<()> {
            unsafe {
                let buffer = MFCreateMemoryBuffer(bytes.len() as u32)?;
                let mut out = ptr::null_mut();
                let mut capacity = 0;
                buffer.Lock(&mut out, Some(&mut capacity), None)?;
                if out.is_null() || (capacity as usize) < bytes.len() {
                    // Lock succeeded, so it must be paired even on this error path.
                    let _ = buffer.Unlock();
                    return Err(windows::core::Error::from(
                        windows::Win32::Foundation::E_FAIL,
                    ));
                }
                ptr::copy_nonoverlapping(bytes.as_ptr(), out, bytes.len());
                buffer.Unlock()?;
                buffer.SetCurrentLength(bytes.len() as u32)?;
                let sample = MFCreateSample()?;
                sample.AddBuffer(&buffer)?;
                sample.SetSampleTime(stamp(frame, self.fps))?;
                sample.SetSampleDuration(stamp(next_frame, self.fps) - stamp(frame, self.fps))?;
                self.writer.WriteSample(self.track, &sample)
            }
        };
        write().map_err(|e| format!("Windows H.264 frame encoding failed ({})", e.code()))?;
        self.count = next_frame;
        Ok(())
    }
    pub(super) fn audio(&mut self, pcm: &[u8]) -> Result<(), String> {
        let index = self.audio.ok_or("The video has no audio track")?;
        self.audio_frames += super::aac::write(&self.writer, index, self.audio_frames, pcm)
            .map_err(|e| format!("Windows AAC encoding failed ({})", e.code()))?;
        Ok(())
    }
    pub(crate) fn finish(
        self,
        deadline: Instant,
        current: &impl Fn() -> bool,
    ) -> Result<Vec<u8>, String> {
        if !current() || Instant::now() >= deadline {
            return Err("Motion MP4 export stopped".into());
        }
        unsafe {
            self.writer
                .Finalize()
                .map_err(|e| format!("Windows MP4 finalization failed ({})", e.code()))?;
        }
        self.finalization.wait(deadline, current)?;
        let length = unsafe { self.stream.GetLength() }
            .map_err(|e| format!("Windows could not read the finished MP4 size ({})", e.code()))?;
        let length = checked_length(length)?;
        let read = || -> WinResult<Vec<u8>> {
            unsafe {
                self.stream.SetCurrentPosition(0)?;
                let mut bytes = Vec::new();
                bytes.try_reserve_exact(length).map_err(|_| windows::core::Error::from(
                    windows::Win32::Foundation::E_FAIL,
                ))?;
                bytes.resize(length, 0);
                let mut pos = 0;
                while pos < bytes.len() {
                    if !current() || Instant::now() >= deadline {
                        return Err(windows::core::Error::from(
                            windows::Win32::Foundation::E_ABORT,
                        ));
                    }
                    let mut n = 0;
                    self.stream.Read(&mut bytes[pos..], &mut n)?;
                    if n == 0 || n as usize > bytes.len() - pos {
                        return Err(windows::core::Error::from(
                            windows::Win32::Foundation::E_FAIL,
                        ));
                    }
                    pos += n as usize;
                }
                self.stream.SetCurrentPosition(0)?;
                let wrapped = MFCreateMFByteStreamWrapper(&self.stream)?;
                let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
                let (mut inspection, reader) = super::footage::asynchronous::Inspection::open(&wrapped, stream)?;
                reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
                reader.SetStreamSelection(stream, true)?;
                let native = reader.GetNativeMediaType(stream, 0)?;
                if native.GetGUID(&MF_MT_SUBTYPE)? != MFVideoFormat_H264
                    || native.GetUINT64(&MF_MT_FRAME_SIZE)? != packed(self.w, self.h)
                {
                    return Err(windows::core::Error::from(
                        windows::Win32::Foundation::E_FAIL,
                    ));
                }
                // Request decoded NV12, which verifies every movie sample can actually play.
                reader.SetCurrentMediaType(
                    stream,
                    None,
                    &configure(&MFVideoFormat_NV12, self.w, self.h, self.fps)?,
                )?;
                let mut verification = VideoVerification::new(
                    self.count, self.fps, (self.w * self.h / 2) * 3,
                );
                loop {
                    if Instant::now() > deadline || !current() || !verification.begin_event() {
                        return Err(windows::core::Error::from(
                            windows::Win32::Foundation::E_ABORT,
                        ));
                    }
                    let result = inspection.next(&reader, deadline, current)?;
                    let flags = result.flags;
                    let eos = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
                    if !verification.accept(
                        flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0,
                        eos, result.at, result.sample,
                    ) {
                        return Err(windows::core::Error::from(
                            windows::Win32::Foundation::E_FAIL,
                        ));
                    }
                    if eos {
                        break;
                    }
                }
                if bytes.get(4..8) != Some(b"ftyp") {
                    return Err(windows::core::Error::from(
                        windows::Win32::Foundation::E_FAIL,
                    ));
                }
                drop(reader);
                drop(inspection);
                if self.audio.is_some() {
                    super::aac::verify(&self.stream, self.audio_frames, deadline, current)?;
                }
                if !current() || Instant::now() >= deadline {
                    return Err(windows::Win32::Foundation::E_ABORT.into());
                }
                Ok(bytes)
            }
        };
        read().map_err(|e| {
            format!(
                "Windows could not verify the finished H.264 MP4 file ({})",
                e.code()
            )
        })
    }
}
fn to_nv12(rgba: &image::RgbaImage) -> Result<Vec<u8>, String> {
    if !valid_encoder_format(rgba.width(), rgba.height(), 1) {
        return Err("Invalid H.264 frame dimensions".into());
    }
    let (w, h) = (rgba.width() as usize, rgba.height() as usize);
    let src = rgba.as_raw();
    let length = (w * h / 2) * 3; // bounded by MAX_ENCODER_PIXELS on 32-bit too
    let mut output = Vec::new();
    output.try_reserve_exact(length).map_err(|_| "Not enough memory for an H.264 frame")?;
    output.resize(length, 0);
    let (luma, chroma) = output.split_at_mut(w * h);
    // Limited-range BT.601 with 2×2 chroma averaging for an evenly sized source.
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let mut sums = [0i32; 3];
            for dy in 0..2 {
                for dx in 0..2 {
                    let n = (y + dy) * w + x + dx;
                    let s = &src[n * 4..n * 4 + 3];
                    let (r, g, b) = (i32::from(s[0]), i32::from(s[1]), i32::from(s[2]));
                    luma[n] = (((66 * r + 129 * g + 25 * b + 128) >> 8) + 16).clamp(16, 235) as u8;
                    sums[0] += r;
                    sums[1] += g;
                    sums[2] += b;
                }
            }
            let [r, g, b] = sums.map(|c| (c + 2) / 4);
            let i = (y / 2) * w + x;
            chroma[i] = (((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
            chroma[i + 1] = (((112 * r - 94 * g - 18 * b + 128) >> 8) + 128).clamp(16, 240) as u8;
        }
    }
    Ok(output)
}

#[cfg(test)]
mod size_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn video_verification_accepts_delayed_samples_and_final_sample_with_eos() {
        let mut check = VideoVerification::new(2, 24, 12);
        for _ in 0..3 {
            assert!(check.begin_event());
            assert!(check.accept(false, false, 0, None));
        }
        assert!(check.begin_event());
        assert!(check.accept(false, false, 0, Some((12, 0))));
        assert!(check.begin_event());
        assert!(check.accept(false, true, stamp(1, 24), Some((12, 0))));
        assert_eq!(check.frames, 2);
        let mut check = VideoVerification::new(1, 24, 12);
        assert!(check.begin_event());
        assert!(check.accept(false, false, 0, Some((12, 0))));
        assert!(check.begin_event());
        assert!(check.accept(false, true, 0, None));
    }

    #[::core::prelude::v1::test]
    fn video_verification_rejects_early_eos_invalid_samples_and_event_flood() {
        let mut check = VideoVerification::new(2, 24, 12);
        assert!(!check.accept(false, true, 0, None));
        assert!(!check.accept(true, false, 0, None));
        assert!(!check.accept(false, false, 0, Some((11, 0))));
        assert!(!check.accept(false, false, 20_001, Some((12, 0))));
        assert!(check.accept(false, false, 0, Some((12, 0))));
        assert!(!check.accept(false, true, stamp(1, 24), None));
        assert!(check.accept(false, false, stamp(1, 24), Some((12, 0))));
        assert!(!check.accept(false, false, stamp(2, 24), Some((12, 0))));
        for _ in 0..36 {
            assert!(check.begin_event());
        }
        assert!(!check.begin_event());
    }

    #[::core::prelude::v1::test]
    #[ignore = "requires Windows Media Foundation H.264 encoder"]
    fn generated_mp4_verifies_short_and_long_encoder_drains() {
        for (count, fps) in [(1, 30), (2, 24), (73, 60)] {
            let mut encoder = Encoder::new(320, 240, fps).unwrap();
            for frame in 0..count {
                let color = image::Rgba([(frame * 3) as u8, 60, 32, 255]);
                encoder.push(&image::RgbaImage::from_pixel(320, 240, color)).unwrap();
            }
            let bytes = encoder.finish(Instant::now() + std::time::Duration::from_secs(60), &|| true).unwrap();
            assert_eq!(&bytes[4..8], b"ftyp");
        }
    }

    #[test]
    fn encoder_rejects_invalid_nv12_dimensions_and_zero_rate() {
        assert!(valid_encoder_format(1280, 720, 30));
        assert!(!valid_encoder_format(0, 720, 30));
        assert!(!valid_encoder_format(1279, 720, 30));
        assert!(!valid_encoder_format(1280, 719, 30));
        assert!(!valid_encoder_format(1280, 720, 0));
        assert!(!valid_encoder_format(u32::MAX - 1, 2, 30));
        assert!(valid_encoder_format(4096, 2160, 30));
        assert!(!valid_encoder_format(4096, 2162, 30));
        // The largest permitted NV12 buffer fits 32-bit usize and Media Foundation's u32 length.
        assert_eq!(MAX_ENCODER_PIXELS / 2 * 3, 13_271_040);
        assert!(MAX_ENCODER_PIXELS / 2 * 3 <= u64::from(u32::MAX));
    }

    #[test]
    #[ignore = "requires Windows Media Foundation H.264 and AAC encoders"]
    fn generated_mp4_verifies_video_and_optional_soundtrack() {
        for audible in [false, true] {
            let mut encoder = Encoder::with_audio(320, 240, 24, Quality::Balanced, audible).unwrap();
            for frame in 0..24 {
                let color = image::Rgba([frame * 10, 60, 32, 255]);
                encoder.push(&image::RgbaImage::from_pixel(320, 240, color)).unwrap();
                if audible {
                    let mut pcm = Vec::with_capacity(8000);
                    for i in 0..2000 {
                        let n = u32::from(frame) * 2000 + i;
                        let phase = f64::from(n) * 440. * std::f64::consts::TAU / 48000.;
                        let value = (phase.sin() * 2000.) as i16;
                        for _ in 0..2 {
                            pcm.extend_from_slice(&value.to_le_bytes());
                        }
                    }
                    encoder.audio(&pcm).unwrap();
                }
            }
            let deadline = Instant::now() + std::time::Duration::from_secs(30);
            let bytes = encoder.finish(deadline, &|| true).unwrap();
            assert_eq!(&bytes[4..8], b"ftyp");
        }
    }

    #[test]
    fn nv12_rejects_odd_geometry_and_converts_black_frame() {
        assert!(to_nv12(&image::RgbaImage::new(3, 2)).is_err());
        let pixels = image::RgbaImage::from_pixel(2, 2, image::Rgba([0, 0, 0, 255]));
        assert_eq!(to_nv12(&pixels).unwrap(), vec![16, 16, 16, 16, 128, 128]);
    }

    #[test]
    fn mp4_size_review_uses_encoder_targets_and_project_clock() {
        assert_eq!(target_bitrate(1920, 1080, 30, Quality::Balanced), 12_441_600);
        assert_eq!(target_bitrate(1920, 1080, 30, Quality::High), 18_000_000);
        assert_eq!(target_bitrate(16, 16, 12, Quality::Draft), 400_000);
        let motion = mp4_size_review(1920, 1080, 30, Some((1000, 90_000)), None);
        assert!(motion.contains("133.5 MiB") && motion.contains("may exceed"));
        assert!(!motion.contains("audio"));
        let video = mp4_size_review(1920, 1080, 30, Some((48_000, 48_000 * 90)), Some(Quality::Draft));
        assert!(video.contains("without audio") && video.contains("with audio"));
        assert!(!video.contains("may exceed"));
        let missing = mp4_size_review(1920, 1080, 30, None, Some(Quality::High));
        assert!(missing.contains("128 MiB") && !missing.contains("Estimated"));
    }

    #[test]
    fn mp4_size_review_accepts_exact_cap_and_reports_actual_overflow() {
        assert!(checked_length(31).is_err());
        assert_eq!(checked_length(OUTPUT_LIMIT).unwrap(), OUTPUT_LIMIT as usize);
        let error = checked_length(OUTPUT_LIMIT + 1).unwrap_err();
        assert!(error.contains("134217729 bytes") && error.contains("128 MiB"));
    }
}
