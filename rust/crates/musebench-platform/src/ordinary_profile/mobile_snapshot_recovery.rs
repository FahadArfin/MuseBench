//! Legacy phones use the last successful state write. Snapshot v1 commands
//! also echo the exact update used by the client when preparing the action.
use super::*;
use std::collections::HashMap;

const FRESH: Duration = Duration::from_secs(15);
pub(super) const REFRESH: &str = "Refresh chats on the phone before trying again.";

pub(super) struct Snapshot {
    id: Option<String>,
    until: Instant,
    activity: String,
    selected: Option<String>,
    revisions: HashMap<String, (String, String, bool)>,
}

impl Snapshot {
    fn read(data: &Value, activity: String, at: Instant) -> Option<Self> {
        let mut revisions = HashMap::new();
        for row in data["chats"].as_array()? {
            let entry = (
                row["projectId"].as_str()?.to_owned(),
                row["updatedAt"].as_str()?.to_owned(),
                row["busy"].as_bool()?,
            );
            if revisions
                .insert(row["id"].as_str()?.to_owned(), entry)
                .is_some()
            {
                return None;
            }
        }
        Some(Self {
            id: match data.get("snapshotId") {
                Some(id) => Some(id.as_str()?.to_owned()),
                None => None,
            },
            until: at + FRESH,
            activity,
            selected: data["selectedTaskId"].as_str().map(str::to_owned),
            revisions,
        })
    }

    pub(super) fn bind(
        self,
        kind: &str,
        task: &str,
        project: &str,
        updated: &str,
        inventory: &Value,
        now: Instant,
    ) -> Option<(Instant, String)> {
        let (owner, version, busy) = self.revisions.get(task)?;
        if now >= self.until
            || owner != project
            || version != updated
            || inventory["selectedTaskId"].as_str() != self.selected.as_deref()
        {
            return None;
        }
        let selected = self.selected.as_deref() == Some(task);
        let allowed = match kind {
            "select" => true,
            "send" => selected && !busy,
            "stop" => selected && *busy,
            _ => false,
        };
        allowed.then_some((self.until, self.activity))
    }
}

#[derive(Default)]
pub(super) struct Recovery {
    devices: HashMap<String, (u64, Option<Snapshot>)>,
}

impl Recovery {
    // An old UI event may cross a new state response in flight. A mismatch
    // must neither execute against that newer state nor consume it.
    pub(super) fn claim(&mut self, device: &str, applied: Option<&str>) -> Option<Snapshot> {
        let slot = &mut self.devices.get_mut(device)?.1;
        if slot.as_ref()?.id.as_deref() != applied {
            return None;
        }
        slot.take()
    }

    pub(super) fn take(&mut self, device: &str) -> Option<Snapshot> {
        self.devices.get_mut(device)?.1.take()
    }

    fn applied(&mut self, device: String, snapshot: Snapshot, timestamp: u64) {
        // A listener may outlive many revocations. Bound retained session metadata.
        if self.devices.len() >= 20 && !self.devices.contains_key(&device) {
            if let Some(old) = self
                .devices
                .iter()
                .min_by_key(|(_, item)| item.0)
                .map(|(id, _)| id.clone())
            {
                self.devices.remove(&old);
            }
        }
        self.devices.insert(device, (timestamp, Some(snapshot)));
    }

    fn status(&self, device: &str, now: Instant) -> Option<(u64, bool)> {
        let (stamp, snapshot) = self.devices.get(device)?;
        Some((*stamp, snapshot.as_ref().is_some_and(|s| now < s.until)))
    }
}

impl MobilePairingHost {
    /// Last desktop state sent to this device, plus whether a fresh snapshot
    /// remains available. Neither implies that the device is currently online.
    pub fn mobile_snapshot_status(&self, device: &str) -> Option<(u64, bool)> {
        if !self.sharing_code() {
            return None;
        }
        self.mobile_snapshot_status_checked(device).ok().flatten()
    }

    /// Nonblocking UI status. An unavailable recovery cache is distinct from
    /// a device that has not yet received a state update.
    pub fn mobile_snapshot_status_checked(&self, device: &str) -> std::result::Result<Option<(u64, bool)>, &'static str> {
        if !self.sharing_code() {
            return Ok(None);
        }
        try_status(&self.shared.code.recovery, device, Instant::now())
    }
}

fn try_status(
    recovery: &std::sync::Mutex<Recovery>, device: &str, now: Instant,
) -> std::result::Result<Option<(u64, bool)>, &'static str> {
    use std::sync::TryLockError;
    match recovery.try_lock() {
        Ok(state) => Ok(state.status(device, now)),
        Err(TryLockError::WouldBlock) => Err("Mobile update status is temporarily busy."),
        Err(TryLockError::Poisoned(_)) => Err("Mobile update status is unavailable. Restart sharing before trying again."),
    }
}

