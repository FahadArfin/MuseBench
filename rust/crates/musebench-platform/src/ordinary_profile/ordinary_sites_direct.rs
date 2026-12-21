use super::*;
use crate::process::ProcessError;

/// File operations used by the shared native Sites transaction engine. The full
/// owner additionally checks its process identity on either side of each call.
pub trait OrdinarySitesStorage {
    fn sites_available(&self) -> bool;
    fn sites_fence_unknown(&mut self);
    fn sites_library(&self) -> Result<Option<Vec<u8>>, ProcessError>;
    fn sites_bundle(&self, item: &str, hash: &str) -> Result<Option<Vec<u8>>, ProcessError>;
    fn sites_cold_selection_available(&self) -> Result<bool, ProcessError>;
    fn sites_create_site(
        &mut self,
        item: &str,
        hash: &str,
        revision: Option<[u8; 32]>,
        bundle: &[u8],
        library: &[u8],
    ) -> Result<(), SitesPublicationError>;
    fn sites_save_edit(
        &mut self,
        item: &str,
        old: &str,
        old_bytes: [u8; 32],
        revision: [u8; 32],
        new: &str,
        bundle: &[u8],
        library: &[u8],
    ) -> Result<[u8; 32], SitesPublicationError>;
}

pub struct OrdinaryLocalSites {
    roots: OrdinarySourceRoots,
    owner: Option<OrdinarySitesOwner>,
    fenced: bool,
}

impl OrdinaryLocalSites {
    pub fn open(profile: Arc<OrdinaryProfile>) -> Result<Self, ProfileError> {
        let roots = OrdinarySourceRoots::prepare(profile)?;
        let owner = match OrdinarySitesOwner::open_scoped(roots.clone(), false) {
            Ok(owner) => Some(owner),
            Err(ProfileError::MissingEntry) => None,
            Err(error) => return Err(error),
        };
        let workspace = Self {
            roots,
            owner,
            fenced: false,
        };
        workspace.check()?;
        Ok(workspace)
    }

    pub(crate) fn preview_parts(&self, item: &str, hash: &str) -> Result<(OrdinarySourceRoots, OrdinarySitesPreviewLease), ProfileError> {
        self.check()?;
        let lease = self.owner.as_ref().ok_or(ProfileError::MissingEntry)?.selected_preview_lease(item, hash)?;
        Ok((self.roots.clone(), lease))
    }

    fn check(&self) -> Result<(), ProfileError> {
        if self.fenced {
            return Err(ProfileError::IdentityChanged);
        }
        if let Some(owner) = &self.owner {
            return owner.revalidate();
        }
        self.roots.revalidate()?;
        let parent = &self.roots.handles.directories[0].file;
        for (name, file) in [(MARKER, true), (DIR, false)] {
            match open_relative(parent, name, false, file) {
                Err(ProfileError::MissingEntry) => (),
                Ok(_) => return Err(ProfileError::IdentityChanged),
                Err(error) => return Err(error),
            }
        }
        self.roots.revalidate()
    }
}

impl OrdinarySitesStorage for OrdinaryLocalSites {
    fn sites_available(&self) -> bool {
        self.check().is_ok()
    }
    fn sites_fence_unknown(&mut self) {
        self.fenced = true;
        if let Some(owner) = &mut self.owner {
            owner.fence_unknown();
        }
    }
    fn sites_library(&self) -> Result<Option<Vec<u8>>, ProcessError> {
        self.check().map_err(|_| ProcessError::Rejected)?;
        self.owner
            .as_ref()
            .map_or(Ok(None), |owner| owner.library_bytes())
            .map_err(|_| ProcessError::Rejected)
    }
    fn sites_bundle(&self, item: &str, hash: &str) -> Result<Option<Vec<u8>>, ProcessError> {
        self.check().map_err(|_| ProcessError::Rejected)?;
        self.owner
            .as_ref()
            .map_or(Ok(None), |owner| owner.bundle_bytes(item, hash))
            .map_err(|_| ProcessError::Rejected)
    }
    fn sites_cold_selection_available(&self) -> Result<bool, ProcessError> {
        self.check().map_err(|_| ProcessError::Rejected)?;
        self.owner
            .as_ref()
            .map_or(Ok(true), |owner| owner.cold_selection_available())
            .map_err(|_| ProcessError::Rejected)
    }
    fn sites_create_site(
        &mut self,
        item: &str,
        hash: &str,
        revision: Option<[u8; 32]>,
        bundle: &[u8],
        library: &[u8],
    ) -> Result<(), SitesPublicationError> {
        self.check().map_err(|_| SitesPublicationError::Rejected)?;
        if self.owner.is_none() {
            if revision.is_some() {
                return Err(SitesPublicationError::Rejected);
            }
            self.owner = Some(
                OrdinarySitesOwner::open(self.roots.clone())
                    .map_err(|_| SitesPublicationError::Rejected)?,
            );
        }
        self.owner
            .as_mut()
            .ok_or(SitesPublicationError::Rejected)?
            .create_site(item, hash, revision, bundle, library)
    }
    fn sites_save_edit(
        &mut self,
        item: &str,
        old: &str,
        old_bytes: [u8; 32],
        revision: [u8; 32],
        new: &str,
        bundle: &[u8],
        library: &[u8],
    ) -> Result<[u8; 32], SitesPublicationError> {
        self.check().map_err(|_| SitesPublicationError::Rejected)?;
        self.owner
            .as_mut()
            .ok_or(SitesPublicationError::Rejected)?
            .save_edit(item, old, old_bytes, revision, new, bundle, library)
    }
}

impl OrdinarySitesStorage for crate::process::OrdinaryWorker {
    fn sites_available(&self) -> bool {
        self.sites_available()
    }
    fn sites_fence_unknown(&mut self) {
        self.sites_fence_unknown()
    }
    fn sites_library(&self) -> Result<Option<Vec<u8>>, ProcessError> {
        self.sites_library()
    }
    fn sites_bundle(&self, item: &str, hash: &str) -> Result<Option<Vec<u8>>, ProcessError> {
        self.sites_bundle(item, hash)
    }
    fn sites_cold_selection_available(&self) -> Result<bool, ProcessError> {
        self.sites_cold_selection_available()
    }
    fn sites_create_site(
        &mut self,
        item: &str,
        hash: &str,
        revision: Option<[u8; 32]>,
        bundle: &[u8],
        library: &[u8],
    ) -> Result<(), SitesPublicationError> {
        self.sites_create_site(item, hash, revision, bundle, library)
    }
    fn sites_save_edit(
        &mut self,
        item: &str,
        old: &str,
        old_bytes: [u8; 32],
        revision: [u8; 32],
        new: &str,
        bundle: &[u8],
        library: &[u8],
    ) -> Result<[u8; 32], SitesPublicationError> {
        self.sites_save_edit(item, old, old_bytes, revision, new, bundle, library)
    }
}
