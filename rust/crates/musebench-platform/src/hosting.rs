//! Session-only Netlify hosting. Blocking methods run on a background worker.
//! Only a consumed review can create, publish or restore a site.
mod clipboard;
mod create;
#[cfg(test)]
pub(crate) mod fence;
#[cfg(not(test))]
mod fence;
mod http;
#[cfg(test)]
mod offline;
mod publish;
mod read;
use crate::ordinary_profile::OrdinaryProfile;
pub use clipboard::take_token;
use fence::{PublicationAction as Action, PublicationBinding as Binding};
pub use read::{Account, Deploy, Site, Team};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    sync::Arc,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

type Result<T> = std::result::Result<T, &'static str>;
type Files = BTreeMap<String, Vec<u8>>;
/// Static public path qualification shared with detached Sites migration.
/// This does not authorize hosting or impose provider-specific digest rules.
pub(crate) fn static_public_file_kind(path: &str) -> Option<bool> {
    publish::text_file(path)
}
const STALE: &str = "The account or site changed. Refresh hosting and review the action again.";
const BLOCKED: &str = "A hosting operation is unresolved or its local record is unavailable. Refresh hosting before continuing.";
const UNKNOWN: &str = "The hosting outcome is unknown. Check Netlify before taking any further action. Automatic retries are blocked.";
const PENDING: &str = "The live deployment is not confirmed yet. Refresh hosting to check it without sending another request to publish.";

#[derive(Clone)]
pub struct Session {
    token: Arc<Zeroizing<String>>,
    account: Account,
    teams: Arc<[Team]>,
    sites: Arc<[Site]>,
}

enum Plan {
    Create(Team, String),
    Publish(Site, Files),
    Restore(Site, Deploy),
}

pub struct Review {
    session: Session,
    issued: Instant,
    binding: Binding,
    plan: Plan,
    historical_library_revision: Option<String>,
}

fn hash_fields<'a>(values: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hasher = Sha256::new();
    for value in values {
        hasher.update((value.len() as u64).to_be_bytes());
        hasher.update(value);
    }
    format!("{:x}", hasher.finalize())
}

fn canonical_bundle_hash(files:&Files)->Result<String> {
    let mut manifest:Vec<_>=files.iter().map(|(path,bytes)|(path,bytes.len(),format!("{:x}",Sha256::digest(bytes)))).collect();
    manifest.sort_unstable_by(|a,b|a.0.encode_utf16().cmp(b.0.encode_utf16()));
    let encoded=serde_json::to_vec(&manifest).map_err(|_|STALE)?;
    Ok(format!("{:x}",Sha256::digest(encoded)))
}

