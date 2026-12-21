//! WebView2 can omit WebResourceResponseReceived on CORS subresources.
//! Record contiguous reads of one immutable payload. Seeking, handing out
//! a response and inspecting stream metadata do not count as delivery.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use windows::{
    Win32::{
        Foundation::{E_INVALIDARG, E_NOTIMPL, S_FALSE, S_OK, STG_E_ACCESSDENIED},
        System::Com::{
            ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC,
            STGTY_STREAM, STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END, STREAM_SEEK_SET,
        },
    },
    core::{Error, HRESULT, Ref, Result, implement},
};

#[implement(IStream)]
struct PreviewBody {
    bytes: Arc<[u8]>,
    len: u64,
    // COM calls may arrive on different threads. Cursor operations use
    // try_lock and fail closed on contention or poisoning. No external
    // interface is called while the cursor is held.
    pos: Mutex<u64>,
    live: Arc<AtomicBool>,
    consumed: Arc<AtomicU64>,
}
impl PreviewBody {
    fn current(&self) -> Result<()> {
        if self.live.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(Error::from(STG_E_ACCESSDENIED))
        }
    }
}
pub(super) fn response(
    bytes: Arc<[u8]>,
    live: Arc<AtomicBool>,
    consumed: Arc<AtomicU64>,
) -> IStream {
    PreviewBody {
        len: bytes.len() as u64,
        bytes,
        live,
        consumed,
        pos: Mutex::new(0),
    }
    .into()
}
impl ISequentialStream_Impl for PreviewBody_Impl {
    fn Read(&self, pv: *mut core::ffi::c_void, cb: u32, read: *mut u32) -> HRESULT {
        if !read.is_null() {
            // SAFETY: The invoking COM caller owns this optional writable
            // result for the duration of Read; it is never retained.
            unsafe {
                *read = 0;
            }
        }
        if self.current().is_err() || (pv.is_null() && cb > 0) {
            return STG_E_ACCESSDENIED;
        }
        let Ok(mut pos) = self.pos.try_lock() else {
            return STG_E_ACCESSDENIED;
        };
        // Revocation can race acquisition. Never start a copy after observing
        // a revoked stream. The immutable bytes remain owned by this COM
        // object throughout the synchronous call.
        if self.current().is_err() {
            return STG_E_ACCESSDENIED;
        }
        let count = u64::from(cb).min(self.len.saturating_sub(*pos));
        if count > 0 {
            let from = *pos;
            let through = from + count;
            // SAFETY: ISequentialStream::Read supplies a writable region of cb
            // bytes. The source is a distinct immutable allocation and both
            // bounds were checked against the exact payload above.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    self.bytes.as_ptr().add(from as usize),
                    pv.cast(),
                    count as usize,
                );
            }
            *pos = through;
            if !read.is_null() {
                unsafe {
                    *read = count as u32;
                }
            }
            let _ = self
                .consumed
                .fetch_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                    (from <= old && old < through).then_some(through)
                });
        }
        if count < u64::from(cb) { S_FALSE } else { S_OK }
    }
    fn Write(&self, _: *const core::ffi::c_void, _: u32, _: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}
impl IStream_Impl for PreviewBody_Impl {
    fn Seek(&self, delta: i64, origin: STREAM_SEEK, out: *mut u64) -> Result<()> {
        self.current()?;
        let mut pos = self
            .pos
            .try_lock()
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
        self.current()?;
        let next = (base as i128) + (delta as i128);
        if next < 0 || next > self.len as i128 {
            return Err(Error::from(E_INVALIDARG));
        }
        *pos = next as u64;
        if !out.is_null() {
            // SAFETY: COM requires a non-null result pointer to be writable
            // for the duration of this synchronous Seek call.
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
        // The caller owns the borrowed COM interface and optional output
        // pointers for this synchronous call on the invoking COM thread.
        // Write receives a pointer into this stack buffer only until it
        // returns. No cursor lock is held across that external call. The
        // destination controls its own Write duration.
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
            // The source position advanced even if the destination fails.
            // Publish that count before calling out to the destination.
            read_total += u64::from(read);
            if !read_out.is_null() {
                unsafe { *read_out = read_total; }
            }
            let mut written = 0u32;
            let status = unsafe {
                target.Write(buffer.as_ptr().cast(), read, Some(&mut written))
            };
            if written > read {
                return Err(Error::from(STG_E_ACCESSDENIED));
            }
            written_total += u64::from(written);
            if !written_out.is_null() {
                unsafe { *written_out = written_total; }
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
        // SAFETY: IStream::Stat requires a writable STATSTG for this call.
        unsafe {
            *out = stat;
        }
        Ok(())
    }
    fn Clone(&self) -> Result<IStream> {
        self.current()?;
        let pos = *self
            .pos
            .try_lock()
            .map_err(|_| Error::from(STG_E_ACCESSDENIED))?;
        self.current()?;
        Ok(PreviewBody {
            bytes: self.bytes.clone(),
            len: self.len,
            pos: Mutex::new(pos),
            live: self.live.clone(),
            consumed: self.consumed.clone(),
        }
        .into())
    }
}
