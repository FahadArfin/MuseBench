// Explicit local SQLite recovery of the private Sites controller. The source
// is captured and reviewed before any live SQLite recovery; model execution,
// receipt acknowledgement and draft publication remain separate operations.
use super::*;
use super::super::ordinary_sites_recovery_db as recovery_db;
use super::super::ordinary_sites_recovery_files::SitesRecoveryFiles;
use std::collections::BTreeMap;

struct AssociationSnapshot {
    associations: Vec<recovery_db::RecoveryAssociation>,
    binding: [u8; 32],
    held: Vec<DirectoryLease>,
}
impl AssociationSnapshot {
    fn revalidate(&self) -> Result<(), ProfileError> {
        for directory in &self.held { directory.revalidate()?; }
        Ok(())
    }
}

/// Retains exact private evidence and the separate staged recovery copy.
/// It can be used only by the owner that issued this single-use token.
pub struct SitesControllerRecoveryReview {
    files: SitesRecoveryFiles,
    associations: AssociationSnapshot,
    state: recovery_db::RecoveryState,
    clean_sha256: [u8; 32],
    token: String,
    summary: String,
}
impl SitesControllerRecoveryReview {
    pub fn token(&self) -> &str { &self.token }
    pub fn summary(&self) -> &str { &self.summary }
}

fn bind_field(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}
fn bind_identity(hash: &mut Sha256, identity: Identity) {
    hash.update(identity.volume.to_le_bytes());
    hash.update(identity.file.to_le_bytes());
}

