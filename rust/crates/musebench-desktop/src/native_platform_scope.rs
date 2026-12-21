//! Native Settings authority. Remote metadata can match this authority but never
//! create it. Revocation runs on the calling native thread before replacement.
use musebench_core::settings::{SettingsContext, SettingsStatus};
use musebench_platform::native_background::{
    NativeSettingsScope, OwnerIdentity, ScopeRevocation, SettingsScope,
};
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

#[derive(Default)]
struct State {
    current: Option<SettingsContext>,
    tokens: BTreeMap<String, NativeSettingsScope>,
}
#[derive(Clone, Default)]
pub struct NativeSettingsAuthority {
    state: Arc<Mutex<State>>,
    unknown: Arc<AtomicBool>,
}
impl NativeSettingsAuthority {
    pub fn unknown(&self) -> bool {
        self.unknown.load(Ordering::Acquire)
    }
    /// Never waits for a worker or OS resource. Failure fences replacement.
    pub fn observe(&self, context: &SettingsContext) -> Result<(), SettingsStatus> {
        if self.unknown() {
            return Err(SettingsStatus::Unknown);
        }
        let Ok(mut state) = self.state.try_lock() else {
            self.unknown.store(true, Ordering::Release);
            return Err(SettingsStatus::Unknown);
        };
        if state.current.as_ref() == Some(context) {
            return Ok(());
        }
        for token in state.tokens.values() {
            if matches!(
                token.revoke(),
                ScopeRevocation::InFlight | ScopeRevocation::Unknown
            ) {
                self.unknown.store(true, Ordering::Release);
            }
        }
        if self.unknown() {
            return Err(SettingsStatus::Unknown);
        }
        state.current = Some(context.clone());
        Ok(())
    }
    pub fn issue(
        &self,
        id: &str,
        owner: &OwnerIdentity,
        context: &SettingsContext,
    ) -> Result<NativeSettingsScope, SettingsStatus> {
        if self.unknown() {
            return Err(SettingsStatus::Unknown);
        }
        let mut state = self
            .state
            .try_lock()
            .map_err(|_| SettingsStatus::Unavailable)?;
        if state.current.as_ref() != Some(context) {
            return Err(SettingsStatus::Stale);
        }
        if state.tokens.len() >= 32 || state.tokens.contains_key(id) {
            return Err(SettingsStatus::Denied);
        }
        let token = NativeSettingsScope::new(
            owner,
            SettingsScope {
                scope_id: context.scope_id.clone(),
                generation: context.generation.clone(),
                account_generation: context.account_generation,
                expected_revision: context.expected_revision,
            },
        )
        .ok_or(SettingsStatus::Denied)?;
        state.tokens.insert(id.into(), token.clone());
        Ok(token)
    }
    pub fn complete(&self, id: &str, unknown: bool) {
        if unknown {
            self.unknown.store(true, Ordering::Release);
        }
        if let Ok(mut state) = self.state.lock() {
            state.tokens.remove(id);
        } else {
            self.unknown.store(true, Ordering::Release);
        }
    }
    pub fn revoke(&self, binding: &SettingsScope) -> Result<(), SettingsStatus> {
        let state = self.state.try_lock().map_err(|_| {
            self.unknown.store(true, Ordering::Release);
            SettingsStatus::Unknown
        })?;
        for token in state.tokens.values().filter(|t| t.binding() == binding) {
            if matches!(
                token.revoke(),
                ScopeRevocation::InFlight | ScopeRevocation::Unknown
            ) {
                self.unknown.store(true, Ordering::Release);
            }
        }
        if self.unknown() {
            Err(SettingsStatus::Unknown)
        } else {
            Ok(())
        }
    }
    pub fn close(&self) -> Result<(), SettingsStatus> {
        let state = self.state.try_lock().map_err(|_| {
            self.unknown.store(true, Ordering::Release);
            SettingsStatus::Unknown
        })?;
        for token in state.tokens.values() {
            if matches!(
                token.revoke(),
                ScopeRevocation::InFlight | ScopeRevocation::Unknown
            ) {
                self.unknown.store(true, Ordering::Release);
            }
        }
        if self.unknown() {
            Err(SettingsStatus::Unknown)
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn context(revision: u64) -> SettingsContext {
        SettingsContext {
            scope_id: "project".into(),
            generation: "generation".into(),
            account_generation: 0,
            expected_revision: revision,
        }
    }
    #[test]
    fn remote_context_cannot_create_authority_and_replacement_revokes_queued_tokens() {
        let authority = NativeSettingsAuthority::default();
        let owner = OwnerIdentity::new(1, "background", "window").unwrap();
        assert!(matches!(
            authority.issue("first", &owner, &context(2)),
            Err(SettingsStatus::Stale)
        ));
        authority.observe(&context(2)).unwrap();
        let held = authority.issue("first", &owner, &context(2)).unwrap();
        authority.observe(&context(3)).unwrap();
        assert_eq!(held.revoke(), ScopeRevocation::BeforeMutation);
        assert!(matches!(
            authority.issue("late", &owner, &context(2)),
            Err(SettingsStatus::Stale)
        ));
        authority.complete("first", false);
        assert!(authority.issue("next", &owner, &context(3)).is_ok());
    }
}
