use super::*;
use crate::{ordinary_code_actor::EditorResourcesTicket, preview_viewer::PreviewViewer};
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct PreviewUi {
    owner: Option<Target>,
    selection: String,
    revision_epoch: u64,
    status: Option<Value>,
    evidence: Option<Value>,
    accept_review: bool,
    resources: Option<EditorResourcesTicket>,
    requested: Option<(String, String)>,
    viewer: Option<PreviewViewer>,
    shown: bool,
    pub message: String,
}
impl PreviewUi {
    pub fn can_inspect(&self, cx: &App) -> bool {
        self.viewer
            .as_ref()
            .is_some_and(|v| v.witness(cx).is_some())
    }
    pub fn entity(&self) -> Option<Entity<gpui_webview::WebView>> {
        self.viewer.as_ref().and_then(|v| v.entity())
    }
    pub fn active(&self) -> bool {
        self.resources.is_some() || self.viewer.is_some()
    }
    pub fn invalidate(&mut self) {
        self.shown = false;
        self.accept_review = false;
        self.evidence = None;
        self.status = None;
        self.owner = None;
        if let Some(v) = self.viewer.as_mut() {
            v.revoke();
        }
    }
    pub fn close(&mut self) {
        self.shown = false;
        self.requested = None;
        if let Some(v) = self.viewer.as_mut() {
            v.revoke();
        }
    }
    pub fn settled(&self) -> bool {
        self.resources.is_none() && self.viewer.as_ref().is_none_or(|v| v.settled())
    }
    pub fn receive(
        &mut self,
        target: &Target,
        selection: &str,
        epoch: u64,
        page: &OrdinaryCodeSectionPage,
    ) {
        let value = serde_json::to_value(page).ok();
        let status = value
            .as_ref()
            .and_then(|v| v.get("items"))
            .and_then(Value::as_array)
            .filter(|v| v.len() == 1)
            .and_then(|v| v[0].get("previewStatus"))
            .cloned();
        self.owner = Some(target.clone());
        self.selection = selection.into();
        self.revision_epoch = epoch;
        self.status = status;
        self.evidence = value.and_then(|v| {
            v.get("items")
                .and_then(Value::as_array)
                .and_then(|items| items.first())
                .cloned()
        });
        self.accept_review = false;
    }
    pub fn poll(&mut self, current: bool, window: &mut Window, cx: &mut App) -> bool {
        let mut changed = false;
        if !current && self.active() {
            self.close();
        }
        if let Some(ticket) = self.resources.take() {
            if let Some(result) = ticket.poll() {
                changed = true;
                if current {
                    if let (Ok(resources), Some((lease, url))) = (result, self.requested.take()) {
                        match PreviewViewer::begin_ordinary(Arc::new(resources), lease, url) {
                            Ok(v) => self.viewer = Some(v),
                            Err(_) => self.message = "Preview viewer could not be opened.".into(),
                        }
                    } else {
                        self.message = "Preview resources are unavailable.".into();
                    }
                }
            } else {
                self.resources = Some(ticket);
            }
        }
        if let Some(v) = self.viewer.as_mut() {
            v.poll(current, window, cx);
            if v.witnessed() && !self.shown {
                if v.set_visible(true, cx) {
                    self.shown = true;
                    self.message =
                        "Local tutorial loaded. Review it before marking it inspected.".into();
                } else {
                    self.message = "Preview visibility is unconfirmed.".into();
                    v.revoke();
                }
                changed = true;
            } else if v.failed() {
                self.message = "Preview did not load with its verified response.".into();
                v.revoke();
                changed = true;
            }
            if v.closing() && v.settled() {
                self.viewer = None;
                changed = true;
            }
        }
        changed
    }
}
impl OrdinaryCodeView {
    pub(super) fn preview_review_current(&self) -> bool {
        self.preview_ui
            .owner
            .as_ref()
            .is_some_and(|owner| self.is_preview_owner(owner, &self.preview_ui.selection))
            && self.preview_ui.revision_epoch == self.event_epoch
            && !self.stale
    }
    fn is_preview_owner(&self, owner: &Target, selection: &str) -> bool {
        self.snapshot.as_ref().is_some_and(|s| {
            s.selection == selection
                && s.active
                    .as_ref()
                    .is_some_and(|a| a.project_id == owner.project_id && a.task_id == owner.task_id)
        })
    }
    fn preview_submit(&mut self, start: bool) {
        if !self.preview_review_current() || self.pending.is_some() {
            return;
        }
        let Some(owner) = self.preview_ui.owner.as_ref() else {
            return;
        };
        let mut params = json!({"target":owner,"expected":{"selection":self.preview_ui.selection}});
        let method = if start {
            params["script"] = json!("dev");
            "code.preview.start"
        } else {
            "code.preview.stop"
        };
        if !start {
            self.preview_ui.close();
        }
        let op = json!({"method":method,"params":params});
        if let Ok(operation) = serde_json::from_value::<OrdinaryCodeOperation>(op) {
            self.send(
                if start {
                    Pending::PreviewStart
                } else {
                    Pending::PreviewStop
                },
                operation,
            );
        } else {
            self.status = "Preview operation is unavailable.".into();
        }
    }
    fn preview_show(&mut self) {
        if !self.preview_review_current() || self.preview_ui.active() {
            return;
        }
        let Some(v) = self
            .preview_ui
            .status
            .as_ref()
            .filter(|s| s["status"] == "running")
            .and_then(|s| s.get("viewer"))
        else {
            return;
        };
        let (Some(lease), Some(url)) = (v["leaseId"].as_str(), v["url"].as_str()) else {
            return;
        };
        let request = (lease.to_owned(), url.to_owned());
        match self.actor.editor_resources() {
            Ok(ticket) => {
                self.preview_ui.resources = Some(ticket);
                self.preview_ui.requested = Some(request);
                self.preview_ui.message = "Opening the local tutorial…".into();
            }
            Err(_) => self.status = "Preview owner unavailable.".into(),
        }
    }
    pub(super) fn preview_inspect(&mut self, cx: &App) {
        if !self.preview_review_current() || self.pending.is_some() {
            return;
        }
        let Some(owner) = self.preview_ui.owner.as_ref() else {
            return;
        };
        let Some(status) = self.preview_ui.status.as_ref() else {
            return;
        };
        let (Some(revision), Some(lease)) = (
            status["revision"].as_str(),
            status["viewer"]["leaseId"].as_str(),
        ) else {
            return;
        };
        let Some(witness) = self
            .preview_ui
            .viewer
            .as_ref()
            .filter(|v| v.lease_id == lease)
            .and_then(|v| v.witness(cx))
        else {
            self.status = "The visible preview has not been verified.".into();
            return;
        };
        let op = json!({"method":"code.preview.inspect","params":{"target":owner,"expected":{"selection":self.preview_ui.selection},"revision":revision,"viewerLeaseId":lease}});
        let Ok(operation) = serde_json::from_value::<OrdinaryCodeOperation>(op) else {
            self.status = "Preview inspection is unavailable.".into();
            return;
        };
        match self.actor.submit_preview_inspect(operation, witness) {
            Ok(ticket) => self.pending = Some((Pending::PreviewInspect, ticket, self.event_epoch)),
            Err(_) => self.status = "The preview proof changed; review it again.".into(),
        }
    }
    fn preview_accept_ready(&self) -> bool {
        if !self.preview_review_current() {
            return false;
        }
        let Some(e) = self.preview_ui.evidence.as_ref() else {
            return false;
        };
        let Some(s) = self.preview_ui.status.as_ref() else {
            return false;
        };
        let Some(revision) = e["revision"].as_str() else {
            return false;
        };
        if e["planApproved"] != true
            || e["previewRevision"] != revision
            || s["status"] != "running"
            || s["revision"] != revision
            || e["check"]["status"] != "passed"
            || e["check"]["revision"] != revision
            || !e["check"]["action"].is_null()
        {
            return false;
        }
        let Some(owner) = self.preview_ui.owner.as_ref() else {
            return false;
        };
        self.tasks.iter().any(|t| {
            serde_json::to_value(t).ok().is_some_and(|v| {
                v["id"] == owner.task_id.as_deref().unwrap_or("")
                    && (v["mode"] == "manual" || v["mode"] == "muse")
                    && v["runtimeComplete"] == true
            })
        })
    }
    fn preview_accept(&mut self) {
        if !self.preview_ui.accept_review || !self.preview_accept_ready() || self.pending.is_some()
        {
            return;
        }
        self.preview_ui.accept_review = false;
        let Some(owner) = self.preview_ui.owner.as_ref() else {
            return;
        };
        let Some(revision) = self
            .preview_ui
            .evidence
            .as_ref()
            .and_then(|v| v["revision"].as_str())
        else {
            return;
        };
        let op = json!({"method":"code.review.accept","params":{"target":owner,"expected":{"selection":self.preview_ui.selection},"revision":revision}});
        if let Ok(operation) = serde_json::from_value::<OrdinaryCodeOperation>(op) {
            self.send(Pending::PreviewAccept, operation);
        } else {
            self.status = "Acceptance is unavailable.".into();
        }
    }
    pub(super) fn preview_controls(
        &self,
        mut panel: Stateful<Div>,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let current = self.preview_review_current();
        let demo = self.active().is_some_and(|owner| {
            self.projects.iter().any(|p| {
                serde_json::to_value(p)
                    .ok()
                    .is_some_and(|v| v["id"] == owner.project_id && v["demo"] == true)
            }) && self.tasks.iter().any(|t| {
                serde_json::to_value(t).ok().is_some_and(|v| {
                    v["id"] == owner.task_id.as_deref().unwrap_or("")
                        && (v["mode"] == "demo" || v["mode"] == "manual" || v["mode"] == "muse")
                })
            })
        });
        let running = self
            .preview_ui
            .status
            .as_ref()
            .is_some_and(|v| v["status"] == "running");
        panel = panel
            .child(
                div()
                    .id("ordinary.preview.heading")
                    .role(Role::Heading)
                    .child("Local tutorial preview"),
            )
            .child("Available for a copied Tea Store tutorial and its selected chat.")
            .child(
                Button::new("ordinary.preview.review")
                    .label("Review tutorial preview")
                    .on_activate(
                        busy || self.stale || self.active().is_none(),
                        cx.listener(|this, _, _, cx| {
                            this.load_details(task_details::Section::Review);
                            cx.notify();
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.preview.start")
                    .label("Start copied tutorial preview")
                    .on_activate(
                        busy || !current
                            || !demo
                            || !self.available(OrdinaryCodeMethod::CodePreviewStart),
                        cx.listener(|this, _, _, cx| {
                            this.preview_submit(true);
                            cx.notify();
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.preview.open")
                    .label("Open local tutorial preview")
                    .on_activate(
                        busy || !current || !running || self.preview_ui.active(),
                        cx.listener(|this, _, _, cx| {
                            this.preview_show();
                            cx.notify();
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.preview.stop")
                    .label("Stop local tutorial preview")
                    .on_activate(
                        busy || !current || !self.available(OrdinaryCodeMethod::CodePreviewStop),
                        cx.listener(|this, _, _, cx| {
                            this.preview_submit(false);
                            cx.notify();
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.preview.accept.review")
                    .label("Review acceptance")
                    .on_activate(
                        busy || !self.preview_accept_ready()
                            || !self.available(OrdinaryCodeMethod::CodeReviewAccept),
                        cx.listener(|this, _, _, cx| {
                            this.preview_ui.accept_review = true;
                            cx.notify();
                        }),
                    ),
            );
        if self.preview_ui.accept_review {
            panel=panel.child(div().child("Accept this exact revision and save a local checkpoint? The approved plan, completed work, passing check, and inspected running preview must still match."))
          .child(Button::new("ordinary.preview.accept.confirm").label("Accept revision").on_activate(busy||!self.preview_accept_ready(), cx.listener(|this,_,_,cx|{this.preview_accept();cx.notify();})))
          .child(Button::new("ordinary.preview.accept.cancel").label("Cancel acceptance").on_activate(false, cx.listener(|this,_,_,cx|{this.preview_ui.accept_review=false;cx.notify();})));
        }
        if !self.preview_ui.message.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.preview.review.status")
                    .role(Role::Status)
                    .aria_label(self.preview_ui.message.clone())
                    .child(self.preview_ui.message.clone()),
            );
        }
        panel
    }
}
