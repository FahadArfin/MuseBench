//! Native Sites, Spaces and Mobile destinations backed by the sole host actor.
use crate::{
    continuation_shell::{
        LifecycleBindings, NativeConstructor, NativeSurface, SurfaceClose, SurfaceHooks,
    },
    host_service::HostHandle,
    retained_services_service::{RetainedServicesHandle, RetainedTransport},
    retained_site_preview::{PreviewSpec, PreviewTransfer, SitePreview},
};
use base64::Engine as _;
use gpui_kit::{
    component::{
        button::Button,
        input::{Input, InputState, Textarea, TextareaState},
        Disableable,
    },
    *,
};
use musebench_core::retained_services_protocol::*;
use musebench_platform::background::OwnerReceipt;
use musebench_platform::profile::PilotProfile;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
enum Purpose {
    Snapshot,
    Command { save: bool, load: bool },
    File,
    Preview,
    Close,
}
struct TextSession {
    context: RetainedContext,
    meta: Option<TextTransfer>,
    buffer: Vec<u8>,
    write: bool,
}
struct Pending {
    ticket: u64,
    purpose: Purpose,
    started: Instant,
    epoch: u64,
}
pub struct RetainedPanel {
    host: HostHandle,
    service: RetainedServicesHandle,
    profile: Arc<PilotProfile>,
    preview: Option<SitePreview>,
    preview_transfer: Option<PreviewTransfer>,
    preview_manifest: Option<PreviewBundle>,
    preparing_preview: bool,
    text_session: Option<TextSession>,
    preparing_text: bool,
    loaded_hash: String,
    domain: RetainedService,
    context: Option<RetainedContext>,
    state: Value,
    pending: Option<Pending>,
    status: RetainedStatus,
    unknown: bool,
    closing: Option<String>,
    source_close_admitted: bool,
    receipt: Option<OwnerReceipt>,
    visible: bool,
    epoch: u64,
    next_read: Instant,
    title: Entity<InputState>,
    body: Entity<TextareaState>,
    file_path: String,
    saved_body: String,
    saved_title: String,
    loaded_page: Option<String>,
    loaded_page_revision: Option<u64>,
}
impl RetainedPanel {
    fn new(
        host: HostHandle,
        service: RetainedServicesHandle,
        domain: RetainedService,
        profile: Arc<PilotProfile>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let title = cx.new(|cx| InputState::new(window, cx).placeholder("Title"));
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(8, 16)
                .placeholder("Content")
        });
        let mut panel = Self {
            host,
            service,
            profile,
            preview: None,
            preview_transfer: None,
            preview_manifest: None,
            preparing_preview: false,
            text_session: None,
            preparing_text: false,
            loaded_hash: String::new(),
            domain,
            context: None,
            state: json!({}),
            pending: None,
            status: RetainedStatus::Unavailable,
            unknown: false,
            closing: None,
            source_close_admitted: false,
            receipt: None,
            visible: true,
            epoch: 0,
            next_read: Instant::now(),
            title,
            body,
            file_path: "index.html".into(),
            saved_body: String::new(),
            saved_title: String::new(),
            loaded_page: None,
            loaded_page_revision: None,
        };
        panel.refresh();
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(30))
                .await;
            if this
                .update_in(cx, |this, window, cx| {
                    this.poll(window, cx);
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        panel
    }
    fn queue(&mut self, request: RetainedRequest, purpose: Purpose) {
        if self.pending.is_some() {
            return;
        }
        match self.service.submit(request) {
            Ok(ticket) => {
                self.source_close_admitted |= matches!(purpose, Purpose::Close);
                self.pending = Some(Pending {
                    ticket,
                    purpose,
                    started: Instant::now(),
                    epoch: self.epoch,
                })
            }
            Err(status) => {
                self.status = status;
                self.unknown |= status == RetainedStatus::Unknown;
            }
        }
    }
    fn refresh(&mut self) {
        if self.closing.is_none() {
            self.queue(
                RetainedRequest::Snapshot {
                    service: self.domain,
                },
                Purpose::Snapshot,
            );
            self.next_read = Instant::now() + Duration::from_secs(1);
        }
    }
    fn command(&mut self, input: RetainedCommand) {
        self.revoke_preview();
        if self.unknown || self.closing.is_some() {
            return;
        }
        if let RetainedCommand::Sites(SitesCommand::SaveFile { path, text }) = &input {
            self.start_text_write(path.clone(), text.as_bytes().to_vec());
            return;
        }
        self.text_session = None;
        if let Some(context) = self.context.clone() {
            let save = matches!(
                &input,
                RetainedCommand::Sites(SitesCommand::SaveFile { .. })
                    | RetainedCommand::Spaces(SpacesCommand::SavePage { .. })
            );
            let load = matches!(
                &input,
                RetainedCommand::Spaces(
                    SpacesCommand::OpenPage { .. }
                        | SpacesCommand::Select { .. }
                        | SpacesCommand::Create { .. }
                )
            );
            self.queue(
                RetainedRequest::Command { context, input },
                Purpose::Command { save, load },
            );
        }
    }
    fn load_file(&mut self) {
        if let Some(context) = self.context.clone() {
            self.queue(
                RetainedRequest::TextRead {
                    context,
                    path: self.file_path.clone(),
                },
                Purpose::File,
            );
        }
    }
    fn prepare_text_write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.preparing_text || self.unknown || self.closing.is_some() {
            return;
        }
        let text = self.body.read(cx).value().clone();
        if text.len() > 5242880 {
            self.status = RetainedStatus::Denied;
            return;
        }
        let path = self.file_path.clone();
        let context = self.context.clone();
        let epoch = self.epoch;
        self.preparing_text = true;
        self.revoke_preview();
        let task = cx.background_executor().spawn(async move {
            let buffer = text.as_bytes().to_vec();
            let hash = format!("{:x}", Sha256::digest(&buffer));
            (buffer, hash)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (buffer, hash) = task.await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.preparing_text = false;
                if this.epoch == epoch && this.context == context && this.closing.is_none() {
                    this.start_text_write_prepared(path, buffer, hash);
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn start_text_write(&mut self, path: String, buffer: Vec<u8>) {
        let hash = format!("{:x}", Sha256::digest(&buffer));
        self.start_text_write_prepared(path, buffer, hash);
    }
    fn start_text_write_prepared(&mut self, path: String, buffer: Vec<u8>, sha256: String) {
        if buffer.len() > 5242880
            || self.loaded_hash.len() != 64
            || self.pending.is_some()
            || self.unknown
            || self.closing.is_some()
        {
            self.status = RetainedStatus::Denied;
            return;
        }
        let Some(context) = self.context.clone() else {
            return;
        };
        let request = RetainedRequest::TextWrite {
            context: context.clone(),
            path,
            base_hash: self.loaded_hash.clone(),
            sha256,
            bytes: buffer.len(),
        };
        self.text_session = Some(TextSession {
            context,
            meta: None,
            buffer,
            write: true,
        });
        self.queue(request, Purpose::File);
    }
    fn accept_text(&mut self, reply: RetainedText, window: &mut Window, cx: &mut Context<Self>) {
        if self.context.as_ref() != Some(&reply.context) || self.closing.is_some() {
            self.text_session = None;
            return;
        }
        let meta = reply.text;
        if meta.expires_at <= crate::app_control::now_ms()
            || meta.bytes > 5242880
            || meta.path != self.file_path
        {
            self.text_session = None;
            self.status = RetainedStatus::Stale;
            return;
        }
        if self.text_session.is_none() {
            if meta.offset != 0 || reply.body.is_some() {
                self.status = RetainedStatus::Unavailable;
                return;
            }
            self.text_session = Some(TextSession {
                context: reply.context.clone(),
                meta: None,
                buffer: Vec::with_capacity(meta.bytes),
                write: false,
            });
        }
        let session = self.text_session.as_mut().unwrap();
        if session.context != reply.context
            || session.meta.as_ref().is_some_and(|old| {
                old.id != meta.id
                    || old.path != meta.path
                    || old.sha256 != meta.sha256
                    || old.base_hash != meta.base_hash
                    || old.bytes != meta.bytes
                    || old.expires_at != meta.expires_at
            })
        {
            self.text_session = None;
            self.status = RetainedStatus::Stale;
            return;
        }
        if session.write {
            let expected = session
                .meta
                .as_ref()
                .map_or(0, |old| (old.offset + 32768).min(old.bytes));
            if meta.offset != expected || reply.body.is_some() {
                self.text_session = None;
                self.status = RetainedStatus::Unavailable;
                return;
            }
            if meta.offset == meta.bytes {
                session.meta = Some(meta.clone());
                self.queue(
                    RetainedRequest::TextCommit {
                        context: reply.context,
                        id: meta.id,
                    },
                    Purpose::Command {
                        save: true,
                        load: false,
                    },
                );
                return;
            }
            let offset = meta.offset;
            let end = (offset + 32768).min(meta.bytes);
            let body =
                base64::engine::general_purpose::STANDARD.encode(&session.buffer[offset..end]);
            let request = RetainedRequest::TextWriteChunk {
                context: reply.context,
                id: meta.id.clone(),
                offset,
                body,
            };
            session.meta = Some(meta);
            self.queue(request, Purpose::File);
            return;
        }
        if let Some(body) = reply.body {
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(body) else {
                self.text_session = None;
                self.status = RetainedStatus::Unavailable;
                return;
            };
            if bytes.len() > 32768
                || session.buffer.len() + bytes.len() != meta.offset
                || meta.offset > meta.bytes
            {
                self.text_session = None;
                self.status = RetainedStatus::Unavailable;
                return;
            }
            session.buffer.extend(bytes);
        }
        if meta.offset == meta.bytes {
            let session = self.text_session.take().unwrap();
            let expected = meta.sha256;
            let epoch = self.epoch;
            let context = reply.context;
            self.preparing_text = true;
            let task = cx.background_executor().spawn(async move {
                if format!("{:x}", Sha256::digest(&session.buffer)) != expected {
                    return Err(());
                }
                String::from_utf8(session.buffer)
                    .map(|text| (text, expected))
                    .map_err(|_| ())
            });
            cx.spawn_in(window, async move |this, cx| {
                let result = task.await;
                let _ = this.update_in(cx, |this, window, cx| {
                    this.preparing_text = false;
                    if this.epoch != epoch
                        || this.context.as_ref() != Some(&context)
                        || this.closing.is_some()
                    {
                        return;
                    }
                    match result {
                        Ok((text, hash)) => {
                            this.loaded_hash = hash;
                            this.saved_body = text.clone();
                            this.body.update(cx, |i, cx| i.set_value(text, window, cx));
                            this.status = RetainedStatus::Completed;
                        }
                        Err(()) => this.status = RetainedStatus::Unavailable,
                    }
                });
            })
            .detach();
        } else {
            let request = RetainedRequest::TextReadChunk {
                context: reply.context,
                id: meta.id.clone(),
                offset: meta.offset,
            };
            session.meta = Some(meta);
            self.queue(request, Purpose::File);
        }
    }
    fn revoke_preview(&mut self) -> bool {
        self.preview_transfer = None;
        self.preview_manifest = None;
        if let Some(preview) = self.preview.as_mut() {
            if !preview.revoke() {
                return false;
            }
        }
        self.preview = None;
        !self.preparing_preview
    }
    fn preview(&mut self) {
        if self.preview.is_some() || self.preparing_preview {
            return;
        }
        if let Some(context) = self.context.clone() {
            self.queue(RetainedRequest::Preview { context }, Purpose::Preview);
        }
    }
    fn open_preview(
        &mut self,
        bundle: PreviewBundle,
        expected: RetainedContext,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preparing_preview = true;
        let profile = self.profile.clone();
        let epoch = self.epoch;
        let task = cx
            .background_executor()
            .spawn(async move { PreviewSpec::prepare(profile, bundle) });
        cx.spawn_in(window, async move |this, cx| {
            let prepared = task.await;
            let _ = this.update_in(cx, |this, _, _| {
                this.preparing_preview = false;
                if this.epoch != epoch
                    || this.context.as_ref() != Some(&expected)
                    || this.closing.is_some()
                {
                    return;
                }
                match prepared.and_then(|spec| {
                    SitePreview::begin(spec).map_err(|_| "preview unavailable".to_string())
                }) {
                    Ok(preview) => this.preview = Some(preview),
                    Err(_) => this.status = RetainedStatus::Unavailable,
                }
            });
        })
        .detach();
    }
    fn save_page_command(&self, cx: &App) -> RetainedCommand {
        RetainedCommand::Spaces(SpacesCommand::SavePage {
            page_id: self.loaded_page.clone(),
            expected_revision: self.loaded_page_revision,
            title: self.title.read(cx).value().to_string(),
            body: self.body.read(cx).value().to_string(),
        })
    }
    fn dirty(&self, cx: &App) -> bool {
        self.body.read(cx).value().as_ref() != self.saved_body.as_str()
            || self.loaded_page.is_some()
                && self.title.read(cx).value().as_ref() != self.saved_title.as_str()
    }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // An observed project change invalidates both rendered authority and replies
        // that were admitted under the previous project. Mutations are never retried.
        if self.host.take_invalidation().is_some() {
            self.epoch += 1;
            self.context = None;
            self.text_session = None;
            self.revoke_preview();
        }
        if let Some(preview) = self.preview.as_mut() {
            preview.poll(window, cx);
            preview.set_visible(self.visible, cx);
        }
        if let Some(pending) = &self.pending {
            if let Some(result) = self.service.poll(pending.ticket) {
                let pending = self.pending.take().unwrap();
                if pending.epoch != self.epoch && !matches!(pending.purpose, Purpose::Close) {
                    self.status = RetainedStatus::Stale;
                    self.context = None;
                } else {
                    match result {
                        Ok(RetainedReply::Snapshot(snapshot)) => {
                            self.status = snapshot.status;
                            self.unknown |= snapshot.status == RetainedStatus::Unknown;
                            let selection_changed = self.context.as_ref().is_none_or(|c| {
                                c.selection != snapshot.context.selection
                                    || c.scope_id != snapshot.context.scope_id
                                    || c.generation != snapshot.context.generation
                            });
                            if selection_changed
                                || self.state["site"]["draftHash"]
                                    != snapshot.state["site"]["draftHash"]
                            {
                                self.revoke_preview();
                            }
                            self.context = Some(snapshot.context);
                            self.state = snapshot.state;
                            if self.domain == RetainedService::Spaces {
                                let page = self.state["page"]["id"].as_str().map(str::to_owned);
                                let revision = self.state["page"]["revision"].as_u64();
                                if (matches!(
                                    pending.purpose,
                                    Purpose::Command { save: true, .. }
                                        | Purpose::Command { load: true, .. }
                                ) && snapshot.status == RetainedStatus::Completed
                                    && !self.state["conflict"].as_bool().unwrap_or(false))
                                    || (page != self.loaded_page
                                        || revision != self.loaded_page_revision)
                                        && !self.dirty(cx)
                                    || self.state["snapshot"].is_null()
                                        && self.state["error"].is_string()
                                {
                                    let text = self.state["page"]["body"]
                                        .as_str()
                                        .unwrap_or("")
                                        .to_string();
                                    self.saved_body = text.clone();
                                    self.body.update(cx, |i, cx| i.set_value(text, window, cx));
                                    let title = self.state["page"]["title"]
                                        .as_str()
                                        .unwrap_or("")
                                        .to_string();
                                    self.saved_title = title.clone();
                                    self.title
                                        .update(cx, |i, cx| i.set_value(title, window, cx));
                                    self.loaded_page = page;
                                    self.loaded_page_revision = revision;
                                }
                            } else if self.domain == RetainedService::Sites
                                && selection_changed
                                && self.context.as_ref().is_some_and(|c| c.selection.is_some())
                                && !self.dirty(cx)
                            {
                                self.load_file();
                            }
                            if matches!(pending.purpose, Purpose::Command { save: true, .. })
                                && self.domain == RetainedService::Sites
                                && self.status == RetainedStatus::Completed
                            {
                                self.saved_body = self.body.read(cx).value().to_string();
                                if let Some(session) = self.text_session.take() {
                                    self.loaded_hash =
                                        session.meta.map(|meta| meta.sha256).unwrap_or_default();
                                }
                            }
                        }
                        Ok(RetainedReply::Text(reply)) => self.accept_text(reply, window, cx),
                        Ok(RetainedReply::File(file)) => {
                            if self.context.as_ref() == Some(&file.context) {
                                let text = file.file["text"].as_str().unwrap_or("").to_string();
                                self.saved_body = text.clone();
                                self.body.update(cx, |i, cx| i.set_value(text, window, cx));
                                self.status = file.status;
                            } else {
                                self.status = RetainedStatus::Stale;
                            }
                        }
                        Ok(RetainedReply::Preview(reply)) => {
                            if self.context.as_ref() == Some(&reply.context)
                                && self.closing.is_none()
                                && self.state["previewUrl"].as_str()
                                    == Some(reply.preview.url.as_str())
                            {
                                let page = reply.preview;
                                let combined = if page.offset == 0 {
                                    Some(page)
                                } else if let Some(mut old) = self.preview_manifest.take() {
                                    if old.id == page.id
                                        && old.url == page.url
                                        && old.hash == page.hash
                                        && old.expires_at == page.expires_at
                                        && old.total_resources == page.total_resources
                                        && old.resources.len() == page.offset
                                    {
                                        old.resources.extend(page.resources);
                                        Some(old)
                                    } else {
                                        None
                                    }
                                } else {
                                    None
                                };
                                if let Some(manifest) = combined {
                                    if manifest.total_resources > 200
                                        || manifest.resources.len() > manifest.total_resources
                                    {
                                        self.status = RetainedStatus::Unavailable;
                                    } else if manifest.resources.len() < manifest.total_resources {
                                        let next = RetainedRequest::PreviewManifest {
                                            context: reply.context,
                                            id: manifest.id.clone(),
                                            index: manifest.resources.len(),
                                        };
                                        self.preview_manifest = Some(manifest);
                                        self.queue(next, Purpose::Preview);
                                    } else {
                                        match PreviewTransfer::new(reply.context, manifest) {
                                            Ok(transfer) => {
                                                let next = transfer.next();
                                                self.preview_transfer = Some(transfer);
                                                self.queue(next, Purpose::Preview);
                                            }
                                            Err(_) => self.status = RetainedStatus::Unavailable,
                                        }
                                    }
                                } else {
                                    self.status = RetainedStatus::Stale;
                                }
                            }
                        }
                        Ok(RetainedReply::PreviewChunk(reply)) => {
                            if self.context.as_ref() != Some(&reply.context)
                                || self.closing.is_some()
                            {
                                self.preview_transfer = None;
                            } else if let Some(transfer) = self.preview_transfer.as_mut() {
                                match transfer.accept(reply.chunk) {
                                    Ok(true) => {
                                        let transfer = self.preview_transfer.take().unwrap();
                                        let context = transfer.context.clone();
                                        self.open_preview(transfer.finish(), context, window, cx);
                                    }
                                    Ok(false) => {
                                        let next = transfer.next();
                                        self.queue(next, Purpose::Preview);
                                    }
                                    Err(_) => {
                                        self.preview_transfer = None;
                                        self.status = RetainedStatus::Unavailable;
                                    }
                                }
                            }
                        }
                        Ok(RetainedReply::Close(r)) => {
                            self.unknown |= r.unknown || !r.confirmed;
                            self.receipt = Some(OwnerReceipt {
                                owner_id: self.domain.id().into(),
                                persisted: r.persisted,
                                dirty: r.dirty,
                                busy: r.busy,
                                confirmed: r.confirmed,
                                unknown: r.unknown,
                            });
                        }
                        Ok(RetainedReply::Outcome { status }) | Err(status) => {
                            self.status = status;
                            self.unknown |= status == RetainedStatus::Unknown;
                        }
                    }
                }
            } else if pending.started.elapsed() > Duration::from_secs(35) {
                self.status = RetainedStatus::Unknown;
                self.unknown = true;
            }
        }
        if self.closing.is_some() {
            self.request_close(cx);
        } else if self.visible
            && self.pending.is_none()
            && !self.preparing_text
            && Instant::now() >= self.next_read
        {
            self.refresh();
        }
    }
    fn request_close(&mut self, cx: &App) {
        if self.preview.as_ref().is_some_and(|p| p.cleanup_unknown()) {
            self.unknown = true;
            self.receipt = Some(OwnerReceipt::unknown(self.domain.id()));
            return;
        }
        if !self.revoke_preview() {
            return;
        }
        if self.pending.is_some() || self.receipt.is_some() || self.preparing_text {
            return;
        }
        if self.unknown || self.dirty(cx) {
            self.receipt = Some(OwnerReceipt {
                owner_id: self.domain.id().into(),
                persisted: false,
                dirty: self.dirty(cx),
                busy: false,
                confirmed: !self.unknown,
                unknown: self.unknown,
            });
            return;
        }
        if let Some(request_id) = self.closing.clone() {
            self.queue(RetainedRequest::Close { request_id }, Purpose::Close);
        }
    }
    fn close(&mut self, action: SurfaceClose, cx: &App) -> Option<OwnerReceipt> {
        let request_id = match action {
            SurfaceClose::Begin { request_id } | SurfaceClose::Poll { request_id } => request_id,
        };
        if self.closing.as_ref().is_some_and(|s| s != &request_id) {
            return Some(OwnerReceipt::unknown(self.domain.id()));
        }
        self.closing = Some(request_id);
        self.request_close(cx);
        self.receipt.clone()
    }
    // Only a locally observed dirty rejection can resume. No source close was sent.
    fn resume_close(&mut self, request: &str) -> bool {
        let known_dirty = self.receipt.as_ref().is_some_and(|receipt| {
            receipt.confirmed
                && receipt.dirty
                && !receipt.persisted
                && !receipt.busy
                && !receipt.unknown
        });
        if self.closing.as_deref() != Some(request)
            || !known_dirty
            || self.unknown
            || self.source_close_admitted
            || self.pending.is_some()
            || self.preparing_preview
            || self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.cleanup_unknown())
        {
            return false;
        }
        self.closing = None;
        self.receipt = None;
        self.next_read = Instant::now();
        true
    }
    fn observation(&self, cx: &App) -> Value {
        json!({"service":self.domain,"context":self.context,"state":self.state,"status":self.status,"pending":self.pending.is_some(),"unknown":self.unknown,"dirty":self.dirty(cx),"visible":self.visible,"closing":self.closing,"previewPreparing":self.preparing_preview,"previewVisible":self.preview.as_ref().is_some_and(|p|p.entity().is_some()),"previewFailed":self.preview.as_ref().is_some_and(|p|p.failed())})
    }
    fn button(
        &self,
        id: String,
        label: String,
        input: RetainedCommand,
        cx: &mut Context<Self>,
    ) -> Button {
        let changes_selection = matches!(
            &input,
            RetainedCommand::Sites(SitesCommand::Create { .. } | SitesCommand::Select { .. })
                | RetainedCommand::Spaces(
                    SpacesCommand::Create { .. }
                        | SpacesCommand::Select { .. }
                        | SpacesCommand::OpenPage { .. }
                )
        );
        Button::new(SharedString::from(id.clone()))
            .accessibility_id(SharedString::from(id))
            .label(label)
            .disabled(
                self.pending.is_some()
                    || self.preparing_text
                    || self.unknown
                    || self.closing.is_some()
                    || self.context.is_none()
                    || changes_selection && self.dirty(cx),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.command(input.clone());
                cx.notify();
            }))
    }
}
impl Render for RetainedPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.pending.is_some()
            || self.preparing_text
            || self.unknown
            || self.closing.is_some()
            || self.context.is_none();
        let mut view = div()
            .id("retained.destination")
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(format!("{} · {:?}", self.domain.id(), self.status));
        view = view.child(
            Button::new("retained.refresh")
                .accessibility_id("retained.refresh")
                .label("Refresh")
                .disabled(self.pending.is_some() || self.closing.is_some())
                .on_click(cx.listener(|this, _, _, cx| {
                    this.refresh();
                    cx.notify();
                })),
        );
        if let Some(error) = self.state["error"].as_str() {
            view = view.child(error.to_string());
        }
        match self.domain {
            RetainedService::Sites => {
                view = view.child(
                    Input::new(&self.title)
                        .accessibility_id("sites.title")
                        .aria_label("Site title")
                        .disabled(busy),
                );
                let title = self.title.read(cx).value().to_string();
                view = view.child(self.button(
                    "sites.create".into(),
                    "Create local site".into(),
                    RetainedCommand::Sites(SitesCommand::Create {
                        title,
                        description: String::new(),
                        template: "blank".into(),
                    }),
                    cx,
                ));
                for item in self.state["items"].as_array().into_iter().flatten() {
                    if let Some(id) = item["id"].as_str() {
                        view = view.child(self.button(
                            format!("sites.select.{id}"),
                            item["title"].as_str().unwrap_or("Site").into(),
                            RetainedCommand::Sites(SitesCommand::Select { id: id.into() }),
                            cx,
                        ));
                    }
                }
                for file in self.state["files"].as_array().into_iter().flatten() {
                    if let Some(path) = file["path"].as_str() {
                        let path = path.to_string();
                        view = view.child(
                            Button::new(SharedString::from(format!("sites.file.{path}")))
                                .accessibility_id(SharedString::from(format!("sites.file.{path}")))
                                .label(path.clone())
                                .disabled(busy || self.dirty(cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.file_path = path.clone();
                                    this.load_file();
                                    cx.notify();
                                })),
                        );
                    }
                }
                view = view.child(format!("Editing {}", self.file_path)).child(
                    Textarea::new(&self.body)
                        .accessibility_id("sites.content")
                        .aria_label("Site file content")
                        .disabled(busy),
                );
                view = view.child(
                    Button::new("sites.save-file")
                        .accessibility_id("sites.save-file")
                        .label("Save file")
                        .disabled(busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.prepare_text_write(window, cx);
                            cx.notify();
                        })),
                );
                view = view.child(self.button(
                    "sites.save-version".into(),
                    "Save version".into(),
                    RetainedCommand::Sites(SitesCommand::SaveVersion {
                        label: "Native saved version".into(),
                    }),
                    cx,
                ));
                for v in self.state["versions"].as_array().into_iter().flatten() {
                    view = view.child(format!(
                        "Version {} · {}",
                        v["number"],
                        v["hash"].as_str().unwrap_or("")
                    ));
                }
                view = view.child(
                    Button::new("sites.preview")
                        .accessibility_id("sites.preview")
                        .label("Preview saved site")
                        .disabled(
                            busy || self.dirty(cx)
                                || self.preparing_preview
                                || self.preview.is_some(),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.preview();
                            cx.notify();
                        })),
                );
                if let Some(preview) = self.preview.as_ref().and_then(|p| p.entity()) {
                    view = view.child(div().h(px(360.)).child(preview));
                }
                view = view.child("Publishing requires a hosting capability.");
            }
            RetainedService::Spaces => {
                view = view.child(
                    Input::new(&self.title)
                        .accessibility_id("spaces.title")
                        .aria_label("Space or page title")
                        .disabled(busy),
                );
                let title = self.title.read(cx).value().to_string();
                view = view.child(self.button(
                    "spaces.create".into(),
                    "Create local space".into(),
                    RetainedCommand::Spaces(SpacesCommand::Create {
                        name: title.clone(),
                        description: String::new(),
                        display_name: "Local owner".into(),
                    }),
                    cx,
                ));
                for item in self.state["spaces"].as_array().into_iter().flatten() {
                    if let Some(id) = item["id"].as_str() {
                        view = view.child(self.button(
                            format!("spaces.select.{id}"),
                            item["name"].as_str().unwrap_or("Space").into(),
                            RetainedCommand::Spaces(SpacesCommand::Select { id: id.into() }),
                            cx,
                        ));
                    }
                }
                view = view.child(self.button(
                    "spaces.sync".into(),
                    "Read selected space".into(),
                    RetainedCommand::Spaces(SpacesCommand::Refresh),
                    cx,
                ));
                view = view.child(format!(
                    "Role: {}",
                    self.state["snapshot"]["self"]["role"]
                        .as_str()
                        .unwrap_or("not connected")
                ));
                for page in self.state["snapshot"]["pages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    if let Some(id) = page["id"].as_str() {
                        view = view.child(self.button(
                            format!("spaces.page.{id}"),
                            format!(
                                "{} · revision {}",
                                page["title"].as_str().unwrap_or("Page"),
                                page["revision"]
                            ),
                            RetainedCommand::Spaces(SpacesCommand::OpenPage { page_id: id.into() }),
                            cx,
                        ));
                    }
                }
                view = view.child(
                    Textarea::new(&self.body)
                        .accessibility_id("spaces.content")
                        .aria_label("Shared page content")
                        .disabled(busy),
                );
                view = view.child(self.button(
                    "spaces.save-page".into(),
                    "Save page".into(),
                    self.save_page_command(cx),
                    cx,
                ));
                view = view.child(
                    Button::new("spaces.reload-page")
                        .accessibility_id("spaces.reload-page")
                        .label("Reload current page (discard draft)")
                        .disabled(busy || self.loaded_page.is_none())
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(page_id) = this.loaded_page.clone() {
                                this.command(RetainedCommand::Spaces(SpacesCommand::OpenPage {
                                    page_id,
                                }));
                                cx.notify();
                            }
                        })),
                );
                if self.state["conflict"] == true {
                    view=view.child("This page changed. Your draft is preserved at its original revision. Reload the current page to discard it and use the latest revision.");
                }
            }
            RetainedService::Mobile => {
                view=view.child(format!("Desktop connection: {}",if self.state["running"]==true{"running"}else{"stopped"})).child("Hosting and pairing are unavailable in this fixture. Status never starts or renews pairing.");
                for d in self.state["devices"].as_array().into_iter().flatten() {
                    if let Some(id) = d["id"].as_str() {
                        view = view.child(self.button(
                            format!("mobile.revoke.{id}"),
                            format!("Revoke {}", d["name"].as_str().unwrap_or("device")),
                            RetainedCommand::Mobile(MobileCommand::Revoke { id: id.into() }),
                            cx,
                        ));
                    }
                }
            }
        }
        view
    }
}
pub fn native_constructor(
    domain: RetainedService,
    generation: String,
    lifecycle: LifecycleBindings,
    profile: Arc<PilotProfile>,
) -> NativeConstructor {
    Rc::new(move |host, window, cx| {
        if lifecycle
            .try_borrow()
            .map_err(|_| "retained-lifecycle-busy")?
            .contains_key(domain.id())
        {
            return Err("retained-destination-already-owned");
        }
        let service = host
            .new_retained_services_channel()
            .map_err(|_| "retained-host-unavailable")?;
        if service.generation() != generation {
            return Err("retained-generation-mismatch");
        }
        let panel = cx.new(|cx| {
            RetainedPanel::new(host.clone(), service, domain, profile.clone(), window, cx)
        });
        let visibility = panel.downgrade();
        let snapshot = panel.downgrade();
        let resume = panel.downgrade();
        lifecycle
            .try_borrow_mut()
            .map_err(|_| "retained-lifecycle-busy")?
            .insert(
                domain.id().into(),
                SurfaceHooks {
                    visibility: Some(Rc::new(move |visible, _, cx| {
                        visibility
                            .update(cx, |this, cx| {
                                this.visible = visible;
                                if let Some(preview) = &this.preview {
                                    preview.set_visible(visible, cx);
                                }
                                if visible {
                                    this.next_read = Instant::now();
                                }
                                cx.notify();
                            })
                            .map_err(|_| "retained-owner-unavailable")
                    })),
                    resume_close: Some(Rc::new(move |request, _, cx| {
                        resume
                            .update(cx, |this, cx| {
                                let resumed = this.resume_close(request);
                                cx.notify();
                                resumed
                            })
                            .unwrap_or(false)
                    })),
                    snapshot: Some(Rc::new(move |cx| {
                        snapshot
                            .read_with(cx, |this, cx| this.observation(cx))
                            .unwrap_or_else(|_| json!({"unknown":true}))
                    })),
                },
            );
        let owner = panel.downgrade();
        Ok(NativeSurface {
            view: panel.into(),
            owner_id: domain.id().into(),
            close: Rc::new(move |action, _, cx| {
                owner
                    .update(cx, |this, cx| this.close(action, cx))
                    .ok()
                    .flatten()
            }),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        app_control,
        host_service::{HostConfig, HostOwner},
    };
    use ::core::prelude::v1::test;
    fn wait(stage: &str, mut ready: impl FnMut() -> bool) {
        let deadline =
            Instant::now() + Duration::from_secs(if stage == "stage-4" { 45 } else { 12 });
        while !ready() {
            assert!(
                Instant::now() < deadline,
                "retained native fixture deadline: {stage}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    #[gpui_kit::test]
    fn actual_source_native_edit_and_stale_ui_receipt(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let folder = std::env::temp_dir().join(format!(
            "muse-retained-native-{}-{}",
            std::process::id(),
            app_control::now_ms()
        ));
        std::fs::create_dir_all(folder.join("profiles/run")).unwrap();
        std::fs::create_dir(folder.join("project")).unwrap();
        std::fs::write(folder.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&folder, &folder.join("profiles/run")).unwrap());
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let (control, _) = app_control::channel("retained-native".into());
        let mut owner = HostOwner::launch(
            profile.clone(),
            HostConfig {
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                directory: repo,
                generation: "retained-native".into(),
            },
            control,
        )
        .unwrap();
        wait("host-ready", || owner.handle.is_ready());
        let host = owner.handle.clone();
        let mut channel = None;
        wait("stage-1", || {
            channel = host.new_retained_services_channel().ok();
            channel.is_some()
        });
        let channel = channel.unwrap();
        let mut owned_panel = None;
        let (_root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                RetainedPanel::new(
                    host.clone(),
                    channel,
                    RetainedService::Sites,
                    profile.clone(),
                    window,
                    cx,
                )
            });
            owned_panel = Some(panel.clone());
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = owned_panel.unwrap();
        wait("stage-2", || {
            cx.run_until_parked();
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.poll(window, cx);
                    p.context.is_some() && p.pending.is_none()
                })
            })
        });
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                assert_eq!(
                    p.context.as_ref().unwrap().scope_id,
                    "fixture-project-unselected"
                );
                p.command(RetainedCommand::Sites(SitesCommand::Create {
                    title: "Actual native site".into(),
                    description: String::new(),
                    template: "blank".into(),
                }));
            })
        });
        wait("stage-3", || {
            cx.run_until_parked();
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.poll(window, cx);
                    p.state["site"]["title"] == "Actual native site"
                        && p.pending.is_none()
                        && !p.preparing_text
                        && p.loaded_hash.len() == 64
                })
            })
        });
        cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.body.update(cx, |input, cx| {
                    input.set_value("x".repeat(5 * 1024 * 1024), window, cx)
                });
                let dirty = p
                    .close(
                        SurfaceClose::Begin {
                            request_id: "dirty-local".into(),
                        },
                        cx,
                    )
                    .unwrap();
                assert!(dirty.confirmed && dirty.dirty && !dirty.persisted && !dirty.unknown);
                assert!(!p.source_close_admitted);
                assert!(!p.resume_close("wrong-request"));
                assert!(p.resume_close("dirty-local"));
                p.command(RetainedCommand::Sites(SitesCommand::SaveFile {
                    path: "index.html".into(),
                    text: p.body.read(cx).value().to_string(),
                }));
            })
        });
        wait("stage-4", || {
            cx.run_until_parked();
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.poll(window, cx);
                    {if p.pending.is_none() && p.status!=RetainedStatus::Completed {panic!("native text terminal {:?}, unknown={}, body={}, baseline={}, session={}",p.status,p.unknown,p.body.read(cx).value().len(),p.saved_body.len(),p.text_session.is_some());} p.pending.is_none() && !p.dirty(cx) && p.status == RetainedStatus::Completed}
                })
            })
        });
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.refresh();
                p.epoch += 1;
                p.context = None;
                p.next_read = Instant::now() + Duration::from_secs(60);
            })
        });
        wait("stage-5", || {
            cx.run_until_parked();
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.poll(window, cx);
                    p.pending.is_none()
                })
            })
        });
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                assert!(p.context.is_none());
                assert_eq!(p.status, RetainedStatus::Stale);
                p.refresh();
            })
        });
        wait("stage-6", || {
            cx.run_until_parked();
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.poll(window, cx);
                    p.pending.is_none() && p.context.is_some()
                })
            })
        });
        let mut receipt = None;
        wait("stage-7", || {
            cx.run_until_parked();
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.poll(window, cx);
                    receipt = p.close(
                        SurfaceClose::Begin {
                            request_id: "close-native".into(),
                        },
                        cx,
                    );
                    receipt.is_some()
                })
            })
        });
        assert!(receipt.unwrap().confirmed);
        assert!(owner.shutdown().fully_confirmed());
        cx.update(|window, _| window.remove_window());
        drop(panel);
        drop(_root);
        cx.run_until_parked();
        drop(owner);
        drop(host);
        cx.cx.update(|_| {});
        assert_eq!(
            Arc::strong_count(&profile),
            1,
            "all native fixture profile leases must release"
        );
        drop(profile);
        let checked = folder.canonicalize().unwrap();
        assert!(checked.starts_with(std::env::temp_dir().canonicalize().unwrap()));
        wait("fixture-cleanup", || {
            std::fs::remove_dir_all(&checked).is_ok()
        });
    }
    #[gpui_kit::test]
    fn spaces_concurrent_refresh_keeps_the_displayed_draft_revision(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let folder = std::env::temp_dir().join(format!(
            "muse-retained-spaces-conflict-{}-{}",
            std::process::id(),
            app_control::now_ms()
        ));
        std::fs::create_dir_all(folder.join("profiles/run")).unwrap();
        std::fs::create_dir(folder.join("project")).unwrap();
        std::fs::write(folder.join(".musebench-rust-pilot-fixture.json"),r#"{"schemaVersion":1,"purpose":"MuseBench disposable Rust migration fixture","seed":20261105}"#).unwrap();
        let profile = Arc::new(PilotProfile::open(&folder, &folder.join("profiles/run")).unwrap());
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .canonicalize()
            .unwrap();
        let (control, _) = app_control::channel("retained-spaces-conflict".into());
        let mut owner = HostOwner::launch(
            profile.clone(),
            HostConfig {
                node: repo.join("artifacts/rust-migration/runtime-download/node.exe"),
                directory: repo,
                generation: "retained-spaces-conflict".into(),
            },
            control,
        )
        .unwrap();
        wait("host-ready", || owner.handle.is_ready());
        let host = owner.handle.clone();
        let mut channel = None;
        wait("stage-1", || {
            channel = host.new_retained_services_channel().ok();
            channel.is_some()
        });
        let channel = channel.unwrap();
        let peer = host.new_retained_services_channel().unwrap();
        let mut owned_panel = None;
        let (root, cx) = cx.add_window_view(|window, cx| {
            let panel = cx.new(|cx| {
                RetainedPanel::new(
                    host.clone(),
                    channel,
                    RetainedService::Spaces,
                    profile.clone(),
                    window,
                    cx,
                )
            });
            owned_panel = Some(panel.clone());
            gpui_kit::component::Root::new(panel, window, cx)
        });
        let panel = owned_panel.unwrap();
        fn settle(panel: &Entity<RetainedPanel>, cx: &mut VisualTestContext) {
            wait("spaces-native-settlement", || {
                cx.run_until_parked();
                cx.update(|window, cx| {
                    panel.update(cx, |p, cx| {
                        p.poll(window, cx);
                        p.pending.is_none()
                    })
                })
            });
        }
        fn call(peer: &RetainedServicesHandle, request: RetainedRequest) -> RetainedReply {
            let ticket = peer.submit(request).unwrap();
            let mut result = None;
            wait("spaces-peer", || {
                result = peer.poll(ticket);
                result.is_some()
            });
            result.unwrap().unwrap()
        }
        fn concurrent(peer: &RetainedServicesHandle, id: String, expected: u64, body: &str) {
            let RetainedReply::Snapshot(snapshot) = call(
                peer,
                RetainedRequest::Snapshot {
                    service: RetainedService::Spaces,
                },
            ) else {
                panic!("snapshot required")
            };
            let result = call(
                peer,
                RetainedRequest::Command {
                    context: snapshot.context,
                    input: RetainedCommand::Spaces(SpacesCommand::SavePage {
                        page_id: Some(id),
                        expected_revision: Some(expected),
                        title: "Shared page".into(),
                        body: body.into(),
                    }),
                },
            );
            let RetainedReply::Snapshot(saved) = result else {
                panic!("saved snapshot required")
            };
            assert_eq!(saved.state["page"]["revision"], expected + 1);
        }
        settle(&panel, cx);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.command(RetainedCommand::Spaces(SpacesCommand::Create {
                    name: "Native conflict room".into(),
                    description: String::new(),
                    display_name: "Fixture owner".into(),
                }))
            })
        });
        settle(&panel, cx);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.command(RetainedCommand::Spaces(SpacesCommand::SavePage {
                    page_id: None,
                    expected_revision: None,
                    title: "Shared page".into(),
                    body: "Loaded revision one".into(),
                }))
            })
        });
        settle(&panel, cx);
        let page_id = cx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.body.update(cx, |body, cx| {
                    body.set_value("My draft from revision one", window, cx)
                });
                p.loaded_page.clone().unwrap()
            })
        });
        concurrent(&peer, page_id.clone(), 1, "Concurrent revision two");
        cx.update(|_, cx| panel.update(cx, |p, _| p.refresh()));
        settle(&panel, cx);
        cx.update(|_, cx| {
            panel.update(cx, |p, _| {
                p.command(RetainedCommand::Spaces(SpacesCommand::Refresh))
            })
        });
        settle(&panel, cx);
        cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                assert_eq!(p.state["page"]["revision"], 2);
                assert_eq!(
                    p.body.read(cx).value().as_ref(),
                    "My draft from revision one"
                );
                let command = p.save_page_command(cx);
                let RetainedCommand::Spaces(SpacesCommand::SavePage {
                    page_id: baseline_id,
                    expected_revision,
                    ..
                }) = &command
                else {
                    panic!("save command")
                };
                assert_eq!(baseline_id.as_deref(), Some(page_id.as_str()));
                assert_eq!(
                    *expected_revision,
                    Some(1),
                    "refresh must not advance the old draft baseline"
                );
                p.command(command);
            })
        });
        settle(&panel, cx);
        cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                assert_eq!(p.state["conflict"], true);
                assert_eq!(p.state["page"]["body"], "Concurrent revision two");
                assert_eq!(
                    p.body.read(cx).value().as_ref(),
                    "My draft from revision one"
                );
                p.command(RetainedCommand::Spaces(SpacesCommand::OpenPage {
                    page_id: page_id.clone(),
                }));
            })
        });
        settle(&panel, cx);
        cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                assert_eq!(p.body.read(cx).value().as_ref(), "Concurrent revision two")
            })
        });
        concurrent(&peer, page_id, 2, "Concurrent revision three");
        cx.update(|_, cx| panel.update(cx, |p, _| p.refresh()));
        settle(&panel, cx);
        cx.update(|_, cx| {
            panel.update(cx, |p, cx| {
                assert_eq!(
                    p.body.read(cx).value().as_ref(),
                    "Concurrent revision three"
                );
                assert!(!p.dirty(cx));
                let RetainedCommand::Spaces(SpacesCommand::SavePage {
                    expected_revision, ..
                }) = p.save_page_command(cx)
                else {
                    panic!("save command")
                };
                assert_eq!(expected_revision, Some(3));
            })
        });
        let mut receipt = None;
        wait("spaces-close", || {
            cx.run_until_parked();
            cx.update(|window, cx| {
                panel.update(cx, |p, cx| {
                    p.poll(window, cx);
                    receipt = p.close(
                        SurfaceClose::Begin {
                            request_id: "spaces-close".into(),
                        },
                        cx,
                    );
                    receipt.is_some()
                })
            })
        });
        assert!(receipt.unwrap().confirmed);
        drop(peer);
        assert!(owner.shutdown().fully_confirmed());
        cx.update(|window, _| window.remove_window());
        drop(panel);
        drop(root);
        cx.run_until_parked();
        drop(owner);
        drop(host);
        cx.cx.update(|_| {});
        assert_eq!(Arc::strong_count(&profile), 1);
        drop(profile);
        let checked = folder.canonicalize().unwrap();
        assert!(checked.starts_with(std::env::temp_dir().canonicalize().unwrap()));
        wait("spaces-fixture-cleanup", || {
            std::fs::remove_dir_all(&checked).is_ok()
        });
    }
}
