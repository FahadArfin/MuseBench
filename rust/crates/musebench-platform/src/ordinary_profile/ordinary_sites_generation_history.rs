use super::*;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, io::{Read, Write}, time::Instant};
use serde_json::Value;
use super::ordinary_sites_generation_db as db;
use super::ordinary_sites_recovery_files::require_no_unconfirmed_recovery;
mod recovery { include!("ordinary_sites_recovery.rs"); }
pub use recovery::SitesControllerRecoveryReview;
mod delta { include!("ordinary_sites_generation_delta.rs"); }
pub use delta::{SitesGenerationDelta, SitesGenerationFileChange};

const MANIFEST_LIMIT: usize = 8 * 1024 * 1024;
const TASK_LIMIT: usize = 16 * 1024 * 1024;
const PROMPT_LIMIT: usize = 150;

/// Retains the insertion order used by the original JavaScript prompt map.
#[derive(Debug, Clone, Default)]
pub struct SitesPromptMappings(Vec<(String, String)>);

impl Serialize for SitesPromptMappings {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (id, text) in &self.0 {
            map.serialize_entry(id, text)?;
        }
        map.end()
    }
}
impl<'de> Deserialize<'de> for SitesPromptMappings {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = SitesPromptMappings;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("an ordered site prompt map")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut mappings = SitesPromptMappings::default();
                while let Some((id, text)) = map.next_entry::<String, String>()? {
                    if mappings.0.len() >= PROMPT_LIMIT || !work_item_uuid(&id)
                        || !valid_text(&text, 12000, false) || mappings.get(&id).is_some()
                    {
                        return Err(serde::de::Error::custom("invalid saved Sites prompt"));
                    }
                    mappings.0.push((id, text));
                }
                Ok(mappings)
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}
impl SitesPromptMappings {
    pub fn get(&self, id: &str) -> Option<&str> {
        self.0.iter().find(|(key, _)| key == id).map(|(_, text)| text.as_str())
    }
    pub fn remember(&mut self, id: &str, text: &str) -> Result<(), ProfileError> {
        if !work_item_uuid(id) || !valid_text(text, 12000, false) {
            return Err(ProfileError::InvalidRequest);
        }
        if let Some((_, previous)) = self.0.iter_mut().find(|(key, _)| key == id) {
            *previous = text.to_owned();
        } else {
            self.0.push((id.to_owned(), text.to_owned()));
            if self.0.len() > PROMPT_LIMIT {
                self.0.remove(0);
            }
        }
        Ok(())
    }
}

fn valid_text(value: &str, limit: usize, require_nonempty: bool) -> bool {
    !value.contains('\0') && value.encode_utf16().count() <= limit
        && (!require_nonempty || !value.trim().is_empty())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SitesGenerationRecord {
    pub site_id: String,
    pub project_id: String,
    pub task_id: String,
    pub title: String,
    pub prompts: SitesPromptMappings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SitesGenerationManifest {
    pub version: u32,
    #[serde(deserialize_with = "required_active_id")]
    pub active_id: Option<String>,
    pub records: Vec<SitesGenerationRecord>,
}
fn required_active_id<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Option::<String>::deserialize(deserializer)
}
impl Default for SitesGenerationManifest {
    fn default() -> Self {
        Self { version: 1, active_id: None, records: Vec::new() }
    }
}
impl SitesGenerationManifest {
    fn validate(&self) -> Result<(), ProfileError> {
        if self.version != 1 || self.records.len() > 200
            || self.active_id.as_deref().is_some_and(|id| !work_item_uuid(id))
        {
            return Err(ProfileError::InvalidRequest);
        }
        let mut sites = HashSet::new();
        let mut projects = HashSet::new();
        let mut tasks = HashSet::new();
        for record in &self.records {
            if !work_item_uuid(&record.site_id) || !work_item_uuid(&record.project_id)
                || !work_item_uuid(&record.task_id) || !valid_text(&record.title, 160, true)
                || !sites.insert(&record.site_id) || !projects.insert(&record.project_id)
                || !tasks.insert(&record.task_id)
            {
                return Err(ProfileError::InvalidRequest);
            }
        }
        Ok(())
    }
    pub fn decode(bytes: &[u8]) -> Result<Self, ProfileError> {
        if bytes.is_empty() || bytes.len() > MANIFEST_LIMIT || bytes.contains(&0) {
            return Err(ProfileError::InvalidRequest);
        }
        let value: Self = serde_json::from_slice(bytes).map_err(|_| ProfileError::InvalidRequest)?;
        value.validate()?;
        Ok(value)
    }
    pub fn encode(&self) -> Result<Vec<u8>, ProfileError> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|_| ProfileError::InvalidRequest)?;
        if bytes.len() > MANIFEST_LIMIT {
            return Err(ProfileError::InvalidRequest);
        }
        Ok(bytes)
    }
    pub fn record(&self, site_id: &str) -> Option<&SitesGenerationRecord> {
        self.records.iter().find(|record| record.site_id == site_id)
    }
    pub fn remember_prompt(&mut self, site_id: &str, prompt: &str, text: &str) -> Result<(), ProfileError> {
        self.records.iter_mut().find(|record| record.site_id == site_id)
            .ok_or(ProfileError::MissingEntry)?.prompts.remember(prompt, text)
    }
    pub fn project_transcript(&self, site_id: &str, project: &Value, task: &Value) -> Result<Value, ProfileError> {
        let record = self.record(site_id).ok_or(ProfileError::MissingEntry)?;
        if project["id"] != record.project_id || task["id"] != record.task_id
            || task["projectId"] != record.project_id
        {
            return Err(ProfileError::IdentityChanged);
        }
        let mut task = task.clone();
        for message in task["messages"].as_array_mut().ok_or(ProfileError::InvalidRequest)? {
            if message["role"] == "user" {
                let display = message["id"].as_str().and_then(|id| record.prompts.get(id))
                    .or_else(|| message["turnId"].as_str().and_then(|id| record.prompts.get(id)));
                if let Some(display) = display.filter(|value| !value.is_empty()) {
                    message["text"] = Value::String(display.to_owned());
                }
            }
        }
        for run in task["runs"].as_array_mut().ok_or(ProfileError::InvalidRequest)? {
            if let Some(display) = run["promptId"].as_str().and_then(|id| record.prompts.get(id)) {
                run["prompt"] = Value::String(display.to_owned());
            }
            if matches!(run["status"].as_str(), Some("queued" | "working" | "waiting")) {
                run["status"] = Value::String("interrupted".into());
            }
        }
        Ok(task)
    }
}

