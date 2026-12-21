use super::*;
use musebench_platform::{ordinary_profile::OrdinarySitesStorage, process::ProcessError};
#[path = "ordinary_sites_native.rs"] mod native;
pub(crate) use native::LocalSitesActor;
#[path = "ordinary_sites_read.rs"]
mod sites_read;
#[path = "ordinary_sites_preview_native.rs"]
mod preview_native;
#[path = "ordinary_sites_bundle.rs"]
mod sites_bundle;
#[path = "ordinary_sites_hosting_bundle.rs"]
mod hosting_bundle;
#[path = "ordinary_sites_library.rs"]
mod sites_library;
pub(crate) use sites_library::initial_list as profile_site_list;
#[path = "ordinary_sites_edit.rs"]
mod sites_edit;
#[path = "ordinary_sites_template.rs"]
mod sites_template;
pub(super) use sites_read::SitesReadBinding;
pub(crate) use sites_edit::valid_metadata;

pub struct SitesTicket(Receiver<Result<Value, HostError>>);
impl SitesTicket {
    pub fn poll(&self) -> Option<Result<Value, HostError>> {
        match self.0.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err(HostError::UnknownOutcome)),
        }
    }
}
#[cfg(not(feature = "standalone"))]
impl OrdinaryCodeActor {
    /// Runs manifest and resource transfer on the owned source lane. The caller
    /// must keep selection and edit state unchanged until the result is used.
    pub fn sites_preview_prepare(&self, item: String, revision: String, draft_hash: String) -> Result<SitesPreviewTicket, HostError> {
        if item.len()!=36 || !item.bytes().all(|c|c.is_ascii_hexdigit()||c==b'-') || hash(&Value::String(revision.clone())).is_err() || hash(&Value::String(draft_hash.clone())).is_err() { return Err(HostError::Rejected); }
        let (tx,rx)=mpsc::sync_channel(1);self.tx.try_send(Command::SitesPreview(item,revision,draft_hash,tx)).map_err(|_|HostError::Rejected)?;Ok(SitesPreviewTicket(rx))
    }
    pub fn sites_request(&self, params: Value) -> Result<SitesTicket, HostError> {
        validate_request(&params)?;
        let (tx, rx) = mpsc::sync_channel(1);
        self.tx
            .try_send(Command::Sites(params, tx))
            .map_err(|_| HostError::Rejected)?;
        Ok(SitesTicket(rx))
    }
}
fn validate_request(params: &Value) -> Result<(),HostError> {
    let max_params = if params["operation"] == "save" { 144 * 1024 } else { 128 * 1024 };
    if !matches!(
        params.get("operation").and_then(Value::as_str),
        Some("list" | "open" | "files" | "openFile" | "create" | "save" | "updateMetadata" | "versions" | "saveVersion" | "versionRead" | "previewOpen" | "previewManifest" | "previewChunk" | "previewRevoke")
    ) || serde_json::to_vec(&params)
        .map_err(|_| HostError::Rejected)?
        .len()
        > max_params
    {
        return Err(HostError::Rejected);
    }
    Ok(())
}
fn exact(v: &Value, keys: &[&str]) -> bool {
    v.as_object()
        .is_some_and(|o| o.len() == keys.len() && keys.iter().all(|k| o.contains_key(*k)))
}
fn hash(v: &Value) -> Result<[u8; 32], HostError> {
    let s = v.as_str().ok_or(HostError::UnknownOutcome)?;
    if s.len() != 64
        || !s
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(HostError::UnknownOutcome);
    }
    let mut out = [0; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).map_err(|_| HostError::UnknownOutcome)?;
    }
    Ok(out)
}
#[cfg(not(feature = "standalone"))]
impl Lane {
    pub(super) fn sites(&mut self, params: Value, deadline: Instant) -> Result<Value, HostError> {
        if self.late_work.is_some() {
            return Err(HostError::Rejected);
        }
        let mut native = native::NativeSites { storage: &mut self.worker, sites_read: &mut self.sites_read };
        if let Some(result) = native.try_request(&params, deadline)? {
            return Ok(result);
        }
        if Instant::now() >= deadline {
            return Err(HostError::Rejected);
        }
        if params["operation"] == "openFile" && self.sites_read.replaced_page(&params) {
            return Err(HostError::Rejected);
        }
        if self.sites_read.pending_review().is_some() {
            let library = self.worker.sites_library().map_err(|_| HostError::Rejected)?;
            if !self.sites_read.matches_revision(library.as_deref()) {
                self.sites_read.stale();
                return Err(HostError::Stale);
            }
        }
        let result = self.sites_source_request(&params, deadline);
        self.sites_read.source_result(&params, &result);
        result
    }

