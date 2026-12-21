use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use subtle::ConstantTimeEq;

#[path = "mobile_pairing_http.rs"]
mod http;
#[path = "mobile_pairing_identity.rs"]
mod identity;
#[path = "mobile_pairing_addresses.rs"]
mod addresses;
#[path="mobile_pairing_receipts.rs"]
mod receipts;
#[path="mobile_pairing_chat.rs"]
mod chat;
#[path="mobile_companion.rs"]
mod companion;
pub use companion::{MobileCodeRequest,MobileCommandReceipt,MobileCompanionRead};

/// User-visible link, never a general app-control response.
pub struct MobilePairingInvitation {
    link: Zeroizing<String>,
    pub expires_at: u64,
    generation: u64,
    issued_by: std::sync::Weak<Shared>,
}
impl MobilePairingInvitation {
    pub fn link(&self) -> &str {
        &self.link
    }
}
struct Pending {
    deadline: Instant,
    hash: [u8; 32],
    expires_at: u64,
    generation: u64,
}
impl Pending {
    fn expired(&self)->bool { self.expires_at <= now() || Instant::now() >= self.deadline }
}
struct Shared {
    authority: String,
    endpoint: addresses::Endpoint,
    protected_identity: [u8;32],
    fingerprint: String,
    hostname: String,
    stopping: AtomicBool,
    generation: AtomicU64,
    changed: AtomicU64,
    delivery_failed: AtomicBool,
    pending: Mutex<Option<Pending>>,
    active_socket: Mutex<Option<TcpStream>>,
    code: companion::Bridge,
}

/// Pairing alone does not grant desktop access. The workspace may attach
/// its Code companion until the user disables it or closes the listener.
pub struct MobilePairingHost {
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
}
struct Running(Arc<OrdinaryProfile>);
impl Drop for Running {
    fn drop(&mut self) {
        self.0.mobile_pairing_active.store(false, Ordering::Release);
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .try_into()
        .unwrap_or(u64::MAX)
}
fn token() -> Result<Zeroizing<String>, MobileDevicesError> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(bytes.as_mut_slice()).map_err(|_| MobileDevicesError::Unavailable)?;
    Ok(Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes.as_slice())))
}
fn device_id() -> Result<String, MobileDevicesError> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| MobileDevicesError::Unavailable)?;
    bytes[6] = (bytes[6] & 15) | 0x40;
    bytes[8] = (bytes[8] & 63) | 0x80;
    let value = hex(&bytes);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &value[..8],
        &value[8..12],
        &value[12..16],
        &value[16..20],
        &value[20..]
    ))
}
fn computer_name() -> Result<String, MobileDevicesError> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetComputerNameW(name: *mut u16, count: *mut u32) -> i32;
    }
    let mut name = [0u16; 256];
    let mut size = name.len() as u32;
    if unsafe { GetComputerNameW(name.as_mut_ptr(), &mut size) } == 0
        || size == 0
        || size as usize > name.len()
    {
        return Err(MobileDevicesError::Unavailable);
    }
    String::from_utf16(&name[..size as usize]).map_err(|_| MobileDevicesError::Unavailable)
}

fn protected_identity(record:&Value)->Result<[u8;32],MobileDevicesError>{
    let mut h=Sha256::new();
    for key in ["cert","key"] {
        let bytes=record[key].as_str().ok_or(MobileDevicesError::Invalid)?.as_bytes();
        h.update((bytes.len() as u64).to_be_bytes());h.update(bytes);
    }
    h.update(record["port"].as_u64().ok_or(MobileDevicesError::Invalid)?.to_be_bytes());
    Ok(h.finalize().into())
}

impl MobilePairingHost {
    pub fn addresses() -> Vec<Ipv4Addr> { addresses::choices() }

