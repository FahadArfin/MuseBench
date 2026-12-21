//! Saved local Video playback. Tests use the offline sink and never open the output device.
use super::{
    audio::{Mix, RATE},
    h264::Mta,
};
use musebench_core::work::{document_print::source::Saved, video_export::Plan};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
#[path = "work_video_preview_device.rs"]
mod device;
static DEVICE_LEASE: AtomicBool = AtomicBool::new(false);
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PlaybackStatus {
    Starting,
    Playing,
    Completed,
    Stopped,
    Failed(String),
    CleanupUnconfirmed(String),
}
pub(crate) struct Prepared {
    mix: Mix<'static>,
    start: u64,
    end: u64,
    timebase: u64,
    item: String,
    revision: u64,
}
impl Prepared {
    pub(crate) fn from_saved(
        saved: &Saved,
        start_tick: u64,
        end_tick: u64,
        current: &(impl Fn() -> bool + Sync),
    ) -> Result<Self, String> {
        Self::from_movies(saved, &Default::default(), start_tick, end_tick, current)
    }
    pub(crate) fn from_movies(
        saved: &Saved, files: &super::footage::movies::Files, start_tick: u64, end_tick: u64,
        current: &(impl Fn() -> bool + Sync),
    ) -> Result<Self, String> {
        if !current() {
            return Err("Audio preparation stopped".into());
        }
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("Work preview audio prepare".into())
                .spawn_scoped(scope, || {
                    let _mta = Mta::open()?;
                    let plan = Plan::audio_preview(&saved.document, start_tick, end_tick)
                        .map_err(String::from)?;
                    let movies = super::footage::movies::capture(saved, files, current)?;
                    let mix = Mix::preview_movies(
                        saved,
                        &plan,
                        Instant::now() + Duration::from_secs(20),
                        current,
                        Some(&movies),
                    )?;
                    if !current() {
                        return Err("Audio preparation stopped".into());
                    }
                    Ok(Self {
                        mix,
                        start: start_tick,
                        end: end_tick,
                        timebase: plan.timebase,
                        item: saved.document["id"]
                            .as_str()
                            .ok_or("Missing saved audio identity")?
                            .into(),
                        revision: saved.document["revision"]
                            .as_u64()
                            .ok_or("Missing saved audio revision")?,
                    })
                })
                .map_err(|_| "Audio preparation thread unavailable".to_string())?
                .join()
                .map_err(|_| "Audio preparation ended unexpectedly".to_string())?
        })
    }
    pub(crate) fn has_audio(&self) -> bool {
        self.mix.audible()
    }
    pub(crate) fn matches(&self, item: &str, revision: u64) -> bool {
        self.item == item && self.revision == revision
    }
    pub(crate) fn play(self, active: Arc<AtomicBool>) -> Result<Playback, String> {
        if !self.has_audio() {
            return Err("This range has no audible source; use the visual clock".into());
        }
        if !active.load(Ordering::Acquire) {
            return Err("Audio playback stopped".into());
        }
        if DEVICE_LEASE.swap(true, Ordering::AcqRel) {
            return Err("A previous audio stream has not finished closing".into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let tick = Arc::new(AtomicU64::new(self.start));
        let status = Arc::new(Mutex::new(PlaybackStatus::Starting));
        let (cancel, position, state) = (stop.clone(), tick.clone(), status.clone());
        let worker = std::thread::Builder::new()
            .name("Work preview audio output".into())
            .spawn(move || {
                let current = || active.load(Ordering::Acquire) && !cancel.load(Ordering::Acquire);
                let set = |s| {
                    if let Ok(mut value) = state.lock() {
                        *value = s;
                    }
                };
                if !current() {
                    DEVICE_LEASE.store(false, Ordering::Release);
                    set(PlaybackStatus::Stopped);
                    return;
                }
                let mut sink = match device::Output::open() {
                    Ok(s) => s,
                    Err(e) => {
                        DEVICE_LEASE.store(false, Ordering::Release);
                        set(PlaybackStatus::Failed(e));
                        return;
                    }
                };
                let result = run(&self, &mut sink, &current, |frames| {
                    position.store(
                        preview_position(self.start, self.end, frames, self.timebase),
                        Ordering::Release,
                    );
                    set(PlaybackStatus::Playing);
                });
                if !matches!(result, PlaybackStatus::CleanupUnconfirmed(_)) {
                    DEVICE_LEASE.store(false, Ordering::Release);
                }
                set(result);
            })
            .map_err(|_| {
                DEVICE_LEASE.store(false, Ordering::Release);
                "Audio output thread unavailable".to_string()
            })?;
        Ok(Playback {
            stop,
            tick,
            status,
            worker: Some(worker),
        })
    }
}
pub(crate) struct Playback {
    stop: Arc<AtomicBool>,
    tick: Arc<AtomicU64>,
    status: Arc<Mutex<PlaybackStatus>>,
    worker: Option<JoinHandle<()>>,
}
impl Playback {
    pub(crate) fn position_tick(&self) -> u64 {
        self.tick.load(Ordering::Acquire)
    }
    pub(crate) fn status(&self) -> PlaybackStatus {
        self.status.lock().map(|s| s.clone()).unwrap_or_else(|_| {
            PlaybackStatus::CleanupUnconfirmed("Audio status unavailable".into())
        })
    }
    pub(crate) fn stop(&mut self) -> PlaybackStatus {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            if worker.join().is_err() {
                if let Ok(mut s) = self.status.lock() {
                    *s = PlaybackStatus::CleanupUnconfirmed(
                        "Audio worker cleanup could not be confirmed".into(),
                    );
                }
            }
        }
        self.status()
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        // The worker owns its WinMM handle and device lease until it exits.
        // Dropping a UI owner must never wait for a blocking driver call;
        // callers needing a cleanup receipt use stop() on a background thread.
        self.stop.store(true, Ordering::Release);
    }
}
trait Sink {
    fn close(&mut self) -> Result<(), String>;
    fn ready(&mut self) -> Result<bool, String>;
    fn submit(&mut self, pcm: Vec<u8>) -> Result<(), String>;
    fn position(&mut self) -> Result<u64, String>;
    fn empty(&self) -> bool;
    fn wait(&self) {
        std::thread::sleep(Duration::from_millis(5));
    }
}
fn run(
    prepared: &Prepared,
    sink: &mut impl Sink,
    current: &impl Fn() -> bool,
    update: impl FnMut(u64),
) -> PlaybackStatus {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        drive(prepared, sink, current, update)
    }))
    .unwrap_or_else(|_| Err("The audio output worker ended unexpectedly".into()));
    match sink.close() {
        Ok(()) => match result {
            Ok(true) => PlaybackStatus::Completed,
            Ok(false) => PlaybackStatus::Stopped,
            Err(e) => PlaybackStatus::Failed(e),
        },
        Err(e) => PlaybackStatus::CleanupUnconfirmed(e),
    }
}
// Plan::audio_preview allows large tick values, so multiply in a wider type.
fn preview_chunk_count(duration: u64, timebase: u64) -> Result<usize, String> {
    if timebase == 0 {
        return Err("Invalid saved audio clock".into());
    }
    let count = (u128::from(duration) * 50).div_ceil(u128::from(timebase));
    usize::try_from(count).map_err(|_| "Audio preview range is too large".into())
}
fn preview_position(start: u64, end: u64, frames: u64, timebase: u64) -> u64 {
    let elapsed = u128::from(frames) * u128::from(timebase) / RATE as u128;
    (u128::from(start) + elapsed).min(u128::from(end)) as u64
}
fn preview_frame_count(duration: u64, timebase: u64) -> Result<u64, String> {
    if timebase == 0 { return Err("Invalid saved audio clock".into()); }
    let count = (u128::from(duration) * RATE as u128 + u128::from(timebase) / 2)
        / u128::from(timebase);
    u64::try_from(count).map_err(|_| "Audio preview range is too large".into())
}
#[cfg(test)]
#[test]
fn preview_position_and_frame_count_handle_large_clocks() {
    assert_eq!(preview_position(u64::MAX - 5, u64::MAX, u64::MAX, u64::MAX), u64::MAX);
    assert_eq!(preview_position(5, 100, 0, u64::MAX), 5);
    assert_eq!(preview_frame_count(u64::MAX, u64::MAX), Ok(RATE as u64));
    assert!(preview_frame_count(u64::MAX, 1).is_err());
    assert!(preview_frame_count(1, 0).is_err());
}
#[cfg(test)]
#[test]
fn preview_chunk_count_handles_large_clock_without_overflow() {
    assert_eq!(preview_chunk_count(u64::MAX, u64::MAX), Ok(50));
    assert_eq!(preview_chunk_count(1, 100), Ok(1));
    assert!(preview_chunk_count(1, 0).is_err());
}
fn drive(
    prepared: &Prepared,
    sink: &mut impl Sink,
    current: &impl Fn() -> bool,
    mut update: impl FnMut(u64),
) -> Result<bool, String> {
    let count = preview_chunk_count(prepared.end - prepared.start, prepared.timebase)?;
    let total = preview_frame_count(prepared.end - prepared.start, prepared.timebase)?;
    let (mut next, mut previous, mut advanced) = (0, 0, Instant::now());
    loop {
        if !current() {
            return Ok(false);
        }
        if next < count && sink.ready()? {
            let bytes = prepared.mix.samples(next, 50);
            if !bytes.is_empty() {
                sink.submit(bytes)?;
            }
            next += 1;
        }
        let position = sink.position()?.min(total);
        if position < previous {
            return Err("Audio device position moved backwards".into());
        }
        if position > previous {
            previous = position;
            advanced = Instant::now();
        }
        update(position);
        if next == count && sink.empty() {
            update(total);
            return Ok(true);
        }
        if advanced.elapsed() > Duration::from_secs(2) {
            return Err("Audio output stopped advancing".into());
        }
        sink.wait();
    }
}
#[cfg(test)]
#[path = "work_video_preview_audio_test.rs"]
mod tests;

#[cfg(test)]
#[test]
fn playback_drop_requests_stop_without_waiting_for_worker() {
    let (release, wait) = std::sync::mpsc::channel::<()>();
    let (dropped, observed) = std::sync::mpsc::channel::<bool>();
    let stop = Arc::new(AtomicBool::new(false));
    let worker = std::thread::spawn(move || { let _ = wait.recv(); });
    let output = Playback {
        stop: stop.clone(), tick: Arc::new(AtomicU64::new(0)),
        status: Arc::new(Mutex::new(PlaybackStatus::Starting)), worker: Some(worker),
    };
    let dropper = std::thread::spawn(move || { drop(output); let _ = dropped.send(true); });
    let returned = observed.recv_timeout(Duration::from_secs(1)).is_ok();
    let cancelled = stop.load(Ordering::Acquire);
    let _ = release.send(());
    dropper.join().unwrap();
    assert!(returned, "drop waited for the playback worker");
    assert!(cancelled, "drop must request playback cancellation");
}
