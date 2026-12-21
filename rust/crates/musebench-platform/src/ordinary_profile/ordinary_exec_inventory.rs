// A reviewed inventory never approves an individual hook or server. Require a
// second, opening-specific confirmation to expose its content to this session.
// Hold every original package file and watch the package tree for additions.
use super::*;
use crate::ordinary_profile::native::closed_code_composer::SessionDecisions;
use std::time::{Duration, Instant};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn FindFirstChangeNotificationW(path: *const u16, subtree: i32, filter: u32) -> isize;
    fn FindCloseChangeNotification(handle: isize) -> i32;
    fn WaitForSingleObject(handle: *mut std::ffi::c_void, timeout: u32) -> u32;
}

struct Watch(isize);
impl Drop for Watch {
    fn drop(&mut self) { unsafe { FindCloseChangeNotification(self.0); } }
}

pub(super) struct Installed {
    inventory: PluginInventory,
    decisions: Option<SessionDecisions>,
    file: File,
    id: Identity,
    watch: Watch,
    pub(super) descriptions: Vec<String>,
}

impl Installed {
    pub(super) fn read(roots: &OrdinarySourceRoots, expected: &Value) -> Result<Option<Self>, ProfileError> {
        if expected.is_null() { return Ok(None); }
        let expected = expected.as_str().ok_or(ProfileError::InvalidRequest)?;
        if expected == "absent" { return Ok(None); }
        if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(ProfileError::InvalidRequest);
        }
        let env = roots.unbilled_cli_environment()?;
        let muse = match open_render_directory(env.data_root(), "muse", false) {
            Ok(dir) => dir,
            Err(ProfileError::MissingEntry) => return Ok(None),
            Err(error) => return Err(error),
        };
        check_parent(&observe_root(env.data_root())?, &observe_root(&muse)?)?;
        let parent = &muse;
        let directory = match open_render_directory(parent, "plugins", false) {
            Ok(dir) => dir,
            Err(ProfileError::MissingEntry) => return Ok(None),
            Err(error) => return Err(error),
        };
        check_parent(&observe_root(parent)?, &observe_root(&directory)?)?;
        if kind(&directory, "installed.json")?.is_none() { return Ok(None); }
        let path: Vec<_> = normalized_path(&directory, 0)?.encode_utf16().chain([0]).collect();
        // File and directory names, attributes, size, last write and security.
        // Access timestamps are excluded so ordinary reads do not self-cancel.
        let handle = unsafe { FindFirstChangeNotificationW(path.as_ptr(), 1, 0x11f) };
        if handle == 0 || handle == -1 { return Err(ProfileError::InvalidRequest); }
        let watch = Watch(handle);
        let file = nt_open_shared(Some(&directory), "installed.json", false, true, Some(1))?;
        let id = file_identity(&file)?;
        check_regular(&file, id)?;
        let inventory = PluginInventory::read(roots, Instant::now() + Duration::from_secs(5))
            .map_err(|_| ProfileError::IdentityChanged)?;
        if inventory.revision() != expected { return Err(ProfileError::IdentityChanged); }
        let descriptions = inventory.session_descriptions().map_err(|_| ProfileError::InvalidRequest)?;
        let result = Self { inventory, file, id, watch, descriptions, decisions: None };
        result.confirm(&directory)?;
        Ok(Some(result))
    }

    pub(super) fn bind(
        &mut self, roots: &OrdinarySourceRoots, settings: Option<&[u8]>, ledger: &[u8],
    ) -> Result<(), ProfileError> {
        if self.decisions.is_some() { return Err(ProfileError::InvalidRequest); }
        self.decisions = Some(SessionDecisions::read(roots, &self.inventory, settings, ledger)
            .map_err(|_| ProfileError::InvalidRequest)?);
        Ok(())
    }

    pub(super) fn permissions(&self) -> &[String] {
        self.decisions.as_ref().map_or(&[], |d| d.descriptions())
    }

    pub(super) fn verify(
        &mut self, roots: &OrdinarySourceRoots, image: &crate::windows_services::VerifiedMuseExecutable,
        selection: &str, until: Instant,
    ) -> Result<(), ProfileError> {
        self.decisions.as_mut().ok_or(ProfileError::InvalidRequest)?
            .verify(roots, &self.inventory, image, selection, until).map_err(|_| ProfileError::IdentityChanged)?;
        self.current()
    }

    pub(super) fn current(&self) -> Result<(), ProfileError> {
        if self.decisions.as_ref().is_some_and(|d| !d.current()) { return Err(ProfileError::IdentityChanged); }
        check_regular(&self.file, self.id)?;
        // The watcher is intentionally never reset. Any signal, wait error
        // or deletion invalidates the grant for the rest of the session.
        if unsafe { WaitForSingleObject(self.watch.0 as *mut _, 0) } != 258 {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(())
    }

    pub(super) fn confirm(&self, directory: &File) -> Result<(), ProfileError> {
        let file = nt_open_shared(Some(directory), "installed.json", false, true, Some(1))?;
        check_regular(&file, self.id)?;
        self.current()
    }
}
