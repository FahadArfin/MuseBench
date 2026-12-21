use musebench_platform::profile::PilotProfile;
use serde::Serialize;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

pub const CODE: &str = "pilot.code";
pub const BROWSER: &str = "pilot.browser-probe";
pub const COMPOSER: &str = "pilot.composer";
pub const STALL: &str = "pilot.stall-worker";

#[derive(Debug, Clone, Serialize)]
pub struct SemanticNode {
    pub id: &'static str,
    pub label: &'static str,
    pub role: &'static str,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SemanticSnapshot {
    pub schema_version: u32,
    pub revision: u64,
    pub route: &'static str,
    pub composer_utf16_length: usize,
    pub worker_stalled: bool,
    pub nodes: Vec<SemanticNode>,
    pub browser: Option<crate::webview::BrowserSnapshot>,
    pub chat: Option<crate::chat::ChatObservation>,
}

pub fn snapshot(
    revision: u64,
    browser: bool,
    composer_utf16_length: usize,
    worker_stalled: bool,
) -> SemanticSnapshot {
    SemanticSnapshot {
        schema_version: 1,
        revision,
        route: if browser { "browser-probe" } else { "code" },
        composer_utf16_length,
        worker_stalled,
        browser: None,
        chat: None,
        nodes: vec![
            SemanticNode {
                id: CODE,
                label: "Code",
                role: "button",
                enabled: true,
            },
            SemanticNode {
                id: BROWSER,
                label: "Browser probe",
                role: "button",
                enabled: true,
            },
            SemanticNode {
                id: COMPOSER,
                label: "Fixture draft",
                role: "multiline-textbox",
                enabled: !browser,
            },
            SemanticNode {
                id: STALL,
                label: "Stall worker for 30 seconds",
                role: "button",
                enabled: !worker_stalled,
            },
        ]
        .into_iter()
        .filter(|node| !browser || node.id != COMPOSER)
        .collect(),
    }
}

#[derive(Clone)]
pub struct Observer {
    latest: Arc<Mutex<Option<SemanticSnapshot>>>,
    signal: SyncSender<()>,
}
impl Observer {
    fn snapshot(&self) -> Option<SemanticSnapshot> {
        self.latest.lock().ok().and_then(|latest| latest.clone())
    }

    pub fn publish(&self, snapshot: SemanticSnapshot) {
        if let Ok(mut latest) = self.latest.lock() {
            *latest = Some(snapshot);
        }
        let _ = self.signal.try_send(());
    }
}
pub struct ObservationOwner {
    pub observer: Observer,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    profile: Arc<PilotProfile>,
}
impl ObservationOwner {
    pub fn new(profile: Arc<PilotProfile>) -> Self {
        let (signal, rx) = mpsc::sync_channel(1);
        let latest: Arc<Mutex<Option<SemanticSnapshot>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = stop.clone();
        let worker_latest = latest.clone();
        let worker_profile = profile.clone();
        let worker = thread::spawn(move || {
            while !worker_stop.load(Ordering::Acquire) {
                if rx.recv_timeout(Duration::from_millis(50)).is_ok() {
                    // Release the observer lock before serialization or profile I/O.
                    let snapshot = { worker_latest.lock().ok().and_then(|s| s.clone()) };
                    if let Some(snapshot) = snapshot {
                        match serde_json::to_vec(&snapshot) {
                            Ok(bytes) => {
                                if let Err(error) = worker_profile.write_semantic_snapshot(&bytes) {
                                    eprintln!("Pilot semantic observation write rejected: {error}");
                                }
                            }
                            Err(error) => eprintln!("Pilot semantic serialization rejected: {error}"),
                        }
                    }
                }
            }
        });
        Self {
            observer: Observer { latest, signal },
            stop,
            worker: Some(worker),
            profile,
        }
    }
    pub fn finish(&mut self, cleanup: crate::chat_service::Cleanup) {
        self.stop.store(true, Ordering::Release);
        let _ = self.observer.signal.try_send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        if let Some(mut snapshot) = self.observer.snapshot() {
            if let Some(chat) = &mut snapshot.chat {
                chat.cleanup = cleanup;
            }
            if let Ok(bytes) = serde_json::to_vec(&snapshot) {
                if let Err(error) = self.profile.write_semantic_snapshot(&bytes) {
                    eprintln!("Final pilot observation write rejected: {error}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn semantic_snapshot_does_not_hold_observer_lock_during_publication() {
        use std::sync::{mpsc, Arc, Mutex};
        let (signal, _rx) = mpsc::sync_channel(1);
        let observer = super::Observer {
            latest: Arc::new(Mutex::new(None)),
            signal,
        };
        observer.publish(super::snapshot(1, false, 0, false));
        let retained = observer.snapshot().unwrap();
        let _publication_guard = observer.latest.try_lock().unwrap();
        assert_eq!(retained.revision, 1);
    }

    #[::core::prelude::v1::test]
    fn hidden_composer_is_not_a_visible_semantic_control() {
        let browser = super::snapshot(4, true, 0, false);
        assert!(!browser.nodes.iter().any(|node| node.id == super::COMPOSER));
        assert!(super::snapshot(5, false, 0, false)
            .nodes
            .iter()
            .any(|node| node.id == super::COMPOSER));
    }
}
