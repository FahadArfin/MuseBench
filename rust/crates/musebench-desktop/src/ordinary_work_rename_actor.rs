//! The original Work journal stages each file. Only this outstanding selected
//! rename can ask the native owner to publish its five fixed siblings.
use super::*;
use musebench_core::protocol::Revision;
use musebench_platform::ordinary_profile::{OrdinaryWorkWriteLease, WorkPublicationPhase};

#[derive(Clone, Debug, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
pub struct WorkCreateResult { pub status:String, pub item_id:String, pub kind:String, pub title:String, pub document_revision:u64, pub library_revision:String }

pub struct CreateRequest { kind:Option<String>, title:Option<String>, template_id:Option<String>, template_revision:Option<String>, review_token:Option<String> }
pub struct WorkCreateTicket(Receiver<Result<WorkCreateResult,HostError>>);
impl WorkCreateTicket { pub fn poll(&self)->Option<Result<WorkCreateResult,HostError>>{match self.0.try_recv(){Ok(result)=>Some(result),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))}} }

impl OrdinaryCodeActor {
    pub fn work_create(&self,kind:String,title:String,template_id:Option<String>,template_revision:Option<String>)->Result<WorkCreateTicket,HostError>{
        if !matches!(kind.as_str(),"document"|"slides"|"motion"|"video"|"design"|"image")||title.is_empty()||title.trim()!=title||title.encode_utf16().count()>240||title.chars().any(|c|c<' ')||template_id.is_some()!=template_revision.is_some()||template_id.as_ref().is_some_and(|id|id.is_empty()||id.len()>200)||template_revision.as_ref().is_some_and(|rev|rev.len()!=64||!rev.bytes().all(|b|b.is_ascii_hexdigit())){return Err(HostError::Rejected);}
        let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::WorkCreate(CreateRequest{kind:Some(kind),title:Some(title),template_id,template_revision,review_token:None},tx)).map_err(|_|HostError::Rejected)?;Ok(WorkCreateTicket(rx))
    }
}

pub(super) struct RenameRequest {
    item: String,
    library: Revision,
    previous: u64,
    title: String,
    edit: Option<ParagraphEdit>,
}

struct ParagraphEdit {
    block_id: String,
    original: String,
    text: String,
}

