use super::image::Image;
use std::{mem::size_of, os::windows::{fs::FileExt, io::AsRawHandle}, ptr};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{HANDLE, HWND},
        Security::{
            Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE},
            WinTrust::*,
        },
    },
};

fn gui(image: &Image) -> bool {
    // Read only the DOS header and fixed PE fields. Both PE32 and PE32+
    // put the subsystem at byte 68 of the optional header.
    let mut dos = [0u8; 64];
    if image.file().seek_read(&mut dos, 0).ok() != Some(dos.len()) || &dos[..2] != b"MZ" {
        return false;
    }
    let offset = u32::from_le_bytes([dos[60], dos[61], dos[62], dos[63]]);
    let mut pe = [0u8; 94];
    if !(64..=1_048_576).contains(&offset)
        || image.file().seek_read(&mut pe, u64::from(offset)).ok() != Some(pe.len())
        || &pe[..4] != b"PE\0\0"
    {
        return false;
    }
    let word = |i: usize| u16::from_le_bytes([pe[i], pe[i + 1]]);
    word(20) >= 70 && word(22) & 0x3002 == 2 && matches!(word(24), 0x10b | 0x20b)
        && word(92) == 2
}

// Check the held file against Windows' cached Authenticode chain. No UI,
// external URL retrieval, shell association or loading the candidate as code.
pub(super) fn approved(image: &Image, publishers: &[&str]) -> bool {
    if !gui(image) { return false; }
    let path: Vec<u16> = image.path.encode_utf16().chain([0]).collect();
    let mut file = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(path.as_ptr()),
        hFile: HANDLE(image.file().as_raw_handle()),
        ..Default::default()
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_WHOLECHAIN,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut file },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_CHAIN_EXCLUDE_ROOT,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let window = HWND(ptr::null_mut());
    // The state owns every certificate reference until WTD_STATEACTION_CLOSE.
    unsafe {
        let status = WinVerifyTrust(window, &mut action, (&mut data as *mut WINTRUST_DATA).cast());
        let matched = (|| {
            if status != 0 || data.hWVTStateData.is_invalid() { return false; }
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            if provider.is_null() { return false; }
            let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
            if signer.is_null() { return false; }
            let certificate = WTHelperGetProvCertFromChain(signer, 0);
            if certificate.is_null() || (*certificate).pCert.is_null() { return false; }
            let mut subject = [0u16; 256];
            let count = CertGetNameStringW((*certificate).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE,
                0, None, Some(&mut subject)) as usize;
            (2..subject.len()).contains(&count) && subject[count - 1] == 0
                && String::from_utf16(&subject[..count - 1])
                    .is_ok_and(|name| publishers.contains(&name.as_str()))
        })();
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        // Closing releases the verification state. Fail closed if Windows
        // cannot confirm cleanup; no certificate reference escapes this scope.
        let closed = WinVerifyTrust(window, &mut action, (&mut data as *mut WINTRUST_DATA).cast());
        matched && closed == 0
    }
}
