//! Revocable read-only COM stream over the exact held audio or video source.
use std::{
    fs::File,
    os::windows::fs::FileExt,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
};
use windows::{
    core::{implement, Error, Ref, Result, HRESULT},
    Win32::{
        Foundation::{E_INVALIDARG, E_NOTIMPL, STG_E_ACCESSDENIED, S_FALSE, S_OK},
        System::Com::{
            ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC,
            STGTY_STREAM, STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END, STREAM_SEEK_SET,
        },
    },
};
const BUDGET: u64 = 4 * 1024 * 1024 * 1024;
#[implement(IStream)]
struct MediaStream {
    file: Arc<File>,
    start: u64,
    len: u64,
    pos: Mutex<u64>,
    revoked: Arc<AtomicBool>,
    used: Arc<AtomicU64>,
    hide: Option<u64>,
}
impl MediaStream {
    fn current(&self) -> Result<()> {
        if self.revoked.load(Ordering::Acquire) || self.hide.is_some_and(|at| {
            at.checked_sub(self.start).and_then(|i| i.checked_add(4)).is_none_or(|end| end > self.len)
                || at.checked_add(4).is_none()
        }) {
            Err(Error::from(STG_E_ACCESSDENIED))
        } else {
            Ok(())
        }
    }
}
pub(in super::super) fn make(
    file: Arc<File>,
    start: u64,
    len: u64,
    revoked: Arc<AtomicBool>,
    used: Arc<AtomicU64>,
) -> IStream {
    make_audio(file, start, len, revoked, used, None)
}

// Only the audio reader sees this overlay. Read calls can split the type
// anywhere, so check and patch exactly the intersection with this read.
fn overlay(bytes: &mut [u8], offset: u64, at: u64) -> bool {
    let start = offset.max(at);
    let end = offset.saturating_add(bytes.len() as u64).min(at.saturating_add(4));
    if start >= end { return true; }
    let range = (start - at) as usize..(end - at) as usize;
    let target = &mut bytes[(start - offset) as usize..(end - offset) as usize];
    if *target != b"edts"[range.clone()] { return false; }
    target.copy_from_slice(&b"free"[range]);
    true
}

pub(in super::super) fn make_audio(
    file: Arc<File>, start: u64, len: u64, revoked: Arc<AtomicBool>,
    used: Arc<AtomicU64>, hide: Option<u64>,
) -> IStream {
    MediaStream {
        hide,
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
        let Ok(mut pos) = self.pos.lock() else {
            return STG_E_ACCESSDENIED;
        };
        let wanted = (cb as u64).min(self.len.saturating_sub(*pos));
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
            let Some(offset) = self.start.checked_add(*pos) else {
                return STG_E_ACCESSDENIED;
            };
            match self.file.seek_read(out, offset) {
                Ok(0) | Err(_) => return STG_E_ACCESSDENIED,
                Ok(read) => {
                    if self.hide.is_some_and(|at| !overlay(&mut out[..read], offset, at)) {
                        return STG_E_ACCESSDENIED;
                    }
                    // Report and retain progress even if a subsequent read
                    // fails or the stream is revoked between chunks.
                    done += read;
                    *pos += read as u64;
                    if !pcbread.is_null() {
                        unsafe { *pcbread = done as u32; }
                    }
                }
            }
        }
        if done < cb as usize {
            S_FALSE
        } else {
            S_OK
        }
    }
    fn Write(&self, _: *const core::ffi::c_void, _: u32, _: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}
