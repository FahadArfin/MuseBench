use super::*;
use musebench_core::work::brands::BrandSnapshot;
use std::io::Read;

impl OrdinarySourceRoots {
    pub(crate) fn brand_snapshot(&self) -> Result<BrandSnapshot, ProfileError> {
        self.brand_snapshot_until(std::time::Instant::now() + std::time::Duration::from_secs(30))
    }
    pub(crate) fn brand_snapshot_until(&self, deadline: std::time::Instant) -> Result<BrandSnapshot, ProfileError> {
        let admitted = || if std::time::Instant::now() < deadline { Ok(()) } else { Err(ProfileError::InvalidRequest) };
        admitted()?;
        self.revalidate()?;
        let absent = || {
            self.revalidate()?;
            BrandSnapshot::from_saved(None).ok_or(ProfileError::IdentityChanged)
        };
        let (parent, held, leaf) = match self.migration_parent(
            MigrationRoot::Data,
            "work/studio/brands/brand-kits.json",
            false,
        ) {
            Ok(chain) => chain,
            Err(ProfileError::MissingEntry) => return absent(),
            Err(error) => return Err(error),
        };
        // Open relative to held directory handles and exclude writers, deletion and
        // replacement throughout the bounded read. Hard links and reparse points fail.
        let mut file = match nt_open_shared(Some(&parent), &leaf, false, true, Some(1)) {
            Ok(file) => file,
            Err(ProfileError::MissingEntry) => return absent(),
            Err(error) => return Err(error),
        };
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        let size = file
            .metadata()
            .map_err(|_| ProfileError::IdentityChanged)?
            .len();
        if size > 2 * 1024 * 1024 {
            return Err(ProfileError::IdentityChanged);
        }
        let mut bytes = vec![0; size as usize];
        for chunk in bytes.chunks_mut(64 * 1024) {
            admitted()?;
            file.read_exact(chunk).map_err(|_| ProfileError::IdentityChanged)?;
        }
        admitted()?;
        check_regular(&file, identity)?;
        for directory in &held {
            directory.revalidate()?;
        }
        self.revalidate()?;
        let snapshot = BrandSnapshot::from_saved(Some(&bytes)).ok_or(ProfileError::InvalidRequest)?;
        admitted()?;
        Ok(snapshot)
    }
}
