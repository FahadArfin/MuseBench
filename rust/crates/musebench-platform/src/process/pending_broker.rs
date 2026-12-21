//! Pending-only native broker ownership. No route, resume or readiness exists here.
use super::{PilotProfile, ProcessError};
use crate::artifact::PackagedAuthority;
use std::{
    ffi::c_void,
    mem::ManuallyDrop,
    os::windows::io::{AsRawHandle, OwnedHandle},
    sync::Arc,
};

struct Bundle {
    profile: Arc<PilotProfile>,
    started: std::time::Instant,
    authority: PackagedAuthority,
    job: Option<OwnedHandle>,
    pipe: Option<OwnedHandle>,
    broker: Option<OwnedHandle>,
    broker_thread: Option<OwnedHandle>,
    helper: Option<OwnedHandle>,
    root: Option<OwnedHandle>,
    image_proofs: Option<(crate::artifact::HeldImageProof, crate::artifact::HeldImageProof)>,
}

// Dropping pending/unknown must retain *all* accumulated handles and both
// original leases. Only future proven cleanup may release this bundle.
pub(super) struct PendingBroker {
    bundle: ManuallyDrop<Bundle>,
}
#[cfg(test)]
pub(super) struct PromotionRefusal {
    pub(super) error: ProcessError,
    pub(super) pending: PendingBroker,
    pub(super) root: ManuallyDrop<OwnedHandle>,
    pub(super) generation: String,
    pub(super) capability: ManuallyDrop<zeroize::Zeroizing<String>>,
    pub(super) chunk: ManuallyDrop<zeroize::Zeroizing<Vec<u8>>>,
    pub(super) helper_eof: [bool; 2],
}
#[cfg(test)]
pub(super) struct PipePromotionRefusal {
    pub(super) pending: PendingBroker,
    pub(super) root: ManuallyDrop<OwnedHandle>,
    pub(super) generation: String,
    pub(super) capability: ManuallyDrop<zeroize::Zeroizing<String>>,
    pub(super) chunk: ManuallyDrop<zeroize::Zeroizing<Vec<u8>>>,
    pub(super) helper_eof: [bool; 2],
    pub(super) pipe: super::broker_pipe::BrokerPipe,
}
impl PendingBroker {
    #[cfg(test)]
    pub(super) fn into_owned_host_with_pipe(
        self, root: ManuallyDrop<OwnedHandle>, generation: String,
        capability: ManuallyDrop<zeroize::Zeroizing<String>>,
        chunk: ManuallyDrop<zeroize::Zeroizing<Vec<u8>>>, helper_eof: [bool; 2],
        pipe: super::broker_pipe::BrokerPipe,
    ) -> Result<super::OwnedHost, PipePromotionRefusal> {
        let deadline = self.started() + std::time::Duration::from_secs(8);
        let identity = self.check_root(&root);
        let retained_pipe = self.pipe_handle();
        let (pid, created) = match (identity, retained_pipe) {
            (Ok(identity), Ok(raw)) if std::time::Instant::now() < deadline && pipe.belongs_to(raw) && pipe.valid_promotion_input() && !helper_eof[0] && !helper_eof[1] => identity,
            _ => return Err(PipePromotionRefusal { pending: self, root, generation, capability, chunk, helper_eof, pipe }),
        };
        let profile = self.profile_arc();
        let started = self.started();
        let mut capability_copy = capability.to_string();
        if std::time::Instant::now() >= deadline || !pipe.valid_promotion_input() || self.check_root(&root).ok() != Some((pid, created)) || std::time::Instant::now() >= deadline {
            use zeroize::Zeroize;
            capability_copy.zeroize();
            return Err(PipePromotionRefusal { pending: self, root, generation, capability, chunk, helper_eof, pipe });
        }
        let transport = super::broker_transport::BrokerTransport::from_parts(self, root, capability, chunk, helper_eof, pid, created, started, pipe);
        Ok(super::OwnedHost {
            profile, generation, capability: capability_copy,
            transport: super::HostTransport::Broker(Box::new(transport)), cleanup: None,
            cleanup_failure: None, replacement_fenced: false,
        })
    }
    #[cfg(test)]
    pub(super) fn into_owned_host(
        self,
        root: ManuallyDrop<OwnedHandle>,
        generation: String,
        capability: ManuallyDrop<zeroize::Zeroizing<String>>,
        chunk: ManuallyDrop<zeroize::Zeroizing<Vec<u8>>>,
        helper_eof: [bool; 2],
    ) -> Result<super::OwnedHost, PromotionRefusal> {
        let identity = self.check_root(&root);
        let pipe = self.pipe_handle();
        let ((pid, created), pipe) = match (identity, pipe) {
            (Ok(identity), Ok(pipe)) if !helper_eof[0] && !helper_eof[1] => (identity, pipe),
            _ => return Err(PromotionRefusal { error: ProcessError::CleanupUnknown, pending: self, root, generation, capability, chunk, helper_eof }),
        };
        let profile = self.profile_arc();
        let started = self.started();
        let capability_copy = capability.to_string();
        // SAFETY: the original pipe stays in the pending bundle and this
        // consuming boundary transfers exclusive channel ownership once.
        let channel = unsafe { super::broker_pipe::BrokerPipe::new(pipe as *mut c_void) };
        let transport = super::broker_transport::BrokerTransport::from_parts(self, root, capability, chunk, helper_eof, pid, created, started, channel);
        Ok(super::OwnedHost {
            profile, generation, capability: capability_copy,
            transport: super::HostTransport::Broker(Box::new(transport)), cleanup: None,
            cleanup_failure: None, replacement_fenced: false,
        })
    }
    pub(super) fn started(&self) -> std::time::Instant { self.bundle.started }
    #[cfg(test)]
    pub(super) fn begin(profile: Arc<PilotProfile>, authority: PackagedAuthority) -> Self {
        Self::begin_at(profile, authority, std::time::Instant::now())
    }
    pub(super) fn begin_at(profile: Arc<PilotProfile>, authority: PackagedAuthority, started: std::time::Instant) -> Self {
        Self {
            bundle: ManuallyDrop::new(Bundle {
                profile,
                started,
                authority,
                job: None,
                pipe: None,
                broker: None,
                broker_thread: None,
                helper: None,
                root: None,
                image_proofs: None,
            }),
        }
    }
    fn insert(slot: &mut Option<OwnedHandle>, value: OwnedHandle) -> Result<(), ProcessError> {
        if slot.is_some() {
            std::mem::forget(value);
            return Err(ProcessError::CleanupUnknown);
        }
        *slot = Some(value);
        Ok(())
    }
    pub(super) fn retain_job(&mut self, h: OwnedHandle) -> Result<(), ProcessError> {
        Self::insert(&mut self.bundle.job, h)
    }
    // Fault-fixture only: move the sole endpoint owner before intentional close.
    #[cfg(test)]
    pub(super) fn test_take_pipe_for_close_fault(&mut self) -> Option<OwnedHandle> {
        self.bundle.pipe.take()
    }
    pub(super) fn retain_pipe(&mut self, h: OwnedHandle) -> Result<(), ProcessError> {
        Self::insert(&mut self.bundle.pipe, h)
    }
    pub(super) fn retain_broker(
        &mut self,
        process: OwnedHandle,
        thread: OwnedHandle,
    ) -> Result<(), ProcessError> {
        if self.bundle.broker.is_some() || self.bundle.broker_thread.is_some() {
            std::mem::forget(process);
            std::mem::forget(thread);
            return Err(ProcessError::CleanupUnknown);
        }
        self.bundle.broker = Some(process);
        self.bundle.broker_thread = Some(thread);
        Ok(())
    }
    pub(super) fn retain_helper(&mut self, h: OwnedHandle) -> Result<(), ProcessError> {
        Self::insert(&mut self.bundle.helper, h)
    }
    pub(super) fn retain_image_proofs(&mut self, helper: crate::artifact::HeldImageProof, node: crate::artifact::HeldImageProof) -> Result<(), ProcessError> {
        if self.bundle.image_proofs.is_some() { return Err(ProcessError::CleanupUnknown); }
        self.bundle.image_proofs = Some((helper, node)); Ok(())
    }
    pub(super) fn helper_image_path(&self) -> Result<&std::path::Path, ProcessError> {
        Ok(self.bundle.image_proofs.as_ref().ok_or(ProcessError::CleanupUnknown)?.0.application_path())
    }
    pub(super) fn revalidate_image_proofs(&self) -> Result<(), ProcessError> {
        let (helper, node) = self.bundle.image_proofs.as_ref().ok_or(ProcessError::CleanupUnknown)?;
        helper.revalidate_held_source().map_err(|_| ProcessError::CleanupUnknown)?;
        node.revalidate_held_source().map_err(|_| ProcessError::CleanupUnknown)
    }
    // The original root remains in this bundle through every fallible check and
    // allocation. Only the final infallible owner construction takes it out.
    pub(super) fn promote_retained_root(
        mut self, generation: String, capability: zeroize::Zeroizing<String>,
        chunk: zeroize::Zeroizing<Vec<u8>>, pipe: super::broker_pipe::BrokerPipe,
    ) -> Result<super::OwnedHost, Self> {
        use zeroize::Zeroize;
        let Some(deadline) = self.started().checked_add(std::time::Duration::from_secs(8)) else { return Err(self); };
        let identity = self.check_retained_root();
        let raw = self.pipe_handle();
        let (pid, created) = match (identity, raw) {
            (Ok(identity), Ok(raw)) if std::time::Instant::now() < deadline && pipe.belongs_to(raw) && pipe.valid_promotion_input() => identity,
            _ => return Err(self),
        };
        let profile = self.profile_arc();
        let started = self.started();
        let mut capability_copy = capability.to_string();
        if std::time::Instant::now() >= deadline || !pipe.valid_promotion_input()
            || self.check_retained_root().ok() != Some((pid, created)) || std::time::Instant::now() >= deadline {
            capability_copy.zeroize();
            return Err(self);
        }
        let Some(root) = self.bundle.root.take() else { capability_copy.zeroize(); return Err(self); };
        // No fallible calls or allocations occur between this take and the
        // construction of the sole owning transport.
        let transport = super::broker_transport::BrokerTransport::from_parts(
            self, ManuallyDrop::new(root), ManuallyDrop::new(capability), ManuallyDrop::new(chunk),
            [false, false], pid, created, started, pipe,
        );
        Ok(super::OwnedHost { profile, generation, capability: capability_copy,
            transport: super::HostTransport::Broker(Box::new(transport)), cleanup: None,
            cleanup_failure: None, replacement_fenced: false })
    }
    pub(super) fn retain_root(&mut self, root: OwnedHandle) -> Result<(), ProcessError> {
        Self::insert(&mut self.bundle.root, root)
    }
    pub(super) fn check_retained_root(&self) -> Result<(u32, u64), ProcessError> {
        self.check_root(self.bundle.root.as_ref().ok_or(ProcessError::CleanupUnknown)?)
    }