/// Exact saved interruption shown to the user before acknowledgement.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SitesInterruptedReview {
    pub site_id: String,
    pub prompt_id: String,
    pub display_prompt: String,
    pub status: &'static str,
    token: String,
    #[serde(skip)]
    revision: Option<[u8; 32]>,
    #[serde(skip)]
    task: Value,
    #[serde(skip)]
    receipt: Value,
}
impl SitesInterruptedReview {
    pub fn token(&self) -> &str { &self.token }
}

// The first registration is a local, never-dispatched transaction. This
// witness is durable before its uniquely staged directory gets its stable
// name. A retry may finish that exact registration, but cannot adopt a
// pre-existing directory or guess a project/task from a title.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Registration {
    version: u32,
    site_id: String,
    project_id: String,
    task_id: String,
    title: String,
    stage: String,
    volume: u64,
    file: u64,
    package_sha256: String,
}
impl Registration {
    fn identity(&self) -> Identity { Identity { volume:self.volume, file:self.file } }
    fn validate(&self, site: &str) -> Result<(), ProfileError> {
        if self.version != 1 || self.site_id != site || !work_item_uuid(&self.site_id)
            || !work_item_uuid(&self.project_id) || !work_item_uuid(&self.task_id)
            || !work_item_uuid(&self.stage) || !valid_text(&self.title,160,true)
            || self.package_sha256.len() != 64 || !self.package_sha256.bytes().all(|b|
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        { return Err(ProfileError::InvalidRequest); }
        Ok(())
    }
    fn record(&self) -> SitesGenerationRecord {
        SitesGenerationRecord {site_id:self.site_id.clone(), project_id:self.project_id.clone(),
            task_id:self.task_id.clone(), title:self.title.clone(), prompts:SitesPromptMappings::default()}
    }
}
/// A confined owner for the original Sites generation store. Its profile
/// lease keeps the source roots pinned; every child is opened without reparse.
pub struct SitesGenerationOwner {
    roots: OrdinarySourceRoots,
    fenced: bool,
    recovered: bool,
    active: Option<ActiveGeneration>,
    recovery_token: Option<String>,
}
impl Drop for SitesGenerationOwner {
    fn drop(&mut self) {
        self.roots.profile.sites_history_in_use.store(false, std::sync::atomic::Ordering::Release);
    }
}
struct ActiveGeneration {
    site: String,
    prompt: String,
    revision: [u8; 32],
}
impl SitesGenerationOwner {
    pub fn open(profile: Arc<OrdinaryProfile>) -> Result<Self, ProfileError> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        roots.revalidate()?;
        // Recovery must never classify another live actor's receipt as interrupted.
        if roots.profile.sites_history_in_use.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return Err(ProfileError::InvalidRequest);
        }
        Ok(Self { roots, fenced: false, recovered: false, active: None, recovery_token: None })
    }

    /// Registers the original controller association and records the display
    /// prompt before publishing a durable queued intent. The caller may start
    /// a provider request only after this method returns the prompt ID.
    pub fn begin(&mut self, site_id: &str, title: &str, display: &str, prompt: &str, deadline: Instant) -> Result<String, ProfileError> {
        if self.active.is_some() || self.recovery_token.is_some() || !work_item_uuid(site_id) || !valid_text(title, 160, true)
            || !valid_text(display, 12000, true) || !valid_text(prompt, 16000, true)
            || Instant::now() >= deadline
        {
            return Err(ProfileError::InvalidRequest);
        }
        require_no_unconfirmed_recovery(self)?;
        {
            let flag = self.roots.profile.sites_generation_unconfirmed.try_lock()
                .map_err(|_| ProfileError::InvalidRequest)?;
            if *flag { return Err(ProfileError::InvalidRequest); }
        }
        let (revision, mut manifest) = self.read_manifest()?;
        let previous = manifest.record(site_id).cloned();
        // Fail before changing manifest or workspace if the selected site has
        // an unknown unacknowledged receipt.
        if previous.is_some() && self.read_transcript_with_blocker(&manifest, site_id, deadline)?.1.is_some() {
            return Err(ProfileError::InvalidRequest);
        }
        if previous.is_none() && manifest.records.len() >= 200 {
            return Err(ProfileError::InvalidRequest);
        }
        // The original project association is persistent. The actual model
        // runs in a separately prepared disposable workspace.
        let (sites, workspace, package, registration) = if previous.is_some() {
            let (sites, workspace, package) = self.managed_workspace(site_id)?;
            (sites, workspace, package, None)
        } else {
            let (sites, workspace, package, registration) = self.first_workspace(site_id,title)?;
            (sites, workspace, package, Some(registration))
        };
        let projects_path = dos_path(&sites.file)?;
        let workspace_path = dos_path(&workspace.file)?;
        let existing_controller = !manifest.records.is_empty();
        if !self.recovered {
            let recovered = db::with_controller_db(self, !existing_controller, &projects_path, deadline, |connection| {
                db::recover_interrupted(connection, &timestamp(connection)?)
            });
            if let Err(error) = recovered {
                self.fenced = true;
                return Err(error);
            }
            self.recovered = true;
        }
        let (record, stored_root) = if let Some(record) = previous {
            let stored = db::with_controller_db(self, false, &projects_path, deadline, |connection| {
                db::project_root(connection, &record.project_id, &record.task_id)
            })?;
            self.check_workspace(&workspace, &stored)?;
            (record, stored)
        } else {
            let record = registration.as_ref().ok_or(ProfileError::IdentityChanged)?.record();
            self.ensure_source_object(&package)?;
            let registered = db::with_controller_db(self, true, &projects_path, deadline, |connection| {
                db::register(connection, site_id, &record.project_id, &record.task_id,
                    &workspace_path, &record.title, &package, &timestamp(connection)?)
            });
            if let Err(error) = registered {
                self.fenced = true;
                return Err(error);
            }
            manifest.records.push(record.clone());
            (record, workspace_path)
        };
        let prompt_id = random_uuid()?;
        manifest.active_id = Some(site_id.to_owned());
        manifest.records.iter_mut().find(|record| record.site_id == site_id)
            .ok_or(ProfileError::MissingEntry)?.title = title.to_owned();
        manifest.remember_prompt(site_id, &prompt_id, display)?;
        if Instant::now() >= deadline { return Err(ProfileError::IdentityChanged); }
        // A failed registration-to-manifest handoff preserves the controller
        // rows and workspace. It must not trigger an external dispatch.
        self.write_manifest(revision, &manifest)?;
        let (revision, saved) = self.read_manifest()?;
        if saved.encode()? != manifest.encode()? { return Err(ProfileError::IdentityChanged); }
        self.clear_registration(&record,&workspace)?;
        self.check_workspace(&workspace, &stored_root)?;
        let queued = db::with_controller_db(self, false, &projects_path, deadline, |connection| {
            db::prepare_run(connection, &record.project_id, &record.task_id, &stored_root,
                &prompt_id, prompt, &timestamp(connection)?)
        });
        if let Err(error) = queued {
            self.fenced = true;
            return Err(error);
        }
        self.active = Some(ActiveGeneration { site: site_id.to_owned(), prompt: prompt_id.clone(),
            revision: revision.ok_or(ProfileError::IdentityChanged)? });
        Ok(prompt_id)
    }

    /// Settles only the active invocation owned by this instance. Historical
    /// or foreign completions cannot be used to settle or replay a request.
    pub fn finish(&mut self, site_id: &str, prompt_id: &str, status: &str, response: Option<&str>, deadline: Instant) -> Result<(), ProfileError> {
        self.finish_with_delta(site_id,prompt_id,status,response,None,deadline)
    }

    pub fn finish_with_delta(&mut self, site_id: &str, prompt_id: &str, status: &str, response: Option<&str>, delta: Option<&SitesGenerationDelta>, deadline: Instant) -> Result<(), ProfileError> {
        require_no_unconfirmed_recovery(self)?;
        let active = self.active.as_ref().ok_or(ProfileError::InvalidRequest)?;
        if active.site != site_id || active.prompt != prompt_id
            || !matches!(status, "completed" | "failed" | "cancelled" | "unknown" | "interrupted" | "rejected")
            || response.is_some_and(|value| !valid_text(value, 16000, false))
            || delta.is_some_and(|delta| status != "completed" || !delta.valid_for(site_id,prompt_id))
            || Instant::now() >= deadline
        {
            return Err(ProfileError::InvalidRequest);
        }
        let (revision, manifest) = self.read_manifest()?;
        if revision != Some(active.revision) || manifest.active_id.as_deref() != Some(site_id) {
            return Err(ProfileError::IdentityChanged);
        }
        let record = manifest.record(site_id).ok_or(ProfileError::IdentityChanged)?;
        if record.prompts.get(prompt_id).is_none() {
            return Err(ProfileError::IdentityChanged);
        }
        let (sites, workspace, _) = self.managed_workspace(site_id)?;
        let projects_path = dos_path(&sites.file)?;
        let result = db::with_controller_db(self, false, &projects_path, deadline, |connection| {
            let root = db::project_root(connection, &record.project_id, &record.task_id)?;
            self.check_workspace(&workspace, &root).map_err(|_| rusqlite::Error::InvalidQuery)?;
            db::finish_run(connection, &record.task_id, prompt_id, status, response, &timestamp(connection)?)?;
            if let Some(delta) = delta {
                db::retain_bundle_delta(connection,&record.task_id,prompt_id,&root,delta)?;
            }
            Ok(())
        });
        if let Err(error) = result {
            self.fenced = true;
            return Err(error);
        }
        self.active = None;
        Ok(())
    }

    fn managed_workspace(&self, site_id: &str) -> Result<(DirectoryLease, DirectoryLease, Vec<u8>), ProfileError> {
        self.roots.revalidate()?;
        let projects = &self.roots.handles.directories[1];
        let sites = open_child(projects,"sites",false)?;
        let workspace = open_child(&sites,&format!("site-{site_id}"),false)?;
        let package = registration_package(&workspace,site_id)?;
        self.roots.revalidate()?;
        Ok((sites,workspace,package))
    }

    fn first_workspace(&self, site_id: &str, title: &str)
        -> Result<(DirectoryLease, DirectoryLease, Vec<u8>, Registration), ProfileError> {
        let projects = &self.roots.handles.directories[1];
        self.roots.revalidate()?;
        let sites = open_child(projects,"sites",true)?;
        let generation = self.directory(true)?;
        let parent = &generation[1];
        let stable = format!("site-{site_id}");
        let registration = match read_registration(parent,site_id)? {
            Some((record,_,_)) => record,
            None => {
                // An arbitrary stable directory is never adopted. A crash
                // before the witness is durable may leave only an unused
                // random staging directory; a new attempt can stage afresh.
                match open_render_directory(&sites.file,&stable,false) {
                    Err(ProfileError::MissingEntry) => (),
                    Ok(_) => return Err(ProfileError::Collision),
                    Err(error) => return Err(error),
                }
                let stage = random_uuid()?;
                let name = format!("site-stage-{stage}");
                let directory = DirectoryLease::from_file(open_render_directory(&sites.file,&name,true)?)?;
                check_parent(&sites.facts,&directory.facts)?;
                let bytes = serde_json::to_vec(&serde_json::json!({
                    "name":format!("musebench-site-{site_id}"),"private":true,"scripts":{}
                })).map_err(|_| ProfileError::CreationFailed)?;
                let mut file = open_relative(&directory.file,"package.json",true,true)?;
                check_regular(&file,file_identity(&file)?)?;
                file.write_all(&bytes).and_then(|_|file.sync_all()).map_err(|_|ProfileError::CreationFailed)?;
                drop(file);
                if registration_package(&directory,site_id)? != bytes { return Err(ProfileError::IdentityChanged); }
                let record = Registration {version:1,site_id:site_id.into(),project_id:random_uuid()?,task_id:random_uuid()?,
                    title:title.into(),stage,volume:directory.facts.identity.volume,file:directory.facts.identity.file,
                    package_sha256:format!("{:x}",Sha256::digest(&bytes))};
                publish_registration(parent,&record)?;
                record
            }
        };
        registration.validate(site_id)?;
        let workspace = match open_child(&sites,&stable,false) {
            Ok(directory) => directory,
            Err(ProfileError::MissingEntry) => {
                let stage = format!("site-stage-{}",registration.stage);
                let held = DirectoryLease::from_file(open_relative_for_delete(&sites.file,&stage,false)?)?;
                check_parent(&sites.facts,&held.facts)?;
                if held.facts.identity != registration.identity()
                    || format!("{:x}",Sha256::digest(registration_package(&held,site_id)?)) != registration.package_sha256
                { return Err(ProfileError::IdentityChanged); }
                self.roots.revalidate()?;
                held.revalidate()?;
                super::fresh_controller::rename_new(&held.file,&stable)?;
                drop(held);
                open_child(&sites,&stable,false)?
            }
            Err(error) => return Err(error),
        };
        if workspace.facts.identity != registration.identity() { return Err(ProfileError::IdentityChanged); }
        let package = registration_package(&workspace,site_id)?;
        if format!("{:x}",Sha256::digest(&package)) != registration.package_sha256 {
            return Err(ProfileError::IdentityChanged);
        }
        workspace.revalidate()?;
        self.roots.revalidate()?;
        Ok((sites,workspace,package,registration))
    }

    fn clear_registration(&self, record: &SitesGenerationRecord, workspace: &DirectoryLease) -> Result<(), ProfileError> {
        let dirs = self.directory(false)?;
        let parent = &dirs[1];
        let Some((witness,raw,identity)) = read_registration(parent,&record.site_id)? else { return Ok(()); };
        if witness.project_id != record.project_id || witness.task_id != record.task_id
            || witness.identity() != workspace.facts.identity
            || format!("{:x}",Sha256::digest(registration_package(workspace,&record.site_id)?)) != witness.package_sha256
        { return Err(ProfileError::IdentityChanged); }
        let name = registration_name(&record.site_id);
        let file = open_relative_for_delete(&parent.file,&name,true)?;
        check_regular(&file,identity)?;
        let mut bytes = Vec::new();
        (&file).take(4097).read_to_end(&mut bytes).map_err(|_|ProfileError::IdentityChanged)?;
        if bytes != raw { return Err(ProfileError::IdentityChanged); }
        workspace.revalidate()?;
        parent.revalidate()?;
        self.roots.revalidate()?;
        mark_delete_on_close(&file)?;
        drop(file);
        if read_registration(parent,&record.site_id)?.is_some() { return Err(ProfileError::IdentityChanged); }
        Ok(())
    }
    fn check_workspace(&self, expected: &DirectoryLease, root: &str) -> Result<(), ProfileError> {
        let workspace = self.roots.hold_project_workspace(root)?;
        expected.revalidate()?;
        if workspace.held.last().map(|lease| lease.facts.identity) != Some(expected.facts.identity) {
            return Err(ProfileError::IdentityChanged);
        }
        self.roots.revalidate()
    }
    fn ensure_source_object(&self, package: &[u8]) -> Result<(), ProfileError> {
        let directories = self.controller_directory(false)?;
        let source = open_child(&directories[2], "source-objects", true)?;
        let hash = format!("{:x}", Sha256::digest(package));
        match nt_open_shared(Some(&source.file), &hash, false, true, Some(1)) {
            Ok(file) => {
                check_regular(&file, file_identity(&file)?)?;
                let mut bytes = Vec::new();
                file.take(4097).read_to_end(&mut bytes).map_err(|_| ProfileError::IdentityChanged)?;
                if bytes != package { return Err(ProfileError::IdentityChanged); }
            }
            Err(ProfileError::MissingEntry) => {
                let name = format!("source-stage-{}.tmp",random_uuid()?);
                let mut file = nt_open_shared_inner(Some(&source.file),&name,true,true,Some(1),true)?;
                let identity = file_identity(&file)?;
                check_regular(&file,identity)?;
                file.write_all(package).and_then(|_|file.sync_all()).map_err(|_|ProfileError::CreationFailed)?;
                source.revalidate()?;
                super::fresh_controller::rename_new(&file,&hash)?;
                drop(file);
                let verified = nt_open_shared(Some(&source.file),&hash,false,true,Some(1))?;
                check_regular(&verified,identity)?;
                let mut bytes = Vec::new();
                verified.take(4097).read_to_end(&mut bytes).map_err(|_|ProfileError::IdentityChanged)?;
                if bytes != package { return Err(ProfileError::IdentityChanged); }
            }
            Err(error) => return Err(error),
        }
        source.revalidate()?;
        self.roots.revalidate()
    }
    fn directory(&self, create: bool) -> Result<[DirectoryLease; 2], ProfileError> {
        if self.fenced { return Err(ProfileError::IdentityChanged); }
        self.roots.revalidate()?;
        let root = &self.roots.handles.directories[0];
        let sites = open_child(root, "sites", create)?;
        let generation = open_child(&sites, "generation", create)?;
        self.roots.revalidate()?;
        Ok([sites, generation])
    }
    pub(super) fn recovery_generation_directory(&self) -> Result<[DirectoryLease; 2], ProfileError> {
        self.directory(false)
    }
    pub(super) fn recovery_profile(&self) -> Arc<OrdinaryProfile> {
        self.roots.profile.clone()
    }
    pub(super) fn recovery_roots_current(&self) -> Result<(), ProfileError> {
        self.roots.revalidate()
    }
    pub(super) fn controller_directory(&self, create: bool) -> Result<[DirectoryLease; 3], ProfileError> {
        let [sites, generation] = self.directory(create)?;
        let controller = open_child(&generation, "controller", create)?;
        Ok([sites, generation, controller])
    }
    pub fn read_manifest(&self) -> Result<(Option<[u8; 32]>, SitesGenerationManifest), ProfileError> {
        require_no_unconfirmed_recovery(self)?;
        self.read_manifest_inner()
    }
    fn read_manifest_inner(&self) -> Result<(Option<[u8; 32]>, SitesGenerationManifest), ProfileError> {
        let directory = match self.directory(false) {
            Ok(directory) => directory,
            Err(ProfileError::MissingEntry) => return Ok((None, SitesGenerationManifest::default())),
            Err(error) => return Err(error),
        };
        let bytes = read_manifest_bytes(&directory[1])?;
        self.roots.revalidate()?;
        match bytes {
            Some(bytes) => Ok((Some(Sha256::digest(&bytes).into()), SitesGenerationManifest::decode(&bytes)?)),
            None => Ok((None, SitesGenerationManifest::default())),
        }
    }
    pub fn write_manifest(&mut self, expected: Option<[u8; 32]>, manifest: &SitesGenerationManifest) -> Result<(), ProfileError> {
        if self.recovery_token.is_some() { return Err(ProfileError::InvalidRequest); }
        require_no_unconfirmed_recovery(self)?;
        let bytes = manifest.encode()?;
        let (current, _) = self.read_manifest()?;
        if current != expected { return Err(ProfileError::IdentityChanged); }
        let directory = self.directory(true)?;
        let parent = &directory[1];
        let mut random = [0; 16];
        getrandom::fill(&mut random).map_err(|_| ProfileError::EntropyUnavailable)?;
        let temporary = format!(".site-{:032x}.tmp", u128::from_be_bytes(random));
        let mut file = nt_open_shared_inner(Some(&parent.file), &temporary, true, true, Some(1), true)?;
        let stage = (|| {
            let id = file_identity(&file)?;
            check_regular(&file, id)?;
            file.write_all(&bytes).and_then(|_| file.sync_all()).map_err(|_| ProfileError::CreationFailed)?;
            let current = read_manifest_bytes(parent)?;
            if current.as_ref().map(|bytes| <[u8; 32]>::from(Sha256::digest(bytes))) != expected {
                return Err(ProfileError::IdentityChanged);
            }
            self.roots.revalidate()?;
            parent.revalidate()?;
            Ok(id)
        })();
        let id = match stage {
            Ok(id) => id,
            Err(error) => { let _ = mark_delete_on_close(&file); return Err(error); }
        };
        self.fenced = true;
        let name: Vec<u16> = "manifest.json".encode_utf16().collect();
        let mut info = ManifestRename { replace: u8::from(expected.is_some()), root: std::ptr::null_mut(),
            name_bytes: (name.len() * 2) as u32, name: [0; 64] };
        info.name[..name.len()].copy_from_slice(&name);
        let mut io = IoStatusBlock { status_or_pointer: 0, information: 0 };
        let status = unsafe { NtSetInformationFile(file.as_raw_handle(), &mut io,
            &info as *const _ as *const c_void, std::mem::size_of::<ManifestRename>() as u32, 10) };
        drop(file);
        if status != 0 || io.status_or_pointer as i32 != 0 { return Err(ProfileError::IdentityChanged); }
        let verify = nt_open_shared(Some(&parent.file), "manifest.json", false, true, Some(1))?;
        check_regular(&verify, id)?;
        drop(verify);
        if read_manifest_bytes(parent)?.as_deref() != Some(bytes.as_slice()) {
            return Err(ProfileError::IdentityChanged);
        }
        self.roots.revalidate()?;
        self.fenced = false;
        Ok(())
    }
    pub fn read_transcript(&self, manifest: &SitesGenerationManifest, site_id: &str, deadline: Instant) -> Result<Option<Value>, ProfileError> {
        self.read_transcript_inner(manifest, site_id, deadline, false).map(|(task, _, _)| task)
    }

    /// Observe the same closed, owner-bound task used to display saved history.
    /// The blocker is descriptive; neither reading it nor displaying it grants
    /// authority to clear an unknown receipt or start another request.
    pub fn read_transcript_with_blocker(&self, manifest: &SitesGenerationManifest, site_id: &str, deadline: Instant) -> Result<(Option<Value>, Option<&'static str>), ProfileError> {
        self.read_transcript_inner(manifest, site_id, deadline, true).map(|(task, blocker, _)| (task, blocker))
    }

    pub fn review_interrupted(&self, site_id: &str, deadline: Instant) -> Result<Option<SitesInterruptedReview>, ProfileError> {
        if self.active.is_some() || !work_item_uuid(site_id) {
            return Err(ProfileError::InvalidRequest);
        }
        let (_, manifest) = self.read_manifest()?;
        self.read_transcript_inner(&manifest, site_id, deadline, true).map(|(_, _, review)| review)
    }

    /// Save acknowledgement of the reviewed unknown result. Process ownership
    /// remains independent: the runtime latch is acquired but never reset.
    pub fn acknowledge_interrupted(&mut self, review: &SitesInterruptedReview, deadline: Instant) -> Result<(), ProfileError> {
        if self.active.is_some() || self.recovery_token.is_some() || Instant::now() >= deadline {
            return Err(ProfileError::InvalidRequest);
        }
        require_no_unconfirmed_recovery(self)?;
        let fresh = self.review_interrupted(&review.site_id, deadline)?.ok_or(ProfileError::IdentityChanged)?;
        if fresh.token != review.token || fresh.prompt_id != review.prompt_id
            || fresh.display_prompt != review.display_prompt || fresh.status != review.status
        { return Err(ProfileError::IdentityChanged); }
        let (revision, manifest) = self.read_manifest()?;
        if revision != fresh.revision { return Err(ProfileError::IdentityChanged); }
        let record = manifest.record(&fresh.site_id).ok_or(ProfileError::IdentityChanged)?;
        let (sites, workspace, _) = self.managed_workspace(&fresh.site_id)?;
        let projects_path = dos_path(&sites.file)?;
        let result = {
            let _ownership = self.roots.profile.sites_generation_unconfirmed.try_lock()
                .map_err(|_| ProfileError::InvalidRequest)?;
            db::with_controller_db(self, false, &projects_path, deadline, |connection| {
                let root = db::project_root(connection, &record.project_id, &record.task_id)?;
                self.check_workspace(&workspace, &root).map_err(|_| rusqlite::Error::InvalidQuery)?;
                if self.read_manifest().map_err(|_| rusqlite::Error::InvalidQuery)?.0 != revision {
                    return Err(rusqlite::Error::InvalidQuery);
                }
                db::acknowledge_interrupted(connection, &record.project_id, &record.task_id, &root,
                    &fresh.prompt_id, &fresh.receipt, &fresh.task, &timestamp(connection)?)
            })
        };
        let result = result.and_then(|()| {
            if self.read_manifest()?.0 != revision || Instant::now() >= deadline {
                return Err(ProfileError::IdentityChanged);
            }
            workspace.revalidate()?;
            self.roots.revalidate()
        });
        if result.is_err() { self.fenced = true; }
        result
    }

    fn read_transcript_inner(&self, manifest: &SitesGenerationManifest, site_id: &str, deadline: Instant, diagnose: bool) -> Result<(Option<Value>, Option<&'static str>, Option<SitesInterruptedReview>), ProfileError> {
        require_no_unconfirmed_recovery(self)?;
        let process_blocker = if diagnose { match self.roots.profile.sites_generation_unconfirmed.try_lock() {
            Ok(flag) if *flag => Some("Previous Muse cleanup could not be confirmed. New generation is blocked. Inspect the saved draft; the earlier request will not be retried."),
            Ok(_) => None,
            Err(std::sync::TryLockError::WouldBlock) => Some("A Muse operation still owns the generation process. Wait until it finishes or stops."),
            Err(std::sync::TryLockError::Poisoned(_)) => Some("Muse process ownership could not be verified. New generation is blocked."),
        }} else { None };
        manifest.validate()?;
        let (revision, current_manifest) = self.read_manifest()?;
        if current_manifest.encode()? != manifest.encode()? {
            return Err(ProfileError::IdentityChanged);
        }
        let Some(record) = manifest.record(site_id) else { return Ok((None, process_blocker, None)); };
        let dirs = self.controller_directory(false)?;
        let parent = &dirs[2];
        let database = nt_open_shared(Some(&parent.file), "musebench.sqlite", false, true, Some(1))?;
        let identity = file_identity(&database)?;
        check_regular(&database, identity)?;
        require_clean_wal(parent)?;
        let path = normalized_path(&database, 0)?;
        let mut uri = url::Url::from_file_path(path.strip_prefix(r"\\?\").unwrap_or(&path))
            .map_err(|_| ProfileError::IdentityChanged)?;
        uri.set_query(Some("mode=ro&immutable=1"));
        let mut connection = Connection::open_with_flags(uri.as_str(), OpenFlags::SQLITE_OPEN_URI |
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).map_err(|_| ProfileError::IdentityChanged)?;
        connection.progress_handler(1000, Some(move || Instant::now() >= deadline)).map_err(|_| ProfileError::IdentityChanged)?;
        connection.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA query_only=ON;BEGIN")
            .map_err(|_| ProfileError::IdentityChanged)?;
        let rows: Option<(String, String)> = connection.query_row(
            "SELECT pr.json,tr.json FROM projects pr,tasks tr WHERE pr.id=?1 AND tr.id=?2
             AND length(CAST(pr.json AS BLOB))<=?3 AND length(CAST(tr.json AS BLOB))<=?3",
            params![record.project_id,record.task_id,TASK_LIMIT as i64], |row| Ok((row.get(0)?,row.get(1)?)))
            .optional().map_err(|_| ProfileError::IdentityChanged)?;
        let (project, task) = rows.ok_or(ProfileError::IdentityChanged)?;
        let project: Value = serde_json::from_str(&project).map_err(|_| ProfileError::IdentityChanged)?;
        let task: Value = serde_json::from_str(&task).map_err(|_| ProfileError::IdentityChanged)?;
        let workspace = self.roots.hold_project_workspace(project["root"].as_str().ok_or(ProfileError::IdentityChanged)?)?;
        let projects = &self.roots.handles.directories[1];
        let sites = open_child(projects, "sites", false)?;
        let expected = open_child(&sites, &format!("site-{}", record.site_id), false)?;
        if workspace.held.last().map(|lease| lease.facts.identity) != Some(expected.facts.identity) {
            return Err(ProfileError::IdentityChanged);
        }
        let mut projected = manifest.project_transcript(site_id, &project, &task)?;
        if let Some(fields)=projected.as_object_mut(){fields.remove("sitesBundleDelta");}
        let delta = db::latest_bundle_delta(&connection,site_id,&record.project_id,&record.task_id,
            project["root"].as_str().ok_or(ProfileError::IdentityChanged)?,&task);
        let delta_unavailable = delta.is_err();
        if let Ok(Some(delta)) = delta {
            if record.prompts.get(&delta.prompt_id).is_some() {
                projected["sitesBundleDelta"] = serde_json::to_value(delta).map_err(|_|ProfileError::IdentityChanged)?;
            }
        }
        let unknown = diagnose && db::unresolved(&connection, &record.task_id)
            .map_err(|_| ProfileError::IdentityChanged)?;
        let review = if unknown && self.active.is_none() {
            let candidate = db::review_interrupted(&connection, &record.project_id, &record.task_id, &task)
                .map_err(|_| ProfileError::IdentityChanged)?;
            candidate.and_then(|(prompt_id, receipt)| {
                let display_prompt = record.prompts.get(&prompt_id)?.to_owned();
                if !work_item_uuid(&prompt_id) || !valid_text(&display_prompt, 12000, true) { return None; }
                let binding = serde_json::to_vec(&(self.roots.profile.path.to_string_lossy(), revision,
                    site_id, &prompt_id, &display_prompt, &task, &receipt)).ok()?;
                Some(SitesInterruptedReview { site_id: site_id.to_owned(), prompt_id, display_prompt,
                    status: "interrupted", token: format!("{:x}", Sha256::digest(binding)), revision,
                    task: task.clone(), receipt })
            })
        } else { None };
        let blocker = process_blocker.or_else(|| unknown.then_some(
            "The earlier site build has an unknown outcome. New generation is blocked. Inspect the saved draft; the earlier request will not be retried.",
        )).or_else(|| (diagnose && delta_unavailable).then_some(
            "The latest site change record could not be verified. The transcript remains available; reopen the project to review it before generating again.",
        ));
        connection.close().map_err(|_| ProfileError::IdentityChanged)?;
        require_clean_wal(parent)?;
        self.roots.revalidate()?;
        if Instant::now() >= deadline || self.read_manifest()?.0 != revision {
            return Err(ProfileError::IdentityChanged);
        }
        Ok((Some(projected), blocker, review))
    }
}

fn open_child(parent: &DirectoryLease, name: &str, create: bool) -> Result<DirectoryLease, ProfileError> {
    parent.revalidate()?;
    let file = match open_render_directory(&parent.file, name, false) {
        Err(ProfileError::MissingEntry) if create => open_render_directory(&parent.file, name, true)?,
        result => result?,
    };
    let directory = DirectoryLease::from_file(file)?;
    check_parent(&parent.facts, &directory.facts)?;
    Ok(directory)
}
fn registration_name(site_id: &str) -> String { format!("registration-{site_id}.json") }

fn registration_package(directory: &DirectoryLease, site_id: &str) -> Result<Vec<u8>, ProfileError> {
    let expected = serde_json::json!({"name":format!("musebench-site-{site_id}"),"private":true,"scripts":{}});
    let file = nt_open_shared(Some(&directory.file),"package.json",false,true,Some(1))?;
    check_regular(&file,file_identity(&file)?)?;
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes).map_err(|_|ProfileError::IdentityChanged)?;
    if bytes.len()>4096 || serde_json::from_slice::<Value>(&bytes).ok().as_ref()!=Some(&expected) {
        return Err(ProfileError::IdentityChanged);
    }
    directory.revalidate()?;
    Ok(bytes)
}

