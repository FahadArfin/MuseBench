use super::*;
use crate::{
    code_platform::{inspect_file, CodeAssetKind},
    native_file_io::CHUNK_BYTES,
    platform_runtime::FileGrantCapability,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use musebench_platform::services::FilePurpose;
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read};

fn read_image_bytes(
    reader: &mut impl Read,
    known_length: u64,
    limit: u64,
) -> std::io::Result<Option<Zeroizing<Vec<u8>>>> {
    if known_length == 0 || known_length > limit {
        return Ok(None);
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(known_length as usize));
    reader.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit || bytes.len() as u64 != known_length {
        return Ok(None);
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod bounded_image_tests {
    use super::read_image_bytes;
    use std::io::Cursor;

    #[::core::prelude::v1::test]
    fn image_read_rejects_growth_and_oversize_at_the_boundary() {
        assert!(read_image_bytes(&mut Cursor::new(vec![1; 4]), 4, 4).unwrap().is_some());
        assert!(read_image_bytes(&mut Cursor::new(vec![1; 5]), 4, 4).unwrap().is_none());
        assert!(read_image_bytes(&mut Cursor::new(vec![1; 5]), 5, 4).unwrap().is_none());
        assert!(read_image_bytes(&mut Cursor::new(vec![1; 3]), 4, 4).unwrap().is_none());
        assert!(read_image_bytes(&mut Cursor::new(Vec::<u8>::new()), 0, 4).unwrap().is_none());
    }
}
pub(crate) enum DraftImageAttachOutcome {
    Attached,
    Rejected(&'static str),
}

pub(crate) struct DraftImageAttachTicket(Receiver<Result<DraftImageAttachOutcome, HostError>>);

impl DraftImageAttachTicket {
    pub(crate) fn poll(&self) -> Option<Result<DraftImageAttachOutcome, HostError>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}

impl OrdinaryCodeActor {
    pub(crate) fn annotate_draft_image(
        &self, binding: DraftFileBinding, index: usize, image_id: String, name:String,
        width: u32, height: u32, pixels: Vec<u8>,
        marks: Vec<musebench_core::code_protocol::CodeDraftSaveParamsImagesItemAnnotationMarksItem>,
    ) -> Result<DraftImageAttachTicket, HostError> {
        let (reply,rx)=mpsc::sync_channel(1);
        self.tx.try_send(Command::AnnotateDraftImage(binding,index,image_id,name,width,height,pixels,marks,reply)).map_err(|_|HostError::Rejected)?;
        Ok(DraftImageAttachTicket(rx))
    }
    pub(crate) fn attach_draft_image(
        &self,
        binding: DraftFileBinding,
        file: File,
        grant: FileGrantCapability,
    ) -> Result<DraftImageAttachTicket, HostError> {
        if grant.purpose() != FilePurpose::CodeImage || !grant.is_current() {
            return Err(HostError::Rejected);
        }
        let (reply, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::AttachDraftImage(binding, file, grant, reply))
            .map_err(|_| HostError::Rejected)?;
        Ok(DraftImageAttachTicket(rx))
    }
}

enum Reply {
    Begun(String),
    Chunk(u64),
    Attached,
    Cancelled,
    Rejected(&'static str),
}

fn decode_reply(result: &Value) -> Result<Reply, HostError> {
    let fields = result.as_object().ok_or(HostError::UnknownOutcome)?.len();
    match (result["outcome"].as_str(), fields) {
        (Some("begun"), 2) => result["transferId"]
            .as_str()
            .filter(|id| id.len() == 36 && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
            .map(|id| Reply::Begun(id.to_owned()))
            .ok_or(HostError::UnknownOutcome),
        (Some("chunk"), 2) => result["offset"]
            .as_u64()
            .map(Reply::Chunk)
            .ok_or(HostError::UnknownOutcome),
        (Some("applied"), 1) => Ok(Reply::Attached),
        (Some("cancelled"), 1) => Ok(Reply::Cancelled),
        (Some("rejected"), 2) => {
            let message = match result["code"].as_str() {
                Some("invalid") => "Choose a valid PNG, JPEG or WebP image.",
                Some("capacity") => "This draft already has the maximum of four images.",
                Some("duplicate") => "That image is already attached.",
                Some("stale") => "The selected draft changed. Choose the image again.",
                Some("unavailable") => "The image attachment is unavailable.",
                _ => return Err(HostError::UnknownOutcome),
            };
            Ok(Reply::Rejected(message))
        }
        _ => Err(HostError::UnknownOutcome),
    }
}

impl Lane {
    pub(super) fn annotate_draft_image(
        &mut self,binding:DraftFileBinding,index:usize,image_id:String,_name:String,
        width:u32,height:u32,pixels:Vec<u8>,
        marks:Vec<musebench_core::code_protocol::CodeDraftSaveParamsImagesItemAnnotationMarksItem>,deadline:Instant,
    )->Result<DraftImageAttachOutcome,HostError>{
        if width==0||height==0||index>=4{return Ok(DraftImageAttachOutcome::Rejected("Image dimensions are unavailable."));}
        let pixels=Zeroizing::new(pixels);
        let png=Zeroizing::new(match crate::code_platform::annotation_raster::composite_png(width,height,&pixels,&marks){Ok(value) if value.len()<=8*1024*1024=>value,_=>return Ok(DraftImageAttachOutcome::Rejected("The image or annotations exceed the supported limits."))});
        let sha256=format!("{:x}",Sha256::digest(png.as_slice()));
        let id=match self.image_upload(json!({"phase":"beginAnnotation","owner":binding.owner,"selection":binding.selection,"draftRevision":binding.revision.0.to_string(),"name":"annotated.png","bytes":png.len(),"sha256":sha256,"index":index,"imageId":image_id,"marks":marks}),deadline)?{Reply::Begun(id)=>id,Reply::Rejected(message)=>return Ok(DraftImageAttachOutcome::Rejected(message)),_=>return Err(HostError::UnknownOutcome)};
        let result=(||{let mut offset=0;for chunk in png.chunks(CHUNK_BYTES){match self.image_upload(json!({"phase":"chunk","transferId":id,"offset":offset,"data":STANDARD.encode(chunk)}),deadline)?{Reply::Chunk(next) if next==offset+chunk.len() as u64=>offset=next,Reply::Rejected(message)=>return Ok(DraftImageAttachOutcome::Rejected(message)),_=>return Err(HostError::UnknownOutcome)}}match self.image_upload(json!({"phase":"attach","transferId":id}),deadline)?{Reply::Attached=>Ok(DraftImageAttachOutcome::Attached),Reply::Rejected(message)=>Ok(DraftImageAttachOutcome::Rejected(message)),_=>Err(HostError::UnknownOutcome)}})();
        if matches!(result,Ok(DraftImageAttachOutcome::Rejected(_))){match self.image_upload(json!({"phase":"cancel","transferId":id}),deadline)?{Reply::Cancelled|Reply::Rejected("The selected draft changed. Choose the image again.")=>{},_=>return Err(HostError::UnknownOutcome)}}
        result
    }
    fn image_upload(&mut self, params: Value, deadline: Instant) -> Result<Reply, HostError> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let request_id = format!("draft-image-upload-{}", self.sequence);
        let frame = Zeroizing::new(encode_frame(&json!({
            "protocol":1, "kind":"ordinary-draft-image-upload", "generation":self.generation,
            "requestId":request_id, "params":params
        }))?);
        self.diagnostic.stage = "draft-image-upload.write";
        self.worker
            .write_frame(&frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let raw = self.receive(deadline)?;
        if raw["protocol"] != 1
            || raw["kind"] != "ordinary-draft-image-upload-response"
            || raw["method"] != "code.draft.image.attach"
            || raw["generation"] != self.generation
            || raw["requestId"] != request_id
            || raw.as_object().is_none_or(|object| object.len() != 6)
        {
            return Err(HostError::UnknownOutcome);
        }
        decode_reply(&raw["result"])
    }

    pub(super) fn import_draft_image(
        &mut self,
        binding: DraftFileBinding,
        mut file: File,
        grant: FileGrantCapability,
        deadline: Instant,
    ) -> Result<DraftImageAttachOutcome, HostError> {
        let valid = || grant.purpose() == FilePurpose::CodeImage && grant.is_current();
        if !valid() {
            return Ok(DraftImageAttachOutcome::Rejected(
                "The selected image grant expired.",
            ));
        }
        let limit = CodeAssetKind::Image.max_bytes();
        let Ok(name) = inspect_file(&mut file, CodeAssetKind::Image) else {
            return Ok(DraftImageAttachOutcome::Rejected(
                "Choose a PNG, JPEG or WebP image up to 8 MB.",
            ));
        };
        let mime = match name
            .rsplit('.')
            .next()
            .map(str::to_ascii_lowercase)
            .as_deref()
        {
            Some("png") => "image/png",
            Some("jpg" | "jpeg") => "image/jpeg",
            Some("webp") => "image/webp",
            _ => return Err(HostError::Rejected),
        };
        let known_length = file.metadata().map_err(|_| HostError::Rejected)?.len();
        let Some(bytes) = read_image_bytes(&mut file, known_length, limit)
            .map_err(|_| HostError::Rejected)? else {
            return Ok(DraftImageAttachOutcome::Rejected(
                "The selected image is invalid, changed, or exceeds the image limits.",
            ));
        };
        drop(file);
        if !valid() || draft_image::decode_draft_raster(&bytes, mime).is_none() {
            return Ok(DraftImageAttachOutcome::Rejected(
                "The selected image is invalid, changed, or exceeds the image limits.",
            ));
        }
        if !valid() {
            return Ok(DraftImageAttachOutcome::Rejected(
                "The selected image grant expired.",
            ));
        }
        let sha256 = format!("{:x}", Sha256::digest(bytes.as_slice()));
        let id = match self.image_upload(json!({
            "phase":"begin", "owner":binding.owner,"selection":binding.selection,
            "draftRevision":binding.revision.0.to_string(),"name":name,"bytes":bytes.len(),"sha256":sha256
        }), deadline)? {
            Reply::Begun(id) => id,
            Reply::Rejected(message) => return Ok(DraftImageAttachOutcome::Rejected(message)),
            _ => return Err(HostError::UnknownOutcome),
        };

        let result = (|| {
            let mut offset = 0;
            for chunk in bytes.chunks(CHUNK_BYTES) {
                if !valid() {
                    return Ok(DraftImageAttachOutcome::Rejected(
                        "The selected draft changed. Choose the image again.",
                    ));
                }
                match self.image_upload(json!({
                    "phase":"chunk","transferId":id,"offset":offset,"data":STANDARD.encode(chunk)
                }), deadline)? {
                    Reply::Chunk(next) if next == offset + chunk.len() as u64 => offset = next,
                    Reply::Rejected(message) => return Ok(DraftImageAttachOutcome::Rejected(message)),
                    _ => return Err(HostError::UnknownOutcome),
                }
            }
            if !valid() {
                return Ok(DraftImageAttachOutcome::Rejected(
                    "The selected draft changed. Choose the image again.",
                ));
            }
            let import = OrdinaryCodeOperation::CodeImageImport(OrdinaryCodeImageImportParams {
                owner: OrdinaryCodeImageImportParamsOwner {
                    project_id: binding.owner.project_id.clone(), task_id: binding.owner.task_id.clone(),
                },
                asset_capability: id.clone(), name: name.clone(),
            });
            let response = self.call(import, deadline, None)?;
            let Some(OrdinaryCodeResult::CodeImageImport(receipt)) = response.result else {
                return Ok(DraftImageAttachOutcome::Rejected("The selected image import is unavailable."));
            };
            if !matches!(receipt.outcome, OrdinaryCodeOutcome::Applied) {
                return Ok(DraftImageAttachOutcome::Rejected("The selected image could not be imported."));
            }
            let Some(OrdinaryCodeData::Inline(image)) = receipt.value else {return Err(HostError::UnknownOutcome);};
            if image.id != sha256 || image.bytes != bytes.len() as u64 || image.mime != mime || image.annotation.is_some() {
                return Err(HostError::UnknownOutcome);
            }
            if !valid() {
                return Ok(DraftImageAttachOutcome::Rejected("The selected image grant expired."));
            }
            match self.image_upload(json!({"phase":"attach","transferId":id}), deadline)? {
                Reply::Attached => Ok(DraftImageAttachOutcome::Attached),
                Reply::Rejected(message) => Ok(DraftImageAttachOutcome::Rejected(message)),
                _ => Err(HostError::UnknownOutcome),
            }
        })();
        if matches!(result, Ok(DraftImageAttachOutcome::Rejected(_))) {
            match self.image_upload(json!({"phase":"cancel","transferId":id}), deadline)? {
                // A known server rejection may have already retired this exact upload.
                Reply::Cancelled
                | Reply::Rejected("The selected draft changed. Choose the image again.") => {}
                _ => return Err(HostError::UnknownOutcome),
            }
        }
        result
    }
}