    fn sites_source_request(&mut self, params: &Value, deadline: Instant) -> Result<Value, HostError> {
        let version_save = params["operation"] == "saveVersion" || params["operation"] == "updateMetadata";
        let mutation = matches!(
            params["operation"].as_str(),
            Some("create" | "save" | "saveVersion" | "updateMetadata")
        );
        let target = if params["operation"] == "save" || version_save {
            Some(params["id"].as_str().ok_or(HostError::Rejected)?.to_owned())
        } else {
            None
        };
        let revision = if mutation {
            if params["revision"].is_null() {
                None
            } else {
                Some(hash(&params["revision"]).map_err(|_| HostError::Rejected)?)
            }
        } else {
            None
        };
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or(HostError::UnknownOutcome)?;
        let id = format!("ordinary-sites-{}", self.sequence);
        let mut request = json!({"protocol":1,"kind":"ordinary-sites-request","generation":self.generation,"requestId":id,"params":params});
        if let Some(review) = self.sites_read.pending_review() { request["nativeReview"] = review.clone(); }
        let frame = Zeroizing::new(encode_frame(&request)?);
        if self.worker.write_frame(&frame, deadline).is_err() {
            if mutation {
                self.worker.sites_fence_unknown();
            }
            return Err(HostError::UnknownOutcome);
        }
        let mut sequence = 0u64;
        let mut published_item: Option<String> = None;
        let mut published_hash: Option<String> = None;
        let mut published_revision: Option<String> = None;
        let result = (|| loop {
            let mut value = self.receive(deadline)?;
            match value["kind"].as_str() {
                Some("ordinary-sites-publication") => {
                    sequence += 1;
                    if !mutation
                        || sequence > if version_save { 1 } else { 2 }
                        || !exact(
                            &value,
                            &[
                                "protocol",
                                "kind",
                                "generation",
                                "requestId",
                                "sequence",
                                "params",
                            ],
                        )
                        || value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != id
                        || value["sequence"] != sequence
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    let p = &value["params"];
                    if !exact(
                        p,
                        &[
                            "phase",
                            "tempLeaf",
                            "destinationLeaf",
                            "bytes",
                            "sha256",
                            "expectedSha256",
                        ],
                    ) || p["phase"]
                        != if version_save || sequence == 2 {
                            "library"
                        } else {
                            "bundle"
                        }
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    let phase = p["phase"].as_str().ok_or(HostError::UnknownOutcome)?;
                    let temp = p["tempLeaf"].as_str().ok_or(HostError::UnknownOutcome)?;
                    let dest = p["destinationLeaf"]
                        .as_str()
                        .ok_or(HostError::UnknownOutcome)?;
                    let bytes = p["bytes"].as_u64().ok_or(HostError::UnknownOutcome)?;
                    let expected = if p["expectedSha256"].is_null() {
                        None
                    } else {
                        Some(hash(&p["expectedSha256"])?)
                    };
                    if sequence == 1 && !version_save {
                        if !dest.is_ascii() || dest.len() != 106 {
                            return Err(HostError::UnknownOutcome);
                        }
                        let bundle_item = dest[..36].to_owned();
                        if target.as_ref().is_some_and(|id| id != &bundle_item) {
                            return Err(HostError::UnknownOutcome);
                        }
                        published_item = Some(bundle_item);
                        published_hash = Some(dest[37..101].to_owned());
                    } else {
                        if expected != revision {
                            return Err(HostError::UnknownOutcome);
                        }
                        published_revision = p["sha256"].as_str().map(str::to_owned);
                    }
                    let applied = match self.worker.sites_publish(
                        phase,
                        temp,
                        dest,
                        bytes,
                        expected,
                        hash(&p["sha256"])?,
                    ) {
                        Ok(()) => true,
                        Err(
                            musebench_platform::ordinary_profile::SitesPublicationError::Rejected,
                        ) => false,
                        Err(_) => return Err(HostError::UnknownOutcome),
                    };
                    let response = Zeroizing::new(encode_frame(
                        &json!({"protocol":1,"kind":"ordinary-sites-publication-result","generation":self.generation,"requestId":id,"sequence":sequence,"applied":applied}),
                    )?);
                    self.worker
                        .write_frame(&response, deadline)
                        .map_err(|_| HostError::UnknownOutcome)?;
                }
                Some("ordinary-sites-response") => {
                    if value["protocol"] != 1
                        || value["generation"] != self.generation
                        || value["requestId"] != id
                    {
                        return Err(HostError::UnknownOutcome);
                    }
                    if exact(
                        &value,
                        &["protocol", "kind", "generation", "requestId", "result"],
                    ) {
                        if mutation
                            && (sequence != if version_save { 1 } else { 2 }
                                || value["result"]["item"]["id"].as_str()
                                    != if version_save {
                                        target.as_deref()
                                    } else {
                                        published_item.as_deref()
                                    }
                                || value["result"]["item"]["draftHash"].as_str()
                                    != if version_save {
                                        params["draftHash"].as_str()
                                    } else {
                                        published_hash.as_deref()
                                    }
                                || value["result"]["revision"].as_str()
                                    != published_revision.as_deref())
                        {
                            return Err(HostError::UnknownOutcome);
                        }
                        return Ok(value["result"].take());
                    }
                    if exact(
                        &value,
                        &["protocol", "kind", "generation", "requestId", "error"],
                    ) && exact(&value["error"], &["code"])
                    {
                        return match value["error"]["code"].as_str() {
                            Some("rejected" | "unavailable") if sequence == 0 => {
                                Err(HostError::Rejected)
                            }
                            Some("stale") if sequence == 0 => Err(HostError::Stale),
                            _ => Err(HostError::UnknownOutcome),
                        };
                    }
                    return Err(HostError::UnknownOutcome);
                }
                _ => return Err(HostError::UnknownOutcome),
            }
        })();
        if mutation && matches!(result, Err(HostError::UnknownOutcome)) {
            self.worker.sites_fence_unknown();
        }
        result
    }
}

