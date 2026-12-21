//! Immutable saved-video session. All media readers stay on one private MTA between frames.
use super::{decoded_images, frames::Frames, Plan, Saved};
use super::super::footage::movies;
#[path = "work_video_proxy.rs"]
mod proxy;
pub(crate) use proxy::{Proxy, ProxySource, timeline_cache_end};
use musebench_core::work::document_print::source::Media;
use std::{
    io::Cursor,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
        Arc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
const FRAME_LIMIT: usize = 4 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(45);
pub(super) fn preview_png(
    frame: &image::RgbaImage, deadline: Instant, current: &impl Fn() -> bool,
) -> Result<Vec<u8>, String> {
    if !current() || Instant::now() >= deadline { return Err("Video frame expired".into()); }
    let mut png = Cursor::new(Vec::new());
    frame.write_to(&mut png, image::ImageFormat::Png)
        .map_err(|_| "Video frame could not be encoded")?;
    let bytes = png.into_inner();
    if !current() || Instant::now() >= deadline || bytes.len() > FRAME_LIMIT {
        return Err("Video frame expired or exceeded its output bound".into());
    }
    Ok(bytes)
}
pub(crate) fn preview_with_proxy(
    saved: &Saved, tick: u64, current: &(impl Fn() -> bool + Sync),
    proxy: std::sync::Weak<Proxy>,
) -> Result<Vec<u8>, String> {
    super::frames::preview_with_proxy(saved, tick, current, Some(proxy))
}
pub(crate) fn preview_movies(
    saved: &Saved, files: &movies::Files, tick: u64, current: &(impl Fn() -> bool + Sync),
    proxy: Option<std::sync::Weak<Proxy>>,
) -> Result<Vec<u8>, String> {
    super::frames::preview_movies(saved, files, tick, current, proxy)
}
#[cfg(test)]
pub(crate) struct LifecycleProbe {
    pub stall_at: Option<u64>,
    pub entered: SyncSender<()>,
    pub released: SyncSender<()>,
}
pub(crate) struct Prepared {
    #[cfg(test)]
    probe: Option<LifecycleProbe>,
    saved: Saved,
    movies: movies::Movies,
    proxy: Option<std::sync::Weak<Proxy>>,
    item: String,
    revision: u64,
    start: u64,
    end: u64,
}
impl Prepared {
    pub(crate) fn from_saved(
        saved: &Saved,
        start: u64,
        end: u64,
        current: &(impl Fn() -> bool + Sync),
    ) -> Result<Self, String> {
        Self::from_movies(saved, &Default::default(), start, end, current)
    }
    pub(crate) fn from_movies(
        saved: &Saved, files: &movies::Files, start: u64, end: u64,
        current: &(impl Fn() -> bool + Sync),
    ) -> Result<Self, String> {
        if !current() {
            return Err("Video preparation stopped".into());
        }
        let plan = Plan::playback(&saved.document, start, end)?;
        let movies = movies::capture(saved, files, current)?;
        let mut budget = 64 * 1024 * 1024usize;
        let mut assets = std::collections::BTreeMap::new();
        for id in &plan.asset_ids {
            if !current() {
                return Err("Video preparation stopped".into());
            }
            if movies.contains_key(*id) { continue; }
            let media = saved
                .assets
                .get(*id)
                .ok_or("Missing reviewed visual source")?;
            budget = budget
                .checked_sub(media.bytes.len())
                .ok_or("Video session exceeds its source budget")?;
            assets.insert(
                (*id).to_owned(),
                Media {
                    name: media.name.clone(),
                    media_type: media.media_type.clone(),
                    bytes: media.bytes.clone(),
                },
            );
        }
        let item = saved.document["id"]
            .as_str()
            .ok_or("Missing video identity")?
            .to_owned();
        let revision = saved.document["revision"]
            .as_u64()
            .ok_or("Missing video revision")?;
        if !current() {
            return Err("Video preparation stopped".into());
        }
        Ok(Self {
            #[cfg(test)]
            probe: None,
            proxy: None,
            movies,
            saved: Saved {
                document: saved.document.clone(),
                assets,
            },
            item,
            revision,
            start,
            end,
        })
    }
    pub(crate) fn matches(&self, item: &str, revision: u64) -> bool {
        self.item == item && self.revision == revision
    }
    pub(crate) fn using_proxy(mut self, proxy: Option<std::sync::Weak<Proxy>>) -> Self {
        self.proxy = proxy;
        self
    }
    #[cfg(test)]
    pub(crate) fn with_lifecycle_probe(mut self, probe: LifecycleProbe) -> Self {
        self.probe = Some(probe);
        self
    }
    /// Run on the background executor. The caller checks its session/revision before publishing.
    pub(crate) fn start(self, active: Arc<AtomicBool>) -> Result<Playback, String> {
        if !active.load(Ordering::Acquire) {
            return Err("Video playback stopped".into());
        }
        let (send, receive) = mpsc::sync_channel::<Request>(1);
        let (ready, initial) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let cancel = stop.clone();
        let running = active.clone();
        let item = self.item.clone();
        let revision = self.revision;
        #[cfg(test)]
        let opens = Arc::new(std::sync::atomic::AtomicU64::new(0));
        #[cfg(test)]
        let worker_opens = opens.clone();
        let worker = std::thread::Builder::new()
            .name("Work video playback".into())
            .spawn(move || {
                let current = || running.load(Ordering::Acquire) && !cancel.load(Ordering::Acquire);
                let result: Result<(), String> = (|| {
                    let deadline = Instant::now() + DEADLINE;
                    let _mta = super::super::h264::Mta::open()?;
                    let plan = Plan::playback(&self.saved.document, self.start, self.end)?;
                    let images = decoded_images(&self.saved, &plan, &|| current() && Instant::now() < deadline)?;
                    let mut frames = Frames::new(&plan)?;
                    frames.movies = self.movies;
                    frames.proxy = self.proxy.filter(|weak| {
                        weak.upgrade().is_some_and(|p| p.matches_saved(&self.saved))
                    });
                    if !current() || Instant::now() >= deadline {
                        return Err("Video preparation stopped".to_string());
                    }
                    let _ = ready.try_send(Ok(()));
                    let mut last = self.start;
                    while current() {
                        let request = match receive.recv_timeout(Duration::from_millis(20)) {
                            Ok(r) => r,
                            Err(mpsc::RecvTimeoutError::Timeout) => continue,
                            Err(_) => break,
                        };
                        let Request {
                            tick,
                            deadline,
                            reply,
                        } = request;
                        #[cfg(test)]
                        if let Some(probe) = &self.probe {
                            if probe.stall_at == Some(tick) {
                                // Model a pending decoder read at the worker boundary.
                                // Cancellation must wake the worker without a reply.
                                let _ = probe.entered.try_send(());
                                while current() && Instant::now() < deadline {
                                    std::thread::sleep(Duration::from_millis(5));
                                }
                            }
                        }
                        let result = (|| {
                            if !current() || Instant::now() >= deadline {
                                return Err("Video frame expired".into());
                            }
                            if tick < self.start || tick >= self.end {
                                return Err("Seek requires a new saved video session".to_string());
                            }
                            if let Some(png) = frames.proxy.as_ref().and_then(std::sync::Weak::upgrade)
                                .and_then(|p| p.composed(tick))
                            {
                                return Ok(png);
                            }
                            if tick < last {
                                return Err("Seek requires a new saved video session".to_string());
                            }
                            let frame = frames.render(
                                &self.saved,
                                &plan,
                                &images,
                                tick as f64,
                                deadline,
                                &current,
                            )?;
                            let bytes = preview_png(&frame, deadline, &current)?;
                            last = tick;
                            Ok(bytes)
                        })();
                        #[cfg(test)]
                        worker_opens.store(frames.decoder_opens(), Ordering::Release);
                        let failed = result.as_ref().err().cloned();
                        let _ = reply.try_send(result);
                        if let Some(error) = failed {
                            return Err(error);
                        }
                    }
                    Ok(())
                })();
                // The inner scope has dropped Frames, its decoders and Mta.
                #[cfg(test)]
                if let Some(probe) = &self.probe {
                    let _ = probe.released.try_send(());
                }
                if let Err(e) = &result {
                    let _ = ready.try_send(Err(e.clone()));
                }
                if current() {
                    result
                } else {
                    Ok(())
                }
            })
            .map_err(|_| "Video playback worker unavailable")?;
        let mut playback = Playback {
            item,
            revision,
            active,
            stop,
            send: Some(send),
            worker: Some(worker),
            #[cfg(test)]
            opens,
        };
        match initial.recv_timeout(DEADLINE) {
            Ok(Ok(())) => Ok(playback),
            Ok(Err(e)) => {
                playback.cancel();
                Err(e)
            }
            Err(_) => {
                playback.cancel();
                Err("Video preparation did not finish in time".into())
            }
        }
    }
}
struct Request {
    tick: u64,
    deadline: Instant,
    reply: SyncSender<Result<Vec<u8>, String>>,
}
/// Send/Sync through Arc<Mutex<_>>; never move the thread-confined decoder objects to the UI.
pub(crate) struct Playback {
    item: String,
    revision: u64,
    active: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    send: Option<SyncSender<Request>>,
    worker: Option<JoinHandle<Result<(), String>>>,
    #[cfg(test)]
    opens: Arc<std::sync::atomic::AtomicU64>,
}
impl Playback {
    pub(crate) fn matches(&self, item: &str, revision: u64) -> bool {
        self.item == item && self.revision == revision
    }
    pub(crate) fn frame(&mut self, tick: u64) -> Result<Vec<u8>, String> {
        if !self.current() {
            return Err("Video playback stopped".into());
        }
        let deadline = Instant::now() + DEADLINE;
        let (reply, receive) = mpsc::sync_channel(1);
        self.send
            .as_ref()
            .ok_or("Video playback closed")?
            .try_send(Request {
                tick,
                deadline,
                reply,
            })
            .map_err(|_| "Video playback worker unavailable")?;
        loop {
            if !self.current() || Instant::now() >= deadline {
                self.cancel();
                return Err("Video playback stopped or frame expired".into());
            }
            match receive.recv_timeout(Duration::from_millis(10)) {
                Ok(result) => {
                    if !self.current() {
                        return Err("Video playback stopped".into());
                    }
                    if result.is_err() {
                        self.cancel();
                    }
                    return result;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(_) => {
                    self.cancel();
                    return Err("Video playback worker ended before its frame".into());
                }
            }
        }
    }
    #[cfg(test)]
    pub(crate) fn queue_probe_frame(&mut self, tick: u64) {
        let (reply, _receive) = mpsc::sync_channel(1);
        assert!(self.send.as_ref().unwrap().try_send(Request {
            tick, deadline: Instant::now() + DEADLINE, reply,
        }).is_ok());
    }
    fn current(&self) -> bool {
        self.active.load(Ordering::Acquire) && !self.stop.load(Ordering::Acquire)
    }
    fn cancel(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.send.take();
    }
    /// Background-only: confirms decoder/MTA cleanup; drop alone never blocks the UI.
    pub(crate) fn stop(&mut self) -> Result<(), String> {
        self.cancel();
        if let Some(worker) = self.worker.take() {
            worker
                .join()
                .map_err(|_| "Video playback cleanup could not be confirmed")??;
        }
        Ok(())
    }
    #[cfg(test)]
    pub(crate) fn decoder_opens(&self) -> u64 {
        self.opens.load(Ordering::Acquire)
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
#[path = "work_video_playback_retirement_test.rs"]
mod retirement_test;
