use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use musebench_core::protocol::Revision;
use sha2::{Digest, Sha256};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

const CHUNK: usize = 65536;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone)]
pub struct DraftImageRead {
    pub owner: Target,
    pub selection: String,
    pub revision: Revision,
    pub index: usize,
    pub id: String,
    pub name: String,
    pub mime: String,
    pub bytes: u64,
    /// The attached composite remains the authority; this tuple identifies
    /// only its retained original source for a full-resolution edit.
    pub source: Option<OrdinaryCodeImageBase>,
}

pub struct DraftImageTicket {
    rx: Receiver<Result<Option<Arc<gpui_kit::RenderImage>>, HostError>>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for DraftImageTicket {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

impl DraftImageTicket {
    pub fn poll(&self) -> Option<Result<Option<Arc<gpui_kit::RenderImage>>, HostError>> {
        match self.rx.try_recv() {
            Ok(value) => Some(value),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}

fn valid_image_identity(id: &str, mime: &str, bytes: u64) -> bool {
    (1..=MAX_IMAGE_BYTES as u64).contains(&bytes)
        && id.len() == 64
        && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && matches!(mime, "image/png" | "image/jpeg" | "image/webp")
}

impl OrdinaryCodeActor {
    pub fn read_draft_image(&self, read: DraftImageRead) -> Result<DraftImageTicket, HostError> {
        let (id,mime,bytes)=read.source.as_ref().map(|image|(&image.id,&image.mime,image.bytes)).unwrap_or((&read.id,&read.mime,read.bytes));
        if !valid_image_identity(id, mime, bytes) {
            return Err(HostError::Rejected);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        self.tx
            .try_send(Command::DraftImage(read, cancelled.clone(), tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(DraftImageTicket { rx, cancelled })
    }
}

impl Lane {
    pub(super) fn read_draft_image(
        &mut self,
        read: DraftImageRead,
        cancelled: &AtomicBool,
        deadline: Instant,
    ) -> Result<Option<Arc<gpui_kit::RenderImage>>, HostError> {
        let initial_revision = self.last_revision;
        let (expected_id,expected_mime,expected_bytes)=read.source.as_ref().map(|image|(&image.id,&image.mime,image.bytes)).unwrap_or((&read.id,&read.mime,read.bytes));
        // Revalidate at the allocation boundary as well as at admission.
        if !valid_image_identity(expected_id, expected_mime, expected_bytes) {
            return Err(HostError::Rejected);
        }
        let mut bytes = Vec::with_capacity(expected_bytes as usize);
        let name = read.source.as_ref().map(|image| &image.name).unwrap_or(&read.name);
        let image = serde_json::from_value::<OrdinaryCodeImageReadParamsImage>(json!({
            "id":expected_id,"name":name,"mime":expected_mime,"bytes":expected_bytes
        })).map_err(|_| HostError::Rejected)?;
        let mut cursor = None;
        let mut hash = None;
        while bytes.len() < expected_bytes as usize {
            if cancelled.load(Ordering::Acquire) || Instant::now() >= deadline {
                return Ok(None);
            }
            let operation = OrdinaryCodeOperation::CodeImageRead(OrdinaryCodeImageReadParams {
                project_id: read.owner.project_id.clone(), image: image.clone(), cursor: cursor.take(),
            });
            let response = self.call(operation, deadline, None)?;
            if cancelled.load(Ordering::Acquire) {
                return Ok(None);
            }
            if self.last_revision != initial_revision {
                return Err(HostError::Stale);
            }
            if response.error.is_some() {
                return Err(HostError::Rejected);
            }
            let Some(OrdinaryCodeResult::CodeImageRead(OrdinaryCodeData::Inline(part))) = response.result else {
                return Err(HostError::UnknownOutcome);
            };
            if part.offset != bytes.len() as u64 || hash.as_ref().is_some_and(|previous| previous != &part.hash) {
                return Err(HostError::UnknownOutcome);
            }
            hash = Some(part.hash);
            let encoded = &part.base64;
            // Bound allocation before decoding an untrusted response.
            if encoded.len() > CHUNK.div_ceil(3) * 4 {
                return Err(HostError::UnknownOutcome);
            }
            let chunk = STANDARD
                .decode(encoded)
                .map_err(|_| HostError::UnknownOutcome)?;
            if chunk.is_empty()
                || chunk.len() > CHUNK
                || bytes.len() + chunk.len() > expected_bytes as usize
                || STANDARD.encode(&chunk) != *encoded
            {
                return Err(HostError::UnknownOutcome);
            }
            bytes.extend_from_slice(&chunk);
            cursor = part.next_cursor;
            if cursor.is_none() != (bytes.len() == expected_bytes as usize) {
                return Err(HostError::UnknownOutcome);
            }
        }
        if format!("{:x}", Sha256::digest(&bytes)) != expected_id.as_str() {
            return Err(HostError::UnknownOutcome);
        }
        let Some(mut raster) = decode_draft_raster(&bytes, expected_mime) else {
            return Err(HostError::UnknownOutcome);
        };
        if cancelled.load(Ordering::Acquire) {
            return Ok(None);
        }
        if read.source.is_none() && (raster.width() > 1280 || raster.height() > 720) {
            raster = raster.thumbnail(1280, 720);
        }
        let mut pixels = raster.into_rgba8();
        for pixel in pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        Ok(Some(Arc::new(gpui_kit::RenderImage::new(vec![
            image::Frame::new(pixels),
        ]))))
    }
}

// The picker and saved preview accept the same static images and decode limits.
// Orientation changes the rendered bitmap only; the imported source stays exact.
pub(super) use musebench_platform::image_media::decode_raster as decode_draft_raster;

#[cfg(test)]
mod draft_image_identity_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn draft_image_allocation_rejects_invalid_identity_and_size() {
        let id = "a".repeat(64);
        assert!(valid_image_identity(&id, "image/png", 1));
        assert!(valid_image_identity(&id, "image/webp", MAX_IMAGE_BYTES as u64));
        assert!(!valid_image_identity(&id, "image/png", 0));
        assert!(!valid_image_identity(&id, "image/png", MAX_IMAGE_BYTES as u64 + 1));
        assert!(!valid_image_identity(&id, "image/png", u64::MAX));
        assert!(!valid_image_identity(&"A".repeat(64), "image/png", 1));
        assert!(!valid_image_identity(&id[..63], "image/png", 1));
        assert!(!valid_image_identity(&id, "image/svg+xml", 1));
    }
}