/// Collects only source-issued preview pages, then verifies each bounded chunk
/// through the same manifest/hash checker used by the retained Sites view.
/// Dropping this value does not authorize a WebView or replace source revoke.
#[cfg(not(feature = "standalone"))]
struct OrdinarySitesPreviewTransfer {
    item: String,
    revision: String,
    draft_hash: String,
    manifest: Option<musebench_core::retained_services_protocol::PreviewBundle>,
    transfer: Option<crate::retained_site_preview::PreviewTransfer>,
    transfer_id: String,
    complete: bool,
}
#[cfg(not(feature = "standalone"))]
impl OrdinarySitesPreviewTransfer {
    pub fn new(item: String, revision: String, draft_hash: String, value: Value) -> Result<Self, HostError> {
        if item.len()!=36 || !item.bytes().all(|c|c.is_ascii_hexdigit()||c==b'-') || hash(&Value::String(revision.clone())).is_err() || hash(&Value::String(draft_hash.clone())).is_err() { return Err(HostError::Rejected); }
        let manifest: musebench_core::retained_services_protocol::PreviewBundle=serde_json::from_value(value).map_err(|_|HostError::UnknownOutcome)?;
        if manifest.offset!=0 || manifest.resources.is_empty() || manifest.resources.len()>4 || manifest.total_resources<manifest.resources.len() || manifest.total_resources>200 || manifest.hash!=draft_hash || manifest.id.len()!=36 { return Err(HostError::UnknownOutcome); }
        let transfer_id=manifest.id.clone();let mut out=Self{item,revision,draft_hash,manifest:Some(manifest),transfer:None,transfer_id,complete:false};out.begin_if_ready()?;Ok(out)
    }
    fn begin_if_ready(&mut self)->Result<(),HostError>{
        if self.manifest.as_ref().is_some_and(|m|m.resources.len()==m.total_resources) {
            let manifest=self.manifest.take().ok_or(HostError::UnknownOutcome)?;
            let context=musebench_core::retained_services_protocol::RetainedContext{scope_id:"ordinary-sites-preview".into(),generation:"ordinary-sites".into(),revision:0,selection:Some(self.item.clone())};
            self.transfer=Some(crate::retained_site_preview::PreviewTransfer::new(context,manifest).map_err(|_|HostError::UnknownOutcome)?);
        }
        Ok(())
    }
    pub fn next_request(&self)->Result<Value,HostError>{
        if self.complete { return Err(HostError::Rejected); }
        if let Some(manifest)=self.manifest.as_ref(){return Ok(json!({"operation":"previewManifest","id":self.item,"revision":self.revision,"draftHash":self.draft_hash,"transferId":self.transfer_id,"index":manifest.resources.len()}));}
        let next=self.transfer.as_ref().ok_or(HostError::UnknownOutcome)?.next();
        let musebench_core::retained_services_protocol::RetainedRequest::PreviewChunk{index,offset,..}=next else {return Err(HostError::UnknownOutcome)};
        Ok(json!({"operation":"previewChunk","id":self.item,"revision":self.revision,"draftHash":self.draft_hash,"transferId":self.transfer_id,"index":index,"offset":offset}))
    }
    pub fn revoke_request(&self)->Value {json!({"operation":"previewRevoke","id":self.item,"revision":self.revision,"draftHash":self.draft_hash,"transferId":self.transfer_id})}
    pub fn accept(&mut self,value:Value)->Result<bool,HostError>{
        if self.complete {return Err(HostError::Rejected)}
        if let Some(manifest)=self.manifest.as_mut(){
            let page:musebench_core::retained_services_protocol::PreviewBundle=serde_json::from_value(value).map_err(|_|HostError::UnknownOutcome)?;
            if page.id!=manifest.id||page.hash!=manifest.hash||page.url!=manifest.url||page.expires_at!=manifest.expires_at||page.total_resources!=manifest.total_resources||page.offset!=manifest.resources.len()||page.resources.is_empty()||page.resources.len()>4||page.offset+page.resources.len()>page.total_resources{return Err(HostError::UnknownOutcome)}
            manifest.resources.extend(page.resources);self.begin_if_ready()?;return Ok(false)
        }
        let chunk:musebench_core::retained_services_protocol::PreviewChunk=serde_json::from_value(value).map_err(|_|HostError::UnknownOutcome)?;
        self.complete=self.transfer.as_mut().ok_or(HostError::UnknownOutcome)?.accept(chunk).map_err(|_|HostError::UnknownOutcome)?;Ok(self.complete)
    }
    pub fn finish(mut self)->Result<musebench_core::retained_services_protocol::PreviewBundle,HostError>{if !self.complete{return Err(HostError::Rejected)}Ok(self.transfer.take().ok_or(HostError::UnknownOutcome)?.finish())}
}

