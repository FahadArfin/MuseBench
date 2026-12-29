// Session-only discovery grant for the bounded native-control listener.
// The owner retains both objects and removes only its exact descriptor handle.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    ffi::c_void,
    io::{Read, Seek, SeekFrom, Write},
    mem::size_of,
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::Arc,
};
use zeroize::Zeroizing;
include!("ordinary_control_companion.rs");

#[repr(C)]
struct SidAndAttributes {
    sid: *mut c_void,
    attributes: u32,
}
#[repr(C)]
struct AclHeader {
    revision: u8,
    reserved: u8,
    size: u16,
    count: u16,
    reserved2: u16,
}
#[repr(C)]
struct AceHeader {
    kind: u8,
    flags: u8,
    size: u16,
}
#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(process: *mut c_void, access: u32, token: *mut *mut c_void) -> i32;
    fn GetTokenInformation(
        token: *mut c_void,
        class: i32,
        info: *mut c_void,
        len: u32,
        returned: *mut u32,
    ) -> i32;
    fn ConvertSidToStringSidW(sid: *mut c_void, out: *mut *mut u16) -> i32;
    fn ConvertStringSidToSidW(text: *const u16, sid: *mut *mut c_void) -> i32;
    fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
        text: *const u16,
        revision: u32,
        descriptor: *mut *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn GetSecurityInfo(
        handle: *mut c_void,
        kind: u32,
        information: u32,
        owner: *mut *mut c_void,
        group: *mut *mut c_void,
        dacl: *mut *mut c_void,
        sacl: *mut *mut c_void,
        descriptor: *mut *mut c_void,
    ) -> u32;
    fn GetSecurityDescriptorControl(
        descriptor: *mut c_void,
        control: *mut u16,
        revision: *mut u32,
    ) -> i32;
    fn GetAce(acl: *mut c_void, index: u32, ace: *mut *mut c_void) -> i32;
    fn EqualSid(a: *mut c_void, b: *mut c_void) -> i32;
    fn IsValidSid(sid: *mut c_void) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
    fn LocalFree(value: *mut c_void) -> *mut c_void;
}
struct Local(*mut c_void);
impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                LocalFree(self.0);
            }
        }
    }
}

