//! Native-only read authority for files explicitly dropped from Windows.
use super::*;

pub struct NativeDroppedFile {
    path: PathBuf,
    file: File,
    parents: Vec<(PathBuf, File)>,
    identity: (u32, u64),
    purpose: FilePurpose,
}

impl NativeDroppedFile {
    /// Call from the native file-drop handler's worker. Keep this owner alive
    /// throughout review and import so the selected file and its ancestors are
    /// held against replacement.
    pub fn open(path: &Path, purpose: FilePurpose) -> Result<Self, PlatformError> {
        let extensions = match purpose {
            FilePurpose::CodeDraftImages => CODE_DRAFT_IMAGE_EXTENSIONS,
            FilePurpose::WorkMedia => WORK_MEDIA_EXTENSIONS,
            _ => return Err(PlatformError::Denied),
        };
        validate_path(path)?;
        if !path.extension().is_some_and(|ext| extensions.iter()
            .any(|allowed| ext.eq_ignore_ascii_case(allowed))) {
            return Err(PlatformError::Denied);
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStrExt;
            use windows::{core::PCWSTR, Win32::Storage::FileSystem::GetDriveTypeW};
            let root = path.ancestors().last().ok_or(PlatformError::Denied)?;
            let wide: Vec<_> = root.as_os_str().encode_wide().chain(Some(0)).collect();
            if unsafe { GetDriveTypeW(PCWSTR(wide.as_ptr())) } != 3 {
                return Err(PlatformError::Denied);
            }
        }
        let parents = pin_parents(path)?;
        let file = open_file(path, false, false)?;
        let identity = validate_picker_file(&file, purpose, Some(path))?;
        if file.metadata().map_err(|_| PlatformError::Denied)?.len() == 0 {
            return Err(PlatformError::Denied);
        }
        let owner = Self { path: path.to_owned(), file, parents, identity, purpose };
        owner.revalidate()?;
        Ok(owner)
    }

    fn revalidate(&self) -> Result<(), PlatformError> {
        for (path, file) in &self.parents {
            check_parent(path, file)?;
        }
        if validate_picker_file(&self.file, self.purpose, Some(&self.path))? != self.identity
            || validate_picker_file(&open_attributes(&self.path)?, self.purpose, Some(&self.path))?
                != self.identity {
            return Err(PlatformError::Denied);
        }
        Ok(())
    }

    pub fn file(&self) -> Result<File, PlatformError> {
        self.revalidate()?;
        self.file.try_clone().map_err(|_| PlatformError::Denied)
    }
}
