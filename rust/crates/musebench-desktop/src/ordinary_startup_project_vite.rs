//! The saved-project preview owns one reviewed Vite process tree. Closing or
//! changing owners cancels that tree before another launch is possible.
use super::*;
use crate::{
    muse_image_picker::{FilePoll, GoalNodePicker},
    ordinary_vite_owner::owns_loopback,
    retained_vite_preview::{BrowserExit, ViteViewer},
    webview::PreviewStorage,
};
use musebench_platform::process::{GoalCheckStatus, ProcessError, VitePreviewReview, ViteProcess};
use std::{
    net::{Ipv4Addr, TcpListener},
    sync::{
        Mutex, Weak,
        OnceLock, atomic::AtomicU16,
    },
};
const REVIEW_LIMIT: Duration = Duration::from_secs(90);
const START_LIMIT: Duration = Duration::from_secs(30);
const SERVER_LIMIT: Duration = Duration::from_secs(30 * 60);
const CLEANUP: &str =
    "Vite process cleanup is unconfirmed. Reopen the workspace before starting another server.";
const RELOAD: &str = "Reload files to refresh this project and review another command.";

enum ViteStartFailure {
    Setup(&'static str),
    Process(ProcessError),
}

struct Review {
    command: VitePreviewReview,
    picker: GoalNodePicker,
    node: String,
    script: String,
    until: Instant,
}

struct Session {
    cancel: AtomicBool,
    live: Arc<AtomicBool>,
    port: AtomicU16,
    process: OnceLock<ViteProcess>,
    witness: Mutex<Weak<AtomicBool>>,
}
impl Session {
    fn new() -> Self {
        Self {
            cancel: AtomicBool::new(false),
            live: Arc::new(AtomicBool::new(true)),
            port: AtomicU16::new(0),
            process: OnceLock::new(),
            witness: Mutex::new(Weak::new()),
        }
    }
    fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
        self.live.store(false, Ordering::Release);
        if let Ok(mut slot) = self.witness.lock() {
            if let Some(flag) = std::mem::take(&mut *slot).upgrade() {
                flag.store(false, Ordering::Release);
            }
        }
    }
    fn publish(&self, flag: Arc<AtomicBool>) -> Option<Arc<AtomicBool>> {
        let mut slot = self.witness.lock().ok()?;
        if !self.live.load(Ordering::Acquire) || self.cancel.load(Ordering::Acquire) {
            flag.store(false, Ordering::Release);
            return None;
        }
        if let Some(old) = slot.upgrade().filter(|prior| !Arc::ptr_eq(prior, &flag)) {
            old.store(false, Ordering::Release);
        }
        *slot = Arc::downgrade(&flag);
        Some(flag)
    }
}

#[derive(Default)]
pub(super) struct Development {
    review: Option<Review>,
    session: Option<Arc<Session>>,
    pub(super) viewer: Option<ViteViewer>,
    browser_exit: Option<BrowserExit>,
    ready: bool,
    close_after: bool,
    pub(super) close_window_after: bool,
    interrupted: Option<&'static str>,
    running_name: Option<String>,
    waiting_since: Option<Instant>,
}
impl Drop for Development {
    fn drop(&mut self) {
        if let Some(job) = &self.session {
            job.stop();
        }
        if let Some(review) = &mut self.review {
            review.picker.revoke();
        }
    }
}

