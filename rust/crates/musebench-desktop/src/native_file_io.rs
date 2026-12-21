//! Private off-UI held-file transfer. No path is accepted by the transport.
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
};

pub const CHUNK_BYTES: usize = 32 * 1024;
pub const CSV_BYTES: u64 = 16 * 1024 * 1024;
pub const EXPORT_BYTES: u64 = 128 * 1024 * 1024;

// Both transfer buffers have CHUNK_BYTES entries. Bound the u64 remainder
// before converting to usize so even a 32-bit target cannot truncate it.
fn transfer_chunk_len(remaining: u64) -> usize {
    remaining.min(CHUNK_BYTES as u64) as usize
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileIoError {
    Rejected,
    Cancelled,
    Unavailable,
    Unknown,
}
#[derive(Clone, Debug)]
pub struct ImportMetadata {
    pub purpose: &'static str,
    pub name: String,
    pub total_bytes: u64,
    pub sha256: String,
}
#[derive(Clone, Debug)]
pub struct ExportMetadata {
    pub transfer_id: String,
    pub total_bytes: u64,
    pub sha256: String,
}
#[derive(Debug, PartialEq, Eq)]
pub enum FileIoReceipt {
    Imported { grant: String },
    Exported { bytes: u64, sha256: String },
}

/// Implemented only by the authenticated inherited-host mailbox. Each call
/// keeps its global bridge reservation through its actual response callback.
/// The implementation pins owner/window/document epoch/revision independently
/// of these content DTOs and never constructs authority from page JSON.
pub trait PrivateFileHost: Send + Sync + 'static {
    fn begin_import(&self, metadata: ImportMetadata) -> Result<String, FileIoError>;
    fn import_chunk(&self, id: &str, offset: u64, bytes: &[u8]) -> Result<u64, FileIoError>;
    fn finish_import(&self, id: &str) -> Result<String, FileIoError>;
    fn cancel(&self, id: &str) -> Result<(), FileIoError>;
    fn begin_export(&self, job: &str) -> Result<ExportMetadata, FileIoError>;
    fn export_chunk(&self, id: &str, offset: u64) -> Result<Vec<u8>, FileIoError>;
    fn finish_export(&self, id: &str) -> Result<(), FileIoError>;
}

type Current = Arc<dyn Fn() -> bool + Send + Sync>;
fn check(current: &Current, cancelled: &AtomicBool) -> Result<(), FileIoError> {
    if cancelled.load(Ordering::Acquire) || !current() {
        Err(FileIoError::Cancelled)
    } else {
        Ok(())
    }
}

