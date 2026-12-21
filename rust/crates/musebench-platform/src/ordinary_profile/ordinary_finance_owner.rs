// Fixed, native-owned Finance directory and ciphertext publisher. The ordinary
// profile lock coordinates MuseBench owners; it is not a filesystem fence
// against unrelated processes running as the same Windows user. Like the
// original Finance store, compare-before-rename is not an atomic CAS.
use super::*;
use sha2::{Digest, Sha256};
mod summary {
    include!("ordinary_finance_summary.rs");
}
mod budget {
    include!("ordinary_finance_budget.rs");
}
mod remove {
    include!("ordinary_finance_remove.rs");
}
mod csv_import {
    include!("ordinary_finance_import.rs");
}
mod csv_preview {
    include!("ordinary_finance_preview.rs");
}
mod transactions {
    include!("ordinary_finance_transactions.rs");
}
mod cold {
    include!("ordinary_finance_state.rs");
}
mod direct { include!("ordinary_finance_direct.rs"); }
mod direct_import { include!("ordinary_finance_direct_import.rs"); }
mod native_locale { include!("ordinary_finance_locale.rs"); }
pub use direct::{OrdinaryFinanceReader,OrdinaryFinanceWorkspace,FinanceQuestionReview};

mod source_inventory { include!("ordinary_finance_source_inventory.rs"); }
mod currency_totals { include!("ordinary_finance_currency_totals.rs"); }
mod statements { include!("ordinary_finance_statements.rs"); }
mod transfer { include!("ordinary_finance_transfer.rs"); }
pub use transfer::FinanceTransferReview;
mod account_page { include!("ordinary_finance_account_page.rs"); }
mod saved_provider { include!("ordinary_finance_saved_provider.rs"); }
mod provider_reader { include!("ordinary_finance_provider_reader.rs"); }
mod provider_writes { include!("ordinary_finance_provider_writes.rs"); }
mod provider_sources { include!("ordinary_finance_provider_sources.rs"); }
mod provider_settings { include!("ordinary_finance_provider_settings.rs"); }
mod plaid_runtime { include!("ordinary_finance_plaid_runtime.rs"); }
mod plaid_ledger { include!("ordinary_finance_plaid_ledger.rs"); }
mod plaid_http { include!("ordinary_finance_plaid_http.rs"); }
mod plaid_sync { include!("ordinary_finance_plaid_sync.rs"); }
pub use plaid_runtime::{FinanceBankAction,FinanceBankReview,FinanceBankResult,PlaidError};
mod report_page { include!("ordinary_finance_report_page.rs"); }
mod budget_inventory { include!("ordinary_finance_budget_inventory.rs"); }
mod source_actions { include!("ordinary_finance_source_actions.rs"); }
const DIR: &str = "finance";
const MARKER: &str = ".ordinary-finance-owner.json";
const DEST: &str = "finance.bin";
const LIMIT: u64 = 40 * 1024 * 1024;
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Marker {
    version: u32,
    purpose: String,
    source: StoredIdentity,
    finance: StoredIdentity,
}
/// Failure to obtain a bounded finance summary. No protected bytes are included.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinanceSummaryError {
    StorageUnavailable,
    ProtectedData,
    Stale,
    InvalidRequest,
    Unknown,
}
#[derive(Debug)]
pub enum FinancePublicationError {
    Rejected,
    Stale,
    Unknown,
}
#[repr(C)]
struct Rename {
    replace: u8,
    root: *mut c_void,
    name_bytes: u32,
    name: [u16; 128],
}
fn file_open(parent: &File, name: &str, rename: bool) -> Result<File, FinancePublicationError> {
    let mut wide: Vec<u16> = name.encode_utf16().collect();
    let len = u16::try_from(wide.len() * 2).map_err(|_| FinancePublicationError::Rejected)?;
    let mut u = UnicodeString {
        length: len,
        maximum_length: len,
        buffer: wide.as_mut_ptr(),
    };
    let a = ObjectAttributes {
        length: std::mem::size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(),
        name: &mut u,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        security: std::ptr::null_mut(),
        qos: std::ptr::null_mut(),
    };
    let mut h = std::ptr::null_mut();
    let mut io = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    let status = unsafe {
        NtCreateFile(
            &mut h,
            1 | READ_ATTRIBUTES | SYNCHRONIZE | if rename { 0x10000 } else { 0 },
            &a,
            &mut io,
            std::ptr::null(),
            0x80,
            1,
            FILE_OPEN,
            SYNCHRONOUS_NONALERT | FILE_NON_DIRECTORY,
            std::ptr::null(),
            0,
        )
    };
    let f = if !h.is_null() && h as isize != -1 {
        Some(unsafe { File::from_raw_handle(h) })
    } else {
        None
    };
    if status != 0 || io.status_or_pointer as i32 != 0 || io.information != 1 {
        return Err(FinancePublicationError::Rejected);
    }
    f.ok_or(FinancePublicationError::Rejected)
}
fn digest(file: &File, size: Option<u64>) -> Result<[u8; 32], FinancePublicationError> {
    let identity = file_identity(file).map_err(|_| FinancePublicationError::Rejected)?;
    check_regular(file, identity).map_err(|_| FinancePublicationError::Rejected)?;
    let len = file
        .metadata()
        .map_err(|_| FinancePublicationError::Rejected)?
        .len();
    if len == 0 || len > LIMIT || size.is_some_and(|v| v != len) {
        return Err(FinancePublicationError::Rejected);
    }
    let mut hasher = Sha256::new();
    let mut offset = 0;
    let mut buffer = vec![0; 65536];
    while offset < len {
        let amount = usize::try_from((len - offset).min(buffer.len() as u64))
            .map_err(|_| FinancePublicationError::Rejected)?;
        let n = file
            .seek_read(&mut buffer[..amount], offset)
            .map_err(|_| FinancePublicationError::Rejected)?;
        if n == 0 {
            return Err(FinancePublicationError::Rejected);
        }
        hasher.update(&buffer[..n]);
        offset += n as u64;
    }
    if file
        .metadata()
        .map_err(|_| FinancePublicationError::Rejected)?
        .len()
        != len
    {
        return Err(FinancePublicationError::Rejected);
    }
    Ok(hasher.finalize().into())
}
pub struct OrdinaryFinanceOwner {
    roots: OrdinarySourceRoots,
    directory: DirectoryLease,
    marker: File,
    marker_identity: Identity,
    marker_bytes: Vec<u8>,
    unknown: bool,
    import_review:Option<csv_import::ImportReview>,
    direct_import:Option<serde_json::Value>,
    pages: std::collections::VecDeque<transactions::PageCursor>,
    cold_state: Option<cold::ColdState>,
    reviews:source_actions::Reviews,
}
impl OrdinaryFinanceOwner {
    fn owner_marker(source: &DirectoryLease, directory: &DirectoryLease) -> Result<Vec<u8>, ProfileError> {
        serde_json::to_vec(&Marker {
            version: 1,
            purpose: "MuseBench ordinary Finance owner".into(),
            source: StoredIdentity::from_identity(source.facts.identity),
            finance: StoredIdentity::from_identity(directory.facts.identity),
        }).map_err(|_| ProfileError::CreationFailed)
    }