impl SitesGenerationOwner {
    fn recovery_associations(&self, deadline: Instant) -> Result<AssociationSnapshot, ProfileError> {
        self.roots.revalidate()?;
        let (revision, manifest) = self.read_manifest_inner()?;
        let [sites_data, generation] = self.directory(false)?;
        let mut witnesses = BTreeMap::new();
        let mut count = 0;
        for entry in std::fs::read_dir(&generation.facts.guid_path).map_err(|_| ProfileError::IdentityChanged)? {
            count += 1;
            if count > 4096 || Instant::now() >= deadline { return Err(ProfileError::InvalidRequest); }
            let name = entry.map_err(|_| ProfileError::IdentityChanged)?.file_name()
                .into_string().map_err(|_| ProfileError::IdentityChanged)?;
            let lower = name.to_ascii_lowercase();
            if !lower.starts_with("registration-") || !lower.ends_with(".json") { continue; }
            let id = name.strip_prefix("registration-").and_then(|s| s.strip_suffix(".json"))
                .filter(|id| work_item_uuid(id)).ok_or(ProfileError::IdentityChanged)?;
            let witness = read_registration(&generation, id)?.ok_or(ProfileError::IdentityChanged)?;
            if witnesses.insert(id.to_owned(), witness).is_some() || witnesses.len() > 200 {
                return Err(ProfileError::IdentityChanged);
            }
        }
        generation.revalidate()?;
        let mut associations = Vec::new();
        let mut held = Vec::new();
        let mut hash = Sha256::new();
        hash.update(b"MuseBench Sites controller recovery associations v1");
        bind_field(&mut hash, &manifest.encode()?);
        if let Some(revision) = revision { bind_field(&mut hash, &revision); } else { bind_field(&mut hash, &[]); }
        bind_identity(&mut hash, generation.facts.identity);
        for (site, (_, bytes, identity)) in &witnesses {
            bind_field(&mut hash, site.as_bytes());
            bind_field(&mut hash, bytes);
            bind_identity(&mut hash, *identity);
        }
        if !manifest.records.is_empty() || !witnesses.is_empty() {
            let sites_projects = open_child(&self.roots.handles.directories[1], "sites", false)?;
            let sites_path = dos_path(&sites_projects.file)?;
            for record in &manifest.records {
                if Instant::now() >= deadline { return Err(ProfileError::InvalidRequest); }
                let workspace = open_child(&sites_projects, &format!("site-{}",record.site_id), false)?;
                let package = registration_package(&workspace, &record.site_id)?;
                if let Some((witness, _, _)) = witnesses.remove(&record.site_id) {
                    if witness.project_id != record.project_id || witness.task_id != record.task_id
                        || witness.identity() != workspace.facts.identity
                        || witness.package_sha256 != format!("{:x}", Sha256::digest(&package))
                    { return Err(ProfileError::IdentityChanged); }
                }
                let root = dos_path(&workspace.file)?;
                self.check_workspace(&workspace,&root)?;
                bind_identity(&mut hash, workspace.facts.identity);
                bind_field(&mut hash, root.as_bytes());
                bind_field(&mut hash, &package);
                associations.push(recovery_db::RecoveryAssociation {
                    site_id:record.site_id.clone(), project_id:record.project_id.clone(),
                    task_id:record.task_id.clone(), title:record.title.clone(), root, package,
                    registered:true, witness:false, workspace_published:true,
                });
                held.push(workspace);
            }
            for (_, (witness, _, _)) in witnesses {
                if Instant::now() >= deadline { return Err(ProfileError::InvalidRequest); }
                let stable = format!("site-{}", witness.site_id);
                let staged = format!("site-stage-{}", witness.stage);
                let optional = |name: &str| match open_child(&sites_projects,name,false) {
                    Ok(workspace) => Ok(Some(workspace)),
                    Err(ProfileError::MissingEntry) => Ok(None),
                    Err(error) => Err(error),
                };
                let (workspace, published) = match (optional(&stable)?, optional(&staged)?) {
                    (Some(workspace), None) => (workspace,true),
                    (None, Some(workspace)) => (workspace,false),
                    _ => return Err(ProfileError::IdentityChanged),
                };
                let package = registration_package(&workspace,&witness.site_id)?;
                if witness.identity() != workspace.facts.identity
                    || witness.package_sha256 != format!("{:x}", Sha256::digest(&package))
                { return Err(ProfileError::IdentityChanged); }
                let root = if published {
                    let root = dos_path(&workspace.file)?;
                    self.check_workspace(&workspace,&root)?;
                    root
                } else {
                    format!("{sites_path}\\{stable}")
                };
                bind_identity(&mut hash, workspace.facts.identity);
                bind_field(&mut hash, root.as_bytes());
                bind_field(&mut hash, &package);
                hash.update([u8::from(published)]);
                associations.push(recovery_db::RecoveryAssociation {
                    site_id:witness.site_id, project_id:witness.project_id, task_id:witness.task_id,
                    title:witness.title, root, package, registered:false, witness:true, workspace_published:published,
                });
                held.push(workspace);
            }
            sites_projects.revalidate()?;
            held.push(sites_projects);
        }
        if associations.len() > 200 || Instant::now() >= deadline || self.read_manifest_inner()?.0 != revision {
            return Err(ProfileError::IdentityChanged);
        }
        let mut projects = HashSet::new();
        let mut tasks = HashSet::new();
        if associations.iter().any(|a| !projects.insert(&a.project_id) || !tasks.insert(&a.task_id)) {
            return Err(ProfileError::IdentityChanged);
        }
        drop(projects);
        drop(tasks);
        self.roots.revalidate()?;
        held.extend([sites_data,generation]);
        let snapshot = AssociationSnapshot { associations, binding:hash.finalize().into(), held };
        snapshot.revalidate()?;
        Ok(snapshot)
    }

    fn matches_recovery_associations(&self, reviewed: &AssociationSnapshot, deadline: Instant) -> Result<(), ProfileError> {
        reviewed.revalidate()?;
        if self.recovery_associations(deadline)?.binding != reviewed.binding {
            return Err(ProfileError::IdentityChanged);
        }
        self.roots.revalidate()
    }

    fn validate_controller_recovery(
        &self, connection: &Connection, reviewed: &AssociationSnapshot, deadline: Instant,
    ) -> Result<recovery_db::RecoveryState, ProfileError> {
        self.matches_recovery_associations(reviewed,deadline)?;
        let state = recovery_db::validate_recovered(connection,&reviewed.associations,deadline)?;
        // Native dispatch is durably preceded by a matching display-prompt
        // manifest entry. Require that entry for the unsettled receipt so
        // recovery cannot strand a purported dispatch without its review.
        if let Some((site, prompt)) = &state.pending {
            let (_,manifest) = self.read_manifest_inner()?;
            if !manifest.record(site).and_then(|r|r.prompts.get(prompt))
                .is_some_and(|display|valid_text(display,12000,true))
            { return Err(ProfileError::IdentityChanged); }
        }
        Ok(state)
    }

