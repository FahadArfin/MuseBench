//! Single-flight video and audio reads. The callback never holds a reader reference,
//! a borrowed capture, or a pointer into a locked sample across threads.
use super::{err, video_error};
use std::{
    sync::{
        mpsc::{self, RecvTimeoutError, SyncSender},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use windows::Win32::Foundation::{E_ABORT, E_FAIL};
use windows::{
    core::{implement, Interface, Ref, Result as WinResult, HRESULT},
    Win32::Media::MediaFoundation::*,
};

pub(in super::super) struct Picture {
    pub flags: u32,
    pub at: i64,
    pub sample: Option<(i64, Vec<u8>)>,
}
type Reply = Result<Picture, String>;

pub(super) struct Layout {
    pub w: usize,
    pub h: usize,
    pub stride: usize,
    pub codec: &'static str,
}

impl Layout {
    fn copy(&self, sample: &IMFSample) -> Result<Vec<u8>, String> {
        // The reader validates dimensions, stride and format before arming
        // the request. Reject format changes before accessing sample bytes.
        use super::super::aac::BufferUnlock;
        let len = self.w * self.h * 3 / 2;
        let reserve = || {
            let mut bytes = Vec::<u8>::new();
            bytes.try_reserve_exact(len).map_err(|_| "Insufficient memory for the video frame.".to_owned())?;
            Ok::<_, String>(bytes)
        };
        let data = unsafe {
            // Read the single native plane directly. Bound split samples
            // before asking the system to allocate a contiguous copy.
            let buffer = if sample.GetBufferCount().map_err(err)? == 1 {
                sample.GetBufferByIndex(0).map_err(err)?
            } else {
                let total = sample.GetTotalLength().map_err(err)? as usize;
                if total != len && total != self.stride * self.h * 3 / 2 {
                    return Err("Invalid split video frame storage.".into());
                }
                sample.ConvertToContiguousBuffer().map_err(err)?
            };
            if let Ok(plane) = buffer.cast::<IMF2DBuffer>() {
                // Media Foundation removes physical row padding during ContiguousCopyTo.
                // A different contiguous length is not evidence of a particular UV offset.
                let total = plane.GetContiguousLength().map_err(err)? as usize;
                if total != len {
                    return Err("The decoded NV12 frame does not match the negotiated dimensions.".into());
                }
                let mut packed = reserve()?;
                packed.resize(len, 0);
                plane.ContiguousCopyTo(&mut packed).map_err(err)?;
                packed
            } else {
                let total = buffer.GetCurrentLength().map_err(err)? as usize;
                let stride = if total == len { self.w } else { self.stride };
                if total != stride * self.h * 3 / 2 {
                    return Err("Unsupported video frame storage".into());
                }
                let mut ptr = std::ptr::null_mut();
                let mut maximum = 0;
                let mut packed = reserve()?;
                let mut actual = 0;
                buffer
                    .Lock(&mut ptr, Some(&mut maximum), Some(&mut actual))
                    .map_err(err)?;
                let unlock = BufferUnlock(Some(|| buffer.Unlock()));
                if ptr.is_null() || actual > maximum || actual as usize != total {
                    unlock.finish().map_err(err)?;
                    return Err("Windows returned an invalid movie frame buffer.".into());
                }
                // The locked byte count exactly matches the checked NV12
                // row layout. Copy into owned bytes before unlocking.
                let source = std::slice::from_raw_parts(ptr, total);
                for row in source.chunks_exact(stride) {
                    packed.extend_from_slice(&row[..self.w]);
                }
                unlock.finish().map_err(err)?;
                packed
            }
        };
        Ok(data)
    }
}

enum Format {
    Video(Layout),
    Audio {
        stride: usize,
        limit: usize,
        allow_empty: bool,
    },
}
impl Format {
    fn failure(&self, e: windows::core::Error) -> String {
        match self {
            Self::Video(layout) => video_error(e, layout.codec),
            Self::Audio { .. } => format!("Windows could not decode the soundtrack ({})", e.code()),
        }
    }
    fn copy(&self, sample: &IMFSample) -> Result<Vec<u8>, String> {
        match self {
            Self::Video(layout) => layout.copy(sample),
            Self::Audio {
                stride,
                limit,
                allow_empty,
            } => {
                if *allow_empty && unsafe { sample.GetTotalLength() }.map_err(err)? == 0 {
                    return Ok(Vec::new());
                }
                copy_pcm(sample, *stride, *limit)
            }
        }
    }
    fn decode(&self, status: HRESULT, flags: u32, at: i64, sample: Option<&IMFSample>) -> Reply {
        status.ok().map_err(|e| self.failure(e))?;
        check_flags(flags)?;
        let sample = if let Some(sample) = sample {
            let duration = unsafe { sample.GetSampleDuration() }.unwrap_or(0);
            Some((duration, self.copy(sample)?))
        } else {
            None
        };
        Ok(Picture { flags, at, sample })
    }
}

// A successful COM lock still has to describe the requested initialized
// bytes. Empty buffers need no slice and may have a null data pointer.
fn locked_audio_buffer_valid(
    pointer_present: bool,
    expected: usize,
    actual: u32,
    capacity: u32,
) -> bool {
    actual <= capacity && actual as usize == expected && (expected == 0 || pointer_present)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn waveform_locked_buffer_checks_pointer_and_lengths() {
    assert!(locked_audio_buffer_valid(false, 0, 0, 0));
    assert!(locked_audio_buffer_valid(true, 8, 8, 16));
    assert!(!locked_audio_buffer_valid(false, 8, 8, 16));
    assert!(!locked_audio_buffer_valid(true, 8, 8, 4));
    assert!(!locked_audio_buffer_valid(true, 8, 4, 16));
}

// Reserve before locking so a failed allocation never leaves a sample locked.
fn copy_pcm(sample: &IMFSample, stride: usize, limit: usize) -> Result<Vec<u8>, String> {
    use super::super::aac::BufferUnlock;
    // SAFETY: The COM sample remains borrowed for the whole copy, and the
    // initialized byte count and backing allocation are checked under lock.
    unsafe {
        let len = sample.GetTotalLength().map_err(err)? as usize;
        if len == 0 || stride == 0 || len % stride != 0 || len > limit {
            return Err("Invalid decoded soundtrack block".into());
        }
        let mut block = Vec::new();
        block
            .try_reserve_exact(len)
            .map_err(|_| "Soundtrack block allocation failed")?;
        let b = sample.ConvertToContiguousBuffer().map_err(err)?;
        let mut ptr = std::ptr::null_mut();
        let (mut capacity, mut valid) = (0, 0);
        b.Lock(&mut ptr, Some(&mut capacity), Some(&mut valid))
            .map_err(err)?;
        let unlock = BufferUnlock(Some(|| b.Unlock()));
        if !locked_audio_buffer_valid(!ptr.is_null(), len, valid, capacity) {
            unlock.finish().map_err(err)?;
            return Err("Invalid decoded soundtrack storage".into());
        }
        block.extend_from_slice(std::slice::from_raw_parts(ptr, len));
        unlock.finish().map_err(err)?;
        Ok(block)
    }
}

fn check_flags(flags: u32) -> Result<(), String> {
    if flags
        & (MF_SOURCE_READERF_ERROR.0
            | MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0
            | MF_SOURCE_READERF_NATIVEMEDIATYPECHANGED.0
            | MF_SOURCE_READERF_NEWSTREAM.0) as u32
        != 0
    {
        return Err("The source movie changed its stream format".into());
    }
    Ok(())
}

enum Pending {
    Decode {
        layout: Format,
        reply: SyncSender<Reply>,
    },
    Inspect {
        audio: bool,
        reply: SyncSender<Result<SampleInfo, String>>,
    },
}

// Verification decodes every exported sample but needs only the clock and
// byte count. Avoid copying full frames (especially 4K) across this channel.
pub(in super::super) struct Inspection {
    requests: Requests,
    stream: u32,
}
pub(in super::super) struct SampleInfo {
    pub flags: u32,
    pub at: i64,
    pub sample: Option<(u32, i64)>,
}
impl Inspection {
    pub fn open(source: &IMFByteStream, stream: u32) -> WinResult<(Self, IMFSourceReader)> {
        let (requests, callback) =
            Requests::new().map_err(|_| windows::core::Error::from(E_FAIL))?;
        let reader = unsafe {
            let mut options = None;
            MFCreateAttributes(&mut options, 1)?;
            let options = options.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
            options.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &callback)?;
            MFCreateSourceReaderFromByteStream(source, &options)?
        };
        Ok((Self { requests, stream }, reader))
    }

    pub fn next(
        &mut self,
        reader: &IMFSourceReader,
        end: Instant,
        current: &impl Fn() -> bool,
    ) -> WinResult<SampleInfo> {
        let stream = self.stream;
        let (reply, rx) = mpsc::sync_channel(1);
        self.requests
            .exchange(
                Pending::Inspect {
                    reply,
                    audio: stream == MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32,
                },
                rx,
                end,
                current,
                || unsafe { reader.ReadSample(stream, 0, None, None, None, None) },
                || unsafe { reader.Flush(stream) },
            )
            .map_err(|_| {
                windows::core::Error::from(if !current() || Instant::now() >= end {
                    E_ABORT
                } else {
                    E_FAIL
                })
            })
    }
}

fn inspect_sample(
    status: HRESULT,
    flags: u32,
    at: i64,
    sample: Option<&IMFSample>,
    audio: bool,
) -> Result<SampleInfo, String> {
    status.ok().map_err(err)?;
    check_flags(flags)?;
    let sample = if let Some(sample) = sample {
        let len = unsafe { sample.GetTotalLength() }.map_err(err)?;
        let duration = if audio {
            unsafe { sample.GetSampleDuration() }.map_err(err)?
        } else {
            0
        };
        Some((len, duration))
    } else {
        None
    };
    Ok(SampleInfo { flags, at, sample })
}

#[derive(Default)]
struct State {
    pending: Option<Pending>,
    flushed: Option<SyncSender<()>>,
}

#[implement(IMFSourceReaderCallback)]
struct Callback {
    state: Arc<Mutex<State>>,
    _lease: Arc<mpsc::Sender<()>>,
}

// A late callback can outlive the decoding worker after a failed Flush.
// Keep a shared MF startup reference while any callback is retained. Never
// invoke MFShutdown from a Media Foundation work queue.
pub(in super::super) fn media_lease() -> Result<Arc<mpsc::Sender<()>>, String> {
    use std::sync::Weak;
    static LIVE: Mutex<Weak<mpsc::Sender<()>>> = Mutex::new(Weak::new());
    let mut live = LIVE
        .lock()
        .map_err(|_| "Movie callback lifetime unavailable")?;
    if let Some(existing) = live.upgrade() {
        return Ok(existing);
    }
    let (hold, finished) = mpsc::channel();
    let (ready, opened) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("movie-callback-lifetime".into())
        .spawn(move || match super::super::h264::Mta::open() {
            Ok(_mta) => {
                if ready.send(Ok(())).is_ok() {
                    let _ = finished.recv();
                }
            }
            Err(e) => {
                let _ = ready.send(Err(e));
            }
        })
        .map_err(|_| "Cannot start movie callback lifetime worker")?;
    opened
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "Movie callback startup timed out")??;
    let hold = Arc::new(hold);
    *live = Arc::downgrade(&hold);
    Ok(hold)
}

impl IMFSourceReaderCallback_Impl for Callback_Impl {
    fn OnReadSample(
        &self,
        status: HRESULT,
        _: u32,
        flags: u32,
        at: i64,
        sample: Ref<'_, IMFSample>,
    ) -> WinResult<()> {
        let pending = self
            .state
            .lock()
            .ok()
            .and_then(|mut state| state.pending.take());
        if let Some(pending) = pending {
            // Cancellation may have discarded the receiver during the copy.
            match pending {
                Pending::Decode { layout, reply } => {
                    let _ = reply.try_send(layout.decode(status, flags, at, sample.as_ref()));
                }
                Pending::Inspect { audio, reply } => {
                    let _ =
                        reply.try_send(inspect_sample(status, flags, at, sample.as_ref(), audio));
                }
            }
        }
        Ok(())
    }
    fn OnFlush(&self, _: u32) -> WinResult<()> {
        if let Some(done) = self
            .state
            .lock()
            .ok()
            .and_then(|mut state| state.flushed.take())
        {
            let _ = done.try_send(());
        }
        Ok(())
    }
    fn OnEvent(&self, _: u32, _: Ref<'_, IMFMediaEvent>) -> WinResult<()> {
        Ok(())
    }
}

pub(in super::super) struct Requests {
    shared: Arc<Mutex<State>>,
    retired: bool,
}

impl Requests {
    pub fn new() -> Result<(Self, IMFSourceReaderCallback), String> {
        let shared = Arc::new(Mutex::new(State::default()));
        let callback = Callback {
            state: shared.clone(),
            _lease: media_lease()?,
        }
        .into();
        Ok((
            Self {
                shared,
                retired: false,
            },
            callback,
        ))
    }

    pub fn ready(&self) -> Result<(), String> {
        if self.retired {
            Err("Movie decoding stopped. Reopen the movie to continue.".into())
        } else {
            Ok(())
        }
    }

    pub fn pcm(
        &mut self,
        reader: &IMFSourceReader,
        stride: usize,
        limit: usize,
        active: &impl Fn() -> bool,
    ) -> Reply {
        self.audio(reader, stride, limit, false, active)
    }
    pub fn waveform(
        &mut self,
        reader: &IMFSourceReader,
        stride: usize,
        active: &impl Fn() -> bool,
    ) -> Reply {
        self.audio(reader, stride, 16 * 1024 * 1024, true, active)
    }
    fn audio(
        &mut self,
        reader: &IMFSourceReader,
        stride: usize,
        limit: usize,
        allow_empty: bool,
        active: &impl Fn() -> bool,
    ) -> Reply {
        let stream = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
        // The caller also supplies its overall deadline through active().
        self.submit(
            Format::Audio {
                stride,
                limit,
                allow_empty,
            },
            Instant::now() + Duration::from_secs(30),
            active,
            || unsafe { reader.ReadSample(stream, 0, None, None, None, None) },
            || unsafe { reader.Flush(stream) },
        )
    }

    pub(super) fn read(
        &mut self,
        reader: &IMFSourceReader,
        layout: Layout,
        end: Instant,
        active: &impl Fn() -> bool,
    ) -> Reply {
        let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        self.request(
            layout,
            end,
            active,
            || unsafe { reader.ReadSample(stream, 0, None, None, None, None) },
            || unsafe { reader.Flush(stream) },
        )
    }

    fn request(
        &mut self,
        layout: Layout,
        end: Instant,
        active: &impl Fn() -> bool,
        start: impl FnOnce() -> WinResult<()>,
        flush: impl FnOnce() -> WinResult<()>,
    ) -> Reply {
        self.submit(Format::Video(layout), end, active, start, flush)
    }
    fn submit(
        &mut self,
        layout: Format,
        end: Instant,
        active: &impl Fn() -> bool,
        start: impl FnOnce() -> WinResult<()>,
        flush: impl FnOnce() -> WinResult<()>,
    ) -> Reply {
        let (reply, rx) = mpsc::sync_channel(1);
        self.exchange(
            Pending::Decode { layout, reply },
            rx,
            end,
            active,
            start,
            flush,
        )
    }

    fn exchange<T>(
        &mut self,
        pending: Pending,
        rx: mpsc::Receiver<Result<T, String>>,
        end: Instant,
        active: &impl Fn() -> bool,
        start: impl FnOnce() -> WinResult<()>,
        flush: impl FnOnce() -> WinResult<()>,
    ) -> Result<T, String> {
        self.ready()?;
        if !active() || Instant::now() >= end {
            return Err("Movie decoding stopped".into());
        }
        let failure = match &pending {
            Pending::Decode {
                layout: Format::Video(v),
                ..
            } => Some(v.codec),
            _ => None,
        };
        self.shared
            .lock()
            .map_err(|_| "Movie callback unavailable")?
            .pending = Some(pending);
        // Do not hold the state lock across calls into a decoder.
        if let Err(e) = start() {
            self.retired = true;
            if let Ok(mut state) = self.shared.lock() {
                state.pending = None;
            }
            return Err(match failure {
                Some(codec) => video_error(e, codec),
                None => format!("Windows could not request the media sample ({})", e.code()),
            });
        }
        while active() {
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match rx.recv_timeout(remaining.min(Duration::from_millis(15))) {
                Ok(result) => {
                    if result.is_err() {
                        self.retired = true;
                    }
                    if !active() || Instant::now() >= end {
                        self.retired = true;
                        return Err("Movie decoding stopped".into());
                    }
                    return result;
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        // No subsequent seek or read can use this decoder, even if Flush
        // fails. A callback already copying a sample owns only its own reply.
        self.retired = true;
        drop(rx);
        let (done, confirmation) = mpsc::sync_channel(1);
        if let Ok(mut state) = self.shared.lock() {
            state.pending = None;
            state.flushed = Some(done);
        }
        if flush().is_err()
            || confirmation
                .recv_timeout(Duration::from_millis(250))
                .is_err()
        {
            // A missing acknowledgement must not retain a sender in the
            // callback for the rest of the decoder's lifetime.
            if let Ok(mut state) = self.shared.lock() {
                state.flushed = None;
            }
            return Err("Movie decoding stopped. Windows did not confirm cancellation. Reopen the movie before retrying.".into());
        }
        Err("Movie decoding stopped".into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::S_OK;

    fn layout() -> Layout {
        Layout {
            w: 2,
            h: 2,
            stride: 4,
            codec: "H264",
        }
    }

    fn setup() -> (Requests, IMFSourceReaderCallback) {
        let shared = Arc::new(Mutex::new(State::default()));
        let (lease, _) = mpsc::channel();
        let callback = Callback {
            state: shared.clone(),
            _lease: Arc::new(lease),
        }
        .into();
        (
            Requests {
                shared,
                retired: false,
            },
            callback,
        )
    }

    #[test]
    fn async_read_cancels_stalled_request_and_discards_late_result() {
        let (mut requests, callback) = setup();
        let active = std::cell::Cell::new(true);
        let result = requests.request(
            layout(),
            Instant::now() + Duration::from_secs(2),
            &|| active.get(),
            || {
                active.set(false);
                Ok(())
            },
            || unsafe { callback.OnFlush(0) },
        );
        assert_eq!(result.err().as_deref(), Some("Movie decoding stopped"));
        unsafe {
            callback.OnReadSample(S_OK, 0, 0, 50, None).unwrap();
        }
        assert!(requests.ready().is_err());
        assert!(requests.shared.lock().unwrap().pending.is_none());
        assert!(requests.shared.lock().unwrap().flushed.is_none());
    }

    #[test]
    fn async_read_deadline_and_failed_flush_retire_decoder() {
        let (mut requests, _cb) = setup();
        let result = requests.request(
            layout(),
            Instant::now() + Duration::from_millis(40),
            &|| true,
            || Ok(()),
            || Err(E_FAIL.into()),
        );
        assert!(result
            .err()
            .unwrap()
            .contains("did not confirm cancellation"));
        assert!(requests.ready().is_err());
    }

    #[::core::prelude::v1::test]
    fn async_read_missing_flush_confirmation_retires_and_releases_callback_state() {
        let (mut requests, callback) = setup();
        let state = Arc::downgrade(&requests.shared);
        let active = std::cell::Cell::new(true);
        let result = requests.request(
            layout(),
            Instant::now() + Duration::from_secs(2),
            &|| active.get(),
            || {
                active.set(false);
                Ok(())
            },
            // Windows accepted Flush but never delivered OnFlush.
            || Ok(()),
        );
        assert!(result.err().unwrap().contains("did not confirm cancellation"));
        assert!(requests.ready().is_err());
        assert!(requests.shared.lock().unwrap().pending.is_none());
        // A late sample or flush cannot revive the retired decoder.
        unsafe {
            callback.OnReadSample(S_OK, 0, 0, 50, None).unwrap();
            callback.OnFlush(0).unwrap();
        }
        assert!(requests.ready().is_err());
        assert!(requests.shared.lock().unwrap().flushed.is_none());
        drop(requests);
        assert!(state.upgrade().is_some());
        drop(callback);
        assert!(state.upgrade().is_none());
    }

    #[::core::prelude::v1::test]
    fn async_read_submission_failure_discards_pending_and_rejects_reuse() {
        let (mut requests, callback) = setup();
        let result = requests.request(
            layout(),
            Instant::now() + Duration::from_secs(2),
            &|| true,
            || Err(E_FAIL.into()),
            || panic!("failed submission must not flush"),
        );
        assert!(result.is_err());
        assert!(requests.ready().is_err());
        assert!(requests.shared.lock().unwrap().pending.is_none());
        unsafe { callback.OnReadSample(S_OK, 0, 0, 0, None).unwrap() };
        assert!(requests.request(
            layout(),
            Instant::now() + Duration::from_secs(2),
            &|| true,
            || panic!("retired decoder must not submit"),
            || panic!("retired decoder must not flush"),
        ).is_err());
    }

    #[test]
    fn async_callback_handles_ticks_and_rejects_format_changes() {
        let (mut requests, callback) = setup();
        let read = |requests: &mut Requests, flags: u32| {
            requests.request(
                layout(),
                Instant::now() + Duration::from_secs(2),
                &|| true,
                || unsafe { callback.OnReadSample(S_OK, 0, flags, 42, None) },
                || panic!("unexpected flush"),
            )
        };
        let tick = read(&mut requests, MF_SOURCE_READERF_STREAMTICK.0 as u32).unwrap();
        assert_eq!(tick.at, 42);
        assert!(tick.sample.is_none());
        assert!(read(
            &mut requests,
            MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32
        )
        .is_err());
        assert!(requests.ready().is_err());
    }

    #[test]
    fn async_read_copies_windows_nv12_rows_before_unlock() {
        let _mta = super::super::super::h264::Mta::open().unwrap();
        let (mut requests, callback) = Requests::new().unwrap();
        let sample = unsafe {
            let sample = MFCreateSample().unwrap();
            let buffer = MFCreateMemoryBuffer(12).unwrap();
            let mut ptr = std::ptr::null_mut();
            buffer.Lock(&mut ptr, None, None).unwrap();
            let rows = [16u8, 20, 255, 255, 24, 28, 255, 255, 128, 129, 255, 255];
            std::ptr::copy_nonoverlapping(rows.as_ptr(), ptr, rows.len());
            buffer.Unlock().unwrap();
            buffer.SetCurrentLength(12).unwrap();
            sample.AddBuffer(&buffer).unwrap();
            sample.SetSampleDuration(333333).unwrap();
            sample
        };
        let picture = requests
            .request(
                layout(),
                Instant::now() + Duration::from_secs(2),
                &|| true,
                || unsafe { callback.OnReadSample(S_OK, 0, 0, 23, &sample) },
                || panic!("unexpected flush"),
            )
            .unwrap();
        // Audio copies retain every interleaved PCM byte, with independent
        // stride and budget validation before any allocation or buffer lock.
        assert_eq!(
            copy_pcm(&sample, 4, 12).unwrap(),
            [16, 20, 255, 255, 24, 28, 255, 255, 128, 129, 255, 255]
        );
        assert!(copy_pcm(&sample, 4, 11).is_err());
        assert!(copy_pcm(&sample, 8, 12).is_err());
        drop(sample);
        assert_eq!(
            picture.sample,
            Some((333333, vec![16, 20, 24, 28, 128, 129]))
        );
    }

    #[test]
    fn copies_real_padded_windows_nv12_buffer() {
        let _mta = super::super::super::h264::Mta::open().unwrap();
        const W: usize = 18;
        const H: usize = 4;
        let expected: Vec<u8> = (0..W * H * 3 / 2)
            .map(|i| ((i * 37 + 11) % 256) as u8)
            .collect();
        unsafe {
            let sample = MFCreateSample().unwrap();
            let buffer = MFCreate2DMediaBuffer(W as u32, H as u32, u32::from_le_bytes(*b"NV12"), false).unwrap();
            let plane: IMF2DBuffer = buffer.cast().unwrap();
            let mut scanline = std::ptr::null_mut();
            let mut pitch = 0i32;
            plane.Lock2D(&mut scanline, &mut pitch).unwrap();
            // Unlock before assertions, so an assertion cannot strand the lock.
            plane.Unlock2D().unwrap();
            assert!(!scanline.is_null());
            eprintln!("width={W}, height={H}, physical pitch={pitch}");
            assert!(pitch > W as i32, "expected padded pitch, got {pitch}");
            assert_eq!(plane.GetContiguousLength().unwrap() as usize, expected.len());
            plane.ContiguousCopyFrom(&expected).unwrap();
            sample.AddBuffer(&buffer).unwrap();
            let layout = Layout { w: W, h: H, stride: pitch as usize, codec: "H264" };
            assert_eq!(layout.copy(&sample).unwrap(), expected);
        }
    }

    #[test]
    fn split_nv12_storage_copies_padding_and_rejects_invalid_lengths() {
        let _mta = super::super::super::h264::Mta::open().unwrap();
        unsafe fn sample_from_parts(parts: &[&[u8]]) -> IMFSample {
            let sample = unsafe { MFCreateSample().unwrap() };
            for part in parts {
                let buffer = unsafe { MFCreateMemoryBuffer(part.len() as u32).unwrap() };
                let mut ptr = std::ptr::null_mut();
                unsafe {
                    buffer.Lock(&mut ptr, None, None).unwrap();
                    std::ptr::copy_nonoverlapping(part.as_ptr(), ptr, part.len());
                    buffer.Unlock().unwrap();
                    buffer.SetCurrentLength(part.len() as u32).unwrap();
                    sample.AddBuffer(&buffer).unwrap();
                }
            }
            sample
        }
        let rows = [16u8, 20, 255, 255, 24, 28, 255, 255, 128, 129, 255, 255];
        unsafe {
            // Split in the middle of a row to exercise concatenation before unpacking.
            let padded = sample_from_parts(&[&rows[..5], &rows[5..]]);
            assert_eq!(layout().copy(&padded).unwrap(), [16, 20, 24, 28, 128, 129]);
            let truncated = sample_from_parts(&[&rows[..5], &rows[5..11]]);
            assert!(layout().copy(&truncated).is_err());
            let mismatched = sample_from_parts(&[&rows[..4], &rows[4..7]]);
            assert!(layout().copy(&mismatched).is_err());
            let single_truncated = sample_from_parts(&[&rows[..11]]);
            assert!(layout().copy(&single_truncated).is_err());
        }
    }
}