impl Bridge {
    pub(in super::super) fn finish_read(
        &self,
        epoch: u64,
        device: String,
        activity: Option<String>,
        sent: bool,
        data: &Value,
    ) {
        let Ok(mut state) = self.recovery.lock() else {
            return;
        };
        if !self.active(epoch) {
            return;
        }
        if !sent {
            state.take(&device);
        } else if let Some(activity) = activity {
            state.take(&device);
            if let Some(snapshot) = Snapshot::read(data, activity, Instant::now()) {
                state.applied(device, snapshot, now());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> Value {
        json!({"selectedTaskId":"t","chats":[{"id":"t","projectId":"p","updatedAt":"v","busy":true}]})
    }

    #[test]
    fn mobile_snapshot_status_never_waits_for_recovery() {
        let recovery = std::sync::Mutex::new(Recovery::default());
        let now = Instant::now();
        assert_eq!(try_status(&recovery, "phone", now), Ok(None));
        let guard = recovery.lock().unwrap();
        assert!(try_status(&recovery, "phone", now).is_err());
        drop(guard);
        assert_eq!(try_status(&recovery, "phone", now), Ok(None));
    }

    #[test]
    fn mobile_snapshot_echo_is_exact_without_spending_a_newer_update() {
        let at = Instant::now();
        let mut cache = Recovery::default();
        let mut data = state();
        let first = "v1:00000000000000000000000000000001";
        let second = "v1:00000000000000000000000000000002";
        for id in [first, second] {
            data["snapshotId"] = json!(id);
            cache.applied("phone".into(), Snapshot::read(&data, "run".into(), at).unwrap(), 123);
        }
        assert!(cache.claim("phone", None).is_none());
        assert!(cache.claim("phone", Some(first)).is_none());
        assert!(cache.claim("other", Some(second)).is_none());
        assert!(cache.claim("phone", Some(second)).is_some());
        assert!(cache.claim("phone", Some(second)).is_none());

        cache.applied("legacy".into(), Snapshot::read(&state(), "run".into(), at).unwrap(), 124);
        assert!(cache.claim("legacy", Some(first)).is_none());
        assert!(cache.claim("legacy", None).is_some());
    }

    #[test]
    fn mobile_snapshot_is_single_use_per_device_and_expires() {
        let at = Instant::now();
        let mut cache = Recovery::default();
        cache.applied(
            "a".into(),
            Snapshot::read(&state(), "run".into(), at).unwrap(),
            123,
        );
        assert_eq!(cache.status("a", at), Some((123, true)));
        assert_eq!(cache.status("a", at + FRESH), Some((123, false)));
        assert!(cache.take("b").is_none());
        assert!(cache.take("a").is_some());
        assert!(cache.take("a").is_none());
        assert_eq!(cache.status("a", at), Some((123, false)));
    }

    #[test]
    fn mobile_snapshot_rejects_retargeted_stale_or_incompatible_actions() {
        let at = Instant::now();
        let snap = || Snapshot::read(&state(), "run".into(), at).unwrap();
        assert!(snap().bind("stop", "t", "p", "v", &state(), at).is_some());
        assert!(snap().bind("send", "t", "p", "v", &state(), at).is_none());
        assert!(snap()
            .bind("stop", "t", "p", "v", &state(), at + FRESH)
            .is_none());
        assert!(snap().bind("select", "t", "q", "v", &state(), at).is_none());
        assert!(snap().bind("select", "t", "p", "w", &state(), at).is_none());
        assert!(snap()
            .bind(
                "stop",
                "t",
                "p",
                "v",
                &json!({"selectedTaskId":"other"}),
                at
            )
            .is_none());
    }

    #[test]
    fn mobile_snapshot_android_refresh_then_select_send_and_stop() {
        let bridge = Bridge::default();
        bridge.generation.store(1, Ordering::Release);
        let mut page = state();
        page["selectedTaskId"] = Value::Null;
        page["chats"][0]["busy"] = json!(false);
        for kind in ["select", "send", "stop"] {
            // A foreground refresh reads state and then the displayed chat.
            // A successful chat page must neither spend nor renew the state.
            bridge.finish_read(1, "phone".into(), Some(kind.into()), true, &page);
            bridge.finish_read(1, "phone".into(), None, true, &json!({"taskId":"t"}));
            let mut cache = bridge.recovery.lock().unwrap();
            let snapshot = cache.take("phone").unwrap();
            let (_, binding) = snapshot
                .bind(kind, "t", "p", "v", &page, Instant::now())
                .unwrap();
            assert_eq!(binding, kind);
            assert!(cache.take("phone").is_none());
            page["selectedTaskId"] = json!("t");
            page["chats"][0]["busy"] = json!(kind == "send");
        }
    }

    #[test]
    fn mobile_snapshot_requires_successful_current_epoch_delivery() {
        let bridge = Bridge::default();
        bridge.generation.store(3, Ordering::Release);
        let sent =
            |epoch, ok| bridge.finish_read(epoch, "a".into(), Some("run".into()), ok, &state());
        let fresh = || {
            bridge
                .recovery
                .lock()
                .unwrap()
                .status("a", Instant::now())
                .is_some_and(|s| s.1)
        };
        sent(1, true);
        assert!(!fresh());
        sent(3, true);
        assert!(fresh());
        sent(3, false);
        assert!(!fresh());
    }
}