pub fn upload_held_file(
    file: &mut File,
    host: &dyn PrivateFileHost,
    purpose: &'static str,
    name: String,
    current: &Current,
    cancelled: &AtomicBool,
) -> Result<FileIoReceipt, FileIoError> {
    check(current, cancelled)?;
    let limit = match purpose {
        "financeCsv" => CSV_BYTES,
        "workAsset" => 64 * 1024 * 1024,
        "workOffice" => 32 * 1024 * 1024,
        "workPackage" => 96 * 1024 * 1024,
        "codeImage" => 8 * 1024 * 1024,
        "codeConversation" => 128 * 1024 * 1024,
        _ => return Err(FileIoError::Rejected),
    };
    if name.is_empty()
        || name.len() > 240
        || name.starts_with('.')
        || name
            .chars()
            .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
    {
        return Err(FileIoError::Rejected);
    }
    let info = file.metadata().map_err(|_| FileIoError::Rejected)?;
    if !info.is_file() || info.len() == 0 || info.len() > limit {
        return Err(FileIoError::Rejected);
    }
    file.rewind().map_err(|_| FileIoError::Rejected)?;
    let mut hash = Sha256::new();
    let mut bytes = vec![0; CHUNK_BYTES];
    let mut size = 0u64;
    let prepared = (|| {
        loop {
            check(current, cancelled)?;
            let n = file.read(&mut bytes).map_err(|_| FileIoError::Rejected)?;
            if n == 0 {
                break;
            }
            size += n as u64;
            if size > info.len() {
                return Err(FileIoError::Rejected);
            }
            hash.update(&bytes[..n]);
        }
        if size != info.len() {
            return Err(FileIoError::Rejected);
        }
        check(current, cancelled)?;
        host.begin_import(ImportMetadata {
            purpose,
            name,
            total_bytes: size,
            sha256: format!("{:x}", hash.finalize()),
        })
    })();
    bytes.fill(0);
    let id = prepared?;
    let result = (|| {
        file.rewind().map_err(|_| FileIoError::Rejected)?;
        let mut offset = 0;
        while offset < size {
            check(current, cancelled)?;
            let wanted = transfer_chunk_len(size - offset);
            let n = file
                .read(&mut bytes[..wanted])
                .map_err(|_| FileIoError::Rejected)?;
            if n == 0 {
                return Err(FileIoError::Rejected);
            }
            let next = host.import_chunk(&id, offset, &bytes[..n])?;
            if next != offset + n as u64 {
                return Err(FileIoError::Rejected);
            }
            offset = next;
        }
        check(current, cancelled)?;
        if file.metadata().map_err(|_| FileIoError::Rejected)?.len() != size {
            return Err(FileIoError::Rejected);
        }
        let grant = host.finish_import(&id)?;
        check(current, cancelled)?;
        if grant.is_empty() || grant.len() > 128 {
            return Err(FileIoError::Rejected);
        }
        Ok(FileIoReceipt::Imported { grant })
    })();
    bytes.fill(0);
    if result.is_err() && host.cancel(&id).is_err() {
        return Err(FileIoError::Unknown);
    }
    result
}
/// Upload locally generated PNG bytes on the same owner-bound private channel.
/// The caller retains the immutable bytes until the transfer has joined.
pub fn upload_generated_png(
    bytes: &[u8],
    host: &dyn PrivateFileHost,
    name: String,
    current: &Current,
    cancelled: &AtomicBool,
) -> Result<FileIoReceipt, FileIoError> {
    check(current, cancelled)?;
    if bytes.len() < 8
        || bytes.len() > 8 * 1024 * 1024
        || bytes[..8] != [137, 80, 78, 71, 13, 10, 26, 10]
        || name.is_empty()
        || name.len() > 240
        || name.starts_with('.')
        || name
            .chars()
            .any(|c| c.is_control() || "/\\:*?\"<>|".contains(c))
        || !name.to_ascii_lowercase().ends_with(".png")
    {
        return Err(FileIoError::Rejected);
    }
    let id = host.begin_import(ImportMetadata {
        purpose: "codeImage",
        name,
        total_bytes: bytes.len() as u64,
        sha256: format!("{:x}", Sha256::digest(bytes)),
    })?;
    let result = (|| {
        let mut offset = 0usize;
        while offset < bytes.len() {
            check(current, cancelled)?;
            let end = (offset + CHUNK_BYTES).min(bytes.len());
            if host.import_chunk(&id, offset as u64, &bytes[offset..end])? != end as u64 {
                return Err(FileIoError::Rejected);
            }
            offset = end;
        }
        check(current, cancelled)?;
        let grant = host.finish_import(&id)?;
        check(current, cancelled)?;
        if grant.is_empty() || grant.len() > 128 {
            return Err(FileIoError::Rejected);
        }
        Ok(FileIoReceipt::Imported { grant })
    })();
    if result.is_err() && host.cancel(&id).is_err() {
        return Err(FileIoError::Unknown);
    }
    result
}

