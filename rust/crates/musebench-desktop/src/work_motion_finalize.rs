//! Wait on an asynchronous Media Foundation sink without exposing partial output.
use std::{
    sync::{
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
        Arc,
    },
    time::{Duration, Instant},
};
use windows::{
    core::{implement, Result as WinResult, HRESULT},
    Win32::Media::MediaFoundation::{IMFSinkWriterCallback, IMFSinkWriterCallback_Impl},
};

const STOPPED: &str = "Motion MP4 export stopped";

#[implement(IMFSinkWriterCallback)]
struct Completion {
    done: SyncSender<HRESULT>,
    // Windows may still complete its private stream after a cancelled export.
    // Never retain the writer here, as the writer owns the callback.
    _lease: Arc<mpsc::Sender<()>>,
}

impl IMFSinkWriterCallback_Impl for Completion_Impl {
    fn OnFinalize(&self, status: HRESULT) -> WinResult<()> {
        // If the export was cancelled there is no recipient left.
        let _ = self.done.try_send(status);
        Ok(())
    }
    fn OnMarker(&self, _: u32, _: *const core::ffi::c_void) -> WinResult<()> {
        Ok(())
    }
}

pub(super) struct Finalization(Receiver<HRESULT>);
impl Finalization {
    pub fn new() -> Result<(Self, IMFSinkWriterCallback), String> {
        let (done, rx) = mpsc::sync_channel(1);
        let callback = Completion {
            done,
            _lease: super::super::footage::asynchronous::media_lease()?,
        }
        .into();
        Ok((Self(rx), callback))
    }
    pub fn wait(&self, deadline: Instant, current: &impl Fn() -> bool) -> Result<(), String> {
        while current() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match self
                .0
                .recv_timeout(remaining.min(Duration::from_millis(15)))
            {
                Ok(result) => {
                    if !current() || Instant::now() >= deadline {
                        break;
                    }
                    return result
                        .ok()
                        .map_err(|e| format!("Windows MP4 finalization failed ({})", e.code()));
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("Windows did not confirm MP4 finalization".into())
                }
            }
        }
        Err(STOPPED.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{E_FAIL, S_OK};

    #[::core::prelude::v1::test]
    fn cancellation_during_pending_finalization_rejects_late_success() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (done, rx) = mpsc::sync_channel(1);
        let (entered, start) = mpsc::channel();
        let (cancelled, acknowledged) = mpsc::channel();
        let active = AtomicBool::new(true);
        std::thread::scope(|scope| {
            let active_ref = &active;
            let worker = scope.spawn(move || {
                start.recv().unwrap();
                active_ref.store(false, Ordering::SeqCst);
                cancelled.send(()).unwrap();
                done
            });
            let first = std::cell::Cell::new(true);
            let wait = Finalization(rx);
            let result = wait.wait(Instant::now() + Duration::from_secs(2), &|| {
                if first.replace(false) {
                    entered.send(()).unwrap();
                    acknowledged.recv().unwrap();
                    true
                } else {
                    active.load(Ordering::SeqCst)
                }
            });
            assert_eq!(result.unwrap_err(), STOPPED);
            drop(wait);
            let done = worker.join().unwrap();
            assert!(done.try_send(S_OK).is_err());
        });
    }

    #[::core::prelude::v1::test]
    fn disconnected_finalization_never_confirms_output() {
        let (done, rx) = mpsc::sync_channel(1);
        drop(done);
        assert_eq!(
            Finalization(rx).wait(Instant::now() + Duration::from_secs(2), &|| true).unwrap_err(),
            "Windows did not confirm MP4 finalization"
        );
    }
    #[test]
    fn cancelled_or_failed_finalization_never_confirms_output() {
        let (tx, rx) = mpsc::sync_channel(1);
        let wait = Finalization(rx);
        let end = Instant::now() + Duration::from_secs(2);
        tx.send(S_OK).unwrap();
        assert_eq!(wait.wait(end, &|| false).unwrap_err(), STOPPED);
        assert!(wait.wait(Instant::now(), &|| true).is_err());
        drop(wait);
        let (tx, rx) = mpsc::sync_channel(1);
        tx.send(E_FAIL).unwrap();
        assert!(Finalization(rx)
            .wait(end, &|| true)
            .unwrap_err()
            .contains("failed"));
    }
}