    pub fn start(profile: Arc<OrdinaryProfile>) -> Result<Self, MobileDevicesError> {
        Self::start_at(profile, Ipv4Addr::LOCALHOST)
    }
    /// Only a fresh, explicit selection in Settings can put a listener on
    /// one of this computer's private interfaces. Never persist that choice.
    pub fn start_at(profile: Arc<OrdinaryProfile>, address: Ipv4Addr) -> Result<Self, MobileDevicesError> {
        let endpoint = addresses::Endpoint::resolve(address)?;
        if profile
            .mobile_pairing_active
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(MobileDevicesError::Conflict);
        }
        let running = Running(profile.clone());
        let hostname = computer_name()?;
        let mut owner = SavedMobileDevices::open(profile.clone())?;
        let (listener, identity, binding) = owner.update(|record| {
            recover_mobile_receipts(record)?;
            let port = record["port"]
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .ok_or(MobileDevicesError::Invalid)?;
            let identity = identity::prepare(record, now())?;
            let listener = TcpListener::bind((endpoint.address, port))
                .map_err(|_| MobileDevicesError::Unavailable)?;
            if !endpoint.current() { return Err(MobileDevicesError::Conflict); }
            listener
                .set_nonblocking(true)
                .map_err(|_| MobileDevicesError::Unavailable)?;
            record["port"] = Value::from(
                listener
                    .local_addr()
                    .map_err(|_| MobileDevicesError::Unavailable)?
                    .port(),
            );
            Ok((listener, identity, protected_identity(record)?))
        })?;
        let authority = listener
            .local_addr()
            .map_err(|_| MobileDevicesError::Unavailable)?
            .to_string();
        let shared = Arc::new(Shared {
            authority,
            endpoint,
            protected_identity: binding,
            fingerprint: identity.fingerprint,
            hostname,
            stopping: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            changed: AtomicU64::new(0),
            delivery_failed: AtomicBool::new(false),
            pending: Mutex::new(None),
            active_socket: Mutex::new(None),
            code: companion::Bridge::default(),
        });
        let state = shared.clone();
        let worker = std::thread::Builder::new()
            .name("mobile-local-pairing".into())
            .spawn(move || {
                let _running = running;
                let mut minute = now() / 60_000;
                let mut count = 0_u32;
                let mut checked = Instant::now();
                while !state.stopping.load(Ordering::Acquire) {
                    state.code.flush(&profile, &state, false);
                    if state.stopping.load(Ordering::Acquire) {break;}
                    if checked.elapsed() >= Duration::from_secs(2) {
                        if !state.endpoint.current() { break; }
                        checked = Instant::now();
                    }
                    match listener.accept() {
                        Ok((io, _)) => {
                            let current = now() / 60_000;
                            if minute != current {
                                minute = current;
                                count = 0;
                            }
                            count = count.saturating_add(1);
                            if count > 120 {
                                continue;
                            }
                            if !state.endpoint.accepts(&io) { continue; }
                            let Ok(socket) = io.try_clone() else { continue };
                            let Ok(mut active) = state.active_socket.lock() else {
                                break;
                            };
                            if state.stopping.load(Ordering::Acquire) {
                                break;
                            }
                            *active = Some(socket);
                            drop(active);
                            http::serve(io, &identity.config, &state, &profile);
                            if let Ok(mut active) = state.active_socket.lock() {
                                *active = None
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(48))
                        }
                        Err(_) => break,
                    }
                }
                state.stopping.store(true, Ordering::Release);
                state.code.flush(&profile,&state,true);
            })
            .map_err(|_| MobileDevicesError::Unavailable)?;
        Ok(Self {
            shared,
            worker: Some(worker),
        })
    }
    pub fn invite(&self) -> Result<MobilePairingInvitation, MobileDevicesError> {
        if !self.is_running() || !self.shared.endpoint.current() {
            return Err(MobileDevicesError::Unavailable);
        }
        // Invitation issuance runs on the UI thread. A redemption can retain
        // this lock across durable storage, so fail promptly on contention.
        let mut pending = try_pending(&self.shared.pending)?;
        let secret = token()?;
        let expires_at = now()
            .checked_add(600_000)
            .ok_or(MobileDevicesError::Unavailable)?;
        let generation = self
            .shared
            .generation
            .fetch_add(1, Ordering::Relaxed)
            .wrapping_add(1);
        let payload=Zeroizing::new(serde_json::to_vec(&serde_json::json!({"version":1,"url":format!("https://{}",self.shared.authority),"fingerprint":self.shared.fingerprint,"secret":secret.as_str(),"expiresAt":expires_at})).map_err(|_|MobileDevicesError::Unavailable)?);
        let link = Zeroizing::new(format!(
            "musebench://pair?data={}",
            URL_SAFE_NO_PAD.encode(payload.as_slice())
        ));
        *pending = Some(Pending {
            deadline: Instant::now() + Duration::from_secs(600),
            hash: Sha256::digest(secret.as_bytes()).into(),
            expires_at,
            generation,
        });
        Ok(MobilePairingInvitation {
            link,
            expires_at,
            generation,
            issued_by: Arc::downgrade(&self.shared),
        })
    }
    pub fn authority(&self) -> &str { &self.shared.authority }
    pub fn take_delivery_failure(&self) -> bool {
        self.shared.delivery_failed.swap(false, Ordering::AcqRel)
    }
    fn issued(&self, invitation: &MobilePairingInvitation) -> bool {
        self.is_running() && invitation.issued_by.ptr_eq(&Arc::downgrade(&self.shared))
    }
    pub fn remaining_seconds(&self, invitation: &MobilePairingInvitation) -> Option<u64> {
        if !self.issued(invitation) { return None; }
        let pending = self.shared.pending.lock().ok()?;
        let entry = pending.as_ref().filter(|p| p.generation == invitation.generation)?;
        let wall = Duration::from_millis(entry.expires_at.saturating_sub(now()));
        let remaining = wall.min(entry.deadline.saturating_duration_since(Instant::now()));
        (!remaining.is_zero()).then(|| remaining.as_secs() + (remaining.subsec_nanos() != 0) as u64)
    }
    pub fn cancel(&self, invitation: &MobilePairingInvitation) -> bool {
        if !self.issued(invitation) { return false; }
        let Ok(mut pending) = self.shared.pending.lock() else { return false; };
        if !pending.as_ref().is_some_and(|p| p.generation == invitation.generation) {
            return false;
        }
        *pending = None;
        true
    }
    pub fn is_current(&self, invitation: &MobilePairingInvitation) -> bool {
        self.remaining_seconds(invitation).is_some()
    }
    #[cfg(test)]
    pub(crate) fn expire_for_fixture(&self) {
        if let Some(p) = self.shared.pending.lock().unwrap().as_mut() {
            p.expires_at = 0;
        }
    }
    pub fn changes(&self) -> u64 {
        self.shared.changed.load(Ordering::Acquire)
    }
    pub fn is_running(&self) -> bool {
        !self.shared.stopping.load(Ordering::Acquire)
            && self.worker.as_ref().is_some_and(|worker| !worker.is_finished())
    }
}
impl MobilePairingHost {
    pub fn stop_and_check_delivery(mut self) -> bool {
        self.stop();
        self.take_delivery_failure()
    }
    fn stop(&mut self) {
        self.shared.stopping.store(true, Ordering::Release);
        if let Ok(lock) = self.shared.active_socket.lock() {
            if let Some(io) = lock.as_ref() {
                let _ = io.shutdown(Shutdown::Both);
            }
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
impl Drop for MobilePairingHost {
    fn drop(&mut self) { self.stop(); }
}

// Never wait for a redemption's filesystem transaction on the UI thread.
fn try_pending(pending: &Mutex<Option<Pending>>) -> Result<std::sync::MutexGuard<'_, Option<Pending>>, MobileDevicesError> {
    pending.try_lock().map_err(|_| MobileDevicesError::Unavailable)
}

#[cfg(test)]
#[test]
fn pairing_invitation_lock_reports_contention_without_waiting() {
    let pending = Mutex::new(None);
    let held = pending.lock().unwrap();
    assert!(try_pending(&pending).is_err());
    drop(held);
    assert!(try_pending(&pending).is_ok());
}

fn companion_id(id:&str)->bool {
    (1..=100).contains(&id.len()) && id.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-'))
}

fn paired_id(record:&Value, hash:&[u8;32])->Result<Option<String>,MobileDevicesError> {
    let wanted=hex(hash);
    let mut found=None;
    for device in record["devices"].as_array().ok_or(MobileDevicesError::Invalid)? {
        if let Some(stored)=device["tokenHash"].as_str() {
            if bool::from(stored.as_bytes().ct_eq(wanted.as_bytes())) {
                if found.is_some(){return Err(MobileDevicesError::Invalid);}
                found=Some(device["id"].as_str().ok_or(MobileDevicesError::Invalid)?.to_owned());
            }
        }
    }
    Ok(found)
}
fn device_record(
    profile: &Arc<OrdinaryProfile>, shared: &Shared, hash: &[u8; 32],
) -> Result<Option<(String,Value)>, MobileDevicesError> {
    let owner = SavedMobileDevices::open(profile.clone())?;
    // Listener requests must not wait indefinitely behind a device write.
    // An unavailable response can be retried after the transaction completes.
    let transaction = profile.mobile_write.try_lock().map_err(|_| MobileDevicesError::Unavailable)?;
    if *transaction || shared.stopping.load(Ordering::Acquire) || !shared.endpoint.current() {
        return Err(MobileDevicesError::Unavailable);
    }
    let dir = owner.directory.as_ref().ok_or(MobileDevicesError::Unavailable)?;
    owner.roots.revalidate().map_err(|_| MobileDevicesError::Conflict)?;
    dir.revalidate().map_err(|_| MobileDevicesError::Conflict)?;
    let (id, bytes) = read_record(&dir.file)?.ok_or(MobileDevicesError::Conflict)?;
    if owner.record != Some((id, Sha256::digest(&bytes).into())) {
        return Err(MobileDevicesError::Conflict);
    }
    let record = decode(&bytes)?;
    if protected_identity(&record)? != shared.protected_identity {
        return Err(MobileDevicesError::Conflict);
    }
    Ok(paired_id(&record,hash)?.map(|id|(id,record)))
}

fn redeem(
    profile: &Arc<OrdinaryProfile>,
    shared: &Shared,
    hash: [u8; 32],
    name: &str,
) -> (u16, Value) {
    let failure = |code, reason: &str| (code, serde_json::json!({"error":reason}));
    let Ok(mut pending) = try_pending(&shared.pending) else {
        return failure(503, "Pairing is busy. Try again shortly.");
    };
    let Some(invitation) = pending.as_ref() else {
        return failure(401, "Pairing expired or already used.");
    };
    if shared.stopping.load(Ordering::Acquire)
        || invitation.expired()
        || !bool::from(invitation.hash.ct_eq(&hash))
    {
        return failure(401, "Pairing expired or already used.");
    }
    let Ok(mut owner) = SavedMobileDevices::open(profile.clone()) else {
        return failure(500, "Could not open paired devices.");
    };
    if owner.devices().len() >= 20 {
        return failure(409, "Remove a paired device first.");
    }
    let Ok(token) = token() else {
        return failure(500, "Could not pair device.");
    };
    let Ok(id) = device_id() else {
        return failure(500, "Could not pair device.");
    };
    let clean = name
        .chars()
        .map(|c| if c < ' ' || c == '\u{7f}' { ' ' } else { c })
        .collect::<String>();
    let outcome=owner.update(|record|{
        if shared.stopping.load(Ordering::Acquire) || invitation.expired()
            || !shared.endpoint.current(){return Err(MobileDevicesError::Conflict);}
        if protected_identity(record)? != shared.protected_identity { return Err(MobileDevicesError::Conflict); }
        let devices=record["devices"].as_array_mut().ok_or(MobileDevicesError::Invalid)?;
        if devices.len()>=20 {return Err(MobileDevicesError::Conflict);}
        devices.push(serde_json::json!({"id":id,"name":clean,"tokenHash":hex(&Sha256::digest(token.as_bytes())),"createdAt":now()}));
        Ok(())
    });
    match outcome {
        Ok(()) => {
            *pending = None;
            shared.changed.fetch_add(1, Ordering::Release);
            (
                200,
                serde_json::json!({"protocol":1,"deviceId":id,"name":shared.hostname,"token":token.as_str()}),
            )
        }
        Err(MobileDevicesError::Unknown) => {
            *pending = None;
            shared.changed.fetch_add(1, Ordering::Release);
            shared.stopping.store(true, Ordering::Release);
            failure(500, "The device save could not be confirmed.")
        }
        Err(_) => failure(
            409,
            "The paired device list changed. Review it and try again.",
        ),
    }
}
