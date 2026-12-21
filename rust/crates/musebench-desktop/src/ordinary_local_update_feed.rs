use super::*;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use musebench_platform::native_updates::{
    Identity, LocalFeedError, LocalFeedReview, LocalStageReview,
};

pub(super) struct FeedPane {
    port: Entity<InputState>,
    digest: Entity<InputState>,
    review: Option<LocalFeedReview>,
    stage: Option<LocalStageReview>,
    fixture: Entity<InputState>,
    checking: bool,
    epoch: u64,
    status: String,
    checked: Option<String>,
    _watch: Vec<Subscription>,
}

impl FeedPane {
    fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let port = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Local feed port")
                .validate(|v, _| v.len() <= 5 && v.bytes().all(|b| b.is_ascii_digit()))
        });
        let digest = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Release manifest SHA-256")
                .validate(|v, _| v.len() <= 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
        });
        let fixture = cx.new(|cx| InputState::new(w, cx).placeholder("Disposable fixture folder"));
        let watch = [&port, &digest]
            .into_iter()
            .map(|field| {
                cx.subscribe_in(field, w, |this, _, event, _, cx| {
                    if !matches!(event, InputEvent::Change) {
                        return;
                    }
                    if let Some(pane) = this.updates.local_feed.as_mut() {
                        pane.epoch = pane.epoch.wrapping_add(1);
                        pane.review = None;
                        pane.stage = None;
                        pane.status.clear();
                        pane.checked = None;
                        cx.notify();
                    }
                })
            })
            .collect();
        Self {
            port,
            digest,
            review: None,
            stage: None,
            fixture,
            checking: false,
            epoch: 0,
            status: String::new(),
            checked: None,
            _watch: watch,
        }
    }
}

fn error_text(error: LocalFeedError) -> &'static str {
    match error {
        LocalFeedError::StageRejected => {
            "Staging failed. Check the disposable fixture folder and the downloaded file."
        }
        LocalFeedError::InvalidInput => {
            "Enter a local port and the 64-character SHA-256 of release-manifest.json."
        }
        LocalFeedError::OwnerUnavailable => {
            "The reviewed Windows process no longer owns the local feed. Review its address again."
        }
        LocalFeedError::ManifestMismatch => {
            "The release manifest does not match the SHA-256 you supplied."
        }
        LocalFeedError::InvalidMetadata => {
            "The local feed returned incomplete or inconsistent native release metadata."
        }
        LocalFeedError::Unavailable => "Could not reach the local feed before the check ended.",
    }
}

