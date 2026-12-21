use super::*;
use std::time::{Duration, Instant};
include!("storage_counts.rs");

// Reparse points, offline data and recall-on-open/access placeholders.
// Never ask the provider to materialize a cloud-backed file for this report.
const SKIP_ATTRIBUTES: u32 = 0x400 | 0x1000 | 0x40000 | 0x400000;
const MAX_ENTRIES: usize = 12_000;
const MAX_DEPTH: usize = 10;

#[repr(C)]
#[derive(Default)]
struct StandardInfo {
    allocation: i64,
    logical: i64,
    links: u32,
    delete_pending: u8,
    directory: u8,
}

fn allocation(file: &File, logical: u64) -> Option<u64> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandleEx(
            file: *mut c_void,
            class: i32,
            data: *mut c_void,
            size: u32,
        ) -> i32;
    }
    let mut info = StandardInfo::default();
    // SAFETY: live file handle, FileStandardInfo class 1, writable SDK layout.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            1,
            (&mut info as *mut StandardInfo).cast(),
            std::mem::size_of::<StandardInfo>() as u32,
        )
    };
    if ok == 0
        || info.links != 1
        || info.directory != 0
        || info.delete_pending != 0
        || u64::try_from(info.logical).ok() != Some(logical)
    {
        return None;
    }
    u64::try_from(info.allocation).ok()
}

struct Scan {
    report: StorageReport,
    deadline: Instant,
    remaining: usize,
}

impl Scan {
    fn count(
        &mut self,
        parent: &DirectoryLease,
        name: &str,
        group: Owner,
    ) -> Result<(), ProfileError> {
        let file = open_relative(&parent.file, name, false, true)?;
        let before = file_information(&file)?;
        if before[0] & (SKIP_ATTRIBUTES | 0x10) != 0 || before[10] == 0 {
            return Err(ProfileError::IdentityChanged);
        }
        let logical = (u64::from(before[8]) << 32) | u64::from(before[9]);
        let size = if before[10] == 1 {
            allocation(&file, logical)
        } else {
            None
        };
        let after = file_information(&file)?;
        if before[7..] != after[7..] || after[0] & SKIP_ATTRIBUTES != 0 {
            return Err(ProfileError::IdentityChanged);
        }
        self.report.groups[group as usize].record(before[10], logical, size);
        self.report.total.record(before[10], logical, size);
        Ok(())
    }

    fn walk(
        &mut self,
        parent: &DirectoryLease,
        scope: Scope,
        depth: usize,
    ) -> Result<(), ProfileError> {
        parent.revalidate()?;
        let entries = std::fs::read_dir(&parent.facts.guid_path)
            .map_err(|_| ProfileError::IdentityChanged)?;
        for entry in entries {
            if self.remaining == 0 || Instant::now() >= self.deadline {
                self.report.limited = true;
                break;
            }
            self.remaining -= 1;
            let Ok(entry) = entry else {
                self.report.unavailable += 1;
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                self.report.excluded += 1;
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                self.report.unavailable += 1;
                continue;
            };
            if meta.file_attributes() & SKIP_ATTRIBUTES != 0 {
                self.report.excluded += 1;
                continue;
            }
            if meta.is_dir() {
                let Some(child_scope) = directory(scope, &name) else {
                    self.report.excluded += 1;
                    continue;
                };
                if depth >= MAX_DEPTH {
                    self.report.limited = true;
                    continue;
                }
                let child = open_relative(&parent.file, &name, false, false)
                    .and_then(DirectoryLease::from_file)
                    .and_then(|child| {
                        check_parent(&parent.facts, &child.facts)?;
                        self.walk(&child, child_scope, depth + 1)
                    });
                if child.is_err() {
                    self.report.unavailable += 1;
                }
            } else if let Some(group) = owner(scope, &name) {
                if self.count(parent, &name, group).is_err() {
                    self.report.unavailable += 1;
                }
            } else {
                self.report.excluded += 1;
            }
        }
        parent.revalidate()
    }
}

impl OrdinaryProfile {
    pub fn storage_report(self: &Arc<Self>) -> Result<StorageReport, ProfileError> {
        // Never prepare roots for a report. Preparation can create missing stores.
        let handles = {
            let state = self
                .source_roots
                .try_lock()
                .map_err(|_| ProfileError::IdentityChanged)?;
            let SourceRootsState::Ready(existing) = &*state else {
                return Err(ProfileError::MissingEntry);
            };
            Arc::clone(existing)
        };
        let roots = OrdinarySourceRoots {
            profile: Arc::clone(self),
            handles,
            work_controller: None,
        };
        roots.revalidate()?;
        let mut scan = Scan {
            report: StorageReport::default(),
            deadline: Instant::now() + Duration::from_secs(8),
            remaining: MAX_ENTRIES,
        };
        scan.walk(&roots.handles.directories[0], Scope::Data, 0)?;
        roots.revalidate()?;
        Ok(scan.report)
    }
}
