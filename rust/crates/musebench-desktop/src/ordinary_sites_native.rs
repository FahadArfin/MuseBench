use super::*;
use musebench_platform::ordinary_profile::{OrdinaryLocalSites, OrdinaryProfile};
use std::{cell::RefCell, sync::Arc, thread};

pub(super) struct NativeSites<'a, S> {
    pub(super) storage: &'a mut S,
    pub(super) sites_read: &'a mut SitesReadBinding,
}
impl<S: OrdinarySitesStorage> NativeSites<'_, S> {
    pub(super) fn try_request(
        &mut self,
        params: &Value,
        deadline: Instant,
    ) -> Result<Option<Value>, HostError> {
        self.try_request_sized(params,deadline,false)
    }
    fn try_request_sized(&mut self,params:&Value,deadline:Instant,local:bool)->Result<Option<Value>,HostError>{
        if Instant::now() >= deadline || !self.storage.sites_available() {
            return Err(HostError::Rejected);
        }
        if matches!(params["operation"].as_str(), Some("create" | "saveVersion")) {
            if let Some(result) = self.sites_create_or_version(params, deadline, local)? {
                return Ok(Some(result));
            }
        }
        if params["operation"] == "updateMetadata" {
            return sites_edit::save_metadata(self.storage,self.sites_read,params,deadline,local);
        }
        if params["operation"] == "save" {
            if let Some(result) = self.sites_native_edit(params, deadline,local)? {
                return Ok(Some(result));
            }
        }
        if self.sites_read.admits(params) {
            let mut binding = self.sites_read.clone();
            match self.sites_native_read(&mut binding, params,local) {
                Ok(Some(result)) if Instant::now() < deadline => {
                    *self.sites_read = binding;
                    return Ok(Some(result));
                }
                Ok(Some(_)) => return Err(HostError::Rejected),
                Ok(None) => (),
                // Some historic bundles can be read by the source with sharing
                // modes that disallow a native read lease. Only the original
                // live directory owner may perform that compatibility read.
                Err(ProcessError::Rejected) if self.storage.sites_available() => (),
                Err(ProcessError::Rejected) => return Err(HostError::Rejected),
                Err(_) => return Err(HostError::UnknownOutcome),
            }
            // A changed or legacy library goes through the original owner. It
            // invalidates outstanding previews and source-page selections on stale reads.
        }
        Ok(None)
    }
    fn sites_write_error(
        &mut self,
        error: musebench_platform::ordinary_profile::SitesPublicationError,
    ) -> HostError {
        use musebench_platform::ordinary_profile::SitesPublicationError;
        match error {
            SitesPublicationError::Rejected => HostError::Stale,
            SitesPublicationError::Unknown => {
                self.storage.sites_fence_unknown();
                HostError::UnknownOutcome
            }
        }
    }

    // An edit or partial restore may reproduce a bundle saved by another
    // writer. Keep its exact immutable JSON only after verifying the canonical
    // path, size and content digest of every file against the expected hash.
    fn reuse_local_bundle(
        &self, id: &str, bundle: &mut sites_edit::EditedBundle,
    ) -> Result<(), HostError> {
        if let Some(existing) = self.storage.sites_bundle(id, &bundle.hash).map_err(|_|HostError::Rejected)? {
            if existing != bundle.bytes {
                sites_bundle::read_editor_draft(&existing, &bundle.hash, None, true).ok_or(HostError::Stale)?;
                bundle.bytes = existing;
            }
        }
        Ok(())
    }

    fn sites_create_or_version(
        &mut self,
        p: &Value,
        deadline: Instant,
        local: bool,
    ) -> Result<Option<Value>, HostError> {
        use sha2::{Digest, Sha256};
        if !self.sites_read.owns_local_writes() {
            return Ok(None);
        }
        let saved = self
            .storage
            .sites_library()
            .map_err(|_| HostError::Rejected)?;
        if !self.sites_read.matches_revision(saved.as_deref()) {
            return Err(HostError::Stale);
        }
        let revision = saved
            .as_deref()
            .map(|b| <[u8; 32]>::from(Sha256::digest(b)));
        let revision_value = saved.as_deref().map(|b| format!("{:x}", Sha256::digest(b)));
        if p.get("revision") != Some(&json!(revision_value)) {
            return Err(HostError::Stale);
        }
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let new_id = sites_edit::native_id().ok_or(HostError::Rejected)?;
        if p["operation"] == "create" {
            if !(exact(p, &["operation", "revision", "title"])
                || exact(p, &["operation", "revision", "title", "template"])
                || local && exact(p, &["operation", "revision", "title", "template", "description"]))
            {
                return Err(HostError::Rejected);
            }
            let title = p["title"].as_str().ok_or(HostError::Rejected)?;
            let description = p.get("description")
                .map_or(Some(""), Value::as_str).ok_or(HostError::Rejected)?;
            let template = p
                .get("template")
                .map_or(Some("blank"), Value::as_str)
                .ok_or(HostError::Rejected)?;
            if !self
                .storage
                .sites_cold_selection_available()
                .map_err(|_| HostError::Rejected)?
            {
                return Ok(None);
            }
            // On first access the old service also loads its persisted active bundle.
            if self.sites_read.needs_cold_open_check() {
                if let Some((active, hash)) =
                    self.sites_read.other_active(saved.as_deref(), &new_id)
                {
                    let previous = self
                        .storage
                        .sites_bundle(&active, &hash)
                        .map_err(|_| HostError::Rejected)?;
                    if previous
                        .as_deref()
                        .is_none_or(|b| sites_bundle::read_draft(b, &hash, None).is_none())
                    {
                        return Ok(None);
                    }
                }
            }
            let Some(site) =
                sites_edit::create_starter(saved.as_deref(), template, title, description, &new_id, &now)
            else {
                return Ok(None);
            };
            if Instant::now() >= deadline {
                return Err(HostError::Rejected);
            }
            self.storage
                .sites_create_site(
                    &new_id,
                    &site.bundle.hash,
                    revision,
                    &site.bundle.bytes,
                    &site.library,
                )
                .map_err(|e| self.sites_write_error(e))?;
            let result = json!({"revision":format!("{:x}",Sha256::digest(&site.library)),"item":site.item,"file":"index.html","text":site.html,"hasStyles":true});
            self.sites_read.selected_natively(
                p,
                &result,
                &format!("{:x}", Sha256::digest(&site.bundle.bytes)),
            );
            return Ok(Some(sites_library::with_local_slug(result, &site.library)));
        }
        let Some(review) = self.sites_read.version_review(p) else {
            return Ok(None);
        };
        let id = p["id"].as_str().ok_or(HostError::Rejected)?;
        let hash = p["draftHash"].as_str().ok_or(HostError::Rejected)?;
        let old = self
            .storage
            .sites_bundle(id, hash)
            .map_err(|_| HostError::Rejected)?
            .ok_or(HostError::Stale)?;
        if review != format!("{:x}", Sha256::digest(&old)) {
            return Err(HostError::Stale);
        }
        let draft = sites_bundle::read_draft(&old, hash, None).ok_or(HostError::Stale)?;
        let Some((library, result)) = sites_edit::add_version(
            saved.as_deref().ok_or(HostError::Stale)?,
            p,
            &new_id,
            &now,
            draft.count,
            draft.total,
        ) else {
            return Ok(None);
        };
        if Instant::now() >= deadline {
            return Err(HostError::Rejected);
        }
        // The indexed bundle already exists. Pin its reviewed bytes and replace only the library.
        self.storage
            .sites_save_edit(
                id,
                hash,
                Sha256::digest(&old).into(),
                revision.ok_or(HostError::Stale)?,
                hash,
                &[],
                &library,
            )
            .map_err(|e| self.sites_write_error(e))?;
        self.sites_read.version_saved(p, &result);
        Ok(Some(result))
    }

    fn sites_native_edit(
        &mut self,
        params: &Value,
        deadline: Instant,
        local:bool,
    ) -> Result<Option<Value>, HostError> {
        use musebench_platform::ordinary_profile::SitesPublicationError;
        use sha2::{Digest, Sha256};
        let Some((file, reviewed)) = self.sites_read.cold_edit_review(params) else {
            return Ok(None);
        };
        let file = file.to_owned();
        let reviewed = reviewed.to_owned();
        let id = params["id"].as_str().ok_or(HostError::Rejected)?;
        let old = params["draftHash"].as_str().ok_or(HostError::Rejected)?;
        let text = params["text"].as_str().ok_or(HostError::Rejected)?;
        let library = self
            .storage
            .sites_library()
            .map_err(|_| HostError::Rejected)?
            .ok_or(HostError::Stale)?;
        if !self.sites_read.matches_revision(Some(&library)) {
            return Err(HostError::Stale);
        }
        let original = self
            .storage
            .sites_bundle(id, old)
            .map_err(|_| HostError::Rejected)?
            .ok_or(HostError::Stale)?;
        if format!("{:x}", Sha256::digest(&original)) != reviewed {
            return Err(HostError::Stale);
        }
        let Some(mut edited) = sites_edit::edit_source_bundle(&original, old, &file, text,local) else {
            return Ok(None);
        };
        if local && edited.hash != old {
            self.reuse_local_bundle(id, &mut edited)?;
        }
        let now = chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let Some((next, item)) = sites_edit::edit_library(&library, id, old, &edited.hash, &now)
        else {
            return Ok(None);
        };
        if Instant::now() >= deadline {
            return Err(HostError::Rejected);
        }
        let raw = self
            .storage
            .sites_save_edit(
                id,
                old,
                Sha256::digest(&original).into(),
                Sha256::digest(&library).into(),
                &edited.hash,
                &edited.bytes,
                &next,
            )
            .map_err(|error| match error {
                SitesPublicationError::Rejected => HostError::Stale,
                SitesPublicationError::Unknown => {
                    self.storage.sites_fence_unknown();
                    HostError::UnknownOutcome
                }
            })?;
        let mut receipt = json!({"revision":format!("{:x}",Sha256::digest(&next)),"item":item,"file":file,"text":text,"hasStyles":edited.has_styles});
        if local{receipt["fileSha1"]=json!(sha1_smol::Sha1::from(text.as_bytes()).digest().to_string());}
        let revision = raw.iter().map(|b| format!("{b:02x}")).collect::<String>();
        self.sites_read
            .selected_natively(params, &receipt, &revision);
        Ok(Some(sites_library::with_local_slug(receipt,&next)))
    }
    fn sites_native_read(
        &self,
        binding: &mut SitesReadBinding,
        params: &Value,
        local:bool,
    ) -> Result<Option<Value>, ProcessError> {
        let library = self.storage.sites_library()?;
        if params["operation"] == "list" {
            let result = binding
                .cold_list(library.as_deref())
                .or_else(|| binding.project(params, library.as_deref()));
            return Ok(if local {
                result.and_then(|list| sites_library::local_shelf(list, library.as_deref()))
            } else { result });
        }
        if matches!(
            params["operation"].as_str(),
            Some("open" | "openFile" | "files")
        ) {
            let Some(item) = binding.draft_item(params, library.as_deref()) else {
                return Ok(None);
            };
            let id = item["id"].as_str().ok_or(ProcessError::Rejected)?;
            let hash = item["draftHash"].as_str().ok_or(ProcessError::Rejected)?;
            if params["operation"] == "open"
                && binding.needs_cold_open_check()
                && !self.storage.sites_cold_selection_available()?
            {
                return Ok(None);
            }
            if params["operation"] == "open" && binding.needs_cold_open_check() {
                if let Some((active, active_hash)) = binding.other_active(library.as_deref(), id) {
                    if let Some(bundle) = self.storage.sites_bundle(&active, &active_hash)? {
                        if sites_bundle::read_draft(&bundle, &active_hash, None).is_none() {
                            return Ok(None);
                        }
                    }
                }
            }
            let Some(bundle) = self.storage.sites_bundle(id, hash)? else {
                return Ok(None);
            };
            let result = binding.open_editor_draft(params,&item,&bundle,local);
            let after = self.storage.sites_library()?;
            return Ok(if binding.matches_revision(after.as_deref()) {
                result.map(|value| sites_library::with_local_slug(value,after.as_deref().unwrap_or_default()))
            } else {
                None
            });
        }
        if params["operation"] != "versionRead" {
            return Ok(binding.project(params, library.as_deref()));
        }
        if !self
            .sites_read
            .has_saved_version(params, library.as_deref())
        {
            return Ok(None);
        }
        let item = params["id"].as_str().ok_or(ProcessError::Rejected)?;
        let version_hash = params["versionHash"]
            .as_str()
            .ok_or(ProcessError::Rejected)?;
        let path = params["file"].as_str().ok_or(ProcessError::Rejected)?;
        let bytes = self.storage.sites_bundle(item, version_hash)?;
        let Some(file) = bytes
            .as_deref()
            .and_then(|bytes| if local {sites_bundle::read_editor_draft(bytes,version_hash,Some(path),true).map(|bundle|bundle.file)}else{sites_bundle::read_version(bytes,version_hash,path)})
        else {
            return Ok(None);
        };
        let after = self.storage.sites_library()?;
        if !self.sites_read.matches_revision(after.as_deref()) {
            return Ok(None);
        }
        let text = match file {
            sites_bundle::BundleFile::Text(text) => Some(text),
            sites_bundle::BundleFile::Missing => None,
            sites_bundle::BundleFile::Oversized => return Ok(None),
        };
        Ok(Some(
            json!({"revision":params["revision"], "itemId":item, "draftHash":params["draftHash"],
            "versionId":params["versionId"], "versionHash":version_hash, "file":path, "present":text.is_some(), "text":text}),
        ))
    }
}

