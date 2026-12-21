use super::*;
use std::io::Seek;
#[path = "closed_work_office_import.rs"]
mod office;
impl OrdinaryWorkLibrary {
    pub fn import_portable_project(
        &mut self,
        _package: &WorkPackage,
        file: File,
        current: impl Fn() -> bool,
        probe: impl Fn(&[u8], &str) -> Result<(Option<(u32, u32)>, f64, Option<Vec<u8>>)>,
    ) -> Result<(WorkSaveReceipt, String, String)> {
        self.open_portable(file, current, probe)
    }
    #[cfg(test)]
    pub(in super::super::super) fn fixture_import_portable(
        &mut self,
        file: File,
    ) -> Result<(WorkSaveReceipt, String, String)> {
        self.open_portable(file, || true, |_, _| Err(Compatibility))
    }
    fn open_portable(
        &mut self,
        mut file: File,
        current: impl Fn() -> bool,
        probe: impl Fn(&[u8], &str) -> Result<(Option<(u32, u32)>, f64, Option<Vec<u8>>)>,
    ) -> Result<(WorkSaveReceipt, String, String)> {
        if self.write_unknown {
            return Err(Unknown);
        }
        if self.catalog.is_none() || !current() {
            return Err(Rejected);
        }
        let identity = file_identity(&file)?;
        check_regular(&file, identity)?;
        let path = normalized_path(&file, 0)?;
        if !std::path::Path::new(&path)
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("musework"))
        {
            return Err(Rejected);
        }
        let size = file.metadata().map_err(|_| Rejected)?.len();
        if size == 0 || size > data::MAX_FILE as u64 {
            return Err(Compatibility);
        }
        file.rewind().map_err(|_| Rejected)?;
        let mut bytes = Vec::with_capacity(size as usize);
        (&mut file)
            .take(size + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Rejected)?;
        if bytes.len() as u64 != size || file_identity(&file)? != identity || !current() {
            return Err(Rejected);
        }
        let checked = data::Bundle::parse(&bytes)?;
        drop(bytes);
        let project = rebase::Project::from_package(checked, probe, &current)?;
        if !current() {
            return Err(Rejected);
        }
        self.create_transferred(&project, &current)
    }
    pub fn duplicate_work_project(
        &mut self,
        _package: &WorkPackage,
        id: &str,
        rev: u64,
        title: &str,
        current: impl Fn() -> bool,
    ) -> Result<(WorkSaveReceipt, String, String)> {
        let project = self.duplicate_source(id, rev, title, &current)?;
        self.create_transferred(&project, &current)
    }
    #[cfg(test)]
    pub(in super::super::super) fn fixture_duplicate_project(
        &mut self,
        id: &str,
        rev: u64,
        title: &str,
    ) -> Result<(WorkSaveReceipt, String, String)> {
        let project = self.duplicate_source(id, rev, title, &|| true)?;
        self.create_transferred(&project, &|| true)
    }
}
