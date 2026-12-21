use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
#[link(name = "iphlpapi")]
unsafe extern "system" {
    fn GetExtendedTcpTable(
        table: *mut std::ffi::c_void,
        size: *mut u32,
        order: i32,
        family: u32,
        class: i32,
        reserved: u32,
    ) -> u32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut std::ffi::c_void;
    fn WaitForSingleObject(handle: *mut std::ffi::c_void, timeout: u32) -> u32;
    fn QueryFullProcessImageNameW(handle: *mut std::ffi::c_void, flags: u32, buffer: *mut u16, length: *mut u32) -> i32;
}
fn owner(port: u16, client: Option<u16>) -> Result<Option<u32>, ProfileError> {
    const LOOPBACK: u32 = u32::from_ne_bytes([127, 0, 0, 1]);
    let mut size = 0;
    let mut words = Vec::<u32>::new();
    for _ in 0..4 {
        let ptr = if words.is_empty() {
            std::ptr::null_mut()
        } else {
            words.as_mut_ptr().cast()
        };
        let status = unsafe { GetExtendedTcpTable(ptr, &mut size, 0, 2, 5, 0) };
        if status == 122 {
            if !(4..=4 * 1024 * 1024).contains(&size) {
                return Err(ProfileError::IdentityChanged);
            }
            words.resize((size as usize).div_ceil(4), 0);
            continue;
        }
        if status != 0 || words.is_empty() {
            return Err(ProfileError::IdentityChanged);
        }
        let end = 1usize
            .checked_add(
                (words[0] as usize)
                    .checked_mul(6)
                    .ok_or(ProfileError::IdentityChanged)?,
            )
            .ok_or(ProfileError::IdentityChanged)?;
        if end > words.len() || end * 4 > size as usize {
            return Err(ProfileError::IdentityChanged);
        }
        let mut found = None;
        for row in words[1..end].chunks_exact(6) {
            let local = u16::from_be(row[2] as u16);
            let remote = u16::from_be(row[4] as u16);
            if local != port {
                continue;
            }
            let chosen = match client {
                None => row[0] == 2 && (row[1] == LOOPBACK || row[1] == 0),
                Some(c) => row[0] == 5 && row[1] == LOOPBACK && row[3] == LOOPBACK && remote == c,
            };
            if chosen {
                if row[1] == 0 || row[5] == 0 || found.replace(row[5]).is_some() {
                    return Err(ProfileError::IdentityChanged);
                }
            }
        }
        return Ok(found);
    }
    Err(ProfileError::IdentityChanged)
}
pub struct OrdinaryControlPeer {
    port: u16,
    pid: u32,
    process: OwnedHandle,
}
impl OrdinaryControlPeer {
    pub(crate) fn review_loopback_listener(port: u16) -> Result<(Self, u32, String), ProfileError> {
        let pid = owner(port, None)?.ok_or(ProfileError::IdentityChanged)?;
        let peer = Self::review(port, pid)?;
        let mut path = vec![0u16; 32768];
        let mut length = path.len() as u32;
        if unsafe { QueryFullProcessImageNameW(peer.process.as_raw_handle(), 0, path.as_mut_ptr(), &mut length) } == 0 || length as usize >= path.len() {
            return Err(ProfileError::IdentityChanged);
        }
        let path = String::from_utf16(&path[..length as usize]).map_err(|_|ProfileError::IdentityChanged)?;
        let name = std::path::Path::new(&path).file_name().and_then(|v|v.to_str())
            .filter(|s|!s.is_empty() && s.len()<=512 && !s.chars().any(|c|c.is_control()||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')))
            .ok_or(ProfileError::IdentityChanged)?.to_owned();
        Ok((peer, pid, name))
    }
    pub(super) fn review(port: u16, pid: u32) -> Result<Self, ProfileError> {
        if owner(port, None)? != Some(pid) {
            return Err(ProfileError::IdentityChanged);
        }
        let raw = unsafe { OpenProcess(0x0010_0000 | 0x1000, 0, pid) };
        if raw.is_null() {
            return Err(ProfileError::IdentityChanged);
        }
        let peer = Self {
            port,
            pid,
            process: unsafe { OwnedHandle::from_raw_handle(raw) },
        };
        if !peer.live() || owner(port, None)? != Some(pid) {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(peer)
    }
    fn live(&self) -> bool {
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), 0) == 258 }
    }
    pub fn check_socket(&self, client_port: u16) -> bool {
        self.live()
            && owner(self.port, Some(client_port)).ok() == Some(Some(self.pid))
            && self.live()
    }
}
