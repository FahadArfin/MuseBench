//! Session-local playback proxies. The form owns the only long-lived strong
//! reference. Playback and scrubbing may borrow it for one frame at a time.
use super::*;
use crate::work_document_export::video_playback::{Prepared, Proxy, ProxySource, timeline_cache_end};
use musebench_core::work::creative_edit::controls::timeline::index::ClipIndex;
use std::sync::{Weak, atomic::{AtomicBool, Ordering}};

pub(super) struct State {
    active: Arc<AtomicBool>,
    index: Weak<ClipIndex>,
    clip: Option<String>,
    preparing: bool,
    message: String,
    cache: Option<Arc<Proxy>>,
}

impl Drop for State {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
        if let Some(cache) = &self.cache { cache.set_enabled(false); }
    }
}

impl State {
    pub(super) fn accepts(&self, clip: Option<&str>) -> bool {
        self.clip.as_deref().is_none_or(|id| clip == Some(id))
    }

    pub(super) fn current(&self, t: &Timeline, clip: Option<&str>) -> bool {
        self.accepts(clip)
            && self.index.upgrade().is_some_and(|i| Arc::ptr_eq(&i, &t.index))
    }

    pub(super) fn link(&self, item: &str, rev: u64) -> Option<Weak<Proxy>> {
        let cache = self.cache.as_ref().filter(|p| p.matches(item, rev))?;
        Some(Arc::downgrade(cache))
    }
}

enum Scope {
    Playhead,
    Marks,
    Clip(String),
}

enum Source {
    Timeline(Prepared),
    Clip(ProxySource),
}

fn prepare(
    v: &mut OrdinaryStartupView, index: &Arc<ClipIndex>, scope: &Scope,
    window: &mut Window, cx: &mut Context<OrdinaryStartupView>,
) {
    if v.work.busy || v.work.fenced || v.work.has_unsaved() { return; }
    let Some((item, revision, doc)) = &v.work.selected else { return; };
    let Some(t) = doc.controls.timeline.as_ref().filter(|t| Arc::ptr_eq(index, &t.index)) else { return; };
    let (item, rev, tb) = (item.clone(), *revision, doc.controls.timebase);
    let rate = t.frame_rate;
    let Some(f) = v.work.objects.as_ref().and_then(|panel| panel.timeline.as_ref()) else { return; };
    if f.proxy.as_ref().is_some_and(|p| p.preparing) { return; }
    let (clip, start, end) = match scope {
        Scope::Playhead => {
            if f.seconds.update(cx, |i, cx| i.marked_text_range(window, cx).is_some()) { return; }
            let Some(start) = range::clock(f, tb, t.end, cx) else { return; };
            (None, start, t.end)
        }
        Scope::Marks => {
            let [Some(a), Some(b)] = f.marks else { return; };
            (None, a, b)
        }
        Scope::Clip(id) => {
            let Some(c) = t.clip(id).filter(|c| c.kind == "video" && f.clip.as_ref() == Some(id)) else { return; };
            (Some(id.clone()), f.marks[0].unwrap_or(c.start),
                f.marks[1].unwrap_or_else(|| c.start.saturating_add(c.duration)))
        }
    };
    if start >= end || end > t.end { return; }
    let Some(f) = active(v) else { return; };
    let token = Arc::new(AtomicBool::new(true));
    f.proxy = Some(State {
        clip: clip.clone(), active: token.clone(), index: Arc::downgrade(index),
        preparing: true, message: if clip.is_some() {
            "Preparing a temporary clip proxy…".into()
        } else {
            "Rendering the timeline with transitions and captions…".into()
        }, cache: None,
    });
    let job = surface_preview::VisualJob::from_counter(v.work.visual_jobs.clone());
    let owner = v.work.owner.clone();
    let worker = token.clone();
    let task = cx.background_executor().spawn(async move {
        let _job = job;
        let source = {
            let live = || worker.load(Ordering::Acquire);
            if !live() { return Err("Preview preparation cancelled".into()); }
            // Avoid an uninterruptible wait behind another library operation.
            // The caller can retry once that operation has finished.
            let guard = owner.try_lock().map_err(|_| "Video library is busy or unavailable. Try again shortly.")?;
            let library = guard.as_ref().ok_or("Video library closed")?;
            if !live() { return Err("Preview preparation cancelled".into()); }
            if let Some(id) = clip {
                Source::Clip(library.prepare_clip_proxy_files(&item, rev, &id, live, true, |saved, files| {
                    Ok(ProxySource::capture_movies(saved, files, &id, start, end, &live))
                }).map_err(|_| "The selected movie could not be reviewed. Reopen the saved clip.")??)
            } else {
                let until = timeline_cache_end(start, end, tb, rate)?;
                Source::Timeline(library.prepare_video_range_files(
                    &item, rev, u64::from(start), until, false, live,
                    |saved, files, a, b| Ok(Prepared::from_movies(saved, files, a, b, &live)),
                ).map_err(|_| "Review the saved sources or choose a shorter marked range.")??)
            }
        };
        match source {
            Source::Clip(source) => source.prepare(worker),
            Source::Timeline(prepared) => prepared.timeline_cache(worker),
        }
    });
    cx.spawn(async move |view, cx| {
        let result = task.await;
        let _ = view.update(cx, |v, cx| {
            let Some((item, revision, doc)) = &v.work.selected else { return; };
            let Some(current_index) = doc.controls.timeline.as_ref().map(|t| t.index.clone()) else { return; };
            let matches = result.as_ref().is_err() || result.as_ref().is_ok_and(|p| p.matches(item, *revision));
            let Some(state) = active(v).and_then(|f| f.proxy.as_mut())
                .filter(|state| Arc::ptr_eq(&state.active, &token)
                    && state.index.upgrade().is_some_and(|i| Arc::ptr_eq(&i, &current_index)))
                else { return; };
            state.preparing = false;
            if !matches || !token.load(Ordering::Acquire) {
                state.message = if matches {
                    "Preview preparation cancelled.".into()
                } else {
                    "The timeline changed. Prepare the preview again.".into()
                };
                cx.notify();
                return;
            }
            match result {
                Ok(proxy) => {
                    let (a, b) = proxy.span();
                    let tail = if b < u64::from(end) { " · Original picture outside the cached range" } else { "" };
                    let name = if state.clip.is_some() { "Clip proxy" } else { "Timeline" };
                    state.message = format!("{name} {}–{} s · {} frames · {:.1} MiB in memory{tail}",
                        seconds(a as u32, tb), seconds(b as u32, tb), proxy.frame_count(),
                        proxy.bytes() as f64 / 1_048_576.);
                    state.cache = Some(Arc::new(proxy));
                }
                Err(error) => state.message = format!("Preview cache unavailable. {error}"),
            }
            cx.notify();
        });
    }).detach();
    cx.notify();
}