struct PrivateAcl {
    descriptor: Local,
    user: Local,
    system: Local,
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn valid_private_leaf(name:&str)->bool {
    !name.is_empty() && name.encode_utf16().count()<=255 && !matches!(name,"."|"..")
        && !name.contains(['\\','/',':','\0'])
}
fn ace_contains_sid(ace_size:u16, subauthorities:u8)->bool {
    subauthorities<=15 && usize::from(ace_size)>=16+usize::from(subauthorities)*4
}
impl PrivateAcl {
    fn current() -> Result<Self, ProfileError> {
        let fail = || ProfileError::CreationFailed;
        let mut raw = std::ptr::null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), 8, &mut raw) } == 0 || raw.is_null() || raw as isize == -1 {
            return Err(fail());
        }
        // A successful call returns one owned token handle; no other Rust
        // owner is constructed, and all token reads finish before it drops.
        let token = unsafe { OwnedHandle::from_raw_handle(raw) };
        let mut needed = 0u32;
        unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                1,
                std::ptr::null_mut(),
                0,
                &mut needed,
            );
        }
        if needed < size_of::<SidAndAttributes>() as u32 || needed > 65536 {
            return Err(fail());
        }
        let mut info = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
        let capacity = needed;
        if unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                1,
                info.as_mut_ptr().cast(),
                capacity,
                &mut needed,
            )
        } == 0
            || needed > capacity || needed < size_of::<SidAndAttributes>() as u32
        {
            return Err(fail());
        }
        let sid = unsafe { (*(info.as_ptr() as *const SidAndAttributes)).sid };
        if sid.is_null() || unsafe { IsValidSid(sid) } == 0 {
            return Err(fail());
        }
        let mut sid_text = std::ptr::null_mut();
        if unsafe { ConvertSidToStringSidW(sid, &mut sid_text) } == 0 || sid_text.is_null() {
            return Err(fail());
        }
        let _sid_text = Local(sid_text.cast());
        let mut len = 0;
        while len < 256 && unsafe { *sid_text.add(len) } != 0 {
            len += 1;
        }
        if len == 0 || len == 256 {
            return Err(fail());
        }
        let sid_string = String::from_utf16(unsafe { std::slice::from_raw_parts(sid_text, len) })
            .map_err(|_| fail())?;
        let mut user = std::ptr::null_mut();
        if unsafe { ConvertStringSidToSidW(wide(&sid_string).as_ptr(), &mut user) } == 0
            || user.is_null()
        {
            return Err(fail());
        }
        let user = Local(user);
        let mut system = std::ptr::null_mut();
        if unsafe { ConvertStringSidToSidW(wide("S-1-5-18").as_ptr(), &mut system) } == 0
            || system.is_null()
        {
            return Err(fail());
        }
        let system = Local(system);
        // An elevated process may otherwise assign ownership to Administrators.
        // Set the same user SID that check() requires on both private objects.
        let sddl = wide(&format!("O:{sid_string}D:P(A;;GA;;;{sid_string})(A;;GA;;;SY)"));
        let mut desc = std::ptr::null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                1,
                &mut desc,
                std::ptr::null_mut(),
            )
        } == 0
            || desc.is_null()
        {
            return Err(fail());
        }
        Ok(Self {
            descriptor: Local(desc),
            user,
            system,
        })
    }
    fn check(&self, file: &File) -> Result<(), ProfileError> {
        let fail = || ProfileError::IdentityChanged;
        let mut owner = std::ptr::null_mut();
        let mut acl = std::ptr::null_mut();
        let mut desc = std::ptr::null_mut();
        if unsafe {
            GetSecurityInfo(
                file.as_raw_handle(),
                1,
                5,
                &mut owner,
                std::ptr::null_mut(),
                &mut acl,
                std::ptr::null_mut(),
                &mut desc,
            )
        } != 0
            || desc.is_null()
        {
            return Err(fail());
        }
        let desc = Local(desc);
        let mut control = 0u16;
        let mut revision = 0u32;
        if owner.is_null()
            || acl.is_null()
            || unsafe { EqualSid(owner, self.user.0) } == 0
            || unsafe { GetSecurityDescriptorControl(desc.0, &mut control, &mut revision) } == 0
            || control & 0x1000 == 0
        {
            return Err(fail());
        }
        let header = unsafe { &*(acl as *const AclHeader) };
        if header.count != 2 {
            return Err(fail());
        }
        let (mut user, mut system) = (false, false);
        for i in 0..2 {
            let mut ace = std::ptr::null_mut();
            if unsafe { GetAce(acl, i, &mut ace) } == 0 || ace.is_null() {
                return Err(fail());
            }
            let head = unsafe { &*(ace as *const AceHeader) };
            if head.kind != 0 || head.flags != 0 || head.size < 16 {
                return Err(fail());
            }
            // ACCESS_ALLOWED_ACE contains an 8-byte prefix followed by a SID.
            // Check the complete SID length inside this ACE before passing its
            // pointer to Windows SID APIs. GetAce returned storage owned by desc.
            let sid_bytes = unsafe { (ace as *mut u8).add(8) };
            let subauthorities = unsafe { *sid_bytes.add(1) };
            if !ace_contains_sid(head.size,subauthorities) {return Err(fail());}
            let sid = sid_bytes.cast();
            if unsafe { IsValidSid(sid) } == 0 {
                return Err(fail());
            }
            if unsafe { EqualSid(sid, self.user.0) } != 0 {
                if user {
                    return Err(fail());
                }
                user = true;
            } else if unsafe { EqualSid(sid, self.system.0) } != 0 {
                if system {
                    return Err(fail());
                }
                system = true;
            } else {
                return Err(fail());
            }
        }
        if !user || !system {
            return Err(fail());
        }
        Ok(())
    }
}

