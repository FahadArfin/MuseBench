use super::*;
use std::io::Read;
use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

/// Only a one-use Sites directory grant can reach this reader. The chosen root
/// and its ancestors stay pinned, each opened file denies writes and replacement.
impl SiteDirectory {
    pub fn revalidate(&self) -> Result<(), PlatformError> {
        self.0.revalidate()
    }
    pub fn collect(
        &self,
        deadline: Instant,
        current: impl Fn() -> bool,
        permitted: impl Fn(&str, bool) -> bool,
    ) -> Result<(String, Vec<(String, Vec<u8>)>), PlatformError> {
        let path = self.0.source_path()?;
        // The original collector admits a local DOS path and rejects filesystem
        // aliases, including a short-name spelling of an ordinary directory.
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return Err(PlatformError::Denied);
        };
        if !matches!(prefix.kind(), std::path::Prefix::Disk(_)) {
            return Err(PlatformError::Denied);
        }
        let actual = std::fs::canonicalize(path).map_err(|_| PlatformError::Denied)?;
        let actual = actual.to_str().ok_or(PlatformError::Denied)?;
        let spelling = path
            .to_str()
            .ok_or(PlatformError::Denied)?
            .replace('/', "\\");
        if actual
            .strip_prefix(r"\\?\")
            .unwrap_or(actual)
            .to_lowercase()
            != spelling.to_lowercase()
        {
            return Err(PlatformError::Denied);
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(PlatformError::Denied)?
            .to_owned();
        let mut scan = Scan {
            files: vec![],
            bytes: 0,
            deadline,
            current,
            permitted,
        };
        scan.walk(path, &self.0.file, "")?;
        self.revalidate()?;
        Ok((name, scan.files))
    }
}
struct Scan<C, P> {
    files: Vec<(String, Vec<u8>)>,
    bytes: u64,
    deadline: Instant,
    current: C,
    permitted: P,
}
impl<C: Fn() -> bool, P: Fn(&str, bool) -> bool> Scan<C, P> {
    fn check(&self) -> Result<(), PlatformError> {
        if Instant::now() >= self.deadline || !(self.current)() {
            return Err(PlatformError::Denied);
        }
        Ok(())
    }
    fn walk(&mut self, path: &Path, dir: &File, relative: &str) -> Result<(), PlatformError> {
        self.check()?;
        check_parent(path, dir)?;
        let mut entries = std::fs::read_dir(path).map_err(|_| PlatformError::Denied)?;
        while let Some(entry) = entries.next() {
            self.check()?;
            let entry = entry.map_err(|_| PlatformError::Denied)?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| PlatformError::Denied)?;
            let child = entry.path();
            let label = if relative.is_empty() {
                name
            } else {
                format!("{relative}/{name}")
            };
            let info = std::fs::symlink_metadata(&child).map_err(|_| PlatformError::Denied)?;
            use std::os::windows::fs::MetadataExt;
            if info.file_attributes() & 0x400 != 0
                || label.split('/').count() > 16
                || !(self.permitted)(&label, info.is_dir())
            {
                return Err(PlatformError::Denied);
            }
            if info.is_dir() {
                let held = open_directory(&child)?;
                self.walk(&child, &held, &label)?;
            } else {
                if !info.is_file() || self.files.len() >= 200 {
                    return Err(PlatformError::Denied);
                }
                let mut held = open_file(&child, false, false)?;
                let id = regular_id(&held)?;
                if regular_id(&open_attributes(&child)?)? != id {
                    return Err(PlatformError::Denied);
                }
                let size = held.metadata().map_err(|_| PlatformError::Denied)?.len();
                self.bytes = self.bytes.checked_add(size).ok_or(PlatformError::Denied)?;
                if size > 5 * 1024 * 1024 || self.bytes > 25 * 1024 * 1024 {
                    return Err(PlatformError::Denied);
                }
                let mut bytes = Vec::with_capacity(size as usize);
                (&mut held)
                    .take(size + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|_| PlatformError::Denied)?;
                if bytes.len() as u64 != size || regular_id(&open_attributes(&child)?)? != id {
                    return Err(PlatformError::Denied);
                }
                self.files.push((label, bytes));
            }
        }
        check_parent(path, dir)?;
        self.check()
    }
}

fn regular_id(file: &File) -> Result<(u32, u64), PlatformError> {
    let info = information(file)?;
    if !file
        .metadata()
        .map_err(|_| PlatformError::Denied)?
        .is_file()
        || info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0
        || info.nNumberOfLinks != 1
    {
        return Err(PlatformError::Denied);
    }
    Ok(file_identity(&info))
}
