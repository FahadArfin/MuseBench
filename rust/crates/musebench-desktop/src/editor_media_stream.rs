//! Bounded read-only COM stream over the retained delete-on-close media spool.
use std::{
    fs::File,
    os::windows::fs::FileExt,
    sync::{
        Arc, Mutex, MutexGuard, TryLockError,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOTIMPL, S_FALSE, S_OK, STG_E_ACCESSDENIED, STG_E_LOCKVIOLATION},
        System::Com::{
            ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC,
            STGTY_STREAM, STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END, STREAM_SEEK_SET,
        },
    },
    core::{Error, HRESULT, Ref, Result, implement},
};
const BUDGET: u64 = 128 * 1024 * 1024;
#[implement(IStream)]
struct MediaStream {
    file: Arc<File>,
    start: u64,
    len: u64,
    pos: Mutex<u64>,
    revoked: Arc<AtomicBool>,
    used: Arc<AtomicU64>,
}
impl MediaStream {
    // COM invokes these methods on the caller's thread. Never wait behind an
    // in-flight filesystem read during seek, clone, or shutdown. A busy cursor
    // is reported as a lock violation and the caller may retry while current.
    // A read already inside seek_read can still wait on the Windows filesystem.
    fn position(&self) -> std::result::Result<MutexGuard<'_, u64>, HRESULT> {
        self.current().map_err(|_| STG_E_ACCESSDENIED)?;
        let pos = self.pos.try_lock().map_err(|error| match error {
            TryLockError::WouldBlock => STG_E_LOCKVIOLATION,
            TryLockError::Poisoned(_) => STG_E_ACCESSDENIED,
        })?;
        self.current().map_err(|_| STG_E_ACCESSDENIED)?;
        Ok(pos)
    }

    fn current(&self) -> Result<()> {
        if self.revoked.load(Ordering::Acquire) {
            Err(Error::from(STG_E_ACCESSDENIED))
        } else {
            Ok(())
        }
    }
}
pub fn make(
    file: Arc<File>,
    start: u64,
    len: u64,
    revoked: Arc<AtomicBool>,
    used: Arc<AtomicU64>,
) -> IStream {
    MediaStream {
        file,
        start,
        len,
        pos: Mutex::new(0),
        revoked,
        used,
    }
    .into()
}
impl ISequentialStream_Impl for MediaStream_Impl {
    fn Read(&self, pv: *mut core::ffi::c_void, cb: u32, pcbread: *mut u32) -> HRESULT {
        if !pcbread.is_null() {
            unsafe {
                *pcbread = 0;
            }
        }
        if self.current().is_err() || cb > 0 && pv.is_null() {
            return STG_E_ACCESSDENIED;
        }
        let mut pos = match self.position() {
            Ok(pos) => pos,
            Err(error) => return error,
        };
        let wanted = (cb as u64).min(self.len.saturating_sub(*pos));
        // Reject malformed ranges before reserving the shared budget or touching
        // the caller's buffer. The final byte offset must be representable too.
        let Some(offset) = self.start.checked_add(*pos) else {
            return STG_E_ACCESSDENIED;
        };
        if wanted > 0 && offset.checked_add(wanted - 1).is_none() {
            return STG_E_ACCESSDENIED;
        }
        if self
            .used
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(wanted).filter(|n| *n <= BUDGET)
            })
            .is_err()
        {
            return STG_E_ACCESSDENIED;
        }
        let mut done = 0usize;
        while done < wanted as usize {
            if self.current().is_err() {
                return STG_E_ACCESSDENIED;
            }
            let n = (wanted as usize - done).min(32768);
            let out = unsafe { std::slice::from_raw_parts_mut((pv as *mut u8).add(done), n) };
            match self.file.seek_read(out, offset + done as u64) {
                Ok(0) | Err(_) => return STG_E_ACCESSDENIED,
                Ok(read) => done += read,
            }
        }
        *pos += done as u64;
        if !pcbread.is_null() {
            unsafe {
                *pcbread = done as u32;
            }
        }
        if done < cb as usize { S_FALSE } else { S_OK }
    }
    fn Write(&self, _: *const core::ffi::c_void, _: u32, _: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}