fn open_relative_private(
    parent: &File,
    name: &str,
    create: bool,
    regular: bool,
    descriptor: *mut c_void,
) -> Result<File, ProfileError> {
    if !valid_private_leaf(name) { return Err(ProfileError::InvalidRequest); }
    let mut encoded: Vec<u16> = name.encode_utf16().collect();
    let length = u16::try_from(encoded.len() * 2).map_err(|_| ProfileError::InvalidRequest)?;
    let mut unicode = UnicodeString {
        length,
        maximum_length: length,
        buffer: encoded.as_mut_ptr(),
    };
    let attrs = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        root: parent.as_raw_handle(),
        name: &mut unicode,
        attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE,
        security: descriptor,
        qos: std::ptr::null_mut(),
    };
    let mut handle = std::ptr::null_mut();
    let mut io = IoStatusBlock {
        status_or_pointer: 0,
        information: 0,
    };
    let access = (if regular {
        1 | READ_ATTRIBUTES | SYNCHRONIZE | if create { 2 | 0x10000 } else { 0 }
    } else {
        0x20 | READ_ATTRIBUTES | SYNCHRONIZE
    }) | 0x20000;
    let status = unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &attrs,
            &mut io,
            std::ptr::null(),
            if regular { 0x80 } else { 0x10 },
            if create {
                1
            } else if regular {
                7
            } else {
                3
            },
            if create { FILE_CREATE } else { FILE_OPEN },
            SYNCHRONOUS_NONALERT
                | if regular {
                    FILE_NON_DIRECTORY
                } else {
                    FILE_DIRECTORY
                },
            std::ptr::null(),
            0,
        )
    };
    let owned = if !handle.is_null() && handle as isize != -1 {
        Some(unsafe { File::from_raw_handle(handle) })
    } else {
        None
    };
    if status != 0 || io.status_or_pointer as i32 != 0 {
        return Err(
            if create && matches!(status as u32, 0xc0000035 | 0xc0000103) {
                ProfileError::Collision
            } else if !create && matches!(status as u32, 0xc0000034 | 0xc000003a) {
                ProfileError::MissingEntry
            } else {
                ProfileError::CreationFailed
            },
        );
    }
    if io.information != if create { 2 } else { 1 } {
        return Err(ProfileError::CreationFailed);
    }
    owned.ok_or(ProfileError::CreationFailed)
}
struct Pending(Option<File>);
impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(file) = &self.0 {
            let _ = mark_delete_on_close(file);
        }
    }
}

#[derive(serde::Serialize)]
struct Descriptor<'a> {
    version: u8,
    port: u16,
    token: &'a str,
    pid: u32,
}