    // The migration journal has exclusively created this directory and recorded
    // its physical identity. Derive the normal marker for precisely that handle.
    pub(crate) fn migration_marker(roots: &OrdinarySourceRoots, identity: &str) -> Result<Vec<u8>, ProfileError> {
        roots.revalidate()?;
        let source = &roots.handles.directories[0];
        let directory = DirectoryLease::from_file(open_relative(&source.file, DIR, false, false)?)?;
        check_parent(&source.facts, &directory.facts)?;
        let id = directory.facts.identity;
        if format!("{}:{}", id.volume, id.file) != identity { return Err(ProfileError::IdentityChanged); }
        Self::owner_marker(source, &directory)
    }

    pub(crate) fn migration_counts(ledger: &[u8]) -> Option<serde_json::Value> {
        // The destructive inventory uses exact original member sets, closed
        // relationships, known CSV types and safe integers throughout.
        let value: serde_json::Value = serde_json::from_slice(ledger).ok()?;
        if value["version"] != 1 || value["config"] != serde_json::Value::Null
            || value["link"] != serde_json::Value::Null { return None; }
        let inventory = source_inventory::project(Some(ledger), true)?;
        Some(inventory.get("counts")?.clone())
    }

    pub(crate) fn verify_migration_ledger(roots: &OrdinarySourceRoots, expected: &[u8;32]) -> Result<(),ProfileError> {
        let owner = Self::open_scoped(roots.clone(), false)?;
        let mut cipher = owner.current_ciphertext().map_err(|_| ProfileError::IdentityChanged)?
            .ok_or(ProfileError::MissingEntry)?;
        let plain = crate::protection::open_ordinary_record(&mut cipher,crate::protection::SecretPurpose::Finance)
            .map_err(|_| ProfileError::IdentityChanged)?;
        if <[u8;32]>::from(Sha256::digest(plain)) != *expected || Self::migration_counts(plain).is_none() {
            return Err(ProfileError::IdentityChanged);
        }
        owner.revalidate()
    }
    pub(crate) fn open(roots: OrdinarySourceRoots) -> Result<Self, ProfileError> {
        Self::open_scoped(roots, true)
    }
    fn open_scoped(roots: OrdinarySourceRoots, create: bool) -> Result<Self, ProfileError> {
        roots.revalidate()?;
        let source = &roots.handles.directories[0];
        let marker = open_relative(&source.file, MARKER, false, true);
        let (directory, marker, marker_identity, marker_bytes) = match marker {
            Ok(marker) => {
                let marker_identity = file_identity(&marker)?;
                check_regular(&marker, marker_identity)?;
                let marker_bytes = bounded_bytes(&marker)?;
                let record: Marker = serde_json::from_slice(&marker_bytes)
                    .map_err(|_| ProfileError::IdentityChanged)?;
                let directory =
                    DirectoryLease::from_file(open_relative(&source.file, DIR, false, false)?)?;
                check_parent(&source.facts, &directory.facts)?;
                if record.version != 1
                    || record.purpose != "MuseBench ordinary Finance owner"
                    || !record.source.matches(source.facts.identity)
                    || !record.finance.matches(directory.facts.identity)
                {
                    return Err(ProfileError::IdentityChanged);
                }
                (directory, marker, marker_identity, marker_bytes)
            }
            Err(ProfileError::MissingEntry) if create => {
                let directory =
                    DirectoryLease::from_file(open_relative(&source.file, DIR, true, false)?)?;
                check_parent(&source.facts, &directory.facts)?;
                let marker_bytes = Self::owner_marker(source, &directory)?;
                let mut marker = open_relative(&source.file, MARKER, true, true)?;
                let marker_identity = file_identity(&marker)?;
                check_regular(&marker, marker_identity)?;
                marker
                    .write_all(&marker_bytes)
                    .map_err(|_| ProfileError::CreationFailed)?;
                marker
                    .sync_all()
                    .map_err(|_| ProfileError::CreationFailed)?;
                (directory, marker, marker_identity, marker_bytes)
            }
            Err(e) => return Err(e),
        };
        let owner = Self {
            roots,
            directory,
            marker,
            marker_identity,
            marker_bytes,
            unknown: false,
            import_review:None,
            direct_import:None,
            pages: Default::default(),
            cold_state: None,
            reviews:Default::default(),
        };
        owner.revalidate()?;
        Ok(owner)
    }
    pub fn revalidate(&self) -> Result<(), ProfileError> {
        self.roots.revalidate()?;
        let source = &self.roots.handles.directories[0];
        self.directory.revalidate()?;
        check_parent(&source.facts, &self.directory.facts)?;
        let current = DirectoryLease::from_file(open_relative(&source.file, DIR, false, false)?)?;
        check_parent(&source.facts, &current.facts)?;
        if current.facts.identity != self.directory.facts.identity
            || !same_path(&current.facts.guid_path, &self.directory.facts.guid_path)
            || !same_path(&current.facts.nt_path, &self.directory.facts.nt_path)
        {
            return Err(ProfileError::IdentityChanged);
        }
        let named = open_relative(&source.file, MARKER, false, true)?;
        check_regular(&named, self.marker_identity)?;
        check_regular(&self.marker, self.marker_identity)?;
        if bounded_bytes(&named)? != self.marker_bytes
            || bounded_bytes(&self.marker)? != self.marker_bytes
        {
            return Err(ProfileError::IdentityChanged);
        }
        self.roots.revalidate()
    }
    pub fn fence_unknown(&mut self) {
        self.unknown = true;
    }
    fn ciphertext(
        &self,
        expected: Option<[u8; 32]>,
    ) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, FinancePublicationError> {
        let bytes=self.current_ciphertext()?;
        if bytes.as_ref().map(|data|<[u8;32]>::from(Sha256::digest(&**data)))!=expected{return Err(FinancePublicationError::Stale);}
        Ok(bytes)
    }
    fn current_ciphertext(&self) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, FinancePublicationError> {
        self.read_ciphertext_leaf(DEST)
    }
    fn read_ciphertext_leaf(&self, leaf: &'static str) -> Result<Option<zeroize::Zeroizing<Vec<u8>>>, FinancePublicationError> {
        use FinancePublicationError::{Rejected, Stale, Unknown};
        use std::io::Read;
        if self.unknown {
            return Err(Unknown);
        }
        self.revalidate().map_err(|_| Rejected)?;
        let file = match nt_open_shared(Some(&self.directory.file), leaf, false, true, Some(1)) {
            Ok(f) => f,
            Err(ProfileError::MissingEntry) => return Ok(None),
            Err(_) => return Err(Rejected),
        };
        let identity = file_identity(&file).map_err(|_| Rejected)?;
        check_regular(&file, identity).map_err(|_| Rejected)?;
        let len = file.metadata().map_err(|_| Rejected)?.len();
        if len == 0 || len > LIMIT {
            return Err(Rejected);
        }
        // A relative handle denies write/delete sharing throughout the read.
        let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(len as usize));
        (&file)
            .take(len + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| Rejected)?;
        if bytes.len() as u64 != len {
            return Err(Stale);
        }
        Ok(Some(bytes))
    }
    pub(crate) fn summary(
        &self,
        params: &serde_json::Value,
        digest: Option<[u8; 32]>,
        today: &str,
        digits: u8,
    ) -> Result<serde_json::Value, FinanceSummaryError> {
        use FinanceSummaryError as E;
        let mut record = self.ciphertext(digest).map_err(|error| match error {
            FinancePublicationError::Stale => E::Stale,
            FinancePublicationError::Unknown => E::Unknown,
            FinancePublicationError::Rejected => E::StorageUnavailable,
        })?;
        let plain = record.as_mut()
            .map(|bytes| crate::protection::open_ordinary_record(bytes, crate::protection::SecretPurpose::Finance))
            .transpose().map_err(|_| E::ProtectedData)?;
        let result = summary::project_plain(plain, params, today, digits)
            .map_err(|_| E::InvalidRequest)?;
        self.revalidate().map_err(|_| E::Stale)?;
        Ok(result)
    }
    pub fn publish(
        &mut self,
        temp: &str,
        bytes: u64,
        expected: Option<[u8; 32]>,
        sha256: [u8; 32],
    ) -> Result<(), FinancePublicationError> {
        if self.unknown {
            return Err(FinancePublicationError::Unknown);
        }
        let id = temp
            .strip_prefix(".finance-")
            .and_then(|v| v.strip_suffix(".tmp"))
            .ok_or(FinancePublicationError::Rejected)?;
        if !work_item_uuid(id) || bytes == 0 || bytes > LIMIT {
            return Err(FinancePublicationError::Rejected);
        }
        self.revalidate()
            .map_err(|_| FinancePublicationError::Rejected)?;
        let staged = file_open(&self.directory.file, temp, true)?;
        let identity = file_identity(&staged).map_err(|_| FinancePublicationError::Rejected)?;
        if digest(&staged, Some(bytes))? != sha256 {
            return Err(FinancePublicationError::Rejected);
        }
        match (
            expected,
            open_relative(&self.directory.file, DEST, false, true),
        ) {
            (None, Err(ProfileError::MissingEntry)) => (),
            (Some(expected), Ok(file)) if digest(&file, None)? == expected => (),
            _ => return Err(FinancePublicationError::Rejected),
        }
        self.revalidate()
            .map_err(|_| FinancePublicationError::Rejected)?;
        let name: Vec<u16> = DEST.encode_utf16().collect();
        let mut info = Rename {
            replace: expected.is_some() as u8,
            root: std::ptr::null_mut(),
            name_bytes: (name.len() * 2) as u32,
            name: [0; 128],
        };
        info.name[..name.len()].copy_from_slice(&name);
        // Once the OS rename is dispatched, failed confirmation remains unknown.
        self.unknown = true;
        let mut io = IoStatusBlock {
            status_or_pointer: 0,
            information: 0,
        };
        let status = unsafe {
            NtSetInformationFile(
                staged.as_raw_handle(),
                &mut io,
                &info as *const _ as *const c_void,
                std::mem::size_of::<Rename>() as u32,
                10,
            )
        };
        if status != 0 || io.status_or_pointer as i32 != 0 {
            return Err(FinancePublicationError::Unknown);
        }
        drop(staged);
        let after = file_open(&self.directory.file, DEST, false)
            .map_err(|_| FinancePublicationError::Unknown)?;
        if file_identity(&after).ok() != Some(identity)
            || digest(&after, Some(bytes)).ok() != Some(sha256)
            || self.revalidate().is_err()
        {
            return Err(FinancePublicationError::Unknown);
        }
        self.unknown = false;
        self.pages.clear();
        Ok(())
    }
}
