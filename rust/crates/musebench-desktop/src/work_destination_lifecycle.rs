//! Receipt-only decisions shared by the native window and retained destinations.
#[derive(Clone, Copy, Debug)]
pub struct Drain {
    pub confirmed: bool,
    pub persisted: bool,
    pub dirty: bool,
    pub busy: bool,
    pub unknown: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GlobalPreflight {
    Unstarted,
    Pending,
    Confirmed,
    Refused,
    AdmissionUnavailable,
    Unknown,
}
impl GlobalPreflight {
    pub fn permits_close(self) -> bool {
        self == Self::Confirmed
    }
    pub fn permits_resume(self) -> bool {
        matches!(
            self,
            Self::Unstarted | Self::Refused | Self::AdmissionUnavailable
        )
    }
}
pub fn removable(receipt: Option<Drain>) -> bool {
    receipt.is_some_and(|r| r.confirmed && r.persisted && !r.dirty && !r.busy && !r.unknown)
}
pub fn resumable(receipts: &[Option<Drain>], has_callback: bool) -> bool {
    has_callback
        && receipts
            .iter()
            .all(|r| r.is_some_and(|r| r.confirmed && !r.busy && !r.unknown))
}
pub fn matches_owner(current: &str, requested: &str) -> bool {
    current == requested
}
pub fn unadmitted_editor_can_resume(
    rejected: bool,
    open: bool,
    pending: Option<u64>,
    queued: Option<u64>,
) -> bool {
    rejected && open && pending == Some(0) && queued == Some(0)
}
#[derive(Debug, PartialEq, Eq)]
pub struct TransitionFailure<E> {
    pub cause: E,
    pub hide_target: Option<E>,
    pub restore_previous: Option<E>,
}
impl<E> TransitionFailure<E> {
    pub fn rollback_failed(&self) -> bool {
        self.hide_target.is_some() || self.restore_previous.is_some()
    }
}
/// Commit ownership only after activation. Failed visibility may be partial;
/// always attempt both target cleanup and original restoration before reporting.
pub fn transition<E>(
    current: &mut String,
    next: &str,
    visible: bool,
    mut visibility: impl FnMut(&str, bool) -> Result<(), E>,
) -> Result<(), TransitionFailure<E>> {
    if current != next {
        if let Err(cause) = visibility(current, false) {
            let restore_previous = visibility(current, visible).err();
            return Err(TransitionFailure {
                cause,
                hide_target: None,
                restore_previous,
            });
        }
    }
    if let Err(cause) = visibility(next, visible) {
        let hide_target = if current != next {
            visibility(next, false).err()
        } else {
            None
        };
        let restore_previous = visibility(current, visible).err();
        return Err(TransitionFailure {
            cause,
            hide_target,
            restore_previous,
        });
    }
    *current = next.into();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clean() -> Drain {
        Drain {
            confirmed: true,
            persisted: true,
            dirty: false,
            busy: false,
            unknown: false,
        }
    }
    #[test]
    fn deferred_and_unknown_owners_cannot_be_removed() {
        assert!(!removable(None));
        assert!(!removable(Some(Drain {
            unknown: true,
            ..clean()
        })));
        assert!(!removable(Some(Drain {
            dirty: true,
            ..clean()
        })));
        assert!(!removable(Some(Drain {
            busy: true,
            ..clean()
        })));
        assert!(removable(Some(clean())));
    }
    #[test]
    fn dirty_refusal_can_resume_but_missing_callbacks_and_unknown_cannot() {
        let dirty = Some(Drain {
            dirty: true,
            persisted: false,
            ..clean()
        });
        assert!(resumable(&[dirty], true));
        assert!(!resumable(&[dirty], false));
        assert!(!resumable(&[None], true));
        assert!(!resumable(
            &[Some(Drain {
                unknown: true,
                ..clean()
            })],
            true
        ));
        assert!(!resumable(
            &[Some(Drain {
                busy: true,
                ..clean()
            })],
            true
        ));
    }
    #[test]
    fn stale_back_cannot_close_a_replacement_owner() {
        assert!(matches_owner("view-1", "view-1"));
        assert!(!matches_owner("view-2", "view-1"));
    }
    #[test]
    fn route_hides_original_before_showing_replacement_and_preserves_hide_failure() {
        let mut route = "editor".to_owned();
        let mut calls = vec![];
        transition(&mut route, "personal", true, |route, visible| {
            calls.push((route.to_owned(), visible));
            Ok::<_, ()>(())
        })
        .unwrap();
        assert_eq!(
            calls,
            vec![("editor".into(), false), ("personal".into(), true)]
        );
        assert_eq!(route, "personal");
        let result = transition(&mut route, "editor", true, |_, visible| {
            if !visible {
                Err(())
            } else {
                Ok(())
            }
        });
        assert!(result.is_err());
        assert_eq!(route, "personal");
    }
    #[test]
    fn target_cleanup_failure_still_restores_original_and_reports_unknown() {
        let mut route = "original".to_owned();
        let mut calls = vec![];
        let result = transition(&mut route, "target", true, |id, visible| {
            calls.push((id.to_owned(), visible));
            match (id, visible) {
                ("target", true) => Err("show"),
                ("target", false) => Err("cleanup"),
                _ => Ok(()),
            }
        });
        let failure = result.unwrap_err();
        assert_eq!(route, "original");
        assert_eq!(failure.cause, "show");
        assert_eq!(failure.hide_target, Some("cleanup"));
        assert_eq!(failure.restore_previous, None);
        assert!(failure.rollback_failed());
        assert_eq!(
            calls,
            vec![
                ("original".into(), false),
                ("target".into(), true),
                ("target".into(), false),
                ("original".into(), true)
            ]
        );
    }
    #[test]
    fn window_stays_alive_until_global_editor_proof_and_unknown_never_resumes() {
        assert!(!GlobalPreflight::Unstarted.permits_close());
        assert!(!GlobalPreflight::Pending.permits_close());
        assert!(!GlobalPreflight::Refused.permits_close());
        assert!(!GlobalPreflight::AdmissionUnavailable.permits_close());
        assert!(!GlobalPreflight::Unknown.permits_close());
        assert!(GlobalPreflight::Confirmed.permits_close());
        assert!(GlobalPreflight::Unstarted.permits_resume());
        assert!(GlobalPreflight::Refused.permits_resume());
        assert!(GlobalPreflight::AdmissionUnavailable.permits_resume());
        assert!(!GlobalPreflight::Pending.permits_resume());
        assert!(!GlobalPreflight::Unknown.permits_resume());
        assert!(!GlobalPreflight::Confirmed.permits_resume());
    }
    #[test]
    fn only_known_unadmitted_editor_close_can_resume_after_original_replies_settle() {
        assert!(unadmitted_editor_can_resume(true, true, Some(0), Some(0)));
        assert!(!unadmitted_editor_can_resume(false, true, Some(0), Some(0)));
        assert!(!unadmitted_editor_can_resume(true, false, Some(0), Some(0)));
        assert!(!unadmitted_editor_can_resume(true, true, Some(1), Some(0)));
        assert!(!unadmitted_editor_can_resume(true, true, Some(0), Some(1)));
        assert!(!unadmitted_editor_can_resume(true, true, None, Some(0)));
    }
}