    pub(super) fn pipe_handle(&self) -> Result<usize, ProcessError> {
        self.bundle.pipe.as_ref().map(|h| h.as_raw_handle() as usize).ok_or(ProcessError::CleanupUnknown)
    }
    pub(super) fn profile_arc(&self) -> Arc<PilotProfile> { Arc::clone(&self.bundle.profile) }
    pub(super) fn check_root(&self, root: &OwnedHandle) -> Result<(u32, u64), ProcessError> {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetProcessId(process: *mut c_void) -> u32;
            fn WaitForSingleObject(handle: *mut c_void, timeout: u32) -> u32;
            fn IsProcessInJob(process: *mut c_void, job: *mut c_void, result: *mut i32) -> i32;
            fn GetProcessTimes(process: *mut c_void, creation: *mut u64, exit: *mut u64, kernel: *mut u64, user: *mut u64) -> i32;
        }
        self.check_membership()?;
        self.bundle.profile.revalidate_owned_paths().map_err(|_| ProcessError::CleanupUnknown)?;
        let job = self.bundle.job.as_ref().ok_or(ProcessError::CleanupUnknown)?.as_raw_handle();
        let handle = root.as_raw_handle(); let mut member = 0;
        let (mut created, mut exit, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
        // SAFETY: root and original Job are held throughout these calls.
        let pid = unsafe { GetProcessId(handle) };
        if pid == 0 || unsafe { WaitForSingleObject(handle, 0) } != 258 ||
            unsafe { IsProcessInJob(handle, job, &mut member) } == 0 || member == 0 ||
            unsafe { GetProcessTimes(handle, &mut created, &mut exit, &mut kernel, &mut user) } == 0 || created == 0 {
            return Err(ProcessError::CleanupUnknown);
        }
        Ok((pid, created))
    }
    pub(super) fn helper_running(&self) -> Result<bool, ProcessError> {
        #[link(name = "kernel32")] unsafe extern "system" { fn WaitForSingleObject(h: *mut c_void, timeout: u32) -> u32; }
        let handle = self.bundle.helper.as_ref().ok_or(ProcessError::CleanupUnknown)?.as_raw_handle();
        match unsafe { WaitForSingleObject(handle, 0) } { 0 => Ok(false), 258 => Ok(true), _ => Err(ProcessError::CleanupUnknown) }
    }
    pub(super) fn verify_quiescent(&self, root: &OwnedHandle) -> Result<(u32, u32, u32), ProcessError> {
        #[repr(C)] #[derive(Default)] struct Accounting { times: [i64; 4], faults: u32, total: u32, active: u32, terminated: u32 }
        #[repr(C)] struct ProcessIds { assigned: u32, count: u32, ids: [usize; 64] }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn WaitForSingleObject(h: *mut c_void, timeout: u32) -> u32;
            fn GetExitCodeProcess(h: *mut c_void, code: *mut u32) -> i32;
            fn QueryInformationJobObject(job: *mut c_void, class: i32, data: *mut c_void, size: u32, returned: *mut u32) -> i32;
        }
        let job = self.bundle.job.as_ref().ok_or(ProcessError::CleanupUnknown)?.as_raw_handle();
        let broker = self.bundle.broker.as_ref().ok_or(ProcessError::CleanupUnknown)?.as_raw_handle();
        let helper = self.bundle.helper.as_ref().ok_or(ProcessError::CleanupUnknown)?.as_raw_handle();
        let root = root.as_raw_handle(); let mut codes = [0u32; 3];
        for (i, h) in [broker, helper, root].into_iter().enumerate() {
            // SAFETY: all three original process handles remain owned by this bundle.
            if unsafe { WaitForSingleObject(h, 0) } != 0 || unsafe { GetExitCodeProcess(h, &mut codes[i]) } == 0 { return Err(ProcessError::CleanupUnknown); }
        }
        let mut accounting = Accounting::default(); let mut ids = ProcessIds { assigned: 0, count: 0, ids: [0; 64] };
        // SAFETY: original held Job and exact aligned output buffers.
        if unsafe { QueryInformationJobObject(job, 1, (&mut accounting as *mut Accounting).cast(), std::mem::size_of::<Accounting>() as u32, std::ptr::null_mut()) } == 0 ||
           unsafe { QueryInformationJobObject(job, 3, (&mut ids as *mut ProcessIds).cast(), std::mem::size_of::<ProcessIds>() as u32, std::ptr::null_mut()) } == 0 ||
           accounting.active != 0 || ids.count != 0 || ids.assigned != 0 { return Err(ProcessError::CleanupUnknown); }
        Ok((codes[0], codes[1], codes[2]))
    }
    // Caller must have completed exact-process/Job/pipe proof and record release.
    pub(super) unsafe fn release_after_confirmed_cleanup(mut self) {
        // SAFETY: this method is called exactly once after the stated proof.
        unsafe { ManuallyDrop::drop(&mut self.bundle); }
    }
    // This is only a kernel membership/liveness check on already-owned handles.
    // It does not establish image identity, protocol readiness, or a usable host.
    pub(super) fn check_membership(&self) -> Result<(), ProcessError> {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetProcessId(process: *mut c_void) -> u32;
            fn WaitForSingleObject(handle: *mut c_void, timeout: u32) -> u32;
            fn IsProcessInJob(process: *mut c_void, job: *mut c_void, result: *mut i32) -> i32;
        }
        let b = &self.bundle;
        let job = b
            .job
            .as_ref()
            .ok_or(ProcessError::CleanupUnknown)?
            .as_raw_handle();
        let broker = b
            .broker
            .as_ref()
            .ok_or(ProcessError::CleanupUnknown)?
            .as_raw_handle();
        let helper = b
            .helper
            .as_ref()
            .ok_or(ProcessError::CleanupUnknown)?
            .as_raw_handle();
        if b.pipe.is_none() || b.broker_thread.is_none() {
            return Err(ProcessError::CleanupUnknown);
        }
        let mut broker_member = 0;
        let mut helper_member = 0;
        // SAFETY: handles remain owned by the bundle throughout every call.
        let (broker_pid, helper_pid) = unsafe { (GetProcessId(broker), GetProcessId(helper)) };
        if broker_pid == 0
            || helper_pid == 0
            || broker_pid == helper_pid
            || unsafe { WaitForSingleObject(broker, 0) } != 258
            || unsafe { WaitForSingleObject(helper, 0) } != 258
            || unsafe { IsProcessInJob(broker, job, &mut broker_member) } == 0
            || unsafe { IsProcessInJob(helper, job, &mut helper_member) } == 0
            || broker_member == 0
            || helper_member == 0
        {
            return Err(ProcessError::CleanupUnknown);
        }
        Ok(())
    }
    pub(super) fn package_authority(&self) -> &PackagedAuthority {
        &self.bundle.authority
    }
    pub(super) fn profile(&self) -> &Arc<PilotProfile> {
        &self.bundle.profile
    }
}

impl Drop for PendingBroker {
    fn drop(&mut self) {
        // Pending or unknown cleanup intentionally retains the ManuallyDrop bundle.
    }
}

// Test-only unavailable observation of handles actually owned by the promoted
// host. A future implementation must report its own retained objects, not paths.
#[cfg(test)]
pub(super) fn test_promoted_handles(host: &super::OwnedHost) -> Option<(usize, usize, usize, usize, usize)> {
    let super::HostTransport::Broker(transport) = &host.transport else { return None; };
    let b = &transport.pending.bundle;
    Some((b.pipe.as_ref()?.as_raw_handle() as usize,
          b.job.as_ref()?.as_raw_handle() as usize,
          b.broker.as_ref()?.as_raw_handle() as usize,
          b.helper.as_ref()?.as_raw_handle() as usize,
          transport.root.as_raw_handle() as usize))
}