#[path="ordinary_sites_work.rs"]
mod work_sources;
#[path="ordinary_sites_folder.rs"]
mod folder;
#[path="ordinary_sites_versions.rs"]
mod versions;
#[path="ordinary_sites_new_page.rs"]
mod new_page;
#[path="ordinary_sites_source_change.rs"]
mod source_change;
#[path="ordinary_sites_fonts.rs"]
mod fonts;
use crate::platform_runtime::FileGrantCapability;
use musebench_platform::windows_services::SiteDirectory;
#[path="ordinary_sites_launch_actor.rs"] mod launch;
#[path="ordinary_sites_editor_reopen.rs"] mod editor_reopen;
#[path="ordinary_sites_generation_bundle.rs"] mod generation_bundle;
#[path="ordinary_sites_generation.rs"] mod generation;

enum Work {
    Generation(generation::Request, SyncSender<Result<Value, HostError>>),
    ControllerRecovery(generation::RecoveryRequest, SyncSender<Result<Value, HostError>>),
    Reopen{site:String,path:String,deadline:Instant,reply:SyncSender<Result<Value,HostError>>},
    Launch{selection:launch::Selection,next:Option<musebench_platform::ordinary_profile::SiteLaunchPreferences>,deadline:Instant,reply:SyncSender<Result<Value,HostError>>},
    Folder {revision:Option<String>,replace:Option<(String,String)>,directory:SiteDirectory,grant:FileGrantCapability,deadline:Instant,reply:SyncSender<Result<Value,HostError>>},
    Image {params:Value,file:std::fs::File,grant:FileGrantCapability,deadline:Instant,reply:SyncSender<Result<Value,HostError>>},
    Font {params:Value,file:std::fs::File,grant:FileGrantCapability,deadline:Instant,reply:SyncSender<Result<Value,HostError>>},
    Request(Value, Instant, SyncSender<Result<Value, HostError>>),
    HostingBundle {
        item: String,
        revision: String,
        draft_hash: String,
        version: Option<(String, String)>,
        package: musebench_platform::process::OrdinarySitesPackage,
        deadline: Instant,
        reply: SyncSender<Result<(std::collections::BTreeMap<String,Vec<u8>>, musebench_platform::process::OrdinarySitesPreviewResources),HostError>>,
    },
    Preview {
        selection: (String, String, String),
        package: musebench_platform::process::OrdinarySitesPackage,
        generation: String,
        deadline: Instant,
        reply: SyncSender<Result<PreparedSitesPreview, HostError>>,
    },
}
struct LocalChannel {
    send: SyncSender<Work>,
    handle: thread::JoinHandle<()>,
}
fn export_release_matches(held:Option<&Arc<()>>, token:&Arc<()>) -> bool {
    held.is_some_and(|current|Arc::ptr_eq(current,token))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn sites_export_release_cannot_resume_a_replacement_owner() {
    let first=Arc::new(()); let replacement=Arc::new(());
    assert!(export_release_matches(Some(&first),&first));
    assert!(!export_release_matches(Some(&replacement),&first));
    assert!(!export_release_matches(None,&first));
}
pub(crate) struct LocalSitesActor {
    profile: Arc<OrdinaryProfile>,
    channel: RefCell<Option<LocalChannel>>,
    pending_generation: RefCell<std::sync::Weak<std::sync::atomic::AtomicBool>>,
    export_suspended: RefCell<Option<Arc<()>>>,
}
impl LocalSitesActor {
    pub(crate) fn new(profile: Arc<OrdinaryProfile>) -> Self {
        Self {
            profile,
            channel: RefCell::new(None),
            pending_generation: Default::default(),
            export_suspended: RefCell::new(None),
        }
    }
    fn take_worker(&mut self) -> Option<thread::JoinHandle<()>> {
        if let Some(cancel) = self.pending_generation.get_mut().upgrade() {
            cancel.store(true, std::sync::atomic::Ordering::Release);
        }
        self.channel.get_mut().take().map(|channel| {
            drop(channel.send);
            channel.handle
        })
    }
    pub(crate) fn release(&mut self) {
        if let Some(handle) = self.take_worker() { let _ = handle.join(); }
    }
    // Revoke synchronously, but let the caller join away from the UI thread.
    // Suspension prevents a replacement worker from starting during export.
    pub(crate) fn begin_export_release(&mut self) -> Result<(Option<thread::JoinHandle<()>>,Arc<()>),HostError> {
        if self.export_suspended.get_mut().is_some() { return Err(HostError::Rejected); }
        let token=Arc::new(());
        *self.export_suspended.get_mut()=Some(token.clone());
        Ok((self.take_worker(),token))
    }
    pub(crate) fn owns_export_release(&self, token:&Arc<()>) -> bool {
        export_release_matches(self.export_suspended.borrow().as_ref(),token)
    }
    pub(crate) fn finish_export_release(&self, token:&Arc<()>) {
        if self.owns_export_release(token) { *self.export_suspended.borrow_mut()=None; }
    }
    pub(crate) fn request(&self, mut params: Value) -> Result<SitesTicket, HostError> {
        let work_source=matches!(params["operation"].as_str(),Some("workSources"|"workReview"|"workCopy"));
        let local_request=versions::is_request(&params)
            || matches!(params["operation"].as_str(),Some("resumeBuffer" | "changeSource" | "sourceReferences" | "assetDetails"));
        if local_request {
            if serde_json::to_vec(&params).map_err(|_|HostError::Rejected)?.len()>8192{return Err(HostError::Rejected);}
        }else if work_source{
            if serde_json::to_vec(&params).map_err(|_|HostError::Rejected)?.len()>2048{return Err(HostError::Rejected);}
        }else if params["operation"]=="save" {
            let payload=params.as_object_mut().and_then(|p|p.remove("text")).ok_or(HostError::Rejected)?;
            if !payload.as_str().is_some_and(|t|t.len()<=5*1024*1024){return Err(HostError::Rejected);}
            validate_request(&params)?;
            params["text"]=payload;
        }else{validate_request(&params)?;}
        if !work_source && !local_request && !matches!(
            params["operation"].as_str(),
            Some(
                "list"
                    | "open"
                    | "files"
                    | "openFile"
                    | "create"
                    | "save"
                    | "versions"
                    | "saveVersion"
                    | "updateMetadata"
                    | "versionRead"
            )
        ) {
            return Err(HostError::Rejected);
        }
        let (reply, receive) = mpsc::sync_channel(1);
        self.channel()?.try_send(Work::Request(params, Instant::now() + Duration::from_secs(30), reply))
            .map_err(|_| HostError::Rejected)?;
        Ok(SitesTicket(receive))
    }

    pub(crate) fn import_folder(&self, revision:Option<String>,replace:Option<(String,String)>, directory:SiteDirectory, grant:FileGrantCapability)->Result<SitesTicket,HostError>{
        let (reply,rx)=mpsc::sync_channel(1);
        self.channel()?.try_send(Work::Folder{revision,replace,directory,grant,deadline:Instant::now()+Duration::from_secs(45),reply}).map_err(|_|HostError::Rejected)?;
        Ok(SitesTicket(rx))
    }

    pub(crate) fn import_image(&self, params: Value, file: std::fs::File, grant: FileGrantCapability) -> Result<SitesTicket, HostError> {
        if serde_json::to_vec(&params).map_err(|_| HostError::Rejected)?.len() > 8192 { return Err(HostError::Rejected); }
        let (reply, receive) = mpsc::sync_channel(1);
        self.channel()?.try_send(Work::Image { params, file, grant, deadline: Instant::now() + Duration::from_secs(30), reply }).map_err(|_| HostError::Rejected)?;
        Ok(SitesTicket(receive))
    }

    pub(crate) fn import_font(&self, params:Value, file:std::fs::File, grant:FileGrantCapability)->Result<SitesTicket,HostError> {
        if serde_json::to_vec(&params).map_err(|_|HostError::Rejected)?.len()>8192 {return Err(HostError::Rejected);}
        let (reply,receive)=mpsc::sync_channel(1);
        self.channel()?.try_send(Work::Font {params,file,grant,deadline:Instant::now()+Duration::from_secs(30),reply}).map_err(|_|HostError::Rejected)?;
        Ok(SitesTicket(receive))
    }

    pub(crate) fn hosting_bundle(
        &self,item:String,revision:String,draft_hash:String,
        inputs:&crate::ordinary_payload::OrdinaryPayload,
    )->Result<SitesHostingBundleTicket,HostError> {
        self.request_hosting_bundle(item,revision,draft_hash,None,inputs)
    }

    pub(crate) fn hosting_version_bundle(
        &self,item:String,revision:String,draft_hash:String,version_id:String,version_hash:String,
        inputs:&crate::ordinary_payload::OrdinaryPayload,
    )->Result<SitesHostingBundleTicket,HostError> {
        if !hosting_bundle::valid_selection(&version_id,&version_hash,&version_hash) {return Err(HostError::Rejected);}
        self.request_hosting_bundle(item,revision,draft_hash,Some((version_id,version_hash)),inputs)
    }

    fn request_hosting_bundle(
        &self,item:String,revision:String,draft_hash:String,version:Option<(String,String)>,
        inputs:&crate::ordinary_payload::OrdinaryPayload,
    )->Result<SitesHostingBundleTicket,HostError> {
        if !hosting_bundle::valid_selection(&item,&revision,&draft_hash) {
            return Err(HostError::Rejected);
        }
        use crate::ordinary_payload::OrdinaryPayload;
        use musebench_platform::process::OrdinarySitesPackage;
        let package=match inputs {
            #[cfg(not(feature = "standalone"))]
            OrdinaryPayload::Full(package)=>OrdinarySitesPackage::Full(package.clone()),
            OrdinaryPayload::Native(package)=>OrdinarySitesPackage::Native(package.clone()),
            #[cfg(all(test, feature = "standalone"))]
            OrdinaryPayload::WindowFixture=>return Err(HostError::Rejected),
        };
        let (reply,receive)=mpsc::sync_channel(1);
        self.channel()?.try_send(Work::HostingBundle {
            item,revision,draft_hash,version,package,deadline:Instant::now()+Duration::from_secs(30),reply,
        }).map_err(|_|HostError::Rejected)?;
        Ok(SitesHostingBundleTicket(receive))
    }

    pub(crate) fn preview(
        &self, selection: (String, String, String), inputs: &crate::ordinary_payload::OrdinaryPayload,
        generation: String,
    ) -> Result<SitesPreviewTicket, HostError> {
        use crate::ordinary_payload::OrdinaryPayload;
        use musebench_platform::process::OrdinarySitesPackage;
        let package = match inputs {
            #[cfg(not(feature = "standalone"))]
            OrdinaryPayload::Full(package) => OrdinarySitesPackage::Full(package.clone()),
            OrdinaryPayload::Native(package) => OrdinarySitesPackage::Native(package.clone()),
            #[cfg(all(test, feature = "standalone"))]
            OrdinaryPayload::WindowFixture => return Err(HostError::Rejected),
        };
        let (reply, receive) = mpsc::sync_channel(1);
        self.channel()?.try_send(Work::Preview { selection, package, generation,
            deadline:Instant::now()+Duration::from_secs(30), reply }).map_err(|_| HostError::Rejected)?;
        Ok(SitesPreviewTicket(receive))
    }

    pub(crate) fn launch_setup(&self,selection:(String,String,String),next:Option<musebench_platform::ordinary_profile::SiteLaunchPreferences>)->Result<SitesTicket,HostError>{
        let (reply,rx)=mpsc::sync_channel(1);
        self.channel()?.try_send(Work::Launch{selection,next,deadline:Instant::now()+Duration::from_secs(10),reply}).map_err(|_|HostError::Rejected)?;
        Ok(SitesTicket(rx))
    }
    pub(crate) fn editor_reopen(&self,site:String,path:String)->Result<SitesTicket,HostError>{
        let (reply,rx)=mpsc::sync_channel(1);
        self.channel()?.try_send(Work::Reopen{site,path,deadline:Instant::now()+Duration::from_secs(30),reply}).map_err(|_|HostError::Rejected)?;
        Ok(SitesTicket(rx))
    }
    fn channel(&self) -> Result<SyncSender<Work>, HostError> {
        if self.export_suspended.borrow().is_some() { return Err(HostError::Rejected); }
        let mut channel = self.channel.borrow_mut();
        if channel.is_none() {
            let profile = self.profile.clone();
            let (send, receive) = mpsc::sync_channel::<Work>(1);
            let handle = thread::Builder::new()
                .name("ordinary-local-sites".into())
                .spawn(move || {
                    let mut session = None;
                    let mut work_sources=None;
                    let mut launch_review=None;
                    let mut controller_recovery:Option<generation::ControllerRecovery>=None;
                    loop {
                        let job=if let Some(review)=&controller_recovery {
                            match receive.recv_timeout(review.remaining()) {
                                Ok(job)=>job,
                                Err(mpsc::RecvTimeoutError::Timeout)=>{controller_recovery=None;continue;}
                                Err(mpsc::RecvTimeoutError::Disconnected)=>break,
                            }
                        }else{
                            match receive.recv(){Ok(job)=>job,Err(_)=>break}
                        };
                        let revoked_controller_review=controller_recovery.is_some() && !matches!(&job,Work::ControllerRecovery(..));
                        if revoked_controller_review {controller_recovery=None;}
                        let (params, deadline, reply) = match job {
                            Work::ControllerRecovery(request,reply)=>{
                                let result=session.as_mut().ok_or(HostError::Stale).and_then(|(storage,binding)|{
                                    generation::handle_recovery(profile.clone(),&mut NativeSites{storage,sites_read:binding},request,&mut controller_recovery)
                                });
                                let unknown=matches!(result,Err(HostError::UnknownOutcome));
                                if result.is_err(){controller_recovery=None;}
                                let _=reply.try_send(result);
                                if unknown{break;}
                                continue;
                            }
                            Work::Generation(request,reply) => {
                                if revoked_controller_review {
                                    let _=reply.try_send(Err(HostError::Stale));
                                    continue;
                                }
                                let result = session.as_mut().ok_or(HostError::Stale).and_then(|(storage,binding)| {
                                    let mut sites = NativeSites {storage, sites_read:binding};
                                    generation::handle(profile.clone(), &mut sites, request)
                                });
                                let unknown = matches!(result,Err(HostError::UnknownOutcome));
                                let _ = reply.try_send(result);
                                if unknown { break; }
                                continue;
                            }
                            Work::Reopen{site,path,deadline,reply}=>{
                                let result=session.as_mut().ok_or(HostError::Stale).and_then(|(storage,binding)|editor_reopen::reopen(storage,binding,&site,&path,deadline));
                                let _=reply.send(result);continue;
                            }
                            Work::Launch{selection,next,deadline,reply}=>{
                                let result=session.as_mut().ok_or(HostError::Stale).and_then(|(storage,sites_read)|
                                    launch::apply(profile.clone(),&mut NativeSites{storage,sites_read},&mut launch_review,selection,next,deadline));
                                if matches!(result,Err(HostError::Stale|HostError::Conflict|HostError::UnknownOutcome)){launch_review=None;}
                                let _=reply.send(result);continue;
                            }
                            Work::Request(params, deadline, reply) => (params, deadline, reply),
                            Work::Image{params,mut file,grant,deadline,reply}=>{
                                use std::io::Read;
                                let result=(|| {
                                    if grant.purpose()!=musebench_platform::services::FilePurpose::SiteImageImport || !grant.is_current() { return Err(HostError::Rejected); }
                                    let size=file.metadata().map_err(|_|HostError::Rejected)?.len();
                                    if size == 0 || size > sites_bundle::FILE_LIMIT as u64 { return Err(HostError::Rejected); }
                                    let mut bytes=Vec::with_capacity(size as usize);
                                    (&mut file).take(sites_bundle::FILE_LIMIT as u64 + 1).read_to_end(&mut bytes).map_err(|_|HostError::Rejected)?;
                                    if bytes.len() as u64 != size || !grant.is_current() { return Err(HostError::Stale); }
                                    let (storage,binding)=session.as_mut().ok_or(HostError::Stale)?;
                                    NativeSites{storage,sites_read:binding}.import_image(&params,bytes,||grant.is_current(),deadline)
                                })();
                                let unknown=matches!(result,Err(HostError::UnknownOutcome));
                                let _=reply.try_send(result);
                                if unknown {break;}
                                continue;
                            }
                            Work::Font{params,mut file,grant,deadline,reply}=>{
                                use std::io::Read;
                                let result=(|| {
                                    if grant.purpose()!=musebench_platform::services::FilePurpose::SiteFontImport || !grant.is_current() {return Err(HostError::Rejected);}
                                    let name=crate::native_file_name::import_file_name(&file,"siteFont").map_err(|_|HostError::Rejected)?;
                                    let extension=name.rsplit_once('.').map(|(_,ext)|ext.to_ascii_lowercase()).ok_or(HostError::Rejected)?;
                                    let size=file.metadata().map_err(|_|HostError::Rejected)?.len();
                                    if size==0 || size>sites_bundle::FILE_LIMIT as u64 {return Err(HostError::Rejected);}
                                    let mut bytes=Vec::with_capacity(size as usize);
                                    (&mut file).take(sites_bundle::FILE_LIMIT as u64+1).read_to_end(&mut bytes).map_err(|_|HostError::Rejected)?;
                                    if bytes.len() as u64!=size || !grant.is_current() {return Err(HostError::Stale);}
                                    let (storage,binding)=session.as_mut().ok_or(HostError::Stale)?;
                                    NativeSites{storage,sites_read:binding}.import_font(&params,&extension,bytes,||grant.is_current(),deadline)
                                })();
                                let unknown=matches!(result,Err(HostError::UnknownOutcome));
                                let _=reply.try_send(result);
                                if unknown {break;}
                                continue;
                            }
                            Work::Folder{revision,replace,directory,grant,deadline,reply}=>{
                                let result=session.as_mut().ok_or(HostError::Rejected).and_then(|(storage,binding)|{
                                    if grant.purpose()!=musebench_platform::services::FilePurpose::SiteFolder{return Err(HostError::Rejected);}
                                    let (name,files)=directory.collect(deadline,||grant.is_current(),sites_bundle::admits_entry).map_err(|_|HostError::Rejected)?;
                                    NativeSites{storage,sites_read:binding}.save_folder(revision,replace,&name,files,||grant.is_current() && directory.revalidate().is_ok(),deadline)
                                });
                                let unknown=matches!(result,Err(HostError::UnknownOutcome));
                                let _=reply.try_send(result);
                                if unknown {break;}
                                continue;
                            }
                            Work::HostingBundle { item,revision,draft_hash,version,package,deadline,reply } => {
                                if revoked_controller_review {
                                    let _=reply.try_send(Err(HostError::Stale));
                                    continue;
                                }
                                let generation=format!("sites-hosting-{revision}");
                                let result=session.as_ref().ok_or(HostError::Stale)
                                    .and_then(|(storage,binding)|hosting_bundle::prepare(
                                        storage,binding,&item,&revision,&draft_hash,version.as_ref(),|item,hash|
                                        musebench_platform::process::OrdinarySitesPreviewResources::for_local(
                                            storage,item,hash,package,generation),deadline));
                                let _=reply.try_send(result);
                                continue;
                            }
                            Work::Preview { selection, package, generation, deadline, reply } => {
                                let prepared = session.as_ref().ok_or(HostError::Rejected)
                                    .and_then(|(storage,binding)| preview_native::prepare(storage, binding, selection, |item,hash|
                                        musebench_platform::process::OrdinarySitesPreviewResources::for_local(storage,item,hash,package,generation), deadline));
                                let _ = reply.try_send(prepared);
                                continue;
                            }
                        };
                        let result = (|| {
                            let (storage, binding) = match &mut session {
                                Some(session) => session,
                                None => session.insert((
                                    OrdinaryLocalSites::open(profile.clone())
                                        .map_err(|_| HostError::Rejected)?,
                                    SitesReadBinding::default(),
                                )),
                            };
                            let mut sites=NativeSites{storage,sites_read:binding};
                            if versions::is_retirement(&params) {
                                let result = sites.retire_local_version(profile.clone(), &params, deadline);
                                if params["operation"] == "retireVersion" || result.is_err() {
                                    launch_review = None;
                                }
                                return result;
                            }
                            if versions::is_request(&params) {
                                return sites.local_version(&params, deadline);
                            }
                            if params["operation"] == "assetDetails" {
                                return sites.asset_details(&params, deadline);
                            }
                            if matches!(params["operation"].as_str(), Some("changeSource" | "sourceReferences")) {
                                let result = sites.change_source(&params, deadline);
                                if params.get("asset").is_some() && matches!(result, Err(HostError::Stale)) {
                                    sites.sites_read.stale();
                                }
                                return result;
                            }
                            if params["operation"] == "resumeBuffer" {
                                return editor_reopen::resume(&mut sites, &params, deadline);
                            }
                            if matches!(params["operation"].as_str(),Some("workSources"|"workReview"|"workCopy")){
                                let source=match &mut work_sources{Some(source)=>source,None=>work_sources.insert(work_sources::WorkSources::open(profile.clone())?)};
                                return source.run(&mut sites,&params,deadline);
                            }
                            let result=sites.try_request_sized(&params,deadline,true)?;
                            if result.is_none() && params == json!({"operation":"list"}) {
                                // A refresh reopens the current library after an independent change.
                                // Do not retain a page/selection grant from the older revision.
                                let mut fresh = SitesReadBinding::default();
                                let list = NativeSites {
                                    storage,
                                    sites_read: &mut fresh,
                                }
                                .try_request_sized(&params, deadline, true)?
                                .ok_or(HostError::Rejected)?;
                                *binding = fresh;
                                return Ok(list);
                            }
                            result.ok_or(HostError::Rejected)
                        })();
                        let unknown = matches!(result, Err(HostError::UnknownOutcome));
                        let _ = reply.try_send(result);
                        if unknown {
                            break;
                        }
                    }
                })
                .map_err(|_| HostError::Rejected)?;
            *channel = Some(LocalChannel { send, handle });
        }
        Ok(channel.as_ref().ok_or(HostError::Rejected)?.send.clone())
    }
}

#[cfg(test)]
#[path = "ordinary_sites_startup_test.rs"]
mod tests;