pub fn export_to_held_file(
    destination: &mut File,
    spool: &mut File,
    host: &dyn PrivateFileHost,
    job: &str,
    current: &Current,
    cancelled: &AtomicBool,
) -> Result<FileIoReceipt, FileIoError> {
    check(current, cancelled)?;
    let meta = host.begin_export(job)?;
    let mut touched = false;
    let result = (|| {
        if meta.total_bytes == 0
            || meta.total_bytes > EXPORT_BYTES
            || meta.transfer_id.is_empty()
            || meta.transfer_id.len() > 128
            || meta.sha256.len() != 64
            || !meta
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(FileIoError::Rejected);
        }
        // This is a host-created private spool, never the selected destination.
        spool.set_len(0).map_err(|_| FileIoError::Rejected)?;
        spool.rewind().map_err(|_| FileIoError::Rejected)?;
        let mut offset = 0;
        let mut hash = Sha256::new();
        while offset < meta.total_bytes {
            check(current, cancelled)?;
            let mut bytes = host.export_chunk(&meta.transfer_id, offset)?;
            let written = (|| {
                check(current, cancelled)?;
                if bytes.is_empty()
                    || bytes.len() > CHUNK_BYTES
                    || offset + bytes.len() as u64 > meta.total_bytes
                {
                    return Err(FileIoError::Rejected);
                }
                hash.update(&bytes);
                spool.write_all(&bytes).map_err(|_| FileIoError::Rejected)?;
                offset += bytes.len() as u64;
                Ok(())
            })();
            bytes.fill(0);
            written?;
        }
        if format!("{:x}", hash.finalize()) != meta.sha256 {
            return Err(FileIoError::Rejected);
        }
        spool.flush().map_err(|_| FileIoError::Rejected)?;
        spool.sync_all().map_err(|_| FileIoError::Rejected)?;
        spool.rewind().map_err(|_| FileIoError::Rejected)?;
        check(current, cancelled)?;
        // The independent complete source hash is now verified. Only this point
        // can change the exact picker-approved retained destination handle.
        touched = true;
        destination.set_len(0).map_err(|_| FileIoError::Unknown)?;
        destination
            .seek(SeekFrom::Start(0))
            .map_err(|_| FileIoError::Unknown)?;
        let mut bytes = vec![0; CHUNK_BYTES];
        let copied = (|| {
            let mut remaining = meta.total_bytes;
            while remaining > 0 {
                check(current, cancelled).map_err(|_| FileIoError::Unknown)?;
                let wanted = transfer_chunk_len(remaining);
                let n = spool
                    .read(&mut bytes[..wanted])
                    .map_err(|_| FileIoError::Unknown)?;
                if n == 0 {
                    return Err(FileIoError::Unknown);
                }
                destination
                    .write_all(&bytes[..n])
                    .map_err(|_| FileIoError::Unknown)?;
                remaining -= n as u64;
            }
            destination.flush().map_err(|_| FileIoError::Unknown)?;
            destination.sync_all().map_err(|_| FileIoError::Unknown)?;
            check(current, cancelled).map_err(|_| FileIoError::Unknown)?;
            host.finish_export(&meta.transfer_id)
                .map_err(|_| FileIoError::Unknown)?;
            check(current, cancelled).map_err(|_| FileIoError::Unknown)?;
            Ok(FileIoReceipt::Exported {
                bytes: meta.total_bytes,
                sha256: meta.sha256.clone(),
            })
        })();
        bytes.fill(0);
        copied
    })();
    if result.is_err() {
        // A failed publication may still leave a host-side transfer alive.
        // Attempt cleanup even when the destination was already touched.
        let cancel_failed = host.cancel(&meta.transfer_id).is_err();
        if touched || cancel_failed {
            return Err(FileIoError::Unknown);
        }
    }
    result
}