    pub fn review_controller_recovery(&mut self, deadline: Instant) -> Result<Option<SitesControllerRecoveryReview>, ProfileError> {
        if self.fenced || self.active.is_some() || self.recovery_token.is_some() || Instant::now() >= deadline {
            return Err(ProfileError::InvalidRequest);
        }
        require_no_unconfirmed_recovery(self)?;
        let review = {
            let ownership = self.roots.profile.sites_generation_unconfirmed.try_lock()
                .map_err(|_| ProfileError::InvalidRequest)?;
            if *ownership { return Err(ProfileError::InvalidRequest); }
            let Some(mut files) = SitesRecoveryFiles::capture(self,deadline)? else { return Ok(None); };
            let associations = self.recovery_associations(deadline)?;
            let path = files.scratch_db_path()?;
            let (recovered, state) = recovery_db::replay(&path, |boundary| files.verify_scratch_boundary(boundary,deadline), deadline, |connection| {
                self.validate_controller_recovery(connection,&associations,deadline)
            })?;
            let clean_sha256 = files.seal_clean_scratch(deadline)?;
            if <[u8;32]>::from(Sha256::digest(&recovered.bytes)) != clean_sha256
                || recovered.sha256 != format!("{:x}",Sha256::digest(&recovered.bytes))
            { return Err(ProfileError::IdentityChanged); }
            files.verify_source(deadline)?;
            self.matches_recovery_associations(&associations,deadline)?;
            let mut token_hash = Sha256::new();
            token_hash.update(b"MuseBench Sites controller recovery review v1");
            token_hash.update(associations.binding);
            token_hash.update(files.binding_digest());
            token_hash.update(clean_sha256);
            bind_field(&mut token_hash,state.logical_digest.as_bytes());
            let mut nonce = [0u8;32];
            getrandom::fill(&mut nonce).map_err(|_|ProfileError::EntropyUnavailable)?;
            token_hash.update(nonce);
            let token = format!("{:x}",token_hash.finalize());
            let pending = if state.pending.is_some() {
                " A previous build has an unknown outcome and will still require a separate interruption review."
            } else { "" };
            let summary = format!(
                "The private Sites history can be recovered through SQLite from the reviewed local controller files. Verified {} site associations and retained byte-exact original evidence. Recovery is limited to local history. Draft changes and provider requests require separate action.{pending}",
                associations.associations.len()
            );
            files.mark_reviewed()?;
            SitesControllerRecoveryReview { files, associations, state, clean_sha256, token, summary }
        };
        self.recovery_token = Some(review.token.clone());
        Ok(Some(review))
    }

    /// Single-use explicit local commit. A failed or ambiguous live recovery
    /// fences this owner. The durable file-owner marker protects later owners.
    pub fn commit_controller_recovery(&mut self, review: SitesControllerRecoveryReview, deadline: Instant) -> Result<(), ProfileError> {
        if self.fenced || self.active.is_some() || Instant::now() >= deadline
            || self.recovery_token.take().as_deref() != Some(review.token())
        { return Err(ProfileError::InvalidRequest); }
        require_no_unconfirmed_recovery(self)?;
        let SitesControllerRecoveryReview { files, associations, state, clean_sha256, .. } = review;
        let result = {
            let ownership = self.roots.profile.sites_generation_unconfirmed.try_lock()
                .map_err(|_| ProfileError::InvalidRequest)?;
            if *ownership { return Err(ProfileError::InvalidRequest); }
            files.verify_source(deadline)?;
            self.matches_recovery_associations(&associations,deadline)?;
            files.commit(deadline, |path, verify_live| {
                let (recovered, actual) = recovery_db::replay(path, verify_live, deadline, |connection| {
                    let actual = self.validate_controller_recovery(connection,&associations,deadline)?;
                    if actual != state { return Err(ProfileError::IdentityChanged); }
                    Ok(actual)
                })?;
                if actual != state || <[u8;32]>::from(Sha256::digest(&recovered.bytes)) != clean_sha256 {
                    return Err(ProfileError::IdentityChanged);
                }
                self.matches_recovery_associations(&associations,deadline)
            })
        };
        if result.is_err() { self.fenced = true; }
        result
    }
}
