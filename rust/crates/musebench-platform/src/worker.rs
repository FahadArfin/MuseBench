use std::{
    sync::mpsc::{self, Receiver},
    time::Duration,
};

/// Deliberate blocking fixture runs on an owned OS worker, never the GPUI thread.
pub fn deliberate_stall(duration: Duration) -> Receiver<()> {
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        std::thread::sleep(duration);
        let _ = tx.send(());
    });
    rx
}

#[cfg(test)]
mod tests {
    #[test]
    fn worker_stall_returns_without_blocking_caller() {
        let start = std::time::Instant::now();
        let completion = super::deliberate_stall(std::time::Duration::from_millis(300));
        assert!(start.elapsed() < std::time::Duration::from_millis(100));
        assert!(completion.try_recv().is_err());
        completion
            .recv_timeout(std::time::Duration::from_secs(2))
            .unwrap();
    }
}