fn read_registration(parent: &DirectoryLease, site: &str)
    -> Result<Option<(Registration, Vec<u8>, Identity)>, ProfileError> {
    if !work_item_uuid(site) { return Err(ProfileError::InvalidRequest); }
    parent.revalidate()?;
    let file = match nt_open_shared(Some(&parent.file),&registration_name(site),false,true,Some(1)) {
        Ok(file) => file,
        Err(ProfileError::MissingEntry) => return Ok(None),
        Err(error) => return Err(error),
    };
    let identity = file_identity(&file)?;
    check_regular(&file,identity)?;
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes).map_err(|_|ProfileError::IdentityChanged)?;
    if bytes.len()>4096 { return Err(ProfileError::InvalidRequest); }
    let record: Registration = serde_json::from_slice(&bytes).map_err(|_|ProfileError::InvalidRequest)?;
    record.validate(site)?;
    parent.revalidate()?;
    Ok(Some((record,bytes,identity)))
}

fn publish_registration(parent: &DirectoryLease, record: &Registration) -> Result<(), ProfileError> {
    record.validate(&record.site_id)?;
    let bytes = serde_json::to_vec(record).map_err(|_|ProfileError::CreationFailed)?;
    if bytes.len()>4096 { return Err(ProfileError::InvalidRequest); }
    let temp = format!("registration-stage-{}.tmp",random_uuid()?);
    let mut stage = nt_open_shared_inner(Some(&parent.file),&temp,true,true,Some(1),true)?;
    let identity = file_identity(&stage)?;
    check_regular(&stage,identity)?;
    stage.write_all(&bytes).and_then(|_|stage.sync_all()).map_err(|_|ProfileError::CreationFailed)?;
    parent.revalidate()?;
    super::fresh_controller::rename_new(&stage,&registration_name(&record.site_id))?;
    drop(stage);
    let (_,saved,actual) = read_registration(parent,&record.site_id)?.ok_or(ProfileError::IdentityChanged)?;
    if saved != bytes || actual != identity { return Err(ProfileError::IdentityChanged); }
    Ok(())
}
fn read_manifest_bytes(parent: &DirectoryLease) -> Result<Option<Vec<u8>>, ProfileError> {
    parent.revalidate()?;
    let file = match nt_open_shared(Some(&parent.file), "manifest.json", false, true, Some(1)) {
        Ok(file) => file,
        Err(ProfileError::MissingEntry) => return Ok(None),
        Err(error) => return Err(error),
    };
    let id = file_identity(&file)?;
    check_regular(&file, id)?;
    let length = file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len();
    if length == 0 || length > MANIFEST_LIMIT as u64 { return Err(ProfileError::InvalidRequest); }
    let mut bytes = Vec::with_capacity(length as usize);
    (&file).take(MANIFEST_LIMIT as u64 + 1).read_to_end(&mut bytes)
        .map_err(|_| ProfileError::IdentityChanged)?;
    if bytes.len() as u64 != length { return Err(ProfileError::IdentityChanged); }
    check_regular(&file, id)?;
    parent.revalidate()?;
    Ok(Some(bytes))
}
fn require_clean_wal(parent: &DirectoryLease) -> Result<(), ProfileError> {
    match open_relative(&parent.file, "musebench.sqlite-wal", false, true) {
        Err(ProfileError::MissingEntry) => Ok(()),
        Ok(file) => {
            check_regular(&file, file_identity(&file)?)?;
            if file.metadata().map_err(|_| ProfileError::IdentityChanged)?.len() > 32 {
                return Err(ProfileError::IdentityChanged);
            }
            Ok(())
        }
        Err(error) => Err(error),
    }
}
#[repr(C)]
struct ManifestRename {
    replace: u8,
    root: *mut c_void,
    name_bytes: u32,
    name: [u16; 64],
}

fn random_uuid() -> Result<String, ProfileError> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| ProfileError::EntropyUnavailable)?;
    random[6] = (random[6] & 0x0f) | 0x40;
    random[8] = (random[8] & 0x3f) | 0x80;
    let hex = format!("{:032x}", u128::from_be_bytes(random));
    Ok(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}
fn timestamp(connection: &Connection) -> rusqlite::Result<String> {
    connection.query_row("SELECT strftime('%Y-%m-%dT%H:%M:%fZ','now')", [], |row| row.get(0))
}
fn dos_path(file: &File) -> Result<String, ProfileError> {
    let path = normalized_path(file, 0)?;
    Ok(path.strip_prefix(r"\\?\").ok_or(ProfileError::IdentityChanged)?.to_owned())
}
