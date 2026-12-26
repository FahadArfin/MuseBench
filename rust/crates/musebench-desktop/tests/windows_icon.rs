//! Check the linked binary itself. A loose ICO next to it won't give GPUI a
//! window-class icon or give Explorer a default application icon.
#![cfg(windows)]

use windows::{
    core::HSTRING,
    Win32::UI::{
        Shell::SHDefExtractIconW,
        WindowsAndMessaging::{DestroyIcon, HICON},
    },
};

#[test]
fn windows_shell_can_extract_gpui_icon_at_taskbar_and_explorer_sizes() {
    let exe = HSTRING::from(env!("CARGO_BIN_EXE_MuseBenchPilot"));
    for size in [16, 24, 30, 32, 36, 48, 60, 72, 96, 256] {
        let mut icon = HICON::default();
        // A negative index selects the resource by ID, not by file order.
        let result = unsafe { SHDefExtractIconW(&exe, -1, 0, Some(&mut icon), None, size) };
        assert_eq!(result.0, 0, "Windows couldn't extract icon 1 at {size}px");
        assert!(!icon.is_invalid(), "Empty {size}px icon");
        unsafe { DestroyIcon(icon) }.unwrap();
    }
}
