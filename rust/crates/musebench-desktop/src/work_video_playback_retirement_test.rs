//! Exercise the real playback retirement API without a codec or an external controller.
use super::*;

struct Resource(SyncSender<()>);
impl Drop for Resource {
    fn drop(&mut self) {
        let _ = self.0.try_send(());
    }
}

#[test]
fn stop_joins_after_stalled_worker_releases_resources() {
    for delayed in [false, true] {
        let (send, receive) = mpsc::sync_channel::<Request>(1);
        let (entered, entry) = mpsc::sync_channel(1);
        let (cancelled, cancellation) = mpsc::sync_channel(1);
        let (allow_cleanup, cleanup_gate) = mpsc::sync_channel(1);
        let (released, release) = mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let worker = std::thread::spawn(move || {
            let _resource = Resource(released);
            let _request = receive.recv_timeout(Duration::from_secs(5))
                .map_err(|_| "Request never arrived".to_string())?;
            let _ = entered.try_send(());
            // A bounded stand-in for a decoder read waiting for cancellation.
            let deadline = Instant::now() + Duration::from_secs(5);
            while !worker_stop.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
            if !worker_stop.load(Ordering::Acquire) {
                return Err("Cancellation did not arrive".into());
            }
            let _ = cancelled.try_send(());
            if delayed {
                // A failed assertion in the test cannot leave the worker stuck.
                cleanup_gate.recv_timeout(Duration::from_secs(5))
                    .map_err(|_| "Cleanup gate timed out".to_string())?;
            }
            Ok(())
        });
        let mut playback = Playback {
            item: String::new(), revision: 0,
            active: Arc::new(AtomicBool::new(true)), stop,
            send: Some(send), worker: Some(worker),
            opens: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        };
        playback.queue_probe_frame(6000);
        entry.recv_timeout(Duration::from_secs(5)).unwrap();
        let (done, completion) = mpsc::sync_channel(1);
        let _join = std::thread::spawn(move || {
            let _ = done.try_send(playback.stop());
        });
        cancellation.recv_timeout(Duration::from_secs(5)).unwrap();
        if delayed {
            assert!(matches!(completion.try_recv(), Err(mpsc::TryRecvError::Empty)));
            allow_cleanup.try_send(()).unwrap();
        }
        completion.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
        // stop() must have joined after the resource destructor ran.
        release.try_recv().unwrap();
    }
}
