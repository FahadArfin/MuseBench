//! Explicit, one-use transfer of a plain Netlify token from the Windows clipboard.
use windows::Win32::{
    Foundation::{ERROR_SUCCESS, GetLastError, HGLOBAL, SetLastError},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData, OpenClipboard,
        },
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    },
};
use zeroize::Zeroizing;

const UNICODE_TEXT: u32 = 13;
const ANSI_TEXT: u32 = 1;
const OEM_TEXT: u32 = 7;
const LOCALE: u32 = 16;
const MAX_TOKEN: usize = 4096;
// Allow allocator rounding, but never consume more than MAX_TOKEN characters.
const MAX_ALLOCATION: usize = 16 * 1024;
const INVALID: &str = "Copy a single plain-text Netlify token before using this action.";
const UNAVAILABLE: &str = "The Windows clipboard could not be opened or verified.";

struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}
struct Locked(HGLOBAL);
impl Drop for Locked {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalUnlock(self.0);
        }
    }
}

fn formats() -> Result<Vec<u32>, &'static str> {
    let mut formats = Vec::new();
    let mut previous = 0;
    loop {
        unsafe {
            SetLastError(ERROR_SUCCESS);
        }
        let next = unsafe { EnumClipboardFormats(previous) };
        if next == 0 {
            return if unsafe { GetLastError() } == ERROR_SUCCESS {
                Ok(formats)
            } else {
                Err(UNAVAILABLE)
            };
        }
        if !matches!(next, UNICODE_TEXT | ANSI_TEXT | OEM_TEXT | LOCALE) || formats.contains(&next)
        {
            return Err(INVALID);
        }
        formats.push(next);
        previous = next;
    }
}

fn read_ascii(format: u32) -> Result<Zeroizing<String>, &'static str> {
    let wide = format == UNICODE_TEXT;
    let raw = unsafe { GetClipboardData(format) }.map_err(|_| UNAVAILABLE)?;
    let handle = HGLOBAL(raw.0);
    let size = unsafe { GlobalSize(handle) };
    if size == 0 || size > MAX_ALLOCATION || (wide && size % 2 != 0) {
        return Err(INVALID);
    }
    let ptr = unsafe { GlobalLock(handle) };
    if ptr.is_null() {
        return Err(UNAVAILABLE);
    }
    let _lock = Locked(handle);
    let bytes = unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size) };
    let width = if wide { 2 } else { 1 };
    let mut token = Zeroizing::new(String::new());
    for chunk in bytes.chunks_exact(width) {
        let unit = if wide {
            u16::from_le_bytes([chunk[0], chunk[1]])
        } else {
            u16::from(chunk[0])
        };
        if unit == 0 {
            return if token.is_empty() {
                Err(INVALID)
            } else {
                Ok(token)
            };
        }
        if !(0x21..=0x7e).contains(&unit) || token.len() == MAX_TOKEN {
            return Err(INVALID);
        }
        token.push(char::from(unit as u8));
    }
    Err(INVALID)
}

/// Called only by the explicit token-transfer action. Keep a single clipboard
/// lock through validation and clearing. Windows can synthesize the ANSI/OEM
/// text aliases; verify every present alias agrees before removing anything.
/// Other clipboard formats, malformed tokens and uncertain reads are untouched.
pub fn take_token() -> Result<String, &'static str> {
    unsafe { OpenClipboard(None) }.map_err(|_| UNAVAILABLE)?;
    let _clipboard = Clipboard;
    let original = formats()?;
    if !original.contains(&UNICODE_TEXT) {
        return Err(INVALID);
    }
    let mut token = read_ascii(UNICODE_TEXT)?;
    // A synthesized alias can appear during a Unicode read. Check the final
    // set before clearing and compare each actual text representation.
    let verified = formats()?;
    for format in [ANSI_TEXT, OEM_TEXT] {
        if verified.contains(&format) && read_ascii(format)?.as_str() != token.as_str() {
            return Err(INVALID);
        }
    }
    let final_formats = formats()?;
    if verified != final_formats || !original.iter().all(|format| final_formats.contains(format)) {
        return Err(UNAVAILABLE);
    }
    unsafe { EmptyClipboard() }.map_err(|_| UNAVAILABLE)?;
    Ok(std::mem::take(&mut *token))
}
