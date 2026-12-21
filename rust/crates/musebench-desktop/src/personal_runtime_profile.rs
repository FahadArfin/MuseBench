//! Profile ownership and canonical partition checks for the Personal runtime.
use super::NativeError;
use musebench_platform::profile::PilotProfile;
use std::{path::PathBuf, sync::Arc};

// Both variants retain their original profile owner; no path is a capability.
#[derive(Clone)]
pub(super) enum PersonalProfileOwner {
    Pilot(Arc<PilotProfile>),
    Ordinary(Arc<musebench_platform::process::OrdinaryPersonalResources>),
}
impl PersonalProfileOwner {
    pub(super) fn revalidate_ordinary(&self) -> Result<(), String> {
        match self {
            Self::Ordinary(_) => self.revalidate_owned_paths(),
            Self::Pilot(_) => Ok(()),
        }
    }
    pub(super) fn revalidate_owned_paths(&self) -> Result<(), String> {
        match self {
            Self::Pilot(p) => p.revalidate_owned_paths().map_err(|e| e.to_string()),
            Self::Ordinary(p) => p.revalidate().map_err(|e| e.to_string()),
        }
    }
    pub(super) fn data_directory(&self) -> Result<PathBuf, String> {
        self.revalidate_owned_paths()?;
        match self {
            Self::Pilot(p) => Ok(p.data_dir.clone()),
            Self::Ordinary(p) => p.source_data_directory().map_err(|e| e.to_string()),
        }
    }
}

// Pass the exact pinned canonical path to WebView2. Windows canonicalization
// uses an extended-length path; removing its prefix can prevent the browser
// controller from starting under otherwise valid, deeply nested profiles.
pub(super) fn personal_partition_path(partition: &std::path::Path) -> Result<PathBuf, NativeError> {
    if std::fs::canonicalize(partition)? != partition {
        return Err("Personal prepared partition identity changed".into());
    }
    Ok(partition.to_path_buf())
}