pub struct WorkRenameTicket(Receiver<Result<(), HostError>>);
impl WorkRenameTicket {
    pub fn poll(&self) -> Option<Result<(), HostError>> {
        match self.0.try_recv() {
            Ok(result) => Some(result),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}

impl OrdinaryCodeActor {
    pub fn work_rename(
        &self,
        item: String,
        library: Revision,
        previous: u64,
        title: String,
    ) -> Result<WorkRenameTicket, HostError> {
        if title.is_empty()
            || title.trim() != title
            || title.encode_utf16().count() > 240
            || title.chars().any(|c| c < ' ')
        {
            return Err(HostError::Rejected);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let request = RenameRequest {
            item,
            library,
            previous,
            title,
            edit: None,
        };
        self.tx
            .try_send(Command::WorkRename(request, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(WorkRenameTicket(rx))
    }
    pub fn work_edit_paragraph(
        &self,
        item: String,
        library: Revision,
        previous: u64,
        block_id: String,
        original: String,
        text: String,
    ) -> Result<WorkRenameTicket, HostError> {
        if !musebench_core::protocol::valid_identifier(&block_id)
            || original.len() > 4000
            || text.len() > 4000
            || original.chars().any(|c| c.is_control())
            || text.chars().any(|c| c.is_control())
        {
            return Err(HostError::Rejected);
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let request = RenameRequest {
            item,
            library,
            previous,
            title: String::new(),
            edit: Some(ParagraphEdit {
                block_id,
                original,
                text,
            }),
        };
        self.tx
            .try_send(Command::WorkRename(request, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(WorkRenameTicket(rx))
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct StagedFile {
    phase: String,
    item_id: String,
    expected_revision: u64,
    revision: u64,
    temp_leaf: String,
    destination_leaf: String,
    bytes: u64,
    sha256: String,
}

const PHASES: [(&str, WorkPublicationPhase); 5] = [
    ("snapshot", WorkPublicationPhase::Snapshot),
    ("backup", WorkPublicationPhase::Backup),
    ("pointer", WorkPublicationPhase::Pointer),
    ("mirror", WorkPublicationPhase::Mirror),
    ("manifest", WorkPublicationPhase::Manifest),
];

fn decode_digest(value: &str) -> Result<[u8; 32], HostError> {
    if value.len() != 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(HostError::UnknownOutcome);
    }
    let mut result = [0; 32];
    for (index, byte) in result.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&value[index * 2..index * 2 + 2], 16)
            .map_err(|_| HostError::UnknownOutcome)?;
    }
    Ok(result)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ParagraphStage {
    item_id: String,
    expected_revision: u64,
    revision: u64,
    updated_at: String,
    source_sha256: String,
    source_bytes: u64,
    temp_leaf: String,
}

struct ParagraphReceipt {
    revision: u64,
    bytes: u64,
    sha256: String,
    temp_leaf: String,
}

impl ParagraphStage {
    fn author(self, request: &RenameRequest, lease: &OrdinaryWorkWriteLease) -> Result<Option<ParagraphReceipt>, HostError> {
        let edit = request.edit.as_ref().ok_or(HostError::UnknownOutcome)?;
        if self.item_id != request.item || self.expected_revision != request.previous
            || self.revision <= request.previous || self.updated_at.len() > 40 {
            return Err(HostError::UnknownOutcome);
        }
        let change = musebench_core::work::document_edit::ParagraphChange {
            block_id: &edit.block_id,
            original: &edit.original,
            text: &edit.text,
        };
        let stage = lease.stage_paragraph(request.previous, self.revision, &self.updated_at,
            decode_digest(&self.source_sha256)?, self.source_bytes, &self.temp_leaf, &change);
        Ok(stage.ok().map(|(bytes, digest)| ParagraphReceipt {
            revision: self.revision, bytes, sha256: digest.iter().map(|b|format!("{b:02x}")).collect(), temp_leaf: self.temp_leaf,
        }))
    }
}

impl StagedFile {
    pub(super) fn publish(
        self,
        index: usize,
        item: &str,
        previous: u64,
        revision: Option<u64>,
        lease: &mut OrdinaryWorkWriteLease,
    ) -> Result<u64, HostError> {
        let &(name, phase) = PHASES.get(index).ok_or(HostError::UnknownOutcome)?;
        let destination = match phase {
            WorkPublicationPhase::Snapshot => format!("r{}-{}.json", self.revision, self.sha256),
            WorkPublicationPhase::Backup => "revisions.previous.json".into(),
            WorkPublicationPhase::Pointer => "revisions.json".into(),
            WorkPublicationPhase::Mirror => "work-document.json".into(),
            WorkPublicationPhase::Manifest => "manifest.json".into(),
        };
        if self.phase != name
            || self.destination_leaf != destination
            || self.item_id != item
            || self.expected_revision != previous
            || self.revision <= previous
            || revision.is_some_and(|expected| self.revision != expected)
        {
            return Err(HostError::UnknownOutcome);
        }
        let digest = decode_digest(&self.sha256)?;
        lease
            .publish_staged(phase, self.revision, &self.temp_leaf, self.bytes, digest)
            .map_err(|_| HostError::UnknownOutcome)?;
        Ok(self.revision)
    }

    fn publish_create(self,index:usize,lease:&mut OrdinaryWorkWriteLease)->Result<(String,u64),HostError>{
        const PHASES:[(&str,WorkPublicationPhase);4]=[("snapshot",WorkPublicationPhase::Snapshot),("pointer",WorkPublicationPhase::Pointer),("mirror",WorkPublicationPhase::Mirror),("manifest",WorkPublicationPhase::Manifest)];
        let &(name,phase)=PHASES.get(index).ok_or(HostError::UnknownOutcome)?;
        let destination=match phase{WorkPublicationPhase::Snapshot=>format!("r0-{}.json",self.sha256),WorkPublicationPhase::Pointer=>"revisions.json".into(),WorkPublicationPhase::Mirror=>"work-document.json".into(),WorkPublicationPhase::Manifest=>"manifest.json".into(),WorkPublicationPhase::Backup=>return Err(HostError::UnknownOutcome)};
        if self.phase!=name||self.destination_leaf!=destination||!musebench_core::protocol::valid_identifier(&self.item_id)||self.expected_revision!=0||self.revision!=0||self.bytes==0{return Err(HostError::UnknownOutcome);}
        let digest=decode_digest(&self.sha256)?;lease.publish_staged(phase,0,&self.temp_leaf,self.bytes,digest).map_err(|_|HostError::UnknownOutcome)?;
        Ok((self.item_id,0))
    }
}

impl Lane {
    pub(super) fn work_create_from_review(&mut self,review_token:String,deadline:Instant)->Result<WorkCreateResult,HostError>{
        if review_token.is_empty()||review_token.len()>200{return Err(HostError::Rejected);}
        self.create_work_document(CreateRequest{kind:None,title:None,template_id:None,template_revision:None,review_token:Some(review_token)},deadline)
    }
    pub(super) fn create_work_document(&mut self,request:CreateRequest,deadline:Instant)->Result<WorkCreateResult,HostError>{
        if self.late_work.is_some(){return Err(HostError::Rejected);}
        self.sequence=self.sequence.checked_add(1).ok_or(HostError::Rejected)?;
        let id=format!("ordinary-work-create-{}",self.sequence);
        let mut params=if let Some(review_token)=request.review_token.as_ref(){json!({"reviewToken":review_token})}else{json!({"kind":request.kind,"title":request.title})};
        if let Some(template_id)=request.template_id.as_ref(){params["templateId"]=json!(template_id);params["templateRevision"]=json!(request.template_revision.as_ref().ok_or(HostError::Rejected)?);}
        let frame=Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-work-create","generation":self.generation,"requestId":id,"params":params}))?);
        self.worker.write_frame(&frame,deadline).map_err(|_|HostError::UnknownOutcome)?;
        let mut lease:Option<OrdinaryWorkWriteLease>=None;let mut item_id=None;let mut count=0;
        loop{
            let raw=self.receive(deadline).map_err(|_|HostError::UnknownOutcome)?;
            if Instant::now()>=deadline||raw["protocol"]!=1||raw["generation"]!=self.generation||raw["requestId"]!=id{return Err(HostError::UnknownOutcome);}
            if raw["kind"]=="ordinary-work-publication"{
                let sequence=count+1;if raw.as_object().is_none_or(|o|o.len()!=6)||raw["sequence"].as_u64()!=Some(sequence as u64){return Err(HostError::UnknownOutcome);}
                let stage:StagedFile=serde_json::from_value(raw["params"].clone()).map_err(|_|HostError::UnknownOutcome)?;
                if let Some(expected)=item_id.as_ref(){if &stage.item_id!=expected{return Err(HostError::UnknownOutcome);}}else{
                    let acquired=self.worker.acquire_work_write(&stage.item_id).map_err(|_|HostError::Rejected)?;item_id=Some(stage.item_id.clone());lease=Some(acquired);
                }
                let lease=lease.as_mut().ok_or(HostError::UnknownOutcome)?;self.worker.verify_work_source(lease,item_id.as_deref().ok_or(HostError::UnknownOutcome)?).map_err(|_|HostError::UnknownOutcome)?;
                let published=stage.publish_create(count,lease);let reply=Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-work-publication-result","generation":self.generation,"requestId":id,"sequence":sequence,"applied":published.is_ok()})).map_err(|_|HostError::UnknownOutcome)?);
                self.worker.write_frame(&reply,deadline).map_err(|_|HostError::UnknownOutcome)?;published?;count+=1;continue;
            }
            if raw["kind"]!="ordinary-work-create-response"||raw.as_object().is_none_or(|o|o.len()!=5){return Err(HostError::UnknownOutcome);}
            if count==0&&raw.get("error")==Some(&json!({"code":"rejected"})){return Err(HostError::Rejected);}
            let result:WorkCreateResult=serde_json::from_value(raw.get("result").cloned().ok_or(HostError::UnknownOutcome)?).map_err(|_|HostError::UnknownOutcome)?;
            if count!=4||result.status!="created"||result.item_id!=item_id.ok_or(HostError::UnknownOutcome)?||result.document_revision!=0||request.kind.as_ref().is_some_and(|kind|kind!=&result.kind)||request.title.as_ref().is_some_and(|title|title!=&result.title)&&request.template_id.is_none()||result.library_revision.is_empty(){return Err(HostError::UnknownOutcome);}
            lease.take().ok_or(HostError::UnknownOutcome)?.finish_after_source_ack().map_err(|_|HostError::UnknownOutcome)?;return Ok(result);
        }
    }
}

impl Lane {
    pub(super) fn rename_work_document(
        &mut self,
        request: RenameRequest,
        deadline: Instant,
    ) -> Result<(), HostError> {
        if self.late_work.is_some() {
            return Err(HostError::Rejected);
        }
        self.sequence = self.sequence.checked_add(1).ok_or(HostError::Rejected)?;
        let id = format!("ordinary-work-rename-{}", self.sequence);
        let (kind, params) = if let Some(edit) = request.edit.as_ref() {
            (
                "ordinary-work-edit-paragraph",
                json!({"itemId":request.item,"libraryRevision":request.library,"documentRevision":request.previous,"blockId":edit.block_id,"originalText":edit.original,"text":edit.text}),
            )
        } else {
            (
                "ordinary-work-rename",
                json!({"itemId":request.item,"libraryRevision":request.library,"documentRevision":request.previous,"title":request.title}),
            )
        };
        let command = json!({"protocol":1,"kind":kind,"generation":self.generation,"requestId":id,"params":params});
        let frame = Zeroizing::new(encode_frame(&command)?);
        let mut lease = self
            .worker
            .acquire_work_write(&request.item)
            .map_err(|_| HostError::Rejected)?;
        // The source can only publish by asking this exact lease. A verified
        // preflight rejection before the first callback can release it cleanly.
        let result = self.drive_work_rename(&id, &request, &frame, &mut lease, deadline);
        match result {
            Ok(()) => lease
                .finish_after_source_ack()
                .map_err(|_| HostError::UnknownOutcome),
            Err(HostError::Rejected) => Err(HostError::Rejected),
            Err(_) => {
                lease.fence_unknown();
                Err(HostError::UnknownOutcome)
            }
        }
    }

    fn drive_work_rename(
        &mut self,
        id: &str,
        request: &RenameRequest,
        frame: &[u8],
        lease: &mut OrdinaryWorkWriteLease,
        deadline: Instant,
    ) -> Result<(), HostError> {
        self.worker
            .write_frame(frame, deadline)
            .map_err(|_| HostError::UnknownOutcome)?;
        let mut count = 0;
        let mut revision = None;
        let mut stage_requested = false;
        let mut authored: Option<ParagraphReceipt> = None;
        loop {
            let raw = self
                .receive(deadline)
                .map_err(|_| HostError::UnknownOutcome)?;
            if Instant::now() >= deadline
                || raw["protocol"] != 1
                || raw["generation"] != self.generation
                || raw["requestId"] != id
            {
                return Err(HostError::UnknownOutcome);
            }
            self.worker
                .verify_work_source(lease, &request.item)
                .map_err(|_| HostError::UnknownOutcome)?;
            if raw["kind"] == "ordinary-work-paragraph-stage" {
                if count != 0 || stage_requested || raw.as_object().is_none_or(|o| o.len()!=5) {
                    return Err(HostError::UnknownOutcome);
                }
                stage_requested = true;
                let stage: ParagraphStage = serde_json::from_value(raw["params"].clone()).map_err(|_| HostError::UnknownOutcome)?;
                authored = stage.author(request, lease)?;
                let value = authored.as_ref().map(|r| json!({"bytes":r.bytes,"sha256":r.sha256}));
                let response = Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-work-paragraph-stage-result",
                    "generation":self.generation,"requestId":id,"result":value}))?);
                self.worker.write_frame(&response,deadline).map_err(|_| HostError::UnknownOutcome)?;
                continue;
            }
            if raw["kind"] == "ordinary-work-publication" {
                let sequence = count + 1;
                if raw.as_object().is_none_or(|o| o.len() != 6)
                    || raw["sequence"].as_u64() != Some(sequence as u64)
                {
                    return Err(HostError::UnknownOutcome);
                }
                let stage: StagedFile = serde_json::from_value(raw["params"].clone())
                    .map_err(|_| HostError::UnknownOutcome)?;
                if stage_requested {
                    let expected = authored.as_ref().ok_or(HostError::UnknownOutcome)?;
                    if stage.revision != expected.revision || count == 0 && stage.temp_leaf != expected.temp_leaf
                        || matches!(count, 0 | 3) && (stage.bytes != expected.bytes || stage.sha256 != expected.sha256) {
                        return Err(HostError::UnknownOutcome);
                    }
                }
                let outcome =
                    stage.publish(count, &request.item, request.previous, revision, lease);
                let reply = Zeroizing::new(encode_frame(&json!({"protocol":1,"kind":"ordinary-work-publication-result",
                    "generation":self.generation,"requestId":id,"sequence":sequence,"applied":outcome.is_ok()})).map_err(|_| HostError::UnknownOutcome)?);
                self.worker
                    .write_frame(&reply, deadline)
                    .map_err(|_| HostError::UnknownOutcome)?;
                revision = Some(outcome?);
                count += 1;
                continue;
            }
            if raw["kind"]
                != if request.edit.is_some() {
                    "ordinary-work-edit-paragraph-response"
                } else {
                    "ordinary-work-rename-response"
                }
                || raw.as_object().is_none_or(|o| o.len() != 5)
            {
                return Err(HostError::UnknownOutcome);
            }
            if count == 0 && raw.get("error") == Some(&json!({"code":"rejected"})) {
                return Err(HostError::Rejected);
            }
            let expected = if let Some(edit) = request.edit.as_ref() {
                json!({"status":"confirmed","itemId":request.item,"libraryRevision":request.library,"previousRevision":request.previous,"documentRevision":revision,"blockId":edit.block_id,"text":edit.text})
            } else {
                json!({"status":"confirmed","itemId":request.item,"libraryRevision":request.library,"previousRevision":request.previous,"documentRevision":revision,"title":request.title})
            };
            return if count == PHASES.len() && raw["result"] == expected {
                Ok(())
            } else {
                Err(HostError::UnknownOutcome)
            };
        }
    }
}