impl OrdinaryStartupView {
    pub(super) fn local_update_controls(&self, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_2();
        let Some(pane) = &self.updates.local_feed else {
            return panel.child(
                Button::new("ordinary.updates.local.open")
                    .label("Review a local update feed")
                    .on_activate(
                        self.closing,
                        cx.listener(|this, _, w, cx| {
                            this.updates.local_feed = Some(FeedPane::new(w, cx));
                            cx.notify();
                        }),
                    ),
            );
        };
        panel=panel.child("Check release metadata from a server on this PC. Use the SHA-256 from your copy of release-manifest.json.")
            .child(Input::new(&pane.port).aria_label("Local feed port"))
            .child(Input::new(&pane.digest).aria_label("Release manifest SHA-256"));
        if let Some(review) = &pane.review {
            let description = format!(
                "127.0.0.1:{} · {} (process {})",
                review.port(),
                review.image(),
                review.pid()
            );
            panel = panel
                .child(
                    div()
                        .id("ordinary.updates.local.owner")
                        .role(Role::Group)
                        .aria_label(description.clone())
                        .child(description),
                )
                .child(
                    Button::new("ordinary.updates.local.check")
                        .label("Check local feed")
                        .on_activate(
                            self.closing || pane.checking,
                            cx.listener(|this, _, _, cx| this.check_local_update_feed(cx)),
                        ),
                );
        } else {
            panel = panel.child(
                Button::new("ordinary.updates.local.review")
                    .label("Review feed address")
                    .on_activate(
                        self.closing || pane.checking,
                        cx.listener(|this, _, _, cx| this.review_local_update_feed(cx)),
                    ),
            );
        }
        if pane.stage.is_some() {
            panel = panel
                .child(Input::new(&pane.fixture).aria_label("Disposable fixture folder"))
                .child(
                    Button::new("ordinary.updates.local.stage")
                        .label("Stage verified update in fixture")
                        .on_activate(
                            self.closing || pane.checking,
                            cx.listener(|this, _, _, cx| this.stage_local_update_feed(cx)),
                        ),
                );
        }
        if !pane.status.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.updates.local.status")
                    .role(Role::Status)
                    .aria_label(pane.status.clone())
                    .child(pane.status.clone()),
            );
        }
        if let Some(at) = &pane.checked {
            panel = panel.child(format!("Last local check {at}"));
        }
        panel.child(
            Button::new("ordinary.updates.local.close")
                .label("Close local feed")
                .on_activate(
                    pane.checking,
                    cx.listener(|this, _, _, cx| {
                        this.updates.local_feed = None;
                        cx.notify();
                    }),
                ),
        )
    }
    fn stage_local_update_feed(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = &mut self.updates.local_feed else {
            return;
        };
        if self.closing || pane.checking {
            return;
        }
        let path = std::path::PathBuf::from(pane.fixture.read(cx).value().to_string());
        if !path.is_absolute() {
            pane.status = "Enter the full path of a marked disposable fixture folder.".into();
            cx.notify();
            return;
        }
        let Some(review) = pane.stage.take() else {
            return;
        };
        let epoch = pane.epoch;
        pane.checking = true;
        pane.status = "Downloading and verifying the fixture update…".into();
        let job = cx
            .background_executor()
            .spawn(async move { review.stage(&path) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(pane) = &mut this.updates.local_feed else {
                    return;
                };
                pane.checking = false;
                if pane.epoch == epoch {
                    pane.status = match result {
                        Ok(path) => {
                            let path = path.to_string_lossy();
                            format!(
                                "Verified update staged at {}",
                                path.strip_prefix(r"\\?\").unwrap_or(&path)
                            )
                        }
                        Err(error) => error_text(error).into(),
                    };
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn review_local_update_feed(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = &mut self.updates.local_feed else {
            return;
        };
        if pane.checking || self.closing {
            return;
        }
        let port = pane.port.read(cx).value();
        let digest = pane.digest.read(cx).value();
        pane.review = None;
        pane.stage = None;
        pane.checked = None;
        match LocalFeedReview::review(port.as_ref(), digest.as_ref()) {
            Ok(review) => {
                pane.review = Some(review);
                pane.status.clear();
            }
            Err(error) => pane.status = error_text(error).into(),
        }
        cx.notify();
    }
    fn check_local_update_feed(&mut self, cx: &mut Context<Self>) {
        let Some(pane) = &mut self.updates.local_feed else {
            return;
        };
        if pane.checking || self.closing {
            return;
        }
        let Some(review) = pane.review.take() else {
            return;
        };
        let epoch = pane.epoch;
        pane.checking = true;
        pane.checked = None;
        pane.status = "Checking local release metadata…".into();
        let job = cx.background_executor().spawn(async move {
            let installed = Identity::experimental(env!("CARGO_PKG_VERSION"))
                .map_err(|_| LocalFeedError::InvalidInput)?;
            review.prepare(&installed)
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                let Some(pane) = &mut this.updates.local_feed else {
                    return;
                };
                pane.checking = false;
                if pane.epoch == epoch {
                    pane.checked = Some(
                        chrono::Local::now()
                            .format("%Y-%m-%d %H:%M:%S %:z")
                            .to_string(),
                    );
                    pane.status = match result {
                        Ok((v, stage)) if v.newer => {
                            pane.stage = stage;
                            format!(
                            "MuseBench Native {} is available in the local feed. Source commit {}.",
                            v.version, v.commit
                        )
                        }
                        Ok((v, _)) => format!(
                            "You’re up to date with the local feed. Its latest version is {}.",
                            v.version
                        ),
                        Err(e) => error_text(e).into(),
                    };
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