fn digest_id(value:&str)->bool {
    value.len()==64 && value.bytes().all(|b|b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Local receipt projection. Only the matching account may inspect this identity.
pub struct PendingStatus {
    pub site_id: String,
    pub remote_id: Option<String>,
    pub action: &'static str,
    pub create_team_id: Option<String>,
    pub create_name: Option<String>,
    pub local_site_id: Option<String>,
    pub local_version_id: Option<String>,
    pub local_version_hash: Option<String>,
    pub local_revision: Option<String>,
}

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct PublicationHistoryEntry {
    pub sequence:u16,
    pub remote_site_id:String,
    pub remote_id:Option<String>,
    pub status:&'static str,
    pub local_version_id:Option<String>,
    pub local_version_hash:Option<String>,
    pub local_revision:Option<String>,
    pub content_sha256:String,
}

#[derive(Clone,Debug,PartialEq,Eq)]
pub struct PublicationHistory {
    pub entries:Vec<PublicationHistoryEntry>,
    pub total:usize,
}

impl Session {
    /// Read-only projection of previously recorded Publish requests, scoped
    /// to the original verified account and exact local site. The history is
    /// receipt evidence, never a claim of today's live deployment pointer.
    pub fn publication_history(&self,profile:&OrdinaryProfile,local_site_id:&str)->Result<PublicationHistory> {
        self.read_publication_history(profile,local_site_id,None,0)
    }

    pub fn publication_history_page(&self,profile:&OrdinaryProfile,local_site_id:&str,expected_total:usize,expected_head:u16,page:usize)->Result<PublicationHistory> {
        self.read_publication_history(profile,local_site_id,Some((expected_total,expected_head)),page)
    }

    fn read_publication_history(&self,profile:&OrdinaryProfile,local_site_id:&str,expected:Option<(usize,u16)>,page:usize)->Result<PublicationHistory> {
        if !fence::version_uuid(local_site_id) || local_site_id.contains(self.token.as_str()) {return Err(STALE);}
        let (records,total,head)=fence::publication_history(profile,&self.account.id,local_site_id,page).map_err(|_|BLOCKED)?;
        if expected.is_some_and(|(count,sequence)|count!=total || head!=Some(sequence)){return Err(STALE);}
        let mut entries=Vec::with_capacity(records.len());
        for record in records {
            let binding=record.binding;
            if [&binding.site_id,&binding.version_id,&binding.content_sha256].iter().any(|value|value.contains(self.token.as_str()))
                || record.remote_id.as_ref().is_some_and(|id|id.contains(self.token.as_str())) {return Err(BLOCKED);}
            let source=binding.historical_version();
            let local_version_id=source.map(|(id,_)|id.to_owned());
            let local_version_hash=source.map(|(_,hash)|hash.to_owned());
            let local_revision=(source.is_none() && digest_id(&binding.version_id)).then(||binding.version_id.clone());
            entries.push(PublicationHistoryEntry {sequence:record.sequence,remote_site_id:binding.site_id,remote_id:record.remote_id,
                status:record.status,local_version_id,local_version_hash,local_revision,content_sha256:binding.content_sha256});
        }
        Ok(PublicationHistory{entries,total})
    }

    pub fn pending_status(&self, profile: &OrdinaryProfile) -> Result<Option<PendingStatus>> {
        let Some(pending) = fence::pending(profile).map_err(|_| BLOCKED)? else {
            return Ok(None);
        };
        if pending.binding.account_id != self.account.id
            || pending.binding.site_id.contains(self.token.as_str())
            || pending
                .remote_id
                .as_ref()
                .is_some_and(|id| id.contains(self.token.as_str()))
        {
            return Err(BLOCKED);
        }
        let publish=matches!(pending.binding.action,Action::Publish);
        let historical=pending.binding.historical_version();
        let (local_site_id,local_version_id,local_version_hash,local_revision)=if publish {
            if pending.binding.local_site_id.contains(self.token.as_str()) || pending.binding.version_id.contains(self.token.as_str()) {return Err(BLOCKED);}
            (Some(pending.binding.local_site_id.clone()),historical.map(|(id,_)|id.to_owned()),historical.map(|(_,hash)|hash.to_owned()),
                (historical.is_none() && digest_id(&pending.binding.version_id)).then(||pending.binding.version_id.clone()))
        }else{(None,None,None,None)};
        let (action, create_team_id, create_name) = match pending.binding.action {
            Action::Create { team_id, name } => {
                if team_id.contains(self.token.as_str()) || name.contains(self.token.as_str()) {
                    return Err(BLOCKED);
                }
                ("Create", Some(team_id), Some(name))
            }
            Action::Restore { .. } => ("Restore", None, None),
            Action::Publish => ("Publish", None, None),
        };
        Ok(Some(PendingStatus {
            site_id: pending.binding.site_id,
            remote_id: pending.remote_id,
            action,
            create_team_id,
            create_name,
            local_site_id,local_version_id,local_version_hash,local_revision,
        }))
    }

    /// A matching name cannot prove who created the site. Leave the intent in place.
    pub fn verify_pending_create(
        &self,
        profile: &OrdinaryProfile,
        site_id: &str,
    ) -> Result<String> {
        let _budget = http::budget(Duration::from_secs(90));
        let pending = self.pending_status(profile)?.ok_or(STALE)?;
        let team = pending.create_team_id.ok_or(STALE)?;
        let name = pending.create_name.ok_or(STALE)?;
        if pending
            .remote_id
            .as_deref()
            .is_some_and(|expected| expected != site_id)
        {
            return Err(STALE);
        }
        let candidate = self.sites.iter().find(|s| s.id == site_id).ok_or(STALE)?;
        self.check_account()?;
        let raw = http::request(
            &self.token,
            "GET",
            &format!("/sites/{site_id}"),
            None,
            false,
        )?;
        let observed = read::parse_site(&raw, &self.token)?;
        if !observed.matches_list_entry(candidate)
            || raw["name"].as_str() != Some(name.as_str())
            || raw["account_id"].as_str() != Some(team.as_str())
        {
            return Err(
                "The selected site does not match the requested team and name. Refresh hosting before checking again.",
            );
        }
        Ok(format!(
            "Site {site_id} currently matches {name} on team {team}. This cannot prove which request created it. The original request remains unresolved."
        ))
    }

    pub fn review_failed_publication(
        &self,
        profile: &OrdinaryProfile,
    ) -> Result<FailedPublicationReview> {
        let pending = fence::pending(profile).map_err(|_| BLOCKED)?.ok_or(STALE)?;
        let review = FailedPublicationReview {
            session: self.clone(),
            pending,
            issued: Instant::now(),
        };
        review.check_failed(profile)?;
        Ok(review)
    }

    pub fn connect(token: String) -> Result<Self> {
        Self::load(Arc::new(Zeroizing::new(token)))
    }
    fn load(token: Arc<Zeroizing<String>>) -> Result<Self> {
        let _scope = http::budget(Duration::from_secs(90));
        let account = read::identity(&token)?;
        let teams = read::teams(&token)?.into();
        let sites = read::sites(&token)?.into();
        Ok(Self {
            token,
            account,
            teams,
            sites,
        })
    }
    pub fn account(&self) -> &Account {
        &self.account
    }
    pub fn sites(&self) -> &[Site] {
        &self.sites
    }
    pub fn teams(&self) -> &[Team] {
        &self.teams
    }
    pub fn refresh(&self) -> Result<Self> {
        let fresh = Self::load(self.token.clone())?;
        if fresh.account.id != self.account.id {
            return Err(STALE);
        }
        Ok(fresh)
    }
    fn check_account(&self) -> Result<()> {
        if read::identity(&self.token)? != self.account {
            return Err(STALE);
        }
        Ok(())
    }
    fn selected(&self, id: &str) -> Result<Site> {
        let expected = self.sites.iter().find(|s| s.id == id).ok_or(STALE)?;
        let current = read::site(&self.token, id)?;
        if !current.matches_list_entry(expected) {
            return Err(STALE);
        }
        Ok(current)
    }

    fn selected_for_mutation(&self, id: &str) -> Result<Site> {
        let expected = self.sites.iter().find(|s| s.id == id).ok_or(STALE)?;
        let current = read::site_for_mutation(&self.token, id)?;
        if !current.matches_list_entry(expected) {
            return Err(STALE);
        }
        Ok(current)
    }
    pub fn deployments(&self, site_id: &str) -> Result<Vec<Deploy>> {
        let _scope = http::budget(Duration::from_secs(90));
        self.selected(site_id)?;
        read::deployments(&self.token, site_id)
    }
    fn review(&self, plan: Plan, binding: Binding) -> Review {
        Review {
            issued: Instant::now(),
            session: self.clone(),
            plan,
            binding,
            historical_library_revision:None,
        }
    }
    pub fn review_create(&self, team_id: &str, name: &str) -> Result<Review> {
        let team = self.teams.iter().find(|t| t.id == team_id).ok_or(STALE)?;
        if !create::valid_name(name) || name.contains(self.token.as_str()) {
            return Err("Enter a valid lowercase Netlify site name.");
        }
        if self.sites.iter().any(|s| s.name == name) {
            return Err("That site is already listed. Select it instead.");
        }
        Ok(self.review(
            Plan::Create(team.clone(), name.into()),
            Binding {
                account_id: self.account.id.clone(),
                local_site_id: "netlify".into(),
                site_id: "new".into(),
                version_id: "remote".into(),
                content_sha256: hash_fields([team_id.as_bytes(), name.as_bytes()]),
                action: Action::Create {
                    team_id: team_id.into(),
                    name: name.into(),
                },
            },
        ))
    }
    pub fn review_restore(&self, site_id: &str, deploy_id: &str) -> Result<Review> {
        let site = self.selected_for_mutation(site_id)?;
        let deploy = read::deploy(&self.token, site_id, deploy_id)?;
        if deploy.state != "ready" || site.published_id.as_deref() == Some(deploy_id) {
            return Err("Choose a different ready deployment.");
        }
        Ok(self.review(
            Plan::Restore(site, deploy),
            Binding {
                account_id: self.account.id.clone(),
                local_site_id: "netlify".into(),
                site_id: site_id.into(),
                version_id: "remote".into(),
                content_sha256: hash_fields([site_id.as_bytes(), deploy_id.as_bytes()]),
                action: Action::Restore {
                    deploy_id: deploy_id.into(),
                },
            },
        ))
    }
    pub fn review_publish(
        &self,
        site_id: &str,
        project: &str,
        revision: &str,
        files: Files,
    ) -> Result<Review> {
        if revision.starts_with("version."){return Err(STALE);}
        publish::validate(&files)?;
        self.review_publish_checked(site_id,project,revision,files)
    }

    fn review_publish_checked(&self,site_id:&str,project:&str,source:&str,files:Files)->Result<Review> {
        let site = self.selected_for_mutation(site_id)?;
        let content_sha256 = hash_fields(
            files
                .iter()
                .flat_map(|(name, data)| [name.as_bytes(), data.as_slice()]),
        );
        Ok(self.review(
            Plan::Publish(site, files),
            Binding {
                account_id: self.account.id.clone(),
                local_site_id: project.into(),
                site_id: site_id.into(),
                version_id: source.into(),
                content_sha256,
                action: Action::Publish,
            },
        ))
    }

    pub fn review_publish_version(&self,site_id:&str,project:&str,revision:&str,
        version_id:&str,version_hash:&str,files:Files)->Result<Review> {
        if !fence::version_uuid(project) || !fence::version_uuid(version_id) || !digest_id(revision)
            || !digest_id(version_hash) || [project,revision,version_id,version_hash].iter().any(|value|value.contains(self.token.as_str())) {
            return Err(STALE);
        }
        publish::validate(&files)?;
        if canonical_bundle_hash(&files)?!=version_hash {return Err(STALE);}
        let mut review=self.review_publish_checked(site_id,project,&format!("version.{version_id}.{version_hash}"),files)?;
        review.historical_library_revision=Some(revision.to_owned());
        Ok(review)
    }
    pub fn reconcile(&self, profile: &OrdinaryProfile) -> Result<Option<String>> {
        let _scope = http::budget(Duration::from_secs(90));
        let Some(pending) = fence::pending(profile).map_err(|_| BLOCKED)? else {
            return Ok(None);
        };
        if pending.binding.account_id != self.account.id
            || pending.binding.site_id.contains(self.token.as_str())
            || pending
                .remote_id
                .as_ref()
                .is_some_and(|id| id.contains(self.token.as_str()))
        {
            return Err(BLOCKED);
        }
        let remote = pending.remote_id.as_deref().ok_or(UNKNOWN)?;
        self.check_account()?;
        let id = &pending.binding.site_id;
        if matches!(pending.binding.action, Action::Create { .. }) {
            return Err(UNKNOWN);
        }
        if read::deploy(&self.token, id, remote)?.state != "ready"
            || read::site(&self.token, id)?.published_id.as_deref() != Some(remote)
        {
            return Err(PENDING);
        }
        fence::reconcile_confirmed(profile, &pending, remote).map_err(|_| BLOCKED)?;
        let mut result=format!("Netlify confirmed deployment {remote} is live on site {id}.");
        if let Some((version,hash))=pending.binding.historical_version() {
            if !pending.binding.local_site_id.contains(self.token.as_str()) && !pending.binding.version_id.contains(self.token.as_str()) {
                result.push_str(&format!(" Published retained local site {} version {version}, bundle SHA-256 {hash}.",pending.binding.local_site_id));
            }
        }
        Ok(Some(result))
    }
}

// Only these explicit initial POST responses can end the intent without a remote ID.
// Later transfer errors stay uncertain even if a subsequent upload was refused.
fn refusal(
    intent: fence::PublicationFence,
    profile: &OrdinaryProfile,
    error: &str,
) -> &'static str {
    let message = match error {
        "AUTH_REQUIRED" | "FORBIDDEN" => {
            "Netlify refused authorization. Check your account and site permissions."
        }
        "RATE_LIMITED" => {
            "Netlify declined this request due to a rate limit. Wait before reviewing a new request."
        }
        _ => return UNKNOWN,
    };
    if intent.rejected(profile).is_ok() {
        message
    } else {
        UNKNOWN
    }
}

/// A local-only disposition for one positively identified, terminally failed deployment.
pub struct FailedPublicationReview {
    session: Session,
    pending: fence::PendingPublication,
    issued: Instant,
}
impl FailedPublicationReview {
    pub fn matches(&self, account: &str, site: &str, deployment: &str) -> bool {
        self.session.account.id == account
            && self.pending.binding.account_id == account
            && self.pending.binding.site_id == site
            && self.pending.remote_id.as_deref() == Some(deployment)
            && self.issued.elapsed() <= Duration::from_secs(300)
    }
    fn check_failed(&self, profile: &OrdinaryProfile) -> Result<()> {
        let current = || fence::pending(profile).is_ok_and(|row| row.as_ref() == Some(&self.pending));
        if !current(){return Err(STALE)}
        let _budget = http::budget(Duration::from_secs(90));
        let session = &self.session;
        let binding = &self.pending.binding;
        let id = self.pending.remote_id.as_deref().ok_or(UNKNOWN)?;
        if id.contains(session.token.as_str())
            || binding.site_id.contains(session.token.as_str())
            || binding.local_site_id.contains(session.token.as_str())
            || binding.version_id.contains(session.token.as_str())
            || binding.content_sha256.contains(session.token.as_str())
            || !matches!(binding.action, Action::Publish)
            || session.account.id != binding.account_id
            || self.issued.elapsed() > Duration::from_secs(300)
        {
            return Err(STALE);
        }
        session.check_account()?;
        let deploy = read::deploy(&session.token, &binding.site_id, id)?;
        if deploy.state != "error" {
            return Err(
                "Netlify has not confirmed a failed deployment. Refresh hosting to check the current outcome.",
            );
        }
        let site = read::site_with_publication(&session.token, &binding.site_id)?;
        if !current() || site.published_id.as_deref() == Some(id) {
            return Err(STALE);
        }
        if self.issued.elapsed() > Duration::from_secs(300) {
            return Err(STALE);
        }
        Ok(())
    }
    pub fn summary(&self) -> String {
        format!(
            "Netlify reports deployment {} on site {} failed for account {}. Original project {}. SHA-256 {}. Marking this local receipt failed permits a new, separately reviewed publication. This sends no files and leaves the live site unchanged.",
            self.pending.remote_id.as_deref().unwrap_or_default(),
            self.pending.binding.site_id,
            self.session.account.id,
            self.pending.binding.historical_version().map_or_else(||format!("{} draft revision {}",self.pending.binding.local_site_id,self.pending.binding.version_id),|(id,hash)|
                format!("{} retained version {id}, bundle SHA-256 {hash}",self.pending.binding.local_site_id)),
            self.pending.binding.content_sha256
        )
    }
    pub fn confirm(self, profile: &OrdinaryProfile) -> Result<String> {
        self.check_failed(profile)?;
        let id = self.pending.remote_id.as_deref().ok_or(UNKNOWN)?;
        fence::reconcile_failed(profile, &self.pending, &self.pending.binding.site_id, id)
            .map_err(|_| BLOCKED)?;
        Ok(format!(
            "Recorded the failed deployment {id} locally. No publication was retried."
        ))
    }
}

impl Review {
    /// Display only the reviewed public paths. Never expose the session or file contents.
    pub fn public_files(&self) -> Vec<(String, usize)> {
        match &self.plan {
            Plan::Publish(_, files) => files
                .iter()
                .map(|(path, data)| (path.clone(), data.len()))
                .collect(),
            _ => Vec::new(),
        }
    }
    pub fn summary(&self) -> String {
        let account = &self.session.account;
        let action = match &self.plan {
            Plan::Create(team, name) => format!(
                "Create an empty Netlify site {name} on team {} ({}). No files will be sent.",
                team.label, team.slug
            ),
            Plan::Publish(site, files) => format!(
                "Publish {} files ({} bytes) from {} to {} ({}), owner account {}. Current published deployment: {}. This replaces the public site. SHA-256 {}",
                files.len(),
                files.values().map(Vec::len).sum::<usize>(),
                self.binding.historical_version().map_or_else(||format!("{} current saved draft, library revision {}",self.binding.local_site_id,self.binding.version_id),|(id,hash)|
                    format!("{} retained version {id}, bundle SHA-256 {hash}, library revision {}",self.binding.local_site_id,self.historical_library_revision.as_deref().unwrap_or("unavailable"))),
                site.name,
                site.id,
                site.account_id.as_deref().unwrap_or("unavailable"),
                site.published_id.as_deref().unwrap_or("none"),
                self.binding.content_sha256
            ),
            Plan::Restore(site, deploy) => format!(
                "Replace the public site {} ({}), owner account {}, with deployment {}. Current published deployment: {}.",
                site.name, site.id, site.account_id.as_deref().unwrap_or("unavailable"), deploy.id,
                site.published_id.as_deref().unwrap_or("none")
            ),
        };
        format!(
            "Netlify account {} ({}). {action}",
            account.label, account.id
        )
    }
    pub fn confirm(self, profile: &OrdinaryProfile) -> Result<String> {
        self.confirm_inner(profile,None)
    }

    pub fn confirm_with_source(self,profile:&OrdinaryProfile,source:&crate::process::OrdinarySitesPreviewResources)->Result<String> {
        self.confirm_inner(profile,Some(source))
    }

    fn confirm_inner(self,profile:&OrdinaryProfile,source:Option<&crate::process::OrdinarySitesPreviewResources>)->Result<String> {
        let _scope = http::budget(Duration::from_secs(270));
        if self.historical_library_revision.is_some() && source.is_none(){return Err(STALE);}
        let token = &self.session.token;
        let ticket = fence::review(profile, &self.binding).map_err(|_| BLOCKED)?;
        self.session.check_account()?;
        match &self.plan {
            Plan::Create(team, name) => {
                create::verify_team(token, team)?;
                if read::sites(token)?.iter().any(|s| s.name == *name) {
                    return Err(STALE);
                }
            }
            Plan::Restore(site, deploy) => {
                if read::deploy(token, &site.id, &deploy.id)? != *deploy
                    || self.session.selected_for_mutation(&site.id)? != *site
                {
                    return Err(STALE);
                }
            }
            Plan::Publish(site, files) => {
                if let Some((version,expected))=self.binding.historical_version() {
                    let revision=self.historical_library_revision.as_deref().filter(|revision|digest_id(revision)).ok_or(STALE)?;
                    if canonical_bundle_hash(files)?!=expected {return Err(STALE);}
                    source.ok_or(STALE)?.verify_hosting_version(profile,&self.binding.local_site_id,revision,version,expected,files).map_err(|_|STALE)?;
                } else if self.historical_library_revision.is_some(){return Err(STALE);}
                if self.session.selected_for_mutation(&site.id)? != *site {
                    return Err(STALE);
                }
            }
        }
        if self.issued.elapsed() > Duration::from_secs(300) {
            return Err("This hosting review expired. Review the action again.");
        }
        if let Some(source)=source {source.revalidate().map_err(|_|STALE)?;}
        let mut intent = Some(ticket.admit(profile).map_err(|_| BLOCKED)?);
        let record = |id: &str| {
            intent
                .take()
                .ok_or(UNKNOWN)?
                .mark_remote_pending(profile, id)
                .map_err(|_| UNKNOWN)
        };
        let deploy = match self.plan {
            Plan::Create(team, name) => {
                let site = match create::create(token, &team, &name) {
                    Ok(site) => site,
                    Err(error) => {
                        return Err(refusal(intent.take().ok_or(UNKNOWN)?, profile, error));
                    }
                };
                intent
                    .take()
                    .ok_or(UNKNOWN)?
                    .complete(profile, &site.id)
                    .map_err(|_| UNKNOWN)?;
                return Ok(format!(
                    "Created {} ({}). Refresh hosting to select the new site.",
                    site.name, site.id
                ));
            }
            Plan::Publish(site, files) => publish::publish(token, &site.id, &files, record),
            Plan::Restore(site, deploy) => publish::restore(token, &site.id, &deploy.id, record),
        };
        match deploy {
            Ok(_) => {}
            Err(error) => return Err(refusal(intent.take().ok_or(UNKNOWN)?, profile, error)),
        };
        if intent.is_some() {
            return Err(UNKNOWN);
        }
        self.session.reconcile(profile)?.ok_or(BLOCKED)
    }
}
