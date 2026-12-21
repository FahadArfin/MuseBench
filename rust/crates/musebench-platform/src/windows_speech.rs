//! Windows desktop speech token discovery only. Enumerating installed languages
//! does not instantiate a recognizer, open a microphone, or request audio input.
#[path = "windows_speech_capture.rs"]
pub mod capture;
use std::collections::BTreeSet;
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Media::Speech::{ISpObjectTokenCategory, SpObjectTokenCategory, SPCAT_RECOGNIZERS},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_APARTMENTTHREADED,
        },
    },
};

#[derive(Debug)]
pub struct InstalledSpeech {
    pub recognizers: u32,
    pub languages: Vec<String>,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LCIDToLocaleName(locale: u32, name: *mut u16, count: i32, flags: u32) -> i32;
}

pub fn installed_speech() -> Option<InstalledSpeech> {
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let _apartment = Apartment;
        let category: ISpObjectTokenCategory =
            CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_INPROC_SERVER).ok()?;
        category.SetId(SPCAT_RECOGNIZERS, false).ok()?;
        let tokens = category.EnumTokens(PCWSTR::null(), PCWSTR::null()).ok()?;
        let mut count = 0;
        tokens.GetCount(&mut count).ok()?;
        if count > 128 {
            return None;
        }
        let mut languages = BTreeSet::new();
        for i in 0..count {
            let token = tokens.Item(i).ok()?;
            let attributes = token.OpenKey(w!("Attributes")).ok()?;
            let raw = attributes.GetStringValue(w!("Language")).ok()?;
            let values = raw.to_string();
            CoTaskMemFree(Some(raw.0.cast()));
            for code in values.ok()?.split(';').take(16) {
                let Ok(language) = u32::from_str_radix(code, 16) else {
                    continue;
                };
                let mut name = [0u16; 85];
                let len = LCIDToLocaleName(language, name.as_mut_ptr(), name.len() as i32, 0);
                if len > 1 && len as usize <= name.len() {
                    if let Ok(label) = String::from_utf16(&name[..len as usize - 1]) {
                        languages.insert(label);
                    }
                }
            }
        }
        Some(InstalledSpeech {
            recognizers: count,
            languages: languages.into_iter().collect(),
        })
    }
}
