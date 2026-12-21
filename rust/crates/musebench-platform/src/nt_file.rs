//! Shared Windows NT file ABI used by handle-relative file owners.
use std::ffi::c_void;

#[repr(C)]
pub(crate) struct UnicodeString {
    pub(crate) length: u16,
    pub(crate) maximum_length: u16,
    pub(crate) buffer: *mut u16,
}
#[repr(C)]
pub(crate) struct ObjectAttributes {
    pub(crate) length: u32,
    pub(crate) root: *mut c_void,
    pub(crate) name: *mut UnicodeString,
    pub(crate) attributes: u32,
    pub(crate) security: *mut c_void,
    pub(crate) qos: *mut c_void,
}
#[repr(C)]
pub(crate) struct IoStatusBlock {
    pub(crate) status_or_pointer: usize,
    pub(crate) information: usize,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    pub(crate) fn NtCreateFile(
        handle: *mut *mut c_void,
        access: u32,
        attributes: *const ObjectAttributes,
        status: *mut IoStatusBlock,
        allocation: *const i64,
        file_attributes: u32,
        sharing: u32,
        disposition: u32,
        options: u32,
        ea: *const c_void,
        ea_len: u32,
    ) -> i32;
    pub(crate) fn NtSetInformationFile(
        handle: *mut c_void,
        status: *mut IoStatusBlock,
        info: *const c_void,
        length: u32,
        class: u32,
    ) -> i32;
}

const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    const P: usize = size_of::<usize>();
    assert!(size_of::<UnicodeString>() == 2 * P);
    assert!(align_of::<UnicodeString>() == P);
    assert!(offset_of!(UnicodeString, buffer) == P);
    assert!(size_of::<ObjectAttributes>() == 6 * P);
    assert!(align_of::<ObjectAttributes>() == P);
    assert!(offset_of!(ObjectAttributes, root) == P);
    assert!(offset_of!(ObjectAttributes, name) == 2 * P);
    assert!(offset_of!(ObjectAttributes, security) == 4 * P);
    assert!(size_of::<IoStatusBlock>() == 2 * P);
    assert!(align_of::<IoStatusBlock>() == P);
    assert!(offset_of!(IoStatusBlock, information) == P);
};