pub struct OrdinaryControlGrant {
    roots: OrdinarySourceRoots,
    directory: DirectoryLease,
    descriptor: Option<File>,
    identity: Identity,
    digest: [u8; 32],
}
impl std::fmt::Debug for OrdinaryControlGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("OrdinaryControlGrant(redacted)")
    }
}
impl OrdinaryControlGrant {
    pub fn publish(
        profile: Arc<OrdinaryProfile>,
        port: u16,
        token: &str,
    ) -> Result<Self, ProfileError> {
        if port == 0
            || token.len() != 64
            || !token
                .bytes()
                .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
        {
            return Err(ProfileError::InvalidRequest);
        }
        let roots = OrdinarySourceRoots::prepare(profile)?;
        roots.revalidate()?;
        let parent = &roots.handles.directories[0];
        let acl = PrivateAcl::current()?;
        let file = match open_relative_private(
            &parent.file,
            "native-control",
            true,
            false,
            acl.descriptor.0,
        ) {
            Ok(file) => file,
            Err(ProfileError::Collision) => open_relative_private(
                &parent.file,
                "native-control",
                false,
                false,
                std::ptr::null_mut(),
            )?,
            Err(error) => return Err(error),
        };
        let directory = DirectoryLease::from_file(file)?;
        check_parent(&parent.facts, &directory.facts)?;
        acl.check(&directory.file)?;
        let file = open_relative_private(
            &directory.file,
            "connection.json",
            true,
            true,
            acl.descriptor.0,
        )?;
        let mut pending = Pending(Some(file));
        let file = pending.0.as_mut().ok_or(ProfileError::CreationFailed)?;
        let identity = file_identity(file)?;
        check_regular(file, identity)?;
        acl.check(file)?;
        // The fresh exclusive handle owns the final name. Keep it
        // delete-pending until the complete descriptor is durable and checked.
        mark_delete_on_close(file)?;
        let bytes = Zeroizing::new(
            serde_json::to_vec(&Descriptor {
                version: 1,
                port,
                token,
                pid: std::process::id(),
            })
            .map_err(|_| ProfileError::CreationFailed)?,
        );
        file.write_all(&bytes)
            .and_then(|_| file.sync_all())
            .map_err(|_| ProfileError::CreationFailed)?;
        let digest = Sha256::digest(&*bytes).into();
        let mut observed=Zeroizing::new(Vec::new());
        file.seek(SeekFrom::Start(0)).and_then(|_| file.read_to_end(&mut observed))
            .map_err(|_| ProfileError::CreationFailed)?;
        if observed.as_slice()!=bytes.as_slice() {return Err(ProfileError::IdentityChanged);}
        roots.revalidate()?;
        directory.revalidate()?;
        ordinary_pins_transfer::retain_created_file(file)?;
        let descriptor = pending.0.take().ok_or(ProfileError::CreationFailed)?;
        let grant = Self {
            roots,
            directory,
            descriptor: Some(descriptor),
            identity,
            digest,
        };
        if let Err(error) = grant.revalidate() {
            return match grant.revoke() {
                Ok(())=>Err(error),
                Err(cleanup)=>Err(cleanup),
            };
        }
        Ok(grant)
    }
    pub fn revalidate(&self) -> Result<(), ProfileError> {
        self.roots.revalidate()?;
        self.directory.revalidate()?;
        let acl = PrivateAcl::current()?;
        check_parent(
            &self.roots.handles.directories[0].facts,
            &self.directory.facts,
        )?;
        acl.check(&self.directory.file)?;
        let held = self
            .descriptor
            .as_ref()
            .ok_or(ProfileError::IdentityChanged)?;
        check_regular(held, self.identity)?;
        acl.check(held)?;
        let mut named = open_relative_private(
            &self.directory.file,
            "connection.json",
            false,
            true,
            std::ptr::null_mut(),
        )?;
        check_regular(&named, self.identity)?;
        acl.check(&named)?;
        if named
            .metadata()
            .map_err(|_| ProfileError::IdentityChanged)?
            .len()
            > 1024
        {
            return Err(ProfileError::IdentityChanged);
        }
        let mut bytes = Zeroizing::new(Vec::new());
        named
            .seek(SeekFrom::Start(0))
            .and_then(|_| (&mut named).take(1025).read_to_end(&mut bytes))
            .map_err(|_| ProfileError::IdentityChanged)?;
        // The file can grow after the metadata check. Bound the read itself,
        // and reject the extra byte rather than hashing a truncated descriptor.
        if bytes.len() > 1024 || <[u8; 32]>::from(Sha256::digest(&*bytes)) != self.digest {
            return Err(ProfileError::IdentityChanged);
        }
        Ok(())
    }
    pub fn revoke(mut self) -> Result<(), ProfileError> {
        let file = self
            .descriptor
            .take()
            .ok_or(ProfileError::IdentityChanged)?;
        if let Err(error) = mark_delete_on_close(&file) {
            self.descriptor = Some(file);
            return Err(error);
        }
        drop(file);
        Ok(())
    }
}

impl Drop for OrdinaryControlGrant {
    fn drop(&mut self) {
        if let Some(file) = self.descriptor.take() {
            let _ = mark_delete_on_close(&file);
            drop(file);
        }
    }
}

#[cfg(test)]
mod control_grant_bounds_tests {
    use super::*;
    #[test]
    fn private_names_and_acl_sid_bounds_are_checked() {
        assert!(valid_private_leaf("connection.json"));
        for name in ["", ".", "..", "a/b", "a\\b", "a:b", "a\0b"] {assert!(!valid_private_leaf(name));}
        assert!(ace_contains_sid(16,0));
        assert!(ace_contains_sid(20,1));
        assert!(!ace_contains_sid(19,1));
        assert!(!ace_contains_sid(u16::MAX,16));
    }
}