#[allow(
    dead_code,
    reason = "Retained bounded file worker API with cancellation/join fixture coverage; current controllers use domain workers"
)]
pub struct NativeFileIoTask {
    cancelled: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<FileIoReceipt, FileIoError>>>,
}
#[allow(
    dead_code,
    reason = "Retained bounded file worker API with import cancellation/join fixture coverage; export integration remains unaccepted"
)]
impl NativeFileIoTask {
    pub fn import(
        mut file: File,
        host: Arc<dyn PrivateFileHost>,
        purpose: &'static str,
        name: String,
        current: Current,
    ) -> Result<Self, FileIoError> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let worker = thread::Builder::new()
            .name("native-file-import".into())
            .spawn(move || {
                upload_held_file(&mut file, host.as_ref(), purpose, name, &current, &stop)
            })
            .map_err(|_| FileIoError::Unavailable)?;
        Ok(Self {
            cancelled,
            worker: Some(worker),
        })
    }
    pub fn export(
        mut destination: File,
        mut private_spool: File,
        host: Arc<dyn PrivateFileHost>,
        job: String,
        current: Current,
    ) -> Result<Self, FileIoError> {
        let cancelled = Arc::new(AtomicBool::new(false));
        let stop = cancelled.clone();
        let worker = thread::Builder::new()
            .name("native-file-export".into())
            .spawn(move || {
                export_to_held_file(
                    &mut destination,
                    &mut private_spool,
                    host.as_ref(),
                    &job,
                    &current,
                    &stop,
                )
            })
            .map_err(|_| FileIoError::Unavailable)?;
        Ok(Self {
            cancelled,
            worker: Some(worker),
        })
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    /// Nonblocking; None means the domain must keep its close gate outstanding.
    pub fn poll(&mut self) -> Option<Result<FileIoReceipt, FileIoError>> {
        if !self.worker.as_ref()?.is_finished() {
            return None;
        }
        Some(
            self.worker
                .take()
                .unwrap()
                .join()
                .unwrap_or(Err(FileIoError::Unknown)),
        )
    }
    pub fn joined(&self) -> bool {
        self.worker.is_none()
    }
}
impl Drop for NativeFileIoTask {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs::{self, OpenOptions},
        path::PathBuf,
        sync::{atomic::AtomicU64, Mutex},
    };
    static NEXT: AtomicU64 = AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "native-file-io-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn file(&self, name: &str, bytes: &[u8]) -> File {
            let mut f = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .open(self.0.join(name))
                .unwrap();
            f.write_all(bytes).unwrap();
            f.rewind().unwrap();
            f
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    struct Host {
        bytes: Mutex<Vec<u8>>,
        output: Vec<u8>,
        bad_hash: bool,
        revoke_chunk: Option<Arc<AtomicBool>>,
        revoke_finish: Option<Arc<AtomicBool>>,
        cancels: AtomicU64,
    }
    impl PrivateFileHost for Host {
        fn begin_import(&self, m: ImportMetadata) -> Result<String, FileIoError> {
            assert!(matches!(
                m.purpose,
                "financeCsv" | "codeImage" | "codeConversation"
            ));
            assert!(matches!(
                m.name.as_str(),
                "import.csv" | "image.png" | "chat.json"
            ));
            Ok("transfer".into())
        }
        fn import_chunk(&self, _: &str, offset: u64, bytes: &[u8]) -> Result<u64, FileIoError> {
            assert!(bytes.len() <= CHUNK_BYTES);
            let mut b = self.bytes.lock().unwrap();
            assert_eq!(b.len() as u64, offset);
            b.extend(bytes);
            Ok(b.len() as u64)
        }
        fn finish_import(&self, _: &str) -> Result<String, FileIoError> {
            Ok("one-use-grant".into())
        }
        fn cancel(&self, _: &str) -> Result<(), FileIoError> {
            self.cancels.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
        fn begin_export(&self, _: &str) -> Result<ExportMetadata, FileIoError> {
            Ok(ExportMetadata {
                transfer_id: "output".into(),
                total_bytes: self.output.len() as u64,
                sha256: if self.bad_hash {
                    "a".repeat(64)
                } else {
                    format!("{:x}", Sha256::digest(&self.output))
                },
            })
        }
        fn export_chunk(&self, _: &str, offset: u64) -> Result<Vec<u8>, FileIoError> {
            if let Some(flag) = &self.revoke_chunk {
                flag.store(false, Ordering::Release);
            }
            let offset = offset as usize;
            Ok(self.output[offset..(offset + CHUNK_BYTES).min(self.output.len())].to_vec())
        }
        fn finish_export(&self, _: &str) -> Result<(), FileIoError> {
            if let Some(flag) = &self.revoke_finish {
                flag.store(false, Ordering::Release);
            }
            Ok(())
        }
    }
    fn host(bytes: &[u8], bad_hash: bool) -> Host {
        Host {
            bytes: Mutex::new(vec![]),
            output: bytes.to_vec(),
            bad_hash,
            revoke_chunk: None,
            revoke_finish: None,
            cancels: AtomicU64::new(0),
        }
    }
    fn current() -> Current {
        Arc::new(|| true)
    }
    #[test]
    fn generated_png_transfer_uses_the_same_bounded_channel() {
        let mut bytes = vec![137, 80, 78, 71, 13, 10, 26, 10];
        bytes.extend(vec![42; CHUNK_BYTES + 3]);
        let destination = host(b"", false);
        assert_eq!(
            upload_generated_png(
                &bytes,
                &destination,
                "image.png".into(),
                &current(),
                &AtomicBool::new(false)
            ),
            Ok(FileIoReceipt::Imported {
                grant: "one-use-grant".into()
            })
        );
        assert_eq!(*destination.bytes.lock().unwrap(), bytes);
        let rejected = host(b"", false);
        assert_eq!(
            upload_generated_png(
                b"not a png",
                &rejected,
                "image.png".into(),
                &current(),
                &AtomicBool::new(false)
            ),
            Err(FileIoError::Rejected)
        );
        assert!(rejected.bytes.lock().unwrap().is_empty());
    }
    #[test]
    fn code_uploads_use_finite_purposes_and_independent_size_limits() {
        let t = Temp::new();
        for (purpose, name, limit) in [
            ("codeImage", "image.png", 8 * 1024 * 1024),
            ("codeConversation", "chat.json", 128 * 1024 * 1024),
        ] {
            let mut f = t.file(name, b"held bytes");
            let h = host(b"", false);
            assert!(matches!(
                upload_held_file(
                    &mut f,
                    &h,
                    purpose,
                    name.into(),
                    &current(),
                    &AtomicBool::new(false)
                ),
                Ok(FileIoReceipt::Imported { .. })
            ));
            f.set_len(limit + 1).unwrap();
            assert_eq!(
                upload_held_file(
                    &mut f,
                    &h,
                    purpose,
                    name.into(),
                    &current(),
                    &AtomicBool::new(false)
                ),
                Err(FileIoError::Rejected)
            );
        }
    }
    #[test]
    fn upload_reads_original_unicode_handle_after_path_substitution() {
        let t = Temp::new();
        let original = "Date,Description,Amount\n2026-11-06,茶 🧭,1.23".as_bytes();
        let mut f = t.file("交易.csv", original);
        fs::rename(t.0.join("交易.csv"), t.0.join("retained.csv")).unwrap();
        fs::write(t.0.join("交易.csv"), b"replacement").unwrap();
        let h = host(b"", false);
        assert_eq!(
            upload_held_file(
                &mut f,
                &h,
                "financeCsv",
                "import.csv".into(),
                &current(),
                &AtomicBool::new(false)
            ),
            Ok(FileIoReceipt::Imported {
                grant: "one-use-grant".into()
            })
        );
        assert_eq!(*h.bytes.lock().unwrap(), original);
        drop(f);
    }
    #[test]
    fn transfer_chunk_length_bounds_u64_before_narrowing() {
        assert_eq!(transfer_chunk_len(0), 0);
        assert_eq!(transfer_chunk_len(1), 1);
        assert_eq!(transfer_chunk_len(CHUNK_BYTES as u64), CHUNK_BYTES);
        assert_eq!(transfer_chunk_len(CHUNK_BYTES as u64 + 1), CHUNK_BYTES);
        assert_eq!(transfer_chunk_len(u64::MAX), CHUNK_BYTES);
    }
    #[::core::prelude::v1::test]
    fn bad_output_hash_preserves_destination_before_any_truncate() {
        let t = Temp::new();
        let mut destination = t.file("chosen.txt", b"KEEP ORIGINAL");
        let mut spool = t.file("spool", b"");
        let h = host(b"bad output", true);
        assert_eq!(
            export_to_held_file(
                &mut destination,
                &mut spool,
                &h,
                "job",
                &current(),
                &AtomicBool::new(false)
            ),
            Err(FileIoError::Rejected)
        );
        assert_eq!(fs::read(t.0.join("chosen.txt")).unwrap(), b"KEEP ORIGINAL");
        drop(destination);
        drop(spool);
    }
    #[test]
    fn save_uses_retained_destination_handle_and_flushes_exact_output() {
        let t = Temp::new();
        let mut destination = t.file("selected.txt", b"old destination");
        let mut spool = t.file("spool", b"");
        fs::rename(t.0.join("selected.txt"), t.0.join("retained.txt")).unwrap();
        fs::write(t.0.join("selected.txt"), b"new occupant").unwrap();
        let bytes = vec![42; CHUNK_BYTES * 3 + 17];
        let h = host(&bytes, false);
        assert!(matches!(
            export_to_held_file(
                &mut destination,
                &mut spool,
                &h,
                "job",
                &current(),
                &AtomicBool::new(false)
            ),
            Ok(FileIoReceipt::Exported { .. })
        ));
        assert_eq!(fs::read(t.0.join("retained.txt")).unwrap(), bytes);
        assert_eq!(fs::read(t.0.join("selected.txt")).unwrap(), b"new occupant");
        drop(destination);
        drop(spool);
    }
    #[test]
    fn revoke_during_download_preserves_destination_and_late_save_receipt_is_unknown() {
        for after_write in [false, true] {
            let t = Temp::new();
            let mut destination = t.file("selected.txt", b"original");
            let mut spool = t.file("spool", b"");
            let live = Arc::new(AtomicBool::new(true));
            let token = live.clone();
            let current: Current = Arc::new(move || token.load(Ordering::Acquire));
            let mut h = host(b"new output", false);
            if after_write {
                h.revoke_finish = Some(live);
            } else {
                h.revoke_chunk = Some(live);
            }
            assert_eq!(
                export_to_held_file(
                    &mut destination,
                    &mut spool,
                    &h,
                    "job",
                    &current,
                    &AtomicBool::new(false)
                ),
                Err(if after_write {
                    FileIoError::Unknown
                } else {
                    FileIoError::Cancelled
                })
            );
            assert_eq!(h.cancels.load(Ordering::Relaxed), 1);
            assert_eq!(
                fs::read(t.0.join("selected.txt")).unwrap(),
                if after_write {
                    b"new output".as_slice()
                } else {
                    b"original".as_slice()
                }
            );
            drop(destination);
            drop(spool);
        }
    }
    #[test]
    fn worker_close_cannot_confirm_before_pending_host_callback_returns() {
        use std::sync::Condvar;
        struct Blocking {
            inner: Host,
            entered: AtomicBool,
            gate: (Mutex<bool>, Condvar),
        }
        impl PrivateFileHost for Blocking {
            fn begin_import(&self, m: ImportMetadata) -> Result<String, FileIoError> {
                self.entered.store(true, Ordering::Release);
                let (lock, signal) = &self.gate;
                let mut done = lock.lock().unwrap();
                while !*done {
                    done = signal.wait(done).unwrap();
                }
                self.inner.begin_import(m)
            }
            fn import_chunk(&self, id: &str, o: u64, b: &[u8]) -> Result<u64, FileIoError> {
                self.inner.import_chunk(id, o, b)
            }
            fn finish_import(&self, id: &str) -> Result<String, FileIoError> {
                self.inner.finish_import(id)
            }
            fn cancel(&self, id: &str) -> Result<(), FileIoError> {
                self.inner.cancel(id)
            }
            fn begin_export(&self, j: &str) -> Result<ExportMetadata, FileIoError> {
                self.inner.begin_export(j)
            }
            fn export_chunk(&self, id: &str, o: u64) -> Result<Vec<u8>, FileIoError> {
                self.inner.export_chunk(id, o)
            }
            fn finish_export(&self, id: &str) -> Result<(), FileIoError> {
                self.inner.finish_export(id)
            }
        }
        let t = Temp::new();
        let file = t.file("input.csv", b"Date,Amount\n2026-11-06,1");
        let h = Arc::new(Blocking {
            inner: host(b"", false),
            entered: AtomicBool::new(false),
            gate: (Mutex::new(false), Condvar::new()),
        });
        let mut task = NativeFileIoTask::import(
            file,
            h.clone(),
            "financeCsv",
            "import.csv".into(),
            current(),
        )
        .unwrap();
        while !h.entered.load(Ordering::Acquire) {
            thread::sleep(std::time::Duration::from_millis(1));
        }
        task.cancel();
        assert!(task.poll().is_none());
        assert!(!task.joined());
        *h.gate.0.lock().unwrap() = true;
        h.gate.1.notify_all();
        loop {
            if let Some(result) = task.poll() {
                assert_eq!(result, Err(FileIoError::Cancelled));
                break;
            }
            thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(task.joined());
        assert!(h.inner.bytes.lock().unwrap().is_empty());
    }
}