impl IStream_Impl for MediaStream_Impl {
    fn Seek(&self, delta: i64, origin: STREAM_SEEK, out: *mut u64) -> Result<()> {
        let mut pos = self.position().map_err(Error::from)?;
        let base = if origin == STREAM_SEEK_SET {
            0
        } else if origin == STREAM_SEEK_CUR {
            *pos
        } else if origin == STREAM_SEEK_END {
            self.len
        } else {
            return Err(Error::from(E_INVALIDARG));
        };
        let next = (base as i128) + (delta as i128);
        if next < 0 || next > self.len as i128 {
            return Err(Error::from(E_INVALIDARG));
        }
        *pos = next as u64;
        if !out.is_null() {
            unsafe {
                *out = *pos;
            }
        }
        Ok(())
    }
    fn SetSize(&self, _: u64) -> Result<()> {
        Err(Error::from(STG_E_ACCESSDENIED))
    }
    fn CopyTo(
        &self,
        target: Ref<'_, IStream>,
        count: u64,
        read_out: *mut u64,
        written_out: *mut u64,
    ) -> Result<()> {
        let target = target.ok()?;
        let mut read_total = 0u64;
        let mut written_total = 0u64;
        let mut buffer = [0u8; 32768];
        if !read_out.is_null() {
            unsafe {
                *read_out = 0;
            }
        }
        if !written_out.is_null() {
            unsafe {
                *written_out = 0;
            }
        }
        while read_total < count {
            let requested = (count - read_total).min(buffer.len() as u64) as u32;
            let mut read = 0u32;
            let status = ISequentialStream_Impl::Read(
                self,
                buffer.as_mut_ptr().cast(),
                requested,
                &mut read,
            );
            if status.is_err() {
                return Err(Error::from(status));
            }
            if read == 0 {
                break;
            }
            // Read has already advanced this stream, even if the destination
            // subsequently fails. Report that progress on every return path.
            read_total += read as u64;
            if !read_out.is_null() {
                unsafe { *read_out = read_total; }
            }
            let mut written = 0u32;
            let status = unsafe { target.Write(buffer.as_ptr().cast(), read, Some(&mut written)) };
            if written > read {
                return Err(Error::from(STG_E_ACCESSDENIED));
            }
            written_total += written as u64;
            if !written_out.is_null() {
                unsafe {
                    *written_out = written_total;
                }
            }
            status.ok()?;
            if written != read {
                return Err(Error::from(STG_E_ACCESSDENIED));
            }
        }
        buffer.fill(0);
        Ok(())
    }
    fn Commit(&self, _: &STGC) -> Result<()> {
        Err(Error::from(STG_E_ACCESSDENIED))
    }
    fn Revert(&self) -> Result<()> {
        Err(Error::from(STG_E_ACCESSDENIED))
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(Error::from(E_NOTIMPL))
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(Error::from(E_NOTIMPL))
    }
    fn Stat(&self, out: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        self.current()?;
        if out.is_null() {
            return Err(Error::from(E_INVALIDARG));
        }
        let stat = STATSTG {
            r#type: STGTY_STREAM.0 as u32,
            cbSize: self.len,
            ..Default::default()
        };
        unsafe {
            *out = stat;
        }
        Ok(())
    }
    fn Clone(&self) -> Result<IStream> {
        let pos = *self.position().map_err(Error::from)?;
        Ok(MediaStream {
            file: self.file.clone(),
            start: self.start,
            len: self.len,
            pos: Mutex::new(pos),
            revoked: self.revoked.clone(),
            used: self.used.clone(),
        }
        .into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn retained_ranges_and_revocation_are_enforced() {
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy).unwrap();
        let path = std::env::temp_dir().join(format!(
            "musebench-media-stream-{:x}.tmp",
            u128::from_le_bytes(entropy)
        ));
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .unwrap();
        file.write_all(b"0123456789").unwrap();
        file.flush().unwrap();
        let revoked = Arc::new(AtomicBool::new(false));
        let used = Arc::new(AtomicU64::new(0));
        let stream = make(Arc::new(file), 2, 5, revoked.clone(), used.clone());
        let mut bytes = [0u8; 5];
        let mut n = 0u32;
        unsafe {
            assert!(
                stream
                    .Read(bytes.as_mut_ptr().cast(), 5, Some(&mut n))
                    .is_ok()
            );
        }
        assert_eq!(&bytes, b"23456");
        assert_eq!(n, 5);
        assert_eq!(used.load(Ordering::Acquire), 5);
        unsafe {
            stream.Seek(1, STREAM_SEEK_SET, None).unwrap();
        }
        let mut short = [0u8; 2];
        unsafe {
            assert!(
                stream
                    .Read(short.as_mut_ptr().cast(), 2, Some(&mut n))
                    .is_ok()
            );
        }
        assert_eq!(&short, b"34");
        revoked.store(true, Ordering::Release);
        unsafe {
            assert!(
                stream
                    .Read(short.as_mut_ptr().cast(), 1, Some(&mut n))
                    .is_err()
            );
        }
        unsafe {
            assert!(stream.Seek(0, STREAM_SEEK_SET, None).is_err());
            assert!(stream.Clone().is_err());
        }
        drop(stream);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn busy_cursor_and_revoked_stream_are_rejected_without_waiting() {
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy).unwrap();
        let path = std::env::temp_dir().join(format!("musebench-media-busy-{:x}.tmp", u128::from_le_bytes(entropy)));
        let file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).unwrap();
        let revoked = Arc::new(AtomicBool::new(false));
        let stream = MediaStream {
            file: Arc::new(file), start: 0, len: 1, pos: Mutex::new(0),
            revoked: revoked.clone(), used: Arc::new(AtomicU64::new(0)),
        };
        let held = stream.pos.lock().unwrap();
        assert_eq!(stream.position().unwrap_err(), STG_E_LOCKVIOLATION);
        revoked.store(true, Ordering::Release);
        assert_eq!(stream.position().unwrap_err(), STG_E_ACCESSDENIED);
        drop(held);
        assert_eq!(stream.position().unwrap_err(), STG_E_ACCESSDENIED);
        drop(stream);
        std::fs::remove_file(path).unwrap();
    }