impl IStream_Impl for MediaStream_Impl {
    fn Seek(&self, delta: i64, origin: STREAM_SEEK, out: *mut u64) -> Result<()> {
        self.current()?;
        let mut pos = self
            .pos
            .lock()
            .map_err(|_| Error::from(STG_E_ACCESSDENIED))?;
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
                read_total += read as u64;
                if !read_out.is_null() {
                    unsafe { *read_out = read_total; }
                }
                return Err(Error::from(status));
            }
            if read == 0 {
                break;
            }
            // The source cursor has advanced even when the destination fails.
            // Publish the read count before invoking that destination.
            read_total += read as u64;
            if !read_out.is_null() {
                unsafe {
                    *read_out = read_total;
                }
            }
            let mut written = 0u32;
            let status = unsafe {
                target.Write(buffer.as_ptr().cast(), read, Some(&mut written))
            };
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
        self.current()?;
        let pos = *self
            .pos
            .lock()
            .map_err(|_| Error::from(STG_E_ACCESSDENIED))?;
        Ok(MediaStream {
            file: self.file.clone(),
            start: self.start,
            hide: self.hide,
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

    #[::core::prelude::v1::test]
    fn audio_edit_overlay_is_absolute_split_safe_and_read_only() {
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy).unwrap();
        let path = std::env::temp_dir().join(format!("musebench-edts-{:x}.tmp", u128::from_le_bytes(entropy)));
        let mut file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).unwrap();
        file.write_all(b"AB12edts34").unwrap();
        file.flush().unwrap();
        let file = Arc::new(file);
        let revoked = Arc::new(AtomicBool::new(false));
        let used = Arc::new(AtomicU64::new(0));
        let open = |at| make_audio(file.clone(), 2, 8, revoked.clone(), used.clone(), Some(at));
        let stream = open(4);
        unsafe {
            let mut prefix = [0u8; 4];
            let mut suffix = [0u8; 4];
            stream.Read(prefix.as_mut_ptr().cast(), 4, None).ok().unwrap();
            let clone = stream.Clone().unwrap();
            clone.Read(suffix.as_mut_ptr().cast(), 4, None).ok().unwrap();
            assert_eq!(&prefix, b"12fr");
            assert_eq!(&suffix, b"ee34");
            stream.Seek(2, STREAM_SEEK_SET, None).unwrap();
            stream.Read(prefix.as_mut_ptr().cast(), 4, None).ok().unwrap();
            assert_eq!(&prefix, b"free");
            assert_eq!(used.load(Ordering::Acquire), 12);
            for at in [1, 2, 7, u64::MAX] {
                assert!(open(at).Read(prefix.as_mut_ptr().cast(), 4, None).is_err());
            }
            revoked.store(true, Ordering::Release);
            assert!(clone.Seek(0, STREAM_SEEK_SET, None).is_err());
        }
        drop(stream);
        drop(file);
        assert_eq!(std::fs::read(&path).unwrap(), b"AB12edts34");
        std::fs::remove_file(path).unwrap();
    }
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
            assert!(stream
                .Read(bytes.as_mut_ptr().cast(), 5, Some(&mut n))
                .is_ok());
        }
        assert_eq!(&bytes, b"23456");
        assert_eq!(n, 5);
        assert_eq!(used.load(Ordering::Acquire), 5);
        unsafe {
            stream.Seek(1, STREAM_SEEK_SET, None).unwrap();
        }
        let mut short = [0u8; 2];
        unsafe {
            assert!(stream
                .Read(short.as_mut_ptr().cast(), 2, Some(&mut n))
                .is_ok());
        }
        assert_eq!(&short, b"34");
        // A read-only destination rejects Write, but CopyTo has already
        // consumed the source bytes and must report that progress.
        let destination = unsafe { stream.Clone().unwrap() };
        let mut read_total = 99u64;
        let mut written_total = 99u64;
        unsafe {
            stream.Seek(0, STREAM_SEEK_SET, None).unwrap();
            assert!(stream.CopyTo(&destination, 5, Some(&mut read_total), Some(&mut written_total)).is_err());
        }
        assert_eq!(read_total, 5);
        assert_eq!(written_total, 0);
        drop(destination);
        revoked.store(true, Ordering::Release);
        unsafe {
            assert!(stream
                .Read(short.as_mut_ptr().cast(), 1, Some(&mut n))
                .is_err());
        }
        drop(stream);
        std::fs::remove_file(path).unwrap();
    }
    #[::core::prelude::v1::test]
    fn short_backing_file_reports_partial_read_and_cursor_on_failure() {
        let mut entropy = [0u8; 16];
        getrandom::fill(&mut entropy).unwrap();
        let path = std::env::temp_dir().join(format!("musebench-short-stream-{:x}.tmp", u128::from_le_bytes(entropy)));
        let mut file = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path).unwrap();
        file.write_all(b"abc").unwrap();
        file.flush().unwrap();
        let stream = make(Arc::new(file), 0, 8, Arc::new(AtomicBool::new(false)), Arc::new(AtomicU64::new(0)));
        let mut bytes = [0u8; 8];
        let mut read = 0u32;
        unsafe {
            assert!(stream.Read(bytes.as_mut_ptr().cast(), 8, Some(&mut read)).is_err());
            let mut position = 0u64;
            stream.Seek(0, STREAM_SEEK_CUR, Some(&mut position)).unwrap();
            assert_eq!(position, 3);
        }
        assert_eq!(read, 3);
        assert_eq!(&bytes[..3], b"abc");
        drop(stream);
        std::fs::remove_file(path).unwrap();
    }

}
