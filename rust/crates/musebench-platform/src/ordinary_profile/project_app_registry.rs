// Read only explicit local registrations. Detection starts no installers,
// command interpreters, WSL services or third-party discovery executables.
use super::PathBuf;
use std::ptr::null_mut;
const USER: isize = 0x80000001u32 as i32 as isize;
const MACHINE: isize = 0x80000002u32 as i32 as isize;
#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        root: isize,
        key: *const u16,
        name: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut std::ffi::c_void,
        bytes: *mut u32,
    ) -> i32;
}
fn value(root: isize, path: &str, key: &str, view: u32) -> Option<String> {
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let mut out = [0u16; 1024];
    let mut size = std::mem::size_of_val(&out) as u32;
    // RRF_RT_REG_SZ only. No environment expansion or command-line parsing.
    let status = unsafe {
        RegGetValueW(
            root,
            wide(path).as_ptr(),
            wide(key).as_ptr(),
            view | 2,
            null_mut(),
            out.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if status != 0 || size < 4 || !size.is_multiple_of(2) {
        return None;
    }
    let raw = out.get(..size as usize / 2)?.strip_suffix(&[0])?;
    let text = String::from_utf16(raw).ok()?;
    (!text.chars().any(char::is_control)).then_some(text)
}
pub(super) fn studio() -> Option<PathBuf> {
    for view in [0x10000, 0x20000] {
        let Some(path) = value(
            MACHINE,
            r"Software\Microsoft\Windows\CurrentVersion\App Paths\devenv.exe",
            "",
            view,
        ) else {
            continue;
        };
        let bytes = path.as_bytes();
        if !bytes[0].is_ascii_alphabetic()
            || bytes.get(1..3) != Some(b":\\")
            || path[2..].contains([':', '/', '"'])
            || path[3..]
                .split('\\')
                .any(|s| s.is_empty() || s.ends_with(['.', ' ']))
            || !path
                .to_ascii_lowercase()
                .ends_with(r"\common7\ide\devenv.exe")
        {
            continue;
        }
        let root = [bytes[0] as u16, 58, 92, 0];
        if unsafe { crate::ordinary_profile::native::GetDriveTypeW(root.as_ptr()) } == 3 {
            return Some(path.into());
        }
    }
    None
}
pub(super) fn distro() -> Option<(String, String)> {
    let key = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
    let id = value(USER, key, "DefaultDistribution", 0)?;
    if id.len() != 38
        || !id.starts_with('{')
        || !id.ends_with('}')
        || !id[1..37].bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    {
        return None;
    }
    let name = value(USER, &format!("{key}\\{id}"), "DistributionName", 0)?;
    if name.len() > 128
        || !name.as_bytes()[0].is_ascii_alphanumeric()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return None;
    }
    Some((id, name))
}