/// A complete, sealed preview bound to the selected saved source identity.
pub struct PreparedSitesPreview { pub item: String, pub revision: String, pub draft_hash: String, pub spec: crate::retained_site_preview::PreviewSpec }
type SitesHostingBundle = (
    std::collections::BTreeMap<String, Vec<u8>>,
    musebench_platform::process::OrdinarySitesPreviewResources,
);
pub(crate) struct SitesHostingBundleTicket(Receiver<Result<SitesHostingBundle, HostError>>);
impl SitesHostingBundleTicket {
    pub(crate) fn poll(&self)->Option<Result<SitesHostingBundle, HostError>> {
        match self.0.try_recv() {
            Ok(result)=>Some(result),
            Err(mpsc::TryRecvError::Empty)=>None,
            Err(_)=>Some(Err(HostError::UnknownOutcome)),
        }
    }
}
pub struct SitesPreviewTicket(Receiver<Result<PreparedSitesPreview, HostError>>);
impl SitesPreviewTicket { pub fn poll(&self)->Option<Result<PreparedSitesPreview,HostError>> { match self.0.try_recv(){Ok(v)=>Some(v),Err(mpsc::TryRecvError::Empty)=>None,Err(_)=>Some(Err(HostError::UnknownOutcome))} } }
#[cfg(not(feature = "standalone"))]
fn preview_failure_after_cleanup(error: HostError, cleanup: Option<Result<Value, HostError>>) -> HostError {
    if matches!(cleanup, Some(Ok(value)) if value == json!({"revoked":true})) {
        error
    } else {
        HostError::UnknownOutcome
    }
}
#[cfg(not(feature = "standalone"))]
impl Lane {
    pub(super) fn sites_preview_prepare(&mut self,item:String,revision:String,draft_hash:String,deadline:Instant)->Result<PreparedSitesPreview,HostError>{
        if self.sites_read.owns_local_writes() && self.sites_read.pending_review().is_some_and(|review|!review["selection"].is_null()) {
            return preview_native::prepare(&self.worker, &self.sites_read, (item,revision,draft_hash),
                |id,hash|self.worker.selected_sites_preview_resources(id,hash), deadline);
        }
        let resources=self.worker.sites_preview_resources().map_err(|_|HostError::Rejected)?;
        resources.revalidate().map_err(|_|HostError::Rejected)?;
        let first=self.sites(json!({"operation":"previewOpen","id":item,"revision":revision,"draftHash":draft_hash}),deadline)?;
        let mut transfer=OrdinarySitesPreviewTransfer::new(item.clone(),revision.clone(),draft_hash.clone(),first)?;
        let operation=(|| {
            for _ in 0..1100 {
                if Instant::now()>=deadline {return Err(HostError::UnknownOutcome)}
                resources.revalidate().map_err(|_|HostError::UnknownOutcome)?;
                let value=self.sites(transfer.next_request()?,deadline)?;
                if transfer.accept(value)? {
                    let revoked=self.sites(transfer.revoke_request(),deadline)?;
                    if revoked!=json!({"revoked":true}) {return Err(HostError::UnknownOutcome)}
                    return Ok(())
                }
            }
            Err(HostError::UnknownOutcome)
        })();
        if let Err(error) = operation {
            let cleanup = (Instant::now() < deadline)
                .then(|| self.sites(transfer.revoke_request(), deadline));
            return Err(preview_failure_after_cleanup(error, cleanup));
        }
        resources.revalidate().map_err(|_|HostError::UnknownOutcome)?;
        let bundle=transfer.finish()?;
        let spec=crate::retained_site_preview::PreviewSpec::prepare_ordinary(resources,bundle).map_err(|_|HostError::Rejected)?;
        Ok(PreparedSitesPreview{item,revision,draft_hash,spec})
    }
}

#[cfg(all(test, not(feature = "standalone")))]
mod preview_cleanup_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn preview_failure_requires_confirmed_revocation() {
        assert_eq!(preview_failure_after_cleanup(HostError::Rejected, Some(Ok(json!({"revoked":true})))), HostError::Rejected);
        assert_eq!(preview_failure_after_cleanup(HostError::Rejected, Some(Ok(json!({"revoked":false})))), HostError::UnknownOutcome);
        assert_eq!(preview_failure_after_cleanup(HostError::Rejected, Some(Err(HostError::Disconnected))), HostError::UnknownOutcome);
        assert_eq!(preview_failure_after_cleanup(HostError::Rejected, None), HostError::UnknownOutcome);
        assert_eq!(preview_failure_after_cleanup(HostError::UnknownOutcome, Some(Ok(json!({"revoked":true})))), HostError::UnknownOutcome);
    }
}
