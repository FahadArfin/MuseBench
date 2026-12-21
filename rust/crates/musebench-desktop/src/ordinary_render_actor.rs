//! One private, revision-bound retained document or media render owned by the Code lane.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};

pub enum OrdinaryRenderUpdate {
    Preparing,
    Active {
        state: String,
        progress: f64,
    },
    CompletedReady,
    Cancelled,
    Failed,
    Unknown,
    Published {
        path: String,
        bytes: u64,
        sha256: String,
    },
    Closed {
        complete: bool,
    },
}
pub struct RenderTicket(Receiver<Result<OrdinaryRenderUpdate, HostError>>);
impl RenderTicket {
    pub fn poll(&self) -> Option<Result<OrdinaryRenderUpdate, HostError>> {
        match self.0.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}
pub(super) enum Request {
    Start(
        String,
        musebench_core::protocol::Revision,
        u64,
        RenderFormat,
    ),
    Status,
    Cancel,
    Output,
    Close,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RenderFormat {
    Mp4,
    MotionGif,
    Pdf,
    Png,
    Jpeg,
    Webp,
}
fn valid_render_header(format: RenderFormat, bytes: &[u8]) -> bool {
    match format {
        RenderFormat::Pdf => bytes.starts_with(b"%PDF-"),
        RenderFormat::Png => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        RenderFormat::Jpeg => bytes.starts_with(&[0xff, 0xd8, 0xff]),
        RenderFormat::Webp => bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        RenderFormat::Mp4 => bytes.len() >= 8 && &bytes[4..8] == b"ftyp",
        RenderFormat::MotionGif => {
            bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a")
        }
    }
}
pub(super) struct RenderState {
    resources: musebench_platform::process::OrdinaryRenderResources,
    item: String,
    library: musebench_core::protocol::Revision,
    revision: u64,
    render_id: Option<String>,
    retryable: bool,
    format: RenderFormat,
}
impl OrdinaryCodeActor {
    fn render_send(&self, request: Request) -> Result<RenderTicket, HostError> {
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::Render(request, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(RenderTicket(rx))
    }
    pub fn render_start(
        &self,
        item: String,
        library: musebench_core::protocol::Revision,
        document: u64,
    ) -> Result<RenderTicket, HostError> {
        if !musebench_core::protocol::valid_identifier(&item) || document > 9_007_199_254_740_991 {
            return Err(HostError::Rejected);
        }
        self.render_send(Request::Start(
            item,
            library,
            document,
            RenderFormat::Mp4,
        ))
    }
    pub fn render_motion_gif_start(
        &self,
        item: String,
        library: musebench_core::protocol::Revision,
        document: u64,
    ) -> Result<RenderTicket, HostError> {
        if !musebench_core::protocol::valid_identifier(&item) || document > 9_007_199_254_740_991 {
            return Err(HostError::Rejected);
        }
        self.render_send(Request::Start(
            item,
            library,
            document,
            RenderFormat::MotionGif,
        ))
    }
    pub fn render_pdf_start(
        &self,
        item: String,
        library: musebench_core::protocol::Revision,
        document: u64,
    ) -> Result<RenderTicket, HostError> {
        if !musebench_core::protocol::valid_identifier(&item) || document > 9_007_199_254_740_991 {
            return Err(HostError::Rejected);
        }
        self.render_send(Request::Start(
            item,
            library,
            document,
            RenderFormat::Pdf,
        ))
    }
    pub fn render_scene_raster_start(&self, item: String, library: musebench_core::protocol::Revision, document: u64, format: &str) -> Result<RenderTicket, HostError> {
        if !musebench_core::protocol::valid_identifier(&item) || document > 9_007_199_254_740_991 { return Err(HostError::Rejected); }
        let format = match format { "png" => RenderFormat::Png, "jpeg" => RenderFormat::Jpeg, "webp" => RenderFormat::Webp, _ => return Err(HostError::Rejected) };
        self.render_send(Request::Start(item, library, document, format))
    }
    pub fn render_status(&self) -> Result<RenderTicket, HostError> {
        self.render_send(Request::Status)
    }
    pub fn render_cancel(&self) -> Result<RenderTicket, HostError> {
        self.render_send(Request::Cancel)
    }
    pub fn render_output(&self) -> Result<RenderTicket, HostError> {
        self.render_send(Request::Output)
    }
    pub fn render_close(&self) -> Result<RenderTicket, HostError> {
        self.render_send(Request::Close)
    }
}
fn identifier(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|v| musebench_core::protocol::valid_identifier(v))
        .map(str::to_owned)
}
fn hash(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .map(str::to_owned)
}
fn status(v: &Value, id: &str) -> Result<OrdinaryRenderUpdate, HostError> {
    if v.as_object().is_none_or(|o| o.len() != 3) || v["renderId"] != id {
        return Err(HostError::UnknownOutcome);
    }
    let progress = v["progress"]
        .as_f64()
        .filter(|p| p.is_finite() && (0.0..=1.0).contains(p))
        .ok_or(HostError::UnknownOutcome)?;
    match v["state"].as_str() {
        Some("queued" | "running" | "cancelling") => Ok(OrdinaryRenderUpdate::Active {
            state: v["state"].as_str().unwrap().into(),
            progress,
        }),
        Some("completed") => Ok(OrdinaryRenderUpdate::CompletedReady),
        Some("cancelled") => Ok(OrdinaryRenderUpdate::Cancelled),
        Some("failed" | "interrupted") => Ok(OrdinaryRenderUpdate::Failed),
        Some("unknown") => Ok(OrdinaryRenderUpdate::Unknown),
        _ => Err(HostError::UnknownOutcome),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn headers_are_bound_to_the_requested_format() {
        assert!(valid_render_header(RenderFormat::Pdf, b"%PDF-1.7"));
        assert!(valid_render_header(RenderFormat::Png, b"\x89PNG\r\n\x1a\n"));
        assert!(valid_render_header(RenderFormat::Jpeg, &[0xff, 0xd8, 0xff, 0xe0]));
        assert!(valid_render_header(RenderFormat::Webp, b"RIFF\0\0\0\0WEBP"));
        assert!(!valid_render_header(RenderFormat::Webp, b"RIFF\0\0\0\0WAVE"));
        assert!(!valid_render_header(RenderFormat::Png, b"%PDF-1.7"));
        assert!(!valid_render_header(RenderFormat::Pdf, b"GIF89a"));
        assert!(!valid_render_header(RenderFormat::Mp4, b"%PDF-1.7"));
        assert!(valid_render_header(RenderFormat::MotionGif, b"GIF89a"));
        assert!(valid_render_header(RenderFormat::MotionGif, b"GIF87a"));
        assert!(!valid_render_header(RenderFormat::MotionGif, b"GIF88a"));
        assert!(!valid_render_header(RenderFormat::Mp4, b"GIF89a"));
        assert!(valid_render_header(
            RenderFormat::Mp4,
            b"\0\0\0\x0cftyp"
        ));
    }
    #[test]
    fn status_requires_exact_owner_and_bounded_progress() {
        assert!(matches!(
            status(
                &json!({"renderId":"owned","state":"running","progress":0.25}),
                "owned"
            ),
            Ok(OrdinaryRenderUpdate::Active { .. })
        ));
        assert!(
            status(
                &json!({"renderId":"other","state":"completed","progress":1}),
                "owned"
            )
            .is_err()
        );
        assert!(
            status(
                &json!({"renderId":"owned","state":"running","progress":1.1}),
                "owned"
            )
            .is_err()
        );
        assert!(matches!(
            status(
                &json!({"renderId":"owned","state":"unknown","progress":0}),
                "owned"
            ),
            Ok(OrdinaryRenderUpdate::Unknown)
        ));
    }
}
impl Lane {
    fn render_frame(
        &mut self,
        op: &str,
        params: Value,
        deadline: Instant,
    ) -> Result<Value, HostError> {
        self.render
            .as_ref()
            .ok_or(HostError::UnknownOutcome)?
            .resources
            .revalidate()
            .map_err(|_| HostError::UnknownOutcome)?;
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let id = format!("ordinary-render-{}", self.sequence);
        let kind = format!("ordinary-work-render-{op}");
        let frame = Zeroizing::new(encode_frame(
            &json!({"protocol":1,"kind":kind,"generation":self.generation,"requestId":id,"params":params}),
        )?);
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = self.receive(deadline)?;
        self.render
            .as_ref()
            .ok_or(HostError::UnknownOutcome)?
            .resources
            .revalidate()
            .map_err(|_| HostError::UnknownOutcome)?;
        if raw.as_object().is_none_or(|o| o.len() != 5)
            || raw["protocol"] != 1
            || raw["kind"] != format!("{kind}-response")
            || raw["generation"] != self.generation
            || raw["requestId"] != id
        {
            return Err(HostError::UnknownOutcome);
        }
        if let Some(error) = raw.get("error") {
            return Err(if error == &json!({"code":"unavailable"}) {
                HostError::Rejected
            } else {
                HostError::UnknownOutcome
            });
        }
        raw.get("result").cloned().ok_or(HostError::UnknownOutcome)
    }
    fn render_id(&self) -> Result<String, HostError> {
        let state = self.render.as_ref().ok_or(HostError::Rejected)?;
        state
            .resources
            .revalidate()
            .map_err(|_| HostError::UnknownOutcome)?;
        state.render_id.clone().ok_or(HostError::Rejected)
    }
    pub(super) fn render_request(
        &mut self,
        request: Request,
    ) -> Result<OrdinaryRenderUpdate, HostError> {
        match request {
            Request::Start(item, library, revision, format) => {
                if self.render.is_none() {
                    let resources = self
                        .worker
                        .render_resources()
                        .map_err(|_| HostError::Rejected)?;
                    self.render = Some(RenderState {
                        resources,
                        item: item.clone(),
                        library,
                        revision,
                        render_id: None,
                        retryable: true,
                        format,
                    });
                }
                let state = self.render.as_ref().ok_or(HostError::UnknownOutcome)?;
                if state.item != item
                    || state.library != library
                    || state.revision != revision
                    || !state.retryable
                    || state.format != format
                {
                    return Err(HostError::Rejected);
                }
                state
                    .resources
                    .revalidate()
                    .map_err(|_| HostError::UnknownOutcome)?;
                let directory = state
                    .resources
                    .session_directory()
                    .map_err(|_| HostError::UnknownOutcome)?
                    .to_str()
                    .ok_or(HostError::UnknownOutcome)?
                    .to_owned();
                let mut params = json!({"itemId":item,"libraryRevision":library,"documentRevision":revision,"sessionDirectory":directory});
                if format == RenderFormat::MotionGif {
                    params["format"] = json!("gif");
                } else if format == RenderFormat::Pdf {
                    params["format"] = json!("pdf");
                } else if matches!(format, RenderFormat::Png | RenderFormat::Jpeg | RenderFormat::Webp) {
                    params["format"] = json!(match format { RenderFormat::Png => "png", RenderFormat::Jpeg => "jpeg", _ => "webp" });
                }
                let value = match self.render_frame("start", params, Instant::now() + TIMEOUT) {
                    Ok(v) => v,
                    Err(HostError::Rejected)
                        if self.render.as_ref().is_some_and(|s| s.render_id.is_none()) =>
                    {
                        self.render = None;
                        return Err(HostError::Rejected);
                    }
                    Err(HostError::Rejected) => return Err(HostError::UnknownOutcome),
                    Err(e) => return Err(e),
                };
                if value.as_object().is_none_or(|o| o.len() != 6)
                    || value["itemId"] != item
                    || value["libraryRevision"] != json!(library)
                    || value["documentRevision"] != revision
                {
                    return Err(HostError::UnknownOutcome);
                }
                let id = identifier(&value["renderId"]).ok_or(HostError::UnknownOutcome)?;
                let state = self.render.as_mut().unwrap();
                if state.render_id.as_ref().is_some_and(|old| old != &id) {
                    return Err(HostError::UnknownOutcome);
                }
                state.render_id = Some(id);
                if value["jobId"].is_null() {
                    if value["state"] == "preparing" {
                        return Ok(OrdinaryRenderUpdate::Preparing);
                    }
                    if value["state"] == "unavailable" {
                        state.retryable = false;
                        return Ok(OrdinaryRenderUpdate::Failed);
                    }
                    if value["state"] == "unknown" {
                        state.retryable = false;
                        return Ok(OrdinaryRenderUpdate::Unknown);
                    }
                }
                if identifier(&value["jobId"]).is_none() {
                    return Err(HostError::UnknownOutcome);
                }
                state.retryable = false;
                match value["state"].as_str() {
                    Some("queued" | "running") => Ok(OrdinaryRenderUpdate::Active {
                        state: value["state"].as_str().unwrap().into(),
                        progress: 0.0,
                    }),
                    _ => Err(HostError::UnknownOutcome),
                }
            }
            Request::Status | Request::Cancel => {
                let id = self.render_id()?;
                let op = if matches!(request, Request::Status) {
                    "status"
                } else {
                    "cancel"
                };
                let value =
                    self.render_frame(op, json!({"renderId":id}), Instant::now() + TIMEOUT)?;
                status(&value, &id)
            }
            Request::Output => self.render_output_inner(),
            Request::Close => self.render_close(),
        }
    }
    pub(super) fn render_close(&mut self) -> Result<OrdinaryRenderUpdate, HostError> {
        if self.render.is_none() {
            return Ok(OrdinaryRenderUpdate::Closed { complete: false });
        }
        let id = self.render_id()?;
        let value = self.render_frame(
            "close",
            json!({"renderId":id}),
            Instant::now() + Duration::from_secs(30),
        )?;
        if value.as_object().is_none_or(|o| o.len() != 3)
            || value["renderId"] != id
            || value["released"] != true
        {
            return Err(HostError::UnknownOutcome);
        }
        let complete = value["complete"]
            .as_bool()
            .ok_or(HostError::UnknownOutcome)?;
        self.render = None;
        Ok(OrdinaryRenderUpdate::Closed { complete })
    }
    fn render_output_inner(&mut self) -> Result<OrdinaryRenderUpdate, HostError> {
        let id = self.render_id()?;
        let deadline = Instant::now() + Duration::from_secs(180);
        let info = self.render_frame("output", json!({"renderId":id}), deadline)?;
        if info.as_object().is_none_or(|o| o.len() != 3) || info["renderId"] != id {
            return Err(HostError::UnknownOutcome);
        }
        let total = info["totalBytes"]
            .as_u64()
            .filter(|n| *n > 0 && *n <= 512 * 1024 * 1024)
            .ok_or(HostError::UnknownOutcome)?;
        let digest = hash(&info["sha256"]).ok_or(HostError::UnknownOutcome)?;
        let format = self
            .render
            .as_ref()
            .ok_or(HostError::UnknownOutcome)?
            .format;
        if matches!(format, RenderFormat::Pdf | RenderFormat::Png | RenderFormat::Jpeg | RenderFormat::Webp) && total > 64 * 1024 * 1024 { return Err(HostError::UnknownOutcome); }
        let mut transfer = self
            .worker
            .prepare_work_export(match format { RenderFormat::MotionGif => "gif", RenderFormat::Pdf => "pdf", RenderFormat::Mp4 => "mp4", RenderFormat::Png => "png", RenderFormat::Jpeg => "jpeg", RenderFormat::Webp => "webp" })
            .map_err(|_| HostError::Rejected)?;
        let mut offset = 0u64;
        let mut sha = Sha256::new();
        let mut header = Vec::new();
        while offset < total {
            let chunk =
                self.render_frame("chunk", json!({"renderId":id,"offset":offset}), deadline)?;
            if chunk.as_object().is_none_or(|o| o.len() != 4)
                || chunk["renderId"] != id
                || chunk["offset"] != offset
            {
                return Err(HostError::UnknownOutcome);
            }
            let text = chunk["data"]
                .as_str()
                .filter(|s| s.len() <= 44000)
                .ok_or(HostError::UnknownOutcome)?;
            let bytes = STANDARD
                .decode(text)
                .map_err(|_| HostError::UnknownOutcome)?;
            if bytes.is_empty()
                || bytes.len() > 32768
                || STANDARD.encode(&bytes) != text
                || offset + bytes.len() as u64 > total
            {
                return Err(HostError::UnknownOutcome);
            }
            if offset == 0 {
                header.extend_from_slice(&bytes[..bytes.len().min(12)]);
            }
            sha.update(&bytes);
            transfer
                .file
                .write_all(&bytes)
                .map_err(|_| HostError::UnknownOutcome)?;
            offset += bytes.len() as u64;
            if if offset == total {
                !chunk["nextOffset"].is_null()
            } else {
                chunk["nextOffset"].as_u64() != Some(offset)
            } {
                return Err(HostError::UnknownOutcome);
            }
        }
        if !valid_render_header(format, &header) || format!("{:x}", sha.finalize()) != digest {
            return Err(HostError::UnknownOutcome);
        }
        transfer
            .file
            .flush()
            .and_then(|_| transfer.file.sync_all())
            .and_then(|_| transfer.file.seek(SeekFrom::Start(0)).map(|_| ()))
            .map_err(|_| HostError::UnknownOutcome)?;
        self.worker
            .verify_work_export_owner()
            .map_err(|_| HostError::UnknownOutcome)?;
        // Close rechecks the original saved revision, complete source transfer
        // and job ownership. A failed close must leave only the private spool.
        match self.render_close()? {
            OrdinaryRenderUpdate::Closed { complete: true } => {}
            _ => return Err(HostError::UnknownOutcome),
        }
        let (mut output, path) = transfer
            .open_destination()
            .map_err(|_| HostError::UnknownOutcome)?;
        let mut copied = Sha256::new();
        let mut buf = [0u8; 32768];
        let mut written = 0u64;
        loop {
            let n = transfer
                .file
                .read(&mut buf)
                .map_err(|_| HostError::UnknownOutcome)?;
            if n == 0 {
                break;
            }
            output
                .write_all(&buf[..n])
                .map_err(|_| HostError::UnknownOutcome)?;
            copied.update(&buf[..n]);
            written += n as u64;
        }
        if written != total || format!("{:x}", copied.finalize()) != digest {
            return Err(HostError::UnknownOutcome);
        }
        output
            .flush()
            .and_then(|_| output.sync_all())
            .map_err(|_| HostError::UnknownOutcome)?;
        self.worker
            .verify_work_export_owner()
            .map_err(|_| HostError::UnknownOutcome)?;
        output
            .seek(SeekFrom::Start(0))
            .map_err(|_| HostError::UnknownOutcome)?;
        let mut verified = Sha256::new();
        let mut count = 0u64;
        loop {
            let n = output
                .read(&mut buf)
                .map_err(|_| HostError::UnknownOutcome)?;
            if n == 0 {
                break;
            }
            count = count
                .checked_add(n as u64)
                .ok_or(HostError::UnknownOutcome)?;
            verified.update(&buf[..n]);
        }
        if count != total || format!("{:x}", verified.finalize()) != digest {
            return Err(HostError::UnknownOutcome);
        }
        self.worker
            .verify_work_export_owner()
            .map_err(|_| HostError::UnknownOutcome)?;
        Ok(OrdinaryRenderUpdate::Published {
            path: musebench_platform::process::normal_path(&path),
            bytes: total,
            sha256: digest,
        })
    }
}
