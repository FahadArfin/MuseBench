//! Actual OS probes, callable only by the isolated native fixture's buttons.
use musebench_platform::protection::{SecretProtector, SecretPurpose};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use windows::Win32::{
    Foundation::{GetLastError, GlobalFree, SetLastError, ERROR_SUCCESS, HANDLE, HGLOBAL, HWND},
    System::{DataExchange::*, Memory::*},
};
use zeroize::Zeroizing;
#[path = "platform_clipboard_policy.rs"]
mod clipboard_policy;
use clipboard_policy::{ClipboardOutcome, EmptyClipboardProbe};

pub const FIXTURE_BYTES: &[u8] = "Synthetic native picker fixture — 測試\n".as_bytes();
pub const FIXTURE_NAME: &str = "platform-probe-選択-é.txt";
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn synthetic_protection() -> Value {
    let protector = SecretProtector::windows();
    let original = b"MuseBench isolated synthetic protection probe";
    let Ok(encrypted) = protector.protect(SecretPurpose::Finance, original) else {
        return json!({"status":"unavailable","reason":"windows-user-dpapi"});
    };
    let same = protector
        .unprotect(SecretPurpose::Finance, &encrypted)
        .is_ok_and(|v| v.expose() == original);
    let wrong = protector
        .unprotect(SecretPurpose::BrowserLogin, &encrypted)
        .is_err();
    json!({"status":if same && wrong {"completed"}else{"failed"},"provider":"windows-user-dpapi-v1","wrongPurpose":if wrong {"denied"}else{"failed"}})
}
// GlobalUnlock returns zero on the final successful unlock as well as on
// failure. The Windows binding converts both to Err, so inspect last error
// after clearing it before the call.
unsafe fn unlock_global(block: HGLOBAL) -> bool {
    unsafe {
        SetLastError(ERROR_SUCCESS);
        GlobalUnlock(block).is_ok() || GetLastError() == ERROR_SUCCESS
    }
}
struct Memory(Option<HGLOBAL>);
impl Memory {
    unsafe fn copy(bytes: &[u8]) -> Option<Self> {
        let block = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len()) }.ok()?;
        let memory = Self(Some(block));
        let pointer = unsafe { GlobalLock(block) };
        if pointer.is_null() {
            return None;
        }
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer.cast(), bytes.len());
            if !unlock_global(block) {
                return None;
            }
        }
        Some(memory)
    }
    unsafe fn publish(&mut self, format: u32) -> bool {
        let Some(block) = self.0 else {
            return false;
        };
        if unsafe { SetClipboardData(format, Some(HANDLE(block.0))) }.is_err() {
            return false;
        }
        self.0 = None; // Clipboard now owns this allocation.
        true
    }
}
impl Drop for Memory {
    fn drop(&mut self) {
        if let Some(block) = self.0 {
            unsafe {
                let pointer = GlobalLock(block);
                if !pointer.is_null() {
                    std::ptr::write_bytes(pointer.cast::<u8>(), 0, GlobalSize(block));
                    // Drop cannot return an error. Cleanup is best effort for
                    // an allocation that never transferred to the clipboard.
                    let _ = unlock_global(block);
                }
                let _ = GlobalFree(Some(block));
            }
        }
    }
}
unsafe fn read_global(format: u32) -> Option<Zeroizing<Vec<u8>>> {
    let global = HGLOBAL(unsafe { GetClipboardData(format) }.ok()?.0);
    let size = unsafe { GlobalSize(global) };
    if size == 0 || size > 2_097_152 {
        return None;
    }
    let ptr = unsafe { GlobalLock(global) };
    if ptr.is_null() {
        return None;
    }
    let bytes = Zeroizing::new(unsafe { std::slice::from_raw_parts(ptr.cast::<u8>(), size) }.to_vec());
    if !unsafe { unlock_global(global) } {
        return None;
    }
    Some(bytes)
}
/// The clipboard remains locked across inventory, synthetic publication and
/// cleanup. A nonempty clipboard is unavailable and never copied or modified.
/// There is no original payload to lose on a failed cleanup of our own text.
/// The calling worker owns the open clipboard until Scope drops on that same
/// thread. Clipboard handles are borrowed only during that interval. A
/// successful SetClipboardData transfers the allocation to Windows; otherwise
/// Memory retains it for cleanup. The caller supplies the window handle and
/// must keep its owning window alive throughout the call.
pub fn clipboard_roundtrip(hwnd: usize) -> Value {
    unsafe {
        if OpenClipboard(Some(HWND(hwnd as *mut _))).is_err() {
            return json!({"status":"unavailable","reason":"clipboard-busy"});
        }
        struct Scope;
        impl Drop for Scope {
            fn drop(&mut self) {
                unsafe {
                    let _ = CloseClipboard();
                }
            }
        }
        let _scope = Scope;
        struct NativeProbe {
            bytes: Vec<u8>,
        }
        impl EmptyClipboardProbe for NativeProbe {
            fn formats(&mut self) -> Option<u32> {
                // Zero is both an empty inventory and the API's failure value.
                unsafe {
                    SetLastError(ERROR_SUCCESS);
                    let count = CountClipboardFormats();
                    if count == 0 && GetLastError() != ERROR_SUCCESS {
                        return None;
                    }
                    u32::try_from(count).ok()
                }
            }
            fn clear(&mut self) -> bool {
                unsafe { EmptyClipboard().is_ok() }
            }
            fn write_synthetic(&mut self) -> bool {
                unsafe { Memory::copy(&self.bytes).is_some_and(|mut memory| memory.publish(13)) }
            }
            fn synthetic_matches(&mut self) -> bool {
                unsafe { read_global(13).is_some_and(|bytes| bytes.starts_with(&self.bytes)) }
            }
        }
        let text = "MuseBench synthetic clipboard — 測試 é 🎨";
        let bytes = text
            .encode_utf16()
            .chain(Some(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        match clipboard_policy::probe(&mut NativeProbe { bytes }) {
            ClipboardOutcome::Completed => {
                json!({"status":"completed","sha256":digest(text.as_bytes()),"priorClipboardRestored":true,"priorClipboardWasEmpty":true})
            }
            ClipboardOutcome::Unavailable => {
                json!({"status":"unavailable","reason":"empty-clipboard-required-or-unavailable","priorClipboardUnchanged":true})
            }
            ClipboardOutcome::FailedRestored => {
                json!({"status":"failed","priorClipboardRestored":true,"priorClipboardWasEmpty":true})
            }
            ClipboardOutcome::Unknown => {
                json!({"status":"unknown","reason":"synthetic-clipboard-cleanup-unconfirmed","priorClipboardRestored":false,"priorClipboardWasEmpty":true})
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_global_memory_unlock_and_cleanup() {
        let bytes = b"synthetic allocation";
        let memory = unsafe { Memory::copy(bytes) }.expect("allocate and unlock");
        let block = memory.0.expect("owned allocation");
        let pointer = unsafe { GlobalLock(block) };
        assert!(!pointer.is_null());
        assert_eq!(unsafe { std::slice::from_raw_parts(pointer.cast::<u8>(), bytes.len()) }, bytes);
        assert!(unsafe { unlock_global(block) });
        drop(memory);
    }
    #[::core::prelude::v1::test]
    fn actual_synthetic_dpapi_roundtrip_rejects_wrong_purpose() {
        let receipt = synthetic_protection();
        assert_eq!(receipt["status"], "completed");
        assert_eq!(receipt["wrongPurpose"], "denied");
    }
}