    #[::core::prelude::v1::test]
    fn overflowing_range_is_rejected_before_reading() {
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy).unwrap();
        let path = std::env::temp_dir().join(format!("musebench-media-overflow-{:x}.tmp", u128::from_le_bytes(entropy)));
        let file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).unwrap();
        let used = Arc::new(AtomicU64::new(0));
        let stream = make(Arc::new(file), u64::MAX, 2, Arc::new(AtomicBool::new(false)), used.clone());
        let mut bytes = [0u8; 2];
        let mut n = 99;
        unsafe { assert!(stream.Read(bytes.as_mut_ptr().cast(), 2, Some(&mut n)).is_err()); }
        assert_eq!(n, 0);
        assert_eq!(used.load(Ordering::Acquire), 0);
        drop(stream);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn copy_reports_read_progress_when_destination_rejects_write() {
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy).unwrap();
        let path = std::env::temp_dir().join(format!("musebench-media-copy-{:x}.tmp", u128::from_le_bytes(entropy)));
        let mut file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).unwrap();
        file.write_all(b"test").unwrap();
        let file = Arc::new(file);
        let revoked = Arc::new(AtomicBool::new(false));
        let used = Arc::new(AtomicU64::new(0));
        let source = make(file.clone(), 0, 4, revoked.clone(), used.clone());
        let destination = make(file.clone(), 0, 4, revoked, used);
        let (mut read, mut written) = (99, 99);
        unsafe { assert!(source.CopyTo(&destination, 4, Some(&mut read), Some(&mut written)).is_err()); }
        assert_eq!((read, written), (4, 0));
        drop((source, destination, file));
        std::fs::remove_file(path).unwrap();
    }
}
