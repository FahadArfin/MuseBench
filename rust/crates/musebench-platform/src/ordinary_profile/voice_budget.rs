use super::*;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};

// One dollar is 3,600,000 units. Integer rates avoid rounding down individual sessions.
const DOLLAR: u64 = 3_600_000;
const CALL_SECOND: u64 = 1_200; // $0.02/minute
const DICTATION_SECOND: u64 = 180; // $0.18/hour
const SLOT: &str = "voice-budget.json";
const UNAVAILABLE: &str = "Voice budget unavailable. Paid voice is paused.";
const CAP: &str = "Voice budget cap reached. Change the cap in Settings › Voice.";
static TRANSACTION: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    version: u32,
    cap_dollars: u32,
    committed_units: u64,
    call_seconds: u64,
    dictation_seconds: u64,
}
impl Default for Ledger {
    fn default() -> Self { Self { version: 1, cap_dollars: 0, committed_units: 0, call_seconds: 0, dictation_seconds: 0 } }
}
#[derive(Clone, Copy, Debug)]
pub struct VoiceBudgetStatus {
    pub cap_dollars: u32,
    pub committed_dollars: f64,
    pub call_seconds: u64,
    pub dictation_seconds: u64,
    pub warning: bool,
}
impl Ledger {
    fn status(self) -> VoiceBudgetStatus {
        VoiceBudgetStatus { cap_dollars: self.cap_dollars, committed_dollars: self.committed_units as f64 / DOLLAR as f64,
            call_seconds: self.call_seconds, dictation_seconds: self.dictation_seconds,
            warning: self.cap_dollars > 0 && (self.committed_units as u128) * 5 >= (self.cap_dollars as u128) * (DOLLAR as u128) * 4 }
    }
    fn reserve(&mut self, units: u64) -> Result<(), &'static str> {
        let total = self.committed_units.checked_add(units).ok_or(UNAVAILABLE)?;
        if units == 0 || total > u64::from(self.cap_dollars) * DOLLAR { return Err(CAP); }
        self.committed_units = total;
        Ok(())
    }
}
fn transaction<T>(profile: &OrdinaryProfile, write: bool, f: impl FnOnce(&mut Ledger) -> Result<T, &'static str>) -> Result<T, &'static str> {
    let _guard = TRANSACTION.lock().map_err(|_| UNAVAILABLE)?;
    profile.revalidate().map_err(|_| UNAVAILABLE)?;
    let parent = &profile.chain.last().file;
    let (mut ledger, exists) = match ordinary_appearance_store::open_fixed(parent, SLOT, false) {
        Ok(mut file) => {
            let id = file_identity(&file).map_err(|_| UNAVAILABLE)?;
            check_regular(&file, id).map_err(|_| UNAVAILABLE)?;
            let mut bytes = Vec::new();
            (&mut file).take(4097).read_to_end(&mut bytes).map_err(|_| UNAVAILABLE)?;
            if bytes.len() > 4096 { return Err(UNAVAILABLE); }
            let v: Ledger = serde_json::from_slice(&bytes).map_err(|_| UNAVAILABLE)?;
            if v.version != 1 || v.cap_dollars > 100_000 { return Err(UNAVAILABLE); }
            (v, true)
        }
        Err(ProfileError::MissingEntry) => (Ledger::default(), false),
        Err(_) => return Err(UNAVAILABLE),
    };
    let value = f(&mut ledger)?;
    if write {
        let bytes = serde_json::to_vec(&ledger).map_err(|_| UNAVAILABLE)?;
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| UNAVAILABLE)?;
        let mut temp = ordinary_appearance_store::open_fixed(parent, &format!(".voice-{}.tmp", hex(&nonce)), true).map_err(|_| UNAVAILABLE)?;
        let result = (|| {
            let id = file_identity(&temp).map_err(|_| UNAVAILABLE)?;
            check_regular(&temp, id).map_err(|_| UNAVAILABLE)?;
            temp.write_all(&bytes).and_then(|_| temp.sync_all()).map_err(|_| UNAVAILABLE)?;
            profile.revalidate().map_err(|_| UNAVAILABLE)?;
            ordinary_appearance_store::publish_voice_budget(&temp, exists).map_err(|_| UNAVAILABLE)
        })();
        if result.is_err() { let _ = mark_delete_on_close(&temp); }
        result?;
        let published_id = file_identity(&temp).map_err(|_| UNAVAILABLE)?;
        drop(temp);
        let mut published = ordinary_appearance_store::open_fixed(parent, SLOT, false).map_err(|_| UNAVAILABLE)?;
        let id = file_identity(&published).map_err(|_| UNAVAILABLE)?;
        check_regular(&published, id).map_err(|_| UNAVAILABLE)?;
        let mut verified = Vec::new();
        (&mut published).take(4097).read_to_end(&mut verified).map_err(|_| UNAVAILABLE)?;
        if id != published_id || verified != bytes { return Err(UNAVAILABLE); }
        profile.revalidate().map_err(|_| UNAVAILABLE)?;
    }
    Ok(value)
}
impl OrdinaryProfile {
    pub fn voice_budget_status(&self) -> Result<VoiceBudgetStatus, &'static str> {
        transaction(self, false, |l| Ok(l.status()))
    }
    pub fn set_voice_budget_cap(&self, dollars: u32) -> Result<VoiceBudgetStatus, &'static str> {
        if dollars > 100_000 { return Err(UNAVAILABLE); }
        transaction(self, true, |l| { l.cap_dollars = dollars; Ok(l.status()) })
    }
}
#[derive(Clone, Copy)]
pub(super) enum Kind { Call, Dictation }
pub(super) struct Reservation<'a> { profile: &'a OrdinaryProfile, units: u64, kind: Kind }
impl<'a> Reservation<'a> {
    // Hosted sessions reserve quota at the service. Bind this decision to
    // the same credential used for transport, never to changing UI state.
    pub(super) fn for_voice(profile: &'a OrdinaryProfile, secret: &super::muse_live::VoiceSecret, kind: Kind, seconds: u64) -> Result<Self, &'static str> {
        if secret.hosted {
            return Ok(Self { profile, units: 0, kind });
        }
        Self::new(profile, kind, seconds)
    }
    pub(super) fn new(profile: &'a OrdinaryProfile, kind: Kind, seconds: u64) -> Result<Self, &'static str> {
        let rate = match kind { Kind::Call => CALL_SECOND, Kind::Dictation => DICTATION_SECOND };
        let units = seconds.checked_mul(rate).ok_or(UNAVAILABLE)?;
        transaction(profile, true, |l| l.reserve(units))?;
        Ok(Self { profile, units, kind })
    }
    pub(super) fn settle(self, seconds: u64) -> Result<(), &'static str> {
        if self.units == 0 { return Ok(()); }
        let rate = match self.kind { Kind::Call => CALL_SECOND, Kind::Dictation => DICTATION_SECOND };
        let used = seconds.checked_mul(rate).filter(|v| *v <= self.units).ok_or(UNAVAILABLE)?;
        transaction(self.profile, true, |l| {
            l.committed_units = l.committed_units.checked_sub(self.units - used).ok_or(UNAVAILABLE)?;
            let counter = match self.kind { Kind::Call => &mut l.call_seconds, Kind::Dictation => &mut l.dictation_seconds };
            *counter = counter.checked_add(seconds).ok_or(UNAVAILABLE)?;
            Ok(())
        })
    }
}
#[cfg(test)]
#[test]
fn cap_and_eighty_percent_are_checked_before_reservation() {
    let mut ledger = Ledger { cap_dollars: 1, ..Ledger::default() };
    ledger.reserve(DOLLAR * 4 / 5).unwrap();
    assert!(ledger.status().warning);
    assert!(ledger.reserve(DOLLAR / 5 + 1).is_err());
    ledger.reserve(DOLLAR / 5).unwrap();
    assert!(ledger.reserve(1).is_err());
}
#[cfg(test)]
#[test]
fn disposable_profile_reservations_are_serialized_and_survive_abandonment() {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).unwrap();
    let root = std::env::temp_dir().join(format!("muse-voice-budget-{}", hex(&nonce)));
    std::fs::create_dir(&root).unwrap();
    std::fs::create_dir(root.join("fake-local")).unwrap();
    std::fs::create_dir(root.join("fake-roaming")).unwrap();
    let profile = disposable_migration_profile(&root);
    profile.set_voice_budget_cap(1).unwrap();
    std::thread::scope(|scope| {
        let first = scope.spawn(|| Reservation::new(&profile, Kind::Call, 3000).is_ok());
        let second = scope.spawn(|| Reservation::new(&profile, Kind::Call, 3000).is_ok());
        assert_ne!(first.join().unwrap(), second.join().unwrap());
    });
    let status = profile.voice_budget_status().unwrap();
    assert_eq!(status.committed_dollars, 1.0);
    assert!(status.warning);
    assert!(Reservation::new(&profile, Kind::Dictation, 1).is_err());
}