pub(super) fn controls(
    f: &Form, t: &Timeline, tb: u64, busy: bool, cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let state = f.proxy.as_ref().filter(|p| p.current(t, f.clip.as_deref()));
    let preparing = state.is_some_and(|s| s.preparing);
    let index = t.index.clone();
    let can_start = range::clock(f, tb, t.end, cx).is_some_and(|tick| tick < t.end);
    let mut row = div().flex().flex_wrap().gap_2()
        .child(Button::new("work.video.cache.timeline").label("Cache timeline from playhead")
            .on_activate(busy || preparing || !can_start,
                cx.listener(move |v, _, w, cx| prepare(v, &index, &Scope::Playhead, w, cx))));
    if let [Some(a), Some(b)] = f.marks {
        let index = t.index.clone();
        row = row.child(Button::new("work.video.cache.marks").label("Cache marked timeline range")
            .on_activate(busy || preparing || a >= b,
                cx.listener(move |v, _, w, cx| prepare(v, &index, &Scope::Marks, w, cx))));
    }
    let clip = f.clip.as_deref().and_then(|id| t.clip(id)).filter(|c| c.kind == "video");
    if let Some(c) = clip {
        let index = t.index.clone();
        let scope = Scope::Clip(c.id.clone());
        let marked = f.marks.iter().any(Option::is_some);
        row = row.child(Button::new("work.video.proxy.prepare")
            .label(if marked { "Prepare proxy for marked range" } else { "Prepare selected video proxy" })
            .on_activate(busy || preparing, cx.listener(move |v, _, w, cx| prepare(v, &index, &scope, w, cx))));
    }
    if let Some(proxy) = state.and_then(|s| s.cache.as_ref()) {
        let weak = Arc::downgrade(proxy);
        let index = t.index.clone();
        let tick = proxy.span().0 as u32;
        row = row.child(Button::new("work.video.cache.show").label("Show cache start")
            .on_activate(busy, cx.listener(move |v, _, w, cx| {
                range::seek_tick(v, &index, tick, w, cx);
            })));
        let (first, until) = proxy.span();
        let index = t.index.clone();
        row = row.child(Button::new("work.video.cache.play").label("Play cached range")
            .on_activate(busy || !proxy.enabled() || until <= first.saturating_add(1),
                cx.listener(move |v, _, w, cx| {
                    range::seek_tick(v, &index, tick, w, cx);
                    v.play_cached_video(first, until, w, cx);
                })));
        row = row.child(Button::new("work.video.proxy.toggle")
            .label(if proxy.enabled() { "Use original picture" } else { "Use cached frames" })
            .on_activate(busy, cx.listener(move |_, _, _, cx| {
                if let Some(proxy) = weak.upgrade() {
                    proxy.set_enabled(!proxy.enabled());
                    cx.notify();
                }
            })));
    }
    if let Some(state) = state {
        let token = state.active.clone();
        row = row.child(Button::new("work.video.proxy.release")
            .label(if preparing { "Cancel preparation" } else { "Clear preview cache" })
            .on_activate(preparing && !token.load(Ordering::Acquire), cx.listener(move |v, _, _, cx| {
                if let Some(f) = active(v) {
                    if let Some(state) = f.proxy.as_mut().filter(|p| Arc::ptr_eq(&p.active, &token)) {
                        if state.preparing {
                            state.active.store(false, Ordering::Release);
                            state.message = "Stopping preview preparation…".into();
                        } else {
                            f.proxy = None;
                        }
                        cx.notify();
                    }
                }
            })));
        row = row.child(div().id("work.video.proxy.status").role(Role::Status)
            .aria_label(state.message.clone()).child(state.message.clone()));
    }
    let mut panel = div().flex().flex_col().gap_2().child(row)
        .child("Timeline preview includes all visible tracks, transitions and captions for up to 10 seconds, 300 frames or 48 MiB. Uncached times, audio and export use original media.");
    if clip.is_some() {
        panel = panel.child("A selected clip proxy caches just that movie at reduced size for up to 30 seconds, 600 frames or 12 MiB. Preparing a new range replaces the current cache.");
    }
    panel
}