impl Development {
    pub(super) fn running(&self) -> bool {
        self.session.is_some()
    }
    pub(super) fn active(&self) -> bool {
        self.running() || self.review.is_some()
    }
    pub(super) fn closing_preview(&self) -> bool {
        self.close_after && self.session.as_ref().is_some_and(|job| job.cancel.load(Ordering::Acquire))
    }
    pub(super) fn request_stop(&mut self, close: bool, cx: &App) {
        self.close_after |= close;
        if let Some(job) = &self.session {
            job.stop();
        }
        if let Some(mut v) = self.viewer.take() {
            let _ = v.hide_document(cx);
            self.browser_exit = v.shutdown();
        }
        self.ready = false;
    }
    fn matches(&self, job: &Arc<Session>) -> bool {
        self.session.as_ref().is_some_and(|j| Arc::ptr_eq(job, j))
    }
    fn fail(&mut self, reason: &'static str, cx: &App) {
        self.interrupted.get_or_insert(reason);
        self.request_stop(false, cx);
    }
    pub(super) fn poll(
        &mut self,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Arc<AtomicBool>> {
        let job = self.session.clone()?;
        if job.cancel.load(Ordering::Acquire) {
            return None;
        }
        if !job.live.load(Ordering::Acquire) {
            self.fail("The server or the private viewer closed.", cx);
            return None;
        }
        let Some(viewer) = self.viewer.as_mut() else {
            return None;
        };
        match viewer.poll_document(w, cx) {
            Err(()) => {
                let reason = viewer.failure_reason();
                self.fail(reason, cx);
                None
            }
            Ok(ready) => {
                self.ready = ready;
                if ready {
                    self.waiting_since = None;
                    return viewer.witness(cx).and_then(|witness| job.publish(witness));
                }
                if self
                    .waiting_since
                    .get_or_insert_with(Instant::now)
                    .elapsed()
                    > START_LIMIT
                {
                    self.fail("The private viewer did not finish loading in time.", cx);
                }
                None
            }
        }
    }
}

impl OrdinaryStartupView {
    fn vite_idle(&self, generation: u64) -> bool {
        let pane = &self.project_preview;
        pane.generation == generation
            && pane.active()
            && pane.owner.as_ref() == self.project_preview_target()
            && !self.vite_cleanup_unknown
            && !pane.loading
            && !pane.retiring
            && !pane.development.running()
            && !self.opening
            && !self.closing
            && !self.navigation.writing
            && !self.checkpoints.writing
            && !self.background_writes_active()
            && !self.busy_behind_document(self.local_cli.busy())
    }
    fn choose_vite(
        &mut self,
        generation: u64,
        script: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.vite_idle(generation) || self.project_preview.development.active() {
            return;
        }
        let Some(owner) = self.project_preview_target().cloned() else {
            return;
        };
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let pane = &mut self.project_preview;
        let Some(snapshot) = pane.snapshot.clone() else {
            return;
        };
        if !snapshot.matches_owner(&owner.project_id, &task) || !pane.scripts.contains(&script) {
            return;
        }
        if !pane.retire(cx) { cx.notify(); return; }
        let generation = pane.generation;
        let selection = format!("project-vite:{generation}:{}", snapshot.revision);
        let Ok(mut picker) = GoalNodePicker::begin(&selection, w, cx) else {
            pane.notice = "The trusted Node picker could not open.".into();
            cx.notify();
            return;
        };
        pane.loading = true;
        pane.notice = "Choose the trusted Node executable for this development server.".into();
        let profile = self.saved.profile.clone();
        cx.spawn_in(w,async move |this,cx|{
            let image=loop{
                let event=this.update_in(cx,|view,w,cx|picker.poll(
                    view.project_preview.generation==generation && view.project_preview.loading
                    && view.project_preview_target()==Some(&owner) && !view.closing && !view.opening,w,cx));
                match event{
                    Ok(FilePoll::Ready(image))=>break Ok(image),
                    Ok(FilePoll::Verifying|FilePoll::Waiting)=>cx.background_executor().timer(Duration::from_millis(35)).await,
                    Ok(FilePoll::Cancelled)=>break Err("Node selection cancelled."),
                    _=>break Err("The selected Node executable could not be verified."),
                }
            };
            let target=owner.clone();
            let result=match image{
                Ok(image)=>cx.background_executor().spawn(async move{
                    let node=image.display_path();
                    let command=VitePreviewReview::capture(profile,&target.project_id,&task,&snapshot.revision,&script,Arc::new(image),&selection,
                        Instant::now()+Duration::from_secs(20)).map_err(|_|"Check the saved revision and the project's local Vite installation, then reload files.")?;
                    Ok((command,node,script))
                }).await,
                Err(reason)=>Err(reason),
            };
            let _=this.update(cx,|view,cx|{
                if view.project_preview.generation!=generation{return;}
                view.project_preview.loading=false;
                if view.project_preview_target()!=Some(&owner) || view.closing{return;}
                let pane=&mut view.project_preview;
                match result{
                    Ok((command,node,script))=>{
                        pane.development.review=Some(Review{command,node,script,picker,until:Instant::now()+REVIEW_LIMIT});
                        pane.notice="Review the local project and command before starting Vite.".into();
                    }
                    Err(reason)=>pane.notice=reason.into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn start_vite(
        &mut self,
        generation: u64,
        until: Instant,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.vite_idle(generation) {
            return;
        }
        let Some(owner) = self.project_preview_target().cloned() else {
            return;
        };
        let profile = self.saved.profile.clone();
        let pane = &mut self.project_preview;
        if !pane
            .development
            .review
            .as_ref()
            .is_some_and(|r| r.until == until)
        {
            return;
        }
        let Some(Review {
            command,
            picker,
            script,
            ..
        }) = pane.development.review.take()
        else {
            return;
        };
        if Instant::now() >= until {
            pane.notice =
                "This Vite review expired. Select the script and verify Node again.".into();
            cx.notify();
            return;
        }
        let job = Arc::new(Session::new());
        let worker = job.clone();
        let (sender, receiver) = async_channel::bounded(1);
        pane.development.session = Some(job.clone());
        pane.development.running_name = Some(script);
        pane.notice = "Starting Vite on a private loopback port…".into();
        let spawned = cx.background_executor().spawn(async move {
            let run = || {
                let mut id = [0u8; 16];
                getrandom::fill(&mut id).map_err(|_| ViteStartFailure::Setup("Could not create a private preview identifier. Try again."))?;
                let partition = format!("vite-{:032x}", u128::from_le_bytes(id));
                let data = std::fs::canonicalize(profile.data_dir()).map_err(|_| ViteStartFailure::Setup("The profile storage folder could not be opened. Check its availability and try again."))?;
                let storage = PreviewStorage::prepare(&data, &partition).map_err(|_| ViteStartFailure::Setup("Private browser storage could not be prepared. Check profile storage and try again."))?;
                let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                    .and_then(|listener| listener.local_addr())
                    .map_err(|_| ViteStartFailure::Setup("A private loopback port could not be reserved. Check local network settings and try again."))?
                    .port();
                if port < 1024 || Instant::now() >= until || worker.cancel.load(Ordering::Acquire) {
                    return Err(ViteStartFailure::Setup("The Vite review expired or startup was stopped. Review the command again before starting."));
                }
                worker.port.store(port, Ordering::Release);
                sender.try_send(Arc::new(storage)).map_err(|_| ViteStartFailure::Setup("The private viewer could not start. Review the command and try again."))?;
                command.run_owned(
                    port,
                    &worker.cancel,
                    Instant::now() + SERVER_LIMIT,
                    |process| !worker.cancel.load(Ordering::Acquire)
                        && worker.process.set(process).is_ok(),
                    |_| true,
                ).map_err(ViteStartFailure::Process)
            };
            let outcome = run();
            worker.stop();
            outcome
        });
        let monitor = job.clone();
        cx.spawn(async move|this,cx|{
            let Ok(storage)=receiver.recv().await else{return;};
            let mut storage=Some(storage);
            let start=Instant::now();
            loop{
                if monitor.cancel.load(Ordering::Acquire){break;}
                let pending=storage.is_some();
                let port = monitor.port.load(Ordering::Acquire);
                let verified = if let Some(process) = monitor.process.get().cloned() {
                    cx.background_executor().spawn(async move {
                        owns_loopback(&process, port).then_some(process)
                    }).await
                } else { None };
                let keep=this.update(cx,|view,cx|{
                    if !view.project_preview.development.matches(&monitor) || monitor.cancel.load(Ordering::Acquire){return false;}
                    let current=view.project_preview_target()==Some(&owner) && !view.closing && !view.opening;
                    let pane=&mut view.project_preview;
                    let dev=&mut pane.development;
                    if !current {dev.fail("The selected project changed.",cx);}
                    else if !monitor.live.load(Ordering::Acquire) {dev.fail("The viewer closed.",cx);}
                    else if let Some(process) = verified {
                        if let Some(storage)=storage.take(){
                            match ViteViewer::begin(storage,process,port,monitor.live.clone()){
                                Ok(viewer)=>{
                                    dev.viewer=Some(viewer);
                                    dev.waiting_since=Some(Instant::now());
                                    pane.notice=format!("Local development server · 127.0.0.1:{port} · Manual reload");
                                }
                                Err(_)=>dev.fail("The private viewer could not start.",cx),
                            }
                        }
                    }else if !pending || start.elapsed()>START_LIMIT{
                        dev.fail("The verified Vite process did not retain the selected local port.",cx);
                    }
                    cx.notify();
                    !monitor.cancel.load(Ordering::Acquire)
                }).unwrap_or(false);
                if !keep {monitor.stop();break;}
                cx.background_executor().timer(Duration::from_millis(if pending {100}else{350})).await;
            }
        }).detach();
        cx.spawn_in(w,async move|this,cx|{
            let result=spawned.await;
            drop(picker);
            // Stop and window close both use the same session. Keep it occupied
            // until the server job and the WebView2 process have both exited.
            let browser = this.update(cx, |view, cx| {
                let dev = &mut view.project_preview.development;
                if !dev.matches(&job) { return None; }
                dev.request_stop(false, cx);
                let browser = dev.browser_exit.take();
                if browser.is_some() {
                    view.project_preview.notice = "Waiting for the private browser to close…".into();
                    cx.notify();
                }
                browser
            }).ok().flatten();
            let browser_closed = match browser {
                Some(owner) => cx.background_executor().spawn(async move { owner.wait() }).await,
                None => true,
            };
            let _=this.update_in(cx,|view,w,cx|{
                let unknown=!browser_closed || matches!(&result,Err(ViteStartFailure::Process(ProcessError::CleanupUnknown))) || result.as_ref().is_ok_and(|r|!r.cleanup_confirmed);
                view.vite_cleanup_unknown|=unknown;
                let pane=&mut view.project_preview;
                if !pane.development.matches(&job){cx.notify();return;}
                pane.development.request_stop(false,cx);
                let dev=std::mem::take(&mut pane.development);
                let reason=match result{
                    Err(ViteStartFailure::Setup(message))=>message,
                    Err(ViteStartFailure::Process(_))=>"The reviewed development server could not run. Verify Node and the local Vite package.",
                    Ok(r)=>match r.status{
                        GoalCheckStatus::Stopped=>"Development server stopped.",
                        GoalCheckStatus::TimedOut=>"The development server reached its 30-minute limit.",
                        GoalCheckStatus::Passed=>"Development server exited.",
                        GoalCheckStatus::Failed=>"Development server failed. Check the project's local Vite configuration.",
                        GoalCheckStatus::Stale=>"The reviewed development server is no longer current. Review the project and try again.",
                    }
                };
                pane.notice=if unknown{ CLEANUP.into() }else{format!("{} {RELOAD}",dev.interrupted.unwrap_or(reason))};
                if dev.close_after && !unknown && !view.checkpoints.writing{
                    view.stop_project_preview(w,cx);
                    // A window close waits for the owned job. Re-enter the usual
                    // draft, tray and session guards only after confirmed cleanup.
                    if dev.close_window_after && !view.project_preview.active() {
                        #[cfg(feature="standalone")]
                        let close = view.close_or_hide(w, cx);
                        #[cfg(not(feature="standalone"))]
                        let close = view.allow_native_close(w, cx);
                        if close {
                            w.remove_window();
                            return;
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn development_controls(&self, writing: bool, cx: &mut Context<Self>) -> Div {
        let pane = &self.project_preview;
        let generation = pane.generation;
        let dev = &pane.development;
        let mut section = div().flex().flex_col().gap_2().w_full();
        if self.vite_cleanup_unknown {
            return section.child(CLEANUP);
        }
        if let Some(session) = dev.session.as_ref() {
            let closing = session.cancel.load(Ordering::Acquire);
            let title = dev.running_name.as_deref().unwrap_or("dev");
            let mut row = div()
                .flex()
                .flex_wrap()
                .gap_2()
                .items_center()
                .child(format!("Vite · {title}"));
            row = row.child(
                Button::new("project.vite.stop")
                    .label(if closing {
                        "Stopping Vite…"
                    } else {
                        "Stop Vite"
                    })
                    .on_activate(
                        writing || closing,
                        cx.listener(move |view, _, _, cx| {
                            if !view.checkpoints.writing
                                && view.project_preview.generation == generation
                            {
                                view.project_preview.development.request_stop(false, cx);
                                view.project_preview.notice =
                                    "Waiting for the development process tree to exit…".into();
                                cx.notify();
                            }
                        }),
                    ),
            );
            if dev.ready {
                row = row.child(
                    Button::new("project.vite.reload")
                        .label("Reload local app")
                        .on_activate(
                            writing || closing,
                            cx.listener(move |view, _, _, cx| {
                                if view.checkpoints.writing
                                    || view.project_preview.generation != generation
                                {
                                    return;
                                }
                                let dev = &mut view.project_preview.development;
                                if dev.ready {
                                    dev.ready = false;
                                    dev.waiting_since = Some(Instant::now());
                                    if !dev
                                        .viewer
                                        .as_mut()
                                        .is_some_and(|viewer| viewer.reload(cx).is_ok())
                                    {
                                        dev.fail("The verified local page could not reload.", cx);
                                    }
                                    cx.notify();
                                }
                            }),
                        ),
                );
            }
            return section.child(row);
        }
        if let Some(review) = &dev.review {
            let until = review.until;
            return section
                .child(format!("Start {} · {}",review.script,review.command.command()))
                .child(format!("Project folder · {}",review.command.location()))
                .child(format!("Node · {}",review.node))
                .child("Runs node_modules/vite/bin/vite.js on 127.0.0.1 with a dedicated port and --strictPort. Stops after 30 minutes or when you leave the preview.")
                .child("Only run projects you trust. Vite, its configuration and plugins run with your Windows account permissions. They can read or change files and access the network.")
                .child(div().flex().flex_wrap().gap_2()
                    .child(Button::new("project.vite.run").label("Trust project and start Vite")
                        .on_activate(writing||Instant::now()>=until,cx.listener(move|view,_,w,cx|view.start_vite(generation,until,w,cx))))
                    .child(Button::new("project.vite.decline").label("Cancel server review")
                        .on_activate(writing,cx.listener(move|view,_,_,cx|{
                            let pane=&mut view.project_preview;
                            if pane.generation==generation && pane.development.review.as_ref().is_some_and(|r|r.until==until){
                                pane.development.review=None;
                                pane.notice="Server review cancelled. Reload files for the saved preview.".into();
                                cx.notify();
                            }
                        }))));
        }
        if !pane.scripts.is_empty() {
            let mut row = div().flex().flex_wrap().gap_2();
            for (i, name) in pane.scripts.iter().cloned().enumerate() {
                row = row.child(
                    Button::new(("project.vite.choose", i))
                        .label(format!("Review Vite · {name}…"))
                        .on_activate(
                            writing || pane.loading,
                            cx.listener(move |view, _, w, cx| {
                                view.choose_vite(generation, name.clone(), w, cx)
                            }),
                        ),
                );
            }
            section = section.child(row);
        }
        section
    }
}

#[cfg(test)]
mod close_preview_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn close_pending_only_after_close_was_requested() {
        let session = Arc::new(Session::new());
        let mut dev = Development::default();
        dev.session = Some(session.clone());
        assert!(!dev.closing_preview());
        session.stop();
        assert!(!dev.closing_preview());
        dev.close_after = true;
        assert!(dev.closing_preview());
    }
}
